#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// InPlaceTranslateLayoutRules.h — 截图原位译图文本分类、代码防火墙与结构化分段纯策略规则
//
// 职责:
//   1. 不可译技术串/料号/SQL/JSON/Commit Hash 识别防火墙；
//   2. 列表圆点/序号、独立圆点块、行尾 PR/Hash Pill 及 ISO 日期/时间戳/Conventional Commit
//      等结构化条目首尾分类，防止更新日志/列表被粘连压成单个大段；
//   3. 保持 InPlaceTranslateEngine.cpp 高内聚与文件行数健康。
// ─────────────────────────────────────────────────────────────────────────────

#include "core/utils/WinUtils.h"

#include <opencv2/core/types.hpp>

#include <algorithm>
#include <cctype>
#include <cstdint>
#include <cwctype>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::capture::in_place_rules {

inline std::string trimWhitespace(std::string_view sv) {
    size_t s = 0;
    while (s < sv.size() && std::isspace(static_cast<unsigned char>(sv[s]))) ++s;
    size_t e = sv.size();
    while (e > s && std::isspace(static_cast<unsigned char>(sv[e - 1]))) --e;
    return std::string(sv.substr(s, e - s));
}

inline bool looksLikeUrlOrFilePath(std::string_view sv) noexcept {
    const std::string t = trimWhitespace(sv);
    if (t.size() < 4) return false;
    if (t.find(' ') != std::string::npos) return false;
    if (t.rfind("http://", 0) == 0 || t.rfind("https://", 0) == 0 ||
        t.rfind("ftp://", 0) == 0 || t.rfind("www.", 0) == 0) {
        return true;
    }
    if (t.size() >= 3 && std::isalpha(static_cast<unsigned char>(t[0])) &&
        t[1] == ':' && (t[2] == '\\' || t[2] == '/')) {
        return true;
    }
    return false;
}

