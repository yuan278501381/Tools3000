#include "capture/CaptureBackend.h"

#include "core/logger/Logger.h"
#include "core/utils/DxgiMemoryTrim.h"

#include <d3d11.h>
#include <dxgi1_2.h>
#include <dxgi1_5.h>
#include <dxgi1_6.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <limits>
#include <memory>
#include <utility>

namespace tools3000::capture {
namespace {

using Microsoft::WRL::ComPtr;

std::string hresultText(HRESULT result) {
    char buffer[16]{};
    sprintf_s(buffer, "0x%08X", static_cast<unsigned>(result));
    return buffer;
}

bool containsRegion(const RECT& output, const CaptureRegion& region) {
    const auto right = static_cast<long long>(region.x) + region.width;
    const auto bottom = static_cast<long long>(region.y) + region.height;
    return region.x >= output.left && region.y >= output.top &&
           right <= output.right && bottom <= output.bottom;
}

constexpr float kDefaultSdrWhiteNits = 240.0f;
constexpr float kScRgbReferenceWhiteNits = 80.0f;

bool isHdrColorSpace(DXGI_COLOR_SPACE_TYPE colorSpace) noexcept {
    return colorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 ||
           colorSpace == DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709;
}

float queryDisplaySdrWhiteNits(const wchar_t* gdiDeviceName) noexcept {
    if (!gdiDeviceName || gdiDeviceName[0] == L'\0') {
        return kDefaultSdrWhiteNits;
    }
    UINT32 pathCount = 0;
    UINT32 modeCount = 0;
    if (GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &pathCount, &modeCount) != ERROR_SUCCESS ||
        pathCount == 0) {
        return kDefaultSdrWhiteNits;
    }

    std::vector<DISPLAYCONFIG_PATH_INFO> paths(pathCount);
    std::vector<DISPLAYCONFIG_MODE_INFO> modes(modeCount);
    if (QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &pathCount, paths.data(),
                           &modeCount, modes.data(), nullptr) != ERROR_SUCCESS) {
        return kDefaultSdrWhiteNits;
    }

    for (UINT32 i = 0; i < pathCount; ++i) {
        const auto& path = paths[i];
        DISPLAYCONFIG_SOURCE_DEVICE_NAME sourceName{};
        sourceName.header.type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
        sourceName.header.size = sizeof(sourceName);
        sourceName.header.adapterId = path.sourceInfo.adapterId;
        sourceName.header.id = path.sourceInfo.id;
        if (DisplayConfigGetDeviceInfo(&sourceName.header) != ERROR_SUCCESS) {
            continue;
        }
        if (_wcsicmp(sourceName.viewGdiDeviceName, gdiDeviceName) != 0) {
            continue;
        }
        // DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL is an enum constant (not a macro) in wingdi.h.
        DISPLAYCONFIG_SDR_WHITE_LEVEL whiteLevel{};
        whiteLevel.header.type = DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL;
        whiteLevel.header.size = sizeof(whiteLevel);
        whiteLevel.header.adapterId = path.targetInfo.adapterId;
        whiteLevel.header.id = path.targetInfo.id;
        if (DisplayConfigGetDeviceInfo(&whiteLevel.header) == ERROR_SUCCESS &&
            whiteLevel.SDRWhiteLevel > 0) {
            const float nits = kScRgbReferenceWhiteNits *
                (static_cast<float>(whiteLevel.SDRWhiteLevel) / 1000.0f);
            return std::clamp(nits, 80.0f, 1000.0f);
        }
        break;
    }
    return kDefaultSdrWhiteNits;
}

const std::array<float, 65536>& fp16DecodeLut() noexcept {
    static const std::array<float, 65536> table = []() {
        std::array<float, 65536> lut{};
        for (std::uint32_t i = 0; i < 65536u; ++i) {
            lut[i] = halfFloatToFloat(static_cast<std::uint16_t>(i));
        }
        return lut;
    }();
    return table;
}

constexpr int kSrgbLutSize = 4096;

const std::array<std::uint8_t, kSrgbLutSize + 1>& linearToSrgbLut() noexcept {
    static const std::array<std::uint8_t, kSrgbLutSize + 1> table = []() {
        std::array<std::uint8_t, kSrgbLutSize + 1> lut{};
        for (int i = 0; i <= kSrgbLutSize; ++i) {
            const float lin = static_cast<float>(i) / static_cast<float>(kSrgbLutSize);
            const float srgb = (lin <= 0.0031308f)
                ? (lin * 12.92f)
                : (1.055f * std::pow(lin, 1.0f / 2.4f) - 0.055f);
            const int byteVal = static_cast<int>(std::lround(std::clamp(srgb, 0.0f, 1.0f) * 255.0f));
            lut[static_cast<std::size_t>(i)] = static_cast<std::uint8_t>(std::clamp(byteVal, 0, 255));
        }
        return lut;
    }();
    return table;
}

inline std::uint8_t encodeLinearToSrgb8(float linearVal, const std::array<std::uint8_t, kSrgbLutSize + 1>& srgbLut) noexcept {
    const float clamped = std::clamp(linearVal, 0.0f, 1.0f);
    const int idx = static_cast<int>(clamped * static_cast<float>(kSrgbLutSize) + 0.5f);
    return srgbLut[static_cast<std::size_t>(std::clamp(idx, 0, kSrgbLutSize))];
}

inline float applyFilmicShoulder(float x) noexcept {
    if (x <= 0.0f) return 0.0f;
    // C1-continuous filmic highlight shoulder (inspired by ACES / Hable):
    // - Keeps [0, 0.78] linear (90% of sRGB tones and UI text) exact with zero darkening;
    // - Maps SDR white (1.0) cleanly to bright neutral white (~242/255) without graying;
    // - Smoothly rolls off HDR specular/video peaks (1.0..12.5x) without washing out.
    constexpr float kKnee = 0.78f;
    constexpr float kHead = 1.0f - kKnee;
    if (x <= kKnee) return x;
    const float t = x - kKnee;
    return kKnee + kHead * (t / (t + kHead));
}

bool detectHdrHighlightsInFp16Surface(
    const std::uint8_t* basePtr,
    int rowPitchBytes,
    int width,
    int height,
    float sdrWhiteNits) noexcept {
    if (!basePtr || width <= 0 || height <= 0 || rowPitchBytes < width * 8) {
        return false;
    }
    const float safeNits = (sdrWhiteNits >= 40.0f && sdrWhiteNits <= 2000.0f) ? sdrWhiteNits : kDefaultSdrWhiteNits;
    const float invSdrScale = kScRgbReferenceWhiteNits / safeNits;
    const auto& fp16Lut = fp16DecodeLut();
    const int stepY = (std::max)(1, height / 64);
    const int stepX = (std::max)(1, width / 64);
    for (int y = 0; y < height; y += stepY) {
        const auto* row = reinterpret_cast<const std::uint16_t*>(
            basePtr + static_cast<std::size_t>(y) * static_cast<std::size_t>(rowPitchBytes));
        for (int x = 0; x < width; x += stepX) {
            const std::uint16_t* px = row + static_cast<std::size_t>(x) * 4u;
            const float r = fp16Lut[px[0]] * invSdrScale;
            const float g = fp16Lut[px[1]] * invSdrScale;
            const float b = fp16Lut[px[2]] * invSdrScale;
            if (r > 1.05f || g > 1.05f || b > 1.05f) {
                return true;
            }
        }
    }
    return false;
}

bool queryOutputHdrState(IDXGIOutput* output, float& outSdrWhiteNits) noexcept {
    outSdrWhiteNits = kDefaultSdrWhiteNits;
    if (!output) return false;
    ComPtr<IDXGIOutput6> output6;
    if (FAILED(output->QueryInterface(IID_PPV_ARGS(&output6))) || !output6) {
        return false;
    }
    DXGI_OUTPUT_DESC1 desc1{};
    if (FAILED(output6->GetDesc1(&desc1)) || !desc1.AttachedToDesktop) {
        return false;
    }
    if (!isHdrColorSpace(desc1.ColorSpace)) {
        return false;
    }
    outSdrWhiteNits = queryDisplaySdrWhiteNits(desc1.DeviceName);
    return true;
}

