#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SearchTextMatcher.h — 搜索应用与书签统一词边界匹配引擎（单一事实源 / 纯离线算法）
//
// 核心职责:
//   1. 统一 ASCII 大小写折叠、全角冒号（：）兼容前缀解析与标点紧缩归一化；
//   2. 统一英文驼峰/缩写边界（VisualStudioCode / VSCode / PowerShell7）与汉字拼音首字母分词；
//   3. 实现零堆分配、亚微秒级有序词边界前缀 DP 匹配（Ordered Token-Prefix Matching），
//      使 `vscode` -> `Visual Studio Code`、`devps` -> `Developer PowerShell`、
//      `wterm` -> `Windows Terminal`、`blbl` -> `哔哩哔哩` 等全自动泛化命中，无需硬编码词典。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SEARCH_SEARCHTEXTMATCHER_H
#define TOOLS3000_SEARCH_SEARCHTEXTMATCHER_H

#include "core/utils/WinUtils.h"

#include <windows.h>

#include <algorithm>
#include <array>
#include <cctype>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

namespace tools3000::search::text_match {

inline constexpr size_t kMaxBoundaryWords = 20;
inline constexpr size_t kMaxBoundaryQueryLen = 48;

inline std::string_view trimAsciiView(std::string_view sv) noexcept {
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) {
        sv.remove_prefix(1);
    }
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.back()))) {
        sv.remove_suffix(1);
    }
    return sv;
}

inline std::string toLowerAscii(std::string_view text) {
    std::string out(text);
    for (char& ch : out) {
        if (ch >= 'A' && ch <= 'Z') {
            ch = static_cast<char>(ch - 'A' + 'a');
        }
    }
    return out;
}

inline bool isPureAscii(std::string_view text) noexcept {
    for (unsigned char ch : text) {
        if (ch >= 0x80) return false;
    }
    return true;
}

inline std::string compactAlphaNumLower(std::string_view text) {
    std::string out;
    out.reserve(text.size());
    for (unsigned char ch : text) {
        if (ch >= 'A' && ch <= 'Z') {
            out.push_back(static_cast<char>(ch - 'A' + 'a'));
        } else if ((ch >= 'a' && ch <= 'z') || (ch >= '0' && ch <= '9') || ch >= 0x80) {
            out.push_back(static_cast<char>(ch));
        }
    }
    return out;
}

/// 判定字符串开头是否匹配 `<asciiPrefix>:` 或 `<asciiPrefix>：`（UTF-8 全角冒号），
/// 若命中则返回冒号后的字节偏移，否则返回 0。
inline size_t matchColonPrefixLength(std::string_view trimmed, std::string_view asciiPrefix) noexcept {
    if (trimmed.size() <= asciiPrefix.size()) return 0;
    for (size_t i = 0; i < asciiPrefix.size(); ++i) {
        const char a = (trimmed[i] >= 'A' && trimmed[i] <= 'Z')
            ? static_cast<char>(trimmed[i] - 'A' + 'a')
            : trimmed[i];
        const char b = (asciiPrefix[i] >= 'A' && asciiPrefix[i] <= 'Z')
            ? static_cast<char>(asciiPrefix[i] - 'A' + 'a')
            : asciiPrefix[i];
        if (a != b) return 0;
    }
    const size_t pos = asciiPrefix.size();
    if (trimmed[pos] == ':') {
        return pos + 1;
    }
    // UTF-8 全角冒号 U+FF1A = EF BC 9A
    if (pos + 3 <= trimmed.size() &&
        static_cast<unsigned char>(trimmed[pos]) == 0xEF &&
        static_cast<unsigned char>(trimmed[pos + 1]) == 0xBC &&
        static_cast<unsigned char>(trimmed[pos + 2]) == 0x9A) {
        return pos + 3;
    }
    return 0;
}

