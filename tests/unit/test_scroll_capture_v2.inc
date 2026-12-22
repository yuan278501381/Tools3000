// ─────────────────────────────────────────────────────────────────────────────
// test_scroll_capture_v2.inc — 滚动截图 2.0 四大核心能力离线防回退单元测试
//
// 覆盖范围:
//   1. 纵向双向世界坐标追踪（先下滚 -> 中间回看零重复 -> 越顶前插补帧 + 内存/磁盘溢出 + 裁切点平移 + 撤销）
//   2. 纵向静态左右侧栏检测与无痕抑制（72px 深色左栏 + 1px 竖分隔线，第 2~N 段零重复文字 + 纯滚动零误伤）
//   3. 横向/全向 First-Write-Wins 脏像素免疫、零冗余撤销点、四向越界扩容与 0.25x 多尺度全局重定位
//   4. 迷你地图 / 胶片舱实时视口雷达几何映射与反向扩展脉冲状态契约
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/CaptureBackend.h"
#include "capture/ScrollCapture.h"
#include "capture/ScrollFilmstripDockPolicy.h"
#include "capture/ScrollPanCanvas.h"

#include <gtest/gtest.h>
#include <opencv2/imgproc.hpp>

#include <algorithm>
#include <cmath>
#include <string>
#include <vector>

namespace {

class ScrollV2SequenceBackend final : public tools3000::capture::ICaptureBackend {
public:
    explicit ScrollV2SequenceBackend(std::vector<cv::Mat> frames) : m_frames(std::move(frames)) {}

    const tools3000::capture::CaptureBackendInfo& info() const noexcept override { return m_info; }

    bool initialize(const tools3000::capture::CaptureRegion& region, std::string& error) override {
        if (!region.isValid() || m_frames.empty()) {
            error = "invalid v2 sequence region";
            return false;
        }
        m_cursor = 0;
        return true;
    }

    bool capture(tools3000::capture::CaptureFrameView& out, std::string&) override {
        const std::size_t idx = (std::min)(m_cursor, m_frames.size() - 1);
        m_current = m_frames[idx].clone();
        if (m_cursor + 1 < m_frames.size()) ++m_cursor;
        out.data = m_current.data;
        out.stride = static_cast<int>(m_current.step);
        out.width = m_current.cols;
        out.height = m_current.rows;
        out.format = tools3000::capture::CapturePixelFormat::Bgr24;
        return true;
    }

    void releaseFrame() noexcept override {}
    void shutdown() noexcept override { m_current.release(); }

private:
    tools3000::capture::CaptureBackendInfo m_info{"memory", "ScrollV2 Sequence Backend", true, false, {}};
    std::vector<cv::Mat> m_frames;
    std::size_t m_cursor = 0;
    cv::Mat m_current;
};

cv::Mat buildScrollV2RichVerticalDoc(int width, int height) {
    cv::Mat doc(height, width, CV_8UC3, cv::Scalar(246, 248, 252));
    for (int y = 16; y < height - 16; y += 24) {
        const int rowId = y / 24;
        const cv::Scalar accent(
            static_cast<double>(35 + ((rowId * 37) % 180)),
            static_cast<double>(45 + ((rowId * 59) % 165)),
            static_cast<double>(55 + ((rowId * 83) % 175)));
        const int barX = 18 + ((rowId * 29) % 48);
        const int barW = 44 + ((rowId * 43) % 90);
        cv::rectangle(doc, cv::Rect(barX, y - 10, barW, 12), accent, cv::FILLED);
        const std::string line = "LN_" + std::to_string(rowId) + "_ID" + std::to_string((rowId * 97 + 13) % 997);
        cv::putText(doc, line, cv::Point(barX + barW + 10, y + 1),
                    cv::FONT_HERSHEY_SIMPLEX, 0.48, cv::Scalar(26, 30, 38), 1, cv::LINE_AA);
    }
    return doc;
}

cv::Mat buildScrollV2Rich2DWorld(int width, int height) {
    cv::Mat world(height, width, CV_8UC3, cv::Scalar(248, 250, 253));
    for (int y = 24; y < height - 20; y += 44) {
        for (int x = 20; x < width - 100; x += 116) {
            const int hash = (x * 11 + y * 17) % 991;
            const cv::Scalar boxCol(
                static_cast<double>(40 + (hash * 3) % 180),
                static_cast<double>(40 + (hash * 7) % 180),
                static_cast<double>(40 + (hash * 13) % 180));
            cv::rectangle(world, cv::Rect(x, y - 16, 22, 18), boxCol, cv::FILLED);
            cv::putText(world, "G" + std::to_string(x / 116) + "_" + std::to_string(y / 44),
                        cv::Point(x + 26, y - 2),
                        cv::FONT_HERSHEY_SIMPLEX, 0.44, cv::Scalar(28, 34, 44), 1, cv::LINE_AA);
        }
    }
    return world;
}

}  // namespace

