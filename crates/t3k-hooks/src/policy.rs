//! 全局热键安全策略、期望状态对账、会话武装、4 级全屏粒度、文字标注子模态放行与强制钩子判定 (SSOT)。
//!
//! 本模块为 100% 纯逻辑层，零 Win32 句柄副作用，可被核心层、插件层与离线确定性单元测试共用。

use std::ops::{BitAnd, BitOr, BitOrAssign};

use serde::{Deserialize, Serialize};

use crate::constants::{
    DEFAULT_SEARCH_PREVIEW_SHORTCUT, HOTKEY_RECONCILE_BACKOFF_MS,
    LEGACY_DEFAULT_SEARCH_PREVIEW_SHORTCUT, MOD_SIDE_BIT_LALT, MOD_SIDE_BIT_LCTRL,
    MOD_SIDE_BIT_LSHIFT, MOD_SIDE_BIT_LWIN, MOD_SIDE_BIT_RALT, MOD_SIDE_BIT_RCTRL,
    MOD_SIDE_BIT_RSHIFT, MOD_SIDE_BIT_RWIN, VK_ADD, VK_APPS, VK_BACK, VK_CAPITAL, VK_CONTROL,
    VK_DECIMAL, VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_ESCAPE, VK_F1, VK_F4, VK_F24, VK_HOME,
    VK_INSERT, VK_LBUTTON, VK_LEFT, VK_LSHIFT, VK_LWIN, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE,
    VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP, VK_MENU, VK_MULTIPLY, VK_NEXT, VK_NUMLOCK, VK_NUMPAD0,
    VK_NUMPAD9, VK_OEM_1, VK_OEM_2, VK_OEM_3, VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_8,
    VK_OEM_102, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD, VK_OEM_PLUS, VK_PAUSE, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_RMENU, VK_RWIN, VK_SCROLL, VK_SHIFT, VK_SNAPSHOT, VK_SPACE,
    VK_SUBTRACT, VK_TAB, VK_UP, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP, VK_XBUTTON2,
    WIN_MOD_ALT, WIN_MOD_CONTROL, WIN_MOD_NONE, WIN_MOD_NOREPEAT, WIN_MOD_SHIFT, WIN_MOD_WIN,
};

/// 强类型热键修饰键位掩码（对齐 Win32 `MOD_ALT`/`MOD_CONTROL`/`MOD_SHIFT`/`MOD_WIN`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(transparent)]
pub struct ModKey(pub u32);

impl ModKey {
    pub const NONE: Self = Self(WIN_MOD_NONE);
    pub const ALT: Self = Self(WIN_MOD_ALT);
    pub const CTRL: Self = Self(WIN_MOD_CONTROL);
    pub const SHIFT: Self = Self(WIN_MOD_SHIFT);
    pub const WIN: Self = Self(WIN_MOD_WIN);

    #[inline]
    pub const fn bits(self) -> u32 {
        self.0 & !WIN_MOD_NOREPEAT
    }

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.bits() & other.bits()) == other.bits() && other.bits() != 0
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.bits() == 0
    }
}

impl BitOr for ModKey {
    type Output = Self;
    #[inline]
    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.bits() | rhs.bits())
    }
}

impl BitOrAssign for ModKey {
    #[inline]
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 = self.bits() | rhs.bits();
    }
}

impl BitAnd for ModKey {
    type Output = Self;
    #[inline]
    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.bits() & rhs.bits())
    }
}

/// 纯函数：归一化修饰键左右侧别掩码。
/// 对每个修饰组（Ctrl/Alt/Shift/Win）：
/// - 若该组未在 `modifiers` 中启用，则清除该组两位；
/// - 若该组两位都为 0 或都为 1，均归一化为 0（任意侧别）；
/// - 若仅单位置 1，保留该侧别约束位。
pub const fn normalize_mod_side_mask(modifiers: u32, raw_mask: u8) -> u8 {
    if raw_mask == 0 {
        return 0;
    }
    let mods = modifiers & !WIN_MOD_NOREPEAT;
    const fn norm_group(mods: u32, raw_mask: u8, mod_flag: u32, l_bit: u8, r_bit: u8) -> u8 {
        if (mods & mod_flag) == 0 {
            return 0;
        }
        let pair = l_bit | r_bit;
        let bits = raw_mask & pair;
        if bits == pair { 0 } else { bits }
    }
    norm_group(
        mods,
        raw_mask,
        WIN_MOD_CONTROL,
        MOD_SIDE_BIT_LCTRL,
        MOD_SIDE_BIT_RCTRL,
    ) | norm_group(
        mods,
        raw_mask,
        WIN_MOD_ALT,
        MOD_SIDE_BIT_LALT,
        MOD_SIDE_BIT_RALT,
    ) | norm_group(
        mods,
        raw_mask,
        WIN_MOD_SHIFT,
        MOD_SIDE_BIT_LSHIFT,
        MOD_SIDE_BIT_RSHIFT,
    ) | norm_group(
        mods,
        raw_mask,
        WIN_MOD_WIN,
        MOD_SIDE_BIT_LWIN,
        MOD_SIDE_BIT_RWIN,
    )
}

/// 纯函数：校验 8 位有效物理修饰键位图是否精确匹配目标修饰组与左右侧别约束。
pub const fn matches_physical_mod_side_bits(
    modifiers: u32,
    mod_side_mask: u8,
    effective_phys_bits: u8,
) -> bool {
    let mods = modifiers & !WIN_MOD_NOREPEAT;
    let norm_mask = normalize_mod_side_mask(mods, mod_side_mask);
    const fn match_group(
        mods: u32,
        norm_mask: u8,
        phys: u8,
        mod_flag: u32,
        l_bit: u8,
        r_bit: u8,
    ) -> bool {
        let pair = l_bit | r_bit;
        let active = phys & pair;
        if (mods & mod_flag) == 0 {
            return active == 0;
        }
        let required = norm_mask & pair;
        if required == 0 {
            active != 0
        } else {
            active == required
        }
    }
    match_group(
        mods,
        norm_mask,
        effective_phys_bits,
        WIN_MOD_CONTROL,
        MOD_SIDE_BIT_LCTRL,
        MOD_SIDE_BIT_RCTRL,
    ) && match_group(
        mods,
        norm_mask,
        effective_phys_bits,
        WIN_MOD_ALT,
        MOD_SIDE_BIT_LALT,
        MOD_SIDE_BIT_RALT,
    ) && match_group(
        mods,
        norm_mask,
        effective_phys_bits,
        WIN_MOD_SHIFT,
        MOD_SIDE_BIT_LSHIFT,
        MOD_SIDE_BIT_RSHIFT,
    ) && match_group(
        mods,
        norm_mask,
        effective_phys_bits,
        WIN_MOD_WIN,
        MOD_SIDE_BIT_LWIN,
        MOD_SIDE_BIT_RWIN,
    )
}

/// 全局热键会话武装域：录屏控制键仅在录屏会话内武装，不污染常态下编辑器的和弦键。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum HotkeyArmScope {
    Always = 0,
    WhileRecording = 1,
}

/// 全局快捷键 3 级安全分级。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum HotkeySafetyLevel {
    Safe = 0,
    DangerousCommon = 1,
    HardBlocked = 2,
}

impl HotkeySafetyLevel {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HardBlocked => "hard_blocked",
            Self::DangerousCommon => "dangerous_common",
            Self::Safe => "safe",
        }
    }
}

/// 全屏/游戏场景下的 4 级全局热键挂起粒度。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum FullscreenSuspendScope {
    /// 未挂起，全部全局热键正常激活。
    #[default]
    None = 0,
    /// 带边框窗口化游戏 (Smart 模式)：仅挂起非豁免裸单键与双击修饰键，保留全部带修饰键组合键。
    BareSingleKeysOnly = 1,
    /// 真全屏/无边框全屏游戏 (Smart 模式)：保留带修饰键的截图/录屏/贴图族热键与全部豁免热键；挂起其余热键。
    SmartFullscreen = 2,
    /// 严格全屏挂起 (StrictAll 模式)：挂起全部非豁免全局热键（用户/插件显式豁免热键仍放行）。
    StrictAll = 3,
}

