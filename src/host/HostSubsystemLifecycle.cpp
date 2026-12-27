// ─────────────────────────────────────────────────────────────────────────────
// HostSubsystemLifecycle.cpp — 宿主子系统有序分段初始化与逆序安全停机编排器
// ─────────────────────────────────────────────────────────────────────────────

#include "host/HostSubsystemLifecycle.h"

#include "clipboard/ClipboardManager.h"
#include "core/audio/AppVolumeController.h"
#include "core/backup/ConfigBackupService.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/config/ConfigDomainSyncBridge.h"
#include "core/config/ConfigManager.h"
#include "core/display/MonitorBrightnessController.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/InputContextBits.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/logger/Logger.h"
#include "core/lua/LuaEngine.h"
#include "core/plugin/PluginManager.h"
#include "core/remote/RemoteMasterEngine.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/stats/StatsManager.h"
#include "core/translate/TranslateDictionaryAndTts.h"
#include "core/update/UpdateChecker.h"
#include "core/utils/ActiveFolderDetector.h"
#include "core/utils/AutoThemeScheduler.h"
#include "core/utils/ProcessShutdownCoordinator.h"
#include "core/utils/QuickLookCompatPipeServer.h"
#include "core/utils/SharedGpuContext.h"
#include "core/utils/ShellContextMenuService.h"
#include "core/utils/WinUtils.h"
#include "host/HostForegroundAndShortcuts.h"
#include "host/HostIpcRouter.h"
#include "host/HostRuntimeState.h"
#include "host/HostSubsystemWiring.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "keyboard_remapper/MouseRemapper.h"
#include "text_expander/TextExpanderManager.h"
#include "tray/TrayIcon.h"
#include "ui/CinemaZoomEngine.h"
#include "ui/ConfigDomainSyncHostWiring.h"
#include "ui/IClipboardPopupHost.h"
#include "ui/InPlaceTextReplacer.h"
#include "ui/NativeSuperPanelHost.h"
#include "ui/NativeUiHostClient.h"
#include "ui/PasteQueueOverlay.h"
#include "ui/QuickLookWindow.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "ui/ScreenAnnotatorOverlay.h"
#include "ui/SelectionTranslateTrigger.h"
#include "ui/SpotlightOverlay.h"
#include "ui/ToastOverlay.h"
#include "ui/TodoReminderService.h"

#include <filesystem>
#include <string>

