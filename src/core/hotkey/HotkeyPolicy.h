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

inline HotkeyArmScope hotkeyArmScopeForName(std::string_view name) noexcept {
    return (name == "Record Pause" || name == "Record Snapshot")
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