impl FullscreenSuspendScope {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::BareSingleKeysOnly => "BareSingleKeysOnly",
            Self::SmartFullscreen => "SmartFullscreen",
            Self::StrictAll => "StrictAll",
        }
    }

    #[inline]
    pub const fn from_u8(raw: u8) -> Self {
        match raw {
            1 => Self::BareSingleKeysOnly,
            2 => Self::SmartFullscreen,
            3 => Self::StrictAll,
            _ => Self::None,
        }
    }
}

/// 快捷键结构化定义。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyDef {
    pub modifiers: ModKey,
    pub virtual_key: u32,
    pub double_tap: bool,
    pub mod_side_mask: u8,
}

impl HotkeyDef {
    pub const fn new(modifiers: ModKey, virtual_key: u32) -> Self {
        Self {
            modifiers,
            virtual_key,
            double_tap: false,
            mod_side_mask: 0,
        }
    }

    pub const fn with_side(
        modifiers: ModKey,
        virtual_key: u32,
        double_tap: bool,
        mod_side_mask: u8,
    ) -> Self {
        Self {
            modifiers,
            virtual_key,
            double_tap,
            mod_side_mask: normalize_mod_side_mask(modifiers.bits(), mod_side_mask),
        }
    }

    pub const fn double_tap_mod(modifier: ModKey, mod_side_mask: u8) -> Self {
        Self {
            modifiers: modifier,
            virtual_key: 0,
            double_tap: true,
            mod_side_mask: normalize_mod_side_mask(modifier.bits(), mod_side_mask),
        }
    }

    /// 是否为合法的修饰键双击热键 (`Double+Ctrl` / `Double+Alt` / `Double+Shift`)。
    #[inline]
    pub const fn is_double_tap(&self) -> bool {
        let bits = self.modifiers.bits();
        self.double_tap
            && self.virtual_key == 0
            && (bits == WIN_MOD_CONTROL || bits == WIN_MOD_ALT || bits == WIN_MOD_SHIFT)
    }

    /// 是否为空（未绑定）。
    #[inline]
    pub const fn is_empty(&self) -> bool {
        self.virtual_key == 0 && !self.is_double_tap()
    }

    /// 归一化后的左右修饰键侧别掩码。
    #[inline]
    pub const fn normalized_mod_side_mask(&self) -> u8 {
        normalize_mod_side_mask(self.modifiers.bits(), self.mod_side_mask)
    }

    /// 是否携带有效的单侧修饰键约束（为 true 时必须走 `WH_KEYBOARD_LL` 钩子）。
    #[inline]
    pub const fn has_side_constraint(&self) -> bool {
        self.normalized_mod_side_mask() != 0
    }

    /// 校验 8 位有效物理修饰键位图是否精确匹配本热键的修饰组及左右侧别约束。
    #[inline]
    pub const fn matches_physical_mod_bits(&self, effective_phys_bits: u8) -> bool {
        if self.is_empty() {
            return false;
        }
        matches_physical_mod_side_bits(
            self.modifiers.bits(),
            self.mod_side_mask,
            effective_phys_bits,
        )
    }

    /// 评估安全分级 (`Safe` / `DangerousCommon` / `HardBlocked`)。
    #[inline]
    pub const fn safety_level(&self) -> HotkeySafetyLevel {
        classify_hotkey_safety(
            self.modifiers.bits(),
            self.virtual_key,
            self.is_double_tap(),
        )
    }

    /// 检查是否满足基础安全基线。
    #[inline]
    pub const fn is_safe(&self, allow_dangerous_common: bool) -> bool {
        if self.double_tap {
            return self.is_double_tap();
        }
        is_safe_hotkey_chord(
            self.modifiers.bits(),
            self.virtual_key,
            false,
            allow_dangerous_common,
        )
    }

    /// 完整策略准入判定：同时校核基础安全性、非 `HardBlocked` 与高危键二次确认授权。
    #[inline]
    pub const fn is_permitted_by_policy(&self, allow_dangerous_common: bool) -> bool {
        if !self.is_safe(allow_dangerous_common) {
            return false;
        }
        match self.safety_level() {
            HotkeySafetyLevel::HardBlocked => false,
            HotkeySafetyLevel::DangerousCommon => allow_dangerous_common,
            HotkeySafetyLevel::Safe => true,
        }
    }

    /// 忽略左右侧别约束对比两个热键和弦是否一致。
    #[inline]
    pub const fn chord_equals_ignore_side(&self, other: &Self) -> bool {
        self.is_double_tap() == other.is_double_tap()
            && self.modifiers.bits() == other.modifiers.bits()
            && self.virtual_key == other.virtual_key
    }

    /// 格式化为人类可读的规范字符串（如 `"Ctrl+Shift+A"`、`"LAlt+Space"`、`"Double+Ctrl"`）。
    pub fn to_display_string(&self) -> String {
        let side_mask = self.normalized_mod_side_mask();
        let format_group = |l_bit: u8,
                            r_bit: u8,
                            any_label: &'static str,
                            left_label: &'static str,
                            right_label: &'static str|
         -> &'static str {
            if (side_mask & l_bit) != 0 {
                left_label
            } else if (side_mask & r_bit) != 0 {
                right_label
            } else {
                any_label
            }
        };

        if self.is_double_tap() {
            let bits = self.modifiers.bits();
            let label = if bits == WIN_MOD_CONTROL {
                format_group(
                    MOD_SIDE_BIT_LCTRL,
                    MOD_SIDE_BIT_RCTRL,
                    "Ctrl",
                    "LCtrl",
                    "RCtrl",
                )
            } else if bits == WIN_MOD_ALT {
                format_group(MOD_SIDE_BIT_LALT, MOD_SIDE_BIT_RALT, "Alt", "LAlt", "RAlt")
            } else if bits == WIN_MOD_SHIFT {
                format_group(
                    MOD_SIDE_BIT_LSHIFT,
                    MOD_SIDE_BIT_RSHIFT,
                    "Shift",
                    "LShift",
                    "RShift",
                )
            } else {
                return String::new();
            };
            return format!("Double+{label}");
        }

        if self.virtual_key == 0 || !is_valid_hotkey_main_virtual_key(self.virtual_key) {
            return String::new();
        }

        let mut out = String::new();
        let mods = self.modifiers.bits();
        if (mods & WIN_MOD_CONTROL) != 0 {
            out.push_str(format_group(
                MOD_SIDE_BIT_LCTRL,
                MOD_SIDE_BIT_RCTRL,
                "Ctrl",
                "LCtrl",
                "RCtrl",
            ));
            out.push('+');
        }
        if (mods & WIN_MOD_ALT) != 0 {
            out.push_str(format_group(
                MOD_SIDE_BIT_LALT,
                MOD_SIDE_BIT_RALT,
                "Alt",
                "LAlt",
                "RAlt",
            ));
            out.push('+');
        }
        if (mods & WIN_MOD_SHIFT) != 0 {
            out.push_str(format_group(
                MOD_SIDE_BIT_LSHIFT,
                MOD_SIDE_BIT_RSHIFT,
                "Shift",
                "LShift",
                "RShift",
            ));
            out.push('+');
        }
        if (mods & WIN_MOD_WIN) != 0 {
            out.push_str(format_group(
                MOD_SIDE_BIT_LWIN,
                MOD_SIDE_BIT_RWIN,
                "Win",
                "LWin",
                "RWin",
            ));
            out.push('+');
        }

