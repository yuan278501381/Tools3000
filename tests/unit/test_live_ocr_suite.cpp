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

#include "capture/core/ClipboardUtils.h"
#include "capture/pin/PinInputController.h"
#include "capture/pin/PinWindow.h"
#include "capture/core/TextReplaceEngine.h"
#include "capture/core/WatermarkRenderer.h"
#include "capture/core/MarkupEngine.h"
#include "capture/recorder/StudioExportWorker.h"
#include "capture/recorder/RecordEncodeWorker.h"
#include "capture/recorder/StudioPreviewWindow.h"
#include "capture/recorder/RecordingIndicator.h"
#include "capture/core/CaptureHistory.h"
#include "ocr/OcrResultStyle.h"
#include "ocr/OcrResultWindow.h"
#include "ocr/OcrResultWindowHelpers.h"
#include "ocr/OcrWorkbenchDocument.h"
#include "ocr/OcrCrossBlockDedupPolicy.h"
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
#include <limits>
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

    // 真实派发中键双击非客户区标题栏消息，验证一键清空记忆尺寸与位置并回到居中
    // （常规左键双击顶栏已于 #545 升级为标准最大化/还原切换，保留中键双击与 Ctrl+左键双击复位自适应尺寸）
    SendMessageW(win.hwnd(), WM_NCMBUTTONDBLCLK, HTCAPTION, 0);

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

// ─────────────────────────────────────────────────────────────────────────────
// Issue #545 专项单测：OCR 工作台窗口三连控（最小化/最大化-还原）与左侧原图缩放平移
// ─────────────────────────────────────────────────────────────────────────────

TEST(OcrResultViewMathTest, MaximizeAndRestoreWorkAreaGeometryMultiMonitorAndNegativeCoords) {
    using namespace tools3000::ocr;

    // 1. 主屏带任务栏工作区（1920x1040，底部 40px 为任务栏）：最大化严格贴齐 rcWork 绝不遮挡任务栏
    const RECT primaryWork{0, 0, 1920, 1040};
    const RECT maxPrimary = OcrResultViewMath::computeMaximizedWorkAreaRect(primaryWork, 420, 280);
    EXPECT_EQ(maxPrimary.left, 0);
    EXPECT_EQ(maxPrimary.top, 0);
    EXPECT_EQ(maxPrimary.right, 1920);
    EXPECT_EQ(maxPrimary.bottom, 1040);

    // 2. 左侧负坐标副屏 (-1920..0, 0..1040)：最大化精确定位到负坐标工作区
    const RECT negSecondaryWork{-1920, 0, 0, 1040};
    const RECT maxSec = OcrResultViewMath::computeMaximizedWorkAreaRect(negSecondaryWork, 420, 280);
    EXPECT_EQ(maxSec.left, -1920);
    EXPECT_EQ(maxSec.top, 0);
    EXPECT_EQ(maxSec.right, 0);
    EXPECT_EQ(maxSec.bottom, 1040);

    // 3. 异常退化工作区安全兜底至最小尺寸
    const RECT degenerate{100, 100, 100, 100};
    const RECT fallbackMax = OcrResultViewMath::computeMaximizedWorkAreaRect(degenerate, 420, 280);
    EXPECT_EQ(fallbackMax.right - fallbackMax.left, 420);
    EXPECT_EQ(fallbackMax.bottom - fallbackMax.top, 280);

    // 4. 还原矩形原样恢复，且移至更小屏幕时安全钳制在工作区内永不越界
    const RECT savedRestore{260, 140, 1180, 740};
    const RECT restoredSame = OcrResultViewMath::computeRestoredWindowRect(
        savedRestore, primaryWork, 420, 280, 600, 400);
    EXPECT_EQ(restoredSame.left, 260);
    EXPECT_EQ(restoredSame.top, 140);
    EXPECT_EQ(restoredSame.right, 1180);
    EXPECT_EQ(restoredSame.bottom, 740);

    const RECT smallWork{0, 0, 1024, 600};
    const RECT restoredSmall = OcrResultViewMath::computeRestoredWindowRect(
        RECT{900, 500, 1820, 1100}, smallWork, 420, 280, 600, 400);
    EXPECT_GE(restoredSmall.left, smallWork.left);
    EXPECT_GE(restoredSmall.top, smallWork.top);
    EXPECT_LE(restoredSmall.right, smallWork.right);
    EXPECT_LE(restoredSmall.bottom, smallWork.bottom);

    // 5. 最大化态拖拽顶栏平滑还原：按水平比例重锚定窗口使指针始终落在还原后的标题栏内部
    const POINT dragPt{960, 20};
    const RECT dragRestored = OcrResultViewMath::computeDragRestoreWindowRect(
        dragPt, maxPrimary, savedRestore, primaryWork, 420, 280, 600, 400, 42.0f);
    EXPECT_EQ(dragRestored.right - dragRestored.left, 920);
    EXPECT_EQ(dragRestored.bottom - dragRestored.top, 600);
    EXPECT_LE(dragRestored.left, dragPt.x);
    EXPECT_GE(dragRestored.right, dragPt.x);
    EXPECT_NEAR(dragRestored.left, 960 - 460, 2);
    EXPECT_GE(dragRestored.top, primaryWork.top);

    // 6. 最大化态阴影外留白与外圆角严格收敛为 0，非最大化态按 DPI 比例正常缩放
    for (float s : {1.0f, 1.5f, 2.0f}) {
        EXPECT_FLOAT_EQ(OcrResultViewMath::effectiveShadowInset(6.0f, s, true), 0.0f);
        EXPECT_FLOAT_EQ(OcrResultViewMath::effectiveCornerRadius(14.0f, s, true), 0.0f);
        EXPECT_FLOAT_EQ(OcrResultViewMath::effectiveShadowInset(6.0f, s, false), 6.0f * s);
        EXPECT_FLOAT_EQ(OcrResultViewMath::effectiveCornerRadius(14.0f, s, false), 14.0f * s);
        EXPECT_LT(OcrResultViewMath::effectiveWindowPadding(22.0f, 6.0f, s, true),
                  OcrResultViewMath::effectiveWindowPadding(22.0f, 6.0f, s, false));
    }
}

TEST(OcrResultViewMathTest, ZoomStepClampWheelAndDoubleClickToggle) {
    using namespace tools3000::ocr;

    // 1. 夹紧边界 [0.5f, 5.0f]（50% ~ 500%）与非有限值安全回退 1.0f
    EXPECT_FLOAT_EQ(OcrResultViewMath::clampZoom(0.1f), 0.5f);
    EXPECT_FLOAT_EQ(OcrResultViewMath::clampZoom(1.0f), 1.0f);
    EXPECT_FLOAT_EQ(OcrResultViewMath::clampZoom(5.0f), 5.0f);
    EXPECT_FLOAT_EQ(OcrResultViewMath::clampZoom(9.5f), 5.0f);
    EXPECT_FLOAT_EQ(OcrResultViewMath::clampZoom(std::numeric_limits<float>::quiet_NaN()), 1.0f);
    EXPECT_FLOAT_EQ(OcrResultViewMath::clampZoom(std::numeric_limits<float>::infinity()), 1.0f);

    // 2. 按钮 1.25x 步进放缩与上下限饱和
    EXPECT_NEAR(OcrResultViewMath::stepZoomIn(1.0f), 1.25f, 1e-4f);
    EXPECT_NEAR(OcrResultViewMath::stepZoomOut(1.0f), 0.80f, 1e-4f);
    float z = 1.0f;
    for (int i = 0; i < 16; ++i) z = OcrResultViewMath::stepZoomIn(z);
    EXPECT_FLOAT_EQ(z, 5.0f);
    EXPECT_EQ(OcrResultViewMath::zoomPercent(z), 500);
    for (int i = 0; i < 16; ++i) z = OcrResultViewMath::stepZoomOut(z);
    EXPECT_FLOAT_EQ(z, 0.5f);
    EXPECT_EQ(OcrResultViewMath::zoomPercent(z), 50);

    // 3. 滚轮缩放（标准 120 刻度与高精度触控板小刻度）
    EXPECT_GT(OcrResultViewMath::stepWheelZoom(1.0f, 120), 1.10f);
    EXPECT_LT(OcrResultViewMath::stepWheelZoom(1.0f, -120), 0.90f);
    EXPECT_FLOAT_EQ(OcrResultViewMath::stepWheelZoom(1.5f, 0), 1.5f);
    const float fineZoom = OcrResultViewMath::stepWheelZoom(1.0f, 30);
    EXPECT_GT(fineZoom, 1.0f);
    EXPECT_LT(fineZoom, 1.08f);

    // 4. 双击空白区在 100% 与 200% 间切换
    EXPECT_FLOAT_EQ(OcrResultViewMath::computeDoubleClickZoomTarget(1.0f), 2.0f);
    EXPECT_FLOAT_EQ(OcrResultViewMath::computeDoubleClickZoomTarget(2.0f), 1.0f);
    EXPECT_FLOAT_EQ(OcrResultViewMath::computeDoubleClickZoomTarget(3.5f), 1.0f);
    EXPECT_FLOAT_EQ(OcrResultViewMath::computeDoubleClickZoomTarget(0.75f), 1.0f);
}

