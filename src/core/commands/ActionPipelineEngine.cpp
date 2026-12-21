// ─────────────────────────────────────────────────────────────────────────────
// ActionPipelineEngine.cpp — 统一多模态触发 × 自由动作流引擎实现 (Tools3000Core.dll)
// ─────────────────────────────────────────────────────────────────────────────

#include "core/commands/ActionPipelineEngine.h"
#include "core/commands/BuiltinCommandBus.h"
#include "core/config/ConfigManager.h"
#include "core/logger/Logger.h"
#include "core/lua/LuaEngine.h"
#include "core/stats/StatsManager.h"
#include "core/text/ChineseScriptConverter.h"
#include "core/translate/TranslationService.h"
#include "core/utils/WinUtils.h"

#include <bcrypt.h>
#include <algorithm>
#include <array>
#include <cctype>
#include <chrono>
#include <cmath>
#include <ctime>
#include <filesystem>
#include <fstream>
#include <iomanip>
#include <regex>
#include <sstream>
#include <unordered_set>

namespace tools3000::core {

namespace {

std::string toLowerAscii(std::string_view s) {
    std::string out;
    out.reserve(s.size());
    for (unsigned char c : s) {
        out.push_back(static_cast<char>(std::tolower(c)));
    }
    return out;
}

std::string toUpperAscii(std::string_view s) {
    std::string out;
    out.reserve(s.size());
    for (unsigned char c : s) {
        out.push_back(static_cast<char>(std::toupper(c)));
    }
    return out;
}

std::string trimWhitespace(std::string_view s) {
    size_t start = 0;
    while (start < s.size() && std::isspace(static_cast<unsigned char>(s[start]))) {
        ++start;
    }
    size_t end = s.size();
    while (end > start && std::isspace(static_cast<unsigned char>(s[end - 1]))) {
        --end;
    }
    return std::string(s.substr(start, end - start));
}

bool containsCaseInsensitive(std::string_view haystack, std::string_view needle) noexcept {
    if (needle.empty()) return true;
    const std::string h = toLowerAscii(haystack);
    const std::string n = toLowerAscii(needle);
    return h.find(n) != std::string::npos;
}

std::string normalizeExeName(std::string_view raw) {
    std::string s = trimWhitespace(raw);
    const size_t slash = s.find_last_of("\\/");
    if (slash != std::string::npos) {
        s = s.substr(slash + 1);
    }
    return toLowerAscii(s);
}

bool isImageExtension(std::string_view path) noexcept {
    const size_t dot = path.find_last_of('.');
    if (dot == std::string_view::npos) return false;
    const std::string ext = toLowerAscii(path.substr(dot));
    return ext == ".png" || ext == ".jpg" || ext == ".jpeg" || ext == ".webp" ||
           ext == ".bmp" || ext == ".gif" || ext == ".ico" || ext == ".tif" ||
           ext == ".tiff" || ext == ".avif" || ext == ".heic" || ext == ".svg";
}

constexpr const char* kTranslateInPlacePresetId = "preset.translate_replace";
constexpr const char* kTranslateInPlacePresetAlias = "preset.translate_inplace";
constexpr const char* kTranslateInPlaceHotkeyPath = "/hotkeys/Translate In-Place";
constexpr const char* kTranslateInPlaceDefaultHotkey = "Alt+Shift+X";

constexpr const char* kZhConvertPresetId = "preset.zh_convert_replace";
constexpr const char* kZhConvertHotkeyPath = "/hotkeys/Convert Chinese Script";

bool isTranslateInPlacePresetId(std::string_view id) noexcept {
    return id == kTranslateInPlacePresetId || id == kTranslateInPlacePresetAlias;
}

bool isZhConvertPresetId(std::string_view id) noexcept {
    return id == kZhConvertPresetId;
}

std::string resolveZhConvertHotkey() {
    auto& cfg = ConfigManager::instance();
    if (cfg.has(kZhConvertHotkeyPath)) {
        return trimWhitespace(cfg.get<std::string>(kZhConvertHotkeyPath, ""));
    }
    return {};
}

std::string canonicalPresetId(std::string_view id) {
    if (isTranslateInPlacePresetId(id)) {
        return kTranslateInPlacePresetId;
    }
    return std::string(id);
}

std::string escapeJsonPointerToken(std::string_view token) {
    std::string out;
    out.reserve(token.size());
    for (char ch : token) {
        if (ch == '~') {
            out += "~0";
        } else if (ch == '/') {
            out += "~1";
        } else {
            out.push_back(ch);
        }
    }
    return out;
}

std::string presetOverridePointer(std::string_view presetId) {
    return "/workflows/presetOverrides/" + escapeJsonPointerToken(presetId);
}

std::string resolveTranslateInPlaceHotkey() {
    auto& cfg = ConfigManager::instance();
    if (cfg.has(kTranslateInPlaceHotkeyPath)) {
        return trimWhitespace(cfg.get<std::string>(kTranslateInPlaceHotkeyPath, ""));
    }
    return kTranslateInPlaceDefaultHotkey;
}

enum class IdentifierCaseStyle : uint8_t {
    Camel = 0,
    Snake = 1,
    Pascal = 2,
    Kebab = 3,
    Constant = 4,
};

inline bool isAsciiUpperChar(unsigned char c) noexcept { return c >= 'A' && c <= 'Z'; }
inline bool isAsciiLowerChar(unsigned char c) noexcept { return c >= 'a' && c <= 'z'; }
inline bool isAsciiDigitChar(unsigned char c) noexcept { return c >= '0' && c <= '9'; }
inline bool isIdentifierWordByte(unsigned char c) noexcept {
    return isAsciiUpperChar(c) || isAsciiLowerChar(c) || isAsciiDigitChar(c) || c >= 0x80;
}

std::vector<std::string> splitIdentifierWords(std::string_view core) {
    std::vector<std::string> words;
    std::string cur;
    const size_t n = core.size();
    for (size_t i = 0; i < n; ++i) {
        const unsigned char c = static_cast<unsigned char>(core[i]);
        if (!isIdentifierWordByte(c)) {
            if (!cur.empty()) {
                words.push_back(std::move(cur));
                cur.clear();
            }
            continue;
        }
        if (!cur.empty()) {
            const unsigned char prev = static_cast<unsigned char>(cur.back());
            const bool splitLowOrDigitToUpper =
                isAsciiUpperChar(c) && (isAsciiLowerChar(prev) || isAsciiDigitChar(prev));
            const bool splitAcronymEnd =
                isAsciiUpperChar(c) && isAsciiUpperChar(prev) &&
                (i + 1 < n) && isAsciiLowerChar(static_cast<unsigned char>(core[i + 1]));
            if (splitLowOrDigitToUpper || splitAcronymEnd) {
                words.push_back(std::move(cur));
                cur.clear();
            }
        }
        cur.push_back(static_cast<char>(c));
    }
    if (!cur.empty()) {
        words.push_back(std::move(cur));
    }
    return words;
}

std::string formatWordsWithCase(const std::vector<std::string>& words, IdentifierCaseStyle style) {
    std::string out;
    for (size_t i = 0; i < words.size(); ++i) {
        const std::string& w = words[i];
        switch (style) {
            case IdentifierCaseStyle::Snake:
                if (i > 0) out.push_back('_');
                out += toLowerAscii(w);
                break;
            case IdentifierCaseStyle::Kebab:
                if (i > 0) out.push_back('-');
                out += toLowerAscii(w);
                break;
            case IdentifierCaseStyle::Constant:
                if (i > 0) out.push_back('_');
                out += toUpperAscii(w);
                break;
            case IdentifierCaseStyle::Pascal: {
                std::string low = toLowerAscii(w);
                if (!low.empty() && isAsciiLowerChar(static_cast<unsigned char>(low[0]))) {
                    low[0] = static_cast<char>(std::toupper(static_cast<unsigned char>(low[0])));
                }
                out += low;
                break;
            }
            case IdentifierCaseStyle::Camel: {
                std::string low = toLowerAscii(w);
                if (i > 0 && !low.empty() && isAsciiLowerChar(static_cast<unsigned char>(low[0]))) {
                    low[0] = static_cast<char>(std::toupper(static_cast<unsigned char>(low[0])));
                }
                out += low;
                break;
            }
        }
    }
    return out;
}

std::string transformMultiLineIdentifierCase(std::string_view input, IdentifierCaseStyle style) {
    if (input.empty()) return {};
    std::string out;
    out.reserve(input.size() + 16);
    size_t pos = 0;
    bool firstLine = true;
    while (pos <= input.size()) {
        if (!firstLine) {
            out.push_back('\n');
        }
        firstLine = false;

        size_t lineEnd = pos;
        while (lineEnd < input.size() && input[lineEnd] != '\n' && input[lineEnd] != '\r') {
            ++lineEnd;
        }
        const std::string_view line = input.substr(pos, lineEnd - pos);

        // 保留行首缩进与行尾空白；空行或纯空白行原样保留
        size_t lead = 0;
        while (lead < line.size() && (line[lead] == ' ' || line[lead] == '\t')) {
            ++lead;
        }
        size_t trail = line.size();
        while (trail > lead && (line[trail - 1] == ' ' || line[trail - 1] == '\t')) {
            --trail;
        }
        const std::string_view core = line.substr(lead, trail - lead);
        if (core.empty()) {
            out.append(line.data(), line.size());
        } else {
            const auto words = splitIdentifierWords(core);
            if (words.empty()) {
                out.append(line.data(), line.size());
            } else {
                out.append(line.data(), lead);
                out += formatWordsWithCase(words, style);
                out.append(line.data() + trail, line.size() - trail);
            }
        }

        if (lineEnd >= input.size()) {
            break;
        }
        if (input[lineEnd] == '\r' && lineEnd + 1 < input.size() && input[lineEnd + 1] == '\n') {
            pos = lineEnd + 2;
        } else {
            pos = lineEnd + 1;
        }
    }
    return out;
}

// ── 内联 Lua 步骤独立超时沙箱（复用 Lua 5.5 + sol2，零全局锁争用与零污染）───────
constexpr int64_t kInlineLuaTimeoutMs = 5000;
constexpr int kInlineLuaHookStep = 16384;

struct InlineLuaTimeoutState {
    std::chrono::steady_clock::time_point deadline{};
};
static thread_local InlineLuaTimeoutState s_inlineLuaTimeout;

static void inlineLuaTimeoutHook(lua_State* L, lua_Debug*) {
    if (std::chrono::steady_clock::now() > s_inlineLuaTimeout.deadline) {
        luaL_error(L, "lua_inline_timeout");
    }
}

TextTransformResult runInlineLuaTransform(const std::string& input, const WorkflowDefinition& wf) {
    if (trimWhitespace(wf.luaScript).empty()) {
        return {false, {}, "lua_script_empty", "lua"};
    }
    try {
        // 复用 LuaEngine 5.5 + sol2 运行时环境并在独立沙箱状态中安全求值
        (void)LuaEngine::instance().ensureInitialized();

        sol::state lua;
        // 沙箱白名单：仅开放安全标准库，严禁开放 io / debug / package
        lua.open_libraries(
            sol::lib::base,
            sol::lib::string,
            sol::lib::math,
            sol::lib::table,
            sol::lib::coroutine,
            sol::lib::utf8,
            sol::lib::os);
        if (sol::optional<sol::table> osTbl = lua["os"]) {
            for (const char* fn : {"execute", "remove", "rename", "exit", "tmpname", "setlocale"}) {
                (*osTbl)[fn] = sol::nil;
            }
        }

        // 注入只读工具辅助与上下文变量
        sol::table t3k = lua.create_named_table("t3k");
        sol::table urlTbl = t3k.create_named("url");
        urlTbl.set_function("encode", [](const std::string& s) { return urlEncodeUtf8(s); });
        urlTbl.set_function("decode", [](const std::string& s) { return ActionPipelineEngine::urlDecodeUtf8(s); });

        lua["input"] = input;
        sol::table ctx = lua.create_named_table("ctx");
        ctx["workflowId"] = wf.id;
        ctx["workflowName"] = wf.name;
        ctx["inputSource"] = wf.inputSource;

        sol::load_result loaded = lua.load(wf.luaScript, "lua_inline", sol::load_mode::text);
        if (!loaded.valid()) {
            sol::error err = loaded;
            return {false, {}, std::string("lua_syntax_error: ") + err.what(), "lua"};
        }
        sol::protected_function chunk = loaded.get<sol::protected_function>();

        lua_State* L = lua.lua_state();
        s_inlineLuaTimeout.deadline =
            std::chrono::steady_clock::now() + std::chrono::milliseconds(kInlineLuaTimeoutMs);
        lua_sethook(L, inlineLuaTimeoutHook, LUA_MASKCOUNT, kInlineLuaHookStep);

        sol::protected_function_result res = chunk();
        lua_sethook(L, nullptr, 0, 0);

        if (!res.valid()) {
            sol::error err = res;
            const std::string msg = err.what();
            if (msg.find("lua_inline_timeout") != std::string::npos) {
                return {false, {}, "lua_inline_timeout", "lua"};
            }
            return {false, {}, std::string("lua_runtime_error: ") + msg, "lua"};
        }

        auto objectToString = [&](const sol::object& obj, std::string& outStr) -> bool {
            if (!obj.valid() || obj.get_type() == sol::type::nil) {
                return false;
            }
            if (obj.is<std::string>()) {
                outStr = obj.as<std::string>();
                return true;
            }
            sol::protected_function toStrFn = lua["tostring"];
            if (toStrFn.valid()) {
                sol::protected_function_result sr = toStrFn(obj);
                if (sr.valid() && sr.get_type() == sol::type::string) {
                    outStr = sr.get<std::string>();
                    return true;
                }
            }
            return false;
        };

        std::string transformed;
        if (res.return_count() > 0 && objectToString(res[0], transformed)) {
            return {true, WinUtils::sanitizeUtf8(transformed), {}, "lua"};
        }
        sol::object globalOut = lua["output"];
        if (objectToString(globalOut, transformed)) {
            return {true, WinUtils::sanitizeUtf8(transformed), {}, "lua"};
        }
        return {true, input, {}, "lua"};
    } catch (const std::exception& ex) {
        return {false, {}, std::string("lua_runtime_error: ") + ex.what(), "lua"};
    }
}

// ── 动作流 2.0 文本/文件纯策略辅助原语 ───────────────────────────────────────

constexpr uint64_t kMaxFileHashBytes = 256ULL * 1024ULL * 1024ULL;
constexpr size_t kMaxFileHashCount = 32;
constexpr size_t kMaxRegexPatternBytes = 2048;

std::vector<std::string> splitLinesNormalized(std::string_view input) {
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

std::string joinLinesWithLf(const std::vector<std::string>& lines) {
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
                const std::string tag = toLowerAscii(std::string_view(work).substr(ns, j - ns));
                const size_t gt = work.find('>', j);
                if (gt != std::string::npos) {
                    if (!isClose && (tag == "script" || tag == "style")) {
                        const std::string needle = "</" + tag;
                        const size_t rel = toLowerAscii(std::string_view(work).substr(gt + 1)).find(needle);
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

std::vector<std::string> parseFilePathsInput(std::string_view input) {
    std::vector<std::string> paths;
    for (const auto& rawLine : splitLinesNormalized(input)) {
        std::string line = trimWhitespace(rawLine);
        if (line.size() >= 2 && line.front() == '"' && line.back() == '"') line = trimWhitespace(line.substr(1, line.size() - 2));
        if (!line.empty()) paths.push_back(std::move(line));
    }
    return paths;
}

bool computeFileHashHex(const std::filesystem::path& filePath, const wchar_t* bcryptAlgId,
                        size_t digestBytes, std::string& outHex, std::string& outError) {
    std::error_code ec;
    if (!std::filesystem::is_regular_file(filePath, ec) || ec) { outError = "file_not_found_or_unreadable"; return false; }
    const uint64_t fsize = std::filesystem::file_size(filePath, ec);
    if (ec) { outError = "file_not_found_or_unreadable"; return false; }
    if (fsize > kMaxFileHashBytes) { outError = "file_too_large"; return false; }
    std::ifstream ifs(filePath, std::ios::binary);
    if (!ifs.is_open()) { outError = "file_not_found_or_unreadable"; return false; }

    BCRYPT_ALG_HANDLE hAlg = nullptr;
    BCRYPT_HASH_HANDLE hHash = nullptr;
    struct Guard {
        BCRYPT_ALG_HANDLE& a; BCRYPT_HASH_HANDLE& h;
        ~Guard() { if (h) BCryptDestroyHash(h); if (a) BCryptCloseAlgorithmProvider(a, 0); }
    } guard{hAlg, hHash};

    if (!BCRYPT_SUCCESS(BCryptOpenAlgorithmProvider(&hAlg, bcryptAlgId, nullptr, 0))) { outError = "hash_provider_failed"; return false; }
    if (!BCRYPT_SUCCESS(BCryptCreateHash(hAlg, &hHash, nullptr, 0, nullptr, 0, 0))) { outError = "hash_init_failed"; return false; }

    std::array<char, 65536> buf{};
    while (ifs.good()) {
        ifs.read(buf.data(), static_cast<std::streamsize>(buf.size()));
        const std::streamsize got = ifs.gcount();
        if (got > 0 && !BCRYPT_SUCCESS(BCryptHashData(hHash, reinterpret_cast<PUCHAR>(buf.data()), static_cast<ULONG>(got), 0))) {
            outError = "hash_update_failed"; return false;
        }
    }
    if (ifs.bad()) { outError = "file_not_found_or_unreadable"; return false; }
    std::vector<uint8_t> digest(digestBytes, 0);
    if (!BCRYPT_SUCCESS(BCryptFinishHash(hHash, digest.data(), static_cast<ULONG>(digest.size()), 0))) { outError = "hash_finish_failed"; return false; }

    static constexpr char kHex[] = "0123456789abcdef";
    outHex.clear();
    outHex.reserve(digestBytes * 2);
    for (uint8_t b : digest) { outHex.push_back(kHex[(b >> 4) & 0x0Fu]); outHex.push_back(kHex[b & 0x0Fu]); }
    return true;
}

TextTransformResult runFileHashStep(const std::string& input, const wchar_t* bcryptAlgId, size_t digestBytes) {
    const auto paths = parseFilePathsInput(input);
    if (paths.empty()) return {false, {}, "no_file_paths", {}};
    const size_t limit = (std::min)(paths.size(), kMaxFileHashCount);
    std::vector<std::string> results;
    results.reserve(limit);
    for (size_t i = 0; i < limit; ++i) {
        const std::filesystem::path p = WinUtils::utf8ToPath(paths[i]);
        std::string hex, err;
        if (!computeFileHashHex(p, bcryptAlgId, digestBytes, hex, err)) return {false, {}, err, {}};
        if (limit == 1) results.push_back(std::move(hex));
        else { const std::string name = WinUtils::pathToUtf8(p.filename()); results.push_back(hex + "  " + (name.empty() ? paths[i] : name)); }
    }
    return {true, joinLinesWithLf(results), {}, "bcrypt"};
}

}  // namespace

ActionPipelineEngine& ActionPipelineEngine::instance() {
    static ActionPipelineEngine inst;
    return inst;
}

ActionPipelineEngine::ActionPipelineEngine() {
    registerDefaultSteps();
}

void ActionPipelineEngine::registerDefaultSteps() {
    m_steps["trim_text"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, trimWhitespace(input), {}, {}};
    };
    m_steps["clean_newlines"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, cleanPdfNewlines(input), {}, {}};
    };
    m_steps["normalize_spaces"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, normalizeSpaces(input), {}, {}};
    };
    m_steps["to_uppercase"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, toUpperAscii(input), {}, {}};
    };
    m_steps["to_lowercase"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, toLowerAscii(input), {}, {}};
    };
    m_steps["to_camel_case"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, toCamelCase(input), {}, {}};
    };
    m_steps["to_snake_case"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, toSnakeCase(input), {}, {}};
    };
    m_steps["to_pascal_case"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, toPascalCase(input), {}, {}};
    };
    m_steps["to_kebab_case"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, toKebabCase(input), {}, {}};
    };
    m_steps["to_constant_case"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, toConstantCase(input), {}, {}};
    };
    m_steps["lua_inline"] = [](const std::string& input, const WorkflowDefinition& wf) -> TextTransformResult {
        return runInlineLuaTransform(input, wf);
    };
    m_steps["external_script"] = [](const std::string& input, const WorkflowDefinition& wf) -> TextTransformResult {
        std::unordered_map<std::string, std::string> envVars;
        envVars["TOOLS3000_WORKFLOW_ID"] = wf.id;
        envVars["TOOLS3000_INPUT_SOURCE"] = wf.inputSource;
        std::string fgProc;
        if (auto fgOpt = WinUtils::getForegroundProcessName()) {
            fgProc = WinUtils::wstringToUtf8(*fgOpt);
        }
        envVars["TOOLS3000_FG_PROCESS"] = fgProc;
        envVars["PYTHONIOENCODING"] = "utf-8";
        const auto runRes = runExternalScriptWithPipe(wf.externalScript, input, envVars);
        if (!runRes.success) {
            return {false, {}, runRes.error, runRes.interpreterUsed};
        }
        return {true, runRes.stdoutUtf8, {}, runRes.interpreterUsed};
    };
    m_steps["url_encode"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, urlEncodeUtf8(input), {}, {}};
    };
    m_steps["url_decode"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, urlDecodeUtf8(input), {}, {}};
    };
    m_steps["base64_encode"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        return {true, base64Encode(input), {}, {}};
    };
    m_steps["base64_decode"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        std::string decoded;
        if (!base64Decode(input, decoded)) {
            return {false, {}, "invalid_base64", {}};
        }
        return {true, std::move(decoded), {}, {}};
    };
    m_steps["extract_urls"] = [](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
        std::string extracted = extractUrls(input);
        if (extracted.empty()) {
            return {false, {}, "no_urls_found", {}};
        }
        return {true, std::move(extracted), {}, {}};
    };
    m_steps["translate"] = [](const std::string& input, const WorkflowDefinition& wf) -> TextTransformResult {
        const std::string trimmed = trimWhitespace(input);
        if (trimmed.empty()) {
            return {false, {}, "empty_input", {}};
        }
        auto& svc = translate::TranslationService::instance();
        const auto settings = svc.loadSettings();
        const std::string uiLang = ConfigManager::instance().get<std::string>("/general/language", "zh");
        const bool hasExplicitWorkflowTarget = (!wf.targetLang.empty() && wf.targetLang != "auto");

        translate::TranslationBatchRequest req;
        req.texts = {trimmed};
        req.sourceLangOverride = "auto";
        // 由 TranslationService::translateBatchWithSettings 作为单一事实源执行一次语种解析，消除双重翻转
        req.targetLangOverride = hasExplicitWorkflowTarget ? wf.targetLang : std::string{};
        req.lockTargetLanguage = hasExplicitWorkflowTarget;
        req.uiLanguageCode = uiLang;

        const auto res = svc.translateBatchWithSettings(req, settings, nullptr);
        if (!res.success || res.translations.empty() || res.translations[0].empty()) {
            return {false, {}, res.errorCode.empty() ? "translate_failed" : res.errorCode, res.providerUsed};
        }
        return {true, res.translations[0], {}, res.providerUsed};
    };
    auto makeZhStep = [](text::ChineseConvertDirection fixedDir, bool respectTargetLang) {
        return [fixedDir, respectTargetLang](const std::string& input, const WorkflowDefinition& wf) -> TextTransformResult {
            if (input.empty()) {
                return {false, {}, "empty_input", {}};
            }
            const auto profileStr = ConfigManager::instance().get<std::string>(
                "/translate/zhConvertProfile", "standard");
            const auto profile = text::ChineseScriptConverter::parseProfile(profileStr);
            auto dir = fixedDir;
            if (respectTargetLang && !wf.targetLang.empty() && wf.targetLang != "auto") {
                dir = text::ChineseScriptConverter::parseDirection(wf.targetLang);
            }
            const auto res = text::ChineseScriptConverter::convertUtf8(input, dir, profile);
            return {true, res.text, {}, res.usedOpenCcDictionary ? "opencc" : "lcmap"};
        };
    };
    m_steps["zh_convert"] = makeZhStep(text::ChineseConvertDirection::Auto, true);
    m_steps["zh_to_traditional"] = makeZhStep(text::ChineseConvertDirection::ToTraditional, false);
    m_steps["zh_to_simplified"] = makeZhStep(text::ChineseConvertDirection::ToSimplified, false);
    m_steps["zh_toggle"] = m_steps["zh_convert"];
    m_steps["zh_s2t"] = m_steps["zh_to_traditional"];
    m_steps["zh_t2s"] = m_steps["zh_to_simplified"];

    // 动作流 2.0 文本净化、开发与文件步骤
    auto makeJsonStep = [](int indent) {
        return [indent](const std::string& input, const WorkflowDefinition&) -> TextTransformResult {
            const std::string trimmed = trimWhitespace(input);
            if (trimmed.empty()) return {false, {}, "invalid_json", {}};
            auto parsed = nlohmann::json::parse(trimmed, nullptr, false);
            if (parsed.is_discarded()) return {false, {}, "invalid_json", {}};
            return {true, parsed.dump(indent), {}, {}};
        };
    };
    m_steps["json_format"] = makeJsonStep(2);
    m_steps["json_minify"] = makeJsonStep(-1);
    m_steps["dedupe_lines"] = [](const std::string& in, const WorkflowDefinition&) -> TextTransformResult { return {true, dedupeLines(in), {}, {}}; };
    m_steps["sort_lines"] = [](const std::string& in, const WorkflowDefinition&) -> TextTransformResult { return {true, sortLines(in), {}, {}}; };
    m_steps["strip_markdown"] = [](const std::string& in, const WorkflowDefinition&) -> TextTransformResult { return {true, stripMarkdown(in), {}, {}}; };
    m_steps["timestamp_convert"] = [](const std::string& in, const WorkflowDefinition&) -> TextTransformResult {
        std::string converted;
        return convertTimestampSmart(in, converted) ? TextTransformResult{true, std::move(converted), {}, {}} : TextTransformResult{false, {}, "invalid_timestamp", {}};
    };
    m_steps["word_count"] = [](const std::string& in, const WorkflowDefinition&) -> TextTransformResult { return {true, computeWordCountSummary(in), {}, {}}; };
    m_steps["normalize_punctuation"] = [](const std::string& in, const WorkflowDefinition&) -> TextTransformResult { return {true, normalizePunctuation(in), {}, {}}; };
    m_steps["regex_replace"] = [](const std::string& in, const WorkflowDefinition& wf) -> TextTransformResult {
        if (wf.stepPattern.empty()) return {false, {}, "regex_pattern_empty", {}};
        if (wf.stepPattern.size() > kMaxRegexPatternBytes) return {false, {}, "regex_pattern_too_long", {}};
        try {
            return {true, std::regex_replace(in, std::regex(wf.stepPattern, std::regex_constants::ECMAScript), wf.stepReplacement), {}, {}};
        } catch (const std::exception& ex) {
            return {false, {}, std::string("regex_error: ") + ex.what(), {}};
        }
    };
    m_steps["wrap_template"] = [](const std::string& in, const WorkflowDefinition& wf) -> TextTransformResult { return {true, applyWrapTemplate(in, wf.stepReplacement), {}, {}}; };
    m_steps["file_extract_paths"] = [](const std::string& in, const WorkflowDefinition&) -> TextTransformResult {
        const auto paths = parseFilePathsInput(in);
        if (paths.empty()) return {false, {}, "no_file_paths", {}};
        std::vector<std::string> out; out.reserve(paths.size());
        for (const auto& raw : paths) out.push_back(WinUtils::pathToUtf8(WinUtils::utf8ToPath(raw).lexically_normal()));
        return {true, joinLinesWithLf(out), {}, {}};
    };
    m_steps["file_extract_names"] = [](const std::string& in, const WorkflowDefinition&) -> TextTransformResult {
        const auto paths = parseFilePathsInput(in);
        if (paths.empty()) return {false, {}, "no_file_paths", {}};
        std::vector<std::string> out; out.reserve(paths.size());
        for (const auto& raw : paths) {
            const auto p = WinUtils::utf8ToPath(raw).lexically_normal();
            std::string name = WinUtils::pathToUtf8(p.filename());
            out.push_back(name.empty() ? WinUtils::pathToUtf8(p) : std::move(name));
        }
        return {true, joinLinesWithLf(out), {}, {}};
    };
    m_steps["file_sha256"] = [](const std::string& in, const WorkflowDefinition&) -> TextTransformResult { return runFileHashStep(in, BCRYPT_SHA256_ALGORITHM, 32); };
    m_steps["file_md5"] = [](const std::string& in, const WorkflowDefinition&) -> TextTransformResult { return runFileHashStep(in, BCRYPT_MD5_ALGORITHM, 16); };
}

