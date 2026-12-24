// ─────────────────────────────────────────────────────────────────────────────
// ScopeRule.cpp — 作用域规则引擎实现
// ─────────────────────────────────────────────────────────────────────────────

#include "gesture/ScopeRule.h"
#include "core/logger/Logger.h"
#include "core/utils/WinUtils.h"

#include <algorithm>
#include <array>
#include <cwctype>
#include <tlhelp32.h>
#include <unordered_map>
#include <list>

namespace tools3000::gesture {

bool isKnownBrowserProcessName(std::wstring_view processName) noexcept {
    while (!processName.empty() && std::iswspace(processName.front())) {
        processName.remove_prefix(1);
    }
    while (!processName.empty() && std::iswspace(processName.back())) {
        processName.remove_suffix(1);
    }
    if (processName.empty()) {
        return false;
    }

    const size_t slashPos = processName.find_last_of(L"\\/");
    if (slashPos != std::wstring_view::npos) {
        processName.remove_prefix(slashPos + 1);
    }
    if (processName.empty()) {
        return false;
    }

    // 主流桌面浏览器白名单（不区分大小写，兼容带/不带 .exe；与前端 GPUI BROWSER_PROCESS_NAMES 1:1 对齐）
    static constexpr std::array<std::wstring_view, 22> kKnownBrowsers = {
        L"chrome.exe",
        L"msedge.exe",
        L"firefox.exe",
        L"brave.exe",
        L"opera.exe",
        L"vivaldi.exe",
        L"arc.exe",
        L"zen.exe",
        L"waterfox.exe",
        L"floorp.exe",
        L"librewolf.exe",
        L"thorium.exe",
        L"chromium.exe",
        L"360chrome.exe",
        L"360chromex.exe",
        L"360se.exe",
        L"qqbrowser.exe",
        L"sogouexplorer.exe",
        L"quark.exe",
        L"centbrowser.exe",
        L"yandex.exe",
        L"iexplore.exe",
    };

    auto equalsAsciiLower = [](std::wstring_view raw, std::wstring_view targetLower) noexcept -> bool {
        if (raw.size() != targetLower.size()) return false;
        for (size_t i = 0; i < raw.size(); ++i) {
            wchar_t ch = raw[i];
            if (ch >= L'A' && ch <= L'Z') {
                ch = static_cast<wchar_t>(ch - L'A' + L'a');
            }
            if (ch != targetLower[i]) return false;
        }
        return true;
    };

    const bool hasExeSuffix =
        processName.size() > 4 &&
        equalsAsciiLower(processName.substr(processName.size() - 4), L".exe");

    for (const std::wstring_view browserExe : kKnownBrowsers) {
        if (hasExeSuffix) {
            if (equalsAsciiLower(processName, browserExe)) {
                return true;
            }
        } else {
            const std::wstring_view stem = browserExe.substr(0, browserExe.size() - 4);
            if (equalsAsciiLower(processName, stem)) {
                return true;
            }
        }
    }
    return false;
}

namespace {

std::vector<std::wstring> splitMatchTokens(const std::wstring& raw) {
    std::vector<std::wstring> tokens;
    size_t start = 0;
    while (start <= raw.size()) {
        size_t sep = raw.find_first_of(L";,", start);
        if (sep == std::wstring::npos) sep = raw.size();
        size_t a = start;
        size_t b = sep;
        while (a < b && (raw[a] == L' ' || raw[a] == L'\t')) ++a;
        while (b > a && (raw[b - 1] == L' ' || raw[b - 1] == L'\t')) --b;
        if (b > a) {
            tokens.emplace_back(raw.substr(a, b - a));
        }
        if (sep == raw.size()) break;
        start = sep + 1;
    }
    return tokens;
}

std::wstring wildcardToRegex(const std::wstring& pattern) {
    std::wstring result;
    result.reserve(pattern.size() * 2);
    for (const wchar_t ch : pattern) {
        if (ch == L'*') result += L".*";
        else if (ch == L'?') result += L'.';
        else {
            if (std::wstring_view(L".^$|()[]{}+\\").find(ch) != std::wstring_view::npos) {
                result += L'\\';
            }
            result += ch;
        }
    }
    return result;
}

std::wstring wildcardListToRegex(const std::wstring& raw) {
    const auto tokens = splitMatchTokens(raw);
    if (tokens.empty()) return {};
    if (tokens.size() == 1) return wildcardToRegex(tokens[0]);
    std::wstring combined = L"(?:";
    for (size_t i = 0; i < tokens.size(); ++i) {
        if (i > 0) combined += L'|';
        combined += wildcardToRegex(tokens[i]);
    }
    combined += L')';
    return combined;
}

bool matchesExactTokenList(const std::wstring& candidate, const std::wstring& rawRule, bool caseInsensitive) {
    const auto tokens = splitMatchTokens(rawRule);
    if (tokens.empty()) return false;
    if (!caseInsensitive) {
        for (const auto& tok : tokens) {
            if (candidate == tok) return true;
        }
        return false;
    }
    std::wstring lowerCand = candidate;
    std::transform(lowerCand.begin(), lowerCand.end(), lowerCand.begin(), ::towlower);
    for (auto tok : tokens) {
        std::transform(tok.begin(), tok.end(), tok.begin(), ::towlower);
        if (lowerCand == tok) return true;
    }
    return false;
}

bool equalsIgnoreCaseW(const std::wstring& a, const std::wstring& b) {
    if (a.size() != b.size()) return false;
    for (size_t i = 0; i < a.size(); ++i) {
        if (::towlower(a[i]) != ::towlower(b[i])) return false;
    }
    return true;
}

std::string toLowerAscii(std::string_view s) {
    std::string out;
    out.reserve(s.size());
    for (unsigned char ch : s) {
        if (!std::isspace(ch)) {
            out.push_back(static_cast<char>(std::tolower(ch)));
        }
    }
    return out;
}

std::optional<std::string> applyMatchedRuleEffect(const ScopeRule& rule) {
    if (rule.effect == RuleEffect::Disable) return std::nullopt;
    if (rule.effect == RuleEffect::UseProfile) return rule.profileName;
    return std::string{};
}

}  // namespace

// ── ScopeRule::compileRegexes ────────────────────────────────────────────────

void ScopeRule::compileRegexes() const {
    if (!windowClass.empty()) {
        classRegexAttempted = true;
        std::wstring wideClass = tools3000::core::WinUtils::utf8ToWstring(windowClass);
        try {
            if (matchMode == MatchMode::Wildcard) {
                const auto rx = wildcardListToRegex(wideClass);
                if (!rx.empty()) {
                    compiledClassRegex.emplace(rx, std::regex_constants::icase);
                }
            } else if (matchMode == MatchMode::Regex) {
                compiledClassRegex.emplace(wideClass, std::regex_constants::icase);
            }
        } catch (const std::exception& error) {
            LOG_WARN("预编译作用域窗口类正则失败: {}", error.what());
            compiledClassRegex.reset();
        } catch (...) {
            compiledClassRegex.reset();
        }
    }

    if (!processName.empty()) {
        procRegexAttempted = true;
        std::wstring wideProcName = tools3000::core::WinUtils::utf8ToWstring(processName);
        try {
            if (matchMode == MatchMode::Wildcard) {
                const auto rx = wildcardListToRegex(wideProcName);
                if (!rx.empty()) {
                    compiledProcRegex.emplace(rx, std::regex_constants::icase);
                }
            } else if (matchMode == MatchMode::Regex) {
                compiledProcRegex.emplace(wideProcName, std::regex_constants::icase);
            }
        } catch (const std::exception& error) {
            LOG_WARN("预编译作用域进程名正则失败: {}", error.what());
            compiledProcRegex.reset();
        } catch (...) {
            compiledProcRegex.reset();
        }
    }

    if (!windowTitle.empty()) {
        titleRegexAttempted = true;
        std::wstring wideTitle = tools3000::core::WinUtils::utf8ToWstring(windowTitle);
        try {
            if (matchMode == MatchMode::Wildcard) {
                const auto rx = wildcardToRegex(wideTitle);
                if (!rx.empty()) {
                    compiledTitleRegex.emplace(rx, std::regex_constants::icase);
                }
            } else if (matchMode == MatchMode::Regex) {
                compiledTitleRegex.emplace(wideTitle, std::regex_constants::icase);
            }
        } catch (const std::exception& error) {
            LOG_WARN("Failed to precompile scope windowTitle regex: {}", error.what());
            compiledTitleRegex.reset();
        } catch (...) {
            compiledTitleRegex.reset();
        }
    }
}

// ── ScopeRule::matches ───────────────────────────────────────────────────────

bool ScopeRule::matches(HWND hwnd,
                        const std::wstring& procName,
                        const std::wstring& className,
                        const std::wstring& candidateTitle) const {
    if (!enabled) return false;

    auto matchClassField = [&]() -> bool {
        if (windowClass.empty() || className.empty()) return false;
        std::wstring wideClass = tools3000::core::WinUtils::utf8ToWstring(windowClass);
        switch (matchMode) {
            case MatchMode::Exact:
                return matchesExactTokenList(className, wideClass, false);
            case MatchMode::Wildcard:
            case MatchMode::Regex: {
                if (!classRegexAttempted) {
                    compileRegexes();
                }
                if (compiledClassRegex.has_value()) {
                    try {
                        return std::regex_match(className, *compiledClassRegex);
                    } catch (...) {}
                }
                return false;
            }
        }
        return false;
    };

    auto matchProcessField = [&]() -> bool {
        if (processName.empty() || procName.empty()) return false;
        std::wstring wideProcName = tools3000::core::WinUtils::utf8ToWstring(processName);
        switch (matchMode) {
            case MatchMode::Exact:
                return matchesExactTokenList(procName, wideProcName, true);
            case MatchMode::Wildcard:
            case MatchMode::Regex: {
                if (!procRegexAttempted) {
                    compileRegexes();
                }
                if (compiledProcRegex.has_value()) {
                    try {
                        return std::regex_match(procName, *compiledProcRegex);
                    } catch (...) {}
                }
                return false;
            }
        }
        return false;
    };

    auto matchTitleField = [&](const std::wstring& effectiveTitle) -> bool {
        if (windowTitle.empty() || effectiveTitle.empty()) return false;
        std::wstring wideTitle = tools3000::core::WinUtils::utf8ToWstring(windowTitle);
        switch (matchMode) {
            case MatchMode::Exact:
                return equalsIgnoreCaseW(effectiveTitle, wideTitle);
            case MatchMode::Wildcard: {
                if (!titleRegexAttempted) {
                    compileRegexes();
                }
                if (compiledTitleRegex.has_value()) {
                    try {
                        return std::regex_match(effectiveTitle, *compiledTitleRegex);
                    } catch (...) {}
                }
                return false;
            }
            case MatchMode::Regex: {
                if (!titleRegexAttempted) {
                    compileRegexes();
                }
                if (compiledTitleRegex.has_value()) {
                    try {
                        return std::regex_search(effectiveTitle, *compiledTitleRegex);
                    } catch (...) {}
                }
                return false;
            }
        }
        return false;
    };

    // 优先级 1: 窗口句柄精确匹配
    if (windowHandle != nullptr) {
        if (hwnd != windowHandle) return false;
        if (windowTitle.empty()) return true;
        const std::wstring effectiveTitle = !candidateTitle.empty()
            ? candidateTitle
            : (hwnd ? tools3000::core::WinUtils::getWindowTitle(hwnd) : std::wstring{});
        return matchTitleField(effectiveTitle);
    }

    // 启用了 windowTitle 条件时，所有已填非空条件 (windowTitle / windowClass / processName) 严格按 AND 校验
    if (!windowTitle.empty()) {
        const std::wstring effectiveTitle = !candidateTitle.empty()
            ? candidateTitle
            : (hwnd ? tools3000::core::WinUtils::getWindowTitle(hwnd) : std::wstring{});
        if (!matchTitleField(effectiveTitle)) {
            return false;
        }
        if (!windowClass.empty() && !matchClassField()) {
            return false;
        }
        if (!processName.empty() && !matchProcessField()) {
            return false;
        }
        return true;
    }

    // 无 windowTitle 条件时，所有已填非空条件 (windowClass / processName) 严格按 AND 校验：
    // - 仅填 windowClass：按窗口类匹配；
    // - 仅填 processName：按进程名匹配；
    // - 同时填 windowClass 与 processName（如旧版 Edge 规则 msedge.exe + Chrome_WidgetWin_1）：必须同时满足，
    //   彻底杜绝 Chrome_WidgetWin_1 误匹配所有 Chromium/Electron 窗口或截胡其他进程规则 (#189)！
    if (windowClass.empty() && processName.empty()) {
        return false;
    }
    if (!windowClass.empty() && !matchClassField()) {
        return false;
    }
    if (!processName.empty() && !matchProcessField()) {
        return false;
    }
    return true;
}

// ── ScopeRule JSON ───────────────────────────────────────────────────────────

nlohmann::json ScopeRule::toJson() const {
    return {
        {"id", id},
        {"name", name},
        {"enabled", enabled},
        {"processName", processName},
        {"windowClass", windowClass},
        {"windowTitle", windowTitle},
        {"matchMode", static_cast<int>(matchMode)},
        {"effect", static_cast<int>(effect)},
        {"profileName", profileName}
    };
}

ScopeRule ScopeRule::fromJson(const nlohmann::json& j) {
    ScopeRule rule;
    if (!j.is_object()) {
        return rule;
    }
    rule.id = j.value("id", "");
    rule.name = j.value("name", "");
    rule.enabled = j.value("enabled", true);
    rule.processName = j.value("processName", "");
    rule.windowClass = j.value("windowClass", "");
    rule.windowTitle = j.value("windowTitle", "");

    rule.matchMode = MatchMode::Exact;
    if (j.contains("matchMode")) {
        const auto& mm = j["matchMode"];
        if (mm.is_number_integer()) {
            rule.matchMode = static_cast<MatchMode>(std::clamp(mm.get<int>(), 0, 2));
        } else if (mm.is_string()) {
            const std::string token = toLowerAscii(mm.get<std::string>());
            if (token == "wildcard") rule.matchMode = MatchMode::Wildcard;
            else if (token == "regex") rule.matchMode = MatchMode::Regex;
            else rule.matchMode = MatchMode::Exact;
        }
    }

    rule.effect = RuleEffect::Enable;
    if (j.contains("effect")) {
        const auto& eff = j["effect"];
        if (eff.is_number_integer()) {
            rule.effect = static_cast<RuleEffect>(std::clamp(eff.get<int>(), 0, 2));
        } else if (eff.is_string()) {
            const std::string token = toLowerAscii(eff.get<std::string>());
            if (token == "disable") rule.effect = RuleEffect::Disable;
            else if (token == "useprofile" || token == "use_profile") rule.effect = RuleEffect::UseProfile;
            else rule.effect = RuleEffect::Enable;
        }
    }

    rule.profileName = j.value("profileName", "");
    rule.compileRegexes();
    return rule;
}

// ── ScopeRuleEngine ──────────────────────────────────────────────────────────

bool ScopeRuleEngine::hasTitleRules() const {
    std::lock_guard lock(m_mutex);
    return std::any_of(m_rules.begin(), m_rules.end(), [](const ScopeRule& r) {
        return r.enabled && !r.windowTitle.empty();
    });
}

void ScopeRuleEngine::setBrowserFallbackEnabled(bool enabled) {
    std::lock_guard lock(m_mutex);
    if (m_browserFallbackEnabled == enabled) {
        return;
    }
    m_browserFallbackEnabled = enabled;
    invalidateCache();
    LOG_DEBUG("ScopeRuleEngine: browser fallback routing updated: enabled={}", enabled);
}

bool ScopeRuleEngine::isBrowserFallbackEnabled() const {
    std::lock_guard lock(m_mutex);
    return m_browserFallbackEnabled;
}

bool ScopeRuleEngine::hasExplicitProfileRule(HWND hwnd) const {
    if (!hwnd) {
        return false;
    }
    std::lock_guard lock(m_mutex);
    const std::wstring className = tools3000::core::WinUtils::getWindowClassName(hwnd);
    const bool isDesktop = tools3000::core::WinUtils::isDesktopWindow(hwnd);
    const bool isTaskbar = !isDesktop && tools3000::core::WinUtils::isTaskbarWindow(hwnd);
    const bool hasTitleRule = std::any_of(m_rules.begin(), m_rules.end(), [](const ScopeRule& r) {
        return r.enabled && !r.windowTitle.empty();
    });
    std::wstring windowTitle;
    if (hasTitleRule) {
        windowTitle = tools3000::core::WinUtils::getWindowTitle(hwnd);
    }
    const auto res = evaluateUnlocked(
        hwnd, className, isDesktop, isTaskbar, nullptr,
        hasTitleRule ? &windowTitle : nullptr, nullptr, /*allowBrowserFallback=*/false);
    if (!res.has_value() || res->empty()) {
        return false;
    }
    if ((isDesktop && *res == "special_desktop") || (isTaskbar && *res == "special_taskbar")) {
        return false;
    }
    return true;
}

std::optional<std::string> ScopeRuleEngine::evaluateUnlocked(
    HWND hwnd,
    const std::wstring& className,
    bool isDesktop,
    bool isTaskbar,
    const std::wstring* knownProcessName,
    const std::wstring* knownWindowTitle,
    bool* outUnresolvedProcessLookup,
    bool allowBrowserFallback) const {

    if (outUnresolvedProcessLookup) {
        *outUnresolvedProcessLookup = false;
    }

    std::wstring cachedProc;
    bool procLoaded = false;
    auto resolveProc = [&]() -> const std::wstring& {
        if (knownProcessName) return *knownProcessName;
        if (!procLoaded) {
            procLoaded = true;
            if (hwnd) cachedProc = getWindowInfo(hwnd).processName;
        }
        if (cachedProc.empty() && outUnresolvedProcessLookup) {
            *outUnresolvedProcessLookup = true;
        }
        return cachedProc;
    };

    std::wstring cachedTitle;
    bool titleLoaded = false;
    auto resolveTitle = [&]() -> const std::wstring& {
        if (knownWindowTitle) return *knownWindowTitle;
        if (!titleLoaded) {
            titleLoaded = true;
            if (hwnd) cachedTitle = tools3000::core::WinUtils::getWindowTitle(hwnd);
        }
        return cachedTitle;
    };

    // 1. 窗口句柄规则（最高优先级，仅需 hwnd）
    if (hwnd != nullptr) {
        for (const auto& rule : m_rules) {
            if (rule.windowHandle != nullptr) {
                const std::wstring& titleRef = rule.windowTitle.empty() ? cachedTitle : resolveTitle();
                if (rule.matches(hwnd, L"", className, titleRef)) {
                    return applyMatchedRuleEffect(rule);
                }
            }
        }
    }

    // 2. 窗口标题限定规则（含 windowTitle 条件：比纯类名/纯进程名规则更具体，全部非空字段取 AND）
    const bool hasAnyTitleRule = std::any_of(m_rules.begin(), m_rules.end(), [](const ScopeRule& r) {
        return r.enabled && r.windowHandle == nullptr && !r.windowTitle.empty();
    });
    if (hasAnyTitleRule) {
        const std::wstring& title = resolveTitle();
        if (!title.empty()) {
            for (const auto& rule : m_rules) {
                if (!rule.enabled || rule.windowHandle != nullptr || rule.windowTitle.empty()) {
                    continue;
                }
                const std::wstring& proc = rule.processName.empty() ? cachedProc : resolveProc();
                if (rule.matches(hwnd, proc, className, title)) {
                    return applyMatchedRuleEffect(rule);
                }
            }
        }
    }

    // 3. 窗口类名规则（显式针对类名如 Progman/WorkerW/Shell_TrayWnd 的禁用或专属配置优先于内置特殊目标；
    //    若同时配置了 processName，按需解析真实进程名并严格 AND 校验，杜绝 Chrome_WidgetWin_1 跨应用误命中）
    if (!className.empty()) {
        for (const auto& rule : m_rules) {
            if (rule.enabled && rule.windowHandle == nullptr && rule.windowTitle.empty() &&
                !rule.windowClass.empty()) {
                const std::wstring& proc = rule.processName.empty() ? cachedProc : resolveProc();
                if (rule.matches(hwnd, proc, className)) {
                    return applyMatchedRuleEffect(rule);
                }
            }
        }
    }

    // 4. 若目标是桌面或任务栏：检查是否存在进程级显式禁用规则（如用户将 explorer.exe 加入禁用列表）
    if (isDesktop || isTaskbar) {
        bool hasProcessDisableRule = false;
        for (const auto& rule : m_rules) {
            if (rule.enabled && rule.effect == RuleEffect::Disable &&
                rule.windowHandle == nullptr && rule.windowTitle.empty() && rule.windowClass.empty() &&
                !rule.processName.empty()) {
                hasProcessDisableRule = true;
                break;
            }
        }
        if (hasProcessDisableRule) {
            const std::wstring& procName = resolveProc();
            if (!procName.empty()) {
                for (const auto& rule : m_rules) {
                    if (rule.enabled && rule.effect == RuleEffect::Disable &&
                        rule.windowHandle == nullptr && rule.windowTitle.empty() && rule.windowClass.empty() &&
                        !rule.processName.empty() &&
                        rule.matches(hwnd, procName, className)) {
                        return std::nullopt;
                    }
                }
            }
        }
        return isDesktop ? std::optional<std::string>("special_desktop")
                         : std::optional<std::string>("special_taskbar");
    }

    // 5. 普通窗口的纯进程名规则 + 6. 内置「浏览器通用 ("browser")」兜底路由：
    //    延迟按需解析进程名（兼顾 #189 防毒缓存护栏）；用户显式规则（禁用 / 专属配置 / 显式全局）永远优先于内置浏览器兜底。
    bool hasProcessRule = false;
    for (const auto& rule : m_rules) {
        if (rule.enabled && rule.windowHandle == nullptr && rule.windowTitle.empty() &&
            rule.windowClass.empty() && !rule.processName.empty()) {
            hasProcessRule = true;
            break;
        }
    }

    const bool effectiveBrowserFallback = m_browserFallbackEnabled && allowBrowserFallback;
    if (hasProcessRule || effectiveBrowserFallback) {
        const std::wstring& procName = resolveProc();
        if (!procName.empty()) {
            if (hasProcessRule) {
                for (const auto& rule : m_rules) {
                    if (rule.enabled && rule.windowHandle == nullptr && rule.windowTitle.empty() &&
                        rule.windowClass.empty() && !rule.processName.empty() &&
                        rule.matches(hwnd, procName, className)) {
                        return applyMatchedRuleEffect(rule);
                    }
                }
            }
            if (effectiveBrowserFallback && isKnownBrowserProcessName(procName)) {
                return std::string("browser");
            }
        }
    }

    return std::string{};
}

std::optional<std::string> ScopeRuleEngine::evaluateWindow(
    HWND hwnd,
    const std::wstring& processName,
    const std::wstring& className,
    bool isDesktop,
    bool isTaskbar,
    const std::wstring& windowTitle) const {
    std::lock_guard lock(m_mutex);
    return evaluateUnlocked(hwnd, className, isDesktop, isTaskbar, &processName, &windowTitle);
}

std::optional<std::string> ScopeRuleEngine::evaluate(HWND hwnd) const {
    std::lock_guard lock(m_mutex);
    // ── LRU 缓存：按 (PID, className, titleHash?, hwndHash?) 缓存评估结果 ────
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);
    auto className = tools3000::core::WinUtils::getWindowClassName(hwnd);
    const bool isDesktop = tools3000::core::WinUtils::isDesktopWindow(hwnd);
    const bool isTaskbar = !isDesktop && tools3000::core::WinUtils::isTaskbarWindow(hwnd);