TEST(OcrResultViewMathTest, PanBoundsClampAndCursorCenteredZoomAnchorInvariant) {
    using namespace tools3000::ocr;

    const D2D1_RECT_F pane = D2D1::RectF(20.0f, 50.0f, 436.0f, 366.0f); // 416x316 (avail=400x300 at 1.0x)

    // 1. 100% 适配态下平移恒被安全夹回 (0, 0) 且不可平移
    const OcrCanvasImageMetrics fitM = OcrResultViewMath::computeCanvasImageMetrics(
        pane, 400, 300, 1.0f, 150.0f, -120.0f, 1.0f, 0.0f);
    ASSERT_TRUE(fitM.valid);
    EXPECT_FLOAT_EQ(fitM.clampedPanX, 0.0f);
    EXPECT_FLOAT_EQ(fitM.clampedPanY, 0.0f);
    EXPECT_FALSE(OcrResultViewMath::canPanCanvas(pane, 400, 300, 1.0f, 1.0f));

    // 2. 200% 与 500% 放大态：极端拖拽值永不拖飞出画布，且允许把底部图像上移避开缩放胶囊
    EXPECT_TRUE(OcrResultViewMath::canPanCanvas(pane, 400, 300, 2.0f, 1.0f));
    const OcrCanvasImageMetrics z2Pos = OcrResultViewMath::computeCanvasImageMetrics(
        pane, 400, 300, 2.0f, 99999.0f, 99999.0f, 1.0f, 38.0f);
    EXPECT_NEAR(z2Pos.clampedPanX, 200.0f, 0.5f);
    EXPECT_NEAR(z2Pos.clampedPanY, 150.0f, 0.5f);
    EXPECT_NEAR(z2Pos.imageRect.left, pane.left + 8.0f, 0.5f);
    EXPECT_NEAR(z2Pos.imageRect.top, pane.top + 8.0f, 0.5f);

    const OcrCanvasImageMetrics z2Neg = OcrResultViewMath::computeCanvasImageMetrics(
        pane, 400, 300, 2.0f, -99999.0f, -99999.0f, 1.0f, 38.0f);
    EXPECT_NEAR(z2Neg.clampedPanX, -200.0f, 0.5f);
    EXPECT_NEAR(z2Neg.clampedPanY, -188.0f, 0.5f);

    // 3. 光标中心缩放不变式：缩放前后光标 (anchorX, anchorY) 下方命中的原图像素坐标误差 < 0.01px
    const float anchorX = pane.left + 260.0f;
    const float anchorY = pane.top + 190.0f;
    const OcrCanvasImageMetrics before = OcrResultViewMath::computeCanvasImageMetrics(
        pane, 400, 300, 1.5f, 10.0f, -15.0f, 1.0f, 0.0f);
    const float imgPtXBefore = (anchorX - before.imageRect.left) / before.effectiveScale;
    const float imgPtYBefore = (anchorY - before.imageRect.top) / before.effectiveScale;

    const D2D1_POINT_2F nextPan = OcrResultViewMath::computeCenteredZoomPan(
        pane, 400, 300, 1.5f, 3.0f, 10.0f, -15.0f, anchorX, anchorY, 1.0f, 0.0f);
    const OcrCanvasImageMetrics after = OcrResultViewMath::computeCanvasImageMetrics(
        pane, 400, 300, 3.0f, nextPan.x, nextPan.y, 1.0f, 0.0f);
    const float screenXAfter = after.imageRect.left + imgPtXBefore * after.effectiveScale;
    const float screenYAfter = after.imageRect.top + imgPtYBefore * after.effectiveScale;
    EXPECT_NEAR(screenXAfter, anchorX, 0.05f);
    EXPECT_NEAR(screenYAfter, anchorY, 0.05f);
}

TEST(OcrResultViewMathTest, CanvasZoomBarLayoutAndHitTestHighDpi) {
    using namespace tools3000::ocr;

    for (float scale : {1.0f, 1.5f, 2.0f}) {
        const D2D1_RECT_F pane = D2D1::RectF(16.0f * scale, 50.0f * scale, 480.0f * scale, 400.0f * scale);
        const OcrCanvasZoomBarLayout bar = OcrResultViewMath::computeCanvasZoomBarLayout(pane, scale, true);
        ASSERT_TRUE(bar.visible);

        // 水平居中且位于画布底部安全间距上方
        const float paneCx = (pane.left + pane.right) * 0.5f;
        const float barCx = (bar.barRect.left + bar.barRect.right) * 0.5f;
        EXPECT_NEAR(barCx, paneCx, 0.5f);
        EXPECT_LT(bar.barRect.bottom, pane.bottom);
        EXPECT_GT(bar.barRect.top, pane.top);

        // 4 枚按钮从左到右严格顺序且零重叠
        EXPECT_LT(bar.zoomOutRect.right, bar.resetRect.left);
        EXPECT_LT(bar.resetRect.right, bar.zoomInRect.left);
        EXPECT_LT(bar.zoomInRect.right, bar.fitRect.left);

        auto centerPt = [](const D2D1_RECT_F& r) {
            return POINT{static_cast<LONG>((r.left + r.right) * 0.5f),
                         static_cast<LONG>((r.top + r.bottom) * 0.5f)};
        };
        EXPECT_EQ(bar.hitTest(centerPt(bar.zoomOutRect)), OcrZoomBarButton::ZoomOut);
        EXPECT_EQ(bar.hitTest(centerPt(bar.resetRect)), OcrZoomBarButton::Reset);
        EXPECT_EQ(bar.hitTest(centerPt(bar.zoomInRect)), OcrZoomBarButton::ZoomIn);
        EXPECT_EQ(bar.hitTest(centerPt(bar.fitRect)), OcrZoomBarButton::Fit);
        EXPECT_EQ(bar.hitTest(POINT{static_cast<LONG>(pane.left + 4), static_cast<LONG>(pane.top + 4)}),
                  OcrZoomBarButton::None);
    }

    // 显式关闭或画布极窄时隐藏
    const D2D1_RECT_F normalPane = D2D1::RectF(0.0f, 0.0f, 400.0f, 300.0f);
    EXPECT_FALSE(OcrResultViewMath::computeCanvasZoomBarLayout(normalPane, 1.0f, false).visible);
    const D2D1_RECT_F tinyPane = D2D1::RectF(0.0f, 0.0f, 120.0f, 60.0f);
    EXPECT_FALSE(OcrResultViewMath::computeCanvasZoomBarLayout(tinyPane, 1.0f, true).visible);
}