void ActionPipelineEngine::registerTextStep(const std::string& stepName, TextStepFn fn) {
    if (stepName.empty() || !fn) return;
    std::lock_guard<std::mutex> lock(m_mutex);
    m_steps[stepName] = std::move(fn);
}

void ActionPipelineEngine::setWorkflowDispatchSink(WorkflowDispatchSink sink) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_dispatchSink = std::move(sink);
}

void ActionPipelineEngine::setWorkflowsChangedCallback(WorkflowsChangedCallback cb) {
    std::lock_guard<std::mutex> lock(m_mutex);
    m_workflowsChangedCb = std::move(cb);
}

void ActionPipelineEngine::notifyWorkflowsChanged() const {
    WorkflowsChangedCallback cb;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        cb = m_workflowsChangedCb;
    }
    if (cb) {
        try {
            cb();
        } catch (const std::exception& ex) {
            LOG_ERROR("ActionPipelineEngine: workflowsChanged callback exception: {}", ex.what());
        } catch (...) {
            LOG_ERROR("ActionPipelineEngine: workflowsChanged callback unknown exception");
        }
    }
}

std::vector<WorkflowDefinition> ActionPipelineEngine::getBuiltinPresets() const {
    return {
        WorkflowDefinition{
            "preset.translate_replace",
            "无弹窗原位翻译替换",
            "读取当前选中文本 -> 智能双向翻译 -> 5 护栏静默原位替换（只读自动降级浮窗）",
            "languages",
            true,
            true,
            "selected_text",
            {"trim_text", "translate"},
            "replace_inplace",
            "auto",
            resolveTranslateInPlaceHotkey(),
            {},
            {},
        },
        WorkflowDefinition{
            "preset.zh_convert_replace",
            "离线简繁互转替换",
            "读取当前选中文本 -> OpenCC 离线简繁互转 -> 静默原位替换（只读自动降级浮窗）",
            "languages",
            true,
            true,
            "selected_text",
            {"zh_convert"},
            "replace_inplace",
            "auto",
            resolveZhConvertHotkey(),
            {},
            {},
        },
        WorkflowDefinition{
            "preset.clean_copy",
            "去除换行并净化复制",
            "合并 PDF/文档硬折行与多余空格 -> 写入剪贴板",
            "sparkles",
            true,
            true,
            "selected_text",
            {"clean_newlines", "normalize_spaces", "trim_text"},
            "copy_clipboard",
            "auto",
            {},
            {},
            {},
        },
        WorkflowDefinition{
            "preset.capture_ocr_copy",
            "框选一步识字并复制",
            "拉起截图选区 -> 离线 DeepOCR 识别 -> 自动复制文字",
            "scan-text",
            true,
            true,
            "region_capture",
            {"ocr"},
            "copy_clipboard",
            "auto",
            {},
            {},
            {},
        },
        WorkflowDefinition{
            "preset.capture_translate",
            "框选一步原位译图",
            "拉起截图选区 -> 离线 OCR + 自动翻译并原位覆盖译文",
            "camera",
            true,
            true,
            "region_capture",
            {"ocr", "translate"},
            "popup_translate",
            "auto",
            {},
            {},
            {},
        },
        WorkflowDefinition{
            "preset.send_to_todo",
            "选中内容一键转待办",
            "提取当前选中文本或文件路径 -> 立即追加至 Tools3000 待办「我的一天」",
            "check-square",
            true,
            true,
            "smart_auto",
            {"trim_text"},
            "send_to_todo",
            "auto",
            {},
            {},
            {},
        },
    };
}