        let vk = self.virtual_key;
        if (VK_F1..=VK_F24).contains(&vk) {
            out.push('F');
            out.push_str(&(vk - VK_F1 + 1).to_string());
        } else if ((b'A' as u32..=b'Z' as u32).contains(&vk))
            || ((b'0' as u32..=b'9' as u32).contains(&vk))
        {
            out.push(vk as u8 as char);
        } else if (VK_NUMPAD0..=VK_NUMPAD9).contains(&vk) {
            out.push_str("Num");
            out.push_str(&(vk - VK_NUMPAD0).to_string());
        } else {
            let named = match vk {
                VK_OEM_3 => Some("`"),
                VK_OEM_MINUS => Some("-"),
                VK_OEM_PLUS => Some("="),
                VK_OEM_4 => Some("["),
                VK_OEM_6 => Some("]"),
                VK_OEM_5 => Some("\\"),
                VK_OEM_1 => Some(";"),
                VK_OEM_7 => Some("'"),
                VK_OEM_COMMA => Some(","),
                VK_OEM_PERIOD => Some("."),
                VK_OEM_2 => Some("/"),
                VK_MULTIPLY => Some("Num*"),
                VK_ADD => Some("Num+"),
                VK_SUBTRACT => Some("Num-"),
                VK_DECIMAL => Some("Num."),
                VK_DIVIDE => Some("Num/"),
                VK_SPACE => Some("Space"),
                VK_RETURN => Some("Enter"),
                VK_ESCAPE => Some("Escape"),
                VK_TAB => Some("Tab"),
                VK_DELETE => Some("Delete"),
                VK_INSERT => Some("Insert"),
                VK_HOME => Some("Home"),
                VK_END => Some("End"),
                VK_PRIOR => Some("PageUp"),
                VK_NEXT => Some("PageDown"),
                VK_UP => Some("Up"),
                VK_DOWN => Some("Down"),
                VK_LEFT => Some("Left"),
                VK_RIGHT => Some("Right"),
                VK_SNAPSHOT => Some("PrintScreen"),
                VK_BACK => Some("Backspace"),
                VK_CAPITAL => Some("CapsLock"),
                VK_SCROLL => Some("ScrollLock"),
                VK_NUMLOCK => Some("NumLock"),
                VK_PAUSE => Some("Pause"),
                VK_APPS => Some("Apps"),
                VK_VOLUME_MUTE => Some("VolumeMute"),
                VK_VOLUME_DOWN => Some("VolumeDown"),
                VK_VOLUME_UP => Some("VolumeUp"),
                VK_MEDIA_NEXT_TRACK => Some("MediaNext"),
                VK_MEDIA_PREV_TRACK => Some("MediaPrev"),
                VK_MEDIA_STOP => Some("MediaStop"),
                VK_MEDIA_PLAY_PAUSE => Some("MediaPlayPause"),
                _ => None,
            };
            if let Some(tok) = named {
                out.push_str(tok);
            } else {
                out.push_str(&format!("0x{vk:02X}"));
            }
        }
        out
    }

    /// 从字符串解析快捷键（支持 `"Ctrl+Shift+A"` / `"LAlt+Space"` / `"Double+Ctrl"` / `"Ctrl+Ctrl"` / `"Num+"` / `"0xXX"`）。
    pub fn from_str_def(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }

        let compact_lower: String = trimmed
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| c.to_ascii_lowercase())
            .collect();

        if let Some(rest) = compact_lower.strip_prefix("double+") {
            return parse_double_tap_token(rest);
        }
        if let Some((lhs, rhs)) = compact_lower.split_once('+')
            && !rhs.contains('+')
            && let (Some(l_def), Some(r_def)) =
                (parse_double_tap_token(lhs), parse_double_tap_token(rhs))
            && l_def.modifiers == r_def.modifiers
            && l_def.mod_side_mask == r_def.mod_side_mask
        {
            return Some(l_def);
        }

        let mut remaining = trimmed;
        let mut modifiers = ModKey::NONE;
        let mut side_mask: u8 = 0;

        const MOD_PREFIXES: &[(&str, ModKey, u8)] = &[
            ("lcontrol", ModKey::CTRL, MOD_SIDE_BIT_LCTRL),
            ("leftctrl", ModKey::CTRL, MOD_SIDE_BIT_LCTRL),
            ("lctrl", ModKey::CTRL, MOD_SIDE_BIT_LCTRL),
            ("rcontrol", ModKey::CTRL, MOD_SIDE_BIT_RCTRL),
            ("rightctrl", ModKey::CTRL, MOD_SIDE_BIT_RCTRL),
            ("rctrl", ModKey::CTRL, MOD_SIDE_BIT_RCTRL),
            ("leftalt", ModKey::ALT, MOD_SIDE_BIT_LALT),
            ("lmenu", ModKey::ALT, MOD_SIDE_BIT_LALT),
            ("lalt", ModKey::ALT, MOD_SIDE_BIT_LALT),
            ("rightalt", ModKey::ALT, MOD_SIDE_BIT_RALT),
            ("rmenu", ModKey::ALT, MOD_SIDE_BIT_RALT),
            ("ralt", ModKey::ALT, MOD_SIDE_BIT_RALT),
            ("leftshift", ModKey::SHIFT, MOD_SIDE_BIT_LSHIFT),
            ("lshift", ModKey::SHIFT, MOD_SIDE_BIT_LSHIFT),
            ("rightshift", ModKey::SHIFT, MOD_SIDE_BIT_RSHIFT),
            ("rshift", ModKey::SHIFT, MOD_SIDE_BIT_RSHIFT),
            ("leftwin", ModKey::WIN, MOD_SIDE_BIT_LWIN),
            ("lwin", ModKey::WIN, MOD_SIDE_BIT_LWIN),
            ("rightwin", ModKey::WIN, MOD_SIDE_BIT_RWIN),
            ("rwin", ModKey::WIN, MOD_SIDE_BIT_RWIN),
            ("control", ModKey::CTRL, 0),
            ("ctrl", ModKey::CTRL, 0),
            ("alt", ModKey::ALT, 0),
            ("shift", ModKey::SHIFT, 0),
            ("win", ModKey::WIN, 0),
            ("meta", ModKey::WIN, 0),
        ];

        loop {
            let lower = remaining.to_ascii_lowercase();
            let mut matched = false;
            for &(name, mod_key, side_bit) in MOD_PREFIXES {
                if let Some(after_name) = lower.strip_prefix(name) {
                    let trimmed_after = after_name.trim_start();
                    if trimmed_after.starts_with('+') {
                        let consumed_in_lower = lower.len() - trimmed_after.len() + 1;
                        modifiers |= mod_key;
                        side_mask |= side_bit;
                        remaining = remaining[consumed_in_lower..].trim_start();
                        matched = true;
                        break;
                    }
                }
            }
            if !matched {
                break;
            }
        }

        let key_token = remaining.trim();
        if key_token.is_empty() {
            return None;
        }
        let vk = parse_main_virtual_key(key_token)?;
        let norm_side = normalize_mod_side_mask(modifiers.bits(), side_mask);
        Some(Self {
            modifiers,
            virtual_key: vk,
            double_tap: false,
            mod_side_mask: norm_side,
        })
    }
}

