#include "ui/TrayWindow.h"
#include "tray/TrayIcon.h"
#include "tray/TrayPlacement.h"
#include "core/logger/Logger.h"
#include "core/ipc/MessageBridge.h"
#include "core/utils/DpiUtils.h"
#include "ui/WebViewEnvironmentManager.h"
#include "ui/WebViewDpi.h"
#include "ui/WebViewWindowStyle.h"
#include "ui/WebViewSecurity.h"
#include "ui/KeyboardPipeline.h"
#include "core/events/MainThreadDispatcher.h"
#include <wrl/event.h>
#include <dwmapi.h>
#include <nlohmann/json.hpp>
#include <filesystem>
#include <fstream>
#include <algorithm>
#include <cmath>
#include <utility>
#include "core/utils/WinCallbackGuard.h"
#include "core/utils/WinUtils.h"
#include "core/utils/SystemResourceProfile.h"

#ifndef DWMWA_CLOAK
#define DWMWA_CLOAK 13
#endif

using namespace Microsoft::WRL;

namespace tools3000::ui {

static constexpr const wchar_t* TRAY_WINDOW_CLASS = L"Tools3000_TrayWindow";
static constexpr UINT WM_TRAY_VERIFY_DEACTIVATED = WM_APP + 41;
static constexpr UINT_PTR IDT_TRAY_AUTOHIDE = 9001;

namespace {

SIZE getTrayWindowSize(POINT anchor, int customW = 0, int customH = 0) {
    const HMONITOR monitor = tools3000::tray::resolveMonitorForTrayAnchor(anchor);
    const RECT workArea = tools3000::core::dpi::workArea(monitor);
    const float scale = tools3000::core::dpi::scaleForMonitor(monitor);
    const LONG margin = tools3000::core::dpi::scaleMetric(TrayWindowStyle::BaseScreenMargin, scale);
    const int maxPhysicalH = std::max<int>(200, static_cast<int>(workArea.bottom - workArea.top - 2 * margin));
    const int effectiveW = customW > 0
        ? std::clamp(customW, TrayWindowStyle::BaseMinWidth, TrayWindowStyle::BaseMaxWidth)
        : TrayWindowStyle::BaseWidth;
    const int effectiveH = customH > 0
        ? std::clamp(customH, TrayWindowStyle::BaseMinHeight, TrayWindowStyle::BaseMaxHeight)
        : TrayWindowStyle::BaseHeight;
    const int physicalW = static_cast<int>(std::ceil(static_cast<double>(effectiveW) * scale));
    const int physicalH = std::min<int>(
        static_cast<int>(std::ceil(static_cast<double>(effectiveH) * scale)),
        maxPhysicalH);
    return {
        static_cast<LONG>(physicalW),
        static_cast<LONG>(physicalH)
    };
}

POINT trayWindowOrigin(int x, int y, int width, int height) {
    const POINT anchor{x, y};
    const HMONITOR monitor = tools3000::tray::resolveMonitorForTrayAnchor(anchor);
    const RECT workArea = tools3000::core::dpi::workArea(monitor);
    const float scale = tools3000::core::dpi::scaleForMonitor(monitor);
    const LONG margin = tools3000::core::dpi::scaleMetric(
        TrayWindowStyle::BaseScreenMargin, scale);
    return tools3000::tray::computeTrayWindowOrigin(anchor, width, height, workArea, margin);
}

HWND captureThirdPartyDockInvoker(POINT anchor) noexcept {
    HWND ptWnd = WindowFromPoint(anchor);
    if (!ptWnd || !IsWindow(ptWnd)) return nullptr;
    HWND root = GetAncestor(ptWnd, GA_ROOT);
    if (!root || !IsWindow(root)) root = ptWnd;
    if (TrayWindow::isTaskbarOrOverflowWindow(root)) return nullptr;
    DWORD pid = 0;
    GetWindowThreadProcessId(root, &pid);
    if (pid == 0 || pid == GetCurrentProcessId()) return nullptr;
    const LONG_PTR exStyle = GetWindowLongPtrW(root, GWL_EXSTYLE);
    if ((exStyle & WS_EX_TOPMOST) != 0) {
        return root;
    }
    return nullptr;
}

}  // namespace

TrayWindow& TrayWindow::instance() {
    static TrayWindow inst;
    return inst;
}

bool TrayWindow::canUseWebViewMenu() const noexcept {
    if (m_initFailed.load(std::memory_order_acquire)) return false;
    return isWebViewReady() || WebViewEnvironmentManager::isRuntimeInstalled();
}

void TrayWindow::preload(HINSTANCE hInstance) {
    if (m_hwnd && IsWindow(m_hwnd)) return;
    POINT defaultAnchor{};
    GetCursorPos(&defaultAnchor);
    const RECT work = tools3000::core::dpi::workArea(
        MonitorFromPoint(defaultAnchor, MONITOR_DEFAULTTONEAREST));
    if (defaultAnchor.x < work.left || defaultAnchor.x > work.right ||
        defaultAnchor.y < work.top || defaultAnchor.y > work.bottom) {
        defaultAnchor.x = work.right - 100;
        defaultAnchor.y = work.bottom - 100;
    }
    m_anchor = defaultAnchor;
    if (!createWindow(hInstance, defaultAnchor.x, defaultAnchor.y)) {
        LOG_ERROR("TrayWindow: preload createWindow failed");
        return;
    }
    initializeWebView2();
    ShowWindow(m_hwnd, SW_HIDE);
}

bool TrayWindow::setWindowCloaked(bool cloaked, UINT fallbackTimeoutMs) {
    if (!m_hwnd || !IsWindow(m_hwnd)) {
        m_cloakedForReveal = false;
        return false;
    }
    if (!cloaked) {
        KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);
        if (!m_cloakedForReveal) return true;
        const BOOL val = FALSE;
        DwmSetWindowAttribute(m_hwnd, DWMWA_CLOAK, &val, sizeof(val));
        m_cloakedForReveal = false;
        return true;
    }
    const BOOL val = TRUE;
    const HRESULT hr = DwmSetWindowAttribute(m_hwnd, DWMWA_CLOAK, &val, sizeof(val));
    if (SUCCEEDED(hr)) {
        m_cloakedForReveal = true;
        if (fallbackTimeoutMs > 0) {
            SetTimer(m_hwnd, IDT_REVEAL_FALLBACK, fallbackTimeoutMs, nullptr);
        } else {
            KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);
        }
        return true;
    }
    m_cloakedForReveal = false;
    return false;
}

