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

/// Owns the single WebView2 environment shared by every application surface.
/// Controllers remain window-specific, while browser processes and profile
/// state are reused to keep idle memory and startup latency bounded.
class WebViewEnvironmentManager final {
public:
    using ReadyCallback = std::function<void(HRESULT, ICoreWebView2Environment*)>;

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
    void completeInitialization(uint64_t generation, HRESULT result,
                                ICoreWebView2Environment* environment);

    mutable std::mutex m_mutex;
    State m_state = State::Idle;
    std::atomic<bool> m_initializing{false};
    std::atomic<uint32_t> m_activeSurfaceCount{0};
    std::atomic<uint64_t> m_zeroSurfaceSinceTick{0};
    uint64_t m_generation = 0;
    tools3000::core::WebViewProfileSlotLease m_profileSlotLease;
    Microsoft::WRL::ComPtr<ICoreWebView2Environment> m_environment;
    std::vector<ReadyCallback> m_callbacks;
};

}  // namespace tools3000::ui