TEST(OcrResultWindowControlsTest, TopChromeMaximizeRestoreMinimizeKeyboardAndCanvasZoomBarEndToEnd) {
    using namespace tools3000::ocr;

    MSG pumpMsg{};
    while (PeekMessageW(&pumpMsg, nullptr, 0, 0, PM_REMOVE)) {
        TranslateMessage(&pumpMsg);
        DispatchMessageW(&pumpMsg);
    }

    auto& win = OcrResultWindow::instance();
    struct ScopedCleanup {
        OcrResultWindow& w;
        ~ScopedCleanup() { w.cleanup(); }
    } guard{win};

    OcrWorkbenchPayload payload{};
    payload.sourceImage = cv::Mat(420, 640, CV_8UC3, cv::Scalar(242, 245, 250));
    OcrResult line0{};
    line0.text = "Header sample line";
    line0.confidence = 0.99f;
    line0.box = cv::Rect(20, 20, 140, 24);
    payload.lines = {line0};
    payload.fullText = "Header sample line";

    win.showWorkbenchResult(payload);
    win.setViewMode(OcrViewMode::Split, false);
    ASSERT_NE(win.hwnd(), nullptr);
    ASSERT_TRUE(IsWindowVisible(win.hwnd()));

    // 1. 窗口样式校验：具备 WS_MINIMIZEBOX 与 WS_EX_APPWINDOW（可任务栏还原），且无 WS_CAPTION 旧标题栏风险
    const LONG_PTR style = GetWindowLongPtrW(win.hwnd(), GWL_STYLE);
    const LONG_PTR exStyle = GetWindowLongPtrW(win.hwnd(), GWL_EXSTYLE);
    EXPECT_NE(style & WS_MINIMIZEBOX, 0);
    EXPECT_EQ(style & WS_CAPTION, 0);
    EXPECT_NE(exStyle & WS_EX_APPWINDOW, 0);

    // 2. 顶栏三连控几何：最小化 | 最大化-还原 | 关闭 等尺寸、同高度、严格从左到右不重叠
    const D2D1_RECT_F minRc = win.topMinimizeButtonRect();
    const D2D1_RECT_F maxRc = win.topMaximizeButtonRect();
    const D2D1_RECT_F clsRc = win.topCloseButtonRect();
    ASSERT_GT(minRc.right - minRc.left, 16.0f);
    ASSERT_GT(maxRc.right - maxRc.left, 16.0f);
    EXPECT_NEAR(minRc.right - minRc.left, clsRc.right - clsRc.left, 0.5f);
    EXPECT_NEAR(maxRc.right - maxRc.left, clsRc.right - clsRc.left, 0.5f);
    EXPECT_LT(minRc.right, maxRc.left);
    EXPECT_LT(maxRc.right, clsRc.left);

    RECT normalRect{};
    ASSERT_TRUE(GetWindowRect(win.hwnd(), &normalRect));
    auto clickRectCenter = [&](const D2D1_RECT_F& r) {
        const int x = static_cast<int>((r.left + r.right) * 0.5f);
        const int y = static_cast<int>((r.top + r.bottom) * 0.5f);
        SendMessageW(win.hwnd(), WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(x, y));
        SendMessageW(win.hwnd(), WM_LBUTTONUP, 0, MAKELPARAM(x, y));
    };

    // 3. 点击最大化按钮 -> 窗口贴齐当前屏 rcWork（不遮任务栏）；双击顶栏 -> 还原原矩形
    clickRectCenter(maxRc);
    EXPECT_TRUE(win.isMaximized());
    RECT maxRect{};
    ASSERT_TRUE(GetWindowRect(win.hwnd(), &maxRect));
    HMONITOR mon = MonitorFromWindow(win.hwnd(), MONITOR_DEFAULTTONEAREST);
    MONITORINFO mi{sizeof(mi)};
    ASSERT_TRUE(GetMonitorInfoW(mon, &mi));
    EXPECT_EQ(maxRect.left, mi.rcWork.left);
    EXPECT_EQ(maxRect.top, mi.rcWork.top);
    EXPECT_EQ(maxRect.right, mi.rcWork.right);
    EXPECT_EQ(maxRect.bottom, mi.rcWork.bottom);

    SendMessageW(win.hwnd(), WM_NCLBUTTONDBLCLK, HTCAPTION, 0);
    EXPECT_FALSE(win.isMaximized());
    RECT restoredRect{};
    ASSERT_TRUE(GetWindowRect(win.hwnd(), &restoredRect));
    EXPECT_EQ(restoredRect.right - restoredRect.left, normalRect.right - normalRect.left);
    EXPECT_EQ(restoredRect.bottom - restoredRect.top, normalRect.bottom - normalRect.top);

    // 4. 键盘快捷键：F11 最大化，Alt+Enter (WM_SYSKEYDOWN VK_RETURN) 还原
    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_F11, 0);
    EXPECT_TRUE(win.isMaximized());
    SendMessageW(win.hwnd(), WM_SYSKEYDOWN, VK_RETURN, 0);
    EXPECT_FALSE(win.isMaximized());

    // 5. 左侧画布底部悬浮缩放控制条：Split/InPlace 可见，Text 模式隐藏；[+] 放大至 500%，[-] 缩小，拖拽平移与复位
    ASSERT_TRUE(win.canvasZoomBarLayout().visible);
    win.setViewMode(OcrViewMode::Text, false);
    EXPECT_FALSE(win.canvasZoomBarLayout().visible);
    win.setViewMode(OcrViewMode::Split, false);
    ASSERT_TRUE(win.canvasZoomBarLayout().visible);

    const OcrCanvasZoomBarLayout bar = win.canvasZoomBarLayout();
    clickRectCenter(bar.zoomInRect);
    EXPECT_NEAR(win.canvasZoom(), 1.25f, 1e-3f);
    for (int i = 0; i < 12; ++i) clickRectCenter(win.canvasZoomBarLayout().zoomInRect);
    EXPECT_FLOAT_EQ(win.canvasZoom(), 5.0f);
    clickRectCenter(win.canvasZoomBarLayout().zoomOutRect);
    EXPECT_NEAR(win.canvasZoom(), 4.0f, 1e-3f);

    // 放大态在原图空白中心区左键拖拽平滑平移（不拖飞）
    const int blankX = static_cast<int>((bar.barRect.left + bar.barRect.right) * 0.5f);
    const int blankY = static_cast<int>((minRc.bottom + bar.barRect.top) * 0.5f);
    SendMessageW(win.hwnd(), WM_LBUTTONDOWN, MK_LBUTTON, MAKELPARAM(blankX, blankY));
    SendMessageW(win.hwnd(), WM_MOUSEMOVE, MK_LBUTTON, MAKELPARAM(blankX + 48, blankY + 32));
    SendMessageW(win.hwnd(), WM_LBUTTONUP, 0, MAKELPARAM(blankX + 48, blankY + 32));
    EXPECT_GT(win.canvasPanX(), 10.0f);
    EXPECT_GT(win.canvasPanY(), 10.0f);

    // 点击 [100%] 复位缩放与平移
    clickRectCenter(win.canvasZoomBarLayout().resetRect);
    EXPECT_FLOAT_EQ(win.canvasZoom(), 1.0f);
    EXPECT_FLOAT_EQ(win.canvasPanX(), 0.0f);
    EXPECT_FLOAT_EQ(win.canvasPanY(), 0.0f);

    // 双击原图空白区在 100% <-> 200% 间切换，点击 [适配] 一键还原
    SendMessageW(win.hwnd(), WM_LBUTTONDBLCLK, MK_LBUTTON, MAKELPARAM(blankX, blankY));
    EXPECT_FLOAT_EQ(win.canvasZoom(), 2.0f);
    clickRectCenter(win.canvasZoomBarLayout().fitRect);
    EXPECT_FLOAT_EQ(win.canvasZoom(), 1.0f);
    EXPECT_FLOAT_EQ(win.canvasPanX(), 0.0f);
    EXPECT_FLOAT_EQ(win.canvasPanY(), 0.0f);

    // 6. 点击最小化按钮进入最小化态，新结果到达时自动还原展示
    clickRectCenter(win.topMinimizeButtonRect());
    EXPECT_TRUE(IsIconic(win.hwnd()));
    win.showResult("Wake from minimized state");
    EXPECT_FALSE(IsIconic(win.hwnd()));
    EXPECT_TRUE(IsWindowVisible(win.hwnd()));
}

