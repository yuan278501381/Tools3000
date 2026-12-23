// ─────────────────────────────────────────────────────────────────────────────
// InstalledAppIndexFusion.cpp — 7 类搜索结果优先级分桶融合与去重引擎
// ─────────────────────────────────────────────────────────────────────────────

#include "search/InstalledAppIndex.h"
#include "search/SearchTextMatcher.h"

#include <algorithm>
#include <array>
#include <string>
#include <string_view>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace tools3000::search {

namespace {

std::string trimAsciiCopy(std::string_view sv) {
    return std::string(text_match::trimAsciiView(sv));
}

std::string toLowerAsciiAndUtf8(std::string_view text) {
    return text_match::toLowerAscii(text);
}

std::string normalizePathForDedup(std::string_view rawPath) {
    std::string out = toLowerAsciiAndUtf8(trimAsciiCopy(rawPath));
    for (char& ch : out) {
        if (ch == '/') ch = '\\';
    }
    while (out.size() > 3 && out.back() == '\\') {
        out.pop_back();
    }
    return out;
}

std::string stripKnownAppExtensionLower(std::string_view name) {
    std::string lower = toLowerAsciiAndUtf8(trimAsciiCopy(name));
    static constexpr std::array<std::string_view, 5> kExts = {
        ".lnk", ".exe", ".appref-ms", ".url", ".bat"
    };
    for (const auto ext : kExts) {
        if (lower.size() > ext.size() &&
            lower.compare(lower.size() - ext.size(), ext.size(), ext) == 0) {
            lower.resize(lower.size() - ext.size());
            break;
        }
    }
    return trimAsciiCopy(lower);
}

bool isServiceAppShadowCandidate(const nlohmann::json& item) {
    const std::string path = item.value("path", "");
    if (path.empty()) return false;
    const std::string lower = normalizePathForDedup(path);
    if (lower.starts_with("shell:appsfolder")) {
        return true;
    }
    if (lower.ends_with(".lnk") &&
        (lower.find("\\start menu\\programs\\") != std::string::npos ||
         lower.find("\\microsoft\\windows\\start menu\\") != std::string::npos)) {
        return true;
    }
    return false;
}

bool isShortcutExtensionPathLower(std::string_view lowerPathOrName) noexcept {
    return lowerPathOrName.ends_with(".lnk") ||
           lowerPathOrName.ends_with(".url") ||
           lowerPathOrName.ends_with(".appref-ms") ||
           lowerPathOrName.ends_with(".desklink");
}

bool isShortcutJsonItem(const nlohmann::json& item) {
    if (!item.is_object() || item.value("isDirectory", false)) {
        return false;
    }
    if (item.value("resultType", "") == "shortcut") {
        return true;
    }
    const std::string lowerPath = toLowerAsciiAndUtf8(item.value("path", ""));
    if (!lowerPath.empty() && isShortcutExtensionPathLower(lowerPath)) {
        return true;
    }
    const std::string lowerName = toLowerAsciiAndUtf8(item.value("name", ""));
    return !lowerName.empty() && isShortcutExtensionPathLower(lowerName);
}

}  // namespace

