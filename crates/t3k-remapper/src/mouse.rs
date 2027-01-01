//! 统一鼠标按键重映射状态机 (`MouseRemapStateMachine`)、Raw Input VID/PID 识别与 `"T3RO"` 分层产物合成。
//!
//! 1:1 对照原 C++ `src/keyboard_remapper/MouseRemapper.{h,cpp}`：
//! - 支持中键 / 侧键 X1 / 侧键 X2 / 横向倾轮 (`tilt_left` / `tilt_right`)；
//! - 支持修饰键 (`ctrl` / `alt` / `shift`) + 单击 / 双击 / 长按 + 分应用白/黑名单 + 设备 VID/PID 过滤；
//! - Tools3000 自身进程与交互浮层绝对豁免拦截与中键自动滚动屏蔽；
//! - 输出键盘按键/组合键统一打 `"T3RO"` (`TAG_REMAPPER_OUTPUT`) 分层产物标记。

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_logging::t3k_info;

use crate::constants::{
    DEFAULT_MOUSE_DOUBLE_CLICK_MS, DEFAULT_MOUSE_LONG_PRESS_MS, MAX_MOUSE_DOUBLE_CLICK_MS,
    MAX_MOUSE_LONG_PRESS_MS, MIN_MOUSE_DOUBLE_CLICK_MS, MIN_MOUSE_LONG_PRESS_MS, MOUSE_MOD_ALL,
    MOUSE_MOD_ALT, MOUSE_MOD_CTRL, MOUSE_MOD_SHIFT, TAG_REMAPPER_OUTPUT, WM_MBUTTONDOWN_MSG,
    WM_MBUTTONUP_MSG, WM_MOUSEHWHEEL_MSG, WM_XBUTTONDOWN_MSG, WM_XBUTTONUP_MSG, XBUTTON1_ID,
    XBUTTON2_ID,
};
use crate::key_codec::{
    TaggedKeySynthesis, normalize_exe_base_lower, parse_combo_string, parse_key_name_to_vk,
};

/// 鼠标按键枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseRemapButton {
    #[default]
    None,
    Middle,
    X1,
    X2,
    TiltLeft,
    TiltRight,
}

impl MouseRemapButton {
    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "middle" | "mbutton" | "mouse3" => Self::Middle,
            "x1" | "xbutton1" | "mouse4" | "back" => Self::X1,
            "x2" | "xbutton2" | "mouse5" | "forward" => Self::X2,
            "tilt_left" | "tiltleft" | "hwheel_left" | "wheel_left" => Self::TiltLeft,
            "tilt_right" | "tiltright" | "hwheel_right" | "wheel_right" => Self::TiltRight,
            _ => Self::None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Middle => "middle",
            Self::X1 => "x1",
            Self::X2 => "x2",
            Self::TiltLeft => "tilt_left",
            Self::TiltRight => "tilt_right",
            Self::None => "",
        }
    }

    fn slot_index(self) -> Option<usize> {
        match self {
            Self::Middle => Some(0),
            Self::X1 => Some(1),
            Self::X2 => Some(2),
            _ => None,
        }
    }
}

/// 鼠标触发手势模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseTriggerMode {
    #[default]
    Click,
    DoubleClick,
    LongPress,
}

impl MouseTriggerMode {
    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "double_click" | "doubleclick" | "double" => Self::DoubleClick,
            "long_press" | "longpress" | "hold" => Self::LongPress,
            _ => Self::Click,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Click => "click",
            Self::DoubleClick => "double_click",
            Self::LongPress => "long_press",
        }
    }
}

/// 鼠标规则应用作用域。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseAppScopeMode {
    #[default]
    All,
    Whitelist,
    Blacklist,
}

impl MouseAppScopeMode {
    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "whitelist" | "include" | "only" => Self::Whitelist,
            "blacklist" | "exclude" => Self::Blacklist,
            _ => Self::All,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Whitelist => "whitelist",
            Self::Blacklist => "blacklist",
        }
    }
}

/// 鼠标映射目标类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseTargetType {
    #[default]
    Disabled,
    Combo,
    Key,
    Builtin,
    Workflow,
    Program,
    Text,
}

impl MouseTargetType {
    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "combo" | "shortcut" | "hotkey" => Self::Combo,
            "key" => Self::Key,
            "builtin" | "command" => Self::Builtin,
            "workflow" => Self::Workflow,
            "program" | "app" => Self::Program,
            "text" => Self::Text,
            _ => Self::Disabled,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::Combo => "combo",
            Self::Key => "key",
            Self::Builtin => "builtin",
            Self::Workflow => "workflow",
            Self::Program => "program",
            Self::Text => "text",
        }
    }
}

/// 单条鼠标按键映射规则。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MouseRemapRule {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub button: MouseRemapButton,
    pub modifiers: u8,
    pub trigger_mode: MouseTriggerMode,
    pub long_press_ms: u32,
    pub double_click_ms: u32,
    pub app_scope_mode: MouseAppScopeMode,
    pub apps: Vec<String>,
    pub device_filter: String,
    pub target_type: MouseTargetType,
    pub target_value: String,
    #[serde(default)]
    pub command_param: String,
}

impl Default for MouseRemapRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            button: MouseRemapButton::Middle,
            modifiers: 0,
            trigger_mode: MouseTriggerMode::Click,
            long_press_ms: DEFAULT_MOUSE_LONG_PRESS_MS,
            double_click_ms: DEFAULT_MOUSE_DOUBLE_CLICK_MS,
            app_scope_mode: MouseAppScopeMode::All,
            apps: Vec::new(),
            device_filter: String::new(),
            target_type: MouseTargetType::Disabled,
            target_value: String::new(),
            command_param: String::new(),
        }
    }
}

