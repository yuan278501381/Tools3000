// ─────────────────────────────────────────────────────────────────────────────
// test_capture_suite.cpp — 截图、贴图、标注、长截图与录屏演播室领域单元测试
// ─────────────────────────────────────────────────────────────────────────────

#include "test_harness_hooks.h"

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <windows.h>
#include <ole2.h>
#include <shlobj.h>
#include <shellapi.h>
#include <UIAutomation.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <audiopolicy.h>
#include <zlib.h>
#include <opencv2/objdetect.hpp>

extern "C" {
#include <libavformat/avformat.h>
}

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
#include "capture/MarkupBaseHelper.h"
#include "capture/CornerRadiusHelper.h"
#include "capture/HudAvoidanceEngine.h"
#include "capture/CaptureOverlayFocusPolicy.h"
#include "capture/PinFoldThumbnailPolicy.h"
#include "capture/PinFileNamingPolicy.h"
#include "capture/PinSpawnCalculator.h"
#include "capture/PinPasteCoordinator.h"
#include "capture/PinInputController.h"
#include "capture/PinAlphaUtils.h"
#include "capture/PinZoomStage.h"
#include "capture/CaptureHistory.h"
#include "capture/StudioExportWorker.h"
#include "capture/RecordEncodeWorker.h"
#include "capture/StudioPreviewWindow.h"
#include "capture/CaptureToolbarLayout.h"
#include "capture/CaptureDropdownMenu.h"
#include "capture/CaptureToolbarAccessibility.h"
#include "capture/CaptureInteractionPolicy.h"
#include "capture/CaptureShortcutPolicy.h"
#include "capture/PinZoomPolicy.h"
#include "capture/CaptureHudRimStyle.h"
#include "capture/CaptureHudPalette.h"
#include "ocr/OcrResultStyle.h"
#include "ocr/OcrResultWindow.h"
#include "ocr/OcrEngine.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/OcrWorkerClient.h"
#include "ocr/OcrTableReconstructor.h"
#include "core/accessibility/OverlayUiaProvider.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/HotkeyPolicy.h"
#include "core/ipc/MessageBridge.h"
#include "core/plugin/PluginManifest.h"
#include "core/plugin/PluginManager.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/DWriteLayoutUtils.h"
#include "core/utils/ThemeUtils.h"
#include "core/utils/WinUtils.h"
#include "core/utils/SystemResourceProfile.h"
#include "core/utils/DragCursorUtils.h"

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

namespace {
void shutdownCaptureSingletons() {
    tools3000::capture::StudioPreviewWindow::instance().shutdown();
    tools3000::capture::RecordingIndicator::instance().shutdown();
    tools3000::ocr::OcrEngine::instance().shutdown();
}

const tools3000::test_harness::ScopedShutdownHookRegistrar kRegisterCaptureShutdown(
    &shutdownCaptureSingletons);
} // namespace

static void check_toolbar_inside_surface(const tools3000::capture::CaptureState& state,
                                         D2D1_SIZE_F surface) {
    for (const auto& button : state.toolbarButtons) {
        EXPECT_GE(button.rect.left, 0.0f);
        EXPECT_GE(button.rect.top, 0.0f);
        EXPECT_LE(button.rect.right, surface.width + 0.01f);
        EXPECT_LE(button.rect.bottom, surface.height + 0.01f);
        EXPECT_GT(button.rect.right, button.rect.left);
        EXPECT_GT(button.rect.bottom, button.rect.top);
    }
}

#include "capture/CaptureDisplayPalette.h"
#include "test_capture_bindings.inc"
#include "test_capture_collage.inc"
#include "test_scroll_pan.inc"
#include "test_capture.inc"
