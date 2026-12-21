#include "SearchExpression.h"
#include "SearchPathPrefixCoalescer.h"
#include "PinyinEngine.h"
#include "SearchRequestLimits.h"
#include "content/ContentSearchEngine.h"
#include "content/RustContentKernel.h"
#include <algorithm>
#include <cwctype>
#include <sstream>

namespace {

using tools3000::service::detail::RawQueryToken;
using tools3000::service::detail::coalesceUnquotedSpacePathTokens;
using tools3000::service::detail::expandEnvStrings;
using tools3000::service::detail::fastTowLower;
using tools3000::service::detail::isDrivePathStart;
using tools3000::service::detail::isUncPathStart;
using tools3000::service::detail::normalizeFullwidthOperatorColon;
using tools3000::service::detail::normalizePathSeparators;
using tools3000::service::detail::startsWithAsciiOrExactNoCase;
using tools3000::service::detail::stripOuterQuotes;
using tools3000::service::detail::toLowerWide;
using tools3000::service::detail::tokenizeRawQuery;

inline bool isCaselessWideChar(wchar_t ch) noexcept {
    if (ch >= 0x2000 && ch <= 0x9FFF) {
        return true;
    }
    if (ch < 0x80) {
        return !(ch >= L'a' && ch <= L'z') && !(ch >= L'A' && ch <= L'Z');
    }
    return false;
}

inline bool computeIsCaselessPattern(std::wstring_view pat) noexcept {
    if (pat.empty()) return false;
    for (wchar_t ch : pat) {
        if (!isCaselessWideChar(ch)) {
            return false;
        }
    }
    return true;
}

} // namespace

std::wstring SearchExpression::normalize(std::wstring_view text) {
    return toLowerWide(text);
}

bool SearchExpression::matchWildcard(std::wstring_view pattern, std::wstring_view text, bool caseSensitive) {
    size_t p = 0, t = 0;
    size_t starP = std::wstring_view::npos, starT = 0;
    while (t < text.size()) {
        const wchar_t cp = (p < pattern.size())
            ? (caseSensitive ? pattern[p] : fastTowLower(pattern[p]))
            : L'\0';
        const wchar_t ct = caseSensitive ? text[t] : fastTowLower(text[t]);
        if (p < pattern.size() && (pattern[p] == L'?' || cp == ct)) {
            p++;
            t++;
        } else if (p < pattern.size() && pattern[p] == L'*') {
            starP = p++;
            starT = t;
        } else if (starP != std::wstring_view::npos) {
            p = starP + 1;
            t = ++starT;
        } else {
            return false;
        }
    }
    while (p < pattern.size() && pattern[p] == L'*') p++;
    return p == pattern.size();
}

namespace {

constexpr uint64_t kOneDayFileTime = 864000000000ULL;

uint64_t localSystemTimeToFileTime(const SYSTEMTIME& localSt) noexcept {
    SYSTEMTIME utcSt{};
    FILETIME ft{};
    if (TzSpecificLocalTimeToSystemTime(nullptr, &localSt, &utcSt) &&
        SystemTimeToFileTime(&utcSt, &ft)) {
        ULARGE_INTEGER uli{};
        uli.LowPart = ft.dwLowDateTime;
        uli.HighPart = ft.dwHighDateTime;
        return uli.QuadPart;
    }
    FILETIME localFt{};
    if (SystemTimeToFileTime(&localSt, &localFt) &&
        LocalFileTimeToFileTime(&localFt, &ft)) {
        ULARGE_INTEGER uli{};
        uli.LowPart = ft.dwLowDateTime;
        uli.HighPart = ft.dwHighDateTime;
        return uli.QuadPart;
    }
    return 0;
}

WORD daysInMonth(WORD year, WORD month) noexcept {
    static constexpr WORD kDays[12] = {31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31};
    if (month < 1 || month > 12) return 31;
    if (month == 2) {
        const bool leap = (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0);
        return leap ? 29 : 28;
    }
    return kDays[month - 1];
}

bool parseExplicitDateSpan(std::wstring_view text, uint64_t& outStartFt, uint64_t& outEndFt) noexcept {
    if (text.empty()) return false;

    std::vector<int> parts;
    parts.reserve(3);
    size_t start = 0;
    while (start < text.size()) {
        size_t sep = text.find_first_of(L"-/.", start);
        if (sep == std::wstring_view::npos) sep = text.size();
        std::wstring_view segment = text.substr(start, sep - start);
        if (segment.empty()) return false;
        int val = 0;
        for (wchar_t ch : segment) {
            if (ch < L'0' || ch > L'9') return false;
            val = val * 10 + static_cast<int>(ch - L'0');
            if (val > 9999) return false;
        }
        parts.push_back(val);
        if (parts.size() > 3) return false;
        start = sep + 1;
    }

    if (parts.empty()) return false;
    const int year = parts[0];
    if (year < 1970 || year > 2100) return false;

    SYSTEMTIME startSt{};
    SYSTEMTIME endSt{};
    startSt.wYear = static_cast<WORD>(year);
    endSt.wYear = static_cast<WORD>(year);
    endSt.wHour = 23;
    endSt.wMinute = 59;
    endSt.wSecond = 59;
    endSt.wMilliseconds = 999;

    if (parts.size() == 1) {
        startSt.wMonth = 1;
        startSt.wDay = 1;
        endSt.wMonth = 12;
        endSt.wDay = 31;
    } else if (parts.size() == 2) {
        const int month = parts[1];
        if (month < 1 || month > 12) return false;
        startSt.wMonth = static_cast<WORD>(month);
        startSt.wDay = 1;
        endSt.wMonth = static_cast<WORD>(month);
        endSt.wDay = daysInMonth(static_cast<WORD>(year), static_cast<WORD>(month));
    } else {
        const int month = parts[1];
        const int day = parts[2];
        if (month < 1 || month > 12) return false;
        const WORD maxDay = daysInMonth(static_cast<WORD>(year), static_cast<WORD>(month));
        if (day < 1 || day > static_cast<int>(maxDay)) return false;
        startSt.wMonth = static_cast<WORD>(month);
        startSt.wDay = static_cast<WORD>(day);
        endSt.wMonth = static_cast<WORD>(month);
        endSt.wDay = static_cast<WORD>(day);
    }

    outStartFt = localSystemTimeToFileTime(startSt);
    outEndFt = localSystemTimeToFileTime(endSt);
    return outStartFt > 0 && outEndFt >= outStartFt;
}

void parseDateFilterClause(std::wstring s, SearchClause& clause, SearchFilterType targetType) noexcept {
    clause.filterType = targetType;
    clause.hasValidDateRange = false;
    clause.dateMinFileTime = 0;
    clause.dateMaxFileTime = UINT64_MAX;
    if (s.empty()) return;

    std::wstring lower = SearchExpression::normalize(s);

    SYSTEMTIME nowLocal{};
    GetLocalTime(&nowLocal);
    SYSTEMTIME todayStartSt = nowLocal;
    todayStartSt.wHour = 0;
    todayStartSt.wMinute = 0;
    todayStartSt.wSecond = 0;
    todayStartSt.wMilliseconds = 0;
    const uint64_t todayStartFt = localSystemTimeToFileTime(todayStartSt);
    const uint64_t nowFt = localSystemTimeToFileTime(nowLocal);

    if (lower == L"today" || lower == L"今天") {
        clause.dateMinFileTime = todayStartFt;
        clause.dateMaxFileTime = todayStartFt + kOneDayFileTime - 1;
        clause.hasValidDateRange = true;
        return;
    }
    if (lower == L"yesterday" || lower == L"昨天") {
        clause.dateMinFileTime = (todayStartFt >= kOneDayFileTime) ? (todayStartFt - kOneDayFileTime) : 1;
        clause.dateMaxFileTime = (todayStartFt > 0) ? (todayStartFt - 1) : UINT64_MAX;
        clause.hasValidDateRange = true;
        return;
    }
    if (lower == L"thisweek" || lower == L"week" || lower == L"本周") {
        const uint64_t daysSinceMonday = (nowLocal.wDayOfWeek == 0) ? 6ULL : static_cast<uint64_t>(nowLocal.wDayOfWeek - 1);
        const uint64_t weekStartFt = (todayStartFt >= daysSinceMonday * kOneDayFileTime)
            ? (todayStartFt - daysSinceMonday * kOneDayFileTime)
            : 1;
        clause.dateMinFileTime = weekStartFt;
        clause.dateMaxFileTime = weekStartFt + 7ULL * kOneDayFileTime - 1;
        clause.hasValidDateRange = true;
        return;
    }
    if (lower == L"lastweek" || lower == L"上周") {
        const uint64_t daysSinceMonday = (nowLocal.wDayOfWeek == 0) ? 6ULL : static_cast<uint64_t>(nowLocal.wDayOfWeek - 1);
        const uint64_t thisWeekStart = (todayStartFt >= daysSinceMonday * kOneDayFileTime)
            ? (todayStartFt - daysSinceMonday * kOneDayFileTime)
            : 1;
        clause.dateMinFileTime = (thisWeekStart >= 7ULL * kOneDayFileTime)
            ? (thisWeekStart - 7ULL * kOneDayFileTime)
            : 1;
        clause.dateMaxFileTime = (thisWeekStart > 0) ? (thisWeekStart - 1) : UINT64_MAX;
        clause.hasValidDateRange = true;
        return;
    }
    if (lower == L"thismonth" || lower == L"month" || lower == L"本月") {
        SYSTEMTIME monthStart = todayStartSt;
        monthStart.wDay = 1;
        SYSTEMTIME monthEnd = todayStartSt;
        monthEnd.wDay = daysInMonth(nowLocal.wYear, nowLocal.wMonth);
        monthEnd.wHour = 23;
        monthEnd.wMinute = 59;
        monthEnd.wSecond = 59;
        monthEnd.wMilliseconds = 999;
        clause.dateMinFileTime = localSystemTimeToFileTime(monthStart);
        clause.dateMaxFileTime = localSystemTimeToFileTime(monthEnd);
        clause.hasValidDateRange = clause.dateMinFileTime > 0;
        return;
    }
    if (lower == L"lastmonth" || lower == L"上月") {
        WORD prevYear = nowLocal.wYear;
        WORD prevMonth = nowLocal.wMonth;
        if (prevMonth <= 1) {
            prevMonth = 12;
            prevYear = (prevYear > 1970) ? static_cast<WORD>(prevYear - 1) : prevYear;
        } else {
            prevMonth = static_cast<WORD>(prevMonth - 1);
        }
        SYSTEMTIME mStart = todayStartSt;
        mStart.wYear = prevYear;
        mStart.wMonth = prevMonth;
        mStart.wDay = 1;
        SYSTEMTIME mEnd = mStart;
        mEnd.wDay = daysInMonth(prevYear, prevMonth);
        mEnd.wHour = 23;
        mEnd.wMinute = 59;
        mEnd.wSecond = 59;
        mEnd.wMilliseconds = 999;
        clause.dateMinFileTime = localSystemTimeToFileTime(mStart);
        clause.dateMaxFileTime = localSystemTimeToFileTime(mEnd);
        clause.hasValidDateRange = clause.dateMinFileTime > 0;
        return;
    }
    if (lower == L"thisyear" || lower == L"year" || lower == L"今年") {
        SYSTEMTIME yearStart = todayStartSt;
        yearStart.wMonth = 1;
        yearStart.wDay = 1;
        SYSTEMTIME yearEnd = todayStartSt;
        yearEnd.wMonth = 12;
        yearEnd.wDay = 31;
        yearEnd.wHour = 23;
        yearEnd.wMinute = 59;
        yearEnd.wSecond = 59;
        yearEnd.wMilliseconds = 999;
        clause.dateMinFileTime = localSystemTimeToFileTime(yearStart);
        clause.dateMaxFileTime = localSystemTimeToFileTime(yearEnd);
        clause.hasValidDateRange = clause.dateMinFileTime > 0;
        return;
    }
    if (lower == L"lastyear" || lower == L"去年") {
        const WORD prevYear = (nowLocal.wYear > 1970) ? static_cast<WORD>(nowLocal.wYear - 1) : nowLocal.wYear;
        SYSTEMTIME yStart = todayStartSt;
        yStart.wYear = prevYear;
        yStart.wMonth = 1;
        yStart.wDay = 1;
        SYSTEMTIME yEnd = yStart;
        yEnd.wMonth = 12;
        yEnd.wDay = 31;
        yEnd.wHour = 23;
        yEnd.wMinute = 59;
        yEnd.wSecond = 59;
        yEnd.wMilliseconds = 999;
        clause.dateMinFileTime = localSystemTimeToFileTime(yStart);
        clause.dateMaxFileTime = localSystemTimeToFileTime(yEnd);
        clause.hasValidDateRange = clause.dateMinFileTime > 0;
        return;
    }
    if (lower == L"last7days" || lower == L"past7days" || lower == L"pastweek" || lower == L"7d" || lower == L"近7天") {
        clause.dateMinFileTime = (nowFt >= 7ULL * kOneDayFileTime) ? (nowFt - 7ULL * kOneDayFileTime) : 1;
        clause.dateMaxFileTime = UINT64_MAX;
        clause.hasValidDateRange = true;
        return;
    }
    if (lower == L"last30days" || lower == L"past30days" || lower == L"pastmonth" || lower == L"30d" || lower == L"近30天") {
        clause.dateMinFileTime = (nowFt >= 30ULL * kOneDayFileTime) ? (nowFt - 30ULL * kOneDayFileTime) : 1;
        clause.dateMaxFileTime = UINT64_MAX;
        clause.hasValidDateRange = true;
        return;
    }

    // Range syntax: dm:2026-09-01..2026-09-30 or dm:2026-09-01~2026-09-30
    size_t rangePos = lower.find(L"..");
    size_t rangeSepLen = 2;
    if (rangePos == std::wstring::npos) {
        rangePos = lower.find(L'~');
        rangeSepLen = 1;
    }
    if (rangePos != std::wstring::npos) {
        uint64_t start1 = 0, end1 = 0, start2 = 0, end2 = 0;
        const bool okLeft = parseExplicitDateSpan(std::wstring_view(lower).substr(0, rangePos), start1, end1);
        const bool okRight = parseExplicitDateSpan(std::wstring_view(lower).substr(rangePos + rangeSepLen), start2, end2);
        if (okLeft && okRight && end2 >= start1) {
            clause.dateMinFileTime = start1;
            clause.dateMaxFileTime = end2;
            clause.hasValidDateRange = true;
        }
        return;
    }

    SearchClause::SizeOp op = SearchClause::SizeOp::Equal;
    std::wstring_view rest(lower);
    if (rest.starts_with(L">=")) {
        op = SearchClause::SizeOp::GreaterEqual;
        rest.remove_prefix(2);
    } else if (rest.starts_with(L"<=")) {
        op = SearchClause::SizeOp::LessEqual;
        rest.remove_prefix(2);
    } else if (rest.starts_with(L">")) {
        op = SearchClause::SizeOp::Greater;
        rest.remove_prefix(1);
    } else if (rest.starts_with(L"<")) {
        op = SearchClause::SizeOp::Less;
        rest.remove_prefix(1);
    } else if (rest.starts_with(L"=")) {
        op = SearchClause::SizeOp::Equal;
        rest.remove_prefix(1);
    }

    uint64_t spanStart = 0, spanEnd = 0;
    if (!parseExplicitDateSpan(rest, spanStart, spanEnd)) {
        return;
    }

    clause.hasValidDateRange = true;
    switch (op) {
        case SearchClause::SizeOp::Equal:
            clause.dateMinFileTime = spanStart;
            clause.dateMaxFileTime = spanEnd;
            break;
        case SearchClause::SizeOp::Greater:
            clause.dateMinFileTime = spanEnd + 1;
            clause.dateMaxFileTime = UINT64_MAX;
            break;
        case SearchClause::SizeOp::GreaterEqual:
            clause.dateMinFileTime = spanStart;
            clause.dateMaxFileTime = UINT64_MAX;
            break;
        case SearchClause::SizeOp::Less:
            clause.dateMinFileTime = 1;
            clause.dateMaxFileTime = (spanStart > 0) ? (spanStart - 1) : 0;
            break;
        case SearchClause::SizeOp::LessEqual:
            clause.dateMinFileTime = 1;
            clause.dateMaxFileTime = spanEnd;
            break;
    }
}

void parseNumericComparisonClause(std::wstring s, SearchClause& clause, SearchFilterType targetType) noexcept {
    clause.filterType = targetType;
    clause.sizeOp = SearchClause::SizeOp::Equal;
    clause.sizeBytes = 0;
    clause.sizeMaxBytes = UINT64_MAX;
    auto parseU64 = [](std::wstring_view sv) noexcept -> uint64_t {
        uint64_t v = 0;
        for (wchar_t ch : sv) {
            if (ch < L'0' || ch > L'9') break;
            v = v * 10ULL + static_cast<uint64_t>(ch - L'0');
        }
        return v;
    };
    const size_t rangeDots = s.find(L"..");
    const size_t rangeDash = (rangeDots == std::wstring::npos && s.size() > 1 && s[0] != L'-')
        ? s.find(L'-', 1)
        : std::wstring::npos;
    if (rangeDots != std::wstring::npos || rangeDash != std::wstring::npos) {
        const size_t splitPos = (rangeDots != std::wstring::npos) ? rangeDots : rangeDash;
        const size_t sepLen = (rangeDots != std::wstring::npos) ? 2 : 1;
        clause.sizeOp = SearchClause::SizeOp::Range;
        clause.sizeBytes = parseU64(std::wstring_view(s).substr(0, splitPos));
        clause.sizeMaxBytes = parseU64(std::wstring_view(s).substr(splitPos + sepLen));
        if (clause.sizeMaxBytes < clause.sizeBytes) {
            std::swap(clause.sizeBytes, clause.sizeMaxBytes);
        }
        return;
    }
    std::wstring_view sv(s);
    if (sv.starts_with(L">=")) {
        clause.sizeOp = SearchClause::SizeOp::GreaterEqual;
        sv.remove_prefix(2);
    } else if (sv.starts_with(L"<=")) {
        clause.sizeOp = SearchClause::SizeOp::LessEqual;
        sv.remove_prefix(2);
    } else if (sv.starts_with(L">")) {
        clause.sizeOp = SearchClause::SizeOp::Greater;
        sv.remove_prefix(1);
    } else if (sv.starts_with(L"<")) {
        clause.sizeOp = SearchClause::SizeOp::Less;
        sv.remove_prefix(1);
    } else if (sv.starts_with(L"=")) {
        clause.sizeOp = SearchClause::SizeOp::Equal;
        sv.remove_prefix(1);
    }
    clause.sizeBytes = parseU64(sv);
}

inline bool evalNumericComparison(uint64_t actual, const SearchClause& clause) noexcept {
    switch (clause.sizeOp) {
        case SearchClause::SizeOp::Equal:        return actual == clause.sizeBytes;
        case SearchClause::SizeOp::Greater:      return actual > clause.sizeBytes;
        case SearchClause::SizeOp::GreaterEqual: return actual >= clause.sizeBytes;
        case SearchClause::SizeOp::Less:         return actual < clause.sizeBytes;
        case SearchClause::SizeOp::LessEqual:    return actual <= clause.sizeBytes;
        case SearchClause::SizeOp::Range:        return actual >= clause.sizeBytes && actual <= clause.sizeMaxBytes;
    }
    return false;
}

inline bool isWordBoundaryChar(wchar_t ch) noexcept {
    return (ch >= L'a' && ch <= L'z') || (ch >= L'A' && ch <= L'Z') || (ch >= L'0' && ch <= L'9');
}

bool matchWholeWordInName(std::wstring_view name, std::wstring_view needle, bool caseSensitive) noexcept {
    if (needle.empty() || needle.size() > name.size()) return false;
    const size_t maxStart = name.size() - needle.size();
    for (size_t i = 0; i <= maxStart; ++i) {
        const bool leftOk = (i == 0) || !isWordBoundaryChar(name[i - 1]);
        if (!leftOk) continue;
        const size_t endPos = i + needle.size();
        const bool rightOk = (endPos == name.size()) || !isWordBoundaryChar(name[endPos]);
        if (!rightOk) continue;
        bool eq = true;
        for (size_t j = 0; j < needle.size(); ++j) {
            const wchar_t a = caseSensitive ? name[i + j] : fastTowLower(name[i + j]);
            const wchar_t b = caseSensitive ? needle[j] : fastTowLower(needle[j]);
            if (a != b) {
                eq = false;
                break;
            }
        }
        if (eq) return true;
    }
    return false;
}

bool matchStartsWithName(std::wstring_view name, std::wstring_view prefix, bool caseSensitive) noexcept {
    if (prefix.empty() || prefix.size() > name.size()) return false;
    for (size_t i = 0; i < prefix.size(); ++i) {
        const wchar_t a = caseSensitive ? name[i] : fastTowLower(name[i]);
        const wchar_t b = caseSensitive ? prefix[i] : fastTowLower(prefix[i]);
        if (a != b) return false;
    }
    return true;
}

bool matchEndsWithName(std::wstring_view name, std::wstring_view suffix, bool caseSensitive) noexcept {
    if (suffix.empty()) return false;
    auto checkTail = [&](std::wstring_view target) noexcept -> bool {
        if (suffix.size() > target.size()) return false;
        const size_t off = target.size() - suffix.size();
        for (size_t i = 0; i < suffix.size(); ++i) {
            const wchar_t a = caseSensitive ? target[off + i] : fastTowLower(target[off + i]);
            const wchar_t b = caseSensitive ? suffix[i] : fastTowLower(suffix[i]);
            if (a != b) return false;
        }
        return true;
    };
    if (checkTail(name)) return true;
    // 同时允许按不含扩展名的主干名匹配（如 endwith:_v2 命中 report_v2.pdf）
    const size_t dot = name.rfind(L'.');
    if (dot != std::wstring_view::npos && dot > 0) {
        return checkTail(name.substr(0, dot));
    }
    return false;
}

bool isDirectoryEmptyOnDisk(const std::wstring& dirPath) noexcept {
    if (dirPath.empty()) return false;
    std::wstring query = dirPath;
    if (query.back() != L'\\' && query.back() != L'/') {
        query.push_back(L'\\');
    }
    query.push_back(L'*');
    WIN32_FIND_DATAW fd{};
    HANDLE hFind = FindFirstFileExW(
        query.c_str(), FindExInfoBasic, &fd, FindExSearchNameMatch, nullptr, FIND_FIRST_EX_LARGE_FETCH);
    if (hFind == INVALID_HANDLE_VALUE) {
        return false;
    }
    bool empty = true;
    do {
        if (!(fd.cFileName[0] == L'.' &&
              (fd.cFileName[1] == L'\0' || (fd.cFileName[1] == L'.' && fd.cFileName[2] == L'\0')))) {
            empty = false;
            break;
        }
    } while (FindNextFileW(hFind, &fd));
    FindClose(hFind);
    return empty;
}

uint64_t computePathDepth(std::wstring_view fullPath) noexcept {
    uint64_t depth = 0;
    for (size_t i = 0; i < fullPath.size(); ++i) {
        if (fullPath[i] == L'\\' || fullPath[i] == L'/') {
            if (i + 1 < fullPath.size()) {
                ++depth;
            }
        }
    }
    return depth;
}

struct CategoryMacroSpec {
    std::wstring_view canonicalId;
    const std::wstring_view* aliases;
    size_t aliasCount;
    const std::wstring_view* extensions;
    size_t extensionCount;
};

constexpr std::wstring_view kDocMacroAliases[] = {L"doc:", L"docs:", L"document:", L"文档:"};
constexpr std::wstring_view kDocMacroExtensions[] = {
    L"doc", L"docx", L"docm", L"dot", L"dotx", L"dotm",
    L"xls", L"xlsx", L"xlsm", L"xlsb", L"xlt", L"xltx", L"xltm", L"xlam",
    L"ppt", L"pptx", L"pptm", L"pot", L"potx", L"potm", L"pps", L"ppsx", L"ppsm", L"sldx", L"sldm",
    L"pdf", L"txt", L"md", L"markdown", L"rtf", L"csv", L"tsv", L"wri",
    L"wps", L"wpt", L"et", L"ett", L"dps", L"dpt",
    L"ofd", L"xps", L"odt", L"ods", L"odp", L"ott", L"ots", L"otp", L"fodt", L"fods", L"fodp", L"wpd",
    L"vsd", L"vsdx", L"pub",
    L"pages", L"numbers", L"key",
    L"epub", L"mobi", L"azw", L"azw3", L"djvu", L"fb2", L"chm",
    L"mht", L"mhtml", L"eml", L"msg", L"one", L"xmind", L"mmap", L"opml",
    L"tex", L"bib", L"rst", L"adoc", L"org"
};

constexpr std::wstring_view kPicMacroAliases[] = {L"pic:", L"img:", L"image:", L"图片:"};
constexpr std::wstring_view kPicMacroExtensions[] = {
    L"jpg", L"jpeg", L"png", L"webp", L"gif", L"bmp", L"svg", L"ico", L"tif", L"tiff",
    L"avif", L"heic", L"heif", L"jxl",
    L"raw", L"dng", L"cr2", L"cr3", L"nef", L"arw", L"orf", L"rw2", L"raf",
    L"psd", L"psb", L"ai", L"eps", L"cdr", L"xcf", L"sketch", L"fig",
    L"tga", L"dds", L"exr", L"hdr", L"cur"
};

constexpr std::wstring_view kVideoMacroAliases[] = {L"video:", L"vid:", L"视频:"};
constexpr std::wstring_view kVideoMacroExtensions[] = {
    L"mp4", L"mkv", L"avi", L"mov", L"wmv", L"flv", L"webm", L"m4v",
    L"mpg", L"mpeg", L"m2ts", L"rm", L"rmvb", L"3gp", L"vob",
    L"asf", L"f4v", L"ogv", L"mp2", L"divx"
};

constexpr std::wstring_view kAudioMacroAliases[] = {L"audio:", L"音频:"};
constexpr std::wstring_view kAudioMacroExtensions[] = {
    L"mp3", L"wav", L"flac", L"aac", L"m4a", L"ogg", L"opus", L"wma",
    L"ape", L"alac", L"aiff", L"aif", L"amr", L"mid", L"midi", L"wv",
    L"dsf", L"dff", L"mka", L"ac3", L"m4b"
};

constexpr std::wstring_view kArchiveMacroAliases[] = {L"archive:", L"zip:", L"压缩包:"};
constexpr std::wstring_view kArchiveMacroExtensions[] = {
    L"zip", L"rar", L"7z", L"tar", L"gz", L"tgz", L"bz2", L"xz", L"zst", L"lz4",
    L"cab", L"iso", L"img", L"dmg", L"wim", L"esd",
    L"jar", L"war", L"ear", L"apk", L"ipa", L"crx", L"xpi", L"deb"
};

constexpr std::wstring_view kCodeMacroAliases[] = {L"code:", L"代码:"};
constexpr std::wstring_view kCodeMacroExtensions[] = {
    L"cpp", L"c", L"h", L"hpp", L"hxx", L"cc", L"cxx", L"inl", L"cs",
    L"rs", L"go", L"zig", L"v", L"nim", L"odin", L"d",
    L"java", L"kt", L"kts", L"scala", L"groovy", L"dart", L"swift", L"m", L"mm",
    L"ts", L"tsx", L"mts", L"cts", L"js", L"jsx", L"mjs", L"cjs",
    L"vue", L"svelte", L"astro", L"html", L"htm", L"css", L"scss", L"sass", L"less",
    L"py", L"pyw", L"pyi", L"rb", L"php", L"pl", L"pm", L"lua",
    L"sh", L"bash", L"zsh", L"ps1", L"psm1", L"psd1", L"bat", L"cmd", L"vbs", L"ahk", L"au3",
    L"sql", L"prc", L"fnc", L"trg", L"pks", L"pkb", L"pls", L"ch", L"pld", L"abap",
    L"asm", L"s", L"glsl", L"hlsl", L"wgsl",
    L"json", L"jsonc", L"json5", L"yaml", L"yml", L"toml", L"xml", L"xaml",
    L"ini", L"cfg", L"conf", L"proto", L"graphql", L"gql", L"cmake", L"gradle", L"diff", L"patch"
};

constexpr std::wstring_view kShortcutMacroAliases[] = {L"lnk:", L"shortcut:", L"shortcuts:", L"快捷方式:"};
constexpr std::wstring_view kShortcutMacroExtensions[] = {
    L"lnk", L"url", L"appref-ms", L"desklink"
};

constexpr CategoryMacroSpec kCategoryMacros[] = {
    {L"doc", kDocMacroAliases, std::size(kDocMacroAliases), kDocMacroExtensions, std::size(kDocMacroExtensions)},
    {L"image", kPicMacroAliases, std::size(kPicMacroAliases), kPicMacroExtensions, std::size(kPicMacroExtensions)},
    {L"video", kVideoMacroAliases, std::size(kVideoMacroAliases), kVideoMacroExtensions, std::size(kVideoMacroExtensions)},
    {L"audio", kAudioMacroAliases, std::size(kAudioMacroAliases), kAudioMacroExtensions, std::size(kAudioMacroExtensions)},
    {L"archive", kArchiveMacroAliases, std::size(kArchiveMacroAliases), kArchiveMacroExtensions, std::size(kArchiveMacroExtensions)},
    {L"code", kCodeMacroAliases, std::size(kCodeMacroAliases), kCodeMacroExtensions, std::size(kCodeMacroExtensions)},
    {L"shortcut", kShortcutMacroAliases, std::size(kShortcutMacroAliases), kShortcutMacroExtensions, std::size(kShortcutMacroExtensions)},
};

const CategoryMacroSpec* matchCategoryMacroToken(std::wstring_view token, size_t& outPrefixLen) noexcept {
    for (const auto& spec : kCategoryMacros) {
        for (size_t i = 0; i < spec.aliasCount; ++i) {
            const std::wstring_view alias = spec.aliases[i];
            if (startsWithAsciiOrExactNoCase(token, alias)) {
                outPrefixLen = alias.size();
                return &spec;
            }
        }
    }
    return nullptr;
}

void populateClausePinyinPattern(SearchClause& clause) {
    clause.pinyinPattern.clear();
    clause.pinyinPattern.reserve(clause.pattern.size());
    clause.isAsciiOnly = !clause.pattern.empty();
    bool hasAlpha = false;
    for (wchar_t ch : clause.pattern) {
        if (ch >= L'a' && ch <= L'z') {
            hasAlpha = true;
            clause.pinyinPattern.push_back(ch);
        } else if (ch == L'\'') {
            // 忽略拼音音节分隔符 (如 tong'xi -> tongxi)，保留连字符 '-' 以避免 e-mail / xykj-cg 失真
            continue;
        } else if (ch == L'*' || ch == L'?' || ch == L'.' || ch == L'_' || ch == L'-' ||
                   (ch >= L'0' && ch <= L'9')) {
            clause.pinyinPattern.push_back(ch);
        } else {
            clause.isAsciiOnly = false;
        }
    }
    if (!hasAlpha || clause.pinyinPattern.empty()) {
        clause.isAsciiOnly = false;
    }
}

bool eqNoCaseW(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (fastTowLower(a[i]) != fastTowLower(b[i])) return false;
    }
    return true;
}