HRESULT createDevice(IDXGIAdapter* adapter, ComPtr<ID3D11Device>& device,
                     ComPtr<ID3D11DeviceContext>& context) {
    constexpr std::array featureLevels{
        D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0
    };
    D3D_FEATURE_LEVEL selected{};
    HRESULT result = D3D11CreateDevice(
        adapter, D3D_DRIVER_TYPE_UNKNOWN, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        featureLevels.data(), static_cast<UINT>(featureLevels.size()), D3D11_SDK_VERSION,
        &device, &selected, &context);
    if (result == E_INVALIDARG) {
        result = D3D11CreateDevice(
            adapter, D3D_DRIVER_TYPE_UNKNOWN, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            featureLevels.data() + 1, static_cast<UINT>(featureLevels.size() - 1),
            D3D11_SDK_VERSION, &device, &selected, &context);
    }
    return result;
}

class GdiCaptureBackend final : public ICaptureBackend {
public:
    ~GdiCaptureBackend() override { shutdown(); }

    const CaptureBackendInfo& info() const noexcept override { return m_info; }

    bool initialize(const CaptureRegion& region, std::string& error) override {
        shutdown();
        if (!region.isValid() || region.width > 32768 || region.height > 32768 ||
            region.width > (std::numeric_limits<int>::max() - 3) / 3) {
            error = "invalid GDI capture region";
            return false;
        }
        m_region = region;
        m_screenDc = GetDC(nullptr);
        if (!m_screenDc) {
            error = "GetDC failed (" + std::to_string(GetLastError()) + ")";
            return false;
        }
        m_memoryDc = CreateCompatibleDC(m_screenDc);
        if (!m_memoryDc) {
            error = "CreateCompatibleDC failed (" + std::to_string(GetLastError()) + ")";
            shutdown();
            return false;
        }

        BITMAPINFO bitmapInfo{};
        bitmapInfo.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bitmapInfo.bmiHeader.biWidth = region.width;
        bitmapInfo.bmiHeader.biHeight = -region.height;
        bitmapInfo.bmiHeader.biPlanes = 1;
        bitmapInfo.bmiHeader.biBitCount = 24;
        bitmapInfo.bmiHeader.biCompression = BI_RGB;
        m_bitmap = CreateDIBSection(m_screenDc, &bitmapInfo, DIB_RGB_COLORS,
                                    &m_bits, nullptr, 0);
        if (!m_bitmap || !m_bits) {
            error = "CreateDIBSection failed (" + std::to_string(GetLastError()) + ")";
            shutdown();
            return false;
        }
        m_previousBitmap = SelectObject(m_memoryDc, m_bitmap);
        if (!m_previousBitmap || m_previousBitmap == HGDI_ERROR) {
            error = "SelectObject failed (" + std::to_string(GetLastError()) + ")";
            m_previousBitmap = nullptr;
            shutdown();
            return false;
        }
        m_stride = (region.width * 3 + 3) & ~3;
        return true;
    }

    bool capture(CaptureFrameView& frame, std::string& error) override {
        if (!m_screenDc || !m_memoryDc || !m_bits) {
            error = "GDI capture backend is not initialized";
            return false;
        }
        if (!BitBlt(m_memoryDc, 0, 0, m_region.width, m_region.height,
                    m_screenDc, m_region.x, m_region.y, SRCCOPY | CAPTUREBLT)) {
            const DWORD err = GetLastError();
            static const bool s_allowHeadlessSynthetic =
                (GetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_MOUSE", nullptr, 0) > 0);
            if (s_allowHeadlessSynthetic &&
                (err == ERROR_ACCESS_DENIED || err == ERROR_INVALID_HANDLE)) {
                if (!m_loggedSyntheticFallback) {
                    m_loggedSyntheticFallback = true;
                    LOG_WARN("GdiCaptureBackend: BitBlt restricted in test session (error={}), using synthetic dynamic frame", err);
                }
                renderSyntheticTestFrame();
                frame = {
                    static_cast<std::uint8_t*>(m_bits), m_stride,
                    m_region.width, m_region.height, CapturePixelFormat::Bgr24
                };
                return true;
            }
            error = "BitBlt failed (" + std::to_string(err) + ")";
            return false;
        }
        // 同步 GDI 批处理队列，确保 CPU/编码器读取 m_bits 时 DIBSection 已完整落盘
        GdiFlush();
        frame = {
            static_cast<std::uint8_t*>(m_bits), m_stride,
            m_region.width, m_region.height, CapturePixelFormat::Bgr24
        };
        return true;
    }

    void releaseFrame() noexcept override {}

    void shutdown() noexcept override {
        if (m_memoryDc && m_previousBitmap) {
            SelectObject(m_memoryDc, m_previousBitmap);
            m_previousBitmap = nullptr;
        }
        if (m_bitmap) {
            DeleteObject(m_bitmap);
            m_bitmap = nullptr;
        }
        m_bits = nullptr;
        if (m_memoryDc) {
            DeleteDC(m_memoryDc);
            m_memoryDc = nullptr;
        }
        if (m_screenDc) {
            ReleaseDC(nullptr, m_screenDc);
            m_screenDc = nullptr;
        }
        m_stride = 0;
        m_syntheticFrameCounter = 0;
        m_loggedSyntheticFallback = false;
        m_region = {};
    }

private:
    void renderSyntheticTestFrame() noexcept {
        if (!m_bits || m_region.width <= 0 || m_region.height <= 0 || m_stride <= 0) return;
        auto* base = static_cast<std::uint8_t*>(m_bits);
        const int barX = (m_syntheticFrameCounter * 12) % (std::max)(1, m_region.width);
        const int barW = (std::max)(24, m_region.width / 8);
        for (int y = 0; y < m_region.height; ++y) {
            std::uint8_t* row = base + static_cast<std::size_t>(y) * static_cast<std::size_t>(m_stride);
            const std::uint8_t gradG = static_cast<std::uint8_t>(36 + (y * 90) / (std::max)(1, m_region.height));
            for (int x = 0; x < m_region.width; ++x) {
                const bool inBar = (x >= barX && x < barX + barW);
                row[x * 3 + 0] = inBar ? 235 : 96;     // B
                row[x * 3 + 1] = inBar ? 186 : gradG;  // G
                row[x * 3 + 2] = inBar ? 68  : 32;     // R
            }
        }
        ++m_syntheticFrameCounter;
    }

    CaptureBackendInfo m_info{"gdi-bitblt", "GDI BitBlt", true, false, {}};
    CaptureRegion m_region;
    HDC m_screenDc = nullptr;
    HDC m_memoryDc = nullptr;
    HBITMAP m_bitmap = nullptr;
    HGDIOBJ m_previousBitmap = nullptr;
    void* m_bits = nullptr;
    int m_stride = 0;
    int m_syntheticFrameCounter = 0;
    bool m_loggedSyntheticFallback = false;
};

class DesktopDuplicationBackend final : public ICaptureBackend {
public:
    ~DesktopDuplicationBackend() override { shutdown(); }

    const CaptureBackendInfo& info() const noexcept override { return m_info; }

