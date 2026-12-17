#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotkeyPolicy — 全局热键占用与会话武装的纯判定
//
// RegisterHotKey 会把组合键从当前前台应用抢走。未在相关会话里时，
// 不应占用编辑器命令面板一类的通用和弦。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_HOTKEY_HOTKEYPOLICY_H
#define TOOLS3000_CORE_HOTKEY_HOTKEYPOLICY_H

#include <string_view>
#include <windows.h>

namespace tools3000::core {

enum class HotkeyArmScope : unsigned char {
    Always = 0,
    WhileRecording = 1,
};

/// 全局快捷键安全分级：
/// - Safe：常规安全组合键（含双修饰键、功能键、双击修饰键等）
/// - DangerousCommon：高频通用基础编辑键或无修饰/纯 Shift 字母数字空格（默认禁止静默绑定，需显式二次确认）
/// - HardBlocked：Windows 内核与桌面生命线保留键（绝对禁止全局绑定）
enum class HotkeySafetyLevel : unsigned char {
    Safe = 0,
    DangerousCommon = 1,
    HardBlocked = 2,
};

inline constexpr const char* hotkeySafetyLevelToString(HotkeySafetyLevel level) noexcept {
    switch (level) {
        case HotkeySafetyLevel::HardBlocked:     return "hard_blocked";
        case HotkeySafetyLevel::DangerousCommon: return "dangerous_common";
        case HotkeySafetyLevel::Safe:
        default:                                 return "safe";
    }
}

/// 纯函数：按统一安全分级矩阵判定热键安全级别。
inline HotkeySafetyLevel classifyHotkeySafety(
    UINT modifiers,
    UINT virtualKey,
    bool isDoubleTap = false) noexcept {
    if (isDoubleTap || virtualKey == 0) {
        return HotkeySafetyLevel::Safe;
    }

    const UINT mods = modifiers & ~(static_cast<UINT>(MOD_NOREPEAT));
    const bool hasCtrl  = (mods & MOD_CONTROL) != 0;
    const bool hasAlt   = (mods & MOD_ALT) != 0;
    const bool hasWin   = (mods & MOD_WIN) != 0;

    // 1. HardBlocked：绝对禁止全局绑定的系统生命线保留键
    if (mods == MOD_WIN && virtualKey == 'L') {
        return HotkeySafetyLevel::HardBlocked;  // Win+L 锁屏
    }
    if (hasCtrl && hasAlt && !hasWin && virtualKey == VK_DELETE) {
        return HotkeySafetyLevel::HardBlocked;  // Ctrl+Alt+Delete (SAS)
    }
    if (mods == MOD_ALT && virtualKey == VK_TAB) {
        return HotkeySafetyLevel::HardBlocked;  // Alt+Tab 任务切换
    }
    if (mods == (MOD_CONTROL | MOD_SHIFT) && virtualKey == VK_ESCAPE) {
        return HotkeySafetyLevel::HardBlocked;  // Ctrl+Shift+Esc 任务管理器
    }
    if (mods == MOD_ALT && virtualKey == VK_F4) {
        return HotkeySafetyLevel::HardBlocked;  // Alt+F4 关闭前景窗口
    }

    // 2. DangerousCommon：单 Ctrl + 通用基础编辑键，或无修饰/纯 Shift + 字母/数字/空格
    if (mods == MOD_CONTROL) {
        switch (virtualKey) {
            case 'A': case 'C': case 'F': case 'N': case 'P':
            case 'R': case 'S': case 'T': case 'V': case 'W':
            case 'X': case 'Y': case 'Z':
            case VK_TAB:
            case VK_RETURN:
            case VK_BACK:
                return HotkeySafetyLevel::DangerousCommon;
            default:
                break;
        }
    }

    if (!hasCtrl && !hasAlt && !hasWin) {
        const bool isLetter = (virtualKey >= 'A' && virtualKey <= 'Z');
        const bool isDigit  = (virtualKey >= '0' && virtualKey <= '9');
        const bool isSpace  = (virtualKey == VK_SPACE);
        if (isLetter || isDigit || isSpace) {
            return HotkeySafetyLevel::DangerousCommon;
        }
    }

    return HotkeySafetyLevel::Safe;
}

inline HotkeyArmScope hotkeyArmScopeForName(std::string_view name) noexcept {
    return (name == "Record Pause" ||
            name == "Record Snapshot" ||
            name == "Mute System Audio" ||
            name == "Mute Microphone")
               ? HotkeyArmScope::WhileRecording
               : HotkeyArmScope::Always;
}

inline bool hotkeyShouldBeArmed(HotkeyArmScope scope, bool recordingActive) noexcept {
    return scope == HotkeyArmScope::Always || recordingActive;
}

/// VS Code / Cursor / Antigravity 等编辑器的命令面板。
inline bool isEditorCommandPaletteChord(UINT modifiers, UINT virtualKey) noexcept {
    const UINT chord = modifiers & ~(static_cast<UINT>(MOD_NOREPEAT));
    return chord == (MOD_CONTROL | MOD_SHIFT) && virtualKey == 'P';
}

/// 有绑定且本应占用系统热键，但 RegisterHotKey 失败，才算外部冲突。
/// 会话外主动卸下的热键不是冲突。
inline bool hotkeyLooksExternallyConflicted(bool hasKey, bool armed, bool registered) noexcept {
    return hasKey && armed && !registered;
}

/// 判定在原生录键通道 (WH_KEYBOARD_LL) 下是否应直接截获当前非修饰按键的 KeyDown。
/// 1. 严禁截胡锁屏 Win+L 与系统 SAS Ctrl+Alt+Del；
/// 2. 截获所有带 Win 键组合、动作录制模式下的 Ctrl+Esc / Ctrl+Shift+Esc / Alt+Tab / Alt+Esc；
/// 3. 截获 PrintScreen (VK_SNAPSHOT) 的任意修饰组合（Windows/Chromium 常丢 KeyDown 且易被 Win11 截图工具抢占）；
/// 4. 截获 Ctrl+Space 与 Alt+Space（早于 Windows IME/TSF 与窗口系统菜单原子截获，免疫输入法切换劫持）；
/// 5. 截获无修饰键时的安全独立功能键（F1~F24 / Pause / ScrollLock / 小键盘算符 / 媒体键，排除 Esc / Backspace / 字母数字）。
inline bool shouldNativeCaptureHotkeyDown(
    DWORD vk,
    bool hasCtrl,
    bool hasAlt,
    bool hasShift,
    bool hasWin,
    bool allowSystemCombos,
    bool soloSafeWithoutMods) noexcept {
    if (vk == 0) return false;
    const bool isWinLock = (hasWin && vk == 'L' && !hasCtrl && !hasAlt && !hasShift);
    const bool isSas = (vk == VK_DELETE && hasCtrl && hasAlt);
    if (isWinLock || isSas) {
        return false;
    }

    const bool isSystemActionCombo =
        allowSystemCombos && !hasWin &&
        ((vk == VK_ESCAPE && hasCtrl) ||
         ((vk == VK_TAB || vk == VK_ESCAPE) && hasAlt && !hasCtrl));

    const bool isPrintScreenCombo = (vk == VK_SNAPSHOT);
    const bool isSpaceSystemCombo =
        (vk == VK_SPACE && !hasWin) &&
        ((hasCtrl && !hasAlt) || (hasAlt && !hasCtrl));
    const bool isSoloSafeFunctionKey =
        (!hasCtrl && !hasAlt && !hasShift && !hasWin) && soloSafeWithoutMods;

    return hasWin || isSystemActionCombo || isPrintScreenCombo || isSpaceSystemCombo || isSoloSafeFunctionKey;
}

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_HOTKEY_HOTKEYPOLICY_H
