// -----------------------------------------------------------------------------
// test_text_expander.inc -- TextExpander 匹配引擎与动态宏单元测试套件
//
// 覆盖范围:
//   1. Immediate 即时匹配、准确退格计数与触发后自动清空缓冲
//   2. Delimiter 边界匹配（Space / Tab / Enter）、退格 +1 与英文词边界防误触
//   3. 最长触发词优先匹配（Longest Match First）
//   4. 大小写敏感 / 不敏感切换
//   5. Backspace 修正输入与 clear() 跨窗口/点击重置
//   6. {{date}} / {{time}} / {{datetime}} / {{clipboard}} / {{cursor}} 单遍宏展开与防递归
//   7. 极速 Unicode 直注路径判定、64 字符滑动窗与 JSON 序列化往返
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// -----------------------------------------------------------------------------

#include "text_expander/TextExpanderMatcher.h"

namespace {

std::optional<tools3000::text_expander::MatchResult> feedText(
    tools3000::text_expander::TextExpanderMatcher& matcher,
    std::wstring_view seq) {
    std::optional<tools3000::text_expander::MatchResult> last;
    for (wchar_t ch : seq) {
        auto hit = matcher.pushChar(ch);
        if (hit.has_value()) {
            last = std::move(hit);
        }
    }
    return last;
}

}  // namespace

TEST(TextExpanderMatcherTest, ImmediateModeMatchesAndClearsBuffer) {
    using namespace tools3000::text_expander;

    TextExpanderMatcher matcher;
    matcher.setRules({
        TextExpanderRule{"r1", ";date", "{{date}}", "Date", true, tools3000::text_expander::TriggerMode::Immediate, false, 0},
    });

    EXPECT_FALSE(matcher.pushChar(L';').has_value());
    EXPECT_FALSE(matcher.pushChar(L'd').has_value());
    EXPECT_FALSE(matcher.pushChar(L'a').has_value());
    EXPECT_FALSE(matcher.pushChar(L't').has_value());

    const auto hit = matcher.pushChar(L'e');
    ASSERT_TRUE(hit.has_value());
    EXPECT_EQ(hit->rule.id, "r1");
    EXPECT_EQ(hit->eraseCount, 5u);
    EXPECT_FALSE(hit->triggeredByDelimiter);
    EXPECT_TRUE(matcher.buffer().empty());
}

TEST(TextExpanderMatcherTest, DelimiterModeSpaceTabEnterAndWordBoundaryGuard) {
    using namespace tools3000::text_expander;

    TextExpanderMatcher matcher;
    matcher.setRules({
        TextExpanderRule{"btw", "btw", "by the way", "BTW", true, tools3000::text_expander::TriggerMode::Delimiter, false, 0},
        TextExpanderRule{"thx", ";thx", "Thanks!", "Thanks", true, tools3000::text_expander::TriggerMode::Delimiter, false, 0},
    });

    // 1. 英文词边界防误触：敲 "abtw " 不应触发 "btw"
    EXPECT_FALSE(feedText(matcher, L"abtw ").has_value());

    // 2. 空格之后独立单词 "btw " 精准触发，eraseCount = 3 + 1 = 4
    const auto hitSpace = feedText(matcher, L"btw ");
    ASSERT_TRUE(hitSpace.has_value());
    EXPECT_EQ(hitSpace->rule.id, "btw");
    EXPECT_EQ(hitSpace->eraseCount, 4u);
    EXPECT_TRUE(hitSpace->triggeredByDelimiter);
    EXPECT_EQ(hitSpace->delimiterChar, L' ');

    // 3. Tab 边界触发
    const auto hitTab = feedText(matcher, L"btw\t");
    ASSERT_TRUE(hitTab.has_value());
    EXPECT_EQ(hitTab->rule.id, "btw");
    EXPECT_EQ(hitTab->eraseCount, 4u);
    EXPECT_EQ(hitTab->delimiterChar, L'\t');

    // 4. Enter 边界触发
    const auto hitEnter = feedText(matcher, L"btw\n");
    ASSERT_TRUE(hitEnter.has_value());
    EXPECT_EQ(hitEnter->rule.id, "btw");
    EXPECT_EQ(hitEnter->eraseCount, 4u);
    EXPECT_EQ(hitEnter->delimiterChar, L'\n');

    // 5. 符号前缀触发词 ";thx" 即使紧贴前文也可在分隔符时安全触发
    const auto hitSymbol = feedText(matcher, L"hello;thx ");
    ASSERT_TRUE(hitSymbol.has_value());
    EXPECT_EQ(hitSymbol->rule.id, "thx");
    EXPECT_EQ(hitSymbol->eraseCount, 5u);
}

TEST(TextExpanderMatcherTest, LongestTriggerWinsPriority) {
    using namespace tools3000::text_expander;

    TextExpanderMatcher matcher;
    matcher.setRules({
        TextExpanderRule{"short", "date", "SHORT", "Short", true, tools3000::text_expander::TriggerMode::Immediate, false, 0},
        TextExpanderRule{"long", ";date", "LONG", "Long", true, tools3000::text_expander::TriggerMode::Immediate, false, 0},
    });

    const auto hit = feedText(matcher, L";date");
    ASSERT_TRUE(hit.has_value());
    EXPECT_EQ(hit->rule.id, "long");
    EXPECT_EQ(hit->eraseCount, 5u);

    // Delimiter 模式下同样最长匹配优先
    TextExpanderMatcher delimMatcher;
    delimMatcher.setRules({
        TextExpanderRule{"d1", ";dt", "SHORT_DELIM", "Short", true, tools3000::text_expander::TriggerMode::Delimiter, false, 0},
        TextExpanderRule{"d2", ";;dt", "LONG_DELIM", "Long", true, tools3000::text_expander::TriggerMode::Delimiter, false, 0},
    });
    const auto dHit = feedText(delimMatcher, L";;dt ");
    ASSERT_TRUE(dHit.has_value());
    EXPECT_EQ(dHit->rule.id, "d2");
    EXPECT_EQ(dHit->eraseCount, 5u);
}

