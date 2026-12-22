// ─────────────────────────────────────────────────────────────────────────────
// ActionPipelineTextTransforms.cpp — 动作流纯文本转换静态原语 (Tools3000Core.dll)
//
// 职责：
//   承载 ActionPipelineEngine 中与状态无关的纯算法文本转换原语（Base64 / URL /
//   去重排序 / Markdown 净化 / 时间戳互转 / 字数统计 / 中英标点规范化 / 模板包裹），
//   保持 ActionPipelineEngine.cpp 高内聚且严守单文件行数棘轮。
// ─────────────────────────────────────────────────────────────────────────────

#include "core/commands/ActionPipelineEngine.h"

#include <algorithm>
#include <array>
#include <cctype>
#include <cmath>
#include <ctime>
#include <iomanip>
#include <sstream>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::core {

namespace {

std::string toLowerAsciiLocal(std::string_view s) {
    std::string out;
    out.reserve(s.size());
    for (unsigned char c : s) {
        out.push_back(static_cast<char>(std::tolower(c)));
    }
    return out;
}

std::string trimWhitespaceLocal(std::string_view s) {
    size_t start = 0;
    while (start < s.size() && std::isspace(static_cast<unsigned char>(s[start]))) ++start;
    size_t end = s.size();
    while (end > start && std::isspace(static_cast<unsigned char>(s[end - 1]))) --end;
    return std::string(s.substr(start, end - start));
}

std::vector<std::string> splitLinesNormalizedLocal(std::string_view input) {
    std::vector<std::string> lines;
    for (size_t pos = 0; pos < input.size();) {
        size_t end = pos;
        while (end < input.size() && input[end] != '\n' && input[end] != '\r') ++end;
        lines.emplace_back(input.substr(pos, end - pos));
        if (end >= input.size()) break;
        pos = (input[end] == '\r' && end + 1 < input.size() && input[end + 1] == '\n') ? (end + 2) : (end + 1);
    }
    return lines;
}

std::string joinLinesWithLfLocal(const std::vector<std::string>& lines) {
    std::string out;
    size_t total = 0;
    for (const auto& l : lines) total += l.size() + 1;
    out.reserve(total);
    for (size_t i = 0; i < lines.size(); ++i) {
        if (i > 0) out.push_back('\n');
        out += lines[i];
    }
    return out;
}

std::vector<uint32_t> decodeUtf8Codepoints(std::string_view input) {
    std::vector<uint32_t> cps;
    cps.reserve(input.size());
    const size_t n = input.size();
    for (size_t i = 0; i < n;) {
        const unsigned char b0 = static_cast<unsigned char>(input[i]);
        auto cont = [&](size_t off) noexcept { return (static_cast<unsigned char>(input[i + off]) & 0xC0u) == 0x80u; };
        auto val = [&](size_t off) noexcept { return static_cast<uint32_t>(static_cast<unsigned char>(input[i + off]) & 0x3Fu); };
        if (b0 < 0x80u) {
            cps.push_back(b0); ++i;
        } else if ((b0 & 0xE0u) == 0xC0u && i + 1 < n && cont(1)) {
            cps.push_back(((b0 & 0x1Fu) << 6) | val(1)); i += 2;
        } else if ((b0 & 0xF0u) == 0xE0u && i + 2 < n && cont(1) && cont(2)) {
            cps.push_back(((b0 & 0x0Fu) << 12) | (val(1) << 6) | val(2)); i += 3;
        } else if ((b0 & 0xF8u) == 0xF0u && i + 3 < n && cont(1) && cont(2) && cont(3)) {
            cps.push_back(((b0 & 0x07u) << 18) | (val(1) << 12) | (val(2) << 6) | val(3)); i += 4;
        } else {
            cps.push_back(0xFFFDu); ++i;
        }
    }
    return cps;
}

void appendCodepointUtf8(std::string& out, uint32_t cp) {
    if (cp < 0x80u) {
        out.push_back(static_cast<char>(cp));
    } else if (cp < 0x800u) {
        out.push_back(static_cast<char>(0xC0u | (cp >> 6)));
        out.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
    } else if (cp < 0x10000u) {
        out.push_back(static_cast<char>(0xE0u | (cp >> 12)));
        out.push_back(static_cast<char>(0x80u | ((cp >> 6) & 0x3Fu)));
        out.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
    } else if (cp <= 0x10FFFFu) {
        out.push_back(static_cast<char>(0xF0u | (cp >> 18)));
        out.push_back(static_cast<char>(0x80u | ((cp >> 12) & 0x3Fu)));
        out.push_back(static_cast<char>(0x80u | ((cp >> 6) & 0x3Fu)));
        out.push_back(static_cast<char>(0x80u | (cp & 0x3Fu)));
    }
}

bool isCjkCodepoint(uint32_t cp) noexcept {
    return (cp >= 0x4E00u && cp <= 0x9FFFu) || (cp >= 0x3400u && cp <= 0x4DBFu) ||
           (cp >= 0x3040u && cp <= 0x30FFu) || (cp >= 0xAC00u && cp <= 0xD7AFu) ||
           (cp >= 0xF900u && cp <= 0xFAFFu) || (cp >= 0x20000u && cp <= 0x2A6DFu);
}

bool isSpaceCodepoint(uint32_t cp) noexcept {
    return cp == ' ' || cp == '\t' || cp == '\n' || cp == '\r' || cp == '\f' || cp == '\v' || cp == 0x00A0u || cp == 0x3000u;
}

bool isWordAlnumCodepoint(uint32_t cp) noexcept {
    return (cp < 0x80u) ? (std::isalnum(static_cast<unsigned char>(cp)) != 0 || cp == '_')
                        : ((cp >= 0x00C0u && cp <= 0x024Fu) || (cp >= 0x0400u && cp <= 0x04FFu));
}

bool isCjkPunctCodepoint(uint32_t cp) noexcept {
    return cp == 0xFF0Cu || cp == 0x3002u || cp == 0xFF01u || cp == 0xFF1Fu || cp == 0xFF1Bu ||
           cp == 0xFF1Au || cp == 0xFF08u || cp == 0xFF09u || cp == 0x3001u || cp == 0x3010u || cp == 0x3011u;
}

void replaceAllInPlace(std::string& s, std::string_view from, std::string_view to) {
    if (from.empty()) return;
    for (size_t pos = 0; (pos = s.find(from, pos)) != std::string::npos; pos += to.size()) {
        s.replace(pos, from.size(), to.data(), to.size());
    }
}

std::string stripHtmlTagsAndEntities(std::string_view raw) {
    std::string work;
    work.reserve(raw.size());
    for (size_t i = 0; i < raw.size(); ++i) {
        if (raw[i] == '\r') { if (i + 1 < raw.size() && raw[i + 1] == '\n') ++i; work.push_back('\n'); }
        else work.push_back(raw[i]);
    }
    for (size_t open = work.find("<!--"); open != std::string::npos; open = work.find("<!--")) {
        const size_t close = work.find("-->", open + 4);
        if (close == std::string::npos) { work.erase(open); break; }
        work.erase(open, close + 3 - open);
    }
    std::string out;
    out.reserve(work.size());
    for (size_t i = 0, n = work.size(); i < n;) {
        if (work[i] == '<' && i + 1 < n) {
            size_t j = i + 1;
            const bool isClose = (work[j] == '/');
            if (isClose) ++j;
            if (j < n && std::isalpha(static_cast<unsigned char>(work[j]))) {
                const size_t ns = j;
                while (j < n && (std::isalnum(static_cast<unsigned char>(work[j])) || work[j] == '-' || work[j] == ':')) ++j;
                const std::string tag = toLowerAsciiLocal(std::string_view(work).substr(ns, j - ns));
                const size_t gt = work.find('>', j);
                if (gt != std::string::npos) {
                    if (!isClose && (tag == "script" || tag == "style")) {
                        const std::string needle = "</" + tag;
                        const size_t rel = toLowerAsciiLocal(std::string_view(work).substr(gt + 1)).find(needle);
                        if (rel != std::string::npos) {
                            const size_t cgt = work.find('>', gt + 1 + rel + needle.size());
                            i = (cgt != std::string::npos) ? (cgt + 1) : n;
                            continue;
                        }
                    }
                    if (tag == "br" || (isClose && (tag == "p" || tag == "div" || tag == "li" ||
                        (tag.size() == 2 && tag[0] == 'h' && tag[1] >= '1' && tag[1] <= '6')))) {
                        out.push_back('\n');
                    }
                    i = gt + 1;
                    continue;
                }
            }
        }
        out.push_back(work[i++]);
    }
    for (const auto& [ent, rep] : std::array<std::pair<std::string_view, std::string_view>, 7>{{
            {"&nbsp;", " "}, {"&lt;", "<"}, {"&gt;", ">"}, {"&quot;", "\""},
            {"&#39;", "'"}, {"&apos;", "'"}, {"&amp;", "&"}}}) {
        replaceAllInPlace(out, ent, rep);
    }
    return out;
}

std::string stripInlineMarkdown(std::string_view line) {
    std::string pass1;
    pass1.reserve(line.size());
    for (size_t i = 0, n = line.size(); i < n;) {
        if ((line[i] == '!' && i + 1 < n && line[i + 1] == '[') || line[i] == '[') {
            const size_t ob = (line[i] == '!') ? (i + 1) : i;
            const size_t cb = line.find(']', ob + 1);
            if (cb != std::string_view::npos && cb + 1 < n && line[cb + 1] == '(') {
                const size_t cp = line.find(')', cb + 2);
                if (cp != std::string_view::npos) {
                    pass1.append(line.data() + ob + 1, cb - ob - 1);
                    i = cp + 1;
                    continue;
                }
            }
        }
        pass1.push_back(line[i++]);
    }
    std::string out;
    out.reserve(pass1.size());
    for (size_t i = 0, m = pass1.size(); i < m;) {
        if (pass1[i] == '\\' && i + 1 < m && std::string_view("\\`*_{}[]()#+-.!~").find(pass1[i + 1]) != std::string_view::npos) {
            out.push_back(pass1[i + 1]); i += 2; continue;
        }
        if (pass1[i] == '`') {
            size_t t = 0; while (i + t < m && pass1[i + t] == '`') ++t;
            const size_t closePos = pass1.find(std::string(t, '`'), i + t);
            if (closePos != std::string::npos) { out.append(pass1.data() + i + t, closePos - i - t); i = closePos + t; continue; }
        }
        auto tryDelim = [&](std::string_view d, bool wordBound) -> bool {
            if (i + d.size() > m || pass1.compare(i, d.size(), d) != 0) return false;
            if (wordBound && i > 0 && std::isalnum(static_cast<unsigned char>(pass1[i - 1]))) return false;
            const size_t cs = i + d.size();
            if (cs >= m || std::isspace(static_cast<unsigned char>(pass1[cs]))) return false;
            const size_t cp = pass1.find(d, cs);
            if (cp == std::string::npos || cp == cs) return false;
            if (wordBound && cp + d.size() < m && std::isalnum(static_cast<unsigned char>(pass1[cp + d.size()]))) return false;
            out += stripInlineMarkdown(std::string_view(pass1).substr(cs, cp - cs));
            i = cp + d.size();
            return true;
        };
        if (tryDelim("***", false) || tryDelim("___", true) || tryDelim("**", false) ||
            tryDelim("__", true) || tryDelim("~~", false) || tryDelim("*", false) || tryDelim("_", true)) continue;
        out.push_back(pass1[i++]);
    }
    return out;
}

}  // namespace