    bool initialize(const CaptureRegion& region, std::string& error) override {
        shutdown();
        if (!region.isValid() || region.width > 32768 || region.height > 32768) {
            error = "invalid Desktop Duplication capture region";
            return false;
        }

        ComPtr<IDXGIFactory1> factory;
        HRESULT result = CreateDXGIFactory1(IID_PPV_ARGS(&factory));
        if (FAILED(result)) {
            error = "CreateDXGIFactory1 failed (" + hresultText(result) + ")";
            return false;
        }

        RECT regRect{ region.x, region.y, region.x + region.width, region.y + region.height };

        struct MatchedOutput {
            ComPtr<IDXGIAdapter1> adapter;
            ComPtr<IDXGIOutput> output;
            DXGI_OUTPUT_DESC desc{};
            RECT intersection{};
        };
        std::vector<MatchedOutput> matchedOutputs;

        for (UINT adapterIndex = 0; ; ++adapterIndex) {
            ComPtr<IDXGIAdapter1> adapter;
            const HRESULT adapterResult = factory->EnumAdapters1(adapterIndex, &adapter);
            if (adapterResult == DXGI_ERROR_NOT_FOUND) break;
            if (FAILED(adapterResult) || !adapter) continue;
            for (UINT outputIndex = 0; ; ++outputIndex) {
                ComPtr<IDXGIOutput> output;
                const HRESULT outputResult = adapter->EnumOutputs(outputIndex, &output);
                if (outputResult == DXGI_ERROR_NOT_FOUND) break;
                if (FAILED(outputResult) || !output) continue;
                DXGI_OUTPUT_DESC desc{};
                if (SUCCEEDED(output->GetDesc(&desc)) && desc.AttachedToDesktop) {
                    RECT sect{};
                    if (IntersectRect(&sect, &desc.DesktopCoordinates, &regRect) &&
                        sect.right > sect.left && sect.bottom > sect.top) {
                        if (desc.Rotation != DXGI_MODE_ROTATION_IDENTITY &&
                            desc.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED) {
                            error = "rotated display requires the compatibility backend";
                            return false;
                        }
                        matchedOutputs.push_back({ adapter, output, desc, sect });
                    }
                }
            }
        }

        if (matchedOutputs.empty()) {
            error = "no attached DXGI outputs intersect capture region";
            return false;
        }

        // A Desktop Duplication object must be created with a D3D device from
        // the output's own adapter. One device therefore cannot safely compose
        // a region spanning adapters. Reject it before allocating any DXGI
        // resources; AutomaticCaptureBackend will select the existing GDI path.
        const IDXGIAdapter1* captureAdapter = matchedOutputs.front().adapter.Get();
        const bool spansAdapters = std::any_of(
            matchedOutputs.cbegin() + 1, matchedOutputs.cend(),
            [captureAdapter](const MatchedOutput& item) {
                return item.adapter.Get() != captureAdapter;
            });
        if (spansAdapters) {
            error = "capture region spans multiple DXGI adapters";
            return false;
        }

        // 创建 Direct3D11 渲染与捕获设备
        result = createDevice(matchedOutputs.front().adapter.Get(), m_device, m_context);
        if (FAILED(result)) {
            error = "D3D11CreateDevice failed (" + hresultText(result) + ")";
            shutdown();
            return false;
        }

        for (auto& item : matchedOutputs) {
            ComPtr<IDXGIOutput1> output1;
            result = item.output.As(&output1);
            if (FAILED(result)) {
                error = "IDXGIOutput1 is unavailable (" + hresultText(result) + ")";
                shutdown();
                return false;
            }

            float sdrWhiteNits = kDefaultSdrWhiteNits;
            const bool outputIsHdr = queryOutputHdrState(item.output.Get(), sdrWhiteNits);
            ComPtr<IDXGIOutputDuplication> dupl;
            ComPtr<ID3D11Texture2D> hdrStaging;
            bool usingHdrFp16 = false;

            if (outputIsHdr) {
                ComPtr<IDXGIOutput5> output5;
                if (SUCCEEDED(item.output.As(&output5)) && output5) {
                    const DXGI_FORMAT kHdrFormats[1] = { DXGI_FORMAT_R16G16B16A16_FLOAT };
                    const HRESULT hrHdrDupl = output5->DuplicateOutput1(
                        m_device.Get(), 0u, 1u, kHdrFormats, &dupl);
                    if (SUCCEEDED(hrHdrDupl) && dupl) {
                        D3D11_TEXTURE2D_DESC hdrDesc{};
                        hdrDesc.Width = static_cast<UINT>(item.intersection.right - item.intersection.left);
                        hdrDesc.Height = static_cast<UINT>(item.intersection.bottom - item.intersection.top);
                        hdrDesc.MipLevels = 1;
                        hdrDesc.ArraySize = 1;
                        hdrDesc.Format = DXGI_FORMAT_R16G16B16A16_FLOAT;
                        hdrDesc.SampleDesc.Count = 1;
                        hdrDesc.Usage = D3D11_USAGE_STAGING;
                        hdrDesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
                        if (SUCCEEDED(m_device->CreateTexture2D(&hdrDesc, nullptr, &hdrStaging)) && hdrStaging) {
                            usingHdrFp16 = true;
                            LOG_INFO("DesktopDuplicationBackend: enabled FP16 HDR capture (sdrWhiteNits={:.1f})", sdrWhiteNits);
                        } else {
                            dupl.Reset();
                        }
                    }
                }
            }

            if (!dupl) {
                result = output1->DuplicateOutput(m_device.Get(), &dupl);
                if (FAILED(result)) {
                    error = "DuplicateOutput failed (" + hresultText(result) + ")";
                    shutdown();
                    return false;
                }
            }
            m_outputs.push_back({ output1, dupl, hdrStaging, item.desc, item.intersection, false, usingHdrFp16, sdrWhiteNits });
        }

        D3D11_TEXTURE2D_DESC textureDesc{};
        textureDesc.Width = static_cast<UINT>(region.width);
        textureDesc.Height = static_cast<UINT>(region.height);
        textureDesc.MipLevels = 1;
        textureDesc.ArraySize = 1;
        textureDesc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        textureDesc.SampleDesc.Count = 1;
        textureDesc.Usage = D3D11_USAGE_STAGING;
        textureDesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ | D3D11_CPU_ACCESS_WRITE;
        result = m_device->CreateTexture2D(&textureDesc, nullptr, &m_stagingTexture);
        if (FAILED(result)) {
            error = "CreateTexture2D staging surface failed (" + hresultText(result) + ")";
            shutdown();
            return false;
        }

        m_region = region;
        return true;
    }

