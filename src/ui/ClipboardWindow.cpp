// ─────────────────────────────────────────────────────────────────────────────
// ClipboardWindow.cpp — 极速呼出剪贴板历史无边框悬浮面板实现
// ─────────────────────────────────────────────────────────────────────────────

#include "ui/ClipboardWindow.h"
#include "clipboard/ClipboardManager.h"
#include "clipboard/ClipboardNativeDrag.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DragCursorUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "core/utils/SystemResourceProfile.h"
#include "ui/KeyboardPipeline.h"
#include "ui/WebViewDpi.h"
#include "ui/WebViewEnvironmentManager.h"
#include "ui/WebViewSecurity.h"
#include "ui/WebViewWindowStyle.h"

#include "../resource.h"

#include <WebView2.h>
#include <dwmapi.h>
#include <nlohmann/json.hpp>
#include <wrl/event.h>

#include <algorithm>
#include <cmath>
#include <filesystem>
#include <utility>

using Microsoft::WRL::Callback;
using Microsoft::WRL::ComPtr;
using json = nlohmann::json;

#ifndef DWMWA_CLOAK
#define DWMWA_CLOAK 13
#endif
#ifndef DWMWA_USE_IMMERSIVE_DARK_MODE
#define DWMWA_USE_IMMERSIVE_DARK_MODE 20
#endif
#ifndef DWMWA_SYSTEMBACKDROP_TYPE
#define DWMWA_SYSTEMBACKDROP_TYPE 38
#define DWMSBT_TRANSIENTWINDOW 3
#endif

namespace tools3000::ui {

namespace {

constexpr const wchar_t* kClipboardWindowClass = L"Tools3000_ClipboardWindow";
constexpr const wchar_t* kClipboardBlobsHost = L"clipboard-blobs.tools3000.local";

std::string queryMonitorDeviceName(HMONITOR mon) {
    if (!mon) return {};
    MONITORINFOEXW mi{};
    mi.cbSize = sizeof(mi);
    if (!GetMonitorInfoW(mon, &mi)) return {};
    return tools3000::core::WinUtils::wstringToUtf8(mi.szDevice);
}

std::vector<ClipboardWindow::MonitorLayoutTarget> enumerateClipboardMonitors() {
    std::vector<ClipboardWindow::MonitorLayoutTarget> out;
    struct EnumCtx {
        std::vector<ClipboardWindow::MonitorLayoutTarget>* list;
    } ctx{&out};

    EnumDisplayMonitors(
        nullptr,
        nullptr,
        [](HMONITOR hMon, HDC, LPRECT, LPARAM lp) -> BOOL {
            auto* c = reinterpret_cast<EnumCtx*>(lp);
            MONITORINFOEXW mi{};
            mi.cbSize = sizeof(mi);
            if (!GetMonitorInfoW(hMon, &mi)) return TRUE;
            ClipboardWindow::MonitorLayoutTarget item;
            item.deviceName = tools3000::core::WinUtils::wstringToUtf8(mi.szDevice);
            item.workArea = mi.rcWork;
            item.dpi = tools3000::core::dpi::effectiveDpiForMonitor(hMon);
            item.isPrimary = (mi.dwFlags & MONITORINFOF_PRIMARY) != 0;
            c->list->push_back(std::move(item));
            return TRUE;
        },
        reinterpret_cast<LPARAM>(&ctx));
    return out;
}

void syncClipboardBackdropColor(ICoreWebView2Controller* controller) {
    if (!controller) return;
    ComPtr<ICoreWebView2Controller2> c2;
    if (SUCCEEDED(controller->QueryInterface(IID_PPV_ARGS(&c2))) && c2) {
        const auto bg = tools3000::core::NativeThemePalette::isEffectiveDarkMode()
            ? COREWEBVIEW2_COLOR{255, 22, 24, 30}
            : COREWEBVIEW2_COLOR{255, 248, 250, 252};
        c2->put_DefaultBackgroundColor(bg);
    }
}

}  // namespace

ClipboardWindow& ClipboardWindow::instance() {
    static ClipboardWindow inst;
    return inst;
}

ClipboardWindow::~ClipboardWindow() {
    destroy();
}

bool ClipboardWindow::isVisible() const noexcept {
    return m_visible.load(std::memory_order_acquire) && m_hwnd && IsWindowVisible(m_hwnd);
}

HWND ClipboardWindow::resolveValidTargetForegroundHwnd(HWND candidate, HWND selfHwnd) noexcept {
    return tools3000::clipboard::ClipboardManager::normalizeValidTargetHwnd(candidate, selfHwnd);
}

HWND ClipboardWindow::resolvePasteTargetHwnd() const noexcept {
    // 1. 优先实时查询当前系统前台窗口：无焦点悬浮态下用户目标（含桌面 F2 / 资源管理器重命名框）
    //    始终处于前台激活态，实时获取可彻底杜绝陈旧/失效句柄误贴到后台其他软件。
    const HWND liveFg = GetForegroundWindow();
    if (liveFg && (!m_hwnd || (liveFg != m_hwnd && !IsChild(m_hwnd, liveFg)))) {
        if (HWND validLive = resolveValidTargetForegroundHwnd(liveFg, m_hwnd)) {
            return validLive;
        }
    }
    // 2. 当剪贴板自身因搜索/编辑已切入交互焦点态时，安全回退到呼出前记录的目标窗口
    if (m_previousForegroundHwnd && IsWindow(m_previousForegroundHwnd)) {
        if (HWND validPrev = resolveValidTargetForegroundHwnd(m_previousForegroundHwnd, m_hwnd)) {
            return validPrev;
        }
    }
    return nullptr;
}

bool ClipboardWindow::isForegroundActive() const noexcept {
    if (!m_hwnd || !IsWindow(m_hwnd) || !IsWindowVisible(m_hwnd) || IsIconic(m_hwnd)) {
        return false;
    }
    return tools3000::clipboard::ClipboardManager::isTargetForegroundActive(m_hwnd);
}

void ClipboardWindow::installForegroundTracker() {
    if (m_fgEventHook != nullptr) return;
    // 仅在剪贴板面板可见期间订阅系统前台窗口切换事件（关闭后立刻卸载，闲置 0 钩子）：
    // 置顶或拖拽驻留期间从软件 A 切到软件 B 时，第一时间实时刷新 m_previousForegroundHwnd，
    // 彻底消除跨进程 WM_ACTIVATE(lParam==0) 盲区与“切到 B 仍贴到 A”痛点。
    m_fgEventHook = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND,
        EVENT_SYSTEM_FOREGROUND,
        nullptr,
        &ClipboardWindow::foregroundWinEventProc,
        0,
        0,
        WINEVENT_OUTOFCONTEXT);
}

void ClipboardWindow::uninstallForegroundTracker() {
    if (m_fgEventHook != nullptr) {
        UnhookWinEvent(m_fgEventHook);
        m_fgEventHook = nullptr;
    }
}

void CALLBACK ClipboardWindow::foregroundWinEventProc(
    HWINEVENTHOOK /*hWinEventHook*/,
    DWORD event,
    HWND hwnd,
    LONG idObject,
    LONG /*idChild*/,
    DWORD /*idEventThread*/,
    DWORD /*dwmsEventTime*/) {
    if (event != EVENT_SYSTEM_FOREGROUND || !hwnd || idObject != OBJID_WINDOW) {
        return;
    }
    auto& self = ClipboardWindow::instance();
    if (!self.m_visible.load(std::memory_order_acquire)) {
        return;
    }
    if (self.m_inSizeMove || self.m_inNativeDrag.load(std::memory_order_acquire)) {
        return;
    }
    const HWND validRoot = resolveValidTargetForegroundHwnd(hwnd, self.m_hwnd);
    if (validRoot) {
        self.m_previousForegroundHwnd = validRoot;
    }
}

void ClipboardWindow::toggle(HINSTANCE hInstance) {
    if (m_pendingReveal) {
        // 冷启动首帧准备阶段再按热键：保持等待显形，绝不中途误关导致“连按三下才呼出”
        LOG_INFO("ClipboardWindow: toggle ignored during cold-start pending reveal");
        return;
    }
    const bool focusPreservingNow = !m_focusActivated.load(std::memory_order_acquire);
    if (shouldHideOnToggle(isVisible(), m_pendingReveal, isForegroundActive(), focusPreservingNow)) {
        hide();
    } else {
        show(hInstance);
    }
}

