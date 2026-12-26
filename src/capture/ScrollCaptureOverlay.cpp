#include "capture/ScrollCaptureOverlay.h"
#include "capture/CaptureOverlay.h"
#include "core/utils/SharedGpuContext.h"
#include "capture/CaptureHudPalette.h"
#include "capture/FloatingGlassBar.h"
#include "capture/ScrollCapture.h"
#include "capture/ShortcutHintOverlay.h"
#include "core/config/ConfigManager.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DxgiMemoryTrim.h"
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"
#include "core/utils/RuntimeCapabilities.h"
#include <dwmapi.h>
#include <imm.h>
#include <opencv2/imgproc.hpp>
#include <windowsx.h>
#include <algorithm>
#include <cmath>
#include <cwchar>

#pragma comment(lib, "d2d1.lib")
#pragma comment(lib, "dwrite.lib")
#pragma comment(lib, "imm32.lib")

namespace tools3000::capture {

namespace {

constexpr const wchar_t* kOverlayClassName = L"Tools3000_ScrollCaptureOverlay";
constexpr const wchar_t* kDimBandClassName = L"Tools3000_ScrollCaptureDimBand";
constexpr const wchar_t* kControlClassName = L"Tools3000_ScrollCaptureControlBar";
constexpr const wchar_t* kDockClassName    = L"Tools3000_ScrollCaptureDock";
constexpr const wchar_t* kBannerClassName  = L"Tools3000_ScrollStatusBanner";

constexpr UINT kMsgDismissPopover   = WM_APP + 0x51;
constexpr UINT kMsgCropNudge        = WM_APP + 0x52;

constexpr int kHotkeyIdTogglePause     = ScrollCaptureHotkeyIds::kTogglePause;
constexpr int kHotkeyIdConfirm         = ScrollCaptureHotkeyIds::kConfirm;
constexpr int kHotkeyIdPin             = ScrollCaptureHotkeyIds::kPin;
constexpr int kHotkeyIdSaveAs          = ScrollCaptureHotkeyIds::kSaveAs;
constexpr int kHotkeyIdCancel          = ScrollCaptureHotkeyIds::kCancel;
constexpr int kHotkeyIdCopy            = ScrollCaptureHotkeyIds::kCopy;
constexpr int kHotkeyIdUndoLastSegment = ScrollCaptureHotkeyIds::kUndoLastSegment;

// 瞬态低级鼠标钩子（0 锁、0 分配、恒放行）：
//   1. 用户真实物理纵向/横向滚轮（非引擎自发 SendInput）立即无感交棒手动就绪态，同时解除裁切边方向键锁定；
//   2. 点击控制栏与弹出菜单之外时异步收起方向/速度弹出层。
LRESULT CALLBACK scrollCaptureWheelHookProc(int nCode, WPARAM wParam, LPARAM lParam) {
    if (nCode == HC_ACTION && lParam != 0) {
        const auto* ms = reinterpret_cast<const MSLLHOOKSTRUCT*>(lParam);
        const bool isInjected = (ms->flags & LLMHF_INJECTED) != 0;
        if (wParam == WM_MOUSEWHEEL || wParam == WM_MOUSEHWHEEL) {
            if (!isInjected && ms->dwExtraInfo != kScrollCaptureWheelExtraTag) {
                if (!ScrollCaptureOverlay::instance().isPointInDockWindow(ms->pt)) {
                    ScrollCapture::instance().notifyUserManualWheelInput();
                    ScrollCaptureOverlay::instance().clearActiveCropEdgeFromHook();
                }
            }
        } else if (wParam == WM_LBUTTONDOWN || wParam == WM_RBUTTONDOWN) {
            if (!isInjected) {
                auto& ov = ScrollCaptureOverlay::instance();
                const bool inCtrlOrPop = ov.isPointInControlOrPopoverWindow(ms->pt);
                const bool inDock = ov.isPointInDockWindow(ms->pt);
                if (!inCtrlOrPop) {
                    ov.postDismissPopoverIfOpen();
                }
                if (!inDock) {
                    ov.clearActiveCropEdgeFromHook();
                }
                // #512：用户左键按下底层窗口（如直接拖动滚动条）时，立即无感交棒手动抓帧态（保持 30Hz 实时拼接）
                if (wParam == WM_LBUTTONDOWN &&
                    ScrollCaptureOverlay::shouldPauseAutoScrollOnManualPointerDown(isInjected, inCtrlOrPop, inDock)) {
                    ScrollCapture::instance().notifyUserManualWheelInput();
                }
            }
        }
    }
    return CallNextHookEx(nullptr, nCode, wParam, lParam);
}

// 瞬态方向键观察钩子（0 锁、无阻塞）：
//   - 若当前有激活的胶片裁切边且未在自动滚动，方向键用于 1px 精调裁切线（Shift+方向键 = 10px）并拦截透传；
//   - 否则放行给底层应用，并立即交棒手动抓帧态。
LRESULT CALLBACK scrollCaptureNavKeyHookProc(int nCode, WPARAM wParam, LPARAM lParam) {
    if (nCode == HC_ACTION && (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN) && lParam != 0) {
        const auto* kb = reinterpret_cast<const KBDLLHOOKSTRUCT*>(lParam);
        const bool isInjected = (kb->flags & LLKHF_INJECTED) != 0;
        if (!isInjected) {
            const DWORD vk = kb->vkCode;
            if (vk == VK_DOWN || vk == VK_UP || vk == VK_LEFT || vk == VK_RIGHT) {
                const bool shiftHeld = (GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0;
                if (ScrollCaptureOverlay::instance().tryDispatchActiveCropNudgeFromHook(static_cast<UINT>(vk), shiftHeld)) {
                    return 1;
                }
                ScrollCapture::instance().notifyUserManualWheelInput();
            } else if (vk == VK_NEXT || vk == VK_PRIOR) {
                ScrollCapture::instance().notifyUserManualWheelInput();
            }
        }
    }
    return CallNextHookEx(nullptr, nCode, wParam, lParam);
}

float scrollOverlayDpiScale(const RECT& rect) {
    POINT center{(rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2};
    return tools3000::core::WinUtils::getUiScaleAtPoint(center);
}

}  // namespace

bool ScrollCaptureOverlay::initialize() {
    HINSTANCE hInst = GetModuleHandleW(nullptr);

    if (!m_hwnd) {
        WNDCLASSEXW wcex = {sizeof(WNDCLASSEXW)};
        wcex.style = CS_HREDRAW | CS_VREDRAW;
        wcex.lpfnWndProc = wndProc;
        wcex.hInstance = hInst;
        wcex.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        wcex.lpszClassName = kOverlayClassName;
        RegisterClassExW(&wcex);

        // 最小包围盒边框窗（FocusAssistAvoidance 铁律）：彻底告别 3456x2160 4K 30MB 虚拟全屏分层窗拷贝风暴，
        // 仅紧紧包裹 m_captureRect + 外扩角标边距，显存与 Win32k UpdateLayeredWindow 带宽直降 85%~98%。
        const int virtX = GetSystemMetrics(SM_XVIRTUALSCREEN);
        const int virtY = GetSystemMetrics(SM_YVIRTUALSCREEN);
        const int virtW = (std::max)(1, GetSystemMetrics(SM_CXVIRTUALSCREEN));
        const int virtH = (std::max)(1, GetSystemMetrics(SM_CYVIRTUALSCREEN));
        const int pad = (std::max)(18, static_cast<int>(std::ceil(18.0f * m_dpiScale)));
        const bool hasCap = (m_captureRect.right > m_captureRect.left && m_captureRect.bottom > m_captureRect.top);
        int ovX = hasCap ? (std::max)(virtX, static_cast<int>(m_captureRect.left) - pad) : virtX;
        int ovY = hasCap ? (std::max)(virtY, static_cast<int>(m_captureRect.top) - pad) : virtY;
        int ovR = hasCap ? (std::min)(virtX + virtW, static_cast<int>(m_captureRect.right) + pad) : (virtX + virtW - 1);
        int ovB = hasCap ? (std::min)(virtY + virtH, static_cast<int>(m_captureRect.bottom) + pad) : (virtY + virtH - 1);
        int ovW = (std::max)(32, ovR - ovX);
        int ovH = (std::max)(32, ovB - ovY);
        if (ovW >= virtW && ovH >= virtH) {
            ovW = (std::max)(32, virtW - 1);
            ovH = (std::max)(32, virtH - 1);
        }
        m_overlayOriginX = ovX;
        m_overlayOriginY = ovY;

        m_hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            kOverlayClassName,
            L"Scroll Capture Overlay",
            WS_POPUP,
            ovX, ovY, ovW, ovH,
            nullptr, nullptr, hInst, nullptr);
        if (!m_hwnd) return false;

        ImmAssociateContextEx(m_hwnd, nullptr, 0);
        SetPropW(m_hwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        tools3000::core::WinUtils::allowWindowCapture(m_hwnd);
    }

    if (!m_controlHwnd) {
        WNDCLASSEXW ctrlClass = {sizeof(WNDCLASSEXW)};
        ctrlClass.style = CS_HREDRAW | CS_VREDRAW;
        ctrlClass.lpfnWndProc = controlWndProc;
        ctrlClass.hInstance = hInst;
        ctrlClass.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        ctrlClass.lpszClassName = kControlClassName;
        RegisterClassExW(&ctrlClass);

        m_controlHwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            kControlClassName,
            L"Scroll Capture Controls",
            WS_POPUP,
            0, 0, 1, 1,
            nullptr, nullptr, hInst, nullptr);
        if (!m_controlHwnd) return false;

        ImmAssociateContextEx(m_controlHwnd, nullptr, 0);
        SetPropW(m_controlHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        {
            LONG_PTR exStyle = GetWindowLongPtrW(m_controlHwnd, GWL_EXSTYLE);
            constexpr LONG_PTR interactiveRequired =
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            exStyle = (exStyle | interactiveRequired) &
                      ~static_cast<LONG_PTR>(WS_EX_TRANSPARENT | WS_EX_APPWINDOW);
            SetWindowLongPtrW(m_controlHwnd, GWL_EXSTYLE, exStyle);
            const BOOL disableTransitions = TRUE;
            DwmSetWindowAttribute(m_controlHwnd, DWMWA_TRANSITIONS_FORCEDISABLED,
                                  &disableTransitions, sizeof(disableTransitions));
        }
        // 控制栏采用 UpdateLayeredWindow 预乘透明柔和阴影管线，严禁调用 SetLayeredWindowAttributes 造成互斥失败
        m_controlCaptureExcluded = tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_controlHwnd, true);
    }

    if (!m_dockHwnd) {
        WNDCLASSEXW dockClass = {sizeof(WNDCLASSEXW)};
        dockClass.style = CS_HREDRAW | CS_VREDRAW;
        dockClass.lpfnWndProc = dockWndProc;
        dockClass.hInstance = hInst;
        dockClass.hCursor = LoadCursorW(nullptr, IDC_ARROW);
        dockClass.lpszClassName = kDockClassName;
        RegisterClassExW(&dockClass);

        m_dockHwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            kDockClassName,
            L"Scroll Capture Filmstrip Dock",
            WS_POPUP,
            0, 0, 1, 1,
            nullptr, nullptr, hInst, nullptr);
        if (!m_dockHwnd) return false;

        ImmAssociateContextEx(m_dockHwnd, nullptr, 0);
        SetPropW(m_dockHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        {
            LONG_PTR exStyle = GetWindowLongPtrW(m_dockHwnd, GWL_EXSTYLE);
            constexpr LONG_PTR interactiveRequired =
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            exStyle = (exStyle | interactiveRequired) &
                      ~static_cast<LONG_PTR>(WS_EX_TRANSPARENT | WS_EX_APPWINDOW);
            SetWindowLongPtrW(m_dockHwnd, GWL_EXSTYLE, exStyle);
            const BOOL disableTransitions = TRUE;
            DwmSetWindowAttribute(m_dockHwnd, DWMWA_TRANSITIONS_FORCEDISABLED,
                                  &disableTransitions, sizeof(disableTransitions));
        }
        SetLayeredWindowAttributes(m_dockHwnd, 0, 250, LWA_ALPHA);
        m_dockCaptureExcluded = tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_dockHwnd, true);
    }