    const bool hasHandleRule = std::any_of(m_rules.begin(), m_rules.end(), [](const ScopeRule& r) {
        return r.enabled && r.windowHandle != nullptr;
    });
    const bool hasTitleRule = std::any_of(m_rules.begin(), m_rules.end(), [](const ScopeRule& r) {
        return r.enabled && !r.windowTitle.empty();
    });
    std::wstring windowTitle;
    if (hasTitleRule && hwnd) {
        windowTitle = tools3000::core::WinUtils::getWindowTitle(hwnd);
    }

    uint64_t cacheKey = (static_cast<uint64_t>(pid) << 32) ^
                        (std::hash<std::wstring>{}(className) & 0xFFFFFFFFULL);
    if (isDesktop) cacheKey ^= 0xD35C709FULL;
    if (isTaskbar) cacheKey ^= 0x7A5CBA21ULL;
    if (hasHandleRule) {
        cacheKey ^= reinterpret_cast<uintptr_t>(hwnd) * 0x9E3779B97F4A7C15ULL;
    }
    if (hasTitleRule) {
        cacheKey ^= (std::hash<std::wstring>{}(windowTitle) * 0xBF58476D1CE4E5B9ULL);
    }

    {
        auto it = m_evaluateCache.find(cacheKey);
        if (it != m_evaluateCache.end()) {
            m_cacheLru.splice(m_cacheLru.begin(), m_cacheLru, it->second.lruIt);
            return it->second.result;
        }
    }

