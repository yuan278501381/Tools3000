// ─────────────────────────────────────────────────────────────────────────────
// test_zh_convert_ui.inc — IM 防错贴剪贴板策略与浮窗简繁模式辅助单元测试
// ─────────────────────────────────────────────────────────────────────────────

TEST(InPlaceTextReplacerTest, ImPasteHoldDurationAndSelectionVerificationGuards) {
    using namespace tools3000::ui;

    // 微信/企微/QQ/钉钉/飞书异步剪贴板保持 1000ms，常规软件保持 200ms
    EXPECT_EQ(InPlaceTextReplacer::pasteHoldMsForProcess(L"WeChat.exe"), 1000u);
    EXPECT_EQ(InPlaceTextReplacer::pasteHoldMsForProcess(L"Weixin.exe"), 1000u);
    EXPECT_EQ(InPlaceTextReplacer::pasteHoldMsForProcess(L"WXWork.exe"), 1000u);
    EXPECT_EQ(InPlaceTextReplacer::pasteHoldMsForProcess(L"QQ.exe"), 1000u);
    EXPECT_EQ(InPlaceTextReplacer::pasteHoldMsForProcess(L"Feishu.exe"), 1000u);
    EXPECT_EQ(InPlaceTextReplacer::pasteHoldMsForProcess(L"notepad.exe"), 200u);
    EXPECT_EQ(InPlaceTextReplacer::pasteHoldMsForProcess(L"Code.exe"), 200u);
    EXPECT_EQ(InPlaceTextReplacer::pasteHoldMsForProcess(L""), 200u);

    // 粘贴前选区复核策略（归一化 CRLF/LF 与首尾空白，防切焦塌缩后重复插入）
    EXPECT_TRUE(InPlaceTextReplacer::selectionStillMatches("第一行\r\n第二行", "  第一行\n第二行  "));
    EXPECT_FALSE(InPlaceTextReplacer::selectionStillMatches("原选区文字", ""));
    EXPECT_FALSE(InPlaceTextReplacer::selectionStillMatches("", "任意内容"));
    EXPECT_FALSE(InPlaceTextReplacer::selectionStillMatches("原始段落", "另一段文字"));
}

TEST(QuickTranslateZhConvertHelperTest, ModeCodesSwapLabelsAndOfflineExecution) {
    using namespace tools3000::ui;
    using namespace tools3000::core::text;

    EXPECT_TRUE(QuickTranslateZhConvertHelper::isZhConvertTargetCode(QuickTranslateZhConvertHelper::kTargetAuto));
    EXPECT_TRUE(QuickTranslateZhConvertHelper::isZhConvertTargetCode(QuickTranslateZhConvertHelper::kTargetTrad));
    EXPECT_TRUE(QuickTranslateZhConvertHelper::isZhConvertTargetCode(QuickTranslateZhConvertHelper::kTargetSimp));
    EXPECT_FALSE(QuickTranslateZhConvertHelper::isZhConvertTargetCode("zh-CN"));
    EXPECT_FALSE(QuickTranslateZhConvertHelper::isZhConvertTargetCode("auto"));

    EXPECT_EQ(QuickTranslateZhConvertHelper::directionForTargetCode("zh-conv:t"), ChineseConvertDirection::ToTraditional);
    EXPECT_EQ(QuickTranslateZhConvertHelper::directionForTargetCode("zh-conv:s"), ChineseConvertDirection::ToSimplified);
    EXPECT_EQ(QuickTranslateZhConvertHelper::directionForTargetCode("zh-conv:auto"), ChineseConvertDirection::Auto);

    EXPECT_EQ(QuickTranslateZhConvertHelper::swapZhConvertTargetCode("zh-conv:auto", "zh-conv:t"), "zh-conv:s");
    EXPECT_EQ(QuickTranslateZhConvertHelper::swapZhConvertTargetCode("zh-conv:s", "zh-conv:s"), "zh-conv:t");

    EXPECT_EQ(QuickTranslateZhConvertHelper::resolveMenuCommand(QuickTranslateZhConvertHelper::kMenuIdZhAuto), "zh-conv:auto");
    EXPECT_EQ(QuickTranslateZhConvertHelper::resolveMenuCommand(QuickTranslateZhConvertHelper::kMenuIdZhTrad), "zh-conv:t");
    EXPECT_EQ(QuickTranslateZhConvertHelper::resolveMenuCommand(QuickTranslateZhConvertHelper::kMenuIdZhSimp), "zh-conv:s");
    EXPECT_TRUE(QuickTranslateZhConvertHelper::resolveMenuCommand(9999).empty());

    // 顶栏胶囊委托集成验证
    EXPECT_EQ(QuickTranslatePopupWindow::formatLanguagePillLabel("zh-conv:auto", true, false), "简繁互转");
    EXPECT_EQ(QuickTranslatePopupWindow::formatLanguagePillLabel("zh-conv:t", true, false), "转繁体");
    EXPECT_EQ(QuickTranslatePopupWindow::formatLanguagePillLabel("zh-conv:s", false, false), "To Simp");

    // 离线 0ms OpenCC 执行输出验证
    const auto out = QuickTranslateZhConvertHelper::executeOfflineConversion("头发与发展", "zh-conv:auto", true);
    EXPECT_TRUE(out.changed);
    EXPECT_EQ(out.outputUtf8, "頭髮與發展");
    EXPECT_EQ(out.effectiveTargetCode, "zh-conv:t");
    EXPECT_EQ(out.detectedSourceLang, "zh-CN");
}