void TrayWindow::markFrameReady(bool viaFallback) {
    if (m_hwnd && IsWindow(m_hwnd)) {
        const DWORD winThread = GetWindowThreadProcessId(m_hwnd, nullptr);
        if (winThread != 0 && winThread != GetCurrentThreadId()) {
            tools3000::core::MainThreadDispatcher::instance().post([this, viaFallback]() {
                markFrameReady(viaFallback);
            });
            return;
        }
        KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);
    }

    if (!m_visible.load(std::memory_order_acquire)) {
        m_pendingReveal = false;
        setWindowCloaked(false);
        return;
    }

    const bool hadPending = m_pendingReveal || m_cloakedForReveal;
    m_pendingReveal = false;
    if (hadPending) {
        // 揭幕瞬间刷新显示时间戳，防止冷重建耗时接近 300ms 刚显现即被自动隐藏防抖误关
        m_showTimeTick = GetTickCount64();
        setWindowCloaked(false);
        if (m_controller) {
            m_controller->put_IsVisible(TRUE);
            m_controller->MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
        LOG_INFO("TrayWindow: atomic uncloak completed (viaFallback={})", viaFallback);
    }
}

void TrayWindow::enterDeferredSuspend() {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_visible.load(std::memory_order_acquire)) return;
    KillTimer(m_hwnd, IDT_DEFERRED_SUSPEND);
    m_suspendedOrCold = true;
    if (m_controller) {
        m_controller->put_IsVisible(FALSE);
    }
    if (m_controller || m_webView) {
        requestSuspendWebViewOrRecover("tray_deferred_suspend");
    }
    tools3000::core::WinUtils::scheduleQuietIdleTrim(2500);
}

bool TrayWindow::isInvokerDockWindow(HWND candidate) const noexcept {
    if (!candidate || !m_invokerDockHwnd || !IsWindow(m_invokerDockHwnd)) return false;
    if (candidate == m_invokerDockHwnd) return true;
    HWND root = GetAncestor(candidate, GA_ROOT);
    return root != nullptr && root == m_invokerDockHwnd;
}

void TrayWindow::show(HINSTANCE hInstance, int x, int y) {
    m_anchor = {x, y};
    m_invokerDockHwnd = captureThirdPartyDockInvoker(m_anchor);
    m_showTimeTick = GetTickCount64();
    m_idleReleased.store(false, std::memory_order_release);
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, IDT_IDLE_DESTROY);
        KillTimer(m_hwnd, IDT_DEFERRED_SUSPEND);
        KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);

        const bool webReady =
            m_webViewReady.load(std::memory_order_acquire) && m_controller != nullptr && m_webView != nullptr;
        const bool needCloak = shouldCloakOnShow(webReady, m_suspendedOrCold);
        if (needCloak) {
            const UINT fallbackMs = webReady ? REVEAL_FALLBACK_WARM_MS : REVEAL_FALLBACK_COLD_MS;
            m_pendingReveal = setWindowCloaked(true, fallbackMs);
        } else {
            m_pendingReveal = false;
            setWindowCloaked(false);
        }

        updatePlacement();
        SetWindowPos(m_hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        ShowWindow(m_hwnd, SW_SHOW);
        tools3000::core::WinUtils::activateWindowForeground(m_hwnd);
        SetActiveWindow(m_hwnd);
        SetFocus(m_hwnd);
        SetTimer(m_hwnd, IDT_TRAY_AUTOHIDE, 80, nullptr);
        m_visible = true;

        if (m_controller && m_webView) {
            m_suspendedOrCold = false;
            const HRESULT visHr = m_controller->put_IsVisible(TRUE);
            if (WebViewEnvironmentManager::isInvalidStateHresult(visHr) ||
                !tryResumeWebViewOrRecover("tray_show_resume")) {
                return;
            }
            m_controller->MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            syncWebViewDpi(m_controller.Get(), m_hwnd);
            if (m_webView) {
                m_webView->ExecuteScript(L"window.dispatchEvent(new CustomEvent('tray:show'));", nullptr);
            }
        } else if (!m_webViewInitializing) {
            // WebView2 已在闲置期释放或崩溃清理，用户在 DWMWA_CLOAK 隐身护航下按需无缝重建，零空白闪现
            m_suspendedOrCold = true;
            m_autoRebuildCount = 0;
            m_autoRebuildWindowStartTick = 0;
            m_suspendController.reset();
            initializeWebView2();
        }
        return;
    }

    if (!createWindow(hInstance, x, y)) {
        LOG_ERROR("TrayWindow: createWindow failed");
        return;
    }

    m_suspendedOrCold = true;
    m_pendingReveal = setWindowCloaked(true, REVEAL_FALLBACK_COLD_MS);
    initializeWebView2();
    SetWindowPos(m_hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
    ShowWindow(m_hwnd, SW_SHOW);
    tools3000::core::WinUtils::activateWindowForeground(m_hwnd);
    SetActiveWindow(m_hwnd);
    SetFocus(m_hwnd);
    SetTimer(m_hwnd, IDT_TRAY_AUTOHIDE, 80, nullptr);
    UpdateWindow(m_hwnd);
    m_visible = true;
}

