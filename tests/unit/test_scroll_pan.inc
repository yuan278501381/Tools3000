#include "capture/ScrollPanCanvas.h"
#include "capture/ScrollCapture.h"
#include "capture/CaptureBackend.h"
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
} // namespace tools3000::capture
