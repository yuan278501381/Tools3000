#pragma once
// -----------------------------------------------------------------------------
// TextExpanderMatcher.h -- 纯标准 C++20 滑动窗口触发词匹配与动态宏展开引擎
//
// 设计原则:
//   1. 零 Win32 API 依赖，100% 跨平台可单测（支持 x64 / ARM64）。
//   2. 最长触发词优先匹配（Longest Match First），支持 Immediate 与 Delimiter 双模式。
//   3. 面向 8 国语言生态原生支持全角/半角智能等价（含中日韩同键位标点映射）、
//      拉丁扩展/西里尔字母大小写折叠与多语种词首边界防误触，以及边界键保留策略。
//   4. 单遍扫描全量动态宏、原子日期片段（{{year}}/{{month}}/{{day}}/{{quarter}}/{{week}} 等）、
//      相对日期偏移与内置格式函数（{{date:FORMAT}} / {{date±Nd:FORMAT}} / {{upper:clipboard}} / {{lower:clipboard}}），
//      彻底免疫剪贴板内容递归宏展开漏洞，精准计算 UTF-16 退格与 {{cursor}} 左移步数。
// -----------------------------------------------------------------------------

#ifndef TOOLS3000_TEXT_EXPANDER_MATCHER_H
#define TOOLS3000_TEXT_EXPANDER_MATCHER_H

#include "text_expander/TextExpanderTypes.h"

#include <algorithm>
#include <array>
#include <cstdint>
#include <cstdio>
#include <ctime>
#include <cwchar>
#include <functional>
#include <iterator>
#include <optional>
#include <regex>
#include <string>
#include <string_view>
#include <utility>
#include <vector>

