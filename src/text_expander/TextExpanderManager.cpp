// -----------------------------------------------------------------------------
// TextExpanderManager.cpp -- 系统级文本扩展器引擎实现
// -----------------------------------------------------------------------------

#include "text_expander/TextExpanderManager.h"

#include "clipboard/ClipboardManager.h"
#include "clipboard/ClipboardNativeDrag.h"
#include "core/commands/ActionScriptRunner.h"
#include "core/config/ConfigManager.h"
#include "core/events/EventBus.h"
#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/InputArbitrator.h"
#include "core/hotkey/KeyboardHook.h"
#include "core/ipc/MessageBridge.h"
#include "core/logger/Logger.h"
#include "core/lua/LuaEngine.h"
#include "core/stats/StatsManager.h"
#include "core/utils/WinUtils.h"

#include <bcrypt.h>

#include <algorithm>
#include <array>
#include <chrono>
#include <cstring>
#include <ctime>
#include <fstream>
#include <initializer_list>
#include <iterator>
#include <sstream>
#include <unordered_map>

namespace tools3000::text_expander {

namespace {

constexpr ULONG_PTR kInjectedExtraInfoTag = 0x54334B54u;  // "T3KT"
constexpr ULONGLONG kTypingIdleResetMs = 5000;
constexpr size_t kMaxPendingJobs = 8;
constexpr size_t kMaxSingleClipboardBlobBytes = 16u * 1024u * 1024u;
constexpr size_t kMaxTotalClipboardSnapshotBytes = 32u * 1024u * 1024u;
constexpr int kTextExpanderLuaHookStep = 16384;
constexpr size_t kMaxExternalScriptEnvArgs = 16u;
constexpr size_t kMaxExternalScriptClipboardEnvBytes = 4096u;
constexpr int64_t kScriptForegroundGuardThresholdMs = 150;

struct TeLuaTimeoutState {
    std::chrono::steady_clock::time_point deadline{};
};
thread_local TeLuaTimeoutState g_teLuaTimeout;

void teLuaTimeoutHook(lua_State* L, lua_Debug*) {
    if (std::chrono::steady_clock::now() > g_teLuaTimeout.deadline) {
        luaL_error(L, "lua_timeout");
    }
}

bool ruleNeedsClipboardInput(const TextExpanderRule& rule, std::wstring_view replacementW) noexcept {
    if (rule.contentMode == ContentMode::Text) {
        return TextExpanderMatcher::templateUsesClipboard(replacementW);
    }
    if (rule.contentMode == ContentMode::Lua) {
        return rule.luaScript.find("clipboard") != std::string::npos;
    }
    if (rule.contentMode == ContentMode::ExternalScript) {
        return rule.externalScript.code.find("TOOLS3000_CLIPBOARD") != std::string::npos;
    }
    return false;
}

TextExpanderManager::ScriptExpansionResult runTextExpanderLuaScript(
    const TextExpanderRule& rule,
    const std::string& triggerUtf8,
    const std::vector<std::string>& capturesUtf8,
    const std::string& clipboardUtf8,
    int timeoutMs) {
    TextExpanderManager::ScriptExpansionResult out;
    const auto startedAt = std::chrono::steady_clock::now();
    auto finishElapsed = [&]() {
        out.elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - startedAt).count();
    };

    if (trimAscii(rule.luaScript).empty()) {
        out.error = "empty_lua_script";
        finishElapsed();
        return out;
    }

    try {
        (void)tools3000::core::LuaEngine::instance().ensureInitialized();

        sol::state lua;
        // 沙箱白名单：仅开放纯净安全标准库，剥离危险 os 系统命令函数但保留 os.time / os.date / os.difftime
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

        // 注入全局与上下文表参数：trigger / match / args (1-based) / clipboard / ctx
        lua["trigger"] = triggerUtf8;
        lua["match"] = triggerUtf8;
        lua["clipboard"] = clipboardUtf8;

        sol::table argsTbl = lua.create_table(static_cast<int>(capturesUtf8.size()), 0);
        for (size_t i = 0; i < capturesUtf8.size(); ++i) {
            argsTbl[static_cast<int>(i + 1)] = capturesUtf8[i];
        }
        lua["args"] = argsTbl;

        sol::table ctxTbl = lua.create_named_table("ctx");
        ctxTbl["ruleId"] = rule.id;
        ctxTbl["trigger"] = triggerUtf8;
        ctxTbl["args"] = argsTbl;
        ctxTbl["clipboard"] = clipboardUtf8;

        sol::load_result loaded = lua.load(rule.luaScript, "text_expander_lua", sol::load_mode::text);
        if (!loaded.valid()) {
            sol::error err = loaded;
            out.error = std::string("lua_syntax_error: ") + tools3000::core::WinUtils::sanitizeUtf8(err.what());
            finishElapsed();
            return out;
        }
        sol::protected_function chunk = loaded.get<sol::protected_function>();

        const int safeTimeout = clampExternalScriptTimeoutMs(timeoutMs);
        lua_State* L = lua.lua_state();
        g_teLuaTimeout.deadline =
            std::chrono::steady_clock::now() + std::chrono::milliseconds(safeTimeout);
        lua_sethook(L, teLuaTimeoutHook, LUA_MASKCOUNT, kTextExpanderLuaHookStep);

        sol::protected_function_result res = chunk();
        lua_sethook(L, nullptr, 0, 0);

        if (!res.valid()) {
            sol::error err = res;
            const std::string msg = tools3000::core::WinUtils::sanitizeUtf8(err.what());
            if (msg.find("lua_timeout") != std::string::npos) {
                out.error = "lua_timeout";
            } else {
                out.error = std::string("lua_runtime_error: ") + msg;
            }
            finishElapsed();
            return out;
        }

        auto objectToUtf8String = [&](const sol::object& obj, std::string& outStr) -> bool {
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

        std::string rawOutUtf8;
        bool hasVal = false;
        if (res.return_count() > 0 && objectToUtf8String(res[0], rawOutUtf8)) {
            hasVal = true;
        } else if (objectToUtf8String(lua["output"], rawOutUtf8)) {
            hasVal = true;
        }

        rawOutUtf8 = tools3000::core::WinUtils::sanitizeUtf8(rawOutUtf8);
        if (!hasVal || rawOutUtf8.empty()) {
            out.error = "lua_empty_output";
            finishElapsed();
            return out;
        }

        const ExpandedOutput parsed = detail::extractScriptCursorPlaceholder(detail::utf8ToUtf16(rawOutUtf8));
        if (parsed.text.empty()) {
            out.error = "lua_empty_output";
            finishElapsed();
            return out;
        }

        out.success = true;
        out.outputW = parsed.text;
        out.moveLeftSteps = parsed.moveLeftSteps;
        finishElapsed();
        return out;
    } catch (const std::exception& ex) {
        out.error = std::string("lua_runtime_error: ") + tools3000::core::WinUtils::sanitizeUtf8(ex.what());
        finishElapsed();
        return out;
    }
}

TextExpanderManager::ScriptExpansionResult runTextExpanderExternalScript(
    const TextExpanderRule& rule,
    const std::string& triggerUtf8,
    const std::vector<std::string>& capturesUtf8,
    const std::string& clipboardUtf8) {
    TextExpanderManager::ScriptExpansionResult out;
    const auto startedAt = std::chrono::steady_clock::now();
    auto finishElapsed = [&]() {
        out.elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - startedAt).count();
    };

    if (trimAscii(rule.externalScript.code).empty()) {
        out.error = "empty_external_script";
        finishElapsed();
        return out;
    }

    tools3000::core::ExternalScriptSpec spec;
    spec.interpreter = normalizeScriptLanguage(rule.externalScript.language);
    spec.scriptCode = rule.externalScript.code;
    spec.interpreterPath = trimAscii(rule.externalScript.interpreterPath);
    spec.externalInterpreterPath = spec.interpreterPath;
    spec.timeoutMs = clampExternalScriptTimeoutMs(rule.externalScript.timeoutMs);

    std::unordered_map<std::string, std::string> envVars;
    envVars["TOOLS3000_TRIGGER"] = triggerUtf8;
    envVars["TOOLS3000_ARG_COUNT"] = std::to_string(capturesUtf8.size());
    const size_t maxArgs = (std::min)(capturesUtf8.size(), kMaxExternalScriptEnvArgs);
    for (size_t i = 0; i < maxArgs; ++i) {
        envVars["TOOLS3000_ARG" + std::to_string(i + 1)] = capturesUtf8[i];
    }
    envVars["TOOLS3000_CLIPBOARD"] =
        tools3000::core::WinUtils::truncateUtf8Head(clipboardUtf8, kMaxExternalScriptClipboardEnvBytes);
    envVars["PYTHONIOENCODING"] = "utf-8";
    envVars["PYTHONUTF8"] = "1";

    auto runRes = tools3000::core::runExternalScriptWithPipe(spec, triggerUtf8, envVars);
    // 若用户选了 pwsh 且未指定自定义路径，但本机未装 PowerShell 7，平滑回退至系统自带 Windows PowerShell 5.1
    if (!runRes.success && spec.interpreter == "pwsh" && spec.interpreterPath.empty() &&
        runRes.error == "interpreter_not_found:pwsh") {
        spec.interpreter = "powershell";
        runRes = tools3000::core::runExternalScriptWithPipe(spec, triggerUtf8, envVars);
    }

    out.elapsedMs = runRes.elapsedMs;
    if (!runRes.success) {
        out.error = runRes.error.empty() ? "external_script_failed" : runRes.error;
        finishElapsed();
        return out;
    }

    if (runRes.stdoutUtf8.empty()) {
        out.error = "external_script_empty_output";
        finishElapsed();
        return out;
    }

    const ExpandedOutput parsed = detail::extractScriptCursorPlaceholder(detail::utf8ToUtf16(runRes.stdoutUtf8));
    if (parsed.text.empty()) {
        out.error = "external_script_empty_output";
        finishElapsed();
        return out;
    }