bool isAngleSpecialOpW(std::wstring_view pfx, bool& outIsCmp) noexcept {
    while (!pfx.empty() && pfx.front() == L'!') pfx.remove_prefix(1);
    if (pfx.empty()) return false;
    const size_t prev = pfx.find_last_of(L":\xFF1A", pfx.size() - 2);
    std::wstring seg((prev == std::wstring_view::npos) ? pfx : pfx.substr(prev + 1));
    if (!seg.empty() && seg.back() == L'\xFF1A') seg.back() = L':';
    if (eqNoCaseW(seg, L"regex:") || eqNoCaseW(seg, L"r:")) { outIsCmp = false; return true; }
    static constexpr std::wstring_view kCmpOps[] = {
        L"size:", L"大小:", L"dm:", L"datemodified:", L"date:", L"modified:",
        L"日期:", L"修改日期:", L"dc:", L"datecreated:", L"创建日期:", L"len:", L"depth:", L"parents:"
    };
    for (std::wstring_view op : kCmpOps) {
        if (eqNoCaseW(seg, op)) { outIsCmp = true; return true; }
    }
    return false;
}

size_t findMatchingAngleW(std::wstring_view s, size_t openPos) noexcept {
    int depth = 1;
    bool inQ = false;
    for (size_t i = openPos + 1; i < s.size(); ++i) {
        const wchar_t ch = s[i];
        if (ch == L'"') { inQ = !inQ; continue; }
        if (inQ) continue;
        if (ch == L'<' || ch == L'>') {
            size_t sc = (i > 0 && (s[i - 1] == L'<' || s[i - 1] == L'>')) ? (i - 1) : i;
            if (sc > 0 && (s[sc - 1] == L':' || s[sc - 1] == L'\xFF1A')) {
                size_t ts = sc - 1;
                while (ts > 0 && !std::iswspace(s[ts - 1]) && s[ts - 1] != L'|' && s[ts - 1] != L'<' && s[ts - 1] != L'>') --ts;
                bool isCmp = false;
                if (isAngleSpecialOpW(s.substr(ts, sc - ts), isCmp) && isCmp) continue;
            }
        }
        if (ch == L'<') ++depth;
        else if (ch == L'>' && --depth == 0) return i;
    }
    return std::wstring_view::npos;
}

std::wstring distributeAnglePrefixW(std::wstring_view prefix, std::wstring_view inner) {
    std::vector<std::wstring_view> parts;
    for (size_t i = 0; i < inner.size();) {
        while (i < inner.size() && std::iswspace(inner[i])) ++i;
        if (i >= inner.size()) break;
        if (inner[i] == L'|') { parts.emplace_back(L"|"); ++i; continue; }
        const size_t st = i;
        bool inQ = false;
        while (i < inner.size() && (inQ || (!std::iswspace(inner[i]) && inner[i] != L'|'))) {
            if (inner[i] == L'"') inQ = !inQ;
            ++i;
        }
        if (i > st) parts.push_back(inner.substr(st, i - st));
    }
    const bool pureNeg = (prefix == L"!");
    const bool deMorgan = pureNeg && std::any_of(parts.begin(), parts.end(), [](std::wstring_view p) {
        return p == L"|" || eqNoCaseW(p, L"OR");
    });
    std::wstring out;
    for (std::wstring_view p : parts) {
        if (p == L"|" || eqNoCaseW(p, L"OR")) {
            if (!deMorgan) { if (!out.empty() && out.back() != L' ') out.push_back(L' '); out.append(L"| "); }
            continue;
        }
        if (!out.empty() && out.back() != L' ') out.push_back(L' ');
        out.append(prefix);
        out.append(p);
    }
    return out;
}

std::wstring expandEverythingAngleGroups(std::wstring_view input, int depth = 0) {
    if (depth >= 8 || input.find(L'<') == std::wstring_view::npos) return std::wstring(input);
    std::wstring out;
    out.reserve(input.size());
    auto emitExpanded = [&](size_t openPos, std::wstring_view pfx, size_t& cursor) -> bool {
        const size_t closePos = findMatchingAngleW(input, openPos);
        if (closePos == std::wstring_view::npos) return false;
        const std::wstring inner = expandEverythingAngleGroups(input.substr(openPos + 1, closePos - openPos - 1), depth + 1);
        const std::wstring body = pfx.empty() ? inner : distributeAnglePrefixW(pfx, inner);
        if (!body.empty()) {
            if (!out.empty() && out.back() != L' ') out.push_back(L' ');
            out.append(body);
        }
        cursor = closePos + 1;
        if (cursor < input.size() && !std::iswspace(input[cursor]) && input[cursor] != L'|') out.push_back(L' ');
        return true;
    };
    for (size_t i = 0; i < input.size();) {
        if (std::iswspace(input[i])) {
            if (!out.empty() && out.back() != L' ') out.push_back(L' ');
            while (i < input.size() && std::iswspace(input[i])) ++i;
            continue;
        }
        if (input[i] == L'|') {
            if (!out.empty() && out.back() != L' ') out.push_back(L' ');
            out.append(L"| "); ++i; continue;
        }
        if (input[i] == L'"') {
            const size_t st = i++;
            while (i < input.size() && input[i] != L'"') ++i;
            if (i < input.size()) ++i;
            out.append(input.substr(st, i - st));
            if (i < input.size() && input[i] == L'<') out.push_back(L' ');
            continue;
        }
        if (input[i] == L'<') {
            if (!emitExpanded(i, {}, i)) out.push_back(input[i++]);
            continue;
        }
        const size_t ts = i;
        bool inQ = false, handled = false;
        while (i < input.size()) {
            const wchar_t ch = input[i];
            if (ch == L'"') {
                inQ = !inQ;
                ++i;
                if (!inQ && i < input.size() && input[i] == L'<') {
                    out.append(input.substr(ts, i - ts)); out.push_back(L' '); handled = true; break;
                }
                continue;
            }
            if (!inQ) {
                if (std::iswspace(ch) || ch == L'|') break;
                if (ch == L':' || ch == L'\xFF1A') {
                    const std::wstring_view pfx = input.substr(ts, i - ts + 1);
                    bool isCmp = false;
                    if (isAngleSpecialOpW(pfx, isCmp)) {
                        ++i;
                        while (i < input.size() && (inQ || !std::iswspace(input[i]))) {
                            if (input[i] == L'"') inQ = !inQ;
                            ++i;
                        }
                        break;
                    }
                    if (i + 1 < input.size() && input[i + 1] == L'<' && emitExpanded(i + 1, pfx, i)) {
                        handled = true; break;
                    }
                }
                if (ch == L'<' && i == ts + 1 && input[ts] == L'!' && emitExpanded(i, L"!", i)) {
                    handled = true; break;
                }
            }
            ++i;
        }
        if (!handled && i > ts) out.append(input.substr(ts, i - ts));
    }
    while (!out.empty() && std::iswspace(out.back())) out.pop_back();
    return out;
}