    if (!createResources()) return false;
    return true;
}

void ScrollCaptureOverlay::applyTransientOverlayShield(bool active) {
    if (!active) return;
    if (HWND toastHwnd = FindWindowW(L"Tools3000_ToastOverlay", nullptr)) {
        if (IsWindowVisible(toastHwnd)) {
            SendMessageW(toastHwnd, WM_APP + 0x31, 0, 0);
            ShowWindow(toastHwnd, SW_HIDE);
        }
        tools3000::core::WinUtils::allowWindowCapture(toastHwnd);
    }
    if (HWND keycastHwnd = FindWindowW(L"Tools3000_KeycastOverlay", nullptr)) {
        tools3000::core::WinUtils::allowWindowCapture(keycastHwnd);
    }
    if (HWND hintHwnd = FindWindowW(L"Tools3000_ShortcutHintOverlay", nullptr)) {
        if (IsWindowVisible(hintHwnd)) {
            ShortcutHintOverlay::instance().hide();
        }
        tools3000::core::WinUtils::allowWindowCapture(hintHwnd);
    }
}

void ScrollCaptureOverlay::syncPauseHotkeyWithRuntimeState() {
    if (!m_hotkeysRegistered) return;
    auto& kh = tools3000::core::KeyboardHook::instance();
    const auto state = ScrollCapture::instance().runtimeState();
    const bool wantSpacePause = !ScrollCapture::instance().isRunning() ||
                                state == ScrollRuntimeState::Idle ||
                                state == ScrollRuntimeState::AutoScrolling;
    const auto& key = bindings::get("long.pause");
    if (wantSpacePause && !m_spaceHotkeyRegistered && key.isBound()) {
        kh.registerHookHotkey(kHotkeyIdTogglePause, {static_cast<core::ModKey>(key.toWin32ModMask()), static_cast<UINT>(key.vk)},
                              "ScrollCapture.TogglePause", []() {
                                  if (ScrollCapture::instance().isRunning()) {
                                      ScrollCapture::instance().pause();
                                      ScrollCaptureOverlay::instance().syncPauseHotkeyWithRuntimeState();
                                      ScrollCaptureOverlay::instance().renderControlBar(true);
                                  }
                              }, /*highPriority=*/true);
        m_spaceHotkeyRegistered = true;
    } else if (!wantSpacePause && m_spaceHotkeyRegistered) {
        kh.unregisterHookHotkey(kHotkeyIdTogglePause);
        m_spaceHotkeyRegistered = false;
    }
}

void ScrollCaptureOverlay::registerTransientHotkeys() {
    if (m_hotkeysRegistered) return;
    auto& kh = tools3000::core::KeyboardHook::instance();
    kh.install();

    const auto specs = transientHotkeySpecs(true);
    for (const auto& spec : specs) {
        const tools3000::core::HotkeyDef def{
            static_cast<tools3000::core::ModKey>(spec.modifiers),
            spec.vk
        };
        if (spec.isTogglePause) {
            kh.registerHookHotkey(spec.id, def, spec.name, []() {
                if (ScrollCapture::instance().isRunning()) {
                    ScrollCapture::instance().pause();
                    ScrollCaptureOverlay::instance().syncPauseHotkeyWithRuntimeState();
                    ScrollCaptureOverlay::instance().renderControlBar(true);
                }
            }, /*highPriority=*/true);
            m_spaceHotkeyRegistered = true;
        } else if (spec.finishAction == ScrollFinishAction::Cancelled) {
            kh.registerHookHotkey(spec.id, def, spec.name, []() {
                if (ScrollCapture::instance().isRunning()) {
                    ScrollCapture::instance().requestCancel();
                }
            }, /*highPriority=*/true);
        } else {
            const ScrollFinishAction action = spec.finishAction;
            kh.registerHookHotkey(spec.id, def, spec.name, [action]() {
                if (ScrollCapture::instance().isRunning()) {
                    ScrollCapture::instance().requestFinish(action);
                }
            }, /*highPriority=*/true);
        }
    }

    const auto& undo = bindings::get("long.undo");
    if (undo.isBound()) {
        kh.registerHookHotkey(
            kHotkeyIdUndoLastSegment,
            {static_cast<core::ModKey>(undo.toWin32ModMask()), static_cast<UINT>(undo.vk)},
            "ScrollCapture.UndoLastSegment",
            []() {
                if (ScrollCapture::instance().isRunning() && ScrollCapture::instance().undoLastSegment()) {
                    auto& ov = ScrollCaptureOverlay::instance();
                    ov.syncPauseHotkeyWithRuntimeState();
                    ov.syncFilmstripFromEngine();
                    ov.renderControlBar(true);
                    ov.renderDock(true);
                }
            },
            /*highPriority=*/true);
    }
    m_hotkeysRegistered = true;
    syncPauseHotkeyWithRuntimeState();
}

void ScrollCaptureOverlay::unregisterTransientHotkeys() {
    if (!m_hotkeysRegistered) return;
    auto& kh = tools3000::core::KeyboardHook::instance();
    kh.unregisterHookHotkey(kHotkeyIdTogglePause);
    kh.unregisterHookHotkey(kHotkeyIdConfirm);
    kh.unregisterHookHotkey(kHotkeyIdPin);
    kh.unregisterHookHotkey(kHotkeyIdSaveAs);
    kh.unregisterHookHotkey(kHotkeyIdCopy);
    kh.unregisterHookHotkey(kHotkeyIdCancel);
    kh.unregisterHookHotkey(kHotkeyIdUndoLastSegment);
    m_spaceHotkeyRegistered = false;
    m_hotkeysRegistered = false;
}

void ScrollCaptureOverlay::releaseLayeredDib(LayeredDibCache& cache) noexcept {
    if (cache.memDc && cache.oldBmp) {
        SelectObject(cache.memDc, cache.oldBmp);
        cache.oldBmp = nullptr;
    }
    if (cache.dib) {
        DeleteObject(cache.dib);
        cache.dib = nullptr;
    }
    cache.bits = nullptr;
    if (cache.memDc) {
        DeleteDC(cache.memDc);
        cache.memDc = nullptr;
    }
    cache.width = 0;
    cache.height = 0;
}

bool ScrollCaptureOverlay::ensureLayeredDib(HDC screenDc, int width, int height, LayeredDibCache& cache) noexcept {
    if (!screenDc || width <= 0 || height <= 0 || width > 32768 || height > 32768) {
        return false;
    }
    const uint64_t totalBytes = static_cast<uint64_t>(width) * static_cast<uint64_t>(height) * 4ULL;
    if (totalBytes == 0 || totalBytes > (512ULL * 1024ULL * 1024ULL)) {
        return false;
    }
    if (cache.memDc && cache.dib && cache.bits && cache.width == width && cache.height == height) {
        std::memset(cache.bits, 0, static_cast<std::size_t>(totalBytes));
        return true;
    }

    releaseLayeredDib(cache);
    HDC memDc = CreateCompatibleDC(screenDc);
    if (!memDc) return false;

    BITMAPINFO bmi = {};
    bmi.bmiHeader.biSize = sizeof(BITMAPINFOHEADER);
    bmi.bmiHeader.biWidth = width;
    bmi.bmiHeader.biHeight = -height;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    void* bits = nullptr;
    HBITMAP dib = CreateDIBSection(screenDc, &bmi, DIB_RGB_COLORS, &bits, nullptr, 0);
    if (!dib || !bits) {
        if (dib) DeleteObject(dib);
        DeleteDC(memDc);
        return false;
    }

    HGDIOBJ oldBmp = SelectObject(memDc, dib);
    if (!oldBmp || oldBmp == HGDI_ERROR) {
        DeleteObject(dib);
        DeleteDC(memDc);
        return false;
    }

    cache.memDc = memDc;
    cache.dib = dib;
    cache.oldBmp = oldBmp;
    cache.bits = bits;
    cache.width = width;
    cache.height = height;
    return true;
}

void ScrollCaptureOverlay::handleMainTargetDeviceLost() noexcept {
    m_d2dBitmap.Reset();
    m_brushFlash.Reset();
    m_brushBorder.Reset();
    m_brushBg.Reset();
    m_renderTarget.Reset();
    m_previewDirty = true;
    m_overlayBorderDirty = true;
}

void ScrollCaptureOverlay::handleControlTargetDeviceLost() noexcept {
    m_ctrlPanelBg.Reset();
    m_ctrlPanelBorder.Reset();
    m_ctrlPanelInnerHighlight.Reset();
    m_ctrlDividerBrush.Reset();
    m_ctrlTextPrimary.Reset();
    m_ctrlTextSecondary.Reset();
    m_ctrlTextOnPrimary.Reset();
    m_ctrlDotBrush.Reset();
    m_ctrlBtnHoverBg.Reset();
    m_ctrlBtnPressBg.Reset();
    m_ctrlKeycapBg.Reset();
    m_ctrlKeycapPrimaryBg.Reset();
    m_ctrlAccentBg.Reset();
    m_ctrlAccentHoverBg.Reset();
    m_ctrlDangerHoverBg.Reset();
    m_ctrlDangerIconBrush.Reset();
    m_ctrlIconDefault.Reset();
    m_ctrlIconHover.Reset();
    m_ctrlDisabledBrush.Reset();
    m_controlBackdropCache.reset();
    tools3000::core::gpu::trimD2DRenderTargetResources(m_controlRenderTarget.Get());
    m_controlRenderTarget.Reset();
    m_controlBarDirty = true;
}

void ScrollCaptureOverlay::handleDockTargetDeviceLost() noexcept {
    m_dockBitmap.Reset();
    m_dockPanelBg.Reset();
    m_dockPanelBorder.Reset();
    m_dockViewportBg.Reset();
    m_dockCropMaskBrush.Reset();
    m_dockTextPrimary.Reset();
    m_dockTextSecondary.Reset();
    m_dockTextOnPrimary.Reset();
    m_dockAccentBrush.Reset();
    m_dockAccentHoverBrush.Reset();
    m_dockBtnBg.Reset();
    m_dockBtnHoverBg.Reset();
    m_dockBtnPressBg.Reset();
    m_dockHandleFill.Reset();
    m_dockHandleGrip.Reset();
    m_dockHatchBrush.Reset();
    m_dockJumpPillBg.Reset();
    m_dockJumpPillHoverBg.Reset();
    m_dockBadgeBg.Reset();
    m_dockBadgeBorder.Reset();
    m_dockBadgeFg.Reset();
    m_dockScrollTrackBrush.Reset();
    m_dockRadarFillBrush.Reset();
    m_dockRadarStrokeBrush.Reset();
    m_dockRadarFlashFillBrush.Reset();
    m_dockRadarFlashStrokeBrush.Reset();
    tools3000::core::gpu::trimD2DRenderTargetResources(m_dockRenderTarget.Get());
    m_dockRenderTarget.Reset();
    m_dockBitmapDirty = true;
    m_dockDirty = true;
}

void ScrollCaptureOverlay::handleLoupeTargetDeviceLost() noexcept {
    m_loupeSliceBitmap.Reset();
    m_loupeBgBr.Reset();
    m_loupeFooterBgBr.Reset();
    m_loupeDividerBr.Reset();
    m_loupeBorderBr.Reset();
    m_loupeDimBr.Reset();
    m_loupeCutLineBr.Reset();
    m_loupeCutHaloBr.Reset();
    m_loupeTextPrimaryBr.Reset();
    m_loupeTextMutedBr.Reset();
    m_loupeAccentTextBr.Reset();
    tools3000::core::gpu::trimD2DRenderTargetResources(m_loupeRenderTarget.Get());
    m_loupeRenderTarget.Reset();
    m_loupeHasValidSourceSlice = false;
}

void ScrollCaptureOverlay::handlePopoverTargetDeviceLost() noexcept {
    m_popoverBackdropCache.reset();
    tools3000::core::gpu::trimD2DRenderTargetResources(m_popoverRenderTarget.Get());
    m_popoverRenderTarget.Reset();
}

void ScrollCaptureOverlay::handleTooltipTargetDeviceLost() noexcept {
    m_tooltipBackdropCache.reset();
    tools3000::core::gpu::trimD2DRenderTargetResources(m_tooltipRenderTarget.Get());
    m_tooltipRenderTarget.Reset();
}

void ScrollCaptureOverlay::handleBannerTargetDeviceLost() noexcept {
    tools3000::core::gpu::trimD2DRenderTargetResources(m_bannerRenderTarget.Get());
    m_bannerRenderTarget.Reset();
}

void ScrollCaptureOverlay::installTransientWheelHook() {
    if (!m_wheelHook) m_wheelHook = SetWindowsHookExW(WH_MOUSE_LL, scrollCaptureWheelHookProc, GetModuleHandleW(nullptr), 0);
    if (!m_navKeyHook) m_navKeyHook = SetWindowsHookExW(WH_KEYBOARD_LL, scrollCaptureNavKeyHookProc, GetModuleHandleW(nullptr), 0);
}

void ScrollCaptureOverlay::uninstallTransientWheelHook() noexcept {
    if (m_wheelHook) { UnhookWindowsHookEx(m_wheelHook); m_wheelHook = nullptr; }
    if (m_navKeyHook) { UnhookWindowsHookEx(m_navKeyHook); m_navKeyHook = nullptr; }
}

void ScrollCaptureOverlay::hide() {
    stopDockAutoScrollTimer();
    destroyCutLoupe();
    destroyPopover();
    destroyTooltip();
    destroyStatusBanner();
    uninstallTransientWheelHook();
    if (m_overlayVisibleFlag) {
        m_overlayVisibleFlag = false;
        tools3000::core::KeyboardHook::instance().setScrollCaptureOverlayVisible(false);
    }
    unregisterTransientHotkeys();
    applyTransientOverlayShield(false);

    if (m_dockHwnd) {
        if (GetCapture() == m_dockHwnd) ReleaseCapture();
        DestroyWindow(m_dockHwnd);
        m_dockHwnd = nullptr;
    }
    m_controlBackdropCache.reset();
    m_popoverBackdropCache.reset();
    m_tooltipBackdropCache.reset();
    if (m_controlHwnd) {
        if (GetCapture() == m_controlHwnd) ReleaseCapture();
        DestroyWindow(m_controlHwnd);
        m_controlHwnd = nullptr;
    }
    if (m_hwnd) {
        KillTimer(m_hwnd, 1);
        DestroyWindow(m_hwnd);
        m_hwnd = nullptr;
    }
    destroyDimBands();
    m_controlScreenRect.store(RECT{});
    m_dockScreenRect.store(RECT{});
    m_popoverScreenRect.store(RECT{});
    m_lastTopmostCheckTickMs = 0;
    m_lastTopmostBlockerHwnd = nullptr;
    m_unbeatableTopmostHwnds.clear();
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_preview.release();
        m_previewDirty = false;
        m_d2dBitmap.Reset();
        m_dockFilmstripBgra.release();
        m_dockFullImgW = 0;
        m_dockFullImgH = 0;
        m_dockFilmstripRevision = 0;
        m_dockBitmapDirty = false;
        m_frameCount = 0;
    }
    m_userDraggedControlBar = false;
    m_draggingControlBar = false;
    m_dockVisible = false;
    m_dockOrientation = 0;
    m_dockCropTopRow = 0;
    m_dockCropBottomRow = 0;
    m_dockCropLeftCol = 0;
    m_dockCropRightCol = 0;
    m_dockCropModified = false;
    m_dockScrollOffsetPx = 0.0f;
    m_dockScrollOffsetXPx = 0.0f;
    m_dockAutoFollowBottom = true;
    m_dockDraggingHandle = 0;
    m_activeCropEdge.store(0, std::memory_order_release);
    m_dockAutoScrollTimerActive = false;
    m_dockLastDragClientX = 0.0f;
    m_dockLastDragClientY = 0.0f;
    m_dockDraggingScroll = false;
    m_dockHovered = ScrollDockHitTarget::None;
    m_dockPressed = ScrollDockHitTarget::None;
    m_dockTrackingMouseLeave = false;
    m_dockDirty = true;
    m_lastRenderedRadar = {};
    m_hoveredBtn = ControlButtonId::None;
    m_pressedBtn = ControlButtonId::None;
    m_hoveredGrip = false;
    m_hoveredStatus = false;
    m_trackingMouseLeave = false;
    m_finishRequested = false;
    m_layoutCacheValid = false;
    m_controlBarDirty = true;
    m_wasOverlapLost = false;
    m_resyncFlashUntilMs = 0;
    m_briefBannerUntilMs = 0;
    m_briefBannerText.clear();
    m_lastTopmostCheckTickMs = 0;
    m_lastTopmostBlockerHwnd = nullptr;
    m_unbeatableTopmostHwnds.clear();
    resetOverlayBorderDirtyState();