    out.success = true;
    out.outputW = parsed.text;
    out.moveLeftSteps = parsed.moveLeftSteps;
    finishElapsed();
    return out;
}

std::atomic<uint64_t> g_textExpanderClipboardNonce{0};

bool isModifierVirtualKey(DWORD vk) noexcept {
    switch (vk) {
        case VK_SHIFT:
        case VK_LSHIFT:
        case VK_RSHIFT:
        case VK_CONTROL:
        case VK_LCONTROL:
        case VK_RCONTROL:
        case VK_MENU:
        case VK_LMENU:
        case VK_RMENU:
        case VK_LWIN:
        case VK_RWIN:
        case VK_CAPITAL:
        case VK_NUMLOCK:
        case VK_SCROLL:
            return true;
        default:
            return false;
    }
}

bool isNavigationOrResetKey(DWORD vk) noexcept {
    switch (vk) {
        case VK_LEFT:
        case VK_RIGHT:
        case VK_UP:
        case VK_DOWN:
        case VK_HOME:
        case VK_END:
        case VK_PRIOR:
        case VK_NEXT:
        case VK_ESCAPE:
        case VK_DELETE:
        case VK_INSERT:
        case VK_APPS:
            return true;
        default:
            return (vk >= VK_F1 && vk <= VK_F24);
    }
}

INPUT makeVkInput(WORD vk, bool keyUp, bool extended = false) noexcept {
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = vk;
    in.ki.wScan = static_cast<WORD>(MapVirtualKeyW(vk, MAPVK_VK_TO_VSC));
    in.ki.dwFlags = (keyUp ? KEYEVENTF_KEYUP : 0u) | (extended ? KEYEVENTF_EXTENDEDKEY : 0u);
    in.ki.dwExtraInfo = kInjectedExtraInfoTag;
    return in;
}

INPUT makeUnicodeInput(wchar_t ch, bool keyUp) noexcept {
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = 0;
    in.ki.wScan = static_cast<WORD>(ch);
    in.ki.dwFlags = KEYEVENTF_UNICODE | (keyUp ? KEYEVENTF_KEYUP : 0u);
    in.ki.dwExtraInfo = kInjectedExtraInfoTag;
    return in;
}

std::string buildIsoTimestampUtc() {
    const std::time_t now = std::time(nullptr);
    std::tm utcTm{};
    gmtime_s(&utcTm, &now);
    char buf[32]{};
    std::snprintf(
        buf,
        sizeof(buf),
        "%04d-%02d-%02dT%02d:%02d:%02dZ",
        utcTm.tm_year + 1900,
        utcTm.tm_mon + 1,
        utcTm.tm_mday,
        utcTm.tm_hour,
        utcTm.tm_min,
        utcTm.tm_sec);
    return std::string(buf);
}

std::wstring queryCurrentSystemUserNameWide() {
    wchar_t buf[256]{};
    DWORD len = static_cast<DWORD>(std::size(buf));
    if (GetUserNameW(buf, &len) && len > 0) {
        return std::wstring(buf);
    }
    return L"user";
}

std::string resolveEffectiveLocaleCode() {
    const std::string configured =
        tools3000::core::ConfigManager::instance().get<std::string>("/general/language", "auto");
    if (!configured.empty() && configured != "auto") {
        return configured;
    }
    wchar_t localeName[LOCALE_NAME_MAX_LENGTH]{};
    if (GetUserDefaultLocaleName(localeName, LOCALE_NAME_MAX_LENGTH) > 0) {
        return detail::utf16ToUtf8(localeName);
    }
    return "en";
}

std::wstring generateRandomUuidV4Wide() {
    std::array<uint8_t, 16> bytes{};
    if (BCryptGenRandom(
            nullptr,
            bytes.data(),
            static_cast<ULONG>(bytes.size()),
            BCRYPT_USE_SYSTEM_PREFERRED_RNG) != 0) {
        const uint64_t seed = static_cast<uint64_t>(GetTickCount64()) ^
                              reinterpret_cast<uintptr_t>(&bytes);
        return detail::fallbackDeterministicUuidV4(seed);
    }
    bytes[6] = static_cast<uint8_t>((bytes[6] & 0x0Fu) | 0x40u);
    bytes[8] = static_cast<uint8_t>((bytes[8] & 0x3Fu) | 0x80u);
    wchar_t out[40]{};
    std::swprintf(
        out,
        std::size(out),
        L"%02x%02x%02x%02x-%02x%02x-%02x%02x-%02x%02x-%02x%02x%02x%02x%02x%02x",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5],
        bytes[6], bytes[7],
        bytes[8], bytes[9],
        bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]);
    return std::wstring(out);
}

bool hasDuplicateTrigger(
    const std::vector<TextExpanderRule>& rules,
    const TextExpanderRule& candidate) {
    const std::wstring candW = detail::utf8ToUtf16(candidate.trigger);

    for (const auto& existing : rules) {
        if (!candidate.id.empty() && existing.id == candidate.id) continue;
        if (existing.mode != candidate.mode) continue;
        if (existing.matchMode != candidate.matchMode) continue;
        if (!rulesHaveScopeConflict(existing, candidate)) continue;

        const std::wstring existW = detail::utf8ToUtf16(existing.trigger);
        if (candidate.matchMode == MatchMode::Regex) {
            if (existW == candW) {
                return true;
            }
            continue;
        }
        const bool strictCase = candidate.caseSensitive && existing.caseSensitive;
        const bool strictFullwidth = candidate.fullwidthSensitive && existing.fullwidthSensitive;
        if (detail::normalizeRuleString(existW, strictCase, strictFullwidth) ==
            detail::normalizeRuleString(candW, strictCase, strictFullwidth)) {
            return true;
        }
    }
    return false;
}

bool validateRuleCandidate(const TextExpanderRule& rule, std::string& outError) {
    if (rule.trigger.empty()) {
        outError = "empty_trigger";
        return false;
    }
    const std::wstring trigW = detail::utf8ToUtf16(rule.trigger);
    if (trigW.empty()) {
        outError = "empty_trigger";
        return false;
    }
    for (wchar_t ch : trigW) {
        if (ch == L'\r' || ch == L'\n') {
            outError = "trigger_invalid_newline";
            return false;
        }
    }

    if (rule.matchMode == MatchMode::Regex) {
        std::string regexErr;
        if (!TextExpanderMatcher::validateRegexPattern(rule.trigger, rule.caseSensitive, regexErr)) {
            outError = regexErr.empty() ? "invalid_regex" : regexErr;
            return false;
        }
    } else {
        if (trigW.size() > TextExpanderMatcher::kMaxBufferLength) {
            outError = "trigger_too_long";
            return false;
        }
        if (rule.matchMode == MatchMode::Wildcard && !detail::wildcardHasLiteralChar(trigW)) {
            outError = "wildcard_needs_literal";
            return false;
        }
    }

    if (rule.contentMode == ContentMode::Lua) {
        if (trimAscii(rule.luaScript).empty()) {
            outError = "empty_lua_script";
            return false;
        }
    } else if (rule.contentMode == ContentMode::ExternalScript) {
        if (trimAscii(rule.externalScript.code).empty()) {
            outError = "empty_external_script";
            return false;
        }
    }

    if (rule.appScopeMode != AppScopeMode::All && rule.apps.empty()) {
        outError = "empty_scope_apps";
        return false;
    }
    return true;
}

}  // namespace

TextExpanderManager& TextExpanderManager::instance() {
    static TextExpanderManager inst;
    return inst;
}

TextExpanderManager::~TextExpanderManager() {
    shutdown();
}

void TextExpanderManager::setRulesFilePathForTesting(const std::filesystem::path& path) {
    std::lock_guard lock(m_stateMutex);
    m_rulesFilePath = path;
}

void TextExpanderManager::setOnRuleExpandedCallback(
    std::function<void(const std::string&, uint32_t)> cb) {
    std::lock_guard lock(m_callbackMutex);
    m_onRuleExpanded = std::move(cb);
}

void TextExpanderManager::initialize() {
    bool shouldStart = false;
    {
        std::lock_guard lock(m_stateMutex);
        if (m_initialized) return;
        if (m_rulesFilePath.empty()) {
            m_rulesFilePath = tools3000::core::WinUtils::getConfigDirectory() / L"text_expander_rules.json";
        }
        loadSettingsFromConfigLocked();
        loadRulesFromDiskLocked();
        syncMatcherRulesLocked();
        m_enabled.store(m_settings.enabled, std::memory_order_release);
        m_policyEpoch.fetch_add(1, std::memory_order_acq_rel);
        m_initialized = true;
        shouldStart = m_settings.enabled;
    }

    if (shouldStart) {
        startRuntimeWorkers();
        LOG_INFO("TextExpander initialized and active");
    } else {
        LOG_INFO("TextExpander initialized in opt-in disabled state (zero hooks, zero threads)");
    }
}

void TextExpanderManager::reloadFromConfigAndDisk() {
    bool previousEnabled = false;
    bool nextEnabled = false;
    size_t ruleCount = 0;
    {
        std::lock_guard lock(m_stateMutex);
        if (m_rulesFilePath.empty()) {
            m_rulesFilePath = tools3000::core::WinUtils::getConfigDirectory() / L"text_expander_rules.json";
        }
        previousEnabled = m_settings.enabled;
        loadSettingsFromConfigLocked();
        loadRulesFromDiskLocked();
        syncMatcherRulesLocked();
        nextEnabled = m_settings.enabled;
        m_enabled.store(nextEnabled, std::memory_order_release);
        m_policyEpoch.fetch_add(1, std::memory_order_acq_rel);
        m_initialized = true;
        ruleCount = m_rules.size();
    }

    if (nextEnabled) {
        startRuntimeWorkers();
    } else {
        stopRuntimeWorkers();
        std::lock_guard lock(m_matcherMutex);
        m_matcher.clear();
    }

    if (previousEnabled != nextEnabled) {
        pushStateChangedEvents(nextEnabled);
    }

    LOG_INFO("TextExpander reloaded from config and disk (enabled={}, rules={})", nextEnabled, ruleCount);
}

void TextExpanderManager::shutdown() {
    m_enabled.store(false, std::memory_order_release);
    stopRuntimeWorkers();
    {
        std::lock_guard lock(m_matcherMutex);
        m_matcher.clear();
    }
    {
        std::lock_guard lock(m_stateMutex);
        m_initialized = false;
    }
    LOG_INFO("TextExpander shut down cleanly");
}

bool TextExpanderManager::isEnabled() const noexcept {
    return m_enabled.load(std::memory_order_acquire);
}

bool TextExpanderManager::setEnabled(bool enabled) {
    bool changed = false;
    {
        std::lock_guard lock(m_stateMutex);
        if (!m_initialized) {
            if (m_rulesFilePath.empty()) {
                m_rulesFilePath = tools3000::core::WinUtils::getConfigDirectory() / L"text_expander_rules.json";
            }
            loadSettingsFromConfigLocked();
            loadRulesFromDiskLocked();
            syncMatcherRulesLocked();
            m_initialized = true;
        }
        changed = (m_settings.enabled != enabled);
        m_settings.enabled = enabled;
        m_enabled.store(enabled, std::memory_order_release);
        m_policyEpoch.fetch_add(1, std::memory_order_acq_rel);
        saveSettingsToConfigLocked();
    }

    if (enabled) {
        startRuntimeWorkers();
        LOG_INFO("TextExpander enabled: global low-level hook active");
    } else {
        stopRuntimeWorkers();
        {
            std::lock_guard lock(m_matcherMutex);
            m_matcher.clear();
        }
        LOG_INFO("TextExpander disabled: global hook and worker released");
    }

    if (changed) {
        pushStateChangedEvents(enabled);
    }
    return true;
}

nlohmann::json TextExpanderManager::getSettingsJson() const {
    std::lock_guard lock(m_stateMutex);
    return nlohmann::json{
        {"enabled", m_settings.enabled},
        {"autoExcludeSensitiveApps", m_settings.autoExcludeSensitiveApps},
        {"restoreClipboard", m_settings.restoreClipboard},
        {"excludedProcesses", m_settings.excludedProcesses},
        {"defaultSensitiveProcesses", defaultSensitiveProcesses()},
    };
}

