#pragma once
#include "ui/WebViewEnvironmentManager.h"
#include "ui/WebViewSuspend.h"
#include "core/utils/DpiUtils.h"
#include <windows.h>
#include <wrl/client.h>
#include <string>
#include <atomic>
#include <cstdint>

struct ICoreWebView2;
struct ICoreWebView2Controller;
struct ICoreWebView2Environment;

namespace tools3000::ui {

class SearchWindow {
public:
    static SearchWindow& instance();

    /// 预热搜索窗口 WebView2 渲染环境（后台静默就绪，使用户按下快捷键时 0 毫秒瞬间呼出）
    void preload(HINSTANCE hInstance);

    void show(HINSTANCE hInstance);
    void hide();
    void minimize();
    bool isVisible() const;
    bool isMinimized() const;
    bool isForegroundActive() const;
    void destroy();
    void setWindowSize(int baseWidth, int baseHeight, bool forceCenter = false);
    std::pair<int, int> getWindowSize() const;
    void setMaximized(bool maximized);
    void toggleMaximized();
    bool isMaximized() const { return m_isMaximized.load(); }
    void setPinned(bool pinned);
    bool isPinned() const { return m_isPinned.load(); }
    void dragMove();
    void showSystemMenu(int screenX = -1, int screenY = -1);
    HWND getHwnd() const { return m_hwnd; }
    void focusSearchIfVisible();
    void applyFolderScope(const std::string& folderPath);
    void markFirstPaintReady(bool viaFallback = false);
    /// 运行期配置变更后即时同步搜索窗口闲置销毁定时器（常驻秒开 <-> 自动闲置回收）
    void syncIdleDestroyTimerFromConfig();
    /// 读取 /search/keepWindowResident 配置（默认 false = 自动闲置回收）
    static bool isKeepWindowResidentEnabled();
    /// 纯判定 SSOT：决定隐藏态是否应挂接 IDT_IDLE_DESTROY 定时器（100% 离线可单测）
    static bool shouldScheduleIdleDestroy(bool keepWindowResident, uint32_t idleDestroyMs) noexcept {
        return !keepWindowResident && idleDestroyMs > 0u;
    }
    /// 按常驻配置 + 内存档位 + 介质计算隐藏态延迟挂起时长并（重新）挂接定时器；返回 0 表示常驻不挂起
    void scheduleDeferredSuspend();
    void triggerQuickLookForSelection(bool fallbackMinimizeIfEmpty = false);
    void syncQuickLookForSelection();
    void stepQuickLookSelection(int delta);
    void setMenuActive(bool active) {
        m_menuActive.store(active);
        if (!active) {
            m_lastMenuCloseTick.store(GetTickCount64());
        }
    }
    bool isMenuActive() const {
        if (m_inSizeMove.load()) return true;
        if (m_menuActive.load()) return true;
        if (m_hwnd && GetPropW(m_hwnd, L"Tools3000_ShellMenuActive")) return true;
        const uint64_t now = GetTickCount64();
        const uint64_t closeTick = m_lastMenuCloseTick.load();
        if (closeTick > 0 && now >= closeTick && (now - closeTick) < 600) {
            return true;
        }
        return false;
    }

    /// 原生独立应用窗口样式单一事实源：具备任务栏图标、Alt+Tab、最小化/最大化、Aero Snap 与系统菜单
    static constexpr DWORD NativeWindowExStyle = WS_EX_APPWINDOW;
    static constexpr DWORD NativeWindowStyle = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;

    enum class ToggleAction {
        ShowOrFocus,
        Minimize,
    };

    /// Alt+Space / 托盘呼出行为决策：仅当前台激活可见时最小化到任务栏，其余状态一律拉起聚焦
    static constexpr ToggleAction resolveToggleAction(
        bool visible, bool minimized, bool foreground) noexcept {
        return (visible && !minimized && foreground)
            ? ToggleAction::Minimize
            : ToggleAction::ShowOrFocus;
    }

    struct BlurHideContext {
        bool hideOnBlurEnabled = false;
        bool visible = false;
        bool minimized = false;
        bool foregroundActive = false;
        bool pinned = false;
        bool menuOrDragActive = false;
        bool quickLookVisible = false;
        bool foregroundOwnedBySearchOrMenu = false;
        uint64_t elapsedSinceShowMs = 0;
    };

