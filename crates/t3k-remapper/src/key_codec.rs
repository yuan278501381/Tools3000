//! 键名/VK 编解码、宏步骤校验、程序启动规范、物理修饰键软释放追踪器与 `"T3RO"` 分层产物标记。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use t3k_hooks::{
    is_internal_synthetic_keyboard_extra_info, is_remapper_output_extra_info,
};
use tools3000_kbd_remap_rs::{
    REMAP_MOD_ALT, REMAP_MOD_CTRL, REMAP_MOD_SHIFT, REMAP_MOD_WIN, VK_CAPITAL, VK_DELETE,
    VK_ESCAPE, VK_F1, VK_F24, VK_KEY_L, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_RWIN, is_extended_function_key,
};

use crate::constants::{
    MAX_MACRO_STEP_DELAY_MS, MAX_MACRO_STEPS, MAX_MACRO_TOTAL_DELAY_MS, MIN_MACRO_DELAY_MS,
    TAG_REMAPPER_INTERNAL, TAG_REMAPPER_OUTPUT, TAG_UNIT_TEST_INJECTED,
};

/// 8 个左/右物理修饰键虚拟键码确定性槽位顺序。
pub const PHYS_MOD_SLOT_VKS: [u32; 8] = [
    VK_LCONTROL,
    VK_RCONTROL,
    VK_LMENU,
    VK_RMENU,
    VK_LSHIFT,
    VK_RSHIFT,
    VK_LWIN,
    VK_RWIN,
];

/// 分层输出按键注入描述（区分 `"T3RO"` 映射产物与 `"T3KR"` 内部维护注入）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaggedKeySynthesis {
    pub vk: u32,
    pub is_key_up: bool,
    pub extended: bool,
    pub extra_info: usize,
}

impl TaggedKeySynthesis {
    /// 构造带 `"T3RO"` 分层产物标记的映射输出按键（可参与后续修饰键追踪与热键触发，严禁重入 Remapper）。
    pub const fn remapped_output(vk: u32, is_key_up: bool) -> Self {
        Self {
            vk,
            is_key_up,
            extended: is_extended_virtual_key(vk),
            extra_info: TAG_REMAPPER_OUTPUT,
        }
    }

    /// 构造带 `"T3KR"` 内部维护标记的控制按键（入口无条件硬短路）。
    pub const fn internal_control(vk: u32, is_key_up: bool) -> Self {
        Self {
            vk,
            is_key_up,
            extended: is_extended_virtual_key(vk),
            extra_info: TAG_REMAPPER_INTERNAL,
        }
    }

    #[inline]
    pub const fn is_t3ro_output(&self) -> bool {
        self.extra_info == TAG_REMAPPER_OUTPUT
    }
}

/// 外部程序启动模式三态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramRunMode {
    #[default]
    ActivateOrRun,
    ToggleOrRun,
    AlwaysNew,
}

impl ProgramRunMode {
    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "toggle_or_run" => Self::ToggleOrRun,
            "always_new" => Self::AlwaysNew,
            _ => Self::ActivateOrRun,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ActivateOrRun => "activate_or_run",
            Self::ToggleOrRun => "toggle_or_run",
            Self::AlwaysNew => "always_new",
        }
    }
}

/// 外部程序启动规范。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProgramLaunchSpec {
    pub path: String,
    pub args: String,
    pub working_dir: String,
    pub hide_window: bool,
    pub run_as_admin: bool,
    pub run_mode: ProgramRunMode,
}

impl Default for ProgramLaunchSpec {
    fn default() -> Self {
        Self {
            path: String::new(),
            args: String::new(),
            working_dir: String::new(),
            hide_window: true,
            run_as_admin: false,
            run_mode: ProgramRunMode::ActivateOrRun,
        }
    }
}

/// 多步键序宏单步规范。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroStepSpec {
    pub kind: String,
    pub value: String,
    #[serde(default)]
    pub delay_ms: u32,
}

/// 多步键序宏完整序列。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroSequenceSpec {
    pub steps: Vec<MacroStepSpec>,
}

/// 判定虚拟键码是否为 Win32 扩展键（方向键 / 导航键 / 右修饰键等）。
pub const fn is_extended_virtual_key(vk: u32) -> bool {
    matches!(
        vk,
        0x21..=0x28 // PgUp/PgDn/End/Home/Left/Up/Right/Down
            | 0x2C  // PrintScreen
            | 0x2D  // Insert
            | 0x2E  // Delete
            | 0x5B  // LWin
            | 0x5C  // RWin
            | 0x5D  // Apps
            | 0x6F  // Divide
            | 0x90  // NumLock
            | 0xA3  // RControl
            | 0xA5  // RMenu
    )
}