/// 鼠标映射模块完整配置。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MouseRemapperSettings {
    pub enabled: bool,
    pub suppress_middle_auto_scroll: bool,
    pub suppress_middle_auto_scroll_apps: Vec<String>,
    pub rules: Vec<MouseRemapRule>,
}

/// Raw Input 鼠标设备摘要信息。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MouseDeviceInfo {
    pub raw_path: String,
    pub device_id: String,
    pub vendor_name: String,
    pub display_name: String,
    pub is_active: bool,
}

/// 鼠标钩子上下文快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MouseRemapContext {
    pub modifiers: u8,
    pub foreground_process: String,
    pub active_device_id: String,
    pub active_device_name: String,
    pub now_ms: u64,
    pub target_is_own_process: bool,
}

/// 鼠标映射决策动作类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MouseRemapActionKind {
    #[default]
    None,
    DispatchRule,
    ReplayNativeClick,
    SuppressOnly,
}

/// 鼠标状态机单次事件/定时器裁决结果。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MouseRemapDecision {
    pub consume_event: bool,
    pub action: MouseRemapActionKind,
    pub replay_button: MouseRemapButton,
    pub trigger_modifiers: u8,
    pub matched_rule: Option<MouseRemapRule>,
    pub schedule_timer: bool,
    pub next_timer_deadline_ms: u64,
    /// 当派发规则为 `Key` 或 `Combo` 时，自动生成带 `"T3RO"` (`TAG_REMAPPER_OUTPUT`) 标记的键盘合成序列。
    pub output_key_sequence: Vec<TaggedKeySynthesis>,
    /// 分层产物标记（派发键盘输出时恒为 `TAG_REMAPPER_OUTPUT = 0x5433_524F` `"T3RO"`）。
    pub output_artifact_tag: usize,
}

#[inline]
pub fn clamp_long_press_ms(raw: u32) -> u32 {
    raw.clamp(MIN_MOUSE_LONG_PRESS_MS, MAX_MOUSE_LONG_PRESS_MS)
}

#[inline]
pub fn clamp_double_click_ms(raw: u32) -> u32 {
    raw.clamp(MIN_MOUSE_DOUBLE_CLICK_MS, MAX_MOUSE_DOUBLE_CLICK_MS)
}

pub fn is_own_process_name(process_name: &str) -> bool {
    let norm = normalize_exe_base_lower(process_name);
    matches!(
        norm.as_str(),
        "tools3000.exe"
            | "tools3000_gpuihost.exe"
            | "tools3000_overlay.exe"
            | "tools3000_windowkit.exe"
            | "tools3000_clipboardui.exe"
    )
}

/// 解析鼠标映射 `Program` 目标值（支持纯可执行路径字符串或序列化 JSON 对象 `{path, args, workingDir, hideWindow, runAsAdmin, runMode}`），
/// 供 `t3k-app/src/input_exec.rs` 与 `KeyboardRemapper` 共享统一启动规范。
pub fn parse_mouse_program_target(target_value: &str) -> Option<crate::key_codec::ProgramLaunchSpec> {
    let trimmed = target_value.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with('{')
        && let Ok(val) = serde_json::from_str::<Value>(trimmed)
    {
        return crate::keyboard::parse_program_launch_spec_from_value(&val);
    }
    Some(crate::key_codec::ProgramLaunchSpec {
        path: trimmed.to_string(),
        ..Default::default()
    })
}

pub fn should_exempt_target(is_current_process_window: bool, target_process: &str) -> bool {
    is_current_process_window || is_own_process_name(target_process)
}

pub fn matches_app_scope(mode: MouseAppScopeMode, apps: &[String], fg_process: &str) -> bool {
    match mode {
        MouseAppScopeMode::All => true,
        MouseAppScopeMode::Whitelist => {
            let fg = normalize_exe_base_lower(fg_process);
            !apps.is_empty()
                && !fg.is_empty()
                && apps.iter().any(|a| normalize_exe_base_lower(a) == fg)
        }
        MouseAppScopeMode::Blacklist => {
            let fg = normalize_exe_base_lower(fg_process);
            fg.is_empty() || !apps.iter().any(|a| normalize_exe_base_lower(a) == fg)
        }
    }
}

pub fn matches_device_filter(filter: &str, device_id: &str, device_name: &str) -> bool {
    let f = filter.trim().to_ascii_lowercase();
    if f.is_empty() {
        return true;
    }
    let id_low = device_id.trim().to_ascii_lowercase();
    let name_low = device_name.trim().to_ascii_lowercase();
    if id_low.is_empty() && name_low.is_empty() {
        return false;
    }
    (!id_low.is_empty() && (id_low == f || id_low.contains(&f)))
        || (!name_low.is_empty() && name_low.contains(&f))
}

pub fn should_suppress_middle_auto_scroll(
    settings: &MouseRemapperSettings,
    fg_process: &str,
) -> bool {
    if !settings.suppress_middle_auto_scroll || is_own_process_name(fg_process) {
        return false;
    }
    if settings.suppress_middle_auto_scroll_apps.is_empty() {
        return true;
    }
    let fg = normalize_exe_base_lower(fg_process);
    !fg.is_empty()
        && settings
            .suppress_middle_auto_scroll_apps
            .iter()
            .any(|a| normalize_exe_base_lower(a) == fg)
}

fn lookup_vendor_by_vid(vid: &str) -> &'static str {
    match vid {
        "046D" => "Logitech",
        "1532" => "Razer",
        "045E" => "Microsoft",
        "1B1C" => "Corsair",
        "1038" => "SteelSeries",
        "05AC" => "Apple",
        "413C" => "Dell",
        "03F0" => "HP",
        "0B05" => "ASUS",
        "17EF" => "Lenovo",
        "24AE" => "Rapoo",
        "3434" => "Keychron",
        "0951" => "HyperX",
        "3554" => "VGN / ATK",
        "3710" => "Pulsar",
        _ => "",
    }
}