    handleBannerTargetDeviceLost();
    handleTooltipTargetDeviceLost();
    handlePopoverTargetDeviceLost();
    handleLoupeTargetDeviceLost();
    handleDockTargetDeviceLost();
    handleControlTargetDeviceLost();
    m_roundStrokeStyle.Reset();
    m_loupeDashStrokeStyle.Reset();

    handleMainTargetDeviceLost();
    m_tabularTypography.Reset();
    m_statusFormat.Reset();
    m_metricsFormat.Reset();
    m_btnLabelFormat.Reset();
    m_keycapFormat.Reset();
    m_badgeFormat.Reset();
    m_dwriteFactory.Reset();
    m_d2dFactory.Reset();

    releaseLayeredDib(m_controlDibCache);
    releaseLayeredDib(m_overlayDibCache);
}

void ScrollCaptureOverlay::reloadTheme() {
    if (!m_hwnd && !m_controlHwnd && !m_dockHwnd) return;
    if (core::RuntimeCapabilities::current().highContrast) destroyDimBands();
    if (!createResources()) return;
    m_controlBarDirty = true;
    m_dockDirty = true;
    renderControlBar(true);
    renderDock(true);
    if (m_popoverVisible) renderPopover();
    if (m_tooltipVisible) renderTooltip();
    render();
}

