// ─────────────────────────────────────────────────────────────────────────────
// test_scroll_capture_v2.inc — 滚动截图 2.0 四大核心能力离线防回退单元测试
//
// 覆盖范围:
//   1. 纵向双向世界坐标追踪（先下滚 -> 中间回看零重复 -> 越顶前插补帧 + 内存/磁盘溢出 + 裁切点平移 + 撤销）
//   2. 纵向静态左右侧栏检测与无痕抑制（72px 深色左栏 + 1px 竖分隔线，第 2~N 段零重复文字 + 纯滚动零误伤）
//   3. 横向/全向 First-Write-Wins 脏像素免疫、零冗余撤销点、四向越界扩容与 0.25x 多尺度全局重定位
//   4. 迷你地图 / 胶片舱实时视口雷达几何映射与反向扩展脉冲状态契约
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureBackend.h"
#include "capture/editor/ScrollCapture.h"
#include "capture/editor/ScrollFilmstripDockPolicy.h"
#include "capture/editor/ScrollPanCanvas.h"
#include "capture/editor/ScrollStitchGuards.h"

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

// ─────────────────────────────────────────────────────────────────────────────
// GitHub #532 专项防回退回归测试（4 项长截图防重叠/防截断算法加固）
// ─────────────────────────────────────────────────────────────────────────────

