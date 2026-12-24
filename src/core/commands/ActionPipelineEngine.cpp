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
#include "core/utils/ThemeUtils.h"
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

std::vector<std::string> normalizeAppNameList(const std::vector<std::string>& rawList) {
    std::vector<std::string> out;
    out.reserve(rawList.size());
    std::unordered_set<std::string> seen;
    for (const auto& item : rawList) {
        const std::string norm = normalizeExeName(item);
        if (!norm.empty() && seen.insert(norm).second) {
            out.push_back(norm);
        }
    }
    return out;
}

std::vector<std::string> parseNormalizedAppListJson(const nlohmann::json& arr) {
    std::vector<std::string> raw;
    if (!arr.is_array()) return raw;
    raw.reserve(arr.size());
    for (const auto& item : arr) {
        if (item.is_string()) {
            raw.push_back(item.get<std::string>());
        }
    }
    return normalizeAppNameList(raw);
}

constexpr std::array<const char*, 16> kRecommendedMouseDragTriggers = {
    "",
    "alt+left",
    "alt+right",
    "ctrl+left",
    "ctrl+right",
    "shift+left",
    "shift+right",
    "ctrl+alt+left",
    "ctrl+alt+right",
    "alt+shift+left",
    "ctrl+shift+left",
    "ctrl+alt+shift+left",
    "middle",
    "alt+middle",
    "x1",
    "x2",
};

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

nlohmann::json buildPresetOverrideJson(const WorkflowDefinition& wf) {
    return nlohmann::json{
        {"enabled", wf.enabled},
        {"hotkey", trimWhitespace(wf.hotkey)},
        {"mouseDragTrigger", ActionPipelineEngine::normalizeMouseDragTrigger(wf.mouseDragTrigger)},
        {"category", ActionPipelineEngine::normalizeCategory(wf.category)},
        {"appBlacklist", normalizeAppNameList(wf.appBlacklist)},
    };
}

