// ─────────────────────────────────────────────────────────────────────────────
// test_everything_translator.inc — Everything 查询翻译器单元测试
//
// 覆盖目标：翻译器是纯函数（SearchExpression → Everything 搜索串），不触碰 IPC，
// 因此可以在无 Everything 的 CI 环境里 100% 回归。断言只钉住「实测过的事实」：
//   * Everything 1.4 支持的函数（ext:/wfn:/size:/dm:/len:/depth:/parent:/!）必须被翻译；
//   * Everything 1.4 不支持或会误解析的子句（dc:、拼音、含 `|<>&()!":` 的词、OR 组）
//     必须被**丢弃并标记**，由上层本地复核兜底，绝不能静默发出去。
// ─────────────────────────────────────────────────────────────────────────────

#include "search/ServiceStartupPolicy.h"

namespace {

std::wstring translateSingle(const wchar_t* query, const SearchParseOptions& opts = {}) {
    const SearchExpression expr = SearchExpression::parse(query, opts);
    const auto groups = tools3000::service::everything::translateExpression(expr, opts);
    EXPECT_EQ(groups.size(), 1u);
    return groups.empty() ? std::wstring{} : groups.front().search;
}

tools3000::service::everything::TranslatedGroup translateGroup(const wchar_t* query,
                                                              const SearchParseOptions& opts = {}) {
    const SearchExpression expr = SearchExpression::parse(query, opts);
    const auto groups = tools3000::service::everything::translateExpression(expr, opts);
    EXPECT_EQ(groups.size(), 1u);
    return groups.empty() ? tools3000::service::everything::TranslatedGroup{} : groups.front();
}

bool containsToken(const std::wstring& search, const wchar_t* token) {
    return search.find(token) != std::wstring::npos;
}

}  // namespace

TEST(EverythingTranslator, PlainTermIsPassedThrough) {
    const auto group = translateGroup(L"everything.exe");
    EXPECT_TRUE(containsToken(group.search, L"everything.exe"));
    EXPECT_TRUE(group.fullyTranslated);
    EXPECT_TRUE(group.hasSelectiveTerm);
    EXPECT_EQ(group.searchFlags, 0u);
}

TEST(EverythingTranslator, NegatedTermBecomesEverythingNegation) {
    // `!pf` 在 Tools3000 里是「整条路径不包含 pf」，必须 AND 进同一条查询而不是被丢掉。
    const auto group = translateGroup(L"everything.exe !pf");
    EXPECT_TRUE(containsToken(group.search, L"everything.exe"));
    EXPECT_TRUE(containsToken(group.search, L"!pf"));
}

TEST(EverythingTranslator, SupportedFunctionsAreTranslated) {
    EXPECT_TRUE(containsToken(translateSingle(L"ext:cpp"), L"ext:cpp"));
    EXPECT_TRUE(containsToken(translateSingle(L"wfn:Everything.exe"), L"wfn:Everything.exe"));
    EXPECT_TRUE(containsToken(translateSingle(L"folder:tools"), L"folder:"));
    EXPECT_TRUE(containsToken(translateSingle(L"file:tools"), L"file:"));
    // size:>1mb 在解析后是字节数，Everything 接受纯字节
    EXPECT_TRUE(containsToken(translateSingle(L"size:>1mb"), L"size:>1048576"));
    // 修改日期是 Everything 1.4 唯一内存索引的日期字段
    EXPECT_TRUE(translateSingle(L"dm:today").find(L"dm:") == 0);
}

