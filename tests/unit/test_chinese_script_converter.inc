// ─────────────────────────────────────────────────────────────────────────────
// test_chinese_script_converter.inc — OpenCC 离线简繁互转核心引擎与 IM 底座单测
// ─────────────────────────────────────────────────────────────────────────────

TEST(ChineseScriptConverterTest, LoadsBundledOpenCcDictionaryAndHandlesContextPhrases) {
    using namespace tools3000::core::text;

    ASSERT_TRUE(ChineseScriptConverter::isDictionaryLoaded())
        << "Expected bundled resources/opencc/t3k_opencc.bin to load cleanly";

    // 一简多繁经典词组语境精准区分（OpenCC 词库级核心能力）
    EXPECT_EQ(ChineseScriptConverter::convert(L"头发与发展", ChineseConvertDirection::ToTraditional).text, L"頭髮與發展");
    EXPECT_EQ(ChineseScriptConverter::convert(L"皇后以后会回来", ChineseConvertDirection::ToTraditional).text, L"皇后以後會回來");
    // OpenCC 标准传承字形 (s2t) 用「麪」，台湾正体标准 (s2tw) 用「麵」，精准体现字形级区分
    EXPECT_EQ(ChineseScriptConverter::convert(L"方面与面包", ChineseConvertDirection::ToTraditional, ChineseConvertProfile::Standard).text, L"方面與\u9EAA包");
    EXPECT_EQ(ChineseScriptConverter::convert(L"方面与面包", ChineseConvertDirection::ToTraditional, ChineseConvertProfile::Taiwan).text, L"方面與麵包");
    EXPECT_EQ(ChineseScriptConverter::convert(L"干活干净干扰", ChineseConvertDirection::ToTraditional).text, L"幹活乾淨干擾");
    EXPECT_EQ(ChineseScriptConverter::convert(L"时钟钟表一见钟情", ChineseConvertDirection::ToTraditional).text, L"時鐘鐘錶一見鍾情");
    EXPECT_EQ(ChineseScriptConverter::convert(L"看着著作着火", ChineseConvertDirection::ToTraditional).text, L"看着著作着火");

    // 繁转简还原
    EXPECT_EQ(ChineseScriptConverter::convert(L"頭髮與發展", ChineseConvertDirection::ToSimplified).text, L"头发与发展");
    EXPECT_EQ(ChineseScriptConverter::convert(L"皇后以後會回來", ChineseConvertDirection::ToSimplified).text, L"皇后以后会回来");
    EXPECT_EQ(ChineseScriptConverter::convert(L"方面與麵包", ChineseConvertDirection::ToSimplified, ChineseConvertProfile::Taiwan).text, L"方面与面包");
    EXPECT_EQ(ChineseScriptConverter::convert(L"幹活乾淨干擾", ChineseConvertDirection::ToSimplified).text, L"干活干净干扰");
}

TEST(ChineseScriptConverterTest, SupportsAllFourRegionalProfilesAndGuardedPhrases) {
    using namespace tools3000::core::text;

    // 1. Standard (s2t / t2s)
    EXPECT_EQ(ChineseScriptConverter::convert(L"软件内存里面", ChineseConvertDirection::ToTraditional, ChineseConvertProfile::Standard).text, L"軟件內存裏面");

    // 2. Taiwan variants (s2tw / tw2s)
    EXPECT_EQ(ChineseScriptConverter::convert(L"里面", ChineseConvertDirection::ToTraditional, ChineseConvertProfile::Taiwan).text, L"裡面");
    EXPECT_EQ(ChineseScriptConverter::convert(L"裡面", ChineseConvertDirection::ToSimplified, ChineseConvertProfile::Taiwan).text, L"里面");

    // 3. Taiwan + regional phrases (s2twp / tw2sp)
    const auto twp = ChineseScriptConverter::convert(
        L"软件内存鼠标服务器", ChineseConvertDirection::ToTraditional, ChineseConvertProfile::TaiwanPhrases);
    EXPECT_EQ(twp.text, L"軟體記憶體滑鼠伺服器");
    EXPECT_TRUE(twp.usedOpenCcDictionary);
    const auto tw2sp = ChineseScriptConverter::convert(
        L"軟體記憶體滑鼠伺服器", ChineseConvertDirection::ToSimplified, ChineseConvertProfile::TaiwanPhrases);
    EXPECT_EQ(tw2sp.text, L"软件内存鼠标服务器");

    // 保护/阻断词条防误替换（绝不能过滤 key==val 条目！）
    EXPECT_EQ(ChineseScriptConverter::convert(
        L"海内存知己", ChineseConvertDirection::ToTraditional, ChineseConvertProfile::TaiwanPhrases).text, L"海內存知己");
    EXPECT_EQ(ChineseScriptConverter::convert(
        L"軟體動物", ChineseConvertDirection::ToSimplified, ChineseConvertProfile::TaiwanPhrases).text, L"软体动物");

    // 4. Hong Kong variants (s2hk / hk2s)
    const auto hk = ChineseScriptConverter::convert(
        L"里面启示台湾", ChineseConvertDirection::ToTraditional, ChineseConvertProfile::HongKong);
    EXPECT_TRUE(hk.usedOpenCcDictionary);
    EXPECT_EQ(ChineseScriptConverter::convert(
        hk.text, ChineseConvertDirection::ToSimplified, ChineseConvertProfile::HongKong).text, L"里面启示台湾");
}