bool ScrollCaptureOverlay::createResources() {
    if (!m_d2dFactory) {
        if (FAILED(tools3000::core::gpu::acquireSharedD2DFactory(m_d2dFactory.GetAddressOf()))) {
            return false;
        }
    }
    if (!m_dwriteFactory) {
        if (FAILED(DWriteCreateFactory(
                DWRITE_FACTORY_TYPE_SHARED, __uuidof(IDWriteFactory),
                reinterpret_cast<IUnknown**>(m_dwriteFactory.GetAddressOf())))) {
            return false;
        }
    }
    if (!m_tabularTypography && m_dwriteFactory) {
        if (SUCCEEDED(m_dwriteFactory->CreateTypography(&m_tabularTypography)) && m_tabularTypography) {
            DWRITE_FONT_FEATURE feat{DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, 1};
            m_tabularTypography->AddFontFeature(feat);
        }
    }

    if (!m_roundStrokeStyle) {
        D2D1_STROKE_STYLE_PROPERTIES ssp = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
            D2D1_LINE_JOIN_ROUND);
        m_d2dFactory->CreateStrokeStyle(ssp, nullptr, 0, &m_roundStrokeStyle);
    }
    if (!m_loupeDashStrokeStyle) {
        const float dashes[] = {4.0f, 3.0f};
        D2D1_STROKE_STYLE_PROPERTIES dashProps = D2D1::StrokeStyleProperties(
            D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_ROUND,
            D2D1_LINE_JOIN_ROUND, 4.0f, D2D1_DASH_STYLE_CUSTOM, 0.0f);
        m_d2dFactory->CreateStrokeStyle(dashProps, dashes, 2, &m_loupeDashStrokeStyle);
    }

    auto props = D2D1::RenderTargetProperties(
        D2D1_RENDER_TARGET_TYPE_DEFAULT,
        D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
        96.0f, 96.0f, D2D1_RENDER_TARGET_USAGE_GDI_COMPATIBLE, D2D1_FEATURE_LEVEL_DEFAULT);

    if (!m_renderTarget) {
        if (FAILED(m_d2dFactory->CreateDCRenderTarget(&props, &m_renderTarget))) return false;
    }

    const auto pal = FloatingGlassBar::resolveThemePalette();
    m_brushFlash.Reset();
    m_brushBorder.Reset();
    m_brushBg.Reset();
    m_renderTarget->CreateSolidColorBrush(D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f), &m_brushFlash);
    m_renderTarget->CreateSolidColorBrush(pal.accent, &m_brushBorder);
    m_renderTarget->CreateSolidColorBrush(pal.panelBg, &m_brushBg);

    if (m_controlHwnd && !m_controlRenderTarget) {
        D2D1_RENDER_TARGET_PROPERTIES ctrlRtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_PREMULTIPLIED),
            96.0f, 96.0f,
            D2D1_RENDER_TARGET_USAGE_NONE,
            D2D1_FEATURE_LEVEL_DEFAULT);
        if (FAILED(m_d2dFactory->CreateDCRenderTarget(&ctrlRtProps, &m_controlRenderTarget))) {
            return false;
        }
        m_controlRenderTarget->SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        // 预乘透明表面强制灰度抗锯齿，杜绝 ClearType 写 0-alpha 破洞
        m_controlRenderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    }

    m_ctrlPanelBg.Reset();
    m_ctrlPanelBorder.Reset();
    m_ctrlPanelInnerHighlight.Reset();
    m_ctrlDividerBrush.Reset();
    m_ctrlTextPrimary.Reset();
    m_ctrlTextSecondary.Reset();
    m_ctrlTextOnPrimary.Reset();
    m_ctrlDotBrush.Reset();
    m_ctrlBtnHoverBg.Reset();
    m_ctrlBtnPressBg.Reset();
    m_ctrlKeycapBg.Reset();
    m_ctrlKeycapPrimaryBg.Reset();
    m_ctrlAccentBg.Reset();
    m_ctrlAccentHoverBg.Reset();
    m_ctrlDangerHoverBg.Reset();
    m_ctrlDangerIconBrush.Reset();
    m_ctrlIconDefault.Reset();
    m_ctrlIconHover.Reset();
    m_ctrlDisabledBrush.Reset();

    if (m_controlRenderTarget) {
        const float accentLum = 0.2126f * pal.accent.r + 0.7152f * pal.accent.g + 0.0722f * pal.accent.b;
        const D2D1_COLOR_F onPrimary = accentLum > 0.68f
            ? D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 1.0f)
            : D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        const D2D1_COLOR_F accentHover = D2D1::ColorF(
            std::clamp(pal.accent.r + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            std::clamp(pal.accent.g + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            std::clamp(pal.accent.b + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            1.0f);
        const D2D1_COLOR_F opaquePanelBg = D2D1::ColorF(pal.panelBg.r, pal.panelBg.g, pal.panelBg.b, 1.0f);
        m_controlRenderTarget->CreateSolidColorBrush(opaquePanelBg, &m_ctrlPanelBg);
        m_controlRenderTarget->CreateSolidColorBrush(pal.panelOuterBorder, &m_ctrlPanelBorder);
        m_controlRenderTarget->CreateSolidColorBrush(pal.panelInnerHighlight, &m_ctrlPanelInnerHighlight);
        m_controlRenderTarget->CreateSolidColorBrush(pal.divider, &m_ctrlDividerBrush);
        m_controlRenderTarget->CreateSolidColorBrush(pal.textPrimary, &m_ctrlTextPrimary);
        m_controlRenderTarget->CreateSolidColorBrush(pal.textSecondary, &m_ctrlTextSecondary);
        m_controlRenderTarget->CreateSolidColorBrush(onPrimary, &m_ctrlTextOnPrimary);
        m_controlRenderTarget->CreateSolidColorBrush(pal.hoverBg, &m_ctrlBtnHoverBg);
        m_controlRenderTarget->CreateSolidColorBrush(pal.pressBg, &m_ctrlBtnPressBg);
        m_controlRenderTarget->CreateSolidColorBrush(
            pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.10f) : CaptureHudPalette::kChipAccentBg, &m_ctrlKeycapBg);
        m_controlRenderTarget->CreateSolidColorBrush(
            accentLum > 0.68f ? D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 0.14f)
                              : D2D1::ColorF(0.0f, 0.0f, 0.0f, 0.18f),
            &m_ctrlKeycapPrimaryBg);
        m_controlRenderTarget->CreateSolidColorBrush(pal.accent, &m_ctrlAccentBg);
        m_controlRenderTarget->CreateSolidColorBrush(accentHover, &m_ctrlAccentHoverBg);
        m_controlRenderTarget->CreateSolidColorBrush(
            D2D1::ColorF(0.94f, 0.26f, 0.26f, pal.isDark ? 0.18f : 0.12f), &m_ctrlDangerHoverBg);
        m_controlRenderTarget->CreateSolidColorBrush(pal.dangerText, &m_ctrlDangerIconBrush);
        m_controlRenderTarget->CreateSolidColorBrush(D2D1::ColorF(0.13f, 0.80f, 0.42f, 1.0f), &m_ctrlDotBrush);
        m_controlRenderTarget->CreateSolidColorBrush(pal.iconDefault, &m_ctrlIconDefault);
        m_controlRenderTarget->CreateSolidColorBrush(pal.iconHover, &m_ctrlIconHover);
        D2D1_COLOR_F disabledCol = pal.iconDefault;
        disabledCol.a = pal.isDark ? 0.34f : 0.36f;
        m_controlRenderTarget->CreateSolidColorBrush(disabledCol, &m_ctrlDisabledBrush);
    }

    if (m_dockHwnd && !m_dockRenderTarget) {
        RECT dockRc{};
        GetClientRect(m_dockHwnd, &dockRc);
        const UINT32 dw = static_cast<UINT32>((std::max<LONG>)(1, dockRc.right - dockRc.left));
        const UINT32 dh = static_cast<UINT32>((std::max<LONG>)(1, dockRc.bottom - dockRc.top));
        D2D1_RENDER_TARGET_PROPERTIES hwndRtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
            96.0f, 96.0f);
        D2D1_HWND_RENDER_TARGET_PROPERTIES hwndProps = D2D1::HwndRenderTargetProperties(
            m_dockHwnd, D2D1::SizeU(dw, dh));
        if (FAILED(m_d2dFactory->CreateHwndRenderTarget(hwndRtProps, hwndProps, &m_dockRenderTarget))) {
            return false;
        }
        m_dockRenderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
    }

    m_dockPanelBg.Reset();
    m_dockPanelBorder.Reset();
    m_dockViewportBg.Reset();
    m_dockCropMaskBrush.Reset();
    m_dockTextPrimary.Reset();
    m_dockTextSecondary.Reset();
    m_dockTextOnPrimary.Reset();
    m_dockAccentBrush.Reset();
    m_dockAccentHoverBrush.Reset();
    m_dockBtnBg.Reset();
    m_dockBtnHoverBg.Reset();
    m_dockBtnPressBg.Reset();
    m_dockHandleFill.Reset();
    m_dockHandleGrip.Reset();
    m_dockHatchBrush.Reset();
    m_dockJumpPillBg.Reset();
    m_dockJumpPillHoverBg.Reset();
    m_dockBadgeBg.Reset();
    m_dockBadgeBorder.Reset();
    m_dockBadgeFg.Reset();
    m_dockScrollTrackBrush.Reset();
    m_dockRadarFillBrush.Reset();
    m_dockRadarStrokeBrush.Reset();
    m_dockRadarFlashFillBrush.Reset();
    m_dockRadarFlashStrokeBrush.Reset();

    if (m_dockRenderTarget) {
        const float accentLum = 0.2126f * pal.accent.r + 0.7152f * pal.accent.g + 0.0722f * pal.accent.b;
        const D2D1_COLOR_F onPrimary = accentLum > 0.68f
            ? D2D1::ColorF(15.0f / 255.0f, 23.0f / 255.0f, 42.0f / 255.0f, 1.0f)
            : D2D1::ColorF(1.0f, 1.0f, 1.0f, 1.0f);
        const D2D1_COLOR_F accentHover = D2D1::ColorF(
            std::clamp(pal.accent.r + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            std::clamp(pal.accent.g + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            std::clamp(pal.accent.b + (pal.isDark ? 0.06f : -0.05f), 0.0f, 1.0f),
            1.0f);
        const D2D1_COLOR_F opaqueBg = D2D1::ColorF(pal.panelBg.r, pal.panelBg.g, pal.panelBg.b, 1.0f);
        const D2D1_COLOR_F vpBg = pal.isDark
            ? D2D1::ColorF(0.06f, 0.07f, 0.10f, 1.0f)
            : D2D1::ColorF(0.94f, 0.955f, 0.975f, 1.0f);
        const D2D1_COLOR_F btnBg = pal.isDark
            ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.07f)
            : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.05f);
        // 柔和半透明遮罩（不沉重刺眼）
        const D2D1_COLOR_F scrimCol = pal.isDark
            ? D2D1::ColorF(0.02f, 0.04f, 0.08f, 0.48f)
            : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.36f);
        // 主题自适应精工微晶裁切角标（浅色主题下采用冷白磨砂而非刺眼纯黑胶囊）
        const D2D1_COLOR_F badgeBg = pal.isDark
            ? D2D1::ColorF(0.11f, 0.14f, 0.20f, 0.90f)
            : D2D1::ColorF(0.97f, 0.98f, 0.995f, 0.92f);
        const D2D1_COLOR_F badgeBorder = pal.isDark
            ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.14f)
            : D2D1::ColorF(0.06f, 0.09f, 0.16f, 0.14f);
        const D2D1_COLOR_F badgeFg = pal.isDark
            ? D2D1::ColorF(0.95f, 0.96f, 0.99f, 0.96f)
            : D2D1::ColorF(0.10f, 0.14f, 0.22f, 0.95f);
        const D2D1_COLOR_F jumpBg = pal.isDark
            ? D2D1::ColorF(0.10f, 0.13f, 0.20f, 0.92f)
            : D2D1::ColorF(0.98f, 0.99f, 1.0f, 0.94f);
        const D2D1_COLOR_F jumpHov = pal.isDark
            ? D2D1::ColorF(0.16f, 0.21f, 0.30f, 0.96f)
            : D2D1::ColorF(0.93f, 0.96f, 1.0f, 0.98f);
        const D2D1_COLOR_F handleGlass = pal.isDark
            ? D2D1::ColorF(0.16f, 0.20f, 0.28f, 0.96f)
            : D2D1::ColorF(0.99f, 0.995f, 1.0f, 0.98f);
        const D2D1_COLOR_F handleGrip = pal.isDark
            ? D2D1::ColorF(0.90f, 0.93f, 0.98f, 0.85f)
            : D2D1::ColorF(0.24f, 0.30f, 0.40f, 0.78f);

        m_dockRenderTarget->CreateSolidColorBrush(opaqueBg, &m_dockPanelBg);
        m_dockRenderTarget->CreateSolidColorBrush(pal.panelBorder, &m_dockPanelBorder);
        m_dockRenderTarget->CreateSolidColorBrush(vpBg, &m_dockViewportBg);
        m_dockRenderTarget->CreateSolidColorBrush(scrimCol, &m_dockCropMaskBrush);
        m_dockRenderTarget->CreateSolidColorBrush(pal.textPrimary, &m_dockTextPrimary);
        m_dockRenderTarget->CreateSolidColorBrush(pal.textSecondary, &m_dockTextSecondary);
        m_dockRenderTarget->CreateSolidColorBrush(onPrimary, &m_dockTextOnPrimary);
        m_dockRenderTarget->CreateSolidColorBrush(pal.accent, &m_dockAccentBrush);
        m_dockRenderTarget->CreateSolidColorBrush(accentHover, &m_dockAccentHoverBrush);
        m_dockRenderTarget->CreateSolidColorBrush(btnBg, &m_dockBtnBg);
        m_dockRenderTarget->CreateSolidColorBrush(pal.hoverBg, &m_dockBtnHoverBg);
        m_dockRenderTarget->CreateSolidColorBrush(pal.pressBg, &m_dockBtnPressBg);
        m_dockRenderTarget->CreateSolidColorBrush(handleGlass, &m_dockHandleFill);
        m_dockRenderTarget->CreateSolidColorBrush(handleGrip, &m_dockHandleGrip);
        m_dockRenderTarget->CreateSolidColorBrush(
            pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.10f) : D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.18f),
            &m_dockHatchBrush);
        m_dockRenderTarget->CreateSolidColorBrush(jumpBg, &m_dockJumpPillBg);
        m_dockRenderTarget->CreateSolidColorBrush(jumpHov, &m_dockJumpPillHoverBg);
        m_dockRenderTarget->CreateSolidColorBrush(badgeBg, &m_dockBadgeBg);
        m_dockRenderTarget->CreateSolidColorBrush(badgeBorder, &m_dockBadgeBorder);
        m_dockRenderTarget->CreateSolidColorBrush(badgeFg, &m_dockBadgeFg);
        m_dockRenderTarget->CreateSolidColorBrush(
            pal.isDark ? D2D1::ColorF(1.0f, 1.0f, 1.0f, 0.08f) : D2D1::ColorF(0.05f, 0.08f, 0.15f, 0.08f),
            &m_dockScrollTrackBrush);
        const D2D1_COLOR_F radarFill = D2D1::ColorF(
            pal.accent.r, pal.accent.g, pal.accent.b, pal.isDark ? 0.14f : 0.11f);
        const D2D1_COLOR_F radarStroke = D2D1::ColorF(
            pal.accent.r, pal.accent.g, pal.accent.b, 0.86f);
        const D2D1_COLOR_F radarFlashFill = D2D1::ColorF(
            0.13f, 0.80f, 0.44f, pal.isDark ? 0.19f : 0.14f);
        const D2D1_COLOR_F radarFlashStroke = D2D1::ColorF(
            0.13f, 0.80f, 0.44f, 0.94f);
        m_dockRenderTarget->CreateSolidColorBrush(radarFill, &m_dockRadarFillBrush);
        m_dockRenderTarget->CreateSolidColorBrush(radarStroke, &m_dockRadarStrokeBrush);
        m_dockRenderTarget->CreateSolidColorBrush(radarFlashFill, &m_dockRadarFlashFillBrush);
        m_dockRenderTarget->CreateSolidColorBrush(radarFlashStroke, &m_dockRadarFlashStrokeBrush);
        m_dockDirty = true;
    }

    m_statusFormat.Reset();
    m_metricsFormat.Reset();
    m_btnLabelFormat.Reset();
    m_keycapFormat.Reset();
    m_badgeFormat.Reset();
    m_layoutCacheValid = false;
    m_controlBarDirty = true;
    resetOverlayBorderDirtyState();

    const float statusFontPx  = (std::max)(12.0f, 12.2f * m_dpiScale);
    const float metricsFontPx = (std::max)(12.0f, 12.0f * m_dpiScale);
    const float btnFontPx     = (std::max)(12.0f, 12.2f * m_dpiScale);
    const float keycapFontPx  = (std::max)(12.0f, 12.0f * m_dpiScale);

    const wchar_t* uiFont = tools3000::core::resolveInstalledUiFontFamily(m_dwriteFactory.Get());
    const wchar_t* monoFont = tools3000::core::resolveInstalledMonoFontFamily(m_dwriteFactory.Get());
    const wchar_t* localeName = tools3000::core::resolveInstalledUiLocaleNameW();

    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            statusFontPx, localeName, &m_statusFormat))) return false;
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            metricsFontPx, localeName, &m_metricsFormat))) return false;
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            btnFontPx, localeName, &m_btnLabelFormat))) return false;
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            monoFont, nullptr, DWRITE_FONT_WEIGHT_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            keycapFontPx, L"en-US", &m_keycapFormat))) return false;
    if (FAILED(m_dwriteFactory->CreateTextFormat(
            uiFont, nullptr, DWRITE_FONT_WEIGHT_SEMI_BOLD,
            DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL,
            metricsFontPx, localeName, &m_badgeFormat))) return false;

    m_badgeFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    m_badgeFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    m_badgeFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    tools3000::core::applyUiReadingDirection(m_badgeFormat.Get());

    m_statusFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    m_statusFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    m_statusFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    tools3000::core::applyUiReadingDirection(m_statusFormat.Get());
    m_metricsFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    m_metricsFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    m_metricsFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    tools3000::core::applyUiReadingDirection(m_metricsFormat.Get());

    Microsoft::WRL::ComPtr<IDWriteInlineObject> statusEllipsis;
    if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(m_statusFormat.Get(), &statusEllipsis))) {
        DWRITE_TRIMMING trimming{DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
        m_statusFormat->SetTrimming(&trimming, statusEllipsis.Get());
    }
    Microsoft::WRL::ComPtr<IDWriteInlineObject> metricsEllipsis;
    if (SUCCEEDED(m_dwriteFactory->CreateEllipsisTrimmingSign(m_metricsFormat.Get(), &metricsEllipsis))) {
        DWRITE_TRIMMING trimming{DWRITE_TRIMMING_GRANULARITY_CHARACTER, 0, 0};
        m_metricsFormat->SetTrimming(&trimming, metricsEllipsis.Get());
    }

    m_btnLabelFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    tools3000::core::applyUiReadingDirection(m_btnLabelFormat.Get());
    m_keycapFormat->SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
    m_btnLabelFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_LEADING);
    m_btnLabelFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);
    m_keycapFormat->SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER);
    m_keycapFormat->SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER);

    return true;
}