/// OS 级硬安全放行保护：`Ctrl+Alt+Delete` 与 `Win+L` 永不拦截。
#[inline]
pub const fn is_os_protected_combo(mods: u8, vk: u32) -> bool {
    if vk == VK_DELETE && (mods & (REMAP_MOD_CTRL | REMAP_MOD_ALT)) == (REMAP_MOD_CTRL | REMAP_MOD_ALT) {
        return true;
    }
    vk == VK_KEY_L && (mods & REMAP_MOD_WIN) != 0
}

/// 统一判定底层键盘事件是否可进入 KeyboardRemapper 状态机：
/// 1. 自身所有内部注入签名（`T3KR` / `T3RO` / `T3KB` / `T3PQ` / `T3KT` / `T3FG`）永远拒绝，彻底杜绝自循环；
/// 2. 扩展功能键 `F13..=F24` 显式放行来自罗技/雷蛇驱动的软件注入事件；
/// 3. 其余物理按键直通，单元测试签名 `"TEST"` 允许放行。
pub fn should_accept_low_level_key_event(
    vk: u32,
    is_injected: bool,
    extra_info: usize,
    allow_injected_for_test: bool,
) -> bool {
    if is_remapper_output_extra_info(extra_info)
        || is_internal_synthetic_keyboard_extra_info(extra_info)
    {
        return false;
    }
    if !is_injected {
        return true;
    }
    if is_extended_function_key(vk) {
        return true;
    }
    allow_injected_for_test || extra_info == TAG_UNIT_TEST_INJECTED
}

/// 进程名归一化（去引号/路径并转小写 ASCII）。
pub fn normalize_exe_base_lower(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim();
    }
    if let Some(pos) = s.rfind(['\\', '/']) {
        s = s[pos + 1..].trim();
    }
    s.to_ascii_lowercase()
}

/// 归一化应用方案绑定的进程名列表（优先 `processNames[]`，缺失回退单字段 `processName`）。
pub fn normalize_profile_process_names(profile_json: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(arr) = profile_json.get("processNames").and_then(Value::as_array) {
        for item in arr {
            if let Some(s) = item.as_str() {
                let norm = normalize_exe_base_lower(s);
                if !norm.is_empty() && !out.contains(&norm) {
                    out.push(norm);
                }
            }
        }
    }
    if out.is_empty()
        && let Some(single) = profile_json.get("processName").and_then(Value::as_str)
    {
        let norm = normalize_exe_base_lower(single);
        if !norm.is_empty() {
            out.push(norm);
        }
    }
    out
}