nlohmann::json fuseSearchResults(
    const nlohmann::json& filesJson,
    const nlohmann::json& appsJson,
    const nlohmann::json& commandsJson,
    const nlohmann::json& bookmarksJson,
    const FusionOptions& options,
    const nlohmann::json& shortcutsJson) {
    std::vector<nlohmann::json> launchers;
    std::unordered_map<std::string, size_t> launcherPathIdx;
    std::unordered_map<std::string, size_t> appStemIdx;

    auto ingestLaunchers = [&](const nlohmann::json& src, const char* defaultType) {
        if (!src.is_array()) return;
        for (const auto& rawItem : src) {
            if (!rawItem.is_object()) continue;
            nlohmann::json item = rawItem;
            if (!item.contains("resultType") || !item["resultType"].is_string()) {
                item["resultType"] = defaultType;
            }
            const std::string pathKey = normalizePathForDedup(item.value("path", ""));
            if (!pathKey.empty() && launcherPathIdx.find(pathKey) != launcherPathIdx.end()) {
                continue;
            }
            const size_t idx = launchers.size();
            if (!pathKey.empty()) {
                launcherPathIdx.emplace(pathKey, idx);
            }
            if (item.value("resultType", "") == "app") {
                std::string stem = item.value("dedupStem", "");
                if (stem.empty()) {
                    stem = stripKnownAppExtensionLower(item.value("name", ""));
                }
                if (!stem.empty()) {
                    appStemIdx.try_emplace(stem, idx);
                }
            }
            launchers.push_back(std::move(item));
        }
    };

    ingestLaunchers(commandsJson, "command");
    ingestLaunchers(appsJson, "app");

    std::vector<nlohmann::json> files;
    std::vector<nlohmann::json> shortcuts;
    std::unordered_set<std::string> seenFilePaths;
    std::unordered_map<std::string, size_t> shortcutPathIdx;
    auto pushUniqueShortcut = [&](nlohmann::json item) {
        item["resultType"] = "shortcut";
        const std::string pathKey = normalizePathForDedup(item.value("path", ""));
        if (!pathKey.empty()) {
            auto lpIt = launcherPathIdx.find(pathKey);
            if (lpIt != launcherPathIdx.end()) {
                auto& existing = launchers[lpIt->second];
                existing["runCount"] = (std::max)(existing.value("runCount", 0u), item.value("runCount", 0u));
                existing["frecencyScore"] = (std::max)(existing.value("frecencyScore", 0.0), item.value("frecencyScore", 0.0));
                return;
            }
            auto scIt = shortcutPathIdx.find(pathKey);
            if (scIt != shortcutPathIdx.end()) {
                auto& existing = shortcuts[scIt->second];
                existing["runCount"] = (std::max)(existing.value("runCount", 0u), item.value("runCount", 0u));
                existing["frecencyScore"] = (std::max)(existing.value("frecencyScore", 0.0), item.value("frecencyScore", 0.0));
                return;
            }
            shortcutPathIdx.emplace(pathKey, shortcuts.size());
        }
        shortcuts.push_back(std::move(item));
    };

    if (shortcutsJson.is_array()) {
        shortcuts.reserve(shortcutsJson.size());
        for (const auto& rawSc : shortcutsJson) {
            if (!rawSc.is_object()) continue;
            pushUniqueShortcut(rawSc);
        }
    }

    if (filesJson.is_array()) {
        files.reserve(filesJson.size());
        for (const auto& rawFile : filesJson) {
            if (!rawFile.is_object()) continue;
            const std::string pathKey = normalizePathForDedup(rawFile.value("path", ""));
            if (!pathKey.empty()) {
                auto lpIt = launcherPathIdx.find(pathKey);
                if (lpIt != launcherPathIdx.end()) {
                    auto& existing = launchers[lpIt->second];
                    existing["runCount"] = (std::max)(existing.value("runCount", 0u), rawFile.value("runCount", 0u));
                    existing["frecencyScore"] = (std::max)(existing.value("frecencyScore", 0.0), rawFile.value("frecencyScore", 0.0));
                    continue;
                }
                if (isShortcutJsonItem(rawFile)) {
                    if (isServiceAppShadowCandidate(rawFile)) {
                        const std::string stem = stripKnownAppExtensionLower(rawFile.value("name", ""));
                        auto stemIt = appStemIdx.find(stem);
                        if (stemIt != appStemIdx.end()) {
                            auto& existing = launchers[stemIt->second];
                            existing["runCount"] = (std::max)(existing.value("runCount", 0u), rawFile.value("runCount", 0u));
                            existing["frecencyScore"] = (std::max)(existing.value("frecencyScore", 0.0), rawFile.value("frecencyScore", 0.0));
                            continue;
                        }
                    }
                    pushUniqueShortcut(rawFile);
                    continue;
                }
                if (!seenFilePaths.insert(pathKey).second) {
                    continue;
                }
            }
            if (isServiceAppShadowCandidate(rawFile)) {
                const std::string stem = stripKnownAppExtensionLower(rawFile.value("name", ""));
                auto stemIt = appStemIdx.find(stem);
                if (stemIt != appStemIdx.end()) {
                    auto& existing = launchers[stemIt->second];
                    existing["runCount"] = (std::max)(existing.value("runCount", 0u), rawFile.value("runCount", 0u));
                    existing["frecencyScore"] = (std::max)(existing.value("frecencyScore", 0.0), rawFile.value("frecencyScore", 0.0));
                    continue;
                }
            }
            if (isShortcutJsonItem(rawFile)) {
                pushUniqueShortcut(rawFile);
                continue;
            }
            nlohmann::json item = rawFile;
            if (!item.contains("resultType") || !item["resultType"].is_string()) {
                item["resultType"] = "file";
            }
            files.push_back(std::move(item));
        }
    }

    std::vector<nlohmann::json> bookmarks;
    if (bookmarksJson.is_array()) {
        bookmarks.reserve(bookmarksJson.size());
        std::unordered_set<std::string> seenUrls;
        for (const auto& rawBm : bookmarksJson) {
            if (!rawBm.is_object()) continue;
            const std::string urlKey = toLowerAsciiAndUtf8(rawBm.value("path", ""));
            if (!urlKey.empty() && !seenUrls.insert(urlKey).second) {
                continue;
            }
            nlohmann::json item = rawBm;
            item["resultType"] = "bookmark";
            bookmarks.push_back(std::move(item));
        }
        std::stable_sort(bookmarks.begin(), bookmarks.end(), [](const nlohmann::json& a, const nlohmann::json& b) {
            const double fa = a.value("frecencyScore", 0.0);
            const double fb = b.value("frecencyScore", 0.0);
            if (fa != fb) return fa > fb;
            return a.value("matchRank", 0) > b.value("matchRank", 0);
        });
    }

    auto launcherEffectiveScore = [](const nlohmann::json& item) -> double {
        const double base = static_cast<double>(
            item.value("launcherScore", item.value("matchRank", 0)));
        return base + item.value("frecencyScore", 0.0);
    };

    std::stable_sort(launchers.begin(), launchers.end(), [&](const nlohmann::json& a, const nlohmann::json& b) {
        const bool exactA = a.value("exactAliasMatch", false);
        const bool exactB = b.value("exactAliasMatch", false);
        if (exactA != exactB) return exactA > exactB;
        const double sa = launcherEffectiveScore(a);
        const double sb = launcherEffectiveScore(b);
        if (sa != sb) return sa > sb;
        const bool cmdA = a.value("resultType", "") == "command";
        const bool cmdB = b.value("resultType", "") == "command";
        if (cmdA != cmdB) return cmdA > cmdB;
        return toLowerAsciiAndUtf8(a.value("name", "")) < toLowerAsciiAndUtf8(b.value("name", ""));
    });

    if (shortcuts.size() > 1) {
        std::stable_sort(shortcuts.begin(), shortcuts.end(), [&](const nlohmann::json& a, const nlohmann::json& b) {
            const bool exactA = a.value("exactAliasMatch", false);
            const bool exactB = b.value("exactAliasMatch", false);
            if (exactA != exactB) return exactA > exactB;
            const double sa = launcherEffectiveScore(a);
            const double sb = launcherEffectiveScore(b);
            if (sa != sb) return sa > sb;
            const bool localA = isLocalShortcutAppSource(a.value("appSource", ""));
            const bool localB = isLocalShortcutAppSource(b.value("appSource", ""));
            if (localA != localB) return localA > localB;
            return toLowerAsciiAndUtf8(a.value("name", "")) < toLowerAsciiAndUtf8(b.value("name", ""));
        });
    }

    const size_t limit = options.maxTotalResults == 0 ? 100u : options.maxTotalResults;
    if (!options.resultTypeOrder.empty()) {
        const auto normOrder = normalizeResultTypeOrder(nlohmann::json(options.resultTypeOrder));
        const auto isDisabled = [&](const std::string& typeId) -> bool {
            return options.disabledTypes.find(typeId) != options.disabledTypes.end();
        };

        std::vector<nlohmann::json> appsBucket;
        std::vector<nlohmann::json> commandsBucket;
        for (auto& item : launchers) {
            const std::string rt = item.value("resultType", "");
            if (rt == "command") {
                if (!isDisabled("command")) commandsBucket.push_back(std::move(item));
            } else {
                if (!isDisabled("app")) appsBucket.push_back(std::move(item));
            }
        }

        std::vector<nlohmann::json> foldersBucket;
        std::vector<nlohmann::json> regularFilesBucket;
        for (auto& f : files) {
            if (f.value("isDirectory", false)) {
                if (!isDisabled("folder")) foldersBucket.push_back(std::move(f));
            } else {
                if (!isDisabled("file")) regularFilesBucket.push_back(std::move(f));
            }
        }
        std::vector<nlohmann::json> shortcutsBucket;
        if (!isDisabled("shortcut")) {
            shortcutsBucket = std::move(shortcuts);
        }
        if (isDisabled("bookmark")) {
            bookmarks.clear();
        }

        size_t firstFileSlot = normOrder.size();
        for (size_t i = 0; i < normOrder.size(); ++i) {
            if (normOrder[i] == "folder" || normOrder[i] == "file") {
                firstFileSlot = i;
                break;
            }
        }

        const size_t perLauncherTopCap = (std::max<size_t>)(options.balancedTopLauncherCap, 4u);
        const size_t perBookmarkTopCap = (std::max<size_t>)(options.balancedTopBookmarkCap, 4u);

        nlohmann::json merged = nlohmann::json::array();
        auto pushCapped = [&](nlohmann::json&& item) {
            if (merged.size() < limit) {
                merged.push_back(std::move(item));
            }
        };
        std::vector<nlohmann::json> weakTail;

        std::vector<nlohmann::json> nonExactApps;
        std::vector<nlohmann::json> nonExactCommands;
        size_t pinnedAppsCount = 0;
        size_t pinnedCmdsCount = 0;
        for (size_t slot = 0; slot < firstFileSlot; ++slot) {
            const std::string& tid = normOrder[slot];
            if (isDisabled(tid)) continue;
            if (tid == "app") {
                for (auto& item : appsBucket) {
                    if (item.value("exactAliasMatch", false) && pinnedAppsCount < perLauncherTopCap) {
                        item["topHitPinned"] = true;
                        ++pinnedAppsCount;
                        pushCapped(std::move(item));
                    } else {
                        nonExactApps.push_back(std::move(item));
                    }
                }
                appsBucket = std::move(nonExactApps);
            } else if (tid == "command") {
                for (auto& item : commandsBucket) {
                    if (item.value("exactAliasMatch", false) && pinnedCmdsCount < perLauncherTopCap) {
                        item["topHitPinned"] = true;
                        ++pinnedCmdsCount;
                        pushCapped(std::move(item));
                    } else {
                        nonExactCommands.push_back(std::move(item));
                    }
                }
                commandsBucket = std::move(nonExactCommands);
            }
        }

        for (size_t slot = 0; slot < normOrder.size(); ++slot) {
            const std::string& tid = normOrder[slot];
            if (tid == "web" || isDisabled(tid)) continue;
            const bool beforeFiles = slot < firstFileSlot;

            if (tid == "app" || tid == "command") {
                auto& src = (tid == "app") ? appsBucket : commandsBucket;
                if (beforeFiles) {
                    size_t& pinnedCount = (tid == "app") ? pinnedAppsCount : pinnedCmdsCount;
                    for (auto& item : src) {
                        const bool isExact = item.value("exactAliasMatch", false);
                        const int baseScore = item.value("launcherScore", item.value("matchRank", 0));
                        const double frecency = item.value("frecencyScore", 0.0);
                        bool qualifies = false;
                        if (options.profile == RankingProfile::LauncherFirst) {
                            qualifies = true;
                        } else if (options.profile == RankingProfile::FilesFirst) {
                            qualifies = isExact && pinnedCount < perLauncherTopCap;
                        } else {
                            qualifies = (isExact ||
                                         baseScore >= options.balancedScoreThreshold ||
                                         frecency >= options.balancedFrecencyThreshold) &&
                                        pinnedCount < perLauncherTopCap;
                        }
                        if (qualifies) {
                            item["topHitPinned"] = true;
                            ++pinnedCount;
                            pushCapped(std::move(item));
                        } else {
                            item["topHitPinned"] = false;
                            weakTail.push_back(std::move(item));
                        }
                    }
                } else {
                    for (auto& item : src) {
                        item["topHitPinned"] = false;
                        pushCapped(std::move(item));
                    }
                }
            } else if (tid == "bookmark") {
                if (beforeFiles) {
                    size_t pinnedCount = 0;
                    for (auto& bm : bookmarks) {
                        const int bmRank = bm.value("matchRank", 0);
                        const double bmFrec = bm.value("frecencyScore", 0.0);
                        bool qualifies = false;
                        if (options.profile == RankingProfile::LauncherFirst) {
                            qualifies = (bmRank >= options.balancedBookmarkScoreThreshold ||
                                         bmFrec >= options.balancedBookmarkFrecencyThreshold);
                        } else if (options.profile == RankingProfile::BalancedFrecency) {
                            qualifies = (bmRank >= options.balancedBookmarkScoreThreshold ||
                                         bmFrec >= options.balancedBookmarkFrecencyThreshold) &&
                                        pinnedCount < perBookmarkTopCap;
                        }
                        if (qualifies) {
                            bm["topHitPinned"] = true;
                            ++pinnedCount;
                            pushCapped(std::move(bm));
                        } else {
                            bm["topHitPinned"] = false;
                            weakTail.push_back(std::move(bm));
                        }
                    }
                } else {
                    for (auto& bm : bookmarks) {
                        bm["topHitPinned"] = false;
                        pushCapped(std::move(bm));
                    }
                }
            } else if (tid == "shortcut") {
                if (beforeFiles) {
                    size_t pinnedShortcutCount = 0;
                    for (auto& sc : shortcutsBucket) {
                        const bool isLocalShortcut = isLocalShortcutAppSource(sc.value("appSource", ""));
                        const bool isExact = sc.value("exactAliasMatch", false);
                        const int baseScore = sc.value("launcherScore", sc.value("matchRank", 0));
                        const double frecency = sc.value("frecencyScore", 0.0);
                        bool qualifies = !isLocalShortcut;
                        if (isLocalShortcut) {
                            if (options.profile == RankingProfile::LauncherFirst) {
                                qualifies = pinnedShortcutCount < perLauncherTopCap;
                            } else if (options.profile == RankingProfile::FilesFirst) {
                                qualifies = isExact && pinnedShortcutCount < perLauncherTopCap;
                            } else {
                                qualifies = (isExact ||
                                             baseScore >= options.balancedScoreThreshold ||
                                             frecency >= options.balancedFrecencyThreshold) &&
                                            pinnedShortcutCount < perLauncherTopCap;
                            }
                        }
                        if (qualifies) {
                            sc["topHitPinned"] = true;
                            if (isLocalShortcut) ++pinnedShortcutCount;
                            pushCapped(std::move(sc));
                        } else {
                            sc["topHitPinned"] = false;
                            weakTail.push_back(std::move(sc));
                        }
                    }
                } else {
                    for (auto& sc : shortcutsBucket) {
                        sc["topHitPinned"] = false;
                        pushCapped(std::move(sc));
                    }
                }
            } else if (tid == "folder") {
                for (auto& dirItem : foldersBucket) pushCapped(std::move(dirItem));
            } else if (tid == "file") {
                for (auto& fileItem : regularFilesBucket) pushCapped(std::move(fileItem));
            }
        }

        for (auto& tailItem : weakTail) pushCapped(std::move(tailItem));
        return merged;
    }

    std::vector<nlohmann::json> topShortcuts;
    std::vector<nlohmann::json> tailShortcuts;
    for (auto& sc : shortcuts) {
        const bool isLocalShortcut = isLocalShortcutAppSource(sc.value("appSource", ""));
        if (!isLocalShortcut) {
            files.push_back(std::move(sc));
            continue;
        }
        const bool isExact = sc.value("exactAliasMatch", false);
        const int baseScore = sc.value("launcherScore", sc.value("matchRank", 0));
        const double frecency = sc.value("frecencyScore", 0.0);
        bool qualifies = false;
        if (options.profile == RankingProfile::LauncherFirst) {
            qualifies = true;
        } else if (options.profile == RankingProfile::FilesFirst) {
            qualifies = isExact && topShortcuts.size() < options.balancedTopLauncherCap;
        } else {
            qualifies = (isExact ||
                         baseScore >= options.balancedScoreThreshold ||
                         frecency >= options.balancedFrecencyThreshold) &&
                        topShortcuts.size() < options.balancedTopLauncherCap;
        }
        if (qualifies) {
            sc["topHitPinned"] = true;
            topShortcuts.push_back(std::move(sc));
        } else {
            sc["topHitPinned"] = false;
            tailShortcuts.push_back(std::move(sc));
        }
    }

    std::vector<nlohmann::json> topLaunchers;
    std::vector<nlohmann::json> tailLaunchers;
    std::vector<nlohmann::json> topBookmarks;
    std::vector<nlohmann::json> tailBookmarks;

    if (options.profile == RankingProfile::LauncherFirst) {
        for (auto& item : launchers) {
            item["topHitPinned"] = true;
            topLaunchers.push_back(std::move(item));
        }
        for (auto& bm : bookmarks) {
            if (bm.value("matchRank", 0) >= options.balancedBookmarkScoreThreshold ||
                bm.value("frecencyScore", 0.0) >= options.balancedBookmarkFrecencyThreshold) {
                bm["topHitPinned"] = true;
                topBookmarks.push_back(std::move(bm));
            } else {
                tailBookmarks.push_back(std::move(bm));
            }
        }
    } else if (options.profile == RankingProfile::FilesFirst) {
        for (auto& item : launchers) {
            if (item.value("exactAliasMatch", false) && topLaunchers.size() < options.balancedTopLauncherCap) {
                item["topHitPinned"] = true;
                topLaunchers.push_back(std::move(item));
            } else {
                tailLaunchers.push_back(std::move(item));
            }
        }
        tailBookmarks = std::move(bookmarks);
    } else {
        for (auto& item : launchers) {
            const bool qualifiesForTop = item.value("exactAliasMatch", false) ||
                item.value("launcherScore", item.value("matchRank", 0)) >= options.balancedScoreThreshold ||
                item.value("frecencyScore", 0.0) >= options.balancedFrecencyThreshold;
            if (qualifiesForTop && topLaunchers.size() < options.balancedTopLauncherCap) {
                item["topHitPinned"] = true;
                topLaunchers.push_back(std::move(item));
            } else {
                tailLaunchers.push_back(std::move(item));
            }
        }
        for (auto& bm : bookmarks) {
            const bool qualifiesForTop =
                bm.value("matchRank", 0) >= options.balancedBookmarkScoreThreshold ||
                bm.value("frecencyScore", 0.0) >= options.balancedBookmarkFrecencyThreshold;
            if (qualifiesForTop && topBookmarks.size() < options.balancedTopBookmarkCap) {
                bm["topHitPinned"] = true;
                topBookmarks.push_back(std::move(bm));
            } else {
                tailBookmarks.push_back(std::move(bm));
            }
        }
    }

    nlohmann::json merged = nlohmann::json::array();
    auto pushCapped = [&](nlohmann::json&& item) {
        if (merged.size() < limit) merged.push_back(std::move(item));
    };

    for (auto& item : topLaunchers) pushCapped(std::move(item));
    for (auto& sc : topShortcuts) pushCapped(std::move(sc));
    for (auto& bm : topBookmarks) pushCapped(std::move(bm));
    if (options.profile == RankingProfile::FilesFirst) {
        for (auto& f : files) pushCapped(std::move(f));
        for (auto& item : tailLaunchers) pushCapped(std::move(item));
        for (auto& sc : tailShortcuts) pushCapped(std::move(sc));
        for (auto& bm : tailBookmarks) pushCapped(std::move(bm));
    } else {
        const size_t leadFiles = (std::min)(files.size(), options.maxLeadFilesBeforeBookmarks);
        for (size_t i = 0; i < leadFiles; ++i) pushCapped(std::move(files[i]));
        for (auto& bm : tailBookmarks) pushCapped(std::move(bm));
        for (size_t i = leadFiles; i < files.size(); ++i) pushCapped(std::move(files[i]));
        for (auto& item : tailLaunchers) pushCapped(std::move(item));
        for (auto& sc : tailShortcuts) pushCapped(std::move(sc));
    }
    return merged;
}

}  // namespace tools3000::search
