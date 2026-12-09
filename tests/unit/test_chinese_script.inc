// ─────────────────────────────────────────────────────────────────────────────
// test_chinese_script.inc — 离线简繁互转引擎单元测试（Issue #152）
// ─────────────────────────────────────────────────────────────────────────────
// 覆盖：方向解析/序列化、自动方向判定、词组校正表长度对齐、系统映射 + 缺省字形
// 校正 + 词组校正端到端结果（一简多繁：发/髮、后/後、面/麵、干/乾/幹、只/隻…），
// 以及空串与纯 ASCII 边界。端到端用例依赖 Windows LCMapStringEx，仅在 Windows 运行。

namespace {

using tools3000::core::text::ChineseConvertDirection;
using tools3000::core::text::ChineseScript;
using tools3000::core::text::ChineseScriptConverter;

struct ChineseScriptCase {
    const wchar_t* input;
    const wchar_t* expected;
};

std::string chineseScriptCaseLabel(const wchar_t* text) {
    const int len = static_cast<int>(std::wcslen(text));
    const int needed = WideCharToMultiByte(CP_UTF8, 0, text, len, nullptr, 0, nullptr, nullptr);
    std::string out(static_cast<size_t>(needed > 0 ? needed : 0), '\0');
    if (needed > 0) {
        WideCharToMultiByte(CP_UTF8, 0, text, len, out.data(), needed, nullptr, nullptr);
    }
    return out;
}

void expectChineseScriptCases(ChineseConvertDirection direction,
                              const std::vector<ChineseScriptCase>& cases) {
    for (const auto& c : cases) {
        const auto result = ChineseScriptConverter::convert(c.input, direction);
        EXPECT_TRUE(result.success) << chineseScriptCaseLabel(c.input);
        EXPECT_EQ(result.text, std::wstring(c.expected))
            << "input=" << chineseScriptCaseLabel(c.input)
            << " got=" << chineseScriptCaseLabel(result.text.c_str())
            << " want=" << chineseScriptCaseLabel(c.expected);
    }
}

}  // namespace

TEST(ChineseScriptConverterTest, ParseAndFormatDirection) {
    EXPECT_EQ(ChineseScriptConverter::parseDirection("to_traditional"), ChineseConvertDirection::ToTraditional);
    EXPECT_EQ(ChineseScriptConverter::parseDirection("Traditional"), ChineseConvertDirection::ToTraditional);
    EXPECT_EQ(ChineseScriptConverter::parseDirection("zh-TW"), ChineseConvertDirection::ToTraditional);
    EXPECT_EQ(ChineseScriptConverter::parseDirection("zh-Hant"), ChineseConvertDirection::ToTraditional);
    EXPECT_EQ(ChineseScriptConverter::parseDirection("TO_SIMPLIFIED"), ChineseConvertDirection::ToSimplified);
    EXPECT_EQ(ChineseScriptConverter::parseDirection("zh-cn"), ChineseConvertDirection::ToSimplified);
    EXPECT_EQ(ChineseScriptConverter::parseDirection("zh-Hans"), ChineseConvertDirection::ToSimplified);
    EXPECT_EQ(ChineseScriptConverter::parseDirection("auto"), ChineseConvertDirection::Auto);
    EXPECT_EQ(ChineseScriptConverter::parseDirection(""), ChineseConvertDirection::Auto);
    EXPECT_EQ(ChineseScriptConverter::parseDirection("garbage"), ChineseConvertDirection::Auto);

    for (const auto dir : {ChineseConvertDirection::Auto, ChineseConvertDirection::ToTraditional,
                           ChineseConvertDirection::ToSimplified}) {
        EXPECT_EQ(ChineseScriptConverter::parseDirection(ChineseScriptConverter::directionToString(dir)), dir);
    }
    EXPECT_EQ(ChineseScriptConverter::directionForTarget(ChineseScript::Traditional),
              ChineseConvertDirection::ToTraditional);
    EXPECT_EQ(ChineseScriptConverter::directionForTarget(ChineseScript::Simplified),
              ChineseConvertDirection::ToSimplified);
    EXPECT_STREQ(ChineseScriptConverter::scriptLanguageCode(ChineseScript::Simplified), "zh-CN");
    EXPECT_STREQ(ChineseScriptConverter::scriptLanguageCode(ChineseScript::Traditional), "zh-TW");
    EXPECT_EQ(ChineseScriptConverter::oppositeScript(ChineseScript::Simplified), ChineseScript::Traditional);
    EXPECT_EQ(ChineseScriptConverter::oppositeScript(ChineseScript::Traditional), ChineseScript::Simplified);
}