fn extract_hex_after_prefix(upper: &str, prefix: &str) -> Option<String> {
    let pos = upper.find(prefix)?;
    let rest = &upper[pos + prefix.len()..];
    let tok: String = rest
        .chars()
        .take(8)
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    (tok.len() >= 4).then_some(tok)
}

/// 解析 Raw Input 设备路径提取稳定 `VID_xxxx&PID_yyyy` 与可读厂商摘要。
pub fn parse_device_info_from_path(raw_path: &str) -> MouseDeviceInfo {
    let upper = raw_path.to_ascii_uppercase();
    if let (Some(vid), Some(pid)) = (
        extract_hex_after_prefix(&upper, "VID_"),
        extract_hex_after_prefix(&upper, "PID_"),
    ) {
        let device_id = format!("VID_{vid}&PID_{pid}");
        let vendor = lookup_vendor_by_vid(&vid);
        let display_name = if !vendor.is_empty() {
            format!("{vendor} Mouse ({device_id})")
        } else {
            format!("HID Mouse ({device_id})")
        };
        return MouseDeviceInfo {
            raw_path: raw_path.to_string(),
            device_id,
            vendor_name: vendor.to_string(),
            display_name,
            is_active: false,
        };
    }
    if upper.contains("RDP_MOU") {
        return MouseDeviceInfo {
            raw_path: raw_path.to_string(),
            device_id: "RDP_MOU".to_string(),
            vendor_name: "Microsoft".to_string(),
            display_name: "Remote Desktop Mouse (RDP_MOU)".to_string(),
            is_active: false,
        };
    }
    if upper.contains("SYN") || upper.contains("ELAN") {
        let is_elan = upper.contains("ELAN");
        let vendor = if is_elan { "ELAN" } else { "Synaptics" };
        let id = if is_elan {
            "TOUCHPAD_ELAN"
        } else {
            "TOUCHPAD_SYN"
        };
        return MouseDeviceInfo {
            raw_path: raw_path.to_string(),
            device_id: id.to_string(),
            vendor_name: vendor.to_string(),
            display_name: format!("{vendor} Touchpad"),
            is_active: false,
        };
    }
    let trimmed = upper
        .strip_prefix(r"\\?\")
        .unwrap_or(&upper)
        .split("#{")
        .next()
        .unwrap_or("GENERIC_MOUSE");
    let device_id: String = trimmed.chars().take(48).collect();
    let device_id = if device_id.is_empty() {
        "GENERIC_MOUSE".to_string()
    } else {
        device_id
    };
    MouseDeviceInfo {
        raw_path: raw_path.to_string(),
        display_name: format!("Mouse ({device_id})"),
        device_id,
        vendor_name: "Generic".to_string(),
        is_active: false,
    }
}

/// 为匹配到的鼠标规则生成带 `"T3RO"` (`TAG_REMAPPER_OUTPUT`) 分层标记的按键合成序列。
pub fn synthesize_t3ro_outputs_for_rule(rule: &MouseRemapRule) -> Vec<TaggedKeySynthesis> {
    match rule.target_type {
        MouseTargetType::Key => {
            let vk = parse_key_name_to_vk(&rule.target_value);
            if vk == 0 {
                return Vec::new();
            }
            vec![
                TaggedKeySynthesis::remapped_output(vk, false),
                TaggedKeySynthesis::remapped_output(vk, true),
            ]
        }
        MouseTargetType::Combo => {
            let Some((mods, vk)) = parse_combo_string(&rule.target_value) else {
                return Vec::new();
            };
            let mut mod_vks = Vec::new();
            if (mods & tools3000_kbd_remap_rs::REMAP_MOD_CTRL) != 0 {
                mod_vks.push(tools3000_kbd_remap_rs::VK_LCONTROL);
            }
            if (mods & tools3000_kbd_remap_rs::REMAP_MOD_ALT) != 0 {
                mod_vks.push(tools3000_kbd_remap_rs::VK_LMENU);
            }
            if (mods & tools3000_kbd_remap_rs::REMAP_MOD_SHIFT) != 0 {
                mod_vks.push(tools3000_kbd_remap_rs::VK_LSHIFT);
            }
            if (mods & tools3000_kbd_remap_rs::REMAP_MOD_WIN) != 0 {
                mod_vks.push(tools3000_kbd_remap_rs::VK_LWIN);
            }
            let mut seq = Vec::with_capacity(mod_vks.len() * 2 + 2);
            for &mvk in &mod_vks {
                seq.push(TaggedKeySynthesis::remapped_output(mvk, false));
            }
            seq.push(TaggedKeySynthesis::remapped_output(vk, false));
            seq.push(TaggedKeySynthesis::remapped_output(vk, true));
            for &mvk in mod_vks.iter().rev() {
                seq.push(TaggedKeySynthesis::remapped_output(mvk, true));
            }
            seq
        }
        _ => Vec::new(),
    }
}

#[derive(Default)]
struct MatchedButtonRules<'a> {
    click_rule: Option<&'a MouseRemapRule>,
    double_click_rule: Option<&'a MouseRemapRule>,
    long_press_rule: Option<&'a MouseRemapRule>,
}

impl MatchedButtonRules<'_> {
    fn has_any(&self) -> bool {
        self.click_rule.is_some()
            || self.double_click_rule.is_some()
            || self.long_press_rule.is_some()
    }
}

fn rule_specificity_score(rule: &MouseRemapRule) -> i32 {
    let mut score = 0;
    if !rule.device_filter.is_empty() {
        score += 4;
    }
    match rule.app_scope_mode {
        MouseAppScopeMode::Whitelist => score += 2,
        MouseAppScopeMode::Blacklist => score += 1,
        MouseAppScopeMode::All => {}
    }
    score
}