fn parse_double_tap_token(token: &str) -> Option<HotkeyDef> {
    match token {
        "ctrl" | "control" => Some(HotkeyDef::double_tap_mod(ModKey::CTRL, 0)),
        "lctrl" | "leftctrl" | "lcontrol" => {
            Some(HotkeyDef::double_tap_mod(ModKey::CTRL, MOD_SIDE_BIT_LCTRL))
        }
        "rctrl" | "rightctrl" | "rcontrol" => {
            Some(HotkeyDef::double_tap_mod(ModKey::CTRL, MOD_SIDE_BIT_RCTRL))
        }
        "alt" => Some(HotkeyDef::double_tap_mod(ModKey::ALT, 0)),
        "lalt" | "leftalt" | "lmenu" => {
            Some(HotkeyDef::double_tap_mod(ModKey::ALT, MOD_SIDE_BIT_LALT))
        }
        "ralt" | "rightalt" | "rmenu" => {
            Some(HotkeyDef::double_tap_mod(ModKey::ALT, MOD_SIDE_BIT_RALT))
        }
        "shift" => Some(HotkeyDef::double_tap_mod(ModKey::SHIFT, 0)),
        "lshift" | "leftshift" => Some(HotkeyDef::double_tap_mod(
            ModKey::SHIFT,
            MOD_SIDE_BIT_LSHIFT,
        )),
        "rshift" | "rightshift" => Some(HotkeyDef::double_tap_mod(
            ModKey::SHIFT,
            MOD_SIDE_BIT_RSHIFT,
        )),
        _ => None,
    }
}

fn parse_main_virtual_key(token: &str) -> Option<u32> {
    let lower = token.to_ascii_lowercase();
    if let Some(rest) = lower.strip_prefix('f')
        && !rest.is_empty()
        && let Ok(num) = rest.parse::<u32>()
        && (1..=24).contains(&num)
    {
        return Some(VK_F1 + num - 1);
    }

    let named = match lower.as_str() {
        "space" => Some(VK_SPACE),
        "enter" | "return" | "numenter" => Some(VK_RETURN),
        "escape" | "esc" => Some(VK_ESCAPE),
        "tab" => Some(VK_TAB),
        "delete" | "del" => Some(VK_DELETE),
        "insert" | "ins" => Some(VK_INSERT),
        "home" => Some(VK_HOME),
        "end" => Some(VK_END),
        "pageup" | "pgup" => Some(VK_PRIOR),
        "pagedown" | "pgdn" => Some(VK_NEXT),
        "up" => Some(VK_UP),
        "down" => Some(VK_DOWN),
        "left" => Some(VK_LEFT),
        "right" => Some(VK_RIGHT),
        "printscreen" | "prtscn" | "snapshot" | "prtsc" | "prtscr" => Some(VK_SNAPSHOT),
        "backspace" | "back" => Some(VK_BACK),
        "capslock" => Some(VK_CAPITAL),
        "scrolllock" => Some(VK_SCROLL),
        "numlock" => Some(VK_NUMLOCK),
        "pause" => Some(VK_PAUSE),
        "apps" | "contextmenu" => Some(VK_APPS),
        "num0" => Some(VK_NUMPAD0),
        "num1" => Some(VK_NUMPAD0 + 1),
        "num2" => Some(VK_NUMPAD0 + 2),
        "num3" => Some(VK_NUMPAD0 + 3),
        "num4" => Some(VK_NUMPAD0 + 4),
        "num5" => Some(VK_NUMPAD0 + 5),
        "num6" => Some(VK_NUMPAD0 + 6),
        "num7" => Some(VK_NUMPAD0 + 7),
        "num8" => Some(VK_NUMPAD0 + 8),
        "num9" => Some(VK_NUMPAD0 + 9),
        "num+" => Some(VK_ADD),
        "num-" => Some(VK_SUBTRACT),
        "num*" => Some(VK_MULTIPLY),
        "num/" => Some(VK_DIVIDE),
        "num." => Some(VK_DECIMAL),
        "volumemute" | "mute" => Some(VK_VOLUME_MUTE),
        "volumedown" => Some(VK_VOLUME_DOWN),
        "volumeup" => Some(VK_VOLUME_UP),
        "medianext" | "medianexttrack" => Some(VK_MEDIA_NEXT_TRACK),
        "mediaprev" | "mediaprevtrack" | "mediaprevioustrack" => Some(VK_MEDIA_PREV_TRACK),
        "mediastop" => Some(VK_MEDIA_STOP),
        "mediaplaypause" => Some(VK_MEDIA_PLAY_PAUSE),
        "`" | "~" => Some(VK_OEM_3),
        "-" | "_" => Some(VK_OEM_MINUS),
        "=" | "+" => Some(VK_OEM_PLUS),
        "[" | "{" => Some(VK_OEM_4),
        "]" | "}" => Some(VK_OEM_6),
        "\\" | "|" => Some(VK_OEM_5),
        ";" | ":" => Some(VK_OEM_1),
        "'" | "\"" => Some(VK_OEM_7),
        "," | "<" => Some(VK_OEM_COMMA),
        "." | ">" => Some(VK_OEM_PERIOD),
        "/" | "?" => Some(VK_OEM_2),
        _ => None,
    };
    if named.is_some() {
        return named;
    }

    if token.len() == 1 {
        let b = token.as_bytes()[0];
        if b.is_ascii_alphanumeric() {
            return Some(u32::from(b.to_ascii_uppercase()));
        }
    }

    if let Some(hex_part) = lower.strip_prefix("0x")
        && !hex_part.is_empty()
        && let Ok(val) = u32::from_str_radix(hex_part, 16)
        && val > 0
        && val <= 0xFF
        && is_valid_hotkey_main_virtual_key(val)
    {
        return Some(val);
    }

    None
}

/// 纯函数：判断虚拟键码是否为 Windows 保留 / 未分配 / 合成掩码虚键。
/// 重点覆盖 `0xE8`、`0xFC` (`VK_NONAME`)、`0xE7` (`VK_PACKET`) 及 `0xFF` 等未分配/保留区间。
pub const fn is_reserved_or_unassigned_virtual_key(vk: u32) -> bool {
    if vk == 0x00 || vk > 0xFF {
        return true;
    }
    matches!(
        vk,
        0x07
            | 0x0A..=0x0B
            | 0x0E..=0x0F
            | 0x16
            | 0x1A
            | 0x3A..=0x40
            | 0x5E
            | 0x88..=0x8F
            | 0x97..=0x9F
            | 0xB8..=0xB9
            | 0xC1..=0xDA
            | 0xE0
            | 0xE7
            | 0xE8
            | 0xFC..=0xFF
    )
}

/// 纯函数：判断虚拟键码是否可作为快捷键的合法主键（排除空键、鼠标按钮、修饰键本体与所有保留虚键）。
pub const fn is_valid_hotkey_main_virtual_key(vk: u32) -> bool {
    if is_reserved_or_unassigned_virtual_key(vk) {
        return false;
    }
    if vk >= VK_LBUTTON && vk <= VK_XBUTTON2 {
        return false;
    }
    if vk == VK_SHIFT
        || vk == VK_CONTROL
        || vk == VK_MENU
        || vk == VK_LWIN
        || vk == VK_RWIN
        || (vk >= VK_LSHIFT && vk <= VK_RMENU)
    {
        return false;
    }
    true
}

/// 纯函数：判断虚拟键码是否属于无修饰键即可安全全局绑定的独立功能键/控制键/媒体键。
pub const fn is_safe_standalone_virtual_key(vk: u32) -> bool {
    if vk >= VK_F1 && vk <= VK_F24 {
        return true;
    }
    matches!(
        vk,
        VK_SNAPSHOT
            | VK_PAUSE
            | VK_SCROLL
            | VK_INSERT
            | VK_NUMLOCK
            | VK_MULTIPLY
            | VK_ADD
            | VK_SUBTRACT
            | VK_DIVIDE
            | VK_DECIMAL
            | VK_VOLUME_MUTE
            | VK_VOLUME_DOWN
            | VK_VOLUME_UP
            | VK_MEDIA_NEXT_TRACK
            | VK_MEDIA_PREV_TRACK
            | VK_MEDIA_STOP
            | VK_MEDIA_PLAY_PAUSE
    )
}

/// 纯函数：判断虚拟键码是否为键盘 OEM 标点符号键。
pub const fn is_oem_punctuation_virtual_key(vk: u32) -> bool {
    matches!(
        vk,
        VK_OEM_1
            | VK_OEM_PLUS
            | VK_OEM_COMMA
            | VK_OEM_MINUS
            | VK_OEM_PERIOD
            | VK_OEM_2
            | VK_OEM_3
            | VK_OEM_4
            | VK_OEM_5
            | VK_OEM_6
            | VK_OEM_7
            | VK_OEM_8
            | VK_OEM_102
    )
}