TEST(ScrollCaptureV2Test, VerticalBidirectionalTopPrependAndViewportRadarTracking) {
    using namespace tools3000::capture;

    constexpr int kW = 420;
    constexpr int kViewH = 360;
    constexpr int kDocH = 1100;
    const cv::Mat doc = buildScrollV2RichVerticalDoc(kW, kDocH);
    auto sliceAt = [&](int y) { return doc(cv::Rect(0, y, kW, kViewH)).clone(); };

    auto& sc = ScrollCapture::instance();
    sc.shutdown();

    // 1. analyzeFrameTransition 反向精确测距与向后兼容契约校验
    {
        const auto trRev = sc.analyzeFrameTransition(sliceAt(360), sliceAt(240));
        EXPECT_TRUE(trRev.isBackwardScroll);
        EXPECT_FALSE(trRev.matched); // 保持向后兼容既有契约
        EXPECT_EQ(trRev.scrollDelta, 0);
        EXPECT_NEAR(trRev.signedScrollDelta, -120, 2);
        EXPECT_NEAR(trRev.topRevealRows, 120, 2);
        EXPECT_GE(trRev.confidence, 0.80);
    }

    // 2. 离线 stitchFrames()：从 y=240 出发 -> 向下 2 步 (360, 480) -> 回看穿过中间 (360, 240)
    //    -> 继续向上越过首帧顶边补 2 步 (120, 0)，最终精确还原 [0, 840) 且零重复拼接
    const std::vector<int> bidirOffsets = {240, 360, 480, 360, 240, 120, 0};
    std::vector<cv::Mat> bidirFrames;
    bidirFrames.reserve(bidirOffsets.size());
    for (int y : bidirOffsets) {
        bidirFrames.push_back(sliceAt(y));
    }

    const cv::Mat stitchedOffline = sc.stitchFrames(bidirFrames, 20);
    ASSERT_FALSE(stitchedOffline.empty());
    const int expectedFullH = 480 + kViewH; // 840px
    EXPECT_EQ(stitchedOffline.cols, kW);
    ASSERT_NEAR(stitchedOffline.rows, expectedFullH, 4);
    if (stitchedOffline.rows == expectedFullH) {
        cv::Mat diff;
        cv::absdiff(stitchedOffline, doc.rowRange(0, expectedFullH), diff);
        const cv::Scalar m = cv::mean(diff);
        EXPECT_LT((m[0] + m[1] + m[2]) / 3.0, 1.2);
    }

    // 3. 在线 ScrollCapture 引擎（内存模式 + 强制磁盘溢出模式双轨校验）：
    //    验证画布内回看零重复 + 视口雷达实时追踪 + 越顶前插 + 裁切点平移 + 头部切片提取 + 精确撤回
    for (std::size_t stagingLimit : {static_cast<std::size_t>(32ull * 1024ull * 1024ull), static_cast<std::size_t>(1ull)}) {
        setCaptureBackendFactoryForTesting([bidirFrames]() {
            return std::make_unique<ScrollV2SequenceBackend>(bidirFrames);
        });

        ScrollCaptureResult completed{};
        sc.setCompletionCallback([&](const ScrollCaptureResult& r) { completed = r; });

        ScrollCaptureOptions opts{};
        opts.mode = ScrollMode::Manual;
        opts.manualBackgroundPolling = false;
        opts.captureRect = {0, 0, kW, kViewH};
        opts.maxInMemoryStagingBytes = stagingLimit;
        sc.start(opts);

        // 首帧 y=240 -> 向下 2 步 (y=360, y=480)
        sc.captureCurrentFrame();
        sc.captureCurrentFrame();
        sc.captureCurrentFrame();
        const int rowsAfterDown = sc.stitchedDimensions().cy;
        const int framesAfterDown = sc.currentFrameCount();
        EXPECT_NEAR(rowsAfterDown, kViewH + 240, 4);
        EXPECT_EQ(framesAfterDown, 3);
        {
            const auto radarDown = sc.viewportRadar();
            ASSERT_TRUE(radarDown.valid);
            EXPECT_EQ(radarDown.canvasHeight, rowsAfterDown);
            EXPECT_NEAR(radarDown.viewY, rowsAfterDown - kViewH, 4);
        }

        // 设置原位裁切点，后续顶部前插必须自动平移该裁切点锚定原内容行
        sc.setPendingCropRows(40, 520);

        // 回看穿过中间区域 (y=360, y=240)：零重复拼接、高度与帧数不变、雷达精准上移！
        sc.captureCurrentFrame(); // y=360
        EXPECT_EQ(sc.stitchedDimensions().cy, rowsAfterDown);
        EXPECT_EQ(sc.currentFrameCount(), framesAfterDown);
        {
            const auto radarMid = sc.viewportRadar();
            ASSERT_TRUE(radarMid.valid);
            EXPECT_NEAR(radarMid.viewY, 120, 4);
        }

        sc.captureCurrentFrame(); // y=240
        EXPECT_EQ(sc.stitchedDimensions().cy, rowsAfterDown);
        EXPECT_EQ(sc.currentFrameCount(), framesAfterDown);
        {
            const auto radarBackTop = sc.viewportRadar();
            ASSERT_TRUE(radarBackTop.valid);
            EXPECT_NEAR(radarBackTop.viewY, 0, 4);
        }

        // 继续向上越过首帧顶边补 2 步 (y=120, y=0)：触发顶部无损前插
        sc.captureCurrentFrame(); // y=120 -> prepend 120
        sc.captureCurrentFrame(); // y=0   -> prepend 120
        const int rowsAfterPrepend = sc.stitchedDimensions().cy;
        EXPECT_NEAR(rowsAfterPrepend, expectedFullH, 6);
        EXPECT_EQ(sc.currentFrameCount(), framesAfterDown + 2);
        {
            const auto radarTop = sc.viewportRadar();
            ASSERT_TRUE(radarTop.valid);
            EXPECT_EQ(radarTop.canvasHeight, rowsAfterPrepend);
            EXPECT_EQ(radarTop.viewY, 0);
            EXPECT_TRUE(radarTop.extendedEdgeFlash);
        }

        // 验证裁切点已随顶部前插精准下移 +240px（稳固锚定原内容行）
        const auto shiftedCrop = sc.pendingCropRows();
        EXPECT_NEAR(shiftedCrop.first, 40 + 240, 6);
        EXPECT_NEAR(shiftedCrop.second, 520 + 240, 6);

        // 验证跨越头部前插段与首帧边界的 1:1 源图切片读取准确
        cv::Mat bandBgra;
        int startRow = -1;
        ASSERT_TRUE(sc.copySourceBandAroundRow(240, 24, bandBgra, startRow));
        EXPECT_EQ(bandBgra.cols, kW);
        EXPECT_EQ(bandBgra.rows, 48);
        EXPECT_EQ(startRow, 216);

        // 清空裁切点后完成交付，核对最终整图像素与原文档一致
        sc.setPendingCropRows(0, 0);
        sc.stop(ScrollFinishAction::Confirm);

        ASSERT_TRUE(completed.success) << completed.errorMessage;
        EXPECT_EQ(completed.stitchedImage.cols, kW);
        EXPECT_NEAR(completed.stitchedImage.rows, expectedFullH, 6);
        if (completed.stitchedImage.rows == expectedFullH) {
            cv::Mat diff;
            cv::absdiff(completed.stitchedImage, doc.rowRange(0, expectedFullH), diff);
            const cv::Scalar m = cv::mean(diff);
            EXPECT_LT((m[0] + m[1] + m[2]) / 3.0, 1.5);
        }

        sc.shutdown();
        setCaptureBackendFactoryForTesting(nullptr);
    }
}