fn match_rules_for_button<'a>(
    settings: &'a MouseRemapperSettings,
    button: MouseRemapButton,
    modifiers: u8,
    fg_process: &str,
    device_id: &str,
    device_name: &str,
) -> MatchedButtonRules<'a> {
    let mut matched = MatchedButtonRules::default();
    if button == MouseRemapButton::None || is_own_process_name(fg_process) {
        return matched;
    }
    let norm_mods = modifiers & MOUSE_MOD_ALL;
    let mut click_score = -1;
    let mut double_score = -1;
    let mut long_score = -1;

    for rule in &settings.rules {
        if !rule.enabled || rule.button != button || (rule.modifiers & MOUSE_MOD_ALL) != norm_mods {
            continue;
        }
        if !matches_app_scope(rule.app_scope_mode, &rule.apps, fg_process) {
            continue;
        }
        if !matches_device_filter(&rule.device_filter, device_id, device_name) {
            continue;
        }
        let score = rule_specificity_score(rule);
        let eff_mode = if matches!(
            button,
            MouseRemapButton::TiltLeft | MouseRemapButton::TiltRight
        ) {
            MouseTriggerMode::Click
        } else {
            rule.trigger_mode
        };
        match eff_mode {
            MouseTriggerMode::Click if score > click_score => {
                matched.click_rule = Some(rule);
                click_score = score;
            }
            MouseTriggerMode::DoubleClick if score > double_score => {
                matched.double_click_rule = Some(rule);
                double_score = score;
            }
            MouseTriggerMode::LongPress if score > long_score => {
                matched.long_press_rule = Some(rule);
                long_score = score;
            }
            _ => {}
        }
    }
    matched
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum SlotPhase {
    #[default]
    Idle,
    ConsumedClickDown,
    HoldingForLongPress,
    LongPressFired,
    FirstClickDown,
    WaitingSecondClick,
    SecondClickDown,
}

#[derive(Debug, Clone, Default)]
struct ButtonSlot {
    phase: SlotPhase,
    button: MouseRemapButton,
    armed_modifiers: u8,
    deadline_ms: u64,
    suppress_middle_fallback: bool,
    click_rule: Option<MouseRemapRule>,
    double_click_rule: Option<MouseRemapRule>,
    long_press_rule: Option<MouseRemapRule>,
}

impl ButtonSlot {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// 纯内存时间驱动鼠标按键重映射状态机（支持中键 / X1 / X2 / 横向倾轮，零 Win32 副作用离线可测）。
#[derive(Debug, Default)]
pub struct MouseRemapStateMachine {
    settings: MouseRemapperSettings,
    slots: [ButtonSlot; 3],
}

impl MouseRemapStateMachine {
    pub fn new(settings: MouseRemapperSettings) -> Self {
        Self {
            settings,
            slots: std::array::from_fn(|_| ButtonSlot::default()),
        }
    }

    pub fn settings(&self) -> &MouseRemapperSettings {
        &self.settings
    }

    pub fn set_settings(&mut self, settings: MouseRemapperSettings) {
        self.settings = settings;
        self.reset();
    }

    pub fn reset(&mut self) {
        for slot in &mut self.slots {
            slot.clear();
        }
    }

    pub fn has_pending_state(&self) -> bool {
        self.slots.iter().any(|s| s.phase != SlotPhase::Idle)
    }

    pub fn next_deadline_ms(&self) -> u64 {
        let mut earliest = 0u64;
        for slot in &self.slots {
            if matches!(
                slot.phase,
                SlotPhase::HoldingForLongPress | SlotPhase::WaitingSecondClick
            ) && slot.deadline_ms != 0
                && (earliest == 0 || slot.deadline_ms < earliest)
            {
                earliest = slot.deadline_ms;
            }
        }
        earliest
    }

    fn make_dispatch_decision(
        rule: MouseRemapRule,
        modifiers: u8,
        consume_event: bool,
    ) -> MouseRemapDecision {
        if rule.target_type == MouseTargetType::Disabled {
            return MouseRemapDecision {
                consume_event,
                action: MouseRemapActionKind::SuppressOnly,
                trigger_modifiers: modifiers,
                ..Default::default()
            };
        }
        let seq = synthesize_t3ro_outputs_for_rule(&rule);
        let tag = if seq.is_empty() {
            0
        } else {
            TAG_REMAPPER_OUTPUT
        };
        MouseRemapDecision {
            consume_event,
            action: MouseRemapActionKind::DispatchRule,
            trigger_modifiers: modifiers,
            matched_rule: Some(rule),
            output_key_sequence: seq,
            output_artifact_tag: tag,
            ..Default::default()
        }
    }

    fn make_fallback_or_suppress(
        btn: MouseRemapButton,
        suppress_middle: bool,
        modifiers: u8,
        consume_event: bool,
    ) -> MouseRemapDecision {
        if btn == MouseRemapButton::Middle && suppress_middle {
            MouseRemapDecision {
                consume_event,
                action: MouseRemapActionKind::SuppressOnly,
                trigger_modifiers: modifiers,
                ..Default::default()
            }
        } else {
            MouseRemapDecision {
                consume_event,
                action: MouseRemapActionKind::ReplayNativeClick,
                replay_button: btn,
                trigger_modifiers: modifiers,
                ..Default::default()
            }
        }
    }