std::string ActionPipelineEngine::base64Encode(std::string_view input) {
    static constexpr char kTable[] =
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    std::string out;
    out.reserve(((input.size() + 2) / 3) * 4);
    size_t i = 0;
    while (i < input.size()) {
        const uint32_t a = static_cast<unsigned char>(input[i++]);
        const bool hasB = i < input.size();
        const uint32_t b = hasB ? static_cast<unsigned char>(input[i++]) : 0u;
        const bool hasC = i < input.size();
        const uint32_t c = hasC ? static_cast<unsigned char>(input[i++]) : 0u;
        const uint32_t triple = (a << 16) | (b << 8) | c;
        out.push_back(kTable[(triple >> 18) & 0x3F]);
        out.push_back(kTable[(triple >> 12) & 0x3F]);
        out.push_back(hasB ? kTable[(triple >> 6) & 0x3F] : '=');
        out.push_back(hasC ? kTable[triple & 0x3F] : '=');
    }
    return out;
}

bool ActionPipelineEngine::base64Decode(std::string_view input, std::string& outDecoded) {
    static constexpr auto buildDecodeTable = []() constexpr {
        std::array<int8_t, 256> t{};
        for (auto& v : t) v = -1;
        for (int c = 'A'; c <= 'Z'; ++c) t[static_cast<size_t>(c)] = static_cast<int8_t>(c - 'A');
        for (int c = 'a'; c <= 'z'; ++c) t[static_cast<size_t>(c)] = static_cast<int8_t>(c - 'a' + 26);
        for (int c = '0'; c <= '9'; ++c) t[static_cast<size_t>(c)] = static_cast<int8_t>(c - '0' + 52);
        t[static_cast<size_t>('+')] = 62;
        t[static_cast<size_t>('/')] = 63;
        return t;
    };
    static constexpr auto kDecode = buildDecodeTable();

    outDecoded.clear();
    uint32_t val = 0;
    int valb = -8;
    for (unsigned char c : input) {
        if (std::isspace(c)) continue;
        if (c == '=') break;
        const int8_t d = kDecode[c];
        if (d < 0) return false;
        val = (val << 6) | static_cast<uint32_t>(d);
        valb += 6;
        if (valb >= 0) {
            outDecoded.push_back(static_cast<char>((val >> valb) & 0xFF));
            valb -= 8;
        }
    }
    return !outDecoded.empty() || trimWhitespaceLocal(input).empty();
}