    static constexpr uint64_t BlurHideShowGraceMs = 250;

    /// 失焦自动隐藏纯函数决策（严防置顶、QuickLook 预览、右键/系统菜单、子对话框与刚呼出焦点抖动误关）
    static constexpr bool shouldAutoHideOnBlur(const BlurHideContext& ctx) noexcept {
        if (!ctx.hideOnBlurEnabled) return false;
        if (!ctx.visible || ctx.minimized || ctx.foregroundActive) return false;
        if (ctx.pinned || ctx.menuOrDragActive || ctx.quickLookVisible) return false;
        if (ctx.foregroundOwnedBySearchOrMenu) return false;
        if (ctx.elapsedSinceShowMs < BlurHideShowGraceMs) return false;
        return true;
    }

    /// 呼出搜索框时是否需要提前唤醒后台全盘索引服务（默认分类为纯离线 app / bookmark 时不唤醒，省去 100% 服务开销）
    static constexpr bool shouldWarmUpSearchServiceOnShow(std::string_view defaultCategory) noexcept {
        return defaultCategory != "app" && defaultCategory != "bookmark";
    }

    /// 呼出搜索框时是否应将后台索引服务唤醒错峰到首帧/唤醒帧渲染完成之后（或短兜底超时）：
    /// - 热态未挂起（25s 宽限期内再次呼出）：0ms 立即唤醒服务；
    /// - 冷启动未就绪或刚从 TrySuspend / 最小化恢复：先将磁盘 I/O 与主线程让给 WebView2 恢复渲染，
    ///   Win11/SSD 上双 rAF 约 30-80ms 即立刻拉起服务（体感 0 延迟），Win10/HDD 上则避免服务读库把首帧掐黑。
    static constexpr bool shouldDeferServiceWarmupOnShow(
        bool webViewReady,
        bool wasSuspended,
        bool wasMinimized) noexcept {
        return !webViewReady || wasSuspended || wasMinimized;
    }

    /// 首次显露或挂起/最小化唤醒时启用原生 DWMWA_CLOAK 隐身热身，等待 WebView2 提交新帧后原子揭幕（杜绝 Win10/核显短暂黑屏闪烁）
    static constexpr bool shouldCloakOnShow(
        bool webViewReady,
        bool uiFirstPaintReady,
        bool wasSuspended,
        bool wasMinimized) noexcept {
        return webViewReady && (!uiFirstPaintReady || wasSuspended || wasMinimized);
    }

    /// 后台 preload 导航完成后是否应执行 DWM Cloak 无感真实首帧预热（真正完成 GPU SwapChain 首帧提交后再隐身待命）
    static constexpr bool shouldStartBackgroundFirstPaintWarmup(
        bool visible,
        bool webViewReady,
        bool uiFirstPaintReady,
        bool alreadyWarming) noexcept {
        return !visible && webViewReady && !uiFirstPaintReady && !alreadyWarming;
    }

    /// 仅在从 TrySuspend 挂起恢复或显式请求强制重置合成器时才执行 1px 刷新脉冲，
    /// 严禁在首次正常提交崭新首帧时砸毁 SwapChain 导致 Win10 1809 闪出纯黑帧。
    static constexpr bool shouldTriggerCompositorSwapKick(
        bool explicitForceKick,
        bool wasSuspended) noexcept {
        return explicitForceKick || wasSuspended;
    }

    /// 在 DWMWA_CLOAK 隐身期间禁止同步执行 1px 缩边脉冲：
    /// Win10 Build 17763 + DirectComposition 在 Cloaked 态从 TrySuspend 恢复时，同步 1px put_Bounds
    /// 会被合成器合并丢弃且导致揭幕后停死在 DefaultBackgroundColor (#0F172A)。
    static constexpr bool shouldDeferCompositorKickUntilUncloaked(
        bool isCloaked,
        bool needKick) noexcept {
        return isCloaked && needKick;
    }

