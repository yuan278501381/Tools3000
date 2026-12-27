// ─────────────────────────────────────────────────────────────────────────────
// MfD3d11Encoder.cpp — Windows 原生 D3D11 + Media Foundation 真实 GPU 硬件编码实现
//
// 技术要点：
//   1. 动态加载 mfplat.dll / mfreadwrite.dll（LOAD_LIBRARY_SEARCH_SYSTEM32），缺失
//      Media Feature Pack 的精简系统绝不触发延迟加载崩溃；
//   2. 显式调用 MFTEnumEx(..., MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER)
//      并结合 IMFSinkWriterEx::GetTransformForStream 对实例化后的视频编码器执行
//      二次属性审计，100% 杜绝静默回退微软软件 MFT 伪报硬编；
//   3. 通过 MFCreateFile + MFCreateSinkWriterFromURL(L"output.mp4", byteStream, ...)
//      完美兼容 .partial 原子临时文件路径；
//   4. 优先使用 ID3D11VideoProcessor 将 BGRA32 在 GPU 侧直接转换为 NV12 并通过
//      环形纹理池零拷贝送入硬件 MFT，驱动不支持 VideoProcessor 时自动回退快速 BT.709
//      CPU 色彩转换（编码器仍严格保持硬件 MFT）。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381) & Tools3000 contributors. GPL-3.0 License.
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/recorder/MfD3d11Encoder.h"
#include "capture/recorder/RecordEncoderPolicy.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

extern "C" {
#include <libavcodec/avcodec.h>
}

#include <windows.h>
#include <codecapi.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <mfapi.h>
#include <mferror.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <wrl/client.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <cstring>
#include <format>
#include <limits>
#include <mutex>

namespace tools3000::capture {

namespace {

using Microsoft::WRL::ComPtr;

constexpr int kMinVideoDim = 16;
constexpr int kMaxVideoDim = 8192;
constexpr int kMinFps = 1;
constexpr int kMaxFps = 240;
constexpr int64_t kMinBitrateBps = 200'000;
constexpr int64_t kMaxBitrateBps = 120'000'000;
constexpr int64_t kHnsPerSecond = 10'000'000LL;
constexpr size_t kNv12PoolSize = 6;
constexpr UINT32 kAacBitrateBytesPerSec = 24000; // 192 kbps

std::string hrToHex(HRESULT hr) {
    return std::format("0x{:08X}", static_cast<unsigned long>(hr));
}

std::string toLowerAscii(std::string_view sv) {
    std::string out;
    out.reserve(sv.size());
    for (unsigned char ch : sv) {
        out.push_back(static_cast<char>(std::tolower(ch)));
    }
    return out;
}

const char* gpuVendorSlug(uint32_t vendorId) noexcept {
    switch (vendorId) {
        case static_cast<uint32_t>(GpuVendor::Nvidia): return "nvidia";
        case static_cast<uint32_t>(GpuVendor::Amd):    return "amd";
        case static_cast<uint32_t>(GpuVendor::Intel):  return "intel";
        default:                                       return "unknown";
    }
}

/// 动态解析 mfplat.dll 与 mfreadwrite.dll 导出函数，杜绝缺失系统媒体包时崩溃
struct MfDynamicApi {
    using PfnMFStartup = HRESULT(WINAPI*)(ULONG, DWORD);
    using PfnMFShutdown = HRESULT(WINAPI*)();
    using PfnMFTEnumEx = HRESULT(WINAPI*)(
        GUID, UINT32, const MFT_REGISTER_TYPE_INFO*, const MFT_REGISTER_TYPE_INFO*,
        IMFActivate***, UINT32*);
    using PfnMFCreateAttributes = HRESULT(WINAPI*)(IMFAttributes**, UINT32);
    using PfnMFCreateMediaType = HRESULT(WINAPI*)(IMFMediaType**);
    using PfnMFCreateSample = HRESULT(WINAPI*)(IMFSample**);
    using PfnMFCreateMemoryBuffer = HRESULT(WINAPI*)(DWORD, IMFMediaBuffer**);
    using PfnMFCreateDXGISurfaceBuffer = HRESULT(WINAPI*)(REFIID, IUnknown*, UINT, BOOL, IMFMediaBuffer**);
    using PfnMFCreateDXGIDeviceManager = HRESULT(WINAPI*)(UINT*, IMFDXGIDeviceManager**);
    using PfnMFCreateFile = HRESULT(WINAPI*)(
        MF_FILE_ACCESSMODE, MF_FILE_OPENMODE, MF_FILE_FLAGS, LPCWSTR, IMFByteStream**);
    using PfnMFCreateSinkWriterFromURL = HRESULT(WINAPI*)(
        LPCWSTR, IMFByteStream*, IMFAttributes*, IMFSinkWriter**);

    HMODULE mfplat = nullptr;
    HMODULE mfreadwrite = nullptr;
    PfnMFStartup pMFStartup = nullptr;
    PfnMFShutdown pMFShutdown = nullptr;
    PfnMFTEnumEx pMFTEnumEx = nullptr;
    PfnMFCreateAttributes pMFCreateAttributes = nullptr;
    PfnMFCreateMediaType pMFCreateMediaType = nullptr;
    PfnMFCreateSample pMFCreateSample = nullptr;
    PfnMFCreateMemoryBuffer pMFCreateMemoryBuffer = nullptr;
    PfnMFCreateDXGISurfaceBuffer pMFCreateDXGISurfaceBuffer = nullptr;
    PfnMFCreateDXGIDeviceManager pMFCreateDXGIDeviceManager = nullptr;
    PfnMFCreateFile pMFCreateFile = nullptr;
    PfnMFCreateSinkWriterFromURL pMFCreateSinkWriterFromURL = nullptr;
    bool loaded = false;

    static const MfDynamicApi& get() noexcept {
        static MfDynamicApi api;
        static std::once_flag once;
        std::call_once(once, []() {
            auto loadSysDll = [](const wchar_t* name) -> HMODULE {
                HMODULE mod = LoadLibraryExW(name, nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
                if (!mod) {
                    mod = LoadLibraryW(name);
                }
                return mod;
            };
            api.mfplat = loadSysDll(L"mfplat.dll");
            api.mfreadwrite = loadSysDll(L"mfreadwrite.dll");
            if (!api.mfplat || !api.mfreadwrite) {
                return;
            }
            api.pMFStartup = reinterpret_cast<PfnMFStartup>(GetProcAddress(api.mfplat, "MFStartup"));
            api.pMFShutdown = reinterpret_cast<PfnMFShutdown>(GetProcAddress(api.mfplat, "MFShutdown"));
            api.pMFTEnumEx = reinterpret_cast<PfnMFTEnumEx>(GetProcAddress(api.mfplat, "MFTEnumEx"));
            api.pMFCreateAttributes = reinterpret_cast<PfnMFCreateAttributes>(
                GetProcAddress(api.mfplat, "MFCreateAttributes"));
            api.pMFCreateMediaType = reinterpret_cast<PfnMFCreateMediaType>(
                GetProcAddress(api.mfplat, "MFCreateMediaType"));
            api.pMFCreateSample = reinterpret_cast<PfnMFCreateSample>(
                GetProcAddress(api.mfplat, "MFCreateSample"));
            api.pMFCreateMemoryBuffer = reinterpret_cast<PfnMFCreateMemoryBuffer>(
                GetProcAddress(api.mfplat, "MFCreateMemoryBuffer"));
            api.pMFCreateDXGISurfaceBuffer = reinterpret_cast<PfnMFCreateDXGISurfaceBuffer>(
                GetProcAddress(api.mfplat, "MFCreateDXGISurfaceBuffer"));
            api.pMFCreateDXGIDeviceManager = reinterpret_cast<PfnMFCreateDXGIDeviceManager>(
                GetProcAddress(api.mfplat, "MFCreateDXGIDeviceManager"));
            api.pMFCreateFile = reinterpret_cast<PfnMFCreateFile>(
                GetProcAddress(api.mfplat, "MFCreateFile"));
            api.pMFCreateSinkWriterFromURL = reinterpret_cast<PfnMFCreateSinkWriterFromURL>(
                GetProcAddress(api.mfreadwrite, "MFCreateSinkWriterFromURL"));

            api.loaded = api.pMFStartup && api.pMFShutdown && api.pMFTEnumEx &&
                         api.pMFCreateAttributes && api.pMFCreateMediaType &&
                         api.pMFCreateSample && api.pMFCreateMemoryBuffer &&
                         api.pMFCreateDXGISurfaceBuffer && api.pMFCreateDXGIDeviceManager &&
                         api.pMFCreateFile && api.pMFCreateSinkWriterFromURL;
        });
        return api;
    }
};

/// 线程安全 RAII COM + Media Foundation 生命周期守卫（兼容已初始化 STA 线程）
class ScopedComAndMfSession {
public:
    ScopedComAndMfSession() = default;
    ~ScopedComAndMfSession() { shutdown(); }