/// 跳过无空格的工业料号、序列号、工单号与软件版本号（如 ZZ00445707、501023856AA、AS0002、V8.6.0.724）
inline bool looksLikeIdentifierOrSerialCode(std::string_view sv) noexcept {
    const std::string t = trimWhitespace(sv);
    if (t.size() < 4) return false;
    if (t.find(' ') != std::string::npos) return false;

    // 剥离外层圆/方括号后识别 6~40 位紧凑十六进制 Commit Hash（如 (0fa443b) / (87cb61b) / [a1b2c3d]）
    {
        std::string_view core = t;
        if (core.size() >= 8 &&
            ((core.front() == '(' && core.back() == ')') ||
             (core.front() == '[' && core.back() == ']'))) {
            core = core.substr(1, core.size() - 2);
        }
        if (core.size() >= 6 && core.size() <= 40) {
            size_t hexDigits = 0;
            size_t hexLetters = 0;
            bool allHex = true;
            for (unsigned char c : core) {
                if (c >= '0' && c <= '9') {
                    ++hexDigits;
                } else if ((c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F')) {
                    ++hexLetters;
                } else {
                    allHex = false;
                    break;
                }
            }
            if (allHex && hexDigits >= 2 && hexLetters >= 1) {
                return true;
            }
        }
    }

    size_t upper = 0;
    size_t lower = 0;
    size_t digits = 0;
    size_t otherPunct = 0;
    for (unsigned char c : t) {
        if (c >= 0x80) return false; // 含非 ASCII 文本（如中文型号“奇瑞T1Q项目”）必须保留翻译
        if (c >= 'A' && c <= 'Z') {
            ++upper;
        } else if (c >= 'a' && c <= 'z') {
            ++lower;
        } else if (c >= '0' && c <= '9') {
            ++digits;
        } else if (c == '-' || c == '_' || c == '.' || c == '/' || c == ':') {
            ++otherPunct;
        } else {
            return false;
        }
    }
    if (digits < 2) return false;
    if ((t[0] == 'v' || t[0] == 'V') && (upper + lower == 1) && digits >= 2) {
        return true;
    }
    if (lower == 0 && upper >= 1 && digits >= 2) {
        return true;
    }
    if (digits >= 4 && otherPunct >= 1 && lower <= 2) {
        return true;
    }
    if (otherPunct == 0 && digits >= 2 && digits <= 6 &&
        t[0] >= 'A' && t[0] <= 'Z' && (upper + lower) >= 3 && (upper + lower) <= 18) {
        size_t alphaPrefix = 0;
        while (alphaPrefix < t.size() && std::isalpha(static_cast<unsigned char>(t[alphaPrefix]))) {
            ++alphaPrefix;
        }
        size_t digitSuffix = alphaPrefix;
        while (digitSuffix < t.size() && std::isdigit(static_cast<unsigned char>(t[digitSuffix]))) {
            ++digitSuffix;
        }
        if (alphaPrefix >= 3 && digitSuffix == t.size() && (digitSuffix - alphaPrefix) >= 2) {
            return true;
        }
    }
    return false;
}

inline bool isSingleCodeIdentifierToken(std::string_view token) noexcept {
    if (token.size() < 2) return false;
    bool hasAlpha = false;
    bool hasLower = false;
    bool hasInternalUpper = false;
    bool hasUnderscore = false;
    bool hasUpper = false;
    for (size_t i = 0; i < token.size(); ++i) {
        const unsigned char c = static_cast<unsigned char>(token[i]);
        if (c >= 0x80) return false;
        if (c >= 'A' && c <= 'Z') {
            hasAlpha = true;
            hasUpper = true;
            if (i > 0 && hasLower) {
                hasInternalUpper = true;
            }
        } else if (c >= 'a' && c <= 'z') {
            hasAlpha = true;
            hasLower = true;
            if (i > 1 && hasUpper && static_cast<unsigned char>(token[i - 1]) >= 'A' &&
                static_cast<unsigned char>(token[i - 1]) <= 'Z' &&
                static_cast<unsigned char>(token[i - 2]) >= 'A' &&
                static_cast<unsigned char>(token[i - 2]) <= 'Z') {
                hasInternalUpper = true;
            }
        } else if (c >= '0' && c <= '9') {
            // allow digits
        } else if (c == '_') {
            hasUnderscore = true;
        } else if (c == '$' || c == '-' || c == '.') {
            // allow identifier punct
        } else {
            return false;
        }
    }
    if (!hasAlpha) return false;
    if (hasUnderscore) return true;
    if (hasInternalUpper) return true;
    if (token[0] == '$') return true;
    return false;
}

/// 纯 SQL 查询语句与跨行 WHERE 谓词续行防火墙（0 误杀正常英文句子，如 "Select an item from the list."）
inline bool looksLikeSqlStatementOrClause(std::string_view sv) noexcept {
    if (sv.size() < 10) return false;

    std::string ascii;
    ascii.reserve(sv.size());
    for (size_t i = 0; i < sv.size(); ++i) {
        const unsigned char c = static_cast<unsigned char>(sv[i]);
        if (c < 0x80) {
            ascii.push_back(static_cast<char>(c));
            continue;
        }
        if (c == 0xC2 && i + 1 < sv.size() && static_cast<unsigned char>(sv[i + 1]) == 0xA0) {
            ascii.push_back(' ');
            ++i;
            continue;
        }
        if (c == 0xE2 && i + 2 < sv.size() && static_cast<unsigned char>(sv[i + 1]) == 0x80) {
            const unsigned char b2 = static_cast<unsigned char>(sv[i + 2]);
            if (b2 == 0x98 || b2 == 0x99) {
                ascii.push_back('\'');
                i += 2;
                continue;
            }
            if (b2 == 0x9C || b2 == 0x9D) {
                ascii.push_back('"');
                i += 2;
                continue;
            }
        }
        return false;
    }

    bool hasDottedIdent = false;
    bool hasComparisonOp = false;
    bool hasQuotedLiteral = false;
    for (size_t i = 0; i < ascii.size(); ++i) {
        const unsigned char c = static_cast<unsigned char>(ascii[i]);
        if (c == '=' || (c == '<' && i + 1 < ascii.size() && ascii[i + 1] == '>')) {
            hasComparisonOp = true;
        } else if (c == '.' && i > 0 && i + 1 < ascii.size()) {
            const unsigned char prev = static_cast<unsigned char>(ascii[i - 1]);
            const unsigned char next = static_cast<unsigned char>(ascii[i + 1]);
            const bool prevOk = std::isalnum(prev) || prev == '_' || prev == '"' || prev == ']' || prev == '`';
            const bool nextOk = std::isalpha(next) || next == '_' || next == '*' || next == '"' || next == '[' || next == '`';
            if (prevOk && nextOk) {
                size_t p = i;
                bool prefixHasAlpha = false;
                while (p > 0) {
                    const unsigned char pc = static_cast<unsigned char>(ascii[p - 1]);
                    if (std::isalnum(pc) || pc == '_' || pc == '"' || pc == '[' || pc == ']' || pc == '`') {
                        if (std::isalpha(pc) || pc == '_') prefixHasAlpha = true;
                        --p;
                    } else {
                        break;
                    }
                }
                if (prefixHasAlpha) {
                    hasDottedIdent = true;
                }
            }
        } else if (c == '\'' && (i == 0 || !std::isalpha(static_cast<unsigned char>(ascii[i - 1])))) {
            const size_t closeQ = ascii.find('\'', i + 1);
            if (closeQ != std::string::npos && (closeQ - i) <= 64) {
                hasQuotedLiteral = true;
                i = closeQ;
            }
        }
    }

    std::vector<std::string> words;
    words.reserve(16);
    for (size_t i = 0; i < ascii.size();) {
        const unsigned char c = static_cast<unsigned char>(ascii[i]);
        if (std::isalpha(c) || c == '_') {
            size_t j = i;
            std::string w;
            while (j < ascii.size() &&
                   (std::isalpha(static_cast<unsigned char>(ascii[j])) || ascii[j] == '_')) {
                w.push_back(static_cast<char>(std::toupper(static_cast<unsigned char>(ascii[j]))));
                ++j;
            }
            words.push_back(std::move(w));
            i = j;
        } else {
            ++i;
        }
    }
    if (words.size() < 2) return false;

    auto hasWord = [&](std::string_view target) noexcept -> bool {
        for (const auto& w : words) {
            if (w == target) return true;
        }
        return false;
    };
    auto isEnglishArticleOrPronoun = [](std::string_view w) noexcept -> bool {
        return w == "THE" || w == "A" || w == "AN" || w == "YOUR" || w == "THIS" ||
               w == "THAT" || w == "THESE" || w == "THOSE" || w == "ALL" || w == "ANY" ||
               w == "OUR" || w == "MY" || w == "ITS" || w == "THEIR" || w == "SOME" ||
               w == "EACH" || w == "EVERY";
    };

    const bool hasSemicolonEnd = (!ascii.empty() && ascii.back() == ';');
    const bool hasSqlStar = (ascii.find(".*") != std::string::npos) ||
                            (words[0] == "SELECT" && ascii.find('*') != std::string::npos);

    if (words[0] == "SELECT") {
        if (hasWord("FROM") &&
            (hasSqlStar || hasDottedIdent || hasComparisonOp || hasQuotedLiteral || hasSemicolonEnd)) {
            return true;
        }
    } else if (words[0] == "UPDATE") {
        if (hasWord("SET") && hasComparisonOp) {
            return true;
        }
    } else if (words[0] == "DELETE") {
        if (words.size() >= 3 && words[1] == "FROM" && !isEnglishArticleOrPronoun(words[2]) &&
            (hasWord("WHERE") || hasComparisonOp || hasDottedIdent || hasQuotedLiteral || hasSemicolonEnd)) {
            return true;
        }
    } else if (words[0] == "INSERT") {
        if (words.size() >= 3 && words[1] == "INTO" && !isEnglishArticleOrPronoun(words[2]) &&
            (hasWord("VALUES") || hasWord("SELECT") || hasDottedIdent || hasSemicolonEnd ||
             ascii.find('(') != std::string::npos)) {
            return true;
        }
    } else if (words[0] == "CREATE" || words[0] == "ALTER" || words[0] == "DROP" || words[0] == "TRUNCATE") {
        if (words.size() >= 3 &&
            (words[1] == "TABLE" || words[1] == "VIEW" || words[1] == "INDEX" ||
             words[1] == "DATABASE" || words[1] == "SCHEMA" || words[1] == "PROCEDURE" ||
             words[1] == "TRIGGER") &&
            !isEnglishArticleOrPronoun(words[2])) {
            return true;
        }
    }

    if (hasDottedIdent && hasComparisonOp &&
        (hasWord("AND") || hasWord("OR") || hasWord("WHERE") || hasWord("ON") ||
         hasWord("HAVING") || hasQuotedLiteral || hasSemicolonEnd)) {
        return true;
    }

    return false;
}

/// 开发软件与代码语义防火墙：精准拦截 JSON 键值行、模板变量、SQL 语句、代码标识符、密钥/邮箱与 HTTP/技术缩写
inline bool looksLikeCodeOrTechToken(std::string_view sv) noexcept {
    const std::string t = trimWhitespace(sv);
    if (t.empty()) return false;

    if ((t.front() == '"' || t.front() == '\'') && t.find("\":") != std::string::npos) {
        return true;
    }
    if (t.front() == '"' && t.find("\":") == std::string::npos && t.find("\" :") != std::string::npos) {
        return true;
    }

    const size_t openTpl = t.find("{{");
    if (openTpl != std::string::npos && t.find("}}", openTpl + 2) != std::string::npos) {
        return true;
    }

    if (looksLikeSqlStatementOrClause(t)) {
        return true;
    }

    const bool hasSpace = (t.find(' ') != std::string::npos || t.find('\t') != std::string::npos);

    if (!hasSpace) {
        if ((t[0] == '$' || t[0] == '/' || t[0] == '@') && t.size() >= 2) {
            bool allAscii = true;
            for (unsigned char c : t) {
                if (c >= 0x80) { allAscii = false; break; }
            }
            if (allAscii) return true;
        }
        if (t.find('@') != std::string::npos) {
            bool allAscii = true;
            for (unsigned char c : t) {
                if (c >= 0x80) { allAscii = false; break; }
            }
            if (allAscii) return true;
        }
        if (isSingleCodeIdentifierToken(t)) {
            return true;
        }

        size_t s = 0;
        size_t e = t.size();
        while (s < e && (t[s] == '[' || t[s] == '(' || t[s] == '{' || t[s] == '<' || t[s] == '"')) ++s;
        while (e > s && (t[e - 1] == ']' || t[e - 1] == ')' || t[e - 1] == '}' || t[e - 1] == '>' ||
                         t[e - 1] == '"' || t[e - 1] == ':' || t[e - 1] == ',')) --e;
        const std::string_view core = std::string_view(t).substr(s, e - s);
        if (core.size() >= 2 && core.size() <= 10) {
            bool allUpperAlpha = true;
            bool hasVowel = false;
            int trailingConsonants = 0;
            for (size_t i = 0; i < core.size(); ++i) {
                const unsigned char c = static_cast<unsigned char>(core[i]);
                if (c < 'A' || c > 'Z') {
                    allUpperAlpha = false;
                    break;
                }
                const bool isVowel = (c == 'A' || c == 'E' || c == 'I' || c == 'O' || c == 'U' || c == 'Y');
                if (isVowel) {
                    hasVowel = true;
                    trailingConsonants = 0;
                } else {
                    ++trailingConsonants;
                }
            }
            if (allUpperAlpha) {
                static const std::unordered_set<std::string_view> kTechAcronyms = {
                    "GET", "POST", "PUT", "PATCH", "DEL", "DELETE", "HEAD", "OPTIONS",
                    "PWD", "UID", "PID", "TID", "ID", "URL", "URI", "URN", "API", "SDK",
                    "CLI", "GUI", "MCP", "LLM", "AI", "UI", "UX", "SQL", "JSON", "XML",
                    "YAML", "TOML", "HTML", "CSS", "JS", "TS", "PHP", "CPP", "HTTP", "HTTPS",
                    "TCP", "UDP", "IP", "DNS", "TLS", "SSL", "SSH", "FTP", "JWT", "OAUTH",
                    "CORS", "CRUD", "REST", "GRPC", "CPU", "GPU", "RAM", "ROM", "SSD", "HDD",
                    "USB", "HDMI", "DPI", "FPS", "OK", "EOF", "NULL", "NAN", "ENV", "DEV",
                    "PROD", "UAT", "QA", "CI", "CD", "UTF", "ASCII", "PNG", "JPG", "JPEG",
                    "GIF", "SVG", "WEBP", "PDF", "ZIP", "RAR", "TAR", "EXE", "DLL", "MSI",
                    "NGINX", "REDIS", "MYSQL", "UDT", "UDF", "UDO", "KCC", "ERP", "SAP",
                    "CRM", "OA", "BI"
                };
                if (kTechAcronyms.contains(core)) {
                    return true;
                }
                if (core.size() <= 5 && !hasVowel) {
                    return true;
                }
                if (core.size() >= 3 && core.size() <= 6 && trailingConsonants >= 3) {
                    const std::string_view tail3 = core.substr(core.size() - 3);
                    static const std::unordered_set<std::string_view> kEnglishTail3 = {
                        "NGS", "NTS", "STS", "RKS", "LDS", "NDS", "RTS", "PTS", "CTS",
                        "SKS", "SPS", "MPS", "LPS", "LTS", "FTS", "XTS", "NCH", "TCH",
                        "SCH", "RCH", "LCH", "GHT", "GTH", "CKS", "NKS", "RNS", "RMS",
                        "RTH", "NTH", "LTH", "WNS", "RLS", "LFS", "LVS"
                    };
                    if (!kEnglishTail3.contains(tail3)) {
                        return true;
                    }
                }
            }
        }
        return false;
    }

    std::string_view apiView = t;
    if (apiView.size() >= 3 && (apiView[0] == '>' || apiView[0] == 'v' || apiView[0] == 'V') && apiView[1] == ' ') {
        apiView.remove_prefix(2);
        while (!apiView.empty() && apiView.front() == ' ') apiView.remove_prefix(1);
    }
    const size_t firstSp = apiView.find(' ');
    if (firstSp >= 3 && firstSp <= 6) {
        const std::string_view verb = apiView.substr(0, firstSp);
        if (verb == "GET" || verb == "POST" || verb == "PUT" || verb == "PATCH" || verb == "DEL" || verb == "DELETE") {
            std::string_view rest = apiView.substr(firstSp + 1);
            while (!rest.empty() && rest.front() == ' ') rest.remove_prefix(1);
            const size_t nextSp = rest.find(' ');
            const std::string_view firstArg = (nextSp == std::string_view::npos) ? rest : rest.substr(0, nextSp);
            if (isSingleCodeIdentifierToken(firstArg) || looksLikeIdentifierOrSerialCode(firstArg)) {
                return true;
            }
        }
    }
    return false;
}

inline size_t countVisualChars(std::string_view utf8) noexcept {
    return tools3000::core::WinUtils::utf8ToWstring(trimWhitespace(utf8)).size();
}

inline bool startsWithListBulletOrNumber(std::string_view utf8) noexcept {
    const std::wstring w = tools3000::core::WinUtils::utf8ToWstring(trimWhitespace(utf8));
    if (w.empty()) return false;
    const wchar_t c0 = w[0];
    if (c0 == L'•' || c0 == L'·' || c0 == L'◦' || c0 == L'▪' || c0 == L'▫' ||
        c0 == L'●' || c0 == L'○' || c0 == L'■' || c0 == L'□' || c0 == L'◆' ||
        c0 == L'◇' || c0 == L'▶' || c0 == L'▸' || (c0 >= 0x2460 && c0 <= 0x2473)) {
        return true;
    }
    if ((c0 == L'-' || c0 == L'*' || c0 == L'+') && w.size() >= 2 && std::iswspace(w[1])) {
        return true;
    }
    size_t i = 0;
    while (i < w.size() && i < 3 && w[i] >= L'0' && w[i] <= L'9') ++i;
    if (i > 0 && i < w.size() && (w[i] == L'.' || w[i] == L'、' || w[i] == L')' || w[i] == L'）')) {
        if (i + 1 < w.size() && (std::iswspace(w[i + 1]) || w[i] == L'、' || w[i] == L'）')) {
            return true;
        }
    }
    return false;
}

/// 识别 OCR 独立切出的微小列表圆点/符号/短序号块（如 "•", "·", "◦", "▪", "▫", "-", "*", "1."）
inline bool isStandaloneListBulletBlock(std::string_view utf8, const cv::Rect& box) noexcept {
    if (box.width <= 0 || box.height <= 0) return false;
    if (box.width > (std::max)(48, box.height * 3)) return false;
    const std::wstring w = tools3000::core::WinUtils::utf8ToWstring(trimWhitespace(utf8));
    if (w.empty() || w.size() > 4) return false;
    if (w.size() == 1) {
        const wchar_t c = w[0];
        return c == L'•' || c == L'·' || c == L'◦' || c == L'▪' || c == L'▫' ||
               c == L'●' || c == L'○' || c == L'■' || c == L'□' || c == L'◆' ||
               c == L'◇' || c == L'▶' || c == L'▸' || c == L'-' || c == L'*' ||
               c == L'+' || c == L'–' || c == L'—' || c == L'>' ||
               (c >= 0x2460 && c <= 0x2473);
    }
    size_t i = 0;
    while (i < w.size() && i < 3 && w[i] >= L'0' && w[i] <= L'9') ++i;
    return i > 0 && i + 1 == w.size() &&
           (w[i] == L'.' || w[i] == L')' || w[i] == L'）' || w[i] == L'、');
}

enum class StructuredLineHeadKind : uint8_t {
    None = 0,
    IsoDate,            // 2026-12-21 / 2026/12/21 / 2026.12.21
    Timestamp,          // 12:34:56 / 09:30 / [12:34:56]
    ConventionalCommit, // fix(...): / feat(...): / perf(...): / refactor(...): / docs(...): / chore(...):
    BracketTag,         // [Tag] / 【标签】
    ShortKeyValue,      // key: value
};

enum class StructuredLineTailKind : uint8_t {
    None = 0,
    IssueOrCommitRef,   // (#1234) / (0fa443b) / [#1234] / #1234
    BracketMetaSuffix,  // (v1.7.15) / (2026-12-21)
};

inline bool isAsciiDigitCh(char c) noexcept { return c >= '0' && c <= '9'; }

inline bool isHexCommitHashCore(std::string_view core) noexcept {
    if (core.size() < 6 || core.size() > 12) return false;
    size_t digits = 0;
    size_t letters = 0;
    for (unsigned char c : core) {
        if (c >= '0' && c <= '9') {
            ++digits;
        } else if ((c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F')) {
            ++letters;
        } else {
            return false;
        }
    }
    return digits >= 2 && letters >= 1;
}

inline bool isIssueNumberCore(std::string_view core) noexcept {
    if (core.size() < 2 || core.size() > 8 || core[0] != '#') return false;
    for (size_t i = 1; i < core.size(); ++i) {
        if (!isAsciiDigitCh(core[i])) return false;
    }
    return true;
}

/// 识别行尾紧邻的单个或多个引用/哈希超链接小块（如 "(#3022)", "(87cb61b)", "(#3022) (0fa443b)"）
inline bool isInlineTrailingBadgeOrRef(std::string_view utf8) noexcept {
    const std::string t = trimWhitespace(utf8);
    if (t.empty() || t.size() > 36) return false;

    size_t pos = 0;
    size_t tokenCount = 0;
    while (pos < t.size()) {
        while (pos < t.size() && std::isspace(static_cast<unsigned char>(t[pos]))) ++pos;
        if (pos >= t.size()) break;
        size_t end = pos;
        while (end < t.size() && !std::isspace(static_cast<unsigned char>(t[end]))) ++end;
        std::string_view tok(t.data() + pos, end - pos);
        while (!tok.empty() && (tok.back() == ',' || tok.back() == ';' || tok.back() == '.')) {
            tok.remove_suffix(1);
        }
        bool matched = false;
        if (tok.size() >= 3 &&
            ((tok.front() == '(' && tok.back() == ')') ||
             (tok.front() == '[' && tok.back() == ']'))) {
            const std::string_view inner = tok.substr(1, tok.size() - 2);
            matched = isIssueNumberCore(inner) || isHexCommitHashCore(inner);
        } else if (tok.size() >= 7 &&
                   tok.rfind("\xEF\xBC\x88", 0) == 0 &&
                   tok.size() >= 6 &&
                   tok.substr(tok.size() - 3) == "\xEF\xBC\x89") {
            const std::string_view inner = tok.substr(3, tok.size() - 6);
            matched = isIssueNumberCore(inner) || isHexCommitHashCore(inner);
        } else {
            matched = isIssueNumberCore(tok) || (tok.size() >= 7 && isHexCommitHashCore(tok));
        }
        if (!matched) return false;
        ++tokenCount;
        pos = end;
    }
    return tokenCount >= 1 && tokenCount <= 3;
}

inline bool matchIsoDatePrefix(std::string_view sv) noexcept {
    if (sv.size() < 8) return false;
    if (!isAsciiDigitCh(sv[0]) || !isAsciiDigitCh(sv[1]) ||
        !isAsciiDigitCh(sv[2]) || !isAsciiDigitCh(sv[3])) {
        return false;
    }
    const int year = (sv[0] - '0') * 1000 + (sv[1] - '0') * 100 + (sv[2] - '0') * 10 + (sv[3] - '0');
    if (year < 1900 || year > 2199) return false;
    const char sep = sv[4];
    if (sep != '-' && sep != '/' && sep != '.') return false;

    size_t p = 5;
    int month = 0;
    size_t mDigits = 0;
    while (p < sv.size() && mDigits < 2 && isAsciiDigitCh(sv[p])) {
        month = month * 10 + (sv[p] - '0');
        ++p;
        ++mDigits;
    }
    if (mDigits == 0 || month < 1 || month > 12 || p >= sv.size() || sv[p] != sep) return false;
    ++p;

    int day = 0;
    size_t dDigits = 0;
    while (p < sv.size() && dDigits < 2 && isAsciiDigitCh(sv[p])) {
        day = day * 10 + (sv[p] - '0');
        ++p;
        ++dDigits;
    }
    if (dDigits == 0 || day < 1 || day > 31) return false;
    if (p < sv.size()) {
        const unsigned char next = static_cast<unsigned char>(sv[p]);
        if (std::isdigit(next)) return false;
        if (std::isalpha(next) && next != 'T' && next != 't') return false;
    }
    return true;
}

inline bool matchTimestampPrefix(std::string_view sv) noexcept {
    if (sv.size() < 5) return false;
    if (!isAsciiDigitCh(sv[0]) || !isAsciiDigitCh(sv[1]) || sv[2] != ':' ||
        !isAsciiDigitCh(sv[3]) || !isAsciiDigitCh(sv[4])) {
        return false;
    }
    const int hour = (sv[0] - '0') * 10 + (sv[1] - '0');
    const int min = (sv[3] - '0') * 10 + (sv[4] - '0');
    if (hour > 23 || min > 59) return false;
    size_t p = 5;
    if (p + 2 < sv.size() && sv[p] == ':' && isAsciiDigitCh(sv[p + 1]) && isAsciiDigitCh(sv[p + 2])) {
        const int sec = (sv[p + 1] - '0') * 10 + (sv[p + 2] - '0');
        if (sec > 59) return false;
        p += 3;
        if (p < sv.size() && (sv[p] == '.' || sv[p] == ',')) {
            ++p;
            while (p < sv.size() && isAsciiDigitCh(sv[p])) ++p;
        }
    }
    if (p == sv.size()) return true;
    const unsigned char next = static_cast<unsigned char>(sv[p]);
    return std::isspace(next) || next == ']' || next == ')' || next == '-' || next == '|' || next >= 0x80;
}

inline bool matchConventionalCommitPrefix(std::string_view sv) noexcept {
    size_t i = 0;
    while (i < sv.size() && i < 12 && std::isalpha(static_cast<unsigned char>(sv[i]))) ++i;
    if (i < 2 || i > 10 || i >= sv.size()) return false;
    std::string word;
    word.reserve(i);
    for (size_t k = 0; k < i; ++k) {
        word.push_back(static_cast<char>(std::tolower(static_cast<unsigned char>(sv[k]))));
    }
    const bool isCommitType =
        (word == "fix" || word == "feat" || word == "perf" || word == "refactor" ||
         word == "docs" || word == "chore" || word == "style" || word == "test" ||
         word == "build" || word == "ci" || word == "revert");
    if (!isCommitType) return false;

    size_t p = i;
    if (p < sv.size() && sv[p] == '(') {
        const size_t closePos = sv.find(')', p + 1);
        if (closePos == std::string_view::npos || closePos == p + 1 || closePos - p > 36) return false;
        p = closePos + 1;
        if (p < sv.size() && sv[p] == '!') ++p;
        if (p < sv.size() && sv[p] == ':') return true;
        if (p + 2 < sv.size() && sv.substr(p, 3) == "\xEF\xBC\x9A") return true;
        return false;
    }
    if (p < sv.size() && sv[p] == '!') ++p;
    if (p < sv.size() && sv[p] == ':' && (p + 1 == sv.size() || std::isspace(static_cast<unsigned char>(sv[p + 1])))) {
        return true;
    }
    return false;
}

inline StructuredLineHeadKind classifyStructuredLineHead(std::string_view utf8) noexcept {
    const std::string t = trimWhitespace(utf8);
    if (t.empty()) return StructuredLineHeadKind::None;

    std::string_view sv = t;
    if (sv.rfind("\xE2\x80\xA2", 0) == 0 || sv.rfind("\xE2\x97\xA6", 0) == 0 ||
        sv.rfind("\xE2\x96\xAA", 0) == 0 || sv.rfind("\xE2\x96\xAB", 0) == 0) {
        sv.remove_prefix(3);
        while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) sv.remove_prefix(1);
    } else if (sv.rfind("\xC2\xB7", 0) == 0) {
        sv.remove_prefix(2);
        while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) sv.remove_prefix(1);
    } else if (sv.size() >= 2 && (sv[0] == '-' || sv[0] == '*' || sv[0] == '+') &&
               std::isspace(static_cast<unsigned char>(sv[1]))) {
        sv.remove_prefix(2);
        while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) sv.remove_prefix(1);
    }
    if (sv.empty()) return StructuredLineHeadKind::None;

    std::string_view innerDateView = sv;
    if (!innerDateView.empty() && (innerDateView.front() == '[' || innerDateView.front() == '(')) {
        innerDateView.remove_prefix(1);
    }
    if (matchIsoDatePrefix(innerDateView)) {
        return StructuredLineHeadKind::IsoDate;
    }
    if (matchTimestampPrefix(innerDateView)) {
        return StructuredLineHeadKind::Timestamp;
    }
    if (matchConventionalCommitPrefix(sv)) {
        return StructuredLineHeadKind::ConventionalCommit;
    }

    if (sv.front() == '[') {
        const size_t closePos = sv.find(']', 1);
        if (closePos != std::string_view::npos && closePos >= 2 && closePos <= 25 &&
            closePos + 1 < sv.size() && sv[closePos + 1] != '(') {
            return StructuredLineHeadKind::BracketTag;
        }
    } else if (sv.rfind("\xE3\x80\x90", 0) == 0) {
        const size_t closePos = sv.find("\xE3\x80\x91", 3);
        if (closePos != std::string_view::npos && closePos > 3 && closePos <= 39 &&
            closePos + 3 < sv.size()) {
            return StructuredLineHeadKind::BracketTag;
        }
    }

    const size_t searchLim = (std::min<size_t>)(sv.size(), 38u);
    size_t colonPos = std::string_view::npos;
    size_t colonLen = 0;
    for (size_t i = 1; i < searchLim; ++i) {
        if (sv[i] == ':') {
            if (i + 1 < sv.size() && std::isspace(static_cast<unsigned char>(sv[i + 1]))) {
                colonPos = i;
                colonLen = 1;
                break;
            }
        } else if (i + 2 < sv.size() &&
                   static_cast<unsigned char>(sv[i]) == 0xEF &&
                   static_cast<unsigned char>(sv[i + 1]) == 0xBC &&
                   static_cast<unsigned char>(sv[i + 2]) == 0x9A) {
            colonPos = i;
            colonLen = 3;
            break;
        }
    }
    if (colonPos != std::string_view::npos && colonPos + colonLen < sv.size()) {
        const std::string key = trimWhitespace(sv.substr(0, colonPos));
        const std::string val = trimWhitespace(sv.substr(colonPos + colonLen));
        if (!key.empty() && !val.empty() && key.size() <= 32u) {
            size_t spaces = 0;
            bool badPunct = false;
            bool allDigits = true;
            for (unsigned char c : key) {
                if (c == ' ') ++spaces;
                if (c == '.' || c == ',' || c == ';' || c == '!' || c == '?' || c == '(' || c == ')') {
                    badPunct = true;
                    break;
                }
                if (c < '0' || c > '9') allDigits = false;
            }
            if (!badPunct && !allDigits && spaces <= 2) {
                std::string lowKey = key;
                std::transform(lowKey.begin(), lowKey.end(), lowKey.begin(), [](unsigned char c) {
                    return static_cast<char>(std::tolower(c));
                });
                if (lowKey != "http" && lowKey != "https" && lowKey != "ftp" &&
                    lowKey != "file" && lowKey != "mailto") {
                    return StructuredLineHeadKind::ShortKeyValue;
                }
            }
        }
    }
    return StructuredLineHeadKind::None;
}

