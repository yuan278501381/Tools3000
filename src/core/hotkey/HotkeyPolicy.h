#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// HotkeyPolicy — 全局热键占用与会话武装的纯判定
//
// RegisterHotKey 会把组合键从当前前台应用抢走。未在相关会话里时，
// 不应占用编辑器命令面板一类的通用和弦。
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_HOTKEY_HOTKEYPOLICY_H
#define TOOLS3000_CORE_HOTKEY_HOTKEYPOLICY_H

#include <array>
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

/// 纯函数：判断虚拟键码是否为 Windows 保留 / 未分配 / 合成掩码虚键（绝对不可作为快捷键主键或录键输入）。
/// 重点覆盖 0xE8（PowerToys / AutoHotkey / Tools3000 / WindowKit 开始菜单与 Alt 菜单抑制掩码键）、
/// 0xFC (VK_NONAME)、0xE7 (VK_PACKET) 及 0xFF 等 Microsoft winuser.h 未分配/保留区间。
inline constexpr bool isReservedOrUnassignedVirtualKey(UINT virtualKey) noexcept {
    if (virtualKey == 0x00 || virtualKey > 0xFF) {
        return true;
    }
    if (virtualKey == 0x07 ||
        virtualKey == 0x0A || virtualKey == 0x0B ||
        virtualKey == 0x0E || virtualKey == 0x0F ||
        virtualKey == 0x16 || virtualKey == 0x1A ||
        (virtualKey >= 0x3A && virtualKey <= 0x40) ||
        virtualKey == 0x5E ||
        (virtualKey >= 0x88 && virtualKey <= 0x8F) ||
        (virtualKey >= 0x97 && virtualKey <= 0x9F) ||
        virtualKey == 0xB8 || virtualKey == 0xB9 ||
        (virtualKey >= 0xC1 && virtualKey <= 0xDA) ||
        virtualKey == 0xE0 ||
        virtualKey == 0xE7 ||
        virtualKey == 0xE8 ||
        (virtualKey >= 0xFC && virtualKey <= 0xFF)) {
        return true;
    }
    return false;
}

/// 纯函数：判断虚拟键码是否可作为快捷键的合法主键（排除空键、鼠标按钮、修饰键本体以及所有 Windows 保留/未分配 VK）。
inline constexpr bool isValidHotkeyMainVirtualKey(UINT virtualKey) noexcept {
    if (isReservedOrUnassignedVirtualKey(virtualKey)) {
        return false;
    }
    // 排除鼠标按键 VK_LBUTTON..VK_XBUTTON2 (0x01..0x06)
    if (virtualKey >= 0x01 && virtualKey <= 0x06) {
        return false;
    }
    // 排除修饰键本体（单独修饰键走 Double+* 或独立单 Win 动作通道，不可作为带修饰键的常规主键）
    if (virtualKey == VK_SHIFT || virtualKey == VK_CONTROL || virtualKey == VK_MENU ||
        virtualKey == VK_LWIN || virtualKey == VK_RWIN ||
        (virtualKey >= VK_LSHIFT && virtualKey <= VK_RMENU)) {
        return false;
    }
    return true;
}

/// 显式保留扩展键。仅靠扫描码高字节会漏掉部分导航键，音量加减丢失扩展位则会与 B、C 混淆。
inline constexpr bool isExtendedVirtualKey(UINT virtualKey) noexcept {
    switch (virtualKey) {
        case VK_UP:
        case VK_DOWN:
        case VK_LEFT:
        case VK_RIGHT:
        case VK_HOME:
        case VK_END:
        case VK_PRIOR:
        case VK_NEXT:
        case VK_INSERT:
        case VK_DELETE:
        case VK_DIVIDE:
        case VK_NUMLOCK:
        case VK_RCONTROL:
        case VK_RMENU:
        case VK_LWIN:
        case VK_RWIN:
        case VK_APPS:
        case VK_SNAPSHOT:
        case VK_VOLUME_MUTE:
        case VK_VOLUME_DOWN:
        case VK_VOLUME_UP:
        case VK_MEDIA_NEXT_TRACK:
        case VK_MEDIA_PREV_TRACK:
        case VK_MEDIA_STOP:
        case VK_MEDIA_PLAY_PAUSE:
            return true;
        default:
            return false;
    }
}

