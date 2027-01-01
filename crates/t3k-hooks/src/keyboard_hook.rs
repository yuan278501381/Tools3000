//! 底层键盘钩子引擎 (`KeyboardHookEngine`)、修饰键状态自愈与双击修饰键状态机。
//!
//! 核心防回退不变量：
//! 1. 内部纯合成事件魔术签名硬短路：`"T3KB"` / `"T3KR"` / `"T3PQ"` / `"T3KT"` / `"T3FG"` 入口直通；
//! 2. 键鼠映射逻辑输出 `"T3RO"` 分层特判：不走入口短路、严禁重入 Remapper（带同步重入深度守卫）、
//!    完整参与 8-bit 物理修饰键与钩子热键匹配层；
//! 3. 8-bit 物理修饰键位图 + `1500ms` 软释放保护窗 + `150ms` 陈旧自愈，杜绝卡键与修饰键粘滞；
//! 4. 双击修饰键五重防误触状态机 (`ModifierDoubleTapDetector`) + `SharedInputCoherence` 的 `alt_combo_seq` 联动熔断；
//! 5. `0xE8` Win 开始菜单抑制与 `0xFC` (`VK_NONAME`) Alt 菜单抑制。

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use arc_swap::ArcSwapOption;

use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::PWSTR;

use crate::arbitrator::{
    InputArbitrator, KeyboardSlotDispatchResult, KeyboardSlotKind, input_context_bits,
};
use crate::coherence::SharedInputCoherence;
use crate::constants::{
    APP_MOD_MASK_ALL, APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN,
    AUTO_REINSTALL_COOLDOWN_MS, CONSUMED_CONTEXT_VK_TTL_MS, CONSUMED_TEXT_EXPANDER_VK_TTL_MS,
    DEFAULT_EXTERNAL_STALE_THRESHOLD_MS, HOOK_DOWNSTREAM_SLOW_DEBUG_MS, HOOK_SLOW_CALLBACK_WARN_MS,
    MOD_SIDE_BIT_LALT, MOD_SIDE_BIT_LCTRL, MOD_SIDE_BIT_LSHIFT, MOD_SIDE_BIT_LWIN,
    MOD_SIDE_BIT_RALT, MOD_SIDE_BIT_RCTRL, MOD_SIDE_BIT_RSHIFT, MOD_SIDE_BIT_RWIN,
    NATIVE_CAPTURE_CONSUMED_KEYUP_TTL_MS, PHYSICAL_MOD_STALE_HEAL_MS, SOFT_RELEASE_WINDOW_MS,
    STALE_INJECTED_HOOK_VK_HEAL_MS, TAG_INTERNAL_KB, TAG_INTERNAL_PASTE_QUEUE,
    TAG_INTERNAL_REMAPPER, TAG_INTERNAL_TEXT_EXPANDER, TAG_INTERNAL_WINDOWKIT_FG,
    TAG_REMAPPER_OUTPUT, TAG_TEST_SYNTHETIC_CAPTURE, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
    VK_LWIN, VK_MENU, VK_NONAME, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
    VK_START_MENU_MASK,
};
use crate::policy::{
    HotkeyDef, ModKey, is_reserved_or_unassigned_virtual_key, is_valid_hotkey_main_virtual_key,
    should_native_capture_hotkey_down,
};

/// 底层键盘合成事件分层分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardSyntheticClass {
    /// 真实物理硬件键盘输入或第三方外部注入输入。
    HardwareOrExternal,
    /// Tools3000 纯内部控制/回放事件 (`T3KB`/`T3KR`/`T3PQ`/`T3KT`/`T3FG`)：入口无条件硬短路。
    InternalShortCircuit,
    /// Tools3000 键鼠映射逻辑按键输出 (`T3RO`)：不短路、不重入 Remapper、参与修饰键与热键层。
    RemapperOutput,
}

/// 单一事实源：判断 `dwExtraInfo` 是否为纯内部控制/回放合成键盘事件（不含 `T3RO`）。
#[inline]
pub const fn is_internal_synthetic_keyboard_extra_info(extra_info: usize) -> bool {
    matches!(
        extra_info,
        TAG_INTERNAL_KB
            | TAG_INTERNAL_REMAPPER
            | TAG_INTERNAL_PASTE_QUEUE
            | TAG_INTERNAL_TEXT_EXPANDER
            | TAG_INTERNAL_WINDOWKIT_FG
    )
}

/// 单一事实源：判断 `dwExtraInfo` 是否为键鼠映射产出的逻辑按键输出 (`T3RO`)。
#[inline]
pub const fn is_remapper_output_extra_info(extra_info: usize) -> bool {
    extra_info == TAG_REMAPPER_OUTPUT
}

/// 统一分类键盘事件 `dwExtraInfo`。
#[inline]
pub const fn classify_keyboard_extra_info(extra_info: usize) -> KeyboardSyntheticClass {
    if is_internal_synthetic_keyboard_extra_info(extra_info) {
        KeyboardSyntheticClass::InternalShortCircuit
    } else if is_remapper_output_extra_info(extra_info) {
        KeyboardSyntheticClass::RemapperOutput
    } else {
        KeyboardSyntheticClass::HardwareOrExternal
    }
}

/// 注入 `0xE8` KEYUP 抑制松开 Win 键时误弹 Windows 开始菜单。
pub fn suppress_win_start_menu() {
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(VK_START_MENU_MASK as u16),
                wScan: 0,
                dwFlags: KEYBD_EVENT_FLAGS(KEYEVENTF_KEYUP.0),
                time: 0,
                dwExtraInfo: TAG_INTERNAL_KB,
            },
        },
    };
    unsafe {
        let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
    }
}

/// 注入 `0xFC` (`VK_NONAME`) Down+Up 脉冲中和 Alt 菜单栏激活 (`SC_KEYMENU`)。
pub fn suppress_alt_menu_activation() {
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(VK_NONAME as u16),
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: TAG_INTERNAL_KB,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(VK_NONAME as u16),
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(KEYEVENTF_KEYUP.0),
                    time: 0,
                    dwExtraInfo: TAG_INTERNAL_KB,
                },
            },
        },
    ];
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// 将 8 位左右物理修饰键位图折叠为 4 位统一修饰键掩码 (`Ctrl/Alt/Shift/Win`)。
#[inline]
pub const fn collapse_physical_mod_bits(physical_mod_bits: u8) -> u8 {
    let mut mask = 0u8;
    if (physical_mod_bits & (MOD_SIDE_BIT_LCTRL | MOD_SIDE_BIT_RCTRL)) != 0 {
        mask |= APP_MOD_MASK_CTRL;
    }
    if (physical_mod_bits & (MOD_SIDE_BIT_LALT | MOD_SIDE_BIT_RALT)) != 0 {
        mask |= APP_MOD_MASK_ALT;
    }
    if (physical_mod_bits & (MOD_SIDE_BIT_LSHIFT | MOD_SIDE_BIT_RSHIFT)) != 0 {
        mask |= APP_MOD_MASK_SHIFT;
    }
    if (physical_mod_bits & (MOD_SIDE_BIT_LWIN | MOD_SIDE_BIT_RWIN)) != 0 {
        mask |= APP_MOD_MASK_WIN;
    }
    mask
}

/// 将虚拟键码映射至 8 位物理修饰键位图中的对应位。
#[inline]
pub const fn physical_bit_for_vk(vk: u32) -> u8 {
    match vk {
        VK_LCONTROL => MOD_SIDE_BIT_LCTRL,
        VK_RCONTROL => MOD_SIDE_BIT_RCTRL,
        VK_LMENU => MOD_SIDE_BIT_LALT,
        VK_RMENU => MOD_SIDE_BIT_RALT,
        VK_LSHIFT => MOD_SIDE_BIT_LSHIFT,
        VK_RSHIFT => MOD_SIDE_BIT_RSHIFT,
        VK_LWIN => MOD_SIDE_BIT_LWIN,
        VK_RWIN => MOD_SIDE_BIT_RWIN,
        _ => 0,
    }
}

/// 将逻辑修饰键态、底层物理修饰键位图与我方软释放掩码合并为 4 位有效修饰键掩码。
#[inline]
pub const fn resolve_effective_modifier_mask(
    logical_mod_mask: u8,
    physical_mod_bits: u8,
    soft_released_mod_mask: u8,
    soft_release_within_window: bool,
) -> u8 {
    let mut effective = logical_mod_mask & APP_MOD_MASK_ALL;
    if soft_release_within_window && soft_released_mod_mask != 0 {
        let phys_collapsed = collapse_physical_mod_bits(physical_mod_bits);
        effective |= soft_released_mod_mask & phys_collapsed;
    }
    effective
}

/// 纯算法：计算需无条件自愈清零的陈旧 8 位物理修饰键位图（逻辑松开超过 150ms 即自愈）。
pub const fn compute_stale_physical_mod_bits_to_heal(
    cur_phys_bits: u8,
    live_logical_mask: u8,
    soft_released_mask: u8,
    now_tick_ms: u64,
    soft_released_tick_ms: u64,
    last_physical_mod_down_tick_ms: u64,
) -> u8 {
    if cur_phys_bits == 0 {
        return 0;
    }
    let soft_within_window = soft_released_mask != 0
        && soft_released_tick_ms != 0
        && now_tick_ms >= soft_released_tick_ms
        && (now_tick_ms - soft_released_tick_ms) <= SOFT_RELEASE_WINDOW_MS;
    let soft_beyond_quick_heal = soft_released_tick_ms == 0
        || now_tick_ms < soft_released_tick_ms
        || (now_tick_ms - soft_released_tick_ms) >= PHYSICAL_MOD_STALE_HEAL_MS;
    let phys_down_beyond_quick_heal = last_physical_mod_down_tick_ms == 0
        || now_tick_ms < last_physical_mod_down_tick_ms
        || (now_tick_ms - last_physical_mod_down_tick_ms) >= PHYSICAL_MOD_STALE_HEAL_MS;
    let effective_soft_protection =
        if soft_within_window && !(soft_beyond_quick_heal && phys_down_beyond_quick_heal) {
            soft_released_mask
        } else {
            0
        };

    let mut stale_mask = 0u8;
    if (live_logical_mask & APP_MOD_MASK_CTRL) == 0
        && (effective_soft_protection & APP_MOD_MASK_CTRL) == 0
    {
        stale_mask |= MOD_SIDE_BIT_LCTRL | MOD_SIDE_BIT_RCTRL;
    }
    if (live_logical_mask & APP_MOD_MASK_ALT) == 0
        && (effective_soft_protection & APP_MOD_MASK_ALT) == 0
    {
        stale_mask |= MOD_SIDE_BIT_LALT | MOD_SIDE_BIT_RALT;
    }
    if (live_logical_mask & APP_MOD_MASK_SHIFT) == 0
        && (effective_soft_protection & APP_MOD_MASK_SHIFT) == 0
    {
        stale_mask |= MOD_SIDE_BIT_LSHIFT | MOD_SIDE_BIT_RSHIFT;
    }
    if (live_logical_mask & APP_MOD_MASK_WIN) == 0
        && (effective_soft_protection & APP_MOD_MASK_WIN) == 0
    {
        stale_mask |= MOD_SIDE_BIT_LWIN | MOD_SIDE_BIT_RWIN;
    }
    cur_phys_bits & stale_mask
}

