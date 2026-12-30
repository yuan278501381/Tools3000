//! 截图覆盖层前台获焦恢复策略 (`CaptureOverlayFocusPolicy`) 与修饰键防粘滞归一化 (`CaptureShortcutPolicy`)。
//!
//! 100% 承载 Issue `#370`（开始菜单 ZBID_IMMERSIVE_* 获焦）与 Issue `#554`：
//! - `resolve_live_modifier_keys`：结合线程队列态 (`GetKeyState`) 与实时硬件态 (`GetAsyncKeyState`)
//!   消除失焦/钩子丢 KEYUP 引起的修饰键永久卡死并支持 `SetKeyboardState` 自愈；
//! - `should_reclaim_modal_focus_on_deactivate`：模态截屏收到意外 `WA_INACTIVE` 时有界焦点自愈，
//!   绝不与颜色弹窗、另存为、快捷键录制弹窗、文字标注或非模态贴图抢焦。

use serde::{Deserialize, Serialize};
use t3k_hooks::{
    ModKey, is_internal_synthetic_keyboard_extra_info, should_suspend_hotkey_during_capture_modal,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, GetKeyboardState, SetKeyboardState, VK_CONTROL, VK_LCONTROL,
    VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    MSG, PM_NOREMOVE, PeekMessageW, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

pub const FOCUS_RETRY_TIMER_ID: u32 = 0x5430;
pub const FOCUS_RETRY_INTERVAL_MS: u32 = 20;
pub const MAX_FOCUS_RETRY_ATTEMPTS: i32 = 4;
pub const ALT_SUPPRESS_MASK_VK: u16 = 0xE8;
pub const LEFT_ALT_SCAN_CODE: u16 = 0x38;
pub const INTERNAL_KEYBOARD_EXTRA_TAG: usize = 0x5433_4B42;
pub const SYNTHETIC_ESC_SUPPRESS_WINDOW_MS: u64 = 240;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnlockPulseKind {
    MaskedLeftAlt,
    NeutralF24,
}

/// `#554` 模态截图覆盖层意外失焦 (`WM_ACTIVATE WA_INACTIVE`) 时的焦点恢复裁决上下文。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModalFocusRecoveryContext {
    pub overlay_active: bool,
    pub modeless_pin_edit: bool,
    pub modal_dialog_active: bool,
    pub binding_popup_editing: bool,
    pub text_editing_active: bool,
    pub activated_window_is_owned: bool,
}

/// 截图覆盖层前台获焦与 Shell 瞬态窗识别纯策略 (SSOT)。
pub struct CaptureOverlayFocusPolicy;

impl CaptureOverlayFocusPolicy {
    pub fn extract_exe_basename(path_or_name: &str) -> &str {
        path_or_name
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or(path_or_name)
    }

    /// 识别 Win11 开始菜单/搜索面板/控制中心等高 Band 沉浸式 Shell 瞬态浮层。
    pub fn is_shell_transient_overlay_window(class_name: &str, exe_name_or_path: &str) -> bool {
        let base = Self::extract_exe_basename(exe_name_or_path);
        let is_shell_exe = base.eq_ignore_ascii_case("startmenuexperiencehost.exe")
            || base.eq_ignore_ascii_case("searchhost.exe")
            || base.eq_ignore_ascii_case("searchapp.exe")
            || base.eq_ignore_ascii_case("shellexperiencehost.exe")
            || base.eq_ignore_ascii_case("shellhost.exe");
        if !is_shell_exe {
            return false;
        }
        if class_name.is_empty() {
            return true;
        }
        class_name.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow")
            || class_name.eq_ignore_ascii_case("ApplicationFrameWindow")
            || class_name.eq_ignore_ascii_case("XamlExplorerHostIslandWindow")
            || class_name.eq_ignore_ascii_case("TopLevelWindowForOverflowXamlIsland")
            || class_name.eq_ignore_ascii_case("ControlCenterWindow")
    }

    pub fn should_record_as_previous_foreground(class_name: &str, exe_name_or_path: &str) -> bool {
        !Self::is_shell_transient_overlay_window(class_name, exe_name_or_path)
    }