namespace tools3000::text_expander {

/// 平台无关本地日期时间快照（便于单元测试注入确定性时间）
struct LocalDateTime {
    int year = 2026;
    int month = 1;
    int day = 1;
    int hour = 0;
    int minute = 0;
    int second = 0;
    int weekday = -1;       // 0=周日 .. 6=周六；若 < 0 则按公历年月日自动精确推导
    int64_t unixSeconds = 0; // 若 == 0 则按年月日时分秒自动推导 UTC 等效秒数
};

/// 丰富的动态宏展开上下文（支持 8 语种星期、系统用户名、UUID 生成器及通配/正则捕获组注入）
struct TemplateExpansionContext {
    LocalDateTime now{};
    std::wstring_view clipboardText{};
    std::wstring_view userName{};
    std::string_view localeCode{"en"};
    std::function<std::wstring()> uuidGenerator{};
    size_t maxClipboardChars = 4096;
    std::wstring_view matchedText{};
    std::vector<std::wstring> captures{};
};

/// 模板动态展开结果
struct ExpandedOutput {
    std::wstring text;
    size_t moveLeftSteps = 0;
};

/// 规则触发命中结果
struct MatchResult {
    TextExpanderRule rule;
    size_t eraseCount = 0;            // 需发送的 VK_BACK 次数（Immediate=命中步数; Delimiter=命中步数+1）
    wchar_t delimiterChar = L'\0';    // Delimiter 模式下触发的边界字符
    bool triggeredByDelimiter = false;
    std::wstring matchedText;         // 实际命中的完整触发串（如 L"date-7"）
    size_t matchedCharCount = 0;      // 精确 UTF-16 字符数（如 date-7 为 6，date-30 为 7）
    std::vector<std::wstring> captures; // 通配符 */? 或正则括号捕获组（如 captures[0] = L"7"）
};

namespace detail {

inline bool isHighSurrogate(wchar_t ch) noexcept {
    const uint16_t u = static_cast<uint16_t>(ch);
    return u >= 0xD800u && u <= 0xDBFFu;
}

inline bool isLowSurrogate(wchar_t ch) noexcept {
    const uint16_t u = static_cast<uint16_t>(ch);
    return u >= 0xDC00u && u <= 0xDFFFu;
}

/// 全角字符与中日韩输入法同键位标点 -> 标准半角 ASCII 等价归一化
inline wchar_t foldHalfwidthWide(wchar_t ch) noexcept {
    const uint16_t u = static_cast<uint16_t>(ch);
    // 全角 ASCII 符号、数字、大小写字母区 (U+FF01 '！' .. U+FF5E '～')
    if (u >= 0xFF01u && u <= 0xFF5Eu) {
        return static_cast<wchar_t>(u - 0xFEE0u);
    }
    // 全角空格 (U+3000)
    if (u == 0x3000u) {
        return L' ';
    }
    // 中日韩输入法中文标点模式常见非 FFxx 同键位映射
    switch (u) {
        case 0x3001u: return L'\\'; // 、 -> \ (或顿号)
        case 0x3002u: return L'.';  // 。 -> .
        case 0x300Au: return L'<';  // 《 -> <
        case 0x300Bu: return L'>';  // 》 -> >
        case 0x3010u: return L'[';  // 【 -> [
        case 0x3011u: return L']';  // 】 -> ]
        case 0x300Cu:               // 「
        case 0x300Du:               // 」
        case 0x201Cu:               // “
        case 0x201Du: return L'"';  // ” -> "
        case 0x2018u:               // ‘
        case 0x2019u: return L'\''; // ’ -> '
        case 0xFFE5u: return L'$';  // ￥ -> $
        case 0x2014u: return L'-';  // — -> -
        case 0x2026u: return L'.';  // … -> .
        case 0x00B7u: return L'`';  // · -> `
        default: return ch;
    }
}

/// 覆盖 8 国语言（拉丁、西欧重音拉丁补充、俄语西里尔字母）的无区域依赖小写折叠
inline wchar_t foldCaseUnicodeWide(wchar_t ch) noexcept {
    const uint16_t u = static_cast<uint16_t>(ch);
    if (u >= L'A' && u <= L'Z') {
        return static_cast<wchar_t>(u - L'A' + L'a');
    }
    // 拉丁补充大写重音字母 (À..Ö, Ø..Þ — 覆盖 es / pt-BR / fr / de)
    if ((u >= 0x00C0u && u <= 0x00D6u) || (u >= 0x00D8u && u <= 0x00DEu)) {
        return static_cast<wchar_t>(u + 0x0020u);
    }
    // 俄语西里尔大写字母 (А..Я -> а..я, Ё -> ё)
    if (u >= 0x0410u && u <= 0x042Fu) {
        return static_cast<wchar_t>(u + 0x0020u);
    }
    if (u == 0x0401u) {
        return static_cast<wchar_t>(0x0451u);
    }
    return ch;
}

/// 覆盖拉丁/西欧重音拉丁补充/俄语西里尔字母的无区域依赖大写折叠
inline wchar_t foldUpperUnicodeWide(wchar_t ch) noexcept {
    const uint16_t u = static_cast<uint16_t>(ch);
    if (u >= L'a' && u <= L'z') {
        return static_cast<wchar_t>(u - L'a' + L'A');
    }
    // 拉丁补充小写重音字母 (à..ö, ø..þ -> À..Ö, Ø..Þ)
    if ((u >= 0x00E0u && u <= 0x00F6u) || (u >= 0x00F8u && u <= 0x00FEu)) {
        return static_cast<wchar_t>(u - 0x0020u);
    }
    // 俄语西里尔小写字母 (а..я -> А..Я, ё -> Ё)
    if (u >= 0x0430u && u <= 0x044Fu) {
        return static_cast<wchar_t>(u - 0x0020u);
    }
    if (u == 0x0451u) {
        return static_cast<wchar_t>(0x0401u);
    }
    return ch;
}

inline std::wstring toUpperUnicodeWide(std::wstring_view input) {
    std::wstring out;
    out.reserve(input.size());
    for (wchar_t ch : input) {
        out.push_back(foldUpperUnicodeWide(ch));
    }
    return out;
}

inline std::wstring toLowerUnicodeWide(std::wstring_view input) {
    std::wstring out;
    out.reserve(input.size());
    for (wchar_t ch : input) {
        out.push_back(foldCaseUnicodeWide(ch));
    }
    return out;
}

inline wchar_t toLowerAsciiWide(wchar_t ch) noexcept {
    return foldCaseUnicodeWide(ch);
}

inline wchar_t normalizeRuleChar(wchar_t ch, bool caseSensitive, bool fullwidthSensitive) noexcept {
    if (!fullwidthSensitive) {
        ch = foldHalfwidthWide(ch);
    }
    if (!caseSensitive) {
        ch = foldCaseUnicodeWide(ch);
    }
    return ch;
}

inline std::wstring normalizeRuleString(
    std::wstring_view input,
    bool caseSensitive,
    bool fullwidthSensitive) {
    std::wstring out;
    out.reserve(input.size());
    for (wchar_t ch : input) {
        out.push_back(normalizeRuleChar(ch, caseSensitive, fullwidthSensitive));
    }
    return out;
}

inline std::wstring toLowerWide(std::wstring_view input) {
    return normalizeRuleString(input, /*caseSensitive=*/false, /*fullwidthSensitive=*/true);
}

/// 多语种单词字符判定（覆盖英/西/葡拉丁字母数字、俄语西里尔字母及韩文音节，用于 Delimiter 词首边界保护）
inline bool isWordCharWide(wchar_t ch) noexcept {
    const wchar_t hw = foldHalfwidthWide(ch);
    const uint16_t u = static_cast<uint16_t>(hw);
    if ((u >= L'0' && u <= L'9') ||
        (u >= L'A' && u <= L'Z') ||
        (u >= L'a' && u <= L'z') ||
        u == L'_') {
        return true;
    }
    // Латинский拡張 / 西欧葡语重音字母
    if ((u >= 0x00C0u && u <= 0x024Fu && u != 0x00D7u && u != 0x00F7u)) {
        return true;
    }
    // 西里尔字母 (俄语)
    if (u >= 0x0400u && u <= 0x04FFu) {
        return true;
    }
    // 韩文谚文音节与字母 (ko) — 韩语按空格分词，需词边界防误触
    if ((u >= 0xAC00u && u <= 0xD7A3u) || (u >= 0x3131u && u <= 0x318Eu)) {
        return true;
    }
    return false;
}

inline bool isDelimiterWide(wchar_t ch) noexcept {
    return ch == L' ' || ch == L'\t' || ch == L'\r' || ch == L'\n' || ch == 0x3000;
}

inline wchar_t canonicalDelimiterChar(wchar_t ch) noexcept {
    if (ch == L'\r') return L'\n';
    return ch;
}

/// 纯标准 RFC 3629 UTF-8 -> UTF-16
inline std::wstring utf8ToUtf16(std::string_view utf8) {
    std::wstring out;
    out.reserve(utf8.size());
    size_t i = 0;
    const size_t n = utf8.size();
    while (i < n) {
        const uint8_t b0 = static_cast<uint8_t>(utf8[i]);
        uint32_t cp = 0xFFFDu;
        if (b0 < 0x80u) {
            cp = b0;
            ++i;
        } else if ((b0 & 0xE0u) == 0xC0u && i + 1 < n) {
            const uint8_t b1 = static_cast<uint8_t>(utf8[i + 1]);
            if ((b1 & 0xC0u) == 0x80u) {
                const uint32_t cand = ((b0 & 0x1Fu) << 6) | (b1 & 0x3Fu);
                if (cand >= 0x80u) cp = cand;
                i += 2;
            } else {
                ++i;
            }
        } else if ((b0 & 0xF0u) == 0xE0u && i + 2 < n) {
            const uint8_t b1 = static_cast<uint8_t>(utf8[i + 1]);
            const uint8_t b2 = static_cast<uint8_t>(utf8[i + 2]);
            if ((b1 & 0xC0u) == 0x80u && (b2 & 0xC0u) == 0x80u) {
                const uint32_t cand =
                    ((b0 & 0x0Fu) << 12) | ((b1 & 0x3Fu) << 6) | (b2 & 0x3Fu);
                if (cand >= 0x800u && !(cand >= 0xD800u && cand <= 0xDFFFu)) {
                    cp = cand;
                }
                i += 3;
            } else {
                ++i;
            }
        } else if ((b0 & 0xF8u) == 0xF0u && i + 3 < n) {
            const uint8_t b1 = static_cast<uint8_t>(utf8[i + 1]);
            const uint8_t b2 = static_cast<uint8_t>(utf8[i + 2]);
            const uint8_t b3 = static_cast<uint8_t>(utf8[i + 3]);
            if ((b1 & 0xC0u) == 0x80u && (b2 & 0xC0u) == 0x80u && (b3 & 0xC0u) == 0x80u) {
                const uint32_t cand =
                    ((b0 & 0x07u) << 18) | ((b1 & 0x3Fu) << 12) |
                    ((b2 & 0x3Fu) << 6) | (b3 & 0x3Fu);
                if (cand >= 0x10000u && cand <= 0x10FFFFu) {
                    cp = cand;
                }
                i += 4;
            } else {
                ++i;
            }
        } else {
            ++i;
        }

        if (cp <= 0xFFFFu) {
            out.push_back(static_cast<wchar_t>(cp));
        } else {
            const uint32_t v = cp - 0x10000u;
            out.push_back(static_cast<wchar_t>(0xD800u + (v >> 10)));
            out.push_back(static_cast<wchar_t>(0xDC00u + (v & 0x3FFu)));
        }
    }
    return out;
}

/// 纯标准 RFC 3629 UTF-16 -> UTF-8
inline std::string utf16ToUtf8(std::wstring_view utf16) {
    std::string out;
    out.reserve(utf16.size());
    size_t i = 0;
    const size_t n = utf16.size();
    while (i < n) {
        uint32_t cp = static_cast<uint16_t>(utf16[i]);
        if (isHighSurrogate(utf16[i]) && i + 1 < n && isLowSurrogate(utf16[i + 1])) {
            const uint32_t hi = static_cast<uint16_t>(utf16[i]) - 0xD800u;
            const uint32_t lo = static_cast<uint16_t>(utf16[i + 1]) - 0xDC00u;
            cp = 0x10000u + ((hi << 10) | lo);
            i += 2;
        } else if (isHighSurrogate(utf16[i]) || isLowSurrogate(utf16[i])) {
            cp = 0xFFFDu;
            ++i;
        } else {
            ++i;
        }

        if (cp < 0x80u) {
            out.push_back(static_cast<char>(cp));
        } else if (cp < 0x800u) {
            out.push_back(static_cast<char>(0xC0u | (cp >> 6)));
            out.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
        } else if (cp < 0x10000u) {
            out.push_back(static_cast<char>(0xE0u | (cp >> 12)));
            out.push_back(static_cast<char>(0x80u | ((cp >> 6) & 0x3Fu)));
            out.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
        } else {
            out.push_back(static_cast<char>(0xF0u | (cp >> 18)));
            out.push_back(static_cast<char>(0x80u | ((cp >> 12) & 0x3Fu)));
            out.push_back(static_cast<char>(0x80u | ((cp >> 6) & 0x3Fu)));
            out.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
        }
    }
    return out;
}

/// 统计编辑器光标移动 / 退格逻辑步数（\r\n 计 1 步，代理对计 1 步，其余单 UTF-16 码元计 1 步）
inline size_t countEditorSteps(std::wstring_view text) noexcept {
    size_t steps = 0;
    size_t i = 0;
    const size_t n = text.size();
    while (i < n) {
        if (text[i] == L'\r' && i + 1 < n && text[i + 1] == L'\n') {
            ++steps;
            i += 2;
        } else if (isHighSurrogate(text[i]) && i + 1 < n && isLowSurrogate(text[i + 1])) {
            ++steps;
            i += 2;
        } else {
            ++steps;
            ++i;
        }
    }
    return steps;
}

/// 在不劈断 UTF-16 代理对的前提下按上限截断宽字符串
inline std::wstring_view truncateSafeUtf16(std::wstring_view text, size_t maxUnits) noexcept {
    if (text.size() <= maxUnits) return text;
    if (maxUnits == 0) return {};
    size_t cut = maxUnits;
    if (isHighSurrogate(text[cut - 1])) {
        --cut;
    }
    return text.substr(0, cut);
}

inline std::wstring_view trimWhitespaceWide(std::wstring_view sv) noexcept {
    auto isWs = [](wchar_t c) noexcept {
        return c == L' ' || c == L'\t' || c == L'\r' || c == L'\n' || c == 0x3000;
    };
    while (!sv.empty() && isWs(sv.front())) sv.remove_prefix(1);
    while (!sv.empty() && isWs(sv.back())) sv.remove_suffix(1);
    return sv;
}

// Howard Hinnant 公历与纪元天数无溢出双向转换（支持任意跨月/跨年/闰年偏移）
constexpr int64_t daysFromCivil(int y, int m, int d) noexcept {
    y -= (m <= 2) ? 1 : 0;
    const int64_t era = (y >= 0 ? y : y - 399) / 400;
    const unsigned yoe = static_cast<unsigned>(y - era * 400);
    const unsigned doy = (153u * static_cast<unsigned>(m + (m > 2 ? -3 : 9)) + 2u) / 5u + static_cast<unsigned>(d) - 1u;
    const unsigned doe = yoe * 365u + yoe / 4u - yoe / 100u + doy;
    return era * 146097 + static_cast<int64_t>(doe) - 719468;
}

constexpr void civilFromDays(int64_t z, int& outY, int& outM, int& outD) noexcept {
    z += 719468;
    const int64_t era = (z >= 0 ? z : z - 146096) / 146097;
    const unsigned doe = static_cast<unsigned>(z - era * 146097);
    const unsigned yoe = (doe - doe / 1460u + doe / 36524u - doe / 146096u) / 365u;
    int y = static_cast<int>(yoe) + static_cast<int>(era * 400);
    const unsigned doy = doe - (365u * yoe + yoe / 4u - yoe / 100u);
    const unsigned mp = (5u * doy + 2u) / 153u;
    const unsigned d = doy - (153u * mp + 2u) / 5u + 1u;
    const unsigned m = mp < 10u ? mp + 3u : mp - 9u;
    if (m <= 2u) ++y;
    outY = y;
    outM = static_cast<int>(m);
    outD = static_cast<int>(d);
}

constexpr int computeWeekday(int y, int m, int d) noexcept {
    const int64_t z = daysFromCivil(y, m, d);
    // 1970-01-01 (z=0) 为星期四 (4)
    const int64_t w = (z + 4) % 7;
    return static_cast<int>(w < 0 ? w + 7 : w);
}

constexpr int computeQuarter(int month) noexcept {
    const int clamped = (month < 1) ? 1 : ((month > 12) ? 12 : month);
    return ((clamped - 1) / 3) + 1;
}

/// 纯数学 ISO 8601 周数计算（周一为周首，含当年首个周四的周为 W01，恒定返回 1..53）
constexpr int computeIsoWeekNumber(int y, int m, int d) noexcept {
    const int w = computeWeekday(y, m, d);
    const int isoDow = (w == 0) ? 7 : w;
    const int64_t thursdayDays = daysFromCivil(y, m, d) + static_cast<int64_t>(4 - isoDow);
    int isoYear = y;
    int isoMonth = 1;
    int isoDay = 1;
    civilFromDays(thursdayDays, isoYear, isoMonth, isoDay);
    const int64_t jan1Days = daysFromCivil(isoYear, 1, 1);
    return static_cast<int>((thursdayDays - jan1Days) / 7) + 1;
}

inline LocalDateTime shiftDateByDays(const LocalDateTime& base, int deltaDays) noexcept {
    LocalDateTime shifted = base;
    const int64_t targetDays = daysFromCivil(base.year, base.month, base.day) + deltaDays;
    civilFromDays(targetDays, shifted.year, shifted.month, shifted.day);
    shifted.weekday = computeWeekday(shifted.year, shifted.month, shifted.day);
    return shifted;
}

inline std::wstring formatDate(const LocalDateTime& dt) {
    wchar_t buf[32]{};
    std::swprintf(buf, std::size(buf), L"%04d-%02d-%02d", dt.year, dt.month, dt.day);
    return std::wstring(buf);
}

inline std::wstring formatDateCompact(const LocalDateTime& dt) {
    wchar_t buf[32]{};
    std::swprintf(buf, std::size(buf), L"%04d%02d%02d", dt.year, dt.month, dt.day);
    return std::wstring(buf);
}

inline std::wstring formatDateSlash(const LocalDateTime& dt) {
    wchar_t buf[32]{};
    std::swprintf(buf, std::size(buf), L"%04d/%02d/%02d", dt.year, dt.month, dt.day);
    return std::wstring(buf);
}

inline std::wstring formatTime(const LocalDateTime& dt) {
    wchar_t buf[32]{};
    std::swprintf(buf, std::size(buf), L"%02d:%02d", dt.hour, dt.minute);
    return std::wstring(buf);
}

inline std::wstring formatTimeSec(const LocalDateTime& dt) {
    wchar_t buf[32]{};
    std::swprintf(buf, std::size(buf), L"%02d:%02d:%02d", dt.hour, dt.minute, dt.second);
    return std::wstring(buf);
}

inline std::wstring formatDateTime(const LocalDateTime& dt) {
    wchar_t buf[48]{};
    std::swprintf(
        buf,
        std::size(buf),
        L"%04d-%02d-%02d %02d:%02d",
        dt.year,
        dt.month,
        dt.day,
        dt.hour,
        dt.minute);
    return std::wstring(buf);
}

inline std::wstring formatIntPadded(int value, const wchar_t* fmt) {
    wchar_t buf[32]{};
    std::swprintf(buf, std::size(buf), fmt, value);
    return std::wstring(buf);
}

inline int yearTwoDigits(int year) noexcept {
    return ((year % 100) + 100) % 100;
}

inline std::wstring formatQuarter(const LocalDateTime& dt) {
    return formatIntPadded(computeQuarter(dt.month), L"Q%d");
}

inline std::wstring formatIsoWeek(const LocalDateTime& dt) {
    return formatIntPadded(computeIsoWeekNumber(dt.year, dt.month, dt.day), L"W%02d");
}

/// 单遍日期格式化引擎：支持 YYYY/YY/MM/M/DD/D/HH/H/mm/m/ss/s/Q，零二次展开、零外部依赖
inline std::wstring formatDateByPattern(const LocalDateTime& dt, std::wstring_view pattern) {
    std::wstring out;
    out.reserve(pattern.size() + 16);
    const size_t len = pattern.size();
    size_t i = 0;
    while (i < len) {
        const std::wstring_view rest = pattern.substr(i);
        if (rest.starts_with(L"YYYY")) {
            out += formatIntPadded(dt.year, L"%04d");
            i += 4;
        } else if (rest.starts_with(L"YY")) {
            out += formatIntPadded(yearTwoDigits(dt.year), L"%02d");
            i += 2;
        } else if (rest.starts_with(L"MM")) {
            out += formatIntPadded(dt.month, L"%02d");
            i += 2;
        } else if (rest.front() == L'M') {
            out += formatIntPadded(dt.month, L"%d");
            ++i;
        } else if (rest.starts_with(L"DD")) {
            out += formatIntPadded(dt.day, L"%02d");
            i += 2;
        } else if (rest.front() == L'D') {
            out += formatIntPadded(dt.day, L"%d");
            ++i;
        } else if (rest.starts_with(L"HH")) {
            out += formatIntPadded(dt.hour, L"%02d");
            i += 2;
        } else if (rest.front() == L'H') {
            out += formatIntPadded(dt.hour, L"%d");
            ++i;
        } else if (rest.starts_with(L"mm")) {
            out += formatIntPadded(dt.minute, L"%02d");
            i += 2;
        } else if (rest.front() == L'm') {
            out += formatIntPadded(dt.minute, L"%d");
            ++i;
        } else if (rest.starts_with(L"ss")) {
            out += formatIntPadded(dt.second, L"%02d");
            i += 2;
        } else if (rest.front() == L's') {
            out += formatIntPadded(dt.second, L"%d");
            ++i;
        } else if (rest.front() == L'Q') {
            out += formatIntPadded(computeQuarter(dt.month), L"%d");
            ++i;
        } else {
            out.push_back(pattern[i]);
            ++i;
        }
    }
    return out;
}

/// 8 国语言本地化星期名映射 (0=周日 .. 6=周六)
inline std::wstring formatLocalizedWeekday(const LocalDateTime& dt, std::string_view localeCode) {
    const int w = (dt.weekday >= 0 && dt.weekday <= 6)
        ? dt.weekday
        : computeWeekday(dt.year, dt.month, dt.day);
    const std::string loc = toLowerAscii(localeCode);

    static constexpr std::array<const wchar_t*, 7> kZhCn = {
        L"\u661F\u671F\u65E5", L"\u661F\u671F\u4E00", L"\u661F\u671F\u4E8C",
        L"\u661F\u671F\u4E09", L"\u661F\u671F\u56DB", L"\u661F\u671F\u4E94", L"\u661F\u671F\u516D"};
    static constexpr std::array<const wchar_t*, 7> kZhTw = {
        L"\u9031\u65E5", L"\u9031\u4E00", L"\u9031\u4E8C",
        L"\u9031\u4E09", L"\u9031\u56DB", L"\u9031\u4E94", L"\u9031\u516D"};
    static constexpr std::array<const wchar_t*, 7> kJa = {
        L"\u65E5\u66DC\u65E5", L"\u6708\u66DC\u65E5", L"\u706B\u66DC\u65E5",
        L"\u6C34\u66DC\u65E5", L"\u6728\u66DC\u65E5", L"\u91D1\u66DC\u65E5", L"\u571F\u66DC\u65E5"};
    static constexpr std::array<const wchar_t*, 7> kKo = {
        L"\uC77C\uC694\uC77C", L"\uC6D4\uC694\uC77C", L"\uD654\uC694\uC77C",
        L"\uC218\uC694\uC77C", L"\uBAA9\uC694\uC77C", L"\uAE08\uC694\uC77C", L"\uD1A0\uC694\uC77C"};
    static constexpr std::array<const wchar_t*, 7> kRu = {
        L"\u0432\u043E\u0441\u043A\u0440\u0435\u0441\u0435\u043D\u044C\u0435",
        L"\u043F\u043E\u043D\u0435\u0434\u0435\u043B\u044C\u043D\u0438\u043A",
        L"\u0432\u0442\u043E\u0440\u043D\u0438\u043A",
        L"\u0441\u0440\u0435\u0434\u0430",
        L"\u0447\u0435\u0442\u0432\u0435\u0440\u0433",
        L"\u043F\u044F\u0442\u043D\u0438\u0446\u0430",
        L"\u0441\u0443\u0431\u0431\u043E\u0442\u0430"};
    static constexpr std::array<const wchar_t*, 7> kPtBr = {
        L"domingo", L"segunda-feira", L"ter\u00E7a-feira",
        L"quarta-feira", L"quinta-feira", L"sexta-feira", L"s\u00E1bado"};
    static constexpr std::array<const wchar_t*, 7> kEs = {
        L"domingo", L"lunes", L"martes",
        L"mi\u00E9rcoles", L"jueves", L"viernes", L"s\u00E1bado"};
    static constexpr std::array<const wchar_t*, 7> kEn = {
        L"Sunday", L"Monday", L"Tuesday",
        L"Wednesday", L"Thursday", L"Friday", L"Saturday"};

    if (loc.rfind("zh-tw", 0) == 0 || loc.rfind("zh-hk", 0) == 0 || loc.rfind("zh-mo", 0) == 0) {
        return kZhTw[static_cast<size_t>(w)];
    }
    if (loc.rfind("zh", 0) == 0) {
        return kZhCn[static_cast<size_t>(w)];
    }
    if (loc.rfind("ja", 0) == 0) {
        return kJa[static_cast<size_t>(w)];
    }
    if (loc.rfind("ko", 0) == 0) {
        return kKo[static_cast<size_t>(w)];
    }
    if (loc.rfind("ru", 0) == 0) {
        return kRu[static_cast<size_t>(w)];
    }
    if (loc.rfind("pt", 0) == 0) {
        return kPtBr[static_cast<size_t>(w)];
    }
    if (loc.rfind("es", 0) == 0) {
        return kEs[static_cast<size_t>(w)];
    }
    return kEn[static_cast<size_t>(w)];
}

/// 解析 {{date+Nd}} / {{date-Nd}} 及简写 {{date+N}} / {{date-N}} 相对日期偏移语法（限制 -36500..+36500 天防溢出）
inline bool tryParseDateOffsetToken(std::wstring_view token, int& outDeltaDays) noexcept {
    outDeltaDays = 0;
    if (token.size() < 6u || token.substr(0, 4) != L"date") return false;
    const wchar_t sign = token[4];
    if (sign != L'+' && sign != L'-') return false;
    std::wstring_view digits = token.substr(5);
    if (!digits.empty() && (digits.back() == L'd' || digits.back() == L'D')) {
        digits.remove_suffix(1);
    }
    if (digits.empty() || digits.size() > 5u) return false;
    int val = 0;
    for (wchar_t c : digits) {
        if (c < L'0' || c > L'9') return false;
        val = val * 10 + static_cast<int>(c - L'0');
        if (val > 36500) return false;
    }
    outDeltaDays = (sign == L'-') ? -val : val;
    return true;
}

/// 解析捕获组索引词法：支持 arg1..arg16 与 $1..$16（返回 0-based 索引）
inline bool tryParseCaptureIndexToken(std::wstring_view token, size_t& outZeroBasedIndex) noexcept {
    outZeroBasedIndex = 0;
    std::wstring_view digits;
    if (token.size() >= 4u && token.substr(0, 3) == L"arg") {
        digits = token.substr(3);
    } else if (token.size() >= 2u && token.front() == L'$') {
        digits = token.substr(1);
    } else {
        return false;
    }
    if (digits.empty() || digits.size() > 2u) return false;
    size_t idx = 0;
    for (wchar_t ch : digits) {
        if (ch < L'0' || ch > L'9') return false;
        idx = idx * 10u + static_cast<size_t>(ch - L'0');
    }
    if (idx == 0 || idx > 16u) return false;
    outZeroBasedIndex = idx - 1u;
    return true;
}

/// 解析基于捕获参数的动态日期偏移：如 {{date-arg1}}、{{date+arg1}}、{{date-$1:YYYY/MM/DD}}
inline bool tryParseCaptureDateOffsetToken(
    std::wstring_view token,
    const std::vector<std::wstring>& captures,
    int& outDeltaDays,
    std::wstring_view& outPattern) noexcept {
    outDeltaDays = 0;
    outPattern = {};
    if (token.size() < 7u || token.size() > 64u || token.substr(0, 4) != L"date") {
        return false;
    }
    const wchar_t sign = token[4];
    if (sign != L'+' && sign != L'-') return false;

    std::wstring_view head = token.substr(5);
    const size_t colonPos = head.find(L':');
    if (colonPos != std::wstring_view::npos) {
        const std::wstring_view pat = head.substr(colonPos + 1);
        if (pat.empty()) return false;
        for (wchar_t ch : pat) {
            if (ch == L'\r' || ch == L'\n' || ch == L'{' || ch == L'}') return false;
        }
        outPattern = pat;
        head = head.substr(0, colonPos);
    }
    if (!head.empty() && (head.back() == L'd' || head.back() == L'D')) {
        head.remove_suffix(1);
    }

    size_t capIdx = 0;
    if (!tryParseCaptureIndexToken(head, capIdx) || capIdx >= captures.size()) {
        return false;
    }
    const std::wstring_view rawVal = trimWhitespaceWide(captures[capIdx]);
    if (rawVal.empty() || rawVal.size() > 5u) return false;
    int val = 0;
    for (wchar_t ch : rawVal) {
        if (ch < L'0' || ch > L'9') return false;
        val = val * 10 + static_cast<int>(ch - L'0');
        if (val > 36500) return false;
    }
    outDeltaDays = (sign == L'-') ? -val : val;
    return true;
}

/// 判定通配符模板是否至少包含一个非通配字面字符（禁止裸 "*" 或 "?" 误吞全键盘）
inline bool wildcardHasLiteralChar(std::wstring_view pattern) noexcept {
    for (wchar_t ch : pattern) {
        if (ch != L'*' && ch != L'?') {
            return true;
        }
    }
    return false;
}

/// 统计通配符模板中固定字面字符数量（用于匹配优先级降序排序）
inline size_t wildcardLiteralLength(std::wstring_view pattern) noexcept {
    size_t count = 0;
    for (wchar_t ch : pattern) {
        if (ch != L'*' && ch != L'?') {
            ++count;
        }
    }
    return count;
}

inline bool isRegexMetaCharWide(wchar_t ch) noexcept {
    switch (ch) {
        case L'.':
        case L'^':
        case L'$':
        case L'|':
        case L'(':
        case L')':
        case L'[':
        case L']':
        case L'{':
        case L'}':
        case L'+':
        case L'*':
        case L'?':
        case L'\\':
            return true;
        default:
            return false;
    }
}

/// 将通配符模板（如 L"date-*"）编译为尾部锚定 ECMAScript 正则字符串
///   * -> 非空连续非空白参数捕获组 ([^ \t\r\n\u3000]+)（非尾部时使用惰性匹配 +?）
///   ? -> 单个非空白字符捕获组 ([^ \t\r\n\u3000])
inline std::wstring buildWildcardRegexPattern(std::wstring_view wildcardW) {
    std::wstring out;
    out.reserve(wildcardW.size() * 2u + 32u);
    const size_t n = wildcardW.size();
    for (size_t i = 0; i < n; ++i) {
        const wchar_t ch = wildcardW[i];
        if (ch == L'*') {
            // 连续多个 '*' 折叠为单个参数捕获组，防止无意义回溯
            while (i + 1 < n && wildcardW[i + 1] == L'*') {
                ++i;
            }
            if (i + 1 == n) {
                out += L"([^ \\t\\r\\n\\u3000]+)";
            } else {
                out += L"([^ \\t\\r\\n\\u3000]+?)";
            }
        } else if (ch == L'?') {
            out += L"([^ \\t\\r\\n\\u3000])";
        } else {
            if (isRegexMetaCharWide(ch)) {
                out.push_back(L'\\');
            }
            out.push_back(ch);
        }
    }
    out.push_back(L'$');
    return out;
}

/// 为用户正则构造尾部锚定模式（防止匹配缓冲区中段旧文本，且不改变用户的括号捕获组索引）
inline std::wstring buildTailAnchoredRegexPattern(std::wstring_view rawRegexW) {
    if (rawRegexW.empty()) return {};
    bool hasUnescapedTrailingDollar = false;
    if (rawRegexW.back() == L'$') {
        size_t backslashes = 0;
        for (size_t i = rawRegexW.size() - 1; i > 0; --i) {
            if (rawRegexW[i - 1] == L'\\') {
                ++backslashes;
            } else {
                break;
            }
        }
        hasUnescapedTrailingDollar = (backslashes % 2u == 0u);
    }
    const bool hasAlternation = (rawRegexW.find(L'|') != std::wstring_view::npos);
    if (hasUnescapedTrailingDollar && !hasAlternation) {
        return std::wstring(rawRegexW);
    }
    std::wstring anchored;
    anchored.reserve(rawRegexW.size() + 6u);
    anchored += L"(?:";
    anchored += rawRegexW;
    anchored += L")$";
    return anchored;
}

/// 从脚本输出文本中单遍提取 {cursor} / {{cursor}} 占位符并计算左移步数（绝不触碰其它动态宏）
inline ExpandedOutput extractScriptCursorPlaceholder(std::wstring_view raw) {
    ExpandedOutput result;
    result.text.reserve(raw.size());
    std::optional<size_t> cursorPos;

    constexpr std::wstring_view kSingleCursor = L"{cursor}";
    constexpr std::wstring_view kDoubleCursor = L"{{cursor}}";

    size_t i = 0;
    const size_t n = raw.size();
    while (i < n) {
        const std::wstring_view rest = raw.substr(i);
        if (rest.starts_with(kDoubleCursor)) {
            if (!cursorPos.has_value()) {
                cursorPos = result.text.size();
            }
            i += kDoubleCursor.size();
            continue;
        }
        if (rest.starts_with(kSingleCursor)) {
            if (!cursorPos.has_value()) {
                cursorPos = result.text.size();
            }
            i += kSingleCursor.size();
            continue;
        }
        result.text.push_back(raw[i]);
        ++i;
    }

    if (cursorPos.has_value() && *cursorPos <= result.text.size()) {
        const std::wstring_view tail(result.text.data() + *cursorPos, result.text.size() - *cursorPos);
        result.moveLeftSteps = countEditorSteps(tail);
    }
    return result;
}

/// 解析 {{date:FORMAT}}、{{date+Nd:FORMAT}} 或 {{date-Nd:FORMAT}} 内置日期格式化函数（总长 <= 64 防畸形 DoS）
inline bool tryParseDateFormatToken(
    std::wstring_view token,
    int& outDeltaDays,
    std::wstring_view& outPattern) noexcept {
    outDeltaDays = 0;
    outPattern = {};
    if (token.empty() || token.size() > 64u) return false;
    const size_t colonPos = token.find(L':');
    if (colonPos == std::wstring_view::npos || colonPos == 0 || colonPos + 1 >= token.size()) {
        return false;
    }
    const std::wstring_view head = token.substr(0, colonPos);
    const std::wstring_view pattern = token.substr(colonPos + 1);
    for (wchar_t ch : pattern) {
        if (ch == L'\r' || ch == L'\n' || ch == L'{' || ch == L'}') {
            return false;
        }
    }
    if (head == L"date") {
        outDeltaDays = 0;
        outPattern = pattern;
        return true;
    }
    if (tryParseDateOffsetToken(head, outDeltaDays)) {
        outPattern = pattern;
        return true;
    }
    return false;
}

inline std::wstring fallbackDeterministicUuidV4(uint64_t seed) {
    auto next64 = [&seed]() noexcept -> uint64_t {
        seed += 0x9E3779B97F4A7C15ull;
        uint64_t z = seed;
        z = (z ^ (z >> 30)) * 0xBF58476D1CE4E5B9ull;
        z = (z ^ (z >> 27)) * 0x94D049BB133111EBull;
        return z ^ (z >> 31);
    };
    const uint64_t hi = (next64() & 0xFFFFFFFFFFFF0FFFull) | 0x0000000000004000ull;
    const uint64_t lo = (next64() & 0x3FFFFFFFFFFFFFFFull) | 0x8000000000000000ull;
    wchar_t buf[40]{};
    std::swprintf(
        buf,
        std::size(buf),
        L"%08x-%04x-%04x-%04x-%012llx",
        static_cast<unsigned>((hi >> 32) & 0xFFFFFFFFu),
        static_cast<unsigned>((hi >> 16) & 0xFFFFu),
        static_cast<unsigned>(hi & 0xFFFFu),
        static_cast<unsigned>((lo >> 48) & 0xFFFFu),
        static_cast<unsigned long long>(lo & 0x0000FFFFFFFFFFFFull));
    return std::wstring(buf);
}

}  // namespace detail

class TextExpanderMatcher {
public:
    static constexpr size_t kMaxBufferLength = 64;
    static constexpr size_t kMaxRegexPatternLength = 128;
    static constexpr size_t kDefaultMaxClipboardChars = 4096;