/// 判定已按下钩子键码是否因丢失 KEYUP 产生陈旧卡滞需要自愈。
#[inline]
pub const fn should_auto_heal_stale_pressed_hook_vk(
    already_pressed: bool,
    async_key_currently_down: bool,
    is_injected_event: bool,
    now_tick_ms: u64,
    pressed_tick_ms: u64,
) -> bool {
    if !already_pressed || async_key_currently_down {
        return false;
    }
    if !is_injected_event {
        return true;
    }
    pressed_tick_ms != 0
        && now_tick_ms >= pressed_tick_ms
        && (now_tick_ms - pressed_tick_ms) >= STALE_INJECTED_HOOK_VK_HEAL_MS
}

#[inline]
pub const fn is_consumed_context_vk_alive(consumed_tick_ms: u64, now_tick_ms: u64) -> bool {
    consumed_tick_ms != 0
        && now_tick_ms >= consumed_tick_ms
        && (now_tick_ms - consumed_tick_ms) <= CONSUMED_CONTEXT_VK_TTL_MS
}

#[inline]
pub const fn is_consumed_text_expander_vk_alive(consumed_tick_ms: u64, now_tick_ms: u64) -> bool {
    consumed_tick_ms != 0
        && now_tick_ms >= consumed_tick_ms
        && (now_tick_ms - consumed_tick_ms) <= CONSUMED_TEXT_EXPANDER_VK_TTL_MS
}

/// 判定可执行路径/文件名是否属于 Tools3000 自身录键宿主。
pub fn is_tools3000_capture_process_name(image_path_or_name: &str) -> bool {
    let base = image_path_or_name
        .rsplit_once(['\\', '/'])
        .map_or(image_path_or_name, |(_, f)| f);
    base.eq_ignore_ascii_case("Tools3000.exe")
        || base.eq_ignore_ascii_case("Tools3000_GpuiHost.exe")
}

/// `WH_KEYBOARD_LL` 自愈判定状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookHealthStatus {
    NotInstalled,
    Healthy,
    HandleMissing,
    ThreadExited,
    ThreadUnresponsive,
    StaleOnExternalKeyTrigger,
}

/// `WH_KEYBOARD_LL` 回调延迟归因等级（自身耗时与下游 `CallNextHookEx` 彻底隔离）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookLatencySeverity {
    Normal,
    SelfSlow,
    DownstreamSlow,
}

pub const fn evaluate_external_trigger_health(
    installed: bool,
    now_ms: u64,
    last_event_ms: u64,
    last_install_ms: u64,
    stale_threshold_ms: u64,
) -> HookHealthStatus {
    if !installed {
        return HookHealthStatus::NotInstalled;
    }
    let anchor = if last_event_ms >= last_install_ms {
        last_event_ms
    } else {
        last_install_ms
    };
    if anchor == 0 || now_ms < anchor || (now_ms - anchor) < stale_threshold_ms {
        HookHealthStatus::Healthy
    } else {
        HookHealthStatus::StaleOnExternalKeyTrigger
    }
}

pub const fn evaluate_external_trigger_health_default(
    installed: bool,
    now_ms: u64,
    last_event_ms: u64,
    last_install_ms: u64,
) -> HookHealthStatus {
    evaluate_external_trigger_health(
        installed,
        now_ms,
        last_event_ms,
        last_install_ms,
        DEFAULT_EXTERNAL_STALE_THRESHOLD_MS,
    )
}

pub const fn evaluate_focus_restore_health(
    desired_installed: bool,
    has_hook_handle: bool,
    has_thread_id: bool,
    thread_alive: bool,
    probe_responded: bool,
    callback_active_or_recent_event: bool,
) -> HookHealthStatus {
    if !desired_installed && !has_hook_handle && !has_thread_id {
        return HookHealthStatus::NotInstalled;
    }
    if !has_hook_handle || !has_thread_id {
        return HookHealthStatus::HandleMissing;
    }
    if !thread_alive {
        return HookHealthStatus::ThreadExited;
    }
    if !probe_responded && !callback_active_or_recent_event {
        return HookHealthStatus::ThreadUnresponsive;
    }
    HookHealthStatus::Healthy
}

pub const fn classify_hook_latency(
    self_elapsed_ms: u64,
    downstream_elapsed_ms: u64,
) -> HookLatencySeverity {
    if self_elapsed_ms >= HOOK_SLOW_CALLBACK_WARN_MS {
        HookLatencySeverity::SelfSlow
    } else if downstream_elapsed_ms >= HOOK_DOWNSTREAM_SLOW_DEBUG_MS {
        HookLatencySeverity::DownstreamSlow
    } else {
        HookLatencySeverity::Normal
    }
}

/// 双击修饰键枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum DoubleTapModifier {
    None = 0,
    Ctrl = 1,
    Alt = 2,
    Shift = 3,
}

pub const DOUBLE_TAP_CTRL_MASK: u8 = 1 << 0;
pub const DOUBLE_TAP_ALT_MASK: u8 = 1 << 1;
pub const DOUBLE_TAP_SHIFT_MASK: u8 = 1 << 2;
pub const DOUBLE_TAP_ALL_MASK: u8 =
    DOUBLE_TAP_CTRL_MASK | DOUBLE_TAP_ALT_MASK | DOUBLE_TAP_SHIFT_MASK;

const DOUBLE_TAP_LONG_HOLD_ABORT_MS: i64 = 300;
const DOUBLE_TAP_MAX_FIRST_HOLD_MS: i64 = 320;
const DOUBLE_TAP_MIN_GAP_MS: i64 = 10;
const DOUBLE_TAP_MAX_GAP_MS: i64 = 480;
const DOUBLE_TAP_COOLDOWN_MS: i64 = 120;
const DOUBLE_TAP_STALE_PHYS_HEAL_GRACE_MS: i64 = 60;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum TapState {
    #[default]
    Idle,
    FirstPressed,
    WaitingSecond,
}

#[derive(Debug, Clone, Copy, Default)]
struct TapSlot {
    state: TapState,
    first_down_ms: i64,
    first_up_ms: i64,
    cooldown_until_ms: i64,
}

/// 零堆分配通用修饰键双击状态机（五重防误触护栏）。
#[derive(Debug, Clone, Default)]
pub struct ModifierDoubleTapDetector {
    phys_down: [bool; 3],
    last_phys_down_ms: [i64; 3],
    slots: [TapSlot; 3],
}

impl ModifierDoubleTapDetector {
    pub const fn new() -> Self {
        Self {
            phys_down: [false; 3],
            last_phys_down_ms: [0; 3],
            slots: [TapSlot {
                state: TapState::Idle,
                first_down_ms: 0,
                first_up_ms: 0,
                cooldown_until_ms: 0,
            }; 3],
        }
    }

    pub const fn classify_modifier_vk(vk: u32) -> DoubleTapModifier {
        if vk == VK_CONTROL || vk == VK_LCONTROL || vk == VK_RCONTROL {
            DoubleTapModifier::Ctrl
        } else if vk == VK_MENU || vk == VK_LMENU || vk == VK_RMENU {
            DoubleTapModifier::Alt
        } else if vk == VK_SHIFT || vk == VK_LSHIFT || vk == VK_RSHIFT {
            DoubleTapModifier::Shift
        } else {
            DoubleTapModifier::None
        }
    }

    pub const fn mask_for(m: DoubleTapModifier) -> u8 {
        match m {
            DoubleTapModifier::Ctrl => DOUBLE_TAP_CTRL_MASK,
            DoubleTapModifier::Alt => DOUBLE_TAP_ALT_MASK,
            DoubleTapModifier::Shift => DOUBLE_TAP_SHIFT_MASK,
            DoubleTapModifier::None => 0,
        }
    }

    const fn slot_index(m: DoubleTapModifier) -> Option<usize> {
        match m {
            DoubleTapModifier::Ctrl => Some(0),
            DoubleTapModifier::Alt => Some(1),
            DoubleTapModifier::Shift => Some(2),
            DoubleTapModifier::None => None,
        }
    }

    /// 单向自愈陈旧 `phys_down` 粘滞（60ms 保护窗）。
    pub fn sync_physical_modifiers(&mut self, live_down_mask: u8, now_ms: i64) {
        const MASKS: [u8; 3] = [
            DOUBLE_TAP_CTRL_MASK,
            DOUBLE_TAP_ALT_MASK,
            DOUBLE_TAP_SHIFT_MASK,
        ];
        for i in 0..3 {
            if self.phys_down[i]
                && (live_down_mask & MASKS[i]) == 0
                && now_ms.saturating_sub(self.last_phys_down_ms[i])
                    >= DOUBLE_TAP_STALE_PHYS_HEAL_GRACE_MS
            {
                self.phys_down[i] = false;
            }
        }
    }

