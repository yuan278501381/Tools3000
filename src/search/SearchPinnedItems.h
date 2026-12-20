#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SearchPinnedItems.h — 搜索「常用固定项 & 本地启动项」单一事实源 (SSOT)
//
// 职责：
//   1. 统一建模与清洗 `/search/pinnedItems`（融合 #342 首页固定应用/文件/快捷方式
//      与 #215 手动添加便携程序 + 自定义关键词精确命中置顶直达）；
//   2. 归一化快捷启动页 3 大区块顺序（pinnedItems / pinnedSearches / history）；
//   3. 零开销精确关键词命中匹配与融合列表置顶去重（不干扰非精确关键词的常规排序）；
//   4. 轻量目标路径存活探测，供前端提示便携程序换目录后的「路径已失效 · 重新定位」。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SEARCH_SEARCHPINNEDITEMS_H
#define TOOLS3000_SEARCH_SEARCHPINNEDITEMS_H

#include "core/utils/WinUtils.h"

#include <windows.h>
#include <nlohmann/json.hpp>

#include <algorithm>
#include <array>
#include <cctype>
#include <cstddef>
#include <filesystem>
#include <string>
#include <string_view>
#include <unordered_set>
#include <vector>

namespace tools3000::search {

inline constexpr std::size_t kMaxPinnedLaunchItems = 200u;
inline constexpr std::size_t kMaxPinnedCategories = 24u;
inline constexpr std::size_t kMaxPinnedCategoryNameBytes = 48u;
inline constexpr std::size_t kMaxPinnedKeywordsPerItem = 8u;
inline constexpr std::size_t kMaxPinnedTitleBytes = 128u;
inline constexpr std::size_t kMaxPinnedArgsBytes = 512u;
inline constexpr std::size_t kMaxPinnedKeywordBytes = 64u;

inline constexpr std::array<const char*, 3> kDefaultHomeSectionOrder = {
    "pinnedItems",
    "pinnedSearches",
    "history",
};

namespace pinned_detail {

inline std::string_view trimAsciiSv(std::string_view sv) noexcept {
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.front()))) {
        sv.remove_prefix(1);
    }
    while (!sv.empty() && std::isspace(static_cast<unsigned char>(sv.back()))) {
        sv.remove_suffix(1);
    }
    return sv;
}

inline std::string toLowerAsciiCopy(std::string_view sv) {
    std::string out;
    out.reserve(sv.size());
    for (unsigned char ch : sv) {
        out.push_back((ch >= 'A' && ch <= 'Z') ? static_cast<char>(ch + 32) : static_cast<char>(ch));
    }
    return out;
}

inline std::string normalizeTargetDedupKey(std::string_view rawTarget) {
    std::string out = toLowerAsciiCopy(trimAsciiSv(rawTarget));
    const bool isUri = (out.find("://") != std::string::npos) || out.starts_with("shell:");
    if (!isUri) {
        for (char& ch : out) {
            if (ch == '/') ch = '\\';
        }
        while (out.size() > 3 && out.back() == '\\') {
            out.pop_back();
        }
    }
    return out;
}

inline bool isKnownPinnedKind(std::string_view kind) noexcept {
    return kind == "app" || kind == "shortcut" || kind == "file" ||
           kind == "folder" || kind == "bookmark" || kind == "command";
}

inline std::string inferPinnedKind(std::string_view target, bool isDirectory) {
    const std::string low = toLowerAsciiCopy(trimAsciiSv(target));
    if (low.starts_with("http://") || low.starts_with("https://")) return "bookmark";
    if (low.starts_with("cmd://") || low.starts_with("ws://")) return "command";
    if (low.starts_with("shell:appsfolder")) return "app";
    if (isDirectory) return "folder";
    if (low.ends_with(".lnk") || low.ends_with(".url") || low.ends_with(".appref-ms")) return "shortcut";
    if (low.ends_with(".exe") || low.ends_with(".bat") || low.ends_with(".cmd") || low.ends_with(".msc")) {
        return "app";
    }
    return "file";
}