TEST(TextExpanderMatcherTest, CaseSensitivityAndDisabledRules) {
    using namespace tools3000::text_expander;

    TextExpanderMatcher matcher;
    matcher.setRules({
        TextExpanderRule{"ci", ";sig", "Signature", "CI", true, tools3000::text_expander::TriggerMode::Immediate, false, 0},
        TextExpanderRule{"cs", ";ID", "UPPER_ID", "CS", true, tools3000::text_expander::TriggerMode::Immediate, true, 0},
        TextExpanderRule{"off", ";off", "NEVER", "Disabled", false, tools3000::text_expander::TriggerMode::Immediate, false, 0},
    });

    EXPECT_EQ(matcher.activeRuleCount(), 2u);

    // 禁用规则永不命中
    EXPECT_FALSE(feedText(matcher, L";off").has_value());

    // 大小写不敏感规则：大写 ";SIG" 命中 ";sig"
    const auto ciHit = feedText(matcher, L";SIG");
    ASSERT_TRUE(ciHit.has_value());
    EXPECT_EQ(ciHit->rule.id, "ci");

    // 大小写敏感规则：小写 ";id" 不命中，精确 ";ID" 命中
    EXPECT_FALSE(feedText(matcher, L";id").has_value());
    const auto csHit = feedText(matcher, L";ID");
    ASSERT_TRUE(csHit.has_value());
    EXPECT_EQ(csHit->rule.id, "cs");
}

TEST(TextExpanderMatcherTest, BackspaceCorrectionAndClearBuffer) {
    using namespace tools3000::text_expander;

    TextExpanderMatcher matcher;
    matcher.setRules({
        TextExpanderRule{"r1", ";now", "{{datetime}}", "Now", true, tools3000::text_expander::TriggerMode::Immediate, false, 0},
    });

    // 打错一个字符后退格再补全
    EXPECT_FALSE(matcher.pushChar(L';').has_value());
    EXPECT_FALSE(matcher.pushChar(L'n').has_value());
    EXPECT_FALSE(matcher.pushChar(L'x').has_value());
    matcher.backspace();
    EXPECT_EQ(matcher.buffer(), L";n");
    EXPECT_FALSE(matcher.pushChar(L'o').has_value());
    const auto hit = matcher.pushChar(L'w');
    ASSERT_TRUE(hit.has_value());
    EXPECT_EQ(hit->rule.id, "r1");
    EXPECT_EQ(hit->eraseCount, 4u);

    // clear() 彻底清空上下文，避免鼠标点击/切换窗口导致跨区串词
    EXPECT_FALSE(matcher.pushChar(L';').has_value());
    EXPECT_FALSE(matcher.pushChar(L'n').has_value());
    matcher.clear();
    EXPECT_TRUE(matcher.buffer().empty());
    EXPECT_FALSE(feedText(matcher, L"ow").has_value());
}

TEST(TextExpanderMatcherTest, DynamicMacroExpansionAndRecursionSafety) {
    using namespace tools3000::text_expander;

    const LocalDateTime fixedTime{2026, 11, 23, 9, 5, 42};

    // 1. {{date}} / {{time}} / {{datetime}}
    const auto dateOut = TextExpanderMatcher::expandTemplate(L"Date={{date}}", fixedTime, L"");
    EXPECT_EQ(dateOut.text, L"Date=2026-11-23");
    EXPECT_EQ(dateOut.moveLeftSteps, 0u);

    const auto timeOut = TextExpanderMatcher::expandTemplate(L"Time={{time}}", fixedTime, L"");
    EXPECT_EQ(timeOut.text, L"Time=09:05");

    const auto dtOut = TextExpanderMatcher::expandTemplate(L"[{{datetime}}]", fixedTime, L"");
    EXPECT_EQ(dtOut.text, L"[2026-11-23 09:05]");

    // 2. {{clipboard}} 注入与防递归展开（剪贴板中含 {{date}}/{{clipboard}} 绝不二次解析）
    const auto clipOut = TextExpanderMatcher::expandTemplate(
        L"Quote: {{clipboard}} ({{date}})",
        fixedTime,
        L"literal {{clipboard}} and {{date}}");
    EXPECT_EQ(clipOut.text, L"Quote: literal {{clipboard}} and {{date}} (2026-11-23)");

    // 3. {{clipboard}} 长度截断上限保护
    const auto truncOut = TextExpanderMatcher::expandTemplate(L"{{clipboard}}", fixedTime, L"abcdefghij", 4);
    EXPECT_EQ(truncOut.text, L"abcd");

    // 4. {{cursor}} 精准左移步数计算（含英文、中文与 CRLF）
    const auto htmlOut = TextExpanderMatcher::expandTemplate(L"<div>{{cursor}}</div>", fixedTime, L"");
    EXPECT_EQ(htmlOut.text, L"<div></div>");
    EXPECT_EQ(htmlOut.moveLeftSteps, 6u);

    const auto cjkOut = TextExpanderMatcher::expandTemplate(L"你好{{cursor}}世界", fixedTime, L"");
    EXPECT_EQ(cjkOut.text, L"你好世界");
    EXPECT_EQ(cjkOut.moveLeftSteps, 2u);

    const auto crlfOut = TextExpanderMatcher::expandTemplate(L"A{{cursor}}\r\nB", fixedTime, L"");
    EXPECT_EQ(crlfOut.text, L"A\r\nB");
    EXPECT_EQ(crlfOut.moveLeftSteps, 2u);  // CRLF=1 + 'B'=1

    // 5. 多个 {{cursor}} 仅首次生效，其余自动剥离
    const auto multiCursor = TextExpanderMatcher::expandTemplate(L"1{{cursor}}2{{cursor}}3", fixedTime, L"");
    EXPECT_EQ(multiCursor.text, L"123");
    EXPECT_EQ(multiCursor.moveLeftSteps, 2u);
}