TEST(OcrResultWindowPaletteTest, HighContrastEnforcesOpaqueSurfaceAndWcagAaaContrast) {
    using tools3000::core::AccentColorRGB;
    using tools3000::core::RuntimeCapabilities;
    using tools3000::ocr::detail::OcrThemePalette;
    using tools3000::ocr::detail::resolveOcrThemePalette;
    using tools3000::ocr::detail::resolveOcrThemePaletteFor;

    auto srgbToLinear = [](float c) noexcept -> double {
        const double v = std::clamp(static_cast<double>(c), 0.0, 1.0);
        return (v <= 0.04045) ? (v / 12.92) : std::pow((v + 0.055) / 1.055, 2.4);
    };
    auto luminance = [&](const D2D1_COLOR_F& col) noexcept -> double {
        return 0.2126 * srgbToLinear(col.r) +
               0.7152 * srgbToLinear(col.g) +
               0.0722 * srgbToLinear(col.b);
    };
    auto contrastRatio = [&](const D2D1_COLOR_F& a, const D2D1_COLOR_F& b) noexcept -> double {
        const double la = luminance(a);
        const double lb = luminance(b);
        return ((std::max)(la, lb) + 0.05) / ((std::min)(la, lb) + 0.05);
    };
    auto compositeOver = [](const D2D1_COLOR_F& fg, const D2D1_COLOR_F& bg) noexcept -> D2D1_COLOR_F {
        const float a = std::clamp(fg.a, 0.0f, 1.0f);
        return D2D1::ColorF(
            fg.r * a + bg.r * (1.0f - a),
            fg.g * a + bg.g * (1.0f - a),
            fg.b * a + bg.b * (1.0f - a),
            1.0f);
    };

    const AccentColorRGB customAccent{0.23f, 0.51f, 0.96f};

    // 1. 深色高对比度：纯黑实底 alpha=1.0 + 全前景/边框/按钮态满足 WCAG AAA >= 7:1
    const OcrThemePalette hcDark = resolveOcrThemePaletteFor(/*isDark=*/true, /*highContrast=*/true, customAccent);
    EXPECT_TRUE(hcDark.isDark);
    EXPECT_TRUE(hcDark.isHighContrast);
    EXPECT_FLOAT_EQ(hcDark.bg.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.bg.r, 0.0f);
    EXPECT_FLOAT_EQ(hcDark.bg.g, 0.0f);
    EXPECT_FLOAT_EQ(hcDark.bg.b, 0.0f);
    EXPECT_FLOAT_EQ(hcDark.border.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.innerHighlight.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.text.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.muted.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.btn.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.btnHover.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.accent.a, 1.0f);
    EXPECT_FLOAT_EQ(hcDark.accentSubtle.a, 1.0f);
    EXPECT_GE(contrastRatio(hcDark.text, hcDark.bg), 7.0);
    EXPECT_GE(contrastRatio(hcDark.muted, hcDark.bg), 7.0);
    EXPECT_GE(contrastRatio(hcDark.border, hcDark.bg), 7.0);
    EXPECT_GE(contrastRatio(hcDark.accent, hcDark.bg), 7.0);
    EXPECT_GE(contrastRatio(hcDark.text, hcDark.btn), 7.0);
    EXPECT_GE(contrastRatio(hcDark.muted, hcDark.btn), 7.0);
    EXPECT_GE(contrastRatio(hcDark.text, hcDark.btnHover), 7.0);
    EXPECT_GE(contrastRatio(hcDark.text, hcDark.accentSubtle), 7.0);
    EXPECT_GE(contrastRatio(hcDark.text, compositeOver(hcDark.selection, hcDark.bg)), 7.0);

    // 2. 浅色高对比度：纯白实底 alpha=1.0 + 全前景/边框/按钮态满足 WCAG AAA >= 7:1
    const OcrThemePalette hcLight = resolveOcrThemePaletteFor(/*isDark=*/false, /*highContrast=*/true, customAccent);
    EXPECT_FALSE(hcLight.isDark);
    EXPECT_TRUE(hcLight.isHighContrast);
    EXPECT_FLOAT_EQ(hcLight.bg.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.bg.r, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.bg.g, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.bg.b, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.border.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.innerHighlight.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.text.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.muted.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.btn.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.btnHover.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.accent.a, 1.0f);
    EXPECT_FLOAT_EQ(hcLight.accentSubtle.a, 1.0f);
    EXPECT_GE(contrastRatio(hcLight.text, hcLight.bg), 7.0);
    EXPECT_GE(contrastRatio(hcLight.muted, hcLight.bg), 7.0);
    EXPECT_GE(contrastRatio(hcLight.border, hcLight.bg), 7.0);
    EXPECT_GE(contrastRatio(hcLight.accent, hcLight.bg), 7.0);
    EXPECT_GE(contrastRatio(hcLight.text, hcLight.btn), 7.0);
    EXPECT_GE(contrastRatio(hcLight.muted, hcLight.btn), 7.0);
    EXPECT_GE(contrastRatio(hcLight.text, hcLight.btnHover), 7.0);
    EXPECT_GE(contrastRatio(hcLight.accent, hcLight.accentSubtle), 7.0);
    EXPECT_GE(contrastRatio(hcLight.text, compositeOver(hcLight.selection, hcLight.bg)), 7.0);

    // 3. 常规模式保持原有半透毛玻璃色板不变
    const OcrThemePalette stdDark = resolveOcrThemePaletteFor(/*isDark=*/true, /*highContrast=*/false, customAccent);
    const OcrThemePalette stdLight = resolveOcrThemePaletteFor(/*isDark=*/false, /*highContrast=*/false, customAccent);
    EXPECT_FALSE(stdDark.isHighContrast);
    EXPECT_FALSE(stdLight.isHighContrast);
    EXPECT_LT(stdDark.bg.a, 1.0f);
    EXPECT_LT(stdLight.bg.a, 1.0f);

    // 4. 运行期无参 resolveOcrThemePalette() 与 TOOLS3000_SIMULATE_HIGH_CONTRAST=1 动态联动
    wchar_t prevHc[64]{};
    const DWORD prevLen = GetEnvironmentVariableW(
        L"TOOLS3000_SIMULATE_HIGH_CONTRAST", prevHc, static_cast<DWORD>(std::size(prevHc)));
    const bool hadPrev = (prevLen > 0 && prevLen < std::size(prevHc));
    const std::wstring savedVal = hadPrev ? std::wstring(prevHc, prevLen) : std::wstring();
    struct ScopedHcGuard {
        bool had;
        std::wstring orig;
        ~ScopedHcGuard() {
            SetEnvironmentVariableW(
                L"TOOLS3000_SIMULATE_HIGH_CONTRAST", had ? orig.c_str() : nullptr);
            (void)RuntimeCapabilities::instance().refresh();
        }
    } hcGuard{hadPrev, savedVal};

    ASSERT_TRUE(SetEnvironmentVariableW(L"TOOLS3000_SIMULATE_HIGH_CONTRAST", L"1") != FALSE);
    (void)RuntimeCapabilities::instance().refresh();
    const OcrThemePalette runtimeHc = resolveOcrThemePalette();
    EXPECT_TRUE(runtimeHc.isHighContrast);
    EXPECT_FLOAT_EQ(runtimeHc.bg.a, 1.0f);
    EXPECT_GE(contrastRatio(runtimeHc.text, runtimeHc.bg), 7.0);
}

