// ─────────────────────────────────────────────────────────────────────────────
// test_beauty_shell_443.inc — Issue #443 美化外壳细线留白 / 手动滑块 / 配置记忆 /
//                              极简白底防粘连 / FastStone 撕裂边缘 防回退单测
// ─────────────────────────────────────────────────────────────────────────────

#include "capture/core/CaptureMarkupPreferences.h"

TEST(BeautyShell443Test, ThinLinePaddingPresetsDimensionsCleanColorAndPalettesUnchanged) {
    using namespace tools3000::capture;

    // 1. 留白预设必须包含 Auto(-1) 及 4px / 6px 细线高频档位
    auto hasPreset = [](int target) {
        return std::find(kBeautyPaddingPresets.begin(), kBeautyPaddingPresets.end(), target) !=
               kBeautyPaddingPresets.end();
    };
    EXPECT_TRUE(hasPreset(kBeautyPaddingAuto));
    EXPECT_TRUE(hasPreset(4));
    EXPECT_TRUE(hasPreset(6));
    EXPECT_EQ(kBeautyPaddingSliderMin, 0);
    EXPECT_EQ(kBeautyPaddingSliderMax, 96);

    // 2. 铁律守卫：现有 8 套画布渐变预设 RGB 与 bloomStrength 一字未改
    auto expectPaletteEq = [](BeautyBackgroundType type,
                              BeautyRgbColor e1, BeautyRgbColor e2, BeautyRgbColor e3, float eBloom) {
        const auto p = resolveBeautyPaletteRgb(type);
        EXPECT_EQ(p.c1.r, e1.r); EXPECT_EQ(p.c1.g, e1.g); EXPECT_EQ(p.c1.b, e1.b);
        EXPECT_EQ(p.c2.r, e2.r); EXPECT_EQ(p.c2.g, e2.g); EXPECT_EQ(p.c2.b, e2.b);
        EXPECT_EQ(p.c3.r, e3.r); EXPECT_EQ(p.c3.g, e3.g); EXPECT_EQ(p.c3.b, e3.b);
        EXPECT_FLOAT_EQ(p.bloomStrength, eBloom);
    };
    expectPaletteEq(BeautyBackgroundType::StudioSlate,      {99, 102, 241},  {139, 92, 246},  {236, 72, 153},  22.0f);
    expectPaletteEq(BeautyBackgroundType::PaperChalk,       {251, 113, 133}, {249, 115, 22},  {250, 204, 21},  22.0f);
    expectPaletteEq(BeautyBackgroundType::SilkMist,         {14, 165, 233},  {20, 184, 166},  {16, 185, 129},  20.0f);
    expectPaletteEq(BeautyBackgroundType::MidnightGraphite, {51, 65, 85},    {30, 41, 59},    {9, 13, 22},     16.0f);
    expectPaletteEq(BeautyBackgroundType::PureMinimal,      {248, 250, 252}, {226, 232, 240}, {203, 213, 225}, 12.0f);
    expectPaletteEq(BeautyBackgroundType::AiryGlacier,      {236, 249, 254}, {224, 243, 250}, {236, 250, 245}, 14.0f);
    expectPaletteEq(BeautyBackgroundType::DuskMountains,    {49, 52, 115},   {128, 68, 98},   {212, 118, 72},  18.0f);
    expectPaletteEq(BeautyBackgroundType::MistyLakeDawn,    {125, 188, 228}, {186, 210, 212}, {76, 98, 118},   16.0f);

    // 3. 4px 与 6px 细线留白输出精确尺寸、同心圆角收束且彩色衬边通透不糊黑
    cv::Mat src(140, 200, CV_8UC3, cv::Scalar(245, 246, 248));
    for (int thinPad : {4, 6}) {
        BeautyShellOptions opt{};
        opt.enabled = true;
        opt.style = BeautyShellStyle::Canvas;
        opt.bgType = BeautyBackgroundType::SunriseCoral; // 高亮珊瑚橙，便于断言绝不被黑阴影糊脏
        opt.padding = thinPad;
        opt.cornerRadius = 24.0f;

        const float effInnerR = resolveEffectiveInnerCornerRadius(opt.cornerRadius, thinPad, src.cols, src.rows);
        EXPECT_LE(effInnerR, static_cast<float>(thinPad) + 6.0f + 0.01f);
        const float outerR = resolveOuterShellCornerRadius(opt.cornerRadius, thinPad);
        EXPECT_NEAR(outerR, effInnerR + static_cast<float>(thinPad), 0.05f);

        cv::Mat out = applyBeautyShell(src, opt);
        ASSERT_FALSE(out.empty());
        EXPECT_EQ(out.type(), CV_8UC4);
        EXPECT_EQ(out.cols, src.cols + 2 * thinPad);
        EXPECT_EQ(out.rows, src.rows + 2 * thinPad);

        // 采样上下左右细线中点：应呈现鲜亮珊瑚/橙金色，绝不被黑阴影压暗成深灰黑
        const cv::Vec4b topMid = out.at<cv::Vec4b>(thinPad / 2, out.cols / 2);
        const cv::Vec4b botMid = out.at<cv::Vec4b>(out.rows - 1 - thinPad / 2, out.cols / 2);
        const cv::Vec4b leftMid = out.at<cv::Vec4b>(out.rows / 2, thinPad / 2);
        const cv::Vec4b rightMid = out.at<cv::Vec4b>(out.rows / 2, out.cols - 1 - thinPad / 2);
        EXPECT_EQ(topMid[3], 255);
        EXPECT_EQ(botMid[3], 255);
        EXPECT_EQ(leftMid[3], 255);
        EXPECT_EQ(rightMid[3], 255);
        EXPECT_GT(topMid[2], 190) << "Top thin border darkened unexpectedly at pad=" << thinPad;
        EXPECT_GT(botMid[2], 190) << "Bottom thin border darkened unexpectedly at pad=" << thinPad;
        EXPECT_GT(leftMid[2], 190) << "Left thin border darkened unexpectedly at pad=" << thinPad;
        EXPECT_GT(rightMid[2], 190) << "Right thin border darkened unexpectedly at pad=" << thinPad;
    }

    // 4. 手动滑块任意自定义留白值 (0, 18, 80, 96) 精确生效
    for (int customPad : {0, 18, 80, 96}) {
        EXPECT_EQ(resolveEffectiveBeautyPadding(customPad, src.cols, src.rows), customPad);
        BeautyShellOptions opt{};
        opt.enabled = true;
        opt.style = BeautyShellStyle::Canvas;
        opt.padding = customPad;
        opt.cornerRadius = 8.0f;
        cv::Mat out = applyBeautyShell(src, opt);
        EXPECT_EQ(out.cols, src.cols + 2 * customPad);
        EXPECT_EQ(out.rows, src.rows + 2 * customPad);
    }
}