std::string ActionPipelineEngine::deriveSceneTag(std::string_view inputSource) {
    if (inputSource == "selected_text" ||
        inputSource == "selected_files" ||
        inputSource == "region_capture" ||
        inputSource == "clipboard" ||
        inputSource == "smart_auto") {
        return std::string(inputSource);
    }
    return "smart_auto";
}

std::string ActionPipelineEngine::normalizeMouseDragTrigger(std::string_view raw) {
    std::string compact;
    compact.reserve(raw.size());
    for (unsigned char ch : raw) {
        if (std::isspace(ch)) continue;
        compact.push_back(static_cast<char>(std::tolower(ch)));
    }
    if (compact.empty() || compact == "none" || compact == "off") {
        return {};
    }
    if (compact == "alt+right" || compact == "alt+rbutton") return "alt+right";
    if (compact == "ctrl+right" || compact == "ctrl+rbutton") return "ctrl+right";
    if (compact == "shift+right" || compact == "shift+rbutton") return "shift+right";
    if (compact == "ctrl+alt+left" || compact == "alt+ctrl+left" ||
        compact == "ctrl+alt+lbutton" || compact == "alt+ctrl+lbutton") {
        return "ctrl+alt+left";
    }
    if (compact == "x1" || compact == "mouse4" || compact == "xbutton1") return "x1";
    if (compact == "x2" || compact == "mouse5" || compact == "xbutton2") return "x2";
    return {};
}

