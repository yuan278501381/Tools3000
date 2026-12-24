// ─────────────────────────────────────────────────────────────────────────────
// test_live_ocr_suite.cpp — 重型 ONNX DeepOcr 推理与贴图实时选字领域单元测试
// ─────────────────────────────────────────────────────────────────────────────

#include "test_harness_hooks.h"

#include <gtest/gtest.h>
#include <gmock/gmock.h>
#include <windows.h>
#include <psapi.h>
#include <ole2.h>
#include <shlobj.h>
#include <shellapi.h>

#include "capture/ClipboardUtils.h"
#include "capture/PinInputController.h"
#include "capture/PinWindow.h"
#include "capture/TextReplaceEngine.h"
#include "capture/WatermarkRenderer.h"
#include "capture/MarkupEngine.h"
#include "capture/StudioExportWorker.h"
#include "capture/RecordEncodeWorker.h"
#include "capture/StudioPreviewWindow.h"
#include "capture/RecordingIndicator.h"
#include "capture/CaptureHistory.h"
#include "ocr/OcrResultStyle.h"
#include "ocr/OcrResultWindow.h"
#include "ocr/OcrWorkbenchDocument.h"
#include "ocr/OcrEngine.h"
#include "ocr/OcrModelGuidePolicy.h"
#include "ocr/OcrProbeCache.h"
#include "ocr/DeepOcrEngine.h"
#include "ocr/DeepOcrTileDetector.h"
#include "ocr/OcrWorkerClient.h"
#include "ocr/OcrTableReconstructor.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/events/MainThreadDispatcher.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/ipc/MessageBridge.h"
#include "core/plugin/PluginManifest.h"
#include "core/plugin/PluginManager.h"
#include "core/utils/DpiUtils.h"
#include "core/utils/WinUtils.h"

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
#include <mutex>
#include <sstream>
#include <string>
#include <thread>
#include <vector>

namespace {
void shutdownOcrSingletons() {
    tools3000::ocr::OcrEngine::instance().shutdown();
}

const tools3000::test_harness::ScopedShutdownHookRegistrar kRegisterOcrShutdown(
    &shutdownOcrSingletons);
} // namespace

#include "test_live_ocr.inc"
#include "test_ocr_homoglyph.inc"

// ─────────────────────────────────────────────────────────────────────────────
// 领域六（@ShineLinQ 反馈）：翻译/OCR 结果窗位置偏移根治 + 跨屏相对比例位置记忆回归单测
// ─────────────────────────────────────────────────────────────────────────────
TEST(OcrResultGeometryPolicyPlacementTest, RememberModeCentersOnFirstOpenEvenWithOffCenterAnchor) {
    using namespace tools3000::ocr;

    EXPECT_EQ(OcrResultGeometryPolicy::parsePlacementMode("remember"), OcrResultPlacementMode::Remember);
    EXPECT_EQ(OcrResultGeometryPolicy::parsePlacementMode("center"), OcrResultPlacementMode::Center);
    EXPECT_EQ(OcrResultGeometryPolicy::parsePlacementMode("near_anchor"), OcrResultPlacementMode::NearAnchor);
    EXPECT_EQ(OcrResultGeometryPolicy::parsePlacementMode("unknown_value"), OcrResultPlacementMode::Remember);
    EXPECT_STREQ(OcrResultGeometryPolicy::placementModeToString(OcrResultPlacementMode::Remember), "remember");
    EXPECT_STREQ(OcrResultGeometryPolicy::placementModeToString(OcrResultPlacementMode::Center), "center");
    EXPECT_STREQ(OcrResultGeometryPolicy::placementModeToString(OcrResultPlacementMode::NearAnchor), "near_anchor");

    const RECT workArea{0, 0, 1920, 1040};
    // 选区偏向屏幕左上角，首次 Remember 模式必须严格居中于当前工作区，不再偏向一侧或往右边推
    const RECT offCenterAnchor{60, 80, 320, 260};
    const RECT firstWorkbench = OcrResultGeometryPolicy::resolveInitialWindowRect(
        workArea, 1.0f, 16, true, offCenterAnchor, true, 0, 0, SIZE{640, 440}, false,
        OcrResultPlacementMode::Remember, false, 0.5, 0.5);
    EXPECT_EQ(firstWorkbench.right - firstWorkbench.left, 640);
    EXPECT_EQ(firstWorkbench.bottom - firstWorkbench.top, 440);
    EXPECT_EQ(firstWorkbench.left, (1920 - 640) / 2);
    EXPECT_EQ(firstWorkbench.top, (1040 - 440) / 2);

    // 即使 dockBesideAnchor=true（无图纯文本），Remember 首次未拖放时亦严格居中不偏屏
    const RECT firstTextOnly = OcrResultGeometryPolicy::resolveInitialWindowRect(
        workArea, 1.0f, 16, true, offCenterAnchor, false, 0, 0, SIZE{520, 420}, true,
        OcrResultPlacementMode::Remember, false, 0.5, 0.5);
    EXPECT_EQ(firstTextOnly.left, (1920 - 520) / 2);
    EXPECT_EQ(firstTextOnly.top, (1040 - 420) / 2);
}

