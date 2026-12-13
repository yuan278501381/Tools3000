#include "capture/WgcWindowCaptureBackend.h"

#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <d3d11.h>
#include <dwmapi.h>
#include <dxgi1_2.h>
#include <opencv2/imgproc.hpp>
#include <roapi.h>
#include <windows.graphics.capture.h>
#include <windows.graphics.capture.interop.h>
#include <windows.graphics.directx.direct3d11.interop.h>
#include <winstring.h>
#include <wrl/client.h>
#include <wrl/event.h>
#include <wrl/wrappers/corewrappers.h>

#include <algorithm>
#include <array>
#include <atomic>
#include <cstdio>
#include <cstring>

namespace tools3000::capture {
namespace {

using Microsoft::WRL::ComPtr;
using Microsoft::WRL::Wrappers::HStringReference;
namespace WinCapture = ABI::Windows::Graphics::Capture;
namespace WinDx = ABI::Windows::Graphics::DirectX;
namespace WinD3D = ABI::Windows::Graphics::DirectX::Direct3D11;
using ABI::Windows::Foundation::ITypedEventHandler;

using CreateDirect3D11DeviceFromDXGIDeviceFn = HRESULT(WINAPI*)(IDXGIDevice*, IInspectable**);

std::string hrHex(HRESULT hr) {
    char buf[16]{};
    sprintf_s(buf, "0x%08X", static_cast<unsigned>(hr));
    return buf;
}

CreateDirect3D11DeviceFromDXGIDeviceFn loadCreateDirect3D11DeviceFn() noexcept {
    static const auto fn = []() -> CreateDirect3D11DeviceFromDXGIDeviceFn {
        HMODULE d3d11 = GetModuleHandleW(L"d3d11.dll");
        if (!d3d11) d3d11 = LoadLibraryW(L"d3d11.dll");
        if (!d3d11) return nullptr;
        return reinterpret_cast<CreateDirect3D11DeviceFromDXGIDeviceFn>(
            GetProcAddress(d3d11, "CreateDirect3D11DeviceFromDXGIDevice"));
    }();
    return fn;
}

HRESULT createWgcD3D11Device(ComPtr<ID3D11Device>& device, ComPtr<ID3D11DeviceContext>& context) {
    constexpr std::array featureLevels{
        D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0
    };
    D3D_FEATURE_LEVEL selected{};
    HRESULT hr = D3D11CreateDevice(
        nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
        featureLevels.data(), static_cast<UINT>(featureLevels.size()), D3D11_SDK_VERSION,
        &device, &selected, &context);
    if (FAILED(hr)) {
        hr = D3D11CreateDevice(
            nullptr, D3D_DRIVER_TYPE_WARP, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            featureLevels.data(), static_cast<UINT>(featureLevels.size()), D3D11_SDK_VERSION,
            &device, &selected, &context);
    }
    return hr;
}

bool queryWindowFrameBounds(HWND hwnd, RECT& outRect) noexcept {
    if (!hwnd || !IsWindow(hwnd)) return false;
    if (SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &outRect, sizeof(outRect))) &&
        outRect.right > outRect.left && outRect.bottom > outRect.top) {
        return true;
    }
    return GetWindowRect(hwnd, &outRect) != FALSE &&
           outRect.right > outRect.left && outRect.bottom > outRect.top;
}

void fillDarkMatteBgra(std::vector<std::uint8_t>& buf, int width, int height) noexcept {
    if (width <= 0 || height <= 0) return;
    const std::size_t pixelCount = static_cast<std::size_t>(width) * static_cast<std::size_t>(height);
    if (buf.size() < pixelCount * 4) return;
    // 深邃暗影衬底 #0F1117 (BGRA: 0x17, 0x11, 0x0F, 0xFF)
    const std::uint32_t mattePixel = 0xFF0F1117u;
    auto* dst = reinterpret_cast<std::uint32_t*>(buf.data());
    std::fill_n(dst, pixelCount, mattePixel);
}

class WgcWindowCaptureBackend final : public ICaptureBackend {
public:
    WgcWindowCaptureBackend(HWND targetWindow, bool includeCursor)
        : m_targetHwnd(targetWindow), m_includeCursor(includeCursor) {}

    ~WgcWindowCaptureBackend() override { shutdown(); }

    const CaptureBackendInfo& info() const noexcept override { return m_info; }