    /// 处理单次键盘事件；命中启用中的修饰键双击闭环时返回对应 `DoubleTapModifier`。
    pub fn on_key_event(
        &mut self,
        vk: u32,
        is_down: bool,
        is_up: bool,
        now_ms: i64,
        active_mask: u8,
        ignore_synthetic_altgr_ctrl: bool,
    ) -> DoubleTapModifier {
        if ignore_synthetic_altgr_ctrl {
            return DoubleTapModifier::None;
        }
        let mod_kind = Self::classify_modifier_vk(vk);
        let idx = Self::slot_index(mod_kind);

        if is_down {
            let Some(i) = idx else {
                self.abort_all_tap_states();
                return DoubleTapModifier::None;
            };

            for j in 0..3 {
                if j != i && self.phys_down[j] {
                    self.phys_down[i] = true;
                    self.last_phys_down_ms[i] = now_ms;
                    self.abort_all_tap_states();
                    return DoubleTapModifier::None;
                }
            }

            if self.phys_down[i] {
                let slot = &mut self.slots[i];
                if slot.state == TapState::FirstPressed
                    && now_ms.saturating_sub(slot.first_down_ms) > DOUBLE_TAP_LONG_HOLD_ABORT_MS
                {
                    *slot = TapSlot::default();
                }
                return DoubleTapModifier::None;
            }

            self.phys_down[i] = true;
            self.last_phys_down_ms[i] = now_ms;

            for (j, slot) in self.slots.iter_mut().enumerate() {
                if j != i {
                    *slot = TapSlot::default();
                }
            }

            if (active_mask & Self::mask_for(mod_kind)) == 0 {
                self.slots[i] = TapSlot::default();
                return DoubleTapModifier::None;
            }

            let slot = &mut self.slots[i];
            if slot.cooldown_until_ms > 0 && now_ms < slot.cooldown_until_ms {
                slot.state = TapState::Idle;
                slot.first_down_ms = 0;
                slot.first_up_ms = 0;
                return DoubleTapModifier::None;
            }

            if slot.state == TapState::WaitingSecond {
                let gap = now_ms.saturating_sub(slot.first_up_ms);
                if (DOUBLE_TAP_MIN_GAP_MS..=DOUBLE_TAP_MAX_GAP_MS).contains(&gap) {
                    *slot = TapSlot {
                        state: TapState::Idle,
                        first_down_ms: 0,
                        first_up_ms: 0,
                        cooldown_until_ms: now_ms.saturating_add(DOUBLE_TAP_COOLDOWN_MS),
                    };
                    return mod_kind;
                }
            }

            slot.state = TapState::FirstPressed;
            slot.first_down_ms = now_ms;
            slot.first_up_ms = 0;
            slot.cooldown_until_ms = 0;
            return DoubleTapModifier::None;
        }

        if is_up && let Some(i) = idx {
            self.phys_down[i] = false;
            let slot = &mut self.slots[i];
            if slot.state == TapState::FirstPressed {
                let hold_ms = now_ms.saturating_sub(slot.first_down_ms);
                if (0..=DOUBLE_TAP_MAX_FIRST_HOLD_MS).contains(&hold_ms) {
                    slot.state = TapState::WaitingSecond;
                    slot.first_up_ms = now_ms;
                } else {
                    *slot = TapSlot::default();
                }
            }
        }

        DoubleTapModifier::None
    }

    pub fn on_mouse_activity(&mut self) {
        self.abort_all_tap_states();
    }

    pub fn reset(&mut self) {
        self.phys_down = [false; 3];
        self.last_phys_down_ms = [0; 3];
        self.abort_all_tap_states();
    }

    fn abort_all_tap_states(&mut self) {
        self.slots = [TapSlot::default(); 3];
    }
}

/// 底层键盘钩子输入事件（与 Win32 `KBDLLHOOKSTRUCT` 1:1 字段对齐，支持离线确定性驱动）。
#[derive(Debug, Clone, Copy, Default)]
pub struct KeyboardHookEvent {
    pub vk_code: u32,
    pub scan_code: u32,
    pub is_key_up: bool,
    pub is_injected: bool,
    pub extra_info: usize,
    pub now_tick_ms: u64,
    /// 可选实时系统逻辑修饰键位图（4 位：`APP_MOD_MASK_*`）；离线单测直接注入，不依赖宿主机物理按键。
    pub live_logical_mod_mask: u8,
    /// 原始 Win32 `KBDLLHOOKSTRUCT.flags`（含 `LLKHF_EXTENDED=0x01` / `LLKHF_INJECTED=0x10` / `LLKHF_ALTDOWN=0x20`）。
    pub ll_flags: u32,
}

/// 底层键盘钩子事件裁决结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyboardDispatchOutcome {
    /// 放行事件（透传至 `CallNextHookEx`）。
    PassThrough,
    /// 内部纯合成标签 (`T3KB`/`T3KR`/`T3PQ`/`T3KT`/`T3FG`) 入口硬短路放行。
    ShortCircuitedInternal,
    /// 键鼠映射重入守卫拦截防死循环，放行不二次重入。
    ReentryGuardedPassThrough,
    /// 被原生录键通道 (`nativeCapture` 或残余 `KEYUP` 2000ms 护栏) 拦截消费。
    ConsumedByNativeCapture,
    /// 被远程协助增强拦截器（右 Ctrl 急救 / 急救热键 / 非全屏隧道 `PostMessageW`）拦截消费。
    ConsumedByRemoteMaster,
    /// 被键鼠映射器拦截消费。
    ConsumedByRemapper,
    /// 被无锁输入仲裁器固定优先级槽位拦截消费。
    ConsumedByArbitrator(KeyboardSlotKind),
    /// 被底层钩子热键命中消费（携带热键 ID）。
    ConsumedByHotkey(i32),
}

pub type HookHotkeyCallback = Arc<dyn Fn() + Send + Sync + 'static>;
pub type RemapperInterceptor = Arc<dyn Fn(&KeyboardHookEvent) -> bool + Send + Sync + 'static>;
pub type RemoteMasterInterceptor = Arc<dyn Fn(&KeyboardHookEvent) -> bool + Send + Sync + 'static>;
pub type NativeCaptureCallback = Arc<dyn Fn(String) + Send + Sync + 'static>;

/// `hotkey.setPaused` 多调用方合并后的有效静默控制状态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HotkeyPauseState {
    pub paused: bool,
    pub native_capture: bool,
    pub allow_system_combos: bool,
    pub pause_mouse_hooks: bool,
}

/// 跨宿主多调用方 (`settings` / `capture_binding_popup` 等) 引用计数录键静默聚合器。
///
/// 防止一方关闭时早解另一方的全局热键与鼠标钩子静音锁。
#[derive(Debug, Default)]
pub struct HotkeyPauseAggregator {
    sources: Mutex<HashMap<String, HotkeyPauseState>>,
}

impl HotkeyPauseAggregator {
    pub fn new() -> Self {
        Self::default()
    }

    /// 更新指定来源的暂停意图并返回全源归并后的有效控制状态及活跃调用方计数。
    pub fn update_source(&self, source_id: &str, req: HotkeyPauseState) -> (HotkeyPauseState, usize) {
        let key = if source_id.trim().is_empty() {
            "default".to_string()
        } else {
            source_id.trim().to_string()
        };
        let mut map = match self.sources.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if !req.paused && !req.pause_mouse_hooks {
            map.remove(&key);
        } else {
            map.insert(
                key,
                HotkeyPauseState {
                    paused: req.paused,
                    native_capture: req.paused && req.native_capture,
                    allow_system_combos: req.paused && req.native_capture && req.allow_system_combos,
                    pause_mouse_hooks: req.pause_mouse_hooks,
                },
            );
        }
        let mut merged = HotkeyPauseState::default();
        for entry in map.values() {
            merged.paused |= entry.paused;
            merged.native_capture |= entry.paused && entry.native_capture;
            merged.allow_system_combos |=
                entry.paused && entry.native_capture && entry.allow_system_combos;
            merged.pause_mouse_hooks |= entry.pause_mouse_hooks;
        }
        merged.native_capture &= merged.paused;
        merged.allow_system_combos &= merged.native_capture;
        (merged, map.len())
    }

    pub fn active_source_count(&self) -> usize {
        match self.sources.lock() {
            Ok(g) => g.len(),
            Err(p) => p.into_inner().len(),
        }
    }

    pub fn clear(&self) {
        let mut map = match self.sources.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        map.clear();
    }
}

/// 底层键鼠钩子健康监测与 5 秒冷却防抖状态机（与 `DedicatedInputHookThread` 共享）。
#[derive(Debug, Default)]
pub struct HookHealthTracker {
    pub desired_installed: AtomicBool,
    pub last_event_tick_ms: AtomicU64,
    pub last_install_tick_ms: AtomicU64,
    pub last_auto_reinstall_tick_ms: AtomicU64,
    pub reinstall_count: AtomicU64,
    pub reinstalling: AtomicBool,
}

impl HookHealthTracker {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn record_event(&self, now_ms: u64) {
        if now_ms != 0 {
            self.last_event_tick_ms.store(now_ms, Ordering::Release);
        }
    }

    #[inline]
    pub fn record_install(&self, now_ms: u64) {
        self.desired_installed.store(true, Ordering::Release);
        self.last_install_tick_ms.store(now_ms, Ordering::Release);
    }