TEST(OcrResultGeometryPolicyPlacementTest, RememberModeRestoresDraggedRatioExactlyAndClampsOnSmallerScreen) {
    using namespace tools3000::ocr;

    const RECT workArea{0, 0, 1920, 1040};
    const int margin = 16;

    // 1. 位移不足 4px 的抖动不触发位置落盘
    double rx = 0.0, ry = 0.0;
    const RECT tinyJitter{642, 301, 1282, 741};
    EXPECT_FALSE(OcrResultGeometryPolicy::computeUserMovedPositionRatio(
        640, 300, tinyJitter, workArea, margin, rx, ry));

    // 2. 用户真实拖放到 (240, 130) 后按相对比例落盘并 0px 误差精确还原
    const RECT dragged{240, 130, 880, 570};
    ASSERT_TRUE(OcrResultGeometryPolicy::computeUserMovedPositionRatio(
        640, 300, dragged, workArea, margin, rx, ry));
    EXPECT_GE(rx, 0.0);
    EXPECT_LE(rx, 1.0);
    EXPECT_GE(ry, 0.0);
    EXPECT_LE(ry, 1.0);

    const RECT offCenterAnchor{1400, 700, 1800, 960};
    const RECT restoredSameScreen = OcrResultGeometryPolicy::resolveInitialWindowRect(
        workArea, 1.0f, margin, true, offCenterAnchor, false, 0, 0, SIZE{640, 440}, false,
        OcrResultPlacementMode::Remember, true, rx, ry);
    EXPECT_EQ(restoredSameScreen.left, 240);
    EXPECT_EQ(restoredSameScreen.top, 130);
    EXPECT_EQ(restoredSameScreen.right - restoredSameScreen.left, 640);
    EXPECT_EQ(restoredSameScreen.bottom - restoredSameScreen.top, 440);

    // 3. 拔掉大屏换到小屏 (1280x720) 且保存比例贴近右下角 (1.0, 1.0)：严格安全钳制在工作区内永不越界
    const RECT smallWorkArea{0, 0, 1280, 720};
    const RECT clampedSmall = OcrResultGeometryPolicy::resolveInitialWindowRect(
        smallWorkArea, 1.0f, margin, false, RECT{}, true, 900, 620, SIZE{640, 440}, false,
        OcrResultPlacementMode::Remember, true, 1.0, 1.0);
    EXPECT_GE(clampedSmall.left, smallWorkArea.left + margin);
    EXPECT_GE(clampedSmall.top, smallWorkArea.top + margin);
    EXPECT_LE(clampedSmall.right, smallWorkArea.right - margin);
    EXPECT_LE(clampedSmall.bottom, smallWorkArea.bottom - margin);

    // 4. 负坐标副屏 (-1920..0) 还原：同样精准不越界
    const RECT leftSecondary{-1920, 0, 0, 1040};
    const RECT restoredSecondary = OcrResultGeometryPolicy::resolveInitialWindowRect(
        leftSecondary, 1.0f, margin, false, RECT{}, false, 0, 0, SIZE{640, 440}, false,
        OcrResultPlacementMode::Remember, true, rx, ry);
    EXPECT_GE(restoredSecondary.left, leftSecondary.left + margin);
    EXPECT_LE(restoredSecondary.right, leftSecondary.right - margin);
    EXPECT_EQ(restoredSecondary.left, -1920 + 240);
    EXPECT_EQ(restoredSecondary.top, 130);
}