    ScopedComAndMfSession(const ScopedComAndMfSession&) = delete;
    ScopedComAndMfSession& operator=(const ScopedComAndMfSession&) = delete;

    bool start(std::string& outError) noexcept {
        const auto& api = MfDynamicApi::get();
        if (!api.loaded) {
            outError = "mf_runtime_dll_unavailable";
            return false;
        }
        const HRESULT hrCom = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
        if (hrCom == S_OK || hrCom == S_FALSE) {
            m_comOwned = true;
        } else if (hrCom != RPC_E_CHANGED_MODE) {
            outError = "co_initialize_failed:" + hrToHex(hrCom);
            return false;
        }
        HRESULT hrMf = api.pMFStartup(MF_VERSION, MFSTARTUP_LITE);
        if (FAILED(hrMf)) {
            hrMf = api.pMFStartup(MF_VERSION, MFSTARTUP_FULL);
        }
        if (FAILED(hrMf)) {
            if (m_comOwned) {
                CoUninitialize();
                m_comOwned = false;
            }
            outError = "mf_startup_failed:" + hrToHex(hrMf);
            return false;
        }
        m_mfOwned = true;
        return true;
    }

    void shutdown() noexcept {
        if (m_mfOwned) {
            const auto& api = MfDynamicApi::get();
            if (api.pMFShutdown) {
                (void)api.pMFShutdown();
            }
            m_mfOwned = false;
        }
        if (m_comOwned) {
            CoUninitialize();
            m_comOwned = false;
        }
    }

private:
    bool m_comOwned = false;
    bool m_mfOwned = false;
};

std::string readMfAllocatedString(IMFAttributes* attrs, const GUID& key) {
    if (!attrs) return {};
    LPWSTR raw = nullptr;
    UINT32 len = 0;
    if (FAILED(attrs->GetAllocatedString(key, &raw, &len)) || !raw) {
        return {};
    }
    const std::wstring ws(raw, len);
    CoTaskMemFree(raw);
    return tools3000::core::WinUtils::wstringToUtf8(ws);
}

bool pickPrimaryHardwareAdapter(
    ComPtr<IDXGIAdapter1>& outAdapter,
    uint32_t& outVendorId,
    uint32_t& outDeviceId,
    std::string& outName,
    std::string& outError,
    std::vector<uint32_t>* outAllVendorIds = nullptr) {
    outAdapter.Reset();
    outVendorId = 0;
    outDeviceId = 0;
    outName.clear();
    if (outAllVendorIds) outAllVendorIds->clear();

    ComPtr<IDXGIFactory1> factory;
    const HRESULT hrFactory = CreateDXGIFactory1(
        __uuidof(IDXGIFactory1),
        reinterpret_cast<void**>(factory.ReleaseAndGetAddressOf()));
    if (FAILED(hrFactory) || !factory) {
        outError = "dxgi_factory_failed:" + hrToHex(hrFactory);
        return false;
    }

    // 扫描全部非软件硬件显卡（兼容双显卡笔记本：优先选具备更大独立显存的独显，同时记录全部在场厂商）
    SIZE_T bestDedicatedVram = 0;
    bool bestIsDiscrete = false;
    for (UINT idx = 0;; ++idx) {
        ComPtr<IDXGIAdapter1> cand;
        const HRESULT er = factory->EnumAdapters1(idx, cand.ReleaseAndGetAddressOf());
        if (er == DXGI_ERROR_NOT_FOUND) break;
        if (FAILED(er) || !cand) continue;

        DXGI_ADAPTER_DESC1 desc{};
        if (FAILED(cand->GetDesc1(&desc))) continue;
        const bool isSoftware =
            ((desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) != 0) || (desc.VendorId == 0x1414u);
        if (isSoftware || desc.VendorId == 0) continue;

        if (outAllVendorIds &&
            std::find(outAllVendorIds->begin(), outAllVendorIds->end(), desc.VendorId) == outAllVendorIds->end()) {
            outAllVendorIds->push_back(desc.VendorId);
        }

        const bool isDiscrete =
            (desc.VendorId == static_cast<UINT>(GpuVendor::Nvidia) ||
             desc.VendorId == static_cast<UINT>(GpuVendor::Amd)) &&
            desc.DedicatedVideoMemory >= (256ULL * 1024ULL * 1024ULL);
        const bool better = !outAdapter ||
            (isDiscrete && !bestIsDiscrete) ||
            (isDiscrete == bestIsDiscrete && desc.DedicatedVideoMemory > bestDedicatedVram);
        if (better) {
            outAdapter = cand;
            outVendorId = desc.VendorId;
            outDeviceId = desc.DeviceId;
            outName = tools3000::core::WinUtils::wstringToUtf8(desc.Description);
            bestDedicatedVram = desc.DedicatedVideoMemory;
            bestIsDiscrete = isDiscrete;
        }
    }

    if (outAdapter) {
        return true;
    }
    outError = "no_hardware_dxgi_adapter";
    return false;
}

std::vector<std::string> enumerateHardwareMftNamesForSubtype(const GUID& outputSubtype) {
    std::vector<std::string> names;
    const auto& api = MfDynamicApi::get();
    if (!api.loaded) return names;

    MFT_REGISTER_TYPE_INFO outType{};
    outType.guidMajorType = MFMediaType_Video;
    outType.guidSubtype = outputSubtype;

    IMFActivate** activates = nullptr;
    UINT32 count = 0;
    const HRESULT hr = api.pMFTEnumEx(
        MFT_CATEGORY_VIDEO_ENCODER,
        MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
        nullptr,
        &outType,
        &activates,
        &count);
    if (FAILED(hr) || !activates || count == 0) {
        if (activates) CoTaskMemFree(activates);
        return names;
    }

    for (UINT32 i = 0; i < count; ++i) {
        if (activates[i]) {
            const std::string friendly = readMfAllocatedString(activates[i], MFT_FRIENDLY_NAME_Attribute);
            const std::string hwUrl = readMfAllocatedString(activates[i], MFT_ENUM_HARDWARE_URL_Attribute);
            if (!isMicrosoftSoftwareVideoMftName(friendly) && (!hwUrl.empty() || !friendly.empty())) {
                const std::string label = !friendly.empty() ? friendly : hwUrl;
                if (std::find(names.begin(), names.end(), label) == names.end()) {
                    names.push_back(label);
                }
            }
            activates[i]->Release();
        }
    }
    CoTaskMemFree(activates);
    return names;
}

/// 快速精确 BT.709 Studio Range (Y: 16..235, UV: 16..240) BGRA32/BGR24 -> NV12 CPU 转换回退
void convertBgrToNv12Bt709(
    const uint8_t* src,
    int width,
    int height,
    int srcStride,
    int bpp,
    uint8_t* dstY,
    int yStride,
    uint8_t* dstUv,
    int uvStride) noexcept {
    // BT.709 Studio 定点系数 (16-bit 缩放):
    // Y  =  ((  47*R + 157*G +  16*B + 128) >> 8) + 16
    // U  =  (( -26*R -  87*G + 112*B + 128) >> 8) + 128
    // V  =  (( 112*R - 102*G -  10*B + 128) >> 8) + 128
    for (int y = 0; y < height; y += 2) {
        const uint8_t* sRow0 = src + static_cast<size_t>(y) * static_cast<size_t>(srcStride);
        const uint8_t* sRow1 = src + static_cast<size_t>(y + 1) * static_cast<size_t>(srcStride);
        uint8_t* dY0 = dstY + static_cast<size_t>(y) * static_cast<size_t>(yStride);
        uint8_t* dY1 = dstY + static_cast<size_t>(y + 1) * static_cast<size_t>(yStride);
        uint8_t* dUv = dstUv + static_cast<size_t>(y / 2) * static_cast<size_t>(uvStride);

        for (int x = 0; x < width; x += 2) {
            const uint8_t* p00 = sRow0 + static_cast<size_t>(x) * static_cast<size_t>(bpp);
            const uint8_t* p01 = p00 + bpp;
            const uint8_t* p10 = sRow1 + static_cast<size_t>(x) * static_cast<size_t>(bpp);
            const uint8_t* p11 = p10 + bpp;

            const int b00 = p00[0], g00 = p00[1], r00 = p00[2];
            const int b01 = p01[0], g01 = p01[1], r01 = p01[2];
            const int b10 = p10[0], g10 = p10[1], r10 = p10[2];
            const int b11 = p11[0], g11 = p11[1], r11 = p11[2];

            dY0[x]     = static_cast<uint8_t>(((47 * r00 + 157 * g00 + 16 * b00 + 128) >> 8) + 16);
            dY0[x + 1] = static_cast<uint8_t>(((47 * r01 + 157 * g01 + 16 * b01 + 128) >> 8) + 16);
            dY1[x]     = static_cast<uint8_t>(((47 * r10 + 157 * g10 + 16 * b10 + 128) >> 8) + 16);
            dY1[x + 1] = static_cast<uint8_t>(((47 * r11 + 157 * g11 + 16 * b11 + 128) >> 8) + 16);

            const int rAvg = (r00 + r01 + r10 + r11 + 2) >> 2;
            const int gAvg = (g00 + g01 + g10 + g11 + 2) >> 2;
            const int bAvg = (b00 + b01 + b10 + b11 + 2) >> 2;

            const int u = ((-26 * rAvg - 87 * gAvg + 112 * bAvg + 128) >> 8) + 128;
            const int v = ((112 * rAvg - 102 * gAvg - 10 * bAvg + 128) >> 8) + 128;
            dUv[x]     = static_cast<uint8_t>(std::clamp(u, 16, 240));
            dUv[x + 1] = static_cast<uint8_t>(std::clamp(v, 16, 240));
        }
    }
}

bool tryCreateD3d11DeviceForAdapter(
    IDXGIAdapter1* adapter,
    ComPtr<ID3D11Device>& outDevice,
    ComPtr<ID3D11DeviceContext>& outContext,
    std::string& outError) {
    static constexpr D3D_FEATURE_LEVEL kLevels[] = {
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
    };
    const UINT flagsWithVideo = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
    D3D_FEATURE_LEVEL chosen{};
    HRESULT hr = D3D11CreateDevice(
        adapter,
        D3D_DRIVER_TYPE_UNKNOWN,
        nullptr,
        flagsWithVideo,
        kLevels,
        static_cast<UINT>(std::size(kLevels)),
        D3D11_SDK_VERSION,
        outDevice.ReleaseAndGetAddressOf(),
        &chosen,
        outContext.ReleaseAndGetAddressOf());
    if (FAILED(hr)) {
        hr = D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            nullptr,
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            kLevels,
            static_cast<UINT>(std::size(kLevels)),
            D3D11_SDK_VERSION,
            outDevice.ReleaseAndGetAddressOf(),
            &chosen,
            outContext.ReleaseAndGetAddressOf());
    }
    if (FAILED(hr) || !outDevice || !outContext) {
        outError = "d3d11_create_device_failed:" + hrToHex(hr);
        return false;
    }
    ComPtr<ID3D10Multithread> mt;
    if (SUCCEEDED(outDevice.As(&mt)) && mt) {
        mt->SetMultithreadProtected(TRUE);
    }
    return true;
}

} // namespace

bool isMicrosoftSoftwareVideoMftName(const std::string& friendlyName) noexcept {
    if (friendlyName.empty()) return false;
    const std::string low = toLowerAscii(friendlyName);
    return low.find("microsoft h264 video encoder") != std::string::npos ||
           low.find("microsoft h.264 video encoder") != std::string::npos ||
           low.find("microsoft h265 video encoder") != std::string::npos ||
           low.find("microsoft hevc video encoder") != std::string::npos ||
           low.find("software") != std::string::npos;
}

MfHardwareEncoderProbeResult probeMfD3d11HardwareEncoders() noexcept {
    MfHardwareEncoderProbeResult res{};
    try {
        ComPtr<IDXGIAdapter1> adapter;
        std::string adapterErr;
        if (pickPrimaryHardwareAdapter(
                adapter, res.adapterVendorId, res.adapterDeviceId, res.adapterName, adapterErr)) {
            ComPtr<ID3D11Device> dev;
            ComPtr<ID3D11DeviceContext> ctx;
            std::string d3dErr;
            if (tryCreateD3d11DeviceForAdapter(adapter.Get(), dev, ctx, d3dErr)) {
                res.d3d11Available = true;
            } else {
                res.detailError = d3dErr;
            }
        } else {
            res.detailError = adapterErr;
        }

        ScopedComAndMfSession mfSession;
        std::string mfErr;
        if (!mfSession.start(mfErr)) {
            if (res.detailError.empty()) res.detailError = mfErr;
            return res;
        }
        res.mfRuntimeAvailable = true;

        res.h264MftNames = enumerateHardwareMftNamesForSubtype(MFVideoFormat_H264);
        res.hevcMftNames = enumerateHardwareMftNamesForSubtype(MFVideoFormat_HEVC);
        res.h264HardwareMftAvailable = res.d3d11Available && !res.h264MftNames.empty();
        res.hevcHardwareMftAvailable = res.d3d11Available && !res.hevcMftNames.empty();
    } catch (...) {
        res.detailError = "mf_probe_unexpected_exception";
    }
    return res;
}

RecordingEncoderCapabilityReport probeRecordingEncoderCapabilities() noexcept {
    RecordingEncoderCapabilityReport report{};
    try {
        const auto mfProbe = probeMfD3d11HardwareEncoders();
        const auto gpuId = detectPrimaryGpuIdentity();
        report.adapterName = mfProbe.adapterName;
        report.adapterVendor = gpuVendorSlug(
            mfProbe.adapterVendorId != 0 ? mfProbe.adapterVendorId : static_cast<uint32_t>(gpuId.vendor));
        report.nativeD3d11H264 = mfProbe.h264HardwareMftAvailable;
        report.nativeD3d11Hevc = mfProbe.hevcHardwareMftAvailable;
        report.nativeMftNames = mfProbe.h264MftNames;
        for (const auto& name : mfProbe.hevcMftNames) {
            if (std::find(report.nativeMftNames.begin(), report.nativeMftNames.end(), name) ==
                report.nativeMftNames.end()) {
                report.nativeMftNames.push_back(name);
            }
        }
        report.blockedCodecs = RecordEncoderProbeCache::instance().getBlockedCodecs(gpuId.envKey);

        auto isBlocked = [&](std::string_view codecName) {
            return std::find(report.blockedCodecs.begin(), report.blockedCodecs.end(), codecName) !=
                   report.blockedCodecs.end();
        };

        // 仅收集当前 FFmpeg DLL 真实编入且与本机任意硬件显卡厂商匹配的独立硬编（兼容双显卡笔记本；绝不把 h264_mf 算作无条件硬编）
        std::vector<uint32_t> allVendorIds;
        {
            ComPtr<IDXGIAdapter1> tmpAdapter;
            uint32_t tmpVid = 0, tmpDid = 0;
            std::string tmpName, tmpErr;
            (void)pickPrimaryHardwareAdapter(tmpAdapter, tmpVid, tmpDid, tmpName, tmpErr, &allVendorIds);
        }
        auto matchesAnyPresentVendor = [&](const char* codecName) -> bool {
            if (allVendorIds.empty()) {
                const GpuVendor fallbackVendor =
                    (mfProbe.adapterVendorId != 0)
                        ? static_cast<GpuVendor>(mfProbe.adapterVendorId)
                        : gpuId.vendor;
                return !isVendorSpecificMismatch(codecName, fallbackVendor);
            }
            for (uint32_t vid : allVendorIds) {
                if (!isVendorSpecificMismatch(codecName, static_cast<GpuVendor>(vid))) {
                    return true;
                }
            }
            return false;
        };
        static constexpr std::array<const char*, 6> kFfmpegDiscreteHw = {
            "h264_nvenc", "h264_amf", "h264_qsv",
            "hevc_nvenc", "hevc_amf", "hevc_qsv",
        };
        for (const char* name : kFfmpegDiscreteHw) {
            if (!matchesAnyPresentVendor(name)) continue;
            if (avcodec_find_encoder_by_name(name) != nullptr) {
                report.ffmpegHardwareCodecs.emplace_back(name);
            }
        }

        static constexpr std::array<const char*, 4> kSoftwareCodecs = {
            "libx264", "libopenh264", "libx265", "libvpx-vp9",
        };
        for (const char* name : kSoftwareCodecs) {
            if (avcodec_find_encoder_by_name(name) != nullptr) {
                report.softwareCodecs.emplace_back(name);
            }
        }

        // 优先选择未被熔断的真实硬件编码通道
        std::string firstFfmpegH264Hw;
        for (const auto& c : report.ffmpegHardwareCodecs) {
            if (c.rfind("h264_", 0) == 0 && !isBlocked(c)) {
                firstFfmpegH264Hw = c;
                break;
            }
        }
        const bool d3d11H264Ready = report.nativeD3d11H264 && !isBlocked(kMfD3d11H264EncoderId);
        const bool d3d11HevcReady = report.nativeD3d11Hevc && !isBlocked(kMfD3d11HevcEncoderId);

        if (!firstFfmpegH264Hw.empty()) {
            report.hardwareAvailable = true;
            report.preferredBackend = firstFfmpegH264Hw;
            if (firstFfmpegH264Hw.find("_nvenc") != std::string::npos) report.preferredLabel = "NVENC";
            else if (firstFfmpegH264Hw.find("_amf") != std::string::npos) report.preferredLabel = "AMF";
            else if (firstFfmpegH264Hw.find("_qsv") != std::string::npos) report.preferredLabel = "QSV";
            else report.preferredLabel = firstFfmpegH264Hw;
        } else if (d3d11H264Ready) {
            report.hardwareAvailable = true;
            report.preferredBackend = kMfD3d11H264EncoderId;
            report.preferredLabel = "D3D11 MF";
        } else if (d3d11HevcReady) {
            report.hardwareAvailable = true;
            report.preferredBackend = kMfD3d11HevcEncoderId;
            report.preferredLabel = "D3D11 MF (HEVC)";
        } else if (!report.ffmpegHardwareCodecs.empty()) {
            // 存在非 H.264 独立硬编且未熔断
            for (const auto& c : report.ffmpegHardwareCodecs) {
                if (!isBlocked(c)) {
                    report.hardwareAvailable = true;
                    report.preferredBackend = c;
                    report.preferredLabel = c;
                    break;
                }
            }
        }

        if (!report.hardwareAvailable) {
            report.preferredBackend = !report.softwareCodecs.empty() ? report.softwareCodecs[0] : "libx264";
            report.preferredLabel = report.preferredBackend;
            report.diagnosticDetail = !mfProbe.detailError.empty()
                ? mfProbe.detailError
                : "no_verified_hardware_encoder_available";
        }
    } catch (...) {
        report.hardwareAvailable = false;
        report.preferredBackend = "libx264";
        report.preferredLabel = "libx264";
        report.diagnosticDetail = "capability_probe_exception";
    }
    return report;
}

// ─────────────────────────────────────────────────────────────────────────────
// MfD3d11Encoder::Impl
// ─────────────────────────────────────────────────────────────────────────────

struct MfD3d11Encoder::Impl {
    ScopedComAndMfSession mfSession;
    Config cfg{};
    bool active = false;
    bool hardwareVerified = false;
    bool audioEnabled = false;
    bool gpuVideoProcessorReady = false;
    UINT resetToken = 0;
    DWORD videoStreamIndex = 0;
    DWORD audioStreamIndex = 0;
    int64_t lastVideoPts = -1;
    int64_t lastAudioPts = -1;

    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<IMFDXGIDeviceManager> dxgiManager;