    /// 校验正则表达式在尾部锚定模式下是否合法可编译（供保存与沙箱试跑复用）
    static bool validateRegexPattern(
        std::string_view utf8Pattern,
        bool caseSensitive,
        std::string& outError) {
        outError.clear();
        if (utf8Pattern.empty()) {
            outError = "empty_trigger";
            return false;
        }
        const std::wstring patternW = detail::utf8ToUtf16(utf8Pattern);
        if (patternW.empty()) {
            outError = "empty_trigger";
            return false;
        }
        if (patternW.size() > kMaxRegexPatternLength) {
            outError = "trigger_too_long";
            return false;
        }
        try {
            const std::wstring anchored = detail::buildTailAnchoredRegexPattern(patternW);
            auto flags = std::regex_constants::ECMAScript;
            if (!caseSensitive) {
                flags |= std::regex_constants::icase;
            }
            std::wregex compiled(anchored, flags);
            (void)compiled;
            return true;
        } catch (const std::regex_error&) {
            outError = "invalid_regex";
            return false;
        }
    }

    /// 重载规则列表：仅保留启用的有效规则，预编译通配符/正则，按作用域特异性（Whitelist > Blacklist > All）
    /// 优先，其次 Exact > Wildcard > Regex 与字面长度降序排序
    void setRules(std::vector<TextExpanderRule> rules) {
        m_rules.clear();
        m_rules.reserve(rules.size());
        m_hasDynamicRules = false;

        for (auto& rule : rules) {
            if (!rule.enabled || rule.trigger.empty()) continue;
            std::wstring trigW = detail::utf8ToUtf16(rule.trigger);
            if (trigW.empty()) continue;

            CompiledRule compiled;
            if (rule.matchMode == MatchMode::Exact) {
                if (trigW.size() > kMaxBufferLength) continue;
                compiled.normalizedTriggerW = detail::normalizeRuleString(
                    trigW, rule.caseSensitive, rule.fullwidthSensitive);
                compiled.triggerSteps = detail::countEditorSteps(trigW);
                compiled.requiresWordBoundaryBefore = detail::isWordCharWide(trigW.front());
                compiled.literalLen = trigW.size();
            } else if (rule.matchMode == MatchMode::Wildcard) {
                if (trigW.size() > kMaxBufferLength || !detail::wildcardHasLiteralChar(trigW)) {
                    continue;
                }
                const std::wstring normWild = detail::normalizeRuleString(
                    trigW, rule.caseSensitive, rule.fullwidthSensitive);
                const std::wstring regexStr = detail::buildWildcardRegexPattern(normWild);
                try {
                    compiled.compiledRegex.emplace(regexStr, std::regex_constants::ECMAScript);
                } catch (const std::regex_error&) {
                    // Fail-closed：非法表达式静默跳过，绝不抛异常影响其它规则
                    continue;
                }
                compiled.requiresWordBoundaryBefore = detail::isWordCharWide(trigW.front());
                compiled.literalLen = detail::wildcardLiteralLength(trigW);
                m_hasDynamicRules = true;
            } else {
                if (trigW.size() > kMaxRegexPatternLength) continue;
                const std::wstring anchored = detail::buildTailAnchoredRegexPattern(trigW);
                try {
                    auto flags = std::regex_constants::ECMAScript;
                    if (!rule.caseSensitive) {
                        flags |= std::regex_constants::icase;
                    }
                    compiled.compiledRegex.emplace(anchored, flags);
                } catch (const std::regex_error&) {
                    // Fail-closed：正则编译失败安全忽略，绝不崩溃
                    continue;
                }
                compiled.requiresWordBoundaryBefore = detail::isWordCharWide(trigW.front());
                compiled.literalLen = trigW.size();
                m_hasDynamicRules = true;
            }

            compiled.triggerW = std::move(trigW);
            compiled.rule = std::move(rule);
            m_rules.push_back(std::move(compiled));
        }

        std::stable_sort(m_rules.begin(), m_rules.end(), [](const CompiledRule& a, const CompiledRule& b) {
            const int scopeA = appScopeSpecificityRank(a.rule.appScopeMode);
            const int scopeB = appScopeSpecificityRank(b.rule.appScopeMode);
            if (scopeA != scopeB) return scopeA < scopeB;  // Whitelist(0) > Blacklist(1) > All(2)
            const int rankA = static_cast<int>(a.rule.matchMode);
            const int rankB = static_cast<int>(b.rule.matchMode);
            if (rankA != rankB) return rankA < rankB;  // Exact(0) > Wildcard(1) > Regex(2)
            if (a.literalLen != b.literalLen) return a.literalLen > b.literalLen;
            return a.triggerW.size() > b.triggerW.size();
        });
    }