    #[inline]
    pub fn try_acquire_auto_reinstall_cooldown(&self, now_ms: u64) -> bool {
        let prev = self.last_auto_reinstall_tick_ms.load(Ordering::Acquire);
        if prev != 0 && now_ms >= prev && now_ms.saturating_sub(prev) < AUTO_REINSTALL_COOLDOWN_MS {
            return false;
        }
        self.last_auto_reinstall_tick_ms
            .compare_exchange(prev, now_ms, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }

    #[inline]
    pub fn reinstall_count(&self) -> u64 {
        self.reinstall_count.load(Ordering::Acquire)
    }

    pub fn set_last_hook_event_tick_ms_for_testing(&self, tick_ms: u64) {
        self.last_event_tick_ms.store(tick_ms, Ordering::Release);
        self.last_install_tick_ms.store(tick_ms, Ordering::Release);
    }

    pub fn reset_for_testing(&self) {
        self.last_auto_reinstall_tick_ms.store(0, Ordering::Release);
        self.reinstall_count.store(0, Ordering::Release);
        self.reinstalling.store(false, Ordering::Release);
    }

    /// 评估外部触发（`WM_HOTKEY`）下的钩子健康并在超时失活时按 5 秒冷却执行重装。
    pub fn ensure_healthy_on_external_trigger_with<F>(
        &self,
        installed: bool,
        now_ms: u64,
        stale_threshold_ms: u64,
        reinstall_fn: F,
    ) -> (HookHealthStatus, bool)
    where
        F: FnOnce() -> bool,
    {
        let last_event = self.last_event_tick_ms.load(Ordering::Acquire);
        let last_install = self.last_install_tick_ms.load(Ordering::Acquire);
        let status = evaluate_external_trigger_health(
            installed,
            now_ms,
            last_event,
            last_install,
            stale_threshold_ms,
        );
        if status == HookHealthStatus::NotInstalled {
            return (status, false);
        }
        if status == HookHealthStatus::Healthy {
            return (status, true);
        }
        if !self.try_acquire_auto_reinstall_cooldown(now_ms) {
            return (status, false);
        }
        let ok = reinstall_fn();
        if ok {
            self.reinstall_count.fetch_add(1, Ordering::AcqRel);
        }
        (status, ok)
    }

    /// 评估焦点恢复下的钩子健康并在失活/无响应时按 5 秒冷却执行重装。
    pub fn ensure_healthy_on_focus_restore_with<F>(
        &self,
        now_ms: u64,
        probe: FocusRestoreHealthProbe,
        reinstall_fn: F,
    ) -> (HookHealthStatus, bool)
    where
        F: FnOnce() -> bool,
    {
        let desired = self.desired_installed.load(Ordering::Acquire);
        let status = evaluate_focus_restore_health(
            desired,
            probe.has_hook_handle,
            probe.has_thread_id,
            probe.thread_alive,
            probe.probe_responded,
            probe.callback_active_or_recent_event,
        );
        if status == HookHealthStatus::Healthy {
            return (status, true);
        }
        if status == HookHealthStatus::NotInstalled {
            return (status, false);
        }
        if !self.try_acquire_auto_reinstall_cooldown(now_ms) {
            return (status, false);
        }
        let ok = reinstall_fn();
        if ok {
            self.reinstall_count.fetch_add(1, Ordering::AcqRel);
        }
        (status, ok)
    }
}

/// 焦点恢复健康检测所需的探测状态快照明细。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FocusRestoreHealthProbe {
    pub has_hook_handle: bool,
    pub has_thread_id: bool,
    pub thread_alive: bool,
    pub probe_responded: bool,
    pub callback_active_or_recent_event: bool,
}

#[derive(Clone)]
struct HookHotkeyEntry {
    id: i32,
    def: HotkeyDef,
    _name: String,
    callback: HookHotkeyCallback,
    high_priority: bool,
    allow_during_fullscreen: bool,
}

struct HotkeyTableState {
    entries: HashMap<i32, HookHotkeyEntry>,
    pressed_vks: HashSet<u32>,
    pressed_vk_ticks: HashMap<u32, u64>,
    double_tap: ModifierDoubleTapDetector,
    last_seen_alt_combo_seq: u64,
}

impl Default for HotkeyTableState {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            pressed_vks: HashSet::new(),
            pressed_vk_ticks: HashMap::new(),
            double_tap: ModifierDoubleTapDetector::new(),
            last_seen_alt_combo_seq: 0,
        }
    }
}

thread_local! {
    static REMAPPER_OUTPUT_DISPATCH_DEPTH: Cell<u32> = const { Cell::new(0) };
}

struct ScopedRemapperDepthGuard(bool);

impl ScopedRemapperDepthGuard {
    fn enter(active: bool) -> Self {
        if active {
            REMAPPER_OUTPUT_DISPATCH_DEPTH.with(|c| c.set(c.get().saturating_add(1)));
        }
        Self(active)
    }
}

impl Drop for ScopedRemapperDepthGuard {
    fn drop(&mut self) {
        if self.0 {
            REMAPPER_OUTPUT_DISPATCH_DEPTH.with(|c| c.set(c.get().saturating_sub(1)));
        }
    }
}

/// 底层键盘钩子核心调度引擎（支持实机与 100% 离线确定性测试）。
pub struct KeyboardHookEngine {
    paused: AtomicBool,
    fullscreen_suspended: AtomicBool,
    remote_suspended: AtomicBool,
    physical_mod_bits: AtomicU8,
    soft_released_mod_mask: AtomicU8,
    soft_released_tick_ms: AtomicU64,
    last_physical_mod_down_tick_ms: AtomicU64,
    double_tap_mask: AtomicU8,
    native_capture_active: AtomicBool,
    native_capture_system_combos: AtomicBool,
    native_capture_pending_solo_win_vk: AtomicU32,
    native_capture_saw_other_key_during_win: AtomicBool,
    has_native_capture_consumed_vks: AtomicBool,
    native_capture_allow_external_fg_for_test: AtomicBool,
    native_capture_consumed_vks: Mutex<HashMap<u32, u64>>,
    native_capture_callback: ArcSwapOption<NativeCaptureCallback>,
    remote_master: ArcSwapOption<RemoteMasterInterceptor>,
    remapper: ArcSwapOption<RemapperInterceptor>,
    table: Mutex<HotkeyTableState>,
    coherence: Option<Arc<SharedInputCoherence>>,
    arbitrator: Arc<InputArbitrator>,
    health_tracker: Arc<HookHealthTracker>,
}

impl Default for KeyboardHookEngine {
    fn default() -> Self {
        Self::new(None)
    }
}

impl KeyboardHookEngine {
    pub fn new(coherence: Option<Arc<SharedInputCoherence>>) -> Self {
        let arbitrator = Arc::new(InputArbitrator::new(coherence.clone()));
        Self::with_arbitrator(coherence, arbitrator)
    }

    pub fn with_arbitrator(
        coherence: Option<Arc<SharedInputCoherence>>,
        arbitrator: Arc<InputArbitrator>,
    ) -> Self {
        if let Some(ref coh) = coherence {
            arbitrator.attach_coherence(Some(Arc::clone(coh)));
        }
        Self {
            paused: AtomicBool::new(false),
            fullscreen_suspended: AtomicBool::new(false),
            remote_suspended: AtomicBool::new(false),
            physical_mod_bits: AtomicU8::new(0),
            soft_released_mod_mask: AtomicU8::new(0),
            soft_released_tick_ms: AtomicU64::new(0),
            last_physical_mod_down_tick_ms: AtomicU64::new(0),
            double_tap_mask: AtomicU8::new(0),
            native_capture_active: AtomicBool::new(false),
            native_capture_system_combos: AtomicBool::new(false),
            native_capture_pending_solo_win_vk: AtomicU32::new(0),
            native_capture_saw_other_key_during_win: AtomicBool::new(false),
            has_native_capture_consumed_vks: AtomicBool::new(false),
            native_capture_allow_external_fg_for_test: AtomicBool::new(false),
            native_capture_consumed_vks: Mutex::new(HashMap::new()),
            native_capture_callback: ArcSwapOption::empty(),
            remote_master: ArcSwapOption::empty(),
            remapper: ArcSwapOption::empty(),
            table: Mutex::new(HotkeyTableState::default()),
            coherence,
            arbitrator,
            health_tracker: Arc::new(HookHealthTracker::new()),
        }
    }

    #[inline]
    pub fn arbitrator(&self) -> &Arc<InputArbitrator> {
        &self.arbitrator
    }

    #[inline]
    pub fn health_tracker(&self) -> &Arc<HookHealthTracker> {
        &self.health_tracker
    }

    pub fn set_remapper_interceptor(&self, interceptor: Option<RemapperInterceptor>) {
        self.remapper.store(interceptor.map(Arc::new));
    }

    pub fn set_remote_master_interceptor(&self, interceptor: Option<RemoteMasterInterceptor>) {
        self.remote_master.store(interceptor.map(Arc::new));
    }

    pub fn set_native_capture_callback(&self, cb: Option<NativeCaptureCallback>) {
        self.native_capture_callback.store(cb.map(Arc::new));
    }

    pub fn set_native_capture_active(
        &self,
        active: bool,
        allow_system_combos: bool,
        now_tick_ms: u64,
    ) {
        self.native_capture_system_combos
            .store(active && allow_system_combos, Ordering::Release);
        self.native_capture_active.store(active, Ordering::Release);
        if !active || !allow_system_combos {
            self.native_capture_pending_solo_win_vk
                .store(0, Ordering::Release);
            self.native_capture_saw_other_key_during_win
                .store(false, Ordering::Release);
        }
        // 退出录制态时不立即清空 consumed_vks，保留 2000ms TTL 以拦截用户随后松手产生的配对 KEYUP，
        // 彻底杜绝录完 PrintScreen 后前端立刻退出录制态导致松手 KEYUP 唤醒 Win11 截图工具。
        if !active && self.has_native_capture_consumed_vks.load(Ordering::Acquire) {
            let mut map = match self.native_capture_consumed_vks.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            map.retain(|_, ts| {
                now_tick_ms >= *ts
                    && (now_tick_ms - *ts) <= NATIVE_CAPTURE_CONSUMED_KEYUP_TTL_MS
            });
            self.has_native_capture_consumed_vks
                .store(!map.is_empty(), Ordering::Release);
        }
    }

    #[inline]
    pub fn is_native_capture_active(&self) -> bool {
        self.native_capture_active.load(Ordering::Acquire)
    }

    #[inline]
    pub fn is_native_capture_system_combos_active(&self) -> bool {
        self.native_capture_active.load(Ordering::Acquire)
            && self.native_capture_system_combos.load(Ordering::Acquire)
    }

    pub fn set_native_capture_allow_external_fg_for_test(&self, allow: bool) {
        self.native_capture_allow_external_fg_for_test
            .store(allow, Ordering::Release);
    }