std::string ActionPipelineEngine::urlDecodeUtf8(std::string_view input) {
    auto hexVal = [](char c) -> int {
        if (c >= '0' && c <= '9') return c - '0';
        if (c >= 'a' && c <= 'f') return c - 'a' + 10;
        if (c >= 'A' && c <= 'F') return c - 'A' + 10;
        return -1;
    };
    std::string out;
    out.reserve(input.size());
    for (size_t i = 0; i < input.size(); ++i) {
        if (input[i] == '%' && i + 2 < input.size()) {
            const int hi = hexVal(input[i + 1]);
            const int lo = hexVal(input[i + 2]);
            if (hi >= 0 && lo >= 0) {
                out.push_back(static_cast<char>((hi << 4) | lo));
                i += 2;
                continue;
            }
        } else if (input[i] == '+') {
            out.push_back(' ');
            continue;
        }
        out.push_back(input[i]);
    }
    return out;
}

std::string ActionPipelineEngine::extractUrls(std::string_view input) {
    std::vector<std::string> urls;
    size_t pos = 0;
    while (pos < input.size()) {
        const size_t h1 = input.find("https://", pos);
        const size_t h2 = input.find("http://", pos);
        const size_t next = (std::min)(h1, h2);
        if (next == std::string_view::npos) break;
        size_t end = next;
        while (end < input.size()) {
            const unsigned char ch = static_cast<unsigned char>(input[end]);
            if (std::isspace(ch) || ch == '"' || ch == '\'' || ch == '<' || ch == '>' ||
                ch == ')' || ch == ']') {
                break;
            }
            ++end;
        }
        std::string u(input.substr(next, end - next));
        while (!u.empty() && (u.back() == '.' || u.back() == ',' || u.back() == ';')) {
            u.pop_back();
        }
        if (u.size() > 10) {
            urls.push_back(std::move(u));
        }
        pos = end;
    }
    std::ostringstream oss;
    for (size_t i = 0; i < urls.size(); ++i) {
        if (i > 0) oss << '\n';
        oss << urls[i];
    }
    return oss.str();
}