float ScrollCaptureOverlay::measureTextWidth(const std::wstring& text, IDWriteTextFormat* fmt) const {
    if (text.empty() || !m_dwriteFactory || !fmt) return 0.0f;
    Microsoft::WRL::ComPtr<IDWriteTextLayout> layout;
    if (FAILED(m_dwriteFactory->CreateTextLayout(
            text.c_str(), static_cast<UINT32>(text.size()), fmt, 4096.0f, 256.0f, &layout)) || !layout) {
        return static_cast<float>(text.size()) * 12.0f * m_dpiScale;
    }
    DWRITE_TEXT_METRICS metrics{};
    if (FAILED(layout->GetMetrics(&metrics))) {
        return static_cast<float>(text.size()) * 12.0f * m_dpiScale;
    }
    return std::ceil(metrics.widthIncludingTrailingWhitespace);
}

void ScrollCaptureOverlay::showDimBands(const CaptureOverlay* previousOverlay) {
    if (!core::WinUtils::canSafelyExcludeWindowFromCapture() ||
        core::RuntimeCapabilities::current().highContrast) return;
    struct MonitorSlice {
        HMONITOR monitor;
        RECT bounds;
    };
    std::vector<MonitorSlice> monitors;
    const auto collect = [](HMONITOR monitor, HDC, LPRECT, LPARAM param) -> BOOL {
        return core::invokeWinCallbackNoThrow<BOOL>("ScrollCaptureOverlay::showDimBands", FALSE, [&] {
            MONITORINFO info{sizeof(info)};
            if (!GetMonitorInfoW(monitor, &info)) return FALSE;
            auto& slices = *reinterpret_cast<std::vector<MonitorSlice>*>(param);
            if (std::none_of(slices.begin(), slices.end(), [&](const MonitorSlice& slice) {
                    return EqualRect(&slice.bounds, &info.rcMonitor);
                })) {
                slices.push_back({monitor, info.rcMonitor});
            }
            return TRUE;
        });
    };
    if (!EnumDisplayMonitors(nullptr, &m_captureRect, collect, reinterpret_cast<LPARAM>(&monitors)) || monitors.empty()) return;
    WNDCLASSEXW wc{sizeof(WNDCLASSEXW)};
    wc.lpfnWndProc = DefWindowProcW;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.hbrBackground = static_cast<HBRUSH>(GetStockObject(BLACK_BRUSH));
    wc.lpszClassName = kDimBandClassName;
    if (!RegisterClassExW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return;

    m_dimBands.reserve(monitors.size() * 4);
    auto createBand = [&](const RECT& rect, HWND insertAfter) {
        HWND band = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            kDimBandClassName, nullptr, WS_POPUP, rect.left, rect.top,
            rect.right - rect.left, rect.bottom - rect.top, nullptr, nullptr, wc.hInstance, nullptr);
        if (!band) return false;
        m_dimBands.push_back(band);
        SetPropW(band, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
        if (!core::WinUtils::applyCaptureExclusionIfSafe(band, true) ||
            !SetLayeredWindowAttributes(band, 0, kDimBandAlpha, LWA_ALPHA) ||
            !SetWindowPos(band, insertAfter, 0, 0, 0, 0,
                          SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW)) {
            return false;
        }
        UpdateWindow(band);
        return true;
    };
    for (const auto& slice : monitors) {
        const HWND viewport = previousOverlay ? previousOverlay->visibleViewportForMonitor(slice.monitor) : nullptr;
        const auto bands = dimBandRects(slice.bounds, m_captureRect, false);
        for (const RECT& rect : bands) {
            if (!IsRectEmpty(&rect) && !createBand(rect, viewport ? viewport : HWND_TOPMOST)) {
                destroyDimBands();
                return;
            }
        }
    }
}

std::array<RECT, 4> ScrollCaptureOverlay::dimBandRects(const RECT& monitor, const RECT& selection, bool highContrast) noexcept {
    std::array<RECT, 4> bands{};
    RECT hole{};
    if (highContrast || !IntersectRect(&hole, &monitor, &selection) || EqualRect(&hole, &monitor)) return bands;
    constexpr int64_t minSelectionPercent = 5;
    if (100LL * (selection.right - selection.left) < minSelectionPercent * (monitor.right - monitor.left) ||
        100LL * (selection.bottom - selection.top) < minSelectionPercent * (monitor.bottom - monitor.top)) return bands;
    bands = {{{monitor.left, monitor.top, monitor.right, hole.top},
              {monitor.left, hole.bottom, monitor.right, monitor.bottom},
              {monitor.left, hole.top, hole.left, hole.bottom},
              {hole.right, hole.top, monitor.right, hole.bottom}}};
    return bands;
}

void ScrollCaptureOverlay::destroyDimBands() noexcept {
    for (HWND band : m_dimBands) {
        if (band) DestroyWindow(band);
    }
    m_dimBands.clear();
}

void ScrollCaptureOverlay::show(RECT captureRect, const CaptureOverlay* previousOverlay, const std::function<void()>& dismissPrevious) {
    m_captureRect = captureRect;
    m_dpiScale = scrollOverlayDpiScale(captureRect);
    m_isChinese = tools3000::core::isUiLanguageChinese();

    if (m_hwnd || m_controlHwnd || m_dockHwnd) {
        hide();
    }
    showDimBands(previousOverlay);
    if (dismissPrevious) dismissPrevious();
    if (!initialize()) {
        hide();
        return;
    }
    m_controlBackdropCache.reset();
    m_popoverBackdropCache.reset();
    m_tooltipBackdropCache.reset();
    if (m_controlHwnd) {
        m_controlCaptureExcluded = tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_controlHwnd, true);
    }
    if (m_dockHwnd) {
        m_dockCaptureExcluded = tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_dockHwnd, true);
    }

    applyTransientOverlayShield(true);
    registerTransientHotkeys();
    installTransientWheelHook();

    m_lastThumbScreenRect = {};
    m_hasThumbRect = false;
    m_desiredBarWidth = 0;
    m_desiredBarHeight = 0;
    m_userDraggedControlBar = false;
    m_draggingControlBar = false;
    m_finishRequested = false;
    m_hoveredBtn = ControlButtonId::None;
    m_pressedBtn = ControlButtonId::None;
    m_hoveredGrip = false;
    m_hoveredStatus = false;
    m_layoutCacheValid = false;
    m_controlBarDirty = true;
    m_wasOverlapLost = false;
    m_resyncFlashUntilMs = 0;
    m_briefBannerUntilMs = 0;
    m_briefBannerText.clear();
    m_lastTopmostCheckTickMs = 0;
    m_lastTopmostBlockerHwnd = nullptr;
    m_unbeatableTopmostHwnds.clear();
    resetOverlayBorderDirtyState();

    m_dockVisible = false;
    m_dockOrientation = scrollModeToDockOrientation(ScrollCapture::instance().mode());
    m_dockCropTopRow = 0;
    m_dockCropBottomRow = 0;
    m_dockCropLeftCol = 0;
    m_dockCropRightCol = 0;
    m_dockCropModified = false;
    m_dockScrollOffsetPx = 0.0f;
    m_dockScrollOffsetXPx = 0.0f;
    m_dockAutoFollowBottom = true;
    m_dockDraggingHandle = 0;
    m_activeCropEdge.store(0, std::memory_order_release);
    m_dockAutoScrollTimerActive = false;
    m_dockLastDragClientX = 0.0f;
    m_dockLastDragClientY = 0.0f;
    m_dockDraggingScroll = false;
    m_dockHovered = ScrollDockHitTarget::None;
    m_dockPressed = ScrollDockHitTarget::None;
    m_dockDirty = true;
    m_lastRenderedRadar = {};

    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_preview.release();
        m_previewDirty = false;
        m_d2dBitmap.Reset();
        m_dockFilmstripBgra.release();
        m_dockBitmap.Reset();
        m_dockFullImgW = 0;
        m_dockFullImgH = 0;
        m_dockFilmstripRevision = 0;
        m_dockBitmapDirty = false;
        m_frameCount = 0;
        m_lastFlashTime = GetTickCount64();
    }

    {
        const POINT capCenter{(m_captureRect.left + m_captureRect.right) / 2,
                              (m_captureRect.top + m_captureRect.bottom) / 2};
        const HMONITOR mon = MonitorFromPoint(capCenter, MONITOR_DEFAULTTONEAREST);
        const RECT work = tools3000::core::dpi::workArea(mon);
        const int workWidth = static_cast<int>(work.right - work.left);
        const int capW = (std::max)(1, static_cast<int>(m_captureRect.right - m_captureRect.left));
        const int capH = (std::max)(1, static_cast<int>(m_captureRect.bottom - m_captureRect.top));
        const std::wstring initMetrics = std::to_wstring(capW) + L" \u00D7 " + std::to_wstring(capH);
        const auto initSnap = rebuildLayout(workWidth, initMetrics, true, ScrollCapture::instance().mode());
        m_desiredBarWidth = initSnap.barWidth;
        m_desiredBarHeight = initSnap.barHeight;
    }

    updateControlPlacement(nullptr);
    renderControlBar(true);

    ShowWindow(m_hwnd, SW_SHOWNA);
    ShowWindow(m_controlHwnd, SW_SHOWNA);
    SetWindowPos(m_controlHwnd, HWND_TOPMOST, 0, 0, 0, 0,
                 SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    m_overlayVisibleFlag = true;
    tools3000::core::KeyboardHook::instance().setScrollCaptureOverlayVisible(true);

    SetTimer(m_hwnd, 1, 33, nullptr);
    render();
}