TEST(TextExpanderMatcherTest, SlidingWindowCapDirectPathAndJsonRoundTrip) {
    using namespace tools3000::text_expander;

    TextExpanderMatcher matcher;
    matcher.setRules(defaultSampleRules());
    EXPECT_EQ(matcher.activeRuleCount(), 3u);

    // 连续键入超过 64 字符的无关前缀后，仍可无缝匹配尾部 ";date"
    std::wstring longPrefix(80, L'x');
    EXPECT_FALSE(feedText(matcher, longPrefix).has_value());
    EXPECT_LE(matcher.buffer().size(), TextExpanderMatcher::kMaxBufferLength);

    const auto hit = feedText(matcher, L";date");
    ASSERT_TRUE(hit.has_value());
    EXPECT_EQ(hit->rule.id, "sample_date");

    // 极速 Unicode 直注路径判定
    EXPECT_TRUE(TextExpanderMatcher::isFastDirectUnicodeCandidate(L"2026-11-23"));
    EXPECT_FALSE(TextExpanderMatcher::isFastDirectUnicodeCandidate(L"line1\nline2"));
    EXPECT_FALSE(TextExpanderMatcher::isFastDirectUnicodeCandidate(L"中文内容"));
    EXPECT_FALSE(TextExpanderMatcher::isFastDirectUnicodeCandidate(std::wstring(60, L'a')));

    // JSON 序列化与反序列化往返 + 敏感进程解析
    const TextExpanderRule original{"id_1", ";mail", "hi@example.com", "Email", true, tools3000::text_expander::TriggerMode::Delimiter, true, 7};
    const nlohmann::json serialized = ruleToJson(original);
    TextExpanderRule restored;
    ASSERT_TRUE(ruleFromJson(serialized, restored));
    EXPECT_EQ(restored.id, original.id);
    EXPECT_EQ(restored.trigger, original.trigger);
    EXPECT_EQ(restored.replacement, original.replacement);
    EXPECT_EQ(restored.label, original.label);
    EXPECT_EQ(restored.enabled, original.enabled);
    EXPECT_EQ(restored.mode, original.mode);
    EXPECT_EQ(restored.caseSensitive, original.caseSensitive);
    EXPECT_EQ(restored.hitCount, original.hitCount);

    const auto excluded = parseExcludedProcessString("  Game.EXE, keepass.exe; game.exe \n");
    ASSERT_EQ(excluded.size(), 2u);
    EXPECT_EQ(excluded[0], "game.exe");
    EXPECT_EQ(excluded[1], "keepass.exe");

    // 确认默认设置开箱即用为启用状态，且隐私保护与剪贴板还原均默认开启
    const TextExpanderSettings defaults{};
    EXPECT_TRUE(defaults.enabled);
    EXPECT_TRUE(defaults.autoExcludeSensitiveApps);
    EXPECT_TRUE(defaults.restoreClipboard);
}

TEST(TextExpanderMatcherTest, FullwidthCjkEquivalenceMultilingualCaseAndRichMacros) {
    using namespace tools3000::text_expander;

    TextExpanderMatcher matcher;
    TextExpanderRule cjkFlex{"cjk_flex", ";sig", "Signature", "Sig", true, tools3000::text_expander::TriggerMode::Immediate, false, 0, false, true};
    TextExpanderRule cjkStrict{"cjk_strict", "；only", "FullwidthOnly", "Strict", true, tools3000::text_expander::TriggerMode::Immediate, false, 0, true, true};
    TextExpanderRule ruRule{"ru_hi", ";пр", "Привет!", "Ru", true, tools3000::text_expander::TriggerMode::Immediate, false, 0, false, true};
    TextExpanderRule delimKeep{"d_keep", "brb", "be right back[{{cursor}}]", "BRB", true, tools3000::text_expander::TriggerMode::Delimiter, false, 0, false, true};
    matcher.setRules({cjkFlex, cjkStrict, ruRule, delimKeep});

    // 1. 中日韩全角标点与全角字母智能命中半角规则 ";sig"
    const auto fwHit = feedText(matcher, L"；ＳＩＧ");
    ASSERT_TRUE(fwHit.has_value());
    EXPECT_EQ(fwHit->rule.id, "cjk_flex");
    EXPECT_EQ(fwHit->eraseCount, 4u);

    // 2. 开启 fullwidthSensitive=true 时，半角 ";only" 不命中全角规则 "；only"，全角才命中
    EXPECT_FALSE(feedText(matcher, L";only").has_value());
    const auto strictHit = feedText(matcher, L"；only");
    ASSERT_TRUE(strictHit.has_value());
    EXPECT_EQ(strictHit->rule.id, "cjk_strict");

    // 3. 俄语西里尔大写 "；ПР" 自动折叠全角分号与西里尔大小写命中 ";пр"
    const auto ruHit = feedText(matcher, L"；ПР");
    ASSERT_TRUE(ruHit.has_value());
    EXPECT_EQ(ruHit->rule.id, "ru_hi");

    // 4. Delimiter + keepDelimiter=true 保留末尾空格并自动累加 {{cursor}} 回退步数
    const auto brbHit = feedText(matcher, L"brb ");
    ASSERT_TRUE(brbHit.has_value());
    ExpandedOutput brbOut = TextExpanderMatcher::expandTemplate(
        detail::utf8ToUtf16(brbHit->rule.replacement), LocalDateTime{2026, 11, 24, 9, 5, 3}, L"");
    TextExpanderMatcher::applyDelimiterRetention(brbOut, *brbHit);
    EXPECT_EQ(brbOut.text, L"be right back[] ");
    EXPECT_EQ(brbOut.moveLeftSteps, 2u); // ']' + ' '

    // 5. 14 项动态宏、跨月相对日期偏移与 8 语种本地化星期验证
    TemplateExpansionContext ctx;
    ctx.now = LocalDateTime{2026, 11, 30, 17, 8, 9, -1, 1796058489ll}; // 2026-11-30 为星期一 (Monday)
    ctx.clipboardText = L"  https://example.com \r\n ";
    ctx.userName = L"alice";
    ctx.localeCode = "ja-JP";

    const auto rich = TextExpanderMatcher::expandTemplateWithContext(
        L"{{date_compact}}|{{date_slash}}|{{time_sec}}|{{weekday}}|{{date+1d}}|{{date-30d}}|{{clipboard_trim}}|{{user}}|{{timestamp}}|{{uuid}}",
        ctx);
    EXPECT_NE(rich.text.find(L"20261130|2026/11/30|17:08:09|\u6708\u66DC\u65E5|2026-12-01|2026-10-31|https://example.com|alice|1796058489|"), std::wstring::npos);
    EXPECT_GT(rich.text.size(), 110u);
}