TEST(ChineseScriptConverterTest, AutoTargetPrefersTheDirectionThatChangesMore) {
    // 简化后变化更多 => 原文更像繁体 => 目标简体
    EXPECT_EQ(ChineseScriptConverter::chooseAutoTarget(5, 1), ChineseScript::Simplified);
    // 繁化后变化更多 => 原文更像简体 => 目标繁体
    EXPECT_EQ(ChineseScriptConverter::chooseAutoTarget(1, 5), ChineseScript::Traditional);
    // 平局（含都为 0，如纯英文）默认转繁体
    EXPECT_EQ(ChineseScriptConverter::chooseAutoTarget(0, 0), ChineseScript::Traditional);
    EXPECT_EQ(ChineseScriptConverter::chooseAutoTarget(3, 3), ChineseScript::Traditional);

    EXPECT_EQ(ChineseScriptConverter::resolveTargetScript(ChineseConvertDirection::ToSimplified, 0, 9),
              ChineseScript::Simplified);
    EXPECT_EQ(ChineseScriptConverter::resolveTargetScript(ChineseConvertDirection::ToTraditional, 9, 0),
              ChineseScript::Traditional);
    EXPECT_EQ(ChineseScriptConverter::resolveTargetScript(ChineseConvertDirection::Auto, 9, 0),
              ChineseScript::Simplified);
}

TEST(ChineseScriptConverterTest, CountChangedCodeUnits) {
    EXPECT_EQ(ChineseScriptConverter::countChangedCodeUnits(L"", L""), 0u);
    EXPECT_EQ(ChineseScriptConverter::countChangedCodeUnits(L"abc", L"abc"), 0u);
    EXPECT_EQ(ChineseScriptConverter::countChangedCodeUnits(L"头发", L"頭髮"), 2u);
    // 长度不同：差额计入变化
    EXPECT_EQ(ChineseScriptConverter::countChangedCodeUnits(L"ab", L"abcd"), 2u);
}

TEST(ChineseScriptConverterTest, PhraseTablesAreLengthAlignedAndNonEmpty) {
    EXPECT_TRUE(ChineseScriptConverter::phraseTablesAreLengthAligned());
    EXPECT_GT(ChineseScriptConverter::phraseCorrectionCount(ChineseScript::Traditional), 100u);
    EXPECT_GT(ChineseScriptConverter::phraseCorrectionCount(ChineseScript::Simplified), 10u);
}

TEST(ChineseScriptConverterTest, PhraseCorrectionsOverrideSystemMappingLongestFirst) {
    // 直接验证词组校正层：系统映射给出的“頭發/麪包”被词组表纠正
    std::wstring converted = L"頭發和麪包";
    const size_t rewritten = ChineseScriptConverter::applyPhraseCorrections(
        L"头发和面包", converted, ChineseScript::Traditional);
    EXPECT_EQ(converted, L"頭髮和麵包");
    EXPECT_GE(rewritten, 2u);

    // 长度不一致时拒绝改写，保持原样
    std::wstring mismatched = L"頭發";
    EXPECT_EQ(ChineseScriptConverter::applyPhraseCorrections(L"头发了", mismatched, ChineseScript::Traditional), 0u);
    EXPECT_EQ(mismatched, L"頭發");
}

TEST(ChineseScriptConverterTest, EmptyAndAsciiInputsAreStable) {
    const auto empty = ChineseScriptConverter::convert(L"", ChineseConvertDirection::ToTraditional);
    EXPECT_TRUE(empty.success);
    EXPECT_TRUE(empty.text.empty());
    EXPECT_EQ(empty.changedChars, 0u);
    EXPECT_EQ(empty.targetScript, ChineseScript::Traditional);

    const auto ascii = ChineseScriptConverter::convert(L"hello world 123", ChineseConvertDirection::Auto);
    EXPECT_TRUE(ascii.success);
    EXPECT_EQ(ascii.text, L"hello world 123");
    EXPECT_EQ(ascii.changedChars, 0u);
}