    bool initialize(const CaptureRegion& region, std::string& error) override {
        shutdown();
        if (!m_targetHwnd || !IsWindow(m_targetHwnd)) {
            error = "target window handle is invalid";
            return false;
        }
        if (!region.isValid() || region.width > 32768 || region.height > 32768) {
            error = "invalid WGC output dimensions";
            return false;
        }

        const HRESULT roHr = RoInitialize(RO_INIT_MULTITHREADED);
        if (SUCCEEDED(roHr)) {
            m_roInitialized = true;
        } else if (roHr != RPC_E_CHANGED_MODE) {
            error = "RoInitialize failed (" + hrHex(roHr) + ")";
            return false;
        }

        auto createWinRtDevice = loadCreateDirect3D11DeviceFn();
        if (!createWinRtDevice) {
            error = "CreateDirect3D11DeviceFromDXGIDevice unavailable";
            shutdown();
            return false;
        }

        HRESULT hr = createWgcD3D11Device(m_device, m_context);
        if (FAILED(hr) || !m_device || !m_context) {
            error = "D3D11CreateDevice failed (" + hrHex(hr) + ")";
            shutdown();
            return false;
        }

        ComPtr<IDXGIDevice> dxgiDevice;
        hr = m_device.As(&dxgiDevice);
        if (FAILED(hr) || !dxgiDevice) {
            error = "QueryInterface(IDXGIDevice) failed (" + hrHex(hr) + ")";
            shutdown();
            return false;
        }

        ComPtr<IInspectable> inspectableDevice;
        hr = createWinRtDevice(dxgiDevice.Get(), &inspectableDevice);
        if (FAILED(hr) || !inspectableDevice) {
            error = "CreateDirect3D11DeviceFromDXGIDevice failed (" + hrHex(hr) + ")";
            shutdown();
            return false;
        }
        hr = inspectableDevice.As(&m_winrtDevice);
        if (FAILED(hr) || !m_winrtDevice) {
            error = "QueryInterface(IDirect3DDevice) failed (" + hrHex(hr) + ")";
            shutdown();
            return false;
        }

        ComPtr<IGraphicsCaptureItemInterop> itemInterop;
        hr = RoGetActivationFactory(
            HStringReference(RuntimeClass_Windows_Graphics_Capture_GraphicsCaptureItem).Get(),
            __uuidof(IGraphicsCaptureItemInterop),
            reinterpret_cast<void**>(itemInterop.GetAddressOf()));
        if (FAILED(hr) || !itemInterop) {
            error = "IGraphicsCaptureItemInterop unavailable (" + hrHex(hr) + ")";
            shutdown();
            return false;
        }

        hr = itemInterop->CreateForWindow(
            m_targetHwnd,
            __uuidof(WinCapture::IGraphicsCaptureItem),
            reinterpret_cast<void**>(m_item.GetAddressOf()));
        if (FAILED(hr) || !m_item) {
            error = "CreateForWindow failed (" + hrHex(hr) + ")";
            shutdown();
            return false;
        }

        ABI::Windows::Graphics::SizeInt32 itemSize{};
        hr = m_item->get_Size(&itemSize);
        if (FAILED(hr) || itemSize.Width <= 0 || itemSize.Height <= 0) {
            itemSize.Width = region.width;
            itemSize.Height = region.height;
        }
        m_poolSize = itemSize;

        ComPtr<WinCapture::IDirect3D11CaptureFramePoolStatics2> poolStatics2;
        hr = RoGetActivationFactory(
            HStringReference(RuntimeClass_Windows_Graphics_Capture_Direct3D11CaptureFramePool).Get(),
            __uuidof(WinCapture::IDirect3D11CaptureFramePoolStatics2),
            reinterpret_cast<void**>(poolStatics2.GetAddressOf()));
        if (SUCCEEDED(hr) && poolStatics2) {
            hr = poolStatics2->CreateFreeThreaded(
                m_winrtDevice.Get(),
                WinDx::DirectXPixelFormat_B8G8R8A8UIntNormalized,
                2,
                m_poolSize,
                &m_framePool);
        } else {
            ComPtr<WinCapture::IDirect3D11CaptureFramePoolStatics> poolStatics;
            hr = RoGetActivationFactory(
                HStringReference(RuntimeClass_Windows_Graphics_Capture_Direct3D11CaptureFramePool).Get(),
                __uuidof(WinCapture::IDirect3D11CaptureFramePoolStatics),
                reinterpret_cast<void**>(poolStatics.GetAddressOf()));
            if (SUCCEEDED(hr) && poolStatics) {
                hr = poolStatics->Create(
                    m_winrtDevice.Get(),
                    WinDx::DirectXPixelFormat_B8G8R8A8UIntNormalized,
                    2,
                    m_poolSize,
                    &m_framePool);
            }
        }
        if (FAILED(hr) || !m_framePool) {
            error = "Direct3D11CaptureFramePool creation failed (" + hrHex(hr) + ")";
            shutdown();
            return false;
        }

        m_frameEvent = CreateEventW(nullptr, FALSE, FALSE, nullptr);
        if (m_frameEvent) {
            HANDLE ev = m_frameEvent;
            auto callback = Microsoft::WRL::Callback<
                Microsoft::WRL::Implements<
                    Microsoft::WRL::RuntimeClassFlags<Microsoft::WRL::ClassicCom>,
                    ITypedEventHandler<WinCapture::Direct3D11CaptureFramePool*, IInspectable*>,
                    Microsoft::WRL::FtmBase>>(
                [ev](WinCapture::IDirect3D11CaptureFramePool*, IInspectable*) -> HRESULT {
                    SetEvent(ev);
                    return S_OK;
                });
            if (callback && SUCCEEDED(m_framePool->add_FrameArrived(callback.Get(), &m_frameArrivedToken))) {
                m_frameArrivedRegistered = true;
            }
        }

        hr = m_framePool->CreateCaptureSession(m_item.Get(), &m_session);
        if (FAILED(hr) || !m_session) {
            error = "CreateCaptureSession failed (" + hrHex(hr) + ")";
            shutdown();
            return false;
        }

        // Win10 2004+ / Win11 隐藏系统黄色捕获边框并同步光标策略
        ComPtr<WinCapture::IGraphicsCaptureSession2> session2;
        if (SUCCEEDED(m_session.As(&session2)) && session2) {
            (void)session2->put_IsCursorCaptureEnabled(m_includeCursor ? TRUE : FALSE);
        }
        ComPtr<WinCapture::IGraphicsCaptureSession3> session3;
        if (SUCCEEDED(m_session.As(&session3)) && session3) {
            (void)session3->put_IsBorderRequired(FALSE);
        }

        m_outputWidth = region.width;
        m_outputHeight = region.height;
        m_outputStride = m_outputWidth * 4;
        m_outputBgra.resize(static_cast<std::size_t>(m_outputStride) * static_cast<std::size_t>(m_outputHeight));
        fillDarkMatteBgra(m_outputBgra, m_outputWidth, m_outputHeight);
        m_hasValidFrame = false;

        hr = m_session->StartCapture();
        if (FAILED(hr)) {
            error = "WGC StartCapture failed (" + hrHex(hr) + ")";
            shutdown();
            return false;
        }

        LOG_INFO("WgcWindowCaptureBackend initialized: hwnd=0x{:X}, out={}x{}, pool={}x{}, cursor={}",
                 reinterpret_cast<uintptr_t>(m_targetHwnd),
                 m_outputWidth, m_outputHeight,
                 m_poolSize.Width, m_poolSize.Height,
                 m_includeCursor);
        return true;
    }