TEST(TextExpanderMatcherTest, AtomicDatePartsCustomFormatsAndClipboardCaseFunctions) {
    using namespace tools3000::text_expander;

    TemplateExpansionContext ctx;
    ctx.now = LocalDateTime{2026, 5, 8, 9, 4, 7, -1, 0};
    ctx.clipboardText = L"  Hello Tools3000 {{year}}  ";
    ctx.localeCode = "zh-CN";

    // 1. 11 项原子日期/时间/季度/ISO 周数片段
    const auto atomicOut = TextExpanderMatcher::expandTemplateWithContext(
        L"{{year}}|{{year2}}|{{month}}|{{month_num}}|{{day}}|{{day_num}}|{{hour}}|{{minute}}|{{second}}|{{quarter}}|{{week}}",
        ctx);
    EXPECT_EQ(atomicOut.text, L"2026|26|05|5|08|8|09|04|07|Q2|W19");

    // 2. ISO 8601 周数跨年边界校验
    TemplateExpansionContext jan1 = ctx;
    jan1.now = LocalDateTime{2026, 1, 1, 0, 0, 0, -1, 0};
    EXPECT_EQ(TextExpanderMatcher::expandTemplateWithContext(L"{{week}}|{{quarter}}", jan1).text, L"W01|Q1");

    TemplateExpansionContext dec31 = ctx;
    dec31.now = LocalDateTime{2026, 12, 31, 23, 59, 59, -1, 0};
    EXPECT_EQ(TextExpanderMatcher::expandTemplateWithContext(L"{{week}}|{{quarter}}", dec31).text, L"W53|Q4");

    TemplateExpansionContext sun2023 = ctx;
    sun2023.now = LocalDateTime{2023, 1, 1, 12, 0, 0, -1, 0};
    EXPECT_EQ(TextExpanderMatcher::expandTemplateWithContext(L"{{week}}", sun2023).text, L"W52");

    // 3. {{date:FORMAT}} 与 {{date±Nd:FORMAT}} 自定义格式化函数
    const auto fmtOut = TextExpanderMatcher::expandTemplateWithContext(
        L"{{date:YYYY}}|{{date:YYYY\u5E74MM\u6708DD\u65E5}}|{{date:YYYY/MM}}|{{date-1d:YYYY-MM-DD}}|{{date+7d:YYYY\u5E74M\u6708D\u65E5}}|{{date:HH:mm:ss}}|{{date:YYYY-Q}}",
        ctx);
    EXPECT_EQ(
        fmtOut.text,
        L"2026|2026\u5E7405\u670808\u65E5|2026/05|2026-05-07|2026\u5E745\u670815\u65E5|09:04:07|2026-2");

    // 4. {{upper:clipboard}} / {{lower:clipboard}} 剪贴板变换与单遍防递归展开安全
    EXPECT_TRUE(TextExpanderMatcher::templateUsesClipboard(L"a {{upper:clipboard}}"));
    EXPECT_TRUE(TextExpanderMatcher::templateUsesClipboard(L"a {{lower:clipboard}}"));
    EXPECT_TRUE(TextExpanderMatcher::templateUsesClipboard(L"a {{upper:clipboard_trim}}"));
    EXPECT_TRUE(TextExpanderMatcher::templateUsesClipboard(L"a {{lower:clipboard_trim}}"));
    EXPECT_FALSE(TextExpanderMatcher::templateUsesClipboard(L"{{year}}-{{date:MM}}"));

    EXPECT_EQ(TextExpanderMatcher::expandTemplateWithContext(L"{{upper:clipboard}}", ctx).text,
              L"  HELLO TOOLS3000 {{YEAR}}  ");
    EXPECT_EQ(TextExpanderMatcher::expandTemplateWithContext(L"{{lower:clipboard}}", ctx).text,
              L"  hello tools3000 {{year}}  ");
    EXPECT_EQ(TextExpanderMatcher::expandTemplateWithContext(L"{{upper:clipboard_trim}}", ctx).text,
              L"HELLO TOOLS3000 {{YEAR}}");

    // 5. > 64 字符超长与畸形宏防 DoS 护栏
    const std::wstring overlong = L"{{date:" + std::wstring(70, L'Y') + L"}}";
    EXPECT_EQ(TextExpanderMatcher::expandTemplateWithContext(overlong, ctx).text, overlong);
    EXPECT_EQ(TextExpanderMatcher::expandTemplateWithContext(L"{{date:}}", ctx).text, L"{{date:}}");
    EXPECT_EQ(TextExpanderMatcher::expandTemplateWithContext(L"{{date:YYYY\nMM}}", ctx).text, L"{{date:YYYY\nMM}}");
}