    bool unresolvedProcessLookup = false;
    const std::optional<std::string> result = evaluateUnlocked(
        hwnd, className, isDesktop, isTaskbar, nullptr, hasTitleRule ? &windowTitle : nullptr,
        &unresolvedProcessLookup);

    // 关键防毒缓存护栏 (#189)：若本轮评估因进程刚预启动/瞬时权限受限未能解析出进程名，
    // 绝不将临时回退结果永久写入 LRU 缓存，保证下一次手势自动重试并立刻命中真实应用规则！
    if (!unresolvedProcessLookup) {
        if (m_cacheLru.size() >= MAX_CACHE_SIZE) {
            auto evictKey = m_cacheLru.back();
            m_cacheLru.pop_back();
            m_evaluateCache.erase(evictKey);
        }
        m_cacheLru.push_front(cacheKey);
        m_evaluateCache[cacheKey] = {result, m_cacheLru.begin()};
    }

    return result;
}

void ScopeRuleEngine::addRule(const ScopeRule& rule) {
    std::lock_guard lock(m_mutex);
    rule.compileRegexes();
    m_rules.push_back(rule);
    invalidateCache();  // 规则变更时清除缓存
    LOG_DEBUG("添加作用域规则: id={}, name={}, process={}, class={}",
              rule.id, rule.name, rule.processName, rule.windowClass);
}

