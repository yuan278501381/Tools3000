#ifndef TOOLS3000_UI_EXPLORER_TYPE_TO_SEARCH_BRIDGE_H
#define TOOLS3000_UI_EXPLORER_TYPE_TO_SEARCH_BRIDGE_H

#include <windows.h>
#include <array>
#include <atomic>
#include <cstdint>
#include <mutex>
#include <string>

namespace tools3000::ui {

/// 资源管理器文件列表区直接打字直唤 Tools3000 全局搜索并自动限定当前文件夹（Issue #278 方案 B）。
/// 严格在 WH_KEYBOARD_LL 回调内执行 <0.2ms 零阻塞纯窗口/焦点判定，所有 COM 目录探测与 GPUI 唤起均异步离钩执行。
class ExplorerTypeToSearchBridge {
public:
    static ExplorerTypeToSearchBridge& instance();

    void install(bool searchFeatureEnabledAtLaunch);
    void uninstall();

    void setFeatureEnabled(bool enabled) noexcept;
    void syncConfigFromManager();
    bool isSettingEnabled() const noexcept { return m_settingEnabled.load(std::memory_order_acquire); }

private:
    ExplorerTypeToSearchBridge() = default;
    ~ExplorerTypeToSearchBridge();

    ExplorerTypeToSearchBridge(const ExplorerTypeToSearchBridge&) = delete;
    ExplorerTypeToSearchBridge& operator=(const ExplorerTypeToSearchBridge&) = delete;

    bool handleLowLevelKey(const KBDLLHOOKSTRUCT& data, WPARAM wParam);
    void recordSuppressedVk(DWORD vk) noexcept;
    bool consumeSuppressedVk(DWORD vk) noexcept;
    void dispatchBurstAsync(HWND explorerRootHwnd);

    static constexpr size_t kMaxSuppressedVkSlots = 8;
    static constexpr size_t kMaxBurstChars = 16;
    static constexpr uint64_t kBurstJoinWindowMs = 260;

    std::atomic<bool> m_installed{false};
    std::atomic<bool> m_featureEnabled{true};
    std::atomic<bool> m_settingEnabled{false};
    std::atomic<bool> m_autoBypassFullscreen{true};
    std::atomic<bool> m_dispatchInFlight{false};
    std::atomic<uint64_t> m_lastBurstTickMs{0};
    std::array<std::atomic<DWORD>, kMaxSuppressedVkSlots> m_suppressedVks{};
    size_t m_configChangeListenerId = 0;

    std::mutex m_burstMutex;
    std::string m_pendingBurstChars;
    HWND m_pendingExplorerHwnd = nullptr;
};

} // namespace tools3000::ui

#endif // TOOLS3000_UI_EXPLORER_TYPE_TO_SEARCH_BRIDGE_H