TEST(ScrollCaptureV2Test, VerticalStaticLeftSidebarDetectionAndNativeSuppression) {
    using namespace tools3000::capture;

    constexpr int kW = 540;
    constexpr int kViewH = 440;
    constexpr int kSidebarW = 72; // 71px 深色静态左栏 + 1px 竖分隔线 (x=71)
    constexpr int kStep = 150;
    constexpr int kDocH = 1200;
    const cv::Vec3b kSidebarBg(30, 32, 38);
    const cv::Vec3b kDividerCol(78, 84, 98);

    // 构造带重复时间戳标签 ("5m" / "6h" / "1mo") 的 72px 静态深色左栏 + 1px 竖分隔线
    cv::Mat sidebar(kViewH, kSidebarW, CV_8UC3, cv::Scalar(kSidebarBg[0], kSidebarBg[1], kSidebarBg[2]));
    const std::vector<std::string> tags = {"5m", "6h", "1mo", "2d", "1w", "3w"};
    for (int i = 0; i < static_cast<int>(tags.size()); ++i) {
        const int y = 36 + i * 64;
        cv::circle(sidebar, cv::Point(18, y - 6), 8, cv::Scalar(86, 132, 224), cv::FILLED);
        cv::putText(sidebar, tags[i], cv::Point(30, y),
                    cv::FONT_HERSHEY_SIMPLEX, 0.45, cv::Scalar(228, 232, 240), 1, cv::LINE_AA);
    }
    // 紧贴正文左边界的 1px 竖分隔线
    cv::line(sidebar, cv::Point(kSidebarW - 1, 0), cv::Point(kSidebarW - 1, kViewH - 1),
             cv::Scalar(kDividerCol[0], kDividerCol[1], kDividerCol[2]), 1);

    // 右侧动态滚动正文
    const cv::Mat rightDoc = buildScrollV2RichVerticalDoc(kW - kSidebarW, kDocH);
    auto makeFrame = [&](int scrollY) {
        cv::Mat frame(kViewH, kW, CV_8UC3);
        sidebar.copyTo(frame(cv::Rect(0, 0, kSidebarW, kViewH)));
        rightDoc(cv::Rect(0, scrollY, kW - kSidebarW, kViewH))
            .copyTo(frame(cv::Rect(kSidebarW, 0, kW - kSidebarW, kViewH)));
        return frame;
    };

    const std::vector<cv::Mat> frames = {
        makeFrame(0),
        makeFrame(kStep),
        makeFrame(kStep * 2),
        makeFrame(kStep * 3)
    };

    // 1. 纯函数静态侧栏精确检出
    const auto hm = ScrollCapture::detectStaticHorizontalMargins(frames[0], frames[1], 0, 0);
    EXPECT_NEAR(hm.leftCols, kSidebarW, 2);
    EXPECT_GE(hm.leftDividerCols, 1);
    EXPECT_EQ(hm.rightCols, 0);

    // 2. analyzeFrameTransition 剥离静态左栏后位移 0 偏差
    auto& sc = ScrollCapture::instance();
    const auto tr01 = sc.analyzeFrameTransition(frames[0], frames[1]);
    EXPECT_TRUE(tr01.matched);
    EXPECT_FALSE(tr01.isUnchanged);
    EXPECT_NEAR(tr01.scrollDelta, kStep, 2);
    EXPECT_NEAR(tr01.stickyLeftCols, kSidebarW, 2);

    // 3. 拼接成品：全宽保留 + 首帧完整保留左栏 + 第 2~4 段左栏彻底无重复标签文字 + 1px 竖分隔线完整保留
    const cv::Mat stitched = sc.stitchFrames(frames, 20);
    ASSERT_FALSE(stitched.empty());
    EXPECT_EQ(stitched.cols, kW);
    const int expectedH = kViewH + kStep * 3;
    ASSERT_NEAR(stitched.rows, expectedH, 4);

    // 校验第 2~4 段静态左栏主体（跳过首帧底部 12px 柔顺渐变区）完全为纯净主背景色，0 重复标签文字！
    const int checkTopY = kViewH + 14;
    const int checkH = stitched.rows - checkTopY;
    ASSERT_GT(checkH, 200);
    const cv::Mat suppressedSidebarBody = stitched(cv::Rect(0, checkTopY, kSidebarW - 3, checkH));
    cv::Mat expectedCleanBg(suppressedSidebarBody.size(), CV_8UC3,
                            cv::Scalar(kSidebarBg[0], kSidebarBg[1], kSidebarBg[2]));
    cv::Mat bgDiff;
    cv::absdiff(suppressedSidebarBody, expectedCleanBg, bgDiff);
    const cv::Scalar bgErr = cv::mean(bgDiff);
    EXPECT_LT((bgErr[0] + bgErr[1] + bgErr[2]) / 3.0, 2.0)
        << "Suppressed lower sidebar must not repeat static timestamp labels";

    // 校验 1px 竖分隔线 (x = kSidebarW - 1) 在第 2~4 段仍清晰贯穿
    const cv::Vec3b divPx = stitched.at<cv::Vec3b>(checkTopY + 80, kSidebarW - 1);
    const int divDiff = std::abs(static_cast<int>(divPx[0]) - static_cast<int>(kDividerCol[0])) +
                        std::abs(static_cast<int>(divPx[1]) - static_cast<int>(kDividerCol[1])) +
                        std::abs(static_cast<int>(divPx[2]) - static_cast<int>(kDividerCol[2]));
    EXPECT_LE(divDiff, 12);

    // 校验右侧动态滚动正文无损拼接
    if (stitched.rows == expectedH) {
        cv::Mat bodyDiff;
        cv::absdiff(stitched(cv::Rect(kSidebarW, 0, kW - kSidebarW, expectedH)),
                    rightDoc(cv::Rect(0, 0, kW - kSidebarW, expectedH)), bodyDiff);
        const cv::Scalar m = cv::mean(bodyDiff);
        EXPECT_LT((m[0] + m[1] + m[2]) / 3.0, 1.5);
    }

    // 4. 防误伤校验：全宽滚动普通文档绝对不触发侧栏检测，0 像素改动原图
    const cv::Mat plainDoc = buildScrollV2RichVerticalDoc(kW, 900);
    const auto plainHm = ScrollCapture::detectStaticHorizontalMargins(
        plainDoc.rowRange(0, kViewH), plainDoc.rowRange(140, 140 + kViewH), 0, 0);
    EXPECT_EQ(plainHm.leftCols, 0);
    EXPECT_EQ(plainHm.rightCols, 0);
}