inline StructuredLineTailKind classifyStructuredLineTail(std::string_view utf8) noexcept {
    const std::string t = trimWhitespace(utf8);
    if (t.size() < 4) return StructuredLineTailKind::None;

    std::string_view sv = t;
    while (!sv.empty() && (sv.back() == '.' || sv.back() == ',' || sv.back() == ';')) {
        sv.remove_suffix(1);
    }
    if (sv.size() < 4) return StructuredLineTailKind::None;

    std::string_view inner;
    bool hasBracket = false;
    if (sv.back() == ')') {
        const size_t open = sv.rfind('(');
        if (open != std::string_view::npos && open + 1 < sv.size() - 1 && (sv.size() - open) <= 24) {
            inner = sv.substr(open + 1, sv.size() - open - 2);
            hasBracket = true;
        }
    } else if (sv.back() == ']') {
        const size_t open = sv.rfind('[');
        if (open != std::string_view::npos && open + 1 < sv.size() - 1 && (sv.size() - open) <= 24) {
            inner = sv.substr(open + 1, sv.size() - open - 2);
            hasBracket = true;
        }
    } else if (sv.size() >= 6 && sv.substr(sv.size() - 3) == "\xEF\xBC\x89") {
        const size_t open = sv.rfind("\xEF\xBC\x88");
        if (open != std::string_view::npos && open + 3 < sv.size() - 3 && (sv.size() - open) <= 28) {
            inner = sv.substr(open + 3, sv.size() - open - 6);
            hasBracket = true;
        }
    }

    if (hasBracket && !inner.empty()) {
        if (isIssueNumberCore(inner) || isHexCommitHashCore(inner)) {
            return StructuredLineTailKind::IssueOrCommitRef;
        }
        if (matchIsoDatePrefix(inner) ||
            ((inner[0] == 'v' || inner[0] == 'V') && inner.size() >= 3 && isAsciiDigitCh(inner[1]))) {
            return StructuredLineTailKind::BracketMetaSuffix;
        }
    }

    const size_t lastSp = sv.rfind(' ');
    if (lastSp != std::string_view::npos && lastSp + 2 < sv.size()) {
        if (isIssueNumberCore(sv.substr(lastSp + 1))) {
            return StructuredLineTailKind::IssueOrCommitRef;
        }
    }
    return StructuredLineTailKind::None;
}