nlohmann::json TextExpanderManager::updateSettings(const nlohmann::json& params) {
    if (!params.is_object()) {
        return {{"success", false}, {"error", "invalid_params"}};
    }

    bool previousEnabled = false;
    bool nextEnabled = false;
    nlohmann::json snapshot;
    {
        std::lock_guard lock(m_stateMutex);
        if (!m_initialized) {
            if (m_rulesFilePath.empty()) {
                m_rulesFilePath = tools3000::core::WinUtils::getConfigDirectory() / L"text_expander_rules.json";
            }
            loadSettingsFromConfigLocked();
            loadRulesFromDiskLocked();
            syncMatcherRulesLocked();
            m_initialized = true;
        }

        previousEnabled = m_settings.enabled;

        if (params.contains("enabled") && params["enabled"].is_boolean()) {
            m_settings.enabled = params["enabled"].get<bool>();
        }
        if (params.contains("autoExcludeSensitiveApps") && params["autoExcludeSensitiveApps"].is_boolean()) {
            m_settings.autoExcludeSensitiveApps = params["autoExcludeSensitiveApps"].get<bool>();
        }
        if (params.contains("restoreClipboard") && params["restoreClipboard"].is_boolean()) {
            m_settings.restoreClipboard = params["restoreClipboard"].get<bool>();
        }
        if (params.contains("excludedProcesses")) {
            if (params["excludedProcesses"].is_array()) {
                std::vector<std::string> raw;
                for (const auto& item : params["excludedProcesses"]) {
                    if (item.is_string()) {
                        raw.push_back(item.get<std::string>());
                    }
                }
                m_settings.excludedProcesses = normalizeProcessList(raw);
            } else if (params["excludedProcesses"].is_string()) {
                m_settings.excludedProcesses =
                    parseExcludedProcessString(params["excludedProcesses"].get<std::string>());
            }
        }

        nextEnabled = m_settings.enabled;
        m_enabled.store(nextEnabled, std::memory_order_release);
        m_policyEpoch.fetch_add(1, std::memory_order_acq_rel);
        saveSettingsToConfigLocked();

        snapshot = nlohmann::json{
            {"enabled", m_settings.enabled},
            {"autoExcludeSensitiveApps", m_settings.autoExcludeSensitiveApps},
            {"restoreClipboard", m_settings.restoreClipboard},
            {"excludedProcesses", m_settings.excludedProcesses},
            {"defaultSensitiveProcesses", defaultSensitiveProcesses()},
        };
    }

    if (nextEnabled) {
        startRuntimeWorkers();
    } else {
        stopRuntimeWorkers();
        std::lock_guard lock(m_matcherMutex);
        m_matcher.clear();
    }

    if (previousEnabled != nextEnabled) {
        pushStateChangedEvents(nextEnabled);
    }

    snapshot["success"] = true;
    return snapshot;
}

nlohmann::json TextExpanderManager::listRulesJson() const {
    std::lock_guard lock(m_stateMutex);
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& rule : m_rules) {
        arr.push_back(ruleToJson(rule));
    }
    return arr;
}

nlohmann::json TextExpanderManager::upsertRule(const nlohmann::json& params) {
    TextExpanderRule candidate;
    if (!ruleFromJson(params, candidate)) {
        return {{"success", false}, {"error", "invalid_rule"}};
    }
    if (candidate.appScopeMode == AppScopeMode::All) {
        candidate.apps.clear();
    } else {
        candidate.apps = normalizeRuleApps(candidate.apps);
    }

    std::string validationError;
    if (!validateRuleCandidate(candidate, validationError)) {
        return {{"success", false}, {"error", validationError}};
    }

    std::lock_guard lock(m_stateMutex);
    if (m_rulesFilePath.empty()) {
        m_rulesFilePath = tools3000::core::WinUtils::getConfigDirectory() / L"text_expander_rules.json";
    }
    if (hasDuplicateTrigger(m_rules, candidate)) {
        return {{"success", false}, {"error", "duplicate_trigger"}};
    }

    bool updated = false;
    if (!candidate.id.empty()) {
        for (auto& existing : m_rules) {
            if (existing.id == candidate.id) {
                if (!params.contains("hitCount")) {
                    candidate.hitCount = existing.hitCount;
                }
                existing = candidate;
                updated = true;
                break;
            }
        }
    }

    if (!updated) {
        if (candidate.id.empty()) {
            candidate.id = generateRuleId();
        }
        m_rules.push_back(candidate);
    }

    syncMatcherRulesLocked();
    const bool saved = saveRulesToDiskLocked();

    nlohmann::json rulesArr = nlohmann::json::array();
    for (const auto& r : m_rules) {
        rulesArr.push_back(ruleToJson(r));
    }

    return {
        {"success", saved},
        {"rule", ruleToJson(candidate)},
        {"rules", std::move(rulesArr)},
        {"error", saved ? "" : "save_failed"},
    };
}

nlohmann::json TextExpanderManager::deleteRule(const std::string& id) {
    if (id.empty()) {
        return {{"success", false}, {"error", "empty_id"}};
    }

    std::lock_guard lock(m_stateMutex);
    const auto oldSize = m_rules.size();
    m_rules.erase(
        std::remove_if(m_rules.begin(), m_rules.end(), [&](const TextExpanderRule& r) {
            return r.id == id;
        }),
        m_rules.end());

    const bool removed = (m_rules.size() != oldSize);
    bool saved = true;
    if (removed) {
        syncMatcherRulesLocked();
        saved = saveRulesToDiskLocked();
    }

    nlohmann::json rulesArr = nlohmann::json::array();
    for (const auto& r : m_rules) {
        rulesArr.push_back(ruleToJson(r));
    }

    return {
        {"success", removed && saved},
        {"removed", removed},
        {"rules", std::move(rulesArr)},
    };
}

nlohmann::json TextExpanderManager::toggleRule(const std::string& id, bool enabled) {
    if (id.empty()) {
        return {{"success", false}, {"error", "empty_id"}};
    }

    std::lock_guard lock(m_stateMutex);
    bool found = false;
    for (auto& r : m_rules) {
        if (r.id == id) {
            r.enabled = enabled;
            found = true;
            break;
        }
    }

    bool saved = false;
    if (found) {
        syncMatcherRulesLocked();
        saved = saveRulesToDiskLocked();
    }

    nlohmann::json rulesArr = nlohmann::json::array();
    for (const auto& r : m_rules) {
        rulesArr.push_back(ruleToJson(r));
    }

    return {
        {"success", found && saved},
        {"rules", std::move(rulesArr)},
        {"error", found ? (saved ? "" : "save_failed") : "not_found"},
    };
}

nlohmann::json TextExpanderManager::importRules(const nlohmann::json& params) {
    const nlohmann::json* arrayPtr = nullptr;
    bool replaceAll = false;

    if (params.is_array()) {
        arrayPtr = &params;
    } else if (params.is_object() && params.contains("rules") && params["rules"].is_array()) {
        arrayPtr = &params["rules"];
        const std::string mode = toLowerAscii(params.value("mode", std::string{"merge"}));
        replaceAll = (mode == "replace");
    } else {
        return {{"success", false}, {"error", "invalid_import_payload"}};
    }

    std::lock_guard lock(m_stateMutex);
    if (m_rulesFilePath.empty()) {
        m_rulesFilePath = tools3000::core::WinUtils::getConfigDirectory() / L"text_expander_rules.json";
    }
    std::vector<TextExpanderRule> nextRules = replaceAll ? std::vector<TextExpanderRule>{} : m_rules;
    size_t imported = 0;
    size_t skipped = 0;

    for (const auto& item : *arrayPtr) {
        TextExpanderRule parsed;
        if (!ruleFromJson(item, parsed)) {
            ++skipped;
            continue;
        }
        std::string err;
        if (!validateRuleCandidate(parsed, err)) {
            ++skipped;
            continue;
        }
        if (parsed.id.empty()) {
            parsed.id = generateRuleId();
        }

        // 若同 ID 或同触发词且作用域冲突的规则已存在则覆盖更新，否则允许跨应用同触发词共存追加
        bool merged = false;
        const std::wstring parsedLower = detail::toLowerWide(detail::utf8ToUtf16(parsed.trigger));
        for (auto& existing : nextRules) {
            const bool sameId = existing.id == parsed.id;
            const bool sameTriggerConflict = existing.mode == parsed.mode &&
                existing.matchMode == parsed.matchMode &&
                rulesHaveScopeConflict(existing, parsed) &&
                detail::toLowerWide(detail::utf8ToUtf16(existing.trigger)) == parsedLower;
            if (sameId || sameTriggerConflict) {
                parsed.id = existing.id;
                existing = parsed;
                merged = true;
                break;
            }
        }
        if (!merged) {
            nextRules.push_back(std::move(parsed));
        }
        ++imported;
    }

    m_rules = std::move(nextRules);
    syncMatcherRulesLocked();
    const bool saved = saveRulesToDiskLocked();

    nlohmann::json rulesArr = nlohmann::json::array();
    for (const auto& r : m_rules) {
        rulesArr.push_back(ruleToJson(r));
    }

    LOG_INFO("TextExpander imported rules: imported={}, skipped={}, replace={}", imported, skipped, replaceAll);
    return {
        {"success", saved},
        {"imported", imported},
        {"skipped", skipped},
        {"rules", std::move(rulesArr)},
    };
}

nlohmann::json TextExpanderManager::exportRulesJson() const {
    std::lock_guard lock(m_stateMutex);
    nlohmann::json arr = nlohmann::json::array();
    for (const auto& rule : m_rules) {
        arr.push_back(ruleToJson(rule));
    }
    return {
        {"version", 1},
        {"exportedAt", buildIsoTimestampUtc()},
        {"rules", std::move(arr)},
    };
}

TextExpanderManager::ScriptExpansionResult TextExpanderManager::evaluateRuleExpansion(
    const TextExpanderRule& rule,
    const std::wstring& matchedTextW,
    const std::vector<std::wstring>& capturesW,
    std::wstring_view clipboardTextW) {
    const auto startedAt = std::chrono::steady_clock::now();

    if (rule.contentMode == ContentMode::Text) {
        const std::wstring sysUserW = queryCurrentSystemUserNameWide();
        const std::string effLocale = resolveEffectiveLocaleCode();
        TemplateExpansionContext ctx;
        ctx.now = TextExpanderMatcher::currentLocalDateTime();
        ctx.clipboardText = clipboardTextW;
        ctx.userName = sysUserW;
        ctx.localeCode = effLocale;
        ctx.uuidGenerator = []() { return generateRandomUuidV4Wide(); };
        ctx.matchedText = matchedTextW;
        ctx.captures = capturesW;

        const std::wstring replacementW = detail::utf8ToUtf16(rule.replacement);
        ExpandedOutput expanded = TextExpanderMatcher::expandTemplateWithContext(replacementW, ctx);

        ScriptExpansionResult res;
        res.success = true;
        res.outputW = std::move(expanded.text);
        res.moveLeftSteps = expanded.moveLeftSteps;
        res.elapsedMs = std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - startedAt).count();
        return res;
    }

    const std::string triggerUtf8 = detail::utf16ToUtf8(matchedTextW);
    std::vector<std::string> capturesUtf8;
    capturesUtf8.reserve(capturesW.size());
    for (const auto& cap : capturesW) {
        capturesUtf8.push_back(detail::utf16ToUtf8(cap));
    }
    const std::string clipboardUtf8 = detail::utf16ToUtf8(clipboardTextW);

    if (rule.contentMode == ContentMode::Lua) {
        return runTextExpanderLuaScript(
            rule, triggerUtf8, capturesUtf8, clipboardUtf8, kExternalScriptDefaultTimeoutMs);
    }

    return runTextExpanderExternalScript(rule, triggerUtf8, capturesUtf8, clipboardUtf8);
}