    // GPU BGRA32 -> NV12 VideoProcessor 资源
    ComPtr<ID3D11VideoDevice> videoDevice;
    ComPtr<ID3D11VideoContext> videoContext;
    ComPtr<ID3D11VideoProcessorEnumerator> vpEnum;
    ComPtr<ID3D11VideoProcessor> videoProcessor;
    ComPtr<ID3D11Texture2D> bgraUploadTex;
    ComPtr<ID3D11VideoProcessorInputView> bgraInputView;
    ComPtr<ID3D11Texture2D> nv12RenderTex;
    ComPtr<ID3D11VideoProcessorOutputView> nv12OutputView;
    std::array<ComPtr<ID3D11Texture2D>, kNv12PoolSize> nv12Pool;

    ComPtr<IMFByteStream> byteStream;
    ComPtr<IMFSinkWriter> sinkWriter;

    std::vector<uint8_t> bgraScratch;
    std::vector<int16_t> pcmScratch;

    bool initGpuVideoProcessor(int width, int height, int fps) {
        if (FAILED(device.As(&videoDevice)) || !videoDevice ||
            FAILED(context.As(&videoContext)) || !videoContext) {
            return false;
        }

        D3D11_VIDEO_PROCESSOR_CONTENT_DESC desc{};
        desc.InputFrameFormat = D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE;
        desc.InputFrameRate.Numerator = static_cast<UINT>(fps);
        desc.InputFrameRate.Denominator = 1;
        desc.InputWidth = static_cast<UINT>(width);
        desc.InputHeight = static_cast<UINT>(height);
        desc.OutputFrameRate.Numerator = static_cast<UINT>(fps);
        desc.OutputFrameRate.Denominator = 1;
        desc.OutputWidth = static_cast<UINT>(width);
        desc.OutputHeight = static_cast<UINT>(height);
        desc.Usage = D3D11_VIDEO_USAGE_OPTIMAL_SPEED;

        if (FAILED(videoDevice->CreateVideoProcessorEnumerator(&desc, vpEnum.ReleaseAndGetAddressOf())) || !vpEnum) {
            return false;
        }

        UINT inSupport = 0;
        UINT outSupport = 0;
        if (FAILED(vpEnum->CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM, &inSupport)) ||
            (inSupport & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT) == 0 ||
            FAILED(vpEnum->CheckVideoProcessorFormat(DXGI_FORMAT_NV12, &outSupport)) ||
            (outSupport & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT) == 0) {
            return false;
        }