TEST(ChineseScriptConverterTest, AutoDirectionDetectionAndNoOpCases) {
    using namespace tools3000::core::text;

    const auto autoSimp = ChineseScriptConverter::convert(L"开源桌面效率工具", ChineseConvertDirection::Auto);
    EXPECT_TRUE(autoSimp.changed);
    EXPECT_EQ(autoSimp.detectedSource, ChineseScriptKind::Simplified);
    EXPECT_EQ(autoSimp.targetScript, ChineseScriptKind::Traditional);
    EXPECT_EQ(autoSimp.text, L"開源桌面效率工具");

    const auto autoTrad = ChineseScriptConverter::convert(L"開源桌面效率工具", ChineseConvertDirection::Auto);
    EXPECT_TRUE(autoTrad.changed);
    EXPECT_EQ(autoTrad.detectedSource, ChineseScriptKind::Traditional);
    EXPECT_EQ(autoTrad.targetScript, ChineseScriptKind::Simplified);
    EXPECT_EQ(autoTrad.text, L"开源桌面效率工具");

    // 无可区分字形（纯英文 / 简繁同形汉字）均返回 changed = false
    const auto asciiRes = ChineseScriptConverter::convert(L"Tools3000 v1.7 OpenCC", ChineseConvertDirection::Auto);
    EXPECT_FALSE(asciiRes.changed);
    EXPECT_EQ(asciiRes.text, L"Tools3000 v1.7 OpenCC");

    const auto invariantHan = ChineseScriptConverter::convert(L"你好中文人", ChineseConvertDirection::Auto);
    EXPECT_FALSE(invariantHan.changed);
    EXPECT_EQ(invariantHan.text, L"你好中文人");

    EXPECT_TRUE(ChineseScriptConverter::containsHanCharacters(L"abc中文123"));
    EXPECT_FALSE(ChineseScriptConverter::containsHanCharacters(L"Hello 2026!"));
}

TEST(ChineseScriptConverterTest, LateClipboardProcessDetectionAndWorkflowPresetDefaults) {
    using tools3000::core::ActionPipelineEngine;
    using tools3000::core::DetectedContextSnapshot;
    using tools3000::core::WinUtils;
    using tools3000::core::WorkflowDefinition;

    // IM 客户端延迟剪贴板识别（大小写与完整路径兼容）
    EXPECT_TRUE(WinUtils::isLateClipboardProcessName(L"WeChat.exe"));
    EXPECT_TRUE(WinUtils::isLateClipboardProcessName(L"C:\\Program Files\\Tencent\\Weixin\\Weixin.exe"));
    EXPECT_TRUE(WinUtils::isLateClipboardProcessName(L"WeChatAppEx.exe"));
    EXPECT_TRUE(WinUtils::isLateClipboardProcessName(L"WXWork.exe"));
    EXPECT_TRUE(WinUtils::isLateClipboardProcessName(L"QQ.exe"));
    EXPECT_TRUE(WinUtils::isLateClipboardProcessName(L"TIM.exe"));
    EXPECT_TRUE(WinUtils::isLateClipboardProcessName(L"DingTalk.exe"));
    EXPECT_TRUE(WinUtils::isLateClipboardProcessName(L"Feishu.exe"));
    EXPECT_TRUE(WinUtils::isLateClipboardProcessName(L"Lark.exe"));
    EXPECT_FALSE(WinUtils::isLateClipboardProcessName(L"notepad.exe"));
    EXPECT_FALSE(WinUtils::isLateClipboardProcessName(L"chrome.exe"));
    EXPECT_FALSE(WinUtils::isLateClipboardProcessName(L""));

    // ActionPipelineEngine 新增原子步骤
    WorkflowDefinition wf;
    wf.id = "test.zh_convert";
    wf.steps = {"zh_to_traditional"};
    const auto toTrad = ActionPipelineEngine::instance().runTextSteps(wf, "头发与发展");
    EXPECT_TRUE(toTrad.success);
    EXPECT_EQ(toTrad.output, "頭髮與發展");
    EXPECT_EQ(toTrad.providerUsed, "opencc");

    wf.steps = {"zh_to_simplified"};
    const auto toSimp = ActionPipelineEngine::instance().runTextSteps(wf, "頭髮與發展");
    EXPECT_TRUE(toSimp.success);
    EXPECT_EQ(toSimp.output, "头发与发展");

    // 预设存在且未设置个人热键时默认留空（绝不与 Alt+Shift+X 原位翻译冲突）
    WorkflowDefinition preset;
    ASSERT_TRUE(ActionPipelineEngine::instance().findWorkflowById("preset.zh_convert_replace", preset));
    EXPECT_TRUE(preset.builtinPreset);
    EXPECT_EQ(preset.outputAction, "replace_inplace");
    if (!ConfigManager::instance().has("/hotkeys/Convert Chinese Script")) {
        EXPECT_TRUE(preset.hotkey.empty());
    }

    // 超级面板：选中含中文文本时自动推荐离线简繁互转
    DetectedContextSnapshot zhCtx;
    zhCtx.selectedText = "桌面效率工具";
    zhCtx.isEditableFocus = true;
    const auto chips = ActionPipelineEngine::instance().buildRecommendedActions(zhCtx, true);
    const bool hasZhChip = std::any_of(chips.begin(), chips.end(), [](const auto& c) {
        return c.actionId == "preset.zh_convert_replace";
    });
    EXPECT_TRUE(hasZhChip);

    // 选中纯英文时不噪推简繁互转
    DetectedContextSnapshot enCtx;
    enCtx.selectedText = "pure english text";
    enCtx.isEditableFocus = true;
    const auto enChips = ActionPipelineEngine::instance().buildRecommendedActions(enCtx, true);
    const bool hasZhChipForEn = std::any_of(enChips.begin(), enChips.end(), [](const auto& c) {
        return c.actionId == "preset.zh_convert_replace";
    });
    EXPECT_FALSE(hasZhChipForEn);
}
