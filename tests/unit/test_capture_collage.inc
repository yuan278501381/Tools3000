#include "capture/CaptureCollage.h"
#include "capture/CaptureToolbarAccessibility.h"
#include "capture/CaptureToolbarCustomizer.h"
#include "capture/CaptureToolbarLayout.h"
#include <gtest/gtest.h>

namespace tools3000::capture {

TEST(CaptureCollageTest, MoreMenuOffersCollageWithUnusedToolAtDoubleScale) {
    CaptureState state;
    state.state = OverlayState::Selected;
    state.dpiScale = 2.0f;
    state.collage.enabled = true;
    state.isMarkupToolActive = true;
    const auto desktop = D2D1::SizeF(3456, 2160);
    rebuildCaptureToolbar(state, D2D1::RectF(200, 200, 1300, 700), desktop);
    openToolbarCustomizerPopover(state, state.primaryToolbarRect, desktop, nullptr, true);
    ASSERT_TRUE(state.toolbarCustomizer.more);
    ASSERT_FALSE(state.toolbarCustomizer.rows.empty());
    const auto& first = state.toolbarCustomizer.rows.front();
    EXPECT_EQ(first.id, "collage");
    EXPECT_TRUE(first.enabled);
    ToolbarButton button{};
    ASSERT_TRUE(captureToolForId(state, first.id, button));
    EXPECT_EQ(button.command, ToolbarCommand::StartCollage);
    EXPECT_TRUE(isToolbarButtonEnabled(button, state));
    state.mode = OverlayMode::RecordRegion;
    EXPECT_FALSE(isToolbarButtonEnabled(button, state));
    state.mode = OverlayMode::Screenshot;
    state.historyMode = true;
    EXPECT_FALSE(isToolbarButtonEnabled(button, state));
}

TEST(CaptureCollageTest, CopiesOnlyChosenPixelsInSelectionOrder) {
    cv::Mat frame(8, 10, CV_8UC4, cv::Scalar(0, 0, 255, 255));
    CaptureCollage c;
    c.regions = {{6, 6, 4, 2}, {0, 0, 2, 4}};
    frame(c.regions[0]).setTo(cv::Scalar(11, 22, 33, 255));
    frame(c.regions[1]).setTo(cv::Scalar(66, 44, 22, 255));
    for (bool across : {false, true}) {
        c.horizontal = across;
        const auto out = c.compose(frame);
        ASSERT_EQ(out.type(), CV_8UC3);
        ASSERT_EQ(out.size(), across ? cv::Size(6, 4) : cv::Size(4, 6));
        cv::Mat expected(out.size(), CV_8UC3, cv::Scalar::all(255));
        expected(cv::Rect(0, across ? 1 : 0, 4, 2)).setTo(cv::Scalar(11, 22, 33));
        expected(cv::Rect(across ? 4 : 1, across ? 0 : 2, 2, 4)).setTo(cv::Scalar(66, 44, 22));
        EXPECT_EQ(cv::norm(expected, out, cv::NORM_INF), 0);
    }
}

TEST(CaptureCollageTest, ClipsReverseDragsAndUndoesWithoutMutatingSource) {
    CaptureCollage c;
    c.regions = {{3, 3, 2, 2}};
    c.start = {3, 4};
    c.end = {-2, -1};
    c.dragging = true;
    c.finishDrag({5, 5});
    ASSERT_EQ(c.regions.size(), 2u);
    EXPECT_EQ(c.regions.back(), cv::Rect(0, 0, 3, 4));
    cv::Mat source(5, 5, CV_8UC3, cv::Scalar::all(7));
    auto output = c.compose(source);
    ASSERT_FALSE(output.empty());
    output.setTo(cv::Scalar::all(1));
    EXPECT_EQ(cv::norm(source, cv::NORM_INF), 7);
    c.dragging = true;
    c.undo();
    EXPECT_TRUE(c.active());
    c.undo();
    EXPECT_FALSE(c.active());
}

TEST(CaptureCollageTest, RejectsOversizeAndInvalidRegionsBeforeAllocation) {
    CaptureCollage c;
    c.regions = {{0, 0, 18000, 2}, {0, 2, 18000, 2}};
    EXPECT_TRUE(c.outputSize({18000, 4}, true).empty());
    EXPECT_EQ(c.outputSize({18000, 4}, false), cv::Size(18000, 4));
    c.regions = {{0, 0, 6000, 100}, {0, 0, 100, 6000}};
    EXPECT_TRUE(c.outputSize({6000, 6000}, false).empty());
    c.regions[0].x = INT_MAX;
    EXPECT_TRUE(c.outputSize({6000, 6000}, true).empty());
    c.regions.assign(CaptureCollage::MaxRegions, {0, 0, 3, 3});
    c.end = {3, 3};
    c.finishDrag({3, 3});
    EXPECT_TRUE(c.rejected);
    EXPECT_EQ(c.regions.size(), CaptureCollage::MaxRegions);
    EXPECT_TRUE(c.compose(cv::Mat(3, 3, CV_8UC1)).empty());
}

} // namespace tools3000::capture
