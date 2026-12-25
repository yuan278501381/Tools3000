#pragma once

#include "core/config/ConfigManager.h"
#include "core/i18n/UiI18n.h"
#include "search/InstalledAppIndex.h"

#include <windows.h>
#include <nlohmann/json.hpp>
#include <algorithm>
#include <cctype>
#include <cstddef>
#include <cstdint>
#include <limits>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::search {

/// 根据有效界面语言判定未显式配置时的默认拼音搜索开关：
/// - 中文语境 (zh-CN / zh-TW) 默认开启，开箱支持汉语拼音首字母与全拼；
/// - 非中文语境 (en-US / ja-JP / ko-KR / ru-RU / pt-BR / es-ES) 默认关闭，彻底消除日文汉字 (Kanji) 等假阳性碰撞。
inline constexpr bool defaultPinyinEnabledForUiLanguage(tools3000::core::UiLanguage lang) noexcept {
    return lang == tools3000::core::UiLanguage::ZhCN ||
           lang == tools3000::core::UiLanguage::ZhTW;
}

/// 解析当前生效的拼音搜索开关：用户显式保存的 `/search/pinyinEnabled` 始终优先，未配置时按有效语言自适应。
inline bool resolveEffectivePinyinEnabled(
    const tools3000::core::ConfigManager& cfg,
    tools3000::core::UiLanguage effectiveUiLang = tools3000::core::UiI18n::getEffectiveLanguage()) {
    return cfg.get<bool>("/search/pinyinEnabled", defaultPinyinEnabledForUiLanguage(effectiveUiLang));
}

inline std::string normalizeExtensionToken(std::string_view raw) {
    while (!raw.empty() && (raw.front() == '.' || std::isspace(static_cast<unsigned char>(raw.front())))) {
        raw.remove_prefix(1);
    }
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.back()))) {
        raw.remove_suffix(1);
    }
    std::string lowered;
    lowered.reserve(raw.size());
    for (unsigned char ch : raw) {
        lowered.push_back(static_cast<char>(std::tolower(ch)));
    }
    return lowered;
}

inline std::vector<std::string> mergeDisabledContentExtensions(
    const nlohmann::json& normalizedParams,
    const std::vector<std::string>& configDisabledExts,
    std::size_t maxItems) {
    std::vector<std::string> merged;
    std::unordered_set<std::string> seen;

    const auto appendExt = [&](std::string_view extView) {
        if (merged.size() >= maxItems) return;
        std::string clean = normalizeExtensionToken(extView);
        if (clean.empty()) return;
        if (seen.insert(clean).second) {
            merged.push_back(std::move(clean));
        }
    };

    if (const auto it = normalizedParams.find("contentDisabledExts");
        it != normalizedParams.end() && it->is_array()) {
        for (const auto& item : *it) {
            if (item.is_string()) {
                appendExt(item.get_ref<const std::string&>());
            }
        }
    }

    for (const auto& ext : configDisabledExts) {
        appendExt(ext);
    }

    return merged;
}

inline bool hasExplicitContentQuerySyntax(std::string_view query) {
    std::size_t i = 0;
    const std::size_t n = query.size();
    while (i < n) {
        while (i < n && (std::isspace(static_cast<unsigned char>(query[i])) || query[i] == '|')) {
            ++i;
        }
        if (i >= n) break;

        const std::size_t tokenStart = i;
        bool inQuotes = false;
        while (i < n) {
            const char ch = query[i];
            if (ch == '"') {
                inQuotes = !inQuotes;
                ++i;
                continue;
            }
            if (!inQuotes && (std::isspace(static_cast<unsigned char>(ch)) || ch == '|')) {
                break;
            }
            ++i;
        }

        std::string_view token = query.substr(tokenStart, i - tokenStart);
        if (!token.empty() && token.front() == '!') {
            token.remove_prefix(1);
        }
        if (token.empty()) continue;

        auto startsWithIgnoreCaseAscii = [](std::string_view text, std::string_view prefix) {
            if (text.size() < prefix.size()) return false;
            for (std::size_t k = 0; k < prefix.size(); ++k) {
                if (std::tolower(static_cast<unsigned char>(text[k])) !=
                    std::tolower(static_cast<unsigned char>(prefix[k]))) {
                    return false;
                }
            }
            return true;
        };

        if (startsWithIgnoreCaseAscii(token, "content:")) {
            return true;
        }
        // UTF-8 "内容:" -> "\xE5\x86\x85\xE5\xAE\xB9:"
        if (token.starts_with("\xE5\x86\x85\xE5\xAE\xB9:")) {
            return true;
        }
        if (startsWithIgnoreCaseAscii(token, "c:") && token.size() > 2 &&
            token[2] != '\\' && token[2] != '/') {
            return true;
        }
    }
    return false;
}