// ─────────────────────────────────────────────────────────────────────────────
// GitHub Issue #559 专项防回退单测：
//   1) 跨相邻独立检测框边界重叠字符去重 (OcrCrossBlockDedupPolicy + assembleRecognizedBlocksWithLayout)
//   2) OCR 工作台行级删除事务 (deleteRowRange) + 左侧行号整行选中/连删/Esc/Ctrl+Shift+K
// ─────────────────────────────────────────────────────────────────────────────

namespace {

tools3000::ocr::OcrResult makeSyntheticBlockWithCharBoxes(
    const std::string& utf8Text,
    const std::vector<cv::Rect>& charBoxes,
    float confidence = 0.96f) {
    tools3000::ocr::OcrResult r;
    r.text = utf8Text;
    r.confidence = confidence;
    r.charBoxes = charBoxes;
    r.box = tools3000::ocr::OcrCrossBlockDedupPolicy::computeTightBox(charBoxes, cv::Rect{});
    return r;
}

} // namespace

TEST(OcrCrossBlockDedupPolicyTest, ReproducesIssue559ChineseBodyAndCapsuleTagDedup) {
    using namespace tools3000::ocr;

    // 精确还原 Issue #559：左正文框「好的弹出尺寸」与右侧彩色胶囊框「寸bug via-in-app」
    // 位于同一水平视觉带，右侧框因 DBNet unclip 左扩吃进了左侧末尾字「寸」（x 约 200..220）
    const std::vector<cv::Rect> leftBoxes = {
        {100, 40, 20, 22}, // 好
        {120, 40, 20, 22}, // 的
        {140, 40, 20, 22}, // 弹
        {160, 40, 20, 22}, // 出
        {180, 40, 20, 22}, // 尺
        {200, 40, 20, 22}, // 寸
    };
    const std::vector<cv::Rect> rightBoxes = {
        {202, 41, 19, 21}, // 寸 (DBNet 扩框重复识别，与左框「寸」高度重叠)
        {228, 42, 11, 20}, // b
        {239, 42, 11, 20}, // u
        {250, 42, 11, 20}, // g
        {261, 42,  6, 20}, // ' '
        {267, 42, 10, 20}, // v
        {277, 42,  6, 20}, // i
        {283, 42, 10, 20}, // a
        {293, 42,  7, 20}, // -
        {300, 42,  6, 20}, // i
        {306, 42, 10, 20}, // n
        {316, 42,  7, 20}, // -
        {323, 42, 10, 20}, // a
        {333, 42, 10, 20}, // p
        {343, 42, 10, 20}, // p
    };

    const OcrResult leftBlk = makeSyntheticBlockWithCharBoxes("好的弹出尺寸", leftBoxes, 0.97f);
    const OcrResult rightBlk = makeSyntheticBlockWithCharBoxes("寸bug via-in-app", rightBoxes, 0.95f);

    // 1. 纯策略层直接校验：剥离右侧框开头的孤立侵入字「寸」，保留左侧完整正文词组，charBoxes 1:1 严格对齐
    std::vector<OcrResult> directBlocks = {leftBlk, rightBlk};
    const size_t deduped = OcrCrossBlockDedupPolicy::deduplicateBlocks(directBlocks);
    ASSERT_EQ(deduped, 1u);
    ASSERT_EQ(directBlocks.size(), 2u);
    EXPECT_EQ(directBlocks[0].text, "好的弹出尺寸");
    EXPECT_EQ(directBlocks[1].text, "bug via-in-app");
    EXPECT_EQ(directBlocks[0].charBoxes.size(), OcrEngine::countUtf8Codepoints(directBlocks[0].text));
    EXPECT_EQ(directBlocks[1].charBoxes.size(), OcrEngine::countUtf8Codepoints(directBlocks[1].text));
    EXPECT_EQ(directBlocks[1].box.x, 228);

    // 2. 端到端通过 OcrEngine::assembleRecognizedBlocksWithLayout 校验：不再输出「寸bug」重复字符
    const auto assembled = OcrEngine::assembleRecognizedBlocksWithLayout({leftBlk, rightBlk});
    ASSERT_FALSE(assembled.empty());
    std::string combined;
    for (const auto& line : assembled) {
        EXPECT_EQ(line.charBoxes.size(), OcrEngine::countUtf8Codepoints(line.text));
        if (!combined.empty()) combined += "\n";
        combined += line.text;
    }
    EXPECT_NE(combined.find("好的弹出尺寸"), std::string::npos);
    EXPECT_NE(combined.find("bug via-in-app"), std::string::npos);
    EXPECT_EQ(combined.find("寸bug"), std::string::npos);
    EXPECT_EQ(combined.find("尺寸寸"), std::string::npos);
}

TEST(OcrCrossBlockDedupPolicyTest, DeduplicatesMultiCharOverlapAndStripsExposedBoundarySpace) {
    using namespace tools3000::ocr;

    // 1. 连续 2 字边界重叠 + 剥离后暴露孤立前导空格（「弹出尺寸」+「尺寸 bug」）
    const std::vector<cv::Rect> leftBoxes = {
        {100, 20, 20, 22}, // 弹
        {120, 20, 20, 22}, // 出
        {140, 20, 20, 22}, // 尺
        {160, 20, 20, 22}, // 寸
    };
    const std::vector<cv::Rect> rightBoxes = {
        {142, 21, 19, 21}, // 尺 (重叠)
        {161, 21, 19, 21}, // 寸 (重叠)
        {180, 21,  6, 21}, // ' ' (剥离后应同步剔除，避免留下孤立前导空格)
        {188, 22, 10, 20}, // b
        {198, 22, 10, 20}, // u
        {208, 22, 10, 20}, // g
    };
    std::vector<OcrResult> blocks = {
        makeSyntheticBlockWithCharBoxes("弹出尺寸", leftBoxes, 0.96f),
        makeSyntheticBlockWithCharBoxes("尺寸 bug", rightBoxes, 0.94f),
    };
    const size_t deduped = OcrCrossBlockDedupPolicy::deduplicateBlocks(blocks);
    ASSERT_EQ(deduped, 1u);
    ASSERT_EQ(blocks.size(), 2u);
    EXPECT_EQ(blocks[0].text, "弹出尺寸");
    EXPECT_EQ(blocks[1].text, "bug");
    EXPECT_EQ(blocks[1].charBoxes.size(), 3u);
    EXPECT_EQ(blocks[1].box.x, 188);

    // 2. 冗余单字碎片块被完全覆盖时自动安全移除，不留下空块
    std::vector<OcrResult> subsumed = {
        makeSyntheticBlockWithCharBoxes("弹出尺寸", leftBoxes, 0.96f),
        makeSyntheticBlockWithCharBoxes("寸", {{161, 20, 19, 22}}, 0.85f),
    };
    EXPECT_EQ(OcrCrossBlockDedupPolicy::deduplicateBlocks(subsumed), 1u);
    ASSERT_EQ(subsumed.size(), 1u);
    EXPECT_EQ(subsumed[0].text, "弹出尺寸");
}

