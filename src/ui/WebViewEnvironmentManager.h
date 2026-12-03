#pragma once

#include "core/utils/SessionIsolation.h"

#include <windows.h>
#include <wrl/client.h>
#include <WebView2.h>

#include <atomic>
#include <functional>
#include <cstdint>
#include <mutex>
#include <vector>

namespace tools3000::ui {

/// WebView2 进程异常分类动作（纯函数策略，供全部 5 个 WebView 窗口复用并支持单元测试）
enum class WebViewProcessFailureAction : uint8_t {
    /// GPU / Utility / Plugin / 子框架等非致命进程异常：Chromium 可自愈或局部降级，不销毁主表面
    IgnoreNonFatal = 0,
    /// 主渲染器崩溃或无响应：优先单次 Reload，失败或重复则销毁当前控制器并重建表面
    ReloadOrRebuildSurface = 1,
    /// 共享浏览器进程退出：必须立即失效共享环境并清空全部僵尸控制器，再按需无缝重建
    RebuildEnvironmentAndSurface = 2,
};

/// Owns the single WebView2 environment shared by every application surface.
/// Controllers remain window-specific, while browser processes and profile
/// state are reused to keep idle memory and startup latency bounded.
class WebViewEnvironmentManager final {
public:
    using ReadyCallback = std::function<void(HRESULT, ICoreWebView2Environment*)>;
    using EnvironmentLostCallback = std::function<void(uint64_t lostGeneration)>;

    static constexpr WebViewProcessFailureAction classifyProcessFailure(
        COREWEBVIEW2_PROCESS_FAILED_KIND kind) noexcept {
        switch (kind) {
            case COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED:
                return WebViewProcessFailureAction::RebuildEnvironmentAndSurface;
            case COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED:
            case COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE:
                return WebViewProcessFailureAction::ReloadOrRebuildSurface;
            default:
                return WebViewProcessFailureAction::IgnoreNonFatal;
        }
    }

    static constexpr bool isInvalidStateHresult(HRESULT hr) noexcept {
        // 0x8007139F (ERROR_INVALID_STATE): WebView2 browser/controller already exited or closed
        // 0x80000013 (RO_E_CLOSED): WinRT/COM object closed
        // 0x800706BA / 0x800706BE / 0x80010108: RPC server unavailable / call failed / disconnected
        return hr == HRESULT_FROM_WIN32(ERROR_INVALID_STATE) ||
               hr == static_cast<HRESULT>(0x80000013L) ||
               hr == HRESULT_FROM_WIN32(RPC_S_SERVER_UNAVAILABLE) ||
               hr == HRESULT_FROM_WIN32(RPC_S_CALL_FAILED) ||
               hr == RPC_E_DISCONNECTED;
    }

    /// RAII 活跃 WebView2 表面租约：任一宿主窗口持有 Controller/初始化期间持有该租约；
    /// 全部 5 个窗口均退场销毁且租约归零满静默宽限期后，自动释放共享 ICoreWebView2Environment，
    /// 使闲置浏览器/GPU/Network/Storage 进程群优雅归零 (0 MB)。
    class SurfaceLease final {
    public:
        SurfaceLease() = default;
        ~SurfaceLease() { reset(); }
        SurfaceLease(const SurfaceLease&) = delete;
        SurfaceLease& operator=(const SurfaceLease&) = delete;
        SurfaceLease(SurfaceLease&& other) noexcept : m_releaseFn(other.m_releaseFn) {
            other.m_releaseFn = nullptr;
        }
        SurfaceLease& operator=(SurfaceLease&& other) noexcept {
            if (this != &other) {
                reset();
                m_releaseFn = other.m_releaseFn;
                other.m_releaseFn = nullptr;
            }
            return *this;
        }
        void reset() noexcept {
            if (m_releaseFn) {
                auto fn = m_releaseFn;
                m_releaseFn = nullptr;
                fn();
            }
        }
        explicit operator bool() const noexcept { return m_releaseFn != nullptr; }

    private:
        friend class WebViewEnvironmentManager;
        using ReleaseFn = void (*)() noexcept;
        explicit SurfaceLease(ReleaseFn fn) noexcept : m_releaseFn(fn) {}
        ReleaseFn m_releaseFn = nullptr;
    };

    static WebViewEnvironmentManager& instance();
    static bool isRuntimeInstalled() noexcept;
    static const wchar_t* evergreenDownloadUrl() noexcept;
    /// 在 VM/RDP/Win10 等低合成能力环境向 WebView2 文档注入 data-reduced-gpu="1" 以降级重度模糊
    static void applyReducedGpuFlagIfNeeded(ICoreWebView2* webView) noexcept;

    void acquire(ReadyCallback callback);
    SurfaceLease acquireSurfaceLease() noexcept;
    uint32_t activeSurfaceCount() const noexcept;
    bool hasLiveEnvironment() const noexcept;
    uint64_t currentGeneration() const noexcept;
    /// 注册共享环境失效/浏览器进程意外退出监听器（用于各宿主窗口及时清理僵尸 Controller）
    uint64_t registerEnvironmentLostListener(EnvironmentLostCallback callback);
    void unregisterEnvironmentLostListener(uint64_t listenerId);
    /// 使已损坏/退出的共享 WebView2 环境立即失效并通知全部窗口解绑僵尸对象。
    /// 若 expectedGeneration != 0 且与当前代际不匹配，说明已被其他窗口刷新，安全幂等返回 false。
    bool invalidateEnvironment(uint64_t expectedGeneration = 0, const char* reason = "unknown");
    /// 当全部表面租约归零且持续静默超过 graceMs 时释放共享环境与 Profile 槽位（需在 UI 线程调用）
    bool releaseEnvironmentIfIdle(uint64_t graceMs);
    void shutdown();
    bool isInitializing() const noexcept;

private:
    enum class State { Idle, Initializing, Ready };

    WebViewEnvironmentManager() = default;
    ~WebViewEnvironmentManager() = default;
    WebViewEnvironmentManager(const WebViewEnvironmentManager&) = delete;
    WebViewEnvironmentManager& operator=(const WebViewEnvironmentManager&) = delete;

    void releaseSurfaceLeaseRef() noexcept;
    void detachBrowserExitedHandler(ICoreWebView2Environment* env,
                                    EventRegistrationToken token,
                                    bool hasToken) noexcept;
    void completeInitialization(uint64_t generation, HRESULT result,
                                ICoreWebView2Environment* environment);

    mutable std::mutex m_mutex;
    State m_state = State::Idle;
    std::atomic<bool> m_initializing{false};
    std::atomic<uint32_t> m_activeSurfaceCount{0};
    std::atomic<uint64_t> m_zeroSurfaceSinceTick{0};
    /// 有效代际从 1 开始单调递增，0 保留为 invalidateEnvironment(0) 的通配哨兵值
    uint64_t m_generation = 1;
    uint64_t m_nextListenerId = 1;
    EventRegistrationToken m_browserExitedToken{};
    bool m_hasBrowserExitedToken = false;
    tools3000::core::WebViewProfileSlotLease m_profileSlotLease;
    Microsoft::WRL::ComPtr<ICoreWebView2Environment> m_environment;
    std::vector<ReadyCallback> m_callbacks;
    std::vector<std::pair<uint64_t, EnvironmentLostCallback>> m_envLostListeners;
};

}  // namespace tools3000::ui