        if (FAILED(videoDevice->CreateVideoProcessor(vpEnum.Get(), 0, videoProcessor.ReleaseAndGetAddressOf())) ||
            !videoProcessor) {
            return false;
        }

        // D3D11 CreateVideoProcessorInputView 要求 BGRA 纹理 BindFlags 为 0 或含 RENDER_TARGET，严禁仅设 SRV（否则 Intel/NVIDIA 均返 E_INVALIDARG）
        D3D11_TEXTURE2D_DESC bgraDesc{};
        bgraDesc.Width = static_cast<UINT>(width);
        bgraDesc.Height = static_cast<UINT>(height);
        bgraDesc.MipLevels = 1;
        bgraDesc.ArraySize = 1;
        bgraDesc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        bgraDesc.SampleDesc.Count = 1;
        bgraDesc.Usage = D3D11_USAGE_DEFAULT;
        bgraDesc.BindFlags = 0;
        if (FAILED(device->CreateTexture2D(&bgraDesc, nullptr, bgraUploadTex.ReleaseAndGetAddressOf())) ||
            !bgraUploadTex) {
            return false;
        }

        D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC ivDesc{};
        ivDesc.FourCC = 0;
        ivDesc.ViewDimension = D3D11_VPIV_DIMENSION_TEXTURE2D;
        ivDesc.Texture2D.MipSlice = 0;
        ivDesc.Texture2D.ArraySlice = 0;
        if (FAILED(videoDevice->CreateVideoProcessorInputView(
                bgraUploadTex.Get(), vpEnum.Get(), &ivDesc, bgraInputView.ReleaseAndGetAddressOf())) ||
            !bgraInputView) {
            return false;
        }

        D3D11_TEXTURE2D_DESC nv12Desc{};
        nv12Desc.Width = static_cast<UINT>(width);
        nv12Desc.Height = static_cast<UINT>(height);
        nv12Desc.MipLevels = 1;
        nv12Desc.ArraySize = 1;
        nv12Desc.Format = DXGI_FORMAT_NV12;
        nv12Desc.SampleDesc.Count = 1;
        nv12Desc.Usage = D3D11_USAGE_DEFAULT;
        nv12Desc.BindFlags = D3D11_BIND_RENDER_TARGET;
        if (FAILED(device->CreateTexture2D(&nv12Desc, nullptr, nv12RenderTex.ReleaseAndGetAddressOf())) ||
            !nv12RenderTex) {
            return false;
        }

