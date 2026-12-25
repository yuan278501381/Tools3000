// ─────────────────────────────────────────────────────────────────────────────
// test_seasonal_decorations_v1722.inc — 离线节日点缀声明式解析器与工具栏几何避让单测
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/SeasonalDecorations.h"
#include "capture/SeasonalToolbarDecorator.h"

namespace {

tools3000::core::SeasonalTheme evalSeasonal(
    int year,
    int month,
    int day,
    const char* lang,
    const char* region = "global",
    const char* mode = "auto",
    const char* preview = "auto",
    bool allowDebug = true) {
    tools3000::core::SeasonalResolveInput in{};
    in.localDate = {year, month, day};
    in.languageTag = lang;
    in.resolvedRegion = region;
    in.decorationsMode = mode;
    in.previewTheme = preview;
    in.allowDebugPreview = allowDebug;
    return tools3000::core::resolveSeasonalTheme(in);
}

}  // namespace

TEST(SeasonalDecorationsTest, ChristmasWindowAndCulturalNeutrality) {
    using tools3000::core::SeasonalTheme;

    // 12-22 窗外返回 None；12-23 ~ 12-26 生效；12-27 退场
    EXPECT_EQ(evalSeasonal(2026, 12, 22, "zh-CN", "CN"), SeasonalTheme::None);
    EXPECT_EQ(evalSeasonal(2026, 12, 23, "zh-CN", "CN"), SeasonalTheme::Christmas);
    EXPECT_EQ(evalSeasonal(2026, 12, 25, "en-US", "global"), SeasonalTheme::Christmas);
    EXPECT_EQ(evalSeasonal(2026, 12, 26, "ja-JP", "JP"), SeasonalTheme::Christmas);
    EXPECT_EQ(evalSeasonal(2026, 12, 27, "en-US", "global"), SeasonalTheme::None);

    // 非圣诞文化圈（ar / tr / id）自动降级为无宗教符号冬日初雪
    EXPECT_EQ(evalSeasonal(2026, 12, 24, "ar-SA", "global"), SeasonalTheme::WinterSnow);
    EXPECT_EQ(evalSeasonal(2026, 12, 25, "tr-TR", "global"), SeasonalTheme::WinterSnow);
    EXPECT_EQ(evalSeasonal(2026, 12, 26, "id-ID", "global"), SeasonalTheme::WinterSnow);
}

TEST(SeasonalDecorationsTest, NewYearGlobalWindow) {
    using tools3000::core::SeasonalTheme;

    // 12-30 窗外；12-31 ~ 01-02 全球通用（含 ar/tr/id/zh/en）；01-03 退场
    EXPECT_EQ(evalSeasonal(2026, 12, 30, "en-US", "global"), SeasonalTheme::None);
    EXPECT_EQ(evalSeasonal(2026, 12, 31, "en-US", "global"), SeasonalTheme::NewYear);
    EXPECT_EQ(evalSeasonal(2027, 1, 1, "ar-SA", "global"), SeasonalTheme::NewYear);
    EXPECT_EQ(evalSeasonal(2027, 1, 2, "zh-CN", "CN"), SeasonalTheme::NewYear);
    EXPECT_EQ(evalSeasonal(2027, 1, 3, "zh-CN", "CN"), SeasonalTheme::None);
}