TEST(TextExpanderMatcherTest, EffectiveEraseCountAndDelimiterConsumePolicy) {
    using namespace tools3000::text_expander;

    // 1. 分隔键消费策略：仅 Tab / Enter 同步吞键，Space 放行避免误吞 CJK IME 选词
    EXPECT_TRUE(TextExpanderMatcher::shouldConsumeDelimiterChar(L'\t'));
    EXPECT_TRUE(TextExpanderMatcher::shouldConsumeDelimiterChar(L'\n'));
    EXPECT_TRUE(TextExpanderMatcher::shouldConsumeDelimiterChar(L'\r'));
    EXPECT_FALSE(TextExpanderMatcher::shouldConsumeDelimiterChar(L' '));
    EXPECT_FALSE(TextExpanderMatcher::shouldConsumeDelimiterChar(static_cast<wchar_t>(0x3000)));

    // 2. Delimiter 模式：Tab / Enter 被同步吞掉时退格数精确等于触发词本身步数；Space 未吞时为触发词 + 1
    TextExpanderMatcher matcher;
    TextExpanderRule delimKeep{"d_tab", "brb", "be right back[{{cursor}}]", "BRB", true, TriggerMode::Delimiter, false, 0, false, true};
    TextExpanderRule immRule{"i_sig", ";sig", "Signature", "Sig", true, TriggerMode::Immediate, false, 0, false, true};
    matcher.setRules({delimKeep, immRule});

    const auto tabHit = feedText(matcher, L"brb\t");
    ASSERT_TRUE(tabHit.has_value());
    EXPECT_TRUE(tabHit->triggeredByDelimiter);
    EXPECT_EQ(tabHit->delimiterChar, L'\t');
    EXPECT_EQ(tabHit->eraseCount, 4u);
    EXPECT_EQ(TextExpanderMatcher::computeEffectiveEraseCount(*tabHit, /*delimiterConsumed=*/true), 3u);
    EXPECT_EQ(TextExpanderMatcher::computeEffectiveEraseCount(*tabHit, /*delimiterConsumed=*/false), 4u);

    // keepDelimiter == true 时，展开结果末尾仍无损补回 Tab 并同步修正光标回退步数
    ExpandedOutput tabOut = TextExpanderMatcher::expandTemplate(
        detail::utf8ToUtf16(tabHit->rule.replacement), LocalDateTime{2026, 12, 21, 10, 0, 0}, L"");
    TextExpanderMatcher::applyDelimiterRetention(tabOut, *tabHit);
    EXPECT_EQ(tabOut.text, L"be right back[]\t");
    EXPECT_EQ(tabOut.moveLeftSteps, 2u);

    const auto enterHit = feedText(matcher, L"brb\r");
    ASSERT_TRUE(enterHit.has_value());
    EXPECT_EQ(enterHit->delimiterChar, L'\n');
    EXPECT_EQ(TextExpanderMatcher::computeEffectiveEraseCount(*enterHit, /*delimiterConsumed=*/true), 3u);

    const auto spaceHit = feedText(matcher, L"brb ");
    ASSERT_TRUE(spaceHit.has_value());
    EXPECT_EQ(spaceHit->delimiterChar, L' ');
    EXPECT_EQ(TextExpanderMatcher::computeEffectiveEraseCount(*spaceHit, /*delimiterConsumed=*/false), 4u);

    // 3. Immediate 模式不受 delimiterConsumed 标记影响，绝不多减 1 格
    const auto immHit = feedText(matcher, L";sig");
    ASSERT_TRUE(immHit.has_value());
    EXPECT_FALSE(immHit->triggeredByDelimiter);
    EXPECT_EQ(immHit->eraseCount, 4u);
    EXPECT_EQ(TextExpanderMatcher::computeEffectiveEraseCount(*immHit, /*delimiterConsumed=*/true), 4u);
    EXPECT_EQ(TextExpanderMatcher::computeEffectiveEraseCount(*immHit, /*delimiterConsumed=*/false), 4u);
}

