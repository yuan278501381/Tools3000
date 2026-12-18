// EverythingQueryTranslator.cpp — Tools3000 搜索表达式 → Everything 1.4 搜索串
//
// 语法依据（Everything 1.4.1.1032 真机实测，探针输出见开发记录）：
//   支持：ext:a;b、wfn:、ww:、startwith:、endwith:、regex:、parent:"完整路径"、empty:、
//         size:>N / >=N / <N / N / A..B（字节数）、dm:>date / <date / A..B、len:>N / A..B、
//         depth:N / <=N / A..B、file:、folder:、case:、! 取反、盘符 `D:`（必须独立成词）、
//         名称通配符 * 与 ?、含空白的词用双引号。
//   不支持：dc:（创建日期）、da:（访问日期）、attrib:（隐藏/系统属性）、拼音。
//   危险：词内含 `| < > & ( ) ! " :` 时即使加引号也会被 Everything 当语法解析
//         （`a|b` 返回百万级全量、`a<b` 返回 0 条），因此这类词整条丢弃改由本地复核。

#include "EverythingQueryTranslator.h"

#include "../../common/search_protocol/EverythingIpcProtocol.h"

#include <windows.h>

#include <algorithm>
#include <cwctype>

namespace tools3000::service::everything {
namespace {

constexpr wchar_t kUnsafeTermChars[] = L"|<>&()!\":";

bool containsUnsafeChar(std::wstring_view term) noexcept {
    for (const wchar_t ch : term) {
        if (ch < 0x20) return true;
        for (const wchar_t unsafe : kUnsafeTermChars) {
            if (ch == unsafe) return true;
        }
    }
    return false;
}

std::wstring joinTokens(const std::vector<std::wstring>& tokens) {
    std::wstring out;
    for (const auto& tok : tokens) {
        if (tok.empty()) continue;
        if (!out.empty()) out.push_back(L' ');
        out += tok;
    }
    return out;
}

/// 生成一条形如 `prefix:value` 的函数词；value 含空白时加引号。
/// 返回空串表示该值无法安全交给 Everything。
std::wstring makeFunctionToken(std::wstring_view prefix, std::wstring_view value, bool negate) {
    if (value.empty()) return {};
    std::wstring token;
    if (negate) token.push_back(L'!');
    token.append(prefix);
    token.push_back(L':');
    if (termNeedsQuoting(value)) {
        token.push_back(L'"');
        token.append(value);
        token.push_back(L'"');
    } else {
        token.append(value);
    }
    return token;
}

/// 把 FILETIME 转为 Everything 可识别的本地日期 `YYYY/MM/DD`。
std::wstring formatLocalDate(uint64_t fileTime) {
    if (fileTime == 0) return {};
    FILETIME ft{};
    ft.dwLowDateTime = static_cast<DWORD>(fileTime & 0xFFFFFFFFull);
    ft.dwHighDateTime = static_cast<DWORD>(fileTime >> 32);
    FILETIME localFt{};
    if (!FileTimeToLocalFileTime(&ft, &localFt)) return {};
    SYSTEMTIME st{};
    if (!FileTimeToSystemTime(&localFt, &st)) return {};
    wchar_t buf[32]{};
    const int written = swprintf_s(
        buf, std::size(buf), L"%04u/%02u/%02u",
        static_cast<unsigned>(st.wYear), static_cast<unsigned>(st.wMonth), static_cast<unsigned>(st.wDay));
    if (written <= 0) return {};
    return std::wstring(buf, static_cast<size_t>(written));
}

std::wstring makeSizeToken(const SearchClause& clause, bool negate) {
    const auto op = clause.sizeOp;
    const uint64_t lo = clause.sizeBytes;
    const uint64_t hi = clause.sizeMaxBytes;
    std::wstring token;
    if (negate) token.push_back(L'!');
    token += L"size:";
    switch (op) {
        case SearchClause::SizeOp::Greater: token += L">"; break;
        case SearchClause::SizeOp::GreaterEqual: token += L">="; break;
        case SearchClause::SizeOp::Less: token += L"<"; break;
        case SearchClause::SizeOp::LessEqual: token += L"<="; break;
        case SearchClause::SizeOp::Range: break;
        case SearchClause::SizeOp::Equal:
        default: break;
    }
    token += std::to_wstring(lo);
    if (op == SearchClause::SizeOp::Range) {
        token += L"..";
        token += (hi == UINT64_MAX) ? std::wstring(L"9223372036854775807") : std::to_wstring(hi);
    }
    return token;
}

std::wstring makeDateModifiedToken(const SearchClause& clause, bool negate) {
    if (!clause.hasValidDateRange) return {};
    const bool hasMin = clause.dateMinFileTime > 0;
    const bool hasMax = clause.dateMaxFileTime != UINT64_MAX;
    if (!hasMin && !hasMax) return {};

    std::wstring token;
    if (negate) token.push_back(L'!');
    token += L"dm:";
    if (hasMin && hasMax) {
        // Everything 的 `A..B` 对 B 是整天闭区间，本地复核会再精确收紧到 FILETIME。
        token += formatLocalDate(clause.dateMinFileTime);
        token += L"..";
        token += formatLocalDate(clause.dateMaxFileTime);
    } else if (hasMin) {
        token += L">";
        token += formatLocalDate(clause.dateMinFileTime);
    } else {
        token += L"<";
        token += formatLocalDate(clause.dateMaxFileTime);
    }
    return token;
}

/// `len:` / `depth:` 数值范围校验：只允许数字与 `> < = .`。
bool isSafeNumericRange(std::wstring_view pattern) noexcept {
    if (pattern.empty()) return false;
    bool sawDigit = false;
    for (const wchar_t ch : pattern) {
        if (ch >= L'0' && ch <= L'9') {
            sawDigit = true;
            continue;
        }
        if (ch == L'>' || ch == L'<' || ch == L'=' || ch == L'.') continue;
        return false;
    }
    return sawDigit;
}

std::vector<std::wstring> splitPathSegments(std::wstring_view pattern) {
    std::vector<std::wstring> segments;
    std::wstring current;
    for (const wchar_t ch : pattern) {
        if (ch == L'\\' || ch == L'/' || ch == L':') {
            if (!current.empty()) segments.push_back(current);
            current.clear();
            continue;
        }
        current.push_back(ch);
    }
    if (!current.empty()) segments.push_back(current);
    return segments;
}

/// 翻译单个子句；返回 0..N 个 Everything 词。返回空表示该子句无法表达。
/// `outDropped` 用于诊断，`outSelective` 标记是否收敛候选集。
/// `outFlags` 允许子句请求查询级标志（例如需要全路径匹配的普通词 → MATCHPATH）。
std::vector<std::wstring> translateClause(const SearchClause& clause,
                                          std::vector<std::wstring>& outDropped,
                                          bool& outSelective,
                                          uint32_t& outFlags) {
    const bool negate = clause.isNegated;
    const std::wstring& pattern = clause.rawPattern.empty() ? clause.pattern : clause.rawPattern;

    auto single = [&](std::wstring token, bool selective) -> std::vector<std::wstring> {
        if (token.empty()) return {};
        outSelective = outSelective || selective;
        return {std::move(token)};
    };

    switch (clause.filterType) {
        case SearchFilterType::None: {
            if (pattern.empty()) return {};
            if (isUnsafeEverythingTerm(pattern)) {
                outDropped.push_back(L"term(unsafe):" + pattern);
                return {};
            }
            // Tools3000 的斜杠谓词 / 显式全路径匹配：Everything 的 `path:` 只匹配**目录部分**，
            // 用在这里会漏掉文件名命中，因此改为「普通词 + 查询级 MATCHPATH」，
            // 斜杠词再按段拆开（各段都出现在路径中即为超集，本地复核收紧到精确语义）。
            if (clause.hasPathSeparator || clause.matchFullPath) {
                outFlags |= kSearchFlagMatchPath;
                const auto segments = splitPathSegments(pattern);
                if (segments.empty()) {
                    outDropped.push_back(L"term(path-empty):" + pattern);
                    return {};
                }
                if (negate && segments.size() > 1) {
                    // `!a !b` 表达的是「既不含 a 也不含 b」，比 `!(a\b)` 更窄，交给本地复核。
                    outDropped.push_back(L"term(path-negated-multi):" + pattern);
                    return {};
                }
                std::vector<std::wstring> tokens;
                for (const auto& seg : segments) {
                    if (isUnsafeEverythingTerm(seg)) {
                        outDropped.push_back(L"term(path-unsafe):" + seg);
                        return {};
                    }
                    std::wstring token;
                    if (negate) token.push_back(L'!');
                    if (termNeedsQuoting(seg)) {
                        token.push_back(L'"');
                        token += seg;
                        token.push_back(L'"');
                    } else {
                        token += seg;
                    }
                    tokens.push_back(std::move(token));
                }
                outSelective = true;
                return tokens;
            }
            std::wstring token;
            if (negate) token.push_back(L'!');
            if (termNeedsQuoting(pattern)) {
                token.push_back(L'"');
                token += pattern;
                token.push_back(L'"');
            } else {
                token += pattern;
            }
            return single(std::move(token), true);
        }

        case SearchFilterType::FileOnly:
            return single(negate ? std::wstring(L"!file:") : std::wstring(L"file:"), false);

        case SearchFilterType::FolderOnly:
            return single(negate ? std::wstring(L"!folder:") : std::wstring(L"folder:"), false);

        case SearchFilterType::Extension: {
            std::wstring list;
            for (const auto& ext : clause.extList) {
                std::wstring_view view = ext;
                while (!view.empty() && view.front() == L'.') view.remove_prefix(1);
                if (view.empty()) continue;
                if (isUnsafeEverythingTerm(view)) {
                    outDropped.push_back(L"ext(unsafe):" + std::wstring(view));
                    return {};
                }
                if (!list.empty()) list.push_back(L';');
                list.append(view);
            }
            if (list.empty()) {
                outDropped.push_back(L"ext(empty)");
                return {};
            }
            return single(makeFunctionToken(L"ext", list, negate), true);
        }

        case SearchFilterType::Path: {
            // Everything 的 `path:` 不接受带盘符/反斜杠的绝对路径（实测 `path:X:\Program` 返回 0），
            // 因此按路径段拆开，全部作为 `path:` 词（超集）。
            const auto segments = splitPathSegments(pattern);
            if (segments.empty()) {
                outDropped.push_back(L"path(empty)");
                return {};
            }
            if (negate && segments.size() > 1) {
                outDropped.push_back(L"path(negated-multi):" + pattern);
                return {};
            }
            std::vector<std::wstring> tokens;
            for (const auto& seg : segments) {
                if (isUnsafeEverythingTerm(seg)) {
                    outDropped.push_back(L"path(unsafe):" + seg);
                    return {};
                }
                auto tok = makeFunctionToken(L"path", seg, false);
                if (tok.empty()) {
                    outDropped.push_back(L"path(empty-seg)");
                    return {};
                }
                tokens.push_back(std::move(tok));
            }
            if (negate) tokens.front().insert(tokens.front().begin(), L'!');
            outSelective = true;
            return tokens;
        }

        case SearchFilterType::Parent: {
            if (isUnsafeEverythingTerm(pattern)) {
                outDropped.push_back(L"parent(unsafe):" + pattern);
                return {};
            }
            return single(makeFunctionToken(L"parent", pattern, negate), true);
        }

        case SearchFilterType::Drive: {
            if (clause.driveLetter == 0) {
                outDropped.push_back(L"drive(empty)");
                return {};
            }
            std::wstring token;
            if (negate) token.push_back(L'!');
            token.push_back(static_cast<wchar_t>(std::towupper(clause.driveLetter)));
            token.push_back(L':');
            return single(std::move(token), true);
        }

        case SearchFilterType::Exact:
            if (isUnsafeEverythingTerm(pattern)) {
                outDropped.push_back(L"wfn(unsafe):" + pattern);
                return {};
            }
            return single(makeFunctionToken(L"wfn", pattern, negate), true);

        case SearchFilterType::WholeWord:
            if (isUnsafeEverythingTerm(pattern)) {
                outDropped.push_back(L"ww(unsafe):" + pattern);
                return {};
            }
            return single(makeFunctionToken(L"ww", pattern, negate), true);

        case SearchFilterType::StartsWith:
        case SearchFilterType::EndsWith: {
            if (isUnsafeEverythingTerm(pattern)) {
                outDropped.push_back(L"affix(unsafe):" + pattern);
                return {};
            }
            // Everything 的 startwith:/endwith: 不接受通配符（实测 `startwith:every*` 为 0），
            // 含通配符时退化为普通名称通配词。
            const wchar_t* fn = (clause.filterType == SearchFilterType::StartsWith) ? L"startwith" : L"endwith";
            if (clause.hasWildcard || termNeedsQuoting(pattern)) {
                std::wstring token;
                if (negate) token.push_back(L'!');
                if (termNeedsQuoting(pattern)) {
                    token.push_back(L'"');
                    token += pattern;
                    token.push_back(L'"');
                } else {
                    token += pattern;
                }
                return single(std::move(token), true);
            }
            return single(makeFunctionToken(fn, pattern, negate), true);
        }

        case SearchFilterType::Regex: {
            if (clause.regexInvalid || pattern.empty()) {
                outDropped.push_back(L"regex(invalid)");
                return {};
            }
            // 正则交给 Everything 时保留原始文本；引号与 `|` 在 regex: 函数内由 Everything 自行解析，
            // 保守起见含引号者丢弃。
            if (pattern.find(L'"') != std::wstring::npos) {
                outDropped.push_back(L"regex(quote)");
                return {};
            }
            return single(makeFunctionToken(L"regex", pattern, negate), true);
        }

        case SearchFilterType::CaseSensitive:
            if (isUnsafeEverythingTerm(pattern)) {
                outDropped.push_back(L"case(unsafe):" + pattern);
                return {};
            }
            return single(makeFunctionToken(L"case", pattern, negate), true);

        case SearchFilterType::PinyinOnly:
        case SearchFilterType::NoPinyin:
            // Everything 1.4 不支持拼音，整条丢弃（候选集内的拼音判定仍由本地复核完成）。
            outDropped.push_back(L"pinyin:" + pattern);
            return {};

        case SearchFilterType::Content:
            // `content:` 由 buildContentPlan 拆走，这里不该出现；保险起见丢弃。
            outDropped.push_back(L"content:" + pattern);
            return {};

        case SearchFilterType::Size:
            return single(makeSizeToken(clause, negate), true);

        case SearchFilterType::DateModified: {
            auto token = makeDateModifiedToken(clause, negate);
            if (token.empty()) {
                outDropped.push_back(L"dm(invalid)");
                return {};
            }
            return single(std::move(token), true);
        }

        case SearchFilterType::DateCreated:
            // Everything 1.4.1 没有 dc:（实测返回空负载），只能本地复核。
            outDropped.push_back(L"dc");
            return {};

        case SearchFilterType::Empty:
            // Tools3000 的 empty: = 空文件夹或 0 字节文件；Everything 的 `empty:` 与 `file:` 组合实测为 0，
            // 因此只取 `size:0`（0 字节文件），空文件夹由本地复核在候选窗口内补齐。
            return single(negate ? std::wstring(L"!size:0") : std::wstring(L"size:0"), true);

        case SearchFilterType::NameLength: {
            if (!isSafeNumericRange(pattern)) {
                outDropped.push_back(L"len(unsafe):" + pattern);
                return {};
            }
            return single(makeFunctionToken(L"len", pattern, negate), true);
        }

        case SearchFilterType::PathDepth: {
            if (!isSafeNumericRange(pattern)) {
                outDropped.push_back(L"depth(unsafe):" + pattern);
                return {};
            }
            return single(makeFunctionToken(L"depth", pattern, negate), true);
        }

        default:
            outDropped.push_back(L"unsupported-clause");
            return {};
    }
}

}  // namespace

bool isUnsafeEverythingTerm(std::wstring_view term) noexcept {
    return containsUnsafeChar(term);
}

bool termNeedsQuoting(std::wstring_view term) noexcept {
    for (const wchar_t ch : term) {
        if (std::iswspace(ch)) return true;
    }
    return false;
}

std::vector<TranslatedGroup> translateExpression(const SearchExpression& expr,
                                                 const SearchParseOptions& opts) {
    std::vector<TranslatedGroup> groups;

    const auto& orGroups = expr.getOrGroups();
    if (orGroups.empty()) {
        TranslatedGroup group;
        group.searchFlags = (opts.matchPath ? kSearchFlagMatchPath : 0u) |
                            (opts.caseSensitive ? kSearchFlagMatchCase : 0u);
        groups.push_back(std::move(group));
        return groups;
    }

    // `SearchExpression` 的语义是「组间 AND、组内子句 OR」（见 matchesSeparable / matchesWithLazyPath）：
    //   * 单子句组 → 直接翻译成 Everything 词，组间天然是 AND，可合并成**一条**查询；
    //   * 多子句组（OR）→ Everything 1.4 没有 OR，无法表达，整组丢弃交给本地复核。
    // 这样既避免“每个组一条查询”造成的候选爆炸，也让 `!term` 这类否定组能正确 AND 进同一条查询。
    TranslatedGroup merged;
    merged.searchFlags = (opts.matchPath ? kSearchFlagMatchPath : 0u) |
                         (opts.caseSensitive ? kSearchFlagMatchCase : 0u);

    std::vector<std::wstring> tokens;
    for (const auto& orGroup : orGroups) {
        if (orGroup.clauses.size() != 1) {
            merged.dropped.push_back(L"or-group(" + std::to_wstring(orGroup.clauses.size()) + L" clauses)");
            continue;
        }
        const std::vector<std::wstring> clauseTokens =
            translateClause(orGroup.clauses.front(), merged.dropped, merged.hasSelectiveTerm,
                            merged.searchFlags);
        for (const auto& tok : clauseTokens) {
            tokens.push_back(tok);
        }
    }
    merged.search = joinTokens(tokens);
    merged.fullyTranslated = merged.dropped.empty();
    groups.push_back(std::move(merged));
    return groups;
}

uint32_t translateSortType(ViewportSortField field, bool ascending) noexcept {
    const uint32_t base = ascending ? 0u : 1u;  // 每个字段的奇数值为降序
    switch (field) {
        case ViewportSortField::Name: return 1u + base;
        case ViewportSortField::Path: return 3u + base;
        case ViewportSortField::Size: return 5u + base;
        case ViewportSortField::Ext: return 7u + base;
        case ViewportSortField::Modified: return 13u + base;
        // 相关度 / 类型 / 属性 / 运行次数：Everything 无法服务端排序（相关度需本地排名）。
        // 创建时间(11/12) 与访问时间(15/16) 虽然有 sort_type，但 Everything 1.4 未在内存中索引这两个
        // 字段——实测 5000 条要 ~4 秒，翻页不可接受，因此同样退回本地窗口排序。
        case ViewportSortField::Relevance:
        case ViewportSortField::Type:
        case ViewportSortField::Attributes:
        case ViewportSortField::RunCount:
        case ViewportSortField::Created:
        case ViewportSortField::Accessed:
        default:
            return 0u;
    }
}

}  // namespace tools3000::service::everything