SearchClause parseSingleToken(const RawQueryToken& rawTok, const SearchParseOptions& options) {
    SearchClause clause;
    std::wstring token = rawTok.text;
    if (token.empty()) return clause;

    auto finalizeLit = [&](std::wstring& t, bool doPinyin, bool noWild = false) {
        t = normalizePathSeparators(t);
        clause.rawPattern = t;
        clause.pattern = SearchExpression::normalize(t);
        clause.hasWildcard = !noWild &&
            (clause.pattern.find(L'*') != std::wstring::npos || clause.pattern.find(L'?') != std::wstring::npos);
        if (doPinyin) populateClausePinyinPattern(clause);
    };

    if (rawTok.quotedLiteral) {
        if (isDrivePathStart(token) || isUncPathStart(token)) {
            clause.filterType = SearchFilterType::Path;
        }
        finalizeLit(token, true);
        return clause;
    }

    normalizeFullwidthOperatorColon(token);

    if (token.front() == L'!' && token.size() > 1) {
        clause.isNegated = true;
        token.erase(0, 1);
        if (token.size() >= 2 && token.front() == L'"' && token.back() == L'"') {
            stripOuterQuotes(token);
            finalizeLit(token, true);
            return clause;
        }
    }

    auto startsWithNoCase = [](const std::wstring& str, std::wstring_view prefix) noexcept -> bool {
        return startsWithAsciiOrExactNoCase(str, prefix);
    };

    if (token.size() >= 2 && std::iswalpha(token[0]) && token[1] == L':') {
        if (token.size() == 2) {
            clause.filterType = SearchFilterType::Drive;
            clause.driveLetter = static_cast<wchar_t>(std::towupper(token[0]));
            return clause;
        } else if (token[2] == L'\\' || token[2] == L'/') {
            clause.filterType = SearchFilterType::Path;
            stripOuterQuotes(token);
            finalizeLit(token, false);
            return clause;
        }
    }

    if (isUncPathStart(token)) {
        clause.filterType = SearchFilterType::Path;
        stripOuterQuotes(token);
        finalizeLit(token, false);
        return clause;
    }

    // Everything 1.4 多修饰符循环剥离（支持 nopath:/nocase:/nowfn:/noww:/wildcards:/nowildcards:/
    // nodiacritics:/noascii:/utf8:/noregex:/infolder:/nosubfolders:/child:/startwith:path: 等任意堆叠）
    enum class ModPath { Default, ForcePath, ForceNoPath };
    enum class ModGran { Default, Exact, WholeWord, StartsWith, EndsWith };
    enum class ModScope { Default, FileOnly, FolderOnly, Parent, Child };
    ModPath modPath = ModPath::Default;
    ModGran modGran = ModGran::Default;
    ModScope modScope = ModScope::Default;
    bool modForceCase = false, modNoWildcards = false, modStrippedAny = false;

    auto consumeMod = [&](std::wstring_view pfx) -> bool {
        if (!startsWithNoCase(token, pfx)) return false;
        token.erase(0, pfx.size());
        normalizeFullwidthOperatorColon(token);
        modStrippedAny = true;
        return true;
    };

    for (int guard = 0; guard < 16 && !token.empty(); ++guard) {
        if (token.front() == L'"' || isDrivePathStart(token) || isUncPathStart(token) ||
            (token.size() == 2 && std::iswalpha(token[0]) && token[1] == L':')) break;
        if (consumeMod(L"path:") || consumeMod(L"路径:")) { modPath = ModPath::ForcePath; continue; }
        if (consumeMod(L"nopath:")) { modPath = ModPath::ForceNoPath; continue; }
        if (consumeMod(L"case:") || consumeMod(L"cs:")) { modForceCase = true; continue; }
        if (consumeMod(L"nocase:")) { modForceCase = false; continue; }
        if (consumeMod(L"wildcards:")) { modNoWildcards = false; continue; }
        if (consumeMod(L"nowildcards:")) { modNoWildcards = true; continue; }
        if (consumeMod(L"exact:") || consumeMod(L"wfn:") || consumeMod(L"wholefilename:")) { modGran = ModGran::Exact; continue; }
        if (consumeMod(L"nowfn:") || consumeMod(L"nowholefilename:")) { modGran = ModGran::Default; continue; }
        if (consumeMod(L"ww:") || consumeMod(L"wholeword:")) { modGran = ModGran::WholeWord; continue; }
        if (consumeMod(L"noww:") || consumeMod(L"nowholeword:")) { modGran = ModGran::Default; continue; }
        if (consumeMod(L"startwith:") || consumeMod(L"startswith:")) { modGran = ModGran::StartsWith; continue; }
        if (consumeMod(L"endwith:") || consumeMod(L"endswith:")) { modGran = ModGran::EndsWith; continue; }
        if (consumeMod(L"infolder:") || consumeMod(L"nosubfolders:") || consumeMod(L"parent:") || consumeMod(L"p:")) { modScope = ModScope::Parent; continue; }
        if (consumeMod(L"child:")) { modScope = ModScope::Child; continue; }
        if (consumeMod(L"file:") || consumeMod(L"files:") || consumeMod(L"文件:")) { modScope = ModScope::FileOnly; continue; }
        if (consumeMod(L"folder:") || consumeMod(L"folders:") || consumeMod(L"dir:") || consumeMod(L"文件夹:") || consumeMod(L"目录:")) { modScope = ModScope::FolderOnly; continue; }
        if (consumeMod(L"diacritics:") || consumeMod(L"nodiacritics:") || consumeMod(L"ascii:") || consumeMod(L"noascii:") || consumeMod(L"utf8:") || consumeMod(L"noregex:")) continue;
        break;
    }

    if (startsWithNoCase(token, L"ext:") || startsWithNoCase(token, L"后缀:")) {
        clause.filterType = SearchFilterType::Extension;
        std::wstring exts = token.substr(startsWithNoCase(token, L"ext:") ? 4 : 3);
        stripOuterQuotes(exts);
        size_t start = 0;
        while (start < exts.size()) {
            size_t end = exts.find_first_of(L";,|", start);
            if (end == std::wstring::npos) end = exts.size();
            std::wstring ext = SearchExpression::normalize(exts.substr(start, end - start));
            if (!ext.empty()) {
                if (ext.front() == L'.') ext.erase(0, 1);
                if (!ext.empty()) clause.extList.push_back(std::move(ext));
            }
            start = end + 1;
        }
        return clause;
    } else if (size_t macroPrefixLen = 0; const CategoryMacroSpec* macroSpec = matchCategoryMacroToken(token, macroPrefixLen)) {
        clause.filterType = SearchFilterType::Extension;
        clause.extList.reserve(macroSpec->extensionCount);
        for (size_t mi = 0; mi < macroSpec->extensionCount; ++mi) {
            clause.extList.emplace_back(macroSpec->extensions[mi]);
        }
        return clause;
    } else if (startsWithNoCase(token, L"regex:") || startsWithNoCase(token, L"r:")) {
        clause.filterType = SearchFilterType::Regex;
        token = token.substr((token[0] == L'r' || token[0] == L'R') && token[1] == L':' ? 2 : 6);
        stripOuterQuotes(token);
        if (token.size() > tools3000::service::search_limits::MaxRegexCharacters) {
            clause.rawPattern = token;
            clause.regexObj = std::nullopt;
            clause.linearRegex.reset();
            clause.regexInvalid = true;
            return clause;
        }
        // Primary (`HIGH-14`): compile into Rust linear-time O(N) Thompson NFA engine
        // (`t3k_rs_regex_compile`), immune to catastrophic backtracking ReDoS and stack overflow.
        uint32_t compileStatus = 0;
        if (!token.empty()) {
            T3kRegexHandle* rawHandle = t3k_rs_regex_compile(
                reinterpret_cast<const uint16_t*>(token.data()),
                token.size(),
                (options.caseSensitive || modForceCase) ? 1u : 0u,
                &compileStatus);
            if (rawHandle != nullptr) {
                clause.linearRegex = std::shared_ptr<T3kRegexHandle>(
                    rawHandle,
                    [](T3kRegexHandle* h) noexcept {
                        if (h != nullptr) {
                            t3k_rs_regex_free(h);
                        }
                    });
            }
        }
        if (!clause.linearRegex) {
            if (!token.empty() && compileStatus == 0) {
                clause.regexObj = std::nullopt;
                clause.regexInvalid = true;
            } else {
                try {
                    const auto regexFlags = (options.caseSensitive || modForceCase)
                        ? std::regex::optimize
                        : (std::regex::icase | std::regex::optimize);
                    clause.regexObj = std::wregex(token, regexFlags);
                } catch (...) {
                    clause.regexObj = std::nullopt;
                    clause.regexInvalid = true;
                }
            }
        }
        clause.rawPattern = token;
        return clause;
    } else if (startsWithNoCase(token, L"empty:")) {
        clause.filterType = SearchFilterType::Empty;
        token = token.substr(6);
        stripOuterQuotes(token);
        return clause;
    } else if (startsWithNoCase(token, L"len:")) {
        std::wstring spec = token.substr(4);
        stripOuterQuotes(spec);
        parseNumericComparisonClause(std::move(spec), clause, SearchFilterType::NameLength);
        return clause;
    } else if (startsWithNoCase(token, L"depth:") || startsWithNoCase(token, L"parents:")) {
        const size_t colonPos = token.find(L':');
        std::wstring spec = (colonPos != std::wstring::npos) ? token.substr(colonPos + 1) : std::wstring();
        stripOuterQuotes(spec);
        parseNumericComparisonClause(std::move(spec), clause, SearchFilterType::PathDepth);
        return clause;
    } else if (startsWithNoCase(token, L"content:") || startsWithNoCase(token, L"内容:") ||
               startsWithNoCase(token, L"文档内容:") ||
               (startsWithNoCase(token, L"c:") && token.size() > 2 && token[2] != L'\\' && token[2] != L'/')) {
        clause.filterType = SearchFilterType::Content;
        if (startsWithNoCase(token, L"content:")) token = token.substr(8);
        else if (startsWithNoCase(token, L"文档内容:")) token = token.substr(5);
        else if (startsWithNoCase(token, L"内容:")) token = token.substr(3);
        else token = token.substr(2);
        stripOuterQuotes(token);
        clause.rawPattern = token;
        clause.pattern = SearchExpression::normalize(token);
        clause.hasWildcard = !modNoWildcards &&
            (clause.pattern.find(L'*') != std::wstring::npos || clause.pattern.find(L'?') != std::wstring::npos);
        return clause;
    } else if (startsWithNoCase(token, L"pinyin:") || startsWithNoCase(token, L"py:")) {
        clause.filterType = SearchFilterType::PinyinOnly;
        token = token.substr((token[0] == L'p' || token[0] == L'P') && (token[1] == L'y' || token[1] == L'Y') ? 3 : 7);
        stripOuterQuotes(token);
    } else if (startsWithNoCase(token, L"nopy:")) {
        clause.filterType = SearchFilterType::NoPinyin;
        token = token.substr(5);
        stripOuterQuotes(token);
    } else if (startsWithNoCase(token, L"dm:") || startsWithNoCase(token, L"datemodified:") ||
               startsWithNoCase(token, L"date:") || startsWithNoCase(token, L"modified:") ||
               startsWithNoCase(token, L"日期:") || startsWithNoCase(token, L"修改日期:")) {
        const size_t colonPos = token.find(L':');
        std::wstring spec = (colonPos != std::wstring::npos) ? token.substr(colonPos + 1) : std::wstring();
        stripOuterQuotes(spec);
        parseDateFilterClause(std::move(spec), clause, SearchFilterType::DateModified);
        return clause;
    } else if (startsWithNoCase(token, L"dc:") || startsWithNoCase(token, L"datecreated:") ||
               startsWithNoCase(token, L"创建日期:")) {
        const size_t colonPos = token.find(L':');
        std::wstring spec = (colonPos != std::wstring::npos) ? token.substr(colonPos + 1) : std::wstring();
        stripOuterQuotes(spec);
        parseDateFilterClause(std::move(spec), clause, SearchFilterType::DateCreated);
        return clause;
    } else if (startsWithNoCase(token, L"size:") || startsWithNoCase(token, L"大小:")) {
        clause.filterType = SearchFilterType::Size;
        const size_t colonPos = token.find(L':');
        std::wstring s = (colonPos != std::wstring::npos) ? token.substr(colonPos + 1) : std::wstring();
        stripOuterQuotes(s);
        const auto parseSizeValue = [](const std::wstring& expr) -> uint64_t {
            std::wstring clean = SearchExpression::normalize(expr);
            if (clean == L"empty" || clean == L"0") return 0ULL;
            if (clean == L"tiny") return 10ULL * 1024ULL;
            if (clean == L"small") return 100ULL * 1024ULL;
            if (clean == L"medium") return 1024ULL * 1024ULL;
            if (clean == L"large") return 16ULL * 1024ULL * 1024ULL;
            if (clean == L"huge" || clean == L"gigantic") return 128ULL * 1024ULL * 1024ULL;
            double num = 0.0;
            size_t idx = 0;
            try {
                num = std::stod(clean, &idx);
            } catch (...) {
                num = 0.0;
            }
            std::wstring unit = SearchExpression::normalize(clean.substr(idx));
            uint64_t multiplier = 1ULL;
            if (unit == L"kb" || unit == L"k") {
                multiplier = 1024ULL;
            } else if (unit == L"mb" || unit == L"m") {
                multiplier = 1024ULL * 1024ULL;
            } else if (unit == L"gb" || unit == L"g") {
                multiplier = 1024ULL * 1024ULL * 1024ULL;
            } else if (unit == L"tb" || unit == L"t") {
                multiplier = 1024ULL * 1024ULL * 1024ULL * 1024ULL;
            }
            return static_cast<uint64_t>(num * static_cast<double>(multiplier));
        };

        const size_t rangeDots = s.find(L"..");
        const size_t rangeDash = (rangeDots == std::wstring::npos && s.size() > 2 && s[0] != L'-')
            ? s.find(L'-', 1)
            : std::wstring::npos;
        if (rangeDots != std::wstring::npos || rangeDash != std::wstring::npos) {
            const size_t splitPos = (rangeDots != std::wstring::npos) ? rangeDots : rangeDash;
            const size_t sepLen = (rangeDots != std::wstring::npos) ? 2 : 1;
            clause.sizeOp = SearchClause::SizeOp::Range;
            clause.sizeBytes = parseSizeValue(s.substr(0, splitPos));
            clause.sizeMaxBytes = parseSizeValue(s.substr(splitPos + sepLen));
            if (clause.sizeMaxBytes < clause.sizeBytes) {
                std::swap(clause.sizeBytes, clause.sizeMaxBytes);
            }
            return clause;
        }

        if (s.starts_with(L">=")) {
            clause.sizeOp = SearchClause::SizeOp::GreaterEqual;
            s = s.substr(2);
        } else if (s.starts_with(L"<=")) {
            clause.sizeOp = SearchClause::SizeOp::LessEqual;
            s = s.substr(2);
        } else if (s.starts_with(L">")) {
            clause.sizeOp = SearchClause::SizeOp::Greater;
            s = s.substr(1);
        } else if (s.starts_with(L"<")) {
            clause.sizeOp = SearchClause::SizeOp::Less;
            s = s.substr(1);
        } else if (s.starts_with(L"=")) {
            clause.sizeOp = SearchClause::SizeOp::Equal;
            s = s.substr(1);
        } else {
            const std::wstring cleanPreset = SearchExpression::normalize(s);
            static constexpr struct { std::wstring_view k; SearchClause::SizeOp op; uint64_t lo; uint64_t hi; } kSizePresets[] = {
                {L"empty", SearchClause::SizeOp::Equal, 0ULL, UINT64_MAX},
                {L"tiny", SearchClause::SizeOp::Range, 1ULL, 10ULL * 1024ULL},
                {L"small", SearchClause::SizeOp::Range, 10ULL * 1024ULL, 100ULL * 1024ULL},
                {L"medium", SearchClause::SizeOp::Range, 100ULL * 1024ULL, 16ULL * 1024ULL * 1024ULL},
                {L"large", SearchClause::SizeOp::Range, 16ULL * 1024ULL * 1024ULL, 128ULL * 1024ULL * 1024ULL},
                {L"huge", SearchClause::SizeOp::GreaterEqual, 128ULL * 1024ULL * 1024ULL, UINT64_MAX},
                {L"gigantic", SearchClause::SizeOp::GreaterEqual, 128ULL * 1024ULL * 1024ULL, UINT64_MAX},
            };
            for (const auto& pr : kSizePresets) {
                if (cleanPreset == pr.k) {
                    clause.sizeOp = pr.op; clause.sizeBytes = pr.lo; clause.sizeMaxBytes = pr.hi;
                    return clause;
                }
            }
            clause.sizeOp = SearchClause::SizeOp::Equal;
        }

        clause.sizeBytes = parseSizeValue(s);
        return clause;
    } else if (modStrippedAny) {
        stripOuterQuotes(token);
        token = normalizePathSeparators(token);
        if (modScope == ModScope::Parent) {
            clause.filterType = SearchFilterType::Parent;
            while (!token.empty() && token.back() == L'\\') token.pop_back();
            if (token.size() == 2 && std::iswalpha(token[0]) && token[1] == L':') clause.parentDriveRootOnly = true;
        } else if (modScope == ModScope::Child) {
            if (clause.isNegated && token.empty()) { clause.isNegated = false; clause.filterType = SearchFilterType::Empty; }
            else { clause.filterType = SearchFilterType::FolderOnly; }
            return clause;
        } else if (modPath == ModPath::ForcePath) {
            clause.filterType = SearchFilterType::Path;
            if (modGran == ModGran::StartsWith && !token.empty() && token.back() != L'*') token.push_back(L'*');
            else if (modGran == ModGran::EndsWith && !token.empty() && token.front() != L'*') token.insert(token.begin(), L'*');
        } else if (modGran == ModGran::Exact) { clause.filterType = SearchFilterType::Exact; }
        else if (modGran == ModGran::WholeWord) { clause.filterType = SearchFilterType::WholeWord; }
        else if (modGran == ModGran::StartsWith) { clause.filterType = SearchFilterType::StartsWith; }
        else if (modGran == ModGran::EndsWith) { clause.filterType = SearchFilterType::EndsWith; }
        else if (modScope == ModScope::FileOnly) { clause.filterType = SearchFilterType::FileOnly; }
        else if (modScope == ModScope::FolderOnly) { clause.filterType = SearchFilterType::FolderOnly; }
        else if (modPath == ModPath::ForceNoPath) {
            if (modForceCase && !options.matchPath && token.find_first_of(L"*?") == std::wstring::npos) {
                clause.filterType = SearchFilterType::CaseSensitive;
                finalizeLit(token, false, true);
                return clause;
            }
            clause.filterType = SearchFilterType::Exact;
            if (!modNoWildcards && !token.empty() && token.find_first_of(L"*?") == std::wstring::npos) {
                token = L"*" + token + L"*";
            }
        } else if (modForceCase) {
            clause.filterType = SearchFilterType::CaseSensitive;
            finalizeLit(token, false, modNoWildcards);
            return clause;
        } else if (isDrivePathStart(token) || isUncPathStart(token)) {
            clause.filterType = SearchFilterType::Path;
        } else if (token.size() == 2 && std::iswalpha(token[0]) && token[1] == L':') {
            clause.filterType = SearchFilterType::Drive;
            clause.driveLetter = static_cast<wchar_t>(std::towupper(token[0]));
            return clause;
        }
    }

    stripOuterQuotes(token);
    finalizeLit(token, true, modNoWildcards);
    return clause;
}

bool groupRequiresDiskStat(const SearchOrGroup& group) noexcept {
    for (const auto& clause : group.clauses) {
        if (clause.filterType == SearchFilterType::Size ||
            clause.filterType == SearchFilterType::DateModified ||
            clause.filterType == SearchFilterType::DateCreated ||
            clause.filterType == SearchFilterType::Empty) {
            return true;
        }
    }
    return false;
}

bool isPureSuffixWildcardPattern(std::wstring_view pat) noexcept {
    if (pat.size() < 3 || pat[0] != L'*' || pat[1] != L'.') {
        return false;
    }
    for (size_t i = 2; i < pat.size(); ++i) {
        const wchar_t c = pat[i];
        if (c == L'*' || c == L'?' || c == L'\\' || c == L'/' || c == L':') {
            return false;
        }
    }
    return true;
}

bool isPositivePureExtensionClause(const SearchClause& clause) noexcept {
    if (clause.isNegated) return false;
    if (clause.filterType == SearchFilterType::Extension) {
        return !clause.extList.empty();
    }
    if (clause.filterType == SearchFilterType::None ||
        clause.filterType == SearchFilterType::FileOnly ||
        clause.filterType == SearchFilterType::CaseSensitive ||
        clause.filterType == SearchFilterType::NoPinyin) {
        return isPureSuffixWildcardPattern(clause.rawPattern);
    }
    return false;
}

bool isClauseSeparableForDir(const SearchClause& clause) noexcept {
    if (!clause.matchFullPath || clause.pattern.empty() || clause.hasWildcard || clause.hasPathSeparator) {
        return false;
    }
    if (clause.rawPattern.find(L':') != std::wstring::npos) {
        return false;
    }
    switch (clause.filterType) {
        case SearchFilterType::Path:
        case SearchFilterType::None:
        case SearchFilterType::NoPinyin:
        case SearchFilterType::CaseSensitive:
        case SearchFilterType::FileOnly:
        case SearchFilterType::FolderOnly:
            return true;
        default:
            return false;
    }
}

bool isClauseRecordLocalOnly(const SearchClause& clause) noexcept {
    switch (clause.filterType) {
        case SearchFilterType::Extension:
        case SearchFilterType::Drive:
        case SearchFilterType::Exact:
        case SearchFilterType::WholeWord:
        case SearchFilterType::StartsWith:
        case SearchFilterType::EndsWith:
        case SearchFilterType::NameLength:
        case SearchFilterType::Content:
            return true;
        case SearchFilterType::PinyinOnly:
            return !clause.matchFullPath && !clause.hasPathSeparator;
        case SearchFilterType::FileOnly:
        case SearchFilterType::FolderOnly:
            return clause.pattern.empty() || !clause.matchFullPath || isPureSuffixWildcardPattern(clause.rawPattern);
        case SearchFilterType::None:
        case SearchFilterType::NoPinyin:
        case SearchFilterType::CaseSensitive:
            return !clause.matchFullPath || isPureSuffixWildcardPattern(clause.rawPattern);
        case SearchFilterType::Regex:
            return !clause.matchFullPath;
        default:
            return false;
    }
}

} // namespace