inline constexpr bool isPipeTransientBusyError(DWORD pipeError) noexcept {
    return pipeError == ERROR_PIPE_BUSY || pipeError == ERROR_SEM_TIMEOUT;
}

/// 规整并截断置顶搜索条目数组（默认上限 48 条，剔除空查询且无目录限定的无效项）
inline nlohmann::json sanitizePinnedSearchesJson(const nlohmann::json& raw, std::size_t maxItems = 48u) {
    nlohmann::json out = nlohmann::json::array();
    if (!raw.is_array() || maxItems == 0) {
        return out;
    }
    const auto trimView = [](std::string_view sv) noexcept -> std::string_view {
        while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) sv.remove_prefix(1);
        while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.back()))) sv.remove_suffix(1);
        return sv;
    };
    for (const auto& item : raw) {
        if (out.size() >= maxItems) break;
        if (!item.is_object()) continue;
        std::string_view querySv;
        if (const auto qIt = item.find("query"); qIt != item.end() && qIt->is_string()) {
            querySv = trimView(qIt->get_ref<const std::string&>());
        }
        std::string_view scopeSv;
        if (const auto sIt = item.find("folderScope"); sIt != item.end() && sIt->is_string()) {
            scopeSv = trimView(sIt->get_ref<const std::string&>());
        }
        if (querySv.empty() && scopeSv.empty()) {
            continue;
        }
        out.push_back(item);
    }
    return out;
}

/// 单一事实源双向对齐：`includeBookmarks` / `enableAppsAndCommands` / `webSearch` 与 `disabledResultTypes`
/// 彻底消除设置中心开关与视图排序面板之间的单向死锁与状态脑裂。
struct ResultTypeSyncState {
    std::vector<std::string> disabledResultTypes;
    bool includeBookmarks = true;
    bool enableAppsAndCommands = true;
    nlohmann::json webSearch = nlohmann::json::object();
};

struct ResultTypeSyncPatch {
    bool hasDisabledResultTypes = false;
    std::vector<std::string> disabledResultTypes;
    bool hasIncludeBookmarks = false;
    bool includeBookmarks = true;
    bool hasEnableAppsAndCommands = false;
    bool enableAppsAndCommands = true;
    bool hasWebSearch = false;
    nlohmann::json webSearch;
};