TEST(ScrollCaptureV2Test, HorizontalAndOmniPanFirstWriteWinsAndMultiScaleGlobalReanchor) {
    using namespace tools3000::capture;
    constexpr std::size_t kBudget = 32u * 1024u * 1024u;

    // ── 场景 A：横向双向（先右后左越界）+ First-Write-Wins 免疫悬停脏块 + 零冗余撤销点 ──
    {
        constexpr int kViewW = 400;
        constexpr int kViewH = 300;
        const cv::Mat world = buildScrollV2Rich2DWorld(1200, kViewH);

        ScrollPanCanvas canvas;
        ASSERT_EQ(canvas.add(world(cv::Rect(240, 0, kViewW, kViewH)), true, kBudget, nullptr, true),
                  ScrollPanCanvas::Result::Updated);
        ASSERT_EQ(canvas.add(world(cv::Rect(440, 0, kViewW, kViewH)), true, kBudget, nullptr, true),
                  ScrollPanCanvas::Result::Updated);
        ASSERT_EQ(canvas.add(world(cv::Rect(640, 0, kViewW, kViewH)), true, kBudget, nullptr, true),
                  ScrollPanCanvas::Result::Updated);
        const std::size_t undoBeforeBacktrack = canvas.undoDepth();

        // 回头经过已覆盖区域 x=440，并刻意在画面中央叠入鲜红+纯黑悬停弹窗脏块
        cv::Mat dirtyBacktrack = world(cv::Rect(440, 0, kViewW, kViewH)).clone();
        cv::rectangle(dirtyBacktrack, cv::Rect(120, 90, 140, 96), cv::Scalar(10, 10, 240), cv::FILLED);
        cv::rectangle(dirtyBacktrack, cv::Rect(120, 90, 140, 96), cv::Scalar(0, 0, 0), 3);

        const auto relocRes = canvas.add(dirtyBacktrack, true, kBudget, nullptr, true);
        EXPECT_EQ(relocRes, ScrollPanCanvas::Result::Relocated);
        EXPECT_TRUE(canvas.lastAddRelocatedOnly());
        EXPECT_FALSE(canvas.lastAddModifiedCanvas());
        EXPECT_EQ(canvas.undoDepth(), undoBeforeBacktrack); // 绝不产生冗余撤销点
        EXPECT_EQ(canvas.lastViewRect().x, 200);            // 440 - 240 = 200

        // 验证 First-Write-Wins：先前已采区域的像素 100% 完好，绝不被红色脏弹窗覆盖！
        EXPECT_EQ(cv::norm(canvas.image(), world(cv::Rect(240, 0, 800, kViewH)), cv::NORM_INF), 0);

        // 继续向左滚经 x=240 并越过原左边界扩展至 x=40、x=0
        EXPECT_EQ(canvas.add(world(cv::Rect(240, 0, kViewW, kViewH)), true, kBudget, nullptr, true),
                  ScrollPanCanvas::Result::Relocated);
        ASSERT_EQ(canvas.add(world(cv::Rect(40, 0, kViewW, kViewH)), true, kBudget, nullptr, true),
                  ScrollPanCanvas::Result::Updated);
        EXPECT_TRUE(canvas.lastAddExtendedEdge());
        ASSERT_EQ(canvas.add(world(cv::Rect(0, 0, kViewW, kViewH)), true, kBudget, nullptr, true),
                  ScrollPanCanvas::Result::Updated);
        EXPECT_TRUE(canvas.lastAddExtendedEdge());

        ASSERT_EQ(canvas.image().cols, 1040);
        EXPECT_EQ(cv::norm(canvas.image(), world(cv::Rect(0, 0, 1040, kViewH)), cv::NORM_INF), 0);
    }

    // ── 场景 B：全向 2D 四向自由扩容 + 跨多屏大跳跃回头 0.25x 多尺度全局重定位 ──
    {
        constexpr int kViewW = 360;
        constexpr int kViewH = 280;
        const cv::Mat world = buildScrollV2Rich2DWorld(1240, 980);

        ScrollPanCanvas canvas;
        // 从 (220, 200) 向右再向下走 L 形到达远离起点的 (760, 560)（跨度 > 1.5 屏，局部邻域不可达）
        const std::vector<cv::Point> forwardPath = {
            {220, 200}, {400, 200}, {580, 200}, {760, 200},
            {760, 380}, {760, 560}
        };
        for (const auto& pt : forwardPath) {
            ASSERT_EQ(canvas.add(world(cv::Rect(pt.x, pt.y, kViewW, kViewH)), false, kBudget, nullptr, true),
                      ScrollPanCanvas::Result::Updated) << pt;
        }

        // 模拟高速大跳跃直接回落到起点 (220, 200)，考验 0.25x 多尺度全局重定位 + 1:1 精细化校准！
        cv::Mat jumpBackDirty = world(cv::Rect(220, 200, kViewW, kViewH)).clone();
        // 附加一块小光标块，同时验证全局重定位成功且 First-Write-Wins 不覆写原像素
        cv::rectangle(jumpBackDirty, cv::Rect(160, 120, 22, 22), cv::Scalar(0, 255, 0), cv::FILLED);
        const auto reanchorRes = canvas.add(jumpBackDirty, false, kBudget, nullptr, true);
        EXPECT_EQ(reanchorRes, ScrollPanCanvas::Result::Relocated);
        EXPECT_EQ(canvas.currentPosition(), cv::Point(0, 0));

        // 从重锚点继续向上越界 (220, 40) 并向左越界 (40, 40)，验证四向无损扩容与掩膜同步
        ASSERT_EQ(canvas.add(world(cv::Rect(220, 40, kViewW, kViewH)), false, kBudget, nullptr, true),
                  ScrollPanCanvas::Result::Updated);
        EXPECT_TRUE(canvas.lastAddExtendedEdge());
        ASSERT_EQ(canvas.add(world(cv::Rect(40, 40, kViewW, kViewH)), false, kBudget, nullptr, true),
                  ScrollPanCanvas::Result::Updated);
        EXPECT_TRUE(canvas.lastAddExtendedEdge());

        // 校验覆盖掩膜与主画布尺寸一致，且先前 (220, 200) 处的原像素未被绿色光标脏块污染
        ASSERT_EQ(canvas.coverageMask().size(), canvas.image().size());
        const cv::Rect origStartInCanvas(220 - 40, 200 - 40, kViewW, kViewH);
        EXPECT_EQ(cv::norm(canvas.image()(origStartInCanvas),
                           world(cv::Rect(220, 200, kViewW, kViewH)), cv::NORM_INF), 0);
    }
}