/// 键名 -> Windows 虚拟键码（完整覆盖字母、数字、`F1..=F24`、`Num0..=Num9`、修饰键、标点与媒体键）。
pub fn parse_key_name_to_vk(key_name: &str) -> u32 {
    let s = key_name.trim().to_ascii_lowercase();
    if s.is_empty() {
        return 0;
    }
    if s.len() == 1 {
        let b = s.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return u32::from(b.to_ascii_uppercase());
        }
        if b.is_ascii_digit() {
            return u32::from(b);
        }
        return match b {
            b';' => 0xBA,
            b'=' => 0xBB,
            b',' => 0xBC,
            b'-' => 0xBD,
            b'.' => 0xBE,
            b'/' => 0xBF,
            b'`' => 0xC0,
            b'[' => 0xDB,
            b'\\' => 0xDC,
            b']' => 0xDD,
            b'\'' => 0xDE,
            _ => 0,
        };
    }

    match s.as_str() {
        "up" | "arrowup" => return 0x26,
        "down" | "arrowdown" => return 0x28,
        "left" | "arrowleft" => return 0x25,
        "right" | "arrowright" => return 0x27,
        "home" => return 0x24,
        "end" => return 0x23,
        "pageup" | "pgup" | "prior" => return 0x21,
        "pagedown" | "pgdn" | "next" => return 0x22,
        "backspace" | "back" | "bs" => return 0x08,
        "delete" | "del" => return VK_DELETE,
        "insert" | "ins" => return 0x2D,
        "enter" | "return" => return 0x0D,
        "escape" | "esc" => return VK_ESCAPE,
        "tab" => return 0x09,
        "space" | "spacebar" => return 0x20,
        "capslock" | "caps" => return VK_CAPITAL,
        "printscreen" | "prtsc" | "snapshot" => return 0x2C,
        "scrolllock" | "scroll" => return 0x91,
        "numlock" => return 0x90,
        "pause" => return 0x13,
        "apps" | "menu" => return 0x5D,
        "lctrl" | "leftctrl" | "lcontrol" | "ctrl" | "control" => return VK_LCONTROL,
        "rctrl" | "rightctrl" | "rcontrol" => return VK_RCONTROL,
        "lalt" | "leftalt" | "lmenu" | "alt" => return VK_LMENU,
        "ralt" | "rightalt" | "rmenu" => return VK_RMENU,
        "lshift" | "leftshift" | "shift" => return VK_LSHIFT,
        "rshift" | "rightshift" => return VK_RSHIFT,
        "lwin" | "leftwin" | "win" => return VK_LWIN,
        "rwin" | "rightwin" => return VK_RWIN,
        "semicolon" => return 0xBA,
        "equal" | "plus" => return 0xBB,
        "comma" => return 0xBC,
        "minus" => return 0xBD,
        "period" | "dot" => return 0xBE,
        "slash" => return 0xBF,
        "backquote" | "grave" | "tilde" => return 0xC0,
        "bracketleft" => return 0xDB,
        "backslash" => return 0xDC,
        "bracketright" => return 0xDD,
        "quote" | "apostrophe" => return 0xDE,
        "volumeup" => return 0xAF,
        "volumedown" => return 0xAE,
        "volumemute" => return 0xAD,
        "mediaplaypause" => return 0xB3,
        "medianext" => return 0xB0,
        "mediaprev" => return 0xB1,
        "browserback" => return 0xA6,
        "browserforward" => return 0xA7,
        "numadd" | "numpadadd" => return 0x6B,
        "numsub" | "numpadsubtract" => return 0x6D,
        "nummul" | "numpadmultiply" => return 0x6A,
        "numdiv" | "numpaddivide" => return 0x6F,
        "numdec" | "numpaddecimal" => return 0x6E,
        _ => {}
    }

    if let Some(d) = s.strip_prefix("numpad").or_else(|| s.strip_prefix("num"))
        && d.len() == 1
        && d.as_bytes()[0].is_ascii_digit()
    {
        return 0x60 + u32::from(d.as_bytes()[0] - b'0');
    }

    if let Some(digits) = s.strip_prefix("vk_f").or_else(|| s.strip_prefix('f'))
        && !digits.is_empty()
        && !digits.starts_with('0')
        && digits.bytes().all(|b| b.is_ascii_digit())
        && let Ok(n) = digits.parse::<u32>()
        && (1..=24).contains(&n)
    {
        return VK_F1 + (n - 1);
    }

    if let Some(hex) = s.strip_prefix("0x")
        && let Ok(v) = u32::from_str_radix(hex, 16)
        && v > 0
        && v < 256
    {
        return v;
    }

    0
}

/// Windows 虚拟键码 -> 规范键名。
pub fn format_vk_to_key_name(vk: u32) -> String {
    if (b'A' as u32..=b'Z' as u32).contains(&vk) || (b'0' as u32..=b'9' as u32).contains(&vk) {
        return ((vk as u8) as char).to_string();
    }
    if (VK_F1..=VK_F24).contains(&vk) {
        return format!("F{}", vk - VK_F1 + 1);
    }
    if (0x60..=0x69).contains(&vk) {
        return format!("Num{}", vk - 0x60);
    }
    match vk {
        0x26 => "Up".to_string(),
        0x28 => "Down".to_string(),
        0x25 => "Left".to_string(),
        0x27 => "Right".to_string(),
        0x24 => "Home".to_string(),
        0x23 => "End".to_string(),
        0x21 => "PgUp".to_string(),
        0x22 => "PgDn".to_string(),
        0x08 => "Backspace".to_string(),
        VK_DELETE => "Delete".to_string(),
        0x2D => "Insert".to_string(),
        0x0D => "Enter".to_string(),
        VK_ESCAPE => "Esc".to_string(),
        0x09 => "Tab".to_string(),
        0x20 => "Space".to_string(),
        VK_CAPITAL => "CapsLock".to_string(),
        0x2C => "PrintScreen".to_string(),
        0x91 => "ScrollLock".to_string(),
        0x90 => "NumLock".to_string(),
        0x13 => "Pause".to_string(),
        0x5D => "Apps".to_string(),
        VK_LCONTROL => "LCtrl".to_string(),
        VK_RCONTROL => "RCtrl".to_string(),
        VK_LMENU => "LAlt".to_string(),
        VK_RMENU => "RAlt".to_string(),
        VK_LSHIFT => "LShift".to_string(),
        VK_RSHIFT => "RShift".to_string(),
        VK_LWIN => "LWin".to_string(),
        VK_RWIN => "RWin".to_string(),
        0xBA => ";".to_string(),
        0xBB => "=".to_string(),
        0xBC => ",".to_string(),
        0xBD => "-".to_string(),
        0xBE => ".".to_string(),
        0xBF => "/".to_string(),
        0xC0 => "`".to_string(),
        0xDB => "[".to_string(),
        0xDC => "\\".to_string(),
        0xDD => "]".to_string(),
        0xDE => "'".to_string(),
        _ => String::new(),
    }
}

