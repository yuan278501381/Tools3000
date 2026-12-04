#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// TrayWindow.h — WebView2 托盘无边框悬浮菜单
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_UI_TRAYWINDOW_H
#define TOOLS3000_UI_TRAYWINDOW_H

#include <windows.h>
#include <atomic>
#include <cstdint>
#include <wrl/client.h>
#include <WebView2.h>
#include "ui/WebViewEnvironmentManager.h"
#include "ui/WebViewSuspend.h"

namespace tools3000::ui {

class TrayWindow {
public:
    static constexpr UINT_PTR IDT_IDLE_DESTROY = 9002;
    static constexpr UINT_PTR IDT_DEFERRED_SUSPEND = 9003;
    static constexpr UINT_PTR IDT_REVEAL_FALLBACK = 9004;
    static constexpr UINT DEFERRED_SUSPEND_DELAY_MS = 30000;   // 隐藏后 30 秒热保活，连续右键 0ms 瞬开零空白
    static constexpr UINT IDLE_DESTROY_TIMEOUT_MS = 600000;    // 隐藏闲置 10 分钟后再销毁 WebView 释放常驻 Renderer
    static constexpr UINT REVEAL_FALLBACK_WARM_MS = 320;       // TrySuspend 唤醒 Cloak 原子揭幕兜底超时
    static constexpr UINT REVEAL_FALLBACK_COLD_MS = 1400;      // 冷启动/重建 Cloak 原子揭幕兜底超时

    static TrayWindow& instance();

    /// 判定托盘弹出前是否需要开启原生 DWMWA_CLOAK 隐身等首帧/唤醒帧，彻底消灭空白闪烁
    static constexpr bool shouldCloakOnShow(bool webReady, bool suspendedOrCold) noexcept {
        return !webReady || suspendedOrCold;
    }

    /// 预热托盘菜单 WebView2 渲染环境（后台静默就绪，使用户右键时 0 毫秒瞬间呼出）
    void preload(HINSTANCE hInstance);

    /// 显示托盘菜单，并将其定位到指定的坐标附近 (通常是鼠标点击系统托盘的位置)
    void show(HINSTANCE hInstance, int x, int y);

    /// 动态设置托盘菜单内容实际尺寸
    void setContentSize(int width, int height);

    /// 前端双 rAF 首帧/唤醒帧提交完成回调：执行原子揭幕 (DWMWA_CLOAK = FALSE)
    void markFrameReady(bool viaFallback = false);

    /// 隐藏
    void hide();

    /// 是否可见
    bool isVisible() const;

    /// 销毁
    void destroy();

    /// 查询 WebView2 渲染环境是否已就绪（或已完成首次就绪并于闲置期释放，支持下次打开按需无缝重建）
    bool isWebViewReady() const {
        return m_webViewReady.load(std::memory_order_acquire) ||
               m_idleReleased.load(std::memory_order_acquire);
    }

    /// 判定托盘右键/左键是否可使用现代 WebView2 托盘卡片（支持冷启动按需懒加载 + DWMWA_CLOAK 无闪揭幕；
    /// 仅当本机缺失 WebView2 运行时或历史初始化失败时自动回退原生 Win32 菜单）
    bool canUseWebViewMenu() const noexcept;

    /// 设置 WebView2 就绪状态（供生命周期及测试桩注入使用）
    void setWebViewReady(bool ready) {
        m_webViewReady.store(ready, std::memory_order_release);
        if (!ready) {
            m_idleReleased.store(false, std::memory_order_release);
        }
    }

    /// 查询当前是否处于 3 分钟闲置销毁 WebView 后的轻量休眠态
    bool isIdleReleased() const noexcept {
        return m_idleReleased.load(std::memory_order_acquire);
    }

    /// 获取最后一次显示的时间戳 (GetTickCount64)
    uint64_t getShowTimeTick() const { return m_showTimeTick; }

    /// 获取最后一次隐藏的时间戳 (GetTickCount64)，用于防抖防闪烁时序计算
    uint64_t lastHideTimeTick() const { return m_lastHideTimeTick.load(); }

    /// 获取唤起锚点物理坐标
    POINT anchor() const { return m_anchor; }

