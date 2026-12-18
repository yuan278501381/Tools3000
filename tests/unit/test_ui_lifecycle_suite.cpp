// ─────────────────────────────────────────────────────────────────────────────
// test_ui_lifecycle_suite.cpp — UI 窗口生命周期、原生宿主与浮层领域单元测试编译单元
// ─────────────────────────────────────────────────────────────────────────────

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <windows.h>
#include <dwmapi.h>
#include <shellapi.h>

#include "ui/ToastStyle.h"
#include "ui/PasteQueueOverlay.h"
#include "ui/CinemaZoomEngine.h"
#include "ui/SpotlightOverlay.h"
#include "ui/ScreenAnnotatorTypes.h"
#include "ui/ScreenAnnotatorOverlay.h"
#include "ui/QuickLookNavigation.h"
#include "ui/QuickLookLayout.h"
#include "ui/QuickLookPreviewHost.h"
#include "ui/QuickTranslatePopupWindow.h"
#include "ui/QuickTranslateZhConvertHelper.h"
#include "ui/InPlaceTextReplacer.h"
#include "ui/NativeSuperPanelHost.h"
#include "ui/NativeUiHostClient.h"
#include "ui/UiEnginePolicy.h"
#include "ui/TodoReminderService.h"
#include "core/commands/ActionPipelineEngine.h"
#include "ui/KeyboardPipeline.h"
#include "ui/IClipboardPopupHost.h"
#include "ui/ClipboardPopupPolicy.h"
#include "ui/ClipboardUiFfi.h"
#include "clipboard/ClipboardManager.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "keyboard_remapper/KeyboardRemapper.h"
#include "tray/TrayIcon.h"
#include "keycast/KeycastStyle.h"
#include "keycast/KeycastOverlay.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/hotkey/MouseHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/ipc/WindowKitController.h"
#include "core/ipc/WindowKitController.h"
#include "core/ipc/FileInteractionHandlers.h"
#include "core/ipc/SystemInteractionHandlers.h"
#include "core/plugin/PluginManifest.h"
#include "core/plugin/PluginManager.h"
#include "core/translate/TranslationService.h"
#include "core/utils/TextFilePreviewDecoder.h"
#include "core/utils/OfficeAndPdfPreview.h"
#include "core/utils/DesignAndCadPreview.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/translate/TranslationService.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "core/utils/OutOfProcessFileDialog.h"
#include "core/utils/UiThreadJoin.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <filesystem>
#include <fstream>
#include <future>
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

#include "test_uia_helpers.h"
#include "test_ui_lifecycle.inc"
#include "test_screen_annotator.inc"
#include "test_zh_convert_ui.inc"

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