inline std::string deriveDefaultTitleFromTarget(std::string_view target) {
    const std::string trimmed(trimAsciiSv(target));
    if (trimmed.empty()) return {};
    const std::string low = toLowerAsciiCopy(trimmed);
    if (low.starts_with("http://") || low.starts_with("https://") ||
        low.starts_with("cmd://") || low.starts_with("ws://") ||
        low.starts_with("shell:")) {
        return trimmed.size() > kMaxPinnedTitleBytes ? trimmed.substr(0, kMaxPinnedTitleBytes) : trimmed;
    }
    std::string normalized = trimmed;
    while (normalized.size() > 3 && (normalized.back() == '\\' || normalized.back() == '/')) {
        normalized.pop_back();
    }
    const std::size_t sep = normalized.find_last_of("\\/");
    std::string leaf = (sep == std::string::npos) ? normalized : normalized.substr(sep + 1);
    if (leaf.empty()) leaf = normalized;
    const std::string leafLow = toLowerAsciiCopy(leaf);
    for (const std::string_view ext : {std::string_view(".lnk"), std::string_view(".exe"),
                                       std::string_view(".url"), std::string_view(".appref-ms")}) {
        if (leaf.size() > ext.size() &&
            leafLow.compare(leafLow.size() - ext.size(), ext.size(), ext) == 0) {
            leaf.resize(leaf.size() - ext.size());
            break;
        }
    }
    return leaf.empty() ? normalized : leaf;
}

inline std::string extractDirectoryUtf8(std::string_view target) {
    const std::string trimmed(trimAsciiSv(target));
    if (trimmed.empty()) return {};
    const std::string low = toLowerAsciiCopy(trimmed);
    if (low.starts_with("http://") || low.starts_with("https://") ||
        low.starts_with("cmd://") || low.starts_with("ws://") ||
        low.starts_with("shell:")) {
        return {};
    }
    std::string normalized = trimmed;
    while (normalized.size() > 3 && (normalized.back() == '\\' || normalized.back() == '/')) {
        normalized.pop_back();
    }
    const std::size_t sep = normalized.find_last_of("\\/");
    if (sep == std::string::npos) return {};
    if (sep == 2 && normalized[1] == ':') return normalized.substr(0, 3);
    return normalized.substr(0, sep);
}

inline std::string extractExtensionLowerUtf8(std::string_view target) {
    const std::string trimmed(trimAsciiSv(target));
    const std::size_t sep = trimmed.find_last_of("\\/");
    const std::size_t dot = trimmed.find_last_of('.');
    if (dot == std::string::npos || (sep != std::string::npos && dot < sep)) {
        return {};
    }
    return toLowerAsciiCopy(std::string_view(trimmed).substr(dot + 1));
}

inline std::vector<std::string> sanitizeKeywordList(const nlohmann::json& raw) {
    std::vector<std::string> out;
    std::unordered_set<std::string> seen;

    auto pushToken = [&](std::string_view token) {
        if (out.size() >= kMaxPinnedKeywordsPerItem) return;
        token = trimAsciiSv(token);
        if (token.empty() || token.size() > kMaxPinnedKeywordBytes) return;
        const std::string key = toLowerAsciiCopy(token);
        if (seen.insert(key).second) {
            out.emplace_back(token);
        }
    };

    auto pushDelimited = [&](std::string_view text) {
        std::size_t pos = 0;
        while (pos < text.size() && out.size() < kMaxPinnedKeywordsPerItem) {
            std::size_t next = pos;
            while (next < text.size() && text[next] != ',' && text[next] != ';' &&
                   text[next] != '\n' && text[next] != '\r') {
                ++next;
            }
            pushToken(text.substr(pos, next - pos));
            pos = (next < text.size()) ? next + 1 : next;
        }
    };

    if (raw.is_array()) {
        for (const auto& entry : raw) {
            if (entry.is_string()) {
                pushDelimited(entry.get_ref<const std::string&>());
            }
        }
    } else if (raw.is_string()) {
        pushDelimited(raw.get_ref<const std::string&>());
    }
    return out;
}

inline bool isLocalFilesystemTarget(std::string_view target) noexcept {
    const std::string_view sv = trimAsciiSv(target);
    if (sv.empty()) return false;
    const std::string low = toLowerAsciiCopy(sv);
    if (low.starts_with("http://") || low.starts_with("https://") ||
        low.starts_with("cmd://") || low.starts_with("ws://") ||
        low.starts_with("shell:")) {
        return false;
    }
    return (sv.size() >= 2 && sv[1] == ':') || sv.starts_with("\\\\");
}

}  // namespace pinned_detail

