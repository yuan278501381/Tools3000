#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HostRuntimeState.h — 宿主进程共享运行时状态原语与无状态辅助工具
//
// 职责:
//   - 集中托管主程序生命周期、全屏免疫、QuickLook/Search 开关与消息窗常量；
//   - 提供无状态 JSON/字符串/预设判定纯辅助函数，供 host_core 与 host_app 共享。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_HOST_HOSTRUNTIMESTATE_H
#define TOOLS3000_HOST_HOSTRUNTIMESTATE_H

#include <windows.h>

#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/InputContextBits.h"

#include <atomic>
#include <cstdint>
#include <filesystem>
#include <optional>
#include <string>
#include <string_view>

#include <nlohmann/json.hpp>

namespace tools3000::host {

inline constexpr wchar_t kMessageWindowClassName[] = L"Tools3000_MessageWindow";
inline constexpr wchar_t kMessageWindowTitle[] = L"Tools3000MessageWindow";
inline constexpr wchar_t kSingleInstanceMutexName[] = L"Local\\Tools3000_SingleInstance_Mutex";

inline constexpr UINT kWmShowSettings = WM_APP + 101;
inline constexpr UINT kWmTestInjectKey = WM_APP + 190;
inline constexpr UINT kWmTestClipboardCtrl = WM_APP + 191;

inline constexpr UINT_PTR kTimerQuickLookRefresh = 0x4551;
inline constexpr UINT_PTR kTimerPerformanceBaseline = 0x4552;
inline constexpr UINT_PTR kTimerFullscreenGuard = 0x4553;
inline constexpr UINT_PTR kTimerExitForUpdate = 0x4554;
inline constexpr UINT_PTR kTimerQuietIdleCleanup = 0x4558;
inline constexpr UINT_PTR kTimerPeriodicUpdateCheck = 0x4559;
inline constexpr UINT_PTR kTimerUpdateDownloadRetry = 0x455A;
inline constexpr UINT_PTR kTimerConfigDomainSync = 0x455B;

inline constexpr wchar_t kLaunchWorkspaceBroadcastName[] = L"Tools3000_LaunchWorkspace_Request";
inline constexpr wchar_t kPinImageBroadcastName[] = L"Tools3000_PinImage_Request";
inline constexpr wchar_t kOpenSettingsPageBroadcastName[] = L"Tools3000_OpenSettingsPage_Request";
inline constexpr wchar_t kOpenTodoListBroadcastName[] = L"Tools3000_OpenTodoList_Request";

inline constexpr char kWorkflowHotkeyPrefix[] = "Workflow: ";

class HostRuntimeState {
public:
    static HostRuntimeState& instance();

    HostRuntimeState(const HostRuntimeState&) = delete;
    HostRuntimeState& operator=(const HostRuntimeState&) = delete;

    std::atomic<bool> quickLookEnabled{false};
    std::atomic<bool> searchFeatureEnabled{true};
    std::atomic<bool> foregroundGloballyExcluded{false};
    std::atomic<bool> restartLaunchStarted{false};
    std::atomic<ULONGLONG> lastQuietIdleTrimTick{0};

    inline bool setForegroundGloballyExcluded(bool excluded) noexcept {
        const bool prev = foregroundGloballyExcluded.exchange(excluded, std::memory_order_acq_rel);
        tools3000::core::InputArbitrator::instance().setContextBit(
            tools3000::core::InputContextBits::kForegroundExcluded, excluded);
        return prev;
    }

    inline bool isForegroundGloballyExcluded() const noexcept {
        return foregroundGloballyExcluded.load(std::memory_order_acquire) ||
               tools3000::core::InputArbitrator::instance().hasContextBit(
                   tools3000::core::InputContextBits::kForegroundExcluded);
    }

    bool pendingUpdateCheckFromResume = false;
    uint32_t fullscreenGuardTickCounter = 0;
    std::optional<std::filesystem::path> performanceScenarioOutput;

    HANDLE singleInstanceMutex = nullptr;
    UINT wmTaskbarCreated = 0;
    UINT wmWindowKitEditorResult = 0;
    UINT wmWindowKitWorkspaceCaptureResult = 0;
    UINT wmWindowKitQuickSwitchBounds = 0;
    UINT wmWindowKitWorkspaceDialogJump = 0;
    UINT wmWindowKitOpenWorkspaceManager = 0;
    UINT wmWindowKitAlwaysOnTopResult = 0;
    UINT wmLaunchWorkspaceRequest = 0;
    UINT wmPinImageRequest = 0;
    UINT wmOpenSettingsPageRequest = 0;
    UINT wmOpenTodoListRequest = 0;
    UINT wmShellActionRequest = 0;

    HPOWERNOTIFY powerNotify = nullptr;
    HPOWERNOTIFY displayPowerNotify = nullptr;
    HWINEVENTHOOK fullscreenWinEventHook = nullptr;
    HWINEVENTHOOK fullscreenMoveSizeHook = nullptr;

private:
    HostRuntimeState() = default;
    ~HostRuntimeState() = default;
};

std::string jsonStringOr(const nlohmann::json& obj, const char* key, std::string fallback = {});
int jsonIntOr(const nlohmann::json& obj, const char* key, int fallback = 0);
bool jsonBoolOr(const nlohmann::json& obj, const char* key, bool fallback = false);
std::string trimAsciiWhitespace(std::string_view s);
bool isTranslateInPlacePresetId(std::string_view id) noexcept;

}  // namespace tools3000::host

#endif  // TOOLS3000_HOST_HOSTRUNTIMESTATE_H