    /// 沙箱试跑辅助：用单条规则草稿对示例输入执行匹配（Delimiter 模式且输入未尾随分隔符时自动试探补空格）
    static std::optional<MatchResult> matchSampleInput(
        TextExpanderRule rule,
        std::wstring_view sampleInput,
        std::string_view activeProcessLower = {}) {
        if (sampleInput.empty() || rule.trigger.empty()) {
            return std::nullopt;
        }
        rule.enabled = true;
        TextExpanderMatcher matcher;
        matcher.setRules({rule});
        if (matcher.activeRuleCount() == 0) {
            return std::nullopt;
        }

        std::optional<MatchResult> lastHit;
        for (wchar_t ch : sampleInput) {
            if (auto hit = matcher.pushChar(ch, activeProcessLower)) {
                lastHit = std::move(hit);
            }
        }
        if (lastHit.has_value()) {
            return lastHit;
        }
        if (rule.mode == TriggerMode::Delimiter && !detail::isDelimiterWide(sampleInput.back())) {
            if (auto hit = matcher.pushChar(L' ', activeProcessLower)) {
                // 自动补探的虚拟空格不算入用户真实退格，仅用于验证规则匹配与捕获组
                hit->eraseCount = detail::countEditorSteps(hit->matchedText);
                hit->delimiterChar = L'\0';
                hit->triggeredByDelimiter = false;
                return hit;
            }
        }
        return std::nullopt;
    }