void SearchExpression::recomputePathRequirement(const SearchParseOptions& options) {
    m_requiresFullPath = options.matchPath;
    m_hasRegexClause = false;

    for (auto& group : m_orGroups) {
        for (auto& clause : group.clauses) {
            clause.matchFullPath = false;
            clause.hasSlashPreFilter = false;
            clause.slashAllowBranchA = false;
            clause.slashAllowBranchB = false;
            clause.slashLeafCaseSensitive = false;
            clause.slashLeafAllowPinyin = false;
            clause.slashBranchADirMask = 0;
            clause.slashBranchBDirMask = 0;
            clause.slashLeafPrefix.clear();
            clause.slashLeafSuffix.clear();
            clause.slashLeafContains.clear();

            if (clause.filterType == SearchFilterType::Regex) {
                m_hasRegexClause = true;
                // 正则表达式中单个 '\' 多为转义符（如 \d、\.），仅连续 "\\" 或 '/' 视为路径分隔符
                clause.hasPathSeparator =
                    (clause.rawPattern.find(L"\\\\") != std::wstring::npos) ||
                    (clause.rawPattern.find(L'/') != std::wstring::npos);
            } else {
                clause.hasPathSeparator =
                    (clause.rawPattern.find(L'\\') != std::wstring::npos) ||
                    (clause.rawPattern.find(L'/') != std::wstring::npos);
            }
            clause.isCaselessPattern =
                !clause.hasWildcard && computeIsCaselessPattern(clause.pattern);

            if (clause.filterType == SearchFilterType::Content ||
                clause.filterType == SearchFilterType::Extension ||
                clause.filterType == SearchFilterType::Drive ||
                clause.filterType == SearchFilterType::Exact ||
                clause.filterType == SearchFilterType::WholeWord ||
                clause.filterType == SearchFilterType::StartsWith ||
                clause.filterType == SearchFilterType::EndsWith ||
                clause.filterType == SearchFilterType::NameLength) {
                continue;
            }
            if (clause.filterType == SearchFilterType::Size ||
                clause.filterType == SearchFilterType::DateModified ||
                clause.filterType == SearchFilterType::DateCreated ||
                clause.filterType == SearchFilterType::Empty ||
                clause.filterType == SearchFilterType::PathDepth) {
                // 磁盘属性/路径深度过滤仅在需要时回溯完整路径，绝不污染其他普通词子的路径匹配语义
                m_requiresFullPath = true;
                continue;
            }
            if (clause.filterType == SearchFilterType::Path ||
                clause.filterType == SearchFilterType::Parent) {
                clause.matchFullPath = true;
                m_requiresFullPath = true;
                continue;
            }
            if (clause.filterType == SearchFilterType::PinyinOnly) {
                if (clause.hasPathSeparator) {
                    clause.matchFullPath = true;
                    m_requiresFullPath = true;
                }
                continue;
            }
            if (clause.filterType == SearchFilterType::Regex) {
                if (options.matchPath || clause.hasPathSeparator ||
                    (clause.isNegated && !clause.rawPattern.empty())) {
                    clause.matchFullPath = true;
                    m_requiresFullPath = true;
                }
                continue;
            }

            const bool pureSuffixWildcard = isPureSuffixWildcardPattern(clause.rawPattern);
            if (pureSuffixWildcard || clause.pattern.empty()) {
                // 纯后缀通配符（如 *.exe、!*.log）或空过滤词（如裸 file:/folder:）仅作用于叶节点，不触发全路径匹配
                continue;
            }

            // 严格遵守 options.matchPath（对齐 Everything 规范，彻底修复 #122）：
            // 多词空格查询在 matchPath == false 时绝不强行提升为全路径匹配；
            // 仅当显式开启 matchPath、含路径分隔符、含跨路径通配符或为取反排除词（仅作用于该子句自身）时开启。
            if (options.matchPath ||
                clause.hasPathSeparator ||
                clause.hasWildcard ||
                clause.isNegated) {
                clause.matchFullPath = true;
                m_requiresFullPath = true;
            }
        }
    }

    m_hasPureExtensionGroup = false;
    m_hasFolderOnlyFilter = false;
    for (const auto& grp : m_orGroups) {
        for (const auto& c : grp.clauses) {
            if (!c.isNegated && c.filterType == SearchFilterType::FolderOnly) {
                m_hasFolderOnlyFilter = true;
                break;
            }
        }
        if (m_hasFolderOnlyFilter) break;
    }
    if (m_orGroups.size() >= 2) {
        for (const auto& grp : m_orGroups) {
            if (grp.clauses.empty()) continue;
            bool allPureExt = true;
            for (const auto& c : grp.clauses) {
                if (!isPositivePureExtensionClause(c)) {
                    allPureExt = false;
                    break;
                }
            }
            if (allPureExt) {
                m_hasPureExtensionGroup = true;
                break;
            }
        }
    }

    m_separableGroupMask = 0;
    m_negatedSeparableGroupMask = 0;
    m_dirFileSatisfiedMask = 0;
    m_dirFolderSatisfiedMask = 0;
    m_slashDirPredicates.clear();
    m_slashPredicateMask = 0;
    m_fullySeparable = false;

    const size_t groupCount = std::min<size_t>(m_orGroups.size(), 64);
    for (size_t g = 0; g < groupCount; ++g) {
        const auto& group = m_orGroups[g];
        if (group.clauses.empty() || groupRequiresDiskStat(group)) {
            continue;
        }
        const uint64_t bit = (1ULL << g);
        if (group.clauses.size() == 1) {
            const auto& c = group.clauses[0];
            if (isClauseSeparableForDir(c)) {
                if (c.isNegated) {
                    if (c.filterType == SearchFilterType::None ||
                        c.filterType == SearchFilterType::Path ||
                        c.filterType == SearchFilterType::NoPinyin ||
                        c.filterType == SearchFilterType::CaseSensitive) {
                        m_separableGroupMask |= bit;
                        m_negatedSeparableGroupMask |= bit;
                    }
                } else {
                    m_separableGroupMask |= bit;
                    if (c.filterType != SearchFilterType::FolderOnly) {
                        m_dirFileSatisfiedMask |= bit;
                    }
                    if (c.filterType != SearchFilterType::FileOnly) {
                        m_dirFolderSatisfiedMask |= bit;
                    }
                }
            } else if (isClauseRecordLocalOnly(c)) {
                m_separableGroupMask |= bit;
            }
        } else {
            bool allPositiveSeparableOrLocal = true;
            bool hasSeparable = false;
            for (const auto& c : group.clauses) {
                if (c.isNegated) {
                    allPositiveSeparableOrLocal = false;
                    break;
                }
                if (isClauseSeparableForDir(c)) {
                    if (c.filterType == SearchFilterType::FolderOnly ||
                        c.filterType == SearchFilterType::FileOnly) {
                        // 多子句 OR 组共享单一 group bit，若包含仅限文件或仅限目录的路径子句，回退至逐子句精确匹配以防跨类型串位
                        allPositiveSeparableOrLocal = false;
                        break;
                    }
                    hasSeparable = true;
                } else if (!isClauseRecordLocalOnly(c)) {
                    allPositiveSeparableOrLocal = false;
                    break;
                }
            }
            if (allPositiveSeparableOrLocal) {
                m_separableGroupMask |= bit;
                if (hasSeparable) {
                    m_dirFileSatisfiedMask |= bit;
                    m_dirFolderSatisfiedMask |= bit;
                }
            }
        }
    }

    // `U-05`: Precompile slash-separated path fragment clauses (`A\B\C`, `gzml\user`, `*gzml*\*user*`,
    // `parent:src\service`, etc.) into ancestor directory bitmask predicates + leaf name
    // prefix/suffix/contains checks (with CJK Pinyin awareness) so non-matching records are rejected
    // in O(1) without `buildFullPath`.
    if (m_requiresFullPath) {
        size_t nextPredBit = groupCount;
        auto isAsciiAlphaCandidate = [](std::wstring_view s) noexcept {
            bool hasAlpha = false;
            for (wchar_t ch : s) {
                if (ch >= 0x80) return false;
                if ((ch >= L'a' && ch <= L'z') || (ch >= L'A' && ch <= L'Z')) {
                    hasAlpha = true;
                }
            }
            return hasAlpha;
        };

        auto allocDirPred = [&](DirSegMatchOp op,
                                std::wstring_view needle,
                                bool cs,
                                bool allowPy,
                                bool forcePy,
                                uint64_t& outMask) -> bool {
            if (needle.empty()) {
                return true;
            }
            const bool isDriveToken =
                needle.size() == 2 && std::iswalpha(needle[0]) && needle[1] == L':';
            const bool effectiveCs = isDriveToken ? false : cs;
            std::wstring storedNeedle = effectiveCs ? std::wstring(needle) : normalize(needle);
            const bool effectiveAllowPy =
                !effectiveCs && !isDriveToken && allowPy && isAsciiAlphaCandidate(storedNeedle);
            const bool effectiveForcePy = effectiveAllowPy && forcePy;
            for (const auto& existing : m_slashDirPredicates) {
                if (existing.op == op &&
                    existing.caseSensitive == effectiveCs &&
                    existing.allowPinyin == effectiveAllowPy &&
                    existing.forcePinyin == effectiveForcePy &&
                    existing.needle == storedNeedle) {
                    outMask |= (1ULL << existing.bitIndex);
                    return true;
                }
            }
            if (nextPredBit >= 64) {
                return false;
            }
            const uint8_t bitIdx = static_cast<uint8_t>(nextPredBit++);
            m_slashDirPredicates.push_back(DirSegmentPredicate{
                op,
                effectiveCs,
                effectiveAllowPy,
                effectiveForcePy,
                bitIdx,
                std::move(storedNeedle),
            });
            const uint64_t bitMask = (1ULL << bitIdx);
            m_slashPredicateMask |= bitMask;
            outMask |= bitMask;
            return true;
        };

        auto splitBackslashSegments = [](std::wstring_view pat) {
            std::vector<std::wstring_view> segs;
            segs.reserve(4);
            size_t start = 0;
            while (true) {
                const size_t pos = pat.find(L'\\', start);
                if (pos == std::wstring_view::npos) {
                    segs.push_back(pat.substr(start));
                    break;
                }
                segs.push_back(pat.substr(start, pos - start));
                start = pos + 1;
            }
            return segs;
        };

        auto extractWildcardFreeRuns = [](std::wstring_view seg) {
            std::vector<std::wstring_view> runs;
            size_t i = 0;
            while (i < seg.size()) {
                while (i < seg.size() && (seg[i] == L'*' || seg[i] == L'?')) ++i;
                const size_t start = i;
                while (i < seg.size() && seg[i] != L'*' && seg[i] != L'?') ++i;
                if (i > start) {
                    runs.push_back(seg.substr(start, i - start));
                }
            }
            return runs;
        };

        auto extractLongestWildcardFreeRun = [&](std::wstring_view seg) -> std::wstring_view {
            std::wstring_view best{};
            for (std::wstring_view run : extractWildcardFreeRuns(seg)) {
                if (run.size() > best.size()) {
                    best = run;
                }
            }
            return best;
        };

        for (auto& group : m_orGroups) {
            for (auto& clause : group.clauses) {
                const bool effCs =
                    m_caseSensitive || (clause.filterType == SearchFilterType::CaseSensitive);
                const std::wstring_view effPat = effCs
                    ? std::wstring_view(clause.rawPattern)
                    : std::wstring_view(clause.pattern);
                const bool clauseForcePy = (clause.filterType == SearchFilterType::PinyinOnly);
                const bool clauseAllowPy =
                    !effCs &&
                    clause.filterType != SearchFilterType::NoPinyin &&
                    clause.filterType != SearchFilterType::CaseSensitive &&
                    (m_pinyinEnabled || clauseForcePy);

                if (clause.filterType == SearchFilterType::Parent &&
                    !clause.parentDriveRootOnly &&
                    !effPat.empty() && effPat.find(L'/') == std::wstring_view::npos) {
                    if (!clause.hasWildcard) {
                        if (effPat.find(L'\\') == std::wstring_view::npos) {
                            uint64_t mask = 0;
                            if (allocDirPred(DirSegMatchOp::Contains, effPat, effCs, clauseAllowPy, clauseForcePy, mask) && mask != 0) {
                                clause.hasSlashPreFilter = true;
                                clause.slashAllowBranchA = true;
                                clause.slashAllowBranchB = false;
                                clause.slashBranchADirMask = mask;
                                clause.slashLeafCaseSensitive = effCs;
                            }
                        } else {
                            const auto segs = splitBackslashSegments(effPat);
                            bool validMiddle = segs.size() >= 2;
                            for (size_t i = 1; validMiddle && i + 1 < segs.size(); ++i) {
                                if (segs[i].empty()) validMiddle = false;
                            }
                            if (validMiddle) {
                                uint64_t mask = 0;
                                bool ok = allocDirPred(DirSegMatchOp::Suffix, segs.front(), effCs, clauseAllowPy, clauseForcePy, mask);
                                for (size_t i = 1; ok && i + 1 < segs.size(); ++i) {
                                    ok = allocDirPred(DirSegMatchOp::Exact, segs[i], effCs, clauseAllowPy, clauseForcePy, mask);
                                }
                                if (ok) {
                                    ok = allocDirPred(DirSegMatchOp::Prefix, segs.back(), effCs, clauseAllowPy, clauseForcePy, mask);
                                }
                                if (ok && mask != 0) {
                                    clause.hasSlashPreFilter = true;
                                    clause.slashAllowBranchA = true;
                                    clause.slashAllowBranchB = false;
                                    clause.slashBranchADirMask = mask;
                                    clause.slashLeafCaseSensitive = effCs;
                                }
                            }
                        }
                    } else {
                        uint64_t mask = 0;
                        bool ok = true;
                        for (std::wstring_view seg : splitBackslashSegments(effPat)) {
                            for (std::wstring_view run : extractWildcardFreeRuns(seg)) {
                                if (!ok) break;
                                ok = allocDirPred(DirSegMatchOp::Contains, run, effCs, clauseAllowPy, clauseForcePy, mask);
                            }
                            if (!ok) break;
                        }
                        if (ok && mask != 0) {
                            clause.hasSlashPreFilter = true;
                            clause.slashAllowBranchA = true;
                            clause.slashAllowBranchB = false;
                            clause.slashBranchADirMask = mask;
                            clause.slashLeafCaseSensitive = effCs;
                        }
                    }
                    continue;
                }

                const bool supportsSlashPath =
                    clause.hasPathSeparator &&
                    (clause.filterType == SearchFilterType::None ||
                     clause.filterType == SearchFilterType::Path ||
                     clause.filterType == SearchFilterType::FileOnly ||
                     clause.filterType == SearchFilterType::FolderOnly ||
                     clause.filterType == SearchFilterType::PinyinOnly ||
                     clause.filterType == SearchFilterType::NoPinyin ||
                     clause.filterType == SearchFilterType::CaseSensitive);
                if (!supportsSlashPath ||
                    effPat.find(L'\\') == std::wstring_view::npos ||
                    effPat.find(L'/') != std::wstring_view::npos) {
                    continue;
                }

                const auto segs = splitBackslashSegments(effPat);
                if (segs.size() < 2) {
                    continue;
                }

                if (!clause.hasWildcard) {
                    bool validMiddle = true;
                    for (size_t i = 1; i + 1 < segs.size(); ++i) {
                        if (segs[i].empty()) {
                            validMiddle = false;
                            break;
                        }
                    }
                    if (!validMiddle) {
                        continue;
                    }
                    uint64_t prefixMask = 0;
                    bool ok = allocDirPred(DirSegMatchOp::Suffix, segs.front(), effCs, clauseAllowPy, clauseForcePy, prefixMask);
                    for (size_t i = 1; ok && i + 1 < segs.size(); ++i) {
                        ok = allocDirPred(DirSegMatchOp::Exact, segs[i], effCs, clauseAllowPy, clauseForcePy, prefixMask);
                    }
                    uint64_t branchAMask = prefixMask;
                    if (ok && !segs.back().empty()) {
                        ok = allocDirPred(DirSegMatchOp::Prefix, segs.back(), effCs, clauseAllowPy, clauseForcePy, branchAMask);
                    }
                    if (ok) {
                        clause.hasSlashPreFilter = true;
                        clause.slashAllowBranchA = true;
                        clause.slashAllowBranchB = true;
                        clause.slashBranchADirMask = branchAMask;
                        clause.slashBranchBDirMask = prefixMask;
                        clause.slashLeafPrefix = std::wstring(segs.back());
                        clause.slashLeafCaseSensitive = effCs;
                        clause.slashLeafAllowPinyin = clauseAllowPy && isAsciiAlphaCandidate(segs.back());
                    }
                } else {
                    uint64_t prefixMask = 0;
                    bool ok = true;
                    for (size_t i = 0; ok && i + 1 < segs.size(); ++i) {
                        if (segs[i].empty()) continue;
                        if (segs[i].find_first_of(L"*?") == std::wstring_view::npos) {
                            ok = allocDirPred(
                                i == 0 ? DirSegMatchOp::Suffix : DirSegMatchOp::Exact,
                                segs[i], effCs, clauseAllowPy, clauseForcePy, prefixMask);
                        } else {
                            for (std::wstring_view run : extractWildcardFreeRuns(segs[i])) {
                                if (!ok) break;
                                ok = allocDirPred(
                                    DirSegMatchOp::Contains,
                                    run, effCs, clauseAllowPy, clauseForcePy, prefixMask);
                            }
                        }
                    }
                    const std::wstring_view lastSeg = segs.back();
                    const size_t lastWild = lastSeg.find_last_of(L"*?");
                    const std::wstring_view tailLit = (lastWild == std::wstring_view::npos)
                        ? lastSeg
                        : lastSeg.substr(lastWild + 1);
                    const std::wstring_view coreLit = extractLongestWildcardFreeRun(lastSeg);
                    const bool endsWithStar = !lastSeg.empty() && lastSeg.back() == L'*';

                    if (ok && endsWithStar && !coreLit.empty()) {
                        uint64_t branchAMask = prefixMask;
                        const bool branchAOk = allocDirPred(
                            DirSegMatchOp::Contains, coreLit, effCs, clauseAllowPy, clauseForcePy, branchAMask);
                        if (branchAOk) {
                            clause.hasSlashPreFilter = true;
                            clause.slashAllowBranchA = true;
                            clause.slashAllowBranchB = true;
                            clause.slashBranchADirMask = branchAMask;
                            clause.slashBranchBDirMask = prefixMask;
                            clause.slashLeafContains = std::wstring(coreLit);
                            clause.slashLeafSuffix = std::wstring(tailLit);
                            clause.slashLeafCaseSensitive = effCs;
                            clause.slashLeafAllowPinyin = clauseAllowPy && isAsciiAlphaCandidate(coreLit);
                        }
                    } else if (ok && (prefixMask != 0 || !tailLit.empty() || !coreLit.empty())) {
                        clause.hasSlashPreFilter = true;
                        clause.slashAllowBranchA = false;
                        clause.slashAllowBranchB = true;
                        clause.slashBranchBDirMask = prefixMask;
                        clause.slashLeafContains = std::wstring(coreLit);
                        clause.slashLeafSuffix = std::wstring(tailLit);
                        clause.slashLeafCaseSensitive = effCs;
                        clause.slashLeafAllowPinyin = clauseAllowPy &&
                            (isAsciiAlphaCandidate(coreLit) || isAsciiAlphaCandidate(tailLit));
                    }
                }
            }
        }
    }

    if (!m_orGroups.empty() && m_orGroups.size() <= 64) {
        bool allSep = true;
        for (size_t g = 0; g < m_orGroups.size(); ++g) {
            if (groupRequiresDiskStat(m_orGroups[g]) || ((m_separableGroupMask >> g) & 1ULL) == 0) {
                allSep = false;
                break;
            }
        }
        m_fullySeparable = allSep;
    }
}