    #[inline]
    pub const fn select_unlock_pulse(physical_alt_down: bool) -> UnlockPulseKind {
        if physical_alt_down {
            UnlockPulseKind::NeutralF24
        } else {
            UnlockPulseKind::MaskedLeftAlt
        }
    }

    #[inline]
    pub const fn should_dismiss_shell_overlay_with_escape(
        allow_shell_dismiss_boost: bool,
        foreground_is_shell_transient: bool,
        cursor_over_shell_transient: bool,
        already_sent_dismiss_escape: bool,
    ) -> bool {
        allow_shell_dismiss_boost
            && !already_sent_dismiss_escape
            && (foreground_is_shell_transient || cursor_over_shell_transient)
    }

    #[inline]
    pub const fn should_suppress_synthetic_escape(
        now_tick_ms: u64,
        suppress_until_tick_ms: u64,
    ) -> bool {
        suppress_until_tick_ms != 0 && now_tick_ms <= suppress_until_tick_ms
    }

    #[inline]
    pub const fn should_schedule_focus_retry(foreground_owned: bool, attempts_so_far: i32) -> bool {
        !foreground_owned && attempts_so_far < MAX_FOCUS_RETRY_ATTEMPTS
    }

    /// `#554` 模态截图收到意外 `WA_INACTIVE` 时判定是否启动有界焦点自愈。
    #[inline]
    pub const fn should_reclaim_modal_focus_on_deactivate(ctx: &ModalFocusRecoveryContext) -> bool {
        ctx.overlay_active
            && !ctx.modeless_pin_edit
            && !ctx.modal_dialog_active
            && !ctx.binding_popup_editing
            && !ctx.text_editing_active
            && !ctx.activated_window_is_owned
    }
}

/// 顶层便捷函数导出（`#554` 模态失焦焦点自愈判定）。
#[inline]
pub const fn should_reclaim_modal_focus_on_deactivate(ctx: &ModalFocusRecoveryContext) -> bool {
    CaptureOverlayFocusPolicy::should_reclaim_modal_focus_on_deactivate(ctx)
}

// ── #554 CaptureShortcutPolicy（实时修饰键归一化与粘滞自愈） ───────────────────

/// 原始线程态 (`GetKeyState`) + 实时硬件态 (`GetAsyncKeyState`) 修饰键输入。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureRawModifierState {
    pub ctrl_thread_down: bool,
    pub ctrl_async_down: bool,
    pub shift_thread_down: bool,
    pub shift_async_down: bool,
    pub alt_thread_down: bool,
    pub alt_async_down: bool,
    pub win_thread_down: bool,
    pub win_async_down: bool,
    pub is_sys_key_message: bool,
    pub sys_key_alt_context_bit: bool,
    pub has_pending_key_up_in_queue: bool,
}

/// 归一化后的有效修饰键与陈旧粘滞检出结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CaptureNormalizedModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub win: bool,
    pub stale_ctrl_detected: bool,
    pub stale_shift_detected: bool,
    pub stale_alt_detected: bool,
    pub stale_win_detected: bool,
}

impl CaptureNormalizedModifiers {
    #[inline]
    pub const fn any_stale_detected(&self) -> bool {
        self.stale_ctrl_detected
            || self.stale_shift_detected
            || self.stale_alt_detected
            || self.stale_win_detected
    }

    /// 转换为 `t3k-hooks` 统一强类型修饰键位掩码 (`ModKey`)，实现输入子系统单一事实源联动。
    #[inline]
    pub fn to_hook_mod_key(&self) -> ModKey {
        let mut mask = ModKey::NONE;
        if self.ctrl {
            mask |= ModKey::CTRL;
        }
        if self.shift {
            mask |= ModKey::SHIFT;
        }
        if self.alt {
            mask |= ModKey::ALT;
        }
        if self.win {
            mask |= ModKey::WIN;
        }
        mask
    }
}