    /// 推送单个键入字符并尝试匹配触发词（支持传入当前前台小写进程名实现按应用作用域多态分发）
    std::optional<MatchResult> pushChar(
        wchar_t ch,
        std::string_view activeProcessLower = {}) {
        if (ch == L'\0') return std::nullopt;

        if (detail::isDelimiterWide(ch)) {
            if (auto delimHit = matchSuffix(TriggerMode::Delimiter, /*checkWordBoundary=*/true, activeProcessLower)) {
                delimHit->eraseCount += 1;  // 连带退格清除刚刚按下的分隔符，若 keepDelimiter=true 在展开输出末尾无损补回
                delimHit->delimiterChar = detail::canonicalDelimiterChar(ch);
                delimHit->triggeredByDelimiter = true;
                m_buffer.clear();
                return delimHit;
            }

            appendToBuffer(ch);

            if (auto immHit = matchSuffix(TriggerMode::Immediate, /*checkWordBoundary=*/false, activeProcessLower)) {
                m_buffer.clear();
                return immHit;
            }
            return std::nullopt;
        }

        appendToBuffer(ch);

        if (auto immHit = matchSuffix(TriggerMode::Immediate, /*checkWordBoundary=*/false, activeProcessLower)) {
            m_buffer.clear();
            return immHit;
        }

        return std::nullopt;
    }