TEST(SeasonalDecorationsTest, LunarSpringFestivalExactAnchors2024To2035) {
    using tools3000::core::SeasonalTheme;

    struct Case {
        int year;
        int preEveMonth, preEveDay;
        int eveMonth, eveDay;
        int cnyMonth, cnyDay;
        int day7Month, day7Day;
        int day8Month, day8Day;
    };
    const Case cases[] = {
        {2024, 2, 8,  2, 9,  2, 10, 2, 16, 2, 17},
        {2025, 1, 27, 1, 28, 1, 29, 2, 4,  2, 5},   // 跨月除夕到初七
        {2026, 2, 15, 2, 16, 2, 17, 2, 23, 2, 24},
        {2028, 1, 24, 1, 25, 1, 26, 2, 1,  2, 2},   // 闰年跨月
        {2031, 1, 21, 1, 22, 1, 23, 1, 29, 1, 30},
        {2033, 1, 29, 1, 30, 1, 31, 2, 6,  2, 7},   // 跨月
        {2035, 2, 6,  2, 7,  2, 8,  2, 14, 2, 15},
    };

    for (const auto& c : cases) {
        EXPECT_EQ(evalSeasonal(c.year, c.preEveMonth, c.preEveDay, "zh-CN", "CN"), SeasonalTheme::None);
        EXPECT_EQ(evalSeasonal(c.year, c.eveMonth, c.eveDay, "zh-CN", "CN"), SeasonalTheme::SpringFestival);
        EXPECT_EQ(evalSeasonal(c.year, c.cnyMonth, c.cnyDay, "zh-TW", "global"), SeasonalTheme::SpringFestival);
        EXPECT_EQ(evalSeasonal(c.year, c.cnyMonth, c.cnyDay, "ko-KR", "global"), SeasonalTheme::SpringFestival);
        EXPECT_EQ(evalSeasonal(c.year, c.cnyMonth, c.cnyDay, "vi-VN", "global"), SeasonalTheme::SpringFestival);
        // 英文界面但地区偏好为中国大陆也应呈现春节氛围
        EXPECT_EQ(evalSeasonal(c.year, c.cnyMonth, c.cnyDay, "en-US", "CN"), SeasonalTheme::SpringFestival);
        EXPECT_EQ(evalSeasonal(c.year, c.day7Month, c.day7Day, "zh-CN", "CN"), SeasonalTheme::SpringFestival);
        EXPECT_EQ(evalSeasonal(c.year, c.day8Month, c.day8Day, "zh-CN", "CN"), SeasonalTheme::None);

        // 非东亚/中文文化圈在春节期间静默不打扰
        EXPECT_EQ(evalSeasonal(c.year, c.cnyMonth, c.cnyDay, "en-US", "global"), SeasonalTheme::None);
        EXPECT_EQ(evalSeasonal(c.year, c.cnyMonth, c.cnyDay, "de-DE", "global"), SeasonalTheme::None);
    }
}

TEST(SeasonalDecorationsTest, LunarMidAutumnExactAnchors2024To2035) {
    using tools3000::core::SeasonalTheme;

    struct MidCase {
        int year;
        int d13M, d13D;
        int d14M, d14D;
        int d15M, d15D;
        int d16M, d16D;
        int d17M, d17D;
    };
    const MidCase cases[] = {
        {2024, 9, 15, 9, 16, 9, 17, 9, 18, 9, 19},
        {2025, 10, 4, 10, 5, 10, 6, 10, 7, 10, 8},
        {2026, 9, 23, 9, 24, 9, 25, 9, 26, 9, 27},
        {2031, 9, 29, 9, 30, 10, 1, 10, 2, 10, 3}, // 跨 9/30 ~ 10/2
        {2035, 9, 14, 9, 15, 9, 16, 9, 17, 9, 18},
    };

    for (const auto& c : cases) {
        EXPECT_EQ(evalSeasonal(c.year, c.d13M, c.d13D, "zh-CN", "CN"), SeasonalTheme::None);
        EXPECT_EQ(evalSeasonal(c.year, c.d14M, c.d14D, "zh-CN", "CN"), SeasonalTheme::MidAutumn);
        EXPECT_EQ(evalSeasonal(c.year, c.d15M, c.d15D, "zh-CN", "CN"), SeasonalTheme::MidAutumn);
        EXPECT_EQ(evalSeasonal(c.year, c.d16M, c.d16D, "zh-CN", "CN"), SeasonalTheme::MidAutumn);
        EXPECT_EQ(evalSeasonal(c.year, c.d17M, c.d17D, "zh-CN", "CN"), SeasonalTheme::None);
        EXPECT_EQ(evalSeasonal(c.year, c.d15M, c.d15D, "en-US", "global"), SeasonalTheme::None);
    }
}