TEST(OcrCrossBlockDedupPolicyTest, PreservesLegitimateReduplicatedWordsAndSeparateVerticalBands) {
    using namespace tools3000::ocr;

    // 1. 合法叠词「人人」「刚刚」分落相邻两块但像素不重叠（甚至紧贴 0px 或 1px 抗锯齿轻触）：绝不误删
    std::vector<OcrResult> adjacentNonOverlap = {
        makeSyntheticBlockWithCharBoxes(
            "人人", {{100, 30, 20, 22}, {120, 30, 20, 22}}, 0.96f),
        makeSyntheticBlockWithCharBoxes(
            "人刚刚", {{140, 30, 20, 22}, {160, 30, 20, 22}, {180, 30, 20, 22}}, 0.96f),
    };
    EXPECT_EQ(OcrCrossBlockDedupPolicy::deduplicateBlocks(adjacentNonOverlap), 0u);
    EXPECT_EQ(adjacentNonOverlap[0].text, "人人");
    EXPECT_EQ(adjacentNonOverlap[1].text, "人刚刚");

    // 2. 紧贴微触 2px（远低于 0.35 * 20 = 7px 与 0.65 * 20 = 13px 中心距阈值）：同样绝不误删
    std::vector<OcrResult> slightTouch = {
        makeSyntheticBlockWithCharBoxes("刚", {{100, 30, 20, 22}}, 0.95f),
        makeSyntheticBlockWithCharBoxes("刚好", {{118, 30, 20, 22}, {138, 30, 20, 22}}, 0.95f),
    };
    EXPECT_EQ(OcrCrossBlockDedupPolicy::deduplicateBlocks(slightTouch), 0u);
    EXPECT_EQ(slightTouch[0].text, "刚");
    EXPECT_EQ(slightTouch[1].text, "刚好");

    // 3. 上下不同视觉行（纵向无重叠）即使 X 相同且首尾同字，绝不误删
    std::vector<OcrResult> differentRows = {
        makeSyntheticBlockWithCharBoxes("尺寸", {{100, 20, 20, 22}, {120, 20, 20, 22}}, 0.95f),
        makeSyntheticBlockWithCharBoxes("寸步", {{120, 56, 20, 22}, {140, 56, 20, 22}}, 0.95f),
    };
    EXPECT_EQ(OcrCrossBlockDedupPolicy::deduplicateBlocks(differentRows), 0u);
    EXPECT_EQ(differentRows[0].text, "尺寸");
    EXPECT_EQ(differentRows[1].text, "寸步");
}

TEST(OcrWorkbenchRowSelectionDeleteTest, DocumentDeleteRowRangeSingleMultiEdgesAllUndoRedoAndProvenance) {
    using namespace tools3000::ocr;

    std::vector<OcrResult> ocrLines;
    for (int i = 0; i < 5; ++i) {
        OcrResult line;
        line.text = "Row " + std::to_string(i + 1);
        line.box = cv::Rect(10, 10 + i * 28, 120, 20);
        line.confidence = 0.98f;
        ocrLines.push_back(std::move(line));
    }
    // 第 3 行（索引 2）前带显式段落空行，校验 paragraphBreakBefore 维护
    const std::string raw = "Row 1\nRow 2\n\nRow 3\nRow 4\nRow 5";

    OcrWorkbenchDocument doc;
    doc.load(ocrLines, raw, OcrTextSource::Body, OcrEngine::kLineBreakModePreserve, false);
    ASSERT_EQ(doc.rowCount(), 5u);
    EXPECT_TRUE(doc.rows()[2].paragraphBreakBefore);

    // 越界调用安全返回 false 且绝不入 Undo 栈
    EXPECT_FALSE(doc.deleteRowRange(-3, -1).changed);
    EXPECT_FALSE(doc.deleteRowRange(10, 12).changed);
    EXPECT_FALSE(doc.canUndo());

    // 1. 删除带段隔的第 2 行（索引 2，即 "Row 3"）：顺延顶上的 "Row 4" 继承段隔且溯源精确保留
    const auto d1 = doc.deleteRowRange(2, 2);
    ASSERT_TRUE(d1.changed);
    EXPECT_EQ(d1.firstAffectedRow, 2);
    EXPECT_EQ(doc.rowCount(), 4u);
    EXPECT_EQ(doc.rows()[2].text, L"Row 4");
    EXPECT_TRUE(doc.rows()[2].paragraphBreakBefore);
    EXPECT_EQ(doc.ocrLinesForTextRow(2), std::vector<int>{3});
    EXPECT_EQ(doc.textUtf8(), "Row 1\nRow 2\n\nRow 4\nRow 5");
    EXPECT_TRUE(doc.canUndo());

    // 2. 删除首行（索引 0）并支持倒序参数多行连删（2..1 等价 1..2）
    const auto d2 = doc.deleteRowRange(0, 0);
    ASSERT_TRUE(d2.changed);
    EXPECT_EQ(d2.firstAffectedRow, 0);
    ASSERT_EQ(doc.rowCount(), 3u);
    EXPECT_EQ(doc.rows()[0].text, L"Row 2");
    EXPECT_FALSE(doc.rows()[0].paragraphBreakBefore);

    const auto d3 = doc.deleteRowRange(2, 1); // 倒序删除 "Row 4" 与 "Row 5"（末行区间）
    ASSERT_TRUE(d3.changed);
    EXPECT_EQ(d3.firstAffectedRow, 0); // 删到末行时落点回退到新末行 0
    ASSERT_EQ(doc.rowCount(), 1u);
    EXPECT_EQ(doc.rows()[0].text, L"Row 2");

    // 3. 删光最后一行：安全退回空文档且不越界崩溃，仍支持 Undo 与还原原文
    const auto d4 = doc.deleteRowRange(0, 0);
    ASSERT_TRUE(d4.changed);
    EXPECT_EQ(d4.firstAffectedRow, -1);
    EXPECT_EQ(d4.lastAffectedRow, -1);
    EXPECT_FALSE(d4.newCaret.isValid());
    EXPECT_EQ(doc.rowCount(), 0u);
    EXPECT_TRUE(doc.textUtf8().empty());
    EXPECT_TRUE(doc.canRestoreOriginal());
    EXPECT_FALSE(doc.deleteRowRange(0, 0).changed);

    // 4. 逐级 Ctrl+Z 撤销与 Ctrl+Y 重做 100% 精确往返
    ASSERT_TRUE(doc.undo());
    EXPECT_EQ(doc.rowCount(), 1u);
    EXPECT_EQ(doc.rows()[0].text, L"Row 2");

    ASSERT_TRUE(doc.undo());
    EXPECT_EQ(doc.rowCount(), 3u);

    ASSERT_TRUE(doc.undo());
    EXPECT_EQ(doc.rowCount(), 4u);

    ASSERT_TRUE(doc.undo());
    EXPECT_EQ(doc.rowCount(), 5u);
    EXPECT_EQ(doc.textUtf8(), raw);
    EXPECT_FALSE(doc.canUndo());

    ASSERT_TRUE(doc.redo());
    EXPECT_EQ(doc.rowCount(), 4u);
    EXPECT_EQ(doc.rows()[2].text, L"Row 4");
}

