#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotkeyConflictValidator.h — 跨模块作用域快捷键校验共享辅助 (SSOT)
//
// 职责：
//   收敛 WindowKit QuickSwitch、远控增强急救热键与搜索窗预览快捷键的作用域安全校验，
//   统一委托 ShortcutScopeArbiter 互斥矩阵与 HotkeyManager，消除跨控制器重复样板。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_HOTKEY_HOTKEYCONFLICTVALIDATOR_H
#define TOOLS3000_CORE_HOTKEY_HOTKEYCONFLICTVALIDATOR_H

#include "core/hotkey/HotkeyManager.h"
#include "core/hotkey/ShortcutScopeArbiter.h"

#include <nlohmann/json.hpp>

#include <cctype>
#include <optional>
#include <string>

namespace tools3000::core {

struct HotkeyConflictValidator {
    /// 校验 QuickSwitch 同应用切窗热键（sameAppHotkey，独立子进程钩子）安全性与全局冲突
    static std::optional<nlohmann::json> validateQuickSwitchSameAppHotkey(const nlohmann::json& params) {
        const nlohmann::json* incomingQuickSwitch = nullptr;
        if (params.contains("settings") && params["settings"].is_object() &&
            params["settings"].contains("quickSwitch") && params["settings"]["quickSwitch"].is_object()) {
            incomingQuickSwitch = &params["settings"]["quickSwitch"];
        } else if (params.contains("quickSwitch") && params["quickSwitch"].is_object()) {
            incomingQuickSwitch = &params["quickSwitch"];
        }
        if (!incomingQuickSwitch || !incomingQuickSwitch->contains("sameAppHotkey") ||
            !(*incomingQuickSwitch)["sameAppHotkey"].is_string()) {
            return std::nullopt;
        }
        const std::string rawSameApp = (*incomingQuickSwitch)["sameAppHotkey"].get<std::string>();
        if (rawSameApp.empty()) {
            return std::nullopt;
        }
        const auto parsedSameApp = HotkeyDef::fromString(rawSameApp);
        if (!parsedSameApp || !parsedSameApp->isSafe() ||
            HotkeyManager::classifySafety(*parsedSameApp) == HotkeySafetyLevel::HardBlocked) {
            return nlohmann::json{
                {"success", false},
                {"error", "invalid hotkey"},
                {"conflictType", "unsafe"},
                {"hotkeyKey", "sameAppHotkey"},
                {"hotkey", rawSameApp},
            };
        }
        const auto conflict = HotkeyManager::instance().checkConflict(*parsedSameApp, "");
        if (conflict.hasConflict) {
            return nlohmann::json{
                {"success", false},
                {"error", conflict.conflictWith.empty() ? std::string("hotkey conflict") : conflict.conflictWith},
                {"conflictType", conflict.conflictType},
                {"conflictWith", conflict.conflictWith},
                {"hotkeyKey", "sameAppHotkey"},
                {"hotkey", parsedSameApp->toString()},
            };
        }
        return std::nullopt;
    }

    /// 校验远控增强前台急救热键：仅检查与 RemoteForeground 不可共存的作用域条目
    static std::optional<nlohmann::json> validateRemoteEmergencyShortcut(const HotkeyDef& emDef) {
        const std::string canonicalEm = emDef.toString();
        for (const auto& other : HotkeyManager::instance().getAllHotkeys()) {
            if (!ShortcutScopeArbiter::shouldCheckAgainstHotkeyManagerEntry(
                    ShortcutScope::RemoteForeground, other.scope, other.featureEnabled, other.armed)) {
                continue;
            }
            if (other.def.toString() == canonicalEm) {
                return nlohmann::json{
                    {"success", false},
                    {"error", other.name},
                    {"conflictType", "internal"},
                    {"conflictWith", other.name},
                    {"hotkey", canonicalEm},
                };
            }
        }
        return std::nullopt;
    }

    /// 校验搜索窗内预览快捷键（仅 SearchWindow 作用域），避免与 Toggle Search / F2 / F5 撞键
    static std::optional<nlohmann::json> validateSearchPreviewShortcut(
        const nlohmann::json& rawValue,
        const std::optional<HotkeyDef>& activeSearchHk,
        std::string& outCanonicalShortcut) {
        if (!rawValue.is_string()) {
            return nlohmann::json{{"success", false}, {"error", "invalid_preview_shortcut"}};
        }
        std::string trimmed = rawValue.get<std::string>();
        while (!trimmed.empty() && std::isspace(static_cast<unsigned char>(trimmed.front()))) {
            trimmed.erase(trimmed.begin());
        }
        while (!trimmed.empty() && std::isspace(static_cast<unsigned char>(trimmed.back()))) {
            trimmed.pop_back();
        }
        if (trimmed.empty()) {
            outCanonicalShortcut.clear();
            return std::nullopt;
        }
        const auto parsed = HotkeyDef::fromString(trimmed);
        const bool isCtrlSpace = parsed.has_value() &&
            parsed->modifiers == ModKey::Ctrl && parsed->virtualKey == VK_SPACE;
        if (!parsed || parsed->isDoubleTap() || !parsed->isSafe() || isCtrlSpace ||
            HotkeyManager::classifySafety(*parsed) == HotkeySafetyLevel::HardBlocked) {
            return nlohmann::json{
                {"success", false},
                {"error", "invalid_preview_shortcut"},
                {"hotkey", trimmed},
            };
        }
        const std::string canonical = parsed->toString();
        if (activeSearchHk.has_value() && !activeSearchHk->isEmpty() && activeSearchHk->toString() == canonical) {
            return nlohmann::json{
                {"success", false},
                {"error", "preview shortcut conflicts with Toggle Search"},
                {"conflictType", "internal"},
                {"conflictWith", "Toggle Search"},
                {"hotkey", canonical},
            };
        }
        if (parsed->modifiers == ModKey::None &&
            (parsed->virtualKey == VK_F2 || parsed->virtualKey == VK_F5)) {
            return nlohmann::json{
                {"success", false},
                {"error", "preview shortcut conflicts with built-in search window action"},
                {"conflictType", "internal"},
                {"conflictWith", parsed->virtualKey == VK_F2 ? "Rename (F2)" : "Refresh Index (F5)"},
                {"hotkey", canonical},
            };
        }
        outCanonicalShortcut = canonical;
        return std::nullopt;
    }
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_HOTKEY_HOTKEYCONFLICTVALIDATOR_H
