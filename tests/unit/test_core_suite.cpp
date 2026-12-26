// ─────────────────────────────────────────────────────────────────────────────
// test_core_suite.cpp — Tools3000 Core 领域单元测试编译单元
// ─────────────────────────────────────────────────────────────────────────────

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <wincrypt.h>
#include <psapi.h>
#include <sddl.h>
#include <ole2.h>
#include <shlobj.h>
#include <shellapi.h>
#include <UIAutomation.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <audiopolicy.h>
#include <zlib.h>

#include "gesture/GestureRecognizer.h"
#include "gesture/BuiltinCommands.h"
#include "gesture/HotCornerEngine.h"
#include "service/PinyinEngine.h"
#include "keycast/KeycastStyle.h"
#include "ocr/OcrResultStyle.h"
#include "common/AtomicFile.h"
#include "service/PipeClientAuth.h"
#include "service/ServiceLifecyclePolicy.h"
#include "service/ServiceMemoryPolicy.h"
#include "service/FileIndexStore.h"
#include "service/SearchExpression.h"
#include "ui/ToastStyle.h"
#include "ui/PasteQueueOverlay.h"
#include "ui/CinemaZoomEngine.h"
#include "ui/SpotlightOverlay.h"
#include "ui/QuickLookNavigation.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "ui/KeyboardPipeline.h"
#include "tray/TrayIcon.h"
#include "tray/TrayPlacement.h"
#include "text_expander/TextExpanderManager.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "core/audio/AppVolumeController.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/commands/SmartScrollController.h"
#include "core/utils/ActiveFolderDetector.h"
#include "core/utils/ArkeIntegrationClient.h"
#include "core/utils/FileManagerAdapterRegistry.h"
#include "core/utils/DiskAwareWarmupScheduler.h"
#include "core/utils/DragCursorUtils.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/WinUtilsShellWorkers.h"
#include "core/config/ConfigManager.h"
#include "core/config/TrayClickPolicy.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/ContextualShortcutPolicy.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/HotkeyPolicy.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/translate/LlmCompletionClient.h"
#include "core/mouse/MouseStreamCore.h"
#include "core/mouse/MouseViewportManager.h"
#include "core/mouse/MouseFeedbackOverlayBase.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/remote/RemoteMasterEngine.h"
#include "core/remote/RemoteMasterEngine.h"
#include "core/ipc/FileInteractionHandlers.h"
#include "core/ipc/SystemInteractionHandlers.h"
#include "core/ipc/AutoStartPolicy.h"
#include "core/plugin/PluginManifest.h"
#include "core/plugin/PluginManager.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/stats/StatsManager.h"
#include "core/text/ChineseScriptConverter.h"
#include "core/update/UpdateChecker.h"
#include "core/update/DownloadPolicy.h"
#include "core/i18n/RegionPreferences.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/QuickLookSelectionProvider.h"
#include "core/utils/QuickLookCompatPipeServer.h"
#include "core/utils/XyplorerIntegrationClient.h"
#include "core/utils/WindowContextResolver.h"
#include "core/utils/ScreenWindowPicker.h"
#include "core/utils/GameRuntimePolicy.h"
#include "core/utils/WinUtils.h"
#include "core/utils/FileManagerLauncher.h"
#include "core/utils/SessionIsolation.h"
#include "core/utils/TextFilePreviewDecoder.h"
#include "core/utils/OfficeAndPdfPreview.h"
#include "core/utils/DesignAndCadPreview.h"
#include "core/logger/Logger.h"
#include "core/logger/WideUniversalRotatingFileSink.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/ElevationPolicy.h"
#include "core/utils/ProcessShutdownCoordinator.h"
#include "core/utils/SharedGpuContext.h"
#include "core/utils/PathOperations.h"
#include "core/utils/ShellContextMenuService.h"
#include "core/utils/UiThreadJoin.h"
#include "core/utils/SpscRingBuffer.h"
#include "core/lua/LuaEngine.h"
#include "core/remote/RemoteMasterEngine.h"
#include "search/ServiceStartupPolicy.h"
#include "dialog/PathMemoryManager.h"

#include <algorithm>
#include <array>
#include <atomic>
#include <chrono>
#include <cmath>
#include <condition_variable>
#include <cstdio>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <future>
#include <initializer_list>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

using namespace tools3000::core;
using tools3000::dialog::PathMemoryManager;
using tools3000::gesture::HotCorner;
using tools3000::gesture::HotCornerEngine;

#include "test_core.inc"
#include "test_backup_v2.inc"
#include "test_config_domain_sync.inc"
#include "test_shell_integration_manager.inc"
#include "test_quicklook_file_dialog.inc"
#include "test_chinese_script_converter.inc"
#include "test_data_dir_migration.inc"
#include "test_process_shutdown.inc"
#include "test_remapper_fullscreen_v1722.inc"
#include "test_hotkey_conflict_v1722.inc"
#include "test_safe_path_probe.inc"
#include "test_runtime_capabilities.inc"
#include "test_virtual_desktop_compat.inc"

TEST(ScreenWindowPickerTest, FiltersAllTools3000SuiteProcessesCaseInsensitively) {
    EXPECT_TRUE(ScreenWindowPicker::isTools3000SuiteProcess(L"Tools3000.exe"));
    EXPECT_TRUE(ScreenWindowPicker::isTools3000SuiteProcess(L"tools3000_gpuihost.exe"));
    EXPECT_TRUE(ScreenWindowPicker::isTools3000SuiteProcess(L"TOOLS3000_WINDOWKIT.EXE"));
    EXPECT_TRUE(ScreenWindowPicker::isTools3000SuiteProcess(L"Tools3000_Todo.exe"));
    EXPECT_TRUE(ScreenWindowPicker::isTools3000SuiteProcess(L"Tools3000_Viewer.exe"));
    EXPECT_TRUE(ScreenWindowPicker::isTools3000SuiteProcess(L"Tools3000_Service.exe"));
    EXPECT_FALSE(ScreenWindowPicker::isTools3000SuiteProcess(L"chrome.exe"));
    EXPECT_FALSE(ScreenWindowPicker::isTools3000SuiteProcess(L"Code.exe"));
    EXPECT_FALSE(ScreenWindowPicker::isTools3000SuiteProcess(L""));
}