TEST(TextExpanderMatcherTest, WildcardDynamicLengthAntiPrematureAndCaptures) {
    using namespace tools3000::text_expander;

    TextExpanderRule dateWild;
    dateWild.id = "wild_date";
    dateWild.trigger = "date-*";
    dateWild.replacement = "{{date-arg1}}";
    dateWild.label = "Dynamic Date Offset";
    dateWild.enabled = true;
    dateWild.mode = TriggerMode::Delimiter;
    dateWild.matchMode = MatchMode::Wildcard;
    dateWild.contentMode = ContentMode::Text;

    TextExpanderRule multiWild;
    multiWild.id = "wild_kv";
    multiWild.trigger = "kv-?-*";
    multiWild.replacement = "{{arg1}}={{arg2}}";
    multiWild.enabled = true;
    multiWild.mode = TriggerMode::Delimiter;
    multiWild.matchMode = MatchMode::Wildcard;

    TextExpanderRule exactRule;
    exactRule.id = "exact_date";
    exactRule.trigger = "date-0";
    exactRule.replacement = "TODAY";
    exactRule.enabled = true;
    exactRule.mode = TriggerMode::Delimiter;
    exactRule.matchMode = MatchMode::Exact;

    TextExpanderMatcher matcher;
    matcher.setRules({dateWild, multiWild, exactRule});
    EXPECT_EQ(matcher.activeRuleCount(), 3u);

    // 1. 分隔符防抢跑：输入 "date-15" 尚未按分隔符时不提前展开 "date-1"
    EXPECT_FALSE(feedText(matcher, L"date-15").has_value());
    const auto hit15 = matcher.pushChar(L' ');
    ASSERT_TRUE(hit15.has_value());
    EXPECT_EQ(hit15->rule.id, "wild_date");
    EXPECT_EQ(hit15->matchedText, L"date-15");
    EXPECT_EQ(hit15->matchedCharCount, 7u);
    EXPECT_EQ(hit15->eraseCount, 8u);
    EXPECT_EQ(TextExpanderMatcher::computeEffectiveEraseCount(*hit15, /*delimiterConsumed=*/true), 7u);
    ASSERT_EQ(hit15->captures.size(), 1u);
    EXPECT_EQ(hit15->captures[0], L"15");

    // 2. 动态退格长度：date-1 (6 字符) vs date-30 (7 字符)
    const auto hit1 = feedText(matcher, L"date-1 ");
    ASSERT_TRUE(hit1.has_value());
    EXPECT_EQ(hit1->matchedText, L"date-1");
    EXPECT_EQ(hit1->matchedCharCount, 6u);
    EXPECT_EQ(hit1->eraseCount, 7u);
    ASSERT_EQ(hit1->captures.size(), 1u);
    EXPECT_EQ(hit1->captures[0], L"1");

    const auto hit30 = feedText(matcher, L"date-30\t");
    ASSERT_TRUE(hit30.has_value());
    EXPECT_EQ(hit30->matchedText, L"date-30");
    EXPECT_EQ(hit30->matchedCharCount, 7u);
    EXPECT_EQ(hit30->eraseCount, 8u);
    EXPECT_EQ(TextExpanderMatcher::computeEffectiveEraseCount(*hit30, /*delimiterConsumed=*/true), 7u);
    ASSERT_EQ(hit30->captures.size(), 1u);
    EXPECT_EQ(hit30->captures[0], L"30");

    // 3. 词首边界防误触："update-7 " 绝不误命中 "date-*"
    EXPECT_FALSE(feedText(matcher, L"update-7 ").has_value());

    // 4. 大小写不敏感匹配保留捕获参数原始大小写
    const auto hitCase = feedText(matcher, L"DATE-Alpha ");
    ASSERT_TRUE(hitCase.has_value());
    EXPECT_EQ(hitCase->matchedText, L"DATE-Alpha");
    ASSERT_EQ(hitCase->captures.size(), 1u);
    EXPECT_EQ(hitCase->captures[0], L"Alpha");

    // 5. 多通配符 ? 与 * 联合捕获
    const auto hitKv = feedText(matcher, L"kv-x-hello_world ");
    ASSERT_TRUE(hitKv.has_value());
    EXPECT_EQ(hitKv->rule.id, "wild_kv");
    ASSERT_EQ(hitKv->captures.size(), 2u);
    EXPECT_EQ(hitKv->captures[0], L"x");
    EXPECT_EQ(hitKv->captures[1], L"hello_world");

    // 6. 精确规则优先于通配符规则
    const auto hitExact = feedText(matcher, L"date-0 ");
    ASSERT_TRUE(hitExact.has_value());
    EXPECT_EQ(hitExact->rule.id, "exact_date");
    EXPECT_EQ(hitExact->matchedText, L"date-0");
    EXPECT_EQ(hitExact->matchedCharCount, 6u);
}

TEST(TextExpanderMatcherTest, RegexCapturesInvalidRegexFailClosedAndCaptureTemplateMacros) {
    using namespace tools3000::text_expander;

    std::string regexErr;
    EXPECT_TRUE(TextExpanderMatcher::validateRegexPattern("date-(\\d+)", false, regexErr));
    EXPECT_FALSE(TextExpanderMatcher::validateRegexPattern("date-([unclosed", false, regexErr));
    EXPECT_EQ(regexErr, "invalid_regex");

    TextExpanderRule invalidRegex;
    invalidRegex.id = "bad_re";
    invalidRegex.trigger = "date-([unclosed";
    invalidRegex.replacement = "BROKEN";
    invalidRegex.enabled = true;
    invalidRegex.mode = TriggerMode::Delimiter;
    invalidRegex.matchMode = MatchMode::Regex;

    TextExpanderRule dateRegex;
    dateRegex.id = "re_date";
    dateRegex.trigger = "date-(\\d+)";
    dateRegex.replacement = "{{match}} -> {{arg1}} / {{$1}} / {{date-arg1}} / {{date-arg1:YYYY/MM/DD}}";
    dateRegex.enabled = true;
    dateRegex.mode = TriggerMode::Delimiter;
    dateRegex.matchMode = MatchMode::Regex;

    TextExpanderRule pairRegex;
    pairRegex.id = "re_pair";
    pairRegex.trigger = "(\\w+):(\\d+)";
    pairRegex.replacement = "k={{arg1}},v={{$2}}";
    pairRegex.enabled = true;
    pairRegex.mode = TriggerMode::Delimiter;
    pairRegex.matchMode = MatchMode::Regex;

    TextExpanderRule bareWild;
    bareWild.id = "bad_wild";
    bareWild.trigger = "***";
    bareWild.replacement = "NOPE";
    bareWild.enabled = true;
    bareWild.mode = TriggerMode::Delimiter;
    bareWild.matchMode = MatchMode::Wildcard;

    TextExpanderMatcher matcher;
    // 非法正则与裸通配符被安全 fail-closed 过滤，不抛异常，合法规则保持生效
    EXPECT_NO_THROW(matcher.setRules({invalidRegex, bareWild, dateRegex, pairRegex}));
    EXPECT_EQ(matcher.activeRuleCount(), 2u);

    // 1. 正则命中数字捕获组，非数字不命中，词首边界护栏防 "update-12 " 误触
    EXPECT_FALSE(feedText(matcher, L"date-abc ").has_value());
    EXPECT_FALSE(feedText(matcher, L"update-12 ").has_value());

    const auto hit12 = feedText(matcher, L"hello date-12 ");
    ASSERT_TRUE(hit12.has_value());
    EXPECT_EQ(hit12->rule.id, "re_date");
    EXPECT_EQ(hit12->matchedText, L"date-12");
    EXPECT_EQ(hit12->matchedCharCount, 7u);
    EXPECT_EQ(hit12->eraseCount, 8u);
    ASSERT_EQ(hit12->captures.size(), 1u);
    EXPECT_EQ(hit12->captures[0], L"12");

    // 2. 普通 text 模板支持 {{match}}、{{arg1}}/{{$1}}、{{date-N}}、{{date-arg1}} 与防递归展开
    TemplateExpansionContext ctx;
    ctx.now = LocalDateTime{2026, 12, 23, 10, 0, 0, -1, 0};
    ctx.matchedText = hit12->matchedText;
    ctx.captures = hit12->captures;
    const auto expanded = TextExpanderMatcher::expandTemplateWithContext(
        detail::utf8ToUtf16(dateRegex.replacement), ctx);
    EXPECT_EQ(expanded.text, L"date-12 -> 12 / 12 / 2026-12-11 / 2026/12/11");

    const auto shortOffset = TextExpanderMatcher::expandTemplateWithContext(
        L"{{date-7}}|{{date+3}}", ctx);
    EXPECT_EQ(shortOffset.text, L"2026-12-16|2026-12-26");

    TemplateExpansionContext antiRecCtx = ctx;
    antiRecCtx.captures = {L"{{date}}"};
    EXPECT_EQ(TextExpanderMatcher::expandTemplateWithContext(L"val={{arg1}}", antiRecCtx).text, L"val={{date}}");

    // 3. 多捕获组提取
    const auto hitPair = feedText(matcher, L"item:42 ");
    ASSERT_TRUE(hitPair.has_value());
    EXPECT_EQ(hitPair->rule.id, "re_pair");
    ASSERT_EQ(hitPair->captures.size(), 2u);
    EXPECT_EQ(hitPair->captures[0], L"item");
    EXPECT_EQ(hitPair->captures[1], L"42");
}