void clearDuplicateMouseDragTriggers(
    ConfigManager& cfg,
    std::string_view ownerCanonicalId,
    std::string_view normalizedTrigger) {
    if (normalizedTrigger.empty()) return;

    // 1. 清理 /workflows/items 中的重复直框绑定（覆盖所有其他用户动作流及历史遗留预设项）
    auto stored = cfg.get<nlohmann::json>("/workflows/items", nlohmann::json::array());
    if (stored.is_array()) {
        bool itemsMutated = false;
        for (auto& item : stored) {
            if (!item.is_object()) continue;
            const std::string itemId = canonicalPresetId(item.value("id", std::string{}));
            if (itemId.empty() || itemId == ownerCanonicalId) continue;
            const std::string itemTrig =
                ActionPipelineEngine::normalizeMouseDragTrigger(item.value("mouseDragTrigger", std::string{}));
            if (itemTrig == normalizedTrigger) {
                item["mouseDragTrigger"] = "";
                itemsMutated = true;
                LOG_INFO("ActionPipelineEngine: cleared duplicate mouseDragTrigger '{}' from workflow '{}' in favor of '{}'",
                         std::string(normalizedTrigger), itemId, std::string(ownerCanonicalId));
            }
        }
        if (itemsMutated) {
            cfg.set("/workflows/items", stored);
        }
    }

    // 2. 清理 /workflows/presetOverrides 中的重复直框绑定（保留其他预设的 enabled/hotkey/category/appBlacklist）
    auto overrides = cfg.get<nlohmann::json>("/workflows/presetOverrides", nlohmann::json::object());
    if (overrides.is_object()) {
        std::vector<std::string> keysToClear;
        for (auto it = overrides.begin(); it != overrides.end(); ++it) {
            if (!it.value().is_object()) continue;
            const std::string keyCanon = canonicalPresetId(it.key());
            if (keyCanon == ownerCanonicalId) continue;
            const std::string ovTrig =
                ActionPipelineEngine::normalizeMouseDragTrigger(it.value().value("mouseDragTrigger", std::string{}));
            if (ovTrig == normalizedTrigger) {
                keysToClear.push_back(it.key());
            }
        }
        for (const auto& key : keysToClear) {
            nlohmann::json ov = overrides[key];
            ov["mouseDragTrigger"] = "";
            cfg.set(presetOverridePointer(key), ov);
            LOG_INFO("ActionPipelineEngine: cleared duplicate mouseDragTrigger '{}' from preset '{}' in favor of '{}'",
                     std::string(normalizedTrigger), canonicalPresetId(key), std::string(ownerCanonicalId));
        }
    }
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

constexpr const char* kSuperPanelHiddenBuiltinsPath = "/superPanel/hiddenBuiltinIds";

struct SuperPanelBuiltinCatalogEntry {
    const char* id;
    const char* actionId;
    const char* group;
    const char* icon;
    const char* zhTitle;
    const char* enTitle;
    const char* zhDesc;
    const char* enDesc;
    const char* triggerScene;
    const char* triggerHintZh;
    const char* triggerHintEn;
};

// 单一事实源：仅保留 16 项纯粹的 builtin.* 原子超级面板内置项；
// 原先重复的 6 项 preset.* 动作统一交由动作流清单 enabled 开关唯一控制。
constexpr std::array<SuperPanelBuiltinCatalogEntry, 16> kSuperPanelBuiltinCatalog = {{
    {"sp.tool.screenshot", "builtin.screenshot", "tools", "camera",
     "智能屏幕截图", "Smart Screenshot",
     "标注、贴图、锤子长截图与录屏", "Capture, annotate, scroll or pin",
     "always", "快捷工具", "Always"},
    {"sp.tool.search", "builtin.toggle_search", "tools", "search",
     "全局极速秒搜", "Instant Global Search",
     "全盘文件、应用与快捷计算", "Files, apps, calculator & folders",
     "always", "快捷工具", "Always"},
    {"sp.tool.clipboard", "builtin.clipboard_history", "tools", "clipboard-list",
     "历史剪贴板", "Clipboard History",
     "极速检索最近 5000 条记录", "Search recent 5000 clips",
     "always", "快捷工具", "Always"},
    {"sp.tool.todo", "builtin.open_todo", "tools", "check-square",
     "待办清单 To Do", "Open To Do",
     "纯 Rust 极速独立任务中心", "Manage My Day & planned tasks",
     "always", "快捷工具", "Always"},
    {"sp.tool.window_switch", "builtin.window_quick_switch", "tools", "layers",
     "窗口极速切换器", "Window Quick Switch",
     "跨桌面直达任意活跃窗口", "Jump across open windows",
     "always", "快捷工具", "Always"},
    {"sp.ctx.open_url", "builtin.open_url", "context", "external-link",
     "打开网页链接", "Open URL",
     "浏览器直达当前网址", "Launch link in browser",
     "url_text", "已识别网址", "Selected URL"},
    {"sp.ctx.quick_translate", "builtin.quick_translate", "context", "sparkles",
     "划词翻译浮窗", "Quick Translate Popup",
     "光标旁即时译文、朗读查词与展开多引擎对照", "Instant popup with TTS, dictionary & multi-engine view",
     "selected_text", "选中文本", "Selected Text"},
    {"sp.ctx.web_search", "builtin.web_search", "context", "search",
     "网页搜索选中词", "Web Search Selection",
     "使用默认搜索引擎直达", "Search selected text on web",
     "selected_text", "选中文本", "Selected Text"},
    {"sp.ctx.base64_encode", "builtin.base64_encode", "context", "code",
     "Base64 编码复制", "Base64 Encode",
     "编码选中文本并写入剪贴板", "Encode selection to Base64",
     "selected_text", "选中文本", "Selected Text"},
    {"sp.ctx.url_encode", "builtin.url_encode", "context", "link",
     "URL 百分号编码", "URL Encode",
     "RFC 3986 安全编码复制", "Percent-encode selection",
     "selected_text", "选中文本", "Selected Text"},
    {"sp.ctx.quicklook", "builtin.quicklook", "context", "eye",
     "空格快速预览", "QuickLook Preview",
     "独立零连坐原生预览窗口", "Open in isolated QuickLook sandbox",
     "selected_files", "选中文件", "Selected Files"},
    {"sp.ctx.pin_image_file", "builtin.pin_image_file", "context", "pin",
     "悬浮贴图置顶", "Pin Image On Top",
     "把选中图片直接贴在桌面", "Pin selected image on screen",
     "selected_image", "图片", "Selected Image"},
    {"sp.ctx.picasa_viewer", "builtin.picasa_viewer", "context", "image",
     "极速看图打开", "Open in Picasa Viewer",
     "纯 Rust GPU 极速看图", "View with native GPU image viewer",
     "selected_image", "图片", "Selected Image"},
    {"sp.ctx.file_locksmith", "builtin.file_locksmith", "context", "lock-open",
     "查看文件占用", "File Locksmith",
     "探测锁定进程并安全解除", "Inspect processes locking this file",
     "selected_files", "选中文件", "Selected Files"},
    {"sp.ctx.copy_file_paths", "builtin.copy_file_paths", "context", "copy",
     "复制完整路径", "Copy Full Path",
     "写入纯文本路径到剪贴板", "Copy absolute paths to clipboard",
     "selected_files", "选中文件", "Selected Files"},
    {"sp.ctx.paste_as_pin", "builtin.paste_as_pin", "context", "pin",
     "剪贴板图片贴图", "Pin Clipboard Image",
     "将截图悬浮置顶于屏幕", "Pin clipboard image on screen",
     "clipboard_image", "剪贴板图片", "Clipboard Image"},
}};

struct LegacySuperPanelPresetAlias {
    const char* deprecatedSpId;
    const char* presetActionId;
};

// 仅用于向后兼容历史上已持久化的执行动作 ID 映射，严禁纳入内置目录或 hiddenBuiltinIds
constexpr std::array<LegacySuperPanelPresetAlias, 6> kLegacySuperPanelPresetAliases = {{
    {"sp.tool.capture_ocr", "preset.capture_ocr_copy"},
    {"sp.tool.capture_translate", "preset.capture_translate"},
    {"sp.ctx.translate_replace", "preset.translate_replace"},
    {"sp.ctx.zh_convert", "preset.zh_convert_replace"},
    {"sp.ctx.clean_copy", "preset.clean_copy"},
    {"sp.ctx.to_todo", "preset.send_to_todo"},
}};

std::string canonicalizeSuperPanelBuiltinId(std::string_view rawId) {
    const std::string trimmed = trimWhitespace(rawId);
    if (trimmed.empty()) return {};
    // 自动忽略历史已退役的 6 个 preset 重复 sp.* ID，防止旧配置污染新表
    for (const auto& legacy : kLegacySuperPanelPresetAliases) {
        if (trimmed == legacy.deprecatedSpId || trimmed == legacy.presetActionId) {
            return {};
        }
    }
    for (const auto& entry : kSuperPanelBuiltinCatalog) {
        if (trimmed == entry.id || trimmed == entry.actionId) {
            return entry.id;
        }
    }
    return {};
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
        ExternalScriptSpec spec = wf.externalScript;
        const std::string topInterpPath = trimWhitespace(wf.externalInterpreterPath);
        if (!topInterpPath.empty()) {
            spec.externalInterpreterPath = topInterpPath;
            if (trimWhitespace(spec.interpreterPath).empty()) {
                spec.interpreterPath = topInterpPath;
            }
        }
        const auto runRes = runExternalScriptWithPipe(spec, input, envVars);
        TextTransformResult out;
        out.success = runRes.success;
        out.output = runRes.success ? runRes.stdoutUtf8 : std::string{};
        out.error = runRes.success ? std::string{} : runRes.error;
        out.providerUsed = runRes.interpreterUsed;
        out.stderrOutput = runRes.stderrUtf8;
        out.exitCode = static_cast<int>(runRes.exitCode);
        out.elapsedMs = runRes.elapsedMs;
        out.failedStep = runRes.success ? std::string{} : std::string{"external_script"};
        return out;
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
        const std::string uiLang = ConfigManager::instance().get<std::string>("/general/language", "auto");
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
            return {true, parsed.dump(indent, ' ', false, nlohmann::json::error_handler_t::replace), {}, {}};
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
    const std::string trimmedAll = trimWhitespace(raw);
    if (trimmedAll.empty()) {
        return {};
    }
    const std::string lowerAll = toLowerAscii(trimmedAll);
    if (lowerAll == "none" || lowerAll == "off") {
        return {};
    }

    bool hasCtrl = false;
    bool hasAlt = false;
    bool hasShift = false;
    std::string button;

    size_t pos = 0;
    while (true) {
        const size_t plus = lowerAll.find('+', pos);
        const std::string_view part = (plus == std::string::npos)
            ? std::string_view(lowerAll).substr(pos)
            : std::string_view(lowerAll).substr(pos, plus - pos);
        const std::string tok = trimWhitespace(part);
        if (tok.empty()) {
            return {};
        }

        if (tok == "ctrl" || tok == "control") {
            hasCtrl = true;
        } else if (tok == "alt" || tok == "menu") {
            hasAlt = true;
        } else if (tok == "shift") {
            hasShift = true;
        } else if (tok == "left" || tok == "lbutton" || tok == "mouse1") {
            if (!button.empty()) return {};
            button = "left";
        } else if (tok == "right" || tok == "rbutton" || tok == "mouse2") {
            if (!button.empty()) return {};
            button = "right";
        } else if (tok == "middle" || tok == "mbutton" || tok == "mouse3") {
            if (!button.empty()) return {};
            button = "middle";
        } else if (tok == "x1" || tok == "mouse4" || tok == "xbutton1") {
            if (!button.empty()) return {};
            button = "x1";
        } else if (tok == "x2" || tok == "mouse5" || tok == "xbutton2") {
            if (!button.empty()) return {};
            button = "x2";
        } else {
            return {};
        }

        if (plus == std::string::npos) {
            break;
        }
        pos = plus + 1;
    }

    if (button.empty()) {
        return {};
    }

    // 硬性安全护栏：左键与右键必须至少包含 1 个修饰键，严禁裸左键/裸右键劫持系统拖选与右键菜单
    if ((button == "left" || button == "right") && !hasCtrl && !hasAlt && !hasShift) {
        return {};
    }

    std::string out;
    out.reserve(24);
    if (hasCtrl) out += "ctrl+";
    if (hasAlt) out += "alt+";
    if (hasShift) out += "shift+";
    out += button;
    return out;
}

std::string ActionPipelineEngine::normalizeCategory(std::string_view raw) {
    std::string cleaned = trimWhitespace(WinUtils::sanitizeUtf8(raw));
    if (cleaned.empty()) return {};
    if (cleaned.size() > 32u) {
        cleaned = WinUtils::truncateUtf8Head(cleaned, 32u);
    }
    return cleaned;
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
        wf.appWhitelist = parseNormalizedAppListJson(obj["appWhitelist"]);
    }
    if (obj.contains("appBlacklist") && obj["appBlacklist"].is_array()) {
        wf.appBlacklist = parseNormalizedAppListJson(obj["appBlacklist"]);
    }
    wf.luaScript = obj.value("luaScript", std::string{});
    if (obj.contains("externalScript") && obj["externalScript"].is_object()) {
        wf.externalScript = externalScriptSpecFromJson(obj["externalScript"]);
    }
    // 兼容顶层扁平外部脚本字段（编辑器草稿与新版持久化统一对齐）
    if (obj.contains("externalInterpreter") && obj["externalInterpreter"].is_string()) {
        wf.externalScript.interpreter = normalizeExternalInterpreter(obj["externalInterpreter"].get<std::string>());
    }
    if (obj.contains("externalScriptPath") && obj["externalScriptPath"].is_string()) {
        wf.externalScript.scriptPath = trimWhitespace(obj["externalScriptPath"].get<std::string>());
    }
    if (obj.contains("externalScriptBody") && obj["externalScriptBody"].is_string()) {
        wf.externalScript.scriptCode = obj["externalScriptBody"].get<std::string>();
    } else if (obj.contains("externalScriptCode") && obj["externalScriptCode"].is_string()) {
        wf.externalScript.scriptCode = obj["externalScriptCode"].get<std::string>();
    }
    if (obj.contains("externalScriptArgs") && obj["externalScriptArgs"].is_string()) {
        wf.externalScript.args = obj["externalScriptArgs"].get<std::string>();
    } else if (obj.contains("externalArgs") && obj["externalArgs"].is_string()) {
        wf.externalScript.args = obj["externalArgs"].get<std::string>();
    }
    if (obj.contains("externalTimeoutMs") && obj["externalTimeoutMs"].is_number_integer()) {
        wf.externalScript.timeoutMs = clampExternalScriptTimeoutMs(obj["externalTimeoutMs"].get<int>());
    }
    std::string topInterpPath;
    if (obj.contains("externalInterpreterPath") && obj["externalInterpreterPath"].is_string()) {
        topInterpPath = trimWhitespace(obj["externalInterpreterPath"].get<std::string>());
    }
    if (topInterpPath.empty()) {
        topInterpPath = effectiveExternalInterpreterPath(wf.externalScript);
    }
    wf.externalInterpreterPath = topInterpPath;
    wf.externalScript.externalInterpreterPath = topInterpPath;
    wf.externalScript.interpreterPath = topInterpPath;

    wf.mouseDragTrigger = normalizeMouseDragTrigger(obj.value("mouseDragTrigger", std::string{}));
    wf.stepPattern = obj.value("stepPattern", std::string{});
    wf.stepReplacement = obj.value("stepReplacement", std::string{});
    wf.category = normalizeCategory(obj.value("category", std::string{}));
    return wf;
}