bool ActionPipelineEngine::looksLikeUrl(std::string_view text) noexcept {
    if (text.size() < 8 || text.size() > 2048) return false;
    for (unsigned char ch : text) {
        if (std::isspace(ch)) return false;
    }
    const std::string low = toLowerAsciiLocal(text.substr(0, (std::min)(text.size(), size_t{10})));
    return low.rfind("https://", 0) == 0 || low.rfind("http://", 0) == 0;
}

bool ActionPipelineEngine::looksLikeCodeOrJson(std::string_view text) noexcept {
    if (text.size() < 2) return false;
    if ((text.front() == '{' && text.back() == '}') ||
        (text.front() == '[' && text.back() == ']')) {
        return true;
    }
    int codeSignals = 0;
    if (text.find("function ") != std::string_view::npos ||
        text.find("const ") != std::string_view::npos ||
        text.find("class ") != std::string_view::npos ||
        text.find("fn ") != std::string_view::npos ||
        text.find("#include") != std::string_view::npos ||
        text.find("SELECT ") != std::string_view::npos) {
        codeSignals += 2;
    }
    if (text.find("::") != std::string_view::npos ||
        text.find("=>") != std::string_view::npos ||
        text.find("->") != std::string_view::npos) {
        codeSignals += 1;
    }
    if (text.find(';') != std::string_view::npos && text.find('(') != std::string_view::npos) {
        codeSignals += 1;
    }
    return codeSignals >= 2;
}