/// 复用 `t3k-hooks` 判断键盘 `dwExtraInfo` 是否为 Tools3000 内部合成事件（含截屏防抢焦脉冲）。
#[inline]
pub fn is_capture_internal_keyboard_extra_info(extra_info: usize) -> bool {
    extra_info == INTERNAL_KEYBOARD_EXTRA_TAG
        || is_internal_synthetic_keyboard_extra_info(extra_info)
}

/// 模态截屏期间与 `t3k-hooks` 热键挂起策略联动（文字标注编辑态放行剪贴板历史热键，录屏控制键不受影响）。
#[inline]
pub fn should_suspend_global_hotkey_in_capture_modal(
    scope: &str,
    hotkey_name: &str,
    text_editing_active: bool,
) -> bool {
    should_suspend_hotkey_during_capture_modal(scope, hotkey_name, text_editing_active)
}

/// `#554` 纯策略：结合线程队列态与实时物理硬件态归一化修饰键并检出粘滞残留。
pub const fn resolve_live_modifier_keys(
    raw: &CaptureRawModifierState,
) -> CaptureNormalizedModifiers {
    const fn resolve_one(
        thread_down: bool,
        async_down: bool,
        has_pending_up: bool,
    ) -> (bool, bool) {
        if async_down || (thread_down && has_pending_up) {
            (true, false)
        } else {
            (false, thread_down)
        }
    }

    let (ctrl, stale_ctrl) = resolve_one(
        raw.ctrl_thread_down,
        raw.ctrl_async_down,
        raw.has_pending_key_up_in_queue,
    );
    let (shift, stale_shift) = resolve_one(
        raw.shift_thread_down,
        raw.shift_async_down,
        raw.has_pending_key_up_in_queue,
    );
    let (mut alt, stale_alt) = resolve_one(
        raw.alt_thread_down,
        raw.alt_async_down,
        raw.has_pending_key_up_in_queue,
    );
    if raw.is_sys_key_message && raw.sys_key_alt_context_bit {
        alt = true;
    }
    let (win, stale_win) = resolve_one(
        raw.win_thread_down,
        raw.win_async_down,
        raw.has_pending_key_up_in_queue,
    );

    CaptureNormalizedModifiers {
        ctrl,
        shift,
        alt,
        win,
        stale_ctrl_detected: stale_ctrl,
        stale_shift_detected: stale_shift,
        stale_alt_detected: stale_alt,
        stale_win_detected: stale_win,
    }
}