TEST(ScrollCaptureV2Test, ShortSegmentTailDupGuardBlocksOverlapAndExemptsRepeatingTable) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::scroll_guards;

    constexpr int kW = 480;
    const cv::Mat doc = buildScrollV2RichVerticalDoc(kW, 900);
    const cv::Mat tail = doc.rowRange(0, 480).clone();

    // 1. 28px / 36px / 48px 短段复读（紧邻最末尾 0px 偏移与回跳 72px 偏移）必须全部精准拦截
    for (int segH : {28, 36, 48}) {
        const cv::Mat dupAtVeryEnd = tail.rowRange(tail.rows - segH, tail.rows).clone();
        double endScore = 0.0;
        EXPECT_TRUE(isShortDuplicateSegmentInTail(tail, dupAtVeryEnd, &endScore))
            << "Adjacent short duplicate segment must be blocked, segH=" << segH;
        EXPECT_GE(endScore, 0.94);

        const cv::Mat dupNearTail = tail.rowRange(tail.rows - segH - 72, tail.rows - 72).clone();
        double nearScore = 0.0;
        EXPECT_TRUE(isShortDuplicateSegmentInTail(tail, dupNearTail, &nearScore))
            << "Nearby short duplicate segment must be blocked, segH=" << segH;
        EXPECT_GE(nearScore, 0.94);

        // 全新未出现过的正文短段必须 100% 放行（零误杀）
        const cv::Mat freshSeg = doc.rowRange(480, 480 + segH).clone();
        EXPECT_FALSE(isShortDuplicateSegmentInTail(tail, freshSeg))
            << "Fresh short segment must never be falsely blocked, segH=" << segH;

        // 仅 1~2 行文字内容发生变化的近似短段必须放行（杜绝截尾误杀不同消息）
        cv::Mat alteredSeg = dupAtVeryEnd.clone();
        cv::rectangle(alteredSeg, cv::Rect(40, 2, kW - 100, 14), cv::Scalar(246, 248, 252), cv::FILLED);
        cv::putText(alteredSeg, "CHANGED_LINE_999", cv::Point(52, 13),
                    cv::FONT_HERSHEY_SIMPLEX, 0.45, cv::Scalar(20, 24, 30), 1, cv::LINE_AA);
        EXPECT_FALSE(isShortDuplicateSegmentInTail(tail, alteredSeg))
            << "Short segment with different text lines must pass, segH=" << segH;
    }

    // 2. 纯色/弱纹理空白间隔短段（36px）必须放行，绝不误拦截段落空行
    const cv::Mat blankSeg(36, kW, CV_8UC3, cv::Scalar(246, 248, 252));
    EXPECT_FALSE(isShortDuplicateSegmentInTail(tail, blankSeg));

    // 3. 周期性等高重复表格豁免：等高完全相同表格行在 28~48px 短步滚动时绝不得误拦截！
    constexpr int kTableRowH = 28;
    cv::Mat repeatingTable(960, kW, CV_8UC3, cv::Scalar(250, 251, 253));
    for (int y = 0; y < repeatingTable.rows; y += kTableRowH) {
        cv::line(repeatingTable, cv::Point(16, y), cv::Point(kW - 16, y), cv::Scalar(208, 214, 222), 1);
        cv::rectangle(repeatingTable, cv::Rect(28, y + 6, 110, 14), cv::Scalar(52, 58, 68), cv::FILLED);
        cv::rectangle(repeatingTable, cv::Rect(180, y + 6, 130, 14), cv::Scalar(74, 82, 96), cv::FILLED);
        cv::rectangle(repeatingTable, cv::Rect(350, y + 6, 80, 14), cv::Scalar(92, 102, 118), cv::FILLED);
    }
    const cv::Mat tableTail = repeatingTable.rowRange(0, 420).clone();
    for (int segH : {28, 36, 48}) {
        const cv::Mat tableNextSeg = repeatingTable.rowRange(420, 420 + segH).clone();
        EXPECT_FALSE(isShortDuplicateSegmentInTail(tableTail, tableNextSeg))
            << "Periodic repeating table row must be exempted, segH=" << segH;
    }

    // 4. 端到端 stitchFrames() 验证：含轻微递增行号的重复表格以 36px 小步连续滚动 6 步零截断
    cv::Mat tableDoc(960, kW, CV_8UC3, cv::Scalar(250, 251, 253));
    for (int y = 0; y < tableDoc.rows; y += kTableRowH) {
        const int rIdx = y / kTableRowH;
        cv::line(tableDoc, cv::Point(16, y), cv::Point(kW - 16, y), cv::Scalar(208, 214, 222), 1);
        cv::rectangle(tableDoc, cv::Rect(28, y + 6, 110, 14), cv::Scalar(52, 58, 68), cv::FILLED);
        cv::rectangle(tableDoc, cv::Rect(180, y + 6, 130, 14), cv::Scalar(74, 82, 96), cv::FILLED);
        cv::putText(tableDoc, "R" + std::to_string(rIdx), cv::Point(340, y + 19),
                    cv::FONT_HERSHEY_SIMPLEX, 0.44, cv::Scalar(34, 40, 50), 1, cv::LINE_AA);
    }
    std::vector<cv::Mat> smallStepFrames;
    constexpr int kSmallStep = 36;
    constexpr int kViewH = 360;
    for (int i = 0; i <= 6; ++i) {
        smallStepFrames.push_back(tableDoc.rowRange(i * kSmallStep, i * kSmallStep + kViewH).clone());
    }
    const cv::Mat stitchedTable = ScrollCapture::instance().stitchFrames(smallStepFrames, 20);
    ASSERT_FALSE(stitchedTable.empty());
    EXPECT_NEAR(stitchedTable.rows, kViewH + 6 * kSmallStep, 4);
}