    bool capture(CaptureFrameView& frame, std::string& error) override {
        if (!m_framePool || !m_session || !m_device || !m_context) {
            error = "WGC backend is not initialized";
            return false;
        }
        if (!IsWindow(m_targetHwnd)) {
            error = "target_window_closed";
            return false;
        }

        // 拉取队列中最新一帧，丢弃过时积压帧保证最低端到端延迟
        ComPtr<WinCapture::IDirect3D11CaptureFrame> latestFrame;
        auto drainLatestFrame = [&]() {
            ComPtr<WinCapture::IDirect3D11CaptureFrame> candidate;
            while (SUCCEEDED(m_framePool->TryGetNextFrame(&candidate)) && candidate) {
                latestFrame = std::move(candidate);
                candidate.Reset();
            }
        };

        drainLatestFrame();
        if (!latestFrame && !m_hasValidFrame && !IsIconic(m_targetHwnd) && m_frameEvent) {
            // 仅首帧预热等待一次短超时，后续静态画面与最小化态均 0ms 零阻塞直出缓存帧
            if (WaitForSingleObject(m_frameEvent, 180) == WAIT_OBJECT_0) {
                drainLatestFrame();
            }
        }

        if (latestFrame) {
            ABI::Windows::Graphics::SizeInt32 contentSize{};
            if (SUCCEEDED(latestFrame->get_ContentSize(&contentSize)) &&
                contentSize.Width > 0 && contentSize.Height > 0 &&
                (contentSize.Width != m_poolSize.Width || contentSize.Height != m_poolSize.Height)) {
                m_poolSize = contentSize;
                (void)m_framePool->Recreate(
                    m_winrtDevice.Get(),
                    WinDx::DirectXPixelFormat_B8G8R8A8UIntNormalized,
                    2,
                    m_poolSize);
            }

            ComPtr<WinD3D::IDirect3DSurface> surface;
            if (SUCCEEDED(latestFrame->get_Surface(&surface)) && surface) {
                ComPtr<Windows::Graphics::DirectX::Direct3D11::IDirect3DDxgiInterfaceAccess> access;
                if (SUCCEEDED(surface.As(&access)) && access) {
                    ComPtr<ID3D11Texture2D> srcTex;
                    if (SUCCEEDED(access->GetInterface(IID_PPV_ARGS(&srcTex))) && srcTex) {
                        copyTextureToOutput(srcTex.Get(), contentSize.Width, contentSize.Height);
                    }
                }
            }
        }

        frame = {
            m_outputBgra.data(),
            m_outputStride,
            m_outputWidth,
            m_outputHeight,
            CapturePixelFormat::Bgra32
        };
        return true;
    }