TEST(ScreenWindowPickerTest, IgnoresDesktopAndTaskbarShellButAllowsExplorerCabinet) {
    EXPECT_TRUE(ScreenWindowPicker::isIgnoredShellWindow(L"Progman", L"Program Manager"));
    EXPECT_TRUE(ScreenWindowPicker::isIgnoredShellWindow(L"Shell_TrayWnd", L""));
    EXPECT_TRUE(ScreenWindowPicker::isIgnoredShellWindow(L"Shell_SecondaryTrayWnd", L""));
    EXPECT_TRUE(ScreenWindowPicker::isIgnoredShellWindow(L"WorkerW", L""));
    EXPECT_TRUE(ScreenWindowPicker::isIgnoredShellWindow(L"WorkerW", L"Program Manager"));
    EXPECT_FALSE(ScreenWindowPicker::isIgnoredShellWindow(L"CabinetWClass", L"文档"));
    EXPECT_FALSE(ScreenWindowPicker::isIgnoredShellWindow(L"Chrome_WidgetWin_1", L"GitHub"));
}

TEST(GameRuntimePolicyTest, Issue415WeGameAndPlatformLaunchersNeverMisclassifiedAsGames) {
    namespace gp = tools3000::core::game_policy;
    using tools3000::core::FullscreenScene;
    using tools3000::core::WinUtils;

    // 1. 严禁宽泛顶层平台目录把 WeGame / Epic Launcher / Riot Client / Tencent WeGame 误判为游戏库
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Program Files (x86)\\WeGame\\rail.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Program Files (x86)\\WeGame\\wegame.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Program Files (x86)\\WeGame\\wegame_browser.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Program Files (x86)\\WeGame\\tgp_gamead.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Program Files (x86)\\WeGame\\qbclient.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Program Files (x86)\\WeGame\\future_unknown_plugin.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(
        L"C:\\Program Files (x86)\\Epic Games\\Launcher\\Portal\\Binaries\\Win64\\EpicGamesLauncher.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Program Files (x86)\\Epic Games\\RootHelper.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Riot Games\\Riot Client\\RiotClientUx.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Riot Games\\Riot Client\\RiotClientCrashHandler.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Tencent Games\\WeGame\\wegame_helper.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Tencent Games\\WeGame\\Bin\\rail.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"C:\\Tencent Games\\TGP\\Bin\\tgp_daemon.exe"));
    EXPECT_FALSE(gp::isGameLibraryExecutablePath(L"D:\\WeGameApps\\英雄联盟\\LeagueClient\\LeagueClientUx.exe"));

    // 2. 真实游戏本体路径必须 100% 精准命中游戏库识别
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(L"D:\\WeGameApps\\英雄联盟\\Game\\League of Legends.exe"));
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(L"\\Device\\HarddiskVolume3\\WeGame\\rail_apps\\SomeGame\\CustomGame.exe"));
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(L"D:\\Tencent Games\\CustomTitle\\Bin\\CustomGame.exe"));
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(L"D:\\SteamLibrary\\steamapps\\common\\EldenRing\\Game\\eldenring.exe"));
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(
        L"D:\\Epic Games\\Fortnite\\FortniteGame\\Binaries\\Win64\\FortniteClient-Win64-Shipping.exe"));
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(L"C:\\Riot Games\\League of Legends\\Game\\League of Legends.exe"));
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(L"D:\\GOG Galaxy\\Games\\Cyberpunk 2077\\bin\\x64\\Cyberpunk2077.exe"));
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(L"C:\\XboxGames\\Starfield\\Content\\Starfield.exe"));
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(L"D:\\EA Games\\Battlefield\\bf2042.exe"));
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(L"D:\\Origin Games\\Apex\\r5apex.exe"));
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(L"D:\\Ubisoft Game Launcher\\games\\AC\\ac.exe"));
    EXPECT_TRUE(gp::isGameLibraryExecutablePath(L"D:\\Battle.net\\Games\\Overwatch\\Overwatch.exe"));

    // 3. 平台启动器 / 商城 / 内嵌浏览器 / 辅助进程白名单与后缀模式
    const std::wstring_view nonGameProcs[] = {
        L"rail.exe", L"wegame.exe", L"wegame_helper.exe", L"wegame_browser.exe",
        L"wegameui.exe", L"qbclient.exe", L"tgp_gamead.exe", L"crossproxy.exe",
        L"tencentdl.exe", L"tenio_dl.exe", L"wegame_client.exe",
        L"riotclientcrashhandler.exe", L"battle.net helper.exe", L"bnethelper.exe",
        L"xboxpcapp.exe", L"gamingservices.exe", L"steamclient.exe",
        L"goggalaxy.exe", L"eaconnect_microsoft.exe", L"uplay.exe",
        L"EOSOverlayRenderer-Win64-Shipping.exe"
    };
    for (const auto proc : nonGameProcs) {
        EXPECT_TRUE(gp::isNonGameLauncherOrUtilityProcessName(proc))
            << "Expected launcher/utility: " << WinUtils::wstringToUtf8(std::wstring(proc));
    }

    // 非独占全屏下典型启动器/CEF 辅助后缀模式安全放行；仅精确模式 (includeHelperSuffixes=false) 不拦截未知后缀
    EXPECT_TRUE(gp::isNonGameLauncherOrUtilityProcessName(L"custom_webhelper.exe", true));
    EXPECT_TRUE(gp::isNonGameLauncherOrUtilityProcessName(L"mycefsubp.exe", true));
    EXPECT_TRUE(gp::isNonGameLauncherOrUtilityProcessName(L"store_browser.exe", true));
    EXPECT_TRUE(gp::isNonGameLauncherOrUtilityProcessName(L"game_updater.exe", true));
    EXPECT_TRUE(gp::isNonGameLauncherOrUtilityProcessName(L"custom_launcher.exe", true));
    EXPECT_TRUE(gp::isNonGameLauncherOrUtilityProcessName(L"app_crashhandler.exe", true));
    EXPECT_FALSE(gp::isNonGameLauncherOrUtilityProcessName(L"custom_webhelper.exe", false));

    // 真实游戏本体绝不可落入非游戏启动器名单
    EXPECT_FALSE(gp::isNonGameLauncherOrUtilityProcessName(L"League of Legends.exe"));
    EXPECT_FALSE(gp::isNonGameLauncherOrUtilityProcessName(L"dota2.exe"));
    EXPECT_FALSE(gp::isNonGameLauncherOrUtilityProcessName(L"eldenring.exe"));
    EXPECT_FALSE(gp::isNonGameLauncherOrUtilityProcessName(L"FortniteClient-Win64-Shipping.exe"));
    EXPECT_FALSE(gp::isNonGameLauncherOrUtilityProcessName(L"Heroes3.exe"));

    // 4. 端到端 isKnownGameProcessOrClass + classifyFullscreenScene 验证（Issue #415 回归矩阵）
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"rail.exe", L"TXGuiFoundation", L"C:\\Program Files (x86)\\WeGame\\rail.exe"));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"wegame.exe", L"Chrome_WidgetWin_1", L"C:\\Program Files (x86)\\WeGame\\wegame.exe"));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"wegame_browser.exe", L"CefBrowserWindow", L"C:\\Program Files (x86)\\WeGame\\wegame_browser.exe"));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"tgp_gamead.exe", L"", L"C:\\Program Files (x86)\\WeGame\\tgp_gamead.exe"));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"qbclient.exe", L"", L"C:\\Program Files (x86)\\WeGame\\qbclient.exe"));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"EpicGamesLauncher.exe", L"UnrealWindow",
        L"C:\\Program Files (x86)\\Epic Games\\Launcher\\Portal\\Binaries\\Win64\\EpicGamesLauncher.exe"));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"RiotClientUx.exe", L"Chrome_WidgetWin_1", L"C:\\Riot Games\\Riot Client\\RiotClientUx.exe"));
    EXPECT_FALSE(WinUtils::isKnownGameProcessOrClass(
        L"wegame_helper.exe", L"", L"C:\\Tencent Games\\WeGame\\wegame_helper.exe"));

    EXPECT_EQ(WinUtils::classifyFullscreenScene(
        true, L"rail.exe", L"TXGuiFoundation", L"C:\\Program Files (x86)\\WeGame\\rail.exe"),
        FullscreenScene::Productivity);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(
        true, L"EpicGamesLauncher.exe", L"UnrealWindow",
        L"C:\\Program Files (x86)\\Epic Games\\Launcher\\Portal\\Binaries\\Win64\\EpicGamesLauncher.exe"),
        FullscreenScene::Productivity);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(
        true, L"RiotClientUx.exe", L"Chrome_WidgetWin_1",
        L"C:\\Riot Games\\Riot Client\\RiotClientUx.exe"),
        FullscreenScene::Productivity);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(
        true, L"wegame_helper.exe", L"", L"C:\\Tencent Games\\WeGame\\wegame_helper.exe"),
        FullscreenScene::Productivity);

    // 真实游戏本体全屏/静态识别必须精确命中 Game
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(
        L"League of Legends.exe", L"RiotWindowClass",
        L"D:\\WeGameApps\\英雄联盟\\Game\\League of Legends.exe"));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(
        L"eldenring.exe", L"ELDEN RING",
        L"D:\\SteamLibrary\\steamapps\\common\\EldenRing\\Game\\eldenring.exe"));
    EXPECT_TRUE(WinUtils::isKnownGameProcessOrClass(
        L"FortniteClient-Win64-Shipping.exe", L"UnrealWindow",
        L"D:\\Epic Games\\Fortnite\\FortniteGame\\Binaries\\Win64\\FortniteClient-Win64-Shipping.exe"));
    EXPECT_EQ(WinUtils::classifyFullscreenScene(
        true, L"League of Legends.exe", L"RiotWindowClass",
        L"D:\\WeGameApps\\英雄联盟\\Game\\League of Legends.exe"),
        FullscreenScene::Game);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(
        true, L"eldenring.exe", L"ELDEN RING",
        L"D:\\SteamLibrary\\steamapps\\common\\EldenRing\\Game\\eldenring.exe"),
        FullscreenScene::Game);
    EXPECT_EQ(WinUtils::classifyFullscreenScene(
        true, L"FortniteClient-Win64-Shipping.exe", L"UnrealWindow",
        L"D:\\Epic Games\\Fortnite\\FortniteGame\\Binaries\\Win64\\FortniteClient-Win64-Shipping.exe"),
        FullscreenScene::Game);
}

