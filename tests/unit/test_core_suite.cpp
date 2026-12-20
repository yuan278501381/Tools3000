// ─────────────────────────────────────────────────────────────────────────────
// test_core_suite.cpp — Tools3000 Core 领域单元测试编译单元
// ─────────────────────────────────────────────────────────────────────────────

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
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
#include "core/utils/DiskAwareWarmupScheduler.h"
#include "core/utils/DragCursorUtils.h"
#include "core/utils/SystemResourceProfile.h"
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
#include "core/utils/WindowContextResolver.h"
#include "core/utils/ScreenWindowPicker.h"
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
#include "test_chinese_script_converter.inc"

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