inline constexpr DWORD keyboardInputFlags(UINT virtualKey, bool keyUp) noexcept {
    return (keyUp ? KEYEVENTF_KEYUP : 0u) | (isExtendedVirtualKey(virtualKey) ? KEYEVENTF_EXTENDEDKEY : 0u);
}

/// 保留各调用方的注入标记，供键盘钩子区分内部控制与映射输出。
inline INPUT makeCoreKeyInput(UINT virtualKey, bool keyUp, ULONG_PTR extraInfo) noexcept {
    INPUT in{};
    in.type = INPUT_KEYBOARD;
    in.ki.wVk = static_cast<WORD>(virtualKey);
    in.ki.wScan = static_cast<WORD>(MapVirtualKeyW(virtualKey, MAPVK_VK_TO_VSC));
    in.ki.dwFlags = keyboardInputFlags(virtualKey, keyUp);
    in.ki.dwExtraInfo = extraInfo;
    return in;
}

/// 纯函数：判断虚拟键码是否属于无修饰键即可安全全局绑定的独立功能键/控制键/媒体键。
inline constexpr bool isSafeStandaloneVirtualKey(UINT virtualKey) noexcept {
    if (virtualKey >= VK_F1 && virtualKey <= VK_F24) {
        return true;
    }
    if (virtualKey == VK_SNAPSHOT || virtualKey == VK_PAUSE ||
        virtualKey == VK_SCROLL || virtualKey == VK_INSERT ||
        virtualKey == VK_NUMLOCK) {
        return true;
    }
    if (virtualKey == VK_MULTIPLY || virtualKey == VK_ADD || virtualKey == VK_SUBTRACT ||
        virtualKey == VK_DIVIDE || virtualKey == VK_DECIMAL) {
        return true;
    }
    if (virtualKey == VK_VOLUME_MUTE || virtualKey == VK_VOLUME_DOWN ||
        virtualKey == VK_VOLUME_UP || virtualKey == VK_MEDIA_NEXT_TRACK ||
        virtualKey == VK_MEDIA_PREV_TRACK || virtualKey == VK_MEDIA_STOP ||
        virtualKey == VK_MEDIA_PLAY_PAUSE) {
        return true;
    }
    return false;
}

/// 纯函数：判断虚拟键码是否为键盘 OEM 标点符号键。
inline constexpr bool isOemPunctuationVirtualKey(UINT virtualKey) noexcept {
    switch (virtualKey) {
        case VK_OEM_1:
        case VK_OEM_PLUS:
        case VK_OEM_COMMA:
        case VK_OEM_MINUS:
        case VK_OEM_PERIOD:
        case VK_OEM_2:
        case VK_OEM_3:
        case VK_OEM_4:
        case VK_OEM_5:
        case VK_OEM_6:
        case VK_OEM_7:
        case VK_OEM_8:
        case VK_OEM_102:
            return true;
        default:
            return false;
    }
}

/// 纯函数：判断是否为「纯 Shift + 字母/数字/小键盘数字/空格/OEM 标点」高危组合（如 Shift+V、Shift+Space、Shift+1）。
/// 默认拦截防止误抢大小写输入，经用户二次确认 (allowDangerousCommon=true) 后可合法绑定并通过底层钩子完整生效。
inline constexpr bool isDangerousShiftChord(
    UINT modifiers,
    UINT virtualKey,
    bool isDoubleTap = false) noexcept {
    if (isDoubleTap || virtualKey == 0) {
        return false;
    }
    const UINT mods = modifiers & ~(static_cast<UINT>(MOD_NOREPEAT));
    if (mods != MOD_SHIFT) {
        return false;
    }
    const bool isLetter = (virtualKey >= 'A' && virtualKey <= 'Z');
    const bool isDigit  = (virtualKey >= '0' && virtualKey <= '9');
    const bool isNumpad = (virtualKey >= VK_NUMPAD0 && virtualKey <= VK_NUMPAD9);
    const bool isSpace  = (virtualKey == VK_SPACE);
    return isLetter || isDigit || isNumpad || isSpace || isOemPunctuationVirtualKey(virtualKey);
}

