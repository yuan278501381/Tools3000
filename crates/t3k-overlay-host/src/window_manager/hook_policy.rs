// ─────────────────────────────────────────────────────────────────────────────
// window_manager/hook_policy.rs — 纯函数化热键/修饰键/Alt+Tab 黏滞锁裁决核心
//
// 严格遵守 Rule-R8：零 SetWindowsHookExW(WH_KEYBOARD_LL | WH_MOUSE_LL) 安装，
// 仅保留纯函数与无锁诊断环形缓冲，供 P1 协同状态校验与 16 项回归单元测试使用。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::Path;
use t3k_isolation::RuntimeNamespace;
use t3k_system::resolve_app_data_directory;
use t3k_window_manager::core::config::WindowKitConfig;

pub fn load_config_for_one_shot_capture(
    explicit_config: Option<&Path>,
    out_path: &Path,
) -> WindowKitConfig {
    if let Some(p) = explicit_config
        && let Ok(cfg) = WindowKitConfig::load_from_file(p)
    {
        return cfg;
    }
    if let Some(parent) = out_path.parent() {
        for name in ["window_kit_runtime.json", "window_kit_config.json"] {
            let candidate = parent.join(name);
            if candidate.is_file()
                && let Ok(cfg) = WindowKitConfig::load_from_file(&candidate)
            {
                return cfg;
            }
        }
    }
    let ns = RuntimeNamespace::from_env();
    let data_dir = resolve_app_data_directory(&ns).path;
    for name in ["window_kit_runtime.json", "window_kit_config.json"] {
        let candidate = data_dir.join(name);
        if candidate.is_file()
            && let Ok(cfg) = WindowKitConfig::load_from_file(&candidate)
        {
            return cfg;
        }
    }
    WindowKitConfig::default()
}