namespace tools3000::host {

namespace {

tools3000::core::SubscriptionId s_hostThemeSubId = 0;
tools3000::core::SubscriptionId s_openTranslatorSubId = 0;
tools3000::core::SubscriptionId s_translateSettingsSubId = 0;

}  // namespace

void initializeSubsystems(HWND hwnd) {
    // Step 1: ConfigDomainSyncBridge + 宿主主题订阅
    tools3000::ui::startHostConfigDomainSyncBridge(hwnd, kTimerConfigDomainSync);
    s_hostThemeSubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::ThemeChangedEvent>(
        [](const tools3000::core::ThemeChangedEvent& ev) {
            tools3000::core::WinUtils::applyNativeMenuTheme(ev.theme);
            tools3000::core::MainThreadDispatcher::instance().post([]() {
                tools3000::ui::activeClipboardPopupHost().applyThemeChrome();
            });
        });

    // Step 2: 托盘图标与回调
    wireTrayCallbacks(hwnd);

    // Step 3: 统计模块 + 宿主内置命令总线
    tools3000::core::StatsManager::instance().initialize();
    registerBuiltinCommandHandlers();

    // Step 4: 发现插件元信息（实际初始化延迟到核心服务就绪后）
    auto& pm = tools3000::core::PluginManager::instance();
    const std::filesystem::path pluginDir =
        tools3000::core::WinUtils::getExeDirectory() / L"plugins";
    pm.loadPlugins(pluginDir);

    // Step 5: 全局快捷键、缩放与全屏策略、搜索/QuickLook/翻译/待办/工作流热键
    tools3000::core::WinUtils::setUiScalePreference(
        tools3000::core::ConfigManager::instance().get<std::string>("/general/uiScale", "auto"));
    tools3000::core::WinUtils::setFullscreenPolicyMode(
        tools3000::core::WinUtils::parseFullscreenPolicyMode(
            tools3000::core::ConfigManager::instance().get<std::string>("/general/fullscreenMode", "smart")));
    tools3000::core::HotkeyManager::instance().initialize(hwnd);
    {
        auto& cfg = tools3000::core::ConfigManager::instance();
        auto& hkMgr = tools3000::core::HotkeyManager::instance();
        const bool exclusionInitialized = cfg.get<bool>("/hotkeys/appExclusionInitialized", false);

        hkMgr.syncGlobalExcludedAppsFromConfig();

        auto rawPerHotkey = cfg.get<nlohmann::json>("/hotkeys/perHotkeyExcludedApps", nlohmann::json::object());
        if (!exclusionInitialized) {
            if (!rawPerHotkey.is_object()) {
                rawPerHotkey = nlohmann::json::object();
            }
            if (!rawPerHotkey.contains("Translate Selection")) {
                rawPerHotkey["Translate Selection"] = nlohmann::json::array({"ssms.exe", "emacs.exe", "runemacs.exe"});
            }
            cfg.set("/hotkeys/perHotkeyExcludedApps", rawPerHotkey);
            cfg.set("/hotkeys/appExclusionInitialized", true);
        }
        hkMgr.syncPerHotkeyExcludedAppsFromConfig();
        hkMgr.syncUserFullscreenExemptFromConfig();
        hkMgr.syncForceHookHotkeysFromConfig();
        if (HWND initFg = GetForegroundWindow()) {
            hkMgr.updateForegroundProcess(tools3000::core::WinUtils::getProcessNameFromWindow(initFg));
        }
    }

    setupSearchSubsystem(pm.isEnabledAtLaunch("search"));
    setupQuickLookSubsystem();
    setupTranslateAndPanelHotkeys(
        pm.isEnabledAtLaunch("capture"),
        pm.isEnabledAtLaunch("gesture"),
        s_openTranslatorSubId,
        s_translateSettingsSubId);

    // Step 6: 核心基础 & 系统/工作流/待办/QuickLook IPC 路由注册
    tools3000::core::MessageBridge::instance().registerBuiltinHandlers();
    HostIpcSystemRoutes::registerWorkflowAndCoreSystemRoutes();
    HostIpcQuickLookSearchRoutes::registerTodoAndQuickLookRoutes();
    HostIpcSystemRoutes::registerDiagnosticsAndAppRoutes(hwnd);

    // Step 7: 按“先子系统 initialize()、后注册对应域 IPC”原则逐项就绪
    setupSpotlightSubsystem();
    setupScreenAnnotatorSubsystem();
    setupRemoteMasterSubsystem();
    setupClipboardSubsystem();

    tools3000::text_expander::TextExpanderManager::instance().initialize();
    HostIpcInputOverlayRoutes::registerTextExpanderRoutes();

    tools3000::keyboard_remapper::KeyboardRemapper::instance().initialize();
    HostIpcInputOverlayRoutes::registerKeyboardAndMouseRemapperRoutes();

    tools3000::core::WindowKitController::instance().initialize();
    HostIpcInputOverlayRoutes::registerWindowManagerRoutes();

    HostIpcInputOverlayRoutes::registerRemoteTailRoutes();

    // Step 8: 键鼠钩子挂载、插件初始化、后置 IPC 路由与全屏/浮层/更新调度
    installHostInputHooksAndInterceptors(hwnd);
    pm.initializePlugins();
    HostIpcSystemRoutes::registerPostPluginRoutes();
    HostIpcRouter::verifyRegisteredHostRoutes();

    startFullscreenGuard(hwnd);
    setupOverlaysAndBackgroundServices(hwnd);
}

void shutdownSubsystems() {
    const bool osShutdown =
        tools3000::core::ProcessShutdownCoordinator::instance().isOsShutdownInProgress();
    tools3000::core::AutoThemeScheduler::instance().shutdown();
    tools3000::core::ConfigDomainSyncBridge::instance().stop();
    tools3000::core::WinUtils::setQuietIdleTrimTrigger(nullptr);
    if (s_hostThemeSubId != 0) {
        tools3000::core::EventBus::instance().unsubscribeAndWait(s_hostThemeSubId);
        s_hostThemeSubId = 0;
    }
    if (s_openTranslatorSubId != 0) {
        tools3000::core::EventBus::instance().unsubscribeAndWait(s_openTranslatorSubId);
        s_openTranslatorSubId = 0;
    }
    if (s_translateSettingsSubId != 0) {
        tools3000::core::EventBus::instance().unsubscribeAndWait(s_translateSettingsSubId);
        s_translateSettingsSubId = 0;
    }
    tools3000::ui::SelectionTranslateTrigger::instance().shutdown();
    stopFullscreenGuard();
    tools3000::core::HotkeyManager::instance().setFullscreenSuspended(false);
    tools3000::core::InputArbitrator::instance().updateContextBits(
        0ULL,
        tools3000::core::InputContextBits::kFullscreenKeyboard |
            tools3000::core::InputContextBits::kFullscreenGestures);
    // Withdraw the user-visible entry point before any potentially blocking plugin teardown.
    tools3000::tray::TrayIcon::instance().destroy();
    tools3000::core::backup::ConfigBackupService::instance().setTodoReloadCallback({});
    tools3000::core::backup::ConfigBackupService::instance().setPostConfigSyncCallback({});
    tools3000::ui::TodoReminderService::instance().shutdown();
    tools3000::core::UpdateChecker::instance().shutdown();
    // 先关闭原生 UI 宿主与浮层入口并卸下全局输入钩子，阻止新的 IPC 请求或高频输入回调进入即将卸载的插件 DLL。
    tools3000::ui::destroyAllClipboardPopupHosts();
    tools3000::core::QuickLookCompatPipeServer::instance().stop();
    tools3000::ui::QuickLookWindow::instance().destroy();
    tools3000::ui::NativeSuperPanelHost::instance().destroy();
    tools3000::ui::NativeUiHostClient::gpuiInstance().shutdown();
    tools3000::text_expander::TextExpanderManager::instance().shutdown();
    tools3000::core::KeyboardHook::instance().uninstall();
    tools3000::keyboard_remapper::KeyboardRemapper::instance().shutdown();
    tools3000::core::WindowKitController::instance().shutdown();
    tools3000::clipboard::ClipboardManager::instance().shutdown();
    tools3000::keyboard_remapper::MouseRemapper::instance().shutdown();
    tools3000::core::InputArbitrator::instance().clearMouseSlot(
        tools3000::core::MouseSlotId::PreIntercept);
    tools3000::core::MouseHook::instance().uninstall();
    tools3000::ui::CinemaZoomEngine::instance().shutdown();
    tools3000::core::LuaEngine::instance().shutdown();
    tools3000::core::PluginManager::instance().shutdownPlugins();
    tools3000::core::ProcessShutdownCoordinator::stopSearchServiceOnExitIfConfigured(osShutdown);
    tools3000::core::HotkeyManager::instance().shutdown();
    tools3000::core::BuiltinCommandBus::instance().clearHandlers();
    tools3000::core::MonitorBrightnessController::instance().shutdown();
    tools3000::core::shutdownActiveFolderDetector();
    tools3000::core::AppVolumeController::instance().shutdown();
    tools3000::core::ShellContextMenuService::instance().shutdown();
    tools3000::ui::QuickTranslatePopupWindow::instance().shutdown();
    tools3000::ui::InPlaceTextReplacer::instance().shutdown();
    tools3000::core::translate::TtsPlayer::instance().shutdown();
    tools3000::ui::PasteQueueOverlay::instance().shutdown();
    tools3000::ui::ToastOverlay::instance().shutdown();
    tools3000::ui::SpotlightOverlay::instance().shutdown();
    tools3000::ui::ScreenAnnotatorOverlay::instance().shutdown();
    tools3000::core::gpu::releaseSharedGpuContext();
    tools3000::core::RemoteMasterEngine::instance().shutdown();
    tools3000::core::WinUtils::emergencyFlushInputState();
    tools3000::core::StatsManager::instance().shutdown();
    if (!tools3000::core::ProcessShutdownCoordinator::shouldSkipCloudBackupOnExit(osShutdown)) {
        tools3000::core::backup::ConfigBackupService::instance().runAutoBackupOnExitIfEnabled();
    }
    tools3000::core::PerformanceMonitor::instance().stop();
    tools3000::core::MainThreadDispatcher::instance().shutdown();
    tools3000::core::ConfigManager::instance().shutdown();
    tools3000::core::Logger::shutdown();
}

}  // namespace tools3000::host