TEST(OcrResultGeometryPolicyPlacementTest, CenterModeAlwaysCentersAndNearAnchorTracksSelection) {
    using namespace tools3000::ocr;

    const RECT workArea{0, 0, 1920, 1040};
    const RECT anchor{80, 90, 340, 290};

    // 1. Center 模式忽略历史保存比例 (0.95, 0.92) 与锚点，始终严格居中
    const RECT centered = OcrResultGeometryPolicy::resolveInitialWindowRect(
        workArea, 1.0f, 16, true, anchor, true, 760, 500, SIZE{600, 420}, true,
        OcrResultPlacementMode::Center, true, 0.95, 0.92);
    EXPECT_EQ(centered.right - centered.left, 760);
    EXPECT_EQ(centered.bottom - centered.top, 500);
    EXPECT_EQ(centered.left, (1920 - 760) / 2);
    EXPECT_EQ(centered.top, (1040 - 500) / 2);

    // 2. NearAnchor 模式：有图居中于选区，无图贴靠锚点右侧
    const RECT nearCanvas = OcrResultGeometryPolicy::resolveInitialWindowRect(
        workArea, 1.0f, 16, true, anchor, false, 0, 0, SIZE{520, 380}, false,
        OcrResultPlacementMode::NearAnchor, true, 0.95, 0.92);
    EXPECT_LT(nearCanvas.left, 300);

    const RECT nearDocked = OcrResultGeometryPolicy::resolveInitialWindowRect(
        workArea, 1.0f, 16, true, anchor, false, 0, 0, SIZE{520, 380}, true,
        OcrResultPlacementMode::NearAnchor, true, 0.95, 0.92);
    EXPECT_GE(nearDocked.left, anchor.right);
}

TEST(OcrResultGeometryPolicyPlacementTest, DoubleClickTitleBarResetClearsSavedSizeAndPositionBackToCenter) {
    using namespace tools3000::ocr;

    const auto tmpCfgDir = std::filesystem::temp_directory_path() / L"tools3000_ocr_placement_reset_cfg";
    std::error_code cfgEc;
    std::filesystem::remove_all(tmpCfgDir, cfgEc);
    std::filesystem::create_directories(tmpCfgDir, cfgEc);
    auto& cfg = tools3000::core::ConfigManager::instance();
    ASSERT_TRUE(cfg.initialize(tmpCfgDir));

    struct ScopedCleanup {
        std::filesystem::path dir;
        ~ScopedCleanup() {
            OcrResultWindow::instance().cleanup();
            std::error_code ec;
            std::filesystem::remove_all(dir, ec);
        }
    } guard{tmpCfgDir};

    cfg.mergePatch(
        {{"ocr",
          {{"resultWindowPlacementMode", "remember"},
           {"rememberResultWindowSize", true},
           {"resultWindowWidthDip", 960},
           {"resultWindowHeightDip", 640},
           {"resultWindowPosValid", true},
           {"resultWindowPosXRatio", 0.12},
           {"resultWindowPosYRatio", 0.85},
           {"resultWindowMonitor", "\\\\.\\DISPLAY1"}}}},
        "/ocr");

    auto& win = OcrResultWindow::instance();
    win.showResult("Placement reset regression check");
    ASSERT_NE(win.hwnd(), nullptr);

    // 真实派发双击非客户区标题栏消息，验证一键清空记忆尺寸与位置并回到居中
    SendMessageW(win.hwnd(), WM_NCLBUTTONDBLCLK, HTCAPTION, 0);

    EXPECT_EQ(cfg.get<int>(OcrResultGeometryPolicy::kSavedWidthDipKey, -1), 0);
    EXPECT_EQ(cfg.get<int>(OcrResultGeometryPolicy::kSavedHeightDipKey, -1), 0);
    EXPECT_FALSE(cfg.get<bool>(OcrResultGeometryPolicy::kSavedPosValidKey, true));
    EXPECT_TRUE(cfg.get<std::string>(OcrResultGeometryPolicy::kSavedMonitorKey, "nonempty").empty());

    // 复位后按 Remember 模式重新计算矩形：严格居中于工作区且使用自适应尺寸
    const RECT workArea{0, 0, 1920, 1040};
    const RECT afterReset = OcrResultGeometryPolicy::resolveInitialWindowRect(
        workArea, 1.0f, 16, false, RECT{},
        cfg.get<bool>(OcrResultGeometryPolicy::kRememberSizeKey, true),
        cfg.get<int>(OcrResultGeometryPolicy::kSavedWidthDipKey, 0),
        cfg.get<int>(OcrResultGeometryPolicy::kSavedHeightDipKey, 0),
        SIZE{600, 420}, false,
        OcrResultPlacementMode::Remember,
        cfg.get<bool>(OcrResultGeometryPolicy::kSavedPosValidKey, false),
        cfg.get<double>(OcrResultGeometryPolicy::kSavedPosXRatioKey, 0.5),
        cfg.get<double>(OcrResultGeometryPolicy::kSavedPosYRatioKey, 0.5));
    EXPECT_EQ(afterReset.right - afterReset.left, 600);
    EXPECT_EQ(afterReset.bottom - afterReset.top, 420);
    EXPECT_EQ(afterReset.left, (1920 - 600) / 2);
    EXPECT_EQ(afterReset.top, (1040 - 420) / 2);
}