TEST(BeautyShell443Test, MinimalFramePreventsWhiteOnWhiteBlendWithHairlineAndShadow) {
    using namespace tools3000::capture;

    // 构造纯白文档截图，验证极简边影在白纸环境下清晰分界
    cv::Mat whiteDoc(120, 160, CV_8UC3, cv::Scalar(255, 255, 255));
    BeautyShellOptions opt{};
    opt.enabled = true;
    opt.style = BeautyShellStyle::MinimalFrame;
    opt.cornerRadius = 8.0f;
    opt.minimalFrameBorder = true;
    opt.minimalFrameShowShadow = true;

    int mX = 0, mTop = 0, mBot = 0;
    resolveMinimalFrameMargins(whiteDoc.cols, whiteDoc.rows, true, mX, mTop, mBot);
    EXPECT_GE(mX, 10);
    EXPECT_GE(mTop, 8);
    EXPECT_GE(mBot, 14);

    cv::Mat out = applyBeautyShell(whiteDoc, opt);
    ASSERT_FALSE(out.empty());
    EXPECT_EQ(out.type(), CV_8UC4);
    EXPECT_EQ(out.cols, whiteDoc.cols + mX * 2);
    EXPECT_EQ(out.rows, whiteDoc.rows + mTop + mBot);

    // 1. 四角完全透明
    EXPECT_EQ(out.at<cv::Vec4b>(0, 0)[3], 0);
    EXPECT_EQ(out.at<cv::Vec4b>(0, out.cols - 1)[3], 0);
    EXPECT_EQ(out.at<cv::Vec4b>(out.rows - 1, 0)[3], 0);
    EXPECT_EQ(out.at<cv::Vec4b>(out.rows - 1, out.cols - 1)[3], 0);

    // 2. 原图中心保持纯净不透明白底
    const cv::Vec4b centerPx = out.at<cv::Vec4b>(mTop + whiteDoc.rows / 2, mX + whiteDoc.cols / 2);
    EXPECT_EQ(centerPx[0], 255);
    EXPECT_EQ(centerPx[1], 255);
    EXPECT_EQ(centerPx[2], 255);
    EXPECT_EQ(centerPx[3], 255);

    // 3. 紧贴原图外沿 1px 处存在清晰可见的冷灰发丝描边（非纯白融合）
    const cv::Vec4b topHairline = out.at<cv::Vec4b>(mTop - 1, mX + whiteDoc.cols / 2);
    const cv::Vec4b leftHairline = out.at<cv::Vec4b>(mTop + whiteDoc.rows / 2, mX - 1);
    const cv::Vec4b rightHairline = out.at<cv::Vec4b>(mTop + whiteDoc.rows / 2, mX + whiteDoc.cols);
    EXPECT_GT(topHairline[3], 20);
    EXPECT_LT(topHairline[2], 120);
    EXPECT_GT(leftHairline[3], 20);
    EXPECT_LT(leftHairline[2], 120);
    EXPECT_GT(rightHairline[3], 20);
    EXPECT_LT(rightHairline[2], 120);

    // 4. 外围阴影安全区存在柔和半透明投影像素
    int softShadowPixels = 0;
    for (int y = mTop + whiteDoc.rows + 2; y < out.rows - 1; ++y) {
        const cv::Vec4b px = out.at<cv::Vec4b>(y, mX + whiteDoc.cols / 2);
        if (px[3] > 2 && px[3] < 200) {
            ++softShadowPixels;
        }
    }
    EXPECT_GE(softShadowPixels, 3);

    // 5. 关闭投影仅留边框时进入超紧凑 2px 边距并仍保留发丝描边
    opt.minimalFrameShowShadow = false;
    cv::Mat borderOnly = applyBeautyShell(whiteDoc, opt);
    EXPECT_EQ(borderOnly.cols, whiteDoc.cols + 4);
    EXPECT_EQ(borderOnly.rows, whiteDoc.rows + 4);
    const cv::Vec4b compactTop = borderOnly.at<cv::Vec4b>(1, 2 + whiteDoc.cols / 2);
    EXPECT_GT(compactTop[3], 20);
    EXPECT_LT(compactTop[2], 120);
}