inline ResultTypeSyncPatch reconcileSearchResultTypeSettings(
    const ResultTypeSyncState& current,
    const nlohmann::json& params,
    const nlohmann::json* sanitizedIncomingWebSearch = nullptr) {
    ResultTypeSyncPatch out{};
    if (!params.is_object()) {
        return out;
    }

    const bool reqHasDisabled =
        params.contains("disabledResultTypes") && params["disabledResultTypes"].is_array();
    const bool reqHasBookmarks =
        params.contains("includeBookmarks") && params["includeBookmarks"].is_boolean();
    const bool reqHasAppsAndCommands =
        params.contains("enableAppsAndCommands") && params["enableAppsAndCommands"].is_boolean();
    const bool reqHasWebSearch =
        params.contains("webSearch") && params["webSearch"].is_object();
    const bool reqWebHasToggle =
        reqHasWebSearch &&
        (params["webSearch"].contains("enabled") || params["webSearch"].contains("showInResults"));

    std::vector<std::string> nextDisabled = reqHasDisabled
        ? normalizeDisabledResultTypes(params["disabledResultTypes"])
        : normalizeDisabledResultTypes(nlohmann::json(current.disabledResultTypes));

    const auto containsType = [](const std::vector<std::string>& list, std::string_view id) noexcept -> bool {
        return std::find(list.begin(), list.end(), id) != list.end();
    };
    const auto addType = [&](std::string_view id) {
        if (!containsType(nextDisabled, id)) {
            nextDisabled.emplace_back(id);
        }
    };
    const auto removeType = [&](std::string_view id) {
        nextDisabled.erase(
            std::remove(nextDisabled.begin(), nextDisabled.end(), id),
            nextDisabled.end());
    };

    if (reqHasDisabled) {
        out.hasDisabledResultTypes = true;
        out.disabledResultTypes = nextDisabled;

        out.hasIncludeBookmarks = true;
        out.includeBookmarks = reqHasBookmarks
            ? params["includeBookmarks"].get<bool>()
            : !containsType(nextDisabled, "bookmark");

        out.hasEnableAppsAndCommands = true;
        out.enableAppsAndCommands = reqHasAppsAndCommands
            ? params["enableAppsAndCommands"].get<bool>()
            : !(containsType(nextDisabled, "app") && containsType(nextDisabled, "command"));

        if (reqHasWebSearch && sanitizedIncomingWebSearch != nullptr) {
            out.hasWebSearch = true;
            out.webSearch = *sanitizedIncomingWebSearch;
        } else if (current.webSearch.is_object()) {
            const bool curEnabled = current.webSearch.value("enabled", true);
            const bool curShow = current.webSearch.value("showInResults", true);
            const bool webDisabled = containsType(nextDisabled, "web");
            if (!webDisabled && curEnabled && !curShow) {
                out.hasWebSearch = true;
                out.webSearch = current.webSearch;
                out.webSearch["showInResults"] = true;
            } else if (webDisabled && curEnabled && curShow) {
                out.hasWebSearch = true;
                out.webSearch = current.webSearch;
                out.webSearch["showInResults"] = false;
            }
        }
        return out;
    }

    bool disabledMutated = false;
    if (reqHasBookmarks) {
        const bool bm = params["includeBookmarks"].get<bool>();
        out.hasIncludeBookmarks = true;
        out.includeBookmarks = bm;
        if (bm) {
            removeType("bookmark");
        } else {
            addType("bookmark");
        }
        disabledMutated = true;
    }
    if (reqHasAppsAndCommands) {
        const bool ac = params["enableAppsAndCommands"].get<bool>();
        out.hasEnableAppsAndCommands = true;
        out.enableAppsAndCommands = ac;
        if (ac) {
            removeType("app");
            removeType("command");
        } else {
            addType("app");
            addType("command");
        }
        disabledMutated = true;
    }
    if (reqHasWebSearch && sanitizedIncomingWebSearch != nullptr) {
        out.hasWebSearch = true;
        out.webSearch = *sanitizedIncomingWebSearch;
        if (reqWebHasToggle) {
            const bool webActive =
                out.webSearch.value("enabled", true) && out.webSearch.value("showInResults", true);
            if (webActive) {
                removeType("web");
            } else {
                addType("web");
            }
            disabledMutated = true;
        }
    }
    if (disabledMutated) {
        out.hasDisabledResultTypes = true;
        out.disabledResultTypes = std::move(nextDisabled);
    }
    return out;
}