WorkflowDefinition ActionPipelineEngine::workflowFromJson(const nlohmann::json& obj) {
    WorkflowDefinition wf;
    if (!obj.is_object()) return wf;
    wf.id = obj.value("id", std::string{});
    wf.name = obj.value("name", std::string{});
    wf.description = obj.value("description", std::string{});
    wf.icon = obj.value("icon", std::string{"zap"});
    wf.enabled = obj.value("enabled", true);
    wf.builtinPreset = obj.value("builtinPreset", false);
    wf.inputSource = obj.value("input", obj.value("inputSource", std::string{"selected_text"}));
    wf.outputAction = obj.value("output", obj.value("outputAction", std::string{"copy_clipboard"}));
    wf.targetLang = obj.value("targetLang", std::string{"auto"});
    wf.hotkey = trimWhitespace(obj.value("hotkey", std::string{}));
    if (obj.contains("steps") && obj["steps"].is_array()) {
        for (const auto& s : obj["steps"]) {
            if (s.is_string() && !s.get<std::string>().empty()) {
                wf.steps.push_back(s.get<std::string>());
            }
        }
    }
    if (obj.contains("appWhitelist") && obj["appWhitelist"].is_array()) {
        for (const auto& a : obj["appWhitelist"]) {
            if (a.is_string() && !a.get<std::string>().empty()) {
                wf.appWhitelist.push_back(a.get<std::string>());
            }
        }
    }
    if (obj.contains("appBlacklist") && obj["appBlacklist"].is_array()) {
        for (const auto& a : obj["appBlacklist"]) {
            if (a.is_string() && !a.get<std::string>().empty()) {
                wf.appBlacklist.push_back(a.get<std::string>());
            }
        }
    }
    wf.luaScript = obj.value("luaScript", std::string{});
    if (obj.contains("externalScript") && obj["externalScript"].is_object()) {
        wf.externalScript = externalScriptSpecFromJson(obj["externalScript"]);
    }
    wf.mouseDragTrigger = normalizeMouseDragTrigger(obj.value("mouseDragTrigger", std::string{}));
    wf.stepPattern = obj.value("stepPattern", std::string{});
    wf.stepReplacement = obj.value("stepReplacement", std::string{});
    return wf;
}

nlohmann::json ActionPipelineEngine::workflowToJson(const WorkflowDefinition& wf) {
    return nlohmann::json{
        {"id", wf.id},
        {"name", wf.name},
        {"description", wf.description},
        {"icon", wf.icon},
        {"enabled", wf.enabled},
        {"builtinPreset", wf.builtinPreset},
        {"input", wf.inputSource},
        {"sceneTag", deriveSceneTag(wf.inputSource)},
        {"steps", wf.steps},
        {"output", wf.outputAction},
        {"targetLang", wf.targetLang},
        {"hotkey", wf.hotkey},
        {"appWhitelist", wf.appWhitelist},
        {"appBlacklist", wf.appBlacklist},
        {"luaScript", wf.luaScript},
        {"externalScript", externalScriptSpecToJson(wf.externalScript)},
        {"mouseDragTrigger", normalizeMouseDragTrigger(wf.mouseDragTrigger)},
        {"stepPattern", wf.stepPattern},
        {"stepReplacement", wf.stepReplacement},
    };
}