    bool readLastValidFrame(CaptureFrameView& frame) noexcept override {
        if (m_outputBgra.empty() || m_outputWidth <= 0 || m_outputHeight <= 0) {
            return false;
        }
        frame = {
            m_outputBgra.data(),
            m_outputStride,
            m_outputWidth,
            m_outputHeight,
            CapturePixelFormat::Bgra32
        };
        return true;
    }

    void releaseFrame() noexcept override {}

    void shutdown() noexcept override {
        if (m_framePool && m_frameArrivedRegistered) {
            (void)m_framePool->remove_FrameArrived(m_frameArrivedToken);
            m_frameArrivedRegistered = false;
        }
        if (m_session) {
            ComPtr<ABI::Windows::Foundation::IClosable> closable;
            if (SUCCEEDED(m_session.As(&closable)) && closable) {
                (void)closable->Close();
            }
            m_session.Reset();
        }
        if (m_framePool) {
            ComPtr<ABI::Windows::Foundation::IClosable> closable;
            if (SUCCEEDED(m_framePool.As(&closable)) && closable) {
                (void)closable->Close();
            }
            m_framePool.Reset();
        }
        m_item.Reset();
        m_stagingTex.Reset();
        m_winrtDevice.Reset();
        m_context.Reset();
        m_device.Reset();
        if (m_frameEvent) {
            CloseHandle(m_frameEvent);
            m_frameEvent = nullptr;
        }
        m_stagingWidth = 0;
        m_stagingHeight = 0;
        m_outputWidth = 0;
        m_outputHeight = 0;
        m_outputStride = 0;
        m_hasValidFrame = false;
        m_outputBgra.clear();
        if (m_roInitialized) {
            RoUninitialize();
            m_roInitialized = false;
        }
    }

private:
    bool ensureStagingTexture(UINT width, UINT height, DXGI_FORMAT format) {
        if (m_stagingTex && m_stagingWidth == width && m_stagingHeight == height) {
            return true;
        }
        m_stagingTex.Reset();
        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = width;
        desc.Height = height;
        desc.MipLevels = 1;
        desc.ArraySize = 1;
        desc.Format = format;
        desc.SampleDesc.Count = 1;
        desc.Usage = D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
        if (FAILED(m_device->CreateTexture2D(&desc, nullptr, &m_stagingTex)) || !m_stagingTex) {
            return false;
        }
        m_stagingWidth = width;
        m_stagingHeight = height;
        return true;
    }