void ScopeRuleEngine::removeRule(const std::string& ruleId) {
    std::lock_guard lock(m_mutex);
    std::erase_if(m_rules, [&](const ScopeRule& r) { return r.id == ruleId; });
    invalidateCache();  // 规则变更时清除缓存
}

void ScopeRuleEngine::addRules(const std::vector<ScopeRule>& rules) {
    std::lock_guard lock(m_mutex);
    for (const auto& rule : rules) {
        rule.compileRegexes();
        m_rules.push_back(rule);
    }
    invalidateCache();
}

void ScopeRuleEngine::removeRules(const std::vector<std::string>& ruleIds) {
    std::lock_guard lock(m_mutex);
    std::erase_if(m_rules, [&](const ScopeRule& rule) {
        return std::find(ruleIds.begin(), ruleIds.end(), rule.id) != ruleIds.end();
    });
    invalidateCache();
}

void ScopeRuleEngine::loadFromJson(const nlohmann::json& j) {
    std::lock_guard lock(m_mutex);
    m_rules.clear();
    if (j.is_array()) {
        for (const auto& item : j) {
            m_rules.push_back(ScopeRule::fromJson(item));
        }
    }
    invalidateCache();  // 规则变更时清除缓存
    LOG_INFO("作用域规则已加载, 规则数量={}", m_rules.size());
}