nlohmann::json TextExpanderManager::testRuleJson(const nlohmann::json& params) const {
    const auto startedAt = std::chrono::steady_clock::now();
    auto elapsedNow = [&]() -> int64_t {
        return std::chrono::duration_cast<std::chrono::milliseconds>(
            std::chrono::steady_clock::now() - startedAt).count();
    };

    if (!params.is_object()) {
        return {
            {"success", false},
            {"matched", false},
            {"matchedText", ""},
            {"matchedCharCount", 0},
            {"eraseCount", 0},
            {"captures", nlohmann::json::array()},
            {"output", ""},
            {"moveLeftSteps", 0},
            {"elapsedMs", elapsedNow()},
            {"error", "invalid_params"},
        };
    }

    const nlohmann::json& ruleObj =
        (params.contains("rule") && params["rule"].is_object()) ? params["rule"] : params;

    TextExpanderRule candidate;
    if (!ruleFromJson(ruleObj, candidate)) {
        return {
            {"success", false},
            {"matched", false},
            {"matchedText", ""},
            {"matchedCharCount", 0},
            {"eraseCount", 0},
            {"captures", nlohmann::json::array()},
            {"output", ""},
            {"moveLeftSteps", 0},
            {"elapsedMs", elapsedNow()},
            {"error", "invalid_rule"},
        };
    }

    std::string validationError;
    if (!validateRuleCandidate(candidate, validationError)) {
        return {
            {"success", false},
            {"matched", false},
            {"matchedText", ""},
            {"matchedCharCount", 0},
            {"eraseCount", 0},
            {"captures", nlohmann::json::array()},
            {"output", ""},
            {"moveLeftSteps", 0},
            {"elapsedMs", elapsedNow()},
            {"error", validationError},
        };
    }

    const std::string sampleUtf8 =
        (params.contains("sampleInput") && params["sampleInput"].is_string())
            ? params["sampleInput"].get<std::string>()
            : std::string{};
    const std::wstring sampleW = detail::utf8ToUtf16(sampleUtf8);
    if (sampleW.empty()) {
        return {
            {"success", false},
            {"matched", false},
            {"matchedText", ""},
            {"matchedCharCount", 0},
            {"eraseCount", 0},
            {"captures", nlohmann::json::array()},
            {"output", ""},
            {"moveLeftSteps", 0},
            {"elapsedMs", elapsedNow()},
            {"error", "empty_sample_input"},
        };
    }

    std::string activeProcessLower;
    if (params.contains("activeProcess") && params["activeProcess"].is_string()) {
        activeProcessLower = normalizeRuleAppName(params["activeProcess"].get<std::string>());
    } else if (params.contains("process") && params["process"].is_string()) {
        activeProcessLower = normalizeRuleAppName(params["process"].get<std::string>());
    } else if (candidate.appScopeMode == AppScopeMode::Whitelist && !candidate.apps.empty()) {
        // 沙箱试跑未显式指定进程时，对白名单规则自动代入其首个白名单应用，便于在编辑器内验证触发与脚本输出
        activeProcessLower = candidate.apps.front();
    }

    const auto match = TextExpanderMatcher::matchSampleInput(candidate, sampleW, activeProcessLower);
    if (!match.has_value()) {
        return {
            {"success", true},
            {"matched", false},
            {"matchedText", ""},
            {"matchedCharCount", 0},
            {"eraseCount", 0},
            {"captures", nlohmann::json::array()},
            {"output", ""},
            {"moveLeftSteps", 0},
            {"elapsedMs", elapsedNow()},
            {"error", ""},
        };
    }

    std::wstring clipboardW;
    if (params.contains("clipboard") && params["clipboard"].is_string()) {
        clipboardW = detail::utf8ToUtf16(params["clipboard"].get<std::string>());
    } else if (ruleNeedsClipboardInput(candidate, detail::utf8ToUtf16(candidate.replacement))) {
        const ClipboardSnapshot snap = captureClipboardSnapshot();
        if (snap.captured) {
            clipboardW = snap.plainText;
        }
    }

    const ScriptExpansionResult eval = evaluateRuleExpansion(
        candidate, match->matchedText, match->captures, clipboardW);

    nlohmann::json capturesJson = nlohmann::json::array();
    for (const auto& cap : match->captures) {
        capturesJson.push_back(tools3000::core::WinUtils::sanitizeUtf8(detail::utf16ToUtf8(cap)));
    }

    std::wstring finalOutputW = eval.outputW;
    size_t finalMoveLeft = eval.moveLeftSteps;
    if (eval.success && match->triggeredByDelimiter && candidate.keepDelimiter && match->delimiterChar != L'\0') {
        finalOutputW.push_back(match->delimiterChar);
        if (finalMoveLeft > 0) {
            finalMoveLeft += 1;
        }
    }

    return {
        {"success", eval.success},
        {"matched", true},
        {"matchedText", tools3000::core::WinUtils::sanitizeUtf8(detail::utf16ToUtf8(match->matchedText))},
        {"matchedCharCount", match->matchedCharCount},
        {"eraseCount", match->eraseCount},
        {"captures", std::move(capturesJson)},
        {"output", eval.success ? tools3000::core::WinUtils::sanitizeUtf8(detail::utf16ToUtf8(finalOutputW)) : std::string{}},
        {"moveLeftSteps", eval.success ? finalMoveLeft : 0u},
        {"elapsedMs", elapsedNow()},
        {"error", eval.success ? std::string{} : tools3000::core::WinUtils::sanitizeUtf8(eval.error)},
    };
}

void TextExpanderManager::loadSettingsFromConfigLocked() {
    auto& cfg = tools3000::core::ConfigManager::instance();
    bool enabled = true;
    if (cfg.has("/plugins/text_expander/enabled")) {
        enabled = cfg.get<bool>("/plugins/text_expander/enabled", true);
    } else if (cfg.has("/textExpander/enabled")) {
        enabled = cfg.get<bool>("/textExpander/enabled", true);
    }
    m_settings.enabled = enabled;
    m_settings.autoExcludeSensitiveApps = cfg.get<bool>("/textExpander/autoExcludeSensitiveApps", true);
    m_settings.restoreClipboard = cfg.get<bool>("/textExpander/restoreClipboard", true);
    auto rawExcluded = cfg.get<std::vector<std::string>>("/textExpander/excludedProcesses", {});
    m_settings.excludedProcesses = normalizeProcessList(rawExcluded);
}

void TextExpanderManager::saveSettingsToConfigLocked() const {
    auto& cfg = tools3000::core::ConfigManager::instance();
    nlohmann::json patch = {
        {"plugins", {
            {"text_expander", {
                {"enabled", m_settings.enabled},
            }},
        }},
        {"textExpander", {
            {"enabled", m_settings.enabled},
            {"autoExcludeSensitiveApps", m_settings.autoExcludeSensitiveApps},
            {"restoreClipboard", m_settings.restoreClipboard},
            {"excludedProcesses", m_settings.excludedProcesses},
        }},
    };
    // RFC 7396 语义安全（Issue #416 审计）：仅写入固定布尔标量与 excludedProcesses JSON 数组
    // （RFC 7396 对数组整数组替换），且双键 enabled 同步落盘，无动态键 Map。
    cfg.mergePatch(patch, "/textExpander");
}

void TextExpanderManager::loadRulesFromDiskLocked() {
    std::error_code ec;
    if (!std::filesystem::exists(m_rulesFilePath, ec)) {
        m_rules = defaultSampleRules();
        if (!saveRulesToDiskLocked()) {
            LOG_WARN("TextExpander failed to persist initial sample rules file");
        }
        return;
    }

    try {
        std::ifstream ifs(m_rulesFilePath, std::ios::binary);
        if (!ifs.is_open()) {
            LOG_WARN("TextExpander could not open rules file; falling back to sample rules in memory");
            m_rules = defaultSampleRules();
            return;
        }
        std::string content((std::istreambuf_iterator<char>(ifs)), std::istreambuf_iterator<char>());
        if (content.empty()) {
            m_rules = defaultSampleRules();
            return;
        }

        const nlohmann::json parsed = nlohmann::json::parse(content);
        const nlohmann::json* listPtr = nullptr;
        if (parsed.is_array()) {
            listPtr = &parsed;
        } else if (parsed.is_object() && parsed.contains("rules") && parsed["rules"].is_array()) {
            listPtr = &parsed["rules"];
        }

        if (!listPtr) {
            LOG_WARN("TextExpander rules file has unexpected JSON root; keeping empty list");
            m_rules.clear();
            return;
        }

        m_rules.clear();
        for (const auto& item : *listPtr) {
            TextExpanderRule rule;
            if (!ruleFromJson(item, rule)) continue;
            std::string err;
            if (!validateRuleCandidate(rule, err)) continue;
            if (rule.id.empty()) {
                rule.id = generateRuleId();
            }
            m_rules.push_back(std::move(rule));
        }
    } catch (const std::exception& e) {
        LOG_ERROR("TextExpander failed to parse rules file: {}", e.what());
        m_rules.clear();
    }
}

bool TextExpanderManager::saveRulesToDiskLocked() const {
    if (m_rulesFilePath.empty()) return false;
    std::error_code ec;
    const auto parent = m_rulesFilePath.parent_path();
    if (!parent.empty()) {
        std::filesystem::create_directories(parent, ec);
    }

    nlohmann::json arr = nlohmann::json::array();
    for (const auto& rule : m_rules) {
        arr.push_back(ruleToJson(rule));
    }
    const nlohmann::json doc = {
        {"version", 1},
        {"rules", std::move(arr)},
    };
    const std::string serialized = doc.dump(2, ' ', false, nlohmann::json::error_handler_t::replace);
    return tools3000::core::WinUtils::atomicWriteFileWithFlush(m_rulesFilePath.wstring(), serialized);
}

void TextExpanderManager::syncMatcherRulesLocked() {
    std::lock_guard matcherLock(m_matcherMutex);
    m_matcher.setRules(m_rules);
}

void TextExpanderManager::startRuntimeWorkers() {
    std::lock_guard lifecycleLock(m_lifecycleMutex);

    if (m_mouseActivitySubId == 0) {
        m_mouseActivitySubId = tools3000::core::EventBus::instance().subscribe<tools3000::core::MouseActivityEvent>(
            [this](const tools3000::core::MouseActivityEvent& ev) {
                if (ev.button >= 0) {
                    m_mouseClicked.store(true, std::memory_order_relaxed);
                }
            });
    }

    if (!m_workerThread.joinable()) {
        {
            std::lock_guard jobLock(m_jobMutex);
            if (!m_jobWakeEvent) {
                m_jobWakeEvent = CreateEventW(nullptr, TRUE, FALSE, nullptr);
            } else {
                ResetEvent(m_jobWakeEvent);
            }
        }
        m_workerRunning.store(true, std::memory_order_release);
        m_workerThread = std::thread([this]() { expansionWorkerLoop(); });
    }

    m_lastCheckedHwnd = nullptr;
    m_lastCheckedPolicyEpoch = 0;
    m_lastHwndExcluded = false;
    m_lastHwndExeLower.clear();
    m_lastKeyTickMs = 0;
    m_mouseClicked.store(false, std::memory_order_release);
    m_foregroundDirty.store(true, std::memory_order_release);

    // 统一复用宿主唯一高优先级 KeyboardHook 独立输入线程，彻底消除进程内第 2 条 WH_KEYBOARD_LL 钩子
    auto& kbHook = tools3000::core::KeyboardHook::instance();
    tools3000::core::InputArbitrator::instance().setKeyboardSlot(
        tools3000::core::KeyboardSlotId::TextExpanderObserve,
        [this](const KBDLLHOOKSTRUCT& data, WPARAM wParam, tools3000::core::ModKey) -> bool {
            if ((wParam == WM_KEYDOWN || wParam == WM_SYSKEYDOWN) &&
                m_enabled.load(std::memory_order_acquire) &&
                !m_expanding.load(std::memory_order_acquire) &&
                (data.flags & LLKHF_INJECTED) == 0 &&
                data.dwExtraInfo != kInjectedExtraInfoTag) {
                return handleLowLevelKeyDown(data);
            }
            return false;
        });
    if (!kbHook.isInstalled()) {
        if (!kbHook.install()) {
            LOG_ERROR("TextExpander failed to ensure shared KeyboardHook active");
        }
    }
}