SearchExpression SearchExpression::parse(const std::wstring& query, const SearchParseOptions& options) {
    std::wstring workingQuery = expandEverythingAngleGroups(expandEnvStrings(query));
    SearchExpression expr;
    expr.m_rawQuery = query;
    expr.m_normalizedQuery = normalize(workingQuery);
    expr.m_pinyinEnabled = options.pinyinEnabled;
    expr.m_caseSensitive = options.caseSensitive;

    std::vector<RawQueryToken> rawTokens = tokenizeRawQuery(workingQuery);

    // 含空格裸路径前缀智能贪婪合并（真实磁盘目录优先 + 离线反斜杠路径段语法兜底）
    coalesceUnquotedSpacePathTokens(rawTokens);

    // 展开非引号、非 ext:/regex: 词元中的紧凑管道符 '|' (如 "苏州|无锡" 或 "folder:A|B")
    {
        auto isInternalPipePrefix = [](const std::wstring& s) noexcept {
            std::wstring_view sv(s);
            if (!sv.empty() && sv.front() == L'!') sv.remove_prefix(1);
            auto startsWithI = [](std::wstring_view text, std::wstring_view prefix) noexcept {
                if (text.size() < prefix.size()) return false;
                for (size_t k = 0; k < prefix.size(); ++k) {
                    if (std::towlower(text[k]) != prefix[k]) return false;
                }
                return true;
            };
            static constexpr std::wstring_view kSkipMods[] = {
                L"nocase:", L"case:", L"cs:", L"nopath:", L"path:", L"wildcards:", L"nowildcards:",
                L"diacritics:", L"nodiacritics:", L"ascii:", L"noascii:", L"utf8:", L"noregex:",
                L"file:", L"files:", L"folder:", L"folders:", L"dir:"
            };
            for (int g = 0; g < 8; ++g) {
                bool stripped = false;
                for (std::wstring_view m : kSkipMods) {
                    if (startsWithI(sv, m)) { sv.remove_prefix(m.size()); stripped = true; break; }
                }
                if (!stripped) break;
            }
            return startsWithI(sv, L"ext:") || startsWithI(sv, L"regex:") || startsWithI(sv, L"r:");
        };

        std::vector<RawQueryToken> expandedTokens;
        expandedTokens.reserve(rawTokens.size());
        for (auto& tok : rawTokens) {
            const bool isWildcardList =
                tok.text.starts_with(L"*.") &&
                (tok.text.find(L';') != std::wstring::npos || tok.text.find(L',') != std::wstring::npos);
            if (tok.quotedLiteral || tok.text == L"|" ||
                (tok.text.find(L'|') == std::wstring::npos && !isWildcardList) ||
                isInternalPipePrefix(tok.text)) {
                expandedTokens.push_back(std::move(tok));
                continue;
            }
            size_t segStart = 0;
            bool inQuotes = false;
            for (size_t pos = 0; pos < tok.text.size(); ++pos) {
                const wchar_t ch = tok.text[pos];
                if (ch == L'"') {
                    inQuotes = !inQuotes;
                } else if (!inQuotes && (ch == L'|' || (isWildcardList && (ch == L';' || ch == L',')))) {
                    if (pos > segStart) {
                        expandedTokens.push_back(RawQueryToken{tok.text.substr(segStart, pos - segStart), false});
                    }
                    expandedTokens.push_back(RawQueryToken{L"|", false});
                    segStart = pos + 1;
                }
            }
            if (segStart < tok.text.size()) {
                expandedTokens.push_back(RawQueryToken{tok.text.substr(segStart), false});
            }
        }
        rawTokens = std::move(expandedTokens);
    }

    // 展开紧贴分类语义宏的关键词（如 `doc:合同`、`文档：合同`、`code:update` -> `doc:` + `合同`），
    // 同时保持独立分类宏 `doc: 合同` 与 `!doc:` 取反语义完全一致。
    {
        std::vector<RawQueryToken> splitMacroTokens;
        splitMacroTokens.reserve(rawTokens.size());
        for (auto& tok : rawTokens) {
            if (!tok.quotedLiteral && !tok.text.empty()) {
                std::wstring normalized = tok.text;
                normalizeFullwidthOperatorColon(normalized);
                const bool hasNeg = normalized.front() == L'!';
                const std::wstring_view body = hasNeg ? std::wstring_view(normalized).substr(1) : std::wstring_view(normalized);
                size_t macroLen = 0;
                if (matchCategoryMacroToken(body, macroLen) != nullptr && macroLen < body.size()) {
                    std::wstring macroPart;
                    if (hasNeg) macroPart.push_back(L'!');
                    macroPart.append(body.substr(0, macroLen));
                    std::wstring remainder(body.substr(macroLen));
                    splitMacroTokens.push_back(RawQueryToken{std::move(macroPart), false});
                    if (!remainder.empty()) {
                        const bool remQuoted = remainder.size() >= 2 && remainder.front() == L'"' && remainder.back() == L'"';
                        if (remQuoted) {
                            stripOuterQuotes(remainder);
                        }
                        splitMacroTokens.push_back(RawQueryToken{std::move(remainder), remQuoted});
                    }
                    continue;
                }
            }
            // 拆分非取反的 `file:`/`folder:` 与内嵌修饰符堆叠（如 `file:nopath:*open*` -> `file:` + `nopath:*open*`）
            if (!tok.quotedLiteral && !tok.text.empty() && tok.text.front() != L'!') {
                static constexpr std::wstring_view kHeads[] = {L"file:", L"files:", L"folder:", L"folders:", L"dir:"};
                static constexpr std::wstring_view kMods[] = {
                    L"nopath:", L"path:", L"ww:", L"wholeword:", L"exact:", L"wfn:", L"wholefilename:",
                    L"startwith:", L"startswith:", L"endwith:", L"endswith:", L"case:", L"cs:",
                    L"nocase:", L"wildcards:", L"nowildcards:"
                };
                bool splitDone = false;
                for (std::wstring_view head : kHeads) {
                    if (startsWithAsciiOrExactNoCase(tok.text, head) && tok.text.size() > head.size()) {
                        const std::wstring_view rest = std::wstring_view(tok.text).substr(head.size());
                        if (std::any_of(std::begin(kMods), std::end(kMods), [&](std::wstring_view m) {
                                return startsWithAsciiOrExactNoCase(rest, m);
                            })) {
                            splitMacroTokens.push_back(RawQueryToken{(head[0] == L'f' && head[1] == L'i') ? L"file:" : L"folder:", false});
                            splitMacroTokens.push_back(RawQueryToken{std::wstring(rest), false});
                            splitDone = true;
                        }
                        break;
                    }
                }
                if (splitDone) continue;
            }
            splitMacroTokens.push_back(std::move(tok));
        }
        rawTokens = std::move(splitMacroTokens);
    }

    bool nextIsOr = false;
    bool inContentMode = false;
    bool awaitingContentOperand = false;

    auto appendContentTerm = [&](const std::wstring& term) {
        if (term.empty()) return;
        expr.m_contentTerms.push_back(term);
        if (expr.m_contentQuery.empty()) {
            expr.m_contentQuery = term;
        } else {
            expr.m_contentQuery += L" " + term;
        }
    };

    for (size_t idx = 0; idx < rawTokens.size(); ++idx) {
        const auto& rawTok = rawTokens[idx];
        const auto& token = rawTok.text;
        if (!rawTok.quotedLiteral && (token == L"|" || token == L"OR" || token == L"or")) {
            nextIsOr = true;
            inContentMode = false;
            awaitingContentOperand = false;
            continue;
        }
        const std::wstring lowerToken = normalize(token);
        if (!rawTok.quotedLiteral && (lowerToken.starts_with(L"sort:") || lowerToken.starts_with(L"orderby:"))) {
            continue;
        }

        SearchClause clause = parseSingleToken(rawTok, options);
        if (clause.filterType == SearchFilterType::None && clause.pattern.empty() && !clause.isNegated) {
            continue;
        }
        if (clause.filterType == SearchFilterType::Content) {
            inContentMode = true;
            expr.m_hasContentFilter = true;
            if (!clause.rawPattern.empty()) {
                appendContentTerm(clause.rawPattern);
                awaitingContentOperand = false;
            } else {
                // Space after colon (e.g. "content: 合同" or "内容: 合同"): absorb the next plain operand
                awaitingContentOperand = true;
            }
        } else if (inContentMode && clause.filterType == SearchFilterType::None && !clause.isNegated &&
                   (awaitingContentOperand ||
                    (token.find(L'\\') == std::wstring::npos && !clause.hasWildcard))) {
            // Absorb plain non-operator words following content: (e.g. "content: 架构", "content:星云 部署手册")
            appendContentTerm(token);
            clause.rawPattern = token;
            clause.pattern = normalize(token);
            clause.filterType = SearchFilterType::Content;
            awaitingContentOperand = false;
        } else {
            if (clause.filterType != SearchFilterType::None && !awaitingContentOperand) {
                inContentMode = false;
            }
        }

        // 收集用于文件名相关性排序的纯净关键词（剥离 ext:/size:/dm:/c: 等过滤算子）
        if (!clause.isNegated && !clause.pattern.empty() && !clause.hasWildcard &&
            clause.pattern.find(L'\\') == std::wstring::npos &&
            clause.pattern.find(L'/') == std::wstring::npos &&
            (clause.filterType == SearchFilterType::None ||
             clause.filterType == SearchFilterType::FileOnly ||
             clause.filterType == SearchFilterType::FolderOnly ||
             clause.filterType == SearchFilterType::Exact ||
             clause.filterType == SearchFilterType::CaseSensitive ||
             clause.filterType == SearchFilterType::PinyinOnly ||
             clause.filterType == SearchFilterType::NoPinyin)) {
            if (!expr.m_rankingQuery.empty()) {
                expr.m_rankingQuery += L' ';
            }
            expr.m_rankingQuery += clause.pattern;
            expr.m_rankingTerms.push_back(clause.pattern);
        }

        if (nextIsOr && !expr.m_orGroups.empty()) {
            expr.m_orGroups.back().clauses.push_back(std::move(clause));
            nextIsOr = false;
        } else {
            SearchOrGroup newGroup;
            newGroup.clauses.push_back(std::move(clause));
            expr.m_orGroups.push_back(std::move(newGroup));
            nextIsOr = false;
        }
    }

    // 互斥后缀智能并集归并 (Smart Multi-Extension Union Coalescing):
    // 当用户输入空格分隔的多个正向纯后缀词元（如 "*.log *.txt"、"同心 *.log *.txt" 或 "ext:log ext:txt"）时，
    // 由于单个文件末尾不可能同时拥有两个互斥后缀（AND 交集恒为空集），自动将其归并入同一 OR 组 (*.log | *.txt)。
    if (expr.m_orGroups.size() >= 2) {
        size_t firstPureExtGroup = std::wstring::npos;
        std::vector<SearchOrGroup> coalescedGroups;
        coalescedGroups.reserve(expr.m_orGroups.size());
        for (auto& grp : expr.m_orGroups) {
            const bool isSinglePureExt =
                (grp.clauses.size() == 1) && isPositivePureExtensionClause(grp.clauses[0]);
            if (isSinglePureExt) {
                if (firstPureExtGroup == std::wstring::npos) {
                    firstPureExtGroup = coalescedGroups.size();
                    coalescedGroups.push_back(std::move(grp));
                } else {
                    coalescedGroups[firstPureExtGroup].clauses.push_back(std::move(grp.clauses[0]));
                }
            } else {
                coalescedGroups.push_back(std::move(grp));
            }
        }
        expr.m_orGroups = std::move(coalescedGroups);
    }

    expr.recomputePathRequirement(options);

    // 提取斜杠路径子句的末尾非通配目标名提示（例如 gzml\user -> "user"），使目标文件夹本身及相关主干名优先排前
    if (expr.m_rankingQuery.empty()) {
        for (const auto& grp : expr.m_orGroups) {
            for (const auto& c : grp.clauses) {
                if (!c.isNegated && c.hasPathSeparator && !c.hasWildcard && !c.pattern.empty()) {
                    const size_t lastSlash = c.pattern.rfind(L'\\');
                    if (lastSlash != std::wstring::npos && lastSlash + 1 < c.pattern.size()) {
                        expr.m_slashLeafRankHint = c.pattern.substr(lastSlash + 1);
                        break;
                    }
                }
            }
            if (!expr.m_slashLeafRankHint.empty()) break;
        }
    }

    const std::wstring& effectiveRankBasis = expr.m_rankingQuery.empty() ? expr.m_normalizedQuery : expr.m_rankingQuery;
    expr.m_isAsciiQuery = !effectiveRankBasis.empty() &&
        std::all_of(effectiveRankBasis.begin(), effectiveRankBasis.end(),
                    [](wchar_t c) { return static_cast<unsigned int>(c) < 128; });
    if (expr.m_isAsciiQuery) {
        expr.m_cleanAsciiQuery.reserve(effectiveRankBasis.size());
        for (wchar_t ch : effectiveRankBasis) {
            if (ch != L'\'') expr.m_cleanAsciiQuery.push_back(ch);
        }
    }

    return expr;
}

ContentSearchPlan SearchExpression::buildContentPlan(
    const std::wstring& query,
    bool implicitContentMode,
    const SearchParseOptions& options
) {
    ContentSearchPlan plan;
    SearchExpression expr = SearchExpression::parse(query, options);
    plan.caseSensitive = options.caseSensitive;

    if (expr.hasContentFilter()) {
        plan.hasExplicitContentSyntax = true;
        plan.contentTerms = expr.getContentTerms();
        plan.fileFilterExpr = std::move(expr);
        return plan;
    }

    if (!implicitContentMode) {
        plan.fileFilterExpr = std::move(expr);
        return plan;
    }

    // Implicit content mode (searchMode == "content" or content leg of "both" without explicit content: prefix):
    // Keep file-scope filters (ext:, Drive, Path, Parent, Size, DateModified, FileOnly, FolderOnly, Regex, Exact,
    // wildcards like *.pdf, and negated exclusions like !temp / !node_modules) as candidate file filters, while
    // converting plain positive free terms / quoted phrases into contentTerms for document body matching.
    expr.m_hasContentFilter = true;
    expr.m_contentQuery.clear();
    expr.m_contentTerms.clear();

    for (auto& group : expr.m_orGroups) {
        for (auto& clause : group.clauses) {
            const bool isPlainFreeTerm =
                !clause.isNegated &&
                !clause.hasWildcard &&
                clause.rawPattern.find(L'\\') == std::wstring::npos &&
                (clause.filterType == SearchFilterType::None ||
                 clause.filterType == SearchFilterType::CaseSensitive ||
                 clause.filterType == SearchFilterType::PinyinOnly ||
                 clause.filterType == SearchFilterType::NoPinyin);

            if (isPlainFreeTerm) {
                if (clause.filterType == SearchFilterType::CaseSensitive) {
                    plan.caseSensitive = true;
                }
                if (!clause.rawPattern.empty()) {
                    plan.contentTerms.push_back(clause.rawPattern);
                    expr.m_contentTerms.push_back(clause.rawPattern);
                    if (expr.m_contentQuery.empty()) {
                        expr.m_contentQuery = clause.rawPattern;
                    } else {
                        expr.m_contentQuery += L" " + clause.rawPattern;
                    }
                }
                clause.filterType = SearchFilterType::Content;
            }
        }
    }

    expr.recomputePathRequirement(options);
    plan.fileFilterExpr = std::move(expr);
    return plan;
}

namespace {

inline bool containsIgnoreCase(std::wstring_view haystack, std::wstring_view needle) noexcept {
    if (needle.empty()) return true;
    if (haystack.size() < needle.size()) return false;
    const size_t maxPos = haystack.size() - needle.size();
    const wchar_t firstNeedle = fastTowLower(needle[0]);
    if (isCaselessWideChar(firstNeedle)) {
        size_t pos = haystack.find(firstNeedle);
        while (pos != std::wstring_view::npos && pos <= maxPos) {
            bool match = true;
            for (size_t j = 1; j < needle.size(); ++j) {
                if (fastTowLower(haystack[pos + j]) != fastTowLower(needle[j])) {
                    match = false;
                    break;
                }
            }
            if (match) return true;
            pos = haystack.find(firstNeedle, pos + 1);
        }
        return false;
    }
    for (size_t i = 0; i <= maxPos; ++i) {
        if (fastTowLower(haystack[i]) == firstNeedle) {
            bool match = true;
            for (size_t j = 1; j < needle.size(); ++j) {
                if (fastTowLower(haystack[i + j]) != fastTowLower(needle[j])) {
                    match = false;
                    break;
                }
            }
            if (match) return true;
        }
    }
    return false;
}

inline bool equalsIgnoreCase(std::wstring_view a, std::wstring_view b) noexcept {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (fastTowLower(a[i]) != fastTowLower(b[i])) return false;
    }
    return true;
}

inline bool startsWithIgnoreCase(std::wstring_view str, std::wstring_view prefix) noexcept {
    if (str.size() < prefix.size()) return false;
    for (size_t i = 0; i < prefix.size(); ++i) {
        if (fastTowLower(str[i]) != fastTowLower(prefix[i])) return false;
    }
    return true;
}

bool matchTextSegment(std::wstring_view text, std::wstring_view normalizedText,
                      const SearchClause& clause, bool caseSensitive) {
    if (clause.hasWildcard && isPureSuffixWildcardPattern(clause.rawPattern)) {
        if (caseSensitive) {
            const std::wstring_view suffix = std::wstring_view(clause.rawPattern).substr(1);
            return text.size() >= suffix.size() &&
                   text.substr(text.size() - suffix.size()) == suffix;
        }
        const std::wstring_view target = normalizedText.empty() ? text : normalizedText;
        const std::wstring_view suffix = std::wstring_view(clause.pattern).substr(1);
        return target.size() >= suffix.size() &&
               equalsIgnoreCase(target.substr(target.size() - suffix.size()), suffix);
    }
    if (caseSensitive) {
        return clause.hasWildcard
            ? SearchExpression::matchWildcard(clause.rawPattern, text, true)
            : (text.find(clause.rawPattern) != std::wstring_view::npos);
    }
    const std::wstring_view target = normalizedText.empty() ? text : normalizedText;
    if (clause.hasWildcard) {
        return SearchExpression::matchWildcard(clause.pattern, target, false);
    }
    if (clause.isCaselessPattern) {
        return target.find(clause.pattern) != std::wstring_view::npos;
    }
    return containsIgnoreCase(target, clause.pattern);
}

inline bool startsWithText(std::wstring_view str, std::wstring_view prefix, bool caseSensitive) noexcept {
    if (str.size() < prefix.size()) return false;
    return caseSensitive
        ? (str.substr(0, prefix.size()) == prefix)
        : startsWithIgnoreCase(str, prefix);
}

inline bool endsWithText(std::wstring_view str, std::wstring_view suffix, bool caseSensitive) noexcept {
    if (str.size() < suffix.size()) return false;
    const std::wstring_view tail = str.substr(str.size() - suffix.size());
    return caseSensitive ? (tail == suffix) : equalsIgnoreCase(tail, suffix);
}

inline bool textHasCjkOrHighBmp(std::wstring_view text) noexcept {
    for (wchar_t ch : text) {
        if (static_cast<uint16_t>(ch) >= 0x3400) {
            return true;
        }
    }
    return false;
}

inline bool textHasCjkIdeograph(std::wstring_view text) noexcept {
    for (wchar_t ch : text) {
        const auto code = static_cast<uint16_t>(ch);
        if ((code >= 0x4E00 && code <= 0x9FFF) || (code >= 0x3400 && code <= 0x4DBF)) {
            return true;
        }
    }
    return false;
}

inline bool recordSupportsPinyinFallback(std::wstring_view rawName, std::wstring_view pyInit) noexcept {
    if (rawName.empty()) return false;
    if (!pyInit.empty()) {
        return pyInit.data() != rawName.data();
    }
    return textHasCjkIdeograph(rawName);
}

inline bool patternHasAsciiLowerAlpha(std::wstring_view pat) noexcept {
    for (wchar_t ch : pat) {
        if ((ch >= L'a' && ch <= L'z') || (ch >= L'A' && ch <= L'Z')) {
            return true;
        }
    }
    return false;
}

inline std::wstring stripAsciiApostrophes(std::wstring_view pat) {
    std::wstring out;
    out.reserve(pat.size());
    for (wchar_t ch : pat) {
        if (ch != L'\'') {
            out.push_back(fastTowLower(ch));
        }
    }
    return out;
}

void buildDualPinyinForms(std::wstring_view text, std::wstring& outPyInit, std::wstring& outPyFull) {
    outPyInit.clear();
    outPyFull.clear();
    outPyInit.reserve(text.size());
    outPyFull.reserve(text.size() * 3);
    for (size_t i = 0; i < text.size(); ++i) {
        const wchar_t ch = text[i];
        if (ch <= 0x7F) {
            const wchar_t low = fastTowLower(ch);
            outPyInit.push_back(low);
            outPyFull.push_back(low);
            continue;
        }
        if (ch >= static_cast<wchar_t>(0xD800) && ch <= static_cast<wchar_t>(0xDBFF) &&
            i + 1 < text.size() &&
            text[i + 1] >= static_cast<wchar_t>(0xDC00) && text[i + 1] <= static_cast<wchar_t>(0xDFFF)) {
            const wchar_t lo = text[++i];
            outPyInit.push_back(ch);
            outPyInit.push_back(lo);
            outPyFull.push_back(ch);
            outPyFull.push_back(lo);
            continue;
        }
        const char* py = PinyinEngine::LookupSyllableAscii(ch);
        if (py != nullptr && py[0] != '\0') {
            outPyInit.push_back(static_cast<wchar_t>(static_cast<unsigned char>(py[0])));
            while (*py) {
                outPyFull.push_back(static_cast<wchar_t>(static_cast<unsigned char>(*py++)));
            }
        } else {
            const wchar_t low = fastTowLower(ch);
            outPyInit.push_back(low);
            outPyFull.push_back(low);
        }
    }
}

struct MultiRepSegment {
    std::wstring raw;
    std::wstring pyInit;
    std::wstring pyFull;
    bool hasPinyin = false;
};

inline bool segMatchesExact(const MultiRepSegment& seg, std::wstring_view pat) noexcept {
    if (equalsIgnoreCase(seg.raw, pat)) return true;
    return seg.hasPinyin && (equalsIgnoreCase(seg.pyInit, pat) || equalsIgnoreCase(seg.pyFull, pat));
}

inline bool segMatchesPrefix(const MultiRepSegment& seg, std::wstring_view pat) noexcept {
    if (startsWithIgnoreCase(seg.raw, pat)) return true;
    return seg.hasPinyin && (startsWithIgnoreCase(seg.pyInit, pat) || startsWithIgnoreCase(seg.pyFull, pat));
}

inline bool segMatchesSuffix(const MultiRepSegment& seg, std::wstring_view pat) noexcept {
    if (endsWithText(seg.raw, pat, false)) return true;
    return seg.hasPinyin && (endsWithText(seg.pyInit, pat, false) || endsWithText(seg.pyFull, pat, false));
}

inline bool segMatchesContains(const MultiRepSegment& seg, std::wstring_view pat) noexcept {
    if (containsIgnoreCase(seg.raw, pat)) return true;
    return seg.hasPinyin && (containsIgnoreCase(seg.pyInit, pat) || containsIgnoreCase(seg.pyFull, pat));
}

inline bool segMatchesWildcard(const MultiRepSegment& seg, std::wstring_view pat) noexcept {
    if (SearchExpression::matchWildcard(pat, seg.raw, false)) return true;
    return seg.hasPinyin &&
           (SearchExpression::matchWildcard(pat, seg.pyInit, false) ||
            SearchExpression::matchWildcard(pat, seg.pyFull, false));
}