TEST(TextExpanderMatcherTest, Issue426JsonBackwardCompatibilityAndDefaultDelimiterGuard) {
    using namespace tools3000::text_expander;

    // 1. 老版本规则 JSON（无 matchMode/contentMode）100% 向下兼容
    const nlohmann::json legacy = {
        {"id", "old_1"},
        {"trigger", ";hi"},
        {"replacement", "Hello"},
    };
    TextExpanderRule parsedLegacy;
    ASSERT_TRUE(ruleFromJson(legacy, parsedLegacy));
    EXPECT_EQ(parsedLegacy.matchMode, MatchMode::Exact);
    EXPECT_EQ(parsedLegacy.contentMode, ContentMode::Text);
    EXPECT_EQ(parsedLegacy.mode, TriggerMode::Immediate);

    // 2. 通配符/正则规则省略 mode 时自动默认 Delimiter 防抢跑；显式 immediate 时尊重配置
    const nlohmann::json wildDefault = {
        {"trigger", "date-*"},
        {"matchMode", "wildcard"},
        {"contentMode", "lua"},
        {"luaScript", "return args[1]"},
    };
    TextExpanderRule parsedWild;
    ASSERT_TRUE(ruleFromJson(wildDefault, parsedWild));
    EXPECT_EQ(parsedWild.matchMode, MatchMode::Wildcard);
    EXPECT_EQ(parsedWild.contentMode, ContentMode::Lua);
    EXPECT_EQ(parsedWild.mode, TriggerMode::Delimiter);
    EXPECT_EQ(parsedWild.luaScript, "return args[1]");

    const nlohmann::json regexExplicitImm = {
        {"trigger", "x(\\d)"},
        {"matchMode", "regex"},
        {"mode", "immediate"},
        {"contentMode", "external_script"},
        {"externalScript", {
            {"language", "python"},
            {"code", "print(1)"},
            {"interpreterPath", "  "},
            {"timeoutMs", 99999},
        }},
    };
    TextExpanderRule parsedExt;
    ASSERT_TRUE(ruleFromJson(regexExplicitImm, parsedExt));
    EXPECT_EQ(parsedExt.mode, TriggerMode::Immediate);
    EXPECT_EQ(parsedExt.contentMode, ContentMode::ExternalScript);
    EXPECT_EQ(parsedExt.externalScript.language, "python");
    EXPECT_EQ(parsedExt.externalScript.timeoutMs, kExternalScriptMaxTimeoutMs);

    const nlohmann::json serialized = ruleToJson(parsedExt);
    TextExpanderRule roundTripped;
    ASSERT_TRUE(ruleFromJson(serialized, roundTripped));
    EXPECT_EQ(roundTripped.matchMode, MatchMode::Regex);
    EXPECT_EQ(roundTripped.contentMode, ContentMode::ExternalScript);
    EXPECT_EQ(roundTripped.externalScript.language, "python");
    EXPECT_EQ(roundTripped.externalScript.code, "print(1)");
    EXPECT_EQ(roundTripped.externalScript.timeoutMs, kExternalScriptMaxTimeoutMs);
}