/// 纯函数：校验热键是否满足“可全局绑定不锁死常规打字”安全基线。
/// - allowDangerousCommon == false：保持默认严苛基线（拒绝裸单字母/数字/空格/标点以及纯 Shift+字母/数字/空格/标点）；
/// - allowDangerousCommon == true：放行经二次确认的纯 Shift+字母/数字/小键盘数字/空格/OEM标点，但依然绝对禁止裸单字母/数字/空格/标点。
inline constexpr bool isSafeHotkeyChord(
    UINT modifiers,
    UINT virtualKey,
    bool isDoubleTap,
    bool allowDangerousCommon = false) noexcept {
    if (isDoubleTap) {
        const UINT mods = modifiers & ~(static_cast<UINT>(MOD_NOREPEAT));
        return virtualKey == 0 && (mods == MOD_CONTROL || mods == MOD_ALT || mods == MOD_SHIFT);
    }
    if (virtualKey == 0) {
        return true;
    }
    if (!isValidHotkeyMainVirtualKey(virtualKey)) {
        return false;
    }

    const UINT mods = modifiers & ~(static_cast<UINT>(MOD_NOREPEAT));
    const bool hasCommandMod = (mods & (MOD_CONTROL | MOD_ALT | MOD_WIN)) != 0;
    if (hasCommandMod) {
        return true;
    }

    if (isSafeStandaloneVirtualKey(virtualKey)) {
        return true;
    }

    if (allowDangerousCommon && isDangerousShiftChord(mods, virtualKey, false)) {
        return true;
    }

    return false;
}

