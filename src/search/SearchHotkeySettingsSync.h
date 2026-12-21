#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// SearchHotkeySettingsSync.h — 搜索域热键与 Win+S 接管开关原子事务协调器
//
// 职责 (SRP):
//   1. 统一校验 Toggle Search / Search In Current Folder / Takeover Win+S Search / previewShortcut；
//   2. 保障 Toggle Search=Win+S 与 /search/takeoverWinS=true 幂等共存且无自我冲突；
//   3. 提供原子重绑与全量失败回滚，避免 SearchPlugin.cpp 巨石膨胀。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_SEARCH_SEARCHHOTKEYSETTINGSSYNC_H
#define TOOLS3000_SEARCH_SEARCHHOTKEYSETTINGSSYNC_H

#include "core/config/ConfigManager.h"
#include "core/hotkey/HotkeyConflictValidator.h"
#include "core/hotkey/HotkeyManager.h"

#include <nlohmann/json.hpp>

#include <optional>
#include <string>
#include <string_view>

namespace tools3000::search {

struct SearchHotkeySettingsTransaction {
    bool hasPreviewShortcutUpdate = false;
    std::string updatedPreviewShortcut;
    bool searchHkChanged = false;
    bool folderHkChanged = false;
    bool takeoverHkChanged = false;

    std::optional<tools3000::core::HotkeyDef> prevSearchHk;
    std::optional<tools3000::core::HotkeyDef> prevFolderHk;
    std::optional<tools3000::core::HotkeyDef> prevTakeoverHk;

    [[nodiscard]] bool anyHotkeyChanged() const noexcept {
        return searchHkChanged || folderHkChanged || takeoverHkChanged;
    }

    void rollback() noexcept {
        auto& hotkeyMgr = tools3000::core::HotkeyManager::instance();
        if (folderHkChanged && prevFolderHk.has_value()) {
            if (prevFolderHk->isEmpty()) {
                (void)hotkeyMgr.clearHotkey("Search In Current Folder");
            } else {
                (void)hotkeyMgr.rebindHotkey("Search In Current Folder", *prevFolderHk);
            }
        }
        if (searchHkChanged && prevSearchHk.has_value()) {
            if (prevSearchHk->isEmpty()) {
                (void)hotkeyMgr.clearHotkey("Toggle Search");
            } else {
                (void)hotkeyMgr.rebindHotkey("Toggle Search", *prevSearchHk);
            }
        }
        if (takeoverHkChanged && prevTakeoverHk.has_value()) {
            if (prevTakeoverHk->isEmpty()) {
                (void)hotkeyMgr.clearHotkey("Takeover Win+S Search");
            } else {
                (void)hotkeyMgr.rebindHotkey("Takeover Win+S Search", *prevTakeoverHk);
            }
        }
        searchHkChanged = false;
        folderHkChanged = false;
        takeoverHkChanged = false;
    }