    /// 退格键修正输入缓冲（正确处理 UTF-16 代理对）
    void backspace() noexcept {
        if (m_buffer.empty()) return;
        const wchar_t back = m_buffer.back();
        m_buffer.pop_back();
        if (detail::isLowSurrogate(back) && !m_buffer.empty() && detail::isHighSurrogate(m_buffer.back())) {
            m_buffer.pop_back();
        }
    }

    /// 清空滑动输入缓冲（鼠标点击、窗口切换、快捷键组合、导航键等场景调用）
    void clear() noexcept {
        m_buffer.clear();
    }

    /// 当前滑动缓冲只读视图
    const std::wstring& buffer() const noexcept {
        return m_buffer;
    }

    /// 已编译启用规则数量
    size_t activeRuleCount() const noexcept {
        return m_rules.size();
    }

    /// 当前启用规则集中是否包含通配符或正则动态规则
    bool hasDynamicRules() const noexcept {
        return m_hasDynamicRules;
    }

    /// 获取当前系统本地日期时间快照
    static LocalDateTime currentLocalDateTime() noexcept {
        const std::time_t now = std::time(nullptr);
        std::tm localTm{};
#if defined(_WIN32)
        localtime_s(&localTm, &now);
#else
        localtime_r(&now, &localTm);
#endif
        LocalDateTime dt;
        dt.year = localTm.tm_year + 1900;
        dt.month = localTm.tm_mon + 1;
        dt.day = localTm.tm_mday;
        dt.hour = localTm.tm_hour;
        dt.minute = localTm.tm_min;
        dt.second = localTm.tm_sec;
        dt.weekday = localTm.tm_wday;
        dt.unixSeconds = static_cast<int64_t>(now);
        return dt;
    }