nlohmann::json ScopeRuleEngine::toJson() const {
    std::lock_guard lock(m_mutex);
    nlohmann::json j = nlohmann::json::array();
    for (const auto& rule : m_rules) {
        j.push_back(rule.toJson());
    }
    return j;
}

std::vector<ScopeRule> ScopeRuleEngine::getRules() const {
    std::lock_guard lock(m_mutex);
    return m_rules;
}

void ScopeRuleEngine::clearRules() {
    std::lock_guard lock(m_mutex);
    m_rules.clear();
    invalidateCache();
}

void ScopeRuleEngine::invalidateCaches() const {
    std::lock_guard lock(m_mutex);
    invalidateCache();
}

ScopeRuleEngine::WindowInfo ScopeRuleEngine::getWindowInfo(HWND hwnd) const {
    WindowInfo info;
    info.hwnd = hwnd;
    info.className = tools3000::core::WinUtils::getWindowClassName(hwnd);
    info.windowTitle = hwnd ? tools3000::core::WinUtils::getWindowTitle(hwnd) : std::wstring{};

    // PID → 进程名 LRU 缓存（避免在热路径上重复调用 OpenProcess + QueryFullProcessImageName）
    DWORD pid = 0;
    GetWindowThreadProcessId(hwnd, &pid);

    auto it = m_processNameCache.find(pid);
    if (it != m_processNameCache.end() && !it->second.empty()) {
        info.processName = it->second;
    } else {
        info.processName = tools3000::core::WinUtils::processNameFromPid(pid);
        // 严禁缓存空进程名 (#189)：避免开机预启动/瞬时权限查询失败将某个 PID 永久毒化为全局默认
        if (!info.processName.empty()) {
            if (m_processNameCache.size() >= 64) {
                m_processNameCache.clear();  // 简单策略：满了全清
            }
            m_processNameCache[pid] = info.processName;
        }
    }

    // UWP 容器外框 (ApplicationFrameHost.exe) 下探真实 CoreWindow 子进程，避免把所有商店应用混为一谈
    if (info.processName.size() == 24 &&
        _wcsicmp(info.processName.c_str(), L"ApplicationFrameHost.exe") == 0) {
        struct UwpChildProbe {
            DWORD hostPid = 0;
            DWORD corePid = 0;
        } probe{pid, 0};
        EnumChildWindows(hwnd, [](HWND child, LPARAM lp) -> BOOL {
            auto* p = reinterpret_cast<UwpChildProbe*>(lp);
            DWORD childPid = 0;
            GetWindowThreadProcessId(child, &childPid);
            if (childPid != 0 && childPid != p->hostPid) {
                p->corePid = childPid;
                return FALSE;
            }
            return TRUE;
        }, reinterpret_cast<LPARAM>(&probe));
        if (probe.corePid != 0) {
            std::wstring realProc;
            if (auto cit = m_processNameCache.find(probe.corePid); cit != m_processNameCache.end()) {
                realProc = cit->second;
            } else {
                realProc = tools3000::core::WinUtils::processNameFromPid(probe.corePid);
                if (!realProc.empty()) {
                    m_processNameCache[probe.corePid] = realProc;
                }
            }
            if (!realProc.empty()) {
                info.processName = std::move(realProc);
            }
        }
    }

    return info;
}

void ScopeRuleEngine::invalidateCache() const {
    m_evaluateCache.clear();
    m_cacheLru.clear();
    m_processNameCache.clear();
    LOG_TRACE("ScopeRuleEngine: 缓存已失效");
}

}  // namespace tools3000::gesture
