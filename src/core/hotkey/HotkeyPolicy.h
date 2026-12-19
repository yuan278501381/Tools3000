#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotkeyPolicy — 全局热键占用与会话武装的纯判定
//
// RegisterHotKey 会把组合键从当前前台应用抢走。未在相关会话里时，
// 不应占用编辑器命令面板一类的通用和弦。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_HOTKEY_HOTKEYPOLICY_H
#define TOOLS3000_CORE_HOTKEY_HOTKEYPOLICY_H

#include <cstdint>
#include <string_view>
#include <windows.h>

namespace tools3000::core {

/// 物理修饰键 8 位位图常量单一事实源（HotkeyDef::modSideMask 与 KeyboardHook 共享，杜绝反向依赖）
inline constexpr uint8_t kModSideBitLCtrl  = 0x01;
inline constexpr uint8_t kModSideBitRCtrl  = 0x02;
inline constexpr uint8_t kModSideBitLAlt   = 0x04;
inline constexpr uint8_t kModSideBitRAlt   = 0x08;
inline constexpr uint8_t kModSideBitLShift = 0x10;
inline constexpr uint8_t kModSideBitRShift = 0x20;
inline constexpr uint8_t kModSideBitLWin   = 0x40;
inline constexpr uint8_t kModSideBitRWin   = 0x80;

/// 纯函数：归一化修饰键左右侧别掩码。
/// 对每个修饰组（Ctrl/Alt/Shift/Win）：
/// - 若该组未在 modifiers 中启用，则清除该组两位；
/// - 若该组两位都为 0 或都为 1，均归一化为 0（Any 任意侧别，兼容老配置与无歧义比较）；
/// - 若仅单位置 1，保留该侧别约束位。
inline constexpr uint8_t normalizeModSideMask(UINT modifiers, uint8_t rawMask) noexcept {
    if (rawMask == 0) {
        return 0;
    }
    const UINT mods = modifiers & ~(static_cast<UINT>(MOD_NOREPEAT));
    auto normGroup = [rawMask, mods](UINT modFlag, uint8_t lBit, uint8_t rBit) constexpr noexcept -> uint8_t {
        if ((mods & modFlag) == 0) {
            return 0;
        }
        const uint8_t pair = static_cast<uint8_t>(lBit | rBit);
        const uint8_t bits = static_cast<uint8_t>(rawMask & pair);
        return (bits == pair) ? 0 : bits;
    };
    return static_cast<uint8_t>(
        normGroup(MOD_CONTROL, kModSideBitLCtrl, kModSideBitRCtrl) |
        normGroup(MOD_ALT,     kModSideBitLAlt,  kModSideBitRAlt) |
        normGroup(MOD_SHIFT,   kModSideBitLShift, kModSideBitRShift) |
        normGroup(MOD_WIN,     kModSideBitLWin,  kModSideBitRWin));
}

/// 纯函数：校验 8 位有效物理修饰键位图是否精确匹配目标修饰组与左右侧别约束。
inline constexpr bool matchesPhysicalModSideBits(
    UINT modifiers,
    uint8_t modSideMask,
    uint8_t effectivePhysBits) noexcept {
    const UINT mods = modifiers & ~(static_cast<UINT>(MOD_NOREPEAT));
    const uint8_t normMask = normalizeModSideMask(mods, modSideMask);
    auto matchGroup = [&](UINT modFlag, uint8_t lBit, uint8_t rBit) constexpr noexcept -> bool {
        const uint8_t pair = static_cast<uint8_t>(lBit | rBit);
        const uint8_t activeBits = static_cast<uint8_t>(effectivePhysBits & pair);
        if ((mods & modFlag) == 0) {
            return activeBits == 0;
        }
        const uint8_t requiredSide = static_cast<uint8_t>(normMask & pair);
        if (requiredSide == 0) {
            return activeBits != 0;
        }
        return activeBits == requiredSide;
    };
    return matchGroup(MOD_CONTROL, kModSideBitLCtrl,  kModSideBitRCtrl) &&
           matchGroup(MOD_ALT,     kModSideBitLAlt,   kModSideBitRAlt) &&
           matchGroup(MOD_SHIFT,   kModSideBitLShift, kModSideBitRShift) &&
           matchGroup(MOD_WIN,     kModSideBitLWin,   kModSideBitRWin);
}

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