TEST(ScrollCaptureV2Test, StickyBottomEmpiricalLockPreventsDynamicContentTruncation) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::scroll_guards;

    constexpr int kW = 480;
    constexpr int kViewH = 420;
    constexpr int kStep = 120;
    const cv::Mat doc = buildScrollV2RichVerticalDoc(kW, 1200);

    // 场景 A1：普通无底栏页面滚入新正文，强行提出 60px 底栏裁剪 -> 原地不静止，立即归零保护正文
    {
        const cv::Mat prev = doc.rowRange(0, kViewH).clone();
        const cv::Mat curr = doc.rowRange(kStep, kStep + kViewH).clone();
        const auto ver = verifyAndClampStickyBottomTrim(prev, curr, 60, kStep, 0);
        EXPECT_EQ(ver.verifiedTrimRows, 0);
        EXPECT_TRUE(ver.rejectedAsMovingContent);
    }

    // 场景 A2：普通无底栏页面底部 60px 在两帧凑巧有相似正文，但 prev 底部纹理行随滚动完整上移了 kStep
    //         -> 反动态正文移动实证锁必须识别并拒裁，杜绝腰斩！
    {
        cv::Mat prev = doc.rowRange(0, kViewH).clone();
        cv::Mat curr = doc.rowRange(kStep, kStep + kViewH).clone();
        // 让 curr 最底部 60px 恰巧与 prev 最底部 60px 相同，同时 prev 底部 60px 已正常上移至 curr[kViewH-60-kStep, kViewH-kStep)
        prev.rowRange(kViewH - 60, kViewH).copyTo(curr.rowRange(kViewH - 60, kViewH));
        const auto ver = verifyAndClampStickyBottomTrim(prev, curr, 60, kStep, 0);
        EXPECT_EQ(ver.verifiedTrimRows, 0);
        EXPECT_TRUE(ver.rejectedAsMovingContent);
    }

    // 场景 A3：普通无底栏页面从 0 突然跳出一段 64px 纯白/纯色底部留白 -> 禁止将纯色底边误裁为固定底栏！
    {
        cv::Mat prev = doc.rowRange(0, kViewH).clone();
        cv::Mat curr = doc.rowRange(kStep, kStep + kViewH).clone();
        prev.rowRange(kViewH - 64, kViewH).setTo(cv::Scalar(246, 248, 252));
        curr.rowRange(kViewH - 64, kViewH).setTo(cv::Scalar(246, 248, 252));
        const auto ver = verifyAndClampStickyBottomTrim(prev, curr, 64, kStep, 0);
        EXPECT_EQ(ver.verifiedTrimRows, 0);
        EXPECT_TRUE(ver.rejectedAsMovingContent);
    }

    // 场景 B：真实固定底栏（18px 顶部纯色内边距 + 62px 固定输入框 + 2px 闪烁光标）必须 100% 精准放行！
    {
        constexpr int kFooterH = 80;
        cv::Mat prev = doc.rowRange(0, kViewH).clone();
        cv::Mat curr = doc.rowRange(kStep, kStep + kViewH).clone();
        auto paintFooter = [&](cv::Mat& f, bool blink) {
            const int top = kViewH - kFooterH;
            f.rowRange(top, kViewH).setTo(cv::Scalar(30, 32, 38));
            cv::rectangle(f, cv::Rect(24, top + 18, kW - 48, kFooterH - 28), cv::Scalar(58, 62, 74), cv::FILLED);
            cv::rectangle(f, cv::Rect(24, top + 18, kW - 48, kFooterH - 28), cv::Scalar(110, 118, 134), 1);
            cv::putText(f, "Send a message...", cv::Point(40, top + 48),
                        cv::FONT_HERSHEY_SIMPLEX, 0.48, cv::Scalar(185, 190, 202), 1, cv::LINE_AA);
            if (blink) {
                cv::line(f, cv::Point(36, top + 30), cv::Point(36, top + 54), cv::Scalar(245, 245, 250), 2);
            }
        };
        paintFooter(prev, true);
        paintFooter(curr, false);

        const auto ver = verifyAndClampStickyBottomTrim(prev, curr, kFooterH, kStep, 0);
        EXPECT_EQ(ver.verifiedTrimRows, kFooterH);
        EXPECT_GE(ver.staticRowRatio, 0.85);
        EXPECT_LE(ver.overallZeroMad, 4.0);
        EXPECT_FALSE(ver.rejectedAsMovingContent);
    }

    // 场景 C：端到端 stitchFrames() 验证普通无底栏文档包含大段弱纹理留白时，0 像素腰斩截断
    {
        cv::Mat pageDoc = buildScrollV2RichVerticalDoc(kW, 1100);
        // 在正文中间留出一段 72px 纯白段落间隔
        pageDoc.rowRange(420, 492).setTo(cv::Scalar(246, 248, 252));
        const std::vector<cv::Mat> frames = {
            pageDoc.rowRange(0, kViewH).clone(),
            pageDoc.rowRange(120, 120 + kViewH).clone(),
            pageDoc.rowRange(240, 240 + kViewH).clone(),
            pageDoc.rowRange(360, 360 + kViewH).clone(),
        };
        const cv::Mat stitched = ScrollCapture::instance().stitchFrames(frames, 20);
        ASSERT_FALSE(stitched.empty());
        const int expectedH = kViewH + 360;
        ASSERT_NEAR(stitched.rows, expectedH, 4);
        if (stitched.rows == expectedH) {
            cv::Mat diff;
            cv::absdiff(stitched, pageDoc.rowRange(0, expectedH), diff);
            const cv::Scalar m = cv::mean(diff);
            EXPECT_LT((m[0] + m[1] + m[2]) / 3.0, 1.2);
        }
    }
}