/// 归一化快捷启动页 3 区块顺序（pinnedItems / pinnedSearches / history），确保不缺项、不重复。
inline std::vector<std::string> normalizeHomeSectionOrder(const nlohmann::json& raw) {
    std::vector<std::string> out;
    std::unordered_set<std::string> seen;
    auto isValid = [](std::string_view id) noexcept {
        return id == "pinnedItems" || id == "pinnedSearches" || id == "history";
    };
    if (raw.is_array()) {
        for (const auto& item : raw) {
            if (!item.is_string()) continue;
            const std::string id(pinned_detail::trimAsciiSv(item.get_ref<const std::string&>()));
            if (isValid(id) && seen.insert(id).second) {
                out.push_back(id);
            }
        }
    }
    for (const char* defId : kDefaultHomeSectionOrder) {
        if (seen.insert(defId).second) {
            out.emplace_back(defId);
        }
    }
    return out;
}

inline std::string normalizePinnedSortMode(std::string_view raw) {
    const std::string low = pinned_detail::toLowerAsciiCopy(pinned_detail::trimAsciiSv(raw));
    return (low == "frequency") ? std::string("frequency") : std::string("manual");
}

inline std::string sanitizeCategoryColorHex(std::string_view raw) {
    const std::string_view sv = pinned_detail::trimAsciiSv(raw);
    if (sv.size() == 7 && sv[0] == '#') {
        bool ok = true;
        for (std::size_t i = 1; i < 7; ++i) {
            if (!std::isxdigit(static_cast<unsigned char>(sv[i]))) {
                ok = false;
                break;
            }
        }
        if (ok) return std::string(sv);
    }
    return {};
}

/// 规整并去重 `/search/pinnedCategories` 自定义分类数组（上限 24 个）
inline nlohmann::json sanitizePinnedCategoriesJson(
    const nlohmann::json& raw,
    std::size_t maxCategories = kMaxPinnedCategories) {
    nlohmann::json out = nlohmann::json::array();
    if (!raw.is_array() || maxCategories == 0) {
        return out;
    }
    std::unordered_set<std::string> seenIds;
    std::unordered_set<std::string> seenNames;
    std::size_t seq = 1;
    for (const auto& entry : raw) {
        if (out.size() >= maxCategories) break;
        if (!entry.is_object()) continue;
        std::string name = entry.contains("name") && entry["name"].is_string()
            ? std::string(pinned_detail::trimAsciiSv(entry["name"].get_ref<const std::string&>()))
            : std::string{};
        if (name.empty()) continue;
        if (name.size() > kMaxPinnedCategoryNameBytes) {
            name.resize(kMaxPinnedCategoryNameBytes);
        }
        const std::string nameKey = pinned_detail::toLowerAsciiCopy(name);
        if (!seenNames.insert(nameKey).second) continue;

        std::string id = entry.contains("id") && entry["id"].is_string()
            ? std::string(pinned_detail::trimAsciiSv(entry["id"].get_ref<const std::string&>()))
            : std::string{};
        if (id.empty() || !seenIds.insert(id).second) {
            do {
                id = "pcat_" + std::to_string(seq++);
            } while (!seenIds.insert(id).second);
        }

        const std::string color = entry.contains("color") && entry["color"].is_string()
            ? sanitizeCategoryColorHex(entry["color"].get_ref<const std::string&>())
            : std::string{};

        out.push_back({
            {"id", std::move(id)},
            {"name", std::move(name)},
            {"color", color},
        });
    }
    return out;
}