void TextExpanderManager::stopRuntimeWorkers() {
    std::thread workerToJoin;
    uint64_t subToUnsub = 0;

    // 优先解除共享 KeyboardHook 观察者绑定，避免新按键进入
    tools3000::core::InputArbitrator::instance().clearKeyboardSlot(
        tools3000::core::KeyboardSlotId::TextExpanderObserve);

    {
        std::lock_guard lifecycleLock(m_lifecycleMutex);
        subToUnsub = m_mouseActivitySubId;
        m_mouseActivitySubId = 0;

        {
            std::lock_guard jobLock(m_jobMutex);
            m_workerRunning.store(false, std::memory_order_release);
            m_jobQueue.clear();
            if (m_jobWakeEvent) {
                SetEvent(m_jobWakeEvent);
            }
        }
        const DWORD workerTid = m_workerThreadId.load(std::memory_order_acquire);
        if (workerTid != 0) {
            (void)PostThreadMessageW(workerTid, WM_NULL, 0, 0);
        }
        if (m_workerThread.joinable()) {
            workerToJoin = std::move(m_workerThread);
        }
    }

    if (subToUnsub != 0) {
        tools3000::core::EventBus::instance().unsubscribeAndWait(subToUnsub);
    }
    if (workerToJoin.joinable()) {
        workerToJoin.join();
    }

    HANDLE evToClose = nullptr;
    {
        std::lock_guard lifecycleLock(m_lifecycleMutex);
        if (!m_workerThread.joinable()) {
            std::lock_guard jobLock(m_jobMutex);
            evToClose = m_jobWakeEvent;
            m_jobWakeEvent = nullptr;
        }
    }
    if (evToClose) {
        CloseHandle(evToClose);
    }
}

void TextExpanderManager::notifyForegroundChanged() {
    if (!m_enabled.load(std::memory_order_acquire)) {
        return;
    }
    handleForegroundChanged();
}

void TextExpanderManager::handleForegroundChanged() {
    m_foregroundDirty.store(true, std::memory_order_release);
    std::lock_guard lock(m_matcherMutex);
    m_matcher.clear();
}

bool TextExpanderManager::isProcessExcluded(const std::string& lowerExeName) const {
    if (lowerExeName.empty()) return false;
    std::lock_guard lock(m_stateMutex);
    if (m_settings.autoExcludeSensitiveApps) {
        const auto& defaults = defaultSensitiveProcesses();
        if (std::find(defaults.begin(), defaults.end(), lowerExeName) != defaults.end()) {
            return true;
        }
    }
    return std::find(
               m_settings.excludedProcesses.begin(),
               m_settings.excludedProcesses.end(),
               lowerExeName) != m_settings.excludedProcesses.end();
}

bool TextExpanderManager::evaluateForegroundWindowPolicy(HWND fgHwnd, std::string& outExeLower) {
    outExeLower.clear();
    if (!fgHwnd || !IsWindow(fgHwnd)) {
        return false;
    }

    DWORD pid = 0;
    GetWindowThreadProcessId(fgHwnd, &pid);

    const std::string exeName = tools3000::core::WinUtils::getProcessNameFromWindow(fgHwnd);
    if (!exeName.empty()) {
        outExeLower = normalizeRuleAppName(exeName);
    }

    // 始终放行 Tools3000 自身进程，确保设置页“实时体验沙盒输入框”可直接试敲展开
    if (pid == GetCurrentProcessId()) {
        return false;
    }

    if (outExeLower.empty()) return false;
    return isProcessExcluded(outExeLower);
}

bool TextExpanderManager::evaluateForegroundWindowExcluded(HWND fgHwnd) {
    std::string ignoredExe;
    return evaluateForegroundWindowPolicy(fgHwnd, ignoredExe);
}

bool TextExpanderManager::handleLowLevelKeyDown(const KBDLLHOOKSTRUCT& data) {
    // 1. 快捷键录制态、全屏游戏静默态或远控直通态自动让位并清空缓冲
    auto& hk = tools3000::core::HotkeyManager::instance();
    if (hk.isPaused() || hk.isFullscreenSuspended() || hk.isRemoteSuspended()) {
        std::lock_guard lock(m_matcherMutex);
        m_matcher.clear();
        return false;
    }

    const DWORD vk = data.vkCode;
    if (isModifierVirtualKey(vk)) {
        return false;
    }

    // 2. 检测鼠标点击、窗口切换、或长时间打字停顿，及时清空旧缓冲防串词
    //    同时仅查询一次前景进程名并缓存 m_lastHwndExeLower，零重复 Win32 查询！
    //    全局敏感保护（11 个密码管理器/UAC）与全局 excludedProcesses 始终拥有最高一票否决权。
    const HWND fg = GetForegroundWindow();
    const uint64_t currentEpoch = m_policyEpoch.load(std::memory_order_acquire);
    const ULONGLONG nowTick = GetTickCount64();

    bool resetBuffer = m_mouseClicked.exchange(false, std::memory_order_acq_rel);
    if (m_foregroundDirty.exchange(false, std::memory_order_acq_rel) || fg != m_lastCheckedHwnd) {
        resetBuffer = true;
        m_lastCheckedHwnd = fg;
        m_lastCheckedPolicyEpoch = currentEpoch;
        m_lastHwndExcluded = evaluateForegroundWindowPolicy(fg, m_lastHwndExeLower);
    } else if (m_lastCheckedPolicyEpoch != currentEpoch) {
        m_lastCheckedPolicyEpoch = currentEpoch;
        m_lastHwndExcluded = evaluateForegroundWindowPolicy(fg, m_lastHwndExeLower);
    }

    if (m_lastKeyTickMs != 0 && (nowTick - m_lastKeyTickMs) > kTypingIdleResetMs) {
        resetBuffer = true;
    }
    m_lastKeyTickMs = nowTick;

    if (resetBuffer) {
        std::lock_guard lock(m_matcherMutex);
        m_matcher.clear();
    }

    if (m_lastHwndExcluded) {
        return false;
    }

    // 3. 修饰键组合检测（Ctrl / Alt / Win 快捷键清空缓冲；兼容欧洲键盘 AltGr = Ctrl+Alt）
    const bool ctrlDown = (GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0;
    const bool altDown = (GetAsyncKeyState(VK_MENU) & 0x8000) != 0;
    const bool winDown = ((GetAsyncKeyState(VK_LWIN) & 0x8000) != 0) ||
                         ((GetAsyncKeyState(VK_RWIN) & 0x8000) != 0);
    const bool isAltGr = ctrlDown && altDown && !winDown;
    if (winDown || ((ctrlDown || altDown) && !isAltGr)) {
        std::lock_guard lock(m_matcherMutex);
        m_matcher.clear();
        return false;
    }

    // 4. 退格修正与导航/控制键清空
    if (vk == VK_BACK) {
        std::lock_guard lock(m_matcherMutex);
        m_matcher.backspace();
        return false;
    }
    if (isNavigationOrResetKey(vk)) {
        std::lock_guard lock(m_matcherMutex);
        m_matcher.clear();
        return false;
    }

    // 5. 虚拟键码 -> Unicode 字符无副作用翻译（ToUnicodeEx flags=0x04 不破坏死键状态）
    wchar_t translated[4]{};
    int translatedLen = 0;

    if (vk == VK_SPACE) {
        translated[0] = L' ';
        translatedLen = 1;
    } else if (vk == VK_TAB) {
        translated[0] = L'\t';
        translatedLen = 1;
    } else if (vk == VK_RETURN) {
        translated[0] = L'\n';
        translatedLen = 1;
    } else {
        BYTE keyState[256]{};
        if ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) keyState[VK_SHIFT] = 0x80;
        if ((GetAsyncKeyState(VK_LSHIFT) & 0x8000) != 0) keyState[VK_LSHIFT] = 0x80;
        if ((GetAsyncKeyState(VK_RSHIFT) & 0x8000) != 0) keyState[VK_RSHIFT] = 0x80;
        if ((GetKeyState(VK_CAPITAL) & 0x0001) != 0) keyState[VK_CAPITAL] = 0x01;
        if (isAltGr) {
            keyState[VK_CONTROL] = 0x80;
            keyState[VK_MENU] = 0x80;
            keyState[VK_RMENU] = 0x80;
        }
        const DWORD fgTid = fg ? GetWindowThreadProcessId(fg, nullptr) : 0;
        const HKL hkl = GetKeyboardLayout(fgTid);
        translatedLen = ToUnicodeEx(
            static_cast<UINT>(vk),
            static_cast<UINT>(data.scanCode),
            keyState,
            translated,
            static_cast<int>(std::size(translated)),
            0x04u,
            hkl);
    }

    if (translatedLen <= 0) {
        return false;
    }

    std::optional<MatchResult> match;
    {
        std::lock_guard lock(m_matcherMutex);
        for (int i = 0; i < translatedLen; ++i) {
            match = m_matcher.pushChar(translated[i], m_lastHwndExeLower);
            if (match.has_value()) {
                break;
            }
        }
    }

    if (!match.has_value()) {
        return false;
    }

    bool restoreClip = true;
    {
        std::lock_guard stateLock(m_stateMutex);
        restoreClip = m_settings.restoreClipboard;
    }

    // Delimiter 模式下仅同步吞掉 Tab / Enter（杜绝表单跳焦、提前提交或发消息）；
    // Space 保持放行，避免误吞中文/日文 IME 候选词空格选词。
    const bool consumeDelimiter =
        match->triggeredByDelimiter && (vk == VK_TAB || vk == VK_RETURN);

    ExpansionJob job;
    job.ruleId = match->rule.id;
    job.rule = match->rule;
    job.delimiterConsumed = consumeDelimiter;
    job.eraseCount = TextExpanderMatcher::computeEffectiveEraseCount(*match, consumeDelimiter);
    job.replacementW = detail::utf8ToUtf16(match->rule.replacement);
    job.matchedTextW = match->matchedText;
    job.capturesW = match->captures;
    job.restoreClipboard = restoreClip;
    job.triggeredByDelimiter = match->triggeredByDelimiter;
    job.keepDelimiter = match->rule.keepDelimiter;
    job.delimiterChar = match->delimiterChar;
    job.targetFgHwnd = fg;

    {
        std::lock_guard jobLock(m_jobMutex);
        if (m_jobQueue.size() < kMaxPendingJobs) {
            m_jobQueue.push_back(std::move(job));
        }
        if (m_jobWakeEvent) {
            SetEvent(m_jobWakeEvent);
        }
    }
    return consumeDelimiter;
}

void TextExpanderManager::pumpWorkerMessagesFor(
    DWORD durationMs, const std::function<bool()>& stopEarly) {
    m_clipOwner.pumpMessagesFor(durationMs, stopEarly);
}

void TextExpanderManager::ensurePendingClipboardBypassActive() noexcept {
    if (!m_pendingBypassActive) {
        tools3000::clipboard::ClipboardManager::instance().beginInternalClipboardBypass();
        m_pendingBypassActive = true;
    }
}

void TextExpanderManager::releasePendingClipboardBypass(DWORD seqToSuppress) noexcept {
    if (m_pendingBypassActive) {
        m_pendingBypassActive = false;
        tools3000::clipboard::ClipboardManager::instance().endInternalClipboardBypass(seqToSuppress);
    }
}

void TextExpanderManager::cancelPendingRestore(RestoreCancelReason reason) {
    const bool wasActive = m_pendingRestore.schedule.active;
    const uint64_t nowMs = GetTickCount64();
    const std::string ruleId = m_pendingRestore.schedule.ruleId;
    const bool consumed = m_pendingRestore.schedule.consumedByTarget;
    const uint64_t consumeMs = m_pendingRestore.schedule.consumeLatencyMs();
    const uint64_t restoreWaitMs = m_pendingRestore.schedule.elapsedSincePasteMs(nowMs);
    const bool inherited = m_pendingRestore.schedule.hasInheritedOriginalSnapshot;
    const DWORD expansionSeq = m_pendingRestore.expansionClipSeq;

    m_pendingRestore.schedule.reset();
    m_pendingRestore.originalSnapshot = ClipboardSnapshot{};
    m_pendingRestore.expansionClipSeq = 0;
    // 传入本轮展开写入时的 expansionSeq 而非 0，避免误抑制用户刚刚 Ctrl+C 产生的新剪贴板序列号
    releasePendingClipboardBypass(expansionSeq);

    if (wasActive) {
        LOG_DEBUG("TextExpander clipboard restore finished: ruleId={} restored=false cancelReason={} consumed={} consumeMs={} restoreWaitMs={} inheritedSnapshot={}",
                  ruleId, restoreCancelReasonName(reason), consumed, consumeMs, restoreWaitMs, inherited);
    }
}