/// 判定查询文本是否显式包含快捷方式筛选前缀（lnk: / shortcut: / shortcuts: / 快捷方式:）
inline bool queryHasExplicitShortcutPrefix(std::string_view query) noexcept {
    std::size_t i = 0;
    const std::size_t n = query.size();
    while (i < n) {
        while (i < n && std::isspace(static_cast<unsigned char>(query[i]))) ++i;
        if (i >= n) break;
        const std::size_t tokenStart = i;
        bool inQuotes = false;
        while (i < n) {
            const char ch = query[i];
            if (ch == '"') {
                inQuotes = !inQuotes;
                ++i;
                continue;
            }
            if (!inQuotes && (std::isspace(static_cast<unsigned char>(ch)) || ch == '|')) {
                break;
            }
            ++i;
        }
        std::string_view token = query.substr(tokenStart, i - tokenStart);
        if (!token.empty() && token.front() == '!') {
            token.remove_prefix(1);
        }
        auto startsWithNoCase = [](std::string_view text, std::string_view prefix) noexcept {
            if (text.size() < prefix.size()) return false;
            for (std::size_t k = 0; k < prefix.size(); ++k) {
                if (std::tolower(static_cast<unsigned char>(text[k])) !=
                    std::tolower(static_cast<unsigned char>(prefix[k]))) {
                    return false;
                }
            }
            return true;
        };
        if (startsWithNoCase(token, "lnk:") ||
            startsWithNoCase(token, "shortcut:") ||
            startsWithNoCase(token, "shortcuts:") ||
            token.starts_with("\xE5\xBF\xAB\xE6\x8D\xB7\xE6\x96\xB9\xE5\xBC\x8F:")) {
            return true;
        }
    }
    return false;
}

/// 解析 `openViewport` 的文件/文件夹/快捷方式过滤位与最大命中封顶（请求参数优先，缺省回退全局配置）
struct ViewportFilterOptions {
    bool excludeFolders = false;
    bool excludeFiles = false;
    bool excludeShortcuts = false;
    int maxResults = 0;  // 0 表示不限
};

inline ViewportFilterOptions resolveViewportFilterOptions(
    const nlohmann::json& req,
    const std::vector<std::string>& configDisabledResultTypes,
    int configMaxResults) {
    ViewportFilterOptions opts{};
    const auto disabledList = (req.is_object() && req.contains("disabledResultTypes") && req["disabledResultTypes"].is_array())
        ? normalizeDisabledResultTypes(req["disabledResultTypes"])
        : normalizeDisabledResultTypes(nlohmann::json(configDisabledResultTypes));
    const bool disFolder = std::find(disabledList.begin(), disabledList.end(), "folder") != disabledList.end();
    const bool disFile = std::find(disabledList.begin(), disabledList.end(), "file") != disabledList.end();
    const bool disShortcut = std::find(disabledList.begin(), disabledList.end(), "shortcut") != disabledList.end();
    opts.excludeFolders = (req.is_object() && req.contains("excludeFolders") && req["excludeFolders"].is_boolean())
        ? req["excludeFolders"].get<bool>()
        : disFolder;
    opts.excludeFiles = (req.is_object() && req.contains("excludeFiles") && req["excludeFiles"].is_boolean())
        ? req["excludeFiles"].get<bool>()
        : disFile;
    opts.excludeShortcuts = (req.is_object() && req.contains("excludeShortcuts") && req["excludeShortcuts"].is_boolean())
        ? req["excludeShortcuts"].get<bool>()
        : disShortcut;
    if (req.is_object() && req.contains("query") && req["query"].is_string() &&
        queryHasExplicitShortcutPrefix(req["query"].get_ref<const std::string&>())) {
        opts.excludeShortcuts = false;
    }

    int mr = configMaxResults;
    if (req.is_object()) {
        if (const auto it = req.find("maxResults"); it != req.end() && !it->is_null()) {
            if (it->is_number_integer()) {
                mr = it->get<int>();
            } else if (it->is_number_unsigned()) {
                const auto u = it->get<std::uint64_t>();
                mr = (u > static_cast<std::uint64_t>((std::numeric_limits<int>::max)()))
                    ? (std::numeric_limits<int>::max)()
                    : static_cast<int>(u);
            }
        }
    }
    opts.maxResults = mr > 0 ? mr : 0;
    return opts;
}