/// 规整并去重 `/search/pinnedItems` 数组（上限 200 条），确保字段干净、跨端同构。
inline nlohmann::json sanitizePinnedItemsJson(
    const nlohmann::json& raw,
    std::size_t maxItems = kMaxPinnedLaunchItems) {
    nlohmann::json out = nlohmann::json::array();
    if (!raw.is_array() || maxItems == 0) {
        return out;
    }
    std::unordered_set<std::string> seenTargets;
    std::unordered_set<std::string> seenIds;
    std::size_t seq = 1;
    for (const auto& item : raw) {
        if (out.size() >= maxItems) break;
        if (!item.is_object()) continue;

        const std::string target(pinned_detail::trimAsciiSv(
            item.contains("target") && item["target"].is_string()
                ? item["target"].get_ref<const std::string&>()
                : (item.contains("path") && item["path"].is_string()
                       ? item["path"].get_ref<const std::string&>()
                       : std::string{})));
        if (target.empty()) continue;

        const std::string targetKey = pinned_detail::normalizeTargetDedupKey(target);
        if (targetKey.empty() || !seenTargets.insert(targetKey).second) {
            continue;
        }

        const bool isDirectory = item.value("isDirectory", false);
        std::string kind = item.contains("kind") && item["kind"].is_string()
            ? pinned_detail::toLowerAsciiCopy(pinned_detail::trimAsciiSv(item["kind"].get_ref<const std::string&>()))
            : std::string{};
        if (!pinned_detail::isKnownPinnedKind(kind)) {
            kind = pinned_detail::inferPinnedKind(target, isDirectory);
        }
        const bool effectiveDir = isDirectory || (kind == "folder");

        std::string title = item.contains("title") && item["title"].is_string()
            ? std::string(pinned_detail::trimAsciiSv(item["title"].get_ref<const std::string&>()))
            : (item.contains("name") && item["name"].is_string()
                   ? std::string(pinned_detail::trimAsciiSv(item["name"].get_ref<const std::string&>()))
                   : std::string{});
        if (title.empty()) {
            title = pinned_detail::deriveDefaultTitleFromTarget(target);
        }
        if (title.size() > kMaxPinnedTitleBytes) {
            title.resize(kMaxPinnedTitleBytes);
        }

        std::string args = item.contains("args") && item["args"].is_string()
            ? std::string(pinned_detail::trimAsciiSv(item["args"].get_ref<const std::string&>()))
            : std::string{};
        if (args.size() > kMaxPinnedArgsBytes) {
            args.resize(kMaxPinnedArgsBytes);
        }

        std::vector<std::string> keywords;
        if (item.contains("keywords")) {
            keywords = pinned_detail::sanitizeKeywordList(item["keywords"]);
        } else if (item.contains("keyword") && item["keyword"].is_string()) {
            keywords = pinned_detail::sanitizeKeywordList(item["keyword"]);
        }

        std::string id = item.contains("id") && item["id"].is_string()
            ? std::string(pinned_detail::trimAsciiSv(item["id"].get_ref<const std::string&>()))
            : std::string{};
        if (id.empty() || !seenIds.insert(id).second) {
            do {
                id = "pitem_" + std::to_string(seq++);
            } while (!seenIds.insert(id).second);
        }

        const bool showOnHome = item.value("showOnHome", true);
        std::string categoryId = item.contains("categoryId") && item["categoryId"].is_string()
            ? std::string(pinned_detail::trimAsciiSv(item["categoryId"].get_ref<const std::string&>()))
            : std::string{};
        if (categoryId.size() > 64u) {
            categoryId.resize(64u);
        }
        auto readNonNegativeU64 = [&](const char* field) -> uint64_t {
            if (!item.contains(field)) return 0ULL;
            const auto& v = item[field];
            if (v.is_number_unsigned()) return v.get<uint64_t>();
            if (v.is_number_integer()) {
                const int64_t n = v.get<int64_t>();
                return n > 0 ? static_cast<uint64_t>(n) : 0ULL;
            }
            return 0ULL;
        };
        const uint64_t launchCount = readNonNegativeU64("launchCount");
        const uint64_t lastLaunchedAt = readNonNegativeU64("lastLaunchedAt");

        out.push_back({
            {"id", std::move(id)},
            {"kind", std::move(kind)},
            {"title", std::move(title)},
            {"target", target},
            {"args", std::move(args)},
            {"keywords", std::move(keywords)},
            {"showOnHome", showOnHome},
            {"isDirectory", effectiveDir},
            {"categoryId", std::move(categoryId)},
            {"launchCount", launchCount},
            {"lastLaunchedAt", lastLaunchedAt},
        });
    }
    return out;
}

/// 为每条固定项附加本机路径是否失效（missing），不触碰网络/URL/shell URI，零阻塞。
inline nlohmann::json annotatePinnedItemsMissingStatus(nlohmann::json items) {
    if (!items.is_array()) return nlohmann::json::array();
    for (auto& item : items) {
        if (!item.is_object()) continue;
        const std::string target = item.value("target", std::string{});
        bool missing = false;
        if (pinned_detail::isLocalFilesystemTarget(target)) {
            const std::wstring wpath = tools3000::core::WinUtils::utf8ToWstring(target);
            if (!wpath.empty()) {
                const DWORD attrs = GetFileAttributesW(wpath.c_str());
                if (attrs == INVALID_FILE_ATTRIBUTES) {
                    const DWORD err = GetLastError();
                    missing = (err == ERROR_FILE_NOT_FOUND ||
                               err == ERROR_PATH_NOT_FOUND ||
                               err == ERROR_INVALID_DRIVE ||
                               err == ERROR_NOT_READY ||
                               err == ERROR_DEV_NOT_EXIST);
                }
            }
        }
        item["missing"] = missing;
    }
    return items;
}

