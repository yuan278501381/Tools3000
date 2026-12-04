// ─────────────────────────────────────────────────────────────────────────────
// test_main.cpp — Tools3000 单元测试套件 (基于 Google Test / GMock 工业级测试架构)
//
// 覆盖核心纯业务逻辑、状态机、多格式解析器与高分屏适配:
//   • GestureRecognizer: 方向编码、转弯圆角平滑消抖 (Fillet Folding) 与孤立防抖
//   • ScopeRule: 进程与窗口类名精确/通配符匹配、正则元字符转义与 JSON 往返
//   • GestureProfile: 三态触发模式 (Default/Enabled/Disabled)、手势调序与前缀冲突检测
//   • HotkeyManager / ConfigManager / MessageBridge / EventBus / PerfMonitor
//   • PinyinEngine / SearchExpression (Everything 语法) / ContentSearchEngine
//   • DpiUtils / Lua 沙箱安全与权限持久化 / 截图、录屏与长截图 Smoke 测试
//
// 由 deploy.ps1 在 CMake 构建后统一执行，并通过 OpenCppCoverage 生成防回退覆盖率报告。
// ─────────────────────────────────────────────────────────────────────────────

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <psapi.h>
#include <sddl.h>
// WIN32_LEAN_AND_MEAN removes COM declarations from windows.h. UI Automation
// MIDL headers need them before their forward declarations.
#include <ole2.h>
#include <shlobj.h>
#include <shellapi.h>
#include <UIAutomation.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <audiopolicy.h>