    bool capture(CaptureFrameView& frame, std::string& error) override {
        releaseFrame();
        if (m_outputs.empty() || !m_context || !m_stagingTexture) {
            error = "Desktop Duplication backend is not initialized";
            return false;
        }

        bool allOutputsReady = true;
        for (auto& out : m_outputs) {
            const int maxAttempts = out.hasFrame ? 1 : 2;
            for (int attempt = 0; attempt < maxAttempts; ++attempt) {
                DXGI_OUTDUPL_FRAME_INFO frameInfo{};
                ComPtr<IDXGIResource> desktopResource;
                // 首帧允许最多等待 2x20ms 以跳过纯鼠标更新帧（LastPresentTime == 0），后续帧 0ms 轮询
                const HRESULT acquireResult = out.duplication->AcquireNextFrame(
                    out.hasFrame ? 0u : 20u, &frameInfo, &desktopResource);
                if (acquireResult == DXGI_ERROR_ACCESS_LOST) {
                    error = "desktop duplication access was lost";
                    return false;
                }
                if (acquireResult == DXGI_ERROR_WAIT_TIMEOUT) {
                    break;
                }
                if (FAILED(acquireResult)) {
                    error = "AcquireNextFrame failed (" + hresultText(acquireResult) + ")";
                    return false;
                }

                // 若 LastPresentTime == 0，说明此次仅更新了鼠标指针形状/位置，desktopResource 未包含有效桌面图像（全黑）
                if (frameInfo.LastPresentTime.QuadPart == 0) {
                    out.duplication->ReleaseFrame();
                    if (out.hasFrame) {
                        break;
                    }
                    continue;
                }

                ComPtr<ID3D11Texture2D> desktopTexture;
                const HRESULT textureResult = desktopResource.As(&desktopTexture);
                if (FAILED(textureResult)) {
                    out.duplication->ReleaseFrame();
                    error = "desktop resource is not a D3D11 texture (" + hresultText(textureResult) + ")";
                    return false;
                }
                const UINT srcLeft = static_cast<UINT>(out.intersection.left - out.desc.DesktopCoordinates.left);
                const UINT srcTop = static_cast<UINT>(out.intersection.top - out.desc.DesktopCoordinates.top);
                const UINT width = static_cast<UINT>(out.intersection.right - out.intersection.left);
                const UINT height = static_cast<UINT>(out.intersection.bottom - out.intersection.top);
                const D3D11_BOX sourceBox{
                    srcLeft, srcTop, 0, srcLeft + width, srcTop + height, 1
                };
                const UINT dstX = static_cast<UINT>(out.intersection.left - m_region.x);
                const UINT dstY = static_cast<UINT>(out.intersection.top - m_region.y);

                D3D11_TEXTURE2D_DESC desktopDesc{};
                desktopTexture->GetDesc(&desktopDesc);
                if (out.isHdrFp16 && out.hdrStagingTexture &&
                    desktopDesc.Format == DXGI_FORMAT_R16G16B16A16_FLOAT) {
                    m_context->CopySubresourceRegion(
                        out.hdrStagingTexture.Get(), 0, 0, 0, 0,
                        desktopTexture.Get(), 0, &sourceBox);
                    out.duplication->ReleaseFrame();

                    D3D11_MAPPED_SUBRESOURCE hdrMapped{};
                    if (SUCCEEDED(m_context->Map(out.hdrStagingTexture.Get(), 0, D3D11_MAP_READ, 0, &hdrMapped)) &&
                        hdrMapped.pData) {
                        D3D11_MAPPED_SUBRESOURCE dstMapped{};
                        if (SUCCEEDED(m_context->Map(m_stagingTexture.Get(), 0, D3D11_MAP_READ_WRITE, 0, &dstMapped)) &&
                            dstMapped.pData) {
                            const bool hasHighlights = detectHdrHighlightsInFp16Surface(
                                static_cast<const std::uint8_t*>(hdrMapped.pData),
                                static_cast<int>(hdrMapped.RowPitch),
                                static_cast<int>(width),
                                static_cast<int>(height),
                                out.sdrWhiteNits);
                            const auto* srcBase = static_cast<const std::uint8_t*>(hdrMapped.pData);
                            auto* dstBase = static_cast<std::uint8_t*>(dstMapped.pData);
                            for (UINT rowIdx = 0; rowIdx < height; ++rowIdx) {
                                const auto* srcRow = reinterpret_cast<const std::uint16_t*>(
                                    srcBase + static_cast<std::size_t>(rowIdx) * static_cast<std::size_t>(hdrMapped.RowPitch));
                                auto* dstRow = dstBase +
                                    static_cast<std::size_t>(dstY + rowIdx) * static_cast<std::size_t>(dstMapped.RowPitch) +
                                    static_cast<std::size_t>(dstX) * 4u;
                                toneMapScRgbFp16RowToBgra8(
                                    srcRow, dstRow, static_cast<int>(width), out.sdrWhiteNits, hasHighlights);
                            }
                            m_context->Unmap(m_stagingTexture.Get(), 0);
                            out.hasFrame = true;
                        }
                        m_context->Unmap(out.hdrStagingTexture.Get(), 0);
                    }
                    break;
                }

                m_context->CopySubresourceRegion(
                    m_stagingTexture.Get(), 0, dstX, dstY, 0,
                    desktopTexture.Get(), 0, &sourceBox);
                out.duplication->ReleaseFrame();
                out.hasFrame = true;
                break;
            }

            // 静态桌面首帧未触发 DWM 新合成时，使用单次 GDI BitBlt 预热 staging 纹理，
            // 避免因 DXGI_ERROR_WAIT_TIMEOUT 误拆毁硬件加速会话并整场退化为 GDI。
            if (!out.hasFrame && !seedOutputFromGdi(out)) {
                allOutputsReady = false;
            }
        }

        if (!allOutputsReady) {
            error = "timed out waiting for complete initial frame across all outputs";
            return false;
        }

        D3D11_MAPPED_SUBRESOURCE mapped{};
        const HRESULT mapResult = m_context->Map(
            m_stagingTexture.Get(), 0, D3D11_MAP_READ, 0, &mapped);
        if (FAILED(mapResult)) {
            error = "Map staging surface failed (" + hresultText(mapResult) + ")";
            return false;
        }
        m_mapped = true;

        // 防御性校验：检查映射表面是否为全 0 未初始化黑帧（例如静态桌面未触发 DWM 合成）
        const auto* rawBytes = static_cast<const std::uint8_t*>(mapped.pData);
        const int pitch = static_cast<int>(mapped.RowPitch);
        bool hasNonZeroPixel = false;
        if (rawBytes && m_region.width > 0 && m_region.height > 0) {
            const int stepY = std::max(1, m_region.height / 8);
            const int stepX = std::max(1, m_region.width / 8);
            for (int y = 0; y < m_region.height && !hasNonZeroPixel; y += stepY) {
                const std::uint8_t* row = rawBytes + static_cast<std::size_t>(y) * pitch;
                for (int x = 0; x < m_region.width; x += stepX) {
                    const std::uint8_t* px = row + static_cast<std::size_t>(x) * 4;
                    if (px[0] != 0 || px[1] != 0 || px[2] != 0 || px[3] != 0) {
                        hasNonZeroPixel = true;
                        break;
                    }
                }
            }
        }
        if (!hasNonZeroPixel) {
            releaseFrame();
            for (auto& out : m_outputs) out.hasFrame = false;
            error = "Desktop Duplication returned uninitialized zero surface";
            return false;
        }
        frame = {
            static_cast<std::uint8_t*>(mapped.pData),
            static_cast<int>(mapped.RowPitch), m_region.width, m_region.height,
            CapturePixelFormat::Bgra32
        };
        return true;
    }

    bool readLastValidFrame(CaptureFrameView& frame) noexcept override {
        if (!m_context || !m_stagingTexture || m_region.width <= 0 || m_region.height <= 0) {
            return false;
        }
        bool anyHasFrame = false;
        for (const auto& out : m_outputs) {
            if (out.hasFrame) {
                anyHasFrame = true;
                break;
            }
        }
        if (!anyHasFrame) {
            return false;
        }
        releaseFrame();
        D3D11_MAPPED_SUBRESOURCE mapped{};
        if (FAILED(m_context->Map(m_stagingTexture.Get(), 0, D3D11_MAP_READ, 0, &mapped)) || !mapped.pData) {
            return false;
        }
        m_mapped = true;
        frame = {
            static_cast<std::uint8_t*>(mapped.pData),
            static_cast<int>(mapped.RowPitch), m_region.width, m_region.height,
            CapturePixelFormat::Bgra32
        };
        return true;
    }

    void releaseFrame() noexcept override {
        if (m_mapped && m_context && m_stagingTexture) {
            m_context->Unmap(m_stagingTexture.Get(), 0);
            m_mapped = false;
        }
    }

    void shutdown() noexcept override {
        releaseFrame();
        m_stagingTexture.Reset();
        m_outputs.clear();
        tools3000::core::gpu::trimD3D11DeviceResources(m_device.Get(), m_context.Get());
        m_context.Reset();
        m_device.Reset();
        m_region = {};
    }

private:
    struct OutputDuplicationEntry {
        ComPtr<IDXGIOutput1> output;
        ComPtr<IDXGIOutputDuplication> duplication;
        ComPtr<ID3D11Texture2D> hdrStagingTexture;
        DXGI_OUTPUT_DESC desc{};
        RECT intersection{};
        bool hasFrame = false;
        bool isHdrFp16 = false;
        float sdrWhiteNits = kDefaultSdrWhiteNits;
    };

    bool seedOutputFromGdi(OutputDuplicationEntry& out) noexcept {
        const int width = out.intersection.right - out.intersection.left;
        const int height = out.intersection.bottom - out.intersection.top;
        if (width <= 0 || height <= 0 || !m_context || !m_stagingTexture) {
            return false;
        }

        HDC screenDc = GetDC(nullptr);
        if (!screenDc) return false;
        HDC memDc = CreateCompatibleDC(screenDc);
        if (!memDc) {
            ReleaseDC(nullptr, screenDc);
            return false;
        }

        BITMAPINFO bmi{};
        bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
        bmi.bmiHeader.biWidth = width;
        bmi.bmiHeader.biHeight = -height;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;

        void* dibBits = nullptr;
        HBITMAP dib = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &dibBits, nullptr, 0);
        if (!dib || !dibBits) {
            if (dib) DeleteObject(dib);
            DeleteDC(memDc);
            ReleaseDC(nullptr, screenDc);
            return false;
        }

        HGDIOBJ oldBmp = SelectObject(memDc, dib);
        const BOOL bltOk = BitBlt(
            memDc, 0, 0, width, height,
            screenDc, out.intersection.left, out.intersection.top, SRCCOPY | CAPTUREBLT);