TEST(ScrollCaptureV2Test, ManualResyncGuardPrevents256msFalseReanchorAndRecoversViaRelaxedOverlap) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::scroll_guards;

    // 1. 生产策略 ManualResyncGuard 单元测试：
    //    - 静止 100 帧（5000ms）绝不触发无条件断档重锚
    //    - 未满 1200ms 宽限窗口绝不触发，保护用户向上微回找回旧锚点
    //    - 未满 3 次前滚或累计位移 < max(80, dynH / 3) 绝不触发
    //    - 仅当 >= 3 次前滚命中 && >= max(80, dynH / 3) && >= 1200ms 时才放行重锚
    {
        ManualResyncGuard guard(ManualResyncPolicy::production());
        constexpr int kDynH = 600; // max(80, 600 / 3) = 200px
        guard.beginTracking(1000);

        for (int i = 1; i <= 100; ++i) {
            const auto d = guard.onStep(/*isUnchanged=*/true, false, false, 0, kDynH, 2, 1000 + i * 50ULL);
            EXPECT_EQ(d, ManualResyncDecision::TrackContinue)
                << "Stationary samples must never trigger blind resync at sample=" << i;
        }
        EXPECT_EQ(guard.stableSamples(), 100);

        // 重置并检验 1200ms 宽限窗口保护：即使 600ms 内连续 3 步共滚 240px，也不得提前断档重锚
        guard.reset();
        guard.beginTracking(2000);
        EXPECT_EQ(guard.onStep(false, false, true, 80, kDynH, 2, 2200), ManualResyncDecision::TrackContinue);
        EXPECT_EQ(guard.onStep(false, false, true, 80, kDynH, 2, 2400), ManualResyncDecision::TrackContinue);
        EXPECT_EQ(guard.onStep(false, false, true, 80, kDynH, 2, 2600), ManualResyncDecision::TrackContinue);

        // 向上微回立即重置新区域计数与宽限窗口
        EXPECT_EQ(guard.onStep(false, true, false, 0, kDynH, 2, 2700), ManualResyncDecision::ResetChainToCurrent);
        EXPECT_EQ(guard.forwardHits(), 0);
        EXPECT_EQ(guard.accumulatedForwardPx(), 0);

        // 满 1200ms 后但仅 2 次前滚（220px）或 3 次但距离不足 200px，均不得触发
        EXPECT_EQ(guard.onStep(false, false, true, 60, kDynH, 2, 3200), ManualResyncDecision::TrackContinue);
        EXPECT_EQ(guard.onStep(false, false, true, 60, kDynH, 2, 3700), ManualResyncDecision::TrackContinue);
        EXPECT_EQ(guard.onStep(false, false, true, 60, kDynH, 2, 4100), ManualResyncDecision::TrackContinue); // 180px < 200px
        // 第 4 次前滚累计达到 240px >= 200px 且耗时 1500ms >= 1200ms -> 放行重锚！
        EXPECT_EQ(guard.onStep(false, false, true, 60, kDynH, 2, 4200), ManualResyncDecision::ReadyToResync);
    }

    // 2. 重锚前宽松局部重叠复核：大视口 (540px) 仅剩 32px 窄重叠（常规 68px 模板带漏匹配）必须精准找回！
    {
        constexpr int kW = 420;
        constexpr int kViewH = 540;
        constexpr int kNarrowOverlap = 32;
        constexpr int kDelta = kViewH - kNarrowOverlap; // 508px
        const cv::Mat doc = buildScrollV2RichVerticalDoc(kW, 1400);
        const cv::Mat fLast = doc.rowRange(0, kViewH).clone();
        const cv::Mat fCand = doc.rowRange(kDelta, kDelta + kViewH).clone();

        const auto relaxed = tryRelaxedLocalOverlapRecovery(fLast, fCand, 0, 0);
        ASSERT_TRUE(relaxed.found);
        EXPECT_NEAR(relaxed.delta, kDelta, 2);
        EXPECT_NEAR(relaxed.overlapRows, kNarrowOverlap, 2);
        EXPECT_GE(relaxed.confidence, 0.92);

        // 彻底无重叠的两帧必须返回 found == false（绝不乱配）
        const cv::Mat fDisjoint = doc.rowRange(720, 720 + kViewH).clone();
        const auto disjointRes = tryRelaxedLocalOverlapRecovery(fLast, fDisjoint, 0, 0);
        EXPECT_FALSE(disjointRes.found);
    }

    // 3. 端到端手动后台轮询实测：失配后原地静止 420ms（远超旧版 256ms 误重锚阈值）绝不硬拼整屏，
    //    随后用户向上微回找回重叠带立即无损恢复拼接！
    {
        constexpr int kW = 280;
        constexpr int kViewH = 300;
        const cv::Mat doc = buildScrollV2RichVerticalDoc(kW, 1200);
        std::atomic<int> curOffset{0};
        std::atomic<int> stagnantSamplesAt540{0};

        class ManualHoldBackend final : public ICaptureBackend {
        public:
            ManualHoldBackend(const cv::Mat& docRef, std::atomic<int>& offRef, std::atomic<int>& cntRef)
                : m_doc(docRef), m_off(offRef), m_cnt(cntRef) {}
            const CaptureBackendInfo& info() const noexcept override { return m_info; }
            bool initialize(const CaptureRegion&, std::string&) override { return true; }
            bool capture(CaptureFrameView& out, std::string&) override {
                const int off = m_off.load(std::memory_order_acquire);
                if (off == 540) m_cnt.fetch_add(1, std::memory_order_acq_rel);
                m_cur = m_doc.rowRange(off, off + 300).clone();
                out.data = m_cur.data;
                out.stride = static_cast<int>(m_cur.step);
                out.width = m_cur.cols;
                out.height = m_cur.rows;
                out.format = CapturePixelFormat::Bgr24;
                return true;
            }
            void releaseFrame() noexcept override {}
            void shutdown() noexcept override { m_cur.release(); }
        private:
            CaptureBackendInfo m_info{"memory", "ManualHoldBackend", true, false, {}};
            const cv::Mat& m_doc;
            std::atomic<int>& m_off;
            std::atomic<int>& m_cnt;
            cv::Mat m_cur;
        };

        setCaptureBackendFactoryForTesting([&]() {
            return std::make_unique<ManualHoldBackend>(doc, curOffset, stagnantSamplesAt540);
        });

        auto& sc = ScrollCapture::instance();
        sc.shutdown();
        ScrollCaptureResult completed{};
        sc.setCompletionCallback([&](const ScrollCaptureResult& r) { completed = r; });

        ScrollCaptureOptions opts{};
        opts.mode = ScrollMode::Manual;
        opts.manualBackgroundPolling = true;
        opts.forceManualPollForMemoryTest = true;
        opts.captureRect = {0, 0, kW, kViewH};
        sc.start(opts);

        for (int i = 0; i < 100 && sc.currentFrameCount() < 1; ++i) {
            std::this_thread::sleep_for(std::chrono::milliseconds(5));
        }
        ASSERT_EQ(sc.currentFrameCount(), 1);

        // 跳到完全无重叠的 Y=540 并静止超过 400ms 且采样 >= 16 次（2 倍于旧版 8 次 / 256ms 误重锚阈值）
        const std::uint64_t holdStartMs = GetTickCount64();
        curOffset.store(540, std::memory_order_release);
        for (int i = 0; i < 200; ++i) {
            if (stagnantSamplesAt540.load(std::memory_order_acquire) >= 16 &&
                GetTickCount64() - holdStartMs >= 400ULL) {
                break;
            }
            std::this_thread::sleep_for(std::chrono::milliseconds(15));
        }
        EXPECT_GE(stagnantSamplesAt540.load(std::memory_order_acquire), 16);
        EXPECT_GE(GetTickCount64() - holdStartMs, 400ULL);
        EXPECT_TRUE(sc.isOverlapLost()) << "Stationary mismatch must NOT auto-resync after 256ms";
        EXPECT_EQ(sc.currentFrameCount(), 1);
        EXPECT_EQ(sc.stitchedDimensions().cy, kViewH);

        // 用户向上微回至 Y=120 找回重叠 -> 立刻无损接上，零断档零重叠！
        curOffset.store(120, std::memory_order_release);
        for (int i = 0; i < 100 && (sc.isOverlapLost() || sc.currentFrameCount() < 2); ++i) {
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        EXPECT_FALSE(sc.isOverlapLost());
        EXPECT_EQ(sc.currentFrameCount(), 2);

        sc.stop();
        ASSERT_TRUE(completed.success);
        EXPECT_NEAR(completed.stitchedImage.rows, kViewH + 120, 3);
        sc.shutdown();
        setCaptureBackendFactoryForTesting(nullptr);
    }

    // 4. 端到端重锚前宽松局部重叠门禁实测：大视口 (540px) 首帧 Y=0 后跳至仅剩 32px 窄重叠的 Y=508（触发失配），
    //    随后平稳向下慢滚 Y=588 (+80px, <135px 仍不重锚) -> Y=668 (累计 160px >= 135px 触发重锚前门禁)：
    //    重锚前宽松局部重叠复核必须抓回 32px 重叠，最终整图精确为 668 + 540 = 1208px，
    //    杜绝把整张 508 硬拼进来造成 32px 重叠 (1240px)！
    {
        constexpr int kW = 360;
        constexpr int kViewH = 540;
        const cv::Mat doc = buildScrollV2RichVerticalDoc(kW, 1800);
        std::atomic<int> curOffset{0};
        std::atomic<int> sampled588{0};
        std::atomic<int> sampled668{0};

        class NarrowOverlapBackend final : public ICaptureBackend {
        public:
            NarrowOverlapBackend(const cv::Mat& docRef, std::atomic<int>& offRef,
                                 std::atomic<int>& c588, std::atomic<int>& c668)
                : m_doc(docRef), m_off(offRef), m_c588(c588), m_c668(c668) {}
            const CaptureBackendInfo& info() const noexcept override { return m_info; }
            bool initialize(const CaptureRegion&, std::string&) override { return true; }
            bool capture(CaptureFrameView& out, std::string&) override {
                const int off = m_off.load(std::memory_order_acquire);
                if (off == 588) m_c588.fetch_add(1, std::memory_order_acq_rel);
                if (off == 668) m_c668.fetch_add(1, std::memory_order_acq_rel);
                m_cur = m_doc.rowRange(off, off + 540).clone();
                out.data = m_cur.data;
                out.stride = static_cast<int>(m_cur.step);
                out.width = m_cur.cols;
                out.height = m_cur.rows;
                out.format = CapturePixelFormat::Bgr24;
                return true;
            }
            void releaseFrame() noexcept override {}
            void shutdown() noexcept override { m_cur.release(); }
        private:
            CaptureBackendInfo m_info{"memory", "NarrowOverlapBackend", true, false, {}};
            const cv::Mat& m_doc;
            std::atomic<int>& m_off;
            std::atomic<int>& m_c588;
            std::atomic<int>& m_c668;
            cv::Mat m_cur;
        };

        setCaptureBackendFactoryForTesting([&]() {
            return std::make_unique<NarrowOverlapBackend>(doc, curOffset, sampled588, sampled668);
        });

        auto& sc = ScrollCapture::instance();
        sc.shutdown();
        ScrollCaptureResult completed{};
        sc.setCompletionCallback([&](const ScrollCaptureResult& r) { completed = r; });

        ScrollCaptureOptions opts{};
        opts.mode = ScrollMode::Manual;
        opts.manualBackgroundPolling = true;
        opts.forceManualPollForMemoryTest = true;
        opts.captureRect = {0, 0, kW, kViewH};
        sc.start(opts);

        for (int i = 0; i < 100 && sc.currentFrameCount() < 1; ++i) {
            std::this_thread::sleep_for(std::chrono::milliseconds(5));
        }
        ASSERT_EQ(sc.currentFrameCount(), 1);

        // 跳到仅剩 32px 窄重叠的 Y=508 -> 触发常规匹配失配
        curOffset.store(508, std::memory_order_release);
        for (int i = 0; i < 120 && !sc.isOverlapLost(); ++i) {
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        ASSERT_TRUE(sc.isOverlapLost());

        // 在新位置平稳前滚两步 (588 -> 668，累计 160px >= 135px) 触发重锚前门禁
        curOffset.store(588, std::memory_order_release);
        for (int i = 0; i < 120 && sampled588.load(std::memory_order_acquire) < 2; ++i) {
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        EXPECT_TRUE(sc.isOverlapLost()); // 1 步 80px 绝不提前重锚
        curOffset.store(668, std::memory_order_release);
        for (int i = 0; i < 200 && sc.isOverlapLost(); ++i) {
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        EXPECT_FALSE(sc.isOverlapLost());

        sc.stop();
        ASSERT_TRUE(completed.success);
        // 精确还原 0..1208px，绝不可出现整屏硬拼导致的 1240px（32px 重叠）！
        EXPECT_NEAR(completed.stitchedImage.rows, 668 + kViewH, 4);
        sc.shutdown();
        setCaptureBackendFactoryForTesting(nullptr);
    }
}

TEST(ScrollCaptureV2Test, AutoScrollRecoverySeparatesLazyLoadStagnationFromOvershootMismatch) {
    using namespace tools3000::capture;
    using namespace tools3000::capture::scroll_guards;

    // 1. 生产策略状态机精确验证：分支 1（真正静止/懒加载）与 分支 2（超调失配）完全解耦
    {
        AutoScrollRecoveryStateMachine sm(AutoScrollRecoveryPolicy::production());
        int wheelUnits = 360;
        constexpr int kMinWheel = 48;

        // 连续 2 次静止：第 1 次 Continue，第 2 次必须触发 260ms 懒加载沉降核验！
        EXPECT_EQ(sm.onUnchangedOrRebound(true, false), AutoScrollNonMatchAction::Continue);
        EXPECT_EQ(sm.stagnantProbes(), 1);
        EXPECT_EQ(sm.overshootFailures(), 0);

        EXPECT_EQ(sm.onUnchangedOrRebound(true, false), AutoScrollNonMatchAction::WaitLazyLoadAndRecheck);
        EXPECT_EQ(sm.stagnantProbes(), 2);
        EXPECT_EQ(sm.policy().lazyLoadWaitMs, 260);

        // 若懒加载沉降后成功出图前滚 -> 计数器全部清零
        sm.onForwardSuccess();
        EXPECT_EQ(sm.stagnantProbes(), 0);
        EXPECT_EQ(sm.overshootFailures(), 0);

        // 连续 3 次静止 -> 第 3 次才确认真正触底 StopAtBottom
        EXPECT_EQ(sm.onUnchangedOrRebound(true, false), AutoScrollNonMatchAction::Continue);
        EXPECT_EQ(sm.onUnchangedOrRebound(true, false), AutoScrollNonMatchAction::WaitLazyLoadAndRecheck);
        EXPECT_EQ(sm.onUnchangedOrRebound(true, false), AutoScrollNonMatchAction::StopAtBottom);
        sm.reset();

        // 关键隔离断言：2 次静止后紧跟 1 次超调失配，绝不能触发 StopAtBottom！
        // 超调失配独立记入 overshootFailures 并把 wheelUnits 压降至 45%
        EXPECT_EQ(sm.onUnchangedOrRebound(true, false), AutoScrollNonMatchAction::Continue);
        EXPECT_EQ(sm.onUnchangedOrRebound(true, false), AutoScrollNonMatchAction::WaitLazyLoadAndRecheck);
        EXPECT_EQ(sm.onOvershootMismatch(wheelUnits, kMinWheel), AutoScrollNonMatchAction::Continue);
        EXPECT_EQ(sm.stagnantProbes(), 0);
        EXPECT_EQ(sm.overshootFailures(), 1);
        EXPECT_EQ(wheelUnits, 162); // round(360 * 0.45)

        // 连续第 2 次超调 -> Continue，步长再次按 45% 压降
        EXPECT_EQ(sm.onOvershootMismatch(wheelUnits, kMinWheel), AutoScrollNonMatchAction::Continue);
        EXPECT_EQ(sm.overshootFailures(), 2);
        EXPECT_EQ(wheelUnits, 73); // round(162 * 0.45)

        // 连续第 3 次超调 -> 安全驻留 HoldForManualOvershoot，等待用户手动接管
        EXPECT_EQ(sm.onOvershootMismatch(wheelUnits, kMinWheel), AutoScrollNonMatchAction::HoldForManualOvershoot);
        EXPECT_EQ(sm.overshootFailures(), 3);
        EXPECT_EQ(wheelUnits, kMinWheel); // clamped to minWheelUnits
    }

    // 2. 端到端自动滚动实测：连续 3 轮富纹理超调失配帧不得在第 1 帧就按静止触底结束，
    //    而应在耗尽 3 轮恢复后安全进入 HoldAtBottom 并保留 isOverlapLost() 提示用户手动接管
    {
        constexpr int kW = 320;
        constexpr int kViewH = 300;
        const cv::Mat doc = buildScrollV2RichVerticalDoc(kW, 2000);
        const std::vector<cv::Mat> overshootSeq = {
            doc.rowRange(0, kViewH).clone(),
            doc.rowRange(500, 500 + kViewH).clone(),
            doc.rowRange(1000, 1000 + kViewH).clone(),
            doc.rowRange(1500, 1500 + kViewH).clone(),
        };

        setCaptureBackendFactoryForTesting([overshootSeq]() {
            return std::make_unique<ScrollV2SequenceBackend>(overshootSeq);
        });

        auto& sc = ScrollCapture::instance();
        sc.shutdown();
        ScrollCaptureOptions opts{};
        opts.mode = ScrollMode::Auto;
        opts.interactiveHoldAtBottom = true;
        opts.captureRect = {0, 0, kW, kViewH};
        sc.start(opts);

        for (int i = 0; i < 150 && sc.runtimeState() == ScrollRuntimeState::AutoScrolling; ++i) {
            std::this_thread::sleep_for(std::chrono::milliseconds(10));
        }
        EXPECT_EQ(sc.runtimeState(), ScrollRuntimeState::HoldAtBottom);
        EXPECT_FALSE(sc.isAutoScrolling());
        EXPECT_TRUE(sc.isOverlapLost());
        EXPECT_EQ(sc.currentFrameCount(), 1); // 绝不静默硬拼无重叠超调帧！

        sc.shutdown();
        setCaptureBackendFactoryForTesting(nullptr);
    }
}