#include "gesture/GestureRecognizer.h"
#include "gesture/GestureAction.h"
#include "gesture/GestureProfile.h"
#include "gesture/GestureInputPolicy.h"
#include "gesture/BuiltinCommands.h"
#include "gesture/MonitorBrightnessController.h"
#include "gesture/HotCornerEngine.h"
#include "gesture/ScopeRule.h"
#include "gesture/RadialMenuStyle.h"
#include "capture/ClipboardUtils.h"
#include "capture/CaptureBackend.h"
#include "capture/WgcWindowCaptureBackend.h"
#include "capture/RecordingEnvironmentGuard.h"
#include "capture/AudioCapture.h"
#include "capture/CursorOverlay.h"
#include "capture/ScreenRecorder.h"
#include "capture/RecordingIndicator.h"
#include "capture/FloatingGlassBar.h"
#include "capture/ScrollCapture.h"
#include "capture/ScrollCaptureStorage.h"
#include "capture/ShortcutHintOverlay.h"
#include "capture/ShortcutHintStyle.h"
#include "capture/CaptureVectorIcons.h"
#include "capture/BeautyShell.h"
#include "capture/MarkupEngine.h"
#include "capture/MarkupTransform2D.h"
#include "capture/MarkupInpaintPipeline.h"
#include "capture/TextReplaceEngine.h"
#include "core/utils/SystemResourceProfile.h"
#include "capture/MarkupBaseHelper.h"
#include "capture/CornerRadiusHelper.h"
#include "capture/HudAvoidanceEngine.h"
#include "capture/PinSpawnCalculator.h"
#include "capture/PinPasteCoordinator.h"
#include "capture/PinInputController.h"
#include "capture/PinZoomStage.h"
#include "capture/CaptureHistory.h"
#include "keycast/KeycastStyle.h"
#include "keycast/KeycastOverlay.h"
#include "ocr/OcrResultStyle.h"
#include "ocr/OcrResultWindow.h"
#include "ocr/OcrEngine.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/OcrWorkerClient.h"
#include "ocr/OcrTableReconstructor.h"
#include "capture/StudioExportWorker.h"
#include "capture/RecordEncodeWorker.h"
#include "common/AtomicFile.h"
#include "service/PipeClientAuth.h"
#include "service/ServiceLifecyclePolicy.h"
#include "service/ServiceMemoryPolicy.h"
#include "service/content/PdfExtractor.h"
#include "ui/ToastStyle.h"
#include "ui/PasteQueueOverlay.h"
#include "core/audio/AppVolumeController.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/utils/ActiveFolderDetector.h"
#include "core/utils/DragCursorUtils.h"
#include "text_expander/TextExpanderManager.h"
#include "ui/CinemaZoomEngine.h"
#include "ui/SpotlightOverlay.h"
#include "ui/SearchWindow.h"
#include "ui/WebViewOriginPolicy.h"
#include "ui/QuickLookNavigation.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "ui/WebViewSuspend.h"
#include "ui/KeyboardPipeline.h"
#include "service/PipeEndpoint.h"
#include "search/SearchPropertyExtractor.h"
#include "ui/WebViewWindowStyle.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureToolbarAccessibility.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureShortcutPolicy.h"
#include "capture/CaptureHudRimStyle.h"
#include "capture/CaptureHudPalette.h"
#include "core/accessibility/OverlayUiaProvider.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/HotkeyPolicy.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/mouse/MouseStreamCore.h"
#include "core/mouse/MouseViewportManager.h"
#include "core/mouse/MouseFeedbackOverlayBase.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/remote/RemoteMasterEngine.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "core/ipc/FileInteractionHandlers.h"
#include "core/ipc/SystemInteractionHandlers.h"
#include "core/ipc/AutoStartPolicy.h"
#include "core/plugin/PluginManifest.h"
#include "core/plugin/PluginManager.h"
#include "core/stats/PerformanceMonitor.h"
#include "core/stats/StatsManager.h"
#include "core/update/UpdateChecker.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/WinUtils.h"
#include "core/utils/FileManagerLauncher.h"
#include "core/utils/SessionIsolation.h"
#include "core/utils/TextFilePreviewDecoder.h"
#include "core/utils/OfficeAndPdfPreview.h"
#include "core/utils/DesignAndCadPreview.h"
#include <zlib.h>
#include "core/utils/TextFilePreviewDecoder.h"
#include "core/logger/Logger.h"
#include "core/logger/WideUniversalRotatingFileSink.h"
#include "core/i18n/UiI18n.h"
#include "core/utils/ElevationPolicy.h"
#include "core/utils/PathOperations.h"
#include "core/utils/ShellContextMenuService.h"
#include "core/utils/UiThreadJoin.h"
#include "core/utils/SpscRingBuffer.h"
#include "core/lua/LuaEngine.h"
#include "search/ServiceStartupPolicy.h"
#include "service/PinyinEngine.h"
#include "service/PipeProtocol.h"
#include "service/SearchCancellation.h"
#include "service/SearchExpression.h"
#include "service/SearchRequestLimits.h"
#include "service/content/ContentSearchEngine.h"
#include "service/content/PlainTextExtractor.h"
#include "service/content/ZipXmlExtractor.h"
#include "dialog/PathMemoryManager.h"
#include "dialog/ExplorerTracker.h"
#include "dialog/DialogNavigator.h" 
#include "service/content/PsdAiExtractor.h"
#include "service/content/DxfExtractor.h"
#include "service/MftParser.h"
#include "service/db/RunHistoryManager.h"
#include "service/db/SearchHistoryManager.h"
#include "service/db/DatabaseManager.h"

#include <windows.h>
#include <shellapi.h>

#include <chrono>
#include <algorithm>
#include <array>
#include <atomic>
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

extern "C" {
#include <libavformat/avformat.h>
}

#include "gesture/MouseHook.h"
#include "tray/TrayIcon.h"
#include "ui/TrayWindow.h"
#include "ui/SearchWindow.h"

namespace tools3000::ui {
TrayWindow& TrayWindow::instance() {
    static TrayWindow inst;
    static bool initialized = false;
    if (!initialized) {
        inst.m_webViewReady.store(true);
        initialized = true;
    }
    return inst;
}
void TrayWindow::preload(HINSTANCE) { m_webViewReady.store(true); }
bool TrayWindow::canUseWebViewMenu() const noexcept { return isWebViewReady(); }
void TrayWindow::show(HINSTANCE, int, int) { m_visible.store(true); }
void TrayWindow::setContentSize(int, int) {}
void TrayWindow::hide() { m_visible.store(false); }
bool TrayWindow::isVisible() const { return m_visible.load(); }
void TrayWindow::destroy() { m_visible.store(false); }
}