    pub fn set_paused(&self, paused: bool) {
        self.paused.store(paused, Ordering::Release);
        self.arbitrator
            .set_context_bit(input_context_bits::PAUSED, paused);
        if paused {
            self.reset_modifier_and_tap_state();
        }
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn set_fullscreen_suspended(&self, suspended: bool) {
        let prev = self.fullscreen_suspended.swap(suspended, Ordering::AcqRel);
        self.arbitrator
            .set_context_bit(input_context_bits::FULLSCREEN, suspended);
        if !prev && suspended {
            self.reset_modifier_and_tap_state();
        }
    }

    pub fn is_fullscreen_suspended(&self) -> bool {
        self.fullscreen_suspended.load(Ordering::Acquire)
    }

    pub fn set_remote_suspended(&self, suspended: bool) {
        let prev = self.remote_suspended.swap(suspended, Ordering::AcqRel);
        self.arbitrator
            .set_context_bit(input_context_bits::REMOTE_SESSION, suspended);
        if !prev && suspended {
            self.reset_modifier_and_tap_state();
        }
    }

    pub fn is_remote_suspended(&self) -> bool {
        self.remote_suspended.load(Ordering::Acquire)
    }

    fn reset_modifier_and_tap_state(&self) {
        self.physical_mod_bits.store(0, Ordering::Release);
        self.soft_released_mod_mask.store(0, Ordering::Release);
        self.soft_released_tick_ms.store(0, Ordering::Release);
        let mut state = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        state.pressed_vks.clear();
        state.pressed_vk_ticks.clear();
        state.double_tap.reset();
    }

    /// 通知钩子引擎：指定修饰键因内部 `SendInput` 临时软弹起，在 1500ms 窗内保持物理真态参与热键判定。
    pub fn notify_modifiers_soft_released(&self, mod_mask: u8, now_tick_ms: u64) {
        let phys_collapsed = collapse_physical_mod_bits(self.physical_mod_bits.load(Ordering::Acquire));
        let valid_mask = mod_mask & phys_collapsed;
        if valid_mask == 0 {
            return;
        }
        self.soft_released_tick_ms.store(now_tick_ms, Ordering::Release);
        self.soft_released_mod_mask.fetch_or(valid_mask, Ordering::AcqRel);
    }

    #[inline]
    pub fn physical_modifier_bits(&self) -> u8 {
        self.physical_mod_bits.load(Ordering::Acquire)
    }

    #[inline]
    pub fn soft_released_modifier_mask(&self) -> u8 {
        self.soft_released_mod_mask.load(Ordering::Acquire)
    }

    /// 注册底层钩子接管的快捷键。
    pub fn register_hook_hotkey(
        &self,
        id: i32,
        def: HotkeyDef,
        name: impl Into<String>,
        callback: HookHotkeyCallback,
        high_priority: bool,
        allow_during_fullscreen: bool,
    ) {
        let mut state = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        state.entries.insert(
            id,
            HookHotkeyEntry {
                id,
                def,
                _name: name.into(),
                callback,
                high_priority,
                allow_during_fullscreen,
            },
        );
        self.rebuild_double_tap_mask_locked(&state);
    }

    pub fn set_hook_hotkey_allow_during_fullscreen(&self, id: i32, allow: bool) {
        let mut state = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(entry) = state.entries.get_mut(&id) {
            entry.allow_during_fullscreen = allow;
        }
    }

    pub fn unregister_hook_hotkey(&self, id: i32) {
        let mut state = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        state.entries.remove(&id);
        self.rebuild_double_tap_mask_locked(&state);
    }

    pub fn clear_hook_hotkeys(&self) {
        let mut state = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        state.entries.clear();
        state.pressed_vks.clear();
        state.pressed_vk_ticks.clear();
        self.double_tap_mask.store(0, Ordering::Release);
    }

    pub fn has_hook_hotkeys(&self) -> bool {
        let state = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        !state.entries.is_empty()
    }

    fn rebuild_double_tap_mask_locked(&self, state: &HotkeyTableState) {
        let mut mask = 0u8;
        for entry in state.entries.values() {
            if entry.def.is_double_tap() {
                let bits = entry.def.modifiers.bits();
                if bits == crate::constants::WIN_MOD_CONTROL {
                    mask |= DOUBLE_TAP_CTRL_MASK;
                } else if bits == crate::constants::WIN_MOD_ALT {
                    mask |= DOUBLE_TAP_ALT_MASK;
                } else if bits == crate::constants::WIN_MOD_SHIFT {
                    mask |= DOUBLE_TAP_SHIFT_MASK;
                }
            }
        }
        self.double_tap_mask.store(mask, Ordering::Release);
    }

    /// 鼠标活动即时熔断双击候选态（热路径 `try_lock` 绝不阻塞低级鼠标钩子线程）。
    pub fn notify_mouse_activity(&self) {
        if let Ok(mut state) = self.table.try_lock() {
            state.double_tap.on_mouse_activity();
        }
    }

    /// 核心分层键盘事件分发管线：
    /// 1. 内部纯合成签名 (`T3KB`/`T3KR`/`T3PQ`/`T3KT`/`T3FG`) 入口立即硬短路放行；
    /// 2. 键鼠映射逻辑输出 (`T3RO`) 不短路、带深度守卫防死循环、严禁重入 Remapper，但完整参与修饰键与热键层；
    /// 3. 物理修饰键 8-bit 跟踪 + `1500ms` 软释放窗 + `150ms` 陈旧自愈；
    /// 4. 钩子热键高优优先匹配（支持左右侧别、全屏放行标记与双击修饰键）。
    pub fn dispatch_event(&self, event: KeyboardHookEvent) -> KeyboardDispatchOutcome {
        self.health_tracker.record_event(event.now_tick_ms);
        let synth_class = classify_keyboard_extra_info(event.extra_info);
        if synth_class == KeyboardSyntheticClass::InternalShortCircuit {
            return KeyboardDispatchOutcome::ShortCircuitedInternal;
        }

        let is_remapper_output = synth_class == KeyboardSyntheticClass::RemapperOutput;
        if is_remapper_output && REMAPPER_OUTPUT_DISPATCH_DEPTH.with(Cell::get) > 0 {
            return KeyboardDispatchOutcome::ReentryGuardedPassThrough;
        }
        let _reentry_guard = ScopedRemapperDepthGuard::enter(is_remapper_output);

        // 保留/未分配虚键（如外部无标签 0xE8 / 0xFC）直接放行，绝不污染物理修饰键或热键匹配
        if is_reserved_or_unassigned_virtual_key(event.vk_code) {
            return KeyboardDispatchOutcome::PassThrough;
        }

        // 0a. 残余配对 KeyUp 零漏拦截（即便录制态已在 KeyDown 后立即结束，2000ms TTL 内仍吞掉松手 KeyUp 防止唤醒 Win11 截图工具）
        if event.is_key_up
            && self.has_native_capture_consumed_vks.load(Ordering::Acquire)
            && !self.native_capture_active.load(Ordering::Acquire)
            && self.consume_native_capture_keyup_if_alive(event.vk_code, event.now_tick_ms)
        {
            return KeyboardDispatchOutcome::ConsumedByNativeCapture;
        }

        // 0b. 原生钩子辅助录键通道（在 paused 期间主动工作，捕获 PrintScreen / Win+V / 系统单功能键）
        if self.native_capture_active.load(Ordering::Acquire)
            && self.try_handle_native_capture(&event)
        {
            return KeyboardDispatchOutcome::ConsumedByNativeCapture;
        }

        // 1. 更新 8-bit 物理修饰键位图（T3RO 逻辑修饰键同步参与状态跟踪）
        let phys_bit = physical_bit_for_vk(event.vk_code);
        if phys_bit != 0 {
            if event.is_key_up {
                self.physical_mod_bits.fetch_and(!phys_bit, Ordering::AcqRel);
                let cleared_group = collapse_physical_mod_bits(phys_bit);
                self.soft_released_mod_mask
                    .fetch_and(!cleared_group, Ordering::AcqRel);
            } else {
                self.physical_mod_bits.fetch_or(phys_bit, Ordering::AcqRel);
                self.last_physical_mod_down_tick_ms
                    .store(event.now_tick_ms, Ordering::Release);
            }
        } else {
            // 非修饰键按下时执行 150ms 陈旧物理修饰键自愈
            let cur_phys = self.physical_mod_bits.load(Ordering::Acquire);
            let stale = compute_stale_physical_mod_bits_to_heal(
                cur_phys,
                event.live_logical_mod_mask,
                self.soft_released_mod_mask.load(Ordering::Acquire),
                event.now_tick_ms,
                self.soft_released_tick_ms.load(Ordering::Acquire),
                self.last_physical_mod_down_tick_ms.load(Ordering::Acquire),
            );
            if stale != 0 {
                self.physical_mod_bits.fetch_and(!stale, Ordering::AcqRel);
            }
        }

        // 1ns InputArbitrator 非远控静默位判定（密码框 Bit 13 / 暂停 / 锁屏 / 休眠 / UI 录键）
        const NON_REMOTE_SILENCE_MASK: u64 = input_context_bits::DEFAULT_KEYBOARD_BYPASS_MASK
            & !input_context_bits::REMOTE_SESSION;
        if self.arbitrator.is_silenced(NON_REMOTE_SILENCE_MASK)
            || self.paused.load(Ordering::Acquire)
        {
            return KeyboardDispatchOutcome::PassThrough;
        }

        // 1b. 远程协助增强钩子管线（必须在 REMOTE_SESSION 让位之前运行：处理右 Ctrl 急救 / 急救热键 / 非全屏隧道）
        if !is_remapper_output {
            let remote_guard = self.remote_master.load();
            if let Some(remote) = remote_guard.as_deref()
                && remote(&event)
            {
                return KeyboardDispatchOutcome::ConsumedByRemoteMaster;
            }
        }

        // 远控会话期间让出本地所有热键/映射/文本扩展器
        if self
            .arbitrator
            .is_silenced(input_context_bits::REMOTE_SESSION)
            || self.remote_suspended.load(Ordering::Acquire)
        {
            return KeyboardDispatchOutcome::PassThrough;
        }

        // 单向零分配推入跨进程输入流（KeyDown=5, KeyUp=6）
        let stream_kind = if event.is_key_up { 6 } else { 5 };
        self.arbitrator.emit_stream_event(
            stream_kind,
            event.vk_code,
            0,
            0,
            0,
            event.now_tick_ms as u32,
        );

        // 2. 键鼠映射拦截层：严格禁止 T3RO 产物重入 Remapper
        if !is_remapper_output {
            let remapper_guard = self.remapper.load();
            if let Some(remapper) = remapper_guard.as_deref()
                && remapper(&event)
            {
                return KeyboardDispatchOutcome::ConsumedByRemapper;
            }
        }

        // 2b. 无锁 RCU 10 槽固定优先级仲裁总线分发
        if let KeyboardSlotDispatchResult::ConsumedBy(slot) =
            self.arbitrator.dispatch_keyboard_slots(&event)
        {
            return KeyboardDispatchOutcome::ConsumedByArbitrator(slot);
        }

        // 3. 合成有效修饰键态（实时逻辑态 | 物理位图 | 1500ms 软释放窗）
        let cur_phys_bits = self.physical_mod_bits.load(Ordering::Acquire);
        let soft_mask = self.soft_released_mod_mask.load(Ordering::Acquire);
        let soft_tick = self.soft_released_tick_ms.load(Ordering::Acquire);
        let soft_within_window = soft_mask != 0
            && soft_tick != 0
            && event.now_tick_ms >= soft_tick
            && (event.now_tick_ms - soft_tick) <= SOFT_RELEASE_WINDOW_MS;
        let effective_mod_mask = resolve_effective_modifier_mask(
            event.live_logical_mod_mask | collapse_physical_mod_bits(cur_phys_bits),
            cur_phys_bits,
            soft_mask,
            soft_within_window,
        );
        let effective_phys_bits = expand_logical_mask_into_phys_bits(cur_phys_bits, effective_mod_mask);
        let fullscreen_suspended = self.fullscreen_suspended.load(Ordering::Acquire);

        // 4. 钩子热键匹配与双击修饰键闭环检测（TIME_CRITICAL 热路径使用 try_lock 严禁阻塞）
        let mut matched: Option<(i32, HookHotkeyCallback)> = None;
        if let Ok(mut state) = self.table.try_lock() {

            // 同步 64B SharedInputCoherence：若 WindowKit 消费了 Alt+* 组合，立即熔断双击状态机
            if let Some(ref coh) = self.coherence
                && coh.poll_alt_combo_changed(&mut state.last_seen_alt_combo_seq)
            {
                state.double_tap.reset();
            }

            // 4a. 双击修饰键检测
            let dt_mask = self.double_tap_mask.load(Ordering::Acquire);
            if dt_mask != 0 {
                let triggered_dt = state.double_tap.on_key_event(
                    event.vk_code,
                    !event.is_key_up,
                    event.is_key_up,
                    event.now_tick_ms as i64,
                    dt_mask,
                    false,
                );
                if triggered_dt != DoubleTapModifier::None {
                    let target_mod = match triggered_dt {
                        DoubleTapModifier::Ctrl => ModKey::CTRL,
                        DoubleTapModifier::Alt => ModKey::ALT,
                        DoubleTapModifier::Shift => ModKey::SHIFT,
                        DoubleTapModifier::None => ModKey::NONE,
                    };
                    let mut best: Option<&HookHotkeyEntry> = None;
                    for entry in state.entries.values() {
                        if !entry.def.is_double_tap() || entry.def.modifiers != target_mod {
                            continue;
                        }
                        if fullscreen_suspended && !entry.allow_during_fullscreen {
                            continue;
                        }
                        if entry.def.has_side_constraint()
                            && !entry.def.matches_physical_mod_bits(effective_phys_bits)
                        {
                            continue;
                        }
                        if best.is_none() || (entry.high_priority && !best.unwrap().high_priority) {
                            best = Some(entry);
                        }
                    }
                    if let Some(entry) = best {
                        matched = Some((entry.id, Arc::clone(&entry.callback)));
                    }
                }
            }

            // 4b. 常规组合键 / 独立功能键匹配（高优优先，防长按连发 + 配对 KeyUp 吞噬）
            if matched.is_none() {
                if event.is_key_up {
                    if state.pressed_vks.remove(&event.vk_code) {
                        state.pressed_vk_ticks.remove(&event.vk_code);
                        return KeyboardDispatchOutcome::ConsumedByHotkey(0);
                    }
                } else {
                    let already_pressed = state.pressed_vks.contains(&event.vk_code);
                    if already_pressed {
                        let pressed_tick = state
                            .pressed_vk_ticks
                            .get(&event.vk_code)
                            .copied()
                            .unwrap_or(0);
                        if should_auto_heal_stale_pressed_hook_vk(
                            true,
                            false,
                            event.is_injected,
                            event.now_tick_ms,
                            pressed_tick,
                        ) {
                            state.pressed_vks.remove(&event.vk_code);
                            state.pressed_vk_ticks.remove(&event.vk_code);
                        } else {
                            return KeyboardDispatchOutcome::ConsumedByHotkey(0);
                        }
                    }

                    let mut best: Option<&HookHotkeyEntry> = None;
                    for entry in state.entries.values() {
                        if entry.def.is_double_tap() || entry.def.virtual_key != event.vk_code {
                            continue;
                        }
                        if fullscreen_suspended && !entry.allow_during_fullscreen {
                            continue;
                        }
                        if !entry.def.matches_physical_mod_bits(effective_phys_bits) {
                            continue;
                        }
                        if best.is_none() || (entry.high_priority && !best.unwrap().high_priority) {
                            best = Some(entry);
                        }
                    }

                    let chosen = best.map(|entry| (entry.id, Arc::clone(&entry.callback)));
                    if let Some((entry_id, cb)) = chosen {
                        state.pressed_vks.insert(event.vk_code);
                        state
                            .pressed_vk_ticks
                            .insert(event.vk_code, event.now_tick_ms);
                        matched = Some((entry_id, cb));
                    }
                }
            }
        }

        if let Some((id, cb)) = matched {
            cb();
            return KeyboardDispatchOutcome::ConsumedByHotkey(id);
        }

        KeyboardDispatchOutcome::PassThrough
    }

    fn consume_native_capture_keyup_if_alive(&self, vk: u32, now_ms: u64) -> bool {
        let Ok(mut map) = self.native_capture_consumed_vks.try_lock() else {
            return false;
        };
        let consumed = map
            .remove(&vk)
            .is_some_and(|ts| now_ms >= ts && (now_ms - ts) <= NATIVE_CAPTURE_CONSUMED_KEYUP_TTL_MS);
        map.retain(|_, ts| now_ms >= *ts && (now_ms - *ts) <= NATIVE_CAPTURE_CONSUMED_KEYUP_TTL_MS);
        self.has_native_capture_consumed_vks
            .store(!map.is_empty(), Ordering::Release);
        consumed
    }

    fn try_handle_native_capture(&self, event: &KeyboardHookEvent) -> bool {
        let is_unit_test_synthetic = event.extra_info == TAG_TEST_SYNTHETIC_CAPTURE
            || self
                .native_capture_allow_external_fg_for_test
                .load(Ordering::Acquire);
        if !is_unit_test_synthetic && !is_foreground_tools3000_process() {
            self.native_capture_pending_solo_win_vk
                .store(0, Ordering::Release);
            self.native_capture_saw_other_key_during_win
                .store(false, Ordering::Release);
            return false;
        }

        let vk = event.vk_code;
        let is_down = !event.is_key_up;
        let is_up = event.is_key_up;
        let allow_system_combos = self.native_capture_system_combos.load(Ordering::Acquire);

        let eff_mods = event.live_logical_mod_mask
            | collapse_physical_mod_bits(self.physical_mod_bits.load(Ordering::Acquire));
        let has_ctrl = (eff_mods & APP_MOD_MASK_CTRL) != 0;
        let has_alt = (eff_mods & APP_MOD_MASK_ALT) != 0;
        let has_shift = (eff_mods & APP_MOD_MASK_SHIFT) != 0;

        let emit_combo = |combo_str: String| {
            if combo_str.is_empty() {
                return;
            }
            let cb_guard = self.native_capture_callback.load();
            if let Some(cb) = cb_guard.as_deref() {
                cb(combo_str);
            }
        };

        // 系统动作快捷键录制模式：支持单按 Win 键与 Win+* 无弹窗直录
        if allow_system_combos && (vk == VK_LWIN || vk == VK_RWIN) {
            if is_down {
                if self
                    .native_capture_pending_solo_win_vk
                    .load(Ordering::Acquire)
                    == 0
                {
                    self.native_capture_pending_solo_win_vk
                        .store(vk, Ordering::Release);
                    self.native_capture_saw_other_key_during_win
                        .store(has_ctrl || has_alt || has_shift, Ordering::Release);
                }
                if let Ok(mut map) = self.native_capture_consumed_vks.try_lock() {
                    map.insert(vk, event.now_tick_ms);
                    self.has_native_capture_consumed_vks
                        .store(true, Ordering::Release);
                }
                return true;
            }
            if is_up {
                let pending_win = self
                    .native_capture_pending_solo_win_vk
                    .swap(0, Ordering::AcqRel);
                let saw_other = self
                    .native_capture_saw_other_key_during_win
                    .swap(false, Ordering::AcqRel);
                let was_consumed = if let Ok(mut map) = self.native_capture_consumed_vks.try_lock() {
                    let removed = map.remove(&vk).is_some();
                    self.has_native_capture_consumed_vks
                        .store(!map.is_empty(), Ordering::Release);
                    removed
                } else {
                    false
                };
                if pending_win != 0 && !saw_other {
                    emit_combo("Win".to_string());
                    return true;
                }
                if was_consumed {
                    return true;
                }
            }
        }

        if allow_system_combos
            && is_down
            && vk != VK_LWIN
            && vk != VK_RWIN
            && self
                .native_capture_pending_solo_win_vk
                .load(Ordering::Acquire)
                != 0
        {
            self.native_capture_saw_other_key_during_win
                .store(true, Ordering::Release);
        }

        if is_up {
            if let Ok(mut map) = self.native_capture_consumed_vks.try_lock() {
                let was_consumed = map.remove(&vk).is_some();
                self.has_native_capture_consumed_vks
                    .store(!map.is_empty(), Ordering::Release);
                return was_consumed;
            }
            return false;
        }

        if is_down && physical_bit_for_vk(vk) == 0 && !matches!(vk, VK_CONTROL | VK_MENU | VK_SHIFT)
            && is_valid_hotkey_main_virtual_key(vk)
        {
            // 录制态长按连击去重：2000ms 内已消费主键直接吞噬 Auto-Repeat
            if self.has_native_capture_consumed_vks.load(Ordering::Acquire)
                && let Ok(mut map) = self.native_capture_consumed_vks.try_lock()
            {
                let already_consumed = map.get(&vk).copied().is_some_and(|ts| {
                    event.now_tick_ms >= ts
                        && (event.now_tick_ms - ts) <= NATIVE_CAPTURE_CONSUMED_KEYUP_TTL_MS
                });
                if !already_consumed {
                    map.remove(&vk);
                    self.has_native_capture_consumed_vks
                        .store(!map.is_empty(), Ordering::Release);
                } else {
                    return true;
                }
            }

            let pending_solo_win = self
                .native_capture_pending_solo_win_vk
                .load(Ordering::Acquire)
                != 0;
            let has_win = (eff_mods & APP_MOD_MASK_WIN) != 0 || pending_solo_win;
            let solo_safe_without_mods = HotkeyDef::new(ModKey::NONE, vk).is_safe(false);

            if should_native_capture_hotkey_down(
                vk,
                has_ctrl,
                has_alt,
                has_shift,
                has_win,
                allow_system_combos,
                solo_safe_without_mods,
            ) {
                let mut mods = ModKey::NONE;
                if has_ctrl {
                    mods |= ModKey::CTRL;
                }
                if has_alt {
                    mods |= ModKey::ALT;
                }
                if has_shift {
                    mods |= ModKey::SHIFT;
                }
                if has_win {
                    mods |= ModKey::WIN;
                }
                let captured = HotkeyDef::new(mods, vk);
                let acceptable = if allow_system_combos {
                    !captured.is_empty()
                } else {
                    !captured.is_empty() && captured.is_safe(true)
                };
                let captured_str = if acceptable {
                    captured.to_display_string()
                } else {
                    String::new()
                };
                if !captured_str.is_empty() {
                    if let Ok(mut map) = self.native_capture_consumed_vks.try_lock() {
                        map.insert(vk, event.now_tick_ms);
                        self.has_native_capture_consumed_vks
                            .store(true, Ordering::Release);
                    }
                    if has_win && !is_unit_test_synthetic && !pending_solo_win {
                        suppress_win_start_menu();
                    }
                    if has_alt && !has_win && !is_unit_test_synthetic {
                        suppress_alt_menu_activation();
                    }
                    emit_combo(captured_str);
                    return true;
                }
            }
        }

        false
    }
}

/// 探测当前前台窗口是否归属 Tools3000 自身进程体系（`Tools3000.exe` / `Tools3000_GpuiHost.exe`）。
fn is_foreground_tools3000_process() -> bool {
    let hwnd: HWND = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return false;
    }
    let mut pid: u32 = 0;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }
    let Ok(proc_h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(proc_h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .is_ok();
    unsafe {
        let _ = CloseHandle(proc_h);
    }
    if !ok || len == 0 {
        return false;
    }
    let path = String::from_utf16_lossy(&buf[..len as usize]);
    is_tools3000_capture_process_name(&path)
}

/// 当逻辑修饰键位存在但物理位未记录（如未观测到初始修饰 KeyDown 的合成场景）时，用左键位补齐无侧别判定。
const fn expand_logical_mask_into_phys_bits(phys_bits: u8, effective_mod_mask: u8) -> u8 {
    let mut out = phys_bits;
    if (effective_mod_mask & APP_MOD_MASK_CTRL) != 0
        && (out & (MOD_SIDE_BIT_LCTRL | MOD_SIDE_BIT_RCTRL)) == 0
    {
        out |= MOD_SIDE_BIT_LCTRL;
    }
    if (effective_mod_mask & APP_MOD_MASK_ALT) != 0
        && (out & (MOD_SIDE_BIT_LALT | MOD_SIDE_BIT_RALT)) == 0
    {
        out |= MOD_SIDE_BIT_LALT;
    }
    if (effective_mod_mask & APP_MOD_MASK_SHIFT) != 0
        && (out & (MOD_SIDE_BIT_LSHIFT | MOD_SIDE_BIT_RSHIFT)) == 0
    {
        out |= MOD_SIDE_BIT_LSHIFT;
    }
    if (effective_mod_mask & APP_MOD_MASK_WIN) != 0
        && (out & (MOD_SIDE_BIT_LWIN | MOD_SIDE_BIT_RWIN)) == 0
    {
        out |= MOD_SIDE_BIT_LWIN;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::VK_F3;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn internal_synthetic_tags_short_circuit_while_t3ro_skips_remapper_and_hits_hotkey() {
        let engine = KeyboardHookEngine::new(None);
        let remapper_hits = Arc::new(AtomicUsize::new(0));
        let hotkey_hits = Arc::new(AtomicUsize::new(0));

        let rh = Arc::clone(&remapper_hits);
        engine.set_remapper_interceptor(Some(Arc::new(move |_ev| {
            rh.fetch_add(1, Ordering::AcqRel);
            false
        })));

        let hh = Arc::clone(&hotkey_hits);
        engine.register_hook_hotkey(
            7,
            HotkeyDef::new(ModKey::NONE, VK_F3),
            "Pin Paste",
            Arc::new(move || {
                hh.fetch_add(1, Ordering::AcqRel);
            }),
            false,
            false,
        );

        // 1. 全部 5 种纯内部合成签名入口硬短路
        for tag in [
            TAG_INTERNAL_KB,
            TAG_INTERNAL_REMAPPER,
            TAG_INTERNAL_PASTE_QUEUE,
            TAG_INTERNAL_TEXT_EXPANDER,
            TAG_INTERNAL_WINDOWKIT_FG,
        ] {
            let outcome = engine.dispatch_event(KeyboardHookEvent {
                vk_code: VK_F3,
                extra_info: tag,
                now_tick_ms: 1000,
                ..Default::default()
            });
            assert_eq!(outcome, KeyboardDispatchOutcome::ShortCircuitedInternal);
        }
        assert_eq!(remapper_hits.load(Ordering::Acquire), 0);
        assert_eq!(hotkey_hits.load(Ordering::Acquire), 0);

        // 2. "T3RO" 键鼠映射逻辑输出：绝不重入 Remapper，但成功命中热键层
        let outcome = engine.dispatch_event(KeyboardHookEvent {
            vk_code: VK_F3,
            is_injected: true,
            extra_info: TAG_REMAPPER_OUTPUT,
            now_tick_ms: 1010,
            ..Default::default()
        });
        assert_eq!(outcome, KeyboardDispatchOutcome::ConsumedByHotkey(7));
        assert_eq!(remapper_hits.load(Ordering::Acquire), 0);
        assert_eq!(hotkey_hits.load(Ordering::Acquire), 1);
    }

    #[test]
    fn physical_modifiers_soft_release_1500ms_and_stale_heal_150ms_invariants() {
        let engine = KeyboardHookEngine::new(None);
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_cb = Arc::clone(&hits);
        engine.register_hook_hotkey(
            11,
            HotkeyDef::from_str_def("Alt+Q").unwrap(),
            "Paste Queue",
            Arc::new(move || {
                hits_cb.fetch_add(1, Ordering::AcqRel);
            }),
            true,
            false,
        );

        // 物理按下 LAlt
        engine.dispatch_event(KeyboardHookEvent {
            vk_code: VK_LMENU,
            now_tick_ms: 1000,
            live_logical_mod_mask: APP_MOD_MASK_ALT,
            ..Default::default()
        });
        assert_eq!(engine.physical_modifier_bits(), MOD_SIDE_BIT_LALT);

        // SendInput 临时软释放 Alt（系统逻辑态归 0，但物理位保持 LAlt）
        engine.notify_modifiers_soft_released(APP_MOD_MASK_ALT, 1020);
        assert_eq!(engine.soft_released_modifier_mask(), APP_MOD_MASK_ALT);

        // 100ms 内 (<150ms 保护窗) 按下 Q：即使逻辑 Alt=0 仍凭软释放+物理位命中 Alt+Q
        let res = engine.dispatch_event(KeyboardHookEvent {
            vk_code: b'Q' as u32,
            now_tick_ms: 1100,
            live_logical_mod_mask: 0,
            ..Default::default()
        });
        assert_eq!(res, KeyboardDispatchOutcome::ConsumedByHotkey(11));
        assert_eq!(hits.load(Ordering::Acquire), 1);

        // 150ms 之后逻辑键仍为 0 时自愈清零陈旧物理位，彻底杜绝粘滞卡键
        let stale = compute_stale_physical_mod_bits_to_heal(
            MOD_SIDE_BIT_LALT,
            0,
            APP_MOD_MASK_ALT,
            1200,
            1020,
            1000,
        );
        assert_eq!(stale, MOD_SIDE_BIT_LALT);

        // 1500ms 软释放窗边界校验
        assert_eq!(
            resolve_effective_modifier_mask(0, MOD_SIDE_BIT_LALT, APP_MOD_MASK_ALT, true),
            APP_MOD_MASK_ALT
        );
        assert_eq!(
            resolve_effective_modifier_mask(0, MOD_SIDE_BIT_LALT, APP_MOD_MASK_ALT, false),
            0
        );
    }

    #[test]
    fn double_tap_ctrl_and_coherence_alt_combo_seq_abort_work() {
        let coh = Arc::new(SharedInputCoherence::new());
        let mut block = crate::coherence::SharedInputCoherenceBlock::new_initialized();
        unsafe {
            coh.bind_external_block_for_testing(&mut block as *mut _);
        }

        let engine = KeyboardHookEngine::new(Some(Arc::clone(&coh)));
        let alt_hits = Arc::new(AtomicUsize::new(0));
        let alt_hits_cb = Arc::clone(&alt_hits);
        engine.register_hook_hotkey(
            22,
            HotkeyDef::from_str_def("Double+Alt").unwrap(),
            "Spotlight",
            Arc::new(move || {
                alt_hits_cb.fetch_add(1, Ordering::AcqRel);
            }),
            false,
            false,
        );

        // 第 1 击 Alt Down -> Up
        engine.dispatch_event(KeyboardHookEvent {
            vk_code: VK_LMENU,
            now_tick_ms: 1000,
            ..Default::default()
        });
        engine.dispatch_event(KeyboardHookEvent {
            vk_code: VK_LMENU,
            is_key_up: true,
            now_tick_ms: 1050,
            ..Default::default()
        });
        // WindowKit 消费了 Alt+Tab，递增 alt_combo_seq -> 同步熔断第 2 击
        coh.notify_alt_combo_consumed();
        let res = engine.dispatch_event(KeyboardHookEvent {
            vk_code: VK_LMENU,
            now_tick_ms: 1150,
            ..Default::default()
        });
        assert_eq!(res, KeyboardDispatchOutcome::PassThrough);
        assert_eq!(alt_hits.load(Ordering::Acquire), 0);

        // 干净的新一轮 Double+Alt 正常触发
        engine.dispatch_event(KeyboardHookEvent {
            vk_code: VK_LMENU,
            is_key_up: true,
            now_tick_ms: 1180,
            ..Default::default()
        });
        let res2 = engine.dispatch_event(KeyboardHookEvent {
            vk_code: VK_LMENU,
            now_tick_ms: 1260,
            ..Default::default()
        });
        assert_eq!(res2, KeyboardDispatchOutcome::ConsumedByHotkey(22));
        assert_eq!(alt_hits.load(Ordering::Acquire), 1);

        unsafe {
            coh.bind_external_block_for_testing(std::ptr::null_mut());
        }
    }

    #[test]
    fn hotkey_pause_aggregator_tracks_multi_caller_refcount_cleanly() {
        let agg = HotkeyPauseAggregator::new();
        // 1. 设置页开启录制静音（含 nativeCapture + pauseMouseHooks）
        let (st1, cnt1) = agg.update_source(
            "settings",
            HotkeyPauseState {
                paused: true,
                native_capture: true,
                allow_system_combos: false,
                pause_mouse_hooks: true,
            },
        );
        assert_eq!(cnt1, 1);
        assert!(st1.paused && st1.native_capture && !st1.allow_system_combos && st1.pause_mouse_hooks);

        // 2. P3 绑定弹窗同时请求暂停
        let (st2, cnt2) = agg.update_source(
            "capture_binding_popup",
            HotkeyPauseState {
                paused: true,
                native_capture: false,
                allow_system_combos: false,
                pause_mouse_hooks: true,
            },
        );
        assert_eq!(cnt2, 2);
        assert!(st2.paused && st2.native_capture && st2.pause_mouse_hooks);

        // 3. 绑定弹窗先释放暂停 -> 设置页仍在录制，绝不早解全局静音锁
        let (st3, cnt3) = agg.update_source(
            "capture_binding_popup",
            HotkeyPauseState::default(),
        );
        assert_eq!(cnt3, 1);
        assert!(st3.paused && st3.native_capture && st3.pause_mouse_hooks);

        // 4. 设置页退出录制 -> 全部归零解锁
        let (st4, cnt4) = agg.update_source("settings", HotkeyPauseState::default());
        assert_eq!(cnt4, 0);
        assert_eq!(st4, HotkeyPauseState::default());
    }

    #[test]
    fn native_capture_intercepts_printscreen_2000ms_keyup_and_win_v() {
        use crate::constants::VK_SNAPSHOT;
        let engine = KeyboardHookEngine::new(None);
        engine.set_native_capture_allow_external_fg_for_test(true);

        let captured = Arc::new(Mutex::new(Vec::<String>::new()));
        let cap_cb = Arc::clone(&captured);
        engine.set_native_capture_callback(Some(Arc::new(move |combo| {
            cap_cb.lock().unwrap().push(combo);
        })));

        // 1. 启用暂停 + 原生录键通道，按下 PrintScreen
        engine.set_paused(true);
        engine.set_native_capture_active(true, false, 1000);
        let d1 = engine.dispatch_event(KeyboardHookEvent {
            vk_code: VK_SNAPSHOT,
            extra_info: TAG_TEST_SYNTHETIC_CAPTURE,
            now_tick_ms: 1000,
            ..Default::default()
        });
        assert_eq!(d1, KeyboardDispatchOutcome::ConsumedByNativeCapture);
        assert_eq!(*captured.lock().unwrap(), vec!["PrintScreen".to_string()]);

        // 2. 前端收到事件后立即退出录制态，但 2000ms TTL 内的配对 KEYUP 仍必须被吞掉防唤 Win11 截图工具
        engine.set_native_capture_active(false, false, 1050);
        engine.set_paused(false);
        let u1 = engine.dispatch_event(KeyboardHookEvent {
            vk_code: VK_SNAPSHOT,
            is_key_up: true,
            extra_info: TAG_TEST_SYNTHETIC_CAPTURE,
            now_tick_ms: 1500,
            ..Default::default()
        });
        assert_eq!(u1, KeyboardDispatchOutcome::ConsumedByNativeCapture);

        // 3. 再次开启原生录键通道，捕获 Win+V 仅发射一次
        captured.lock().unwrap().clear();
        engine.set_paused(true);
        engine.set_native_capture_active(true, false, 2000);
        let d2 = engine.dispatch_event(KeyboardHookEvent {
            vk_code: b'V' as u32,
            live_logical_mod_mask: APP_MOD_MASK_WIN,
            extra_info: TAG_TEST_SYNTHETIC_CAPTURE,
            now_tick_ms: 2010,
            ..Default::default()
        });
        assert_eq!(d2, KeyboardDispatchOutcome::ConsumedByNativeCapture);
        // Auto-Repeat 期间不重复发射
        let d2_rep = engine.dispatch_event(KeyboardHookEvent {
            vk_code: b'V' as u32,
            live_logical_mod_mask: APP_MOD_MASK_WIN,
            extra_info: TAG_TEST_SYNTHETIC_CAPTURE,
            now_tick_ms: 2060,
            ..Default::default()
        });
        assert_eq!(d2_rep, KeyboardDispatchOutcome::ConsumedByNativeCapture);
        assert_eq!(*captured.lock().unwrap(), vec!["Win+V".to_string()]);
    }

    #[test]
    fn hook_health_tracker_enforces_5s_cooldown_and_reinstall_preserves_hotkeys() {
        let engine = KeyboardHookEngine::new(None);
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_cb = Arc::clone(&hits);
        engine.register_hook_hotkey(
            42,
            HotkeyDef::from_str_def("Ctrl+Alt+F9").unwrap(),
            "TestHealthHk",
            Arc::new(move || {
                hits_cb.fetch_add(1, Ordering::AcqRel);
            }),
            true,
            false,
        );

        let tracker = engine.health_tracker();
        tracker.record_install(1000);
        tracker.record_event(1000);

        // 1. 3000ms 内处于健康态，不触发重装
        let (st1, ok1) = tracker.ensure_healthy_on_external_trigger_with(
            true,
            3500,
            DEFAULT_EXTERNAL_STALE_THRESHOLD_MS,
            || true,
        );
        assert_eq!(st1, HookHealthStatus::Healthy);
        assert!(ok1);
        assert_eq!(tracker.reinstall_count(), 0);

        // 2. 超过 3000ms 判定为 StaleOnExternalKeyTrigger，触发无损重装
        let (st2, ok2) = tracker.ensure_healthy_on_external_trigger_with(
            true,
            5000,
            DEFAULT_EXTERNAL_STALE_THRESHOLD_MS,
            || true,
        );
        assert_eq!(st2, HookHealthStatus::StaleOnExternalKeyTrigger);
        assert!(ok2);
        assert_eq!(tracker.reinstall_count(), 1);

        // 3. 5 秒冷却期内再次探测不重复重装
        let (_, ok3) = tracker.ensure_healthy_on_external_trigger_with(
            true,
            7000,
            DEFAULT_EXTERNAL_STALE_THRESHOLD_MS,
            || true,
        );
        assert!(!ok3);
        assert_eq!(tracker.reinstall_count(), 1);

        // 4. 冷却期满 (5000ms+) 允许再次自愈重装，且 KeyboardHookEngine 内热键表完整保留
        let (_, ok4) = tracker.ensure_healthy_on_external_trigger_with(
            true,
            10_500,
            DEFAULT_EXTERNAL_STALE_THRESHOLD_MS,
            || true,
        );
        assert!(ok4);
        assert_eq!(tracker.reinstall_count(), 2);
        assert!(engine.has_hook_hotkeys());
    }

    #[test]
    fn dispatch_event_remains_non_blocking_under_table_contention_and_lock_free_interceptors() {
        let engine = Arc::new(KeyboardHookEngine::new(None));
        let remote_hits = Arc::new(AtomicUsize::new(0));
        let remapper_hits = Arc::new(AtomicUsize::new(0));

        let rh = Arc::clone(&remote_hits);
        engine.set_remote_master_interceptor(Some(Arc::new(move |ev| {
            if ev.vk_code == b'R' as u32 {
                rh.fetch_add(1, Ordering::Relaxed);
                return true;
            }
            false
        })));

        let rmh = Arc::clone(&remapper_hits);
        engine.set_remapper_interceptor(Some(Arc::new(move |ev| {
            if ev.vk_code == b'M' as u32 {
                rmh.fetch_add(1, Ordering::Relaxed);
                return true;
            }
            false
        })));

        // 模拟普通优先级线程持有 hotkey table 锁期间，TIME_CRITICAL 热路径绝不阻塞，
        // remote_master / remapper 无锁照常工作，普通按键即时 PassThrough
        let _held_table_guard = engine.table.lock().unwrap();
        let res_remote = engine.dispatch_event(KeyboardHookEvent {
            vk_code: b'R' as u32,
            now_tick_ms: 100,
            ..Default::default()
        });
        assert_eq!(res_remote, KeyboardDispatchOutcome::ConsumedByRemoteMaster);

        let res_remap = engine.dispatch_event(KeyboardHookEvent {
            vk_code: b'M' as u32,
            now_tick_ms: 110,
            ..Default::default()
        });
        assert_eq!(res_remap, KeyboardDispatchOutcome::ConsumedByRemapper);

        let res_pass = engine.dispatch_event(KeyboardHookEvent {
            vk_code: b'X' as u32,
            now_tick_ms: 120,
            ..Default::default()
        });
        assert_eq!(res_pass, KeyboardDispatchOutcome::PassThrough);
        assert_eq!(remote_hits.load(Ordering::Relaxed), 1);
        assert_eq!(remapper_hits.load(Ordering::Relaxed), 1);
    }
}