        D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC ovDesc{};
        ovDesc.ViewDimension = D3D11_VPOV_DIMENSION_TEXTURE2D;
        ovDesc.Texture2D.MipSlice = 0;
        if (FAILED(videoDevice->CreateVideoProcessorOutputView(
                nv12RenderTex.Get(), vpEnum.Get(), &ovDesc, nv12OutputView.ReleaseAndGetAddressOf())) ||
            !nv12OutputView) {
            return false;
        }

        // 环形 NV12 表面池：不挂载 View，使闲置槽 COM 引用计数恒为 1，彻底避免覆盖异步硬件 MFT 正在读取的纹理
        D3D11_TEXTURE2D_DESC poolDesc = nv12Desc;
        poolDesc.BindFlags = 0;
        for (size_t i = 0; i < kNv12PoolSize; ++i) {
            if (FAILED(device->CreateTexture2D(&poolDesc, nullptr, nv12Pool[i].ReleaseAndGetAddressOf())) ||
                !nv12Pool[i]) {
                return false;
            }
        }

        // 配置 BT.709 色彩空间与范围，保障录屏色彩零发灰零偏色
        D3D11_VIDEO_PROCESSOR_COLOR_SPACE inCs{};
        inCs.Usage = 0;
        inCs.RGB_Range = 0; // Full range 0..255 RGB
        inCs.YCbCr_Matrix = 1; // BT.709
        inCs.Nominal_Range = D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_0_255;
        videoContext->VideoProcessorSetStreamColorSpace(videoProcessor.Get(), 0, &inCs);

        D3D11_VIDEO_PROCESSOR_COLOR_SPACE outCs{};
        outCs.Usage = 0;
        outCs.RGB_Range = 0;
        outCs.YCbCr_Matrix = 1; // BT.709
        outCs.Nominal_Range = D3D11_VIDEO_PROCESSOR_NOMINAL_RANGE_16_235;
        videoContext->VideoProcessorSetOutputColorSpace(videoProcessor.Get(), &outCs);
        videoContext->VideoProcessorSetStreamAutoProcessingMode(videoProcessor.Get(), 0, FALSE);

        return true;
    }

    ComPtr<ID3D11Texture2D> acquireFreeNv12Texture() {
        for (auto& slot : nv12Pool) {
            if (!slot) continue;
            slot->AddRef();
            const ULONG refs = slot->Release();
            if (refs <= 1u) {
                return slot;
            }
        }
        // 极端高压下所有槽位均被异步 MFT 持有，临时分配单帧独立 GPU 纹理避免数据竞争
        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = static_cast<UINT>(cfg.width);
        desc.Height = static_cast<UINT>(cfg.height);
        desc.MipLevels = 1;
        desc.ArraySize = 1;
        desc.Format = DXGI_FORMAT_NV12;
        desc.SampleDesc.Count = 1;
        desc.Usage = D3D11_USAGE_DEFAULT;
        desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
        ComPtr<ID3D11Texture2D> tempTex;
        if (SUCCEEDED(device->CreateTexture2D(&desc, nullptr, tempTex.ReleaseAndGetAddressOf()))) {
            return tempTex;
        }
        return nullptr;
    }

    bool createSinkWriterAndVerifyHardware(
        bool tryAudio,
        bool useHighProfile,
        std::string& outMftName,
        std::string& outError) {
        const auto& api = MfDynamicApi::get();
        sinkWriter.Reset();
        byteStream.Reset();
        audioEnabled = false;

        const std::wstring wPath = tools3000::core::WinUtils::utf8ToWstring(cfg.outputPathUtf8);
        HRESULT hr = api.pMFCreateFile(
            MF_ACCESSMODE_WRITE,
            MF_OPENMODE_DELETE_IF_EXIST,
            MF_FILEFLAGS_NONE,
            wPath.c_str(),
            byteStream.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !byteStream) {
            outError = "mf_create_file_failed:" + hrToHex(hr);
            return false;
        }

        ComPtr<IMFAttributes> attrs;
        hr = api.pMFCreateAttributes(attrs.ReleaseAndGetAddressOf(), 8);
        if (FAILED(hr) || !attrs) {
            outError = "mf_create_attributes_failed:" + hrToHex(hr);
            return false;
        }
        (void)attrs->SetUINT32(MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, TRUE);
        (void)attrs->SetUINT32(MF_SINK_WRITER_DISABLE_THROTTLING, TRUE);
        (void)attrs->SetUINT32(MF_LOW_LATENCY, TRUE);
        (void)attrs->SetGUID(MF_TRANSCODE_CONTAINERTYPE, MFTranscodeContainerType_MPEG4);
        if (dxgiManager) {
            (void)attrs->SetUnknown(MF_SINK_WRITER_D3D_MANAGER, dxgiManager.Get());
        }

        // 第 1 参数传虚拟 .mp4 提示容器类型，第 2 参数绑定到真实 .partial 临时文件字节流
        hr = api.pMFCreateSinkWriterFromURL(
            L"output.mp4",
            byteStream.Get(),
            attrs.Get(),
            sinkWriter.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !sinkWriter) {
            outError = "mf_create_sink_writer_failed:" + hrToHex(hr);
            return false;
        }

        // 1. 添加视频输出流 (H.264 / HEVC)
        ComPtr<IMFMediaType> outVideoType;
        hr = api.pMFCreateMediaType(outVideoType.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !outVideoType) {
            outError = "mf_create_video_out_type_failed:" + hrToHex(hr);
            return false;
        }
        const GUID videoSubtype = (cfg.codec == MfVideoCodec::Hevc) ? MFVideoFormat_HEVC : MFVideoFormat_H264;
        const UINT32 clampedBitrate = static_cast<UINT32>(
            std::clamp<int64_t>(cfg.bitrateBps, kMinBitrateBps, kMaxBitrateBps));
        (void)outVideoType->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
        (void)outVideoType->SetGUID(MF_MT_SUBTYPE, videoSubtype);
        (void)outVideoType->SetUINT32(MF_MT_AVG_BITRATE, clampedBitrate);
        (void)outVideoType->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive);
        (void)MFSetAttributeSize(outVideoType.Get(), MF_MT_FRAME_SIZE, static_cast<UINT32>(cfg.width), static_cast<UINT32>(cfg.height));
        (void)MFSetAttributeRatio(outVideoType.Get(), MF_MT_FRAME_RATE, static_cast<UINT32>(cfg.fps), 1);
        (void)MFSetAttributeRatio(outVideoType.Get(), MF_MT_PIXEL_ASPECT_RATIO, 1, 1);
        (void)outVideoType->SetUINT32(MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709);
        (void)outVideoType->SetUINT32(MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709);
        (void)outVideoType->SetUINT32(MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709);
        (void)outVideoType->SetUINT32(MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235);
        if (cfg.codec == MfVideoCodec::H264) {
            (void)outVideoType->SetUINT32(
                MF_MT_MPEG2_PROFILE,
                useHighProfile ? eAVEncH264VProfile_High : eAVEncH264VProfile_Main);
        }

        hr = sinkWriter->AddStream(outVideoType.Get(), &videoStreamIndex);
        if (FAILED(hr)) {
            outError = "mf_add_video_stream_failed:" + hrToHex(hr);
            return false;
        }