/// 精确匹配本地启动项的自定义关键词（忽略首尾空白与 ASCII 大小写）。
/// 仅精确命中时返回置顶结果，非精确关键词查询返回空数组，100% 不干扰其他查询排序 (#215)。
inline nlohmann::json matchPinnedItemsForExactKeyword(
    const nlohmann::json& pinnedItems,
    std::string_view rawQuery) {
    nlohmann::json matches = nlohmann::json::array();
    if (!pinnedItems.is_array()) return matches;

    const std::string qLower = pinned_detail::toLowerAsciiCopy(pinned_detail::trimAsciiSv(rawQuery));
    if (qLower.empty()) return matches;

    for (const auto& item : pinnedItems) {
        if (!item.is_object()) continue;
        if (!item.contains("keywords") || !item["keywords"].is_array()) continue;
        std::string matchedKw;
        for (const auto& kwVal : item["keywords"]) {
            if (!kwVal.is_string()) continue;
            const std::string_view kwSv = pinned_detail::trimAsciiSv(kwVal.get_ref<const std::string&>());
            if (!kwSv.empty() && pinned_detail::toLowerAsciiCopy(kwSv) == qLower) {
                matchedKw = std::string(kwSv);
                break;
            }
        }
        if (matchedKw.empty()) continue;

        const std::string target = item.value("target", std::string{});
        if (target.empty()) continue;
        const std::string kind = item.value("kind", std::string{"app"});
        const std::string title = item.value("title", pinned_detail::deriveDefaultTitleFromTarget(target));
        const std::string args = item.value("args", std::string{});
        const bool isDir = item.value("isDirectory", kind == "folder");

        const std::string resultType = (kind == "folder") ? std::string("file") : kind;
        nlohmann::json hit = {
            {"name", title},
            {"path", target},
            {"directory", pinned_detail::extractDirectoryUtf8(target)},
            {"extension", isDir ? std::string{} : pinned_detail::extractExtensionLowerUtf8(target)},
            {"isDirectory", isDir},
            {"size", 0},
            {"resultType", resultType},
            {"score", 1000000.0},
            {"launcherScore", 1000000},
            {"topHitPinned", true},
            {"pinnedKeywordMatch", true},
            {"matchedKeyword", matchedKw},
            {"pinnedItemId", item.value("id", std::string{})},
        };
        if (!args.empty()) {
            hit["launchArgs"] = args;
        }
        if (kind == "command" && target.rfind("cmd://", 0) == 0) {
            hit["commandId"] = target.substr(6);
        }
        matches.push_back(std::move(hit));
    }
    return matches;
}

/// 将精确命中的本地启动项置顶到搜索结果最前面，并按规范化路径自动去重，避免同文件出现两次。
inline nlohmann::json prependPinnedKeywordMatches(
    const nlohmann::json& exactMatches,
    const nlohmann::json& existingResults) {
    if (!exactMatches.is_array() || exactMatches.empty()) {
        return existingResults.is_array() ? existingResults : nlohmann::json::array();
    }
    nlohmann::json out = nlohmann::json::array();
    std::unordered_set<std::string> seenKeys;
    for (const auto& m : exactMatches) {
        if (!m.is_object()) continue;
        const std::string key = pinned_detail::normalizeTargetDedupKey(m.value("path", std::string{}));
        if (!key.empty()) seenKeys.insert(key);
        out.push_back(m);
    }
    if (existingResults.is_array()) {
        for (const auto& item : existingResults) {
            if (!item.is_object()) continue;
            const std::string key = pinned_detail::normalizeTargetDedupKey(item.value("path", std::string{}));
            if (!key.empty() && seenKeys.find(key) != seenKeys.end()) {
                continue;
            }
            out.push_back(item);
        }
    }
    return out;
}

}  // namespace tools3000::search

#endif  // TOOLS3000_SEARCH_SEARCHPINNEDITEMS_H