bool ScrollCaptureOverlay::isPointInDockWindow(POINT screenPt) const noexcept {
    const RECT dock = m_dockScreenRect.load();
    if (dock.right <= dock.left || dock.bottom <= dock.top) return false;
    return screenPt.x >= dock.left && screenPt.x <= dock.right &&
           screenPt.y >= dock.top && screenPt.y <= dock.bottom;
}

bool ScrollCaptureOverlay::isPointInControlOrPopoverWindow(POINT screenPt) const noexcept {
    const RECT ctrl = m_controlScreenRect.load();
    const RECT pop = m_popoverScreenRect.load();
    if (ctrl.right > ctrl.left && ctrl.bottom > ctrl.top &&
        screenPt.x >= ctrl.left && screenPt.x <= ctrl.right &&
        screenPt.y >= ctrl.top && screenPt.y <= ctrl.bottom) {
        return true;
    }
    if (m_popoverVisible && pop.right > pop.left && pop.bottom > pop.top &&
        screenPt.x >= pop.left && screenPt.x <= pop.right &&
        screenPt.y >= pop.top && screenPt.y <= pop.bottom) {
        return true;
    }
    return false;
}

void ScrollCaptureOverlay::postDismissPopoverIfOpen() noexcept {
    if (m_popoverVisible && m_controlHwnd) {
        PostMessageW(m_controlHwnd, kMsgDismissPopover, 0, 0);
    }
}

bool ScrollCaptureOverlay::tryDispatchActiveCropNudgeFromHook(UINT vk, bool shiftHeld) noexcept {
    const int edge = m_activeCropEdge.load(std::memory_order_acquire);
    if (edge == 0 || !m_dockVisible || !m_dockHwnd) return false;
    if (ScrollCapture::instance().isAutoScrolling()) return false;
    const bool isVerticalEdge = (edge == 1 || edge == 2);
    const bool matchesAxis = isVerticalEdge
        ? (vk == VK_UP || vk == VK_DOWN)
        : (vk == VK_LEFT || vk == VK_RIGHT);
    if (!matchesAxis) return false;
    PostMessageW(m_dockHwnd, kMsgCropNudge, static_cast<WPARAM>(vk), static_cast<LPARAM>(shiftHeld ? 1 : 0));
    return true;
}

void ScrollCaptureOverlay::clearActiveCropEdgeFromHook() noexcept {
    m_activeCropEdge.store(0, std::memory_order_release);
}

bool ScrollCaptureOverlay::isPointInControlZone(POINT screenPt) const {
    const RECT ctrl = m_controlScreenRect.load();
    const RECT dock = m_dockScreenRect.load();
    const RECT pop = m_popoverScreenRect.load();
    const int ctrlPad = static_cast<int>(std::lround(24.0f * m_dpiScale));
    if (ctrl.right > ctrl.left && ctrl.bottom > ctrl.top &&
        screenPt.x >= ctrl.left - ctrlPad && screenPt.x <= ctrl.right + ctrlPad &&
        screenPt.y >= ctrl.top - ctrlPad && screenPt.y <= ctrl.bottom + ctrlPad) {
        return true;
    }
    const int dockPad = static_cast<int>(std::lround(14.0f * m_dpiScale));
    if (dock.right > dock.left && dock.bottom > dock.top &&
        screenPt.x >= dock.left - dockPad && screenPt.x <= dock.right + dockPad &&
        screenPt.y >= dock.top - dockPad && screenPt.y <= dock.bottom + dockPad) {
        return true;
    }
    if (m_popoverVisible && pop.right > pop.left && pop.bottom > pop.top &&
        screenPt.x >= pop.left - 8 && screenPt.x <= pop.right + 8 &&
        screenPt.y >= pop.top - 8 && screenPt.y <= pop.bottom + 8) {
        return true;
    }
    return false;
}

void ScrollCaptureOverlay::updatePreview(const cv::Mat& stitched, int frameCount) {
    if (!m_hwnd) return;
    cv::Mat previewBgra;
    if (!stitched.empty()) {
        const int targetWidth = (std::max)(1, static_cast<int>(std::lround(210.0f * m_dpiScale)));
        const int maxHeight = (std::max)(
            static_cast<int>(std::lround(140.0f * m_dpiScale)), (std::min)(
            static_cast<int>(std::lround(500.0f * m_dpiScale)),
            GetSystemMetrics(SM_CYVIRTUALSCREEN) -
                static_cast<int>(std::lround(100.0f * m_dpiScale))));
        const int sourceRows = (std::max)(1, maxHeight * stitched.cols / targetWidth);
        const int rows = (std::min)(stitched.rows, sourceRows);
        const cv::Mat recent = stitched(cv::Rect(0, stitched.rows - rows, stitched.cols, rows));
        const double scale = (std::min)(
            static_cast<double>(targetWidth) / recent.cols,
            static_cast<double>(maxHeight) / recent.rows);
        cv::Mat resized;
        cv::resize(recent, resized, cv::Size(
            (std::max)(1, static_cast<int>(recent.cols * scale)),
            (std::max)(1, static_cast<int>(recent.rows * scale))), 0, 0, cv::INTER_AREA);
        cv::cvtColor(resized, previewBgra, cv::COLOR_BGR2BGRA);
    }

    {
        std::lock_guard<std::mutex> lock(m_mutex);
        m_preview = std::move(previewBgra);
        m_frameCount = frameCount;
        m_lastFlashTime = GetTickCount64();
        m_previewDirty = true;
    }
}

void ScrollCaptureOverlay::showBriefFeedbackBanner(const std::wstring& text, int tone, uint64_t durationMs) {
    m_briefBannerText = text;
    m_briefBannerTone = tone;
    m_briefBannerUntilMs = GetTickCount64() + durationMs;
    updateStatusBanner(false, false, m_briefBannerText, m_briefBannerTone);
}

bool ScrollCaptureOverlay::ensureBannerWindow() {
    if (m_bannerHwnd) return true;
    HINSTANCE hInst = GetModuleHandleW(nullptr);
    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.style = CS_HREDRAW | CS_VREDRAW;
    wcex.lpfnWndProc = bannerWndProc;
    wcex.hInstance = hInst;
    wcex.hCursor = LoadCursorW(nullptr, IDC_ARROW);
    wcex.lpszClassName = kBannerClassName;
    RegisterClassExW(&wcex);

    m_bannerHwnd = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        kBannerClassName,
        L"Scroll Status Banner",
        WS_POPUP,
        0, 0, 1, 1,
        nullptr, nullptr, hInst, nullptr);
    if (!m_bannerHwnd) return false;

    ImmAssociateContextEx(m_bannerHwnd, nullptr, 0);
    SetPropW(m_bannerHwnd, L"NonRudeHWND", reinterpret_cast<HANDLE>(TRUE));
    const BOOL disableTransitions = TRUE;
    DwmSetWindowAttribute(m_bannerHwnd, DWMWA_TRANSITIONS_FORCEDISABLED,
                          &disableTransitions, sizeof(disableTransitions));
    SetLayeredWindowAttributes(m_bannerHwnd, 0, 246, LWA_ALPHA);
    tools3000::core::WinUtils::applyCaptureExclusionIfSafe(m_bannerHwnd, true);
    return true;
}

void ScrollCaptureOverlay::hideStatusBanner() noexcept {
    if (m_bannerHwnd && m_bannerVisible) {
        ShowWindow(m_bannerHwnd, SW_HIDE);
    }
    m_bannerVisible = false;
    m_bannerTone = 0;
    m_bannerText.clear();
    m_lastBannerPlaced = {};
}

void ScrollCaptureOverlay::destroyStatusBanner() noexcept {
    hideStatusBanner();
    handleBannerTargetDeviceLost();
    if (m_bannerHwnd) {
        DestroyWindow(m_bannerHwnd);
        m_bannerHwnd = nullptr;
    }
}