    void copyTextureToOutput(ID3D11Texture2D* srcTex, int contentW, int contentH) {
        D3D11_TEXTURE2D_DESC srcDesc{};
        srcTex->GetDesc(&srcDesc);
        if (srcDesc.Width == 0 || srcDesc.Height == 0) return;
        if (!ensureStagingTexture(srcDesc.Width, srcDesc.Height, srcDesc.Format)) return;

        m_context->CopyResource(m_stagingTex.Get(), srcTex);

        D3D11_MAPPED_SUBRESOURCE mapped{};
        if (FAILED(m_context->Map(m_stagingTex.Get(), 0, D3D11_MAP_READ, 0, &mapped)) || !mapped.pData) {
            return;
        }

        const int validW = std::clamp(contentW > 0 ? contentW : static_cast<int>(srcDesc.Width),
                                      1, static_cast<int>(srcDesc.Width));
        const int validH = std::clamp(contentH > 0 ? contentH : static_cast<int>(srcDesc.Height),
                                      1, static_cast<int>(srcDesc.Height));

        if (validW == m_outputWidth && validH == m_outputHeight) {
            const auto* srcBytes = static_cast<const std::uint8_t*>(mapped.pData);
            const std::size_t rowBytes = static_cast<std::size_t>(m_outputWidth) * 4;
            for (int y = 0; y < m_outputHeight; ++y) {
                std::memcpy(
                    m_outputBgra.data() + static_cast<std::size_t>(y) * static_cast<std::size_t>(m_outputStride),
                    srcBytes + static_cast<std::size_t>(y) * static_cast<std::size_t>(mapped.RowPitch),
                    rowBytes);
            }
        } else {
            // 窗口动态缩放时等比 Letterbox 居中适配固定编码画布，零拉伸畸变
            fillDarkMatteBgra(m_outputBgra, m_outputWidth, m_outputHeight);
            const LetterboxRect lb = computeWindowLetterboxRect(validW, validH, m_outputWidth, m_outputHeight);
            if (lb.width > 0 && lb.height > 0) {
                cv::Mat srcMat(validH, validW, CV_8UC4, mapped.pData, static_cast<std::size_t>(mapped.RowPitch));
                cv::Mat dstCanvas(m_outputHeight, m_outputWidth, CV_8UC4, m_outputBgra.data(),
                                  static_cast<std::size_t>(m_outputStride));
                cv::Mat dstRoi = dstCanvas(cv::Rect(lb.x, lb.y, lb.width, lb.height));
                const int interp = (lb.width < validW || lb.height < validH) ? cv::INTER_AREA : cv::INTER_LINEAR;
                cv::resize(srcMat, dstRoi, cv::Size(lb.width, lb.height), 0.0, 0.0, interp);
            }
        }

        m_context->Unmap(m_stagingTex.Get(), 0);
        m_hasValidFrame = true;
    }

    CaptureBackendInfo m_info{"wgc-window", "Windows.Graphics.Capture (Window)", true, true, {}};
    HWND m_targetHwnd = nullptr;
    bool m_includeCursor = true;
    bool m_roInitialized = false;
    bool m_frameArrivedRegistered = false;
    bool m_hasValidFrame = false;
    EventRegistrationToken m_frameArrivedToken{};
    HANDLE m_frameEvent = nullptr;

    ComPtr<ID3D11Device> m_device;
    ComPtr<ID3D11DeviceContext> m_context;
    ComPtr<ID3D11Texture2D> m_stagingTex;
    UINT m_stagingWidth = 0;
    UINT m_stagingHeight = 0;

    ComPtr<WinD3D::IDirect3DDevice> m_winrtDevice;
    ComPtr<WinCapture::IGraphicsCaptureItem> m_item;
    ComPtr<WinCapture::IDirect3D11CaptureFramePool> m_framePool;
    ComPtr<WinCapture::IGraphicsCaptureSession> m_session;
    ABI::Windows::Graphics::SizeInt32 m_poolSize{};

    int m_outputWidth = 0;
    int m_outputHeight = 0;
    int m_outputStride = 0;
    std::vector<std::uint8_t> m_outputBgra;
};

}  // namespace

bool isWgcWindowCaptureSupported() noexcept {
    static const bool supported = []() -> bool {
        if (!loadCreateDirect3D11DeviceFn()) return false;
        const HRESULT roHr = RoInitialize(RO_INIT_MULTITHREADED);
        const bool uninit = SUCCEEDED(roHr);
        if (FAILED(roHr) && roHr != RPC_E_CHANGED_MODE) return false;

        bool ok = false;
        {
            ComPtr<IGraphicsCaptureItemInterop> interop;
            const HRESULT hr = RoGetActivationFactory(
                HStringReference(RuntimeClass_Windows_Graphics_Capture_GraphicsCaptureItem).Get(),
                __uuidof(IGraphicsCaptureItemInterop),
                reinterpret_cast<void**>(interop.GetAddressOf()));
            ok = SUCCEEDED(hr) && interop != nullptr;
        }
        if (uninit) RoUninitialize();
        return ok;
    }();
    return supported;
}

