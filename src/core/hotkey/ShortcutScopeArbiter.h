#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ShortcutScopeArbiter.h — 全仓快捷键作用域分层与互斥矩阵单一事实源 (SSOT)
//
// 职责：
//   1. 统一建模全局热键与各功能内模态/上下文局部快捷键的运行期作用域；
//   2. 提供纯 constexpr 互斥矩阵 scopesCanCoexist(a, b)，严格对齐底层物理隔离
//      (CaptureModal 挂起非录屏全局热键、RemoteForeground 挂起全部全局热键、
//       ScrollModal 高优钩子拦截等)，彻底杜绝“局部快捷键被无关全局热键误报冲突”
//      与“多入口校验规则分裂”的架构顽疾；
//   3. 零 Win32 副作用，可直接被核心层、插件层与单元测试共用。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CORE_HOTKEY_SHORTCUTSCOPEARBITER_H
#define TOOLS3000_CORE_HOTKEY_SHORTCUTSCOPEARBITER_H

#include <cstdint>
#include <string_view>

namespace tools3000::core {

enum class ShortcutScope : uint8_t {
    Global = 0,          // 全局常驻热键（非模态/非远控前台时生效）
    RecordingActive = 1, // 录屏控制热键（scope="recording"，截屏模态期间保持武装）
    DialogModal = 2,     // 文件对话框助手作用域（scope="dialog"，仅对话框前台生效）
    CaptureModal = 3,    // 截屏覆盖层模态（底层 setCaptureModalSuspended 物理挂起非录屏全局热键）
    CollageModal = 4,    // 多区拼图模态（同 CaptureOverlay 物理隔离）
    ScrollModal = 5,     // 滚动长截图模态（高优先级钩子截断，优先于全局热键）
    RemoteForeground = 6,// 远控增强急救热键（仅远控窗前台生效，此时已物理挂起全部全局热键）
    SearchWindow = 7,    // 搜索窗内上下文键（如 previewShortcut）
    PinWindow = 8,       // 桌面贴图获焦局部键
    ScreenAnnotator = 9, // 屏幕画布局部键
};

struct ShortcutScopeArbiter {
    /// 将 HotkeyManager 内部 scope 字符串标签映射为标准 ShortcutScope
    static constexpr ShortcutScope fromHotkeyManagerScope(std::string_view tag) noexcept {
        if (tag == "recording") return ShortcutScope::RecordingActive;
        if (tag == "dialog") return ShortcutScope::DialogModal;
        return ShortcutScope::Global;
    }

    /// 唯一权威作用域互斥矩阵：返回 true 表示两个作用域在运行期可安全共存（绑定同键绝不冲突）
    static constexpr bool scopesCanCoexist(ShortcutScope a, ShortcutScope b) noexcept {
        if (a == b) {
            return false; // 同作用域内永远互斥
        }
        // 统一对称排序，避免维护 N*N 重复分支
        const ShortcutScope lo = (static_cast<uint8_t>(a) < static_cast<uint8_t>(b)) ? a : b;
        const ShortcutScope hi = (static_cast<uint8_t>(a) < static_cast<uint8_t>(b)) ? b : a;

        switch (lo) {
            case ShortcutScope::Global:
                // CaptureModal / CollageModal / ScrollModal / RemoteForeground / SearchWindow /
                // PinWindow / ScreenAnnotator 均与 Global 具备明确模态或高优上下文隔离，
                // 严禁把功能内局部快捷键与全局热键混判为冲突（典型案例：截屏内贴图改为 F3 不得与全局 Pin Paste F3 冲突）。
                // RecordingActive 与 DialogModal 仍归 HotkeyManager 统一管理：录屏/对话框非模态期间
                // 与全局键易混淆，故仅与 RecordingActive / DialogModal 保持互斥。
                return hi != ShortcutScope::RecordingActive && hi != ShortcutScope::DialogModal;

            case ShortcutScope::RecordingActive:
                // 录屏期间用户可能呼出截图覆盖层（CaptureModal / CollageModal），而底层刻意不挂起
                // RecordingActive 热键，因此 CaptureModal / CollageModal 与 RecordingActive 真实并发、必须判冲突。
                if (hi == ShortcutScope::CaptureModal || hi == ShortcutScope::CollageModal) {
                    return false;
                }
                return true;

            case ShortcutScope::DialogModal:
                // 文件对话框前台与截屏/拼图/长截图/远控/搜索/贴图/画布互斥，互不干扰
                return true;

            case ShortcutScope::CaptureModal:
            case ShortcutScope::CollageModal:
            case ShortcutScope::ScrollModal:
            case ShortcutScope::RemoteForeground:
            case ShortcutScope::SearchWindow:
            case ShortcutScope::PinWindow:
            case ShortcutScope::ScreenAnnotator:
                // 这些专属界面彼此在任意时刻不会处于同一键盘焦点上下文中，天然共存
                return true;
        }
        return true;
    }

    /// 判定在绑定候选作用域时，是否需要对 HotkeyManager 中的某条已注册热键做冲突拦截
    static constexpr bool shouldCheckAgainstHotkeyManagerEntry(
        ShortcutScope candidateScope,
        std::string_view registeredScopeTag,
        bool featureEnabled,
        bool armed) noexcept {
        if (!featureEnabled) return false;
        const ShortcutScope regScope = fromHotkeyManagerScope(registeredScopeTag);
        if (scopesCanCoexist(candidateScope, regScope)) {
            return false;
        }
        // 对于同属 Global/RecordingActive/DialogModal 的管理池条目，只要功能启用即检查；
        // 对于跨入 CaptureModal/CollageModal 的 RecordingActive 校验，只要该录屏热键功能启用（无论此刻是否在录屏）
        // 都应提前预警，避免录屏途中截屏突然被截胡。
        if (candidateScope == ShortcutScope::CaptureModal ||
            candidateScope == ShortcutScope::CollageModal) {
            return regScope == ShortcutScope::RecordingActive;
        }
        return armed || regScope == ShortcutScope::DialogModal || regScope == ShortcutScope::RecordingActive;
    }
};

}  // namespace tools3000::core

#endif  // TOOLS3000_CORE_HOTKEY_SHORTCUTSCOPEARBITER_H
