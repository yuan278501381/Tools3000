#pragma once
// -----------------------------------------------------------------------------
// TextExpanderTypes.h -- 文本扩展器核心数据类型、默认安全规则与 JSON 契约
//
// 纯标准 C++20 头文件（无 Win32 依赖），供匹配引擎、管理器与单元测试共享。
// -----------------------------------------------------------------------------

#ifndef TOOLS3000_TEXT_EXPANDER_TYPES_H
#define TOOLS3000_TEXT_EXPANDER_TYPES_H

#include <algorithm>
#include <cctype>
#include <cstdint>
#include <string>
#include <string_view>
#include <vector>

#include <nlohmann/json.hpp>

namespace tools3000::text_expander {

/// 短语触发模式
enum class TriggerMode : int {
    Immediate = 0,  // 敲完触发词最后一个字符立刻展开
    Delimiter = 1,  // 敲完触发词后再按分隔符（Space / Tab / Enter）才展开
};

/// 触发词匹配模式
enum class MatchMode : int {
    Exact = 0,     // 精确短语匹配（默认，100% 向下兼容）
    Wildcard = 1,  // 通配符匹配（* 匹配非空连续非空白参数，? 匹配单非空白字符）
    Regex = 2,     // ECMAScript 正则匹配（锚定输入缓冲区末尾）
};

/// 展开内容生成模式
enum class ContentMode : int {
    Text = 0,            // 静态文本 + 内置动态宏（默认，100% 向下兼容）
    Lua = 1,             // 内嵌 Lua 5.5 沙箱脚本（<1ms 极速无进程启动，首选推荐）
    ExternalScript = 2,  // 外部脚本引擎（PowerShell / Python / Node / AHK）
};

inline constexpr int kExternalScriptMinTimeoutMs = 500;
inline constexpr int kExternalScriptDefaultTimeoutMs = 3000;
inline constexpr int kExternalScriptMaxTimeoutMs = 10000;

/// 外部脚本配置规范（与动作流 ExternalScriptSpec 保持字段同构）
struct TextExpanderExternalScript {
    std::string language = "powershell";  // "powershell" | "pwsh" | "python" | "node" | "ahk" | "auto" | "custom"
    std::string code;
    std::string interpreterPath;
    int timeoutMs = kExternalScriptDefaultTimeoutMs;
};

/// 单条文本扩展规则（新字段均追加于末尾且带默认值，100% 兼容既有聚合初始化与旧版 JSON）
struct TextExpanderRule {
    std::string id;
    std::string trigger;
    std::string replacement;
    std::string label;
    bool enabled = true;
    TriggerMode mode = TriggerMode::Immediate;
    bool caseSensitive = false;
    uint32_t hitCount = 0;
    bool fullwidthSensitive = false;  // false = 自动兼容中日韩全角/半角字母数字与同键位标点
    bool keepDelimiter = true;        // Delimiter 模式下是否保留输入的边界字符（空格/Tab/回车）
    MatchMode matchMode = MatchMode::Exact;
    ContentMode contentMode = ContentMode::Text;
    std::string luaScript;
    TextExpanderExternalScript externalScript;
};

/// 文本扩展器模块配置（默认开启开箱即用；关闭后即刻卸载钩子，零常驻内存）
struct TextExpanderSettings {
    bool enabled = true;
    bool autoExcludeSensitiveApps = true;
    bool restoreClipboard = true;
    std::vector<std::string> excludedProcesses;
};

/// 内置敏感进程排除名单（密码管理器、远程桌面、系统凭据与提权对话）
inline const std::vector<std::string>& defaultSensitiveProcesses() {
    static const std::vector<std::string> kProcesses = {
        "keepass.exe",
        "keepassxc.exe",
        "1password.exe",
        "bitwarden.exe",
        "enpass.exe",
        "lastpass.exe",
        "roboform.exe",
        "dashlane.exe",
        "mstsc.exe",
        "credentialuibroker.exe",
        "consent.exe",
    };
    return kProcesses;
}

/// 首次初始化开箱示例规则（安全、简短、立即可在沙盒验证）
inline std::vector<TextExpanderRule> defaultSampleRules() {
    return {
        TextExpanderRule{
            "sample_date",
            ";date",
            "{{date}}",
            "Current Date",
            true,
            TriggerMode::Immediate,
            false,
            0,
            false,
            true,
        },
        TextExpanderRule{
            "sample_now",
            ";now",
            "{{datetime}}",
            "Current Date & Time",
            true,
            TriggerMode::Immediate,
            false,
            0,
            false,
            true,
        },
        TextExpanderRule{
            "sample_thx",
            ";thx",
            "Thanks for reaching out!",
            "Quick Thanks",
            true,
            TriggerMode::Immediate,
            false,
            0,
            false,
            true,
        },
    };
}

inline std::string toLowerAscii(std::string_view input) {
    std::string out(input);
    std::transform(out.begin(), out.end(), out.begin(), [](unsigned char c) {
        return static_cast<char>(std::tolower(c));
    });
    return out;
}

inline std::string trimAscii(std::string_view input) {
    size_t start = 0;
    while (start < input.size() && std::isspace(static_cast<unsigned char>(input[start]))) {
        ++start;
    }
    size_t end = input.size();
    while (end > start && std::isspace(static_cast<unsigned char>(input[end - 1]))) {
        --end;
    }
    return std::string(input.substr(start, end - start));
}

inline const char* triggerModeToString(TriggerMode mode) noexcept {
    return (mode == TriggerMode::Delimiter) ? "delimiter" : "immediate";
}

inline TriggerMode parseTriggerMode(const nlohmann::json& j, TriggerMode fallback = TriggerMode::Immediate) {
    if (j.is_string()) {
        const std::string lower = toLowerAscii(j.get<std::string>());
        if (lower == "delimiter" || lower == "boundary" || lower == "1") {
            return TriggerMode::Delimiter;
        }
        if (lower == "immediate" || lower == "instant" || lower == "0") {
            return TriggerMode::Immediate;
        }
    } else if (j.is_number_integer()) {
        return (j.get<int>() == static_cast<int>(TriggerMode::Delimiter))
            ? TriggerMode::Delimiter
            : TriggerMode::Immediate;
    }
    return fallback;
}

inline const char* matchModeToString(MatchMode mode) noexcept {
    switch (mode) {
        case MatchMode::Wildcard: return "wildcard";
        case MatchMode::Regex: return "regex";
        case MatchMode::Exact:
        default: return "exact";
    }
}

inline MatchMode parseMatchMode(const nlohmann::json& j, MatchMode fallback = MatchMode::Exact) {
    if (j.is_string()) {
        const std::string lower = toLowerAscii(trimAscii(j.get<std::string>()));
        if (lower == "wildcard" || lower == "glob" || lower == "1") {
            return MatchMode::Wildcard;
        }
        if (lower == "regex" || lower == "regexp" || lower == "2") {
            return MatchMode::Regex;
        }
        if (lower == "exact" || lower == "literal" || lower == "0") {
            return MatchMode::Exact;
        }
    } else if (j.is_number_integer()) {
        const int v = j.get<int>();
        if (v == static_cast<int>(MatchMode::Wildcard)) return MatchMode::Wildcard;
        if (v == static_cast<int>(MatchMode::Regex)) return MatchMode::Regex;
        if (v == static_cast<int>(MatchMode::Exact)) return MatchMode::Exact;
    }
    return fallback;
}

inline const char* contentModeToString(ContentMode mode) noexcept {
    switch (mode) {
        case ContentMode::Lua: return "lua";
        case ContentMode::ExternalScript: return "external_script";
        case ContentMode::Text:
        default: return "text";
    }
}

inline ContentMode parseContentMode(const nlohmann::json& j, ContentMode fallback = ContentMode::Text) {
    if (j.is_string()) {
        const std::string lower = toLowerAscii(trimAscii(j.get<std::string>()));
        if (lower == "lua" || lower == "lua_inline" || lower == "1") {
            return ContentMode::Lua;
        }
        if (lower == "external_script" || lower == "external" || lower == "script" || lower == "2") {
            return ContentMode::ExternalScript;
        }
        if (lower == "text" || lower == "static" || lower == "0") {
            return ContentMode::Text;
        }
    } else if (j.is_number_integer()) {
        const int v = j.get<int>();
        if (v == static_cast<int>(ContentMode::Lua)) return ContentMode::Lua;
        if (v == static_cast<int>(ContentMode::ExternalScript)) return ContentMode::ExternalScript;
        if (v == static_cast<int>(ContentMode::Text)) return ContentMode::Text;
    }
    return fallback;
}

inline std::string normalizeScriptLanguage(std::string_view raw) {
    const std::string lower = toLowerAscii(trimAscii(raw));
    if (lower == "pwsh" || lower == "ps7") return "pwsh";
    if (lower == "powershell" || lower == "ps" || lower == "ps1") return "powershell";
    if (lower == "python" || lower == "py" || lower == "python3") return "python";
    if (lower == "node" || lower == "nodejs" || lower == "js") return "node";
    if (lower == "ahk" || lower == "autohotkey") return "ahk";
    if (lower == "auto") return "auto";
    if (lower == "custom") return "custom";
    return "powershell";
}

inline int clampExternalScriptTimeoutMs(int timeoutMs) noexcept {
    if (timeoutMs < kExternalScriptMinTimeoutMs) return kExternalScriptMinTimeoutMs;
    if (timeoutMs > kExternalScriptMaxTimeoutMs) return kExternalScriptMaxTimeoutMs;
    return timeoutMs;
}

inline nlohmann::json externalScriptToJson(const TextExpanderExternalScript& ext) {
    return nlohmann::json{
        {"language", normalizeScriptLanguage(ext.language)},
        {"code", ext.code},
        {"interpreterPath", trimAscii(ext.interpreterPath)},
        {"timeoutMs", clampExternalScriptTimeoutMs(ext.timeoutMs)},
    };
}

inline TextExpanderExternalScript externalScriptFromJson(const nlohmann::json& j) {
    TextExpanderExternalScript ext;
    if (!j.is_object()) return ext;
    if (j.contains("language") && j["language"].is_string()) {
        ext.language = normalizeScriptLanguage(j["language"].get<std::string>());
    } else if (j.contains("interpreter") && j["interpreter"].is_string()) {
        ext.language = normalizeScriptLanguage(j["interpreter"].get<std::string>());
    }
    if (j.contains("code") && j["code"].is_string()) {
        ext.code = j["code"].get<std::string>();
    } else if (j.contains("scriptCode") && j["scriptCode"].is_string()) {
        ext.code = j["scriptCode"].get<std::string>();
    }
    if (j.contains("interpreterPath") && j["interpreterPath"].is_string()) {
        ext.interpreterPath = trimAscii(j["interpreterPath"].get<std::string>());
    } else if (j.contains("externalInterpreterPath") && j["externalInterpreterPath"].is_string()) {
        ext.interpreterPath = trimAscii(j["externalInterpreterPath"].get<std::string>());
    }
    if (j.contains("timeoutMs") && j["timeoutMs"].is_number_integer()) {
        ext.timeoutMs = clampExternalScriptTimeoutMs(j["timeoutMs"].get<int>());
    } else {
        ext.timeoutMs = kExternalScriptDefaultTimeoutMs;
    }
    return ext;
}

inline nlohmann::json ruleToJson(const TextExpanderRule& rule) {
    return nlohmann::json{
        {"id", rule.id},
        {"trigger", rule.trigger},
        {"replacement", rule.replacement},
        {"label", rule.label},
        {"enabled", rule.enabled},
        {"mode", triggerModeToString(rule.mode)},
        {"caseSensitive", rule.caseSensitive},
        {"fullwidthSensitive", rule.fullwidthSensitive},
        {"keepDelimiter", rule.keepDelimiter},
        {"hitCount", rule.hitCount},
        {"matchMode", matchModeToString(rule.matchMode)},
        {"contentMode", contentModeToString(rule.contentMode)},
        {"luaScript", rule.luaScript},
        {"externalScript", externalScriptToJson(rule.externalScript)},
    };
}

inline bool ruleFromJson(const nlohmann::json& j, TextExpanderRule& out) {
    if (!j.is_object()) return false;
    if (!j.contains("trigger") || !j["trigger"].is_string()) return false;

    TextExpanderRule parsed;
    parsed.id = j.value("id", std::string{});
    parsed.trigger = j["trigger"].get<std::string>();
    parsed.matchMode = j.contains("matchMode") ? parseMatchMode(j["matchMode"]) : MatchMode::Exact;
    parsed.contentMode = j.contains("contentMode") ? parseContentMode(j["contentMode"]) : ContentMode::Text;

    if (parsed.contentMode == ContentMode::Text) {
        if (!j.contains("replacement") || !j["replacement"].is_string()) return false;
        parsed.replacement = j["replacement"].get<std::string>();
    } else if (j.contains("replacement") && j["replacement"].is_string()) {
        parsed.replacement = j["replacement"].get<std::string>();
    }

    if (j.contains("luaScript") && j["luaScript"].is_string()) {
        parsed.luaScript = j["luaScript"].get<std::string>();
    }
    if (j.contains("externalScript") && j["externalScript"].is_object()) {
        parsed.externalScript = externalScriptFromJson(j["externalScript"]);
    }

    parsed.label = j.value("label", std::string{});
    parsed.enabled = j.value("enabled", true);
    // 通配符/正则规则未显式指定 mode 时默认采用 Delimiter 分隔符触发，防止输入 date-15 时抢跑展开 date-1
    const TriggerMode defaultTriggerMode =
        (parsed.matchMode == MatchMode::Exact) ? TriggerMode::Immediate : TriggerMode::Delimiter;
    parsed.mode = j.contains("mode") ? parseTriggerMode(j["mode"], defaultTriggerMode) : defaultTriggerMode;
    parsed.caseSensitive = j.value("caseSensitive", false);
    parsed.fullwidthSensitive = j.value("fullwidthSensitive", false);
    parsed.keepDelimiter = j.value("keepDelimiter", true);
    if (j.contains("hitCount") && j["hitCount"].is_number_unsigned()) {
        parsed.hitCount = j["hitCount"].get<uint32_t>();
    } else if (j.contains("hitCount") && j["hitCount"].is_number_integer()) {
        const int v = j["hitCount"].get<int>();
        parsed.hitCount = v > 0 ? static_cast<uint32_t>(v) : 0u;
    }

    if (parsed.trigger.empty()) return false;
    out = std::move(parsed);
    return true;
}

inline std::vector<std::string> normalizeProcessList(const std::vector<std::string>& raw) {
    std::vector<std::string> out;
    out.reserve(raw.size());
    for (const auto& entry : raw) {
        std::string cleaned = toLowerAscii(trimAscii(entry));
        if (cleaned.empty()) continue;
        if (std::find(out.begin(), out.end(), cleaned) == out.end()) {
            out.push_back(std::move(cleaned));
        }
    }
    return out;
}

inline std::vector<std::string> parseExcludedProcessString(std::string_view csv) {
    std::vector<std::string> items;
    size_t pos = 0;
    while (pos <= csv.size()) {
        const size_t sep = csv.find_first_of(",;\n\r", pos);
        const std::string_view part = (sep == std::string_view::npos)
            ? csv.substr(pos)
            : csv.substr(pos, sep - pos);
        std::string cleaned = toLowerAscii(trimAscii(part));
        if (!cleaned.empty()) {
            items.push_back(std::move(cleaned));
        }
        if (sep == std::string_view::npos) break;
        pos = sep + 1;
    }
    return normalizeProcessList(items);
}

}  // namespace tools3000::text_expander

#endif  // TOOLS3000_TEXT_EXPANDER_TYPES_H