    /// 原子揭幕瞬间若因超时兜底（前端 900ms 或宿主 1500ms）未能收到真实双 rAF 帧确认，
    /// 必须在非 Cloak 可见态立即补发一次可见 1px 合成器重建脉冲，强行踢醒 DComp SwapChain；
    /// 若正常由双 rAF 确认就绪（Win11/SSD 常见 30-80ms 路径），则严禁多余脉冲避免微闪。
    static constexpr bool shouldTriggerPostUncloakRecoveryKick(
        bool wasCloaked,
        bool viaFallback) noexcept {
        return wasCloaked && viaFallback;
    }

    /// 机械盘冷首帧宽容揭幕超时（ms）：正常由前端双 rAF 实绘完成后 ~20-600ms 立即原子揭幕，此值仅作极端防死等保底
    static constexpr UINT FirstPaintUncloakTimeoutMs = 1500;
    /// 挂起唤醒态服务错峰上限兜底（ms）：SSD 上由真实首帧在 ~30-80ms 提前触发，HDD 上最多让渡 320ms 磁盘优先权给 WebView2
    static constexpr UINT SuspendedWarmupFallbackDelayMs = 320;
    /// 状态页 Loading 态允许用户按 R 或点击手动强制重建的等待阈值（ms）
    static constexpr uint64_t LoadingManualRetryGraceMs = 8000;
    /// 自动重建熔断窗口与单窗口上限（防止极端受损运行时死循环重建）
    static constexpr uint64_t AutoRebuildWindowMs = 30000;
    static constexpr uint32_t MaxAutoRebuildsPerWindow = 2;

    enum class WebViewStatus : uint8_t {
        Loading = 0,
        Ready = 1,
        MissingRuntime = 2,
        InitFailed = 3,
        RenderCrashed = 4,
    };

    /// 判定状态兜底页当前是否允许用户按 R / 点击强制重建 WebView2（杜绝永久卡死在 Loading 提示界面）
    static constexpr bool shouldAllowManualRetryInStatus(
        WebViewStatus status,
        bool webViewInitializing,
        uint64_t elapsedInitMs) noexcept {
        if (status == WebViewStatus::InitFailed || status == WebViewStatus::RenderCrashed) {
            return !webViewInitializing;
        }
        if (status == WebViewStatus::Loading) {
            return !webViewInitializing || elapsedInitMs >= LoadingManualRetryGraceMs;
        }
        return false;
    }

    /// 计算窗口非客户区命中测试结果（支持按 DPI 比例校准，全高放行边缘拉伸）
    static LRESULT calculateHitTest(const RECT& rc, POINT pt, float scale) {
        const int corner = tools3000::core::dpi::scaleMetric(8, scale);
        const int border = tools3000::core::dpi::scaleMetric(6, scale);

        if (pt.y < rc.top + corner && pt.x < rc.left + corner) return HTTOPLEFT;
        if (pt.y < rc.top + corner && pt.x >= rc.right - corner) return HTTOPRIGHT;
        if (pt.y >= rc.bottom - corner && pt.x < rc.left + corner) return HTBOTTOMLEFT;
        if (pt.y >= rc.bottom - corner && pt.x >= rc.right - corner) return HTBOTTOMRIGHT;
        if (pt.y < rc.top + border) return HTTOP;
        if (pt.y >= rc.bottom - border) return HTBOTTOM;
        if (pt.x < rc.left + border) return HTLEFT;
        if (pt.x >= rc.right - border) return HTRIGHT;

        return HTCLIENT;
    }

private:
    SearchWindow() = default;
    ~SearchWindow() { destroy(); }
    SearchWindow(const SearchWindow&) = delete;
    SearchWindow& operator=(const SearchWindow&) = delete;

    bool createWindow(HINSTANCE hInstance);
    void initializeWebView2();
    void updatePlacement();
    void persistNormalGeometry();

    static LRESULT CALLBACK windowProc(HWND hwnd, UINT uMsg, WPARAM wParam, LPARAM lParam);