/// 检测相邻两行是否呈现一致的单行结构化条目特征（行尾 PR/Commit Hash 或重复主分隔符结构）
inline bool hasRepeatedStructuredItemPattern(std::string_view prevLine, std::string_view nextLine) noexcept {
    const StructuredLineTailKind prevTail = classifyStructuredLineTail(prevLine);
    const StructuredLineTailKind nextTail = classifyStructuredLineTail(nextLine);
    if (prevTail == StructuredLineTailKind::IssueOrCommitRef) {
        return true;
    }
    if (prevTail != StructuredLineTailKind::None && prevTail == nextTail) {
        return true;
    }
    static constexpr const char* kItemDelims[] = {" \xE2\x80\x94 ", " \xE2\x80\x93 ", " | ", " \xC2\xB7 "};
    for (const char* delim : kItemDelims) {
        const size_t p1 = prevLine.find(delim);
        const size_t p2 = nextLine.find(delim);
        if (p1 != std::string_view::npos && p2 != std::string_view::npos &&
            p1 >= 3 && p1 <= 28 && p2 >= 3 && p2 <= 28) {
            return true;
        }
    }
    return false;
}

inline bool endsWithSentenceStop(std::string_view utf8) noexcept {
    const std::wstring w = tools3000::core::WinUtils::utf8ToWstring(trimWhitespace(utf8));
    if (w.empty()) return false;
    const wchar_t last = w.back();
    return last == L'。' || last == L'！' || last == L'？' || last == L'：' ||
           last == L'.' || last == L'!' || last == L'?' || last == L':';
}

}  // namespace tools3000::capture::in_place_rules