/// 解析组合键字符串（如 `"Ctrl+Shift+F"`）为 `(mods_mask, vk)`。
pub fn parse_combo_string(combo: &str) -> Option<(u8, u32)> {
    let mut mods = 0u8;
    let mut vk = 0u32;
    for part in combo.split('+') {
        let tok = part.trim();
        if tok.is_empty() {
            continue;
        }
        match tok.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods |= REMAP_MOD_CTRL,
            "alt" | "menu" => mods |= REMAP_MOD_ALT,
            "shift" => mods |= REMAP_MOD_SHIFT,
            "win" | "meta" | "super" => mods |= REMAP_MOD_WIN,
            _ => vk = parse_key_name_to_vk(tok),
        }
    }
    (vk != 0).then_some((mods, vk))
}

/// 解析并校验多步键序宏步骤（拦截 OS 保护组合键并严格限制总延时预算 `<= 10000ms`、步数 `<= 32`）。
pub fn parse_macro_steps_json(raw: &Value) -> Vec<MacroStepSpec> {
    let Some(arr) = raw.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut total_delay = 0u32;

    for item in arr {
        if out.len() >= MAX_MACRO_STEPS {
            break;
        }
        let Some(obj) = item.as_object() else {
            continue;
        };
        let kind = obj
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        match kind.as_str() {
            "delay" => {
                let raw_ms = obj
                    .get("delayMs")
                    .and_then(Value::as_i64)
                    .or_else(|| {
                        obj.get("value")
                            .and_then(Value::as_str)
                            .and_then(|s| s.trim().parse::<i64>().ok())
                    })
                    .unwrap_or(0);
                if total_delay >= MAX_MACRO_TOTAL_DELAY_MS {
                    continue;
                }
                let clamped = (raw_ms.clamp(
                    i64::from(MIN_MACRO_DELAY_MS),
                    i64::from(MAX_MACRO_STEP_DELAY_MS),
                ) as u32)
                    .min(MAX_MACRO_TOTAL_DELAY_MS - total_delay);
                if clamped < MIN_MACRO_DELAY_MS {
                    continue;
                }
                total_delay += clamped;
                out.push(MacroStepSpec {
                    kind: "delay".to_string(),
                    value: clamped.to_string(),
                    delay_ms: clamped,
                });
            }
            "combo" => {
                let val = obj
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim();
                if let Some((mods, vk)) = parse_combo_string(val)
                    && !is_os_protected_combo(mods, vk)
                {
                    out.push(MacroStepSpec {
                        kind: "combo".to_string(),
                        value: val.to_string(),
                        delay_ms: 0,
                    });
                }
            }
            "key" => {
                let val = obj
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim();
                if parse_key_name_to_vk(val) != 0 {
                    out.push(MacroStepSpec {
                        kind: "key".to_string(),
                        value: val.to_string(),
                        delay_ms: 0,
                    });
                }
            }
            "text" => {
                let val = obj
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !val.is_empty() {
                    out.push(MacroStepSpec {
                        kind: "text".to_string(),
                        value: val.to_string(),
                        delay_ms: 0,
                    });
                }
            }
            _ => {}
        }
    }
    out
}