TEST(EverythingTranslator, UnsupportedClausesAreDroppedAndFlagged) {
    // dc: 在 Everything 1.4.1 中不存在（实测返回空负载）
    const auto created = translateGroup(L"dc:>2026/01/01 everything.exe");
    EXPECT_FALSE(created.fullyTranslated);
    EXPECT_FALSE(created.dropped.empty());
    EXPECT_TRUE(containsToken(created.search, L"everything.exe"));

    // 拼音无法用 Everything 表达
    const auto pinyin = translateGroup(L"py:tongxi");
    EXPECT_FALSE(pinyin.fullyTranslated);

    // 含 Everything 语法字符的词：加引号也会被误解析，必须整条丢弃
    const auto unsafe = translateGroup(L"a|b");
    EXPECT_FALSE(unsafe.fullyTranslated);
    EXPECT_TRUE(unsafe.search.empty());
}

TEST(EverythingTranslator, MatchPathOptionSetsSearchFlag) {
    SearchParseOptions opts;
    opts.matchPath = true;
    opts.caseSensitive = true;
    const auto group = translateGroup(L"everything.exe", opts);
    EXPECT_NE(group.searchFlags & tools3000::service::everything::kSearchFlagMatchPath, 0u);
    EXPECT_NE(group.searchFlags & tools3000::service::everything::kSearchFlagMatchCase, 0u);
}

TEST(EverythingTranslator, EmptyExpressionProducesEmptySearch) {
    const auto group = translateGroup(L"");
    EXPECT_TRUE(group.search.empty());
    EXPECT_TRUE(group.fullyTranslated);
}

TEST(EverythingTranslator, SortFieldMappingSkipsSlowAndUnsupportedColumns) {
    using tools3000::service::everything::translateSortType;
    EXPECT_EQ(translateSortType(ViewportSortField::Name, true), 1u);
    EXPECT_EQ(translateSortType(ViewportSortField::Name, false), 2u);
    EXPECT_EQ(translateSortType(ViewportSortField::Path, true), 3u);
    EXPECT_EQ(translateSortType(ViewportSortField::Size, false), 6u);
    EXPECT_EQ(translateSortType(ViewportSortField::Ext, true), 7u);
    EXPECT_EQ(translateSortType(ViewportSortField::Modified, false), 14u);
    // 相关度需要本地排名；创建/访问时间在 Everything 1.4 未索引（实测 5000 条 ~4 秒），同样本地排序
    EXPECT_EQ(translateSortType(ViewportSortField::Relevance, true), 0u);
    EXPECT_EQ(translateSortType(ViewportSortField::Created, true), 0u);
    EXPECT_EQ(translateSortType(ViewportSortField::Accessed, true), 0u);
    EXPECT_EQ(translateSortType(ViewportSortField::RunCount, true), 0u);
}

TEST(EverythingTranslator, TermSafetyHelpers) {
    using tools3000::service::everything::isUnsafeEverythingTerm;
    using tools3000::service::everything::termNeedsQuoting;
    EXPECT_FALSE(isUnsafeEverythingTerm(L"everything.exe"));
    EXPECT_FALSE(isUnsafeEverythingTerm(L"*.cpp"));
    EXPECT_TRUE(isUnsafeEverythingTerm(L"a|b"));
    EXPECT_TRUE(isUnsafeEverythingTerm(L"a<b"));
    EXPECT_TRUE(isUnsafeEverythingTerm(L"a:b"));
    EXPECT_TRUE(isUnsafeEverythingTerm(L"a!b"));
    EXPECT_FALSE(termNeedsQuoting(L"abc"));
    EXPECT_TRUE(termNeedsQuoting(L"program files"));
}

// 启动形态决策：Everything 可用时优先便携进程（同会话直连），但绝不与正在运行的 SCM 单例抢职责。
TEST(EverythingStartupPolicy, PreferPortableOnlyWhenScmIsNotRunning) {
    using tools3000::search::shouldPreferPortableForEverything;
    EXPECT_TRUE(shouldPreferPortableForEverything(true, false));
    EXPECT_FALSE(shouldPreferPortableForEverything(true, true));   // SCM 在跑：继续等它的端点
    EXPECT_FALSE(shouldPreferPortableForEverything(false, false)); // 没有 Everything：走原策略
    EXPECT_FALSE(shouldPreferPortableForEverything(false, true));
}