TEST(BeautyShell443Test, TornEdgeDeterministicMasksPeriodicTeethStraightSidesAndShadow) {
    using namespace tools3000::capture;

    cv::Mat src(150, 220, CV_8UC3, cv::Scalar(242, 245, 249));

    auto measureBottomProfileVariation = [](const cv::Mat& bgra, int xBegin, int xEnd,
                                            int& outRange, int& outReversals) {
        std::vector<int> depths;
        depths.reserve(static_cast<size_t>(std::max(0, xEnd - xBegin)));
        for (int x = xBegin; x < xEnd; ++x) {
            int lastOpaqueY = -1;
            for (int y = bgra.rows - 1; y >= 0; --y) {
                if (bgra.at<cv::Vec4b>(y, x)[3] >= 200) {
                    lastOpaqueY = y;
                    break;
                }
            }
            if (lastOpaqueY >= 0) depths.push_back(lastOpaqueY);
        }
        outRange = 0;
        outReversals = 0;
        if (depths.size() < 6) return;
        const auto [mn, mx] = std::minmax_element(depths.begin(), depths.end());
        outRange = *mx - *mn;
        int prevDir = 0;
        for (size_t i = 2; i < depths.size(); i += 2) {
            const int diff = depths[i] - depths[i - 2];
            const int dir = (diff > 0) ? 1 : ((diff < 0) ? -1 : 0);
            if (dir != 0) {
                if (prevDir != 0 && dir != prevDir) ++outReversals;
                prevDir = dir;
            }
        }
    };

    auto measureTopProfileVariation = [](const cv::Mat& bgra, int xBegin, int xEnd, int& outRange) {
        int minY = bgra.rows, maxY = -1;
        for (int x = xBegin; x < xEnd; ++x) {
            for (int y = 0; y < bgra.rows; ++y) {
                if (bgra.at<cv::Vec4b>(y, x)[3] >= 200) {
                    minY = std::min(minY, y);
                    maxY = std::max(maxY, y);
                    break;
                }
            }
        }
        outRange = (maxY >= minY) ? (maxY - minY) : 0;
    };

    auto measureSideProfileVariation = [](const cv::Mat& bgra, bool rightSide, int yBegin, int yEnd, int& outRange) {
        int minX = bgra.cols, maxX = -1;
        for (int y = yBegin; y < yEnd; ++y) {
            if (!rightSide) {
                for (int x = 0; x < bgra.cols; ++x) {
                    if (bgra.at<cv::Vec4b>(y, x)[3] >= 200) {
                        minX = std::min(minX, x);
                        maxX = std::max(maxX, x);
                        break;
                    }
                }
            } else {
                for (int x = bgra.cols - 1; x >= 0; --x) {
                    if (bgra.at<cv::Vec4b>(y, x)[3] >= 200) {
                        minX = std::min(minX, x);
                        maxX = std::max(maxX, x);
                        break;
                    }
                }
            }
        }
        outRange = (maxX >= minX) ? (maxX - minX) : 0;
    };

    // 1. 仅底边撕裂：底边呈周期锯齿起伏 + 顶部与左右平直 + 外侧含透明阴影 + 连续两次调用像素 100% 确定性一致
    {
        BeautyShellOptions opt{};
        opt.enabled = true;
        opt.style = BeautyShellStyle::TornEdge;
        opt.cornerRadius = 0.0f;
        opt.tornEdgesMask = kBeautyTornBottom;

        const BeautyTornGeometrySpec spec = resolveTornEdgeSpec(src.cols, src.rows, opt.tornEdgesMask);
        cv::Mat out1 = applyBeautyShell(src, opt);
        cv::Mat out2 = applyBeautyShell(src, opt);
        ASSERT_FALSE(out1.empty());
        EXPECT_EQ(out1.type(), CV_8UC4);
        EXPECT_EQ(cv::norm(out1, out2, cv::NORM_INF), 0.0) << "TornEdge output must be strictly deterministic";

        int botRange = 0, botReversals = 0, topRange = 0, leftRange = 0, rightRange = 0;
        measureBottomProfileVariation(out1, spec.marginLeft + 12, spec.marginLeft + src.cols - 12, botRange, botReversals);
        measureTopProfileVariation(out1, spec.marginLeft + 12, spec.marginLeft + src.cols - 12, topRange);
        measureSideProfileVariation(out1, false, spec.marginTop + 12, spec.marginTop + src.rows - 16, leftRange);
        measureSideProfileVariation(out1, true, spec.marginTop + 12, spec.marginTop + src.rows - 16, rightRange);

        EXPECT_GE(botRange, 3);
        EXPECT_GE(botReversals, 6);
        EXPECT_LE(topRange, 1);
        EXPECT_LE(leftRange, 1);
        EXPECT_LE(rightRange, 1);

        // 齿廓下方外侧应存在柔和半透明投影像素
        int bottomShadowPx = 0;
        for (int y = spec.marginTop + src.rows + 1; y < out1.rows - 1; ++y) {
            const cv::Vec4b px = out1.at<cv::Vec4b>(y, spec.marginLeft + src.cols / 2);
            if (px[3] > 2 && px[3] < 200) ++bottomShadowPx;
        }
        EXPECT_GE(bottomShadowPx, 3);
    }

    // 2. 上下撕裂：顶底两边锯齿起伏、左右平直
    {
        BeautyShellOptions opt{};
        opt.enabled = true;
        opt.style = BeautyShellStyle::TornEdge;
        opt.cornerRadius = 0.0f;
        opt.tornEdgesMask = kBeautyTornTopBottom;

        const BeautyTornGeometrySpec spec = resolveTornEdgeSpec(src.cols, src.rows, opt.tornEdgesMask);
        cv::Mat out = applyBeautyShell(src, opt);
        int botRange = 0, botReversals = 0, topRange = 0, leftRange = 0, rightRange = 0;
        measureBottomProfileVariation(out, spec.marginLeft + 12, spec.marginLeft + src.cols - 12, botRange, botReversals);
        measureTopProfileVariation(out, spec.marginLeft + 12, spec.marginLeft + src.cols - 12, topRange);
        measureSideProfileVariation(out, false, spec.marginTop + 16, spec.marginTop + src.rows - 16, leftRange);
        measureSideProfileVariation(out, true, spec.marginTop + 16, spec.marginTop + src.rows - 16, rightRange);

        EXPECT_GE(topRange, 3);
        EXPECT_GE(botRange, 3);
        EXPECT_LE(leftRange, 1);
        EXPECT_LE(rightRange, 1);
    }

    // 3. 四边撕裂：上下左右四边全部呈现显著锯齿起伏
    {
        BeautyShellOptions opt{};
        opt.enabled = true;
        opt.style = BeautyShellStyle::TornEdge;
        opt.cornerRadius = 0.0f;
        opt.tornEdgesMask = kBeautyTornAll;

        const BeautyTornGeometrySpec spec = resolveTornEdgeSpec(src.cols, src.rows, opt.tornEdgesMask);
        cv::Mat out = applyBeautyShell(src, opt);
        int botRange = 0, botReversals = 0, topRange = 0, leftRange = 0, rightRange = 0;
        measureBottomProfileVariation(out, spec.marginLeft + 16, spec.marginLeft + src.cols - 16, botRange, botReversals);
        measureTopProfileVariation(out, spec.marginLeft + 16, spec.marginLeft + src.cols - 16, topRange);
        measureSideProfileVariation(out, false, spec.marginTop + 16, spec.marginTop + src.rows - 16, leftRange);
        measureSideProfileVariation(out, true, spec.marginTop + 16, spec.marginTop + src.rows - 16, rightRange);

        EXPECT_GE(topRange, 3);
        EXPECT_GE(botRange, 3);
        EXPECT_GE(leftRange, 3);
        EXPECT_GE(rightRange, 3);
    }
}