std::vector<WorkflowDefinition> ActionPipelineEngine::listAllWorkflows() const {
    auto result = getBuiltinPresets();
    std::unordered_map<std::string, size_t> idToIndex;
    for (size_t i = 0; i < result.size(); ++i) {
        idToIndex[result[i].id] = i;
    }

    auto& cfg = ConfigManager::instance();
    const auto stored = cfg.get<nlohmann::json>("/workflows/items", nlohmann::json::array());
    if (stored.is_array()) {
        for (const auto& item : stored) {
            WorkflowDefinition wf = workflowFromJson(item);
            if (wf.id.empty() || wf.name.empty()) continue;
            const std::string canonicalId = canonicalPresetId(wf.id);
            auto it = idToIndex.find(canonicalId);
            if (it != idToIndex.end()) {
                // 兼容历史持久化在 /workflows/items 中的内置预设开关、热键与直框触发覆盖
                result[it->second].enabled = wf.enabled;
                if (!wf.hotkey.empty()) {
                    result[it->second].hotkey = wf.hotkey;
                }
                if (!wf.mouseDragTrigger.empty()) {
                    result[it->second].mouseDragTrigger = wf.mouseDragTrigger;
                }
            } else {
                wf.builtinPreset = false;
                idToIndex[wf.id] = result.size();
                result.push_back(std::move(wf));
            }
        }
    }

    const auto presetOverrides = cfg.get<nlohmann::json>("/workflows/presetOverrides", nlohmann::json::object());
    if (presetOverrides.is_object()) {
        auto applyPresetOverrideObj = [&](WorkflowDefinition& target, const nlohmann::json& ov) {
            if (!ov.is_object()) return;
            if (ov.contains("enabled") && ov["enabled"].is_boolean()) {
                target.enabled = ov["enabled"].get<bool>();
            }
            if (ov.contains("hotkey") && ov["hotkey"].is_string()) {
                target.hotkey = trimWhitespace(ov["hotkey"].get<std::string>());
            }
            if (ov.contains("mouseDragTrigger") && ov["mouseDragTrigger"].is_string()) {
                target.mouseDragTrigger = normalizeMouseDragTrigger(ov["mouseDragTrigger"].get<std::string>());
            }
        };
        for (auto& wf : result) {
            if (!wf.builtinPreset) continue;
            if (isTranslateInPlacePresetId(wf.id) && presetOverrides.contains(kTranslateInPlacePresetAlias)) {
                applyPresetOverrideObj(wf, presetOverrides[kTranslateInPlacePresetAlias]);
            }
            if (presetOverrides.contains(wf.id)) {
                applyPresetOverrideObj(wf, presetOverrides[wf.id]);
            }
        }
    }

    // 原位翻译与简繁互转预设热键单源对齐，防止双份热键漂移冲突
    for (auto& wf : result) {
        if (wf.builtinPreset && isTranslateInPlacePresetId(wf.id)) {
            wf.hotkey = resolveTranslateInPlaceHotkey();
        } else if (wf.builtinPreset && isZhConvertPresetId(wf.id)) {
            wf.hotkey = resolveZhConvertHotkey();
        }
    }
    return result;
}

bool ActionPipelineEngine::findWorkflowById(std::string_view id, WorkflowDefinition& outWorkflow) const {
    if (id.empty()) return false;
    const std::string targetId = canonicalPresetId(id);
    for (const auto& wf : listAllWorkflows()) {
        if (wf.id == targetId) {
            outWorkflow = wf;
            return true;
        }
    }
    return false;
}

bool ActionPipelineEngine::saveUserWorkflow(const WorkflowDefinition& wfInput, std::string& outError) {
    WorkflowDefinition wf = wfInput;
    wf.id = trimWhitespace(wf.id);
    wf.name = trimWhitespace(wf.name);
    wf.hotkey = trimWhitespace(wf.hotkey);
    wf.mouseDragTrigger = normalizeMouseDragTrigger(wf.mouseDragTrigger);
    if (wf.id.empty()) {
        outError = "workflow_id_empty";
        return false;
    }
    if (wf.name.empty()) {
        outError = "workflow_name_empty";
        return false;
    }
    if (wf.id.rfind("workflow.", 0) != 0 && wf.id.rfind("preset.", 0) != 0) {
        wf.id = "workflow." + wf.id;
    }

    auto& cfg = ConfigManager::instance();
    if (wf.id.rfind("preset.", 0) == 0) {
        const std::string canonicalId = canonicalPresetId(wf.id);
        bool presetExists = false;
        for (const auto& preset : getBuiltinPresets()) {
            if (preset.id == canonicalId) {
                presetExists = true;
                break;
            }
        }
        if (!presetExists) {
            outError = "workflow_not_found";
            return false;
        }
        nlohmann::json ov{
            {"enabled", wf.enabled},
            {"hotkey", wf.hotkey},
            {"mouseDragTrigger", wf.mouseDragTrigger},
        };
        cfg.set(presetOverridePointer(canonicalId), ov);
        if (isTranslateInPlacePresetId(canonicalId)) {
            cfg.set(kTranslateInPlaceHotkeyPath, wf.hotkey);
        } else if (isZhConvertPresetId(canonicalId)) {
            cfg.set(kZhConvertHotkeyPath, wf.hotkey);
        }
        // 清理遗留写入 /workflows/items 的同 ID 预设条目，收敛至单一覆盖节点
        auto stored = cfg.get<nlohmann::json>("/workflows/items", nlohmann::json::array());
        if (stored.is_array()) {
            nlohmann::json cleaned = nlohmann::json::array();
            bool removedLegacy = false;
            for (const auto& item : stored) {
                if (item.is_object() && canonicalPresetId(item.value("id", "")) == canonicalId) {
                    removedLegacy = true;
                    continue;
                }
                cleaned.push_back(item);
            }
            if (removedLegacy) {
                cfg.set("/workflows/items", cleaned);
            }
        }
        notifyWorkflowsChanged();
        return true;
    }

    wf.builtinPreset = false;
    auto stored = cfg.get<nlohmann::json>("/workflows/items", nlohmann::json::array());
    if (!stored.is_array()) {
        stored = nlohmann::json::array();
    }
    nlohmann::json rebuilt = nlohmann::json::array();
    bool updated = false;
    for (const auto& item : stored) {
        if (item.is_object() && item.value("id", "") == wf.id) {
            if (!updated) {
                rebuilt.push_back(workflowToJson(wf));
                updated = true;
            }
            continue;
        }
        rebuilt.push_back(item);
    }
    if (!updated) {
        rebuilt.push_back(workflowToJson(wf));
    }
    cfg.set("/workflows/items", rebuilt);
    notifyWorkflowsChanged();
    return true;
}

bool ActionPipelineEngine::deleteUserWorkflow(std::string_view id) {
    if (id.empty() || id.rfind("preset.", 0) == 0) {
        return false;
    }
    auto stored = ConfigManager::instance().get<nlohmann::json>("/workflows/items", nlohmann::json::array());
    if (!stored.is_array()) return false;

    nlohmann::json filtered = nlohmann::json::array();
    bool removed = false;
    for (const auto& item : stored) {
        if (item.is_object() && item.value("id", "") == id) {
            removed = true;
            continue;
        }
        filtered.push_back(item);
    }
    if (!removed) return false;
    ConfigManager::instance().set("/workflows/items", filtered);
    notifyWorkflowsChanged();
    return true;
}

bool ActionPipelineEngine::setWorkflowHotkey(
    std::string_view workflowId,
    const std::string& hotkey,
    std::string& outError) {
    const std::string trimmedId = trimWhitespace(workflowId);
    if (trimmedId.empty()) {
        outError = "workflow_id_empty";
        return false;
    }
    const std::string canonicalId = canonicalPresetId(trimmedId);
    WorkflowDefinition wf;
    if (!findWorkflowById(canonicalId, wf)) {
        outError = "workflow_not_found";
        return false;
    }

    const std::string trimmedHotkey = trimWhitespace(hotkey);
    auto& cfg = ConfigManager::instance();
    if (wf.builtinPreset) {
        nlohmann::json ov{
            {"enabled", wf.enabled},
            {"hotkey", trimmedHotkey},
            {"mouseDragTrigger", normalizeMouseDragTrigger(wf.mouseDragTrigger)},
        };
        cfg.set(presetOverridePointer(wf.id), ov);
        if (isTranslateInPlacePresetId(wf.id)) {
            cfg.set(kTranslateInPlaceHotkeyPath, trimmedHotkey);
        } else if (isZhConvertPresetId(wf.id)) {
            cfg.set(kZhConvertHotkeyPath, trimmedHotkey);
        }
        notifyWorkflowsChanged();
        return true;
    }

    auto stored = cfg.get<nlohmann::json>("/workflows/items", nlohmann::json::array());
    if (!stored.is_array()) {
        outError = "workflow_not_found";
        return false;
    }
    bool updated = false;
    for (auto& item : stored) {
        if (item.is_object() && item.value("id", "") == wf.id) {
            item["hotkey"] = trimmedHotkey;
            updated = true;
            break;
        }
    }
    if (!updated) {
        outError = "workflow_not_found";
        return false;
    }
    cfg.set("/workflows/items", stored);
    notifyWorkflowsChanged();
    return true;
}