    /// 处理一条原始鼠标消息（`WM_MBUTTONDOWN/UP`、`WM_XBUTTONDOWN/UP`、`WM_MOUSEHWHEEL`）。
    pub fn on_mouse_message(
        &mut self,
        msg: u32,
        mouse_data: u32,
        ctx: &MouseRemapContext,
    ) -> MouseRemapDecision {
        if !self.settings.enabled {
            return MouseRemapDecision::default();
        }
        match msg {
            WM_MBUTTONDOWN_MSG => self.handle_button_down(MouseRemapButton::Middle, ctx),
            WM_MBUTTONUP_MSG => self.handle_button_up(MouseRemapButton::Middle, ctx),
            WM_XBUTTONDOWN_MSG => match (mouse_data >> 16) as u16 {
                XBUTTON1_ID => self.handle_button_down(MouseRemapButton::X1, ctx),
                XBUTTON2_ID => self.handle_button_down(MouseRemapButton::X2, ctx),
                _ => MouseRemapDecision::default(),
            },
            WM_XBUTTONUP_MSG => match (mouse_data >> 16) as u16 {
                XBUTTON1_ID => self.handle_button_up(MouseRemapButton::X1, ctx),
                XBUTTON2_ID => self.handle_button_up(MouseRemapButton::X2, ctx),
                _ => MouseRemapDecision::default(),
            },
            WM_MOUSEHWHEEL_MSG => {
                let delta = (mouse_data >> 16) as i16;
                if delta < 0 {
                    self.handle_tilt(MouseRemapButton::TiltLeft, ctx)
                } else if delta > 0 {
                    self.handle_tilt(MouseRemapButton::TiltRight, ctx)
                } else {
                    MouseRemapDecision::default()
                }
            }
            _ => MouseRemapDecision::default(),
        }
    }

    fn handle_tilt(&self, btn: MouseRemapButton, ctx: &MouseRemapContext) -> MouseRemapDecision {
        if should_exempt_target(ctx.target_is_own_process, &ctx.foreground_process) {
            return MouseRemapDecision::default();
        }
        let matched = match_rules_for_button(
            &self.settings,
            btn,
            ctx.modifiers,
            &ctx.foreground_process,
            &ctx.active_device_id,
            &ctx.active_device_name,
        );
        match matched.click_rule {
            Some(rule) => Self::make_dispatch_decision(rule.clone(), ctx.modifiers, true),
            None => MouseRemapDecision::default(),
        }
    }

    fn handle_button_down(
        &mut self,
        btn: MouseRemapButton,
        ctx: &MouseRemapContext,
    ) -> MouseRemapDecision {
        let Some(idx) = btn.slot_index() else {
            return MouseRemapDecision::default();
        };
        if should_exempt_target(ctx.target_is_own_process, &ctx.foreground_process) {
            self.slots[idx].clear();
            return MouseRemapDecision::default();
        }

        let norm_mods = ctx.modifiers & MOUSE_MOD_ALL;
        if self.slots[idx].phase == SlotPhase::WaitingSecondClick
            && self.slots[idx].armed_modifiers == norm_mods
            && ctx.now_ms <= self.slots[idx].deadline_ms
            && let Some(dbl_rule) = self.slots[idx].double_click_rule.clone()
        {
            self.slots[idx].phase = SlotPhase::SecondClickDown;
            self.slots[idx].deadline_ms = 0;
            return Self::make_dispatch_decision(dbl_rule, norm_mods, true);
        }

        if self.slots[idx].phase != SlotPhase::Idle {
            self.slots[idx].clear();
        }

        let suppress_mid = btn == MouseRemapButton::Middle
            && should_suppress_middle_auto_scroll(&self.settings, &ctx.foreground_process);
        let matched = match_rules_for_button(
            &self.settings,
            btn,
            norm_mods,
            &ctx.foreground_process,
            &ctx.active_device_id,
            &ctx.active_device_name,
        );
        let click_rule = matched.click_rule.cloned();
        let double_rule = matched.double_click_rule.cloned();
        let long_rule = matched.long_press_rule.cloned();

        if !matched.has_any() {
            if suppress_mid {
                let slot = &mut self.slots[idx];
                slot.phase = SlotPhase::ConsumedClickDown;
                slot.button = btn;
                slot.armed_modifiers = norm_mods;
                slot.suppress_middle_fallback = true;
                return MouseRemapDecision {
                    consume_event: true,
                    action: MouseRemapActionKind::SuppressOnly,
                    trigger_modifiers: norm_mods,
                    ..Default::default()
                };
            }
            return MouseRemapDecision::default();
        }

        if let Some(click) = click_rule.as_ref()
            && double_rule.is_none()
            && long_rule.is_none()
        {
            let slot = &mut self.slots[idx];
            slot.phase = SlotPhase::ConsumedClickDown;
            slot.button = btn;
            slot.armed_modifiers = norm_mods;
            slot.click_rule = Some(click.clone());
            return Self::make_dispatch_decision(click.clone(), norm_mods, true);
        }

        let slot = &mut self.slots[idx];
        slot.button = btn;
        slot.armed_modifiers = norm_mods;
        slot.suppress_middle_fallback = suppress_mid;
        slot.click_rule = click_rule;
        slot.double_click_rule = double_rule;
        if let Some(lp) = long_rule {
            let deadline = ctx.now_ms + u64::from(clamp_long_press_ms(lp.long_press_ms));
            slot.long_press_rule = Some(lp);
            slot.phase = SlotPhase::HoldingForLongPress;
            slot.deadline_ms = deadline;
            return MouseRemapDecision {
                consume_event: true,
                action: MouseRemapActionKind::SuppressOnly,
                trigger_modifiers: norm_mods,
                schedule_timer: true,
                next_timer_deadline_ms: deadline,
                ..Default::default()
            };
        }

        slot.phase = SlotPhase::FirstClickDown;
        MouseRemapDecision {
            consume_event: true,
            action: MouseRemapActionKind::SuppressOnly,
            trigger_modifiers: norm_mods,
            ..Default::default()
        }
    }