bool isCapturableTopLevelWindow(HWND hwnd) noexcept {
    if (!hwnd || !IsWindow(hwnd) || !IsWindowVisible(hwnd) || IsIconic(hwnd)) {
        return false;
    }
    if (GetAncestor(hwnd, GA_ROOT) != hwnd) {
        return false;
    }
    const LONG_PTR exStyle = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
    if ((exStyle & WS_EX_TOOLWINDOW) != 0) {
        return false;
    }
    BOOL cloaked = FALSE;
    if (SUCCEEDED(DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, &cloaked, sizeof(cloaked))) && cloaked) {
        return false;
    }

    wchar_t cls[96]{};
    const int clsLen = GetClassNameW(hwnd, cls, static_cast<int>(std::size(cls)));
    if (clsLen <= 0) return false;
    const std::wstring_view clsView(cls, static_cast<std::size_t>(clsLen));
    auto isTools3000InternalOverlayClass = [](std::wstring_view v) noexcept -> bool {
        if (v.rfind(L"Tools3000_", 0) != 0) return false;
        // 仅排除瞬态覆盖层、录屏指示条、托盘卡片与隐藏消息窗；
        // 正式放行 Tools3000_SearchWindow / Tools3000_SettingsWindow / Tools3000_ClipboardWindow /
        // Tools3000_QuickLookWindow / Tools3000_StudioPreviewWindow 等应用窗口供独立窗口录制识别。
        return v == L"Tools3000_CaptureOverlay" ||
               v == L"Tools3000_RecordingIndicator" ||
               v == L"Tools3000_ScrollCaptureOverlay" ||
               v == L"Tools3000_ScrollCaptureControlBar" ||
               v == L"Tools3000_ScrollCaptureDock" ||
               v == L"Tools3000_GestureTrailOverlay" ||
               v == L"Tools3000_GestureToastOverlay" ||
               v == L"Tools3000_KeycastOverlay" ||
               v == L"Tools3000_SpotlightOverlay" ||
               v == L"Tools3000_ShortcutHintOverlay" ||
               v == L"Tools3000_PinGroupBarOverlay" ||
               v == L"Tools3000_DialogRibbonOverlay" ||
               v == L"Tools3000_PasteQueueOverlay" ||
               v == L"Tools3000_TrayWindow" ||
               v == L"Tools3000_MessageWindow" ||
               v == L"Tools3000_HiddenMessageWindow" ||
               v == L"Tools3000_StudioPrepBackdrop";
    };

    if (clsView == L"Progman" ||
        clsView == L"WorkerW" ||
        clsView == L"Shell_TrayWnd" ||
        clsView == L"SecondaryTrayWnd" ||
        clsView == L"Windows.UI.Core.CoreWindow" ||
        isTools3000InternalOverlayClass(clsView)) {
        return false;
    }

    RECT rc{};
    if (!queryWindowFrameBounds(hwnd, rc)) return false;
    const int w = rc.right - rc.left;
    const int h = rc.bottom - rc.top;
    if (w < 64 || h < 64) return false;

    const int titleLen = GetWindowTextLengthW(hwnd);
    return titleLen > 0;
}

std::vector<CapturableWindowInfo> enumerateCapturableWindows() {
    std::vector<CapturableWindowInfo> results;
    EnumWindows([](HWND hwnd, LPARAM lParam) -> BOOL {
        if (!isCapturableTopLevelWindow(hwnd)) return TRUE;
        auto* list = reinterpret_cast<std::vector<CapturableWindowInfo>*>(lParam);
        RECT rc{};
        if (!queryWindowFrameBounds(hwnd, rc)) return TRUE;

        wchar_t titleBuf[256]{};
        const int len = GetWindowTextW(hwnd, titleBuf, static_cast<int>(std::size(titleBuf)));
        if (len <= 0) return TRUE;

        DWORD pid = 0;
        GetWindowThreadProcessId(hwnd, &pid);
        CapturableWindowInfo info{};
        info.hwnd = hwnd;
        info.processId = pid;
        info.processName = tools3000::core::WinUtils::getProcessNameFromWindow(hwnd);
        info.title = tools3000::core::WinUtils::wstringToUtf8(std::wstring(titleBuf, static_cast<std::size_t>(len)));
        info.x = rc.left;
        info.y = rc.top;
        info.width = rc.right - rc.left;
        info.height = rc.bottom - rc.top;
        list->push_back(std::move(info));
        return list->size() < 48 ? TRUE : FALSE;
    }, reinterpret_cast<LPARAM>(&results));
    return results;
}

std::unique_ptr<ICaptureBackend> createWgcWindowCaptureBackend(HWND targetWindow, bool includeCursor) {
    return std::make_unique<WgcWindowCaptureBackend>(targetWindow, includeCursor);
}

}  // namespace tools3000::capture