void TextExpanderManager::completePendingRestoreSuccess(DWORD restoredSeq, bool onExit) {
    const uint64_t doneMs = GetTickCount64();
    LOG_DEBUG("TextExpander clipboard restore completed: ruleId={} restored=true consumed={} consumeMs={} restoreWaitMs={} inheritedSnapshot={} restoredSeq={} onExit={}",
              m_pendingRestore.schedule.ruleId,
              m_pendingRestore.schedule.consumedByTarget,
              m_pendingRestore.schedule.consumeLatencyMs(),
              m_pendingRestore.schedule.elapsedSincePasteMs(doneMs),
              m_pendingRestore.schedule.hasInheritedOriginalSnapshot,
              restoredSeq,
              onExit);
    m_pendingRestore.schedule.reset();
    m_pendingRestore.originalSnapshot = ClipboardSnapshot{};
    m_pendingRestore.expansionClipSeq = 0;
    releasePendingClipboardBypass(restoredSeq);
}

void TextExpanderManager::tryExecutePendingRestore() {
    if (!m_pendingRestore.schedule.active) return;
    if (m_clipOwner.isExternalOverwriteDetected()) {
        cancelPendingRestore(RestoreCancelReason::ExternalClipboardOverwrite);
        return;
    }
    if (m_clipOwner.isConsumedAfterPaste()) {
        (void)m_pendingRestore.schedule.markConsumed(m_clipOwner.consumedAtTickMs());
    }
    if (!m_pendingRestore.schedule.isReadyToRestore(GetTickCount64())) return;

    DWORD restoredSeq = 0;
    bool postponed = false;
    bool nonceMismatch = false;
    bool externalOverwrite = false;
    const bool ok = m_clipOwner.restoreSnapshotIfNonceMatches(
        m_pendingRestore.originalSnapshot, m_pendingRestore.schedule.nonce,
        /*postponeOnFreshConsume=*/true, restoredSeq, &postponed, &nonceMismatch, &externalOverwrite);

    if (postponed) {
        if (m_clipOwner.isConsumedAfterPaste()) {
            (void)m_pendingRestore.schedule.markConsumed(m_clipOwner.consumedAtTickMs());
        }
        return;
    }
    if (externalOverwrite) { cancelPendingRestore(RestoreCancelReason::ExternalClipboardOverwrite); return; }
    if (nonceMismatch) { cancelPendingRestore(RestoreCancelReason::NonceMismatchAtRestore); return; }
    if (!ok) { cancelPendingRestore(RestoreCancelReason::RestoreWriteFailed); return; }
    completePendingRestoreSuccess(restoredSeq, false);
}

void TextExpanderManager::finalizePendingRestoreOnWorkerExit() {
    m_clipOwner.pumpPendingMessagesNow();
    if (!m_pendingRestore.schedule.active) {
        if (m_clipOwner.hasDeferredPayload()) (void)m_clipOwner.materializeDeferredIfOwned();
        releasePendingClipboardBypass(0);
        return;
    }
    if (m_clipOwner.isExternalOverwriteDetected()) {
        cancelPendingRestore(RestoreCancelReason::ExternalClipboardOverwrite);
        return;
    }
    DWORD restoredSeq = 0;
    bool nonceMismatch = false;
    bool externalOverwrite = false;
    if (m_clipOwner.restoreSnapshotIfNonceMatches(
            m_pendingRestore.originalSnapshot, m_pendingRestore.schedule.nonce,
            /*postponeOnFreshConsume=*/false, restoredSeq, nullptr, &nonceMismatch, &externalOverwrite)) {
        completePendingRestoreSuccess(restoredSeq, true);
        return;
    }
    if (m_clipOwner.hasDeferredPayload()) (void)m_clipOwner.materializeDeferredIfOwned();
    cancelPendingRestore(externalOverwrite ? RestoreCancelReason::ExternalClipboardOverwrite
                         : (nonceMismatch ? RestoreCancelReason::NonceMismatchAtRestore
                                          : RestoreCancelReason::WorkerStopping));
}