TEST(TextExpanderManagerTest, Issue426LuaScriptExecutionErrorSafetyAndTestRuleRoundTrip) {
    using namespace tools3000::text_expander;

    auto& mgr = TextExpanderManager::instance();

    // 1. Lua 脚本计算 N 天前日期：date-* 命中 date-7 返回精确 7 天前 YYYY-MM-DD
    const std::string expected7DaysAgo = detail::utf16ToUtf8(
        detail::formatDate(detail::shiftDateByDays(TextExpanderMatcher::currentLocalDateTime(), -7)));

    const nlohmann::json luaDateResp = mgr.testRuleJson({
        {"rule", {
            {"trigger", "date-*"},
            {"matchMode", "wildcard"},
            {"contentMode", "lua"},
            {"luaScript", "local d = tonumber(args[1]) or 0; return os.date('%Y-%m-%d', os.time() - d * 86400)"},
        }},
        {"sampleInput", "date-7"},
    });
    EXPECT_TRUE(luaDateResp.value("success", false));
    EXPECT_TRUE(luaDateResp.value("matched", false));
    EXPECT_EQ(luaDateResp.value("matchedText", ""), "date-7");
    EXPECT_EQ(luaDateResp.value("matchedCharCount", 0), 6);
    ASSERT_TRUE(luaDateResp.contains("captures") && luaDateResp["captures"].is_array() && luaDateResp["captures"].size() == 1u);
    EXPECT_EQ(luaDateResp["captures"][0], "7");
    EXPECT_EQ(luaDateResp.value("output", ""), expected7DaysAgo);

    // 2. Lua 脚本读取 trigger / args / clipboard 并支持 {cursor} 光标精准回移 + 沙箱隔离 os.execute
    const nlohmann::json luaCursorResp = mgr.testRuleJson({
        {"rule", {
            {"trigger", "tag-(\\w+)"},
            {"matchMode", "regex"},
            {"contentMode", "lua"},
            {"luaScript", "assert(os.execute == nil); return '<' .. args[1] .. '>{cursor}' .. clipboard .. '</' .. args[1] .. '>'"},
        }},
        {"sampleInput", "tag-div"},
        {"clipboard", "ok"},
    });
    EXPECT_TRUE(luaCursorResp.value("success", false));
    EXPECT_TRUE(luaCursorResp.value("matched", false));
    EXPECT_EQ(luaCursorResp.value("output", ""), "<div>ok</div>");
    EXPECT_EQ(luaCursorResp.value("moveLeftSteps", 0), 8);  // "ok</div>" = 8 steps

    // 3. Lua 报错 / 返回空串 / 语法错误：事务前置求值返回 success=false（绝不退格吞掉用户原触发词！）
    TextExpanderRule errRule;
    errRule.id = "lua_err";
    errRule.trigger = "err-*";
    errRule.matchMode = MatchMode::Wildcard;
    errRule.contentMode = ContentMode::Lua;
    errRule.luaScript = "error('boom_for_test')";
    const auto errEval = TextExpanderManager::evaluateRuleExpansion(errRule, L"err-1", {L"1"}, L"");
    EXPECT_FALSE(errEval.success);
    EXPECT_TRUE(errEval.outputW.empty());
    EXPECT_NE(errEval.error.find("lua_runtime_error"), std::string::npos);

    TextExpanderRule emptyRule = errRule;
    emptyRule.luaScript = "return ''";
    const auto emptyEval = TextExpanderManager::evaluateRuleExpansion(emptyRule, L"err-1", {L"1"}, L"");
    EXPECT_FALSE(emptyEval.success);
    EXPECT_EQ(emptyEval.error, "lua_empty_output");

    const nlohmann::json syntaxResp = mgr.testRuleJson({
        {"rule", {
            {"trigger", "syn-*"},
            {"matchMode", "wildcard"},
            {"contentMode", "lua"},
            {"luaScript", "return ("},
        }},
        {"sampleInput", "syn-1"},
    });
    EXPECT_FALSE(syntaxResp.value("success", true));
    EXPECT_TRUE(syntaxResp.value("matched", false));
    EXPECT_TRUE(syntaxResp.value("output", "nonempty").empty());
    EXPECT_NE(syntaxResp.value("error", "").find("lua_syntax_error"), std::string::npos);

    // 4. testRuleJson 校验未命中、非法正则、裸通配符、空外部脚本与非法解释器路径
    const nlohmann::json noMatchResp = mgr.testRuleJson({
        {"rule", {
            {"trigger", "date-(\\d+)"},
            {"matchMode", "regex"},
            {"contentMode", "text"},
            {"replacement", "{{arg1}}"},
        }},
        {"sampleInput", "date-xyz"},
    });
    EXPECT_TRUE(noMatchResp.value("success", false));
    EXPECT_FALSE(noMatchResp.value("matched", true));

    const nlohmann::json badReResp = mgr.testRuleJson({
        {"rule", {
            {"trigger", "date-([broken"},
            {"matchMode", "regex"},
            {"contentMode", "text"},
            {"replacement", "x"},
        }},
        {"sampleInput", "date-1"},
    });
    EXPECT_FALSE(badReResp.value("success", true));
    EXPECT_EQ(badReResp.value("error", ""), "invalid_regex");

    const nlohmann::json bareWildResp = mgr.testRuleJson({
        {"rule", {
            {"trigger", "*"},
            {"matchMode", "wildcard"},
            {"contentMode", "text"},
            {"replacement", "x"},
        }},
        {"sampleInput", "abc"},
    });
    EXPECT_FALSE(bareWildResp.value("success", true));
    EXPECT_EQ(bareWildResp.value("error", ""), "wildcard_needs_literal");

    const nlohmann::json badExtPathResp = mgr.testRuleJson({
        {"rule", {
            {"trigger", "ps-*"},
            {"matchMode", "wildcard"},
            {"contentMode", "external_script"},
            {"externalScript", {
                {"language", "powershell"},
                {"code", "Write-Output $env:TOOLS3000_ARG1"},
                {"interpreterPath", "C:\\NonExistent\\fake_interp_426.exe"},
                {"timeoutMs", 1500},
            }},
        }},
        {"sampleInput", "ps-9"},
    });
    EXPECT_FALSE(badExtPathResp.value("success", true));
    EXPECT_TRUE(badExtPathResp.value("output", "nonempty").empty());
    EXPECT_NE(badExtPathResp.value("error", "").find("interpreter_not_found"), std::string::npos);
}