nlohmann::json ActionPipelineEngine::workflowToJson(const WorkflowDefinition& wf) {
    std::string effInterpPath = trimWhitespace(wf.externalInterpreterPath);
    if (effInterpPath.empty()) {
        effInterpPath = effectiveExternalInterpreterPath(wf.externalScript);
    }
    ExternalScriptSpec syncedExt = wf.externalScript;
    syncedExt.externalInterpreterPath = effInterpPath;
    syncedExt.interpreterPath = effInterpPath;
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
        {"externalScript", externalScriptSpecToJson(syncedExt)},
        {"externalInterpreterPath", effInterpPath},
        {"mouseDragTrigger", normalizeMouseDragTrigger(wf.mouseDragTrigger)},
        {"stepPattern", wf.stepPattern},
        {"stepReplacement", wf.stepReplacement},
        {"category", normalizeCategory(wf.category)},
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
                // 兼容历史持久化在 /workflows/items 中的内置预设开关、热键、直框触发与黑名单覆盖
                result[it->second].enabled = wf.enabled;
                if (!wf.hotkey.empty()) {
                    result[it->second].hotkey = wf.hotkey;
                }
                if (!wf.mouseDragTrigger.empty()) {
                    result[it->second].mouseDragTrigger = wf.mouseDragTrigger;
                }
                if (!wf.appBlacklist.empty()) {
                    result[it->second].appBlacklist = normalizeAppNameList(wf.appBlacklist);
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
            if (ov.contains("category") && ov["category"].is_string()) {
                target.category = normalizeCategory(ov["category"].get<std::string>());
            }
            if (ov.contains("appBlacklist") && ov["appBlacklist"].is_array()) {
                target.appBlacklist = parseNormalizedAppListJson(ov["appBlacklist"]);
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
    wf.category = normalizeCategory(wf.category);
    wf.appWhitelist = normalizeAppNameList(wf.appWhitelist);
    wf.appBlacklist = normalizeAppNameList(wf.appBlacklist);
    wf.externalInterpreterPath = trimWhitespace(wf.externalInterpreterPath);
    if (wf.externalInterpreterPath.empty()) {
        wf.externalInterpreterPath = effectiveExternalInterpreterPath(wf.externalScript);
    }
    wf.externalScript.externalInterpreterPath = wf.externalInterpreterPath;
    wf.externalScript.interpreterPath = wf.externalInterpreterPath;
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
        const nlohmann::json ov = buildPresetOverrideJson(wf);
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
        if (wf.enabled && !wf.mouseDragTrigger.empty()) {
            clearDuplicateMouseDragTriggers(cfg, canonicalId, wf.mouseDragTrigger);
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
    if (wf.enabled && !wf.mouseDragTrigger.empty()) {
        clearDuplicateMouseDragTriggers(cfg, wf.id, wf.mouseDragTrigger);
    }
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
        wf.hotkey = trimmedHotkey;
        cfg.set(presetOverridePointer(wf.id), buildPresetOverrideJson(wf));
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
        {"mouseDragTriggers", kRecommendedMouseDragTriggers},
        {"mouseDragModifiers", {"ctrl", "alt", "shift"}},
        {"mouseDragButtons", {"left", "right", "middle", "x1", "x2"}},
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
    const bool isZh = isUiLanguageChinese();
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
        {"mouseDragTriggers", kRecommendedMouseDragTriggers},
        {"capabilities", getCapabilitiesJson()},
        {"detectedInterpreters", std::move(interpreters)},
        {"superPanelBuiltins", buildSuperPanelBuiltinsJson(isZh)},
        {"hiddenBuiltinIds", getSuperPanelHiddenBuiltinIds()},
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
    const auto startedAt = std::chrono::steady_clock::now();
    auto elapsedMsNow = [&]() -> int64_t {
        return std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - startedAt).count();
    };

    std::string current = initialInput;
    std::string lastProvider;
    std::string lastStderr;
    int lastExitCode = 0;

    for (const auto& stepName : wf.steps) {
        if (stepName.rfind("lua:", 0) == 0) {
            const std::string scriptName = stepName.substr(4);
            try {
                auto& lua = LuaEngine::instance();
                if (!lua.ensureInitialized()) {
                    return {false, {}, "lua_not_initialized", lastProvider, lastStderr, lastExitCode, elapsedMsNow(), stepName};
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
                    return {false, {}, "lua_script_failed", lastProvider, lastStderr, lastExitCode, elapsedMsNow(), stepName};
                }
            } catch (const std::exception& ex) {
                return {false, {}, ex.what(), lastProvider, lastStderr, lastExitCode, elapsedMsNow(), stepName};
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
            return {false, {}, "unknown_step:" + stepName, lastProvider, lastStderr, lastExitCode, elapsedMsNow(), stepName};
        }
        TextTransformResult stepRes = fn(current, wf);
        if (!stepRes.success) {
            if (stepRes.failedStep.empty()) {
                stepRes.failedStep = stepName;
            }
            if (stepRes.elapsedMs <= 0) {
                stepRes.elapsedMs = elapsedMsNow();
            }
            return stepRes;
        }
        current = std::move(stepRes.output);
        if (!stepRes.providerUsed.empty()) {
            lastProvider = std::move(stepRes.providerUsed);
        }
        if (!stepRes.stderrOutput.empty()) {
            lastStderr = std::move(stepRes.stderrOutput);
        }
        lastExitCode = stepRes.exitCode;
    }
    return {true, std::move(current), {}, std::move(lastProvider), std::move(lastStderr), lastExitCode, elapsedMsNow(), {}};
}

TextTransformResult ActionPipelineEngine::runTextPipeline(
    const WorkflowDefinition& wf,
    const std::string& initialInput) const {
    return runTextSteps(wf, initialInput);
}

nlohmann::json ActionPipelineEngine::dryRunFromJson(const nlohmann::json& params) const {
    auto strOr = [&](const char* key) -> std::string {
        if (!params.is_object()) return {};
        auto it = params.find(key);
        if (it == params.end() || !it->is_string()) return {};
        return it->get<std::string>();
    };

    const std::string id = trimWhitespace(strOr("id"));
    std::string sampleInput;
    if (params.is_object() && params.contains("sampleInput") && params["sampleInput"].is_string()) {
        sampleInput = params["sampleInput"].get<std::string>();
    } else {
        sampleInput = strOr("sampleText");
    }

    const bool hasDraftFields = params.is_object() && (
        params.contains("steps") ||
        params.contains("workflow") ||
        params.contains("luaScript") ||
        params.contains("externalScript") ||
        params.contains("externalInterpreter") ||
        params.contains("externalInterpreterPath") ||
        params.contains("externalScriptPath") ||
        params.contains("externalScriptBody") ||
        params.contains("externalScriptCode") ||
        params.contains("externalTimeoutMs") ||
        params.contains("stepPattern") ||
        params.contains("stepReplacement"));

    WorkflowDefinition wf;
    if (hasDraftFields) {
        // 若附带了已保存 id，先以已保存定义作为基础，再用未保存编辑器草稿字段增量覆盖
        if (!id.empty()) {
            (void)findWorkflowById(id, wf);
        }
        if (params.contains("workflow") && params["workflow"].is_object()) {
            wf = workflowFromJson(params["workflow"]);
        }
        if (!id.empty()) wf.id = id;
        if (wf.id.empty()) wf.id = "draft";
        if (params.contains("name") && params["name"].is_string()) {
            wf.name = params["name"].get<std::string>();
        }
        if (params.contains("input") && params["input"].is_string()) {
            wf.inputSource = params["input"].get<std::string>();
        } else if (params.contains("inputSource") && params["inputSource"].is_string()) {
            wf.inputSource = params["inputSource"].get<std::string>();
        }
        if (params.contains("output") && params["output"].is_string()) {
            wf.outputAction = params["output"].get<std::string>();
        } else if (params.contains("outputAction") && params["outputAction"].is_string()) {
            wf.outputAction = params["outputAction"].get<std::string>();
        }
        if (params.contains("steps") && params["steps"].is_array()) {
            wf.steps.clear();
            for (const auto& s : params["steps"]) {
                if (s.is_string() && !s.get<std::string>().empty()) {
                    wf.steps.push_back(s.get<std::string>());
                }
            }
        }
        if (params.contains("targetLang") && params["targetLang"].is_string()) {
            wf.targetLang = params["targetLang"].get<std::string>();
        }
        if (params.contains("category") && params["category"].is_string()) {
            wf.category = normalizeCategory(params["category"].get<std::string>());
        }
        if (params.contains("luaScript") && params["luaScript"].is_string()) {
            wf.luaScript = params["luaScript"].get<std::string>();
        }
        if (params.contains("stepPattern") && params["stepPattern"].is_string()) {
            wf.stepPattern = params["stepPattern"].get<std::string>();
        }
        if (params.contains("stepReplacement") && params["stepReplacement"].is_string()) {
            wf.stepReplacement = params["stepReplacement"].get<std::string>();
        }
        if (params.contains("externalScript") && params["externalScript"].is_object()) {
            wf.externalScript = externalScriptSpecFromJson(params["externalScript"]);
        }
        if (params.contains("externalInterpreter") && params["externalInterpreter"].is_string()) {
            wf.externalScript.interpreter = normalizeExternalInterpreter(params["externalInterpreter"].get<std::string>());
        }
        if (params.contains("externalInterpreterPath") && params["externalInterpreterPath"].is_string()) {
            const std::string p = trimWhitespace(params["externalInterpreterPath"].get<std::string>());
            wf.externalInterpreterPath = p;
            wf.externalScript.externalInterpreterPath = p;
            wf.externalScript.interpreterPath = p;
        } else {
            const std::string p = effectiveExternalInterpreterPath(wf.externalScript);
            wf.externalInterpreterPath = p;
            wf.externalScript.externalInterpreterPath = p;
            wf.externalScript.interpreterPath = p;
        }
        if (params.contains("externalScriptPath") && params["externalScriptPath"].is_string()) {
            wf.externalScript.scriptPath = trimWhitespace(params["externalScriptPath"].get<std::string>());
        }
        if (params.contains("externalScriptBody") && params["externalScriptBody"].is_string()) {
            wf.externalScript.scriptCode = params["externalScriptBody"].get<std::string>();
        } else if (params.contains("externalScriptCode") && params["externalScriptCode"].is_string()) {
            wf.externalScript.scriptCode = params["externalScriptCode"].get<std::string>();
        }
        if (params.contains("externalScriptArgs") && params["externalScriptArgs"].is_string()) {
            wf.externalScript.args = params["externalScriptArgs"].get<std::string>();
        } else if (params.contains("externalArgs") && params["externalArgs"].is_string()) {
            wf.externalScript.args = params["externalArgs"].get<std::string>();
        }
        if (params.contains("externalTimeoutMs") && params["externalTimeoutMs"].is_number_integer()) {
            wf.externalScript.timeoutMs = clampExternalScriptTimeoutMs(params["externalTimeoutMs"].get<int>());
        }
    } else {
        if (!findWorkflowById(id, wf)) {
            return {
                {"success", false},
                {"id", id},
                {"input", sampleInput},
                {"output", ""},
                {"outputAction", ""},
                {"providerUsed", ""},
                {"error", "workflow_not_found"},
                {"stderr", ""},
                {"exitCode", 0},
                {"elapsedMs", 0},
                {"failedStep", ""},
            };
        }
    }

    const auto res = runTextSteps(wf, sampleInput);
    return {
        {"success", res.success},
        {"id", wf.id},
        {"input", sampleInput},
        {"output", res.output},
        {"outputAction", wf.outputAction},
        {"providerUsed", res.providerUsed},
        {"error", res.error},
        {"stderr", res.stderrOutput},
        {"exitCode", res.exitCode},
        {"elapsedMs", res.elapsedMs},
        {"failedStep", res.failedStep},
    };
}

std::vector<std::string> ActionPipelineEngine::getSuperPanelHiddenBuiltinIds() const {
    const auto raw = ConfigManager::instance().get<nlohmann::json>(
        kSuperPanelHiddenBuiltinsPath, nlohmann::json::array());
    std::vector<std::string> out;
    if (!raw.is_array()) return out;
    std::unordered_set<std::string> seen;
    for (const auto& item : raw) {
        if (!item.is_string()) continue;
        const std::string canonical = canonicalizeSuperPanelBuiltinId(item.get<std::string>());
        if (!canonical.empty() && seen.insert(canonical).second) {
            out.push_back(canonical);
        }
    }
    return out;
}

bool ActionPipelineEngine::setSuperPanelHiddenBuiltinIds(const std::vector<std::string>& hiddenIds) {
    nlohmann::json cleaned = nlohmann::json::array();
    std::unordered_set<std::string> seen;
    for (const auto& rawId : hiddenIds) {
        const std::string canonical = canonicalizeSuperPanelBuiltinId(rawId);
        if (!canonical.empty() && seen.insert(canonical).second) {
            cleaned.push_back(canonical);
        }
    }
    return ConfigManager::instance().set(kSuperPanelHiddenBuiltinsPath, cleaned);
}

std::vector<SuperPanelBuiltinItem> ActionPipelineEngine::listSuperPanelBuiltins(bool isChineseUi) const {
    const auto hiddenList = getSuperPanelHiddenBuiltinIds();
    const std::unordered_set<std::string> hiddenSet(hiddenList.begin(), hiddenList.end());
    std::vector<SuperPanelBuiltinItem> out;
    out.reserve(kSuperPanelBuiltinCatalog.size());
    for (const auto& entry : kSuperPanelBuiltinCatalog) {
        out.push_back(SuperPanelBuiltinItem{
            entry.id,
            isChineseUi ? entry.zhTitle : entry.enTitle,
            isChineseUi ? entry.zhDesc : entry.enDesc,
            entry.group,
            !hiddenSet.contains(entry.id),
            entry.actionId,
            entry.icon,
            entry.triggerScene,
            entry.triggerHintZh,
            entry.triggerHintEn,
        });
    }
    return out;
}

nlohmann::json ActionPipelineEngine::buildSuperPanelBuiltinsJson(bool isChineseUi) const {
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& item : listSuperPanelBuiltins(isChineseUi)) {
        arr.push_back(nlohmann::json{
            {"id", item.id},
            {"title", item.title},
            {"desc", item.desc},
            {"group", item.group},
            {"visible", item.visible},
            {"actionId", item.actionId},
            {"icon", item.icon},
            {"triggerScene", item.triggerScene},
            {"triggerHintZh", item.triggerHintZh},
            {"triggerHintEn", item.triggerHintEn},
        });
    }
    return arr;
}

std::string ActionPipelineEngine::resolveSuperPanelBuiltinActionId(std::string_view idOrActionId) {
    const std::string trimmed = trimWhitespace(idOrActionId);
    for (const auto& entry : kSuperPanelBuiltinCatalog) {
        if (trimmed == entry.id) {
            return entry.actionId;
        }
    }
    for (const auto& legacy : kLegacySuperPanelPresetAliases) {
        if (trimmed == legacy.deprecatedSpId) {
            return legacy.presetActionId;
        }
    }
    return trimmed;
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
    const auto hiddenList = getSuperPanelHiddenBuiltinIds();
    const std::unordered_set<std::string> hiddenSet(hiddenList.begin(), hiddenList.end());
    std::vector<RecommendedActionChip> actions;
    actions.reserve(24);

    auto add = [&](std::string builtinId, std::string id, std::string zhLabel, std::string enLabel,
                   std::string zhSub, std::string enSub,
                   std::string icon, std::string cat, int prio) {
        if (!builtinId.empty() && hiddenSet.contains(builtinId)) {
            return;
        }
        actions.push_back(RecommendedActionChip{
            std::move(id),
            isChineseUi ? std::move(zhLabel) : std::move(enLabel),
            isChineseUi ? std::move(zhSub) : std::move(enSub),
            std::move(icon),
            std::move(cat),
            prio,
            std::move(builtinId),
            {},
        });
    };

    switch (kind) {
        case ActionContextKind::SelectedText:
        case ActionContextKind::UrlText:
        case ActionContextKind::CodeOrJsonText: {
            if (kind == ActionContextKind::UrlText) {
                add("sp.ctx.open_url", "builtin.open_url", "打开网页链接", "Open URL", "浏览器直达当前网址", "Launch link in browser", "external-link", "context", 120);
            }
            // 划词即译：在光标附近弹出译文卡片（支持语种互译、朗读查词、生词本与展开多引擎对照独立窗口）
            add("sp.ctx.quick_translate", "builtin.quick_translate", "划词翻译浮窗", "Quick Translate Popup",
                "光标旁即时译文、朗读查词与展开多引擎对照",
                "Instant popup with TTS, dictionary & multi-engine view",
                "sparkles", "context", 105);
            add("sp.ctx.web_search", "builtin.web_search", "网页搜索选中词", "Web Search Selection", "使用默认搜索引擎直达", "Search selected text on web", "search", "context", 94);
            // 任意选中文本场景均可一键 Base64 / URL 编码（不再局限于代码/JSON 片段）
            add("sp.ctx.base64_encode", "builtin.base64_encode", "Base64 编码复制", "Base64 Encode", "编码选中文本并写入剪贴板", "Encode selection to Base64", "code", "context", 86);
            add("sp.ctx.url_encode", "builtin.url_encode", "URL 百分号编码", "URL Encode", "RFC 3986 安全编码复制", "Percent-encode selection", "link", "context", 84);
            break;
        }
        case ActionContextKind::SelectedFiles: {
            const bool firstIsImage = !ctx.selectedFiles.empty() && isImageExtension(ctx.selectedFiles[0]);
            add("sp.ctx.quicklook", "builtin.quicklook", "空格快速预览", "QuickLook Preview", "独立零连坐原生预览窗口", "Open in isolated QuickLook sandbox", "eye", "context", 120);
            if (firstIsImage) {
                add("sp.ctx.pin_image_file", "builtin.pin_image_file", "悬浮贴图置顶", "Pin Image On Top", "把选中图片直接贴在桌面", "Pin selected image on screen", "pin", "context", 112);
                add("sp.ctx.picasa_viewer", "builtin.picasa_viewer", "极速看图打开", "Open in Picasa Viewer", "纯 Rust GPU 极速看图", "View with native GPU image viewer", "image", "context", 108);
            }
            add("sp.ctx.file_locksmith", "builtin.file_locksmith", "查看文件占用", "File Locksmith", "探测锁定进程并安全解除", "Inspect processes locking this file", "lock-open", "context", 102);
            add("sp.ctx.copy_file_paths", "builtin.copy_file_paths", "复制完整路径", "Copy Full Path", "写入纯文本路径到剪贴板", "Copy absolute paths to clipboard", "copy", "context", 96);
            break;
        }
        case ActionContextKind::ClipboardImage: {
            add("sp.ctx.paste_as_pin", "builtin.paste_as_pin", "剪贴板图片贴图", "Pin Clipboard Image", "将截图悬浮置顶于屏幕", "Pin clipboard image on screen", "pin", "context", 120);
            break;
        }
        case ActionContextKind::General:
        default: {
            add("sp.tool.screenshot", "builtin.screenshot", "智能屏幕截图", "Smart Screenshot", "标注、贴图、锤子长截图与录屏", "Capture, annotate, scroll or pin", "camera", "tools", 110);
            add("sp.tool.search", "builtin.toggle_search", "全局极速秒搜", "Instant Global Search", "全盘文件、应用与快捷计算", "Files, apps, calculator & folders", "search", "tools", 96);
            add("sp.tool.clipboard", "builtin.clipboard_history", "历史剪贴板", "Clipboard History", "极速检索最近 5000 条记录", "Search recent 5000 clips", "clipboard-list", "tools", 92);
            add("sp.tool.todo", "builtin.open_todo", "待办清单 To Do", "Open To Do", "纯 Rust 极速独立任务中心", "Manage My Day & planned tasks", "check-square", "tools", 88);
            add("sp.tool.window_switch", "builtin.window_quick_switch", "窗口极速切换器", "Window Quick Switch", "跨桌面直达任意活跃窗口", "Jump across open windows", "layers", "tools", 84);
            break;
        }
    }

    // 单一事实源：同时纳入已启用且符合当前场景的内置预设动作流与用户自定义动作流；
    // 内置预设的显隐与可执行权 100% 由 wf.enabled 唯一裁决，彻底消灭双开关死锁与重复项。
    const bool isTextContext =
        (kind == ActionContextKind::SelectedText ||
         kind == ActionContextKind::UrlText ||
         kind == ActionContextKind::CodeOrJsonText);
    const bool hasHanChars = isTextContext &&
        text::ChineseScriptConverter::containsHanCharacters(WinUtils::utf8ToWstring(ctx.selectedText));

    for (const auto& wf : listAllWorkflows()) {
        if (!wf.enabled) continue;
        if (!isAppAllowedForWorkflow(wf, ctx.foregroundProcess)) continue;
        const std::string wfCat = normalizeCategory(wf.category);

        if (wf.builtinPreset) {
            bool match = false;
            std::string label = wf.name;
            std::string subtitle = wf.description;
            std::string defaultCat = "context";
            int prio = 90;

            if (wf.id == "preset.translate_replace") {
                match = isTextContext;
                if (!isChineseUi) label = "Translate & Replace In-Place";
                subtitle = isChineseUi
                    ? (ctx.isEditableFocus ? "5 护栏静默替换当前选字" : "只读区域自动降级轻量浮窗")
                    : (ctx.isEditableFocus ? "Silent 5-guard in-place replacement" : "Auto-fallback to popup on read-only");
                prio = 110;
            } else if (wf.id == "preset.zh_convert_replace") {
                match = hasHanChars;
                if (!isChineseUi) label = "Offline Simp/Trad Replace";
                subtitle = isChineseUi
                    ? (ctx.isEditableFocus ? "OpenCC 离线词库静默原位简繁转换" : "OpenCC 离线词库预览简繁转换结果")
                    : (ctx.isEditableFocus ? "Offline OpenCC in-place script conversion" : "Offline OpenCC script conversion preview");
                prio = 103;
            } else if (wf.id == "preset.clean_copy") {
                match = isTextContext;
                if (!isChineseUi) label = "Clean Newlines & Copy";
                subtitle = isChineseUi ? "合并 PDF/网页折行后复制" : "Join hard wraps and copy";
                prio = 98;
            } else if (wf.id == "preset.send_to_todo") {
                match = isTextContext || (kind == ActionContextKind::SelectedFiles);
                if (!isChineseUi) label = "Send Selection to To Do";
                subtitle = (kind == ActionContextKind::SelectedFiles)
                    ? (isChineseUi ? "带路径附件加入今日待办" : "Add task linked to selected file")
                    : (isChineseUi ? "立即加入今日待办清单" : "Add to My Day tasks");
                prio = (kind == ActionContextKind::SelectedFiles) ? 92 : 90;
            } else if (wf.id == "preset.capture_ocr_copy") {
                match = (kind == ActionContextKind::General || kind == ActionContextKind::ClipboardImage);
                if (!isChineseUi) label = "One-Step Region OCR";
                subtitle = (kind == ActionContextKind::ClipboardImage)
                    ? (isChineseUi ? "高精度提取屏幕文字" : "Extract text from screen")
                    : (isChineseUi ? "框选即识别并自动复制" : "Select region and copy text");
                defaultCat = (kind == ActionContextKind::General) ? "tools" : "context";
                prio = (kind == ActionContextKind::ClipboardImage) ? 102 : 105;
            } else if (wf.id == "preset.capture_translate") {
                match = (kind == ActionContextKind::General || kind == ActionContextKind::ClipboardImage);
                if (!isChineseUi) label = "One-Step Region Translate";
                subtitle = (kind == ActionContextKind::ClipboardImage)
                    ? (isChineseUi ? "截屏并自动覆盖双语译文" : "Capture and translate in-place")
                    : (isChineseUi ? "框选即识别并翻译覆写" : "Select region and translate");
                defaultCat = (kind == ActionContextKind::General) ? "tools" : "context";
                prio = (kind == ActionContextKind::ClipboardImage) ? 98 : 100;
            }

            if (!match) continue;
            actions.push_back(RecommendedActionChip{
                wf.id,
                std::move(label),
                std::move(subtitle),
                wf.icon.empty() ? "zap" : wf.icon,
                wfCat.empty() ? std::move(defaultCat) : wfCat,
                prio,
                {},
                wfCat,
            });
            continue;
        }

        actions.push_back(RecommendedActionChip{
            wf.id,
            wf.name,
            wf.description.empty() ? (isChineseUi ? "自定义多模态动作流" : "Custom Action Flow") : wf.description,
            wf.icon.empty() ? "zap" : wf.icon,
            wfCat.empty() ? "workflow" : wfCat,
            75,
            {},
            wfCat,
        });
    }

    // 追加常用兜底工具（受 /superPanel/hiddenBuiltinIds 统一控制）
    if (kind != ActionContextKind::General) {
        add("sp.tool.screenshot", "builtin.screenshot", "屏幕截图", "Screenshot", "快速截屏与标注", "Capture screen region", "camera", "tools", 60);
        add("sp.tool.search", "builtin.toggle_search", "全局秒搜", "Global Search", "极速搜索文件与应用", "Search files and apps", "search", "tools", 56);
        add("sp.tool.clipboard", "builtin.clipboard_history", "历史剪贴板", "Clipboard History", "打开原生剪贴板面板", "Open clipboard panel", "clipboard-list", "tools", 52);
        add("sp.tool.todo", "builtin.open_todo", "待办清单 To Do", "Open To Do", "打开独立任务中心", "Open native To Do app", "check-square", "tools", 50);
    }

    // 过滤查询与按优先级排序
    std::vector<RecommendedActionChip> filtered;
    const std::string q = trimWhitespace(filterQuery);
    for (auto& item : actions) {
        if (q.empty() ||
            containsCaseInsensitive(item.label, q) ||
            containsCaseInsensitive(item.subtitle, q) ||
            containsCaseInsensitive(item.actionId, q) ||
            containsCaseInsensitive(item.category, q) ||
            containsCaseInsensitive(item.workflowCategory, q)) {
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
            {"builtinId", c.builtinId},
            {"label", c.label},
            {"subtitle", c.subtitle},
            {"icon", c.icon},
            {"category", c.category},
            {"workflowCategory", c.workflowCategory},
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
        {"actionsAuthoritative", true},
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

}  // namespace tools3000::core