    /// 完整上下文动态宏单遍展开器（支持原子日期片段、相对偏移、自定义日期格式与剪贴板文本变换函数）
    static ExpandedOutput expandTemplateWithContext(
        std::wstring_view replacement,
        const TemplateExpansionContext& ctx) {
        ExpandedOutput result;
        result.text.reserve(replacement.size() + 48);

        std::optional<size_t> cursorPos;
        uint64_t uuidCounter = static_cast<uint64_t>(
            ctx.now.unixSeconds != 0
                ? ctx.now.unixSeconds
                : detail::daysFromCivil(ctx.now.year, ctx.now.month, ctx.now.day) * 86400ll +
                      ctx.now.hour * 3600 + ctx.now.minute * 60 + ctx.now.second);

        constexpr size_t kMaxMacroTokenLength = 64u;
        size_t i = 0;
        const size_t n = replacement.size();

        while (i < n) {
            if (replacement[i] == L'{' && i + 1 < n && replacement[i + 1] == L'{') {
                const size_t closePos = replacement.find(L"}}", i + 2);
                if (closePos != std::wstring_view::npos && (closePos - (i + 2)) <= kMaxMacroTokenLength) {
                    const std::wstring_view token = replacement.substr(i + 2, closePos - (i + 2));
                    if (token == L"date") {
                        result.text += detail::formatDate(ctx.now);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"date_compact") {
                        result.text += detail::formatDateCompact(ctx.now);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"date_slash") {
                        result.text += detail::formatDateSlash(ctx.now);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"time") {
                        result.text += detail::formatTime(ctx.now);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"time_sec") {
                        result.text += detail::formatTimeSec(ctx.now);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"datetime") {
                        result.text += detail::formatDateTime(ctx.now);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"weekday") {
                        result.text += detail::formatLocalizedWeekday(ctx.now, ctx.localeCode);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"year") {
                        result.text += detail::formatIntPadded(ctx.now.year, L"%04d");
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"year2") {
                        result.text += detail::formatIntPadded(detail::yearTwoDigits(ctx.now.year), L"%02d");
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"month") {
                        result.text += detail::formatIntPadded(ctx.now.month, L"%02d");
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"month_num") {
                        result.text += detail::formatIntPadded(ctx.now.month, L"%d");
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"day") {
                        result.text += detail::formatIntPadded(ctx.now.day, L"%02d");
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"day_num") {
                        result.text += detail::formatIntPadded(ctx.now.day, L"%d");
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"hour") {
                        result.text += detail::formatIntPadded(ctx.now.hour, L"%02d");
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"minute") {
                        result.text += detail::formatIntPadded(ctx.now.minute, L"%02d");
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"second") {
                        result.text += detail::formatIntPadded(ctx.now.second, L"%02d");
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"quarter") {
                        result.text += detail::formatQuarter(ctx.now);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"week") {
                        result.text += detail::formatIsoWeek(ctx.now);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"clipboard") {
                        result.text += detail::truncateSafeUtf16(ctx.clipboardText, ctx.maxClipboardChars);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"clipboard_trim") {
                        const auto trimmed = detail::trimWhitespaceWide(ctx.clipboardText);
                        result.text += detail::truncateSafeUtf16(trimmed, ctx.maxClipboardChars);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"upper:clipboard") {
                        const auto safe = detail::truncateSafeUtf16(ctx.clipboardText, ctx.maxClipboardChars);
                        result.text += detail::toUpperUnicodeWide(safe);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"lower:clipboard") {
                        const auto safe = detail::truncateSafeUtf16(ctx.clipboardText, ctx.maxClipboardChars);
                        result.text += detail::toLowerUnicodeWide(safe);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"upper:clipboard_trim") {
                        const auto trimmed = detail::trimWhitespaceWide(ctx.clipboardText);
                        const auto safe = detail::truncateSafeUtf16(trimmed, ctx.maxClipboardChars);
                        result.text += detail::toUpperUnicodeWide(safe);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"lower:clipboard_trim") {
                        const auto trimmed = detail::trimWhitespaceWide(ctx.clipboardText);
                        const auto safe = detail::truncateSafeUtf16(trimmed, ctx.maxClipboardChars);
                        result.text += detail::toLowerUnicodeWide(safe);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"cursor") {
                        if (!cursorPos.has_value()) {
                            cursorPos = result.text.size();
                        }
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"uuid") {
                        if (ctx.uuidGenerator) {
                            result.text += ctx.uuidGenerator();
                        } else {
                            ++uuidCounter;
                            result.text += detail::fallbackDeterministicUuidV4(uuidCounter);
                        }
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"timestamp") {
                        const int64_t ts = (ctx.now.unixSeconds != 0)
                            ? ctx.now.unixSeconds
                            : (detail::daysFromCivil(ctx.now.year, ctx.now.month, ctx.now.day) * 86400ll +
                               ctx.now.hour * 3600 + ctx.now.minute * 60 + ctx.now.second);
                        wchar_t tsBuf[32]{};
                        std::swprintf(tsBuf, std::size(tsBuf), L"%lld", static_cast<long long>(ts));
                        result.text += tsBuf;
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"user") {
                        result.text += detail::truncateSafeUtf16(ctx.userName, 128);
                        i = closePos + 2;
                        continue;
                    }
                    if (token == L"match") {
                        result.text += ctx.matchedText;
                        i = closePos + 2;
                        continue;
                    }
                    size_t captureIdx = 0;
                    if (detail::tryParseCaptureIndexToken(token, captureIdx)) {
                        if (captureIdx < ctx.captures.size()) {
                            result.text += ctx.captures[captureIdx];
                        }
                        i = closePos + 2;
                        continue;
                    }
                    int deltaDays = 0;
                    std::wstring_view customPattern{};
                    if (detail::tryParseCaptureDateOffsetToken(token, ctx.captures, deltaDays, customPattern)) {
                        const LocalDateTime targetDt =
                            (deltaDays == 0) ? ctx.now : detail::shiftDateByDays(ctx.now, deltaDays);
                        if (customPattern.empty()) {
                            result.text += detail::formatDate(targetDt);
                        } else {
                            result.text += detail::formatDateByPattern(targetDt, customPattern);
                        }
                        i = closePos + 2;
                        continue;
                    }
                    if (detail::tryParseDateFormatToken(token, deltaDays, customPattern)) {
                        const LocalDateTime targetDt =
                            (deltaDays == 0) ? ctx.now : detail::shiftDateByDays(ctx.now, deltaDays);
                        result.text += detail::formatDateByPattern(targetDt, customPattern);
                        i = closePos + 2;
                        continue;
                    }
                    if (detail::tryParseDateOffsetToken(token, deltaDays)) {
                        result.text += detail::formatDate(detail::shiftDateByDays(ctx.now, deltaDays));
                        i = closePos + 2;
                        continue;
                    }
                }
            }
            result.text.push_back(replacement[i]);
            ++i;
        }

        if (cursorPos.has_value() && *cursorPos <= result.text.size()) {
            const std::wstring_view tail(result.text.data() + *cursorPos, result.text.size() - *cursorPos);
            result.moveLeftSteps = detail::countEditorSteps(tail);
        }

        return result;
    }

    /// 兼容三参数重载
    static ExpandedOutput expandTemplate(
        std::wstring_view replacement,
        const LocalDateTime& now,
        std::wstring_view clipboardText,
        size_t maxClipboardChars = kDefaultMaxClipboardChars) {
        TemplateExpansionContext ctx;
        ctx.now = now;
        ctx.clipboardText = clipboardText;
        ctx.maxClipboardChars = maxClipboardChars;
        return expandTemplateWithContext(replacement, ctx);
    }

    /// 便捷 UTF-8 动态宏展开重载
    static ExpandedOutput expandTemplateUtf8(
        std::string_view replacementUtf8,
        const LocalDateTime& now,
        std::string_view clipboardUtf8,
        size_t maxClipboardChars = kDefaultMaxClipboardChars) {
        return expandTemplate(
            detail::utf8ToUtf16(replacementUtf8),
            now,
            detail::utf8ToUtf16(clipboardUtf8),
            maxClipboardChars);
    }

    /// 在 Delimiter 边界触发后按规则的 keepDelimiter 策略保留边界字符，并精准维护 {{cursor}} 光标偏移
    static void applyDelimiterRetention(ExpandedOutput& expanded, const MatchResult& match) {
        if (!match.triggeredByDelimiter || !match.rule.keepDelimiter || match.delimiterChar == L'\0') {
            return;
        }
        expanded.text.push_back(match.delimiterChar);
        if (expanded.moveLeftSteps > 0) {
            expanded.moveLeftSteps += 1;
        }
    }

    /// 纯算法：判定 Delimiter 触发字符是否应在底层钩子同步消费（仅 Tab / Enter，Space 放行防误吞 IME 选词）
    static constexpr bool shouldConsumeDelimiterChar(wchar_t delimiterChar) noexcept {
        return delimiterChar == L'\t' || delimiterChar == L'\n' || delimiterChar == L'\r';
    }

    /// 纯算法：根据分隔键是否已在底层钩子被同步消费，计算需向目标应用发送的有效退格次数
    /// （被同步消费时 Tab / Enter 从未落入目标应用，退格数仅保留触发词本身步数，不再多删 1 格）
    static constexpr size_t computeEffectiveEraseCount(const MatchResult& match, bool delimiterConsumed) noexcept {
        if (delimiterConsumed && match.triggeredByDelimiter) {
            return match.eraseCount > 0 ? (match.eraseCount - 1) : 0;
        }
        return match.eraseCount;
    }