TEST(WinUtilsTest, Issue415FullscreenSceneDiagnosticsAndObservableReasons) {
    using tools3000::core::FullscreenScene;
    using tools3000::core::FullscreenSuspendScope;
    using tools3000::core::HotkeyManager;
    using tools3000::core::WinUtils;

    // 1. 显式游戏进程诊断 + 路径脱敏（processName 仅保留文件名，严禁泄漏完整目录路径）
    const auto explicitGame = WinUtils::diagnoseFullscreenScene(
        true, L"", L"RiotWindowClass",
        L"D:\\WeGameApps\\英雄联盟\\Game\\League of Legends.exe");
    EXPECT_EQ(explicitGame.scene, FullscreenScene::Game);
    EXPECT_TRUE(explicitGame.isFullscreen);
    EXPECT_STREQ(explicitGame.reason, "explicit_game_proc");
    EXPECT_EQ(explicitGame.processName, "League of Legends.exe");
    EXPECT_EQ(explicitGame.className, "RiotWindowClass");
    EXPECT_EQ(explicitGame.processName.find('\\'), std::string::npos);

    // 2. 严格游戏库目录诊断（未知进程名位于 Steam 游戏库下）
    const auto libraryGame = WinUtils::diagnoseFullscreenScene(
        true, L"NewIndieTitle.exe", L"CustomWnd",
        L"D:\\SteamLibrary\\steamapps\\common\\NewIndieTitle\\NewIndieTitle.exe");
    EXPECT_EQ(libraryGame.scene, FullscreenScene::Game);
    EXPECT_STREQ(libraryGame.reason, "game_library_path");
    EXPECT_EQ(libraryGame.processName, "NewIndieTitle.exe");

    // 3. 游戏引擎窗口类名诊断
    const auto engineClassGame = WinUtils::diagnoseFullscreenScene(
        true, L"CustomGame.exe", L"UnityWndClass", L"E:\\Portable\\CustomGame.exe");
    EXPECT_EQ(engineClassGame.scene, FullscreenScene::Game);
    EXPECT_STREQ(engineClassGame.reason, "game_window_class");

    // 4. WeGame / 平台启动器放行原因可观测性（显式进程 vs 未知目录组件）
    const auto wegameRail = WinUtils::diagnoseFullscreenScene(
        true, L"rail.exe", L"TXGuiFoundation", L"C:\\Program Files (x86)\\WeGame\\rail.exe");
    EXPECT_EQ(wegameRail.scene, FullscreenScene::Productivity);
    EXPECT_STREQ(wegameRail.reason, "launcher_or_utility");
    EXPECT_EQ(wegameRail.processName, "rail.exe");

    const auto unknownWeGamePlugin = WinUtils::diagnoseFullscreenScene(
        true, L"wegame_future_ad.exe", L"TXGuiFoundation",
        L"C:\\Program Files (x86)\\WeGame\\wegame_future_ad.exe");
    EXPECT_EQ(unknownWeGamePlugin.scene, FullscreenScene::Productivity);
    EXPECT_STREQ(unknownWeGamePlugin.reason, "launcher_directory");

    // 5. 浏览器 / PPT / 非全屏原因准确区分
    const auto browserDiag = WinUtils::diagnoseFullscreenScene(
        true, L"chrome.exe", L"Chrome_WidgetWin_1", L"C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe");
    EXPECT_EQ(browserDiag.scene, FullscreenScene::MediaOrBrowser);
    EXPECT_STREQ(browserDiag.reason, "web_browser");

    const auto pptDiag = WinUtils::diagnoseFullscreenScene(true, L"POWERPNT.EXE", L"screenClass", L"");
    EXPECT_EQ(pptDiag.scene, FullscreenScene::Presentation);
    EXPECT_STREQ(pptDiag.reason, "presentation");

    const auto nonFsDiag = WinUtils::diagnoseFullscreenScene(false, L"dota2.exe", L"SDL_app", L"");
    EXPECT_EQ(nonFsDiag.scene, FullscreenScene::None);
    EXPECT_FALSE(nonFsDiag.isFullscreen);
    EXPECT_STREQ(nonFsDiag.reason, "not_fullscreen");

    // 6. 枚举可读序列化标签校验
    EXPECT_STREQ(WinUtils::fullscreenSceneToString(FullscreenScene::None), "None");
    EXPECT_STREQ(WinUtils::fullscreenSceneToString(FullscreenScene::Productivity), "Productivity");
    EXPECT_STREQ(WinUtils::fullscreenSceneToString(FullscreenScene::MediaOrBrowser), "MediaOrBrowser");
    EXPECT_STREQ(WinUtils::fullscreenSceneToString(FullscreenScene::Game), "Game");
    EXPECT_STREQ(WinUtils::fullscreenSceneToString(FullscreenScene::Presentation), "Presentation");

    EXPECT_STREQ(HotkeyManager::fullscreenSuspendScopeToString(FullscreenSuspendScope::None), "None");
    EXPECT_STREQ(HotkeyManager::fullscreenSuspendScopeToString(FullscreenSuspendScope::BareSingleKeysOnly), "BareSingleKeysOnly");
    EXPECT_STREQ(HotkeyManager::fullscreenSuspendScopeToString(FullscreenSuspendScope::SmartFullscreen), "SmartFullscreen");
    EXPECT_STREQ(HotkeyManager::fullscreenSuspendScopeToString(FullscreenSuspendScope::StrictAll), "StrictAll");
}