nlohmann::json ActionPipelineEngine::getCapabilitiesJson() const {
    auto stepMeta = [](const char* id, const char* category, const char* inputType, const char* outputType,
                       bool requiresParam = false, std::initializer_list<const char*> params = {}) -> nlohmann::json {
        nlohmann::json j{
            {"id", id},
            {"category", category},
            {"inputType", inputType},
            {"outputType", outputType},
            {"requiresParam", requiresParam},
        };
        if (params.size() > 0) {
            nlohmann::json pArr = nlohmann::json::array();
            for (const char* p : params) pArr.push_back(p);
            j["params"] = std::move(pArr);
        }
        return j;
    };

    nlohmann::json steps = nlohmann::json::array({
        // 文本清洗与开发转换
        stepMeta("trim_text", "text", "text", "text"),
        stepMeta("clean_newlines", "text", "text", "text"),
        stepMeta("normalize_spaces", "text", "text", "text"),
        stepMeta("normalize_punctuation", "text", "text", "text"),
        stepMeta("strip_markdown", "text", "text", "text"),
        stepMeta("dedupe_lines", "text", "text", "text"),
        stepMeta("sort_lines", "text", "text", "text"),
        stepMeta("to_uppercase", "text", "text", "text"),
        stepMeta("to_lowercase", "text", "text", "text"),
        stepMeta("to_camel_case", "text", "text", "text"),
        stepMeta("to_snake_case", "text", "text", "text"),
        stepMeta("to_pascal_case", "text", "text", "text"),
        stepMeta("to_kebab_case", "text", "text", "text"),
        stepMeta("to_constant_case", "text", "text", "text"),
        stepMeta("json_format", "text", "text", "text"),
        stepMeta("json_minify", "text", "text", "text"),
        stepMeta("timestamp_convert", "text", "text", "text"),
        stepMeta("word_count", "text", "text", "text"),
        stepMeta("url_encode", "text", "text", "text"),
        stepMeta("url_decode", "text", "text", "text"),
        stepMeta("base64_encode", "text", "text", "text"),
        stepMeta("base64_decode", "text", "text", "text"),
        stepMeta("extract_urls", "text", "text", "text"),
        stepMeta("regex_replace", "text", "text", "text", true, {"stepPattern", "stepReplacement"}),
        stepMeta("wrap_template", "text", "text", "text", true, {"stepReplacement"}),
        stepMeta("zh_convert", "text", "text", "text"),
        stepMeta("zh_to_traditional", "text", "text", "text"),
        stepMeta("zh_to_simplified", "text", "text", "text"),
        stepMeta("translate", "text", "text", "text"),
        // 文件步骤
        stepMeta("file_extract_paths", "file", "files", "text"),
        stepMeta("file_extract_names", "file", "files", "text"),
        stepMeta("file_sha256", "file", "files", "text"),
        stepMeta("file_md5", "file", "files", "text"),
        // 视觉/图像步骤（路由至 RegionWorkflowBridge）
        stepMeta("ocr_extract", "image", "image", "text"),
        stepMeta("ocr_vlm", "image", "image", "text"),
        stepMeta("image_translate", "image", "image", "image"),
        stepMeta("qr_decode", "image", "image", "text"),
        stepMeta("image_copy", "image", "image", "image"),
        stepMeta("image_save", "image", "image", "image"),
        // 脚本扩展步骤
        stepMeta("lua_inline", "script", "text", "text", true, {"luaScript"}),
        stepMeta("external_script", "script", "text", "text", true, {"externalScript"}),
    });

    nlohmann::json inputs = nlohmann::json::array({
        nlohmann::json{{"id", "selected_text"}, {"outputType", "text"}},
        nlohmann::json{{"id", "selected_files"}, {"outputType", "files"}},
        nlohmann::json{{"id", "clipboard"}, {"outputType", "any"}},
        nlohmann::json{{"id", "region_capture"}, {"outputType", "image"}},
        nlohmann::json{{"id", "smart_auto"}, {"outputType", "any"}},
    });

    nlohmann::json outputs = nlohmann::json::array({
        nlohmann::json{{"id", "copy_clipboard"}, {"accepts", {"text", "image"}}},
        nlohmann::json{{"id", "replace_inplace"}, {"accepts", {"text"}}},
        nlohmann::json{{"id", "popup_translate"}, {"accepts", {"text", "image"}}},
        nlohmann::json{{"id", "open_translator"}, {"accepts", {"text"}}},
        nlohmann::json{{"id", "pin_clipboard"}, {"accepts", {"text", "image", "files"}}},
        nlohmann::json{{"id", "send_to_todo"}, {"accepts", {"text", "files"}}},
        nlohmann::json{{"id", "web_search"}, {"accepts", {"text"}}},
        nlohmann::json{{"id", "save_file"}, {"accepts", {"text", "image"}}},
        nlohmann::json{{"id", "toast"}, {"accepts", {"text"}}},
        nlohmann::json{{"id", "silent"}, {"accepts", {"text", "image", "files"}}},
    });

    return nlohmann::json{
        {"inputs", std::move(inputs)},
        {"steps", std::move(steps)},
        {"outputs", std::move(outputs)},
        {"mouseDragTriggers", {"", "alt+right", "ctrl+right", "shift+right", "ctrl+alt+left", "x1", "x2"}},
    };
}

nlohmann::json ActionPipelineEngine::buildCatalogJson() const {
    nlohmann::json items = nlohmann::json::array();
    for (const auto& wf : listAllWorkflows()) {
        items.push_back(workflowToJson(wf));
    }
    nlohmann::json interpreters = nlohmann::json::array();
    for (const auto& interp : detectInstalledInterpreters()) {
        interpreters.push_back(nlohmann::json{
            {"id", interp.id},
            {"label", interp.label},
            {"path", interp.path},
            {"available", interp.available},
        });
    }
    return nlohmann::json{
        {"items", std::move(items)},
        {"inputs", {"selected_text", "selected_files", "clipboard", "region_capture", "smart_auto"}},
        {"steps", {"trim_text", "clean_newlines", "normalize_spaces", "normalize_punctuation",
                   "strip_markdown", "dedupe_lines", "sort_lines",
                   "to_uppercase", "to_lowercase", "to_camel_case", "to_snake_case",
                   "to_pascal_case", "to_kebab_case", "to_constant_case",
                   "json_format", "json_minify", "timestamp_convert", "word_count",
                   "url_encode", "url_decode", "base64_encode", "base64_decode", "extract_urls",
                   "regex_replace", "wrap_template",
                   "zh_convert", "zh_to_traditional", "zh_to_simplified", "translate",
                   "file_extract_paths", "file_extract_names", "file_sha256", "file_md5",
                   "ocr", "ocr_extract", "ocr_vlm", "image_translate", "qr_decode",
                   "image_copy", "image_save",
                   "lua_inline", "external_script"}},
        {"outputs", {"replace_inplace", "popup_translate", "open_translator", "copy_clipboard",
                     "web_search", "pin_clipboard", "send_to_todo", "save_file", "toast", "silent"}},
        {"mouseDragTriggers", {"", "alt+right", "ctrl+right", "shift+right", "ctrl+alt+left", "x1", "x2"}},
        {"capabilities", getCapabilitiesJson()},
        {"detectedInterpreters", std::move(interpreters)},
    };
}

bool ActionPipelineEngine::isAppAllowedForWorkflow(
    const WorkflowDefinition& wf,
    std::string_view foregroundProcess) noexcept {
    const std::string normFg = normalizeExeName(foregroundProcess);
    if (!wf.appBlacklist.empty() && !normFg.empty()) {
        for (const auto& blocked : wf.appBlacklist) {
            if (normalizeExeName(blocked) == normFg) {
                return false;
            }
        }
    }
    if (!wf.appWhitelist.empty()) {
        if (normFg.empty()) return false;
        for (const auto& allowed : wf.appWhitelist) {
            if (normalizeExeName(allowed) == normFg) {
                return true;
            }
        }
        return false;
    }
    return true;
}

TextTransformResult ActionPipelineEngine::runTextSteps(
    const WorkflowDefinition& wf,
    const std::string& initialInput) const {
    std::string current = initialInput;
    std::string lastProvider;

    for (const auto& stepName : wf.steps) {
        if (stepName.rfind("lua:", 0) == 0) {
            const std::string scriptName = stepName.substr(4);
            try {
                auto& lua = LuaEngine::instance();
                if (!lua.ensureInitialized()) {
                    return {false, {}, "lua_not_initialized", lastProvider};
                }
                std::string escaped;
                escaped.reserve(current.size() + 16);
                for (char ch : current) {
                    if (ch == '\\' || ch == '"') {
                        escaped.push_back('\\');
                        escaped.push_back(ch);
                    } else if (ch == '\n') {
                        escaped += "\\n";
                    } else if (ch == '\r') {
                        escaped += "\\r";
                    } else {
                        escaped.push_back(ch);
                    }
                }
                const std::string wrapper = "__t3k_input = \"" + escaped + "\"; if type(" + scriptName + ") == 'function' then " + scriptName + "(__t3k_input) end";
                if (!lua.executeScript(wrapper)) {
                    return {false, {}, "lua_script_failed", lastProvider};
                }
            } catch (const std::exception& ex) {
                return {false, {}, ex.what(), lastProvider};
            }
            continue;
        }

        TextStepFn fn;
        {
            std::lock_guard<std::mutex> lock(m_mutex);
            auto it = m_steps.find(stepName);
            if (it != m_steps.end()) {
                fn = it->second;
            }
        }
        if (!fn) {
            return {false, {}, "unknown_step:" + stepName, lastProvider};
        }
        TextTransformResult stepRes = fn(current, wf);
        if (!stepRes.success) {
            return stepRes;
        }
        current = std::move(stepRes.output);
        if (!stepRes.providerUsed.empty()) {
            lastProvider = std::move(stepRes.providerUsed);
        }
    }
    return {true, std::move(current), {}, std::move(lastProvider)};
}