void ClipboardWindow::show(HINSTANCE hInstance) {
    if (!hInstance) {
        hInstance = GetModuleHandleW(nullptr);
    }

    // 呼出前微秒级核对系统剪贴板序列号：兜底补采任何因源应用短持锁或睡眠/RDP 漏掉的最新复制
    tools3000::clipboard::ClipboardManager::instance().syncSystemClipboardIfNeeded();

    const HWND fgBeforeShow = GetForegroundWindow();
    if (fgBeforeShow && (!m_hwnd || (fgBeforeShow != m_hwnd && !IsChild(m_hwnd, fgBeforeShow)))) {
        // 每次呼出同步刷新为实时前台判定结果（有效则锁定新目标含编辑态桌面，无效则清空陈旧僵尸句柄防误串后台窗）
        m_previousForegroundHwnd = resolveValidTargetForegroundHwnd(fgBeforeShow, m_hwnd);
    }

    if (!m_hwnd || !IsWindow(m_hwnd)) {
        if (!createWindow(hInstance)) return;
        m_suspendedOrCold = true;
        initializeWebView2();
    } else {
        KillTimer(m_hwnd, IDT_IDLE_DESTROY);
        KillTimer(m_hwnd, IDT_DEFERRED_SUSPEND);
        KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);
        if ((!m_webView || !m_controller) && !m_webViewInitializing) {
            m_suspendedOrCold = true;
            m_autoRebuildCount = 0;
            m_autoRebuildWindowStartTick = 0;
            initializeWebView2();
        }
    }

    applyThemeChrome();
    updatePlacement();
    m_showTimeTick = GetTickCount64();
    m_visible.store(true, std::memory_order_release);
    installForegroundTracker();

    const bool readyToRevealNow = m_webViewReady && m_controller != nullptr && m_webView != nullptr;
    if (readyToRevealNow) {
        const bool wasSuspended = m_suspendedOrCold;
        const bool needCloak = shouldCloakOnShow(true, wasSuspended);
        if (wasSuspended && !tryResumeWebViewOrRecover("clipboard_show_resume")) {
            return;
        }
        bool cloaked = false;
        if (needCloak) {
            cloaked = setWindowCloaked(true, REVEAL_FALLBACK_WARM_MS);
            m_pendingReveal = cloaked;
        } else {
            m_pendingReveal = false;
            setWindowCloaked(false);
        }

        RECT rc{};
        GetClientRect(m_hwnd, &rc);
        m_controller->put_Bounds(rc);
        const HRESULT visHr = m_controller->put_IsVisible(TRUE);
        if (WebViewEnvironmentManager::isInvalidStateHresult(visHr)) {
            resetZombieWebView(true, true, "clipboard_show_invalid_state");
            return;
        }
        syncWebViewDpi(m_controller.Get(), m_hwnd);
        syncClipboardBackdropColor(m_controller.Get());
        revealWindowNow(cloaked);
        notifyShownToWeb();
        LOG_INFO("ClipboardWindow: show initiated (wasSuspended={}, cloaked={})", wasSuspended, cloaked);
        return;
    }

    // 冷启动 / 闲置重建路径：通过原生 DWMWA_CLOAK 隐身让宿主进入真实可见布局态，
    // 驱动 Chromium 全速完成 React 挂载、首屏数据加载与双 rAF 渲染，彻底零空白闪现；
    // 若非 DWM 环境不支持 Cloak，则优雅退回 SW_HIDE + 兜底超时机制。
    m_pendingReveal = true;
    const bool cloaked = setWindowCloaked(true, REVEAL_FALLBACK_COLD_MS);
    if (cloaked) {
        revealWindowNow(/*keepCloaked=*/true);
    } else {
        SetTimer(
            m_hwnd,
            IDT_REVEAL_FALLBACK,
            REVEAL_FALLBACK_COLD_MS,
            nullptr);
    }
    LOG_INFO("ClipboardWindow: cold-start pending reveal (cloaked={})", cloaked);
}

void ClipboardWindow::setNoActivateStyle(bool noActivate) {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    const LONG_PTR ex = GetWindowLongPtrW(m_hwnd, GWL_EXSTYLE);
    const LONG_PTR nextEx = noActivate ? (ex | WS_EX_NOACTIVATE) : (ex & ~WS_EX_NOACTIVATE);
    if (nextEx != ex) {
        SetWindowLongPtrW(m_hwnd, GWL_EXSTYLE, nextEx);
    }
}

void ClipboardWindow::enterFocusPreservingMode() {
    {
        std::lock_guard lock(m_navMutex);
        m_consumedNavVks.clear();
    }

    // 1. 挂载轻量键盘导航拦截器（仅无焦点悬浮可见期间生效，隐藏或切入搜索打字态立刻解绑，平时 1ns 跳过）：
    //    在零抢焦前提下接管 ↑/↓/PageUp/PageDown/Enter/Shift+Enter/Esc/Ctrl+F/Alt+1..9，
    //    彻底保证资源管理器/第三方管理器/VS Code F2/Excel 重命名输入框 0 失焦、0 消失！
    tools3000::core::KeyboardHook::instance().setOverlayNavInterceptor(
        [this](DWORD vkCode, WPARAM wParam, tools3000::core::ModKey mods) -> bool {
            if (!m_visible.load(std::memory_order_acquire) ||
                m_focusActivated.load(std::memory_order_acquire) ||
                m_pendingReveal) {
                return false;
            }
            const bool isDown = (wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN);
            const bool isUp = (wParam == WM_KEYUP || wParam == WM_SYSKEYUP);
            if (isUp) {
                std::lock_guard lock(m_navMutex);
                return m_consumedNavVks.erase(vkCode) > 0;
            }
            if (!isDown) return false;

            const UINT rawMods = static_cast<UINT>(mods);
            const bool hasCtrl = (rawMods & MOD_CONTROL) != 0;
            const bool hasAlt = (rawMods & MOD_ALT) != 0;
            const bool hasShift = (rawMods & MOD_SHIFT) != 0;
            const bool hasWin = (rawMods & MOD_WIN) != 0;

            std::string navAction;
            int digit = 0;
            if (!hasCtrl && !hasAlt && !hasWin) {
                if (vkCode == VK_ESCAPE && !hasShift) {
                    navAction = "Escape";
                } else if (vkCode == VK_UP) {
                    navAction = "ArrowUp";
                } else if (vkCode == VK_DOWN) {
                    navAction = "ArrowDown";
                } else if (vkCode == VK_PRIOR) {
                    navAction = "PageUp";
                } else if (vkCode == VK_NEXT) {
                    navAction = "PageDown";
                } else if (vkCode == VK_RETURN) {
                    navAction = "Enter";
                }
            } else if (hasCtrl && !hasAlt && !hasShift && !hasWin && vkCode == 'F') {
                navAction = "FocusSearch";
            } else if (hasAlt && !hasCtrl && !hasWin && vkCode >= '1' && vkCode <= '9') {
                navAction = "AltDigit";
                digit = static_cast<int>(vkCode - '0');
            }

            if (navAction.empty()) {
                return false;
            }

            {
                std::lock_guard lock(m_navMutex);
                m_consumedNavVks.insert(vkCode);
            }
            const uint64_t gen = m_generation.load(std::memory_order_acquire);
            tools3000::core::MainThreadDispatcher::instance().postDeferred(
                [this, gen, navAction = std::move(navAction), hasShift, digit]() {
                    if (gen != m_generation.load(std::memory_order_acquire) ||
                        !m_visible.load(std::memory_order_acquire)) {
                        return;
                    }
                    if (navAction == "FocusSearch") {
                        requestInteractiveFocus();
                    }
                    json envelope = {
                        {"type", "event"},
                        {"event", "clipboard:navKey"},
                        {"data", {
                            {"key", navAction},
                            {"shift", hasShift},
                            {"digit", digit}
                        }}
                    };
                    pushEventJson(envelope.dump());
                });
            return true;
        });

    // 2. 复用全局唯一 MouseHook 广播的 MouseActivityEvent 实现点击面板外部自动关闭（0 新钩子）
    if (m_outsideClickSubId == 0) {
        m_outsideClickSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::MouseActivityEvent>(
            [this](const tools3000::core::MouseActivityEvent& ev) {
                if (ev.button < 0) return; // 仅响应鼠标点击按下，忽略移动
                if (!m_visible.load(std::memory_order_acquire) ||
                    m_focusActivated.load(std::memory_order_acquire) ||
                    m_pendingReveal || m_pinned || m_inSizeMove ||
                    m_inNativeDrag.load(std::memory_order_acquire) || m_dragSessionHold) {
                    return;
                }
                const uint64_t nowTick = GetTickCount64();
                if (nowTick >= m_showTimeTick && (nowTick - m_showTimeTick) <= 220) {
                    return;
                }
                if (m_lastNativeDragEndTick != 0 &&
                    nowTick >= m_lastNativeDragEndTick &&
                    (nowTick - m_lastNativeDragEndTick) < NATIVE_DRAG_HIDE_GRACE_MS) {
                    return;
                }
                const HWND hwnd = m_hwnd;
                if (!hwnd || !IsWindow(hwnd)) return;
                RECT rc{};
                if (!GetWindowRect(hwnd, &rc)) return;
                const POINT pt{ev.x, ev.y};
                if (PtInRect(&rc, pt)) {
                    return;
                }
                if (!tools3000::clipboard::ClipboardManager::instance().getSettings().hideOnBlur) {
                    return;
                }
                const uint64_t gen = m_generation.load(std::memory_order_acquire);
                tools3000::core::MainThreadDispatcher::instance().postDeferred([this, gen]() {
                    if (gen != m_generation.load(std::memory_order_acquire)) return;
                    if (m_visible.load(std::memory_order_acquire) &&
                        !m_focusActivated.load(std::memory_order_acquire) &&
                        !m_pinned && !m_inSizeMove && !m_dragSessionHold &&
                        !m_inNativeDrag.load(std::memory_order_acquire)) {
                        hide();
                    }
                });
            });
    }
}

void ClipboardWindow::leaveFocusPreservingMode() {
    tools3000::core::KeyboardHook::instance().setOverlayNavInterceptor(nullptr);
    if (m_outsideClickSubId != 0) {
        tools3000::core::EventBus::instance().unsubscribe(m_outsideClickSubId);
        m_outsideClickSubId = 0;
    }
    std::lock_guard lock(m_navMutex);
    m_consumedNavVks.clear();
}

void ClipboardWindow::requestInteractiveFocus() {
    if (!m_hwnd || !IsWindow(m_hwnd) || !m_visible.load(std::memory_order_acquire)) return;
    if (m_pendingReveal || m_cloakedForReveal) {
        completePendingReveal(true);
    }
    if (m_focusActivated.exchange(true, std::memory_order_acq_rel)) {
        return;
    }
    leaveFocusPreservingMode();
    setNoActivateStyle(false);
    if (!tools3000::core::WinUtils::activateWindowForeground(m_hwnd)) {
        BringWindowToTop(m_hwnd);
        SetForegroundWindow(m_hwnd);
    }
    SetActiveWindow(m_hwnd);
    SetFocus(m_hwnd);
    if (m_controller) {
        m_controller->MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
    }
    LOG_DEBUG("[ClipboardNoActivate] Switched to interactive typing focus mode on user request");
}