TEST(WinUtilsTest, Issue415WindowSceneDiagnosticsCacheAndRealWindowInspection) {
    using tools3000::core::FullscreenScene;
    using tools3000::core::WinUtils;

    WNDCLASSEXW wcex{sizeof(WNDCLASSEXW)};
    wcex.lpfnWndProc = DefWindowProcW;
    wcex.hInstance = GetModuleHandleW(nullptr);
    wcex.lpszClassName = L"UnityWndClass";
    const bool registeredClass = (RegisterClassExW(&wcex) != 0);

    HWND hwnd = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, L"UnityWndClass", L"WindowedUnityDiagTest", WS_POPUP,
        40, 40, 720, 520, nullptr, nullptr, wcex.hInstance, nullptr);
    ASSERT_NE(hwnd, nullptr);

    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    const auto diag = WinUtils::diagnoseWindowScene(hwnd);
    EXPECT_EQ(diag.scene, FullscreenScene::Game);
    EXPECT_FALSE(diag.isFullscreen);
    EXPECT_STREQ(diag.reason, "game_window_class");
    EXPECT_EQ(diag.className, "UnityWndClass");
    EXPECT_FALSE(diag.processName.empty());
    EXPECT_EQ(diag.processName.find('\\'), std::string::npos);

    const auto cached = WinUtils::getLastWindowSceneDiagnostics(hwnd, 5000);
    EXPECT_EQ(cached.scene, FullscreenScene::Game);
    EXPECT_STREQ(cached.reason, "game_window_class");
    EXPECT_EQ(cached.className, "UnityWndClass");

    // 不匹配的句柄不得串用其他窗口的诊断快照
    const auto mismatched = WinUtils::getLastWindowSceneDiagnostics(reinterpret_cast<HWND>(static_cast<uintptr_t>(0x1234)), 5000);
    EXPECT_EQ(mismatched.scene, FullscreenScene::None);
    EXPECT_STREQ(mismatched.reason, "none");

    DestroyWindow(hwnd);
    if (registeredClass) {
        UnregisterClassW(wcex.lpszClassName, wcex.hInstance);
    }
}

namespace {

bool createRealWindowsShortcutForTest(const std::filesystem::path& lnkPath,
                                      const std::wstring& targetPath,
                                      const std::wstring& arguments = L"") {
    const HRESULT comHr = CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    const bool needUninit = (comHr == S_OK || comHr == S_FALSE);
    bool ok = false;
    {
        IShellLinkW* psl = nullptr;
        if (SUCCEEDED(CoCreateInstance(CLSID_ShellLink, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&psl))) && psl) {
            if (SUCCEEDED(psl->SetPath(targetPath.c_str()))) {
                if (!arguments.empty()) {
                    psl->SetArguments(arguments.c_str());
                }
                IPersistFile* ppf = nullptr;
                if (SUCCEEDED(psl->QueryInterface(IID_PPV_ARGS(&ppf))) && ppf) {
                    ok = SUCCEEDED(ppf->Save(lnkPath.wstring().c_str(), TRUE));
                    ppf->Release();
                }
            }
            psl->Release();
        }
    }
    if (needUninit) {
        CoUninitialize();
    }
    return ok;
}

}  // namespace

