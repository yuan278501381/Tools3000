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

inline bool startsWithIgnoreCaseAscii(std::string_view text, std::string_view prefix) noexcept {
    if (text.size() < prefix.size()) return false;
    for (std::size_t k = 0; k < prefix.size(); ++k) {
        const unsigned char a = static_cast<unsigned char>(text[k]);
        const unsigned char b = static_cast<unsigned char>(prefix[k]);
        const unsigned char la =
            (a >= 'A' && a <= 'Z') ? static_cast<unsigned char>(a - 'A' + 'a') : a;
        const unsigned char lb =
            (b >= 'A' && b <= 'Z') ? static_cast<unsigned char>(b - 'A' + 'a') : b;
        if (la != lb) return false;
    }
    return true;
}

/// 单一事实源查询词元遍历原语（SSOT）：
/// - 正确跳过顶层空白与 `|` 或运算符分隔符；
/// - 保留双引号内含空白与 `|` 的完整词元；
/// - 内置防御性单调进度守卫：无论外层或内层处于何种边界输入，单轮迭代均严格推进索引 `i`，
///   从结构上 100% 杜绝死循环（根治 Issue #541）。
template <typename Fn>
inline bool anyQueryToken(std::string_view query, Fn&& predicate)
    noexcept(noexcept(predicate(std::string_view{}))) {
    std::size_t i = 0;
    const std::size_t n = query.size();
    while (i < n) {
        const std::size_t iterStart = i;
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

        if (i > tokenStart) {
            if (predicate(query.substr(tokenStart, i - tokenStart))) {
                return true;
            }
        }
        // 防御性单调进度守卫：确保任何异常分支下索引严格前进
        if (i <= iterStart) {
            ++i;
        }
    }
    return false;
}

template <typename Fn>
inline void forEachQueryToken(std::string_view query, Fn&& visitor)
    noexcept(noexcept(visitor(std::string_view{}))) {
    (void)anyQueryToken(
        query,
        [&](std::string_view token) noexcept(noexcept(visitor(std::string_view{}))) -> bool {
            visitor(token);
            return false;
        });
}

inline bool hasExplicitContentQuerySyntax(std::string_view query) noexcept {
    return anyQueryToken(query, [](std::string_view token) noexcept -> bool {
        if (!token.empty() && token.front() == '!') {
            token.remove_prefix(1);
        }
        if (token.empty()) return false;

        if (startsWithIgnoreCaseAscii(token, "content:")) {
            return true;
        }
        // UTF-8 "内容:" / "内容：" / "文档内容:" / "文档内容："
        if (token.starts_with("\xE5\x86\x85\xE5\xAE\xB9:") ||
            token.starts_with("\xE5\x86\x85\xE5\xAE\xB9\xEF\xBC\x9A") ||
            token.starts_with("\xE6\x96\x87\xE6\xA1\xA3\xE5\x86\x85\xE5\xAE\xB9:") ||
            token.starts_with("\xE6\x96\x87\xE6\xA1\xA3\xE5\x86\x85\xE5\xAE\xB9\xEF\xBC\x9A")) {
            return true;
        }
        if (startsWithIgnoreCaseAscii(token, "c:") && token.size() > 2 &&
            token[2] != '\\' && token[2] != '/') {
            return true;
        }
        return false;
    });
}

/// 判定查询是否显式请求检索 `$` 开头的 NTFS 系统元数据（如 `$Txf` / `folder:$RmMetadata` / `C:\$Extend`）
inline bool queryRequestsDollarMetadata(std::string_view query) noexcept {
    return anyQueryToken(query, [](std::string_view tok) noexcept -> bool {
        if (tok.empty() || tok.front() == '!') return false;
        while (tok.size() >= 2 && tok.front() == '"' && tok.back() == '"') {
            tok.remove_prefix(1);
            tok.remove_suffix(1);
        }
        while (!tok.empty()) {
            const std::size_t colon = tok.find(':');
            if (colon == std::string_view::npos || colon == 0) break;
            // 保留盘符前缀（如 C:\$Extend），仅剥离修饰符前缀（如 folder:$RmMetadata / file:$Txf）
            if (colon == 1 && std::isalpha(static_cast<unsigned char>(tok[0])) &&
                (tok.size() == 2 || tok[2] == '\\' || tok[2] == '/')) {
                break;
            }
            tok.remove_prefix(colon + 1);
            while (!tok.empty() && tok.front() == '"') tok.remove_prefix(1);
        }
        if (tok.empty()) return false;
        return tok.front() == '$' || tok.find("\\$") != std::string_view::npos ||
               tok.find("/$") != std::string_view::npos;
    });
}

inline constexpr bool isPipeTransientBusyError(DWORD pipeError) noexcept {
    return pipeError == ERROR_PIPE_BUSY || pipeError == ERROR_SEM_TIMEOUT;
}