/// 格式化宏步骤人类可读摘要（最多展示前 4 步）。
pub fn format_macro_steps_summary(steps: &[MacroStepSpec]) -> String {
    if steps.is_empty() {
        return String::new();
    }
    let shown = steps.len().min(4);
    let mut parts = Vec::with_capacity(shown);
    for st in &steps[..shown] {
        if st.kind == "delay" {
            parts.push(format!("{}ms", st.delay_ms));
        } else if st.kind == "text" {
            let cleaned: String = st
                .value
                .chars()
                .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
                .take(16)
                .collect();
            if st.value.chars().count() > 16 {
                parts.push(format!("\"{cleaned}...\""));
            } else {
                parts.push(format!("\"{cleaned}\""));
            }
        } else {
            parts.push(st.value.clone());
        }
    }
    let mut summary = parts.join(" -> ");
    if steps.len() > shown {
        summary.push_str(&format!(" +{}", steps.len() - shown));
    }
    summary
}

/// 物理修饰键软释放引用计数状态机（按 8 个左/右物理修饰键槽位与触发 VK 精确配对，防粘滞卡键）。
#[derive(Debug, Default, Clone)]
pub struct StrippedModifierTracker {
    slot_hold_count: [u16; 8],
    held_bits_by_trigger_vk: HashMap<u32, u8>,
}

impl StrippedModifierTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// 首次按下需剥离源修饰键时登记，返回本次从 `0 -> 1` 需要新发 `KEYUP` 的 8 位物理位图。
    pub fn acquire_for_key_down(&mut self, trigger_vk: u32, stripped_phys_bits: u8) -> u8 {
        if trigger_vk == 0 || stripped_phys_bits == 0 {
            return 0;
        }
        let prev = self.held_bits_by_trigger_vk.get(&trigger_vk).copied().unwrap_or(0);
        let newly_added = stripped_phys_bits & !prev;
        if newly_added == 0 {
            return 0;
        }
        self.held_bits_by_trigger_vk
            .insert(trigger_vk, prev | newly_added);
        let mut newly_active_global = 0u8;
        for (slot, count) in self.slot_hold_count.iter_mut().enumerate() {
            let bit = 1u8 << slot;
            if (newly_added & bit) != 0 {
                if *count == 0 {
                    newly_active_global |= bit;
                }
                *count = count.saturating_add(1);
            }
        }
        newly_active_global
    }

    /// 抬起释放时递减引用计数，返回本次从 `1 -> 0` 计数归零（候选复原）的 8 位物理位图。
    pub fn release_for_key_up(&mut self, trigger_vk: u32) -> u8 {
        let Some(bits) = self.held_bits_by_trigger_vk.remove(&trigger_vk) else {
            return 0;
        };
        let mut released_to_zero = 0u8;
        for (slot, count) in self.slot_hold_count.iter_mut().enumerate() {
            let bit = 1u8 << slot;
            if (bits & bit) != 0 && *count > 0 {
                *count -= 1;
                if *count == 0 {
                    released_to_zero |= bit;
                }
            }
        }
        released_to_zero
    }

    pub fn active_phys_bits(&self) -> u8 {
        let mut mask = 0u8;
        for (slot, &count) in self.slot_hold_count.iter().enumerate() {
            if count > 0 {
                mask |= 1u8 << slot;
            }
        }
        mask
    }

    pub fn reset(&mut self) {
        self.slot_hold_count = [0u16; 8];
        self.held_bits_by_trigger_vk.clear();
    }
}

/// 将 8 位物理修饰键位图展开为确定性顺序的左/右虚拟键码列表。
pub fn expand_physical_mod_bits_to_vks(phys_bits: u8) -> Vec<u32> {
    let mut vks = Vec::with_capacity(4);
    for (slot, &vk) in PHYS_MOD_SLOT_VKS.iter().enumerate() {
        if (phys_bits & (1u8 << slot)) != 0 {
            vks.push(vk);
        }
    }
    vks
}

/// 构造 Win32 `INPUT` 键盘结构（带 `"T3RO"` 或 `"T3KR"` 分层标记）。
#[cfg(windows)]
pub fn to_win32_keyboard_input(
    syn: TaggedKeySynthesis,
) -> windows::Win32::UI::Input::KeyboardAndMouse::INPUT {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MapVirtualKeyW, VIRTUAL_KEY,
    };

    // SAFETY: MapVirtualKeyW 为无副作用纯查表调用。
    let scan = unsafe { MapVirtualKeyW(syn.vk, MAPVK_VK_TO_VSC) as u16 };
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if syn.is_key_up {
        flags |= KEYEVENTF_KEYUP;
    }
    if syn.extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(syn.vk as u16),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: syn.extra_info,
            },
        },
    }
}