    fn handle_button_up(
        &mut self,
        btn: MouseRemapButton,
        ctx: &MouseRemapContext,
    ) -> MouseRemapDecision {
        let Some(idx) = btn.slot_index() else {
            return MouseRemapDecision::default();
        };
        let released_on_own =
            should_exempt_target(ctx.target_is_own_process, &ctx.foreground_process);
        let slot = &mut self.slots[idx];

        match slot.phase {
            SlotPhase::Idle | SlotPhase::WaitingSecondClick => MouseRemapDecision::default(),
            SlotPhase::ConsumedClickDown
            | SlotPhase::LongPressFired
            | SlotPhase::SecondClickDown => {
                let mods = slot.armed_modifiers;
                slot.clear();
                MouseRemapDecision {
                    consume_event: true,
                    action: MouseRemapActionKind::SuppressOnly,
                    trigger_modifiers: mods,
                    ..Default::default()
                }
            }
            SlotPhase::HoldingForLongPress => {
                let mods = slot.armed_modifiers;
                if let Some(ref dbl) = slot.double_click_rule {
                    if released_on_own {
                        slot.clear();
                        return MouseRemapDecision {
                            consume_event: true,
                            action: MouseRemapActionKind::SuppressOnly,
                            trigger_modifiers: mods,
                            ..Default::default()
                        };
                    }
                    let deadline =
                        ctx.now_ms + u64::from(clamp_double_click_ms(dbl.double_click_ms));
                    slot.phase = SlotPhase::WaitingSecondClick;
                    slot.deadline_ms = deadline;
                    return MouseRemapDecision {
                        consume_event: true,
                        action: MouseRemapActionKind::SuppressOnly,
                        trigger_modifiers: mods,
                        schedule_timer: true,
                        next_timer_deadline_ms: deadline,
                        ..Default::default()
                    };
                }
                if let Some(click) = slot.click_rule.clone() {
                    slot.clear();
                    return Self::make_dispatch_decision(click, mods, true);
                }
                if released_on_own {
                    slot.clear();
                    return MouseRemapDecision {
                        consume_event: true,
                        action: MouseRemapActionKind::SuppressOnly,
                        trigger_modifiers: mods,
                        ..Default::default()
                    };
                }
                let suppress_mid = slot.suppress_middle_fallback;
                slot.clear();
                Self::make_fallback_or_suppress(btn, suppress_mid, mods, true)
            }
            SlotPhase::FirstClickDown => {
                let mods = slot.armed_modifiers;
                if let Some(ref dbl) = slot.double_click_rule
                    && !released_on_own
                {
                    let deadline =
                        ctx.now_ms + u64::from(clamp_double_click_ms(dbl.double_click_ms));
                    slot.phase = SlotPhase::WaitingSecondClick;
                    slot.deadline_ms = deadline;
                    return MouseRemapDecision {
                        consume_event: true,
                        action: MouseRemapActionKind::SuppressOnly,
                        trigger_modifiers: mods,
                        schedule_timer: true,
                        next_timer_deadline_ms: deadline,
                        ..Default::default()
                    };
                }
                slot.clear();
                MouseRemapDecision {
                    consume_event: true,
                    action: MouseRemapActionKind::SuppressOnly,
                    trigger_modifiers: mods,
                    ..Default::default()
                }
            }
        }
    }

    /// 推进单调时钟检查已到期的长按 / 双击定时器，返回所有到期决策。
    pub fn on_tick(&mut self, now_ms: u64) -> Vec<MouseRemapDecision> {
        let mut out = Vec::new();
        if !self.settings.enabled {
            return out;
        }
        for slot in &mut self.slots {
            if slot.phase == SlotPhase::HoldingForLongPress
                && slot.deadline_ms != 0
                && now_ms >= slot.deadline_ms
            {
                if let Some(lp) = slot.long_press_rule.clone() {
                    let mods = slot.armed_modifiers;
                    slot.phase = SlotPhase::LongPressFired;
                    slot.deadline_ms = 0;
                    out.push(Self::make_dispatch_decision(lp, mods, false));
                }
            } else if slot.phase == SlotPhase::WaitingSecondClick
                && slot.deadline_ms != 0
                && now_ms >= slot.deadline_ms
            {
                let btn = slot.button;
                let mods = slot.armed_modifiers;
                let suppress_mid = slot.suppress_middle_fallback;
                if let Some(click) = slot.click_rule.clone() {
                    slot.clear();
                    out.push(Self::make_dispatch_decision(click, mods, false));
                } else {
                    slot.clear();
                    out.push(Self::make_fallback_or_suppress(btn, suppress_mid, mods, false));
                }
            }
        }
        out
    }
}

/// 鼠标映射宿主控制器。
pub struct MouseRemapperController {
    machine: Mutex<MouseRemapStateMachine>,
    enabled: AtomicBool,
    cached_fg_exe: Mutex<String>,
}

impl Default for MouseRemapperController {
    fn default() -> Self {
        Self::new(MouseRemapperSettings::default())
    }
}

impl MouseRemapperController {
    pub fn new(initial: MouseRemapperSettings) -> Self {
        let enabled = initial.enabled;
        Self {
            machine: Mutex::new(MouseRemapStateMachine::new(initial)),
            enabled: AtomicBool::new(enabled),
            cached_fg_exe: Mutex::new(String::new()),
        }
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    pub fn update_foreground_process(&self, proc_name: &str) {
        *self
            .cached_fg_exe
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = normalize_exe_base_lower(proc_name);
    }

    pub fn reset_runtime_state(&self) {
        self.machine
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .reset();
        t3k_info!("[MouseRemapper] 运行期鼠标按键状态机已复位");
    }

    pub fn get_settings_json(&self) -> Value {
        let guard = self.machine.lock().unwrap_or_else(|p| p.into_inner());
        settings_to_json(guard.settings())
    }

    pub fn update_settings_json(&self, params: &Value) -> Value {
        let Some(obj) = params.as_object() else {
            return json!({ "success": false, "error": "invalid_params" });
        };
        let mut next = {
            let guard = self.machine.lock().unwrap_or_else(|p| p.into_inner());
            guard.settings().clone()
        };
        if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
            next.enabled = v;
        }
        if let Some(v) = obj.get("suppressMiddleAutoScroll").and_then(Value::as_bool) {
            next.suppress_middle_auto_scroll = v;
        }
        if let Some(apps_val) = obj.get("suppressMiddleAutoScrollApps") {
            if apps_val.is_null() {
                next.suppress_middle_auto_scroll_apps.clear();
            } else if let Some(arr) = apps_val.as_array() {
                let mut list = Vec::new();
                for item in arr {
                    if let Some(s) = item.as_str() {
                        let norm = normalize_exe_base_lower(s);
                        if !norm.is_empty() && !list.contains(&norm) {
                            list.push(norm);
                        }
                    }
                }
                next.suppress_middle_auto_scroll_apps = list;
            }
        }
        if let Some(rules_val) = obj.get("rules") {
            if rules_val.is_null() {
                next.rules.clear();
            } else if rules_val.is_array() {
                next.rules = settings_from_json(params).rules;
            }
        }
        let enabled = next.enabled;
        {
            let mut guard = self.machine.lock().unwrap_or_else(|p| p.into_inner());
            guard.set_settings(next.clone());
        }
        self.enabled.store(enabled, Ordering::Release);
        let mut out = settings_to_json(&next);
        if let Some(m) = out.as_object_mut() {
            m.insert("success".to_string(), json!(true));
        }
        out
    }