TextTransformResult ActionPipelineEngine::runTextPipeline(
    const WorkflowDefinition& wf,
    const std::string& initialInput) const {
    return runTextSteps(wf, initialInput);
}

bool ActionPipelineEngine::dispatchWorkflow(
    std::string_view workflowId,
    const DetectedContextSnapshot& ctx) const {
    WorkflowDefinition wf;
    if (!findWorkflowById(workflowId, wf)) {
        LOG_WARN("ActionPipelineEngine: workflow not found: {}", std::string(workflowId));
        return false;
    }
    if (!wf.enabled) {
        LOG_INFO("ActionPipelineEngine: workflow disabled: {}", wf.id);
        return false;
    }
    if (!isAppAllowedForWorkflow(wf, ctx.foregroundProcess)) {
        LOG_INFO("ActionPipelineEngine: workflow '{}' skipped for process '{}'", wf.id, ctx.foregroundProcess);
        return false;
    }

    WorkflowDispatchSink sink;
    {
        std::lock_guard<std::mutex> lock(m_mutex);
        sink = m_dispatchSink;
    }
    if (!sink) {
        LOG_WARN("ActionPipelineEngine: dispatch sink not registered");
        return false;
    }
    const bool dispatched = sink(wf, ctx);
    if (dispatched) {
        StatsManager::instance().recordFeatureUsage("use_wf");
    }
    return dispatched;
}

ActionContextKind ActionPipelineEngine::classifyContext(const DetectedContextSnapshot& ctx) noexcept {
    if (!ctx.selectedFiles.empty()) {
        return ActionContextKind::SelectedFiles;
    }
    const std::string trimmedSel = trimWhitespace(ctx.selectedText);
    if (!trimmedSel.empty()) {
        if (looksLikeUrl(trimmedSel)) {
            return ActionContextKind::UrlText;
        }
        if (looksLikeCodeOrJson(trimmedSel)) {
            return ActionContextKind::CodeOrJsonText;
        }
        return ActionContextKind::SelectedText;
    }
    if (ctx.hasClipboardImage) {
        return ActionContextKind::ClipboardImage;
    }
    return ActionContextKind::General;
}

std::vector<RecommendedActionChip> ActionPipelineEngine::buildRecommendedActions(
    const DetectedContextSnapshot& ctx,
    bool isChineseUi,
    std::string_view filterQuery) const {
    const ActionContextKind kind = classifyContext(ctx);
    std::vector<RecommendedActionChip> actions;
    actions.reserve(24);

    auto add = [&](std::string id, std::string zhLabel, std::string enLabel,
                   std::string zhSub, std::string enSub,
                   std::string icon, std::string cat, int prio) {
        actions.push_back(RecommendedActionChip{
            std::move(id),
            isChineseUi ? std::move(zhLabel) : std::move(enLabel),
            isChineseUi ? std::move(zhSub) : std::move(enSub),
            std::move(icon),
            std::move(cat),
            prio,
        });
    };

    switch (kind) {
        case ActionContextKind::SelectedText:
        case ActionContextKind::UrlText:
        case ActionContextKind::CodeOrJsonText: {
            if (kind == ActionContextKind::UrlText) {
                add("builtin.open_url", "打开网页链接", "Open URL", "浏览器直达当前网址", "Launch link in browser", "external-link", "context", 120);
            }
            add("preset.translate_replace", "无弹窗原位翻译替换", "Translate & Replace In-Place",
                ctx.isEditableFocus ? "5 护栏静默替换当前选字" : "只读区域自动降级轻量浮窗",
                ctx.isEditableFocus ? "Silent 5-guard in-place replacement" : "Auto-fallback to popup on read-only",
                "languages", "context", 110);
            // 划词即译：在光标附近弹出译文卡片（支持语种互译、朗读查词、生词本与展开多引擎对照独立窗口）
            add("builtin.quick_translate", "划词翻译浮窗", "Quick Translate Popup",
                "光标旁即时译文、朗读查词与展开多引擎对照",
                "Instant popup with TTS, dictionary & multi-engine view",
                "sparkles", "context", 105);
            if (text::ChineseScriptConverter::containsHanCharacters(WinUtils::utf8ToWstring(ctx.selectedText))) {
                add("preset.zh_convert_replace", "离线简繁互转替换", "Convert Simplified / Traditional",
                    ctx.isEditableFocus ? "OpenCC 离线词库静默原位简繁转换" : "OpenCC 离线词库预览简繁转换结果",
                    ctx.isEditableFocus ? "Offline OpenCC in-place script conversion" : "Offline OpenCC script conversion preview",
                    "languages", "context", 103);
            }
            add("preset.clean_copy", "去除换行净化复制", "Clean Newlines & Copy", "合并 PDF/网页折行后复制", "Join hard wraps and copy", "clipboard-list", "context", 98);
            add("builtin.web_search", "网页搜索选中词", "Web Search Selection", "使用默认搜索引擎直达", "Search selected text on web", "search", "context", 94);
            add("preset.send_to_todo", "选中文本转待办", "Send Selection to To Do", "立即加入今日待办清单", "Add to My Day tasks", "check-square", "context", 90);
            if (kind == ActionContextKind::CodeOrJsonText) {
                add("builtin.base64_encode", "Base64 编码复制", "Base64 Encode", "编码选中文本并写入剪贴板", "Encode selection to Base64", "code", "context", 86);
                add("builtin.url_encode", "URL 百分号编码", "URL Encode", "RFC 3986 安全编码复制", "Percent-encode selection", "link", "context", 84);
            }
            break;
        }
        case ActionContextKind::SelectedFiles: {
            const bool firstIsImage = !ctx.selectedFiles.empty() && isImageExtension(ctx.selectedFiles[0]);
            add("builtin.quicklook", "空格快速预览", "QuickLook Preview", "独立零连坐原生预览窗口", "Open in isolated QuickLook sandbox", "eye", "context", 120);
            if (firstIsImage) {
                add("builtin.pin_image_file", "悬浮贴图置顶", "Pin Image On Top", "把选中图片直接贴在桌面", "Pin selected image on screen", "pin", "context", 112);
                add("builtin.picasa_viewer", "极速看图打开", "Open in Picasa Viewer", "纯 Rust GPU 极速看图", "View with native GPU image viewer", "image", "context", 108);
            }
            add("builtin.file_locksmith", "查看文件占用", "File Locksmith", "探测锁定进程并安全解除", "Inspect processes locking this file", "lock-open", "context", 102);
            add("builtin.copy_file_paths", "复制完整路径", "Copy Full Path", "写入纯文本路径到剪贴板", "Copy absolute paths to clipboard", "copy", "context", 96);
            add("preset.send_to_todo", "关联文件建待办", "Create Task with File", "带路径附件加入今日待办", "Add task linked to selected file", "check-square", "context", 92);
            break;
        }
        case ActionContextKind::ClipboardImage: {
            add("builtin.paste_as_pin", "剪贴板图片贴图", "Pin Clipboard Image", "将截图悬浮置顶于屏幕", "Pin clipboard image on screen", "pin", "context", 120);
            add("preset.capture_ocr_copy", "框选离线 OCR 识字", "Region OCR", "高精度提取屏幕文字", "Extract text from screen", "scan-text", "context", 102);
            add("preset.capture_translate", "框选原位译图", "Region Translate", "截屏并自动覆盖双语译文", "Capture and translate in-place", "languages", "context", 98);
            break;
        }
        case ActionContextKind::General:
        default: {
            add("builtin.screenshot", "智能屏幕截图", "Smart Screenshot", "标注、贴图、锤子长截图与录屏", "Capture, annotate, scroll or pin", "camera", "tools", 110);
            add("preset.capture_ocr_copy", "一步框选 OCR 识字", "One-Step Region OCR", "框选即识别并自动复制", "Select region and copy text", "scan-text", "tools", 105);
            add("preset.capture_translate", "一步框选原位译图", "One-Step Region Translate", "框选即识别并翻译覆写", "Select region and translate", "languages", "tools", 100);
            add("builtin.toggle_search", "全局极速秒搜", "Instant Global Search", "全盘文件、应用与快捷计算", "Files, apps, calculator & folders", "search", "tools", 96);
            add("builtin.clipboard_history", "历史剪贴板", "Clipboard History", "极速检索最近 5000 条记录", "Search recent 5000 clips", "clipboard-list", "tools", 92);
            add("builtin.open_todo", "待办清单 To Do", "Open To Do", "纯 Rust 极速独立任务中心", "Manage My Day & planned tasks", "check-square", "tools", 88);
            add("builtin.window_quick_switch", "窗口极速切换器", "Window Quick Switch", "跨桌面直达任意活跃窗口", "Jump across open windows", "layers", "tools", 84);
            break;
        }
    }

    // 追加用户自定义启用且通过应用白黑名单的工作流
    for (const auto& wf : listAllWorkflows()) {
        if (!wf.enabled || wf.builtinPreset) continue;
        if (!isAppAllowedForWorkflow(wf, ctx.foregroundProcess)) continue;
        actions.push_back(RecommendedActionChip{
            wf.id,
            wf.name,
            wf.description.empty() ? (isChineseUi ? "自定义多模态动作流" : "Custom Action Flow") : wf.description,
            wf.icon.empty() ? "zap" : wf.icon,
            "workflow",
            75,
        });
    }

    // 追加常用兜底工具（便于超级面板搜索框随时检索执行）
    if (kind != ActionContextKind::General) {
        add("builtin.screenshot", "屏幕截图", "Screenshot", "快速截屏与标注", "Capture screen region", "camera", "tools", 60);
        add("builtin.toggle_search", "全局秒搜", "Global Search", "极速搜索文件与应用", "Search files and apps", "search", "tools", 56);
        add("builtin.clipboard_history", "历史剪贴板", "Clipboard History", "打开原生剪贴板面板", "Open clipboard panel", "clipboard-list", "tools", 52);
        add("builtin.open_todo", "待办清单 To Do", "Open To Do", "打开独立任务中心", "Open native To Do app", "check-square", "tools", 50);
    }

    // 过滤查询与按优先级排序
    std::vector<RecommendedActionChip> filtered;
    const std::string q = trimWhitespace(filterQuery);
    for (auto& item : actions) {
        if (q.empty() ||
            containsCaseInsensitive(item.label, q) ||
            containsCaseInsensitive(item.subtitle, q) ||
            containsCaseInsensitive(item.actionId, q)) {
            filtered.push_back(std::move(item));
        }
    }
    std::stable_sort(filtered.begin(), filtered.end(), [](const auto& a, const auto& b) {
        return a.priority > b.priority;
    });
    return filtered;
}

