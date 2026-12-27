#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HostStartupBootstrap.h — 宿主早期 CLI 模式分发、日志配置初始化与自动提权引导
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_HOST_HOSTSTARTUPBOOTSTRAP_H
#define TOOLS3000_HOST_HOSTSTARTUPBOOTSTRAP_H

#include <windows.h>

#include <filesystem>
#include <optional>
#include <string>
#include <utility>

namespace tools3000::host {

using MultiImageDialogWorkerFn = int (*)(const std::filesystem::path& jobFilePath);

struct StartupCliActions {
    std::optional<std::wstring> cliLaunchWorkspace;
    std::optional<std::wstring> cliPinImage;
    std::optional<std::wstring> cliOcrImage;
    std::optional<std::pair<std::string, std::wstring>> cliShellAction;
    std::optional<std::wstring> cliOpenSettings;
    bool silentStart = false;
};

std::optional<int> tryDispatchEarlyCliMode(HINSTANCE hInstance, MultiImageDialogWorkerFn multiImageWorkerFn);
void registerEarlyBroadcastMessages();
void probeStartupLanguage();
bool initializeCoreLoggingAndConfig();
void applyInitialModulesPatch();
void autoElevateOnStartupIfConfigured();
StartupCliActions capturePostInitCliActions();
void dispatchPostInitCliActions(const StartupCliActions& actions);
void runStartupPerformanceBaselineIfRequested(HWND hwndMessage);

}  // namespace tools3000::host

#endif  // TOOLS3000_HOST_HOSTSTARTUPBOOTSTRAP_H