std::string ActionPipelineEngine::dedupeLines(std::string_view input) {
    const auto lines = splitLinesNormalizedLocal(input);
    std::unordered_set<std::string> seen;
    seen.reserve(lines.size());
    std::vector<std::string> unique;
    unique.reserve(lines.size());
    for (const auto& line : lines) {
        if (seen.insert(line).second) {
            unique.push_back(line);
        }
    }
    return joinLinesWithLfLocal(unique);
}

std::string ActionPipelineEngine::sortLines(std::string_view input) {
    auto lines = splitLinesNormalizedLocal(input);
    std::sort(lines.begin(), lines.end());
    return joinLinesWithLfLocal(lines);
}

std::string ActionPipelineEngine::stripMarkdown(std::string_view input) {
    if (input.empty()) return {};
    const auto lines = splitLinesNormalizedLocal(stripHtmlTagsAndEntities(input));
    std::vector<std::string> cleaned;
    cleaned.reserve(lines.size());
    for (const auto& rawLine : lines) {
        const std::string trimmed = trimWhitespaceLocal(rawLine);
        if (trimmed.rfind("```", 0) == 0 || trimmed.rfind("~~~", 0) == 0) continue;
        if (trimmed.size() >= 3) {
            char rCh = 0; size_t rCnt = 0; bool isHr = true;
            for (char ch : trimmed) {
                if (ch == ' ' || ch == '\t') continue;
                if ((ch == '-' || ch == '*' || ch == '_') && (rCh == 0 || ch == rCh)) { rCh = ch; ++rCnt; }
                else { isHr = false; break; }
            }
            if (isHr && rCnt >= 3) continue;
        }
        std::string_view cur = rawLine;
        while (!cur.empty()) {
            size_t p = 0; while (p < cur.size() && (cur[p] == ' ' || cur[p] == '\t')) ++p;
            if (p < cur.size() && cur[p] == '>') { cur = cur.substr(p + 1 + (p + 1 < cur.size() && cur[p + 1] == ' ' ? 1 : 0)); }
            else break;
        }
        size_t p = 0; while (p < cur.size() && (cur[p] == ' ' || cur[p] == '\t')) ++p;
        size_t hashes = 0; while (p + hashes < cur.size() && cur[p + hashes] == '#' && hashes < 6) ++hashes;
        if (hashes > 0 && p + hashes < cur.size() && (cur[p + hashes] == ' ' || cur[p + hashes] == '\t')) {
            cur = cur.substr(p + hashes + 1);
            while (!cur.empty() && (cur.back() == ' ' || cur.back() == '\t' || cur.back() == '#')) cur.remove_suffix(1);
        } else if (p + 1 < cur.size() && (cur[p] == '-' || cur[p] == '*' || cur[p] == '+') && (cur[p + 1] == ' ' || cur[p + 1] == '\t')) {
            cur = cur.substr(p + 2);
            if (cur.size() >= 4 && cur[0] == '[' && (cur[1] == ' ' || cur[1] == 'x' || cur[1] == 'X') && cur[2] == ']' && cur[3] == ' ') cur = cur.substr(4);
        } else {
            size_t d = p; while (d < cur.size() && std::isdigit(static_cast<unsigned char>(cur[d]))) ++d;
            if (d > p && d + 1 < cur.size() && (cur[d] == '.' || cur[d] == ')') && (cur[d + 1] == ' ' || cur[d + 1] == '\t')) cur = cur.substr(d + 2);
        }
        cleaned.push_back(stripInlineMarkdown(cur));
    }
    std::vector<std::string> compact;
    compact.reserve(cleaned.size());
    bool prevEmpty = true;
    for (auto& l : cleaned) {
        const bool isEmpty = trimWhitespaceLocal(l).empty();
        if (!isEmpty) compact.push_back(std::move(l));
        else if (!prevEmpty) compact.emplace_back();
        prevEmpty = isEmpty;
    }
    while (!compact.empty() && compact.back().empty()) compact.pop_back();
    return trimWhitespaceLocal(joinLinesWithLfLocal(compact));
}