TEST(WinUtilsShellLnkTest, ResolvesLocalDirectoryShortcutWithoutArgsAndRejectsInvalidCases) {
    using tools3000::core::WinUtils;

    std::error_code ec;
    const auto tempRoot = std::filesystem::temp_directory_path(ec) /
                          (L"Tools3000_LnkParserTest_" + std::to_wstring(GetCurrentProcessId()));
    std::filesystem::remove_all(tempRoot, ec);
    ec.clear();

    const auto targetDir = tempRoot / L"Chosen";
    const auto unicodeDir = tempRoot / L"项目目录_中文测试";
    const auto targetFile = tempRoot / L"readme.txt";
    ASSERT_TRUE(std::filesystem::create_directories(targetDir, ec));
    ASSERT_TRUE(std::filesystem::create_directories(unicodeDir, ec));
    {
        std::ofstream ofs(targetFile, std::ios::binary);
        ofs << "hello tools3000";
    }

    const auto dirLnk = tempRoot / L"Chosen.lnk";
    const auto unicodeDirLnk = tempRoot / L"中文快捷方式.lnk";
    const auto dirWithArgsLnk = tempRoot / L"ChosenWithArgs.lnk";
    const auto fileLnk = tempRoot / L"Readme.lnk";
    const auto missingTargetDir = tempRoot / L"DeletedFolder";
    ASSERT_TRUE(std::filesystem::create_directories(missingTargetDir, ec));
    const auto brokenTargetLnk = tempRoot / L"BrokenTarget.lnk";
    const auto corruptLnk = tempRoot / L"Corrupt.lnk";
    const auto truncatedLnk = tempRoot / L"Truncated.lnk";
    const auto notALnk = tempRoot / L"Plain.txt";

    ASSERT_TRUE(createRealWindowsShortcutForTest(dirLnk, targetDir.wstring()));
    ASSERT_TRUE(createRealWindowsShortcutForTest(unicodeDirLnk, unicodeDir.wstring()));
    ASSERT_TRUE(createRealWindowsShortcutForTest(dirWithArgsLnk, targetDir.wstring(), L"--flag 123"));
    ASSERT_TRUE(createRealWindowsShortcutForTest(fileLnk, targetFile.wstring()));
    ASSERT_TRUE(createRealWindowsShortcutForTest(brokenTargetLnk, missingTargetDir.wstring()));
    std::filesystem::remove_all(missingTargetDir, ec);
    ec.clear();

    {
        std::ofstream ofs(corruptLnk, std::ios::binary);
        const std::string garbage(128, 'X');
        ofs.write(garbage.data(), static_cast<std::streamsize>(garbage.size()));
    }
    {
        std::ofstream ofs(truncatedLnk, std::ios::binary);
        const uint32_t magic = 0x0000004Cu;
        ofs.write(reinterpret_cast<const char*>(&magic), sizeof(magic));
    }
    {
        std::ofstream ofs(notALnk, std::ios::binary);
        ofs << "not a shortcut";
    }

    // 展开 Windows 8.3 短路径（如 GitHub Actions Runner 上 %TEMP% 为 C:\Users\RUNNER~1\...，
    // 而 IShellLinkW::Save 持久化为规范长路径 C:\Users\runneradmin\...），双轨校验规范路径与文件实体等价
    auto canonicalPathW = [](const std::filesystem::path& p) -> std::wstring {
        std::error_code canEc;
        const auto canon = std::filesystem::canonical(p, canEc);
        return (!canEc && !canon.empty()) ? canon.wstring() : p.wstring();
    };

    // 1. 合法无参本地目录快捷方式（ASCII 路径）：精准解析并毫秒返回
    std::wstring resolved;
    const auto t0 = std::chrono::steady_clock::now();
    EXPECT_TRUE(WinUtils::tryResolveLocalLnkDirectoryTarget(dirLnk.wstring(), resolved));
    const auto elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::steady_clock::now() - t0).count();
    EXPECT_LT(elapsedMs, 50);
    ec.clear();
    EXPECT_TRUE(std::filesystem::equivalent(std::filesystem::path(resolved), targetDir, ec))
        << "Expected: " << WinUtils::wstringToUtf8(targetDir.wstring())
        << ", Actual: " << WinUtils::wstringToUtf8(resolved);
    EXPECT_EQ(_wcsicmp(canonicalPathW(resolved).c_str(), canonicalPathW(targetDir).c_str()), 0)
        << "Expected: " << WinUtils::wstringToUtf8(canonicalPathW(targetDir))
        << ", Actual: " << WinUtils::wstringToUtf8(canonicalPathW(resolved));

    // 2. 合法无参本地目录快捷方式（Unicode 中文路径）：精准解析
    resolved.clear();
    EXPECT_TRUE(WinUtils::tryResolveLocalLnkDirectoryTarget(unicodeDirLnk.wstring(), resolved));
    ec.clear();
    EXPECT_TRUE(std::filesystem::equivalent(std::filesystem::path(resolved), unicodeDir, ec))
        << "Expected: " << WinUtils::wstringToUtf8(unicodeDir.wstring())
        << ", Actual: " << WinUtils::wstringToUtf8(resolved);
    EXPECT_EQ(_wcsicmp(canonicalPathW(resolved).c_str(), canonicalPathW(unicodeDir).c_str()), 0)
        << "Expected: " << WinUtils::wstringToUtf8(canonicalPathW(unicodeDir))
        << ", Actual: " << WinUtils::wstringToUtf8(canonicalPathW(resolved));

    // 3. 带命令行参数的目录快捷方式必须拒绝（保留给原程序逻辑）
    resolved = L"should_be_cleared";
    EXPECT_FALSE(WinUtils::tryResolveLocalLnkDirectoryTarget(dirWithArgsLnk.wstring(), resolved));
    EXPECT_TRUE(resolved.empty());

    // 4. 指向普通文件的快捷方式必须拒绝
    EXPECT_FALSE(WinUtils::tryResolveLocalLnkDirectoryTarget(fileLnk.wstring(), resolved));
    EXPECT_TRUE(resolved.empty());

    // 5. 指向已删除目录的断链快捷方式必须拒绝
    EXPECT_FALSE(WinUtils::tryResolveLocalLnkDirectoryTarget(brokenTargetLnk.wstring(), resolved));
    EXPECT_TRUE(resolved.empty());

    // 6. 损坏文件、截断文件、非 .lnk 文件、不存在文件一律零崩溃安全返回 false
    EXPECT_FALSE(WinUtils::tryResolveLocalLnkDirectoryTarget(corruptLnk.wstring(), resolved));
    EXPECT_FALSE(WinUtils::tryResolveLocalLnkDirectoryTarget(truncatedLnk.wstring(), resolved));
    EXPECT_FALSE(WinUtils::tryResolveLocalLnkDirectoryTarget(notALnk.wstring(), resolved));
    EXPECT_FALSE(WinUtils::tryResolveLocalLnkDirectoryTarget((tempRoot / L"Missing.lnk").wstring(), resolved));
    EXPECT_FALSE(WinUtils::tryResolveLocalLnkDirectoryTarget(L"", resolved));

    std::filesystem::remove_all(tempRoot, ec);
}