    /// 校验并原子应用搜索热键与 takeoverWinS 变更；失败返回结构化错误 JSON 并自动回滚
    std::optional<nlohmann::json> validateAndApply(
        const nlohmann::json& params,
        tools3000::core::ConfigManager& cfg,
        nlohmann::json& patch,
        nlohmann::json& searchPatch) {
        auto& hotkeyMgr = tools3000::core::HotkeyManager::instance();
        const tools3000::core::HotkeyDef kWinSDef{tools3000::core::ModKey::Win, 'S'};

        const bool hasHotkeyUpdate = params.contains("hotkey") && params["hotkey"].is_string();
        const bool hasFolderHotkeyUpdate = params.contains("folderHotkey") && params["folderHotkey"].is_string();
        const bool hasTakeoverWinSUpdate = params.contains("takeoverWinS") && params["takeoverWinS"].is_boolean();
        const bool prevTakeoverWinS = cfg.get<bool>("/search/takeoverWinS", false);
        const bool targetTakeoverWinS = hasTakeoverWinSUpdate ? params["takeoverWinS"].get<bool>() : prevTakeoverWinS;
        const bool hasPreviewShortcutField = params.contains("previewShortcut");

        prevSearchHk = hotkeyMgr.getHotkeyDef("Toggle Search");
        prevFolderHk = hotkeyMgr.getHotkeyDef("Search In Current Folder");
        prevTakeoverHk = hotkeyMgr.getHotkeyDef("Takeover Win+S Search");
        const bool takeoverCurrentlyBoundWinS = prevTakeoverHk.has_value() && (*prevTakeoverHk == kWinSDef);

        std::optional<tools3000::core::HotkeyDef> parsedSearchHk;
        std::optional<tools3000::core::HotkeyDef> parsedFolderHk;
        const std::string rawSearchHk = hasHotkeyUpdate ? params["hotkey"].get<std::string>() : std::string{};
        const std::string rawFolderHk = hasFolderHotkeyUpdate ? params["folderHotkey"].get<std::string>() : std::string{};

        auto findInternalConflictIgnoring = [&](const tools3000::core::HotkeyDef& def,
                                                std::string_view ignoreA,
                                                std::string_view ignoreB) -> std::optional<std::string> {
            for (const auto& entry : hotkeyMgr.getAllHotkeys()) {
                if (!entry.featureEnabled || entry.def.isEmpty()) continue;
                if (entry.name == ignoreA || entry.name == ignoreB) continue;
                if (entry.def == def) {
                    return entry.name;
                }
            }
            return std::nullopt;
        };

        auto validateSearchHotkey = [&](const std::string& raw,
                                        const std::string& regName,
                                        const char* fieldName,
                                        bool allowIgnoringTakeoverWinS,
                                        std::optional<tools3000::core::HotkeyDef>& outParsed) -> std::optional<nlohmann::json> {
            if (raw.empty()) {
                outParsed = tools3000::core::HotkeyDef{};
                return std::nullopt;
            }
            const auto parsed = tools3000::core::HotkeyDef::fromString(raw);
            if (!parsed || !parsed->isSafe()) {
                return nlohmann::json{
                    {"success", false},
                    {"error", "invalid hotkey"},
                    {"conflictType", "unsafe"},
                    {"field", fieldName},
                    {"hotkey", raw}
                };
            }
            if (tools3000::core::HotkeyManager::classifySafety(*parsed) ==
                tools3000::core::HotkeySafetyLevel::HardBlocked) {
                return nlohmann::json{
                    {"success", false},
                    {"error", "system_reserved_hotkey"},
                    {"safetyLevel", "hard_blocked"},
                    {"conflictType", "unsafe"},
                    {"field", fieldName},
                    {"hotkey", raw}
                };
            }
            if (allowIgnoringTakeoverWinS && (*parsed == kWinSDef) && takeoverCurrentlyBoundWinS) {
                if (const auto other = findInternalConflictIgnoring(*parsed, regName, "Takeover Win+S Search")) {
                    return nlohmann::json{
                        {"success", false},
                        {"error", *other},
                        {"conflictType", "internal"},
                        {"conflictWith", *other},
                        {"field", fieldName},
                        {"hotkey", parsed->toString()}
                    };
                }
            } else {
                const auto conflict = hotkeyMgr.checkConflict(*parsed, regName);
                if (conflict.hasConflict) {
                    return nlohmann::json{
                        {"success", false},
                        {"error", conflict.conflictWith.empty() ? std::string("hotkey conflict") : conflict.conflictWith},
                        {"conflictType", conflict.conflictType},
                        {"conflictWith", conflict.conflictWith},
                        {"field", fieldName},
                        {"hotkey", parsed->toString()}
                    };
                }
            }
            outParsed = *parsed;
            return std::nullopt;
        };

        if (hasHotkeyUpdate) {
            if (auto err = validateSearchHotkey(rawSearchHk, "Toggle Search", "hotkey", /*allowIgnoringTakeoverWinS=*/true, parsedSearchHk)) {
                return *err;
            }
        }
        if (hasFolderHotkeyUpdate) {
            const bool folderCanIgnoreTakeover = hasTakeoverWinSUpdate && !targetTakeoverWinS;
            if (auto err = validateSearchHotkey(rawFolderHk, "Search In Current Folder", "folderHotkey", folderCanIgnoreTakeover, parsedFolderHk)) {
                return *err;
            }
        }
        if (hasHotkeyUpdate && hasFolderHotkeyUpdate &&
            parsedSearchHk.has_value() && parsedFolderHk.has_value() &&
            !parsedSearchHk->isEmpty() && *parsedSearchHk == *parsedFolderHk) {
            return nlohmann::json{
                {"success", false},
                {"error", "hotkey conflict between Toggle Search and Search In Current Folder"},
                {"conflictType", "internal"},
                {"conflictWith", "Toggle Search"}
            };
        }

        const tools3000::core::HotkeyDef targetSearchHk = (hasHotkeyUpdate && parsedSearchHk.has_value())
            ? *parsedSearchHk
            : prevSearchHk.value_or(tools3000::core::HotkeyDef{});
        const bool targetNeedsTakeoverBind = targetTakeoverWinS && !(targetSearchHk == kWinSDef);
        if (targetNeedsTakeoverBind && hasFolderHotkeyUpdate &&
            parsedFolderHk.has_value() && (*parsedFolderHk == kWinSDef)) {
            return nlohmann::json{
                {"success", false},
                {"error", "hotkey conflict between Takeover Win+S Search and Search In Current Folder"},
                {"conflictType", "internal"},
                {"conflictWith", "Search In Current Folder"},
                {"field", hasTakeoverWinSUpdate ? "takeoverWinS" : "folderHotkey"}
            };
        }
        if (targetNeedsTakeoverBind && !takeoverCurrentlyBoundWinS) {
            const bool toggleSearchReleasingWinS =
                hasHotkeyUpdate && prevSearchHk.has_value() && (*prevSearchHk == kWinSDef) && !(targetSearchHk == kWinSDef);
            if (toggleSearchReleasingWinS) {
                if (const auto other = findInternalConflictIgnoring(kWinSDef, "Takeover Win+S Search", "Toggle Search")) {
                    if (hasTakeoverWinSUpdate) {
                        return nlohmann::json{
                            {"success", false},
                            {"error", *other},
                            {"conflictType", "internal"},
                            {"conflictWith", *other},
                            {"field", "takeoverWinS"},
                            {"hotkey", kWinSDef.toString()}
                        };
                    }
                }
            } else {
                const auto conflict = hotkeyMgr.checkConflict(kWinSDef, "Takeover Win+S Search");
                if (conflict.hasConflict && hasTakeoverWinSUpdate) {
                    return nlohmann::json{
                        {"success", false},
                        {"error", conflict.conflictWith.empty() ? std::string("Win+S hotkey conflict") : conflict.conflictWith},
                        {"conflictType", conflict.conflictType},
                        {"conflictWith", conflict.conflictWith},
                        {"field", "takeoverWinS"},
                        {"hotkey", kWinSDef.toString()}
                    };
                }
            }
        }

        if (hasPreviewShortcutField) {
            const auto activeSearchHk = (hasHotkeyUpdate && parsedSearchHk.has_value())
                ? std::optional<tools3000::core::HotkeyDef>(*parsedSearchHk)
                : prevSearchHk;
            if (const auto err = tools3000::core::HotkeyConflictValidator::validateSearchPreviewShortcut(
                    params["previewShortcut"], activeSearchHk, updatedPreviewShortcut)) {
                return err;
            }
            searchPatch["previewShortcut"] = updatedPreviewShortcut;
            searchPatch["previewShortcutCustomized"] = true;
            hasPreviewShortcutUpdate = true;
        }

        // 先按需清理 Takeover Win+S Search，彻底消除 Toggle Search=Win+S 的自我冲突
        if (takeoverCurrentlyBoundWinS && (!targetNeedsTakeoverBind || (hasHotkeyUpdate && (*parsedSearchHk == kWinSDef)))) {
            if (hotkeyMgr.clearHotkey("Takeover Win+S Search")) {
                takeoverHkChanged = true;
            }
        }

        if (hasHotkeyUpdate) {
            if (!patch.contains("hotkeys") || !patch["hotkeys"].is_object()) {
                patch["hotkeys"] = nlohmann::json::object();
            }
            if (parsedSearchHk->isEmpty()) {
                if (!hotkeyMgr.clearHotkey("Toggle Search")) {
                    rollback();
                    return nlohmann::json{{"success", false}, {"error", "failed to clear Toggle Search hotkey"}};
                }
                patch["hotkeys"]["Toggle Search"] = "";
                searchHkChanged = true;
            } else {
                if (!hotkeyMgr.rebindHotkey("Toggle Search", *parsedSearchHk)) {
                    const auto conflict = hotkeyMgr.checkConflict(*parsedSearchHk, "Toggle Search");
                    rollback();
                    return nlohmann::json{
                        {"success", false},
                        {"error", conflict.conflictWith.empty() ? std::string("failed to rebind Toggle Search hotkey") : conflict.conflictWith},
                        {"conflictType", conflict.conflictType},
                        {"conflictWith", conflict.conflictWith},
                        {"field", "hotkey"}
                    };
                }
                patch["hotkeys"]["Toggle Search"] = parsedSearchHk->toString();
                searchHkChanged = true;
            }
        }

        if (hasFolderHotkeyUpdate) {
            if (!patch.contains("hotkeys") || !patch["hotkeys"].is_object()) {
                patch["hotkeys"] = nlohmann::json::object();
            }
            bool folderOk = false;
            if (parsedFolderHk->isEmpty()) {
                folderOk = hotkeyMgr.clearHotkey("Search In Current Folder");
                if (folderOk) {
                    patch["hotkeys"]["Search In Current Folder"] = "";
                    folderHkChanged = true;
                }
            } else {
                folderOk = hotkeyMgr.rebindHotkey("Search In Current Folder", *parsedFolderHk);
                if (folderOk) {
                    patch["hotkeys"]["Search In Current Folder"] = parsedFolderHk->toString();
                    folderHkChanged = true;
                }
            }
            if (!folderOk) {
                const auto conflict = parsedFolderHk->isEmpty()
                    ? tools3000::core::HotkeyConflictInfo{}
                    : hotkeyMgr.checkConflict(*parsedFolderHk, "Search In Current Folder");
                rollback();
                return nlohmann::json{
                    {"success", false},
                    {"error", conflict.conflictWith.empty() ? std::string("failed to rebind Search In Current Folder hotkey") : conflict.conflictWith},
                    {"conflictType", conflict.conflictType},
                    {"conflictWith", conflict.conflictWith},
                    {"field", "folderHotkey"}
                };
            }
        }

        if (hasTakeoverWinSUpdate || hasHotkeyUpdate) {
            if (targetNeedsTakeoverBind) {
                const auto curTakeoverNow = hotkeyMgr.getHotkeyDef("Takeover Win+S Search");
                const bool alreadyBound = curTakeoverNow.has_value() && (*curTakeoverNow == kWinSDef);
                if (!alreadyBound) {
                    const bool boundOk = hotkeyMgr.rebindHotkey("Takeover Win+S Search", kWinSDef);
                    if (boundOk) {
                        takeoverHkChanged = true;
                    } else if (hasTakeoverWinSUpdate) {
                        const auto conflict = hotkeyMgr.checkConflict(kWinSDef, "Takeover Win+S Search");
                        if (conflict.hasConflict) {
                            rollback();
                            return nlohmann::json{
                                {"success", false},
                                {"error", conflict.conflictWith.empty() ? std::string("failed to bind Win+S takeover hotkey") : conflict.conflictWith},
                                {"conflictType", conflict.conflictType},
                                {"conflictWith", conflict.conflictWith},
                                {"field", "takeoverWinS"}
                            };
                        }
                    }
                }
            } else if (!takeoverHkChanged) {
                const auto curTakeoverNow = hotkeyMgr.getHotkeyDef("Takeover Win+S Search");
                if (curTakeoverNow.has_value() && !curTakeoverNow->isEmpty()) {
                    if (hotkeyMgr.clearHotkey("Takeover Win+S Search")) {
                        takeoverHkChanged = true;
                    }
                }
            }
        }

        if (hasTakeoverWinSUpdate) {
            searchPatch["takeoverWinS"] = targetTakeoverWinS;
        }
        return std::nullopt;
    }
};

}  // namespace tools3000::search

#endif  // TOOLS3000_SEARCH_SEARCHHOTKEYSETTINGSSYNC_H