/// 规整呼出默认搜索分类 ID（向后兼容：空值、"content" 或非法值统一安全回退至 "all"）
inline std::string normalizeDefaultSearchCategory(std::string_view raw) {
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.front()))) raw.remove_prefix(1);
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.back()))) raw.remove_suffix(1);
    std::string lower;
    lower.reserve(raw.size());
    for (unsigned char ch : raw) {
        lower.push_back((ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch - 'A' + 'a') : static_cast<char>(ch));
    }
    static constexpr std::string_view kAllowedCategories[] = {
        "all", "app", "file", "folder", "bookmark", "system",
        "doc", "image", "video", "audio", "code", "archive", "shortcut"
    };
    for (const std::string_view allowed : kAllowedCategories) {
        if (lower == allowed) {
            return lower;
        }
    }
    return "all";
}

/// 规整呼出默认「常用搜索」ID（去空白、限长 128 字节）
inline std::string normalizeDefaultPinnedSearchId(std::string_view raw) {
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.front()))) raw.remove_prefix(1);
    while (!raw.empty() && std::isspace(static_cast<unsigned char>(raw.back()))) raw.remove_suffix(1);
    if (raw.empty() || raw.size() > 128u) {
        return {};
    }
    return std::string(raw);
}

/// 校验并返回当前有效的默认「常用搜索」ID：仅当该 ID 存在于已保存 `pinnedSearches` 数组中时保留，
/// 否则返回空串以便调用方优雅回退至 `defaultCategory`（再兜底 `"all"`）。
inline std::string resolveEffectiveDefaultPinnedSearchId(
    std::string_view rawId,
    const nlohmann::json& pinnedSearches) {
    std::string clean = normalizeDefaultPinnedSearchId(rawId);
    if (clean.empty() || !pinnedSearches.is_array()) {
        return {};
    }
    for (const auto& item : pinnedSearches) {
        if (!item.is_object()) continue;
        const auto idIt = item.find("id");
        if (idIt != item.end() && idIt->is_string() && idIt->get_ref<const std::string&>() == clean) {
            return clean;
        }
    }
    return {};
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
    return anyQueryToken(query, [](std::string_view token) noexcept -> bool {
        if (!token.empty() && token.front() == '!') {
            token.remove_prefix(1);
        }
        if (token.empty()) return false;
        return startsWithIgnoreCaseAscii(token, "lnk:") ||
               startsWithIgnoreCaseAscii(token, "shortcut:") ||
               startsWithIgnoreCaseAscii(token, "shortcuts:") ||
               token.starts_with("\xE5\xBF\xAB\xE6\x8D\xB7\xE6\x96\xB9\xE5\xBC\x8F:") ||
               token.starts_with("\xE5\xBF\xAB\xE6\x8D\xB7\xE6\x96\xB9\xE5\xBC\x8F\xEF\xBC\x9A");
    });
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
inline bool queryHasExplicitFileServiceSyntax(std::string_view rawQuery) noexcept {
    while (!rawQuery.empty() && std::isspace(static_cast<unsigned char>(rawQuery.front()))) {
        rawQuery.remove_prefix(1);
    }
    if (rawQuery.empty()) return false;
    if (rawQuery.find('\\') != std::string_view::npos || rawQuery.find('/') != std::string_view::npos) {
        return true;
    }
    if (queryHasExplicitShortcutPrefix(rawQuery) || hasExplicitContentQuerySyntax(rawQuery)) {
        return true;
    }
    static constexpr std::string_view kFilePrefixes[] = {
        "content:", "ext:", "folder:", "dir:", "doc:", "pic:", "img:", "image:",
        "audio:", "code:", "video:", "archive:", "zip:", "size:", "dm:", "dc:",
        "regex:", "r:", "path:", "file:", "dupe:", "sizedupe:", "namedupe:",
        "size-dupe:", "name-dupe:",
        "\xE9\x87\x8D\xE5\xA4\x8D:", "\xE5\x90\x8C\xE5\xA4\xA7\xE5\xB0\x8F:",
        "\xE9\x87\x8D\xE5\xA4\x8D\xEF\xBC\x9A", "\xE5\x90\x8C\xE5\xA4\xA7\xE5\xB0\x8F\xEF\xBC\x9A",
    };
    return anyQueryToken(rawQuery, [](std::string_view token) noexcept -> bool {
        if (!token.empty() && token.front() == '!') {
            token.remove_prefix(1);
        }
        if (token.empty()) return false;
        for (const std::string_view pfx : kFilePrefixes) {
            if (startsWithIgnoreCaseAscii(token, pfx)) {
                return true;
            }
        }
        return false;
    });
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