// ─────────────────────────────────────────────────────────────────────────────
// Issue #475 方案 B: 允许纯 Shift+单键经 DangerousCommon 二次确认强制绑定、
// 底层 KeyboardHook 原子截获与重启配置持久化重载闭环回归测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(HotkeyShiftSingleKeyPolicyTest, Issue475SafetyMatrixRebindPersistenceReloadAndHookDispatch) {
    using namespace tools3000::core;

    // 1. 分级边界 SSOT 校验
    // 1a. 安全单键（含 Insert / NumLock / F1~F24 / PrintScreen / Pause / ScrollLock / 媒体键）始终 Safe
    for (const char* safeSolo : {"F1", "F24", "PrintScreen", "Pause", "ScrollLock", "Insert", "NumLock", "VolumeMute", "MediaPlayPause"}) {
        const auto def = HotkeyDef::fromString(safeSolo);
        ASSERT_TRUE(def.has_value()) << safeSolo;
        EXPECT_EQ(def->safetyLevel(), HotkeySafetyLevel::Safe) << safeSolo;
        EXPECT_TRUE(def->isSafe(false)) << safeSolo;
        EXPECT_TRUE(def->isPermittedByPolicy(false)) << safeSolo;
    }

    // 1b. 纯 Shift + 字母/数字/空格/OEM 标点：归类 DangerousCommon；默认拒绝，二次确认 (allowDangerousCommon=true) 放行
    for (const char* shiftChord : {"Shift+V", "Shift+Space", "Shift+1", "Shift+;", "Shift+/", "Shift+[", "LShift+V"}) {
        const auto def = HotkeyDef::fromString(shiftChord);
        ASSERT_TRUE(def.has_value()) << shiftChord;
        EXPECT_EQ(def->safetyLevel(), HotkeySafetyLevel::DangerousCommon) << shiftChord;
        EXPECT_FALSE(def->isSafe()) << shiftChord;
        EXPECT_FALSE(def->isSafe(false)) << shiftChord;
        EXPECT_TRUE(def->isSafe(true)) << shiftChord;
        EXPECT_FALSE(def->isPermittedByPolicy(false)) << shiftChord;
        EXPECT_TRUE(def->isPermittedByPolicy(true)) << shiftChord;
        EXPECT_FALSE(HotkeyManager::canFallbackToHook(*def, false)) << shiftChord;
        EXPECT_TRUE(HotkeyManager::canFallbackToHook(*def, true)) << shiftChord;
    }

    // 1c. 裸单字母/数字/空格/标点/编辑键：即使 allowDangerousCommon=true 依然绝对禁止（严防锁死键盘）
    for (const char* bareForbidden : {"V", "A", "0", "9", "Space", ";", "`", "[", "Enter", "Tab", "Backspace"}) {
        const auto def = HotkeyDef::fromString(bareForbidden);
        ASSERT_TRUE(def.has_value()) << bareForbidden;
        EXPECT_FALSE(def->isSafe(false)) << bareForbidden;
        EXPECT_FALSE(def->isSafe(true)) << bareForbidden;
        EXPECT_FALSE(def->isPermittedByPolicy(false)) << bareForbidden;
        EXPECT_FALSE(def->isPermittedByPolicy(true)) << bareForbidden;
        EXPECT_FALSE(HotkeyManager::canFallbackToHook(*def, true)) << bareForbidden;
    }

    // 1d. HardBlocked 系统保留键即使 allowDangerousCommon=true 仍绝对禁止
    for (const char* hardBlocked : {"Win+L", "Ctrl+Alt+Delete", "Alt+Tab", "Ctrl+Shift+Esc", "Alt+F4"}) {
        const auto def = HotkeyDef::fromString(hardBlocked);
        ASSERT_TRUE(def.has_value()) << hardBlocked;
        EXPECT_EQ(def->safetyLevel(), HotkeySafetyLevel::HardBlocked) << hardBlocked;
        EXPECT_FALSE(def->isPermittedByPolicy(true)) << hardBlocked;
    }

    // 2. MessageBridge hotkey.rebind + HotkeyManager 重启持久化重载 + KeyboardHook 截获闭环
    const auto tempCfgDir = std::filesystem::temp_directory_path() /
        (L"tools3000_issue475_shift_hotkey_" + std::to_wstring(GetCurrentProcessId()) +
         L"_" + std::to_wstring(GetTickCount64()));
    std::error_code ec;
    std::filesystem::create_directories(tempCfgDir, ec);

    HWND msgHwnd = CreateWindowExW(
        0, L"STATIC", L"T3kIssue475ShiftTestWnd", 0, 0, 0, 0, 0,
        HWND_MESSAGE, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(msgHwnd, nullptr);

    wchar_t prevInjectEnv[32]{};
    const bool hadPrevInjectEnv =
        (GetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", prevInjectEnv,
                                 static_cast<DWORD>(std::size(prevInjectEnv))) > 0);
    SetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", L"1");

    struct TestGuard {
        HWND hwnd = nullptr;
        std::filesystem::path dir;
        bool hadEnv = false;
        std::wstring oldEnv;
        ~TestGuard() {
            HotkeyManager::instance().shutdown();
            KeyboardHook::instance().clearCallbacks();
            KeyboardHook::instance().resetPhysicalModifierStateForTesting();
            KeyboardHook::instance().uninstall();
            MainThreadDispatcher::instance().shutdown();
            MessageBridge::instance().clearHandlers();
            ConfigManager::instance().shutdown();
            if (hadEnv) {
                SetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", oldEnv.c_str());
            } else {
                SetEnvironmentVariableW(L"TOOLS3000_ALLOW_INJECTED_KEYBOARD", nullptr);
            }
            if (hwnd && IsWindow(hwnd)) {
                DestroyWindow(hwnd);
            }
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{msgHwnd, tempCfgDir, hadPrevInjectEnv, prevInjectEnv};

    ASSERT_TRUE(ConfigManager::instance().initialize(tempCfgDir, "config.json"));
    MainThreadDispatcher::instance().initialize(msgHwnd);
    auto& hm = HotkeyManager::instance();
    hm.initialize(msgHwnd);
    auto& bridge = MessageBridge::instance();
    bridge.registerBuiltinHandlers();

    const std::string hkPrimary = "__Issue475ShiftPrimary";
    const std::string hkSecondary = "__Issue475ShiftSecondary";
    std::atomic<int> triggerCount{0};
    ASSERT_TRUE(hm.registerHotkey(hkPrimary, HotkeyDef{}, [&]() {
        triggerCount.fetch_add(1, std::memory_order_relaxed);
    }));
    ASSERT_TRUE(hm.registerHotkey(hkSecondary, HotkeyDef{}, []() {}));

    auto callRebind = [&](const nlohmann::json& params) {
        return bridge.invokeHandler("hotkey.rebind", params);
    };

    // 2a. 裸单字母 "V" 无论 allowDangerousCommon 真假均严词拒绝，绝不返回 dangerousCommon=true
    const auto bareRejectFalse = callRebind({{"name", hkPrimary}, {"hotkey", "V"}, {"allowDangerousCommon", false}});
    EXPECT_FALSE(bareRejectFalse.value("success", true));
    EXPECT_EQ(bareRejectFalse.value("conflictType", ""), "unsafe");
    EXPECT_FALSE(bareRejectFalse.value("dangerousCommon", false));

    const auto bareRejectTrue = callRebind({{"name", hkPrimary}, {"hotkey", "V"}, {"allowDangerousCommon", true}});
    EXPECT_FALSE(bareRejectTrue.value("success", true));
    EXPECT_EQ(bareRejectTrue.value("conflictType", ""), "unsafe");
    EXPECT_FALSE(bareRejectTrue.value("dangerousCommon", false));

    // 2b. "Shift+V" 未二次确认时返回 dangerousCommon=true + dangerous_common_hotkey 触发前端确认弹窗
    const auto shiftNeedConfirm = callRebind({{"name", hkPrimary}, {"hotkey", "Shift+V"}, {"allowDangerousCommon", false}});
    EXPECT_FALSE(shiftNeedConfirm.value("success", true));
    EXPECT_EQ(shiftNeedConfirm.value("error", ""), "dangerous_common_hotkey");
    EXPECT_EQ(shiftNeedConfirm.value("safetyLevel", ""), "dangerous_common");
    EXPECT_TRUE(shiftNeedConfirm.value("dangerousCommon", false));

    // 2c. "Shift+V" 二次确认 (allowDangerousCommon=true) 后成功注册并走底层钩子接管 + 持久化落盘
    const auto shiftConfirmed = callRebind({{"name", hkPrimary}, {"hotkey", "Shift+V"}, {"allowDangerousCommon", true}});
    ASSERT_TRUE(shiftConfirmed.value("success", false)) << shiftConfirmed.dump();
    EXPECT_EQ(shiftConfirmed.value("shortcut", ""), "Shift+V");
    const auto boundDef = hm.getHotkeyDef(hkPrimary);
    ASSERT_TRUE(boundDef.has_value());
    EXPECT_EQ(boundDef->toString(), "Shift+V");
    EXPECT_EQ(ConfigManager::instance().get<std::string>("/hotkeys/" + hkPrimary, ""), "Shift+V");
    const auto confirmedMap = ConfigManager::instance().get<nlohmann::json>(
        "/hotkeys/confirmedDangerousCommon", nlohmann::json::object());
    EXPECT_EQ(confirmedMap.value(hkPrimary, ""), "Shift+V");

    // 2d. 内部冲突校验对已绑定的 Shift+V 同样严密生效
    const auto shiftDup = callRebind({{"name", hkSecondary}, {"hotkey", "Shift+V"}, {"allowDangerousCommon", true}});
    EXPECT_FALSE(shiftDup.value("success", true));
    EXPECT_EQ(shiftDup.value("conflictType", ""), "internal");

    // 3. 模拟重启后从 config.json 重载：标准 3 参 registerHotkey（不传 allowDangerousCommon）必须保留并生效！
    hm.shutdown();
    hm.initialize(msgHwnd);
    const auto shiftVDef = HotkeyDef::fromString("Shift+V");
    ASSERT_TRUE(shiftVDef.has_value());
    EXPECT_TRUE(hm.registerHotkey(hkPrimary, *shiftVDef, [&]() {
        triggerCount.fetch_add(1, std::memory_order_relaxed);
    }));
    bool reloadedWithHook = false;
    for (const auto& entry : hm.getAllHotkeys()) {
        if (entry.name == hkPrimary) {
            EXPECT_TRUE(entry.registered);
            EXPECT_TRUE(entry.useHook);
            EXPECT_EQ(entry.def.toString(), "Shift+V");
            reloadedWithHook = true;
        }
    }
    EXPECT_TRUE(reloadedWithHook);

    // 未经确认的陌生名称直接 3 参注册 Shift+V 依然严格拒绝；裸单键 V 即使写入配置也严格拒绝
    EXPECT_FALSE(hm.registerHotkey("__Issue475UnconfirmedShift", *shiftVDef, []() {}));
    ConfigManager::instance().set("/hotkeys/__Issue475ForgedBare", "V");
    EXPECT_FALSE(hm.registerHotkey("__Issue475ForgedBare", *HotkeyDef::fromString("V"), []() {}, false, true));

    // 4. KeyboardHook 底层精准截获验证：
    //    - Shift+V 触发回调且不卡 Shift；
    //    - 单独按 V（小写打字）与 Ctrl+Shift+V（纯文本粘贴）绝不误触发！
    auto& kh = KeyboardHook::instance();
    kh.resetPhysicalModifierStateForTesting();
    auto pumpMsgs = []() {
        MSG m{};
        while (PeekMessageW(&m, nullptr, 0, 0, PM_REMOVE)) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        MainThreadDispatcher::instance().drain();
    };

    ASSERT_TRUE(kh.injectTestKeyEvent(VK_LSHIFT, 0x2A, false));
    ASSERT_TRUE(kh.injectTestKeyEvent('V', 0x2F, false));
    ASSERT_TRUE(kh.injectTestKeyEvent('V', 0x2F, false)); // 长按连击只触发一次
    ASSERT_TRUE(kh.injectTestKeyEvent('V', 0x2F, true));
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_LSHIFT, 0x2A, true));
    pumpMsgs();
    EXPECT_EQ(triggerCount.load(), 1);
    EXPECT_EQ(kh.physicalModifierBitsForTesting(), 0u); // Shift 修饰键绝不卡滞

    // 单按 V 与 Ctrl+Shift+V 均不触发 Shift+V
    ASSERT_TRUE(kh.injectTestKeyEvent('V', 0x2F, false));
    ASSERT_TRUE(kh.injectTestKeyEvent('V', 0x2F, true));
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_LCONTROL, 0x1D, false));
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_LSHIFT, 0x2A, false));
    ASSERT_TRUE(kh.injectTestKeyEvent('V', 0x2F, false));
    ASSERT_TRUE(kh.injectTestKeyEvent('V', 0x2F, true));
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_LSHIFT, 0x2A, true));
    ASSERT_TRUE(kh.injectTestKeyEvent(VK_LCONTROL, 0x1D, true));
    pumpMsgs();
    EXPECT_EQ(triggerCount.load(), 1);

    // 5. 清空热键后自动清理 confirmedDangerousCommon 持久化记录
    const auto clearedResp = callRebind({{"name", hkPrimary}, {"hotkey", ""}});
    ASSERT_TRUE(clearedResp.value("success", false));
    const auto afterClearMap = ConfigManager::instance().get<nlohmann::json>(
        "/hotkeys/confirmedDangerousCommon", nlohmann::json::object());
    EXPECT_FALSE(afterClearMap.contains(hkPrimary));
}