void ScrollCaptureOverlay::updateStatusBanner(bool overlapLost, bool resyncFlash,
                                              const std::wstring& overrideText, int overrideTone) {
    std::wstring desiredText;
    int desiredTone = 0;
    if (overlapLost) {
        desiredText = tools3000::core::trWCstrFor(
            m_isChinese,
            L"滚太快了，往回滚一点即可自动续接",
            L"Too fast \u2014 scroll back slightly to resume");
        desiredTone = 1;
    } else if (resyncFlash) {
        desiredText = tools3000::core::trWCstrFor(m_isChinese, L"已自动续接", L"Resumed automatically");
        desiredTone = 2;
    } else if (!overrideText.empty() && overrideTone > 0) {
        desiredText = overrideText;
        desiredTone = overrideTone;
    }

    if (desiredTone == 0 || desiredText.empty()) {
        hideStatusBanner();
        return;
    }
    if (!ensureBannerWindow() || (!m_d2dFactory && !createResources())) return;

    const float s = m_dpiScale;
    const float txtW = measureTextWidth(desiredText, m_statusFormat.Get());
    const int w = (std::max)(120, static_cast<int>(std::ceil(txtW + 40.0f * s)));
    const int h = (std::max)(28, static_cast<int>(std::lround(30.0f * s)));

    const POINT capCenter{(m_captureRect.left + m_captureRect.right) / 2,
                          (m_captureRect.top + m_captureRect.bottom) / 2};
    const HMONITOR mon = MonitorFromPoint(capCenter, MONITOR_DEFAULTTONEAREST);
    const RECT work = tools3000::core::dpi::workArea(mon);
    const int margin = static_cast<int>(std::lround(10.0f * s));
    const int px = std::clamp(static_cast<int>(capCenter.x) - w / 2,
                              static_cast<int>(work.left) + margin,
                              (std::max)(static_cast<int>(work.left) + margin, static_cast<int>(work.right) - w - margin));
    const int py = std::clamp(static_cast<int>(m_captureRect.top) + static_cast<int>(std::lround(12.0f * s)),
                              static_cast<int>(work.top) + margin,
                              (std::max)(static_cast<int>(work.top) + margin, static_cast<int>(work.bottom) - h - margin));
    const RECT placed{px, py, px + w, py + h};

    const bool rectChanged = (placed.left != m_lastBannerPlaced.left || placed.top != m_lastBannerPlaced.top ||
                              placed.right != m_lastBannerPlaced.right || placed.bottom != m_lastBannerPlaced.bottom);
    const bool contentChanged = (desiredText != m_bannerText || desiredTone != m_bannerTone);

    if (!rectChanged && !contentChanged && m_bannerVisible) {
        return;
    }

    const bool sizeChanged = (w != (m_lastBannerPlaced.right - m_lastBannerPlaced.left) ||
                              h != (m_lastBannerPlaced.bottom - m_lastBannerPlaced.top));
    if (rectChanged || !m_bannerVisible) {
        SetWindowPos(m_bannerHwnd, HWND_TOPMOST, placed.left, placed.top, w, h,
                     SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        if (sizeChanged || !m_bannerVisible) {
            tools3000::core::WinUtils::applyUniversalRoundedCorners(m_bannerHwnd, w, h, h / 2);
        }
        m_lastBannerPlaced = placed;
    }
    if (!m_bannerVisible) {
        ShowWindow(m_bannerHwnd, SW_SHOWNA);
        m_bannerVisible = true;
    }
    m_bannerText = desiredText;
    m_bannerTone = desiredTone;

    if (!m_bannerRenderTarget) {
        D2D1_RENDER_TARGET_PROPERTIES rtProps = D2D1::RenderTargetProperties(
            D2D1_RENDER_TARGET_TYPE_DEFAULT,
            D2D1::PixelFormat(DXGI_FORMAT_B8G8R8A8_UNORM, D2D1_ALPHA_MODE_IGNORE),
            96.0f, 96.0f);
        D2D1_HWND_RENDER_TARGET_PROPERTIES hwndProps = D2D1::HwndRenderTargetProperties(
            m_bannerHwnd, D2D1::SizeU(static_cast<UINT32>(w), static_cast<UINT32>(h)));
        if (FAILED(m_d2dFactory->CreateHwndRenderTarget(rtProps, hwndProps, &m_bannerRenderTarget))) return;
        m_bannerRenderTarget->SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_CLEARTYPE);
    } else {
        const auto cur = m_bannerRenderTarget->GetPixelSize();
        if (cur.width != static_cast<UINT32>(w) || cur.height != static_cast<UINT32>(h)) {
            m_bannerRenderTarget->Resize(D2D1::SizeU(static_cast<UINT32>(w), static_cast<UINT32>(h)));
        }
    }

    const auto pal = FloatingGlassBar::resolveThemePalette();
    const D2D1_COLOR_F dotCol = (desiredTone == 1)
        ? D2D1::ColorF(0.96f, 0.62f, 0.04f, 1.0f)
        : ((desiredTone == 2) ? D2D1::ColorF(0.13f, 0.77f, 0.37f, 1.0f) : pal.accent);
    const D2D1_COLOR_F borderCol = (desiredTone == 1)
        ? D2D1::ColorF(0.96f, 0.62f, 0.04f, pal.isDark ? 0.55f : 0.48f)
        : ((desiredTone == 2) ? D2D1::ColorF(0.13f, 0.77f, 0.37f, 0.50f) : pal.panelBorder);

    Microsoft::WRL::ComPtr<ID2D1SolidColorBrush> dotBr, txtBr, brdBr;
    m_bannerRenderTarget->CreateSolidColorBrush(dotCol, &dotBr);
    m_bannerRenderTarget->CreateSolidColorBrush(pal.textPrimary, &txtBr);
    m_bannerRenderTarget->CreateSolidColorBrush(borderCol, &brdBr);

    m_bannerRenderTarget->BeginDraw();
    FloatingGlassBar::drawOpaqueGlassSurface(
        m_bannerRenderTarget.Get(), D2D1::RectF(0.0f, 0.0f, static_cast<float>(w), static_cast<float>(h)),
        static_cast<float>(h) * 0.5f, pal.isDark);
    if (brdBr) {
        m_bannerRenderTarget->DrawRoundedRectangle(
            D2D1::RoundedRect(D2D1::RectF(0.75f, 0.75f, static_cast<float>(w) - 0.75f, static_cast<float>(h) - 0.75f),
                              static_cast<float>(h) * 0.5f, static_cast<float>(h) * 0.5f),
            brdBr.Get(), 1.15f * s);
    }
    const float midY = static_cast<float>(h) * 0.5f;
    if (dotBr) {
        const float dotX = 14.0f * s;
        const float dotR = 3.8f * s;
        D2D1_COLOR_F aura = dotCol;
        aura.a = 0.25f;
        dotBr->SetColor(aura);
        m_bannerRenderTarget->FillEllipse(D2D1::Ellipse({dotX, midY}, dotR * 1.9f, dotR * 1.9f), dotBr.Get());
        dotBr->SetColor(dotCol);
        m_bannerRenderTarget->FillEllipse(D2D1::Ellipse({dotX, midY}, dotR, dotR), dotBr.Get());
    }
    if (txtBr && m_statusFormat) {
        m_bannerRenderTarget->DrawTextW(
            desiredText.c_str(), static_cast<UINT32>(desiredText.size()),
            m_statusFormat.Get(),
            D2D1::RectF(24.0f * s, 0.0f, static_cast<float>(w) - 10.0f * s, static_cast<float>(h)),
            txtBr.Get(), D2D1_DRAW_TEXT_OPTIONS_CLIP);
    }
    const HRESULT hr = m_bannerRenderTarget->EndDraw();
    if (hr == D2DERR_RECREATE_TARGET || hr == DXGI_ERROR_DEVICE_REMOVED || hr == DXGI_ERROR_DEVICE_RESET) {
        handleBannerTargetDeviceLost();
    }
}