bool ActionPipelineEngine::convertTimestampSmart(std::string_view input, std::string& outResult) {
    const std::string s = trimWhitespaceLocal(input);
    if (s.empty()) return false;
    size_t idx = (s[0] == '+' || s[0] == '-') ? 1u : 0u;
    const size_t ds = idx;
    while (idx < s.size() && std::isdigit(static_cast<unsigned char>(s[idx]))) ++idx;
    if (idx == s.size() && (idx - ds) >= 1 && (idx - ds) <= 14) {
        try {
            const int64_t val = std::stoll(s);
            const bool isMs = ((idx - ds) >= 12) || (std::abs(val) >= 100000000000LL);
            int64_t sec = isMs ? (val / 1000LL) : val;
            int64_t ms = isMs ? (val % 1000LL) : 0LL;
            if (ms < 0) { ms += 1000LL; --sec; }
            if (sec < 0 || sec > 32503680000LL) return false;
            const std::time_t tt = static_cast<std::time_t>(sec);
            std::tm localTm{};
            if (localtime_s(&localTm, &tt) != 0) return false;
            std::ostringstream oss;
            oss << std::put_time(&localTm, "%Y-%m-%d %H:%M:%S");
            if (isMs && ms != 0) oss << '.' << std::setfill('0') << std::setw(3) << ms;
            outResult = oss.str();
            return true;
        } catch (...) { return false; }
    }
    int year = 0, month = 0, day = 0, hour = 0, minute = 0, second = 0, ms = 0;
    bool hasMs = false;
    size_t pos = 0;
    auto readDigits = [&](size_t minL, size_t maxL, int& outVal) -> bool {
        const size_t st = pos;
        while (pos < s.size() && std::isdigit(static_cast<unsigned char>(s[pos])) && (pos - st) < maxL) ++pos;
        if (pos - st < minL) return false;
        outVal = std::stoi(s.substr(st, pos - st));
        return true;
    };
    if (!readDigits(4, 4, year) || pos >= s.size() || (s[pos] != '-' && s[pos] != '/')) return false;
    ++pos;
    if (!readDigits(1, 2, month) || pos >= s.size() || (s[pos] != '-' && s[pos] != '/')) return false;
    ++pos;
    if (!readDigits(1, 2, day)) return false;
    if (pos < s.size()) {
        if (s[pos] != ' ' && s[pos] != 'T' && s[pos] != 't') return false;
        while (pos < s.size() && (s[pos] == ' ' || s[pos] == 'T' || s[pos] == 't')) ++pos;
        if (!readDigits(1, 2, hour) || pos >= s.size() || s[pos] != ':') return false;
        ++pos;
        if (!readDigits(1, 2, minute)) return false;
        if (pos < s.size() && s[pos] == ':') { ++pos; if (!readDigits(1, 2, second)) return false; }
        if (pos < s.size() && s[pos] == '.') {
            ++pos;
            const size_t msStart = pos;
            while (pos < s.size() && std::isdigit(static_cast<unsigned char>(s[pos]))) ++pos;
            if (pos == msStart) return false;
            std::string msStr = s.substr(msStart, (std::min)(pos - msStart, size_t{3}));
            while (msStr.size() < 3) msStr.push_back('0');
            ms = std::stoi(msStr);
            hasMs = true;
        }
        if (pos != s.size()) return false;
    }
    if (year < 1970 || year > 3000 || month < 1 || month > 12 || day < 1 || day > 31 ||
        hour < 0 || hour > 23 || minute < 0 || minute > 59 || second < 0 || second > 59 || ms < 0 || ms > 999) return false;
    std::tm tmVal{};
    tmVal.tm_year = year - 1900; tmVal.tm_mon = month - 1; tmVal.tm_mday = day;
    tmVal.tm_hour = hour; tmVal.tm_min = minute; tmVal.tm_sec = second; tmVal.tm_isdst = -1;
    const std::time_t epoch = std::mktime(&tmVal);
    if (epoch == static_cast<std::time_t>(-1)) return false;
    outResult = hasMs ? std::to_string(static_cast<int64_t>(epoch) * 1000LL + ms) : std::to_string(static_cast<int64_t>(epoch));
    return true;
}

