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
#include "ocr/OcrResultWindowHelpers.h"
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