LRESULT CALLBACK ScrollCaptureOverlay::bannerWndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_ERASEBKGND) return 1;
    if (msg == WM_PAINT) {
        ValidateRect(hwnd, nullptr);
        return 0;
    }
    if (msg == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

void ScrollCaptureOverlay::render() {
    if (!m_hwnd) return;
    if (!m_renderTarget && !createResources()) return;

    syncPauseHotkeyWithRuntimeState();

    RECT rc{};
    GetClientRect(m_hwnd, &rc);
    const int width = rc.right - rc.left;
    const int height = rc.bottom - rc.top;
    if (width <= 0 || height <= 0) return;

    const auto runtimeState = ScrollCapture::instance().runtimeState();
    const uint64_t nowOverlayTick = GetTickCount64();
    const uint64_t tooFastOverlayTick = ScrollCapture::instance().lastScrollTooFastTickMs();
    const bool overlapLostNow =
        ScrollCapture::instance().isOverlapLost() ||
        (tooFastOverlayTick > 0 && nowOverlayTick >= tooFastOverlayTick && (nowOverlayTick - tooFastOverlayTick) < 1800);

    if (m_wasOverlapLost && !overlapLostNow) {
        m_resyncFlashUntilMs = nowOverlayTick + 750;
    }
    m_wasOverlapLost = overlapLostNow;

    const bool resyncFlashActive = (nowOverlayTick < m_resyncFlashUntilMs);
    const bool briefBannerActive = (nowOverlayTick < m_briefBannerUntilMs && !m_briefBannerText.empty());
    updateStatusBanner(overlapLostNow, resyncFlashActive,
                       briefBannerActive ? m_briefBannerText : std::wstring{},
                       briefBannerActive ? m_briefBannerTone : 0);

    // 边框色状态机: 0=自动滚动翠绿, 1=手动就绪主题强调色, 2=过快预警琥珀金, 3=续接恢复翠绿脉冲
    const int borderColorId =
        overlapLostNow ? 2
        : resyncFlashActive ? 3
        : (runtimeState == ScrollRuntimeState::AutoScrolling) ? 0
        : (runtimeState == ScrollRuntimeState::HoldAtBottom) ? 2 : 1;

    // 仅在新帧到达后 180ms 内做 3 档离散轻脉冲（0Hz 稳态零重绘），
    // 彻底杜绝 overlapLost/resync 期间 30FPS 无限整窗 UpdateLayeredWindow 烧爆 Win32k 内核态 CPU！
    const uint64_t elapsed = (nowOverlayTick >= m_lastFlashTime) ? (nowOverlayTick - m_lastFlashTime) : 180ULL;
    const int flashStep = (elapsed < 180) ? static_cast<int>(elapsed / 60) : -1;
    const float flashOpacity = (flashStep >= 0) ? (1.0f - static_cast<float>(flashStep) / 3.0f) : 0.0f;
    const bool hasFlashNow = (flashStep >= 0);

    const bool needRepaintBorder =
        (flashStep != m_lastOverlayFlashStep) ||
        shouldRepaintMainBorderOverlay(
            m_overlayBorderDirty,
            m_renderTarget != nullptr,
            borderColorId,
            m_lastOverlayBorderColorId,
            width,
            height,
            m_lastOverlayClientW,
            m_lastOverlayClientH,
            m_captureRect,
            m_lastOverlayCaptureRect,
            false,
            false);

    if (needRepaintBorder) {
        HDC hdcScreen = GetDC(nullptr);
        if (!hdcScreen) return;
        if (!ensureLayeredDib(hdcScreen, width, height, m_overlayDibCache)) {
            ReleaseDC(nullptr, hdcScreen);
            return;
        }

        RECT bindRect = {0, 0, width, height};
        if (FAILED(m_renderTarget->BindDC(m_overlayDibCache.memDc, &bindRect))) {
            handleMainTargetDeviceLost();
            ReleaseDC(nullptr, hdcScreen);
            return;
        }

        m_renderTarget->BeginDraw();
        m_renderTarget->Clear(D2D1::ColorF(0, 0, 0, 0));

        const auto pal = FloatingGlassBar::resolveThemePalette();
        D2D1_COLOR_F baseCol = pal.accent;
        if (borderColorId == 2) {
            baseCol = D2D1::ColorF(0.96f, 0.62f, 0.04f, 0.96f);
        } else if (borderColorId == 0 || borderColorId == 3) {
            baseCol = D2D1::ColorF(0.13f, 0.77f, 0.37f, 1.0f);
        }

        const D2D1_RECT_F cRect = D2D1::RectF(
            static_cast<float>(m_captureRect.left - m_overlayOriginX),
            static_cast<float>(m_captureRect.top - m_overlayOriginY),
            static_cast<float>(m_captureRect.right - m_overlayOriginX),
            static_cast<float>(m_captureRect.bottom - m_overlayOriginY));

        // 取景器级精工边框：1.5px 柔和全周细框 + 4 角 2.5px L 形精准角标（全部外扩绘制，0px 侵入截图区域）
        const float s = m_dpiScale;
        const float hairlineStroke = 1.5f * s;
        const float bracketStroke = 2.5f * s;
        const float outset = bracketStroke * 0.5f + 2.0f * s;
        const D2D1_RECT_F frameRect = D2D1::RectF(
            cRect.left - outset,
            cRect.top - outset,
            cRect.right + outset,
            cRect.bottom + outset);

        D2D1_COLOR_F hairlineCol = baseCol;
        hairlineCol.a *= 0.68f;
        m_brushBorder->SetColor(hairlineCol);
        m_renderTarget->DrawRectangle(&frameRect, m_brushBorder.Get(), hairlineStroke);

        // 4 角 L 形取景器角标（14px 臂长，选区极小时按比例自动收缩防重叠）
        const float frameW = frameRect.right - frameRect.left;
        const float frameH = frameRect.bottom - frameRect.top;
        const float arm = (std::min)({14.0f * s, frameW * 0.28f, frameH * 0.28f});
        m_brushBorder->SetColor(baseCol);
        auto drawCorner = [&](float x, float y, float dx, float dy) {
            m_renderTarget->DrawLine(D2D1::Point2F(x, y), D2D1::Point2F(x + dx * arm, y),
                                     m_brushBorder.Get(), bracketStroke, m_roundStrokeStyle.Get());
            m_renderTarget->DrawLine(D2D1::Point2F(x, y), D2D1::Point2F(x, y + dy * arm),
                                     m_brushBorder.Get(), bracketStroke, m_roundStrokeStyle.Get());
        };
        drawCorner(frameRect.left, frameRect.top, +1.0f, +1.0f);
        drawCorner(frameRect.right, frameRect.top, -1.0f, +1.0f);
        drawCorner(frameRect.left, frameRect.bottom, +1.0f, -1.0f);
        drawCorner(frameRect.right, frameRect.bottom, -1.0f, -1.0f);

        // 新帧拼接 / 续接恢复时的轻盈柔光外环脉冲
        if (flashOpacity > 0.01f || resyncFlashActive) {
            const float pulseAlpha = resyncFlashActive ? 0.42f : (flashOpacity * 0.38f);
            const float glowStroke = 3.2f * s;
            const float glowOutset = outset + bracketStroke * 0.5f + glowStroke * 0.5f;
            const D2D1_RECT_F glowRect = D2D1::RectF(
                cRect.left - glowOutset, cRect.top - glowOutset,
                cRect.right + glowOutset, cRect.bottom + glowOutset);
            D2D1_COLOR_F glowCol = resyncFlashActive ? D2D1::ColorF(0.13f, 0.77f, 0.37f, pulseAlpha)
                                                     : D2D1::ColorF(baseCol.r, baseCol.g, baseCol.b, pulseAlpha);
            m_brushFlash->SetColor(glowCol);
            m_renderTarget->DrawRectangle(&glowRect, m_brushFlash.Get(), glowStroke);
        }

        const HRESULT endHr = m_renderTarget->EndDraw();
        if (endHr == D2DERR_RECREATE_TARGET || endHr == DXGI_ERROR_DEVICE_REMOVED || endHr == DXGI_ERROR_DEVICE_RESET) {
            handleMainTargetDeviceLost();
            ReleaseDC(nullptr, hdcScreen);
            return;
        }

        if (SUCCEEDED(endHr)) {
            POINT ptSrc = {0, 0};
            SIZE size = {width, height};
            BLENDFUNCTION blend = {AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};
            UpdateLayeredWindow(m_hwnd, hdcScreen, nullptr, &size, m_overlayDibCache.memDc, &ptSrc, 0, &blend, ULW_ALPHA);
            m_overlayBorderDirty = false;
            m_lastOverlayBorderColorId = borderColorId;
            m_lastOverlayCaptureRect = m_captureRect;
            m_lastOverlayClientW = width;
            m_lastOverlayClientH = height;
            m_lastOverlayHadFlash = hasFlashNow;
            m_lastOverlayFlashStep = flashStep;
        }
        ReleaseDC(nullptr, hdcScreen);
    }

    m_lastThumbScreenRect = {};
    m_hasThumbRect = false;
    updateControlPlacement(nullptr);
    renderControlBar(false);
    syncFilmstripFromEngine();
    updateDockPlacement();
    renderDock(false);
    ensureTopmostZOrder();
}

void ScrollCaptureOverlay::syncDimBandZOrder() noexcept {
    if (m_dimBands.empty()) return;
    const HWND windows[] = {m_hwnd, m_controlHwnd, m_dockHwnd, m_bannerHwnd, m_popoverHwnd, m_loupeHwnd, m_tooltipHwnd};
    constexpr UINT flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    for (HWND target : windows) {
        if (!target || !IsWindowVisible(target)) continue;
        HWND above = GetWindow(target, GW_HWNDPREV);
        for (int hops = 0; above && hops < 64; ++hops) {
            const HWND next = GetWindow(above, GW_HWNDPREV);
            if (std::find(m_dimBands.begin(), m_dimBands.end(), above) != m_dimBands.end()) {
                SetWindowPos(above, target, 0, 0, 0, 0, flags);
            }
            above = next;
        }
    }
}

void ScrollCaptureOverlay::ensureTopmostZOrder() noexcept {
    // 120ms 轻量巡检（无遮挡时零 SetWindowPos 开销）：
    // - 普通 Always-on-Top 目标窗在焦点回归时 120ms 内自动把控制栏拉回顶层，确保随时可点；
    // - 若同一外部窗口在 1 次拉顶后下个 120ms 周期仍压在上方（更高 Z-Band 或持续抢顶的第三方悬浮窗），
    //   立刻记入本会话退避黑名单，总计最多拉顶 1 次，彻底杜绝跨进程 Z-order 乒乓风暴与 Win32k CPU 暴烧！
    const uint64_t nowMs = GetTickCount64();
    if (m_lastTopmostCheckTickMs > 0 && nowMs >= m_lastTopmostCheckTickMs &&
        (nowMs - m_lastTopmostCheckTickMs) < 120ULL) {
        return;
    }
    m_lastTopmostCheckTickMs = nowMs;
    syncDimBandZOrder();

    auto isOwnOverlayHwnd = [this](HWND h) noexcept -> bool {
        return h == m_hwnd || h == m_controlHwnd || h == m_dockHwnd ||
               h == m_popoverHwnd || h == m_tooltipHwnd || h == m_loupeHwnd || h == m_bannerHwnd;
    };
    auto isUnbeatableOrSystemShell = [this](HWND h) noexcept -> bool {
        if (std::find(m_unbeatableTopmostHwnds.begin(), m_unbeatableTopmostHwnds.end(), h) !=
            m_unbeatableTopmostHwnds.end()) {
            return true;
        }
        wchar_t cls[64]{};
        if (GetClassNameW(h, cls, 64) > 0) {
            if (wcscmp(cls, L"Shell_TrayWnd") == 0 ||
                wcscmp(cls, L"Shell_SecondaryTrayWnd") == 0 ||
                wcscmp(cls, L"NotifyIconOverflowWindow") == 0 ||
                wcscmp(cls, L"TaskListThumbnailWnd") == 0 ||
                wcscmp(cls, L"Windows.UI.Core.CoreWindow") == 0 ||
                wcscmp(cls, L"Progman") == 0 ||
                wcscmp(cls, L"WorkerW") == 0) {
                return true;
            }
        }
        return false;
    };
    auto findBlockerAbove = [&](HWND target) noexcept -> HWND {
        if (!target || !IsWindowVisible(target)) return nullptr;
        RECT targetRc{};
        if (!GetWindowRect(target, &targetRc)) return nullptr;
        HWND prev = GetWindow(target, GW_HWNDPREV);
        int hops = 0;
        while (prev && hops < 64) {
            if (!isOwnOverlayHwnd(prev) && IsWindowVisible(prev) && !isUnbeatableOrSystemShell(prev)) {
                const LONG_PTR ex = GetWindowLongPtrW(prev, GWL_EXSTYLE);
                if ((ex & WS_EX_TOPMOST) != 0 && (ex & WS_EX_TRANSPARENT) == 0) {
                    RECT prevRc{}, inter{};
                    if (GetWindowRect(prev, &prevRc) &&
                        (prevRc.right - prevRc.left) > 4 && (prevRc.bottom - prevRc.top) > 4 &&
                        IntersectRect(&inter, &prevRc, &targetRc)) {
                        return prev;
                    }
                }
            }
            prev = GetWindow(prev, GW_HWNDPREV);
            ++hops;
        }
        return nullptr;
    };

    HWND blockerDock = m_dockVisible ? findBlockerAbove(m_dockHwnd) : nullptr;
    HWND blockerCtrl = findBlockerAbove(m_controlHwnd);
    HWND blockerPop = m_popoverVisible ? findBlockerAbove(m_popoverHwnd) : nullptr;
    HWND activeBlocker = blockerPop ? blockerPop : (blockerCtrl ? blockerCtrl : blockerDock);
    if (!activeBlocker) {
        m_lastTopmostBlockerHwnd = nullptr;
        return;
    }
    // 连续两拍仍是同一外部窗口压顶，说明对方为更高 Z-Band 或也在抢 TOPMOST -> 优雅退避绝不乒乓
    if (activeBlocker == m_lastTopmostBlockerHwnd) {
        if (m_unbeatableTopmostHwnds.size() < 32) {
            m_unbeatableTopmostHwnds.push_back(activeBlocker);
        }
        m_lastTopmostBlockerHwnd = nullptr;
        return;
    }
    m_lastTopmostBlockerHwnd = activeBlocker;

    constexpr UINT kZFlags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    if (blockerDock && m_dockHwnd) SetWindowPos(m_dockHwnd, HWND_TOPMOST, 0, 0, 0, 0, kZFlags);
    if ((blockerCtrl || blockerDock) && m_controlHwnd) SetWindowPos(m_controlHwnd, HWND_TOPMOST, 0, 0, 0, 0, kZFlags);
    if (m_bannerHwnd && m_bannerVisible) SetWindowPos(m_bannerHwnd, HWND_TOPMOST, 0, 0, 0, 0, kZFlags);
    if (m_popoverVisible && m_popoverHwnd) SetWindowPos(m_popoverHwnd, HWND_TOPMOST, 0, 0, 0, 0, kZFlags);
    if (m_loupeVisible && m_loupeHwnd) SetWindowPos(m_loupeHwnd, HWND_TOPMOST, 0, 0, 0, 0, kZFlags);
    if (m_tooltipVisible && m_tooltipHwnd) SetWindowPos(m_tooltipHwnd, HWND_TOPMOST, 0, 0, 0, 0, kZFlags);
}

LRESULT CALLBACK ScrollCaptureOverlay::wndProc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    auto& self = instance();
    if (msg == WM_TIMER && wParam == 1) {
        self.render();
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wParam, lParam);
}

}  // namespace tools3000::capture