using namespace tools3000::gesture;

// ─────────────────────────────────────────────────────────────────────────────
// 模块化测试子集包含 (Modular Test Suites Inclusion)
// ─────────────────────────────────────────────────────────────────────────────
#include "test_gesture.inc"
#include "test_core.inc"
// Force recompilation of test_capture.inc and test_search.inc v10
#include "test_capture.inc"
#include "test_search.inc"
#include "test_ui_lifecycle.inc"
#include "test_dialog.inc"
#include "test_remote.inc"
#include "test_keycast_translator.inc"
#include "test_industry_preview.inc"
#include "test_live_ocr.inc"
#include "test_text_expander.inc"

TEST(UiThreadJoinTest, PumpsCrossThreadSentMessagesDuringShutdown) {
    HWND window = CreateWindowExW(
        0, L"STATIC", L"", WS_POPUP, 0, 0, 1, 1,
        nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
    ASSERT_NE(window, nullptr);

    std::atomic<bool> workerEntered{false};
    std::atomic<bool> sendCompleted{false};
    std::jthread worker([&](std::stop_token) {
        workerEntered.store(true, std::memory_order_release);
        SendMessageW(window, WM_NULL, 0, 0);
        sendCompleted.store(true, std::memory_order_release);
    });
    while (!workerEntered.load(std::memory_order_acquire)) {
        std::this_thread::yield();
    }

    tools3000::core::joinWorkerWhilePumpingSentMessages(worker);
    EXPECT_TRUE(sendCompleted.load(std::memory_order_acquire));
    DestroyWindow(window);
}

// ─────────────────────────────────────────────────────────────────────────────
// 单元测试主入口 (Google Test 初始化与执行，包含 BeautyShell 与录屏增强测试套件)
// ─────────────────────────────────────────────────────────────────────────────
int main(int argc, char** argv) {
    // 阻断任何测试派生的子进程（如 Shell 缩略图宿主或 Explorer 辅助进程）继承 CTest 匿名管道写端句柄，
    // 彻底根除 Tools3000Tests.exe 已 0 码退出后 CTest 仍阻塞等待管道 EOF 直至 1500s 超时的经典句柄泄漏陷阱
    if (HANDLE hOut = GetStdHandle(STD_OUTPUT_HANDLE); hOut && hOut != INVALID_HANDLE_VALUE) {
        SetHandleInformation(hOut, HANDLE_FLAG_INHERIT, 0);
    }
    if (HANDLE hErr = GetStdHandle(STD_ERROR_HANDLE); hErr && hErr != INVALID_HANDLE_VALUE) {
        SetHandleInformation(hErr, HANDLE_FLAG_INHERIT, 0);
    }

    // 注入测试模式环境变量，彻底熔断对宿主操作系统计划任务与自启动注册表的物理写入
    SetEnvironmentVariableW(L"TOOLS3000_TEST_MODE", L"1");
    _wputenv(L"TOOLS3000_TEST_MODE=1");

    ::testing::InitGoogleTest(&argc, argv);
    const int ret = RUN_ALL_TESTS();
    tools3000::capture::StudioPreviewWindow::instance().shutdown();
    tools3000::capture::RecordingIndicator::instance().shutdown();
    tools3000::ocr::OcrEngine::instance().shutdown();
    std::fflush(stdout);
    std::fflush(stderr);
    // 规避 Intel Iris Xe 用户态显卡驱动 (igd10um64xe.dll) 在混合 D3D11/Direct2D/DirectML 测试后
    // 于 ExitProcess -> DLL_PROCESS_DETACH 阶段等待已终止驱动辅助线程导致的永久自旋锁死
    TerminateProcess(GetCurrentProcess(), static_cast<UINT>(ret));
    return ret;
}