/// 判定查询是否显式带有依赖全盘文件/正文索引服务的限定语法前缀或路径分隔符
inline bool queryHasExplicitFileServiceSyntax(std::string_view rawQuery) {
    while (!rawQuery.empty() && std::isspace(static_cast<unsigned char>(rawQuery.front()))) {
        rawQuery.remove_prefix(1);
    }
    if (rawQuery.empty()) return false;
    if (rawQuery.find('\\') != std::string_view::npos || rawQuery.find('/') != std::string_view::npos) {
        return true;
    }
    if (queryHasExplicitShortcutPrefix(rawQuery)) {
        return true;
    }
    std::string lower;
    lower.reserve((std::min<size_t>)(rawQuery.size(), 96u));
    for (size_t i = 0; i < rawQuery.size() && i < 96u; ++i) {
        const unsigned char c = static_cast<unsigned char>(rawQuery[i]);
        lower.push_back((c >= 'A' && c <= 'Z') ? static_cast<char>(c - 'A' + 'a') : static_cast<char>(c));
    }
    static constexpr const char* kFilePrefixes[] = {
        "content:", "ext:", "folder:", "dir:", "doc:", "pic:", "img:", "image:",
        "audio:", "code:", "video:", "archive:", "zip:", "size:", "dm:", "dc:",
        "regex:", "r:", "path:", "file:", "dupe:", "sizedupe:", "namedupe:",
        "size-dupe:", "name-dupe:",
        "\xE9\x87\x8D\xE5\xA4\x8D:", "\xE5\x90\x8C\xE5\xA4\xA7\xE5\xB0\x8F:",
        "\xE9\x87\x8D\xE5\xA4\x8D\xEF\xBC\x9A", "\xE5\x90\x8C\xE5\xA4\xA7\xE5\xB0\x8F\xEF\xBC\x9A",
    };
    for (const char* pfx : kFilePrefixes) {
        const size_t len = std::char_traits<char>::length(pfx);
        if (lower.compare(0, len, pfx) == 0) return true;
        if (lower.find(std::string(" ") + pfx) != std::string::npos) return true;
    }
    return false;
}

/// 两级惰性唤醒后端硬守卫：当用户同时关闭了「文件夹」与「文件」且本次查询无目录作用域、
/// 无显式文件/全文/快捷方式限定语法时，openViewport 直接在进程内走 0ms 本地融合返回，绝不拉起搜索服务。
inline bool shouldBypassFileServiceForViewport(const ViewportFilterOptions& opts,
                                               std::string_view query,
                                               bool hasFolderScope) {
    return opts.excludeFolders && opts.excludeFiles && !hasFolderScope && !queryHasExplicitFileServiceSyntax(query);
}

inline nlohmann::json invalidSearchRequest(const std::string& message) {
    return {
        {"results", nlohmann::json::array()},
        {"available", true},
        {"status", "ready"},
        {"error", message}
    };
}

inline bool validStringArray(const nlohmann::json& params, const char* key,
                             std::size_t maxItems, std::size_t maxStringBytes) {
    const auto it = params.find(key);
    if (it == params.end() || it->is_null()) return true;
    if (!it->is_array() || it->size() > maxItems) return false;
    return std::all_of(it->begin(), it->end(), [maxStringBytes](const auto& value) {
        return value.is_string() &&
               value.template get_ref<const std::string&>().size() <= maxStringBytes;
    });
}

inline constexpr int searchDbScaleTier(uint64_t totalRecords) noexcept {
    if (totalRecords == 0) return 0;
    if (totalRecords < 500000ULL) return 1;
    if (totalRecords < 2000000ULL) return 2;
    return 3;
}

}  // namespace tools3000::search