void TextExpanderManager::expansionWorkerLoop() {
    m_workerThreadId.store(GetCurrentThreadId(), std::memory_order_release);
    if (!m_clipOwner.create()) {
        LOG_WARN("TextExpander: failed to create HWND_MESSAGE clipboard owner (err={})", GetLastError());
    }

    while (m_workerRunning.load(std::memory_order_acquire)) {
        m_clipOwner.pumpPendingMessagesNow();
        if (m_pendingRestore.schedule.active) tryExecutePendingRestore();

        ExpansionJob job;
        bool hasJob = false;
        HANDLE wakeHandle = nullptr;
        {
            std::lock_guard lock(m_jobMutex);
            if (!m_workerRunning.load(std::memory_order_acquire)) break;
            if (!m_jobQueue.empty()) {
                job = std::move(m_jobQueue.front());
                m_jobQueue.pop_front();
                hasJob = true;
            } else {
                wakeHandle = m_jobWakeEvent;
                if (wakeHandle) ResetEvent(wakeHandle);
            }
        }
        if (hasJob) {
            executeExpansionJob(job);
            continue;
        }

        DWORD timeoutMs = INFINITE;
        if (m_pendingRestore.schedule.active) {
            const uint64_t rem = m_pendingRestore.schedule.remainingWaitMs(GetTickCount64());
            if (rem == 0u) continue;
            timeoutMs = static_cast<DWORD>((std::min<uint64_t>)(rem, 60000u));
        }
        if (wakeHandle) {
            (void)MsgWaitForMultipleObjectsEx(1, &wakeHandle, timeoutMs, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        } else {
            (void)MsgWaitForMultipleObjectsEx(
                0, nullptr, (timeoutMs == INFINITE) ? 50u : timeoutMs, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }

    finalizePendingRestoreOnWorkerExit();
    m_clipOwner.destroy();
    m_workerThreadId.store(0, std::memory_order_release);
}

void TextExpanderManager::executeExpansionJob(const ExpansionJob& job) {
    auto pumpWaitFn = [this](DWORD ms) { pumpWorkerMessagesFor(ms); };

    m_clipOwner.pumpPendingMessagesNow();
    if (m_pendingRestore.schedule.active && m_clipOwner.isExternalOverwriteDetected()) {
        cancelPendingRestore(RestoreCancelReason::ExternalClipboardOverwrite);
    }

    // 1. 若触发分隔键已被钩子同步吞掉，仅需极短 4ms 确保触发词尾字符入队；否则让步 12ms 等待尾字符落地，再等待修饰键自然抬起
    pumpWorkerMessagesFor(job.delimiterConsumed ? 4u : 12u);
    waitModifiersReleased(120u, pumpWaitFn);

    // 2. 原始用户剪贴板快照获取（连发短语时直接继承挂起中的最原始快照 S0，严防误捕第 1 条短语）
    ClipboardSnapshot originalSnapshot{};
    bool inheritedOriginalSnapshot = false;
    auto acquireOrInheritOriginalSnapshot = [&]() -> bool {
        if (originalSnapshot.captured) {
            return true;
        }
        if (m_pendingRestore.schedule.active) {
            m_clipOwner.pumpPendingMessagesNow();
            const bool prevNonceValid =
                !m_clipOwner.isExternalOverwriteDetected() &&
                m_clipOwner.probeNonceMatches(m_pendingRestore.schedule.nonce);
            if (PendingRestoreSchedule::shouldInheritOriginalSnapshot(
                    m_pendingRestore.schedule.active, prevNonceValid)) {
                originalSnapshot = m_pendingRestore.originalSnapshot;
                inheritedOriginalSnapshot = true;
                return originalSnapshot.captured;
            }
            cancelPendingRestore(
                m_clipOwner.isExternalOverwriteDetected()
                    ? RestoreCancelReason::ExternalClipboardOverwrite
                    : RestoreCancelReason::NonceMismatchAtRestore);
        }
        originalSnapshot = captureClipboardSnapshot();
        return originalSnapshot.captured;
    };

    const bool needsClipboardInput = ruleNeedsClipboardInput(job.rule, job.replacementW);
    if (needsClipboardInput) {
        (void)acquireOrInheritOriginalSnapshot();
    }

    // 3. 事务前置求值：先完成动态宏或 Lua/外部脚本求值并确认成功非空，再执行任何退格与粘贴，
    //    彻底杜绝脚本报错或空返回时吞掉用户刚输入的触发词。
    const std::wstring_view clipView = originalSnapshot.captured
        ? std::wstring_view(originalSnapshot.plainText)
        : std::wstring_view{};
    const ScriptExpansionResult eval = evaluateRuleExpansion(
        job.rule, job.matchedTextW, job.capturesW, clipView);

    if (!eval.success) {
        LOG_WARN("TextExpander expansion aborted without erasing trigger for rule '{}': {}",
                 job.ruleId, eval.error.empty() ? "empty_output" : eval.error);
        return;
    }

    // 若脚本耗时较长期间用户已切换至其它前台窗口，安全放弃退格粘贴，防止污染错误窗口
    if (job.rule.contentMode != ContentMode::Text &&
        eval.elapsedMs >= kScriptForegroundGuardThresholdMs &&
        job.targetFgHwnd && IsWindow(job.targetFgHwnd)) {
        const HWND currentFg = GetForegroundWindow();
        if (currentFg && currentFg != job.targetFgHwnd) {
            LOG_WARN("TextExpander skipped script paste because foreground window changed during execution (rule='{}', elapsedMs={})",
                     job.ruleId, eval.elapsedMs);
            return;
        }
    }

    ExpandedOutput expanded;
    expanded.text = eval.outputW;
    expanded.moveLeftSteps = eval.moveLeftSteps;
    if (job.triggeredByDelimiter && job.keepDelimiter && job.delimiterChar != L'\0') {
        expanded.text.push_back(job.delimiterChar);
        if (expanded.moveLeftSteps > 0) {
            expanded.moveLeftSteps += 1;
        }
    }

    // 4. 仅在实际按键/粘贴投递临界区挂起键盘观察，还原等待彻底解耦到工作线程异步消息循环
    bool usedClipboardPath = false;
    bool useDelayedRendering = false;
    bool shouldArmPendingRestore = false;
    uint64_t expansionNonce = 0;
    uint64_t pasteDispatchedMs = 0;
    DWORD expansionClipSeq = 0;

    {
        struct ExpandingGuard {
            std::atomic<bool>& flag;
            explicit ExpandingGuard(std::atomic<bool>& f) : flag(f) {
                flag.store(true, std::memory_order_release);
            }
            ~ExpandingGuard() {
                flag.store(false, std::memory_order_release);
            }
        } guard(m_expanding);

        // 双路径无痕投递（方案 A：纯 ASCII 短串零剪贴板直注；中文/长文本/多行采用真实 HWND_MESSAGE 延迟渲染握手 + 异步无损还原）
        if (TextExpanderMatcher::isFastDirectUnicodeCandidate(expanded.text)) {
            sendDirectUnicodeExpansion(job.eraseCount, expanded.text, expanded.moveLeftSteps, pumpWaitFn);
            LOG_DEBUG(
                "TextExpander delivered: ruleId={} delivery=direct eraseCount={} moveLeft={} chars={}",
                job.ruleId, job.eraseCount, expanded.moveLeftSteps, expanded.text.size());
        } else {
            usedClipboardPath = true;
            if (job.restoreClipboard) {
                if (inheritedOriginalSnapshot) {
                    // 若脚本/模板求值耗时期间用户已按 Ctrl+C 覆盖剪贴板，放弃旧 S0 并重新捕获用户最新剪贴板
                    m_clipOwner.pumpPendingMessagesNow();
                    if (m_clipOwner.isExternalOverwriteDetected() ||
                        (m_pendingRestore.schedule.active &&
                         !m_clipOwner.probeNonceMatches(m_pendingRestore.schedule.nonce))) {
                        cancelPendingRestore(
                            m_clipOwner.isExternalOverwriteDetected()
                                ? RestoreCancelReason::ExternalClipboardOverwrite
                                : RestoreCancelReason::NonceMismatchAtRestore);
                        originalSnapshot = ClipboardSnapshot{};
                        inheritedOriginalSnapshot = false;
                    }
                }
                (void)acquireOrInheritOriginalSnapshot();
            } else if (m_pendingRestore.schedule.active) {
                cancelPendingRestore(RestoreCancelReason::SupersededByNewExpansion);
            }

            useDelayedRendering = job.restoreClipboard && originalSnapshot.captured && m_clipOwner.isValid();
            expansionNonce = g_textExpanderClipboardNonce.fetch_add(1, std::memory_order_acq_rel) + 1;

            bool openedEphemeralBypass = false;
            if (useDelayedRendering) {
                ensurePendingClipboardBypassActive();
            } else {
                tools3000::clipboard::ClipboardManager::instance().beginInternalClipboardBypass();
                openedEphemeralBypass = true;
            }

            bool wroteClip = false;
            if (m_clipOwner.isValid()) {
                wroteClip = m_clipOwner.writeUnicodeWithNonce(
                    expanded.text, expansionNonce, useDelayedRendering, &expansionClipSeq);
            } else {
                wroteClip = writeExpansionToClipboardWithNonce(expanded.text, expansionNonce);
                if (wroteClip) {
                    expansionClipSeq = GetClipboardSequenceNumber();
                }
            }

            if (openedEphemeralBypass) {
                tools3000::clipboard::ClipboardManager::instance().endInternalClipboardBypass(expansionClipSeq);
            }

            if (wroteClip) {
                if (job.eraseCount > 0) {
                    sendBackspaces(job.eraseCount);
                    const uint32_t postBackspaceMs = computePostBackspaceDelayMs(job.eraseCount);
                    if (postBackspaceMs > 0) {
                        pumpWorkerMessagesFor(postBackspaceMs);
                    }
                }

                sendPasteShortcutForWindow(
                    job.targetFgHwnd,
                    pumpWaitFn,
                    [this, &pasteDispatchedMs]() {
                        pasteDispatchedMs = GetTickCount64();
                        m_clipOwner.markPasteDispatched(pasteDispatchedMs);
                    });
                if (pasteDispatchedMs == 0) {
                    pasteDispatchedMs = GetTickCount64();
                    m_clipOwner.markPasteDispatched(pasteDispatchedMs);
                }

                if (expanded.moveLeftSteps > 0) {
                    if (useDelayedRendering) {
                        pumpWorkerMessagesFor(kCursorLeftMaxWaitForConsumeMs, [this]() {
                            return !m_workerRunning.load(std::memory_order_acquire) ||
                                   m_clipOwner.isConsumedAfterPaste() ||
                                   m_clipOwner.isExternalOverwriteDetected();
                        });
                    }
                    if (m_workerRunning.load(std::memory_order_acquire)) {
                        pumpWorkerMessagesFor(kCursorLeftPostConsumeSettleMs, [this]() {
                            return !m_workerRunning.load(std::memory_order_acquire);
                        });
                        sendLeftArrows(expanded.moveLeftSteps);
                    }
                } else if (useDelayedRendering) {
                    m_clipOwner.pumpPendingMessagesNow();
                }

                shouldArmPendingRestore = useDelayedRendering;
            } else {
                if (useDelayedRendering && !m_pendingRestore.schedule.active) {
                    releasePendingClipboardBypass(0);
                }
                LOG_WARN("TextExpander clipboard locked during paste; falling back to Unicode input");
                sendDirectUnicodeExpansion(job.eraseCount, expanded.text, expanded.moveLeftSteps, pumpWaitFn);
            }
        }
    }

    // 5. 登记异步延迟还原调度状态并输出可观测性日志（此时 m_expanding 已释放，绝不阻塞后续连续输入）
    if (usedClipboardPath && shouldArmPendingRestore) {
        if (m_clipOwner.isExternalOverwriteDetected()) {
            m_pendingRestore.originalSnapshot = ClipboardSnapshot{};
            m_pendingRestore.schedule.reset();
            m_pendingRestore.expansionClipSeq = expansionClipSeq;
            releasePendingClipboardBypass(expansionClipSeq);
            LOG_DEBUG("TextExpander delivered: ruleId={} delivery=clipboard delayedRender=true inheritedSnapshot={} eraseCount={} moveLeft={} consumed={} consumeMs=0 restoreScheduled=false cancelReason={}",
                      job.ruleId, inheritedOriginalSnapshot, job.eraseCount, expanded.moveLeftSteps,
                      m_clipOwner.isConsumedAfterPaste(),
                      restoreCancelReasonName(RestoreCancelReason::ExternalClipboardOverwrite));
        } else {
            const bool consumedNow = m_clipOwner.isConsumedAfterPaste();
            m_pendingRestore.originalSnapshot = std::move(originalSnapshot);
            m_pendingRestore.expansionClipSeq = expansionClipSeq;
            m_pendingRestore.schedule.arm(
                job.ruleId, expansionNonce, pasteDispatchedMs,
                consumedNow, consumedNow ? m_clipOwner.consumedAtTickMs() : 0u, inheritedOriginalSnapshot);
            LOG_DEBUG("TextExpander delivered: ruleId={} delivery=clipboard delayedRender=true inheritedSnapshot={} eraseCount={} moveLeft={} consumed={} consumeMs={} prePasteRendered={} restoreScheduled=true",
                      job.ruleId, inheritedOriginalSnapshot, job.eraseCount, expanded.moveLeftSteps,
                      consumedNow, m_pendingRestore.schedule.consumeLatencyMs(), m_clipOwner.wasRenderedBeforePaste());
        }
    } else if (usedClipboardPath) {
        LOG_DEBUG("TextExpander delivered: ruleId={} delivery=clipboard delayedRender=false inheritedSnapshot={} eraseCount={} moveLeft={} consumed=false consumeMs=0 restoreScheduled=false",
                  job.ruleId, inheritedOriginalSnapshot, job.eraseCount, expanded.moveLeftSteps);
    }

    // 6. 递增规则命中计数并持久化通知前端（前后泵消息，避免写盘抖动影响目标应用 WM_RENDERFORMAT 响应）
    m_clipOwner.pumpPendingMessagesNow();
    tools3000::core::StatsManager::instance().recordFeatureUsage("use_te");
    recordRuleHitAndNotify(job.ruleId);
    m_clipOwner.pumpPendingMessagesNow();
}

void TextExpanderManager::recordRuleHitAndNotify(const std::string& ruleId) {
    if (ruleId.empty()) return;

    uint32_t nextHitCount = 0;
    bool found = false;
    {
        std::lock_guard lock(m_stateMutex);
        for (auto& r : m_rules) {
            if (r.id == ruleId) {
                ++r.hitCount;
                nextHitCount = r.hitCount;
                found = true;
                break;
            }
        }
        if (found) {
            syncMatcherRulesLocked();
            (void)saveRulesToDiskLocked();
        }
    }

    if (!found) return;

    tools3000::core::MessageBridge::instance().pushEvent("textExpander:ruleHit", {
        {"id", ruleId},
        {"hitCount", nextHitCount},
    });

    std::function<void(const std::string&, uint32_t)> cb;
    {
        std::lock_guard cbLock(m_callbackMutex);
        cb = m_onRuleExpanded;
    }
    if (cb) {
        cb(ruleId, nextHitCount);
    }
}

void TextExpanderManager::pushStateChangedEvents(bool enabled) const {
    auto& mb = tools3000::core::MessageBridge::instance();
    mb.pushEvent("textExpander:stateChanged", {{"enabled", enabled}});
    mb.pushEvent("plugins:changed", {{"id", "text_expander"}, {"enabled", enabled}});
}

std::string TextExpanderManager::generateRuleId() {
    static std::atomic<uint64_t> s_seq{1};
    const auto nowMs = std::chrono::duration_cast<std::chrono::milliseconds>(
        std::chrono::system_clock::now().time_since_epoch()).count();
    const uint64_t seq = s_seq.fetch_add(1, std::memory_order_relaxed);
    std::ostringstream oss;
    oss << "rule_" << nowMs << "_" << seq;
    return oss.str();
}

bool TextExpanderManager::isSafeRestorableClipboardFormat(
    UINT format,
    bool hasUnicodeText,
    UINT nonceFormat) noexcept {
    if (format == 0) return false;
    if (nonceFormat != 0 && format == nonceFormat) return false;

    // 跳过不可跨所有权复用的 GDI/显示/私有句柄格式
    if (format == CF_BITMAP ||
        format == CF_METAFILEPICT ||
        format == CF_PALETTE ||
        format == CF_ENHMETAFILE ||
        format == CF_OWNERDISPLAY ||
        (format >= CF_DSPTEXT && format <= CF_DSPENHMETAFILE) ||
        (format >= CF_PRIVATEFIRST && format <= CF_PRIVATELAST) ||
        (format >= CF_GDIOBJFIRST && format <= CF_GDIOBJLAST)) {
        return false;
    }

    // 已有 CF_UNICODETEXT 时跳过系统自动合成的 ANSI/OEM/LOCALE，避免多此一举干扰序列号
    if (hasUnicodeText && (format == CF_TEXT || format == CF_OEMTEXT || format == CF_LOCALE)) {
        return false;
    }

    return true;
}

TextExpanderManager::ClipboardSnapshot TextExpanderManager::captureClipboardSnapshot() {
    ClipboardSnapshot snap{};
    tools3000::core::ScopedClipboardSession clipSession;
    if (!clipSession.open(nullptr, 12, 10)) {
        LOG_WARN("TextExpander: failed to open clipboard for snapshot capture");
        return snap;
    }

    const auto& fmt = detail::PrivateClipboardFormats::get();
    const int totalFormats = CountClipboardFormats();
    if (totalFormats <= 0) {
        snap.captured = true;
        snap.wasEmpty = true;
        return snap;
    }

    const bool hasUnicode = IsClipboardFormatAvailable(CF_UNICODETEXT) != FALSE;
    if (hasUnicode) {
        if (HANDLE hText = GetClipboardData(CF_UNICODETEXT)) {
            if (const auto* raw = static_cast<const wchar_t*>(GlobalLock(hText))) {
                snap.plainText.assign(raw);
                GlobalUnlock(hText);
            }
        }
    }

    // 按高价值格式优先顺序排列（确保文字/文件/截图/富文本/原始隐私标志优先于超大私有载荷进入配额）
    std::vector<UINT> orderedFormats;
    std::vector<UINT> otherFormats;
    auto pushIfAvailable = [&](UINT f) {
        if (f != 0 && IsClipboardFormatAvailable(f) &&
            isSafeRestorableClipboardFormat(f, hasUnicode, fmt.textExpanderNonce)) {
            if (std::find(orderedFormats.begin(), orderedFormats.end(), f) == orderedFormats.end()) {
                orderedFormats.push_back(f);
            }
        }
    };

    pushIfAvailable(CF_UNICODETEXT);
    pushIfAvailable(CF_HDROP);
    pushIfAvailable(fmt.png);
    pushIfAvailable(fmt.html);
    pushIfAvailable(fmt.rtf);
    pushIfAvailable(CF_DIBV5);
    pushIfAvailable(CF_DIB);
    pushIfAvailable(fmt.excludeMonitor);
    pushIfAvailable(fmt.canIncludeHistory);
    pushIfAvailable(fmt.viewerIgnore);

    for (UINT f = EnumClipboardFormats(0); f != 0; f = EnumClipboardFormats(f)) {
        if (!isSafeRestorableClipboardFormat(f, hasUnicode, fmt.textExpanderNonce)) {
            continue;
        }
        if (std::find(orderedFormats.begin(), orderedFormats.end(), f) == orderedFormats.end()) {
            otherFormats.push_back(f);
        }
    }
    orderedFormats.insert(orderedFormats.end(), otherFormats.begin(), otherFormats.end());

    size_t totalBytes = 0;
    for (UINT f : orderedFormats) {
        HANDLE hData = GetClipboardData(f);
        if (!hData) continue;
        const SIZE_T rawSize = GlobalSize(hData);
        if (rawSize == 0) continue;
        if (rawSize > kMaxSingleClipboardBlobBytes ||
            totalBytes + rawSize > kMaxTotalClipboardSnapshotBytes) {
            snap.truncatedBySizeLimit = true;
            continue;
        }
        const void* ptr = GlobalLock(hData);
        if (!ptr) continue;
        ClipboardFormatBlob blob{};
        blob.format = f;
        blob.bytes.resize(static_cast<size_t>(rawSize));
        std::memcpy(blob.bytes.data(), ptr, static_cast<size_t>(rawSize));
        GlobalUnlock(hData);
        totalBytes += static_cast<size_t>(rawSize);
        snap.blobs.push_back(std::move(blob));
    }

    snap.captured = !snap.blobs.empty() || !snap.plainText.empty();
    return snap;
}

bool TextExpanderManager::writeExpansionToClipboardWithNonce(const std::wstring& text, uint64_t nonce) {
    detail::TemporaryClipboardOwner tempOwner;
    if (!tempOwner) {
        return false;
    }

    tools3000::core::ScopedClipboardSession clipSession;
    if (!clipSession.open(tempOwner.hwnd(), 15, 10)) {
        return false;
    }

    if (EmptyClipboard() == FALSE) {
        return false;
    }

    const size_t bytes = (text.size() + 1) * sizeof(wchar_t);
    if (!detail::setClipboardBytesFormat(CF_UNICODETEXT, text.c_str(), bytes)) {
        return false;
    }

    // 写入全部三项 Windows 官方隐私排除标记（防止系统 Win+V 录入临时短语）与唯一 Nonce 指纹
    const auto& fmt = detail::PrivateClipboardFormats::get();
    (void)detail::setClipboardDwordFormat(fmt.excludeMonitor, 1u);
    (void)detail::setClipboardDwordFormat(fmt.canIncludeHistory, 0u);
    (void)detail::setClipboardDwordFormat(fmt.viewerIgnore, 0u);
    if (fmt.textExpanderNonce != 0 && nonce != 0) {
        (void)detail::setClipboardBytesFormat(fmt.textExpanderNonce, &nonce, sizeof(nonce));
    }
    return true;
}

bool TextExpanderManager::restoreClipboardSnapshotIfNonceMatches(
    const ClipboardSnapshot& snapshot,
    uint64_t expectedNonce,
    DWORD& outRestoredSeq) {
    outRestoredSeq = 0;
    if (!snapshot.captured) {
        return false;
    }

    detail::TemporaryClipboardOwner tempOwner;
    if (!tempOwner) {
        return false;
    }

    // 稳健重试预算（最多 25 次 * 15ms = 375ms），防止目标软件刚完成 Ctrl+V 短暂持锁导致静默放弃还原
    bool restored = false;
    {
        tools3000::core::ScopedClipboardSession clipSession;
        if (!clipSession.open(tempOwner.hwnd(), 25, 15)) {
            LOG_WARN("TextExpander: failed to reopen clipboard for lossless snapshot restore");
            return false;
        }

        const auto& fmt = detail::PrivateClipboardFormats::get();
        if (!detail::clipboardNonceMatchesLocked(fmt.textExpanderNonce, expectedNonce)) {
            // 用户在粘贴等待窗口期内主动执行了新的 Ctrl+C：绝不覆盖用户新复制的内容
            LOG_DEBUG("TextExpander: skipped clipboard restore because user updated clipboard during paste window");
            return false;
        }

        if (EmptyClipboard() == FALSE) {
            LOG_WARN("TextExpander: EmptyClipboard failed while restoring snapshot");
            return false;
        }

        restored = detail::writeSnapshotContentsLocked(snapshot);
    }

    if (restored) {
        // 必须在 CloseClipboard() 之后读取最终序列号，确保 ClipboardManager 精准抑制本轮还原通知
        outRestoredSeq = GetClipboardSequenceNumber();
    }
    return restored;
}

void TextExpanderManager::waitModifiersReleased(
    DWORD maxWaitMs,
    const std::function<void(DWORD)>& waitFn) {
    const ULONGLONG deadline = GetTickCount64() + maxWaitMs;
    while (GetTickCount64() < deadline) {
        const bool anyMod =
            ((GetAsyncKeyState(VK_SHIFT) & 0x8000) != 0) ||
            ((GetAsyncKeyState(VK_CONTROL) & 0x8000) != 0) ||
            ((GetAsyncKeyState(VK_MENU) & 0x8000) != 0);
        if (!anyMod) {
            return;
        }
        if (waitFn) {
            waitFn(10u);
        } else {
            Sleep(10u);
        }
    }

    // 若超时仍按住 Shift（如用户敲大写触发词未及时抬手），发送防误触 KeyUp 保护
    std::vector<INPUT> release;
    if ((GetAsyncKeyState(VK_LSHIFT) & 0x8000) != 0) release.push_back(makeVkInput(VK_LSHIFT, true));
    if ((GetAsyncKeyState(VK_RSHIFT) & 0x8000) != 0) release.push_back(makeVkInput(VK_RSHIFT, true));
    if (!release.empty()) {
        SendInput(static_cast<UINT>(release.size()), release.data(), sizeof(INPUT));
    }
}

void TextExpanderManager::sendBackspaces(size_t count) {
    if (count == 0) return;
    std::vector<INPUT> inputs;
    inputs.reserve(count * 2);
    for (size_t i = 0; i < count; ++i) {
        inputs.push_back(makeVkInput(VK_BACK, false));
        inputs.push_back(makeVkInput(VK_BACK, true));
    }
    SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT));
}

void TextExpanderManager::sendDirectUnicodeExpansion(
    size_t backspaces,
    std::wstring_view text,
    size_t moveLeftSteps,
    const std::function<void(DWORD)>& waitFn) {
    auto waitStep = [&](DWORD ms) {
        if (ms == 0u) return;
        if (waitFn) {
            waitFn(ms);
        } else {
            Sleep(ms);
        }
    };

    // 分阶段投递，严禁将 VK_BACK 与 KEYEVENTF_UNICODE 混入同一次 SendInput 零间隔砸出，
    // 根治 Win10/Electron/浏览器输入框吞退格与字符乱序问题。
    // 阶段 1：先发送全部退格并按退格数自适应让步，待目标控件完成删字与选区刷新
    if (backspaces > 0) {
        sendBackspaces(backspaces);
        waitStep(computePostBackspaceDelayMs(backspaces));
    }

    // 阶段 2：独立构建并发送展开正文
    std::vector<INPUT> textInputs;
    textInputs.reserve(text.size() * 2);
    for (wchar_t ch : text) {
        if (ch == L'\r') continue;
        if (ch == L'\n') {
            textInputs.push_back(makeVkInput(VK_RETURN, false));
            textInputs.push_back(makeVkInput(VK_RETURN, true));
        } else if (ch == L'\t') {
            textInputs.push_back(makeVkInput(VK_TAB, false));
            textInputs.push_back(makeVkInput(VK_TAB, true));
        } else {
            textInputs.push_back(makeUnicodeInput(ch, false));
            textInputs.push_back(makeUnicodeInput(ch, true));
        }
    }
    if (!textInputs.empty()) {
        SendInput(static_cast<UINT>(textInputs.size()), textInputs.data(), sizeof(INPUT));
    }

    // 阶段 3：短暂让步 8ms 后独立发送 {{cursor}} 左移方向键
    if (moveLeftSteps > 0) {
        waitStep(8u);
        sendLeftArrows(moveLeftSteps);
    }
}

void TextExpanderManager::sendPasteShortcutForWindow(
    HWND targetFgHwnd,
    const std::function<void(DWORD)>& waitFn,
    const std::function<void()>& onBeforeMainKey) {
    auto waitStep = [&](DWORD ms) {
        if (ms == 0u) return;
        if (waitFn) {
            waitFn(ms);
        } else {
            Sleep(ms);
        }
    };

    using tools3000::clipboard::TerminalPasteKind;
    TerminalPasteKind termKind = TerminalPasteKind::NotTerminal;
    HWND hwnd = (targetFgHwnd && IsWindow(targetFgHwnd)) ? targetFgHwnd : GetForegroundWindow();
    if (hwnd && IsWindow(hwnd)) {
        HWND root = GetAncestor(hwnd, GA_ROOT);
        if (!root) root = hwnd;
        wchar_t cls[96]{};
        const int clsLen = GetClassNameW(root, cls, static_cast<int>(std::size(cls)));
        const std::wstring_view clsView(cls, clsLen > 0 ? static_cast<size_t>(clsLen) : 0u);
        const std::wstring procPath = tools3000::core::WinUtils::getProcessPathFromWindow(root);
        std::wstring exeLower;
        if (!procPath.empty()) {
            exeLower = tools3000::core::WinUtils::toLower(std::filesystem::path(procPath).filename().wstring());
        }
        termKind = tools3000::clipboard::classifyTerminalPasteTarget(clsView, exeLower);
    }

    auto dispatchStagedCombo = [&](std::initializer_list<INPUT> modsDown,
                                   WORD mainVk,
                                   bool mainExtended,
                                   std::initializer_list<INPUT> modsUp) {
        std::vector<INPUT> down(modsDown);
        SendInput(static_cast<UINT>(down.size()), down.data(), sizeof(INPUT));
        waitStep(kPasteKeyStageDelayMs);
        if (onBeforeMainKey) onBeforeMainKey();
        INPUT mainKey[2] = {makeVkInput(mainVk, false, mainExtended), makeVkInput(mainVk, true, mainExtended)};
        SendInput(2, mainKey, sizeof(INPUT));
        waitStep(kPasteKeyStageDelayMs);
        std::vector<INPUT> up(modsUp);
        SendInput(static_cast<UINT>(up.size()), up.data(), sizeof(INPUT));
    };

    if (termKind == TerminalPasteKind::ModernCtrlShiftV) {
        dispatchStagedCombo({makeVkInput(VK_LCONTROL, false), makeVkInput(VK_LSHIFT, false)},
                            'V', false,
                            {makeVkInput(VK_LSHIFT, true), makeVkInput(VK_LCONTROL, true)});
        return;
    }
    if (termKind == TerminalPasteKind::ShiftInsert) {
        dispatchStagedCombo({makeVkInput(VK_LSHIFT, false)},
                            VK_INSERT, true,
                            {makeVkInput(VK_LSHIFT, true)});
        return;
    }
    dispatchStagedCombo({makeVkInput(VK_LCONTROL, false)},
                        'V', false,
                        {makeVkInput(VK_LCONTROL, true)});
}

void TextExpanderManager::sendLeftArrows(size_t count) {
    if (count == 0) return;
    std::vector<INPUT> inputs;
    inputs.reserve(count * 2);
    for (size_t i = 0; i < count; ++i) {
        inputs.push_back(makeVkInput(VK_LEFT, false, true));
        inputs.push_back(makeVkInput(VK_LEFT, true, true));
    }
    SendInput(static_cast<UINT>(inputs.size()), inputs.data(), sizeof(INPUT));
}

}  // namespace tools3000::text_expander