    static constexpr UINT_PTR IDT_DEFERRED_SUSPEND = 2110;
    static constexpr UINT DEFERRED_SUSPEND_DELAY_MS = 25000;
    static constexpr UINT_PTR IDT_COLD_WARMUP_FALLBACK = 2111;
    static constexpr UINT COLD_WARMUP_FALLBACK_DELAY_MS = 1500;
    static constexpr UINT_PTR IDT_FIRST_PAINT_FALLBACK = 2112;
    static constexpr UINT FIRST_PAINT_FALLBACK_DELAY_MS = 2000;
    static constexpr UINT_PTR IDT_DEFERRED_BLUR_HIDE = 2113;
    static constexpr UINT DEFERRED_BLUR_HIDE_DELAY_MS = 60;
    static constexpr UINT_PTR IDT_POST_SHOW_REPAINT_VERIFY = 2114;
    static constexpr UINT POST_SHOW_REPAINT_VERIFY_MS = 160;
    static constexpr UINT_PTR IDT_FIRST_PAINT_UNCLOAK = 2115;
    static constexpr UINT FIRST_PAINT_UNCLOAK_TIMEOUT_MS = FirstPaintUncloakTimeoutMs;
    static constexpr UINT_PTR IDT_PRELOAD_WARMUP_TIMEOUT = 2116;
    static constexpr UINT PRELOAD_WARMUP_TIMEOUT_MS = 6000;
    static constexpr UINT_PTR IDT_IDLE_DESTROY = 2117;

    void setWebViewStatus(WebViewStatus status, HRESULT hr = S_OK);
    bool setWindowCloaked(bool cloaked, bool startUncloakTimer = true);
    void startBackgroundFirstPaintWarmup();
    void finishBackgroundFirstPaintWarmup(bool reachedFirstPaint, const char* reason);
    void completeFirstPaintReady(bool viaFallback = false);
    void flushPendingServiceWarmup();
    void flushPendingFolderScope();
    bool presentWebViewSurface(bool forceCompositorKick);
    void paintStatusBackdrop(HDC hdc, const RECT& clientRect) const;
    void handleStatusSurfaceAction();
    void ensureEnvironmentLostListener();
    void unregisterEnvironmentLostListener();
    void resetZombieWebView(bool invalidateSharedEnv, bool reinitIfVisible,
                            const char* reason, HRESULT hr = S_OK);
    bool tryResumeWebViewOrRecover(const char* trigger);
    void requestSuspendWebViewOrRecover(const char* trigger);

    HWND m_hwnd = nullptr;
    Microsoft::WRL::ComPtr<ICoreWebView2Environment> m_environment;
    Microsoft::WRL::ComPtr<ICoreWebView2Controller> m_controller;
    Microsoft::WRL::ComPtr<ICoreWebView2> m_webView;
    WebViewEnvironmentManager::SurfaceLease m_envLease;
    WebViewSuspendController m_suspendController;
    uint64_t m_envLostListenerId = 0;

    std::atomic<bool> m_visible{false};
    std::atomic<bool> m_minimized{false};
    std::atomic<bool> m_webViewReady{false};
    std::atomic<bool> m_uiFirstPaintReady{false};
    std::atomic<bool> m_webViewInitializing{false};
    std::atomic<bool> m_pendingServiceWarmup{false};
    std::atomic<uint8_t> m_webViewStatus{static_cast<uint8_t>(WebViewStatus::Loading)};
    std::atomic<uint32_t> m_lastWebViewErrorHr{0};
    std::atomic<bool> m_autoRecoverAttempted{false};
    std::atomic<bool> m_isPinned{false};
    std::atomic<bool> m_isMaximized{false};
    std::atomic<bool> m_menuActive{false};
    std::atomic<bool> m_inSizeMove{false};
    bool m_draggingWindowMove = false;
    std::atomic<uint64_t> m_lastMenuCloseTick{0};
    bool m_updatingPlacement = false;
    bool m_wasSuspended = false;
    bool m_pendingPostUncloakKick = false;
    bool m_everPresentedVisible = false;
    bool m_cloakedForFirstPaint = false;
    bool m_preloadWarmingFrame = false;
    bool m_resettingWebView = false;
    uint64_t m_autoRebuildWindowStartTick{0};
    uint32_t m_autoRebuildCount{0};
    uint64_t m_initStartTick{0};
    uint64_t m_showTimeTick{0};
    std::atomic<uint64_t> m_generation{0};
    std::string m_pendingFolderScope;
    bool m_hasPendingFolderScope = false;
    bool m_forceWarmupForScope = false;
};

} // namespace tools3000::ui