nlohmann::json ActionPipelineEngine::buildSuperPanelPayload(
    const DetectedContextSnapshot& ctx,
    bool isChineseUi,
    std::string_view filterQuery) const {
    const ActionContextKind kind = classifyContext(ctx);
    std::string kindStr = "general";
    std::string badgeText = isChineseUi ? "快捷工具" : "Quick Tools";
    std::string previewLine = ctx.foregroundTitle;

    switch (kind) {
        case ActionContextKind::SelectedText: {
            kindStr = "selected_text";
            badgeText = isChineseUi ? "已选中文本" : "Selected Text";
            previewLine = trimWhitespace(ctx.selectedText);
            break;
        }
        case ActionContextKind::UrlText: {
            kindStr = "url_text";
            badgeText = isChineseUi ? "已识别网址" : "Detected URL";
            previewLine = trimWhitespace(ctx.selectedText);
            break;
        }
        case ActionContextKind::CodeOrJsonText: {
            kindStr = "code_text";
            badgeText = isChineseUi ? "代码 / JSON 片段" : "Code / JSON";
            previewLine = trimWhitespace(ctx.selectedText);
            break;
        }
        case ActionContextKind::SelectedFiles: {
            kindStr = "selected_files";
            badgeText = isChineseUi
                ? ("已选 " + std::to_string(ctx.selectedFiles.size()) + " 个文件")
                : (std::to_string(ctx.selectedFiles.size()) + " file(s) selected");
            if (!ctx.selectedFiles.empty()) {
                std::error_code ec;
                const auto name = WinUtils::pathToUtf8(
                    std::filesystem::path(WinUtils::utf8ToWstring(ctx.selectedFiles[0])).filename());
                previewLine = name.empty() ? ctx.selectedFiles[0] : name;
            }
            break;
        }
        case ActionContextKind::ClipboardImage: {
            kindStr = "clipboard_image";
            badgeText = isChineseUi ? "剪贴板图片" : "Clipboard Image";
            previewLine = isChineseUi ? "可直接悬浮贴图或提取文字" : "Ready to pin or OCR";
            break;
        }
        case ActionContextKind::General:
        default:
            break;
    }

    if (previewLine.size() > 120) {
        size_t cut = 117;
        while (cut > 0 && (static_cast<unsigned char>(previewLine[cut]) & 0xC0) == 0x80) {
            --cut;
        }
        previewLine.resize(cut);
        previewLine += "...";
    }

    const auto chips = buildRecommendedActions(ctx, isChineseUi, filterQuery);
    nlohmann::json actionsJson = nlohmann::json::array();
    for (const auto& c : chips) {
        actionsJson.push_back(nlohmann::json{
            {"id", c.actionId},
            {"label", c.label},
            {"subtitle", c.subtitle},
            {"icon", c.icon},
            {"category", c.category},
            {"priority", c.priority},
        });
    }

    return nlohmann::json{
        {"contextKind", kindStr},
        {"contextBadge", badgeText},
        {"contextPreview", previewLine},
        {"foregroundProcess", ctx.foregroundProcess},
        {"isEditable", ctx.isEditableFocus},
        {"cursorX", ctx.cursorX},
        {"cursorY", ctx.cursorY},
        {"actions", std::move(actionsJson)},
    };
}

// ── 纯静态文本变换原语 ───────────────────────────────────────────────────────

std::string ActionPipelineEngine::cleanPdfNewlines(std::string_view input) {
    std::string norm;
    norm.reserve(input.size());
    for (size_t i = 0; i < input.size(); ++i) {
        if (input[i] == '\r') {
            if (i + 1 < input.size() && input[i + 1] == '\n') ++i;
            norm.push_back('\n');
        } else {
            norm.push_back(input[i]);
        }
    }

    std::string out;
    out.reserve(norm.size());
    size_t i = 0;
    while (i < norm.size()) {
        if (norm[i] == '\n') {
            size_t nlCount = 0;
            while (i < norm.size() && norm[i] == '\n') {
                ++nlCount;
                ++i;
            }
            if (nlCount >= 2) {
                out += "\n\n";
            } else {
                // 单次硬折行：英文词间补空格，连字符断词合并，中文间直接连接
                if (!out.empty() && out.back() == '-') {
                    out.pop_back();
                } else if (!out.empty() && i < norm.size()) {
                    const unsigned char prev = static_cast<unsigned char>(out.back());
                    const unsigned char next = static_cast<unsigned char>(norm[i]);
                    if (prev < 0x80 && next < 0x80 && !std::isspace(prev) && !std::isspace(next)) {
                        out.push_back(' ');
                    }
                }
            }
        } else {
            out.push_back(norm[i]);
            ++i;
        }
    }
    return out;
}

std::string ActionPipelineEngine::normalizeSpaces(std::string_view input) {
    std::string out;
    out.reserve(input.size());
    bool prevSpace = false;
    for (char ch : input) {
        if (ch == ' ' || ch == '\t') {
            if (!prevSpace) {
                out.push_back(' ');
                prevSpace = true;
            }
        } else {
            out.push_back(ch);
            prevSpace = false;
        }
    }
    return out;
}

std::string ActionPipelineEngine::toCamelCase(std::string_view input) {
    return transformMultiLineIdentifierCase(input, IdentifierCaseStyle::Camel);
}

std::string ActionPipelineEngine::toSnakeCase(std::string_view input) {
    return transformMultiLineIdentifierCase(input, IdentifierCaseStyle::Snake);
}

std::string ActionPipelineEngine::toPascalCase(std::string_view input) {
    return transformMultiLineIdentifierCase(input, IdentifierCaseStyle::Pascal);
}

std::string ActionPipelineEngine::toKebabCase(std::string_view input) {
    return transformMultiLineIdentifierCase(input, IdentifierCaseStyle::Kebab);
}

std::string ActionPipelineEngine::toConstantCase(std::string_view input) {
    return transformMultiLineIdentifierCase(input, IdentifierCaseStyle::Constant);
}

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
    return !outDecoded.empty() || trimWhitespace(input).empty();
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
    const std::string low = toLowerAscii(text.substr(0, (std::min)(text.size(), size_t{10})));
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
    const auto lines = splitLinesNormalized(input);
    std::unordered_set<std::string> seen;
    seen.reserve(lines.size());
    std::vector<std::string> unique;
    unique.reserve(lines.size());
    for (const auto& line : lines) {
        if (seen.insert(line).second) {
            unique.push_back(line);
        }
    }
    return joinLinesWithLf(unique);
}

std::string ActionPipelineEngine::sortLines(std::string_view input) {
    auto lines = splitLinesNormalized(input);
    std::sort(lines.begin(), lines.end());
    return joinLinesWithLf(lines);
}

std::string ActionPipelineEngine::stripMarkdown(std::string_view input) {
    if (input.empty()) return {};
    const auto lines = splitLinesNormalized(stripHtmlTagsAndEntities(input));
    std::vector<std::string> cleaned;
    cleaned.reserve(lines.size());
    for (const auto& rawLine : lines) {
        const std::string trimmed = trimWhitespace(rawLine);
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
        const bool isEmpty = trimWhitespace(l).empty();
        if (!isEmpty) compact.push_back(std::move(l));
        else if (!prevEmpty) compact.emplace_back();
        prevEmpty = isEmpty;
    }
    while (!compact.empty() && compact.back().empty()) compact.pop_back();
    return trimWhitespace(joinLinesWithLf(compact));
}

bool ActionPipelineEngine::convertTimestampSmart(std::string_view input, std::string& outResult) {
    const std::string s = trimWhitespace(input);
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
        << ") | Lines: " << (input.empty() ? 0 : splitLinesNormalized(input).size()) << " | Bytes: " << input.size();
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
    return trimWhitespace(out);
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