        bool seeded = false;
        if (bltOk) {
            // 完成 GDI 对 DIBSection 的写入，再由 CPU 读取 dibBits 拷贝至 staging texture
            GdiFlush();
            D3D11_MAPPED_SUBRESOURCE mapped{};
            if (SUCCEEDED(m_context->Map(m_stagingTexture.Get(), 0, D3D11_MAP_READ_WRITE, 0, &mapped)) &&
                mapped.pData) {
                const int dstX = out.intersection.left - m_region.x;
                const int dstY = out.intersection.top - m_region.y;
                const auto* srcBase = static_cast<const std::uint8_t*>(dibBits);
                auto* dstBase = static_cast<std::uint8_t*>(mapped.pData);
                const std::size_t srcStride = static_cast<std::size_t>(width) * 4;
                for (int y = 0; y < height; ++y) {
                    const std::uint8_t* srcRow = srcBase + static_cast<std::size_t>(y) * srcStride;
                    std::uint8_t* dstRow = dstBase +
                        static_cast<std::size_t>(dstY + y) * mapped.RowPitch +
                        static_cast<std::size_t>(dstX) * 4;
                    for (int x = 0; x < width; ++x) {
                        const std::size_t off = static_cast<std::size_t>(x) * 4;
                        dstRow[off + 0] = srcRow[off + 0];
                        dstRow[off + 1] = srcRow[off + 1];
                        dstRow[off + 2] = srcRow[off + 2];
                        dstRow[off + 3] = 0xFF;
                    }
                }
                m_context->Unmap(m_stagingTexture.Get(), 0);
                out.hasFrame = true;
                seeded = true;
            }
        }

        if (oldBmp && oldBmp != HGDI_ERROR) SelectObject(memDc, oldBmp);
        DeleteObject(dib);
        DeleteDC(memDc);
        ReleaseDC(nullptr, screenDc);
        return seeded;
    }

    CaptureBackendInfo m_info{
        "dxgi-desktop-duplication", "DXGI Desktop Duplication", true, true, {}
    };
    CaptureRegion m_region;
    std::vector<OutputDuplicationEntry> m_outputs;
    ComPtr<ID3D11Device> m_device;
    ComPtr<ID3D11DeviceContext> m_context;
    ComPtr<ID3D11Texture2D> m_stagingTexture;
    bool m_mapped = false;
};

class AutomaticCaptureBackend final : public ICaptureBackend {
public:
    ~AutomaticCaptureBackend() override { shutdown(); }

    const CaptureBackendInfo& info() const noexcept override {
        if (m_active) return m_active->info();
        if (!m_fallbackBuffer.empty()) return m_secureDesktopInfo;
        return m_unavailableInfo;
    }

    bool initialize(const CaptureRegion& region, std::string& error) override {
        shutdown();
        if (!region.isValid() || region.width > 32768 || region.height > 32768) {
            error = "invalid capture region";
            return false;
        }
        m_region = region;
        m_preferAccelerated = true;

        auto accelerated = std::make_unique<DesktopDuplicationBackend>();
        std::string acceleratedError;
        if (accelerated->initialize(region, acceleratedError)) {
            m_active = std::move(accelerated);
            return true;
        }

        LOG_WARN("DXGI 捕获不可用，回退 GDI: {}", acceleratedError);
        // 区分静态拓扑不兼容（竖屏旋转、跨多显卡适配器、无 DXGI 物理输出、RDP/虚拟机无 IDXGIOutput1）
        // 与瞬态桌面失联（UAC/锁屏/ACCESS_LOST）：静态不兼容时严禁每 3.5 秒循环枚举工厂引发周期卡顿。
        const bool staticTopologyIncompat =
            acceleratedError.find("rotated display") != std::string::npos ||
            acceleratedError.find("spans multiple DXGI adapters") != std::string::npos ||
            acceleratedError.find("no attached DXGI outputs") != std::string::npos ||
            acceleratedError.find("IDXGIOutput1 is unavailable") != std::string::npos;
        if (staticTopologyIncompat) {
            m_preferAccelerated = false;
        }
        m_lastDxgiRetryTickMs = GetTickCount64();
        if (switchToGdi(error)) {
            return true;
        }

        // UAC / Win+L 安全桌面期间启动捕获：初始化纯黑占位帧以保持会话存活，待桌面恢复后自动接入 DXGI/GDI
        if (isDesktopTemporarilyInaccessible() && ensureFallbackBuffer()) {
            error.clear();
            LOG_WARN("AutomaticCaptureBackend: input desktop inaccessible during init, starting with placeholder frame");
            return true;
        }
        return false;
    }

    bool capture(CaptureFrameView& frame, std::string& error) override {
        m_needsActiveRelease = false;
        const std::uint64_t nowTick = GetTickCount64();

        // 在 GDI 降级或安全桌面占位运行期间，每隔 3.5 秒检测输入桌面恢复并自动尝试切回高性能 DXGI 硬件捕获
        const bool runningAccelerated = (m_active && m_active->info().accelerated);
        if (m_preferAccelerated && !runningAccelerated &&
            (nowTick - m_lastDxgiRetryTickMs) >= 3500ULL &&
            !isDesktopTemporarilyInaccessible()) {
            m_lastDxgiRetryTickMs = nowTick;
            auto recovered = std::make_unique<DesktopDuplicationBackend>();
            std::string retryError;
            if (recovered->initialize(m_region, retryError)) {
                CaptureFrameView probeFrame{};
                if (recovered->capture(probeFrame, retryError)) {
                    if (m_active) {
                        m_active->releaseFrame();
                        m_active->shutdown();
                    }
                    m_active = std::move(recovered);
                    m_needsActiveRelease = true;
                    frame = probeFrame;
                    snapshotFallbackFrame(frame, nowTick, true);
                    LOG_INFO("AutomaticCaptureBackend: desktop recovered, switched back to DXGI Desktop Duplication");
                    return true;
                }
                recovered->releaseFrame();
                recovered->shutdown();
            }
        }

        if (!m_active && !isDesktopTemporarilyInaccessible()) {
            std::string gdiErr;
            switchToGdi(gdiErr);
        }

        if (m_active && m_active->capture(frame, error)) {
            m_needsActiveRelease = true;
            m_loggedSecureDesktopHold = false;
            // Healthy DXGI Desktop Duplication keeps its composite staging texture on the backend;
            // avoid copying 33MB every 500ms during healthy recording and only snapshot on demand
            // if GDI is active or right before an accelerated fallback transition.
            if (!m_active->info().accelerated) {
                snapshotFallbackFrame(frame, nowTick, false);
            }
            return true;
        }

        const std::string primaryError = error;
        const bool wasAccelerated = (m_active && m_active->info().accelerated);
        if (wasAccelerated) {
            CaptureFrameView lastValidFrame{};
            if (m_active->readLastValidFrame(lastValidFrame)) {
                snapshotFallbackFrame(lastValidFrame, nowTick, true);
            }
            m_active->releaseFrame();
            m_active->shutdown();
            m_active.reset();
            m_lastDxgiRetryTickMs = nowTick;

            std::string fallbackError;
            if (switchToGdi(fallbackError) && m_active->capture(frame, error)) {
                m_needsActiveRelease = true;
                LOG_WARN("DXGI 捕获运行时失败，已切换 GDI: {}", primaryError);
                snapshotFallbackFrame(frame, nowTick, true);
                return true;
            }
            error = primaryError + (fallbackError.empty() ? "" : ("; GDI fallback failed: " + fallbackError));
        } else if (m_active && !isDesktopTemporarilyInaccessible()) {
            // 刚从安全桌面切回正常桌面时，旧屏幕 HDC 可能失效，自动刷新一次 GDI 上下文重试
            m_active->releaseFrame();
            m_active->shutdown();
            m_active.reset();
            std::string reopenErr;
            if (switchToGdi(reopenErr) && m_active->capture(frame, error)) {
                m_needsActiveRelease = true;
                snapshotFallbackFrame(frame, nowTick, true);
                return true;
            }
        }

        // UAC 弹窗、Win+L 锁屏或显示模式瞬态切换期间：输出最近有效帧（若尚无有效帧则输出纯黑占位帧），绝不断流报错
        if ((isDesktopTemporarilyInaccessible() || wasAccelerated || m_hasValidCachedFrame) &&
            serveFallbackFrame(frame)) {
            if (!m_loggedSecureDesktopHold) {
                m_loggedSecureDesktopHold = true;
                LOG_WARN("AutomaticCaptureBackend: desktop temporarily inaccessible ({}), holding last valid/black frame",
                         primaryError);
            }
            error.clear();
            return true;
        }

        if (error.empty()) {
            error = primaryError.empty() ? "no capture backend is active" : primaryError;
        }
        return false;
    }