void TrayWindow::hide() {
    if (m_hwnd && IsWindow(m_hwnd)) {
        const bool wasVisible = m_visible.exchange(false) || (IsWindowVisible(m_hwnd) != FALSE);
        KillTimer(m_hwnd, IDT_TRAY_AUTOHIDE);
        KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);
        m_pendingReveal = false;
        setWindowCloaked(false);
        ShowWindow(m_hwnd, SW_HIDE);
        if (!wasVisible) {
            return;
        }
        m_lastHideTimeTick.store(GetTickCount64());
        // 延迟 30 秒热保活后再软挂起，10 分钟后再销毁 Renderer：
        // 既避免高频右键闪空白，又保证长时闲置内存自动归还。
        if (m_controller || m_webViewInitializing) {
            SetTimer(m_hwnd, IDT_DEFERRED_SUSPEND, DEFERRED_SUSPEND_DELAY_MS, nullptr);
            const UINT idleMs = tools3000::core::currentAdaptiveResourceBudgets().trayIdleDestroyMs;
            SetTimer(m_hwnd, IDT_IDLE_DESTROY, idleMs, nullptr);
        }
    }
}

bool TrayWindow::isVisible() const {
    return m_visible.load() && m_hwnd && IsWindowVisible(m_hwnd);
}

void TrayWindow::releaseWebViewOnIdle() {
    if (m_visible.load()) return;
    if (m_hwnd && IsWindow(m_hwnd)) {
        KillTimer(m_hwnd, IDT_IDLE_DESTROY);
        KillTimer(m_hwnd, IDT_DEFERRED_SUSPEND);
        KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);
        setWindowCloaked(false);
    }
    const bool hadWebView = (m_controller != nullptr || m_webView != nullptr || m_webViewInitializing);
    if (!hadWebView) return;

    const bool wasReady = m_webViewReady.load(std::memory_order_acquire);
    m_suspendController.abandon();
    tools3000::core::MessageBridge::instance().unregisterEventPusher("tray");
    ++m_generation;
    if (m_controller) {
        m_controller->Close();
        m_controller = nullptr;
    }
    m_webView = nullptr;
    m_environment = nullptr;
    m_envLease.reset();
    m_webViewInitializing = false;
    m_suspendedOrCold = true;
    m_pendingReveal = false;
    m_webViewReady.store(false, std::memory_order_release);
    if (wasReady) {
        m_idleReleased.store(true, std::memory_order_release);
    }
    tools3000::core::WinUtils::trimWorkingSet();
    LOG_INFO("TrayWindow: idle timeout reached, destroyed WebView2 controller to reclaim renderer memory");
}

void TrayWindow::destroy() {
    unregisterEnvironmentLostListener();
    m_suspendController.abandon();
    tools3000::core::MessageBridge::instance().unregisterEventPusher("tray");
    ++m_generation;
    m_resettingWebView = false;
    m_autoRebuildCount = 0;
    m_autoRebuildWindowStartTick = 0;
    if (m_hwnd && IsWindow(m_hwnd)) {
        setWindowCloaked(false);
        KillTimer(m_hwnd, IDT_TRAY_AUTOHIDE);
        KillTimer(m_hwnd, IDT_IDLE_DESTROY);
        KillTimer(m_hwnd, IDT_DEFERRED_SUSPEND);
        KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);
    }
    if (m_controller) {
        m_controller->Close();
        m_controller = nullptr;
    }
    m_webView = nullptr;
    m_environment = nullptr;
    m_envLease.reset();
    m_webViewInitializing = false;
    m_suspendedOrCold = true;
    m_pendingReveal = false;
    m_cloakedForReveal = false;

    const HWND hwnd = std::exchange(m_hwnd, nullptr);
    if (hwnd && IsWindow(hwnd)) {
        DestroyWindow(hwnd);
    }
    m_visible = false;
    m_webViewReady = false;
    m_idleReleased = false;
    tools3000::core::WinUtils::trimWorkingSet();
}

bool TrayWindow::createWindow(HINSTANCE hInstance, int x, int y) {
    m_suspendController.reset();
    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.style = CS_HREDRAW | CS_VREDRAW;
    wc.lpfnWndProc = windowProc;
    wc.hInstance = hInstance;
    wc.hCursor = LoadCursor(nullptr, IDC_ARROW);
    wc.lpszClassName = TRAY_WINDOW_CLASS;
    RegisterClassExW(&wc);

    const SIZE sz = getTrayWindowSize({x, y}, m_contentWidth, m_contentHeight);
    const POINT origin = trayWindowOrigin(x, y, sz.cx, sz.cy);

    m_hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
        TRAY_WINDOW_CLASS,
        L"Tools3000 TrayMenu",
        WS_POPUP | WS_CLIPCHILDREN,
        origin.x, origin.y, sz.cx, sz.cy,
        nullptr, nullptr, hInstance, nullptr
    );

    if (!m_hwnd) return false;

    // 启用 DWM 全客户区扩展 (Sheet of Glass) 与跨平台通用圆角裁剪，彻底消除透明区域黑底
    MARGINS margins = {1, 1, 1, 1};
    DwmExtendFrameIntoClientArea(m_hwnd, &margins);
    SetWindowPos(m_hwnd, nullptr, 0, 0, 0, 0,
                 SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_FRAMECHANGED);

    const HMONITOR monitor = tools3000::tray::resolveMonitorForTrayAnchor(m_anchor);
    const float scale = tools3000::core::dpi::scaleForMonitor(monitor);
    const int radius = tools3000::core::dpi::scaleMetric(12, scale);
    tools3000::core::WinUtils::applyUniversalRoundedCorners(m_hwnd, sz.cx, sz.cy, radius);

    return true;
}