        // 2. 配置视频输入流 (NV12)
        ComPtr<IMFMediaType> inVideoType;
        hr = api.pMFCreateMediaType(inVideoType.ReleaseAndGetAddressOf());
        if (FAILED(hr) || !inVideoType) {
            outError = "mf_create_video_in_type_failed:" + hrToHex(hr);
            return false;
        }
        (void)inVideoType->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video);
        (void)inVideoType->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_NV12);
        (void)inVideoType->SetUINT32(MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive);
        (void)MFSetAttributeSize(inVideoType.Get(), MF_MT_FRAME_SIZE, static_cast<UINT32>(cfg.width), static_cast<UINT32>(cfg.height));
        (void)MFSetAttributeRatio(inVideoType.Get(), MF_MT_FRAME_RATE, static_cast<UINT32>(cfg.fps), 1);
        (void)MFSetAttributeRatio(inVideoType.Get(), MF_MT_PIXEL_ASPECT_RATIO, 1, 1);
        (void)inVideoType->SetUINT32(MF_MT_DEFAULT_STRIDE, static_cast<UINT32>(cfg.width));
        (void)inVideoType->SetUINT32(MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709);
        (void)inVideoType->SetUINT32(MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709);
        (void)inVideoType->SetUINT32(MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709);
        (void)inVideoType->SetUINT32(MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235);

        ComPtr<IMFAttributes> encParams;
        if (SUCCEEDED(api.pMFCreateAttributes(encParams.ReleaseAndGetAddressOf(), 4)) && encParams) {
            (void)encParams->SetUINT32(CODECAPI_AVEncCommonRateControlMode, eAVEncCommonRateControlMode_UnconstrainedVBR);
            (void)encParams->SetUINT32(CODECAPI_AVEncCommonMeanBitRate, clampedBitrate);
            (void)encParams->SetUINT32(CODECAPI_AVEncMPVGOPSize, static_cast<UINT32>(cfg.fps * 2));
            (void)encParams->SetUINT32(CODECAPI_AVLowLatencyMode, TRUE);
        }

        hr = sinkWriter->SetInputMediaType(videoStreamIndex, inVideoType.Get(), encParams.Get());
        if (FAILED(hr)) {
            // 部分硬件驱动不接受可选 CodecAPI 属性，去掉 encParams 重试一次
            hr = sinkWriter->SetInputMediaType(videoStreamIndex, inVideoType.Get(), nullptr);
        }
        if (FAILED(hr)) {
            outError = "mf_set_video_input_type_failed:" + hrToHex(hr);
            return false;
        }

        // 3. 可选添加 AAC 48kHz 立体声音轨
        if (tryAudio) {
            ComPtr<IMFMediaType> outAudioType;
            ComPtr<IMFMediaType> inAudioType;
            if (SUCCEEDED(api.pMFCreateMediaType(outAudioType.ReleaseAndGetAddressOf())) &&
                SUCCEEDED(api.pMFCreateMediaType(inAudioType.ReleaseAndGetAddressOf())) &&
                outAudioType && inAudioType) {
                (void)outAudioType->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Audio);
                (void)outAudioType->SetGUID(MF_MT_SUBTYPE, MFAudioFormat_AAC);
                (void)outAudioType->SetUINT32(MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
                (void)outAudioType->SetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND, static_cast<UINT32>(cfg.audioSampleRate));
                (void)outAudioType->SetUINT32(MF_MT_AUDIO_NUM_CHANNELS, static_cast<UINT32>(cfg.audioChannels));
                (void)outAudioType->SetUINT32(MF_MT_AUDIO_AVG_BYTES_PER_SECOND, kAacBitrateBytesPerSec);
                (void)outAudioType->SetUINT32(MF_MT_AAC_PAYLOAD_TYPE, 0);
                (void)outAudioType->SetUINT32(MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29);

                const UINT32 blockAlign = static_cast<UINT32>(cfg.audioChannels) * 2u;
                (void)inAudioType->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Audio);
                (void)inAudioType->SetGUID(MF_MT_SUBTYPE, MFAudioFormat_PCM);
                (void)inAudioType->SetUINT32(MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
                (void)inAudioType->SetUINT32(MF_MT_AUDIO_SAMPLES_PER_SECOND, static_cast<UINT32>(cfg.audioSampleRate));
                (void)inAudioType->SetUINT32(MF_MT_AUDIO_NUM_CHANNELS, static_cast<UINT32>(cfg.audioChannels));
                (void)inAudioType->SetUINT32(MF_MT_AUDIO_BLOCK_ALIGNMENT, blockAlign);
                (void)inAudioType->SetUINT32(
                    MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                    static_cast<UINT32>(cfg.audioSampleRate) * blockAlign);
                (void)inAudioType->SetUINT32(MF_MT_ALL_SAMPLES_INDEPENDENT, TRUE);

                if (SUCCEEDED(sinkWriter->AddStream(outAudioType.Get(), &audioStreamIndex))) {
                    if (SUCCEEDED(sinkWriter->SetInputMediaType(audioStreamIndex, inAudioType.Get(), nullptr))) {
                        audioEnabled = true;
                    } else {
                        outError = "mf_set_audio_input_type_failed";
                        return false;
                    }
                }
            }
        }

        // 4. 启动写入并对实际挂载的视频编码 MFT 进行真实硬件核验（严禁静默软件 MFT 伪报硬编！）
        hr = sinkWriter->BeginWriting();
        if (FAILED(hr)) {
            outError = "mf_begin_writing_failed:" + hrToHex(hr);
            return false;
        }

        ComPtr<IMFSinkWriterEx> sinkWriterEx;
        if (FAILED(sinkWriter.As(&sinkWriterEx)) || !sinkWriterEx) {
            outError = "mf_sink_writer_ex_unavailable";
            return false;
        }

        bool foundEncoderMft = false;
        bool verifiedHardware = false;
        for (DWORD transformIdx = 0; transformIdx < 16; ++transformIdx) {
            GUID category{};
            ComPtr<IMFTransform> mft;
            const HRESULT ghr = sinkWriterEx->GetTransformForStream(
                videoStreamIndex, transformIdx, &category, mft.ReleaseAndGetAddressOf());
            if (FAILED(ghr) || !mft) break;
            if (category != MFT_CATEGORY_VIDEO_ENCODER) continue;

            foundEncoderMft = true;
            ComPtr<IMFAttributes> mftAttrs;
            if (SUCCEEDED(mft->GetAttributes(mftAttrs.ReleaseAndGetAddressOf())) && mftAttrs) {
                const std::string friendly = readMfAllocatedString(mftAttrs.Get(), MFT_FRIENDLY_NAME_Attribute);
                const std::string hwUrl = readMfAllocatedString(mftAttrs.Get(), MFT_ENUM_HARDWARE_URL_Attribute);
                UINT32 d3d11Aware = 0;
                UINT32 asyncMft = 0;
                (void)mftAttrs->GetUINT32(MF_SA_D3D11_AWARE, &d3d11Aware);
                (void)mftAttrs->GetUINT32(MF_TRANSFORM_ASYNC, &asyncMft);

                if (!friendly.empty()) {
                    outMftName = friendly;
                }

                if (isMicrosoftSoftwareVideoMftName(friendly)) {
                    outError = "mf_silent_software_fallback_rejected:" + friendly;
                    return false;
                }
                if (!hwUrl.empty() || d3d11Aware != 0 || asyncMft != 0) {
                    verifiedHardware = true;
                }
            }
            break;
        }

        if (!foundEncoderMft || !verifiedHardware) {
            outError = foundEncoderMft
                ? "mf_encoder_not_verified_as_hardware"
                : "mf_encoder_transform_not_found";
            return false;
        }

        return true;
    }

    void closeResources() noexcept {
        active = false;
        hardwareVerified = false;
        audioEnabled = false;
        gpuVideoProcessorReady = false;
        sinkWriter.Reset();
        if (byteStream) {
            (void)byteStream->Flush();
            (void)byteStream->Close();
            byteStream.Reset();
        }
        for (auto& tex : nv12Pool) {
            tex.Reset();
        }
        nv12OutputView.Reset();
        nv12RenderTex.Reset();
        bgraInputView.Reset();
        bgraUploadTex.Reset();
        videoProcessor.Reset();
        vpEnum.Reset();
        videoContext.Reset();
        videoDevice.Reset();
        dxgiManager.Reset();
        context.Reset();
        device.Reset();
        std::vector<uint8_t>{}.swap(bgraScratch);
        std::vector<int16_t>{}.swap(pcmScratch);
        mfSession.shutdown();
    }
};

// ─────────────────────────────────────────────────────────────────────────────
// MfD3d11Encoder 公共方法实现
// ─────────────────────────────────────────────────────────────────────────────

MfD3d11Encoder::MfD3d11Encoder() = default;

MfD3d11Encoder::~MfD3d11Encoder() {
    abortAndClose();
}