    void releaseFrame() noexcept override {
        if (m_needsActiveRelease && m_active) {
            m_active->releaseFrame();
        }
        m_needsActiveRelease = false;
    }

    void shutdown() noexcept override {
        if (m_active) {
            if (m_needsActiveRelease) {
                m_active->releaseFrame();
            }
            m_active->shutdown();
            m_active.reset();
        }
        m_needsActiveRelease = false;
        m_fallbackBuffer.clear();
        m_fallbackBuffer.shrink_to_fit();
        m_fallbackStride = 0;
        m_fallbackFormat = CapturePixelFormat::Bgr24;
        m_hasValidCachedFrame = false;
        m_lastSnapshotTickMs = 0;
        m_lastDxgiRetryTickMs = 0;
        m_loggedSecureDesktopHold = false;
        m_region = {};
    }

private:
    bool switchToGdi(std::string& error) {
        auto fallback = std::make_unique<GdiCaptureBackend>();
        if (!fallback->initialize(m_region, error)) return false;
        m_active = std::move(fallback);
        return true;
    }

    bool ensureFallbackBuffer(CapturePixelFormat fmt = CapturePixelFormat::Bgr24) {
        if (!m_region.isValid() || m_region.width <= 0 || m_region.height <= 0 ||
            m_region.width > 32768 || m_region.height > 32768) {
            return false;
        }
        const int bpp = (fmt == CapturePixelFormat::Bgra32) ? 4 : 3;
        const int stride = (m_region.width * bpp + 3) & ~3;
        const std::size_t bytes = static_cast<std::size_t>(stride) * static_cast<std::size_t>(m_region.height);
        if (bytes == 0 || bytes > (256ULL * 1024ULL * 1024ULL)) {
            return false;
        }
        if (m_fallbackBuffer.size() != bytes || m_fallbackStride != stride || m_fallbackFormat != fmt) {
            m_fallbackBuffer.assign(bytes, 0);
            if (fmt == CapturePixelFormat::Bgra32) {
                for (int y = 0; y < m_region.height; ++y) {
                    std::uint8_t* row = m_fallbackBuffer.data() + static_cast<std::size_t>(y) * stride;
                    for (int x = 0; x < m_region.width; ++x) {
                        row[x * 4 + 3] = 0xFF;
                    }
                }
            }
            m_fallbackStride = stride;
            m_fallbackFormat = fmt;
        }
        return true;
    }

    void snapshotFallbackFrame(const CaptureFrameView& src, std::uint64_t nowTick, bool force) {
        m_loggedSecureDesktopHold = false;
        if (!src.data || src.width != m_region.width || src.height != m_region.height || src.stride <= 0) {
            return;
        }
        if (!force && m_hasValidCachedFrame && (nowTick - m_lastSnapshotTickMs) < 500ULL) {
            return;
        }
        if (!ensureFallbackBuffer(src.format)) {
            return;
        }
        const int bpp = (src.format == CapturePixelFormat::Bgra32) ? 4 : 3;
        const std::size_t rowBytes = static_cast<std::size_t>(src.width) * static_cast<std::size_t>(bpp);
        for (int y = 0; y < src.height; ++y) {
            std::memcpy(
                m_fallbackBuffer.data() + static_cast<std::size_t>(y) * static_cast<std::size_t>(m_fallbackStride),
                src.data + static_cast<std::size_t>(y) * static_cast<std::size_t>(src.stride),
                rowBytes);
        }
        m_hasValidCachedFrame = true;
        m_lastSnapshotTickMs = nowTick;
    }

    bool serveFallbackFrame(CaptureFrameView& outFrame) {
        const CapturePixelFormat targetFmt = m_hasValidCachedFrame ? m_fallbackFormat : CapturePixelFormat::Bgr24;
        if (!ensureFallbackBuffer(targetFmt) || m_fallbackBuffer.empty()) {
            return false;
        }
        outFrame.data = m_fallbackBuffer.data();
        outFrame.stride = m_fallbackStride;
        outFrame.width = m_region.width;
        outFrame.height = m_region.height;
        outFrame.format = m_fallbackFormat;
        return true;
    }

    CaptureBackendInfo m_unavailableInfo{
        "unavailable", "No capture backend", false, false, "not initialized"
    };
    CaptureBackendInfo m_secureDesktopInfo{
        "secure-desktop-hold", "Secure Desktop Hold", true, false, {}
    };
    CaptureRegion m_region;
    std::unique_ptr<ICaptureBackend> m_active;
    bool m_preferAccelerated = true;
    bool m_needsActiveRelease = false;
    bool m_hasValidCachedFrame = false;
    bool m_loggedSecureDesktopHold = false;
    std::uint64_t m_lastSnapshotTickMs = 0;
    std::uint64_t m_lastDxgiRetryTickMs = 0;
    int m_fallbackStride = 0;
    CapturePixelFormat m_fallbackFormat = CapturePixelFormat::Bgr24;
    std::vector<std::uint8_t> m_fallbackBuffer;
};

class MemoryCaptureBackend final : public ICaptureBackend {
public:
    explicit MemoryCaptureBackend(CapturePixelFormat format) : m_format(format) {
        m_info.id = "memory-synthetic";
        m_info.name = "Memory Synthetic Capture";
        m_info.available = true;
        m_info.accelerated = false;
    }
    ~MemoryCaptureBackend() override { shutdown(); }

    const CaptureBackendInfo& info() const noexcept override { return m_info; }

    bool initialize(const CaptureRegion& region, std::string& error) override {
        shutdown();
        if (!region.isValid()) {
            error = "invalid memory capture region";
            return false;
        }
        m_region = region;
        const int pixelBytes = m_format == CapturePixelFormat::Bgra32 ? 4 : 3;
        m_stride = (region.width * pixelBytes + 3) & ~3;
        m_buffer.resize(static_cast<std::size_t>(m_stride) * region.height);
        generatePattern();
        return true;
    }

    bool capture(CaptureFrameView& frame, std::string& error) override {
        if (m_buffer.empty()) {
            error = "memory capture backend not initialized";
            return false;
        }
        generatePattern();
        frame.data = m_buffer.data();
        frame.stride = m_stride;
        frame.width = m_region.width;
        frame.height = m_region.height;
        frame.format = m_format;
        return true;
    }

    void releaseFrame() noexcept override {}

    void shutdown() noexcept override {
        m_buffer.clear();
        m_stride = 0;
        m_frameIndex = 0;
    }

private:
    void generatePattern() {
        if (m_buffer.empty()) return;
        const int pixelBytes = m_format == CapturePixelFormat::Bgra32 ? 4 : 3;
        const std::uint8_t baseR = static_cast<std::uint8_t>((m_frameIndex * 13) % 255);
        const std::uint8_t baseG = static_cast<std::uint8_t>((m_frameIndex * 29) % 255);
        const std::uint8_t baseB = static_cast<std::uint8_t>((m_frameIndex * 47) % 255);

        for (int y = 0; y < m_region.height; ++y) {
            std::uint8_t* row = m_buffer.data() + static_cast<std::size_t>(y) * m_stride;
            for (int x = 0; x < m_region.width; ++x) {
                std::uint8_t* px = row + x * pixelBytes;
                px[0] = static_cast<std::uint8_t>((baseB + x * 2 + y) % 256); // B
                px[1] = static_cast<std::uint8_t>((baseG + y * 3) % 256);     // G
                px[2] = static_cast<std::uint8_t>((baseR + (x + y) * 2) % 256); // R
                if (pixelBytes == 4) px[3] = 255;                              // A
            }
        }
        ++m_frameIndex;
    }