void TrayWindow::updatePlacement() {
    if (!m_hwnd || m_updatingPlacement) return;
    m_updatingPlacement = true;
    const SIZE size = getTrayWindowSize(m_anchor, m_contentWidth, m_contentHeight);
    const POINT origin = trayWindowOrigin(
        m_anchor.x, m_anchor.y, size.cx, size.cy);
    SetWindowPos(m_hwnd, HWND_TOPMOST, origin.x, origin.y, size.cx, size.cy,
                 SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    const HMONITOR monitor = tools3000::tray::resolveMonitorForTrayAnchor(m_anchor);
    const float scale = tools3000::core::dpi::scaleForMonitor(monitor);
    const int radius = tools3000::core::dpi::scaleMetric(12, scale);
    tools3000::core::WinUtils::applyUniversalRoundedCorners(m_hwnd, size.cx, size.cy, radius);
    if (m_controller) {
        syncWebViewDpi(m_controller.Get(), m_hwnd);
    }
    m_updatingPlacement = false;
}

void TrayWindow::setContentSize(int width, int height) {
    if (!m_hwnd || !IsWindow(m_hwnd) || width <= 0 || height <= 0) return;
    const int clampedW = std::clamp(width, TrayWindowStyle::BaseMinWidth, TrayWindowStyle::BaseMaxWidth);
    const int clampedH = std::clamp(height, TrayWindowStyle::BaseMinHeight, TrayWindowStyle::BaseMaxHeight);
    const HMONITOR monitor = tools3000::tray::resolveMonitorForTrayAnchor(m_anchor);
    const RECT workArea = tools3000::core::dpi::workArea(monitor);
    const float scale = tools3000::core::dpi::scaleForMonitor(monitor);
    const LONG margin = tools3000::core::dpi::scaleMetric(TrayWindowStyle::BaseScreenMargin, scale);
    const int maxPhysicalH = std::max<int>(200, static_cast<int>(workArea.bottom - workArea.top - 2 * margin));
    const int scaledW = static_cast<int>(std::ceil(static_cast<double>(clampedW) * scale));
    const int scaledH = std::min<int>(
        static_cast<int>(std::ceil(static_cast<double>(clampedH) * scale)),
        maxPhysicalH);

    RECT currentRect{};
    const bool hasCurrentRect = GetWindowRect(m_hwnd, &currentRect) != FALSE;
    const int curW = hasCurrentRect ? static_cast<int>(currentRect.right - currentRect.left) : 0;
    const int curH = hasCurrentRect ? static_cast<int>(currentRect.bottom - currentRect.top) : 0;
    if (m_contentWidth == clampedW && m_contentHeight == clampedH && curW == scaledW && curH == scaledH) {
        return;
    }
    m_contentWidth = clampedW;
    m_contentHeight = clampedH;

    m_updatingPlacement = true;
    const POINT origin = trayWindowOrigin(m_anchor.x, m_anchor.y, scaledW, scaledH);
    SetWindowPos(m_hwnd, HWND_TOPMOST, origin.x, origin.y, scaledW, scaledH,
                 SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    const int radius = tools3000::core::dpi::scaleMetric(12, scale);
    tools3000::core::WinUtils::applyUniversalRoundedCorners(m_hwnd, scaledW, scaledH, radius);
    if (m_controller) {
        syncWebViewDpi(m_controller.Get(), m_hwnd);
    }
    m_updatingPlacement = false;
}

void TrayWindow::ensureEnvironmentLostListener() {
    if (m_envLostListenerId != 0) return;
    m_envLostListenerId = WebViewEnvironmentManager::instance().registerEnvironmentLostListener(
        [this](uint64_t /*lostGen*/) {
            if (!m_hwnd || !IsWindow(m_hwnd)) return;
            if (!m_controller && !m_webView && !m_webViewInitializing) {
                return;
            }
            resetZombieWebView(false, m_visible.load(std::memory_order_acquire), "shared_env_lost");
        });
}

void TrayWindow::unregisterEnvironmentLostListener() {
    if (m_envLostListenerId != 0) {
        WebViewEnvironmentManager::instance().unregisterEnvironmentLostListener(m_envLostListenerId);
        m_envLostListenerId = 0;
    }
}

void TrayWindow::resetZombieWebView(
    bool invalidateSharedEnv, bool reinitIfVisible, const char* reason) {
    if (m_resettingWebView) return;
    m_resettingWebView = true;
    struct ResetGuard {
        bool& flag;
        ~ResetGuard() { flag = false; }
    } resetGuard{m_resettingWebView};

    LOG_WARN("TrayWindow: resetting dead/zombie WebView2 surface (reason={}, invalidateSharedEnv={}, reinitIfVisible={})",
             reason ? reason : "unknown", invalidateSharedEnv, reinitIfVisible);

    ++m_generation;
    m_webViewInitializing = false;
    m_webViewReady.store(false, std::memory_order_release);
    m_suspendedOrCold = true;
    m_suspendController.abandon();
    m_suspendController.reset();
    tools3000::core::MessageBridge::instance().unregisterEventPusher("tray");

    if (m_controller) {
        m_controller->put_IsVisible(FALSE);
        m_controller->Close();
        m_controller = nullptr;
    }
    m_webView = nullptr;
    m_environment = nullptr;
    m_envLease.reset();

    if (invalidateSharedEnv) {
        (void)WebViewEnvironmentManager::instance().invalidateEnvironment(
            0, reason ? reason : "tray_zombie_reset");
    }

    if (reinitIfVisible && m_hwnd && IsWindow(m_hwnd) && m_visible.load(std::memory_order_acquire)) {
        const uint64_t now = GetTickCount64();
        if (m_autoRebuildWindowStartTick == 0 || now < m_autoRebuildWindowStartTick ||
            (now - m_autoRebuildWindowStartTick) > AutoRebuildWindowMs) {
            m_autoRebuildWindowStartTick = now;
            m_autoRebuildCount = 0;
        }
        if (m_autoRebuildCount < MaxAutoRebuildsPerWindow) {
            ++m_autoRebuildCount;
            m_pendingReveal = setWindowCloaked(true, REVEAL_FALLBACK_COLD_MS);
            LOG_INFO("TrayWindow: auto-rebuilding WebView2 surface after recovery reset (attempt={}/{})",
                     m_autoRebuildCount, MaxAutoRebuildsPerWindow);
            initializeWebView2();
        } else {
            LOG_ERROR("TrayWindow: auto-rebuild budget exhausted ({} attempts in {}ms); hiding tray surface",
                      m_autoRebuildCount, AutoRebuildWindowMs);
            hide();
        }
    }
}

bool TrayWindow::tryResumeWebViewOrRecover(const char* trigger) {
    if (!m_controller && !m_webView) return false;
    const HRESULT hr = m_webView
        ? m_suspendController.resume(m_webView.Get(), "tray")
        : m_suspendController.resume(m_controller.Get());
    if (WebViewEnvironmentManager::isInvalidStateHresult(hr)) {
        resetZombieWebView(true, m_visible.load(std::memory_order_acquire),
                           trigger ? trigger : "tray_resume_invalid_state");
        return false;
    }
    return true;
}

void TrayWindow::requestSuspendWebViewOrRecover(const char* trigger) {
    if (!m_controller && !m_webView) return;
    const HRESULT hr = m_suspendController.requestSuspend(m_controller.Get(), m_webView.Get());
    if (WebViewEnvironmentManager::isInvalidStateHresult(hr)) {
        resetZombieWebView(true, false, trigger ? trigger : "tray_suspend_invalid_state");
    }
}

void TrayWindow::initializeWebView2() {
    ensureEnvironmentLostListener();
    const uint64_t generation = ++m_generation;
    m_webViewInitializing = true;
    m_initFailed.store(false, std::memory_order_release);
    m_envLease = WebViewEnvironmentManager::instance().acquireSurfaceLease();
    WebViewEnvironmentManager::instance().acquire(
            [this, generation](HRESULT result, ICoreWebView2Environment* env) {
                if (FAILED(result) || !env) {
                    if (generation == m_generation.load()) {
                        m_webViewInitializing = false;
                        m_initFailed.store(true, std::memory_order_release);
                        m_envLease.reset();
                    }
                    LOG_ERROR("TrayWindow: shared environment unavailable.");
                    return;
                }
                if (generation != m_generation.load() || !m_hwnd || !IsWindow(m_hwnd)) {
                    return;
                }
                m_environment = env;
                const HRESULT controllerResult = m_environment->CreateCoreWebView2Controller(
                    m_hwnd,
                    Callback<ICoreWebView2CreateCoreWebView2ControllerCompletedHandler>(
                        [this, generation](HRESULT res, ICoreWebView2Controller* controller) -> HRESULT {
                            if (FAILED(res) || !controller) {
                                if (generation == m_generation.load()) {
                                    if (WebViewEnvironmentManager::isInvalidStateHresult(res)) {
                                        resetZombieWebView(true, m_visible.load(std::memory_order_acquire),
                                                           "tray_controller_async_invalid_state");
                                    } else {
                                        m_webViewInitializing = false;
                                        m_initFailed.store(true, std::memory_order_release);
                                        m_envLease.reset();
                                    }
                                }
                                LOG_WARN("TrayWindow: CreateCoreWebView2Controller 失败, res=0x{:08X}", static_cast<unsigned>(res));
                                return E_FAIL;
                            }
                            if (generation != m_generation.load() || !m_hwnd || !IsWindow(m_hwnd)) {
                                if (controller) controller->Close();
                                return E_ABORT;
                            }
                            m_controller = controller;
                            const HRESULT hrGetWeb = m_controller->get_CoreWebView2(&m_webView);
                            if (FAILED(hrGetWeb) || !m_webView) {
                                m_webViewInitializing = false;
                                LOG_WARN("TrayWindow: get_CoreWebView2 failed, hr=0x{:08X}",
                                         static_cast<unsigned>(hrGetWeb));
                                return E_FAIL;
                            }
                            
                            if (m_visible.load()) {
                                m_controller->put_IsVisible(TRUE);
                                m_suspendController.resume(m_controller.Get());
                            } else {
                                // 导航尚未开始，此处仅设不可见；待 NavigationCompleted 后再执行 TrySuspend，
                                // 避免后续 Navigate() 立即解除挂起态。
                                m_controller->put_IsVisible(FALSE);
                            }
                            
                            // 开启真正完全透明背景 (ARGB = 0x00000000)
                            Microsoft::WRL::ComPtr<ICoreWebView2Controller2> controller2;
                            if (SUCCEEDED(m_controller.As(&controller2))) {
                                COREWEBVIEW2_COLOR transparent = {0, 0, 0, 0};
                                controller2->put_DefaultBackgroundColor(transparent);
                            }

                            RECT bounds;
                            GetClientRect(m_hwnd, &bounds);
                            m_controller->put_Bounds(bounds);
                            syncWebViewDpi(m_controller.Get(), m_hwnd);

                            // 取消右键菜单和状态栏
                            Microsoft::WRL::ComPtr<ICoreWebView2Settings> settings;
                            m_webView->get_Settings(&settings);
                            if (settings) {
                                settings->put_AreDefaultContextMenusEnabled(FALSE);
                                settings->put_IsStatusBarEnabled(FALSE);
                                settings->put_AreDevToolsEnabled(FALSE);

                                Microsoft::WRL::ComPtr<ICoreWebView2Settings3> settings3;
                                if (SUCCEEDED(settings.As(&settings3)) && settings3) {
                                    settings3->put_AreBrowserAcceleratorKeysEnabled(FALSE);
                                }
                            }

                            web_security::applyNavigationPolicy(m_webView.Get());
                            WebViewEnvironmentManager::applyReducedGpuFlagIfNeeded(m_webView.Get());

                            m_webView->add_ProcessFailed(
                                Callback<ICoreWebView2ProcessFailedEventHandler>(
                                    [this, generation](ICoreWebView2*, ICoreWebView2ProcessFailedEventArgs* args) -> HRESULT {
                                        if (generation != m_generation.load()) return S_OK;
                                        COREWEBVIEW2_PROCESS_FAILED_KIND kind = COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;
                                        if (args) args->get_ProcessFailedKind(&kind);
                                        const auto action = WebViewEnvironmentManager::classifyProcessFailure(kind);
                                        if (action == WebViewProcessFailureAction::IgnoreNonFatal) {
                                            LOG_WARN("TrayWindow: non-fatal WebView2 auxiliary process failed, kind={}",
                                                     static_cast<int>(kind));
                                            return S_OK;
                                        }
                                        LOG_ERROR("TrayWindow: WebView2 process failed, kind={}, action={}",
                                                  static_cast<int>(kind), static_cast<int>(action));
                                        resetZombieWebView(
                                            action == WebViewProcessFailureAction::RebuildEnvironmentAndSurface,
                                            m_visible.load(std::memory_order_acquire),
                                            action == WebViewProcessFailureAction::RebuildEnvironmentAndSurface
                                                ? "tray_browser_process_exited"
                                                : "tray_render_process_failed");
                                        return S_OK;
                                    }).Get(), nullptr);

                            // 加载 Tray URL
                            auto exeDir = tools3000::core::WinUtils::getExeDirectory();
                            auto indexPath = exeDir / L"ui" / L"index.html";
                            std::wstring baseUrl;
                            std::error_code ec;
                            if (std::filesystem::exists(indexPath, ec)) {
                                Microsoft::WRL::ComPtr<ICoreWebView2_3> webView3;
                                if (SUCCEEDED(m_webView->QueryInterface(IID_PPV_ARGS(&webView3))) && webView3) {
                                    webView3->SetVirtualHostNameToFolderMapping(
                                        L"tools3000.local", (exeDir / L"ui").c_str(),
                                        COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS);
                                }
                                baseUrl = L"https://tools3000.local/index.html";
                            } else {
#ifdef _DEBUG
                                auto devUrlPath = exeDir.parent_path().parent_path().parent_path() / L"ui" / L".dev-server-url";
                                if (std::filesystem::exists(devUrlPath, ec)) {
                                    std::ifstream file(devUrlPath);
                                    std::string url;
                                    if (std::getline(file, url) && !url.empty()) {
                                        baseUrl = tools3000::core::WinUtils::utf8ToWstring(url);
                                    }
                                }
                                if (baseUrl.empty()) baseUrl = L"http://localhost:5173";
#else
                                LOG_ERROR("TrayWindow: 打包 UI 缺失，已拒绝连接开发服务器");
                                baseUrl = L"https://tools3000.local/index.html";
#endif
                            }

                            std::wstring targetUrl = baseUrl;
                            if (baseUrl.find(L"index.html") != std::wstring::npos) {
                                targetUrl += L"?tray=1";
                            } else {
                                targetUrl += L"/?tray=1";
                            }
                            
                            // 注册 JS bridge（必须在 Navigate 前完成，确保首帧 DocumentCreated 必注入）
                            m_webView->AddScriptToExecuteOnDocumentCreated(
                                L"window.chrome.webview.addEventListener('message', event => {"
                                L"  const msg = event.data;"
                                L"  if (window.tools3000Bridge && window.tools3000Bridge.onMessage) {"
                                L"      window.tools3000Bridge.onMessage(msg);"
                                L"  }"
                                L"});", nullptr);

                            m_webView->add_WebMessageReceived(
                                Callback<ICoreWebView2WebMessageReceivedEventHandler>(
                                    [this, generation](ICoreWebView2* sender, ICoreWebView2WebMessageReceivedEventArgs* args) -> HRESULT {
                                        try {
                                            if (!web_security::isTrustedMessageSource(args)) return S_OK;
                                            if (generation != m_generation.load()) return S_OK;
                                            PWSTR messageRaw = nullptr;
                                            if (SUCCEEDED(args->TryGetWebMessageAsString(&messageRaw)) && messageRaw) {
                                                 const std::string request = tools3000::core::WinUtils::wstringToUtf8(messageRaw);
                                                 CoTaskMemFree(messageRaw);
                                                 if (!web_security::isBridgeMethodAllowed(
                                                         request, web_security::Surface::Tray)) return S_OK;
                                                 if (request.find("\"tray.frameReady\"") != std::string::npos) {
                                                     const auto parsed = nlohmann::json::parse(request, nullptr, false);
                                                     if (parsed.is_object() && parsed.value("method", "") == "tray.frameReady") {
                                                         markFrameReady(false);
                                                         nlohmann::json reply = {
                                                             {"id", parsed.contains("id") ? parsed["id"] : nlohmann::json(nullptr)},
                                                             {"result", {{"success", true}}}
                                                         };
                                                         const std::wstring wReply =
                                                             tools3000::core::WinUtils::utf8ToWstring(reply.dump());
                                                         sender->PostWebMessageAsString(wReply.c_str());
                                                         return S_OK;
                                                     }
                                                 }
                                                 // 托盘异步 IPC 派发：避免 plugins.getAll / remote.getSettings / WinVerifyTrust 等重操作阻塞主 UI 线程
                                                 tools3000::core::MessageBridge::instance().handleMessageAsync(
                                                     request,
                                                     [this, generation](std::string response) {
                                                         tools3000::core::MainThreadDispatcher::instance().post(
                                                             [this, generation, response = std::move(response)]() {
                                                                 if (generation != m_generation.load() || !m_webView) return;
                                                                 const std::wstring wideResponse =
                                                                     tools3000::core::WinUtils::utf8ToWstring(response);
                                                                 m_webView->PostWebMessageAsString(wideResponse.c_str());
                                                             });
                                                     });
                                            }
                                        } catch (const std::exception& e) {
                                            LOG_ERROR("TrayWindow bridge error: {}", e.what());
                                        } catch (...) {
                                            LOG_ERROR("TrayWindow bridge unknown error");
                                        }
                                        return S_OK;
                                    }
                                ).Get(), nullptr);

                            KeyboardPipeline::applyWebKeyboardPolicy(m_controller.Get(), false);
                            tools3000::core::MessageBridge::instance().registerEventPusher("tray",
                                [this](const std::string& eventName, const nlohmann::json& data) {
                                    tools3000::core::MainThreadDispatcher::instance().post([this, eventName, data]() {
                                        // 隐藏态跳过事件推送以免唤醒已挂起的 Chromium renderer；
                                        // TrayApp 每次 tray:show 均会主动执行 refreshState() 全量同步。
                                        if (!m_webView || !m_webViewReady.load() || !m_visible.load()) return;
                                        const nlohmann::json envelope = {
                                            {"type", "event"}, {"event", eventName}, {"data", data}
                                        };
                                        const auto msg = tools3000::core::WinUtils::utf8ToWstring(
                                            envelope.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace));
                                        m_webView->PostWebMessageAsString(msg.c_str());
                                    });
                                }
                            );

                            EventRegistrationToken token;
                            m_webView->add_NavigationCompleted(
                                Callback<ICoreWebView2NavigationCompletedEventHandler>(
                                    [this, generation](ICoreWebView2*, ICoreWebView2NavigationCompletedEventArgs* args) -> HRESULT {
                                        if (generation != m_generation.load()) return S_OK;
                                        BOOL success = FALSE;
                                        args->get_IsSuccess(&success);
                                        if (!success) {
                                            COREWEBVIEW2_WEB_ERROR_STATUS status;
                                            args->get_WebErrorStatus(&status);
                                            LOG_ERROR("TrayWindow: WebView2 导航失败, status={}", static_cast<int>(status));
                                        }
                                        m_webViewInitializing = false;
                                        m_webViewReady = true;
                                        m_autoRebuildCount = 0;
                                        m_autoRebuildWindowStartTick = 0;
                                        m_idleReleased.store(false, std::memory_order_release);
                                        if (m_visible.load()) {
                                            m_suspendedOrCold = false;
                                            if (m_controller) {
                                                m_controller->put_IsVisible(TRUE);
                                                syncWebViewDpi(m_controller.Get(), m_hwnd);
                                            }
                                            if (!success && m_pendingReveal) {
                                                markFrameReady(true);
                                            } else if (m_webView) {
                                                m_webView->ExecuteScript(L"window.dispatchEvent(new CustomEvent('tray:show'));", nullptr);
                                            }
                                        } else if (m_controller && m_webView) {
                                            m_suspendedOrCold = true;
                                            m_controller->put_IsVisible(FALSE);
                                            requestSuspendWebViewOrRecover("tray_nav_hidden_suspend");
                                            tools3000::core::WinUtils::scheduleQuietIdleTrim(3000);
                                            if (m_hwnd && IsWindow(m_hwnd)) {
                                                const UINT idleMs = tools3000::core::currentAdaptiveResourceBudgets().trayIdleDestroyMs;
                                                SetTimer(m_hwnd, IDT_IDLE_DESTROY, idleMs, nullptr);
                                            }
                                        }
                                        return S_OK;
                                    }
                                ).Get(), &token);

                            m_webView->Navigate(targetUrl.c_str());
                            LOG_INFO("TrayWindow: WebView2 渲染环境已就绪");
                            return S_OK;
                        }
                    ).Get());
                if (FAILED(controllerResult)) {
                    if (generation == m_generation.load()) {
                        if (WebViewEnvironmentManager::isInvalidStateHresult(controllerResult)) {
                            resetZombieWebView(true, m_visible.load(std::memory_order_acquire),
                                               "tray_controller_sync_invalid_state");
                        } else {
                            m_webViewInitializing = false;
                            m_envLease.reset();
                        }
                    }
                    LOG_ERROR("TrayWindow: Create controller request failed, hr=0x{:08X}",
                              static_cast<unsigned>(controllerResult));
                }
            });
}

LRESULT CALLBACK TrayWindow::windowProc(HWND hwnd, UINT uMsg, WPARAM wParam, LPARAM lParam) {
    return tools3000::core::invokeWndProcNoThrow(
        "TrayWindow::windowProc", hwnd, uMsg, wParam, lParam,
        [&]() -> LRESULT {
            if (KeyboardPipeline::filterWindowMessage(hwnd, uMsg, wParam, lParam)) {
                return 0;
            }
    auto& inst = TrayWindow::instance();
    switch (uMsg) {
        case WM_ERASEBKGND:
            return 1;
        case WM_NCCALCSIZE:
            return 0; // 全阶段消除非客户区边框占用，使 WebView2 客户区 100% 贴合圆角窗口
        case WM_SIZE: {
            const int newW = LOWORD(lParam);
            const int newH = HIWORD(lParam);
            if (newW > 0 && newH > 0) {
                const HMONITOR monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                const float scale = tools3000::core::dpi::scaleForMonitor(monitor);
                const int radius = tools3000::core::dpi::scaleMetric(12, scale);
                tools3000::core::WinUtils::applyUniversalRoundedCorners(hwnd, newW, newH, radius);
            }
            if (inst.m_controller) {
                syncWebViewDpi(inst.m_controller.Get(), hwnd);
                if (IsWindowVisible(hwnd)) {
                    inst.m_controller->put_IsVisible(TRUE);
                }
            }
            break;
        }
        case WM_DPICHANGED:
        case WM_DISPLAYCHANGE:
            if (!inst.m_updatingPlacement && IsWindowVisible(hwnd)) {
                inst.updatePlacement();
            }
            if (inst.m_controller) {
                syncWebViewDpi(inst.m_controller.Get(), hwnd);
            }
            return 0;
        case WM_ACTIVATEAPP:
            if (!inst.m_webViewReady.load() || inst.m_pendingReveal) break; // 首帧/唤醒揭幕前严禁失焦误杀
            if (wParam == FALSE && inst.m_visible.load()) {
                const uint64_t elapsed = GetTickCount64() - inst.m_showTimeTick;
                if (elapsed < 300) break; // 初始渲染与点击释放防抖 (300ms)
                if (tools3000::tray::TrayIcon::instance().isCursorOnTrayIcon()) {
                    break;
                }
                const HWND foreground = GetForegroundWindow();
                if (foreground == hwnd || (foreground && IsChild(hwnd, foreground))) {
                    break;
                }
                if (isTaskbarOrOverflowWindow(foreground) || inst.isInvokerDockWindow(foreground)) {
                    break;
                }
                inst.hide();
            }
            break;
        case WM_ACTIVATE:
            if (LOWORD(wParam) == WA_INACTIVE) {
                if (!inst.m_webViewReady.load() || inst.m_pendingReveal) break; // 首帧/唤醒揭幕前严禁失焦误杀
                if (inst.m_visible.load()) {
                    const uint64_t elapsed = GetTickCount64() - inst.m_showTimeTick;
                    if (elapsed < 300) break; // 初始渲染与点击释放防抖 (300ms)
                    if (tools3000::tray::TrayIcon::instance().isCursorOnTrayIcon()) {
                        break;
                    }
                    const HWND foreground = GetForegroundWindow();
                    if (foreground == hwnd || (foreground && IsChild(hwnd, foreground))) {
                        break;
                    }
                    if (isTaskbarOrOverflowWindow(foreground) || inst.isInvokerDockWindow(foreground)) {
                        break;
                    }
                    inst.hide();
                }
            } else {
                if (inst.m_controller) {
                    inst.m_controller->put_IsVisible(TRUE);
                    inst.m_controller->MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                }
            }
            break;
        case WM_KILLFOCUS:
            if (!inst.m_webViewReady.load() || inst.m_pendingReveal) break; // 首帧/唤醒揭幕前严禁失焦误杀
            if (inst.m_visible.load()) {
                HWND newFocus = reinterpret_cast<HWND>(wParam);
                if (newFocus != hwnd && (!newFocus || !IsChild(hwnd, newFocus))) {
                    const uint64_t elapsed = GetTickCount64() - inst.m_showTimeTick;
                    if (elapsed < 300) break; // 初始渲染与点击释放防抖 (300ms)
                    if (tools3000::tray::TrayIcon::instance().isCursorOnTrayIcon()) {
                        break;
                    }
                    if (isTaskbarOrOverflowWindow(newFocus) || inst.isInvokerDockWindow(newFocus)) {
                        break;
                    }
                    const HWND foreground = GetForegroundWindow();
                    if (foreground == hwnd || (foreground && IsChild(hwnd, foreground))) {
                        break;
                    }
                    if (isTaskbarOrOverflowWindow(foreground) || inst.isInvokerDockWindow(foreground)) {
                        break;
                    }
                    inst.hide();
                }
            }
            break;
        case WM_TIMER: {
            if (wParam == IDT_REVEAL_FALLBACK) {
                KillTimer(hwnd, IDT_REVEAL_FALLBACK);
                inst.markFrameReady(true);
                break;
            }
            if (wParam == IDT_DEFERRED_SUSPEND) {
                KillTimer(hwnd, IDT_DEFERRED_SUSPEND);
                if (!inst.m_visible.load()) {
                    inst.enterDeferredSuspend();
                }
                break;
            }
            if (wParam == IDT_IDLE_DESTROY) {
                KillTimer(hwnd, IDT_IDLE_DESTROY);
                if (!inst.m_visible.load()) {
                    inst.releaseWebViewOnIdle();
                }
                break;
            }
            if (wParam == IDT_TRAY_AUTOHIDE) {
                if (!inst.m_visible.load()) {
                    KillTimer(hwnd, IDT_TRAY_AUTOHIDE);
                    break;
                }
                if (inst.m_pendingReveal) {
                    break;
                }
                const uint64_t elapsed = GetTickCount64() - inst.m_showTimeTick;
                if (elapsed < 300) {
                    // 初始创建与托盘图标点击释放容差期 (300ms)
                    break;
                }

                // 1. 外部鼠标点击判定：若用户在托盘卡片外部按下了鼠标左键或右键，收起
                const bool lButtonDown = (GetAsyncKeyState(VK_LBUTTON) & 0x8000) != 0;
                const bool rButtonDown = (GetAsyncKeyState(VK_RBUTTON) & 0x8000) != 0;
                if (lButtonDown || rButtonDown) {
                    POINT curPt{};
                    GetCursorPos(&curPt);
                    RECT winRc{};
                    GetWindowRect(hwnd, &winRc);
                    if (!PtInRect(&winRc, curPt)) {
                        HWND ptWnd = WindowFromPoint(curPt);
                        if (tools3000::tray::TrayIcon::instance().isCursorOnTrayIcon() ||
                            isTaskbarOrOverflowWindow(ptWnd) ||
                            inst.isInvokerDockWindow(ptWnd)) {
                            // 点击在任务栏、托盘图标或呼出 Dock 区域时，交由托盘原生点击消息自主处理 Toggle 收起
                            break;
                        }
                        inst.hide();
                        KillTimer(hwnd, IDT_TRAY_AUTOHIDE);
                        break;
                    }
                }

                // 2. 外部前台切换判定：若前台窗口不是本窗口且不是本窗口的子控件，立即收起
                const HWND foreground = GetForegroundWindow();
                if (foreground && foreground != hwnd && !IsChild(hwnd, foreground)) {
                    if (tools3000::tray::TrayIcon::instance().isCursorOnTrayIcon() ||
                        isTaskbarOrOverflowWindow(foreground) ||
                        inst.isInvokerDockWindow(foreground)) {
                        break;
                    }
                    inst.hide();
                    KillTimer(hwnd, IDT_TRAY_AUTOHIDE);
                    break;
                }
            }
            break;
        }
        case WM_DESTROY:
            KillTimer(hwnd, IDT_TRAY_AUTOHIDE);
            KillTimer(hwnd, IDT_IDLE_DESTROY);
            KillTimer(hwnd, IDT_DEFERRED_SUSPEND);
            KillTimer(hwnd, IDT_REVEAL_FALLBACK);
            if (inst.m_hwnd == hwnd) inst.m_hwnd = nullptr;
            inst.destroy();
            break;
    }
    return DefWindowProcW(hwnd, uMsg, wParam, lParam);
        });
}

} // namespace tools3000::ui