#[cfg(test)]
mod test_policy {
    pub use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
    pub use t3k_window_manager::core::constants::{
        NATIVE_ALT_TAB_STALE_HEAL_MS, SYNTHETIC_FG_UNLOCK_EXTRA_TAG,
    };
    pub use t3k_window_manager::core::win_utils::is_windows_native_task_switcher_window;
    pub use t3k_window_manager::features::snap_zones::snap_wheel_step_from_delta;
    pub use windows::Win32::UI::Input::KeyboardAndMouse::{
        VK_BACK, VK_CONTROL, VK_DOWN, VK_ESCAPE, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN,
        VK_MENU, VK_NUMPAD1, VK_NUMPAD9, VK_OEM_2, VK_OEM_3, VK_RCONTROL, VK_RETURN, VK_RMENU,
        VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
    };
    pub use windows::Win32::UI::WindowsAndMessaging::{
        LLKHF_ALTDOWN, LLKHF_EXTENDED, LLKHF_INJECTED, WM_KEYDOWN, WM_KEYUP, WM_MOUSEWHEEL,
        WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

pub const SAME_APP_MOD_ALT: u32 = 1 << 0;
pub const SAME_APP_MOD_CTRL: u32 = 1 << 1;
pub const SAME_APP_MOD_SHIFT: u32 = 1 << 2;
pub const SAME_APP_MOD_WIN: u32 = 1 << 3;

pub const PHYS_MOD_LALT: u32 = 1 << 0;
pub const PHYS_MOD_RALT: u32 = 1 << 1;
pub const PHYS_MOD_LCTRL: u32 = 1 << 2;
pub const PHYS_MOD_RCTRL: u32 = 1 << 3;
pub const PHYS_MOD_LSHIFT: u32 = 1 << 4;
pub const PHYS_MOD_RSHIFT: u32 = 1 << 5;
pub const PHYS_MOD_LWIN: u32 = 1 << 6;
pub const PHYS_MOD_RWIN: u32 = 1 << 7;
pub const PHYS_MOD_ALTGR_LCTRL: u32 = 1 << 8;
pub const ALTGR_FAKE_LCTRL_SCAN: u32 = 0x21D;
pub const ALTGR_PAIR_WINDOW_MS: u32 = 15;
pub const PHYS_MOD_STALE_HEAL_MS: u32 = 60;
pub const PHYS_ALT_ACTIVE_SESSION_HEAL_MS: u32 = 250;

const HOOK_DIAG_RING_LEN: usize = 32;
static HOOK_DIAG_RING: [AtomicU64; HOOK_DIAG_RING_LEN] =
    [const { AtomicU64::new(0) }; HOOK_DIAG_RING_LEN];
static HOOK_DIAG_SEQ: AtomicU32 = AtomicU32::new(0);
static HOOK_KBD_INSTALLED: AtomicBool = AtomicBool::new(false);

#[inline]
pub fn is_own_synthetic_unlock_event(is_injected: bool, extra_info: usize) -> bool {
    is_injected && extra_info == SYNTHETIC_FG_UNLOCK_EXTRA_TAG
}

#[inline]
pub fn should_send_alt_menu_suppress_mask(
    was_active: bool,
    phys_alt_held: bool,
    fg_class: &str,
) -> bool {
    !was_active
        && phys_alt_held
        && !is_windows_native_task_switcher_window(fg_class, None)
}

#[inline]
pub fn should_send_alt_up_fallback_mask(
    already_masked: bool,
    mouse_alt_combo_pending: bool,
    trigger_alt_release: bool,
) -> bool {
    !already_masked && (mouse_alt_combo_pending || trigger_alt_release)
}

#[inline]
fn is_hook_diag_watched_vk(vk: u16) -> bool {
    vk == VK_TAB.0
        || vk == VK_OEM_3.0
        || vk == VK_LMENU.0
        || vk == VK_RMENU.0
        || vk == VK_MENU.0
        || vk == VK_LCONTROL.0
        || vk == VK_RCONTROL.0
        || vk == VK_CONTROL.0
        || vk == VK_LWIN.0
        || vk == VK_RWIN.0
}

#[inline]
#[allow(clippy::too_many_arguments)]
fn pack_hook_diag_entry(
    vk: u16,
    msg: u32,
    kb_flags: u32,
    phys_mods: u32,
    async_bits: u8,
    state_bits: u8,
    decision_code: u8,
    time_ms: u32,
) -> u64 {
    let msg_code: u64 = match msg {
        WM_KEYDOWN => 0,
        WM_SYSKEYDOWN => 1,
        WM_KEYUP => 2,
        WM_SYSKEYUP => 3,
        _ => 4,
    };
    let flags_compact: u64 = ((kb_flags & 0x01) as u64)
        | (((kb_flags >> 4) & 0x01) as u64) << 1
        | (((kb_flags >> 5) & 0x01) as u64) << 2
        | (((kb_flags >> 7) & 0x01) as u64) << 3;
    ((vk as u64) & 0xFF)
        | ((msg_code & 0x7) << 8)
        | ((flags_compact & 0xF) << 11)
        | (((phys_mods as u64) & 0x1FF) << 15)
        | (((async_bits as u64) & 0x3F) << 24)
        | (((state_bits as u64) & 0xF) << 30)
        | (((decision_code as u64) & 0xF) << 34)
        | (((time_ms as u64) & 0xFFFF) << 38)
        | (1u64 << 63)
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn record_hook_diag(
    vk: u16,
    msg: u32,
    kb_flags: u32,
    phys_mods: u32,
    async_lalt: bool,
    async_ralt: bool,
    async_lctrl: bool,
    async_rctrl: bool,
    async_shift: bool,
    async_win: bool,
    muted: bool,
    qs_open: bool,
    qs_alt_session: bool,
    qs_enabled: bool,
    decision_code: u8,
    time_ms: u32,
) {
    if !is_hook_diag_watched_vk(vk) {
        return;
    }
    let async_bits: u8 = (if async_lalt { 1 << 0 } else { 0 })
        | (if async_ralt { 1 << 1 } else { 0 })
        | (if async_lctrl { 1 << 2 } else { 0 })
        | (if async_rctrl { 1 << 3 } else { 0 })
        | (if async_shift { 1 << 4 } else { 0 })
        | (if async_win { 1 << 5 } else { 0 });
    let state_bits: u8 = (if muted { 1 << 0 } else { 0 })
        | (if qs_open { 1 << 1 } else { 0 })
        | (if qs_alt_session { 1 << 2 } else { 0 })
        | (if qs_enabled { 1 << 3 } else { 0 });
    let packed = pack_hook_diag_entry(
        vk,
        msg,
        kb_flags,
        phys_mods,
        async_bits,
        state_bits,
        decision_code,
        time_ms,
    );
    let idx = (HOOK_DIAG_SEQ.fetch_add(1, Ordering::Relaxed) as usize) % HOOK_DIAG_RING_LEN;
    HOOK_DIAG_RING[idx].store(packed, Ordering::Release);
}

pub fn format_recent_hook_diag(max_items: usize) -> String {
    let count = max_items.clamp(1, HOOK_DIAG_RING_LEN);
    let head = HOOK_DIAG_SEQ.load(Ordering::Acquire);
    let avail = (head as usize).min(count);
    let mut parts = Vec::with_capacity(avail);
    let start = head.wrapping_sub(avail as u32);
    for i in 0..avail {
        let slot = (start.wrapping_add(i as u32) as usize) % HOOK_DIAG_RING_LEN;
        let v = HOOK_DIAG_RING[slot].load(Ordering::Acquire);
        if (v >> 63) == 0 {
            continue;
        }
        let vk = (v & 0xFF) as u16;
        let msg_code = ((v >> 8) & 0x7) as u8;
        let flags = ((v >> 11) & 0xF) as u8;
        let phys = ((v >> 15) & 0x1FF) as u32;
        let async_b = ((v >> 24) & 0x3F) as u8;
        let state_b = ((v >> 30) & 0xF) as u8;
        let dec = ((v >> 34) & 0xF) as u8;
        let t16 = ((v >> 38) & 0xFFFF) as u32;
        let msg_tag = match msg_code {
            0 => "KD",
            1 => "SKD",
            2 => "KU",
            3 => "SKU",
            _ => "?",
        };
        let dec_tag = match dec {
            0 => "PASS",
            1 => "SWAL",
            2 => "STEP",
            3 => "QSK",
            4 => "PAIR_UP",
            5 => "ALT_REL",
            6 => "MUTED",
            7 => "NAT_TAB",
            _ => "?",
        };
        parts.push(format!(
            "@{:05} vk=0x{:02x}/{} fl=0x{:x} pm=0x{:03x} am=0x{:02x} st=0x{:x} -> {}",
            t16, vk, msg_tag, flags, phys, async_b, state_b, dec_tag
        ));
    }
    format!(
        "kbd_inst={} seq={} [{}]",
        HOOK_KBD_INSTALLED.load(Ordering::Acquire),
        head,
        parts.join("; ")
    )
}

pub fn parse_same_app_hotkey(raw: &str) -> Option<(u16, u32)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut mods: u32 = 0;
    let mut key_vk: Option<u16> = None;

    let mut parts: Vec<&str> = Vec::new();
    let mut normalized = trimmed;
    let trailing_plus = normalized.ends_with("++");
    if trailing_plus {
        normalized = &normalized[..normalized.len() - 2];
    }
    for tok in normalized.split('+') {
        let t = tok.trim();
        if !t.is_empty() {
            parts.push(t);
        }
    }
    if trailing_plus {
        parts.push("plus");
    }

    for tok in parts {
        let low = tok.to_ascii_lowercase();
        match low.as_str() {
            "ctrl" | "control" => mods |= SAME_APP_MOD_CTRL,
            "alt" | "menu" => mods |= SAME_APP_MOD_ALT,
            "shift" => mods |= SAME_APP_MOD_SHIFT,
            "win" | "lwin" | "rwin" | "super" | "meta" | "platform" => mods |= SAME_APP_MOD_WIN,
            "`" | "~" | "grave" | "backquote" | "tilde" | "oem_3" | "oem3" => {
                key_vk = Some(VK_OEM_3.0)
            }
            "tab" => key_vk = Some(VK_TAB.0),
            "space" => key_vk = Some(VK_SPACE.0),
            "esc" | "escape" => key_vk = Some(VK_ESCAPE.0),
            "enter" | "return" => key_vk = Some(VK_RETURN.0),
            "backspace" | "back" => key_vk = Some(VK_BACK.0),
            "delete" | "del" => key_vk = Some(0x2E),
            "insert" | "ins" => key_vk = Some(0x2D),
            "home" => key_vk = Some(0x24),
            "end" => key_vk = Some(0x23),
            "pageup" | "pgup" => key_vk = Some(0x21),
            "pagedown" | "pgdn" => key_vk = Some(0x22),
            "up" => key_vk = Some(VK_UP.0),
            "down" => key_vk = Some(VK_DOWN.0),
            "left" => key_vk = Some(0x25),
            "right" => key_vk = Some(0x27),
            "-" | "minus" | "oem_minus" => key_vk = Some(0xBD),
            "=" | "equal" | "plus" | "oem_plus" => key_vk = Some(0xBB),
            "[" | "bracketleft" | "oem_4" => key_vk = Some(0xDB),
            "]" | "bracketright" | "oem_6" => key_vk = Some(0xDD),
            "\\" | "backslash" | "oem_5" => key_vk = Some(0xDC),
            ";" | "semicolon" | "oem_1" => key_vk = Some(0xBA),
            "'" | "quote" | "oem_7" => key_vk = Some(0xDE),
            "," | "comma" | "oem_comma" => key_vk = Some(0xBC),
            "." | "period" | "oem_period" => key_vk = Some(0xBE),
            "/" | "slash" | "oem_2" => key_vk = Some(VK_OEM_2.0),
            other => {
                if let Some(num_str) = other.strip_prefix('f')
                    && let Ok(n) = num_str.parse::<u16>()
                        && (1..=24).contains(&n) {
                            key_vk = Some(0x70 + (n - 1));
                            continue;
                        }
                let mut chars = other.chars();
                if let (Some(ch), None) = (chars.next(), chars.next()) {
                    if ch.is_ascii_alphabetic() {
                        key_vk = Some(ch.to_ascii_uppercase() as u16);
                    } else if ch.is_ascii_digit() {
                        key_vk = Some(ch as u16);
                    } else {
                        return None;
                    }
                } else {
                    return None;
                }
            }
        }
    }

    let vk = key_vk?;
    let is_fn_key = (0x70..=0x87).contains(&vk);
    if mods == 0 && !is_fn_key {
        return None;
    }
    Some((vk, mods))
}

#[inline]
pub fn matches_same_app_hotkey(
    vk: u16,
    mods: EffectiveMods,
    target_vk: u16,
    target_mods: u32,
) -> Option<bool> {
    if target_vk == 0 || vk != target_vk {
        return None;
    }
    let req_alt = (target_mods & SAME_APP_MOD_ALT) != 0;
    let req_ctrl = (target_mods & SAME_APP_MOD_CTRL) != 0;
    let req_shift = (target_mods & SAME_APP_MOD_SHIFT) != 0;
    let req_win = (target_mods & SAME_APP_MOD_WIN) != 0;
    if mods.alt != req_alt || mods.ctrl != req_ctrl || mods.win != req_win {
        return None;
    }
    if req_shift {
        if mods.shift { Some(false) } else { None }
    } else {
        Some(mods.shift)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectiveMods {
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    pub win: bool,
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn update_phys_mods_state(
    mut mods: u32,
    mut last_lctrl_time: u32,
    mut last_lctrl_scan: u32,
    vk: u16,
    scan_code: u32,
    flags: u32,
    time: u32,
    is_down: bool,
    is_up: bool,
) -> (u32, u32, u32) {
    if (flags & LLKHF_INJECTED.0) != 0 {
        return (mods, last_lctrl_time, last_lctrl_scan);
    }
    let extended = (flags & LLKHF_EXTENDED.0) != 0;

    if is_down {
        match vk {
            x if x == VK_LMENU.0 => mods |= PHYS_MOD_LALT,
            x if x == VK_RMENU.0 => {
                mods |= PHYS_MOD_RALT;
                if (mods & PHYS_MOD_LCTRL) != 0
                    && (last_lctrl_scan == ALTGR_FAKE_LCTRL_SCAN
                        || time.wrapping_sub(last_lctrl_time) <= ALTGR_PAIR_WINDOW_MS)
                {
                    mods |= PHYS_MOD_ALTGR_LCTRL;
                }
            }
            x if x == VK_MENU.0 => {
                if extended {
                    mods |= PHYS_MOD_RALT;
                } else {
                    mods |= PHYS_MOD_LALT;
                }
            }
            x if x == VK_LCONTROL.0 => {
                mods |= PHYS_MOD_LCTRL;
                last_lctrl_time = time;
                last_lctrl_scan = scan_code;
                if scan_code == ALTGR_FAKE_LCTRL_SCAN {
                    mods |= PHYS_MOD_ALTGR_LCTRL;
                } else {
                    mods &= !PHYS_MOD_ALTGR_LCTRL;
                }
            }
            x if x == VK_RCONTROL.0 => mods |= PHYS_MOD_RCTRL,
            x if x == VK_CONTROL.0 => {
                if extended {
                    mods |= PHYS_MOD_RCTRL;
                } else {
                    mods |= PHYS_MOD_LCTRL;
                }
            }
            x if x == VK_LSHIFT.0 => mods |= PHYS_MOD_LSHIFT,
            x if x == VK_RSHIFT.0 => mods |= PHYS_MOD_RSHIFT,
            x if x == VK_SHIFT.0 => mods |= PHYS_MOD_LSHIFT,
            x if x == VK_LWIN.0 => mods |= PHYS_MOD_LWIN,
            x if x == VK_RWIN.0 => mods |= PHYS_MOD_RWIN,
            _ => {}
        }
    } else if is_up {
        match vk {
            x if x == VK_LMENU.0 => mods &= !PHYS_MOD_LALT,
            x if x == VK_RMENU.0 => {
                mods &= !PHYS_MOD_RALT;
                if (mods & PHYS_MOD_ALTGR_LCTRL) != 0 {
                    mods &= !(PHYS_MOD_ALTGR_LCTRL | PHYS_MOD_LCTRL);
                }
            }
            x if x == VK_MENU.0 => mods &= !(PHYS_MOD_LALT | PHYS_MOD_RALT),
            x if x == VK_LCONTROL.0 => mods &= !(PHYS_MOD_LCTRL | PHYS_MOD_ALTGR_LCTRL),
            x if x == VK_RCONTROL.0 => mods &= !PHYS_MOD_RCTRL,
            x if x == VK_CONTROL.0 => {
                mods &= !(PHYS_MOD_LCTRL | PHYS_MOD_RCTRL | PHYS_MOD_ALTGR_LCTRL)
            }
            x if x == VK_LSHIFT.0 => mods &= !PHYS_MOD_LSHIFT,
            x if x == VK_RSHIFT.0 => mods &= !PHYS_MOD_RSHIFT,
            x if x == VK_SHIFT.0 => mods &= !(PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT),
            x if x == VK_LWIN.0 => mods &= !PHYS_MOD_LWIN,
            x if x == VK_RWIN.0 => mods &= !PHYS_MOD_RWIN,
            _ => {}
        }
    }

    (mods, last_lctrl_time, last_lctrl_scan)
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn heal_stale_phys_mods(
    mut mods: u32,
    now_ms: u32,
    last_lalt_ms: u32,
    last_ralt_ms: u32,
    last_lctrl_ms: u32,
    last_rctrl_ms: u32,
    last_win_ms: u32,
    last_shift_ms: u32,
    async_lalt: bool,
    async_ralt: bool,
    async_lctrl: bool,
    async_rctrl: bool,
    async_shift: bool,
    async_win: bool,
    qs_alt_session_active: bool,
) -> u32 {
    if !qs_alt_session_active {
        if (mods & PHYS_MOD_LALT) != 0
            && !async_lalt
            && now_ms.wrapping_sub(last_lalt_ms) > PHYS_MOD_STALE_HEAL_MS
        {
            mods &= !PHYS_MOD_LALT;
        }
        if (mods & PHYS_MOD_RALT) != 0
            && !async_ralt
            && now_ms.wrapping_sub(last_ralt_ms) > PHYS_MOD_STALE_HEAL_MS
        {
            mods &= !(PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL);
        }
    } else if (mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0 && !async_lalt && !async_ralt {
        let lalt_stale = (mods & PHYS_MOD_LALT) == 0
            || now_ms.wrapping_sub(last_lalt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        let ralt_stale = (mods & PHYS_MOD_RALT) == 0
            || now_ms.wrapping_sub(last_ralt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        if lalt_stale && ralt_stale {
            mods &= !(PHYS_MOD_LALT | PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL);
        }
    }
    if (mods & PHYS_MOD_LCTRL) != 0
        && !async_lctrl
        && now_ms.wrapping_sub(last_lctrl_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !(PHYS_MOD_LCTRL | PHYS_MOD_ALTGR_LCTRL);
    }
    if (mods & PHYS_MOD_RCTRL) != 0
        && !async_rctrl
        && now_ms.wrapping_sub(last_rctrl_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !PHYS_MOD_RCTRL;
    }
    if (mods & (PHYS_MOD_LWIN | PHYS_MOD_RWIN)) != 0
        && !async_win
        && now_ms.wrapping_sub(last_win_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !(PHYS_MOD_LWIN | PHYS_MOD_RWIN);
    }
    if (mods & (PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT)) != 0
        && !async_shift
        && now_ms.wrapping_sub(last_shift_ms) > PHYS_MOD_STALE_HEAL_MS
    {
        mods &= !(PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT);
    }
    mods
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn should_force_end_stale_qs_alt_session(
    qs_alt_session_active: bool,
    phys_mods_before_heal: u32,
    phys_mods_after_heal: u32,
    async_lalt: bool,
    async_ralt: bool,
    now_ms: u32,
    last_lalt_ms: u32,
    last_ralt_ms: u32,
    session_start_ms: u32,
) -> bool {
    if !qs_alt_session_active || async_lalt || async_ralt {
        return false;
    }
    let alt_mask = PHYS_MOD_LALT | PHYS_MOD_RALT;
    if (phys_mods_before_heal & alt_mask) != 0 && (phys_mods_after_heal & alt_mask) == 0 {
        return true;
    }
    if (phys_mods_after_heal & alt_mask) == 0 {
        let lalt_expired = last_lalt_ms == 0
            || now_ms.wrapping_sub(last_lalt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        let ralt_expired = last_ralt_ms == 0
            || now_ms.wrapping_sub(last_ralt_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        let session_expired = session_start_ms == 0
            || now_ms.wrapping_sub(session_start_ms) > PHYS_ALT_ACTIVE_SESSION_HEAL_MS;
        return lalt_expired && ralt_expired && session_expired;
    }
    false
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn resolve_effective_mods(
    phys_mods: u32,
    kb_flags: u32,
    _msg: u32,
    async_alt: bool,
    async_lctrl: bool,
    async_rctrl: bool,
    async_shift: bool,
    async_win: bool,
) -> EffectiveMods {
    let altgr_fake_lctrl =
        (phys_mods & PHYS_MOD_RALT) != 0 && (phys_mods & PHYS_MOD_ALTGR_LCTRL) != 0;
    let alt = (kb_flags & LLKHF_ALTDOWN.0) != 0
        || (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0
        || async_alt;
    let real_lctrl = (phys_mods & PHYS_MOD_LCTRL) != 0 && !altgr_fake_lctrl;
    let real_rctrl = (phys_mods & PHYS_MOD_RCTRL) != 0;
    let async_real_ctrl = if altgr_fake_lctrl {
        async_rctrl
    } else {
        async_lctrl || async_rctrl
    };
    let ctrl = real_lctrl || real_rctrl || async_real_ctrl;
    let shift = (phys_mods & (PHYS_MOD_LSHIFT | PHYS_MOD_RSHIFT)) != 0 || async_shift;
    let win = (phys_mods & (PHYS_MOD_LWIN | PHYS_MOD_RWIN)) != 0 || async_win;
    EffectiveMods {
        alt,
        ctrl,
        shift,
        win,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookQsDecision {
    PassThrough,
    SwallowOnly,
    AltTabStep { reverse: bool, same_app: bool },
    QuickSwitchKey { vk: u16, mod_mask: isize },
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn decide_quick_switch_hook_action_with_hotkey(
    vk: u16,
    is_down: bool,
    is_up: bool,
    mods: EffectiveMods,
    qs_enabled: bool,
    same_app_enabled: bool,
    same_app_vk: u16,
    same_app_mods: u32,
    jis_ime_grave_conflict: bool,
    qs_open: bool,
    qs_alt_session_active: bool,
    has_query: bool,
) -> HookQsDecision {
    let active_qs = qs_open || qs_alt_session_active;

    if active_qs && vk == VK_TAB.0 && !mods.win && !mods.ctrl {
        if is_up {
            return HookQsDecision::SwallowOnly;
        }
        if is_down {
            if mods.alt {
                return HookQsDecision::AltTabStep {
                    reverse: mods.shift,
                    same_app: false,
                };
            }
            let mod_mask: isize = if mods.shift { 4 } else { 0 };
            return HookQsDecision::QuickSwitchKey { vk, mod_mask };
        }
    }

    if !is_down {
        return HookQsDecision::PassThrough;
    }

    if qs_enabled && vk == VK_TAB.0 && mods.alt && !mods.ctrl && !mods.win {
        return HookQsDecision::AltTabStep {
            reverse: mods.shift,
            same_app: false,
        };
    }

    if same_app_enabled && same_app_vk != 0 {
        let block_jis = jis_ime_grave_conflict
            && same_app_vk == VK_OEM_3.0
            && same_app_mods == SAME_APP_MOD_ALT;
        if !block_jis
            && let Some(reverse) = matches_same_app_hotkey(vk, mods, same_app_vk, same_app_mods) {
                return HookQsDecision::AltTabStep {
                    reverse,
                    same_app: true,
                };
            }
    }

    if qs_open && !mods.win {
        let mod_mask: isize = (if mods.alt { 1 } else { 0 })
            | (if mods.ctrl { 2 } else { 0 })
            | (if mods.shift { 4 } else { 0 });

        let is_digit =
            (0x31..=0x39).contains(&vk) || (VK_NUMPAD1.0..=VK_NUMPAD9.0).contains(&vk);
        let intercept_digit = is_digit && (mods.alt || mods.ctrl || !has_query);
        let intercept_alt_nav_or_search = mods.alt
            && !mods.ctrl
            && (vk == VK_UP.0
                || vk == VK_DOWN.0
                || vk == VK_RETURN.0
                || vk == VK_ESCAPE.0
                || vk == VK_BACK.0
                || vk == VK_SPACE.0
                || vk == VK_OEM_2.0
                || (0x41..=0x5A).contains(&vk));

        if intercept_digit || intercept_alt_nav_or_search {
            return HookQsDecision::QuickSwitchKey { vk, mod_mask };
        }
    }

    HookQsDecision::PassThrough
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn decide_quick_switch_hook_action(
    vk: u16,
    is_down: bool,
    is_up: bool,
    mods: EffectiveMods,
    qs_enabled: bool,
    same_app_enabled: bool,
    jis_ime_grave_conflict: bool,
    qs_open: bool,
    qs_alt_session_active: bool,
    has_query: bool,
) -> HookQsDecision {
    decide_quick_switch_hook_action_with_hotkey(
        vk,
        is_down,
        is_up,
        mods,
        qs_enabled,
        same_app_enabled,
        VK_OEM_3.0,
        SAME_APP_MOD_ALT,
        jis_ime_grave_conflict,
        qs_open,
        qs_alt_session_active,
        has_query,
    )
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn should_trigger_alt_release_commit(
    vk: u16,
    is_up: bool,
    is_injected: bool,
    extra_info: usize,
    mut phys_mods: u32,
    async_lalt: bool,
    async_ralt: bool,
    qs_open: bool,
    qs_alt_session: bool,
) -> (bool, u32) {
    if !is_up || !(vk == VK_LMENU.0 || vk == VK_RMENU.0 || vk == VK_MENU.0) {
        return (false, phys_mods);
    }
    if is_injected && extra_info == SYNTHETIC_FG_UNLOCK_EXTRA_TAG {
        return (false, phys_mods);
    }
    if is_injected {
        let active = qs_open || qs_alt_session;
        if active && (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0 && !async_lalt && !async_ralt
        {
            return (true, phys_mods);
        }
        return (false, phys_mods);
    }
    if (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0 && !async_lalt && !async_ralt {
        phys_mods &= !(PHYS_MOD_LALT | PHYS_MOD_RALT | PHYS_MOD_ALTGR_LCTRL);
    }
    let should_commit =
        (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0 && (qs_open || qs_alt_session);
    (should_commit, phys_mods)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NativeAltTabSessionState {
    pub active: bool,
    pub last_active_time_ms: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HookDispatchOutcome {
    pub decision: HookQsDecision,
    pub native_session: NativeAltTabSessionState,
    pub yielded_to_native_switcher: bool,
}

#[inline]
fn is_alt_tab_trigger_down(vk: u16, is_down: bool, mods: EffectiveMods) -> bool {
    is_down && vk == VK_TAB.0 && mods.alt && !mods.ctrl && !mods.win
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn reconcile_native_alt_tab_session_before_dispatch(
    mut state: NativeAltTabSessionState,
    vk: u16,
    is_down: bool,
    is_injected: bool,
    prev_phys_mods: u32,
    phys_mods: u32,
    kb_flags: u32,
    async_lalt: bool,
    async_ralt: bool,
    async_alt: bool,
    now_ms: u32,
) -> NativeAltTabSessionState {
    if !state.active {
        return state;
    }
    let is_alt_vk = vk == VK_LMENU.0 || vk == VK_RMENU.0 || vk == VK_MENU.0;
    if !is_injected
        && is_down
        && is_alt_vk
        && (prev_phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0
    {
        state.active = false;
        state.last_active_time_ms = 0;
        return state;
    }
    let any_alt_down = (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0
        || async_lalt
        || async_ralt
        || async_alt
        || (kb_flags & LLKHF_ALTDOWN.0) != 0;
    if !any_alt_down
        && now_ms.wrapping_sub(state.last_active_time_ms) > NATIVE_ALT_TAB_STALE_HEAL_MS
    {
        state.active = false;
        state.last_active_time_ms = 0;
    }
    state
}

#[inline]
pub fn should_reset_native_alt_tab_session_on_alt_up(
    vk: u16,
    is_up: bool,
    is_injected: bool,
    extra_info: usize,
    phys_mods: u32,
    async_lalt: bool,
    async_ralt: bool,
) -> bool {
    if !is_up || !(vk == VK_LMENU.0 || vk == VK_RMENU.0 || vk == VK_MENU.0) {
        return false;
    }
    if is_own_synthetic_unlock_event(is_injected, extra_info) {
        return false;
    }
    if is_injected {
        return (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0 && !async_lalt && !async_ralt;
    }
    (phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn evaluate_quick_switch_hook_step_with_hotkey(
    vk: u16,
    is_down: bool,
    is_up: bool,
    mods: EffectiveMods,
    muted_now: bool,
    qs_enabled: bool,
    same_app_enabled: bool,
    same_app_vk: u16,
    same_app_mods: u32,
    jis_ime_grave_conflict: bool,
    qs_open: bool,
    qs_alt_session_active: bool,
    has_query: bool,
    mut native_session: NativeAltTabSessionState,
    now_ms: u32,
    check_fg_native_switcher: impl FnOnce() -> bool,
) -> HookDispatchOutcome {
    let active_qs = qs_open || qs_alt_session_active;

    if muted_now {
        if !active_qs && is_alt_tab_trigger_down(vk, is_down, mods) {
            native_session.active = true;
            native_session.last_active_time_ms = now_ms;
            return HookDispatchOutcome {
                decision: HookQsDecision::PassThrough,
                native_session,
                yielded_to_native_switcher: true,
            };
        }
        return HookDispatchOutcome {
            decision: HookQsDecision::PassThrough,
            native_session,
            yielded_to_native_switcher: false,
        };
    }

    if native_session.active && !active_qs {
        let is_switcher_key = vk == VK_TAB.0 || (same_app_vk != 0 && vk == same_app_vk);
        if is_down && is_switcher_key {
            native_session.last_active_time_ms = now_ms;
        }
        return HookDispatchOutcome {
            decision: HookQsDecision::PassThrough,
            native_session,
            yielded_to_native_switcher: is_switcher_key,
        };
    }

    let decision = decide_quick_switch_hook_action_with_hotkey(
        vk,
        is_down,
        is_up,
        mods,
        qs_enabled,
        same_app_enabled,
        same_app_vk,
        same_app_mods,
        jis_ime_grave_conflict,
        qs_open,
        qs_alt_session_active,
        has_query,
    );

    if !active_qs {
        match decision {
            HookQsDecision::AltTabStep { .. } => {
                if check_fg_native_switcher() {
                    native_session.active = true;
                    native_session.last_active_time_ms = now_ms;
                    return HookDispatchOutcome {
                        decision: HookQsDecision::PassThrough,
                        native_session,
                        yielded_to_native_switcher: true,
                    };
                }
            }
            HookQsDecision::PassThrough if is_alt_tab_trigger_down(vk, is_down, mods) => {
                native_session.active = true;
                native_session.last_active_time_ms = now_ms;
                return HookDispatchOutcome {
                    decision: HookQsDecision::PassThrough,
                    native_session,
                    yielded_to_native_switcher: true,
                };
            }
            _ => {}
        }
    }

    HookDispatchOutcome {
        decision,
        native_session,
        yielded_to_native_switcher: false,
    }
}

#[inline]
#[allow(clippy::too_many_arguments)]
pub fn evaluate_quick_switch_hook_step(
    vk: u16,
    is_down: bool,
    is_up: bool,
    mods: EffectiveMods,
    muted_now: bool,
    qs_enabled: bool,
    same_app_enabled: bool,
    jis_ime_grave_conflict: bool,
    qs_open: bool,
    qs_alt_session_active: bool,
    has_query: bool,
    native_session: NativeAltTabSessionState,
    now_ms: u32,
    check_fg_native_switcher: impl FnOnce() -> bool,
) -> HookDispatchOutcome {
    evaluate_quick_switch_hook_step_with_hotkey(
        vk,
        is_down,
        is_up,
        mods,
        muted_now,
        qs_enabled,
        same_app_enabled,
        VK_OEM_3.0,
        SAME_APP_MOD_ALT,
        jis_ime_grave_conflict,
        qs_open,
        qs_alt_session_active,
        has_query,
        native_session,
        now_ms,
        check_fg_native_switcher,
    )
}

#[inline]
pub fn should_intercept_snap_wheel(
    overlay_visible: bool,
    wheel_switch_enabled: bool,
    has_multiple_layouts: bool,
    alt_down: bool,
    opacity_wheel_enabled: bool,
    wheel_delta: i16,
) -> Option<i32> {
    if !overlay_visible || !wheel_switch_enabled || !has_multiple_layouts {
        return None;
    }
    if alt_down && opacity_wheel_enabled {
        return None;
    }
    snap_wheel_step_from_delta(wheel_delta)
}

#[inline]
pub fn is_tools3000_interactive_overlay_class(class_name: &str) -> bool {
    matches!(
        class_name,
        "Tools3000_CaptureOverlay"
            | "Tools3000_ScrollCaptureOverlay"
            | "Tools3000_PinWindow"
            | "Tools3000_PinZoomStage"
            | "Tools3000_PinFloatingBarWindow"
            | "Tools3000_PinNotePopup"
            | "Tools3000_SpotlightOverlay"
            | "Tools3000_ScreenAnnotatorOverlay"
            | "Tools3000_CollageEditor"
    )
}

#[inline]
pub fn should_intercept_opacity_wheel(
    alt_down: bool,
    msg: u32,
    opacity_wheel_enabled: bool,
    over_tools3000_overlay: bool,
) -> bool {
    alt_down && msg == WM_MOUSEWHEEL && opacity_wheel_enabled && !over_tools3000_overlay
}

#[inline]
pub fn should_arm_alt_menu_mask_on_overlay_wheel(
    alt_down: bool,
    msg: u32,
    over_tools3000_overlay: bool,
) -> bool {
    alt_down && msg == WM_MOUSEWHEEL && over_tools3000_overlay
}
}

#[cfg(test)]
pub use test_policy::*;

#[cfg(test)]
#[path = "hook_policy_tests.rs"]
mod tests;