    CaptureBackendInfo m_info;
    CapturePixelFormat m_format{CapturePixelFormat::Bgr24};
    CaptureRegion m_region;
    int m_stride = 0;
    int m_frameIndex = 0;
    std::vector<std::uint8_t> m_buffer;
};

static CaptureBackendFactory s_testBackendFactory = nullptr;

bool hasAttachedDxgiOutput() {
    ComPtr<IDXGIFactory1> factory;
    if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory)))) return false;
    for (UINT adapterIndex = 0; ; ++adapterIndex) {
        ComPtr<IDXGIAdapter1> adapter;
        const HRESULT adapterResult = factory->EnumAdapters1(adapterIndex, &adapter);
        if (adapterResult == DXGI_ERROR_NOT_FOUND) break;
        if (FAILED(adapterResult) || !adapter) continue;
        for (UINT outputIndex = 0; ; ++outputIndex) {
            ComPtr<IDXGIOutput> output;
            const HRESULT outputResult = adapter->EnumOutputs(outputIndex, &output);
            if (outputResult == DXGI_ERROR_NOT_FOUND) break;
            if (FAILED(outputResult) || !output) continue;
            DXGI_OUTPUT_DESC desc{};
            if (SUCCEEDED(output->GetDesc(&desc)) && desc.AttachedToDesktop) return true;
        }
    }
    return false;
}

}  // namespace

std::vector<CaptureBackendInfo> captureBackendCapabilities() {
    const bool dxgiAvailable = hasAttachedDxgiOutput();
    return {
        {"dxgi-desktop-duplication", "DXGI Desktop Duplication", dxgiAvailable, true,
         dxgiAvailable ? "" : "no attached DXGI output"},
        {"gdi-bitblt", "GDI BitBlt", true, false, {}}
    };
}

std::unique_ptr<ICaptureBackend> createMemoryCaptureBackend(CapturePixelFormat format) {
    return std::make_unique<MemoryCaptureBackend>(format);
}

void setCaptureBackendFactoryForTesting(CaptureBackendFactory factory) {
    s_testBackendFactory = std::move(factory);
}

bool isDesktopTemporarilyInaccessible() noexcept {
    HDESK inputDesk = OpenInputDesktop(0, FALSE, DESKTOP_READOBJECTS);
    if (!inputDesk) {
        return true;
    }
    CloseDesktop(inputDesk);
    return false;
}

std::unique_ptr<ICaptureBackend> createCaptureBackend() {
    if (s_testBackendFactory) {
        auto custom = s_testBackendFactory();
        if (custom) return custom;
    }
    return std::make_unique<AutomaticCaptureBackend>();
}

float halfFloatToFloat(std::uint16_t bits) noexcept {
    const std::uint32_t sign = (static_cast<std::uint32_t>(bits) & 0x8000u) << 16u;
    const std::uint32_t exp = (static_cast<std::uint32_t>(bits) >> 10u) & 0x1Fu;
    const std::uint32_t mant = static_cast<std::uint32_t>(bits) & 0x03FFu;

    std::uint32_t f32Bits = 0u;
    if (exp == 0u) {
        if (mant == 0u) {
            f32Bits = sign;
        } else {
            // Subnormal half-float: normalize mantissa into IEEE-754 float32
            std::uint32_t m = mant;
            int e = -14;
            while ((m & 0x0400u) == 0u) {
                m <<= 1u;
                --e;
            }
            m &= 0x03FFu;
            const std::uint32_t fExp = static_cast<std::uint32_t>(e + 127) << 23u;
            f32Bits = sign | fExp | (m << 13u);
        }
    } else if (exp == 31u) {
        // NaN or Inf: sanitize to finite display-safe range
        if (mant != 0u || sign != 0u) {
            return 0.0f;
        }
        return 65504.0f;
    } else {
        f32Bits = sign | ((exp + 112u) << 23u) | (mant << 13u);
    }

    float out = 0.0f;
    std::memcpy(&out, &f32Bits, sizeof(out));
    return out;
}

void toneMapScRgbFp16RowToBgra8(
    const std::uint16_t* srcRgba16f,
    std::uint8_t* dstBgra8,
    int pixelCount,
    float sdrWhiteNits,
    bool hasHdrHighlights) noexcept {
    if (!srcRgba16f || !dstBgra8 || pixelCount <= 0) {
        return;
    }
    const float safeNits = (sdrWhiteNits >= 40.0f && sdrWhiteNits <= 2000.0f) ? sdrWhiteNits : kDefaultSdrWhiteNits;
    const float invSdrScale = kScRgbReferenceWhiteNits / safeNits;
    const auto& fp16Lut = fp16DecodeLut();
    const auto& srgbLut = linearToSrgbLut();

    for (int i = 0; i < pixelCount; ++i) {
        const std::uint16_t* sp = srcRgba16f + static_cast<std::size_t>(i) * 4u;
        float r = fp16Lut[sp[0]] * invSdrScale;
        float g = fp16Lut[sp[1]] * invSdrScale;
        float b = fp16Lut[sp[2]] * invSdrScale;

        // Wide-gamut scRGB (BT.2020 / P3) may contain negative sRGB components;
        // desaturate smoothly toward Rec.709 luminance to prevent harsh hue clipping.
        const float minC = (std::min)({r, g, b});
        if (minC < 0.0f) {
            const float luma = (std::max)(0.0f, 0.2126f * r + 0.7152f * g + 0.0722f * b);
            if (luma <= 0.0f) {
                r = g = b = 0.0f;
            } else {
                const float denom = luma - minC;
                const float t = (denom > 1e-6f) ? (luma / denom) : 0.0f;
                r = luma + (r - luma) * t;
                g = luma + (g - luma) * t;
                b = luma + (b - luma) * t;
            }
        }

        if (hasHdrHighlights) {
            r = applyFilmicShoulder(r);
            g = applyFilmicShoulder(g);
            b = applyFilmicShoulder(b);
        }

        std::uint8_t* dp = dstBgra8 + static_cast<std::size_t>(i) * 4u;
        dp[0] = encodeLinearToSrgb8(b, srgbLut);
        dp[1] = encodeLinearToSrgb8(g, srgbLut);
        dp[2] = encodeLinearToSrgb8(r, srgbLut);
        dp[3] = 0xFFu;
    }
}

std::vector<HdrDisplayInfo> enumerateHdrDisplays() {
    std::vector<HdrDisplayInfo> result;
    ComPtr<IDXGIFactory1> factory;
    if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory))) || !factory) {
        return result;
    }
    for (UINT adapterIndex = 0; ; ++adapterIndex) {
        ComPtr<IDXGIAdapter1> adapter;
        const HRESULT ar = factory->EnumAdapters1(adapterIndex, &adapter);
        if (ar == DXGI_ERROR_NOT_FOUND) break;
        if (FAILED(ar) || !adapter) continue;
        for (UINT outputIndex = 0; ; ++outputIndex) {
            ComPtr<IDXGIOutput> output;
            const HRESULT orHr = adapter->EnumOutputs(outputIndex, &output);
            if (orHr == DXGI_ERROR_NOT_FOUND) break;
            if (FAILED(orHr) || !output) continue;
            ComPtr<IDXGIOutput6> output6;
            if (FAILED(output.As(&output6)) || !output6) continue;
            DXGI_OUTPUT_DESC1 desc1{};
            if (FAILED(output6->GetDesc1(&desc1)) || !desc1.AttachedToDesktop) continue;
            if (!isHdrColorSpace(desc1.ColorSpace)) continue;

            HdrDisplayInfo info{};
            info.deviceName = desc1.DeviceName;
            info.desktopRect = desc1.DesktopCoordinates;
            info.sdrWhiteNits = queryDisplaySdrWhiteNits(desc1.DeviceName);
            info.isHdr = true;
            result.push_back(std::move(info));
        }
    }
    return result;
}