bool MfD3d11Encoder::validateConfig(const Config& cfg, std::string& outError) noexcept {
    if (cfg.width < kMinVideoDim || cfg.height < kMinVideoDim ||
        cfg.width > kMaxVideoDim || cfg.height > kMaxVideoDim) {
        outError = "invalid_video_dimensions";
        return false;
    }
    if ((cfg.width & 1) != 0 || (cfg.height & 1) != 0) {
        outError = "odd_video_dimensions_unsupported";
        return false;
    }
    if (cfg.fps < kMinFps || cfg.fps > kMaxFps) {
        outError = "invalid_fps";
        return false;
    }
    if (cfg.bitrateBps < kMinBitrateBps) {
        outError = "invalid_bitrate";
        return false;
    }
    if (cfg.outputPathUtf8.empty()) {
        outError = "empty_output_path";
        return false;
    }
    if (cfg.enableAudio) {
        if (cfg.audioSampleRate != 44100 && cfg.audioSampleRate != 48000) {
            outError = "unsupported_audio_sample_rate";
            return false;
        }
        if (cfg.audioChannels != 1 && cfg.audioChannels != 2) {
            outError = "unsupported_audio_channels";
            return false;
        }
    }
    outError.clear();
    return true;
}

bool MfD3d11Encoder::initialize(const Config& cfg, InitInfo& outInfo) {
    abortAndClose();
    outInfo = {};
    outInfo.encoderId = (cfg.codec == MfVideoCodec::Hevc) ? kMfD3d11HevcEncoderId : kMfD3d11H264EncoderId;

    if (!validateConfig(cfg, outInfo.error)) {
        return false;
    }

    // 第 1 重防线：前置 MFT_ENUM_FLAG_HARDWARE 显式硬件枚举，无真实硬件 MFT 立即返回 false
    const auto probe = probeMfD3d11HardwareEncoders();
    const bool hasCodecHwMft = (cfg.codec == MfVideoCodec::Hevc)
        ? probe.hevcHardwareMftAvailable
        : probe.h264HardwareMftAvailable;
    if (!probe.mfRuntimeAvailable || !probe.d3d11Available || !hasCodecHwMft) {
        outInfo.error = !probe.detailError.empty() ? probe.detailError : "no_hardware_video_mft";
        return false;
    }

    auto impl = std::make_unique<Impl>();
    impl->cfg = cfg;
    if (!impl->mfSession.start(outInfo.error)) {
        return false;
    }

    ComPtr<IDXGIAdapter1> adapter;
    uint32_t vendorId = 0;
    uint32_t deviceId = 0;
    std::string adapterName;
    if (!pickPrimaryHardwareAdapter(adapter, vendorId, deviceId, adapterName, outInfo.error)) {
        return false;
    }
    if (!tryCreateD3d11DeviceForAdapter(adapter.Get(), impl->device, impl->context, outInfo.error)) {
        return false;
    }

    const auto& api = MfDynamicApi::get();
    HRESULT hr = api.pMFCreateDXGIDeviceManager(
        &impl->resetToken,
        impl->dxgiManager.ReleaseAndGetAddressOf());
    if (FAILED(hr) || !impl->dxgiManager) {
        outInfo.error = "mf_create_dxgi_manager_failed:" + hrToHex(hr);
        return false;
    }
    hr = impl->dxgiManager->ResetDevice(impl->device.Get(), impl->resetToken);
    if (FAILED(hr)) {
        outInfo.error = "mf_dxgi_manager_reset_failed:" + hrToHex(hr);
        return false;
    }

    // 尝试初始化 GPU D3D11 VideoProcessor (BGRA32 -> NV12)；若驱动不支持则降级 CPU BT.709 色彩转换
    impl->gpuVideoProcessorReady = impl->initGpuVideoProcessor(cfg.width, cfg.height, cfg.fps);

    // 尝试创建 SinkWriter 并执行第 2 重防线 (IMFSinkWriterEx 真实硬件 MFT 核验)
    std::string verifiedMftName;
    bool writerReady = false;
    const std::array<bool, 2> profileOrder = (cfg.codec == MfVideoCodec::H264)
        ? std::array<bool, 2>{true, false}
        : std::array<bool, 2>{false, false};
    const int profileAttempts = (cfg.codec == MfVideoCodec::H264) ? 2 : 1;

    for (int pi = 0; pi < profileAttempts && !writerReady; ++pi) {
        const bool tryHigh = profileOrder[static_cast<size_t>(pi)];
        if (impl->createSinkWriterAndVerifyHardware(cfg.enableAudio, tryHigh, verifiedMftName, outInfo.error)) {
            writerReady = true;
            break;
        }
        // 若开启音轨时失败，去掉音轨重试一次，确保音频 MFT 异常不拖垮硬件视频编码
        if (cfg.enableAudio &&
            outInfo.error.find("silent_software_fallback") == std::string::npos &&
            impl->createSinkWriterAndVerifyHardware(false, tryHigh, verifiedMftName, outInfo.error)) {
            writerReady = true;
            break;
        }
    }

    if (!writerReady) {
        impl->closeResources();
        return false;
    }

    if (verifiedMftName.empty()) {
        const auto& mftList = (cfg.codec == MfVideoCodec::Hevc) ? probe.hevcMftNames : probe.h264MftNames;
        if (!mftList.empty()) {
            verifiedMftName = mftList[0];
        }
    }

    impl->active = true;
    impl->hardwareVerified = true;
    m_impl = std::move(impl);

    outInfo.ok = true;
    outInfo.hardwareVerified = true;
    outInfo.videoProcessorGpuCsc = m_impl->gpuVideoProcessorReady;
    outInfo.audioEnabled = m_impl->audioEnabled;
    outInfo.audioFrameSamples = 1024;
    outInfo.mftFriendlyName = verifiedMftName;
    outInfo.adapterName = adapterName;
    outInfo.audioEncoderName = m_impl->audioEnabled ? "mf_aac" : "";
    outInfo.error.clear();

    LOG_INFO("MfD3d11Encoder: hardware encoder initialized (id={}, mft={}, gpu={}, {}x{}@{}, gpuCsc={}, audio={})",
             outInfo.encoderId,
             outInfo.mftFriendlyName.empty() ? "unknown" : outInfo.mftFriendlyName,
             outInfo.adapterName.empty() ? "unknown" : outInfo.adapterName,
             cfg.width, cfg.height, cfg.fps,
             outInfo.videoProcessorGpuCsc,
             outInfo.audioEnabled ? outInfo.audioEncoderName : "none");
    return true;
}