    /// 判断指定窗口是否属于任务栏或托盘溢出窗口白名单 (Shell_TrayWnd, Shell_SecondaryTrayWnd, NotifyIconOverflowWindow, TopLevelWindowForOverflowXamlIsland, XamlExplorerHostIslandWindow, TrayNotifyWnd, SysPager, ToolbarWindow32)
    static inline bool isTaskbarOrOverflowWindow(HWND hwnd) {
        if (!hwnd || !IsWindow(hwnd)) return false;
        auto matchClass = [](HWND h) {
            wchar_t cls[128] = {};
            if (GetClassNameW(h, cls, static_cast<int>(sizeof(cls) / sizeof(cls[0]))) == 0) return false;
            if (_wcsicmp(cls, L"Shell_TrayWnd") == 0 ||
                _wcsicmp(cls, L"Shell_SecondaryTrayWnd") == 0 ||
                _wcsicmp(cls, L"NotifyIconOverflowWindow") == 0 ||
                _wcsicmp(cls, L"TopLevelWindowForOverflowXamlIsland") == 0 ||
                _wcsicmp(cls, L"XamlExplorerHostIslandWindow") == 0 ||
                _wcsicmp(cls, L"TrayNotifyWnd") == 0 ||
                _wcsicmp(cls, L"SysPager") == 0 ||
                _wcsicmp(cls, L"ToolbarWindow32") == 0) {
                return true;
            }
            // 对 Windows 11 WinUI/XAML 岛屿窗口增强检测 (DesktopWindowContentBridge 归属于 Shell 进程时属于任务栏/托盘)
            if (_wcsicmp(cls, L"Windows.UI.Composition.DesktopWindowContentBridge") == 0) {
                HWND shell = GetShellWindow();
                if (shell) {
                    DWORD shellPid = 0, targetPid = 0;
                    GetWindowThreadProcessId(shell, &shellPid);
                    GetWindowThreadProcessId(h, &targetPid);
                    if (shellPid != 0 && targetPid == shellPid) return true;
                }
            }
            return false;
        };
        if (matchClass(hwnd)) return true;
        HWND root = GetAncestor(hwnd, GA_ROOT);
        if (root && root != hwnd && matchClass(root)) return true;
        return false;
    }

private:
    TrayWindow() = default;
    ~TrayWindow() { destroy(); }
    TrayWindow(const TrayWindow&) = delete;
    TrayWindow& operator=(const TrayWindow&) = delete;

    bool createWindow(HINSTANCE hInstance, int x, int y);
    void initializeWebView2();
    bool setWindowCloaked(bool cloaked, UINT fallbackTimeoutMs = 0);
    void enterDeferredSuspend();
    void releaseWebViewOnIdle();
    void updatePlacement();
    void ensureEnvironmentLostListener();
    void unregisterEnvironmentLostListener();
    void resetZombieWebView(bool invalidateSharedEnv, bool reinitIfVisible, const char* reason);
    bool tryResumeWebViewOrRecover(const char* trigger);
    void requestSuspendWebViewOrRecover(const char* trigger);
    bool isInvokerDockWindow(HWND candidate) const noexcept;
    static LRESULT CALLBACK windowProc(HWND hwnd, UINT uMsg, WPARAM wParam, LPARAM lParam);

private:
    static constexpr uint64_t AutoRebuildWindowMs = 30000;
    static constexpr uint32_t MaxAutoRebuildsPerWindow = 2;

    HWND m_hwnd = nullptr;
    std::atomic<bool> m_visible{false};
    std::atomic<bool> m_webViewReady{false};
    std::atomic<bool> m_idleReleased{false};
    std::atomic<bool> m_initFailed{false};
    bool m_webViewInitializing = false;
    bool m_suspendedOrCold = true;
    bool m_pendingReveal = false;
    bool m_cloakedForReveal = false;
    bool m_resettingWebView = false;
    uint64_t m_envLostListenerId = 0;
    uint64_t m_autoRebuildWindowStartTick = 0;
    uint32_t m_autoRebuildCount = 0;
    std::atomic<uint64_t> m_generation{0};
    uint64_t m_showTimeTick{0};
    std::atomic<uint64_t> m_lastHideTimeTick{0};
    POINT m_anchor{};
    HWND m_invokerDockHwnd = nullptr;
    bool m_updatingPlacement = false;
    int m_contentWidth = 0;
    int m_contentHeight = 0;

    Microsoft::WRL::ComPtr<ICoreWebView2Environment> m_environment;
    Microsoft::WRL::ComPtr<ICoreWebView2Controller> m_controller;
    Microsoft::WRL::ComPtr<ICoreWebView2> m_webView;
    WebViewEnvironmentManager::SurfaceLease m_envLease;
    WebViewSuspendController m_suspendController;
};

} // namespace tools3000::ui

#endif // TOOLS3000_UI_TRAYWINDOW_H