/// 纯函数：按统一安全分级矩阵判定热键安全级别。
inline HotkeySafetyLevel classifyHotkeySafety(
    UINT modifiers,
    UINT virtualKey,
    bool isDoubleTap = false) noexcept {
    if (isDoubleTap || virtualKey == 0) {
        return HotkeySafetyLevel::Safe;
    }
    if (!isValidHotkeyMainVirtualKey(virtualKey)) {
        return HotkeySafetyLevel::HardBlocked;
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

    // 2. DangerousCommon：单 Ctrl + 通用基础编辑键，纯 Shift + 字母/数字/空格/标点，或裸字母/数字/空格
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

    if (isDangerousShiftChord(mods, virtualKey, false)) {
        return HotkeySafetyLevel::DangerousCommon;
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

/// 纯函数：判定全局常驻快捷键是否落入「主流高频前台应用（浏览器/IDE/系统）」的黄金快捷键领地。
/// 对标前端 `settings_model::hotkey_advisory` 单一事实源：
/// - Ctrl+Shift+R：全浏览器强制刷新（含第三方鼠标手势「倒V」）、JetBrains 全局替换、VS Code 重构、Picasa 逆时针旋转；
/// - Ctrl+Shift+O：Chrome/Edge 书签管理器、VS Code 跳转符号、Picasa 识图；
/// - Ctrl+Shift+P/T/N/I/S/F/C/V：命令面板、恢复标签、无痕窗、开发者工具、另存/截网页、全局搜索、元素审查、纯文本粘贴。
/// 注：仅用于非会话期常驻热键的温和冲突预警与出厂默认值防回退门禁，绝不强制阻断用户显式绑定。
inline constexpr bool isMainstreamAppConflictChord(
    UINT modifiers,
    UINT virtualKey,
    bool isDoubleTap = false) noexcept {
    if (isDoubleTap || virtualKey == 0) {
        return false;
    }
    const UINT chord = modifiers & ~(static_cast<UINT>(MOD_NOREPEAT));
    if (chord != (MOD_CONTROL | MOD_SHIFT)) {
        return false;
    }
    switch (virtualKey) {
        case 'R':
        case 'O':
        case 'P':
        case 'T':
        case 'N':
        case 'I':
        case 'S':
        case 'F':
        case 'C':
        case 'V':
            return true;
        default:
            return false;
    }
}

/// 持久化配置路径单一事实源：用户显式开启底层键盘钩子强制接管的热键名集合
inline constexpr std::string_view kForceHookHotkeysConfigKey = "/hotkeys/forceHookHotkeys";

/// 纯函数：判断某组合键是否允许开启单条显式「强制钩子接管」(/hotkeys/forceHookHotkeys)。
/// 严守安全基线与 OS 生命线保护：
/// - 空键不可接管；
/// - 绝对不可绕过 HardBlocked（Win+L / Ctrl+Alt+Delete / Alt+Tab / Ctrl+Shift+Esc / Alt+F4 / 保留虚键）；
/// - 绝对不可绕过不安全裸单字母/数字/空格/标点（仅 allowDangerousCommon=true 时放行已二次确认的纯 Shift+单键）。
inline constexpr bool canUseForceHookOverride(
    UINT modifiers,
    UINT virtualKey,
    bool isDoubleTap = false,
    bool allowDangerousCommon = false) noexcept {
    if (!isDoubleTap && virtualKey == 0) {
        return false;
    }
    if (!isSafeHotkeyChord(modifiers, virtualKey, isDoubleTap, allowDangerousCommon)) {
        return false;
    }
    return classifyHotkeySafety(modifiers, virtualKey, isDoubleTap) != HotkeySafetyLevel::HardBlocked;
}

/// 纯函数：结合用户显式请求与安全基线，判定该热键绑定时是否应优先走高优底层钩子接管。
inline constexpr bool shouldPreferForceHookBinding(
    bool forceHookRequested,
    UINT modifiers,
    UINT virtualKey,
    bool isDoubleTap = false,
    bool allowDangerousCommon = false) noexcept {
    return forceHookRequested &&
           canUseForceHookOverride(modifiers, virtualKey, isDoubleTap, allowDangerousCommon);
}

/// 有绑定且本应占用系统热键，但 RegisterHotKey 失败，才算外部冲突。
/// 会话外主动卸下的热键不是冲突。
inline bool hotkeyLooksExternallyConflicted(bool hasKey, bool armed, bool registered) noexcept {
    return hasKey && armed && !registered;
}

/// 全局热键期望绑定态判定输入（纯数据，零 Win32 副作用，单一事实源）。
struct HotkeyDesiredBindInput {
    bool featureEnabled = false;
    bool armed = false;
    bool hasKey = false;
    bool hasInternalConflict = false;
    bool suspendedByPause = false;
    bool suspendedByRemote = false;
    bool suspendedByFullscreen = false;
    bool suspendedByCaptureModal = false;
    bool suspendedByApp = false;
};

/// 纯函数：判断 5 路正交挂起源中是否存在任一激活项。
inline constexpr bool hotkeyIsAnySuspended(const HotkeyDesiredBindInput& in) noexcept {
    return in.suspendedByPause || in.suspendedByRemote ||
           in.suspendedByFullscreen || in.suspendedByCaptureModal ||
           in.suspendedByApp;
}

/// 纯函数：期望状态单一事实源——判定某条热键当前是否理应持有 OS 绑定（RegisterHotKey 或 WH_KEYBOARD_LL）。
/// 严格守卫全部历史不变量：关闭模块 / 会话外未武装 / 未绑定空键 / 已被同键内部冲突占据 / 任意挂起态均绝不绑定。
inline constexpr bool hotkeyShouldBeBound(const HotkeyDesiredBindInput& in) noexcept {
    return in.featureEnabled && in.armed && in.hasKey &&
           !in.hasInternalConflict && !hotkeyIsAnySuspended(in);
}

/// 挂起恢复遭遇瞬时 OS 占用 (ERROR_HOTKEY_ALREADY_REGISTERED) 时的有界短退避阶梯（毫秒）。
/// 最多 3 轮（300ms -> 1200ms -> 3000ms，总窗口 4.5s），稳态 0 轮询、0 新增线程。
inline constexpr std::array<UINT, 3> kHotkeyReconcileBackoffMs = {300u, 1200u, 3000u};

/// 纯函数：按 0-based 重试序号返回下一次一次性定时器的延迟（毫秒）；超出上限返回 0 表示停止自动重试。
inline constexpr UINT nextHotkeyReconcileBackoffMs(uint32_t retryAttempt) noexcept {
    return (retryAttempt < kHotkeyReconcileBackoffMs.size())
               ? kHotkeyReconcileBackoffMs[retryAttempt]
               : 0u;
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
    if (!isValidHotkeyMainVirtualKey(static_cast<UINT>(vk))) return false;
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