bool MfD3d11Encoder::writeVideoFrame(
    const uint8_t* data,
    int width,
    int height,
    int stride,
    CapturePixelFormat format,
    int64_t pts,
    bool isKeyFrame) {
    if (!m_impl || !m_impl->active || !m_impl->sinkWriter || !data) return false;
    const int minRowBytes = width * ((format == CapturePixelFormat::Bgra32) ? 4 : 3);
    if (width != m_impl->cfg.width || height != m_impl->cfg.height || stride < minRowBytes) return false;

    const auto& api = MfDynamicApi::get();
    const int64_t safePts = (m_impl->lastVideoPts >= 0 && pts <= m_impl->lastVideoPts)
        ? (m_impl->lastVideoPts + 1)
        : pts;
    m_impl->lastVideoPts = safePts;

    const LONGLONG sampleTimeHns = (safePts * kHnsPerSecond) / m_impl->cfg.fps;
    const LONGLONG sampleDurHns = (std::max<LONGLONG>)(1LL, kHnsPerSecond / m_impl->cfg.fps);

    ComPtr<IMFMediaBuffer> mediaBuf;
    bool gpuSampleBuilt = false;

    if (m_impl->gpuVideoProcessorReady && m_impl->device && m_impl->context &&
        m_impl->videoContext && m_impl->videoProcessor &&
        m_impl->bgraUploadTex && m_impl->bgraInputView &&
        m_impl->nv12RenderTex && m_impl->nv12OutputView) {
        const uint8_t* uploadPtr = data;
        UINT uploadStride = static_cast<UINT>(stride);
        if (format != CapturePixelFormat::Bgra32) {
            const size_t dstRowBytes = static_cast<size_t>(width) * 4u;
            m_impl->bgraScratch.resize(dstRowBytes * static_cast<size_t>(height));
            for (int y = 0; y < height; ++y) {
                const uint8_t* s = data + static_cast<size_t>(y) * static_cast<size_t>(stride);
                uint8_t* d = m_impl->bgraScratch.data() + static_cast<size_t>(y) * dstRowBytes;
                for (int x = 0; x < width; ++x) {
                    d[x * 4 + 0] = s[x * 3 + 0];
                    d[x * 4 + 1] = s[x * 3 + 1];
                    d[x * 4 + 2] = s[x * 3 + 2];
                    d[x * 4 + 3] = 255;
                }
            }
            uploadPtr = m_impl->bgraScratch.data();
            uploadStride = static_cast<UINT>(dstRowBytes);
        }

        m_impl->context->UpdateSubresource(m_impl->bgraUploadTex.Get(), 0, nullptr, uploadPtr, uploadStride, 0);

        D3D11_VIDEO_PROCESSOR_STREAM stream{};
        stream.Enable = TRUE;
        stream.pInputSurface = m_impl->bgraInputView.Get();
        const HRESULT bltHr = m_impl->videoContext->VideoProcessorBlt(
            m_impl->videoProcessor.Get(),
            m_impl->nv12OutputView.Get(),
            0,
            1,
            &stream);
        if (SUCCEEDED(bltHr)) {
            if (ComPtr<ID3D11Texture2D> outTex = m_impl->acquireFreeNv12Texture()) {
                m_impl->context->CopyResource(outTex.Get(), m_impl->nv12RenderTex.Get());
                const HRESULT sbHr = api.pMFCreateDXGISurfaceBuffer(
                    __uuidof(ID3D11Texture2D),
                    outTex.Get(),
                    0,
                    FALSE,
                    mediaBuf.ReleaseAndGetAddressOf());
                if (SUCCEEDED(sbHr) && mediaBuf) {
                    ComPtr<IMF2DBuffer> buf2d;
                    if (SUCCEEDED(mediaBuf.As(&buf2d)) && buf2d) {
                        DWORD contigLen = 0;
                        if (SUCCEEDED(buf2d->GetContiguousLength(&contigLen)) && contigLen > 0) {
                            (void)mediaBuf->SetCurrentLength(contigLen);
                        }
                    }
                    gpuSampleBuilt = true;
                }
            }
        }
    }

    if (!gpuSampleBuilt) {
        const size_t yBytes = static_cast<size_t>(width) * static_cast<size_t>(height);
        const size_t uvBytes = static_cast<size_t>(width) * static_cast<size_t>(height / 2);
        const DWORD totalBytes = static_cast<DWORD>(yBytes + uvBytes);
        if (FAILED(api.pMFCreateMemoryBuffer(totalBytes, mediaBuf.ReleaseAndGetAddressOf())) || !mediaBuf) {
            return false;
        }
        BYTE* dstPtr = nullptr;
        DWORD maxLen = 0;
        if (FAILED(mediaBuf->Lock(&dstPtr, &maxLen, nullptr)) || !dstPtr || maxLen < totalBytes) {
            if (dstPtr) (void)mediaBuf->Unlock();
            return false;
        }
        const int bpp = (format == CapturePixelFormat::Bgra32) ? 4 : 3;
        convertBgrToNv12Bt709(data, width, height, stride, bpp, dstPtr, width, dstPtr + yBytes, width);
        (void)mediaBuf->Unlock();
        (void)mediaBuf->SetCurrentLength(totalBytes);
    }

    ComPtr<IMFSample> sample;
    if (FAILED(api.pMFCreateSample(sample.ReleaseAndGetAddressOf())) || !sample) {
        return false;
    }
    if (FAILED(sample->AddBuffer(mediaBuf.Get()))) {
        return false;
    }
    (void)sample->SetSampleTime(sampleTimeHns);
    (void)sample->SetSampleDuration(sampleDurHns);
    if (isKeyFrame) {
        (void)sample->SetUINT32(MFSampleExtension_CleanPoint, TRUE);
    }

    const HRESULT writeHr = m_impl->sinkWriter->WriteSample(m_impl->videoStreamIndex, sample.Get());
    if (FAILED(writeHr)) {
        LOG_ERROR("MfD3d11Encoder: WriteSample(video) failed: {}", hrToHex(writeHr));
        return false;
    }
    return true;
}

bool MfD3d11Encoder::writeAudioSamples(
    const float* interleavedFloatPcm,
    int nbSamples,
    int channels,
    int64_t pts) {
    if (!m_impl || !m_impl->active || !m_impl->audioEnabled || !m_impl->sinkWriter) return false;
    if (!interleavedFloatPcm || nbSamples <= 0 || channels != m_impl->cfg.audioChannels) return false;

    const auto& api = MfDynamicApi::get();
    const int64_t safePts = (m_impl->lastAudioPts >= 0 && pts < m_impl->lastAudioPts)
        ? m_impl->lastAudioPts
        : pts;
    m_impl->lastAudioPts = safePts + nbSamples;

    const size_t totalSamples = static_cast<size_t>(nbSamples) * static_cast<size_t>(channels);
    const DWORD byteCount = static_cast<DWORD>(totalSamples * sizeof(int16_t));
    m_impl->pcmScratch.resize(totalSamples);
    for (size_t i = 0; i < totalSamples; ++i) {
        const float clamped = std::clamp(interleavedFloatPcm[i], -1.0f, 1.0f);
        m_impl->pcmScratch[i] = static_cast<int16_t>(std::lrintf(clamped * 32767.0f));
    }

    ComPtr<IMFMediaBuffer> buf;
    if (FAILED(api.pMFCreateMemoryBuffer(byteCount, buf.ReleaseAndGetAddressOf())) || !buf) {
        return false;
    }
    BYTE* dst = nullptr;
    DWORD maxLen = 0;
    if (FAILED(buf->Lock(&dst, &maxLen, nullptr)) || !dst || maxLen < byteCount) {
        if (dst) (void)buf->Unlock();
        return false;
    }
    std::memcpy(dst, m_impl->pcmScratch.data(), byteCount);
    (void)buf->Unlock();
    (void)buf->SetCurrentLength(byteCount);

    ComPtr<IMFSample> sample;
    if (FAILED(api.pMFCreateSample(sample.ReleaseAndGetAddressOf())) || !sample) {
        return false;
    }
    if (FAILED(sample->AddBuffer(buf.Get()))) {
        return false;
    }
    const LONGLONG sampleTimeHns = (safePts * kHnsPerSecond) / m_impl->cfg.audioSampleRate;
    const LONGLONG sampleDurHns = (static_cast<LONGLONG>(nbSamples) * kHnsPerSecond) / m_impl->cfg.audioSampleRate;
    (void)sample->SetSampleTime(sampleTimeHns);
    (void)sample->SetSampleDuration(sampleDurHns);

    const HRESULT hr = m_impl->sinkWriter->WriteSample(m_impl->audioStreamIndex, sample.Get());
    if (FAILED(hr)) {
        LOG_WARN("MfD3d11Encoder: WriteSample(audio) failed: {}", hrToHex(hr));
        return false;
    }
    return true;
}

bool MfD3d11Encoder::finalize(bool& outCloseOk) {
    outCloseOk = true;
    if (!m_impl || !m_impl->active || !m_impl->sinkWriter) {
        abortAndClose();
        return false;
    }

    const HRESULT finHr = m_impl->sinkWriter->Finalize();
    const bool finOk = SUCCEEDED(finHr);
    if (!finOk) {
        LOG_ERROR("MfD3d11Encoder: SinkWriter::Finalize failed: {}", hrToHex(finHr));
    }
    // IMFSinkWriter::Finalize() 在内部完成 moov 封尾并关闭底层 IMFByteStream；
    // 此处仅释放 SinkWriter 与 ByteStream 引用，不再对已关闭流二次 Flush() 误报 closeOk=false。
    m_impl->sinkWriter.Reset();
    if (!finOk && m_impl->byteStream) {
        (void)m_impl->byteStream->Close();
        outCloseOk = false;
    }
    m_impl->byteStream.Reset();
    m_impl->closeResources();
    m_impl.reset();
    return finOk && outCloseOk;
}

void MfD3d11Encoder::abortAndClose() {
    if (m_impl) {
        m_impl->closeResources();
        m_impl.reset();
    }
}

bool MfD3d11Encoder::isActive() const noexcept {
    return m_impl && m_impl->active;
}

bool MfD3d11Encoder::isAudioEnabled() const noexcept {
    return m_impl && m_impl->audioEnabled;
}

bool MfD3d11Encoder::isHardwareVerified() const noexcept {
    return m_impl && m_impl->hardwareVerified;
}

} // namespace tools3000::capture