TEST(ChineseScriptConverterTest, SimplifiedToTraditionalWithPhraseDisambiguation) {
    expectChineseScriptCases(ChineseConvertDirection::ToTraditional, {
        {L"头发", L"頭髮"},
        {L"处理发布", L"處理發布"},
        {L"管理发布", L"管理發布"},
        {L"成长发展", L"成長發展"},
        {L"假发票", L"假發票"},
        {L"镜头发布会", L"鏡頭發布會"},
        {L"开发型", L"開發型"},
        {L"新发型", L"新髮型"},
        {L"三天后", L"三天後"},
        {L"以后再说", L"以後再說"},
        {L"然后", L"然後"},
        {L"皇后", L"皇后"},
        {L"国王后来", L"國王後來"},
        {L"方面包括", L"方面包括"},
        {L"面包", L"麵包"},
        {L"面对", L"面對"},
        {L"这里", L"這裡"},
        {L"公里", L"公里"},
        {L"里程碑", L"里程碑"},
        {L"什么", L"什麼"},
        {L"怎么", L"怎麼"},
        {L"于是", L"於是"},
        {L"关于", L"關於"},
        {L"白云", L"白雲"},
        {L"人云亦云", L"人云亦云"},
        {L"愿意", L"願意"},
        {L"症状", L"症狀"},
        {L"症结", L"癥結"},
        {L"可能干扰", L"可能干擾"},
        {L"今天干活", L"今天幹活"},
        {L"干净", L"乾淨"},
        {L"干什么", L"幹什麼"},
        {L"饼干", L"餅乾"},
        {L"平台风险", L"平臺風險"},
        {L"舞台风格", L"舞臺風格"},
        {L"台风", L"颱風"},
        {L"一只猫", L"一隻貓"},
        {L"这只是", L"這只是"},
        {L"关系", L"關係"},
        {L"没关系", L"沒關係"},
        {L"批准", L"批准"},
        {L"不准确", L"不準確"},
        {L"标准", L"標準"},
        {L"复杂", L"複雜"},
        {L"恢复", L"恢復"},
        {L"其余", L"其餘"},
        {L"汤面上", L"湯面上"},
        {L"头发很长", L"頭髮很長"},
        {L"简体中文", L"簡體中文"},
    });
}

TEST(ChineseScriptConverterTest, TraditionalToSimplifiedWithPhraseDisambiguation) {
    expectChineseScriptCases(ChineseConvertDirection::ToSimplified, {
        {L"後來", L"后来"},
        {L"乾淨", L"干净"},
        {L"乾隆", L"乾隆"},
        {L"著作", L"著作"},
        {L"看著", L"看着"},
        {L"顯著", L"显著"},
        {L"什麼", L"什么"},
        {L"甚麼", L"甚么"},
        {L"於是", L"于是"},
        {L"徵求", L"征求"},
        {L"鍾情", L"钟情"},
        {L"答覆", L"答复"},
        {L"藉口", L"借口"},
        {L"裡面", L"里面"},
        {L"裏面", L"里面"},
        {L"頭髮", L"头发"},
        {L"麵包", L"面包"},
        {L"臺灣", L"台湾"},
        {L"繁體中文", L"繁体中文"},
    });
}

TEST(ChineseScriptConverterTest, AutoDirectionDetectsSourceScript) {
    const auto toTrad = ChineseScriptConverter::convert(L"这是简体中文，里面有一些字。", ChineseConvertDirection::Auto);
    EXPECT_TRUE(toTrad.success);
    EXPECT_EQ(toTrad.sourceScript, ChineseScript::Simplified);
    EXPECT_EQ(toTrad.targetScript, ChineseScript::Traditional);
    EXPECT_EQ(toTrad.text, L"這是簡體中文，裡面有一些字。");
    EXPECT_GT(toTrad.changedChars, 0u);

    const auto toSimp = ChineseScriptConverter::convert(L"這是繁體中文，裡面有一些字。", ChineseConvertDirection::Auto);
    EXPECT_TRUE(toSimp.success);
    EXPECT_EQ(toSimp.sourceScript, ChineseScript::Traditional);
    EXPECT_EQ(toSimp.targetScript, ChineseScript::Simplified);
    EXPECT_EQ(toSimp.text, L"这是繁体中文，里面有一些字。");

    // 往返：简 -> 繁 -> 简 对常用句保持稳定
    const auto back = ChineseScriptConverter::convert(toTrad.text, ChineseConvertDirection::ToSimplified);
    EXPECT_EQ(back.text, L"这是简体中文，里面有一些字。");
}

TEST(ChineseScriptConverterTest, PreservesNonHanTextAndLength) {
    const std::wstring mixed = L"Version 2.0：后台发布 + 头发 [OK]";
    const auto result = ChineseScriptConverter::convert(mixed, ChineseConvertDirection::ToTraditional);
    EXPECT_TRUE(result.success);
    EXPECT_EQ(result.text.size(), mixed.size());
    EXPECT_EQ(result.text, L"Version 2.0：後臺發布 + 頭髮 [OK]");
}