TEST(BeautyShell443Test, StyleEnumStringRoundTripDropdownAndConfigPersistence) {
    using namespace tools3000::capture;

    // 1. 四形态字符串枚举往返（含别名与未知容错）
    EXPECT_STREQ(beautyShellStyleToString(BeautyShellStyle::Canvas), "canvas");
    EXPECT_STREQ(beautyShellStyleToString(BeautyShellStyle::MacOsWindow), "macos_window");
    EXPECT_STREQ(beautyShellStyleToString(BeautyShellStyle::MinimalFrame), "minimal_frame");
    EXPECT_STREQ(beautyShellStyleToString(BeautyShellStyle::TornEdge), "torn_edge");

    EXPECT_EQ(parseBeautyShellStyle("canvas"), BeautyShellStyle::Canvas);
    EXPECT_EQ(parseBeautyShellStyle("macos_window"), BeautyShellStyle::MacOsWindow);
    EXPECT_EQ(parseBeautyShellStyle("minimal_frame"), BeautyShellStyle::MinimalFrame);
    EXPECT_EQ(parseBeautyShellStyle("torn_edge"), BeautyShellStyle::TornEdge);
    EXPECT_EQ(parseBeautyShellStyle("unknown_style"), BeautyShellStyle::Canvas);

    // 2. ConfigManager 隔离目录完整配置记忆往返
    const auto prevCfgPath = tools3000::core::ConfigManager::instance().configFilePath();
    const auto tempDir = std::filesystem::temp_directory_path() /
        (L"Tools3000_BeautyShell443ConfigTest_" + std::to_wstring(GetCurrentProcessId()));
    std::error_code ec;
    std::filesystem::remove_all(tempDir, ec);
    std::filesystem::create_directories(tempDir, ec);

    struct CfgRestoreGuard {
        std::filesystem::path prev;
        std::filesystem::path dir;
        ~CfgRestoreGuard() {
            tools3000::core::ConfigManager::instance().shutdown();
            if (!prev.empty()) {
                tools3000::core::ConfigManager::instance().initialize(
                    prev.parent_path(), prev.filename().string());
            }
            std::error_code rmEc;
            std::filesystem::remove_all(dir, rmEc);
        }
    } guard{prevCfgPath, tempDir};

    ASSERT_TRUE(tools3000::core::ConfigManager::instance().initialize(tempDir));

    // 默认洁净态：enabled 保持 false 不破坏既有契约
    BeautyShellOptions cleanLoaded{};
    loadBeautyShellPreferencesFromConfig(cleanLoaded, true);
    EXPECT_FALSE(cleanLoaded.enabled);
    EXPECT_EQ(cleanLoaded.style, BeautyShellStyle::Canvas);
    EXPECT_EQ(cleanLoaded.padding, kBeautyPaddingAuto);
    EXPECT_EQ(cleanLoaded.tornEdgesMask, kBeautyTornBottom);
    EXPECT_TRUE(cleanLoaded.minimalFrameShowShadow);
    EXPECT_TRUE(cleanLoaded.minimalFrameBorder);

    // 写入全套自定义参数（细线 6px、撕裂上下边、极简仅边框、自定义圆角）并验证原子恢复
    BeautyShellOptions custom{};
    custom.enabled = true;
    custom.style = BeautyShellStyle::TornEdge;
    custom.macTheme = BeautyMacTheme::Dark;
    custom.bgType = BeautyBackgroundType::AiryGlacier;
    custom.padding = 6;
    custom.cornerRadius = 10.0f;
    custom.tornEdgesMask = kBeautyTornTopBottom;
    custom.minimalFrameShowShadow = false;
    custom.minimalFrameBorder = true;
    saveBeautyShellPreferences(custom);

    BeautyShellOptions restored{};
    loadBeautyShellPreferencesFromConfig(restored, true);
    EXPECT_TRUE(restored.enabled);
    EXPECT_EQ(restored.style, BeautyShellStyle::TornEdge);
    EXPECT_EQ(restored.macTheme, BeautyMacTheme::Dark);
    EXPECT_EQ(restored.bgType, BeautyBackgroundType::AiryGlacier);
    EXPECT_EQ(restored.padding, 6);
    EXPECT_FLOAT_EQ(restored.cornerRadius, 10.0f);
    EXPECT_EQ(restored.tornEdgesMask, kBeautyTornTopBottom);
    EXPECT_FALSE(restored.minimalFrameShowShadow);
    EXPECT_TRUE(restored.minimalFrameBorder);

    // restoreEnabled = false 时仅强制 enabled = false，其余参数完整保留记忆
    BeautyShellOptions restoredDisabled{};
    loadBeautyShellPreferencesFromConfig(restoredDisabled, false);
    EXPECT_FALSE(restoredDisabled.enabled);
    EXPECT_EQ(restoredDisabled.style, BeautyShellStyle::TornEdge);
    EXPECT_EQ(restoredDisabled.padding, 6);
    EXPECT_EQ(restoredDisabled.tornEdgesMask, kBeautyTornTopBottom);

    // 3. 验证下拉菜单契约：4 形态、7 留白预设（含 4/6 细线）+ 内嵌 0~96px 滑块、撕裂边组合与极简边影
    CaptureState state{};
    const D2D1_RECT_F anchor = D2D1::RectF(100.0f, 100.0f, 180.0f, 132.0f);

    openDropdownMenu(state, DropdownType::BeautyShellStyle, anchor);
    const auto* ddStyle = state.activePopupAs<DropdownMenuState>();
    ASSERT_NE(ddStyle, nullptr);
    ASSERT_EQ(ddStyle->items.size(), 4u);
    commitDropdownSelection(state, DropdownType::BeautyShellStyle, static_cast<int>(BeautyShellStyle::MinimalFrame));
    EXPECT_EQ(state.beautyShell.style, BeautyShellStyle::MinimalFrame);

    openDropdownMenu(state, DropdownType::BeautyShellPadding, anchor);
    const auto* ddPadding = state.activePopupAs<DropdownMenuState>();
    ASSERT_NE(ddPadding, nullptr);
    ASSERT_EQ(ddPadding->items.size(), kBeautyPaddingPresets.size());
    EXPECT_TRUE(ddPadding->hasEmbeddedSlider);
    EXPECT_EQ(ddPadding->sliderMin, 0);
    EXPECT_EQ(ddPadding->sliderMax, 96);
    for (size_t i = 0; i < kBeautyPaddingPresets.size(); ++i) {
        EXPECT_EQ(ddPadding->items[i].id, kBeautyPaddingPresets[i]);
    }
    commitDropdownSelection(state, DropdownType::BeautyShellPadding, 4);
    EXPECT_EQ(state.beautyShell.padding, 4);

    openDropdownMenu(state, DropdownType::BeautyShellTornEdges, anchor);
    const auto* ddTorn = state.activePopupAs<DropdownMenuState>();
    ASSERT_NE(ddTorn, nullptr);
    ASSERT_GE(ddTorn->items.size(), 8u);
    commitDropdownSelection(state, DropdownType::BeautyShellTornEdges, 100 + static_cast<int>(kBeautyTornAll));
    EXPECT_EQ(state.beautyShell.style, BeautyShellStyle::TornEdge);
    EXPECT_EQ(state.beautyShell.tornEdgesMask, kBeautyTornAll);

    // 独立开关切换（保持面板不关，且自动记忆）
    openDropdownMenu(state, DropdownType::BeautyShellTornEdges, anchor);
    commitDropdownSelection(state, DropdownType::BeautyShellTornEdges, 200); // 关闭 Top -> Bottom|Left|Right
    ASSERT_NE(state.activePopupAs<DropdownMenuState>(), nullptr);
    EXPECT_EQ(state.activePopupAs<DropdownMenuState>()->type, DropdownType::BeautyShellTornEdges);
    EXPECT_EQ(state.beautyShell.tornEdgesMask, static_cast<uint8_t>(kBeautyTornBottom | kBeautyTornLeft | kBeautyTornRight));
    closeDropdownMenu(state, false);
}