/// 纯函数：判断是否为「纯 Shift + 字母/数字/小键盘数字/空格/OEM 标点」高危组合。
pub const fn is_dangerous_shift_chord(modifiers: u32, vk: u32, is_double_tap: bool) -> bool {
    if is_double_tap || vk == 0 {
        return false;
    }
    let mods = modifiers & !WIN_MOD_NOREPEAT;
    if mods != WIN_MOD_SHIFT {
        return false;
    }
    let is_letter = vk >= b'A' as u32 && vk <= b'Z' as u32;
    let is_digit = vk >= b'0' as u32 && vk <= b'9' as u32;
    let is_numpad = vk >= VK_NUMPAD0 && vk <= VK_NUMPAD9;
    let is_space = vk == VK_SPACE;
    is_letter || is_digit || is_numpad || is_space || is_oem_punctuation_virtual_key(vk)
}

/// 纯函数：校验热键是否满足“可全局绑定不锁死常规打字”安全基线。
pub const fn is_safe_hotkey_chord(
    modifiers: u32,
    vk: u32,
    is_double_tap: bool,
    allow_dangerous_common: bool,
) -> bool {
    if is_double_tap {
        let mods = modifiers & !WIN_MOD_NOREPEAT;
        return vk == 0
            && (mods == WIN_MOD_CONTROL || mods == WIN_MOD_ALT || mods == WIN_MOD_SHIFT);
    }
    if vk == 0 {
        return true;
    }
    if !is_valid_hotkey_main_virtual_key(vk) {
        return false;
    }
    let mods = modifiers & !WIN_MOD_NOREPEAT;
    if (mods & (WIN_MOD_CONTROL | WIN_MOD_ALT | WIN_MOD_WIN)) != 0 {
        return true;
    }
    if is_safe_standalone_virtual_key(vk) {
        return true;
    }
    allow_dangerous_common && is_dangerous_shift_chord(mods, vk, false)
}

/// 纯函数：按统一 3 级安全分级矩阵判定热键安全级别。
pub const fn classify_hotkey_safety(
    modifiers: u32,
    vk: u32,
    is_double_tap: bool,
) -> HotkeySafetyLevel {
    if is_double_tap || vk == 0 {
        return HotkeySafetyLevel::Safe;
    }
    if !is_valid_hotkey_main_virtual_key(vk) {
        return HotkeySafetyLevel::HardBlocked;
    }

    let mods = modifiers & !WIN_MOD_NOREPEAT;
    let has_ctrl = (mods & WIN_MOD_CONTROL) != 0;
    let has_alt = (mods & WIN_MOD_ALT) != 0;
    let has_win = (mods & WIN_MOD_WIN) != 0;

    // 1. HardBlocked：绝对禁止全局绑定的系统生命线保留键
    if mods == WIN_MOD_WIN && vk == b'L' as u32 {
        return HotkeySafetyLevel::HardBlocked;
    }
    if has_ctrl && has_alt && !has_win && vk == VK_DELETE {
        return HotkeySafetyLevel::HardBlocked;
    }
    if mods == WIN_MOD_ALT && vk == VK_TAB {
        return HotkeySafetyLevel::HardBlocked;
    }
    if mods == (WIN_MOD_CONTROL | WIN_MOD_SHIFT) && vk == VK_ESCAPE {
        return HotkeySafetyLevel::HardBlocked;
    }
    if mods == WIN_MOD_ALT && vk == VK_F4 {
        return HotkeySafetyLevel::HardBlocked;
    }

    // 2. DangerousCommon：单 Ctrl + 通用编辑键 / 纯 Shift+打字键 / 裸字母数字空格
    if mods == WIN_MOD_CONTROL
        && matches!(
            vk,
            x if x == b'A' as u32
                || x == b'C' as u32
                || x == b'F' as u32
                || x == b'N' as u32
                || x == b'P' as u32
                || x == b'R' as u32
                || x == b'S' as u32
                || x == b'T' as u32
                || x == b'V' as u32
                || x == b'W' as u32
                || x == b'X' as u32
                || x == b'Y' as u32
                || x == b'Z' as u32
                || x == VK_TAB
                || x == VK_RETURN
                || x == VK_BACK
        )
    {
        return HotkeySafetyLevel::DangerousCommon;
    }

    if is_dangerous_shift_chord(mods, vk, false) {
        return HotkeySafetyLevel::DangerousCommon;
    }

    if !has_ctrl && !has_alt && !has_win {
        let is_letter = vk >= b'A' as u32 && vk <= b'Z' as u32;
        let is_digit = vk >= b'0' as u32 && vk <= b'9' as u32;
        if is_letter || is_digit || vk == VK_SPACE {
            return HotkeySafetyLevel::DangerousCommon;
        }
    }

    HotkeySafetyLevel::Safe
}

/// 按热键名判定会话武装域（录屏控制键仅在录屏期间武装）。
pub fn hotkey_arm_scope_for_name(name: &str) -> HotkeyArmScope {
    if matches!(
        name,
        "Record Pause" | "Record Snapshot" | "Mute System Audio" | "Mute Microphone"
    ) {
        HotkeyArmScope::WhileRecording
    } else {
        HotkeyArmScope::Always
    }
}

/// 判断热键在当前录屏态下是否应武装。
#[inline]
pub const fn hotkey_should_be_armed(scope: HotkeyArmScope, recording_active: bool) -> bool {
    matches!(scope, HotkeyArmScope::Always) || recording_active
}

/// 判断是否为 VS Code / Cursor / Antigravity 等编辑器的命令面板组合键 (`Ctrl+Shift+P`)。
#[inline]
pub const fn is_editor_command_palette_chord(modifiers: u32, vk: u32) -> bool {
    let chord = modifiers & !WIN_MOD_NOREPEAT;
    chord == (WIN_MOD_CONTROL | WIN_MOD_SHIFT) && vk == b'P' as u32
}

/// 判断是否落入主流高频前台应用（浏览器/IDE/系统）的黄金快捷键领地。
pub const fn is_mainstream_app_conflict_chord(
    modifiers: u32,
    vk: u32,
    is_double_tap: bool,
) -> bool {
    if is_double_tap || vk == 0 {
        return false;
    }
    let chord = modifiers & !WIN_MOD_NOREPEAT;
    if chord != (WIN_MOD_CONTROL | WIN_MOD_SHIFT) {
        return false;
    }
    vk == b'R' as u32
        || vk == b'O' as u32
        || vk == b'P' as u32
        || vk == b'T' as u32
        || vk == b'N' as u32
        || vk == b'I' as u32
        || vk == b'S' as u32
        || vk == b'F' as u32
        || vk == b'C' as u32
        || vk == b'V' as u32
}

/// 判定组合键是否允许开启单条显式「强制钩子接管」：绝不绕过 `HardBlocked` 与裸单字母/数字/空格/标点。
pub const fn can_use_force_hook_override(
    modifiers: u32,
    vk: u32,
    is_double_tap: bool,
    allow_dangerous_common: bool,
) -> bool {
    if !is_double_tap && vk == 0 {
        return false;
    }
    if !is_safe_hotkey_chord(modifiers, vk, is_double_tap, allow_dangerous_common) {
        return false;
    }
    !matches!(
        classify_hotkey_safety(modifiers, vk, is_double_tap),
        HotkeySafetyLevel::HardBlocked
    )
}

/// 结合用户显式请求与安全基线，判定该热键绑定时是否应优先走高优底层钩子接管。
pub const fn should_prefer_force_hook_binding(
    force_hook_requested: bool,
    modifiers: u32,
    vk: u32,
    is_double_tap: bool,
    allow_dangerous_common: bool,
) -> bool {
    force_hook_requested
        && can_use_force_hook_override(modifiers, vk, is_double_tap, allow_dangerous_common)
}