// ─────────────────────────────────────────────────────────────────────────────
// SharedGpuContext 防回退回归测试：
//   验证进程级共享 ID2D1Factory1 / D3D11/D2D1 设备复用指针一致性，
//   杜绝反复 D2D1CreateFactory 导致的 Win11 WDDM 匿名 Event 句柄线性泄漏
// ─────────────────────────────────────────────────────────────────────────────

TEST(SharedGpuContextTest, SharedD2DFactoryReuseAndZeroHandleGrowth) {
    namespace gpu = tools3000::core::gpu;

    // 预热 2 轮，让系统首次懒加载 DLL 与显卡驱动句柄池稳定
    Microsoft::WRL::ComPtr<ID2D1Factory1> firstFac;
    ASSERT_HRESULT_SUCCEEDED(gpu::acquireSharedD2DFactory(firstFac.GetAddressOf()));
    ASSERT_NE(firstFac.Get(), nullptr);

    ID2D1Factory1* const canonicalPtr = firstFac.Get();
    firstFac.Reset();

    Microsoft::WRL::ComPtr<ID2D1Factory> legacyFac;
    ASSERT_HRESULT_SUCCEEDED(gpu::acquireSharedD2DFactory(legacyFac.GetAddressOf()));
    ASSERT_NE(legacyFac.Get(), nullptr);
    EXPECT_EQ(static_cast<ID2D1Factory*>(canonicalPtr), legacyFac.Get());
    legacyFac.Reset();

    DWORD handlesBefore = 0;
    ASSERT_TRUE(GetProcessHandleCount(GetCurrentProcess(), &handlesBefore));

    for (int i = 0; i < 32; ++i) {
        Microsoft::WRL::ComPtr<ID2D1Factory1> fac1;
        ASSERT_HRESULT_SUCCEEDED(gpu::acquireSharedD2DFactory(fac1.GetAddressOf()));
        EXPECT_EQ(fac1.Get(), canonicalPtr);
        fac1.Reset();

        Microsoft::WRL::ComPtr<ID2D1Factory> fac0;
        ASSERT_HRESULT_SUCCEEDED(gpu::acquireSharedD2DFactory(fac0.GetAddressOf()));
        EXPECT_EQ(fac0.Get(), static_cast<ID2D1Factory*>(canonicalPtr));
        fac0.Reset();
    }

    DWORD handlesAfter = 0;
    ASSERT_TRUE(GetProcessHandleCount(GetCurrentProcess(), &handlesAfter));
    EXPECT_LE(static_cast<int>(handlesAfter) - static_cast<int>(handlesBefore), 2)
        << "Shared D2D factory repeated acquire/release leaked handles: before="
        << handlesBefore << ", after=" << handlesAfter;
}