/// 汉字拼音首字母解析：优先查常见二级字/高频软件字覆写表，随后走 GBK 一级汉字区位边界表。
inline char hanziPinyinInitial(wchar_t wch) noexcept {
    if (wch < 0x4E00 || wch > 0x9FFF) {
        return '\0';
    }
    // 补充 GBK 二级汉字与常见品牌/软件名高频字（避免如 哔哩哔哩/迅雷/钉钉/掘金 等漏判）
    struct HanziOverride {
        wchar_t ch;
        char initial;
    };
    static constexpr std::array<HanziOverride, 26> kOverrides = {{
        {L'哔', 'b'}, {L'哩', 'l'}, {L'啰', 'l'}, {L'喵', 'm'}, {L'咔', 'k'},
        {L'哒', 'd'}, {L'咚', 'd'}, {L'呗', 'b'}, {L'兮', 'x'}, {L'沐', 'm'},
        {L'炫', 'x'}, {L'睿', 'r'}, {L'麒', 'q'}, {L'麟', 'l'}, {L'鲲', 'k'},
        {L'鹏', 'p'}, {L'鸿', 'h'}, {L'蒙', 'm'}, {L'讯', 'x'}, {L'钉', 'd'},
        {L'掘', 'j'}, {L'酷', 'k'}, {L'狗', 'g'}, {L'搜', 's'}, {L'夸', 'k'},
        {L'克', 'k'}
    }};
    for (const auto& item : kOverrides) {
        if (item.ch == wch) {
            return item.initial;
        }
    }

    char gbk[4] = {};
    BOOL usedDefault = FALSE;
    const int written = WideCharToMultiByte(
        936, 0, &wch, 1, gbk, static_cast<int>(sizeof(gbk)), nullptr, &usedDefault);
    if (written != 2 || usedDefault) {
        return '\0';
    }
    const uint16_t code = static_cast<uint16_t>(
        (static_cast<uint8_t>(gbk[0]) << 8) | static_cast<uint8_t>(gbk[1]));
    if (code < 0xB0A1 || code > 0xD7F9) {
        return '\0';
    }
    struct Boundary {
        uint16_t start;
        char letter;
    };
    static constexpr std::array<Boundary, 23> kBoundaries = {{
        {0xB0A1, 'a'}, {0xB0C5, 'b'}, {0xB2C1, 'c'}, {0xB4EE, 'd'},
        {0xB6EA, 'e'}, {0xB7A2, 'f'}, {0xB8C1, 'g'}, {0xB9FE, 'h'},
        {0xBBF7, 'j'}, {0xBFA6, 'k'}, {0xC0AC, 'l'}, {0xC2E8, 'm'},
        {0xC4C3, 'n'}, {0xC5B6, 'o'}, {0xC5BE, 'p'}, {0xC6DA, 'q'},
        {0xC8BB, 'r'}, {0xC8F6, 's'}, {0xCBFA, 't'}, {0xCDDA, 'w'},
        {0xCEF4, 'x'}, {0xD1B9, 'y'}, {0xD4D1, 'z'}
    }};
    for (size_t i = kBoundaries.size(); i > 0; --i) {
        if (code >= kBoundaries[i - 1].start) {
            return kBoundaries[i - 1].letter;
        }
    }
    return '\0';
}

/// 将任意 UTF-8 名称按空格/标点、英文驼峰边界（VisualStudioCode / VSCode / PowerShell7）
/// 与汉字单字拼音首字母拆分为有序小写 ASCII 词元列表。
inline std::vector<std::string> extractBoundaryWordsLower(std::string_view utf8Name) {
    std::vector<std::string> words;
    if (utf8Name.empty()) {
        return words;
    }
    const std::wstring wide = tools3000::core::WinUtils::utf8ToWstring(std::string(utf8Name));
    words.reserve(8);

    std::string cur;
    auto flushCur = [&]() {
        if (!cur.empty() && words.size() < kMaxBoundaryWords) {
            words.push_back(std::move(cur));
        }
        cur.clear();
    };

    auto isUpper = [](wchar_t c) noexcept { return c >= L'A' && c <= L'Z'; };
    auto isLower = [](wchar_t c) noexcept { return c >= L'a' && c <= L'z'; };
    auto isDigit = [](wchar_t c) noexcept { return c >= L'0' && c <= L'9'; };

    for (size_t i = 0; i < wide.size() && words.size() < kMaxBoundaryWords; ++i) {
        const wchar_t ch = wide[i];
        if (isUpper(ch)) {
            const wchar_t prev = (i > 0) ? wide[i - 1] : L'\0';
            const wchar_t next = (i + 1 < wide.size()) ? wide[i + 1] : L'\0';
            // 驼峰切分：lower->UPPER (VisualStudio) 或 acronym->Word (VSCode / MSWord) 或 digit->UPPER
            if (!cur.empty() &&
                (isLower(prev) || isDigit(prev) || (isUpper(prev) && isLower(next)))) {
                flushCur();
            }
            cur.push_back(static_cast<char>(ch - L'A' + L'a'));
        } else if (isLower(ch)) {
            const wchar_t prev = (i > 0) ? wide[i - 1] : L'\0';
            if (!cur.empty() && isDigit(prev)) {
                flushCur();
            }
            cur.push_back(static_cast<char>(ch));
        } else if (isDigit(ch)) {
            const wchar_t prev = (i > 0) ? wide[i - 1] : L'\0';
            if (!cur.empty() && (isUpper(prev) || isLower(prev))) {
                flushCur();
            }
            cur.push_back(static_cast<char>(ch));
        } else if (ch >= 0x4E00 && ch <= 0x9FFF) {
            flushCur();
            const char py = hanziPinyinInitial(ch);
            if (py != '\0' && words.size() < kMaxBoundaryWords) {
                words.emplace_back(1, py);
            }
        } else {
            flushCur();
        }
    }
    flushCur();
    return words;
}

