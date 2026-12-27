#include "capture/core/CaptureCollage.h"
#include "capture/editor/CaptureToolbarAccessibility.h"
#include "capture/editor/CaptureToolbarCustomizer.h"
#include "capture/editor/CaptureToolbarLayout.h"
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
    const auto* cz = state.activePopupAs<ToolbarCustomizerPopoverState>();
    ASSERT_NE(cz, nullptr);
    ASSERT_TRUE(cz->more);
    ASSERT_FALSE(cz->rows.empty());
    const auto& first = cz->rows.front();
    EXPECT_EQ(first.id, "collage");
    EXPECT_TRUE(first.enabled);
    ToolbarButton button{};
    ASSERT_TRUE(captureToolForId(state, first.id, button));
    EXPECT_EQ(button.command, ToolbarCommand::StartCollage);
    EXPECT_TRUE(isToolbarButtonEnabled(button, state));
    ASSERT_TRUE(state.enterRecordRegionSession());
    EXPECT_FALSE(isToolbarButtonEnabled(button, state));
    state.enterLiveScreenshotSession();
    ASSERT_TRUE(state.enterHistoryRecallSession(0));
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

TEST(CaptureCollageTest, HiddenToolbarNeverTakesOverDragCursor) {
    CaptureCollage c;
    c.regions = {{10, 10, 200, 100}};
    c.buttons[4] = {100, 150, 80, 40};
    EXPECT_EQ(c.hit({120, 160}), 4);
    c.dragging = true;
    c.start = {40, 120};
    c.end = {120, 160};
    EXPECT_EQ(c.hit(c.end), -1);
    c.finishDrag({400, 300});
    EXPECT_EQ(c.hit(c.end), 4);
    EXPECT_EQ(c.hit({181, 160}), -1);
}

TEST(CaptureCollageTest, TinySecondDragKeepsFirstRegionForRetry) {
    CaptureCollage c;
    c.regions = {{1, 1, 4, 4}};
    c.start = {6, 6};
    c.end = {7, 7};
    c.dragging = true;
    c.finishDrag({12, 12});
    ASSERT_EQ(c.regions.size(), 1u);
    EXPECT_FALSE(c.dragging);
    EXPECT_TRUE(c.compose(cv::Mat::zeros(12, 12, CV_8UC3)).empty());
    c.dragging = true;
    c.end = {10, 10};
    c.finishDrag({12, 12});
    ASSERT_EQ(c.regions.size(), 2u);
    EXPECT_EQ(c.regions.front(), cv::Rect(1, 1, 4, 4));
    EXPECT_EQ(c.regions.back(), cv::Rect(6, 6, 4, 4));
    c.undo();
    EXPECT_FALSE(c.active());
}

TEST(CaptureCollageTest, PointerCtrlClipAndSelfCaptureChangedGuards) {
    CaptureCollage c;
    EXPECT_FALSE(c.isCtrlPressed(false, false, false));
    EXPECT_TRUE(c.isCtrlPressed(true, false, false));
    EXPECT_TRUE(c.isCtrlPressed(false, true, false));
    EXPECT_TRUE(c.isCtrlPressed(false, false, true));
    c.ctrlHeld = true;
    EXPECT_TRUE(c.isCtrlPressed(false, false, false));

    // 2. First region is safely clipped to frozen frame bounds (supports reverse drags).
    EXPECT_TRUE(CaptureCollage::clipFirstRegion({0, 0}, {100, 100}, {}).empty());
    EXPECT_EQ(CaptureCollage::clipFirstRegion({-10, 100}, {200, 300}, {1000, 800}),
              cv::Rect(0, 100, 200, 200));
    EXPECT_EQ(CaptureCollage::clipFirstRegion({300, 400}, {100, 150}, {1000, 800}),
              cv::Rect(100, 150, 200, 250));

    // 3. Self-targeted WM_CAPTURECHANGED must NOT cancel active collage dragging.
    EXPECT_FALSE(CaptureCollage::shouldCancelOnCaptureChanged(0x1234u, 0x1234u));
    EXPECT_TRUE(CaptureCollage::shouldCancelOnCaptureChanged(0x5678u, 0x1234u));
    EXPECT_TRUE(CaptureCollage::shouldCancelOnCaptureChanged(0u, 0x1234u));
}

} // namespace tools3000::capture