bool ClipboardWindow::setWindowCloaked(bool cloaked, UINT fallbackTimeoutMs) {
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

void ClipboardWindow::revealWindowNow(bool keepCloaked) {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    if (!keepCloaked) {
        KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);
        m_pendingReveal = false;
        m_suspendedOrCold = false;
    }
    m_showTimeTick = GetTickCount64();
    m_focusActivated.store(false, std::memory_order_release);
    setNoActivateStyle(true);
    installForegroundTracker();

    // 默认以无焦点悬浮态 (WS_EX_NOACTIVATE + SW_SHOWNOACTIVATE + HWND_TOPMOST) 呈现：
    // 彻底消除对资源管理器/第三方管理器文件重命名框、VS Code F2、Excel 单元格编辑态的焦点打断！
    if (IsIconic(m_hwnd)) {
        ShowWindow(m_hwnd, SW_SHOWNOACTIVATE);
    }
    SetWindowPos(
        m_hwnd,
        HWND_TOPMOST,
        0, 0, 0, 0,
        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    if (m_controller) {
        RECT rc{};
        GetClientRect(m_hwnd, &rc);
        m_controller->put_Bounds(rc);
        m_controller->put_IsVisible(TRUE);
        syncWebViewDpi(m_controller.Get(), m_hwnd);
        syncClipboardBackdropColor(m_controller.Get());
    }
    if (!keepCloaked) {
        setWindowCloaked(false);
        enterFocusPreservingMode();
        LOG_INFO("[ClipboardNoActivate] Revealed clipboard window in focus-preserving mode (ready={}, pinned={})",
                 m_webViewReady, m_pinned);
    }
}

void ClipboardWindow::completePendingReveal(bool viaFallback) {
    if (!m_hwnd || !IsWindow(m_hwnd)) {
        m_pendingReveal = false;
        m_cloakedForReveal = false;
        return;
    }
    KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);
    if (!m_visible.load(std::memory_order_acquire)) {
        m_pendingReveal = false;
        setWindowCloaked(false);
        return;
    }
    const bool wasCloaked = m_cloakedForReveal;
    m_pendingReveal = false;
    m_suspendedOrCold = false;
    m_showTimeTick = GetTickCount64();
    if (wasCloaked) {
        if (m_controller) {
            RECT rc{};
            GetClientRect(m_hwnd, &rc);
            m_controller->put_Bounds(rc);
            m_controller->put_IsVisible(TRUE);
            syncWebViewDpi(m_controller.Get(), m_hwnd);
            syncClipboardBackdropColor(m_controller.Get());
        }
        setWindowCloaked(false);
        enterFocusPreservingMode();
        LOG_INFO("ClipboardWindow: atomic uncloak completed (viaFallback={}, ready={}, pinned={})",
                 viaFallback, m_webViewReady, m_pinned);
    } else {
        revealWindowNow(false);
    }
}

void ClipboardWindow::enterDeferredSuspend() {
    if (!m_hwnd || !IsWindow(m_hwnd) || m_visible.load(std::memory_order_acquire)) return;
    KillTimer(m_hwnd, IDT_DEFERRED_SUSPEND);
    m_suspendedOrCold = true;
    if (m_controller) {
        m_controller->put_IsVisible(FALSE);
    }
    if (m_webView) {
        requestSuspendWebViewOrRecover("clipboard_deferred_suspend");
    }
}