/// 判断是否应视为外部冲突（会话外主动卸下的热键不是冲突）。
#[inline]
pub const fn hotkey_looks_externally_conflicted(
    has_key: bool,
    armed: bool,
    registered: bool,
) -> bool {
    has_key && armed && !registered
}

/// 截图/录屏/贴图族热键名单单一事实源。
pub const CAPTURE_FAMILY_HOTKEY_NAMES: &[&str] = &[
    "Screenshot",
    "Repeat Last Capture",
    "Quick Fullscreen Capture",
    "Quick Window Capture",
    "Quick Pin Capture",
    "Quick Copy Capture",
    "Quick OCR Capture",
    "Quick Translate Capture",
    "Delayed Capture",
    "OCR",
    "Pin Paste",
    "Pin Toggle",
    "Pin Undo Close",
    "Pin Hide All",
    "Pin Arrange",
    "Record",
    "Quick Fullscreen Record",
];

/// 判断热键名称是否属于截图/录屏/贴图族。
pub fn is_capture_family_hotkey_name(name: &str) -> bool {
    CAPTURE_FAMILY_HOTKEY_NAMES.contains(&name)
}

/// 纯策略判定：指定热键在当前全屏 4 级挂起粒度与双表豁免标记下是否应当物理挂起。
pub fn should_suspend_entry_for_fullscreen(
    name: &str,
    def: &HotkeyDef,
    scope: FullscreenSuspendScope,
    is_exempt: bool,
) -> bool {
    if scope == FullscreenSuspendScope::None || def.is_empty() {
        return false;
    }
    if is_exempt {
        return false;
    }
    if scope == FullscreenSuspendScope::StrictAll {
        return true;
    }
    let has_modifiers = !def.modifiers.is_empty() && !def.is_double_tap();
    if scope == FullscreenSuspendScope::BareSingleKeysOnly {
        return !has_modifiers;
    }
    // SmartFullscreen：保留带修饰键的截图/录屏/贴图族热键，挂起其余热键
    !(is_capture_family_hotkey_name(name) && has_modifiers)
}

/// 判断热键名称是否为剪贴板历史呼出命令（兼容正式注册名与别名）。
#[inline]
pub fn is_clipboard_history_hotkey_name(hotkey_name: &str) -> bool {
    matches!(hotkey_name, "Toggle Clipboard" | "Clipboard History")
}

/// 截图/贴图覆盖层活跃期间的精细热键放行裁决：
/// - 保留 `"recording"` 作用域控制键；
/// - 当文字标注输入子模态 (`capture_text_editing_active == true`) 时，精细放行剪贴板历史快捷键；
/// - 其余非录屏全局热键一律挂起防截胡。
pub fn should_suspend_hotkey_during_capture_modal(
    scope: &str,
    hotkey_name: &str,
    capture_text_editing_active: bool,
) -> bool {
    if scope == "recording" {
        return false;
    }
    if capture_text_editing_active && is_clipboard_history_hotkey_name(hotkey_name) {
        return false;
    }
    true
}

/// 全局热键期望绑定态判定输入（5 路正交挂起源单一事实源）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HotkeyDesiredBindInput {
    pub feature_enabled: bool,
    pub armed: bool,
    pub has_key: bool,
    pub has_internal_conflict: bool,
    pub suspended_by_pause: bool,
    pub suspended_by_remote: bool,
    pub suspended_by_fullscreen: bool,
    pub suspended_by_capture_modal: bool,
    pub suspended_by_app: bool,
}

/// 纯函数：判断 5 路正交挂起源中是否存在任一激活项。
#[inline]
pub const fn hotkey_is_any_suspended(input: &HotkeyDesiredBindInput) -> bool {
    input.suspended_by_pause
        || input.suspended_by_remote
        || input.suspended_by_fullscreen
        || input.suspended_by_capture_modal
        || input.suspended_by_app
}

/// 纯函数：期望状态单一事实源——判定某条热键当前是否理应持有 OS 绑定。
#[inline]
pub const fn hotkey_should_be_bound(input: &HotkeyDesiredBindInput) -> bool {
    input.feature_enabled
        && input.armed
        && input.has_key
        && !input.has_internal_conflict
        && !hotkey_is_any_suspended(input)
}

/// 按 0-based 重试序号返回下一次有界退避延迟（毫秒）；超出 3 轮返回 0 表示停止自动重试。
#[inline]
pub const fn next_hotkey_reconcile_backoff_ms(retry_attempt: u32) -> u32 {
    if (retry_attempt as usize) < HOTKEY_RECONCILE_BACKOFF_MS.len() {
        HOTKEY_RECONCILE_BACKOFF_MS[retry_attempt as usize]
    } else {
        0
    }
}

/// 判定是否为需要强制由 `WH_KEYBOARD_LL` 原子接管的系统保留空格组合键 (`Alt+Space` / `Ctrl+Space`)。
pub const fn is_system_reserved_space_hotkey(def: &HotkeyDef) -> bool {
    if def.is_double_tap() || def.virtual_key != VK_SPACE {
        return false;
    }
    let mods = def.modifiers.bits();
    let is_alt_space = mods == WIN_MOD_ALT;
    let is_ctrl_space =
        (mods & WIN_MOD_CONTROL) != 0 && (mods & (WIN_MOD_ALT | WIN_MOD_WIN)) == 0;
    is_alt_space || is_ctrl_space
}

/// 判定是否为无修饰键的独立功能键/媒体键。
#[inline]
pub const fn is_single_function_key(def: &HotkeyDef) -> bool {
    def.modifiers.is_empty() && !def.is_double_tap() && is_safe_standalone_virtual_key(def.virtual_key)
}

/// 判定热键在 `RegisterHotKey` 失败或策略需要时是否允许由底层键盘钩子接管。
pub const fn can_fallback_to_hook(def: &HotkeyDef, allow_dangerous_common: bool) -> bool {
    if !def.is_safe(allow_dangerous_common) {
        return false;
    }
    if def.is_double_tap() || def.has_side_constraint() {
        return true;
    }
    if allow_dangerous_common
        && is_dangerous_shift_chord(def.modifiers.bits(), def.virtual_key, false)
    {
        return true;
    }
    if is_single_function_key(def) {
        return true;
    }
    if is_system_reserved_space_hotkey(def) {
        return true;
    }
    if def.virtual_key == crate::constants::VK_F12 || def.virtual_key == VK_SNAPSHOT {
        return true;
    }
    (def.modifiers.bits() & WIN_MOD_WIN) != 0
}

/// 判定在原生录键通道 (`WH_KEYBOARD_LL`) 下是否应直接截获当前非修饰按键的 KeyDown。
pub const fn should_native_capture_hotkey_down(
    vk: u32,
    has_ctrl: bool,
    has_alt: bool,
    has_shift: bool,
    has_win: bool,
    allow_system_combos: bool,
    solo_safe_without_mods: bool,
) -> bool {
    if !is_valid_hotkey_main_virtual_key(vk) {
        return false;
    }
    let is_win_lock = has_win && vk == b'L' as u32 && !has_ctrl && !has_alt && !has_shift;
    let is_sas = vk == VK_DELETE && has_ctrl && has_alt;
    if is_win_lock || is_sas {
        return false;
    }
    let is_system_action_combo = allow_system_combos
        && !has_win
        && ((vk == VK_ESCAPE && has_ctrl)
            || ((vk == VK_TAB || vk == VK_ESCAPE) && has_alt && !has_ctrl));
    let is_print_screen_combo = vk == VK_SNAPSHOT;
    let is_space_system_combo =
        vk == VK_SPACE && !has_win && ((has_ctrl && !has_alt) || (has_alt && !has_ctrl));
    let is_solo_safe = !has_ctrl && !has_alt && !has_shift && !has_win && solo_safe_without_mods;

    has_win
        || is_system_action_combo
        || is_print_screen_combo
        || is_space_system_combo
        || is_solo_safe
}