/// 由词边界列表直接派生统一首字母缩写（Visual Studio Code -> "vsc"，微信 -> "wx"，哔哩哔哩 -> "blbl"）
inline std::string buildInitialsAcronymFromWords(const std::vector<std::string>& words) {
    std::string out;
    out.reserve(words.size());
    for (const auto& w : words) {
        if (!w.empty()) {
            out.push_back(w.front());
        }
    }
    return out;
}

inline std::string buildInitialsAcronym(std::string_view utf8Name) {
    return buildInitialsAcronymFromWords(extractBoundaryWordsLower(utf8Name));
}

struct WordBoundaryMatch {
    bool matched = false;
    bool fromFirstWord = false;   // 从第 0 词起匹配
    bool contiguous = false;      // 命中词序列严格连续（无跳词）
    bool coversAllWords = false;  // 从第 0 词覆盖到最后一词
    bool fullLastWord = false;    // 最后一段恰好完整匹配整个目标词
    uint8_t matchedWords = 0;     // 命中的词数
    uint8_t skippedWords = 0;     // 中间跳过的词数
};

/// 有序词边界前缀匹配（Ordered Token-Prefix DP）：
/// 判定小写无空格 ASCII 查询串 `compactAsciiQuery` 能否切分为若干非空段，
/// 按严格递增顺序分别作为 `words` 中对应词的前缀。
/// 典型命中：
///   - ["visual", "studio", "code"] + "vscode"  -> v + s + code (连续覆盖全词，末词全匹配)
///   - ["visual", "studio", "code"] + "vstudio" -> v + studio (首词起连续)
///   - ["developer", "power", "shell"] + "devps" -> dev + p + s (连续覆盖全词)
///   - ["windows", "terminal"] + "wterm"        -> w + term (连续覆盖全词)
///   - ["b", "l", "b", "l"] + "blbl"            -> b + l + b + l (汉字拼音首字母连续全词)
inline WordBoundaryMatch matchWordBoundaryPrefix(
    const std::vector<std::string>& words,
    std::string_view compactAsciiQuery) noexcept {
    WordBoundaryMatch best{};
    const size_t W = (std::min)(words.size(), kMaxBoundaryWords);
    const size_t Q = compactAsciiQuery.size();
    if (W == 0 || Q < 2 || Q > kMaxBoundaryQueryLen || !isPureAscii(compactAsciiQuery)) {
        return best;
    }

    struct Cell {
        bool ok = false;
        bool fromFirst = false;
        bool fullLast = false;
        uint8_t skipped = 255;
        uint8_t matched = 0;
        uint8_t lastWordIdx = 255;
    };

    auto isBetter = [](const Cell& cand, const Cell& cur) noexcept -> bool {
        if (!cur.ok) return true;
        const bool candContig = (cand.skipped == 0);
        const bool curContig = (cur.skipped == 0);
        if (candContig != curContig) return candContig;
        if (cand.fromFirst != cur.fromFirst) return cand.fromFirst;
        if (cand.skipped != cur.skipped) return cand.skipped < cur.skipped;
        if (cand.fullLast != cur.fullLast) return cand.fullLast;
        if (cand.matched != cur.matched) return cand.matched < cur.matched;
        return cand.lastWordIdx < cur.lastWordIdx;
    };

    // dp[q] 表示消费了 query[0..q-1] 时的最优状态（按 word 顺序滚动更新，避免同词复用）
    std::array<Cell, kMaxBoundaryQueryLen + 1> dp{};
    std::array<Cell, kMaxBoundaryQueryLen + 1> nextDp{};

    for (size_t wi = 0; wi < W; ++wi) {
        const std::string& word = words[wi];
        if (word.empty()) continue;

        nextDp = dp;

        // 1. 以当前词 wi 作为起点消费 query[0..len-1]
        {
            size_t lcp = 0;
            const size_t maxL = (std::min)(word.size(), Q);
            while (lcp < maxL && word[lcp] == compactAsciiQuery[lcp]) {
                ++lcp;
            }
            for (size_t len = 1; len <= lcp; ++len) {
                Cell cand;
                cand.ok = true;
                cand.fromFirst = (wi == 0);
                cand.fullLast = (len == word.size());
                cand.skipped = 0;
                cand.matched = 1;
                cand.lastWordIdx = static_cast<uint8_t>(wi);
                if (isBetter(cand, nextDp[len])) {
                    nextDp[len] = cand;
                }
            }
        }

        // 2. 在已有前缀状态 dp[q] 基础上，用当前词 wi 续接消费 query[q..q+len-1]
        for (size_t q = 1; q < Q; ++q) {
            const Cell& prev = dp[q];
            if (!prev.ok) continue;

            const uint8_t gap = static_cast<uint8_t>(wi - prev.lastWordIdx - 1);
            const uint8_t totalSkipped = static_cast<uint8_t>(
                (std::min<int>)(250, static_cast<int>(prev.skipped) + static_cast<int>(gap)));
            // 防噪音护栏：2 字符短查严禁跳词；长查最多允许跳过 2 个词
            if ((Q <= 2 && totalSkipped > 0) || totalSkipped > 2) {
                continue;
            }

            size_t lcp = 0;
            const size_t maxL = (std::min)(word.size(), Q - q);
            while (lcp < maxL && word[lcp] == compactAsciiQuery[q + lcp]) {
                ++lcp;
            }
            for (size_t len = 1; len <= lcp; ++len) {
                Cell cand;
                cand.ok = true;
                cand.fromFirst = prev.fromFirst;
                cand.fullLast = (len == word.size());
                cand.skipped = totalSkipped;
                cand.matched = static_cast<uint8_t>(prev.matched + 1);
                cand.lastWordIdx = static_cast<uint8_t>(wi);
                if (isBetter(cand, nextDp[q + len])) {
                    nextDp[q + len] = cand;
                }
            }
        }

        dp = nextDp;
    }

    const Cell& fin = dp[Q];
    if (!fin.ok) {
        return best;
    }
    best.matched = true;
    best.fromFirstWord = fin.fromFirst;
    best.contiguous = (fin.skipped == 0);
    best.coversAllWords = (fin.fromFirst && fin.skipped == 0 && fin.matched == static_cast<uint8_t>(W));
    best.fullLastWord = fin.fullLast;
    best.matchedWords = fin.matched;
    best.skippedWords = fin.skipped;
    return best;
}

/// 将词边界匹配结果映射为标准评分（用于应用名主匹配与书签标题匹配）
inline int scoreWordBoundaryMatch(const WordBoundaryMatch& m) noexcept {
    if (!m.matched) return 0;
    if (m.coversAllWords && m.fullLastWord) return 935;  // 如 vscode -> Visual Studio Code
    if (m.coversAllWords) return 910;                    // 如 vsco -> Visual Studio Code
    if (m.fromFirstWord && m.contiguous && m.fullLastWord) return 900; // 如 vstudio -> Visual Studio Code
    if (m.fromFirstWord && m.contiguous) return 875;     // 如 devp -> Developer PowerShell
    if (m.contiguous && m.fullLastWord) return 855;      // 如 vscode -> Microsoft Visual Studio Code / code -> Visual Studio Code
    if (m.contiguous) return 820;                        // 如 stud -> Visual Studio Code
    if (m.fromFirstWord && m.skippedWords == 1) return 760;
    if (m.skippedWords <= 1) return 720;
    return 680;
}

}  // namespace tools3000::search::text_match

#endif  // TOOLS3000_SEARCH_SEARCHTEXTMATCHER_H
