#include "capture/editor/ScrollPanCanvas.h"
#include "capture/editor/ScrollCapture.h"
#include "capture/core/CaptureBackend.h"
#include <gtest/gtest.h>

namespace tools3000::capture {
using PanResult = ScrollPanCanvas::Result;

TEST(ScrollPanTest, HorizontalBacktrackingAndLeftExpansion) {
    cv::Mat doc(240, 960, CV_8UC3);
    cv::RNG(784).fill(doc, cv::RNG::UNIFORM, 0, 255);
    ScrollPanCanvas canvas;
    for (int x : {180, 430, 560, 330, 180, 0})
        ASSERT_EQ(canvas.add(doc(cv::Rect(x, 0, 400, 240)), true, 1000000), PanResult::Updated) << x;
    EXPECT_EQ(cv::norm(canvas.image(), doc, cv::NORM_INF), 0);
}

TEST(ScrollPanTest, SparseSpreadsheetWithRepeatedGridLines) {
    cv::Mat doc(780, 2840, CV_8UC3, cv::Scalar::all(255));
    for (int x = 0; x < doc.cols; x += 130) {
        cv::line(doc, {x,0}, {x,doc.rows-1}, cv::Scalar::all(182));
        for (int y = 0; y < doc.rows; y += 32) {
            if (x == 0) cv::line(doc, {0,y}, {doc.cols-1,y}, cv::Scalar::all(182));
            if ((x/130 + y/32) % 3 == 0)
                cv::putText(doc, std::to_string((x + 7) * (y + 9)), {x + 10,y + 22},
                            cv::FONT_HERSHEY_SIMPLEX, 0.55, cv::Scalar::all(32), 1, cv::LINE_AA);
        }
    }
    ScrollPanCanvas canvas;
    for (int x : {0, 91, 480, 637, 920})
        ASSERT_EQ(canvas.add(doc(cv::Rect(x,0,1920,780)), true, 8000000), PanResult::Updated) << x;
    EXPECT_EQ(cv::norm(canvas.image(), doc, cv::NORM_INF), 0);
}

TEST(ScrollPanTest, DiagonalHolesRemainWhiteAndBlankFramesDoNotAdvance) {
    cv::Mat doc(390, 510, CV_8UC3);
    cv::RNG(182).fill(doc, cv::RNG::UNIFORM, 0, 255);
    ScrollPanCanvas canvas;
    const cv::Rect first(0, 0, 400, 300), last(110, 90, 400, 300);
    ASSERT_EQ(canvas.add(doc(first), false, 800000), PanResult::Updated);
    EXPECT_EQ(canvas.add(cv::Mat(first.size(), CV_8UC3, cv::Scalar::all(0)), false, 800000), PanResult::Lost);
    ASSERT_EQ(canvas.add(doc(last), false, 800000), PanResult::Updated);
    cv::Mat expected(doc.size(), CV_8UC3, cv::Scalar::all(255));
    doc(first).copyTo(expected(first));
    doc(last).copyTo(expected(last));
    EXPECT_EQ(cv::norm(canvas.image(), expected, cv::NORM_INF), 0);
}

TEST(ScrollPanTest, BidirectionalGridAndDiagonalAtScaledResolution) {
    cv::Mat doc(820, 1370, CV_8UC3);
    cv::RNG(99).fill(doc, cv::RNG::UNIFORM, 0, 255);
    ScrollPanCanvas canvas;
    for (cv::Point p : {cv::Point(207, 98), {0, 0}, {410, 0}, {410, 280}, {0, 280}})
        ASSERT_EQ(canvas.add(doc(cv::Rect(p, cv::Size(960,540))), false, 5000000), PanResult::Updated) << p;
    EXPECT_EQ(cv::norm(canvas.image(), doc, cv::NORM_INF), 0);
}

TEST(ScrollPanTest, FailedMatchesAndLimitsDoNotPoisonReference) {
    cv::Mat doc(600, 800, CV_8UC3);
    cv::RNG(118).fill(doc, cv::RNG::UNIFORM, 0, 255);
    ScrollPanCanvas canvas;
    auto add = [&](int x, int y, size_t budget = 1000000) {
        return canvas.add(doc(cv::Rect(x, y, 320, 200)), true, budget);
    };
    ASSERT_EQ(add(0,0), PanResult::Updated);
    EXPECT_EQ(add(0,0), PanResult::Unchanged);
    EXPECT_EQ(add(0,90), PanResult::Lost);
    EXPECT_EQ(add(420,310), PanResult::Lost);
    EXPECT_EQ(add(140,0,200000), PanResult::Limit);
    EXPECT_EQ(cv::norm(canvas.image(), doc(cv::Rect(0,0,320,200)), cv::NORM_INF), 0);
    ASSERT_EQ(add(100,0), PanResult::Updated);
    EXPECT_EQ(cv::norm(canvas.image(), doc(cv::Rect(0,0,420,200)), cv::NORM_INF), 0);
}
TEST(ScrollPanTest, ManualPanWorkerPublishesPreviewAndDeliversTheSamePixels) {
    class Backend final : public ICaptureBackend {
        CaptureBackendInfo info_{"memory", "pan test", true, false, {}};
        cv::Mat doc_;
        int step_ = 0;
    public:
        explicit Backend(cv::Mat doc) : doc_(std::move(doc)) {}
        const CaptureBackendInfo& info() const noexcept override { return info_; }
        bool initialize(const CaptureRegion&, std::string&) override { return true; }
        bool capture(CaptureFrameView& view, std::string&) override {
            const int x = std::min(step_++, 2) * 120;
            view = {doc_.ptr(0) + 3*x, int(doc_.step), 360, 240, CapturePixelFormat::Bgr24};
            return true;
        }
        void releaseFrame() noexcept override {}
        void shutdown() noexcept override {}
    };
    cv::Mat doc(240, 600, CV_8UC3, cv::Scalar::all(250));
    for (int y = 30; y < doc.rows; y += 30)
        cv::putText(doc, std::to_string(y) + "   Scroll horizontally   123 456 789",
                    {10, y}, cv::FONT_HERSHEY_SIMPLEX, 0.8, cv::Scalar::all(20), 1, cv::LINE_AA);
    auto& capture = ScrollCapture::instance();
    ScrollCaptureResult result;
    int previews = 0;
    ScrollFilmstripSnapshot strip;
    setCaptureBackendFactoryForTesting([&] { return std::make_unique<Backend>(doc); });
    capture.setProgressCallback([&](const cv::Mat&, int n) {
        ++previews;
        capture.notifyUserManualWheelInput();
        if (n == 3) {
            capture.copyFilmstripSnapshot(strip);
            capture.requestFinish(ScrollFinishAction::Copy);
        }
    });
    capture.setCompletionCallback([&](const ScrollCaptureResult& value) { result = value; });
    ScrollCaptureOptions options;
    options.captureRect = {0, 0, 360, 240};
    options.mode = ScrollMode::Horizontal;
    capture.start(options);
    for (int i = 0; i < 300 && capture.isRunning(); ++i)
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    capture.stop(ScrollFinishAction::Copy);
    capture.setProgressCallback({});
    capture.setCompletionCallback({});
    setCaptureBackendFactoryForTesting({});
    ASSERT_TRUE(result.success);
    EXPECT_EQ(previews, 3);
    EXPECT_EQ(result.frameCount, 3);
    EXPECT_EQ(strip.fullWidth, doc.cols);
    EXPECT_EQ(strip.fullHeight, doc.rows);
    ASSERT_EQ(result.stitchedImage.size(), doc.size());
    EXPECT_EQ(cv::norm(result.stitchedImage, doc, cv::NORM_INF), 0);
}

TEST(ScrollPanTest, Issue383OmniPanResistsFixedHeaderOverlayCursorAndClearTypeNoise) {
    // 构造大尺寸高信息密度 2D 地图/表格文档（1280x960），视口 640x480
    cv::Mat doc(960, 1280, CV_8UC3, cv::Scalar(248, 250, 252));
    for (int y = 20; y < doc.rows; y += 36) {
        cv::line(doc, {0, y}, {doc.cols - 1, y}, cv::Scalar(210, 215, 222), 1);
    }
    for (int x = 20; x < doc.cols; x += 80) {
        cv::line(doc, {x, 0}, {x, doc.rows - 1}, cv::Scalar(210, 215, 222), 1);
    }
    for (int y = 44; y < doc.rows - 20; y += 56) {
        for (int x = 24; x < doc.cols - 110; x += 140) {
            const int hash = (x * 7 + y * 13) % 997;
            cv::rectangle(doc, {x, y - 22, 26, 20}, cv::Scalar((hash * 3) % 200, (hash * 5) % 200, (hash * 11) % 200), cv::FILLED);
            cv::putText(doc, "C" + std::to_string(x) + "_" + std::to_string(y), {x + 30, y - 6},
                        cv::FONT_HERSHEY_SIMPLEX, 0.45, cv::Scalar(30, 35, 45), 1, cv::LINE_AA);
        }
    }

    auto makeViewportWithInterference = [&](int vx, int vy, int stepIdx) {
        cv::Mat frame = doc(cv::Rect(vx, vy, 640, 480)).clone();
        // 1. 模拟网页顶部 44px 固定吸顶导航栏（随滚动纹丝不动）
        cv::rectangle(frame, {0, 0, 640, 44}, cv::Scalar(34, 38, 46), cv::FILLED);
        cv::putText(frame, "FIXED TOP NAVBAR · TOOLS3000", {18, 28},
                    cv::FONT_HERSHEY_SIMPLEX, 0.58, cv::Scalar(238, 242, 248), 1, cv::LINE_AA);
        // 2. 模拟右下角固定悬浮按钮/小地图控件
        cv::rectangle(frame, {564, 404, 64, 64}, cv::Scalar(242, 244, 248), cv::FILLED);
        cv::rectangle(frame, {564, 404, 64, 64}, cv::Scalar(160, 170, 185), 1);
        cv::putText(frame, "+/-", {578, 442}, cv::FONT_HERSHEY_SIMPLEX, 0.6, cv::Scalar(40, 48, 60), 2);
        // 3. 模拟每帧移动的鼠标指针（高对比黑边白芯箭头块）
        const int cx = 220 + (stepIdx * 37) % 180;
        const int cy = 180 + (stepIdx * 29) % 140;
        cv::rectangle(frame, {cx, cy, 18, 24}, cv::Scalar(255, 255, 255), cv::FILLED);
        cv::rectangle(frame, {cx, cy, 18, 24}, cv::Scalar(12, 12, 12), 2);
        // 4. 模拟轻微 ClearType 次像素抖动（+/- 2 灰度）
        cv::Mat noise(frame.size(), CV_8SC3);
        cv::RNG(1000 + stepIdx).fill(noise, cv::RNG::UNIFORM, -2, 3);
        cv::Mat f16, n16;
        frame.convertTo(f16, CV_16SC3);
        noise.convertTo(n16, CV_16SC3);
        cv::add(f16, n16, f16);
        f16.convertTo(frame, CV_8UC3);
        return frame;
    };

    ScrollPanCanvas canvas;
    const std::vector<cv::Point> path = {
        {0, 0}, {160, 0}, {320, 0}, {480, 0},
        {480, 160}, {480, 320}, {320, 320}, {160, 320}, {0, 320}
    };
    int updatedCount = 0;
    for (size_t i = 0; i < path.size(); ++i) {
        const auto res = canvas.add(makeViewportWithInterference(path[i].x, path[i].y, static_cast<int>(i)),
                                    /*horizontalOnly=*/false, 12000000);
        ASSERT_EQ(res, PanResult::Updated) << "step " << i << " at (" << path[i].x << "," << path[i].y << ")";
        ++updatedCount;
    }
    EXPECT_EQ(updatedCount, static_cast<int>(path.size()));
    EXPECT_GE(canvas.image().cols, 1100);
    EXPECT_GE(canvas.image().rows, 780);
}

TEST(ScrollPanTest, Issue383OmniPanReanchorsToCanvasAfterFastJumpAndReturn) {
    cv::Mat doc(720, 1200, CV_8UC3);
    cv::RNG(2026).fill(doc, cv::RNG::UNIFORM, 0, 255);
    ScrollPanCanvas canvas;
    ASSERT_EQ(canvas.add(doc(cv::Rect(0, 0, 420, 300)), false, 6000000), PanResult::Updated);
    ASSERT_EQ(canvas.add(doc(cv::Rect(180, 0, 420, 300)), false, 6000000), PanResult::Updated);
    // 模拟瞬间大跳跃（完全无重叠）触发 Lost
    EXPECT_EQ(canvas.add(doc(cv::Rect(760, 410, 420, 300)), false, 6000000), PanResult::Lost);
    // 随后用户滑回已拼画布的任意邻域（哪怕不在上一帧附近，例如回到 x=0 向下滑动），应通过画布局部重锚无缝续接
    ASSERT_EQ(canvas.add(doc(cv::Rect(0, 120, 420, 300)), false, 6000000), PanResult::Updated);
    EXPECT_GE(canvas.image().cols, 600);
    EXPECT_GE(canvas.image().rows, 420);
}

TEST(ScrollPanTest, ScrollModeManualStartsPollingWorkerAndStitchesFrames) {
    class VerticalManualBackend final : public ICaptureBackend {
        CaptureBackendInfo info_{"memory", "manual vertical test", true, false, {}};
        cv::Mat doc_;
        std::atomic<int> step_{0};
    public:
        explicit VerticalManualBackend(cv::Mat doc) : doc_(std::move(doc)) {}
        const CaptureBackendInfo& info() const noexcept override { return info_; }
        bool initialize(const CaptureRegion&, std::string&) override { return true; }
        bool capture(CaptureFrameView& view, std::string&) override {
            const int s = (std::min)(step_.fetch_add(1), 3);
            const int y = s * 110;
            view = {doc_.ptr(y), static_cast<int>(doc_.step), 360, 260, CapturePixelFormat::Bgr24};
            return true;
        }
        void releaseFrame() noexcept override {}
        void shutdown() noexcept override {}
    };

    cv::Mat doc(640, 360, CV_8UC3, cv::Scalar(250, 251, 253));
    for (int y = 26; y < doc.rows; y += 26) {
        cv::putText(doc, "Manual Scroll Row #" + std::to_string(y) + " · UniqueData_" + std::to_string(y * 17),
                    {12, y}, cv::FONT_HERSHEY_SIMPLEX, 0.52, cv::Scalar(22, 26, 34), 1, cv::LINE_AA);
    }

    auto& capture = ScrollCapture::instance();
    ScrollCaptureResult result;
    setCaptureBackendFactoryForTesting([&] { return std::make_unique<VerticalManualBackend>(doc); });
    capture.setProgressCallback([&](const cv::Mat&, int n) {
        capture.notifyUserManualWheelInput();
        if (n >= 3) {
            capture.requestFinish(ScrollFinishAction::Copy);
        }
    });
    capture.setCompletionCallback([&](const ScrollCaptureResult& value) { result = value; });

    ScrollCaptureOptions options;
    options.captureRect = {0, 0, 360, 260};
    options.mode = ScrollMode::Manual;
    options.manualBackgroundPolling = true;
    options.forceManualPollForMemoryTest = true;
    capture.start(options);
    for (int i = 0; i < 400 && capture.isRunning(); ++i) {
        std::this_thread::sleep_for(std::chrono::milliseconds(10));
    }
    capture.stop(ScrollFinishAction::Copy);
    capture.setProgressCallback({});
    capture.setCompletionCallback({});
    setCaptureBackendFactoryForTesting({});

    ASSERT_TRUE(result.success) << result.errorMessage;
    EXPECT_GE(result.frameCount, 3);
    EXPECT_GT(result.stitchedImage.rows, 360);
}
} // namespace tools3000::capture
