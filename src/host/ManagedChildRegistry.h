#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ManagedChildRegistry.h — 宿主三类受管子进程注册表与生命周期契约管家
//
// 严格区分三类进程语义（绝不做无脑自动重启树）:
//   1. OnDemandResident: Tools3000_GpuiHost.exe / Tools3000_WindowKit.exe /
//      Tools3000_Service.exe（严格 DEMAND_START，canAutoLaunchOnHostStartup() 恒返 false）
//   2. EphemeralWorker: --quick-add-json / --register-silent / --worker=multi-image-dialog
//      （Job Object 绑定 + 有界超时）
//   3. IntegritySuccessor: 提权/同权/降权继任者（消费 HostRuntimeState::restartLaunchStarted 原子门）
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_HOST_MANAGEDCHILDREGISTRY_H
#define TOOLS3000_HOST_MANAGEDCHILDREGISTRY_H

#include <windows.h>

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::host {

enum class ChildProcessKind : uint8_t {
    OnDemandResident = 0,
    EphemeralWorker = 1,
    IntegritySuccessor = 2,
};

enum class ResidentLaunchPolicy : uint8_t {
    LazyOnDemand = 0,
    ConfigDrivenOnDemand = 1,
    DemandStartOnly = 2,
    EphemeralJobBounded = 3,
    HandoffSuccessor = 4,
};

struct ManagedChildDescriptor {
    std::string_view id;
    std::wstring_view binaryName;
    ChildProcessKind kind;
    ResidentLaunchPolicy policy;
    bool autoRestartAllowed;
    bool jobObjectBound;
    DWORD maxWaitMs;
};

class ManagedChildRegistry {
public:
    static const std::vector<ManagedChildDescriptor>& descriptors();
    static const ManagedChildDescriptor* find(std::string_view id);
    static bool canAutoLaunchOnHostStartup(std::string_view id) noexcept;
    static bool isDemandStartOnly(std::string_view id) noexcept;
    static constexpr bool allowsBlindRestartTree() noexcept { return false; }
};

HWND findGpuiWindowByTitle(const wchar_t* title);
HWND findGpuiSettingsWindow();

std::wstring buildRestartParameters(bool includeWindowPos);
bool launchElevatedSuccessor(bool includeWindowPos);
bool launchSameIntegritySuccessor(bool includeWindowPos);
bool launchUnelevatedSuccessor(bool includeWindowPos);

bool quickAddTodoViaBinary(const nlohmann::json& payload);
void registerPicasaFromInitialModules();

}  // namespace tools3000::host

#endif  // TOOLS3000_HOST_MANAGEDCHILDREGISTRY_H