TEST(ScrollCaptureV2Test, DockViewportRadarGeometryMappingAndBounds) {
    using namespace tools3000::capture;

    // 纵向模式雷达映射：画布 500x2000，当前视口位于 y=500..1000（正好在画布 [25%, 50%] 区间）
    const ScrollDockLayout vLayout = computeScrollDockLayout(
        268.0f, 520.0f, 500, 2000, 0, 2000, 0.0f, false, 1.0f, true, 0, 500, 0.0f, 0);
    ScrollViewportRadar vRadar{};
    vRadar.canvasWidth = 500;
    vRadar.canvasHeight = 2000;
    vRadar.viewX = 0;
    vRadar.viewY = 500;
    vRadar.viewWidth = 500;
    vRadar.viewHeight = 500;
    vRadar.valid = true;
    vRadar.extendedEdgeFlash = true;

    const auto vOv = computeDockViewportRadarRect(vLayout, vRadar);
    ASSERT_TRUE(vOv.visible);
    EXPECT_TRUE(vOv.extendedEdgeFlash);
    const float vContentH = vLayout.imageContentRect.bottom - vLayout.imageContentRect.top;
    EXPECT_NEAR(vOv.rect.top - vLayout.imageContentRect.top, vContentH * 0.25f, 1.5f);
    EXPECT_NEAR(vOv.rect.bottom - vLayout.imageContentRect.top, vContentH * 0.50f, 1.5f);
    EXPECT_GE(vOv.rect.left, vLayout.imageContentRect.left - 0.1f);
    EXPECT_LE(vOv.rect.right, vLayout.imageContentRect.right + 0.1f);

    // 全向模式雷达映射：画布 1600x1200，视口 400x300 位于 (800, 600)（即 X:[50%,75%], Y:[50%,75%]）
    const ScrollDockLayout oLayout = computeScrollDockLayout(
        340.0f, 340.0f, 1600, 1200, 0, 1200, 0.0f, false, 1.0f, true, 0, 1600, 0.0f, 2);
    ScrollViewportRadar oRadar{};
    oRadar.canvasWidth = 1600;
    oRadar.canvasHeight = 1200;
    oRadar.viewX = 800;
    oRadar.viewY = 600;
    oRadar.viewWidth = 400;
    oRadar.viewHeight = 300;
    oRadar.valid = true;
    oRadar.extendedEdgeFlash = false;

    const auto oOv = computeDockViewportRadarRect(oLayout, oRadar);
    ASSERT_TRUE(oOv.visible);
    EXPECT_FALSE(oOv.extendedEdgeFlash);
    const float oContentW = oLayout.imageContentRect.right - oLayout.imageContentRect.left;
    const float oContentH = oLayout.imageContentRect.bottom - oLayout.imageContentRect.top;
    EXPECT_NEAR(oOv.rect.left - oLayout.imageContentRect.left, oContentW * 0.50f, 1.5f);
    EXPECT_NEAR(oOv.rect.right - oLayout.imageContentRect.left, oContentW * 0.75f, 1.5f);
    EXPECT_NEAR(oOv.rect.top - oLayout.imageContentRect.top, oContentH * 0.50f, 1.5f);
    EXPECT_NEAR(oOv.rect.bottom - oLayout.imageContentRect.top, oContentH * 0.75f, 1.5f);

    // 无效雷达快照不显示
    ScrollViewportRadar invalidRadar{};
    EXPECT_FALSE(computeDockViewportRadarRect(vLayout, invalidRadar).visible);
}