bool matchMultiRepPathSegments(std::wstring_view slashNormPath,
                               std::wstring_view cleanPat,
                               bool hasWildcard,
                               bool exactWholePath = false) {
    if (slashNormPath.empty() || cleanPat.empty()) return false;

    std::vector<MultiRepSegment> segs;
    segs.reserve(10);
    {
        size_t start = 0;
        while (true) {
            const size_t pos = slashNormPath.find(L'\\', start);
            const std::wstring_view slice = (pos == std::wstring_view::npos)
                ? slashNormPath.substr(start)
                : slashNormPath.substr(start, pos - start);
            MultiRepSegment item;
            item.raw.assign(slice.data(), slice.size());
            if (textHasCjkOrHighBmp(slice)) {
                item.hasPinyin = true;
                buildDualPinyinForms(slice, item.pyInit, item.pyFull);
            }
            segs.push_back(std::move(item));
            if (pos == std::wstring_view::npos) break;
            start = pos + 1;
        }
    }

    std::vector<std::wstring_view> patSegs;
    patSegs.reserve(6);
    {
        size_t start = 0;
        while (true) {
            const size_t pos = cleanPat.find(L'\\', start);
            if (pos == std::wstring_view::npos) {
                patSegs.push_back(cleanPat.substr(start));
                break;
            }
            patSegs.push_back(cleanPat.substr(start, pos - start));
            start = pos + 1;
        }
    }

    const size_t N = segs.size();
    const size_t M = patSegs.size();

    if (!hasWildcard) {
        if (exactWholePath) {
            if (N != M) return false;
            for (size_t k = 0; k < M; ++k) {
                if (!segMatchesExact(segs[k], patSegs[k])) return false;
            }
            return true;
        }
        if (M == 1) {
            for (const auto& s : segs) {
                if (segMatchesContains(s, patSegs[0])) return true;
            }
            return false;
        }
        if (N < M) return false;
        for (size_t start = 0; start + M <= N; ++start) {
            if (!patSegs.front().empty() && !segMatchesSuffix(segs[start], patSegs.front())) {
                continue;
            }
            bool midOk = true;
            for (size_t k = 1; k + 1 < M; ++k) {
                if (!segMatchesExact(segs[start + k], patSegs[k])) {
                    midOk = false;
                    break;
                }
            }
            if (!midOk) continue;
            if (!patSegs.back().empty() && !segMatchesPrefix(segs[start + M - 1], patSegs.back())) {
                continue;
            }
            return true;
        }
        return false;
    }

    // Wildcard multi-segment DP with memoization (supports '*' spanning across '\')
    if (M > 32 || N > 128) return false;
    std::vector<uint8_t> memo((M + 1) * (N + 1), 0); // 0=unvisited, 1=false, 2=true

    auto extractInnerLiterals = [](std::wstring_view pSeg, size_t firstStar, size_t lastStar) {
        std::vector<std::wstring_view> inner;
        if (lastStar <= firstStar + 1) return inner;
        const std::wstring_view mid = pSeg.substr(firstStar + 1, lastStar - firstStar - 1);
        size_t i = 0;
        while (i < mid.size()) {
            while (i < mid.size() && mid[i] == L'*') ++i;
            const size_t st = i;
            while (i < mid.size() && mid[i] != L'*') ++i;
            if (i > st) inner.push_back(mid.substr(st, i - st));
        }
        return inner;
    };

    auto segContainsWildcardToken = [](const MultiRepSegment& s, std::wstring_view tok) noexcept {
        if (tok.find(L'?') == std::wstring_view::npos) {
            return segMatchesContains(s, tok);
        }
        std::wstring wrapped;
        wrapped.reserve(tok.size() + 2);
        wrapped.push_back(L'*');
        wrapped.append(tok);
        wrapped.push_back(L'*');
        return segMatchesWildcard(s, wrapped);
    };

    auto dfs = [&](auto& self, size_t pIdx, size_t sIdx) -> bool {
        if (pIdx == M && sIdx == N) return true;
        if (pIdx == M || sIdx == N) return false;
        uint8_t& cell = memo[pIdx * (N + 1) + sIdx];
        if (cell != 0) return cell == 2;

        const std::wstring_view pSeg = patSegs[pIdx];
        if (segMatchesWildcard(segs[sIdx], pSeg) && self(self, pIdx + 1, sIdx + 1)) {
            cell = 2;
            return true;
        }

        const size_t firstStar = pSeg.find(L'*');
        if (firstStar != std::wstring_view::npos) {
            const size_t lastStar = pSeg.rfind(L'*');
            const std::wstring_view headPat = pSeg.substr(0, firstStar + 1);
            const std::wstring_view tailPat = pSeg.substr(lastStar);
            if (segMatchesWildcard(segs[sIdx], headPat)) {
                const auto innerToks = extractInnerLiterals(pSeg, firstStar, lastStar);
                size_t matchedInner = 0;
                // Check if inner tokens already appear in sIdx (after head prefix if headPat == "*")
                if (firstStar == 0) {
                    while (matchedInner < innerToks.size() &&
                           segContainsWildcardToken(segs[sIdx], innerToks[matchedInner])) {
                        ++matchedInner;
                    }
                }
                for (size_t sEnd = sIdx + 1; sEnd < N; ++sEnd) {
                    if (sEnd > sIdx + 1) {
                        while (matchedInner < innerToks.size() &&
                               segContainsWildcardToken(segs[sEnd - 1], innerToks[matchedInner])) {
                            ++matchedInner;
                        }
                    }
                    size_t totalMatchedWithTail = matchedInner;
                    if (lastStar + 1 == pSeg.size()) {
                        while (totalMatchedWithTail < innerToks.size() &&
                               segContainsWildcardToken(segs[sEnd], innerToks[totalMatchedWithTail])) {
                            ++totalMatchedWithTail;
                        }
                    }
                    if (totalMatchedWithTail == innerToks.size() &&
                        segMatchesWildcard(segs[sEnd], tailPat) &&
                        self(self, pIdx + 1, sEnd + 1)) {
                        cell = 2;
                        return true;
                    }
                }
            }
        }

        cell = 1;
        return false;
    };

    return dfs(dfs, 0, 0);
}

bool matchPathSegment(std::wstring_view fullPath,
                      const SearchClause& clause,
                      bool caseSensitive,
                      bool allowPinyin = false) {
    if (fullPath.empty()) return false;
    const bool hasForwardSlash = fullPath.find(L'/') != std::wstring_view::npos;
    if (!caseSensitive && !hasForwardSlash) {
        bool literalHit = false;
        if (clause.hasWildcard) {
            literalHit = SearchExpression::matchWildcard(clause.pattern, fullPath, false);
        } else if (clause.isCaselessPattern) {
            literalHit = fullPath.find(clause.pattern) != std::wstring_view::npos;
        } else {
            literalHit = containsIgnoreCase(fullPath, clause.pattern);
        }
        if (literalHit) return true;
    } else {
        std::wstring slashNormPath = normalizePathSeparators(fullPath);
        if (caseSensitive) {
            std::wstring pat = clause.rawPattern;
            if (slashNormPath.size() >= 2 && std::iswalpha(slashNormPath[0]) && slashNormPath[1] == L':' &&
                pat.size() >= 2 && std::iswalpha(pat[0]) && pat[1] == L':') {
                slashNormPath[0] = static_cast<wchar_t>(std::towupper(slashNormPath[0]));
                pat[0] = static_cast<wchar_t>(std::towupper(pat[0]));
            }
            return clause.hasWildcard
                ? SearchExpression::matchWildcard(pat, slashNormPath, true)
                : (slashNormPath.find(pat) != std::wstring::npos);
        }
        bool literalHit = false;
        if (clause.hasWildcard) {
            literalHit = SearchExpression::matchWildcard(clause.pattern, slashNormPath, false);
        } else if (clause.isCaselessPattern) {
            literalHit = slashNormPath.find(clause.pattern) != std::wstring::npos;
        } else {
            literalHit = containsIgnoreCase(slashNormPath, clause.pattern);
        }
        if (literalHit) return true;
    }

    if (!allowPinyin || caseSensitive || !patternHasAsciiLowerAlpha(clause.pattern) ||
        !textHasCjkOrHighBmp(fullPath)) {
        return false;
    }

    const std::wstring slashNormPath = hasForwardSlash
        ? normalizePathSeparators(fullPath)
        : std::wstring(fullPath);
    const std::wstring cleanPat = (clause.pattern.find(L'\'') != std::wstring::npos)
        ? stripAsciiApostrophes(clause.pattern)
        : clause.pattern;

    std::wstring pyInitPath;
    std::wstring pyFullPath;
    buildDualPinyinForms(slashNormPath, pyInitPath, pyFullPath);

    if (clause.hasWildcard) {
        if (SearchExpression::matchWildcard(cleanPat, pyInitPath, false) ||
            SearchExpression::matchWildcard(cleanPat, pyFullPath, false)) {
            return true;
        }
    } else {
        if (containsIgnoreCase(pyInitPath, cleanPat) ||
            containsIgnoreCase(pyFullPath, cleanPat)) {
            return true;
        }
    }

    return matchMultiRepPathSegments(slashNormPath, cleanPat, clause.hasWildcard, false);
}

inline std::wstring_view stripLeafExtension(std::wstring_view s) noexcept {
    if (s.empty()) return s;
    const size_t dotPos = s.rfind(L'.');
    if (dotPos == std::wstring_view::npos || dotPos == 0) return s;
    const size_t slashPos = s.find_last_of(L"\\/");
    if (slashPos != std::wstring_view::npos && dotPos <= slashPos + 1) return s;
    return s.substr(0, dotPos);
}

inline bool canPossiblyMatchSlashClause(const SearchClause& clause,
                                        std::wstring_view leafName,
                                        std::wstring_view leafPyInit,
                                        std::wstring_view leafPyFull,
                                        uint64_t dirClauseMask,
                                        bool hasDirMask) {
    if (!hasDirMask || !clause.hasSlashPreFilter) {
        return true;
    }
    if (clause.slashAllowBranchA &&
        (dirClauseMask & clause.slashBranchADirMask) == clause.slashBranchADirMask) {
        return true;
    }
    if (clause.slashAllowBranchB &&
        (dirClauseMask & clause.slashBranchBDirMask) == clause.slashBranchBDirMask) {
        const bool hasCjkLeafPinyin =
            clause.slashLeafAllowPinyin &&
            !leafPyInit.empty() &&
            leafPyInit.data() != leafName.data();

        std::wstring lazyLeafPyFullBuf;
        bool lazyLeafPyFullBuilt = false;
        auto getLeafPyFull = [&]() -> std::wstring_view {
            if (!leafPyFull.empty()) return leafPyFull;
            if (!lazyLeafPyFullBuilt) {
                PinyinEngine::BuildNormalizedFull(leafName, lazyLeafPyFullBuf);
                lazyLeafPyFullBuilt = true;
            }
            return lazyLeafPyFullBuf;
        };

        bool prefixOk = clause.slashLeafPrefix.empty() ||
            startsWithText(leafName, clause.slashLeafPrefix, clause.slashLeafCaseSensitive);
        if (!prefixOk && hasCjkLeafPinyin) {
            prefixOk = startsWithIgnoreCase(leafPyInit, clause.slashLeafPrefix) ||
                       startsWithIgnoreCase(getLeafPyFull(), clause.slashLeafPrefix);
        }

        bool suffixOk = clause.slashLeafSuffix.empty() ||
            endsWithText(leafName, clause.slashLeafSuffix, clause.slashLeafCaseSensitive);
        if (!suffixOk && hasCjkLeafPinyin) {
            suffixOk = endsWithText(leafPyInit, clause.slashLeafSuffix, false) ||
                       endsWithText(getLeafPyFull(), clause.slashLeafSuffix, false);
        }

        bool containsOk = clause.slashLeafContains.empty() ||
            (clause.slashLeafCaseSensitive
                ? (leafName.find(clause.slashLeafContains) != std::wstring_view::npos)
                : containsIgnoreCase(leafName, clause.slashLeafContains));
        if (!containsOk && hasCjkLeafPinyin) {
            containsOk = containsIgnoreCase(leafPyInit, clause.slashLeafContains) ||
                         containsIgnoreCase(getLeafPyFull(), clause.slashLeafContains);
        }

        if (prefixOk && suffixOk && containsOk) {
            return true;
        }
    }
    return false;
}

}  // namespace