/// 规范化进程名：提取纯文件名并转小写 ASCII。
pub fn normalize_process_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let base = trimmed
        .rsplit_once(['\\', '/'])
        .map_or(trimmed, |(_, file)| file);
    base.to_ascii_lowercase()
}

/// 判断当前前台进程是否命中全局或单条热键避让名单。
pub fn is_process_excluded(
    active_process_lower: &str,
    global_exclusions: &[String],
    per_hotkey_exclusions: &[String],
) -> bool {
    let active = normalize_process_name(active_process_lower);
    if active.is_empty() {
        return false;
    }
    let matches_entry = |entry: &String| -> bool {
        let norm = normalize_process_name(entry);
        if norm.is_empty() {
            return false;
        }
        if active == norm {
            return true;
        }
        if !norm.contains('.') && active == format!("{norm}.exe") {
            return true;
        }
        false
    };
    global_exclusions.iter().any(matches_entry) || per_hotkey_exclusions.iter().any(matches_entry)
}

/// 判断配置的搜索预览快捷键是否应从历史旧默认 `"Alt+Space"` 平滑迁移至 `"Alt+P"`。
pub fn should_migrate_legacy_search_preview_shortcut(
    configured_shortcut: &str,
    toggle_search_shortcut: &str,
    has_explicit_custom_flag: bool,
) -> bool {
    if has_explicit_custom_flag {
        return false;
    }
    let clean_preview = configured_shortcut.trim();
    if !clean_preview.eq_ignore_ascii_case(LEGACY_DEFAULT_SEARCH_PREVIEW_SHORTCUT) {
        return false;
    }
    let clean_toggle = toggle_search_shortcut.trim();
    clean_toggle.is_empty()
        || clean_toggle.eq_ignore_ascii_case(LEGACY_DEFAULT_SEARCH_PREVIEW_SHORTCUT)
}

/// 解析生效的搜索预览快捷键字符串。
pub fn resolve_effective_search_preview_shortcut(
    configured_shortcut: &str,
    toggle_search_shortcut: &str,
    has_explicit_custom_flag: bool,
) -> String {
    if should_migrate_legacy_search_preview_shortcut(
        configured_shortcut,
        toggle_search_shortcut,
        has_explicit_custom_flag,
    ) {
        DEFAULT_SEARCH_PREVIEW_SHORTCUT.to_string()
    } else {
        configured_shortcut.trim().to_string()
    }
}

/// 将单组合热键无损编码为 64-bit 原子整数，供 1000Hz `WH_KEYBOARD_LL` 零锁读取。
pub const fn pack_atomic_hotkey(def: &HotkeyDef) -> u64 {
    if def.double_tap || def.virtual_key == 0 {
        return 0;
    }
    let vk_bits = (def.virtual_key & 0xFFFF) as u64;
    let mod_bits = (def.modifiers.bits() & 0xFFFF) as u64;
    1u64 | (vk_bits << 1) | (mod_bits << 17)
}

/// 从 64-bit 原子整数无损解码为 `HotkeyDef`。
pub const fn unpack_atomic_hotkey(packed: u64) -> HotkeyDef {
    if (packed & 1u64) == 0 {
        return HotkeyDef {
            modifiers: ModKey::NONE,
            virtual_key: 0,
            double_tap: false,
            mod_side_mask: 0,
        };
    }
    HotkeyDef {
        modifiers: ModKey(((packed >> 17) & 0xFFFF) as u32),
        virtual_key: ((packed >> 1) & 0xFFFF) as u32,
        double_tap: false,
        mod_side_mask: 0,
    }
}

/// 比较 64-bit 原子热键与当前实时按键 `(vk_code, mods)` 是否精确匹配。
pub const fn matches_packed_hotkey(packed: u64, vk_code: u32, mods: ModKey) -> bool {
    if (packed & 1u64) == 0 {
        return false;
    }
    let expected_vk = ((packed >> 1) & 0xFFFF) as u32;
    let expected_mods = ((packed >> 17) & 0xFFFF) as u32;
    expected_vk != 0 && vk_code == expected_vk && mods.bits() == expected_mods
}

/// 搜索窗口 & QuickLook 上下文预览热键裁决结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchPreviewKeyDecision {
    PassThrough = 0,
    HideQuickLook = 1,
    TriggerSearchPreview = 2,
}

/// 搜索窗口 & QuickLook 上下文预览热键裁决上下文。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SearchPreviewDecisionContext {
    pub capture_overlay_visible: bool,
    pub quick_switch_active: bool,
    pub preview_key_matches: bool,
    pub quick_look_visible: bool,
    pub quick_look_pinned: bool,
    pub quick_look_foreground: bool,
    pub search_foreground: bool,
}

/// 纯函数裁决搜索/QuickLook 活跃期上下文预览热键的拦截优先级。
pub const fn resolve_search_preview_key_decision(
    ctx: &SearchPreviewDecisionContext,
) -> SearchPreviewKeyDecision {
    if ctx.capture_overlay_visible || ctx.quick_switch_active || !ctx.preview_key_matches {
        return SearchPreviewKeyDecision::PassThrough;
    }
    if ctx.quick_look_visible
        && (!ctx.quick_look_pinned || ctx.quick_look_foreground || ctx.search_foreground)
    {
        return SearchPreviewKeyDecision::HideQuickLook;
    }
    if ctx.search_foreground {
        return SearchPreviewKeyDecision::TriggerSearchPreview;
    }
    SearchPreviewKeyDecision::PassThrough
}