TEST(ScrollCaptureV2Test, DockAutoFollowJumpAndTopPrependCropPreservationRegression) {
    using namespace tools3000::capture;

    // 1. 双向向上补帧后雷达停在画布顶部 (viewY == 0)：
    //    - 自动跟随态应揭示顶部 (scrollY == 0)；
    //    - 纯 extendedEdgeFlash 熄灭不算视口移动，绝不可重新劫持用户点击「回到底部裁切」后的底端视角！
    const ScrollDockLayout vPrelim = computeScrollDockLayout(
        268.0f, 520.0f, 1151, 4356, 0, 4356, 0.0f, false, 1.0f, true, 0, 1151, 0.0f, 0);
    ASSERT_GT(vPrelim.maxScrollPx, 100.0f);

    ScrollViewportRadar topRadar{};
    topRadar.canvasWidth = 1151;
    topRadar.canvasHeight = 4356;
    topRadar.viewX = 0;
    topRadar.viewY = 0;
    topRadar.viewWidth = 1151;
    topRadar.viewHeight = 1094;
    topRadar.valid = true;
    topRadar.extendedEdgeFlash = true;

    const auto topFollow = computeDockAutoFollowScrollOffsets(vPrelim, topRadar);
    EXPECT_NEAR(topFollow.scrollOffsetYPx, 0.0f, 0.1f);

    // 仅脉冲闪烁结束时不算视口移动
    ScrollViewportRadar topRadarFlashOff = topRadar;
    topRadarFlashOff.extendedEdgeFlash = false;
    EXPECT_FALSE(hasDockRadarViewportMoved(topRadar, topRadarFlashOff));

    // 用户真实在目标窗口向下滚动 318px 后才判定为视口移动，自动跟随可重新唤醒
    ScrollViewportRadar midRadar = topRadarFlashOff;
    midRadar.viewY = 318;
    EXPECT_TRUE(hasDockRadarViewportMoved(topRadarFlashOff, midRadar));

    // 雷达到达底部时自动跟随贴底
    ScrollViewportRadar botRadar = topRadarFlashOff;
    botRadar.viewY = 4356 - 1094;
    const auto botFollow = computeDockAutoFollowScrollOffsets(vPrelim, botRadar);
    EXPECT_NEAR(botFollow.scrollOffsetYPx, vPrelim.maxScrollPx, 0.5f);

    // 横向向左补帧后雷达在左端：自动跟随贴左 (scrollX == 0)
    const ScrollDockLayout hPrelim = computeScrollDockLayout(
        420.0f, 220.0f, 3600, 900, 0, 900, 0.0f, false, 1.0f, true, 0, 3600, 0.0f, 1);
    ASSERT_GT(hPrelim.maxScrollXPx, 50.0f);
    ScrollViewportRadar leftRadar{};
    leftRadar.canvasWidth = 3600;
    leftRadar.canvasHeight = 900;
    leftRadar.viewX = 0;
    leftRadar.viewY = 0;
    leftRadar.viewWidth = 900;
    leftRadar.viewHeight = 900;
    leftRadar.valid = true;
    const auto leftFollow = computeDockAutoFollowScrollOffsets(hPrelim, leftRadar);
    EXPECT_NEAR(leftFollow.scrollOffsetXPx, 0.0f, 0.1f);

    // 2. 顶部前插 +390 行时，用户此前手动裁切的底部边缘 (1500/1716) 经引擎平移为 1890 后
    //    绝不可因 1890 >= prevFullH(1716) 而被误重置为新画布全高 2106！
    const ScrollCropRange beforePrepend{0, 1500, 0, 1151};
    const ScrollCropRect shiftedByEngine{390, 1890, 0, 1151};
    const ScrollCropRange afterPrepend = syncDockCropAfterEngineUpdate(
        beforePrepend, 1151, 1716, 1151, 2106, shiftedByEngine, false);
    EXPECT_EQ(afterPrepend.topRow, 390);
    EXPECT_EQ(afterPrepend.bottomRow, 1890);

    // 若更新前底边本来就未裁切 (1716 == prevFullH)，向下继续追加到 1916 时底边应平滑跟随扩展到 1916
    const ScrollCropRange topOnlyCropped{100, 1716, 0, 1151};
    const ScrollCropRect engineUnshifted{100, 1716, 0, 1151};
    const ScrollCropRange afterAppend = syncDockCropAfterEngineUpdate(
        topOnlyCropped, 1151, 1716, 1151, 1916, engineUnshifted, false);
    EXPECT_EQ(afterAppend.topRow, 100);
    EXPECT_EQ(afterAppend.bottomRow, 1916);
}