TEST(OcrWorkbenchRowSelectionDeleteTest, WindowRowSelectionDeleteSmoothAdvanceEscAndCtrlShiftK) {
    using namespace tools3000::ocr;

    struct ScopedWinCleanup {
        ~ScopedWinCleanup() { OcrResultWindow::instance().cleanup(); }
    } cleanupGuard;

    auto& win = OcrResultWindow::instance();
    win.showResult("Alpha\nBeta\nGamma\nDelta\nEpsilon");
    ASSERT_NE(win.hwnd(), nullptr);
    ASSERT_EQ(win.lineCount(), 5u);

    // 1. 单击行号选中第 2 行（索引 1 -> "Beta"），Shift 连选至第 4 行（索引 3 -> "Delta"）
    win.selectRow(1, false);
    EXPECT_TRUE(win.hasRowSelection());
    EXPECT_EQ(win.selectedRowStart(), 1);
    EXPECT_EQ(win.selectedRowEnd(), 1);
    EXPECT_EQ(win.effectiveCopyTextUtf8(), "Beta");

    win.selectRow(3, true);
    EXPECT_EQ(win.selectedRowStart(), 1);
    EXPECT_EQ(win.selectedRowEnd(), 3);
    EXPECT_EQ(win.selectedRowsTextUtf8(), "Beta\r\nGamma\r\nDelta");
    EXPECT_EQ(win.effectiveCopyTextUtf8(), "Beta\r\nGamma\r\nDelta");

    // 2. 键盘 ↑/↓ 与 Shift+↑/↓ 在行选态微调选中行
    win.moveRowSelection(-1, true); // 焦点从 3 退回 2，区间变为 [1..2]
    EXPECT_EQ(win.selectedRowStart(), 1);
    EXPECT_EQ(win.selectedRowEnd(), 2);
    win.moveRowSelection(1, false); // 非 Shift 按 ↓ 从区间底端下移并收拢到单行 3 ("Delta")
    EXPECT_EQ(win.selectedRowStart(), 3);
    EXPECT_EQ(win.selectedRowEnd(), 3);

    // 3. 真实派发 WM_KEYDOWN(VK_ESCAPE)：优先取消整行选中，绝不误关窗口
    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_ESCAPE, 0);
    EXPECT_FALSE(win.hasRowSelection());
    EXPECT_NE(IsWindowVisible(win.hwnd()), FALSE);

    // 4. 整行选中后连按 Backspace / Delete：物理删行并平滑顺延选中下一行，删末行落到新末行
    win.selectRow(1, false); // 选中 "Beta"
    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_BACK, 0);
    ASSERT_EQ(win.lineCount(), 4u);
    EXPECT_EQ(win.currentTextUtf8(), "Alpha\nGamma\nDelta\nEpsilon");
    EXPECT_TRUE(win.hasRowSelection());
    EXPECT_EQ(win.selectedRowStart(), 1); // 自动顺延至原下一行 "Gamma"
    EXPECT_EQ(win.selectedRowsTextUtf8(), "Gamma");

    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_DELETE, 0); // 再按 Delete 连续清扫 "Gamma"
    ASSERT_EQ(win.lineCount(), 3u);
    EXPECT_EQ(win.currentTextUtf8(), "Alpha\nDelta\nEpsilon");
    EXPECT_TRUE(win.hasRowSelection());
    EXPECT_EQ(win.selectedRowStart(), 1); // 顺延至 "Delta"

    win.selectRow(2, false); // 选中末行 "Epsilon" 后删除，顺延落到新末行索引 1 ("Delta")
    SendMessageW(win.hwnd(), WM_KEYDOWN, VK_BACK, 0);
    ASSERT_EQ(win.lineCount(), 2u);
    EXPECT_EQ(win.currentTextUtf8(), "Alpha\nDelta");
    EXPECT_TRUE(win.hasRowSelection());
    EXPECT_EQ(win.selectedRowStart(), 1);

    // 5. 离屏真实 D2D 渲染带整行选中高亮（验证主题强调色底纹 + 左侧竖条渲染零崩溃）
    const cv::Mat renderedSelected = win.renderToBgraForTest(640, 420);
    EXPECT_FALSE(renderedSelected.empty());

    // 6. 撤销/重做与普通字符选区态下 Ctrl+Shift+K 删行验证
    ASSERT_TRUE(win.undoEdit());
    EXPECT_EQ(win.lineCount(), 3u);
    EXPECT_EQ(win.currentTextUtf8(), "Alpha\nDelta\nEpsilon");

    // 切入字符选区（自动退出整行选中态），执行 deleteCurrentOrSelectedLines (Ctrl+Shift+K)
    win.setSelectionRange({0, 1}, {1, 2});
    EXPECT_FALSE(win.hasRowSelection());
    ASSERT_TRUE(win.deleteCurrentOrSelectedLines());
    EXPECT_EQ(win.lineCount(), 1u);
    EXPECT_EQ(win.currentTextUtf8(), "Epsilon");

    // 删光最后一行后离屏渲染空状态同样零崩溃，且可一键 Ctrl+Z 撤销恢复
    ASSERT_TRUE(win.deleteCurrentOrSelectedLines());
    EXPECT_EQ(win.lineCount(), 0u);
    EXPECT_TRUE(win.currentTextUtf8().empty());
    EXPECT_FALSE(win.hasRowSelection());
    const cv::Mat renderedEmpty = win.renderToBgraForTest(640, 420);
    EXPECT_FALSE(renderedEmpty.empty());

    ASSERT_TRUE(win.undoEdit());
    EXPECT_EQ(win.lineCount(), 1u);
    EXPECT_EQ(win.currentTextUtf8(), "Epsilon");
}

// ─────────────────────────────────────────────────────────────────────────────
// GitHub Issue #566 专项防回退单测：
//   「文本 (Text)」页上下文感知顶栏（「翻译文本 / 显示原文」+「贴为文本」DIP 卡片贴图），
//   消除次级栏重复「译文」胶囊，同时保持「原位 / 对照」页原图翻译与原图贴图不变。
// ─────────────────────────────────────────────────────────────────────────────

TEST(OcrWorkbenchContextAwareTopBarTest, TextModeRemovesDuplicateSubBarTranslatePillAndUpdatesTopBarLabels) {
    using namespace tools3000::ocr;

    struct ScopedWinCleanup {
        ~ScopedWinCleanup() { OcrResultWindow::instance().cleanup(); }
    } cleanupGuard;

    auto& win = OcrResultWindow::instance();
    OcrWorkbenchPayload payload{};
    payload.sourceImage = cv::Mat(180, 320, CV_8UC3, cv::Scalar(240, 240, 240));
    OcrResult line1{};
    line1.text = "Hello world";
    line1.box = cv::Rect(20, 20, 140, 24);
    line1.confidence = 0.98f;
    payload.lines = {line1};
    payload.fullText = "Hello world";
    payload.onPinToDesktop = [](const RECT&, const OcrWorkbenchTranslation*) { return true; };
    payload.onPinTextToDesktop = [](const std::wstring&, const RECT&) { return true; };
    payload.onRequestTranslate = [](uint64_t, const std::string&, OcrWorkbenchPayload::TranslateDeliverFn) {};
    payload.onRequestTranslateText = [](uint64_t, const std::string&, const std::string&,
                                        OcrWorkbenchPayload::TextTranslateDeliverFn deliver) {
        deliver(true, "你好世界", L"中文", {});
    };

    win.showWorkbenchResult(payload, nullptr);
    ASSERT_NE(win.hwnd(), nullptr);

    // 1. 「对照 (Split)」页：保留次级文本工具栏「译文」胶囊，顶栏维持原图「翻译 / 转为贴图」语义
    win.setViewMode(OcrViewMode::Split, /*persist=*/false);
    const cv::Mat splitFrame = win.renderToBgraForTest(960, 600);
    ASSERT_FALSE(splitFrame.empty());
    EXPECT_TRUE(win.hasTextSubBarTranslatePill());
    EXPECT_TRUE(win.hasRenderedTextTranslatePillForTest());
    EXPECT_EQ(win.resolveTopBarTranslateLabel(/*chinese=*/true), L"翻译");
    EXPECT_EQ(win.resolveTopBarTranslateLabel(/*chinese=*/false), L"Translate");
    EXPECT_EQ(win.resolveTopBarPinLabel(/*chinese=*/true), L"转为贴图");
    EXPECT_EQ(win.resolveTopBarPinLabel(/*chinese=*/false), L"Pin");

    // 2. 「文本 (Text)」页：移除次级栏重复「译文」胶囊，顶栏升级为诚实自解释「翻译文本 / 贴为文本」
    win.setViewMode(OcrViewMode::Text, /*persist=*/false);
    const cv::Mat textFrame = win.renderToBgraForTest(960, 600);
    ASSERT_FALSE(textFrame.empty());
    EXPECT_FALSE(win.hasTextSubBarTranslatePill());
    EXPECT_FALSE(win.hasRenderedTextTranslatePillForTest());
    EXPECT_EQ(win.resolveTopBarTranslateLabel(/*chinese=*/true), L"翻译文本");
    EXPECT_EQ(win.resolveTopBarTranslateLabel(/*chinese=*/false), L"Translate Text");
    EXPECT_EQ(win.resolveTopBarPinLabel(/*chinese=*/true), L"贴为文本");
    EXPECT_EQ(win.resolveTopBarPinLabel(/*chinese=*/false), L"Pin as Text");
    EXPECT_GT(win.translateButtonRect().right, win.translateButtonRect().left);
    EXPECT_GT(win.pinButtonRect().right, win.pinButtonRect().left);
}