/// Win32 实时修饰键归一化与线程键态自愈：同步修正因失焦/外部钩子丢 KEYUP 导致的 `GetKeyState` 卡死。
pub fn query_and_heal_live_modifiers_win32(msg: u32, lparam: isize) -> CaptureNormalizedModifiers {
    // SAFETY: GetKeyState / GetAsyncKeyState / PeekMessageW / GetKeyboardState / SetKeyboardState 为标准线程键态查询与自愈 API。
    unsafe {
        let key_down = |vk: i32| (GetKeyState(vk) as u16 & 0x8000) != 0;
        let async_down = |vk: i32| (GetAsyncKeyState(vk) as u16 & 0x8000) != 0;

        let mut raw = CaptureRawModifierState {
            ctrl_thread_down: key_down(VK_CONTROL.0 as i32),
            ctrl_async_down: async_down(VK_CONTROL.0 as i32)
                || async_down(VK_LCONTROL.0 as i32)
                || async_down(VK_RCONTROL.0 as i32),
            shift_thread_down: key_down(VK_SHIFT.0 as i32),
            shift_async_down: async_down(VK_SHIFT.0 as i32)
                || async_down(VK_LSHIFT.0 as i32)
                || async_down(VK_RSHIFT.0 as i32),
            alt_thread_down: key_down(VK_MENU.0 as i32),
            alt_async_down: async_down(VK_MENU.0 as i32)
                || async_down(VK_LMENU.0 as i32)
                || async_down(VK_RMENU.0 as i32),
            win_thread_down: key_down(VK_LWIN.0 as i32) || key_down(VK_RWIN.0 as i32),
            win_async_down: async_down(VK_LWIN.0 as i32) || async_down(VK_RWIN.0 as i32),
            is_sys_key_message: msg == WM_SYSKEYDOWN || msg == WM_SYSKEYUP,
            sys_key_alt_context_bit: ((lparam as usize) & (1usize << 29)) != 0,
            has_pending_key_up_in_queue: false,
        };

        if (raw.ctrl_thread_down && !raw.ctrl_async_down)
            || (raw.shift_thread_down && !raw.shift_async_down)
            || (raw.alt_thread_down && !raw.alt_async_down)
            || (raw.win_thread_down && !raw.win_async_down)
        {
            let mut pending = MSG::default();
            raw.has_pending_key_up_in_queue =
                PeekMessageW(&mut pending, None, WM_KEYUP, WM_KEYUP, PM_NOREMOVE).as_bool()
                    || PeekMessageW(&mut pending, None, WM_SYSKEYUP, WM_SYSKEYUP, PM_NOREMOVE)
                        .as_bool();
        }

        let res = resolve_live_modifier_keys(&raw);
        if res.any_stale_detected() {
            let mut ks = [0u8; 256];
            if GetKeyboardState(&mut ks).is_ok() {
                let clear = |ks: &mut [u8; 256], vk: u16| ks[vk as usize] &= !0x80u8;
                if res.stale_ctrl_detected {
                    clear(&mut ks, VK_CONTROL.0);
                    clear(&mut ks, VK_LCONTROL.0);
                    clear(&mut ks, VK_RCONTROL.0);
                }
                if res.stale_shift_detected {
                    clear(&mut ks, VK_SHIFT.0);
                    clear(&mut ks, VK_LSHIFT.0);
                    clear(&mut ks, VK_RSHIFT.0);
                }
                if res.stale_alt_detected {
                    clear(&mut ks, VK_MENU.0);
                    clear(&mut ks, VK_LMENU.0);
                    clear(&mut ks, VK_RMENU.0);
                }
                if res.stale_win_detected {
                    clear(&mut ks, VK_LWIN.0);
                    clear(&mut ks, VK_RWIN.0);
                }
                let _ = SetKeyboardState(&ks);
            }
        }
        res
    }
}

/// 截屏核心快捷指令路由枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureShortcutAction {
    None,
    CancelOverlay,
    ConfirmCopy,
    SaveFile,
    Undo,
    Redo,
    CycleRegionOlder,
    CycleRegionNewer,
    CycleHierarchyParent,
    CycleHierarchyChild,
    NudgeSelection { dx: i32, dy: i32 },
}