template <typename PathSupplier, typename AttrSupplier>
static bool matchSingleClauseLazy(const SearchClause& clause, const FileRecord& record,
                                  wchar_t driveLetter, PathSupplier&& getPath,
                                  AttrSupplier&& getAttr, bool allowFullPathFallback,
                                  bool pinyinEnabled, bool caseSensitive,
                                  bool hasPureExtensionGroup = false,
                                  uint64_t dirClauseMask = 0,
                                  bool hasDirMask = false,
                                  bool allowDirectorySize = false) {
    bool matched = false;
    const bool allowFullPath = allowFullPathFallback && clause.matchFullPath;
    const bool stripExt = hasPureExtensionGroup && !record.isDirectory &&
                          !clause.hasWildcard && clause.pattern.find(L'.') == std::wstring::npos;
    const std::wstring_view effFileName   = stripExt ? stripLeafExtension(record.fileName) : record.fileName;
    const std::wstring_view effNormName   = stripExt ? stripLeafExtension(record.normalizedName) : record.normalizedName;
    const std::wstring_view effPyInit     = stripExt ? stripLeafExtension(record.pinyinInitials) : record.pinyinInitials;
    const std::wstring_view rawEffPyFull  = stripExt ? stripLeafExtension(record.pinyinFull) : record.pinyinFull;

    std::wstring lazyEffPyFullBuf;
    bool lazyEffPyFullBuilt = false;
    auto getEffPyFull = [&]() -> std::wstring_view {
        if (!rawEffPyFull.empty()) return rawEffPyFull;
        if (!lazyEffPyFullBuilt) {
            PinyinEngine::BuildNormalizedFull(effFileName, lazyEffPyFullBuf);
            lazyEffPyFullBuilt = true;
        }
        return lazyEffPyFullBuf;
    };

    std::wstring lazyRawPyFullBuf;
    bool lazyRawPyFullBuilt = false;
    auto getRawPyFull = [&]() -> std::wstring_view {
        if (!record.pinyinFull.empty()) return record.pinyinFull;
        if (!lazyRawPyFullBuilt) {
            PinyinEngine::BuildNormalizedFull(record.fileName, lazyRawPyFullBuf);
            lazyRawPyFullBuilt = true;
        }
        return lazyRawPyFullBuf;
    };

    switch (clause.filterType) {
        case SearchFilterType::FileOnly:
            if (record.isDirectory) matched = false;
            else if (clause.pattern.empty()) matched = true;
            else {
                matched = matchTextSegment(effFileName, effNormName, clause, caseSensitive);
                if (!matched && pinyinEnabled && !caseSensitive && clause.isAsciiOnly &&
                    !isPureSuffixWildcardPattern(clause.rawPattern) &&
                    recordSupportsPinyinFallback(record.fileName, record.pinyinInitials)) {
                    const auto& pat = clause.pinyinPattern.empty() ? clause.pattern : clause.pinyinPattern;
                    matched = clause.hasWildcard
                        ? ((!effPyInit.empty() && SearchExpression::matchWildcard(pat, effPyInit)) ||
                           SearchExpression::matchWildcard(pat, getEffPyFull()))
                        : ((!effPyInit.empty() && containsIgnoreCase(effPyInit, pat)) ||
                           containsIgnoreCase(getEffPyFull(), pat));
                }
                if (!matched && allowFullPath && !isPureSuffixWildcardPattern(clause.rawPattern) &&
                    canPossiblyMatchSlashClause(clause, effFileName, effPyInit, rawEffPyFull, dirClauseMask, hasDirMask)) {
                    const std::wstring& fullP = getPath();
                    matched = matchPathSegment(
                        stripExt ? stripLeafExtension(fullP) : std::wstring_view(fullP),
                        clause, caseSensitive, pinyinEnabled && !caseSensitive);
                }
            }
            break;

        case SearchFilterType::FolderOnly:
            if (!record.isDirectory) matched = false;
            else if (clause.pattern.empty()) matched = true;
            else {
                matched = matchTextSegment(record.fileName, record.normalizedName, clause, caseSensitive);
                if (!matched && pinyinEnabled && !caseSensitive && clause.isAsciiOnly &&
                    recordSupportsPinyinFallback(record.fileName, record.pinyinInitials)) {
                    const auto& pat = clause.pinyinPattern.empty() ? clause.pattern : clause.pinyinPattern;
                    matched = clause.hasWildcard
                        ? ((!record.pinyinInitials.empty() && SearchExpression::matchWildcard(pat, record.pinyinInitials)) ||
                           SearchExpression::matchWildcard(pat, getRawPyFull()))
                        : ((!record.pinyinInitials.empty() && containsIgnoreCase(record.pinyinInitials, pat)) ||
                           containsIgnoreCase(getRawPyFull(), pat));
                }
                if (!matched && allowFullPath &&
                    canPossiblyMatchSlashClause(clause, record.fileName, record.pinyinInitials, record.pinyinFull, dirClauseMask, hasDirMask)) {
                    matched = matchPathSegment(getPath(), clause, caseSensitive, pinyinEnabled && !caseSensitive);
                }
            }
            break;

        case SearchFilterType::Extension: {
            if (record.isDirectory) {
                matched = false;
                break;
            }
            const auto dotPos = record.fileName.rfind(L'.');
            if (dotPos == std::wstring_view::npos) {
                matched = false;
                break;
            }
            std::wstring_view fileExt = record.fileName.substr(dotPos + 1);
            for (const auto& ext : clause.extList) {
                if (equalsIgnoreCase(fileExt, ext)) {
                    matched = true;
                    break;
                }
            }
            break;
        }

        case SearchFilterType::Drive:
            matched = (std::towupper(driveLetter) == std::towupper(clause.driveLetter));
            break;

        case SearchFilterType::Path:
            if (!allowFullPath) {
                matched = matchTextSegment(record.fileName, record.normalizedName, clause, caseSensitive);
                if (!matched && pinyinEnabled && !caseSensitive && clause.isAsciiOnly &&
                    recordSupportsPinyinFallback(record.fileName, record.pinyinInitials)) {
                    const auto& pat = clause.pinyinPattern.empty() ? clause.pattern : clause.pinyinPattern;
                    matched = clause.hasWildcard
                        ? ((!record.pinyinInitials.empty() && SearchExpression::matchWildcard(pat, record.pinyinInitials)) ||
                           SearchExpression::matchWildcard(pat, getRawPyFull()))
                        : ((!record.pinyinInitials.empty() && containsIgnoreCase(record.pinyinInitials, pat)) ||
                           containsIgnoreCase(getRawPyFull(), pat));
                }
            } else if (canPossiblyMatchSlashClause(clause, record.fileName, record.pinyinInitials, record.pinyinFull, dirClauseMask, hasDirMask)) {
                matched = matchPathSegment(getPath(), clause, caseSensitive, pinyinEnabled && !caseSensitive);
            }
            break;

        case SearchFilterType::Parent: {
            if (!canPossiblyMatchSlashClause(clause, {}, {}, {}, dirClauseMask, hasDirMask)) {
                matched = false;
                break;
            }
            const std::wstring slashPath = normalizePathSeparators(getPath());
            const auto slashPos = slashPath.rfind(L'\\');
            if (slashPos != std::wstring::npos) {
                std::wstring parentPath = slashPath.substr(0, slashPos);
                while (parentPath.size() > 2 && parentPath.back() == L'\\') {
                    parentPath.pop_back();
                }
                if (clause.parentDriveRootOnly) {
                    matched = equalsIgnoreCase(parentPath, clause.pattern);
                } else if (clause.hasWildcard) {
                    if (caseSensitive) {
                        std::wstring pat = clause.rawPattern;
                        if (parentPath.size() >= 2 && std::iswalpha(parentPath[0]) && parentPath[1] == L':' &&
                            pat.size() >= 2 && std::iswalpha(pat[0]) && pat[1] == L':') {
                            parentPath[0] = static_cast<wchar_t>(std::towupper(parentPath[0]));
                            pat[0] = static_cast<wchar_t>(std::towupper(pat[0]));
                        }
                        matched = SearchExpression::matchWildcard(pat, parentPath, true);
                    } else {
                        matched = SearchExpression::matchWildcard(clause.pattern, parentPath, false);
                        if (!matched && pinyinEnabled && patternHasAsciiLowerAlpha(clause.pattern) &&
                            textHasCjkOrHighBmp(parentPath)) {
                            const std::wstring cleanPat = (clause.pattern.find(L'\'') != std::wstring::npos)
                                ? stripAsciiApostrophes(clause.pattern)
                                : clause.pattern;
                            std::wstring pyInitParent, pyFullParent;
                            buildDualPinyinForms(parentPath, pyInitParent, pyFullParent);
                            matched = SearchExpression::matchWildcard(cleanPat, pyInitParent, false) ||
                                      SearchExpression::matchWildcard(cleanPat, pyFullParent, false) ||
                                      matchMultiRepPathSegments(parentPath, cleanPat, true, false);
                        }
                    }
                } else if (clause.pattern.find(L'\\') != std::wstring::npos) {
                    const bool hasDrivePrefix = clause.rawPattern.size() >= 2 &&
                                                std::iswalpha(clause.rawPattern[0]) &&
                                                clause.rawPattern[1] == L':';
                    if (hasDrivePrefix) {
                        if (caseSensitive) {
                            matched = (parentPath.size() == clause.rawPattern.size()) &&
                                      (std::towupper(parentPath[0]) == std::towupper(clause.rawPattern[0])) &&
                                      (std::wstring_view(parentPath).substr(1) == std::wstring_view(clause.rawPattern).substr(1));
                        } else {
                            matched = equalsIgnoreCase(parentPath, clause.pattern);
                            if (!matched && pinyinEnabled && patternHasAsciiLowerAlpha(clause.pattern) &&
                                textHasCjkOrHighBmp(parentPath)) {
                                const std::wstring cleanPat = (clause.pattern.find(L'\'') != std::wstring::npos)
                                    ? stripAsciiApostrophes(clause.pattern)
                                    : clause.pattern;
                                std::wstring pyInitParent, pyFullParent;
                                buildDualPinyinForms(parentPath, pyInitParent, pyFullParent);
                                matched = equalsIgnoreCase(pyInitParent, cleanPat) ||
                                          equalsIgnoreCase(pyFullParent, cleanPat) ||
                                          matchMultiRepPathSegments(parentPath, cleanPat, false, true);
                            }
                        }
                    } else {
                        matched = caseSensitive
                            ? (parentPath.find(clause.rawPattern) != std::wstring::npos)
                            : containsIgnoreCase(parentPath, clause.pattern);
                        if (!matched && pinyinEnabled && !caseSensitive &&
                            patternHasAsciiLowerAlpha(clause.pattern) && textHasCjkOrHighBmp(parentPath)) {
                            const std::wstring cleanPat = (clause.pattern.find(L'\'') != std::wstring::npos)
                                ? stripAsciiApostrophes(clause.pattern)
                                : clause.pattern;
                            std::wstring pyInitParent, pyFullParent;
                            buildDualPinyinForms(parentPath, pyInitParent, pyFullParent);
                            matched = containsIgnoreCase(pyInitParent, cleanPat) ||
                                      containsIgnoreCase(pyFullParent, cleanPat) ||
                                      matchMultiRepPathSegments(parentPath, cleanPat, false, false);
                        }
                    }
                } else {
                    const auto parentSlash = parentPath.rfind(L'\\');
                    const std::wstring_view directParent = (parentSlash != std::wstring::npos)
                        ? std::wstring_view(parentPath).substr(parentSlash + 1)
                        : std::wstring_view{};
                    if (caseSensitive) {
                        matched = !directParent.empty() && directParent.find(clause.rawPattern) != std::wstring_view::npos;
                    } else {
                        matched = !directParent.empty() && containsIgnoreCase(directParent, clause.pattern);
                        if (!matched && pinyinEnabled && !directParent.empty() &&
                            patternHasAsciiLowerAlpha(clause.pattern) && textHasCjkOrHighBmp(directParent)) {
                            const std::wstring cleanPat = (clause.pattern.find(L'\'') != std::wstring::npos)
                                ? stripAsciiApostrophes(clause.pattern)
                                : clause.pattern;
                            std::wstring pyInitDir, pyFullDir;
                            buildDualPinyinForms(directParent, pyInitDir, pyFullDir);
                            matched = containsIgnoreCase(pyInitDir, cleanPat) ||
                                      containsIgnoreCase(pyFullDir, cleanPat);
                        }
                    }
                }
            }
            break;
        }

        case SearchFilterType::Exact:
            if (clause.hasWildcard) {
                matched = SearchExpression::matchWildcard(clause.rawPattern, record.fileName, caseSensitive);
            } else {
                matched = caseSensitive
                    ? (record.fileName == clause.rawPattern)
                    : equalsIgnoreCase(record.fileName, clause.pattern);
            }
            break;

        case SearchFilterType::WholeWord:
            matched = matchWholeWordInName(
                record.fileName, caseSensitive ? clause.rawPattern : clause.pattern, caseSensitive);
            break;

        case SearchFilterType::StartsWith:
            matched = matchStartsWithName(
                record.fileName, caseSensitive ? clause.rawPattern : clause.pattern, caseSensitive);
            break;

        case SearchFilterType::EndsWith:
            matched = matchEndsWithName(
                record.fileName, caseSensitive ? clause.rawPattern : clause.pattern, caseSensitive);
            break;

        case SearchFilterType::NameLength:
            matched = evalNumericComparison(static_cast<uint64_t>(record.fileName.size()), clause);
            break;

        case SearchFilterType::PathDepth: {
            const std::wstring& fullP = getPath();
            matched = !fullP.empty() && evalNumericComparison(computePathDepth(fullP), clause);
            break;
        }

        case SearchFilterType::Empty:
            if (record.isDirectory) {
                const std::wstring& fullP = getPath();
                matched = isDirectoryEmptyOnDisk(fullP);
            } else {
                uint64_t effectiveSize = record.fileSize;
                if (effectiveSize == 0) {
                    if (const WIN32_FILE_ATTRIBUTE_DATA* attr = getAttr()) {
                        if ((attr->dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0) {
                            effectiveSize = (static_cast<uint64_t>(attr->nFileSizeHigh) << 32) | attr->nFileSizeLow;
                        }
                    }
                }
                matched = (effectiveSize == 0);
            }
            break;

        case SearchFilterType::Regex:
            if (clause.linearRegex) {
                matched = t3k_rs_regex_is_match(
                    clause.linearRegex.get(),
                    reinterpret_cast<const uint16_t*>(record.fileName.data()),
                    record.fileName.size());
                if (!matched && allowFullPath) {
                    const std::wstring slashPath = normalizePathSeparators(getPath());
                    matched = t3k_rs_regex_is_match(
                        clause.linearRegex.get(),
                        reinterpret_cast<const uint16_t*>(slashPath.data()),
                        slashPath.size());
                }
            } else if (!clause.regexInvalid && clause.regexObj.has_value()) {
                try {
                    matched = std::regex_search(record.fileName.begin(), record.fileName.end(),
                                                clause.regexObj.value());
                    if (!matched && allowFullPath) {
                        const std::wstring slashPath = normalizePathSeparators(getPath());
                        matched = std::regex_search(slashPath, clause.regexObj.value());
                    }
                } catch (const std::regex_error&) {
                    matched = false;
                } catch (...) {
                    matched = false;
                }
            }
            break;

        case SearchFilterType::CaseSensitive:
            matched = matchTextSegment(effFileName, effNormName, clause, true);
            if (!matched && allowFullPath &&
                canPossiblyMatchSlashClause(clause, effFileName, {}, {}, dirClauseMask, hasDirMask)) {
                const std::wstring& fullP = getPath();
                matched = matchPathSegment(stripExt ? stripLeafExtension(fullP) : std::wstring_view(fullP), clause, true, false);
            }
            break;

        case SearchFilterType::PinyinOnly:
            if (!clause.hasPathSeparator) {
                if (recordSupportsPinyinFallback(record.fileName, record.pinyinInitials)) {
                    const auto& pat = clause.pinyinPattern.empty() ? clause.pattern : clause.pinyinPattern;
                    if (clause.hasWildcard) {
                        matched = (!effPyInit.empty() && SearchExpression::matchWildcard(pat, effPyInit)) ||
                                  SearchExpression::matchWildcard(pat, getEffPyFull());
                    } else {
                        matched = (!effPyInit.empty() && containsIgnoreCase(effPyInit, pat)) ||
                                  containsIgnoreCase(getEffPyFull(), pat);
                    }
                }
            } else if (allowFullPath &&
                       canPossiblyMatchSlashClause(clause, effFileName, effPyInit, rawEffPyFull, dirClauseMask, hasDirMask)) {
                const std::wstring& fullP = getPath();
                matched = matchPathSegment(
                    stripExt ? stripLeafExtension(fullP) : std::wstring_view(fullP),
                    clause, false, /*allowPinyin=*/true);
            }
            break;

        case SearchFilterType::NoPinyin:
            matched = matchTextSegment(effFileName, effNormName, clause, caseSensitive);
            if (!matched && allowFullPath &&
                canPossiblyMatchSlashClause(clause, effFileName, {}, {}, dirClauseMask, hasDirMask)) {
                const std::wstring& fullP = getPath();
                matched = matchPathSegment(stripExt ? stripLeafExtension(fullP) : std::wstring_view(fullP), clause, caseSensitive, false);
            }
            break;

        case SearchFilterType::Size:
            if (record.isDirectory && !allowDirectorySize) {
                matched = false;
            } else {
                uint64_t effectiveSize = record.fileSize;
                if (effectiveSize == 0 && !record.isDirectory) {
                    if (const WIN32_FILE_ATTRIBUTE_DATA* attr = getAttr()) {
                        if ((attr->dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY) == 0) {
                            effectiveSize = (static_cast<uint64_t>(attr->nFileSizeHigh) << 32) | attr->nFileSizeLow;
                        }
                    }
                }
                switch (clause.sizeOp) {
                    case SearchClause::SizeOp::Equal:
                        matched = (effectiveSize == clause.sizeBytes);
                        break;
                    case SearchClause::SizeOp::Greater:
                        matched = (effectiveSize > clause.sizeBytes);
                        break;
                    case SearchClause::SizeOp::GreaterEqual:
                        matched = (effectiveSize >= clause.sizeBytes);
                        break;
                    case SearchClause::SizeOp::Less:
                        matched = (effectiveSize < clause.sizeBytes);
                        break;
                    case SearchClause::SizeOp::LessEqual:
                        matched = (effectiveSize <= clause.sizeBytes);
                        break;
                    case SearchClause::SizeOp::Range:
                        matched = (effectiveSize >= clause.sizeBytes && effectiveSize <= clause.sizeMaxBytes);
                        break;
                }
            }
            break;

        case SearchFilterType::DateModified:
            if (!clause.hasValidDateRange) {
                matched = true;
            } else {
                uint64_t effectiveWriteTime = record.lastWriteTime;
                if (effectiveWriteTime == 0) {
                    if (const WIN32_FILE_ATTRIBUTE_DATA* attr = getAttr()) {
                        ULARGE_INTEGER uli{};
                        uli.LowPart = attr->ftLastWriteTime.dwLowDateTime;
                        uli.HighPart = attr->ftLastWriteTime.dwHighDateTime;
                        effectiveWriteTime = uli.QuadPart;
                    }
                }
                matched = (effectiveWriteTime > 0 &&
                           effectiveWriteTime >= clause.dateMinFileTime &&
                           effectiveWriteTime <= clause.dateMaxFileTime);
            }
            break;

        case SearchFilterType::DateCreated:
            if (!clause.hasValidDateRange) {
                matched = true;
            } else {
                uint64_t effectiveCreateTime = record.creationTime;
                if (effectiveCreateTime == 0) {
                    if (const WIN32_FILE_ATTRIBUTE_DATA* attr = getAttr()) {
                        ULARGE_INTEGER uli{};
                        uli.LowPart = attr->ftCreationTime.dwLowDateTime;
                        uli.HighPart = attr->ftCreationTime.dwHighDateTime;
                        effectiveCreateTime = uli.QuadPart;
                    }
                }
                matched = (effectiveCreateTime > 0 &&
                           effectiveCreateTime >= clause.dateMinFileTime &&
                           effectiveCreateTime <= clause.dateMaxFileTime);
            }
            break;

        case SearchFilterType::Content:
            // Content 过滤在内存初筛阶段始终放行候选文件，后续由内容解析引擎穿透
            matched = true;
            break;

        case SearchFilterType::None:
        default: {
            // 1. 优先在文件名中匹配 (零路径回溯，极致毫秒级热路径)
            matched = matchTextSegment(effFileName, effNormName, clause, caseSensitive);
            if (!matched && pinyinEnabled && clause.isAsciiOnly &&
                !isPureSuffixWildcardPattern(clause.rawPattern) &&
                recordSupportsPinyinFallback(record.fileName, record.pinyinInitials)) {
                const auto& pat = clause.pinyinPattern.empty() ? clause.pattern : clause.pinyinPattern;
                const bool allowPinyinFallback = !caseSensitive ||
                    (clause.rawPattern == clause.pattern &&
                     !(clause.hasWildcard
                       ? SearchExpression::matchWildcard(clause.pattern, effFileName, false)
                       : containsIgnoreCase(effFileName, clause.pattern)));
                if (allowPinyinFallback) {
                    if (clause.hasWildcard) {
                        matched = (!effPyInit.empty() && SearchExpression::matchWildcard(pat, effPyInit)) ||
                                  SearchExpression::matchWildcard(pat, getEffPyFull());
                    } else {
                        matched = (!effPyInit.empty() && containsIgnoreCase(effPyInit, pat)) ||
                                  containsIgnoreCase(getEffPyFull(), pat);
                    }
                }
            }

            // 2. 仅当该子句自身启用全路径匹配（如开启 matchPath、含斜杠、跨路径通配、取反或 path: 前缀）且文件名未命中时，才兜底在路径中匹配
            if (!matched && allowFullPath && !isPureSuffixWildcardPattern(clause.rawPattern) &&
                canPossiblyMatchSlashClause(clause, effFileName, effPyInit, rawEffPyFull, dirClauseMask, hasDirMask)) {
                const std::wstring& fullP = getPath();
                matched = matchPathSegment(
                    stripExt ? stripLeafExtension(fullP) : std::wstring_view(fullP),
                    clause, caseSensitive, pinyinEnabled && !caseSensitive);
            }
            break;
        }
    }

    return clause.isNegated ? !matched : matched;
}

uint64_t SearchExpression::computeDirectorySegmentMask(std::wstring_view dirSegmentName,
                                                       std::wstring_view pinyinInitials,
                                                       std::wstring_view pinyinFull) const noexcept {
    if (((m_separableGroupMask | m_slashPredicateMask) == 0) || dirSegmentName.empty()) {
        return 0;
    }

    std::wstring lazyDirPyFullBuf;
    bool lazyDirPyFullBuilt = false;
    auto getDirPyFull = [&]() -> std::wstring_view {
        if (!pinyinFull.empty()) return pinyinFull;
        if (!lazyDirPyFullBuilt) {
            PinyinEngine::BuildNormalizedFull(dirSegmentName, lazyDirPyFullBuf);
            lazyDirPyFullBuilt = true;
        }
        return lazyDirPyFullBuf;
    };

    uint64_t mask = 0;
    if (m_separableGroupMask != 0) {
        const size_t groupCount = std::min<size_t>(m_orGroups.size(), 64);
        for (size_t g = 0; g < groupCount; ++g) {
            const uint64_t bit = (1ULL << g);
            if ((m_separableGroupMask & bit) == 0) {
                continue;
            }
            const auto& group = m_orGroups[g];
            for (const auto& clause : group.clauses) {
                if (!isClauseSeparableForDir(clause)) {
                    continue;
                }
                const bool effCaseSensitive =
                    m_caseSensitive || (clause.filterType == SearchFilterType::CaseSensitive);
                bool segMatched = matchTextSegment(dirSegmentName, {}, clause, effCaseSensitive);
                if (!segMatched && m_pinyinEnabled && !effCaseSensitive && clause.isAsciiOnly &&
                    (clause.filterType == SearchFilterType::None ||
                     clause.filterType == SearchFilterType::Path ||
                     clause.filterType == SearchFilterType::FileOnly ||
                     clause.filterType == SearchFilterType::FolderOnly) &&
                    recordSupportsPinyinFallback(dirSegmentName, pinyinInitials)) {
                    const auto& pat = clause.pinyinPattern.empty() ? clause.pattern : clause.pinyinPattern;
                    segMatched = (!pinyinInitials.empty() && containsIgnoreCase(pinyinInitials, pat)) ||
                                 containsIgnoreCase(getDirPyFull(), pat);
                }
                if (segMatched) {
                    mask |= bit;
                    break;
                }
            }
        }
    }

    if (!m_slashDirPredicates.empty()) {
        wchar_t rootDriveBuf[2] = {L'\0', L':'};
        std::wstring_view slashSeg = dirSegmentName;
        if (dirSegmentName.size() == 1 && std::iswalpha(dirSegmentName[0]) && pinyinInitials.empty()) {
            rootDriveBuf[0] = dirSegmentName[0];
            slashSeg = std::wstring_view(rootDriveBuf, 2);
        }
        const bool hasCjkDirPinyin =
            !pinyinInitials.empty() && pinyinInitials.data() != dirSegmentName.data();

        auto evalSegOp = [](DirSegMatchOp op,
                            std::wstring_view candidate,
                            std::wstring_view needle,
                            bool cs) noexcept -> bool {
            switch (op) {
                case DirSegMatchOp::Contains:
                    return cs
                        ? (candidate.find(needle) != std::wstring_view::npos)
                        : containsIgnoreCase(candidate, needle);
                case DirSegMatchOp::Prefix:
                    return startsWithText(candidate, needle, cs);
                case DirSegMatchOp::Suffix:
                    return endsWithText(candidate, needle, cs);
                case DirSegMatchOp::Exact:
                    return cs ? (candidate == needle) : equalsIgnoreCase(candidate, needle);
            }
            return false;
        };

        for (const auto& pred : m_slashDirPredicates) {
            bool hit = evalSegOp(pred.op, slashSeg, pred.needle, pred.caseSensitive);
            if (!hit && hasCjkDirPinyin && pred.allowPinyin && (m_pinyinEnabled || pred.forcePinyin)) {
                if (pred.needle.find(L'\'') != std::wstring::npos) {
                    const std::wstring cleanNeedle = stripAsciiApostrophes(pred.needle);
                    hit = evalSegOp(pred.op, pinyinInitials, cleanNeedle, false) ||
                          evalSegOp(pred.op, getDirPyFull(), cleanNeedle, false);
                } else {
                    hit = evalSegOp(pred.op, pinyinInitials, pred.needle, false) ||
                          evalSegOp(pred.op, getDirPyFull(), pred.needle, false);
                }
            }
            if (hit) {
                mask |= (1ULL << pred.bitIndex);
            }
        }
    }
    return mask;
}

bool SearchExpression::matchesSeparable(const FileRecord& record, wchar_t driveLetter,
                                        uint64_t dirClauseMask) const noexcept {
    if (m_orGroups.empty()) return true;
    if ((dirClauseMask & m_negatedSeparableGroupMask) != 0) {
        return false;
    }

    const uint64_t dirSatisfiedMask =
        dirClauseMask & (record.isDirectory ? m_dirFolderSatisfiedMask : m_dirFileSatisfiedMask);

    static const std::wstring kEmptyPath;
    auto getNoPath = []() noexcept -> const std::wstring& { return kEmptyPath; };
    auto getNoAttr = []() noexcept -> const WIN32_FILE_ATTRIBUTE_DATA* { return nullptr; };

    for (size_t g = m_orGroups.size(); g-- > 0;) {
        if (g < 64 && ((dirSatisfiedMask >> g) & 1ULL) != 0) {
            continue;
        }
        const auto& group = m_orGroups[g];
        bool groupPassed = false;
        for (const auto& clause : group.clauses) {
            if (matchSingleClauseLazy(clause, record, driveLetter, getNoPath, getNoAttr,
                                      /*requiresFullPath=*/false, m_pinyinEnabled, m_caseSensitive,
                                      m_hasPureExtensionGroup, dirClauseMask, /*hasDirMask=*/true,
                                      m_hasFolderOnlyFilter)) {
                groupPassed = true;
                break;
            }
        }
        if (!groupPassed) return false;
    }
    return true;
}

SearchExpression::InMemoryMatchStatus SearchExpression::evaluateInMemoryWithDirMask(
    const FileRecord& record,
    wchar_t driveLetter,
    uint64_t dirClauseMask,
    bool isMetadataHydrated,
    const PathGetter& getFullPath) const {
    if (m_orGroups.empty()) {
        return InMemoryMatchStatus::Matched;
    }
    if ((dirClauseMask & m_negatedSeparableGroupMask) != 0) {
        return InMemoryMatchStatus::Rejected;
    }

    const uint64_t dirSatisfiedMask =
        dirClauseMask & (record.isDirectory ? m_dirFolderSatisfiedMask : m_dirFileSatisfiedMask);

    std::wstring cachedFullPath;
    bool pathLoaded = false;
    auto getOrFetchPath = [&]() -> const std::wstring& {
        if (!pathLoaded) {
            if (getFullPath) {
                cachedFullPath = getFullPath();
            }
            pathLoaded = true;
        }
        return cachedFullPath;
    };
    auto getNoAttr = []() noexcept -> const WIN32_FILE_ATTRIBUTE_DATA* { return nullptr; };

    bool hasDiskStatGroups = false;
    const size_t groupCount = m_orGroups.size();
    for (size_t g = 0; g < groupCount; ++g) {
        const auto& group = m_orGroups[g];
        if (groupRequiresDiskStat(group)) {
            hasDiskStatGroups = true;
            continue;
        }

        if (g < 64) {
            const uint64_t bit = (1ULL << g);
            if ((dirSatisfiedMask & bit) != 0) {
                continue;
            }
            if ((m_separableGroupMask & bit) != 0) {
                bool groupPassed = false;
                for (const auto& clause : group.clauses) {
                    if (matchSingleClauseLazy(clause, record, driveLetter, getOrFetchPath, getNoAttr,
                                              /*requiresFullPath=*/false, m_pinyinEnabled, m_caseSensitive,
                                              m_hasPureExtensionGroup, dirClauseMask, /*hasDirMask=*/true,
                                              m_hasFolderOnlyFilter)) {
                        groupPassed = true;
                        break;
                    }
                }
                if (!groupPassed) {
                    return InMemoryMatchStatus::Rejected;
                }
                continue;
            }
        }

        bool groupPassed = false;
        for (const auto& clause : group.clauses) {
            if (matchSingleClauseLazy(clause, record, driveLetter, getOrFetchPath, getNoAttr,
                                      /*allowFullPathFallback=*/true, m_pinyinEnabled, m_caseSensitive,
                                      m_hasPureExtensionGroup, dirClauseMask, /*hasDirMask=*/true,
                                      m_hasFolderOnlyFilter)) {
                groupPassed = true;
                break;
            }
        }
        if (!groupPassed) {
            return InMemoryMatchStatus::Rejected;
        }
    }

    if (!hasDiskStatGroups) {
        return InMemoryMatchStatus::Matched;
    }

    bool anyGroupNeedsStat = false;
    for (const auto& group : m_orGroups) {
        if (!groupRequiresDiskStat(group)) {
            continue;
        }
        bool groupPassed = false;
        bool hasIndeterminateClause = false;
        for (const auto& clause : group.clauses) {
            if (clause.filterType == SearchFilterType::Size &&
                !record.isDirectory && !isMetadataHydrated && record.fileSize == 0) {
                hasIndeterminateClause = true;
                continue;
            }
            if (clause.filterType == SearchFilterType::DateModified &&
                clause.hasValidDateRange && !isMetadataHydrated && record.lastWriteTime == 0) {
                hasIndeterminateClause = true;
                continue;
            }
            if (clause.filterType == SearchFilterType::DateCreated &&
                clause.hasValidDateRange && !isMetadataHydrated && record.creationTime == 0) {
                hasIndeterminateClause = true;
                continue;
            }
            if (clause.filterType == SearchFilterType::Empty &&
                (record.isDirectory || (!isMetadataHydrated && record.fileSize == 0))) {
                hasIndeterminateClause = true;
                continue;
            }
            if (matchSingleClauseLazy(clause, record, driveLetter, getOrFetchPath, getNoAttr,
                                      /*allowFullPathFallback=*/true, m_pinyinEnabled, m_caseSensitive,
                                      m_hasPureExtensionGroup, dirClauseMask, /*hasDirMask=*/true,
                                      m_hasFolderOnlyFilter)) {
                groupPassed = true;
                break;
            }
        }
        if (!groupPassed) {
            if (!hasIndeterminateClause) {
                return InMemoryMatchStatus::Rejected;
            }
            anyGroupNeedsStat = true;
        }
    }

    return anyGroupNeedsStat
        ? InMemoryMatchStatus::NeedsDiskStat
        : InMemoryMatchStatus::Matched;
}

bool SearchExpression::matchesWithDirMask(const FileRecord& record, wchar_t driveLetter,
                                          uint64_t dirClauseMask,
                                          const PathGetter& getFullPath,
                                          const StatHydrateCallback& onStatHydrated) const {
    if (m_orGroups.empty()) return true;

    // 快速短路：若任何单子句取反可分离组已在祖先目录命中（如 !.git / !node_modules），单条位指令直接淘汰
    if ((dirClauseMask & m_negatedSeparableGroupMask) != 0) {
        return false;
    }

    const uint64_t dirSatisfiedMask =
        dirClauseMask & (record.isDirectory ? m_dirFolderSatisfiedMask : m_dirFileSatisfiedMask);

    std::wstring cachedFullPath;
    bool pathLoaded = false;
    auto getOrFetchPath = [&]() -> const std::wstring& {
        if (!pathLoaded) {
            if (getFullPath) {
                cachedFullPath = getFullPath();
            }
            pathLoaded = true;
        }
        return cachedFullPath;
    };

    WIN32_FILE_ATTRIBUTE_DATA cachedAttrData{};
    bool attrLoaded = false;
    bool attrValid = false;
    auto getOrFetchAttr = [&]() -> const WIN32_FILE_ATTRIBUTE_DATA* {
        if (!attrLoaded) {
            attrLoaded = true;
            const std::wstring& fullPath = getOrFetchPath();
            if (!fullPath.empty()) {
                attrValid = (GetFileAttributesExW(fullPath.c_str(), GetFileExInfoStandard, &cachedAttrData) != FALSE);
                if (attrValid && onStatHydrated && record.fileReferenceNumber != 0) {
                    const uint64_t fSize =
                        (static_cast<uint64_t>(cachedAttrData.nFileSizeHigh) << 32) |
                        static_cast<uint64_t>(cachedAttrData.nFileSizeLow);
                    ULARGE_INTEGER cTime{};
                    cTime.LowPart = cachedAttrData.ftCreationTime.dwLowDateTime;
                    cTime.HighPart = cachedAttrData.ftCreationTime.dwHighDateTime;
                    ULARGE_INTEGER mTime{};
                    mTime.LowPart = cachedAttrData.ftLastWriteTime.dwLowDateTime;
                    mTime.HighPart = cachedAttrData.ftLastWriteTime.dwHighDateTime;
                    onStatHydrated(record.fileReferenceNumber, fSize, cTime.QuadPart, mTime.QuadPart);
                }
            }
        }
        return attrValid ? &cachedAttrData : nullptr;
    };

    bool hasDiskStatGroups = false;
    const size_t groupCount = m_orGroups.size();
    for (size_t g = 0; g < groupCount; ++g) {
        const auto& group = m_orGroups[g];
        if (groupRequiresDiskStat(group)) {
            hasDiskStatGroups = true;
            continue;
        }

        if (g < 64) {
            const uint64_t bit = (1ULL << g);
            if ((dirSatisfiedMask & bit) != 0) {
                continue;
            }
            if ((m_separableGroupMask & bit) != 0) {
                bool groupPassed = false;
                for (const auto& clause : group.clauses) {
                    if (matchSingleClauseLazy(clause, record, driveLetter, getOrFetchPath, getOrFetchAttr,
                                              /*requiresFullPath=*/false, m_pinyinEnabled, m_caseSensitive,
                                              m_hasPureExtensionGroup, dirClauseMask, /*hasDirMask=*/true,
                                              m_hasFolderOnlyFilter)) {
                        groupPassed = true;
                        break;
                    }
                }
                if (!groupPassed) return false;
                continue;
            }
        }

        bool groupPassed = false;
        for (const auto& clause : group.clauses) {
            if (matchSingleClauseLazy(clause, record, driveLetter, getOrFetchPath, getOrFetchAttr,
                                      /*allowFullPathFallback=*/true, m_pinyinEnabled, m_caseSensitive,
                                      m_hasPureExtensionGroup, dirClauseMask, /*hasDirMask=*/true,
                                      m_hasFolderOnlyFilter)) {
                groupPassed = true;
                break;
            }
        }
        if (!groupPassed) return false;
    }

    if (hasDiskStatGroups) {
        for (const auto& group : m_orGroups) {
            if (!groupRequiresDiskStat(group)) continue;
            bool groupPassed = false;
            for (const auto& clause : group.clauses) {
                if (matchSingleClauseLazy(clause, record, driveLetter, getOrFetchPath, getOrFetchAttr,
                                          /*allowFullPathFallback=*/true, m_pinyinEnabled, m_caseSensitive,
                                          m_hasPureExtensionGroup, dirClauseMask, /*hasDirMask=*/true,
                                          m_hasFolderOnlyFilter)) {
                    groupPassed = true;
                    break;
                }
            }
            if (!groupPassed) return false;
        }
    }
    return true;
}

bool SearchExpression::matchesWithLazyPath(const FileRecord& record, wchar_t driveLetter,
                                           const PathGetter& getFullPath,
                                           const StatHydrateCallback& onStatHydrated) const {
    if (m_orGroups.empty()) return true;

    std::wstring cachedFullPath;
    bool pathLoaded = false;
    auto getOrFetchPath = [&]() -> const std::wstring& {
        if (!pathLoaded) {
            if (getFullPath) {
                cachedFullPath = getFullPath();
            }
            pathLoaded = true;
        }
        return cachedFullPath;
    };

    WIN32_FILE_ATTRIBUTE_DATA cachedAttrData{};
    bool attrLoaded = false;
    bool attrValid = false;
    auto getOrFetchAttr = [&]() -> const WIN32_FILE_ATTRIBUTE_DATA* {
        if (!attrLoaded) {
            attrLoaded = true;
            const std::wstring& fullPath = getOrFetchPath();
            if (!fullPath.empty()) {
                attrValid = (GetFileAttributesExW(fullPath.c_str(), GetFileExInfoStandard, &cachedAttrData) != FALSE);
                if (attrValid && onStatHydrated && record.fileReferenceNumber != 0) {
                    const uint64_t fSize =
                        (static_cast<uint64_t>(cachedAttrData.nFileSizeHigh) << 32) |
                        static_cast<uint64_t>(cachedAttrData.nFileSizeLow);
                    ULARGE_INTEGER cTime{};
                    cTime.LowPart = cachedAttrData.ftCreationTime.dwLowDateTime;
                    cTime.HighPart = cachedAttrData.ftCreationTime.dwHighDateTime;
                    ULARGE_INTEGER mTime{};
                    mTime.LowPart = cachedAttrData.ftLastWriteTime.dwLowDateTime;
                    mTime.HighPart = cachedAttrData.ftLastWriteTime.dwHighDateTime;
                    onStatHydrated(record.fileReferenceNumber, fSize, cTime.QuadPart, mTime.QuadPart);
                }
            }
        }
        return attrValid ? &cachedAttrData : nullptr;
    };

    // Pass 1: 优先执行不需要磁盘元数据探测 (Size / DateModified) 的纯内存过滤组，纳秒级淘汰 99.9% 的无关记录
    bool hasDiskStatGroups = false;
    for (const auto& group : m_orGroups) {
        if (groupRequiresDiskStat(group)) {
            hasDiskStatGroups = true;
            continue;
        }
        bool groupPassed = false;
        for (const auto& clause : group.clauses) {
            if (matchSingleClauseLazy(clause, record, driveLetter, getOrFetchPath, getOrFetchAttr,
                                      /*allowFullPathFallback=*/true, m_pinyinEnabled, m_caseSensitive,
                                      m_hasPureExtensionGroup, 0, false, m_hasFolderOnlyFilter)) {
                groupPassed = true;
                break;
            }
        }
        if (!groupPassed) return false;
    }

    // Pass 2: 仅对通过内存过滤的候选记录执行 Size / DateModified 过滤（若内存记录未缓存文件大小或修改时间则按需单次调用 GetFileAttributesExW）
    if (hasDiskStatGroups) {
        for (const auto& group : m_orGroups) {
            if (!groupRequiresDiskStat(group)) continue;
            bool groupPassed = false;
            for (const auto& clause : group.clauses) {
                if (matchSingleClauseLazy(clause, record, driveLetter, getOrFetchPath, getOrFetchAttr,
                                          /*allowFullPathFallback=*/true, m_pinyinEnabled, m_caseSensitive,
                                          m_hasPureExtensionGroup, 0, false, m_hasFolderOnlyFilter)) {
                    groupPassed = true;
                    break;
                }
            }
            if (!groupPassed) return false;
        }
    }
    return true;
}

bool SearchExpression::matches(const FileRecord& record, wchar_t driveLetter,
                               const std::wstring& fullPath) const {
    return matchesWithLazyPath(record, driveLetter, [&fullPath]() {
        return fullPath;
    });
}

int SearchExpression::calculateRank(const FileRecord& record) const {
    if (m_hasContentFilter && !m_contentQuery.empty()) {
        if (m_caseSensitive) {
            return record.fileName.find(m_contentQuery) != std::wstring_view::npos ? 0 : 1;
        }
        std::wstring normContentQuery = normalize(m_contentQuery);
        if (containsIgnoreCase(record.fileName, normContentQuery)) {
            return 0;
        }
        return 1;
    }
    const std::wstring& targetQuery = m_rankingQuery.empty() ? m_normalizedQuery : m_rankingQuery;
    if (targetQuery.empty()) return 6;

    const std::wstring_view stem = record.isDirectory
        ? record.fileName
        : stripLeafExtension(record.fileName);
    const std::wstring_view pyInitStem = record.isDirectory
        ? record.pinyinInitials
        : stripLeafExtension(record.pinyinInitials);
    const bool hasCjkRecord = recordSupportsPinyinFallback(record.fileName, record.pinyinInitials);
    const bool allowRecordPinyinRank = m_pinyinEnabled && hasCjkRecord;

    std::wstring lazyPyFullStemBuf;
    bool lazyPyFullStemBuilt = false;
    auto getPyFullStem = [&]() -> std::wstring_view {
        if (!record.pinyinFull.empty()) {
            return record.isDirectory
                ? record.pinyinFull
                : stripLeafExtension(record.pinyinFull);
        }
        if (!hasCjkRecord) {
            return stem;
        }
        if (!lazyPyFullStemBuilt) {
            PinyinEngine::BuildNormalizedFull(stem, lazyPyFullStemBuf);
            lazyPyFullStemBuilt = true;
        }
        return lazyPyFullStemBuf;
    };

    if (equalsIgnoreCase(record.fileName, targetQuery)) return 0;

    if (m_rankingTerms.size() >= 2) {
        if (equalsIgnoreCase(stem, targetQuery)) return 0;

        // 提取文件扩展名（仅当查询中不含独立纯后缀过滤组如 *.log / ext:pdf 时，扩展名参与多词匹配打分）
        const std::wstring_view ext =
            (!record.isDirectory && !m_hasPureExtensionGroup &&
             stem.size() + 1 < record.fileName.size() &&
             record.fileName[stem.size()] == L'.')
                ? record.fileName.substr(stem.size() + 1)
                : std::wstring_view{};

        auto matchesExtExact = [&](std::wstring_view term) noexcept -> bool {
            if (ext.empty() || term.empty()) return false;
            if (term.front() == L'.') {
                term.remove_prefix(1);
                if (term.empty()) return false;
            }
            return equalsIgnoreCase(ext, term);
        };

        const size_t termCount = m_rankingTerms.size();

        // 1. 精确「主干 + 扩展名」全匹配（如搜 "chrome exe" / "chrome .exe" / "exe chrome" / "wx exe" 命中 "chrome.exe" / "微信.exe"）
        if (!ext.empty()) {
            if (matchesExtExact(m_rankingTerms.back()) &&
                targetQuery.size() > m_rankingTerms.back().size() + 1) {
                const size_t prefixLen = targetQuery.size() - m_rankingTerms.back().size() - 1;
                const std::wstring_view stemQuery(targetQuery.data(), prefixLen);
                if (equalsIgnoreCase(stem, stemQuery) ||
                    (allowRecordPinyinRank &&
                     ((!pyInitStem.empty() && equalsIgnoreCase(pyInitStem, stemQuery)) ||
                      equalsIgnoreCase(getPyFullStem(), stemQuery)))) {
                    return 0;
                }
            }
            if (termCount == 2 && matchesExtExact(m_rankingTerms[0])) {
                const std::wstring_view stemQuery = m_rankingTerms[1];
                if (equalsIgnoreCase(stem, stemQuery) ||
                    (allowRecordPinyinRank &&
                     ((!pyInitStem.empty() && equalsIgnoreCase(pyInitStem, stemQuery)) ||
                      equalsIgnoreCase(getPyFullStem(), stemQuery)))) {
                    return 0;
                }
            }
        }

        if (startsWithIgnoreCase(stem, targetQuery)) return 1;

        size_t stemMatchedCount = 0;
        size_t fileNameMatchedCount = 0;
        bool hasStemPrefixMatch = false;
        bool hasExactStemTerm = false;

        for (size_t i = 0; i < termCount; ++i) {
            const auto& term = m_rankingTerms[i];
            const bool isExtExact = matchesExtExact(term);

            bool hitStem = containsIgnoreCase(stem, term);
            bool hitStemPinyin = false;
            if (!hitStem && allowRecordPinyinRank) {
                hitStemPinyin = (!pyInitStem.empty() && containsIgnoreCase(pyInitStem, term)) ||
                                containsIgnoreCase(getPyFullStem(), term);
                hitStem = hitStemPinyin;
            }

            bool hitFullName = hitStem;
            if (!hitFullName && !record.isDirectory && !m_hasPureExtensionGroup) {
                hitFullName = isExtExact || containsIgnoreCase(record.fileName, term);
            }

            if (hitStem) {
                ++stemMatchedCount;
                if (!hitStemPinyin && equalsIgnoreCase(stem, term)) {
                    hasExactStemTerm = true;
                }
                if (i == 0 || (termCount == 2 && i == 1 && matchesExtExact(m_rankingTerms[0]))) {
                    if (startsWithIgnoreCase(stem, term) ||
                        (allowRecordPinyinRank &&
                         ((!pyInitStem.empty() && startsWithIgnoreCase(pyInitStem, term)) ||
                          startsWithIgnoreCase(getPyFullStem(), term)))) {
                        hasStemPrefixMatch = true;
                    }
                }
            }
            if (hitFullName) {
                ++fileNameMatchedCount;
            }
        }

        // 2. 全部关键词均命中完整文件名（含扩展名）：显著高于任何目录拼凑命中
        if (fileNameMatchedCount == termCount) {
            if (hasExactStemTerm || hasStemPrefixMatch) {
                return 1;
            }
            return 2;
        }

        // 3. 部分关键词命中文件名（多见于开启 matchPath 时的目录 + 文件名拼凑命中）
        if (fileNameMatchedCount > 0) {
            if (stemMatchedCount > 0) {
                const size_t missing = termCount - fileNameMatchedCount;
                return 3 + static_cast<int>(std::min<size_t>(missing, 2));
            }
            // 主干零命中、仅靠扩展名蹭中（如 Chrome\Application\elevation_service.exe 匹配 "chrome exe"）
            return 6;
        }

        // 4. 文件名零命中，纯父目录路径命中
        return 7;
    }

    if (!m_slashLeafRankHint.empty()) {
        if (equalsIgnoreCase(record.fileName, m_slashLeafRankHint) ||
            equalsIgnoreCase(stem, m_slashLeafRankHint)) {
            return 1;
        }
        if (allowRecordPinyinRank && ((!pyInitStem.empty() && equalsIgnoreCase(pyInitStem, m_slashLeafRankHint)) ||
                                      equalsIgnoreCase(getPyFullStem(), m_slashLeafRankHint))) {
            return 2;
        }
        if (startsWithIgnoreCase(stem, m_slashLeafRankHint) ||
            (allowRecordPinyinRank && ((!pyInitStem.empty() && startsWithIgnoreCase(pyInitStem, m_slashLeafRankHint)) ||
                                       startsWithIgnoreCase(getPyFullStem(), m_slashLeafRankHint)))) {
            return 3;
        }
        if (containsIgnoreCase(stem, m_slashLeafRankHint) ||
            (allowRecordPinyinRank && ((!pyInitStem.empty() && containsIgnoreCase(pyInitStem, m_slashLeafRankHint)) ||
                                       containsIgnoreCase(getPyFullStem(), m_slashLeafRankHint)))) {
            return 5;
        }
    }

    if (startsWithIgnoreCase(stem, targetQuery)) return 1;
    if (allowRecordPinyinRank && m_isAsciiQuery) {
        const auto& q = m_cleanAsciiQuery.empty() ? targetQuery : m_cleanAsciiQuery;
        const std::wstring_view pyFullStem = getPyFullStem();
        if (startsWithIgnoreCase(pyFullStem, q)) return 2;
        if (!pyInitStem.empty() && startsWithIgnoreCase(pyInitStem, q)) return 3;
        if (containsIgnoreCase(stem, targetQuery)) return 4;
        if (containsIgnoreCase(pyFullStem, q)) return 5;
        if (!pyInitStem.empty() && containsIgnoreCase(pyInitStem, q)) return 6;
    } else {
        if (containsIgnoreCase(stem, targetQuery)) return 4;
    }
    return 7;
}

bool SearchExpression::isDirectoryFallbackRank(int rank) const noexcept {
    if (m_hasContentFilter) {
        return false;
    }
    if (m_rankingTerms.size() >= 2) {
        return rank >= 3;
    }
    return rank >= 7;
}

bool SearchExpression::isExactStemMatch(const FileRecord& record) const noexcept {
    if (m_hasContentFilter) {
        return false;
    }
    const std::wstring& targetQuery = m_rankingQuery.empty() ? m_normalizedQuery : m_rankingQuery;
    if (targetQuery.empty()) {
        return false;
    }
    const std::wstring_view stem = record.isDirectory
        ? record.fileName
        : stripLeafExtension(record.fileName);
    if (m_rankingTerms.size() == 1) {
        return equalsIgnoreCase(stem, m_rankingTerms[0]) ||
               equalsIgnoreCase(record.fileName, m_rankingTerms[0]);
    }
    if (m_rankingTerms.size() >= 2) {
        if (equalsIgnoreCase(record.fileName, targetQuery) || equalsIgnoreCase(stem, targetQuery)) {
            return true;
        }
        const std::wstring_view ext =
            (!record.isDirectory && !m_hasPureExtensionGroup &&
             stem.size() + 1 < record.fileName.size() &&
             record.fileName[stem.size()] == L'.')
                ? record.fileName.substr(stem.size() + 1)
                : std::wstring_view{};
        if (!ext.empty()) {
            auto matchesExtExact = [&](std::wstring_view term) noexcept -> bool {
                if (term.empty()) return false;
                if (term.front() == L'.') {
                    term.remove_prefix(1);
                    if (term.empty()) return false;
                }
                return equalsIgnoreCase(ext, term);
            };
            if (matchesExtExact(m_rankingTerms.back()) &&
                targetQuery.size() > m_rankingTerms.back().size() + 1) {
                const size_t prefixLen = targetQuery.size() - m_rankingTerms.back().size() - 1;
                if (equalsIgnoreCase(stem, std::wstring_view(targetQuery.data(), prefixLen))) {
                    return true;
                }
            }
            if (m_rankingTerms.size() == 2 && matchesExtExact(m_rankingTerms[0]) &&
                equalsIgnoreCase(stem, m_rankingTerms[1])) {
                return true;
            }
        }
        return false;
    }
    if (!m_slashLeafRankHint.empty()) {
        return equalsIgnoreCase(record.fileName, m_slashLeafRankHint) ||
               equalsIgnoreCase(stem, m_slashLeafRankHint);
    }
    return equalsIgnoreCase(stem, targetQuery) || equalsIgnoreCase(record.fileName, targetQuery);
}