TEST(OcrWorkbenchContextAwareTopBarTest, TextModeRoutesToTextTranslateAndPinTextWhileInPlaceSplitRouteToImage) {
    using namespace tools3000::ocr;

    struct ScopedWinCleanup {
        ~ScopedWinCleanup() { OcrResultWindow::instance().cleanup(); }
    } cleanupGuard;

    int imageTranslateCalls = 0;
    int textTranslateCalls = 0;
    std::string lastTextTranslateInput;
    int imagePinCalls = 0;
    int textPinCalls = 0;
    std::wstring lastPinnedText;

    auto makePayload = [&](bool withImage, const std::string& initialText) {
        OcrWorkbenchPayload payload{};
        if (withImage) {
            payload.sourceImage = cv::Mat(180, 320, CV_8UC3, cv::Scalar(240, 240, 240));
            OcrResult line1{};
            line1.text = initialText;
            line1.box = cv::Rect(20, 20, 140, 24);
            line1.confidence = 0.98f;
            payload.lines = {line1};
        }
        payload.fullText = initialText;
        payload.onPinToDesktop = [&](const RECT&, const OcrWorkbenchTranslation*) {
            ++imagePinCalls;
            return true;
        };
        payload.onPinTextToDesktop = [&](const std::wstring& text, const RECT&) {
            ++textPinCalls;
            lastPinnedText = text;
            return true;
        };
        payload.onRequestTranslate = [&](uint64_t, const std::string&, OcrWorkbenchPayload::TranslateDeliverFn deliver) {
            ++imageTranslateCalls;
            OcrWorkbenchTranslation tr{};
            tr.translatedImage = cv::Mat(180, 320, CV_8UC3, cv::Scalar(220, 230, 250));
            tr.translatedText = "IMAGE_TRANSLATED";
            tr.targetLangLabel = L"中文";
            deliver(true, std::move(tr), {});
        };
        payload.onRequestTranslateText = [&](uint64_t, const std::string& srcUtf8, const std::string&,
                                             OcrWorkbenchPayload::TextTranslateDeliverFn deliver) {
            ++textTranslateCalls;
            lastTextTranslateInput = srcUtf8;
            deliver(true, "TRANSLATED:" + srcUtf8, L"中文", {});
        };
        return payload;
    };

    auto& win = OcrResultWindow::instance();
    win.showWorkbenchResult(makePayload(/*withImage=*/true, "Original line 1\nNoise line 2"), nullptr);
    ASSERT_NE(win.hwnd(), nullptr);

    // 1. 切到「文本」页并编辑文本（删除干扰行），验证顶栏「翻译文本」仅走纯文本翻译且不跳回原位图片页
    win.setViewMode(OcrViewMode::Text, /*persist=*/false);
    win.selectRow(1, false);
    ASSERT_TRUE(win.deleteSelectedRows());
    EXPECT_EQ(win.currentTextUtf8(), "Original line 1");

    ASSERT_TRUE(win.triggerTopBarTranslate());
    EXPECT_EQ(textTranslateCalls, 1);
    EXPECT_EQ(imageTranslateCalls, 0);
    EXPECT_EQ(lastTextTranslateInput, "Original line 1");
    EXPECT_EQ(win.viewMode(), OcrViewMode::Text);
    EXPECT_TRUE(win.isTextPaneShowingTranslated());
    EXPECT_EQ(win.currentTextUtf8(), "TRANSLATED:Original line 1");
    EXPECT_EQ(win.resolveTopBarTranslateLabel(/*chinese=*/true), L"显示原文");
    EXPECT_EQ(win.resolveTopBarTranslateLabel(/*chinese=*/false), L"Show Original");

    // 2. 译文态下点击顶栏「贴为文本」：调用 onPinTextToDesktop 传入当前译文，不调用原图贴图 onPinToDesktop
    ASSERT_TRUE(win.triggerTopBarPin());
    EXPECT_EQ(textPinCalls, 1);
    EXPECT_EQ(imagePinCalls, 0);
    EXPECT_EQ(lastPinnedText, L"TRANSLATED:Original line 1");

    // 3. 重新打开并验证再次点击「显示原文」回原文，再编辑后「贴为文本」传入最新编辑文本
    win.showWorkbenchResult(makePayload(/*withImage=*/true, "Edited source"), nullptr);
    win.setViewMode(OcrViewMode::Text, /*persist=*/false);
    ASSERT_TRUE(win.triggerTopBarTranslate());
    ASSERT_TRUE(win.isTextPaneShowingTranslated());
    ASSERT_TRUE(win.triggerTopBarTranslate()); // 点击「显示原文」切回原文
    EXPECT_FALSE(win.isTextPaneShowingTranslated());
    EXPECT_EQ(win.currentTextUtf8(), "Edited source");
    EXPECT_EQ(win.resolveTopBarTranslateLabel(/*chinese=*/true), L"翻译文本");

    // 历史快照切换后 onPinTextToDesktop 不丢失
    ASSERT_GE(win.historyCount(), 2u);
    ASSERT_TRUE(win.switchToHistory(0));
    win.setViewMode(OcrViewMode::Text, /*persist=*/false);
    ASSERT_TRUE(win.triggerTopBarPin());
    EXPECT_EQ(textPinCalls, 2);
    EXPECT_EQ(imagePinCalls, 0);

    // 4. 无底图纯文本模式：只要存在 onPinTextToDesktop 且文本非空，「贴为文本」同样可用；删光后安全拒绝空贴图
    win.showWorkbenchResult(makePayload(/*withImage=*/false, "Pure text only"), nullptr);
    EXPECT_FALSE(win.hasWorkbenchImage());
    const cv::Mat pureTextFrame = win.renderToBgraForTest(720, 420);
    ASSERT_FALSE(pureTextFrame.empty());
    EXPECT_GT(win.pinButtonRect().right, win.pinButtonRect().left);
    EXPECT_GT(win.translateButtonRect().right, win.translateButtonRect().left);
    win.selectRow(0, false);
    ASSERT_TRUE(win.deleteSelectedRows());
    EXPECT_FALSE(win.triggerTopBarPin()); // 空文本绝不生成空贴图
    EXPECT_EQ(textPinCalls, 2);

    // 5. 「原位 (InPlace)」与「对照 (Split)」模式：顶栏保持原图视觉翻译与原图贴图路由
    win.showWorkbenchResult(makePayload(/*withImage=*/true, "Image mode text"), nullptr);
    win.setViewMode(OcrViewMode::Split, /*persist=*/false);
    ASSERT_TRUE(win.triggerTopBarTranslate());
    EXPECT_EQ(imageTranslateCalls, 1);
    EXPECT_EQ(textTranslateCalls, 2);
    ASSERT_TRUE(win.triggerTopBarPin());
    EXPECT_EQ(imagePinCalls, 1);
    EXPECT_EQ(textPinCalls, 2);

    win.showWorkbenchResult(makePayload(/*withImage=*/true, "InPlace mode text"), nullptr);
    win.setViewMode(OcrViewMode::InPlace, /*persist=*/false);
    ASSERT_TRUE(win.triggerTopBarPin());
    EXPECT_EQ(imagePinCalls, 2);
    EXPECT_EQ(textPinCalls, 2);
}
