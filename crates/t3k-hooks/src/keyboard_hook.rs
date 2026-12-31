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
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY,
};

use crate::arbitrator::{
    InputArbitrator, KeyboardSlotDispatchResult, KeyboardSlotKind, input_context_bits,
};
use crate::coherence::SharedInputCoherence;
use crate::constants::{
    APP_MOD_MASK_ALL, APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN,
    CONSUMED_CONTEXT_VK_TTL_MS, CONSUMED_TEXT_EXPANDER_VK_TTL_MS,
    DEFAULT_EXTERNAL_STALE_THRESHOLD_MS, HOOK_DOWNSTREAM_SLOW_DEBUG_MS, HOOK_SLOW_CALLBACK_WARN_MS,
    MOD_SIDE_BIT_LALT, MOD_SIDE_BIT_LCTRL, MOD_SIDE_BIT_LSHIFT, MOD_SIDE_BIT_LWIN,
    MOD_SIDE_BIT_RALT, MOD_SIDE_BIT_RCTRL, MOD_SIDE_BIT_RSHIFT, MOD_SIDE_BIT_RWIN,
    PHYSICAL_MOD_STALE_HEAL_MS, SOFT_RELEASE_WINDOW_MS, STALE_INJECTED_HOOK_VK_HEAL_MS,
    TAG_INTERNAL_KB, TAG_INTERNAL_PASTE_QUEUE, TAG_INTERNAL_REMAPPER, TAG_INTERNAL_TEXT_EXPANDER,
    TAG_INTERNAL_WINDOWKIT_FG, TAG_REMAPPER_OUTPUT, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT,
    VK_LWIN, VK_MENU, VK_NONAME, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
    VK_START_MENU_MASK,
};
use crate::policy::{HotkeyDef, ModKey, is_reserved_or_unassigned_virtual_key};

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
    /// 被键鼠映射器拦截消费。
    ConsumedByRemapper,
    /// 被无锁输入仲裁器固定优先级槽位拦截消费。
    ConsumedByArbitrator(KeyboardSlotKind),
    /// 被底层钩子热键命中消费（携带热键 ID）。
    ConsumedByHotkey(i32),
}

pub type HookHotkeyCallback = Arc<dyn Fn() + Send + Sync + 'static>;
pub type RemapperInterceptor = Arc<dyn Fn(&KeyboardHookEvent) -> bool + Send + Sync + 'static>;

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
    remapper: Mutex<Option<RemapperInterceptor>>,
    table: Mutex<HotkeyTableState>,
    coherence: Option<Arc<SharedInputCoherence>>,
    arbitrator: Arc<InputArbitrator>,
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
            remapper: Mutex::new(None),
            table: Mutex::new(HotkeyTableState::default()),
            coherence,
            arbitrator,
        }
    }

    #[inline]
    pub fn arbitrator(&self) -> &Arc<InputArbitrator> {
        &self.arbitrator
    }

    pub fn set_remapper_interceptor(&self, interceptor: Option<RemapperInterceptor>) {
        let mut slot = match self.remapper.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *slot = interceptor;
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

    /// 鼠标活动即时熔断双击候选态。
    pub fn notify_mouse_activity(&self) {
        let mut state = match self.table.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        state.double_tap.on_mouse_activity();
    }

    /// 核心分层键盘事件分发管线：
    /// 1. 内部纯合成签名 (`T3KB`/`T3KR`/`T3PQ`/`T3KT`/`T3FG`) 入口立即硬短路放行；
    /// 2. 键鼠映射逻辑输出 (`T3RO`) 不短路、带深度守卫防死循环、严禁重入 Remapper，但完整参与修饰键与热键层；
    /// 3. 物理修饰键 8-bit 跟踪 + `1500ms` 软释放窗 + `150ms` 陈旧自愈；
    /// 4. 钩子热键高优优先匹配（支持左右侧别、全屏放行标记与双击修饰键）。
    pub fn dispatch_event(&self, event: KeyboardHookEvent) -> KeyboardDispatchOutcome {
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

        // 1ns InputArbitrator 原子位运算静默判定（密码框 Bit 13 / 暂停 / 远控 / 锁屏 / 休眠 / UI 录键）
        if self
            .arbitrator
            .is_silenced(input_context_bits::DEFAULT_KEYBOARD_BYPASS_MASK)
            || self.paused.load(Ordering::Acquire)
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
            let remapper_opt = self.remapper.lock().ok().and_then(|g| g.clone());
            if let Some(remapper) = remapper_opt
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

        // 4. 钩子热键匹配与双击修饰键闭环检测
        let mut matched: Option<(i32, HookHotkeyCallback)> = None;
        {
            let mut state = match self.table.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };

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
}