TEST(SeasonalDecorationsTest, OffSwitchAndDebugPreviewGuard) {
    using tools3000::core::SeasonalTheme;

    // 非节日日期默认返回 None
    EXPECT_EQ(evalSeasonal(2026, 6, 15, "zh-CN", "CN"), SeasonalTheme::None);

    // 主开关为 off 时，即便在圣诞节当日或配置了预览主题也必须彻底关闭
    EXPECT_EQ(evalSeasonal(2026, 12, 25, "zh-CN", "CN", "off", "auto", true), SeasonalTheme::None);
    EXPECT_EQ(evalSeasonal(2026, 6, 15, "zh-CN", "CN", "off", "christmas", true), SeasonalTheme::None);

    // 调试预览仅在 allowDebugPreview == true 时生效
    EXPECT_EQ(evalSeasonal(2026, 6, 15, "zh-CN", "CN", "auto", "christmas", true), SeasonalTheme::Christmas);
    EXPECT_EQ(evalSeasonal(2026, 6, 15, "zh-CN", "CN", "auto", "winter_snow", true), SeasonalTheme::WinterSnow);
    EXPECT_EQ(evalSeasonal(2026, 6, 15, "zh-CN", "CN", "auto", "new_year", true), SeasonalTheme::NewYear);
    EXPECT_EQ(evalSeasonal(2026, 6, 15, "zh-CN", "CN", "auto", "spring_festival", true), SeasonalTheme::SpringFestival);
    EXPECT_EQ(evalSeasonal(2026, 6, 15, "zh-CN", "CN", "auto", "mid_autumn", true), SeasonalTheme::MidAutumn);

    // allowDebugPreview == false 时忽略 previewTheme，自动按日期回退为 None
    EXPECT_EQ(evalSeasonal(2026, 6, 15, "zh-CN", "CN", "auto", "christmas", false), SeasonalTheme::None);
    EXPECT_EQ(evalSeasonal(2026, 12, 25, "zh-CN", "CN", "auto", "mid_autumn", false), SeasonalTheme::Christmas);
}

TEST(SeasonalDecorationsTest, SettingNormalizersAndValidators) {
    using namespace tools3000::core;

    EXPECT_EQ(normalizeSeasonalDecorationsSetting("auto"), "auto");
    EXPECT_EQ(normalizeSeasonalDecorationsSetting("OFF"), "off");
    EXPECT_EQ(normalizeSeasonalDecorationsSetting("false"), "off");
    EXPECT_EQ(normalizeSeasonalDecorationsSetting("unknown"), "auto");

    EXPECT_EQ(normalizeSeasonalMotionModeSetting("static"), "static");
    EXPECT_EQ(normalizeSeasonalMotionModeSetting("entrance"), "entrance");
    EXPECT_EQ(normalizeSeasonalMotionModeSetting("gentle_snow"), "gentle_snow");
    EXPECT_EQ(normalizeSeasonalMotionModeSetting("invalid"), "entrance");

    EXPECT_EQ(normalizeSeasonalPreviewThemeSetting("spring_festival"), "spring_festival");
    EXPECT_EQ(normalizeSeasonalPreviewThemeSetting("bad"), "auto");

    EXPECT_TRUE(isValidSeasonalDecorationsSetting("auto"));
    EXPECT_TRUE(isValidSeasonalDecorationsSetting("off"));
    EXPECT_FALSE(isValidSeasonalDecorationsSetting("on"));

    EXPECT_TRUE(isValidSeasonalMotionModeSetting("static"));
    EXPECT_TRUE(isValidSeasonalMotionModeSetting("entrance"));
    EXPECT_TRUE(isValidSeasonalMotionModeSetting("gentle_snow"));
    EXPECT_FALSE(isValidSeasonalMotionModeSetting("fast"));

    EXPECT_TRUE(isValidSeasonalPreviewThemeSetting("auto"));
    EXPECT_TRUE(isValidSeasonalPreviewThemeSetting("winter_snow"));
    EXPECT_FALSE(isValidSeasonalPreviewThemeSetting("halloween"));
}

