#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// EverythingQueryTranslator.h — Tools3000 搜索表达式 → Everything 1.4 搜索串翻译器
//
// 背景：Tools3000 自研的 MFT/USN 索引被 Everything 取代后，文件名检索的候选集必须
// 由 Everything 生成。本翻译器把 `SearchExpression` 的每个 OR 组翻译成一条 Everything
// 搜索串，并明确标记哪些子句**无法**用 Everything 语法表达（Everything 1.4.1 真机实测：
// `dc:` / `da:` / `attrib:` 不存在，`attrib:h` 甚至返回空负载；带 `| < > & ( ) ! " :`
// 的词即使加引号也会被 Everything 当作语法解析）。
//
// 约定：Everything 只负责“粗筛候选”，精确语义（大小写、拼音、正则方言、
// 被丢弃子句、否定组合）一律由调用方用 `SearchExpression::matches()` 本地复核，
// 因此本翻译器允许“宁松勿紧”（候选集是超集），但绝不允许把 Everything 的语法
// 误当成字面量发出去（那样会静默返回 0 条或全量）。
// ─────────────────────────────────────────────────────────────────────────────

#include "../SearchExpression.h"
#include "../MftParser.h"
#include "../../common/search_protocol/EverythingIpcProtocol.h"

#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::service::everything {

/// 一条 Everything 查询。`SearchExpression` 的语义是「组间 AND、组内子句 OR」，
/// 单子句组可合并成一条 Everything 查询；多子句 OR 组无法用 Everything 1.4 表达，
/// 会被整组丢弃并交给调用方本地复核（因此 `fullyTranslated` 可能为 false）。
struct TranslatedGroup {
    /// Everything 搜索串；为空表示“全部条目”（仍可叠加 drive / ext 等限定）。
    std::wstring search;
    /// Everything search_flags（matchPath / matchCase）。
    uint32_t searchFlags = 0;
    /// 是否所有子句都被完整表达。false 时调用方必须做本地复核（复核始终建议执行）。
    bool fullyTranslated = true;
    /// 是否含有能收敛候选集的限定（纯 `file:` / `folder:` 不算）。
    bool hasSelectiveTerm = false;
    /// 被丢弃的子句摘要，仅用于诊断日志。
    std::vector<std::wstring> dropped;
};

/// 把表达式翻译为 1..N 条 Everything 查询；表达式为空时返回一条空搜索串。
std::vector<TranslatedGroup> translateExpression(const SearchExpression& expr,
                                                 const SearchParseOptions& opts);

/// 视口排序列 → Everything sort_type；返回 0 表示 Everything 无法服务端排序，
/// 调用方需要预取窗口后本地排序。
uint32_t translateSortType(ViewportSortField field, bool ascending) noexcept;

/// 词是否含 Everything 语法字符（`|` `<` `>` `&` `(` `)` `!` `"` `:` 等），
/// 这类词即使加引号也会被 Everything 解析成语法，必须整体丢弃并交给本地复核。
bool isUnsafeEverythingTerm(std::wstring_view term) noexcept;

/// 词是否需要用双引号包裹（含空白）。
bool termNeedsQuoting(std::wstring_view term) noexcept;

}  // namespace tools3000::service::everything