/// 剪贴板悬浮窗上下文贴图 (`Pin Paste`) 裁决。
pub const fn should_consume_contextual_pin_paste(
    clipboard_visible: bool,
    clipboard_pinned: bool,
    clipboard_foreground: bool,
    active_selected_image_id: u64,
) -> bool {
    if !clipboard_visible || active_selected_image_id == 0 {
        return false;
    }
    !clipboard_pinned || clipboard_foreground
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::{VK_F1, VK_F3, VK_NONAME, VK_PACKET, VK_START_MENU_MASK};

    #[test]
    fn hotkey_safety_three_tiers_and_reserved_vks() {
        // HardBlocked 生命线
        assert_eq!(
            classify_hotkey_safety(WIN_MOD_WIN, b'L' as u32, false),
            HotkeySafetyLevel::HardBlocked
        );
        assert_eq!(
            classify_hotkey_safety(WIN_MOD_CONTROL | WIN_MOD_ALT, VK_DELETE, false),
            HotkeySafetyLevel::HardBlocked
        );
        assert_eq!(
            classify_hotkey_safety(WIN_MOD_ALT, VK_TAB, false),
            HotkeySafetyLevel::HardBlocked
        );
        assert_eq!(
            classify_hotkey_safety(WIN_MOD_CONTROL | WIN_MOD_SHIFT, VK_ESCAPE, false),
            HotkeySafetyLevel::HardBlocked
        );
        assert_eq!(
            classify_hotkey_safety(WIN_MOD_ALT, VK_F4, false),
            HotkeySafetyLevel::HardBlocked
        );
        // 保留虚键 0xE8 / 0xFC / 0xE7 / 0xFF 全部 HardBlocked 且不可解析
        for reserved in [VK_START_MENU_MASK, VK_NONAME, VK_PACKET, 0xFF] {
            assert!(is_reserved_or_unassigned_virtual_key(reserved));
            assert!(!is_valid_hotkey_main_virtual_key(reserved));
            assert_eq!(
                classify_hotkey_safety(WIN_MOD_CONTROL, reserved, false),
                HotkeySafetyLevel::HardBlocked
            );
            assert!(HotkeyDef::from_str_def(&format!("Ctrl+0x{reserved:02X}")).is_none());
        }

        // DangerousCommon
        assert_eq!(
            classify_hotkey_safety(WIN_MOD_CONTROL, b'C' as u32, false),
            HotkeySafetyLevel::DangerousCommon
        );
        assert_eq!(
            classify_hotkey_safety(WIN_MOD_SHIFT, b'V' as u32, false),
            HotkeySafetyLevel::DangerousCommon
        );
        assert_eq!(
            classify_hotkey_safety(WIN_MOD_NONE, b'A' as u32, false),
            HotkeySafetyLevel::DangerousCommon
        );

        // Safe
        assert_eq!(
            classify_hotkey_safety(WIN_MOD_CONTROL | WIN_MOD_ALT, b'A' as u32, false),
            HotkeySafetyLevel::Safe
        );
        assert_eq!(
            classify_hotkey_safety(WIN_MOD_NONE, VK_F1, false),
            HotkeySafetyLevel::Safe
        );
        assert_eq!(
            classify_hotkey_safety(WIN_MOD_CONTROL, 0, true),
            HotkeySafetyLevel::Safe
        );
    }

    #[test]
    fn force_hook_never_bypasses_hard_blocked_or_bare_typing_keys() {
        // HardBlocked 绝对不允许强制钩子接管
        assert!(!should_prefer_force_hook_binding(
            true,
            WIN_MOD_WIN,
            b'L' as u32,
            false,
            true
        ));
        assert!(!should_prefer_force_hook_binding(
            true,
            WIN_MOD_ALT,
            VK_F4,
            false,
            true
        ));
        assert!(!should_prefer_force_hook_binding(
            true,
            WIN_MOD_CONTROL,
            VK_START_MENU_MASK,
            false,
            true
        ));
        // 裸单字母/数字/空格即使 allow_dangerous_common=true 也绝不允许
        assert!(!should_prefer_force_hook_binding(
            true,
            WIN_MOD_NONE,
            b'A' as u32,
            false,
            true
        ));
        assert!(!should_prefer_force_hook_binding(
            true,
            WIN_MOD_NONE,
            VK_SPACE,
            false,
            true
        ));
        // 安全组合键与独立功能键允许
        assert!(should_prefer_force_hook_binding(
            true,
            WIN_MOD_CONTROL | WIN_MOD_ALT,
            b'A' as u32,
            false,
            false
        ));
        assert!(should_prefer_force_hook_binding(
            true,
            WIN_MOD_NONE,
            VK_F3,
            false,
            false
        ));
    }

    #[test]
    fn arm_scope_and_five_way_orthogonal_suspension_invariants() {
        assert_eq!(
            hotkey_arm_scope_for_name("Record Pause"),
            HotkeyArmScope::WhileRecording
        );
        assert_eq!(
            hotkey_arm_scope_for_name("Mute Microphone"),
            HotkeyArmScope::WhileRecording
        );
        assert_eq!(
            hotkey_arm_scope_for_name("Screenshot"),
            HotkeyArmScope::Always
        );
        assert!(!hotkey_should_be_armed(
            HotkeyArmScope::WhileRecording,
            false
        ));
        assert!(hotkey_should_be_armed(HotkeyArmScope::WhileRecording, true));

        let base = HotkeyDesiredBindInput {
            feature_enabled: true,
            armed: true,
            has_key: true,
            has_internal_conflict: false,
            suspended_by_pause: false,
            suspended_by_remote: false,
            suspended_by_fullscreen: false,
            suspended_by_capture_modal: false,
            suspended_by_app: false,
        };
        assert!(hotkey_should_be_bound(&base));

        // 任一挂起源激活均必须阻止绑定
        for i in 0..5 {
            let mut s = base;
            match i {
                0 => s.suspended_by_pause = true,
                1 => s.suspended_by_remote = true,
                2 => s.suspended_by_fullscreen = true,
                3 => s.suspended_by_capture_modal = true,
                _ => s.suspended_by_app = true,
            }
            assert!(hotkey_is_any_suspended(&s));
            assert!(!hotkey_should_be_bound(&s));
        }

        // 3 轮退避阶梯校验
        assert_eq!(next_hotkey_reconcile_backoff_ms(0), 300);
        assert_eq!(next_hotkey_reconcile_backoff_ms(1), 1200);
        assert_eq!(next_hotkey_reconcile_backoff_ms(2), 3000);
        assert_eq!(next_hotkey_reconcile_backoff_ms(3), 0);
    }

    #[test]
    fn fullscreen_four_levels_and_capture_modal_text_editing_policy() {
        let f1 = HotkeyDef::new(ModKey::NONE, VK_F1);
        let ctrl_alt_a = HotkeyDef::new(ModKey::CTRL | ModKey::ALT, b'A' as u32);

        assert!(!should_suspend_entry_for_fullscreen(
            "Screenshot",
            &f1,
            FullscreenSuspendScope::None,
            false
        ));
        // BareSingleKeysOnly：裸 F1 挂起，带修饰组合放行
        assert!(should_suspend_entry_for_fullscreen(
            "Screenshot",
            &f1,
            FullscreenSuspendScope::BareSingleKeysOnly,
            false
        ));
        assert!(!should_suspend_entry_for_fullscreen(
            "Toggle Search",
            &ctrl_alt_a,
            FullscreenSuspendScope::BareSingleKeysOnly,
            false
        ));
        // SmartFullscreen：带修饰的截图族放行，非截图族挂起
        assert!(!should_suspend_entry_for_fullscreen(
            "Screenshot",
            &ctrl_alt_a,
            FullscreenSuspendScope::SmartFullscreen,
            false
        ));
        assert!(should_suspend_entry_for_fullscreen(
            "Toggle Search",
            &ctrl_alt_a,
            FullscreenSuspendScope::SmartFullscreen,
            false
        ));
        // StrictAll：非豁免全挂，显式豁免放行
        assert!(should_suspend_entry_for_fullscreen(
            "Screenshot",
            &ctrl_alt_a,
            FullscreenSuspendScope::StrictAll,
            false
        ));
        assert!(!should_suspend_entry_for_fullscreen(
            "Screenshot",
            &ctrl_alt_a,
            FullscreenSuspendScope::StrictAll,
            true
        ));

        // 截屏模态：recording 始终保留；文字标注子模态精细放行剪贴板历史
        assert!(!should_suspend_hotkey_during_capture_modal(
            "recording",
            "Record Pause",
            false
        ));
        assert!(should_suspend_hotkey_during_capture_modal(
            "global",
            "Toggle Clipboard",
            false
        ));
        assert!(!should_suspend_hotkey_during_capture_modal(
            "global",
            "Toggle Clipboard",
            true
        ));
        assert!(should_suspend_hotkey_during_capture_modal(
            "global",
            "Toggle Search",
            true
        ));
    }

    #[test]
    fn hotkey_def_parse_format_and_side_mask_roundtrip() {
        let def = HotkeyDef::from_str_def("LAlt+Space").expect("parse LAlt+Space");
        assert!(def.has_side_constraint());
        assert_eq!(def.to_display_string(), "LAlt+Space");
        assert!(def.matches_physical_mod_bits(MOD_SIDE_BIT_LALT));
        assert!(!def.matches_physical_mod_bits(MOD_SIDE_BIT_RALT));

        let dt = HotkeyDef::from_str_def("Ctrl+Ctrl").expect("parse Ctrl+Ctrl");
        assert!(dt.is_double_tap());
        assert_eq!(dt.to_display_string(), "Double+Ctrl");

        let num_plus = HotkeyDef::from_str_def("Ctrl+Shift+Num+").expect("parse Num+");
        assert_eq!(num_plus.virtual_key, VK_ADD);
        assert_eq!(num_plus.to_display_string(), "Ctrl+Shift+Num+");
    }
}