TEST(SeasonalToolbarDecoratorTest, GeometryAvoidsSelectionAndScreenEdges) {
    using tools3000::capture::SeasonalAnchorCorner;
    using tools3000::capture::computeSeasonalToolbarPlacement;

    const D2D1_SIZE_F canvas = D2D1::SizeF(1920.0f, 1080.0f);

    // 1. 工具栏位于选区上方且顶边距离屏顶 >= 16px -> 默认左上角挂载
    {
        const D2D1_RECT_F sel = D2D1::RectF(300.0f, 300.0f, 900.0f, 700.0f);
        const D2D1_RECT_F bar = D2D1::RectF(300.0f, 240.0f, 760.0f, 282.0f);
        const auto p = computeSeasonalToolbarPlacement(bar, sel, canvas, 1.0f);
        EXPECT_EQ(p.anchor, SeasonalAnchorCorner::TopLeft);
        EXPECT_TRUE(p.drawBadge);
        EXPECT_FALSE(p.topEdgeInsetOnly);
        EXPECT_FALSE(p.badgeMirroredX);
    }

    // 2. 工具栏位于选区上方但左侧贴屏 (< 10px) -> 自动镜像至右上角
    {
        const D2D1_RECT_F sel = D2D1::RectF(4.0f, 300.0f, 700.0f, 700.0f);
        const D2D1_RECT_F bar = D2D1::RectF(4.0f, 240.0f, 460.0f, 282.0f);
        const auto p = computeSeasonalToolbarPlacement(bar, sel, canvas, 1.0f);
        EXPECT_EQ(p.anchor, SeasonalAnchorCorner::TopRight);
        EXPECT_TRUE(p.drawBadge);
        EXPECT_TRUE(p.badgeMirroredX);
    }

    // 3. 工具栏紧贴选区底边上方间隙仅 8px (< 16px)，下方空阔 -> 自动翻转至背离选区的左下角，且顶边微线严格内敛
    {
        const D2D1_RECT_F sel = D2D1::RectF(300.0f, 200.0f, 900.0f, 600.0f);
        const D2D1_RECT_F bar = D2D1::RectF(300.0f, 608.0f, 760.0f, 650.0f);
        const auto p = computeSeasonalToolbarPlacement(bar, sel, canvas, 1.0f);
        EXPECT_EQ(p.anchor, SeasonalAnchorCorner::BottomLeft);
        EXPECT_TRUE(p.drawBadge);
        EXPECT_TRUE(p.badgeOnBottom);
        EXPECT_TRUE(p.topEdgeInsetOnly);
    }

    // 4. 工具栏紧贴屏幕顶边 (< 16px) 且下方安全 -> 翻转至左下角避免挂件被顶边裁半
    {
        const D2D1_RECT_F sel = D2D1::RectF(300.0f, 400.0f, 900.0f, 700.0f);
        const D2D1_RECT_F bar = D2D1::RectF(300.0f, 6.0f, 760.0f, 48.0f);
        const auto p = computeSeasonalToolbarPlacement(bar, sel, canvas, 1.0f);
        EXPECT_EQ(p.anchor, SeasonalAnchorCorner::BottomLeft);
        EXPECT_TRUE(p.drawBadge);
        EXPECT_TRUE(p.topEdgeInsetOnly);
    }

    // 5. 全屏大选区且工具栏位于选区内部 -> 自动收敛为 CompactInset（0 外探，不遮挡待截像素）
    {
        const D2D1_RECT_F sel = D2D1::RectF(0.0f, 0.0f, 1920.0f, 1080.0f);
        const D2D1_RECT_F bar = D2D1::RectF(400.0f, 1020.0f, 860.0f, 1062.0f);
        const auto p = computeSeasonalToolbarPlacement(bar, sel, canvas, 1.0f);
        EXPECT_EQ(p.anchor, SeasonalAnchorCorner::CompactInset);
        EXPECT_FALSE(p.drawBadge);
        EXPECT_TRUE(p.drawTopEdgeTrim);
        EXPECT_TRUE(p.topEdgeInsetOnly);
    }

    // 6. 工具栏位于选区底边仅 8px 且同时贴近屏幕底边 (< 16px) -> 自动收敛为 CompactInset
    {
        const D2D1_RECT_F sel = D2D1::RectF(200.0f, 100.0f, 900.0f, 1024.0f);
        const D2D1_RECT_F bar = D2D1::RectF(200.0f, 1032.0f, 660.0f, 1072.0f);
        const auto p = computeSeasonalToolbarPlacement(bar, sel, canvas, 1.0f);
        EXPECT_EQ(p.anchor, SeasonalAnchorCorner::CompactInset);
        EXPECT_FALSE(p.drawBadge);
    }
}