bool captureHdrDisplaysIntoVirtualBgra(
    std::uint8_t* dstBgra,
    int dstWidth,
    int dstHeight,
    int dstStride,
    int virtualOriginX,
    int virtualOriginY,
    std::uint32_t acquireTimeoutMs) {
    if (!dstBgra || dstWidth <= 0 || dstHeight <= 0 || dstStride < dstWidth * 4) {
        return false;
    }

    // Fast path: 0 overhead on SDR-only desktops (no D3D11 device created)
    const auto hdrDisplays = enumerateHdrDisplays();
    if (hdrDisplays.empty()) {
        return false;
    }

    ComPtr<IDXGIFactory1> factory;
    if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory))) || !factory) {
        return false;
    }

    const RECT dstVirtualRect{
        virtualOriginX, virtualOriginY,
        virtualOriginX + dstWidth, virtualOriginY + dstHeight
    };
    bool capturedAny = false;

    for (UINT adapterIndex = 0; ; ++adapterIndex) {
        ComPtr<IDXGIAdapter1> adapter;
        const HRESULT ar = factory->EnumAdapters1(adapterIndex, &adapter);
        if (ar == DXGI_ERROR_NOT_FOUND) break;
        if (FAILED(ar) || !adapter) continue;

        ComPtr<ID3D11Device> device;
        ComPtr<ID3D11DeviceContext> context;

        for (UINT outputIndex = 0; ; ++outputIndex) {
            ComPtr<IDXGIOutput> output;
            const HRESULT orHr = adapter->EnumOutputs(outputIndex, &output);
            if (orHr == DXGI_ERROR_NOT_FOUND) break;
            if (FAILED(orHr) || !output) continue;

            ComPtr<IDXGIOutput6> output6;
            if (FAILED(output.As(&output6)) || !output6) continue;
            DXGI_OUTPUT_DESC1 desc1{};
            if (FAILED(output6->GetDesc1(&desc1)) || !desc1.AttachedToDesktop) continue;
            if (!isHdrColorSpace(desc1.ColorSpace)) continue;
            if (desc1.Rotation != DXGI_MODE_ROTATION_IDENTITY &&
                desc1.Rotation != DXGI_MODE_ROTATION_UNSPECIFIED) {
                continue;
            }

            RECT inter{};
            if (!IntersectRect(&inter, &desc1.DesktopCoordinates, &dstVirtualRect) ||
                inter.right <= inter.left || inter.bottom <= inter.top) {
                continue;
            }

            float sdrWhiteNits = kDefaultSdrWhiteNits;
            for (const auto& info : hdrDisplays) {
                if (_wcsicmp(info.deviceName.c_str(), desc1.DeviceName) == 0) {
                    sdrWhiteNits = info.sdrWhiteNits;
                    break;
                }
            }

            if (!device) {
                if (FAILED(createDevice(adapter.Get(), device, context)) || !device || !context) {
                    break;
                }
            }

            ComPtr<IDXGIOutput5> output5;
            if (FAILED(output.As(&output5)) || !output5) continue;

            // DXGI recommends advertising BGRA8 alongside other scan-out formats.
            // Only an actual FP16 texture may replace the existing GDI pixels below.
            constexpr DXGI_FORMAT kHdrFormats[] = {
                DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_B8G8R8A8_UNORM
            };
            ComPtr<IDXGIOutputDuplication> dupl;
            const HRESULT hrDupl = output5->DuplicateOutput1(
                device.Get(), 0u, ARRAYSIZE(kHdrFormats), kHdrFormats, &dupl);
            if (FAILED(hrDupl) || !dupl) {
                LOG_WARN("captureHdrDisplaysIntoVirtualBgra: DuplicateOutput1(FP16) failed: hr={}", hresultText(hrDupl));
                continue;
            }

            const auto deadline = std::chrono::steady_clock::now() +
                std::chrono::milliseconds(std::clamp<std::uint32_t>(acquireTimeoutMs, 20u, 500u));
            ComPtr<ID3D11Texture2D> desktopTexture;
            bool frameAcquired = false;

            while (true) {
                const auto now = std::chrono::steady_clock::now();
                const auto remMs = std::chrono::duration_cast<std::chrono::milliseconds>(deadline - now).count();
                if (remMs <= 0) break;

                DXGI_OUTDUPL_FRAME_INFO frameInfo{};
                ComPtr<IDXGIResource> desktopResource;
                const HRESULT hrAcq = dupl->AcquireNextFrame(
                    static_cast<UINT>(remMs), &frameInfo, &desktopResource);
                if (hrAcq == DXGI_ERROR_WAIT_TIMEOUT) {
                    break;
                }
                if (FAILED(hrAcq)) {
                    break;
                }
                if (frameInfo.LastPresentTime.QuadPart == 0) {
                    dupl->ReleaseFrame();
                    continue;
                }
                if (SUCCEEDED(desktopResource.As(&desktopTexture)) && desktopTexture) {
                    frameAcquired = true;
                } else {
                    dupl->ReleaseFrame();
                }
                break;
            }

            if (!frameAcquired || !desktopTexture) {
                continue;
            }

            D3D11_TEXTURE2D_DESC td{};
            desktopTexture->GetDesc(&td);
            const UINT srcLeft = static_cast<UINT>(inter.left - desc1.DesktopCoordinates.left);
            const UINT srcTop = static_cast<UINT>(inter.top - desc1.DesktopCoordinates.top);
            const UINT copyW = static_cast<UINT>(inter.right - inter.left);
            const UINT copyH = static_cast<UINT>(inter.bottom - inter.top);

            if (td.Format == DXGI_FORMAT_R16G16B16A16_FLOAT &&
                srcLeft + copyW <= td.Width && srcTop + copyH <= td.Height) {
                D3D11_TEXTURE2D_DESC stDesc{};
                stDesc.Width = copyW;
                stDesc.Height = copyH;
                stDesc.MipLevels = 1;
                stDesc.ArraySize = 1;
                stDesc.Format = DXGI_FORMAT_R16G16B16A16_FLOAT;
                stDesc.SampleDesc.Count = 1;
                stDesc.Usage = D3D11_USAGE_STAGING;
                stDesc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;

                ComPtr<ID3D11Texture2D> staging;
                if (SUCCEEDED(device->CreateTexture2D(&stDesc, nullptr, &staging)) && staging) {
                    const D3D11_BOX srcBox{ srcLeft, srcTop, 0u, srcLeft + copyW, srcTop + copyH, 1u };
                    context->CopySubresourceRegion(staging.Get(), 0u, 0u, 0u, 0u, desktopTexture.Get(), 0u, &srcBox);
                    dupl->ReleaseFrame();
                    frameAcquired = false;

                    D3D11_MAPPED_SUBRESOURCE mapped{};
                    if (SUCCEEDED(context->Map(staging.Get(), 0u, D3D11_MAP_READ, 0u, &mapped)) && mapped.pData) {
                        const bool hasHighlights = detectHdrHighlightsInFp16Surface(
                            static_cast<const std::uint8_t*>(mapped.pData),
                            static_cast<int>(mapped.RowPitch),
                            static_cast<int>(copyW),
                            static_cast<int>(copyH),
                            sdrWhiteNits);
                        const int dstX = inter.left - virtualOriginX;
                        const int dstY = inter.top - virtualOriginY;
                        const auto* srcBase = static_cast<const std::uint8_t*>(mapped.pData);
                        for (UINT row = 0; row < copyH; ++row) {
                            const auto* srcRow = reinterpret_cast<const std::uint16_t*>(
                                srcBase + static_cast<std::size_t>(row) * static_cast<std::size_t>(mapped.RowPitch));
                            auto* dstRow = dstBgra +
                                static_cast<std::size_t>(dstY + static_cast<int>(row)) * static_cast<std::size_t>(dstStride) +
                                static_cast<std::size_t>(dstX) * 4u;
                            toneMapScRgbFp16RowToBgra8(
                                srcRow, dstRow, static_cast<int>(copyW), sdrWhiteNits, hasHighlights);
                        }
                        context->Unmap(staging.Get(), 0u);
                        capturedAny = true;
                        LOG_INFO("captureHdrDisplaysIntoVirtualBgra: composited HDR monitor {}x{} (sdrWhiteNits={:.1f}, highlights={})",
                                 copyW, copyH, sdrWhiteNits, hasHighlights ? 1 : 0);
                    }
                }
            }

            if (frameAcquired) {
                dupl->ReleaseFrame();
            }
        }

        if (device || context) {
            tools3000::core::gpu::trimD3D11DeviceResources(device.Get(), context.Get());
        }
    }

    return capturedAny;
}

}  // namespace tools3000::capture