    pub fn on_mouse_message(
        &self,
        msg: u32,
        mouse_data: u32,
        ctx: &MouseRemapContext,
    ) -> MouseRemapDecision {
        if !self.enabled.load(Ordering::Acquire) {
            return MouseRemapDecision::default();
        }
        self.machine
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .on_mouse_message(msg, mouse_data, ctx)
    }

    pub fn on_tick(&self, now_ms: u64) -> Vec<MouseRemapDecision> {
        if !self.enabled.load(Ordering::Acquire) {
            return Vec::new();
        }
        self.machine
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .on_tick(now_ms)
    }

    /// 枚举当前系统连接的 Raw Input 鼠标设备。
    pub fn enumerate_mouse_devices(&self) -> Vec<MouseDeviceInfo> {
        #[cfg(windows)]
        {
            enumerate_raw_input_mice_win32()
        }
        #[cfg(not(windows))]
        {
            Vec::new()
        }
    }
}

pub fn settings_from_json(raw: &Value) -> MouseRemapperSettings {
    let mut out = MouseRemapperSettings::default();
    let Some(obj) = raw.as_object() else {
        return out;
    };
    out.enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    out.suppress_middle_auto_scroll = obj
        .get("suppressMiddleAutoScroll")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(arr) = obj
        .get("suppressMiddleAutoScrollApps")
        .and_then(Value::as_array)
    {
        for item in arr {
            if let Some(s) = item.as_str() {
                let norm = normalize_exe_base_lower(s);
                if !norm.is_empty() && !out.suppress_middle_auto_scroll_apps.contains(&norm) {
                    out.suppress_middle_auto_scroll_apps.push(norm);
                }
            }
        }
    }
    if let Some(arr) = obj.get("rules").and_then(Value::as_array) {
        for (idx, item) in arr.iter().enumerate() {
            let Some(ro) = item.as_object() else {
                continue;
            };
            let btn = MouseRemapButton::parse_loose(
                ro.get("button").and_then(Value::as_str).unwrap_or_default(),
            );
            if btn == MouseRemapButton::None {
                continue;
            }
            let id = ro
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| format!("mouse-rule-{idx}"));
            let mut mods = 0u8;
            if let Some(marr) = ro.get("modifiers").and_then(Value::as_array) {
                for m in marr {
                    if let Some(ms) = m.as_str() {
                        match ms.trim().to_ascii_lowercase().as_str() {
                            "ctrl" | "control" => mods |= MOUSE_MOD_CTRL,
                            "alt" | "menu" => mods |= MOUSE_MOD_ALT,
                            "shift" => mods |= MOUSE_MOD_SHIFT,
                            _ => {}
                        }
                    }
                }
            } else if let Some(mnum) = ro.get("modifiers").and_then(Value::as_u64) {
                mods = (mnum as u8) & MOUSE_MOD_ALL;
            }
            let trigger_mode = if matches!(
                btn,
                MouseRemapButton::TiltLeft | MouseRemapButton::TiltRight
            ) {
                MouseTriggerMode::Click
            } else {
                MouseTriggerMode::parse_loose(
                    ro.get("triggerMode")
                        .and_then(Value::as_str)
                        .unwrap_or("click"),
                )
            };
            let target_type = MouseTargetType::parse_loose(
                ro.get("targetType")
                    .and_then(Value::as_str)
                    .unwrap_or("disabled"),
            );
            let target_value = if target_type == MouseTargetType::Disabled {
                String::new()
            } else {
                ro.get("targetValue")
                    .map(|v| match v {
                        Value::String(s) => s.clone(),
                        Value::Number(n) => n.to_string(),
                        Value::Object(_) => v.to_string(),
                        _ => String::new(),
                    })
                    .unwrap_or_default()
            };
            let name = ro
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| format!("{} -> {}", btn.as_str(), target_type.as_str()));
            let apps = ro
                .get("apps")
                .and_then(Value::as_array)
                .map(|a| {
                    let mut list = Vec::new();
                    for v in a {
                        if let Some(s) = v.as_str() {
                            let norm = normalize_exe_base_lower(s);
                            if !norm.is_empty() && !list.contains(&norm) {
                                list.push(norm);
                            }
                        }
                    }
                    list
                })
                .unwrap_or_default();

            out.rules.push(MouseRemapRule {
                id,
                name,
                enabled: ro.get("enabled").and_then(Value::as_bool).unwrap_or(true),
                button: btn,
                modifiers: mods,
                trigger_mode,
                long_press_ms: clamp_long_press_ms(
                    ro.get("longPressMs")
                        .and_then(Value::as_u64)
                        .unwrap_or(u64::from(DEFAULT_MOUSE_LONG_PRESS_MS)) as u32,
                ),
                double_click_ms: clamp_double_click_ms(
                    ro.get("doubleClickMs")
                        .and_then(Value::as_u64)
                        .unwrap_or(u64::from(DEFAULT_MOUSE_DOUBLE_CLICK_MS)) as u32,
                ),
                app_scope_mode: MouseAppScopeMode::parse_loose(
                    ro.get("appScopeMode")
                        .and_then(Value::as_str)
                        .unwrap_or("all"),
                ),
                apps,
                device_filter: ro
                    .get("deviceFilter")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
                target_type,
                target_value,
                command_param: ro
                    .get("commandParam")
                    .or_else(|| ro.get("command_param"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string(),
            });
        }
    }
    out
}

pub fn settings_to_json(settings: &MouseRemapperSettings) -> Value {
    let rules: Vec<Value> = settings
        .rules
        .iter()
        .map(|r| {
            let mut mods = Vec::new();
            if (r.modifiers & MOUSE_MOD_CTRL) != 0 {
                mods.push("ctrl");
            }
            if (r.modifiers & MOUSE_MOD_ALT) != 0 {
                mods.push("alt");
            }
            if (r.modifiers & MOUSE_MOD_SHIFT) != 0 {
                mods.push("shift");
            }
            json!({
                "id": r.id,
                "name": r.name,
                "enabled": r.enabled,
                "button": r.button.as_str(),
                "modifiers": mods,
                "triggerMode": r.trigger_mode.as_str(),
                "longPressMs": clamp_long_press_ms(r.long_press_ms),
                "doubleClickMs": clamp_double_click_ms(r.double_click_ms),
                "appScopeMode": r.app_scope_mode.as_str(),
                "apps": r.apps,
                "deviceFilter": r.device_filter,
                "targetType": r.target_type.as_str(),
                "targetValue": r.target_value,
                "commandParam": r.command_param,
            })
        })
        .collect();
    json!({
        "enabled": settings.enabled,
        "suppressMiddleAutoScroll": settings.suppress_middle_auto_scroll,
        "suppressMiddleAutoScrollApps": settings.suppress_middle_auto_scroll_apps,
        "rules": rules,
    })
}

#[cfg(windows)]
fn enumerate_raw_input_mice_win32() -> Vec<MouseDeviceInfo> {
    use windows::Win32::UI::Input::{
        GetRawInputDeviceInfoW, GetRawInputDeviceList, RAWINPUTDEVICELIST, RIDI_DEVICENAME,
        RIM_TYPEMOUSE,
    };

    let mut count = 0u32;
    let struct_size = std::mem::size_of::<RAWINPUTDEVICELIST>() as u32;
    // SAFETY: 标准只读 Win32 Raw Input 设备列表查询。
    unsafe {
        if GetRawInputDeviceList(None, &mut count, struct_size) != 0 || count == 0 {
            return Vec::new();
        }
        let mut list = vec![RAWINPUTDEVICELIST::default(); count as usize];
        let filled = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut count, struct_size);
        if filled == u32::MAX {
            return Vec::new();
        }
        let mut devices = Vec::new();
        for item in list.into_iter().take(filled as usize) {
            if item.dwType != RIM_TYPEMOUSE {
                continue;
            }
            let mut char_count = 0u32;
            if GetRawInputDeviceInfoW(Some(item.hDevice), RIDI_DEVICENAME, None, &mut char_count)
                != 0
                || char_count == 0
                || char_count > 4096
            {
                continue;
            }
            let mut buf = vec![0u16; char_count as usize];
            let copied = GetRawInputDeviceInfoW(
                Some(item.hDevice),
                RIDI_DEVICENAME,
                Some(buf.as_mut_ptr().cast()),
                &mut char_count,
            );
            if copied == u32::MAX || copied == 0 {
                continue;
            }
            let trim_len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            let raw_path = String::from_utf16_lossy(&buf[..trim_len]);
            let info = parse_device_info_from_path(&raw_path);
            if !devices
                .iter()
                .any(|d: &MouseDeviceInfo| d.device_id == info.device_id)
            {
                devices.push(info);
            }
        }
        devices
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_remapper_update_settings_is_incremental_and_preserves_command_param() {
        let ctrl = MouseRemapperController::default();
        let initial = ctrl.update_settings_json(&json!({
            "enabled": true,
            "suppressMiddleAutoScroll": true,
            "suppressMiddleAutoScrollApps": ["chrome.exe"],
            "rules": [{
                "id": "r1",
                "button": "middle",
                "triggerMode": "click",
                "targetType": "builtin",
                "targetValue": "OpenSuperPanel",
                "commandParam": "panel-ctx"
            }]
        }));
        assert_eq!(initial["success"], json!(true));
        assert_eq!(initial["rules"][0]["commandParam"], json!("panel-ctx"));

        // 单开关热更不得从 Default 重建，必须保留已有规则与 commandParam
        let partial = ctrl.update_settings_json(&json!({ "enabled": false }));
        assert_eq!(partial["enabled"], json!(false));
        assert_eq!(partial["suppressMiddleAutoScroll"], json!(true));
        assert_eq!(partial["suppressMiddleAutoScrollApps"], json!(["chrome.exe"]));
        assert_eq!(partial["rules"].as_array().unwrap().len(), 1);
        assert_eq!(partial["rules"][0]["targetValue"], json!("OpenSuperPanel"));
        assert_eq!(partial["rules"][0]["commandParam"], json!("panel-ctx"));
    }
}