std::string ActionPipelineEngine::computeWordCountSummary(std::string_view input) {
    const auto cps = decodeUtf8Codepoints(input);
    size_t totalChars = 0, nonSpaceChars = 0, words = 0;
    bool inWord = false;
    for (uint32_t cp : cps) {
        if (cp == '\r') continue;
        ++totalChars;
        if (!isSpaceCodepoint(cp)) ++nonSpaceChars;
        if (isCjkCodepoint(cp)) { ++words; inWord = false; }
        else if (isWordAlnumCodepoint(cp)) { if (!inWord) { ++words; inWord = true; } }
        else inWord = false;
    }
    std::ostringstream oss;
    oss << "Words: " << words << " | Chars: " << totalChars << " (NoSpace: " << nonSpaceChars
        << ") | Lines: " << (input.empty() ? 0 : splitLinesNormalizedLocal(input).size()) << " | Bytes: " << input.size();
    return oss.str();
}

std::string ActionPipelineEngine::normalizePunctuation(std::string_view input) {
    if (input.empty()) return {};
    auto cps = decodeUtf8Codepoints(input);
    size_t cjkCount = 0, latinCount = 0;
    for (uint32_t& cp : cps) {
        if (cp == 0x3000u || cp == 0x00A0u || cp == '\t') cp = ' ';
        if (isCjkCodepoint(cp)) ++cjkCount;
        else if ((cp >= 'A' && cp <= 'Z') || (cp >= 'a' && cp <= 'z')) ++latinCount;
    }
    const bool cjkDom = (cjkCount > 0 && cjkCount * 2 >= latinCount);
    std::vector<uint32_t> mapped;
    mapped.reserve(cps.size() + 16);
    auto nextNonSp = [&](size_t idx) -> uint32_t {
        for (size_t k = idx + 1; k < cps.size(); ++k) if (cps[k] != ' ') return cps[k];
        return 0;
    };
    auto isDig = [](uint32_t cp) noexcept { return cp >= '0' && cp <= '9'; };
    auto isAlp = [](uint32_t cp) noexcept { return (cp >= 'A' && cp <= 'Z') || (cp >= 'a' && cp <= 'z'); };
    for (size_t i = 0; i < cps.size(); ++i) {
        uint32_t cp = cps[i];
        if (cp == '\r') { if (i + 1 < cps.size() && cps[i + 1] == '\n') continue; cp = '\n'; }
        if (cjkDom) {
            const uint32_t prev = (i > 0) ? cps[i - 1] : 0, next = (i + 1 < cps.size()) ? cps[i + 1] : 0;
            if (cp == ',' && !(isDig(prev) && isDig(next))) cp = 0xFF0Cu;
            else if (cp == '.' && !isDig(prev) && !isDig(next) && !(isAlp(prev) && isAlp(next)) && prev != '.' && next != '.') cp = 0x3002u;
            else if (cp == '!') cp = 0xFF01u;
            else if (cp == '?') cp = 0xFF1Fu;
            else if (cp == ';') cp = 0xFF1Bu;
            else if (cp == ':' && !(isDig(prev) && isDig(next)) && !(next == '/' && i + 2 < cps.size() && cps[i + 2] == '/')) cp = 0xFF1Au;
            else if (cp == '(') cp = 0xFF08u;
            else if (cp == ')') cp = 0xFF09u;
            if (isCjkPunctCodepoint(cp)) { while (!mapped.empty() && mapped.back() == ' ') mapped.pop_back(); mapped.push_back(cp); continue; }
            if (cp == ' ' && (mapped.empty() || mapped.back() == ' ' || mapped.back() == '\n' || isCjkPunctCodepoint(mapped.back()) || nextNonSp(i) == '\n' || nextNonSp(i) == 0)) continue;
            mapped.push_back(cp);
        } else {
            bool addSp = false, trimBefore = false;
            switch (cp) {
                case 0xFF0Cu: case 0x3001u: cp = ','; trimBefore = true; addSp = true; break;
                case 0x3002u: cp = '.'; trimBefore = true; addSp = true; break;
                case 0xFF01u: cp = '!'; trimBefore = true; addSp = true; break;
                case 0xFF1Fu: cp = '?'; trimBefore = true; addSp = true; break;
                case 0xFF1Bu: cp = ';'; trimBefore = true; addSp = true; break;
                case 0xFF1Au: cp = ':'; trimBefore = true; addSp = true; break;
                case 0xFF08u: cp = '('; break;
                case 0xFF09u: cp = ')'; trimBefore = true; break;
                case 0x3010u: cp = '['; break;
                case 0x3011u: cp = ']'; trimBefore = true; break;
                case 0x201Cu: case 0x201Du: cp = '"'; break;
                case 0x2018u: case 0x2019u: cp = '\''; break;
                default: break;
            }
            if (trimBefore) while (!mapped.empty() && mapped.back() == ' ') mapped.pop_back();
            if (cp == ' ' && (mapped.empty() || mapped.back() == ' ' || mapped.back() == '\n' || nextNonSp(i) == '\n' || nextNonSp(i) == 0)) continue;
            mapped.push_back(cp);
            if (addSp) {
                const uint32_t nxt = (i + 1 < cps.size()) ? cps[i + 1] : 0;
                if (nxt != 0 && nxt != ' ' && nxt != '\n' && nxt != '\r' && nxt != ')' && nxt != ']' && nxt != '"' && nxt != '\'' && nxt != 0xFF09u && nxt != 0x3011u) mapped.push_back(' ');
            }
        }
    }
    std::string out;
    out.reserve(input.size() + 16);
    for (uint32_t cp : mapped) appendCodepointUtf8(out, cp);
    return trimWhitespaceLocal(out);
}

std::string ActionPipelineEngine::applyWrapTemplate(std::string_view input, std::string_view templateStr) {
    constexpr std::string_view kDefaultTemplate = "```\n{{text}}\n```";
    std::string tpl = templateStr.empty() ? std::string(kDefaultTemplate) : std::string(templateStr);
    constexpr std::string_view kPlaceholder = "{{text}}";
    if (tpl.find(kPlaceholder) == std::string::npos) {
        tpl.append(input.data(), input.size());
        return tpl;
    }
    replaceAllInPlace(tpl, kPlaceholder, input);
    return tpl;
}

}  // namespace tools3000::core