void ClipboardWindow::hide() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);
    KillTimer(m_hwnd, IDT_PASTE_TOPMOST_RELEASE);
    m_pendingReveal = false;
    setWindowCloaked(false);
    m_dragSessionHold = false;
    m_pasteTopmostHold = false;
    m_lastPasteKeepOpenTick.store(0, std::memory_order_release);
    m_activeSelectedImageId.store(0, std::memory_order_release);
    m_focusActivated.store(false, std::memory_order_release);
    leaveFocusPreservingMode();
    uninstallForegroundTracker();
    setNoActivateStyle(true);
    if (!m_pinned) {
        SetWindowPos(
            m_hwnd,
            HWND_NOTOPMOST,
            0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    ShowWindow(m_hwnd, SW_HIDE);
    m_visible.store(false, std::memory_order_release);
    // 延迟 25 秒再软挂起 WebView2，超硬件分级闲置阈值后再彻底销毁归还全部物理内存。
    SetTimer(m_hwnd, IDT_DEFERRED_SUSPEND, DEFERRED_SUSPEND_DELAY_MS, nullptr);
    SetTimer(m_hwnd, IDT_IDLE_DESTROY,
             tools3000::core::currentAdaptiveResourceBudgets().clipboardIdleDestroyMs, nullptr);
}

void ClipboardWindow::destroy() {
    unregisterEnvironmentLostListener();
    m_activeSelectedImageId.store(0, std::memory_order_release);
    m_focusActivated.store(false, std::memory_order_release);
    leaveFocusPreservingMode();
    uninstallForegroundTracker();
    m_dragSessionHold = false;
    m_pasteTopmostHold = false;
    m_resettingWebView = false;
    m_autoRebuildCount = 0;
    m_autoRebuildWindowStartTick = 0;
    m_lastPasteKeepOpenTick.store(0, std::memory_order_release);
    tools3000::core::MessageBridge::instance().unregisterEventPusher("clipboard_window");
    m_suspendController.abandon();
    ++m_generation;
    if (m_hwnd && IsWindow(m_hwnd)) {
        setWindowCloaked(false);
        KillTimer(m_hwnd, IDT_IDLE_DESTROY);
        KillTimer(m_hwnd, IDT_DEFERRED_SUSPEND);
        KillTimer(m_hwnd, IDT_REVEAL_FALLBACK);
        KillTimer(m_hwnd, IDT_PASTE_TOPMOST_RELEASE);
    }
    if (m_controller) {
        m_controller->Close();
        m_controller = nullptr;
    }
    m_webView = nullptr;
    m_environment = nullptr;
    m_envLease.reset();

    const HWND hwnd = std::exchange(m_hwnd, nullptr);
    if (hwnd && IsWindow(hwnd)) {
        DestroyWindow(hwnd);
    }
    m_visible.store(false, std::memory_order_release);
    m_inNativeDrag.store(false, std::memory_order_release);
    m_lastNativeDragEndTick = 0;
    m_webViewReady = false;
    m_webViewInitializing = false;
    m_suspendedOrCold = true;
    m_pendingReveal = false;
    m_cloakedForReveal = false;
    tools3000::core::WinUtils::trimWorkingSet();
}

void ClipboardWindow::pushEventJson(const std::string& envelopeJson) {
    if (envelopeJson.empty()) return;
    const uint64_t generation = m_generation.load();
    tools3000::core::MainThreadDispatcher::instance().post([this, generation, envelopeJson]() {
        if (generation != m_generation.load() || !m_webView || !m_webViewReady) return;
        const std::wstring wMsg = tools3000::core::WinUtils::utf8ToWstring(envelopeJson);
        m_webView->PostWebMessageAsString(wMsg.c_str());
    });
}

void ClipboardWindow::notifyShownToWeb() {
    if (!m_webView || !m_webViewReady) return;
    m_webView->PostWebMessageAsString(LR"({"type":"event","event":"clipboard:shown","data":{"preserveFocus":true}})");
    notifyWindowStateToWeb();
}

void ClipboardWindow::notifyWindowStateToWeb() {
    if (!m_webView || !m_webViewReady) return;
    const auto cfg = tools3000::clipboard::ClipboardManager::instance().getSettings();
    const bool fixedMode = (cfg.windowPositionMode == "fixed");
    const bool boundsLocked = fixedMode && cfg.lockWindowBounds;
    json payload = {
        {"type", "event"},
        {"event", "clipboard:windowState"},
        {"data", {
            {"pinned", m_pinned},
            {"maximized", m_maximized},
            {"positionMode", cfg.windowPositionMode},
            {"fixedLocked", fixedMode},
            {"lockBounds", boundsLocked}
        }}
    };
    const std::wstring wMsg = tools3000::core::WinUtils::utf8ToWstring(payload.dump());
    m_webView->PostWebMessageAsString(wMsg.c_str());
}

void ClipboardWindow::setPinned(bool pinned) {
    m_pinned = pinned;
    if (!m_pinned) {
        m_dragSessionHold = false;
        m_pasteTopmostHold = false;
        if (m_hwnd && IsWindow(m_hwnd)) {
            KillTimer(m_hwnd, IDT_PASTE_TOPMOST_RELEASE);
        }
    }
    if (m_hwnd && IsWindow(m_hwnd)) {
        const bool keepTopmost = m_pinned || (m_visible.load(std::memory_order_acquire) && !m_focusActivated.load(std::memory_order_acquire));
        SetWindowPos(
            m_hwnd,
            keepTopmost ? HWND_TOPMOST : HWND_NOTOPMOST,
            0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    notifyWindowStateToWeb();
}

void ClipboardWindow::armPasteKeepOpenGrace() noexcept {
    m_lastPasteKeepOpenTick.store(GetTickCount64(), std::memory_order_release);
}

void ClipboardWindow::markPasteKeepOpenSession() {
    armPasteKeepOpenGrace();
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    if (!m_pinned) {
        m_pasteTopmostHold = true;
        SetWindowPos(
            m_hwnd,
            HWND_TOPMOST,
            0, 0, 0, 0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        SetTimer(
            m_hwnd,
            IDT_PASTE_TOPMOST_RELEASE,
            static_cast<UINT>(PASTE_KEEP_OPEN_GRACE_MS),
            nullptr);
    }
}

void ClipboardWindow::toggleMaximize() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    if (IsZoomed(m_hwnd)) {
        ShowWindow(m_hwnd, SW_RESTORE);
    } else {
        // 最大化前先记住普通态位置尺寸，供还原与下次呼出复用
        RECT rc{};
        if (GetWindowRect(m_hwnd, &rc) && (rc.right - rc.left) > 200 && (rc.bottom - rc.top) > 200) {
            m_customBounds = rc;
            m_hasCustomBounds = true;
        }
        ShowWindow(m_hwnd, SW_MAXIMIZE);
    }
    if (m_controller) {
        RECT rc{};
        GetClientRect(m_hwnd, &rc);
        m_controller->put_Bounds(rc);
        syncWebViewDpi(m_controller.Get(), m_hwnd);
    }
}

void ClipboardWindow::applyThemeChrome() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    tools3000::core::WinUtils::applyImmersiveDarkMode(
        m_hwnd, tools3000::core::NativeThemePalette::isEffectiveDarkMode());
    syncClipboardBackdropColor(m_controller.Get());
}

bool ClipboardWindow::captureCurrentBoundsAsFixed() {
    auto& mgr = tools3000::clipboard::ClipboardManager::instance();
    auto s = mgr.getSettings();
    if (!m_hwnd || !IsWindow(m_hwnd) || IsIconic(m_hwnd)) {
        return false;
    }
    RECT rc{};
    if (!GetWindowRect(m_hwnd, &rc)) return false;
    const int physW = rc.right - rc.left;
    const int physH = rc.bottom - rc.top;
    if (physW < 200 || physH < 200) return false;

    HMONITOR mon = MonitorFromWindow(m_hwnd, MONITOR_DEFAULTTONEAREST);
    if (!mon) mon = tools3000::core::dpi::activeMonitor();
    const RECT work = tools3000::core::dpi::workArea(mon);
    const unsigned dpi = tools3000::core::dpi::effectiveDpiForMonitor(mon);
    const float scale = tools3000::core::dpi::scaleForDpi(dpi);

    const int dipW = std::clamp(static_cast<int>(std::lround(physW / scale)), 560, 2400);
    const int dipH = std::clamp(static_cast<int>(std::lround(physH / scale)), 420, 1600);
    const int availW = (std::max)(1, static_cast<int>(work.right - work.left) - physW);
    const int availH = (std::max)(1, static_cast<int>(work.bottom - work.top) - physH);
    const double relX = std::clamp(static_cast<double>(rc.left - work.left) / static_cast<double>(availW), 0.0, 1.0);
    const double relY = std::clamp(static_cast<double>(rc.top - work.top) / static_cast<double>(availH), 0.0, 1.0);

    s.windowPositionMode = "fixed";
    s.windowWidthDip = dipW;
    s.windowHeightDip = dipH;
    s.hasFixedAnchor = true;
    s.fixedX = rc.left;
    s.fixedY = rc.top;
    s.fixedRelX = relX;
    s.fixedRelY = relY;
    s.fixedMonitorDevice = queryMonitorDeviceName(mon);

    m_customBounds = rc;
    m_hasCustomBounds = true;
    const bool saved = mgr.updateSettings(s);
    notifyWindowStateToWeb();
    LOG_INFO("ClipboardWindow: captured fixed bounds x={}, y={}, {}x{} DIP on {}",
             s.fixedX, s.fixedY, s.windowWidthDip, s.windowHeightDip, s.fixedMonitorDevice);
    return saved;
}

bool ClipboardWindow::toggleFixedPlacement() {
    auto& mgr = tools3000::clipboard::ClipboardManager::instance();
    auto s = mgr.getSettings();
    if (s.windowPositionMode == "fixed") {
        s.windowPositionMode = "follow_mouse";
        const bool saved = mgr.updateSettings(s);
        notifyWindowStateToWeb();
        LOG_INFO("ClipboardWindow: switched placement mode back to follow_mouse");
        return saved;
    }
    return captureCurrentBoundsAsFixed();
}

void ClipboardWindow::resetPlacementToDefault() {
    auto& mgr = tools3000::clipboard::ClipboardManager::instance();
    auto s = mgr.getSettings();
    s.windowPositionMode = "follow_mouse";
    s.windowWidthDip = 760;
    s.windowHeightDip = 560;
    s.hasFixedAnchor = false;
    s.fixedX = 0;
    s.fixedY = 0;
    s.fixedRelX = 0.5;
    s.fixedRelY = 0.38;
    s.fixedMonitorDevice.clear();
    s.lockWindowBounds = false;
    m_hasCustomBounds = false;
    mgr.updateSettings(s);
    if (isVisible()) {
        if (IsZoomed(m_hwnd)) {
            ShowWindow(m_hwnd, SW_RESTORE);
        }
        updatePlacement();
    }
    notifyWindowStateToWeb();
}

void ClipboardWindow::applyPlacementSettingsNow() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    if (isVisible()) {
        updatePlacement();
    }
    notifyWindowStateToWeb();
}

void ClipboardWindow::updatePlacement() {
    if (!m_hwnd || !IsWindow(m_hwnd)) return;
    const HWND zInsertAfter = (m_pinned || !m_focusActivated.load(std::memory_order_acquire)) ? HWND_TOPMOST : HWND_TOP;
    if (IsZoomed(m_hwnd)) {
        SetWindowPos(m_hwnd, zInsertAfter, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        return;
    }

    const auto cfg = tools3000::clipboard::ClipboardManager::instance().getSettings();
    PlacementInput input;
    input.mode = cfg.windowPositionMode;
    input.widthDip = cfg.windowWidthDip;
    input.heightDip = cfg.windowHeightDip;
    input.hasAnchor = cfg.hasFixedAnchor;
    input.anchorX = cfg.fixedX;
    input.anchorY = cfg.fixedY;
    input.anchorRelX = cfg.fixedRelX;
    input.anchorRelY = cfg.fixedRelY;
    input.anchorMonitorDevice = cfg.fixedMonitorDevice;

    const auto monitors = enumerateClipboardMonitors();
    const HMONITOR activeMon = tools3000::core::dpi::activeMonitor();
    const std::string activeDev = queryMonitorDeviceName(activeMon);
    const ResolvedPlacement target = resolveTargetPlacement(input, monitors, activeDev);

    const int targetW = target.rect.right - target.rect.left;
    const int targetH = target.rect.bottom - target.rect.top;
    const float scale = tools3000::core::dpi::scaleForDpi(target.targetDpi);

    // 两阶段跨 DPI 零漂移落位：第 1 步迁至目标显示器触发 DPI 切换，第 2 步复核精确物理坐标尺寸，
    // 期间抑制 WM_DPICHANGED 默认 suggested 矩形反客为主拉伸窗口。
    struct ProgrammaticPlacementGuard {
        bool& flag;
        explicit ProgrammaticPlacementGuard(bool& f) : flag(f) { flag = true; }
        ~ProgrammaticPlacementGuard() { flag = false; }
    } guard(m_applyingProgrammaticPlacement);

    SetWindowPos(m_hwnd, zInsertAfter, target.rect.left, target.rect.top, targetW, targetH, SWP_NOACTIVATE);
    RECT actual{};
    if (GetWindowRect(m_hwnd, &actual) &&
        (actual.left != target.rect.left || actual.top != target.rect.top ||
         (actual.right - actual.left) != targetW || (actual.bottom - actual.top) != targetH)) {
        SetWindowPos(m_hwnd, zInsertAfter, target.rect.left, target.rect.top, targetW, targetH, SWP_NOACTIVATE);
    }

    const int radius = tools3000::core::dpi::scaleMetric(12, scale);
    tools3000::core::WinUtils::applyUniversalRoundedCorners(m_hwnd, targetW, targetH, radius);
    if (m_controller) {
        RECT clientRc{};
        GetClientRect(m_hwnd, &clientRc);
        m_controller->put_Bounds(clientRc);
        syncWebViewDpi(m_controller.Get(), m_hwnd);
    }
}

bool ClipboardWindow::createWindow(HINSTANCE hInstance) {
    m_suspendController.reset();
    const HMONITOR monitor = tools3000::core::dpi::activeMonitor();
    const RECT work = tools3000::core::dpi::workArea(monitor);
    const unsigned dpi = tools3000::core::dpi::effectiveDpiForMonitor(monitor);
    const float scale = tools3000::core::dpi::scaleForDpi(dpi);

    WNDCLASSEXW wc{};
    wc.cbSize = sizeof(wc);
    wc.style = CS_HREDRAW | CS_VREDRAW | CS_DBLCLKS;
    wc.lpfnWndProc = &ClipboardWindow::windowProc;
    wc.hInstance = hInstance;
    wc.hCursor = LoadCursor(nullptr, IDC_ARROW);
    wc.lpszClassName = kClipboardWindowClass;
    wc.hIcon = static_cast<HICON>(LoadImageW(
        hInstance, MAKEINTRESOURCEW(IDI_APP_ICON), IMAGE_ICON,
        GetSystemMetricsForDpi(SM_CXICON, dpi), GetSystemMetricsForDpi(SM_CYICON, dpi),
        LR_DEFAULTCOLOR | LR_SHARED));
    RegisterClassExW(&wc);

    const int targetW = tools3000::core::dpi::scaleMetric(760, scale);
    const int targetH = tools3000::core::dpi::scaleMetric(560, scale);
    const int x = work.left + (work.right - work.left - targetW) / 2;
    const int y = work.top + static_cast<int>((work.bottom - work.top - targetH) * 0.38);

    // 与 SearchWindow / SettingsWindow 完全对齐的标准无边框应用窗体样式 (WS_OVERLAPPEDWINDOW)：
    // 完整支持多屏/高分屏原生最大化、Aero Snap 分屏与最大化拖动脱离 (Aero Tear-Off)；
    // 在 Win11 上走纯硬件 DWMWCP_ROUND（零 SetWindowRgn 裁剪），在 Win10 上安全降级 RGN，
    // 配合 handleFramelessNonClientMessage + WM_NCCALCSIZE=0 彻底零旧式标题栏闪现。
    const DWORD exStyle = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | (m_pinned ? WS_EX_TOPMOST : 0u);
    m_hwnd = CreateWindowExW(
        exStyle,
        kClipboardWindowClass,
        L"Tools3000 Clipboard",
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
        x, y, targetW, targetH,
        nullptr, nullptr, hInstance, this);

    if (!m_hwnd) {
        LOG_ERROR("ClipboardWindow: CreateWindowExW failed, err={}", GetLastError());
        return false;
    }

    applyThemeChrome();
    // 剪贴板面板采用全不透明微晶主题背景：避免叠合 DWMSBT_TRANSIENTWINDOW 与 DwmExtendFrameIntoClientArea({1,1,1,1})
    // 导致 DirectComposition 重建空窗期产生 0-Alpha 黑屏闪帧。
    SetWindowPos(m_hwnd, nullptr, 0, 0, 0, 0,
                 SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    const int radius = tools3000::core::dpi::scaleMetric(12, scale);
    tools3000::core::WinUtils::applyUniversalRoundedCorners(m_hwnd, targetW, targetH, radius);
    return true;
}

void ClipboardWindow::ensureEnvironmentLostListener() {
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

void ClipboardWindow::unregisterEnvironmentLostListener() {
    if (m_envLostListenerId != 0) {
        WebViewEnvironmentManager::instance().unregisterEnvironmentLostListener(m_envLostListenerId);
        m_envLostListenerId = 0;
    }
}

void ClipboardWindow::resetZombieWebView(
    bool invalidateSharedEnv, bool reinitIfVisible, const char* reason) {
    if (m_resettingWebView) return;
    m_resettingWebView = true;
    struct ResetGuard {
        bool& flag;
        ~ResetGuard() { flag = false; }
    } resetGuard{m_resettingWebView};

    LOG_WARN("ClipboardWindow: resetting dead/zombie WebView2 surface (reason={}, invalidateSharedEnv={}, reinitIfVisible={})",
             reason ? reason : "unknown", invalidateSharedEnv, reinitIfVisible);

    ++m_generation;
    m_webViewReady = false;
    m_webViewInitializing = false;
    m_suspendedOrCold = true;
    m_suspendController.abandon();
    m_suspendController.reset();
    tools3000::core::MessageBridge::instance().unregisterEventPusher("clipboard_window");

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
            0, reason ? reason : "clipboard_zombie_reset");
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
            m_pendingReveal = true;
            const bool cloaked = setWindowCloaked(true, REVEAL_FALLBACK_COLD_MS);
            if (!cloaked) {
                SetTimer(m_hwnd, IDT_REVEAL_FALLBACK, REVEAL_FALLBACK_COLD_MS, nullptr);
            }
            LOG_INFO("ClipboardWindow: auto-rebuilding WebView2 surface after recovery reset (attempt={}/{})",
                     m_autoRebuildCount, MaxAutoRebuildsPerWindow);
            initializeWebView2();
        } else {
            LOG_ERROR("ClipboardWindow: auto-rebuild budget exhausted ({} attempts in {}ms); hiding clipboard surface",
                      m_autoRebuildCount, AutoRebuildWindowMs);
            hide();
        }
    }
}

bool ClipboardWindow::tryResumeWebViewOrRecover(const char* trigger) {
    if (!m_webView) return false;
    const HRESULT hr = m_suspendController.resume(m_webView.Get(), "clipboard");
    if (WebViewEnvironmentManager::isInvalidStateHresult(hr)) {
        resetZombieWebView(true, m_visible.load(std::memory_order_acquire),
                           trigger ? trigger : "clipboard_resume_invalid_state");
        return false;
    }
    return true;
}

void ClipboardWindow::requestSuspendWebViewOrRecover(const char* trigger) {
    if (!m_webView) return;
    const HRESULT hr = m_suspendController.requestSuspend(m_webView.Get(), "clipboard");
    if (WebViewEnvironmentManager::isInvalidStateHresult(hr)) {
        resetZombieWebView(true, false, trigger ? trigger : "clipboard_suspend_invalid_state");
    }
}

void ClipboardWindow::initializeWebView2() {
    ensureEnvironmentLostListener();
    const uint64_t generation = ++m_generation;
    m_webViewInitializing = true;
    m_envLease = WebViewEnvironmentManager::instance().acquireSurfaceLease();
    WebViewEnvironmentManager::instance().acquire(
        [this, generation](HRESULT hr, ICoreWebView2Environment* env) {
            if (generation != m_generation.load() || !m_hwnd || !IsWindow(m_hwnd)) return;
            if (FAILED(hr) || !env) {
                m_webViewInitializing = false;
                m_envLease.reset();
                LOG_ERROR("ClipboardWindow: acquire WebView2 environment failed");
                return;
            }
            m_environment = env;
            const HRESULT controllerReqHr = env->CreateCoreWebView2Controller(
                m_hwnd,
                Callback<ICoreWebView2CreateCoreWebView2ControllerCompletedHandler>(
                    [this, generation](HRESULT readyHr, ICoreWebView2Controller* controller) -> HRESULT {
                        if (generation != m_generation.load() || !m_hwnd || !IsWindow(m_hwnd)) {
                            if (controller) controller->Close();
                            return S_OK;
                        }
                        if (FAILED(readyHr) || !controller) {
                            LOG_ERROR("ClipboardWindow: CreateCoreWebView2Controller failed, hr=0x{:08X}",
                                      static_cast<unsigned>(readyHr));
                            if (WebViewEnvironmentManager::isInvalidStateHresult(readyHr)) {
                                resetZombieWebView(true, m_visible.load(std::memory_order_acquire),
                                                   "clipboard_controller_async_invalid_state");
                            } else {
                                m_webViewInitializing = false;
                                m_envLease.reset();
                            }
                            return readyHr;
                        }

                        m_controller = controller;
                        controller->get_CoreWebView2(&m_webView);
                        // DWMWA_CLOAK 隐身热身态下宿主窗已处于 WS_VISIBLE，立即置 put_IsVisible(TRUE)
                        // 驱动 Chromium GPU 合成与双 rAF 全速完成首帧渲染；非 Cloak 态下沿用 SW_HIDE -> TRUE 切换。
                        const bool visibleNow =
                            m_visible.load(std::memory_order_acquire) &&
                            IsWindowVisible(m_hwnd) &&
                            (!m_pendingReveal || m_cloakedForReveal);
                        m_controller->put_IsVisible(visibleNow ? TRUE : FALSE);

                        RECT bounds{};
                        GetClientRect(m_hwnd, &bounds);
                        m_controller->put_Bounds(bounds);
                        syncWebViewDpi(m_controller.Get(), m_hwnd);
                        syncClipboardBackdropColor(m_controller.Get());

                        ComPtr<ICoreWebView2Settings> settings;
                        m_webView->get_Settings(&settings);
                        if (settings) {
                            settings->put_IsScriptEnabled(TRUE);
                            settings->put_AreDefaultScriptDialogsEnabled(FALSE);
                            settings->put_IsWebMessageEnabled(TRUE);
                            settings->put_IsStatusBarEnabled(FALSE);
                            settings->put_AreDefaultContextMenusEnabled(FALSE);
                            settings->put_AreDevToolsEnabled(FALSE);
                            ComPtr<ICoreWebView2Settings3> s3;
                            if (SUCCEEDED(settings.As(&s3)) && s3) {
                                s3->put_AreBrowserAcceleratorKeysEnabled(FALSE);
                            }
                        }

                        const std::wstring uiFolder =
                            (tools3000::core::WinUtils::getExeDirectory() / L"ui").wstring();
                        const std::wstring blobsFolder =
                            tools3000::clipboard::ClipboardManager::instance().getBlobsDir().wstring();

                        ComPtr<ICoreWebView2_3> webView3;
                        if (SUCCEEDED(m_webView.As(&webView3)) && webView3) {
                            webView3->SetVirtualHostNameToFolderMapping(
                                L"tools3000.local", uiFolder.c_str(),
                                COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_DENY_CORS);
                            if (!blobsFolder.empty()) {
                                webView3->SetVirtualHostNameToFolderMapping(
                                    kClipboardBlobsHost, blobsFolder.c_str(),
                                    COREWEBVIEW2_HOST_RESOURCE_ACCESS_KIND_ALLOW);
                            }
                        }

                        web_security::applyNavigationPolicy(m_webView.Get());
                        KeyboardPipeline::applyWebKeyboardPolicy(m_controller.Get());

                        m_webView->add_ProcessFailed(
                            Callback<ICoreWebView2ProcessFailedEventHandler>(
                                [this, generation](ICoreWebView2*, ICoreWebView2ProcessFailedEventArgs* args) -> HRESULT {
                                    if (generation != m_generation.load()) return S_OK;
                                    COREWEBVIEW2_PROCESS_FAILED_KIND kind = COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED;
                                    if (args) args->get_ProcessFailedKind(&kind);
                                    const auto action = WebViewEnvironmentManager::classifyProcessFailure(kind);
                                    if (action == WebViewProcessFailureAction::IgnoreNonFatal) {
                                        LOG_WARN("ClipboardWindow: non-fatal WebView2 auxiliary process failed, kind={}",
                                                 static_cast<int>(kind));
                                        return S_OK;
                                    }
                                    LOG_ERROR("ClipboardWindow: WebView2 process failed, kind={}, action={}",
                                              static_cast<int>(kind), static_cast<int>(action));
                                    resetZombieWebView(
                                        action == WebViewProcessFailureAction::RebuildEnvironmentAndSurface,
                                        m_visible.load(std::memory_order_acquire),
                                        action == WebViewProcessFailureAction::RebuildEnvironmentAndSurface
                                            ? "clipboard_browser_process_exited"
                                            : "clipboard_render_process_failed");
                                    return S_OK;
                                }).Get(), nullptr);

                        m_webView->add_WebMessageReceived(
                            Callback<ICoreWebView2WebMessageReceivedEventHandler>(
                                [this, generation](ICoreWebView2* sender,
                                                   ICoreWebView2WebMessageReceivedEventArgs* args) -> HRESULT {
                                    if (!web_security::isTrustedMessageSource(args)) return S_OK;
                                    try {
                                        LPWSTR raw = nullptr;
                                        args->TryGetWebMessageAsString(&raw);
                                        if (!raw) return S_OK;
                                        const std::string msg = tools3000::core::WinUtils::wstringToUtf8(raw);
                                        CoTaskMemFree(raw);
                                        if (!web_security::isBridgeMethodAllowed(msg, web_security::Surface::Clipboard)) {
                                            return S_OK;
                                        }
                                        auto parsed = json::parse(msg, nullptr, false);
                                        if (parsed.is_object()) {
                                            const std::string method = parsed.value("method", "");
                                            const auto sendReply = [&](const json& resultObj) {
                                                json reply = {
                                                    {"id", parsed.contains("id") ? parsed["id"] : json(nullptr)},
                                                    {"result", resultObj}
                                                };
                                                const std::wstring wReply = tools3000::core::WinUtils::utf8ToWstring(reply.dump());
                                                sender->PostWebMessageAsString(wReply.c_str());
                                            };
                                            if (method == "clipboard.startNativeDrag") {
                                                const auto params = parsed.value("params", json::object());
                                                const uint64_t itemId = params.is_object()
                                                    ? params.value("id", static_cast<uint64_t>(0))
                                                    : 0;
                                                sendReply({{"success", itemId > 0}});
                                                if (itemId > 0 && generation == m_generation.load() &&
                                                    m_hwnd && IsWindow(m_hwnd) &&
                                                    !m_inNativeDrag.load(std::memory_order_acquire)) {
                                                    tools3000::core::MainThreadDispatcher::instance().postDeferred(
                                                        [this, generation, itemId]() {
                                                            if (generation != m_generation.load() ||
                                                                !m_hwnd || !IsWindow(m_hwnd)) {
                                                                return;
                                                            }
                                                            if (m_inNativeDrag.exchange(true, std::memory_order_acq_rel)) {
                                                                return;
                                                            }
                                                            struct NativeDragGuard {
                                                                ClipboardWindow* owner;
                                                                ~NativeDragGuard() {
                                                                    owner->m_lastNativeDragEndTick = GetTickCount64();
                                                                    owner->m_inNativeDrag.store(false, std::memory_order_release);
                                                                }
                                                            } dragGuard{this};
                                                            const auto outcome = tools3000::clipboard::startNativeDragForItem(itemId, m_hwnd);
                                                            if (outcome.delivered() &&
                                                                generation == m_generation.load() &&
                                                                m_hwnd && IsWindow(m_hwnd)) {
                                                                if (outcome.targetRootHwnd) {
                                                                    const HWND validTarget = resolveValidTargetForegroundHwnd(
                                                                        outcome.targetRootHwnd, m_hwnd);
                                                                    if (validTarget) {
                                                                        m_previousForegroundHwnd = validTarget;
                                                                    }
                                                                }
                                                                const bool keepOpenAfterDrag =
                                                                    tools3000::clipboard::ClipboardManager::instance().getSettings().keepOpenAfterDrag;
                                                                if (m_pinned || keepOpenAfterDrag) {
                                                                    m_dragSessionHold = true;
                                                                    if (!m_pinned) {
                                                                        // 拖放成功后保持剪贴板面板无激活浮于目标窗之上，
                                                                        // 杜绝 Chrome 地址栏延迟异步抢焦点导致面板消失或被压底。
                                                                        SetWindowPos(
                                                                            m_hwnd,
                                                                            HWND_TOPMOST,
                                                                            0, 0, 0, 0,
                                                                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                                                                    }
                                                                } else {
                                                                    hide();
                                                                }
                                                            }
                                                        });
                                                }
                                                return S_OK;
                                            }
                                            if (method == "clipboard.startDrag") {
                                                const auto cfg = tools3000::clipboard::ClipboardManager::instance().getSettings();
                                                if (cfg.windowPositionMode == "fixed" && cfg.lockWindowBounds) {
                                                    sendReply({{"success", false}, {"locked", true}});
                                                    return S_OK;
                                                }
                                                if (generation == m_generation.load() && m_hwnd && IsWindow(m_hwnd)) {
                                                    ReleaseCapture();
                                                    // 异步投递 SC_MOVE (0xF012)：避免在 WebMessage 回调中阻塞重入，并原生支持最大化 Aero Tear-Off 脱离还原
                                                    PostMessageW(m_hwnd, WM_SYSCOMMAND, 0xF012, 0);
                                                }
                                                sendReply({{"success", true}});
                                                return S_OK;
                                            }
                                            if (method == "clipboard.startResize") {
                                                const auto cfg = tools3000::clipboard::ClipboardManager::instance().getSettings();
                                                if (cfg.windowPositionMode == "fixed" && cfg.lockWindowBounds) {
                                                    sendReply({{"success", false}, {"locked", true}});
                                                    return S_OK;
                                                }
                                                if (generation == m_generation.load() && m_hwnd && IsWindow(m_hwnd) && !IsZoomed(m_hwnd)) {
                                                    const auto params = parsed.value("params", json::object());
                                                    const std::string edge = params.value("edge", "");
                                                    WPARAM scSizeParam = 0;
                                                    if (edge == "w" || edge == "left") scSizeParam = 0xF001;
                                                    else if (edge == "e" || edge == "right") scSizeParam = 0xF002;
                                                    else if (edge == "n" || edge == "top") scSizeParam = 0xF003;
                                                    else if (edge == "nw" || edge == "top_left") scSizeParam = 0xF004;
                                                    else if (edge == "ne" || edge == "top_right") scSizeParam = 0xF005;
                                                    else if (edge == "s" || edge == "bottom") scSizeParam = 0xF006;
                                                    else if (edge == "sw" || edge == "bottom_left") scSizeParam = 0xF007;
                                                    else if (edge == "se" || edge == "bottom_right") scSizeParam = 0xF008;
                                                    if (scSizeParam != 0) {
                                                        SetForegroundWindow(m_hwnd);
                                                        ReleaseCapture();
                                                        POINT pt{};
                                                        LPARAM lp = 0;
                                                        if (GetCursorPos(&pt)) {
                                                            lp = MAKELPARAM(pt.x, pt.y);
                                                        }
                                                        PostMessageW(m_hwnd, WM_SYSCOMMAND, scSizeParam, lp);
                                                    }
                                                }
                                                sendReply({{"success", true}});
                                                return S_OK;
                                            }
                                            if (method == "clipboard.setWindowPinned") {
                                                if (generation == m_generation.load()) {
                                                    const auto params = parsed.value("params", json::object());
                                                    const bool nextPin = params.contains("pinned") && params["pinned"].is_boolean()
                                                        ? params["pinned"].get<bool>()
                                                        : !m_pinned;
                                                    setPinned(nextPin);
                                                }
                                                sendReply({{"success", true}, {"pinned", m_pinned}, {"maximized", m_maximized}});
                                                return S_OK;
                                            }
                                            if (method == "clipboard.toggleMaximize") {
                                                const bool targetMax = (m_hwnd && IsWindow(m_hwnd)) ? !IsZoomed(m_hwnd) : !m_maximized;
                                                sendReply({{"success", true}, {"pinned", m_pinned}, {"maximized", targetMax}});
                                                if (generation == m_generation.load()) {
                                                    tools3000::core::MainThreadDispatcher::instance().post([this, generation]() {
                                                        if (generation == m_generation.load()) {
                                                            toggleMaximize();
                                                        }
                                                    });
                                                }
                                                return S_OK;
                                            }
                                            if (method == "clipboard.toggleFixedPlacement") {
                                                bool ok = false;
                                                if (generation == m_generation.load()) {
                                                    ok = toggleFixedPlacement();
                                                }
                                                const auto cfgNow = tools3000::clipboard::ClipboardManager::instance().getSettings();
                                                sendReply({
                                                    {"success", ok},
                                                    {"pinned", m_pinned},
                                                    {"maximized", m_maximized},
                                                    {"positionMode", cfgNow.windowPositionMode},
                                                    {"fixedLocked", cfgNow.windowPositionMode == "fixed"},
                                                    {"lockBounds", cfgNow.windowPositionMode == "fixed" && cfgNow.lockWindowBounds}
                                                });
                                                return S_OK;
                                            }
                                            if (method == "clipboard.getWindowState") {
                                                const auto cfgNow = tools3000::clipboard::ClipboardManager::instance().getSettings();
                                                sendReply({
                                                    {"success", true},
                                                    {"pinned", m_pinned},
                                                    {"maximized", m_maximized},
                                                    {"positionMode", cfgNow.windowPositionMode},
                                                    {"fixedLocked", cfgNow.windowPositionMode == "fixed"},
                                                    {"lockBounds", cfgNow.windowPositionMode == "fixed" && cfgNow.lockWindowBounds}
                                                });
                                                return S_OK;
                                            }
                                            if (method == "clipboard.requestFocus") {
                                                if (generation == m_generation.load()) {
                                                    tools3000::core::MainThreadDispatcher::instance().post([this, generation]() {
                                                        if (generation == m_generation.load()) {
                                                            requestInteractiveFocus();
                                                        }
                                                    });
                                                }
                                                sendReply({{"success", true}});
                                                return S_OK;
                                            }
                                            if (method == "clipboard.frameReady") {
                                                if (generation == m_generation.load() &&
                                                    m_visible.load(std::memory_order_acquire) &&
                                                    (m_pendingReveal || m_cloakedForReveal)) {
                                                    completePendingReveal(false);
                                                }
                                                sendReply({{"success", true}});
                                                return S_OK;
                                            }
                                        }
                                        const std::string resp = tools3000::core::MessageBridge::instance().handleMessage(msg);
                                        const std::wstring wResp = tools3000::core::WinUtils::utf8ToWstring(resp);
                                        sender->PostWebMessageAsString(wResp.c_str());
                                    } catch (const std::exception& e) {
                                        LOG_WARN("ClipboardWindow: WebMessage error: {}", e.what());
                                    } catch (...) {
                                    }
                                    return S_OK;
                                }).Get(),
                            nullptr);

                        m_webView->add_NavigationCompleted(
                            Callback<ICoreWebView2NavigationCompletedEventHandler>(
                                [this, generation](ICoreWebView2*, ICoreWebView2NavigationCompletedEventArgs* args) -> HRESULT {
                                    if (generation != m_generation.load()) return S_OK;
                                    m_webViewInitializing = false;
                                    BOOL ok = FALSE;
                                    if (args) args->get_IsSuccess(&ok);
                                    if (ok) {
                                        m_webViewReady = true;
                                        m_autoRebuildCount = 0;
                                        m_autoRebuildWindowStartTick = 0;
                                        LOG_INFO("ClipboardWindow: WebView2 navigation succeeded (visible={}, pendingReveal={}, cloaked={})",
                                                 m_visible.load(std::memory_order_acquire), m_pendingReveal, m_cloakedForReveal);
                                        if (m_visible.load(std::memory_order_acquire)) {
                                            if (m_pendingReveal && m_cloakedForReveal && m_hwnd && IsWindow(m_hwnd)) {
                                                // 原生 DWMWA_CLOAK 隐身护航：绝不在 HTML 刚载完时抢跑亮空窗，
                                                // 确保 controller 可见以驱动 React 首屏并发加载与双 rAF，待 clipboard.frameReady 原子揭幕！
                                                if (m_controller) {
                                                    RECT rc{};
                                                    GetClientRect(m_hwnd, &rc);
                                                    m_controller->put_Bounds(rc);
                                                    m_controller->put_IsVisible(TRUE);
                                                    syncWebViewDpi(m_controller.Get(), m_hwnd);
                                                }
                                                notifyWindowStateToWeb();
                                            } else if (m_pendingReveal && m_hwnd && IsWindow(m_hwnd)) {
                                                // 非 DWM 降级环境兜底：沿用导航完成显窗逻辑
                                                completePendingReveal(true);
                                                notifyShownToWeb();
                                            } else {
                                                if (m_controller && m_focusActivated.load(std::memory_order_acquire)) {
                                                    m_controller->MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
                                                }
                                                notifyShownToWeb();
                                            }
                                        }
                                    } else {
                                        COREWEBVIEW2_WEB_ERROR_STATUS status{};
                                        if (args) args->get_WebErrorStatus(&status);
                                        LOG_ERROR("ClipboardWindow: WebView2 navigation failed, status={}", static_cast<int>(status));
                                        m_webViewReady = true;
                                        if (m_visible.load(std::memory_order_acquire) && m_pendingReveal) {
                                            completePendingReveal(true);
                                        }
                                    }
                                    return S_OK;
                                }).Get(),
                            nullptr);

                        LOG_INFO("ClipboardWindow: WebView2 controller ready, navigating to clipboard UI");
                        WebViewEnvironmentManager::applyReducedGpuFlagIfNeeded(m_webView.Get());
                        m_webView->Navigate(L"https://tools3000.local/index.html?clipboard=1");
                        tools3000::core::MessageBridge::instance().registerEventPusher(
                            "clipboard_window",
                            [this, generation](const std::string& eventName, const json& data) {
                                if (eventName != "appearance:changed" &&
                                    eventName != "clipboard:stateChanged" &&
                                    eventName != "clipboard:settingsChanged" &&
                                    eventName != "clipboard:updated") {
                                    return;
                                }
                                const bool isAppearance = (eventName == "appearance:changed");
                                // 隐藏/挂起期间绝不向剪贴板 WebView 推送数据更新，避免每次 Ctrl+C 唤醒已冻结的 Chromium 渲染进程
                                if (!isAppearance && !m_visible.load(std::memory_order_acquire)) {
                                    return;
                                }
                                json envelope = {
                                    {"type", "event"},
                                    {"event", eventName},
                                    {"data", data}
                                };
                                const std::string payload = envelope.dump(-1, ' ', false, nlohmann::json::error_handler_t::replace);
                                tools3000::core::MainThreadDispatcher::instance().post(
                                    [this, generation, payload, isAppearance]() {
                                        if (generation != m_generation.load()) return;
                                        if (isAppearance) {
                                            applyThemeChrome();
                                        }
                                        if (!m_visible.load(std::memory_order_acquire)) {
                                            return;
                                        }
                                        if (m_webView && m_webViewReady) {
                                            const std::wstring wMsg =
                                                tools3000::core::WinUtils::utf8ToWstring(payload);
                                            m_webView->PostWebMessageAsString(wMsg.c_str());
                                        }
                                    });
                            });
                        return S_OK;
                    }).Get());
            if (FAILED(controllerReqHr) && generation == m_generation.load()) {
                LOG_ERROR("ClipboardWindow: CreateCoreWebView2Controller request failed, hr=0x{:08X}",
                          static_cast<unsigned>(controllerReqHr));
                if (WebViewEnvironmentManager::isInvalidStateHresult(controllerReqHr)) {
                    resetZombieWebView(true, m_visible.load(std::memory_order_acquire),
                                       "clipboard_controller_sync_invalid_state");
                } else {
                    m_webViewInitializing = false;
                    m_envLease.reset();
                }
            }
        });
}

LRESULT CALLBACK ClipboardWindow::windowProc(HWND hwnd, UINT uMsg, WPARAM wParam, LPARAM lParam) {
    ClipboardWindow* self = nullptr;
    if (uMsg == WM_NCCREATE) {
        const auto* cs = reinterpret_cast<const CREATESTRUCTW*>(lParam);
        self = static_cast<ClipboardWindow*>(cs->lpCreateParams);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(self));
    } else {
        self = reinterpret_cast<ClipboardWindow*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    }

    if (KeyboardPipeline::filterWindowMessage(hwnd, uMsg, wParam, lParam)) {
        return 0;
    }

    LRESULT ncRes = 0;
    if (tools3000::core::WinUtils::handleFramelessNonClientMessage(hwnd, uMsg, wParam, lParam, ncRes)) {
        return ncRes;
    }

    if (self) {
        switch (uMsg) {
            case WM_MOUSEACTIVATE: {
                if (!self->m_focusActivated.load(std::memory_order_acquire)) {
                    return MA_NOACTIVATE;
                }
                break;
            }
            case WM_ERASEBKGND:
                return 1;
            case WM_NCCALCSIZE: {
                if (wParam == TRUE && IsZoomed(hwnd)) {
                    auto* params = reinterpret_cast<NCCALCSIZE_PARAMS*>(lParam);
                    if (params) {
                        HMONITOR mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        MONITORINFO mi{sizeof(mi)};
                        if (mon && GetMonitorInfoW(mon, &mi)) {
                            params->rgrc[0] = mi.rcWork;
                        }
                    }
                }
                return 0;
            }
            case WM_GETMINMAXINFO: {
                // 仅限定最小追踪尺寸，绝不手写 ptMaxPosition/ptMaxSize，避免多显示器与混合 DPI 坐标偏移；
                // 最大化精准贴合当前显示器 rcWork 由 Windows 原生与 WM_NCCALCSIZE 协同接管。
                auto* mmi = reinterpret_cast<MINMAXINFO*>(lParam);
                if (mmi) {
                    const float scale = tools3000::core::dpi::scaleForWindow(hwnd);
                    mmi->ptMinTrackSize.x = tools3000::core::dpi::scaleMetric(560, scale);
                    mmi->ptMinTrackSize.y = tools3000::core::dpi::scaleMetric(420, scale);
                }
                return 0;
            }
            case WM_MOVE: {
                if (self->m_controller) {
                    self->m_controller->NotifyParentWindowPositionChanged();
                }
                return 0;
            }
            case WM_ENTERSIZEMOVE:
                self->m_inSizeMove = true;
                if (self->m_draggingWindowMove) {
                    SetCursor(tools3000::core::DragCursorUtils::getGrabCursorForWindow(hwnd, true));
                }
                return 0;
            case WM_MOVING:
                if (self->m_draggingWindowMove) {
                    SetCursor(tools3000::core::DragCursorUtils::getGrabCursorForWindow(hwnd, true));
                }
                return TRUE;
            case WM_SETCURSOR:
                if (self->m_draggingWindowMove) {
                    SetCursor(tools3000::core::DragCursorUtils::getGrabCursorForWindow(hwnd, true));
                    return TRUE;
                }
                break;
            case WM_SYSCOMMAND:
                if ((wParam & 0xFFF0) == SC_MOVE) {
                    self->m_draggingWindowMove = true;
                    SetCursor(tools3000::core::DragCursorUtils::getGrabCursorForWindow(hwnd, true));
                    const LRESULT res = DefWindowProcW(hwnd, uMsg, wParam, lParam);
                    self->m_draggingWindowMove = false;
                    return res;
                }
                break;
            case WM_EXITSIZEMOVE: {
                self->m_inSizeMove = false;
                self->m_draggingWindowMove = false;
                if (!IsZoomed(hwnd)) {
                    RECT rc{};
                    if (GetWindowRect(hwnd, &rc) && (rc.right - rc.left) > 200 && (rc.bottom - rc.top) > 200) {
                        self->m_customBounds = rc;
                        self->m_hasCustomBounds = true;

                        auto& mgr = tools3000::clipboard::ClipboardManager::instance();
                        auto s = mgr.getSettings();
                        HMONITOR mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                        if (!mon) mon = tools3000::core::dpi::activeMonitor();
                        const RECT work = tools3000::core::dpi::workArea(mon);
                        const unsigned dpi = tools3000::core::dpi::effectiveDpiForMonitor(mon);
                        const float scale = tools3000::core::dpi::scaleForDpi(dpi);
                        const int physW = rc.right - rc.left;
                        const int physH = rc.bottom - rc.top;
                        const int dipW = std::clamp(static_cast<int>(std::lround(physW / scale)), 560, 2400);
                        const int dipH = std::clamp(static_cast<int>(std::lround(physH / scale)), 420, 1600);

                        if (s.windowPositionMode == "remember_last") {
                            // 记住上次模式：完整持久化逻辑 DIP 尺寸 + 锚定显示器 + 坐标 + 归一化相对锚点
                            const int availW = (std::max)(1, static_cast<int>(work.right - work.left) - physW);
                            const int availH = (std::max)(1, static_cast<int>(work.bottom - work.top) - physH);
                            s.windowWidthDip = dipW;
                            s.windowHeightDip = dipH;
                            s.hasFixedAnchor = true;
                            s.fixedX = rc.left;
                            s.fixedY = rc.top;
                            s.fixedRelX = std::clamp(static_cast<double>(rc.left - work.left) / static_cast<double>(availW), 0.0, 1.0);
                            s.fixedRelY = std::clamp(static_cast<double>(rc.top - work.top) / static_cast<double>(availH), 0.0, 1.0);
                            s.fixedMonitorDevice = queryMonitorDeviceName(mon);
                            mgr.updateSettings(s);
                        } else if (s.windowPositionMode == "follow_mouse") {
                            // 跟随当前显示器模式：仅记住用户调好的逻辑 DIP 宽高，绝不粘死旧屏幕坐标
                            if (s.windowWidthDip != dipW || s.windowHeightDip != dipH) {
                                s.windowWidthDip = dipW;
                                s.windowHeightDip = dipH;
                                mgr.updateSettings(s);
                            }
                        }
                        // fixed 模式下保留既有固定坐标不被临时拖离覆盖（需显式点固定按钮或设置页更新）
                    }
                }
                return 0;
            }
            case WM_SIZE: {
                const int w = LOWORD(lParam);
                const int h = HIWORD(lParam);
                const bool nowMaximized = (wParam == SIZE_MAXIMIZED || IsZoomed(hwnd));
                const bool maxChanged = (nowMaximized != self->m_maximized);
                self->m_maximized = nowMaximized;
                if (w > 0 && h > 0) {
                    if (nowMaximized) {
                        tools3000::core::WinUtils::applyUniversalRoundedCorners(hwnd, w, h, 0);
                    } else {
                        const float scale = tools3000::core::dpi::scaleForWindow(hwnd);
                        tools3000::core::WinUtils::applyUniversalRoundedCorners(
                            hwnd, w, h, tools3000::core::dpi::scaleMetric(12, scale));
                    }
                    if (self->m_controller) {
                        RECT rc{0, 0, w, h};
                        self->m_controller->put_Bounds(rc);
                        syncWebViewDpi(self->m_controller.Get(), hwnd);
                    }
                }
                if (maxChanged) {
                    self->notifyWindowStateToWeb();
                }
                return 0;
            }
            case WM_DPICHANGED: {
                if (!self->m_applyingProgrammaticPlacement) {
                    const auto* suggested = reinterpret_cast<const RECT*>(lParam);
                    if (suggested) {
                        SetWindowPos(hwnd, nullptr, suggested->left, suggested->top,
                                     suggested->right - suggested->left, suggested->bottom - suggested->top,
                                     SWP_NOZORDER | SWP_NOACTIVATE);
                    }
                }
                if (self->m_controller) {
                    syncWebViewDpi(self->m_controller.Get(), hwnd);
                }
                return 0;
            }
            case WM_PAINT: {
                PAINTSTRUCT ps{};
                HDC hdc = BeginPaint(hwnd, &ps);
                const COLORREF bg = tools3000::core::NativeThemePalette::isEffectiveDarkMode()
                    ? RGB(22, 24, 30) : RGB(248, 250, 252);
                HBRUSH brush = CreateSolidBrush(bg);
                FillRect(hdc, &ps.rcPaint, brush);
                DeleteObject(brush);
                EndPaint(hwnd, &ps);
                return 0;
            }
            case WM_ACTIVATE: {
                const WORD activeState = LOWORD(wParam);
                if (activeState != WA_INACTIVE) {
                    if (lParam != 0) {
                        const HWND lostRoot = resolveValidTargetForegroundHwnd(
                            reinterpret_cast<HWND>(lParam), hwnd);
                        if (lostRoot) {
                            self->m_previousForegroundHwnd = lostRoot;
                        }
                    }
                    return 0;
                }

                const bool hideOnBlurEnabled =
                    tools3000::clipboard::ClipboardManager::instance().getSettings().hideOnBlur;

                // 窗口失焦时同步追踪新激活窗口（含置顶常驻、拖拽驻留与关闭失焦自动隐藏的场景）
                if (!self->m_inSizeMove && !self->m_inNativeDrag.load(std::memory_order_acquire)) {
                    if (lParam != 0) {
                        const HWND gainedRoot = resolveValidTargetForegroundHwnd(
                            reinterpret_cast<HWND>(lParam), hwnd);
                        if (gainedRoot) {
                            self->m_previousForegroundHwnd = gainedRoot;
                        }
                    } else if (self->m_pinned || self->m_dragSessionHold || !hideOnBlurEnabled) {
                        PostMessageW(hwnd, WM_CLIPBOARD_CAPTURE_FOREGROUND, 0, 0);
                    }
                }

                const uint64_t nowTick = GetTickCount64();
                const uint64_t lastPasteKeepOpenTick =
                    self->m_lastPasteKeepOpenTick.load(std::memory_order_acquire);
                if (self->m_pasteTopmostHold && !self->m_pinned && !self->m_dragSessionHold &&
                    (lastPasteKeepOpenTick == 0 ||
                     nowTick < lastPasteKeepOpenTick ||
                     (nowTick - lastPasteKeepOpenTick) >= PASTE_KEEP_OPEN_GRACE_MS)) {
                    self->m_pasteTopmostHold = false;
                    KillTimer(hwnd, IDT_PASTE_TOPMOST_RELEASE);
                    SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }

                if (shouldAutoHideOnDeactivate(
                        self->m_visible.load(std::memory_order_acquire),
                        self->m_pendingReveal,
                        self->m_pinned,
                        self->m_inSizeMove,
                        self->m_inNativeDrag.load(std::memory_order_acquire),
                        nowTick,
                        self->m_showTimeTick,
                        self->m_lastNativeDragEndTick,
                        self->m_dragSessionHold,
                        hideOnBlurEnabled,
                        lastPasteKeepOpenTick)) {
                    PostMessageW(hwnd, WM_CLIPBOARD_VERIFY_DEACTIVATED, 0, 0);
                }
                return 0;
            }
            case WM_CLIPBOARD_VERIFY_DEACTIVATED: {
                const bool hideOnBlurEnabled =
                    tools3000::clipboard::ClipboardManager::instance().getSettings().hideOnBlur;
                const uint64_t lastPasteKeepOpenTick =
                    self->m_lastPasteKeepOpenTick.load(std::memory_order_acquire);
                if (shouldAutoHideOnDeactivate(
                        self->m_visible.load(std::memory_order_acquire),
                        self->m_pendingReveal,
                        self->m_pinned,
                        self->m_inSizeMove,
                        self->m_inNativeDrag.load(std::memory_order_acquire),
                        GetTickCount64(),
                        self->m_showTimeTick,
                        self->m_lastNativeDragEndTick,
                        self->m_dragSessionHold,
                        hideOnBlurEnabled,
                        lastPasteKeepOpenTick)) {
                    const HWND fg = GetForegroundWindow();
                    if (fg != hwnd && (!fg || !IsChild(hwnd, fg))) {
                        self->hide();
                    }
                }
                return 0;
            }
            case WM_CLIPBOARD_CAPTURE_FOREGROUND: {
                if (!self->m_inSizeMove && !self->m_inNativeDrag.load(std::memory_order_acquire)) {
                    const HWND fg = resolveValidTargetForegroundHwnd(GetForegroundWindow(), hwnd);
                    if (fg) {
                        self->m_previousForegroundHwnd = fg;
                    }
                }
                return 0;
            }
            case WM_TIMER: {
                if (wParam == IDT_PASTE_TOPMOST_RELEASE) {
                    KillTimer(hwnd, IDT_PASTE_TOPMOST_RELEASE);
                    if (self->m_pasteTopmostHold && !self->m_pinned && !self->m_dragSessionHold) {
                        self->m_pasteTopmostHold = false;
                        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    }
                    return 0;
                }
                if (wParam == IDT_REVEAL_FALLBACK) {
                    KillTimer(hwnd, IDT_REVEAL_FALLBACK);
                    if (self->m_visible.load(std::memory_order_acquire) &&
                        (self->m_pendingReveal || self->m_cloakedForReveal)) {
                        self->completePendingReveal(true);
                    }
                    return 0;
                }
                if (wParam == IDT_DEFERRED_SUSPEND && !self->m_visible.load(std::memory_order_acquire)) {
                    self->enterDeferredSuspend();
                    return 0;
                }
                if (wParam == IDT_IDLE_DESTROY && !self->m_visible.load(std::memory_order_acquire)) {
                    KillTimer(hwnd, IDT_IDLE_DESTROY);
                    self->destroy();
                    return 0;
                }
                break;
            }
            case WM_CLOSE:
                self->hide();
                return 0;
            default:
                break;
        }
    }

    return DefWindowProcW(hwnd, uMsg, wParam, lParam);
}

}  // namespace tools3000::ui