    /// 判断模板中是否引用了剪贴板类宏或内置函数（{{clipboard}} / {{clipboard_trim}} / {{upper:clipboard}} / {{lower:clipboard}} 等）
    static bool templateUsesClipboard(std::wstring_view replacement) noexcept {
        return replacement.find(L"{{clipboard}}") != std::wstring_view::npos ||
               replacement.find(L"{{clipboard_trim}}") != std::wstring_view::npos ||
               replacement.find(L"{{upper:clipboard}}") != std::wstring_view::npos ||
               replacement.find(L"{{lower:clipboard}}") != std::wstring_view::npos ||
               replacement.find(L"{{upper:clipboard_trim}}") != std::wstring_view::npos ||
               replacement.find(L"{{lower:clipboard_trim}}") != std::wstring_view::npos;
    }

    /// 判断展开后的纯文本是否适合零剪贴板触碰的极速 Unicode 直接注入
    static bool isFastDirectUnicodeCandidate(std::wstring_view expandedText) noexcept {
        constexpr size_t kMaxDirectChars = 48;
        if (expandedText.size() > kMaxDirectChars) return false;
        for (wchar_t ch : expandedText) {
            if (ch < 0x20 || ch > 0x7E) {
                return false;
            }
        }
        return true;
    }

private:
    struct CompiledRule {
        TextExpanderRule rule;
        std::wstring triggerW;
        std::wstring normalizedTriggerW;
        std::optional<std::wregex> compiledRegex;
        size_t triggerSteps = 0;
        size_t literalLen = 0;
        bool requiresWordBoundaryBefore = false;
    };

    void appendToBuffer(wchar_t ch) {
        m_buffer.push_back(ch);
        if (m_buffer.size() > kMaxBufferLength) {
            size_t excess = m_buffer.size() - kMaxBufferLength;
            if (excess < m_buffer.size() && detail::isLowSurrogate(m_buffer[excess])) {
                ++excess;
            }
            m_buffer.erase(0, std::min(excess, m_buffer.size()));
        }
    }

    std::optional<MatchResult> matchSuffix(
        TriggerMode targetMode,
        bool checkWordBoundary,
        std::string_view activeProcessLower = {}) const {
        const size_t bufLen = m_buffer.size();
        if (bufLen == 0) return std::nullopt;

        // 仅存在动态规则时按需缓存归一化缓冲（4 种敏感度组合均保持 1:1 UTF-16 索引对齐）
        std::optional<std::wstring> halfwidthFoldedBuf;
        auto getHalfwidthBuf = [&]() -> const std::wstring& {
            if (!halfwidthFoldedBuf.has_value()) {
                halfwidthFoldedBuf = detail::normalizeRuleString(
                    m_buffer, /*caseSensitive=*/true, /*fullwidthSensitive=*/false);
            }
            return *halfwidthFoldedBuf;
        };

        std::optional<std::wstring> ciHalfwidthBuf;
        auto getCiHalfwidthBuf = [&]() -> const std::wstring& {
            if (!ciHalfwidthBuf.has_value()) {
                ciHalfwidthBuf = detail::normalizeRuleString(
                    m_buffer, /*caseSensitive=*/false, /*fullwidthSensitive=*/false);
            }
            return *ciHalfwidthBuf;
        };

        std::optional<std::wstring> ciStrictWidthBuf;
        auto getCiStrictWidthBuf = [&]() -> const std::wstring& {
            if (!ciStrictWidthBuf.has_value()) {
                ciStrictWidthBuf = detail::normalizeRuleString(
                    m_buffer, /*caseSensitive=*/false, /*fullwidthSensitive=*/true);
            }
            return *ciStrictWidthBuf;
        };

        for (const auto& entry : m_rules) {
            if (entry.rule.mode != targetMode) continue;
            if (!ruleAppliesToProcess(entry.rule, activeProcessLower)) continue;

            if (entry.rule.matchMode == MatchMode::Exact) {
                const size_t trigLen = entry.triggerW.size();
                if (trigLen == 0 || bufLen < trigLen) continue;

                const size_t startPos = bufLen - trigLen;

                // Delimiter 模式下，如果触发词首字符为多语种单词字符，要求前一位不是单词字符，防止词尾误触发
                if (checkWordBoundary && entry.requiresWordBoundaryBefore && startPos > 0) {
                    if (detail::isWordCharWide(m_buffer[startPos - 1])) {
                        continue;
                    }
                }

                bool matched = true;
                for (size_t i = 0; i < trigLen; ++i) {
                    const wchar_t normalizedInput = detail::normalizeRuleChar(
                        m_buffer[startPos + i],
                        entry.rule.caseSensitive,
                        entry.rule.fullwidthSensitive);
                    if (normalizedInput != entry.normalizedTriggerW[i]) {
                        matched = false;
                        break;
                    }
                }

                if (matched) {
                    MatchResult res;
                    res.rule = entry.rule;
                    res.matchedText = m_buffer.substr(startPos, trigLen);
                    res.matchedCharCount = res.matchedText.size();
                    res.eraseCount = entry.triggerSteps;
                    return res;
                }
                continue;
            }

            // Wildcard / Regex 预编译无锁匹配分支（fail-closed 防正则复杂度异常）
            if (!entry.compiledRegex.has_value()) continue;

            const std::wstring* subjectPtr = &m_buffer;
            if (entry.rule.matchMode == MatchMode::Wildcard) {
                if (!entry.rule.caseSensitive && !entry.rule.fullwidthSensitive) {
                    subjectPtr = &getCiHalfwidthBuf();
                } else if (!entry.rule.caseSensitive && entry.rule.fullwidthSensitive) {
                    subjectPtr = &getCiStrictWidthBuf();
                } else if (entry.rule.caseSensitive && !entry.rule.fullwidthSensitive) {
                    subjectPtr = &getHalfwidthBuf();
                }
            } else if (!entry.rule.fullwidthSensitive) {
                // Regex 模式通过 regex_constants::icase 处理大小写，不改动正则元字符；仅按需折叠全角字符
                subjectPtr = &getHalfwidthBuf();
            }

            try {
                std::wsmatch m;
                if (!std::regex_search(*subjectPtr, m, *entry.compiledRegex)) {
                    continue;
                }
                const auto rawPos = m.position(0);
                const auto rawLen = m.length(0);
                if (rawPos < 0 || rawLen <= 0) continue;

                const size_t startPos = static_cast<size_t>(rawPos);
                const size_t matchLen = static_cast<size_t>(rawLen);
                // 双重校验严格锚定输入缓冲区末尾且不越界
                if (startPos + matchLen != bufLen) continue;

                if (checkWordBoundary && entry.requiresWordBoundaryBefore && startPos > 0) {
                    if (detail::isWordCharWide(m_buffer[startPos - 1])) {
                        continue;
                    }
                }

                MatchResult res;
                res.rule = entry.rule;
                // 保持 1:1 UTF-16 索引映射，从原始未折叠缓冲截取原汁原味的命中文本与捕获组
                res.matchedText = m_buffer.substr(startPos, matchLen);
                res.matchedCharCount = res.matchedText.size();
                res.eraseCount = detail::countEditorSteps(res.matchedText);
                if (m.size() > 1u) {
                    res.captures.reserve(m.size() - 1u);
                    for (size_t g = 1; g < m.size(); ++g) {
                        if (m[g].matched && m.position(g) >= 0 && m.length(g) >= 0) {
                            const size_t gPos = static_cast<size_t>(m.position(g));
                            const size_t gLen = static_cast<size_t>(m.length(g));
                            if (gPos + gLen <= bufLen) {
                                res.captures.push_back(m_buffer.substr(gPos, gLen));
                            } else {
                                res.captures.emplace_back();
                            }
                        } else {
                            res.captures.emplace_back();
                        }
                    }
                }
                return res;
            } catch (const std::regex_error&) {
                continue;
            }
        }
        return std::nullopt;
    }

    std::vector<CompiledRule> m_rules;
    std::wstring m_buffer;
    bool m_hasDynamicRules = false;
};

}  // namespace tools3000::text_expander

#endif  // TOOLS3000_TEXT_EXPANDER_MATCHER_H