/// 精简核心截屏按键路由策略。
pub fn evaluate_core_capture_shortcut(
    vk: u32,
    mods: CaptureNormalizedModifiers,
    editing_text: bool,
    has_selection: bool,
    cycle_region_vk: u32,
) -> CaptureShortcutAction {
    if vk == 0x1B {
        return CaptureShortcutAction::CancelOverlay;
    }
    if editing_text {
        return CaptureShortcutAction::None;
    }
    if mods.ctrl && !mods.alt && !mods.win {
        return match vk {
            0x43 if has_selection => CaptureShortcutAction::ConfirmCopy, // Ctrl+C
            0x53 if has_selection => CaptureShortcutAction::SaveFile,    // Ctrl+S
            0x5A => CaptureShortcutAction::Undo,                         // Ctrl+Z
            0x59 => CaptureShortcutAction::Redo,                         // Ctrl+Y
            _ => CaptureShortcutAction::None,
        };
    }
    if !mods.ctrl && !mods.alt && !mods.win {
        if vk == 0x0D && has_selection {
            return CaptureShortcutAction::ConfirmCopy;
        }
        if vk == 0x09 {
            return if mods.shift {
                CaptureShortcutAction::CycleHierarchyChild
            } else {
                CaptureShortcutAction::CycleHierarchyParent
            };
        }
        if cycle_region_vk != 0 && vk == cycle_region_vk {
            return if mods.shift {
                CaptureShortcutAction::CycleRegionNewer
            } else {
                CaptureShortcutAction::CycleRegionOlder
            };
        }
        let step = if mods.shift { 10 } else { 1 };
        if has_selection {
            return match vk {
                0x25 => CaptureShortcutAction::NudgeSelection { dx: -step, dy: 0 },
                0x26 => CaptureShortcutAction::NudgeSelection { dx: 0, dy: -step },
                0x27 => CaptureShortcutAction::NudgeSelection { dx: step, dy: 0 },
                0x28 => CaptureShortcutAction::NudgeSelection { dx: 0, dy: step },
                _ => CaptureShortcutAction::None,
            };
        }
    }
    CaptureShortcutAction::None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_554_live_modifier_normalization_heals_stale_thread_state() {
        // 失焦丢 KEYUP：线程态卡在 Ctrl=true，硬件已松开且队列无 KEYUP -> 清零并标记粘滞自愈
        let stale = CaptureRawModifierState {
            ctrl_thread_down: true,
            ctrl_async_down: false,
            has_pending_key_up_in_queue: false,
            ..Default::default()
        };
        let norm = resolve_live_modifier_keys(&stale);
        assert!(!norm.ctrl);
        assert!(norm.stale_ctrl_detected);
        assert!(norm.any_stale_detected());

        // 极速连按 Ctrl+C：硬件刚松开但队列仍有未出队 WM_KEYUP -> 保留组合键语义且不判粘滞
        let fast_chord = CaptureRawModifierState {
            ctrl_thread_down: true,
            ctrl_async_down: false,
            has_pending_key_up_in_queue: true,
            ..Default::default()
        };
        let norm_fast = resolve_live_modifier_keys(&fast_chord);
        assert!(norm_fast.ctrl);
        assert!(!norm_fast.any_stale_detected());
    }

    #[test]
    fn issue_554_modal_focus_reclaim_and_issue_370_shell_transient_detection() {
        let base = ModalFocusRecoveryContext {
            overlay_active: true,
            ..Default::default()
        };
        assert!(should_reclaim_modal_focus_on_deactivate(&base));

        // 非模态贴图编辑、文字输入、颜色框、快捷键录制窗或自有副屏窗口 -> 绝不抢焦
        assert!(!should_reclaim_modal_focus_on_deactivate(&ModalFocusRecoveryContext {
            modeless_pin_edit: true,
            ..base
        }));
        assert!(!should_reclaim_modal_focus_on_deactivate(&ModalFocusRecoveryContext {
            text_editing_active: true,
            ..base
        }));
        assert!(!should_reclaim_modal_focus_on_deactivate(&ModalFocusRecoveryContext {
            activated_window_is_owned: true,
            ..base
        }));

        assert!(CaptureOverlayFocusPolicy::is_shell_transient_overlay_window(
            "Windows.UI.Core.CoreWindow",
            r"C:\Windows\SystemApps\StartMenuExperienceHost.exe"
        ));
        assert!(!CaptureOverlayFocusPolicy::should_record_as_previous_foreground(
            "Windows.UI.Core.CoreWindow",
            "SearchHost.exe"
        ));
        assert_eq!(
            CaptureOverlayFocusPolicy::select_unlock_pulse(false),
            UnlockPulseKind::MaskedLeftAlt
        );
        assert_eq!(
            CaptureOverlayFocusPolicy::select_unlock_pulse(true),
            UnlockPulseKind::NeutralF24
        );

        // 与 t3k-hooks 联动验证：模态截屏期挂起普通热键，文字标注编辑态放行剪贴板历史热键
        assert!(should_suspend_global_hotkey_in_capture_modal(
            "global",
            "spotlight.toggle",
            false
        ));
        assert!(!should_suspend_global_hotkey_in_capture_modal(
            "recording",
            "recording.pause",
            false
        ));
        assert!(is_capture_internal_keyboard_extra_info(
            INTERNAL_KEYBOARD_EXTRA_TAG
        ));
        let mods = CaptureNormalizedModifiers {
            ctrl: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(mods.to_hook_mod_key(), ModKey::CTRL | ModKey::SHIFT);
    }
}