TEST(SharedGpuContextTest, SharedD2DDeviceReuseAndColdTrimZeroHandleGrowth) {
    namespace gpu = tools3000::core::gpu;

    Microsoft::WRL::ComPtr<ID3D11Device> d3d0;
    Microsoft::WRL::ComPtr<ID3D11DeviceContext> ctx0;
    Microsoft::WRL::ComPtr<ID2D1Device> d2d0;
    Microsoft::WRL::ComPtr<IDXGIFactory2> dxgi0;
    const HRESULT hrInit = gpu::acquireSharedD2DDevice(
        d3d0.GetAddressOf(), ctx0.GetAddressOf(),
        d2d0.GetAddressOf(), dxgi0.GetAddressOf());
    if (FAILED(hrInit)) {
        GTEST_SKIP() << "Headless environment without D3D11/WARP device";
    }
    ID3D11Device* const canonicalD3d = d3d0.Get();
    ID2D1Device* const canonicalD2d = d2d0.Get();
    d3d0.Reset();
    ctx0.Reset();
    d2d0.Reset();
    dxgi0.Reset();
    gpu::trimSharedGpuDevice();

    DWORD handlesBefore = 0;
    ASSERT_TRUE(GetProcessHandleCount(GetCurrentProcess(), &handlesBefore));

    for (int i = 0; i < 12; ++i) {
        Microsoft::WRL::ComPtr<ID3D11Device> d3d;
        Microsoft::WRL::ComPtr<ID3D11DeviceContext> ctx;
        Microsoft::WRL::ComPtr<ID2D1Device> d2d;
        Microsoft::WRL::ComPtr<IDXGIFactory2> dxgi;
        ASSERT_HRESULT_SUCCEEDED(gpu::acquireSharedD2DDevice(
            d3d.GetAddressOf(), ctx.GetAddressOf(),
            d2d.GetAddressOf(), dxgi.GetAddressOf()));
        EXPECT_EQ(d3d.Get(), canonicalD3d);
        EXPECT_EQ(d2d.Get(), canonicalD2d);
        ASSERT_NE(ctx.Get(), nullptr);
        ASSERT_NE(dxgi.Get(), nullptr);
        dxgi.Reset();
        d2d.Reset();
        ctx.Reset();
        d3d.Reset();
        gpu::trimSharedGpuDevice();
    }

    DWORD handlesAfter = 0;
    ASSERT_TRUE(GetProcessHandleCount(GetCurrentProcess(), &handlesAfter));
    EXPECT_LE(static_cast<int>(handlesAfter) - static_cast<int>(handlesBefore), 2)
        << "Shared D3D11/D2D1 device reuse + trim leaked handles: before="
        << handlesBefore << ", after=" << handlesAfter;
}

TEST(SharedGpuContextTest, SharedDCompositionDeviceReuseAndInvalidateRebuild) {
    namespace gpu = tools3000::core::gpu;

    Microsoft::WRL::ComPtr<IDCompositionDevice> dcomp0;
    const HRESULT hr0 = gpu::acquireSharedDCompositionDevice(dcomp0.GetAddressOf());
    if (FAILED(hr0) || !dcomp0) {
        GTEST_SKIP() << "DirectComposition unavailable in this headless session";
    }
    const std::string adapterDesc = gpu::describeSharedGpuAdapter();
    EXPECT_FALSE(adapterDesc.empty());
    EXPECT_NE(adapterDesc, "uninitialized");

    IDCompositionDevice* const firstPtr = dcomp0.Get();
    dcomp0.Reset();

    DWORD handlesBefore = 0;
    ASSERT_TRUE(GetProcessHandleCount(GetCurrentProcess(), &handlesBefore));
    for (int i = 0; i < 12; ++i) {
        Microsoft::WRL::ComPtr<IDCompositionDevice> dc;
        ASSERT_HRESULT_SUCCEEDED(gpu::acquireSharedDCompositionDevice(dc.GetAddressOf()));
        EXPECT_EQ(dc.Get(), firstPtr);
        dc.Reset();
    }
    DWORD handlesAfter = 0;
    ASSERT_TRUE(GetProcessHandleCount(GetCurrentProcess(), &handlesAfter));
    EXPECT_LE(static_cast<int>(handlesAfter) - static_cast<int>(handlesBefore), 2)
        << "Shared IDCompositionDevice repeated acquire/release leaked handles: before="
        << handlesBefore << ", after=" << handlesAfter;

    // 模拟设备丢失/拓扑失效后 invalidateSharedD2DDevice 必须同步重置 dcomp 并成功重建
    gpu::invalidateSharedD2DDevice();
    Microsoft::WRL::ComPtr<IDCompositionDevice> dcompRebuilt;
    ASSERT_HRESULT_SUCCEEDED(gpu::acquireSharedDCompositionDevice(dcompRebuilt.GetAddressOf()));
    ASSERT_NE(dcompRebuilt.Get(), nullptr);
    dcompRebuilt.Reset();
    gpu::trimSharedGpuDevice();
}
