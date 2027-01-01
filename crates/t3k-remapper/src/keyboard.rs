//! 统一键盘映射控制器（以 `rlib` 零 FFI 开销直连 `tools3000_kbd_remap_rs::RemapperEngine`）。
//!
//! 严守 `#537` 全屏应用单条精准豁免 4 条铁律：
//! 1. 全局规则默认全屏避让（`allow_in_fullscreen = false`），零豁免规则时 O(1) 原子短路直通；
//! 2. 单条 `allow_in_fullscreen` 精准开关 + `program` 目标全屏切出提示（`fullscreenProgramHint`）；
//! 3. 分应用专属规则天然全屏放行，且全局排除名单 (`excludedApps`) 优先级严格更高；
//! 4. 切入 / 切出全屏原子复位按住键状态机与软释放追踪器，彻底杜绝粘滞卡键。

use std::sync::{Arc, Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_logging::t3k_info;
use tools3000_kbd_remap_rs::{
    CapsTapAction, REMAP_ACTION_FLAG_IS_REPEAT, REMAP_ACTION_FLAG_STRIP_SOURCE_MODS,
    REMAP_MOD_ALT, REMAP_MOD_CTRL, REMAP_MOD_SHIFT, REMAP_MOD_WIN, RemapActionKind,
    RemapOutputAction, RemapTarget, RemapperEngine,
};

use crate::constants::{TAG_REMAPPER_INTERNAL, TAG_REMAPPER_OUTPUT};
use crate::key_codec::{
    MacroSequenceSpec, MacroStepSpec, PHYS_MOD_SLOT_VKS, ProgramLaunchSpec, ProgramRunMode,
    StrippedModifierTracker, TaggedKeySynthesis, expand_physical_mod_bits_to_vks,
    format_macro_steps_summary, is_os_protected_combo, normalize_exe_base_lower,
    normalize_profile_process_names, parse_combo_string, parse_key_name_to_vk,
    parse_macro_steps_json, should_accept_low_level_key_event,
};

/// 键盘映射单条规则目标类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemapTargetType {
    #[default]
    Key,
    Combo,
    Text,
    Program,
    Disabled,
    Builtin,
    Macro,
    Workflow,
}

impl RemapTargetType {
    pub fn parse_loose(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "combo" | "shortcut" => Self::Combo,
            "text" => Self::Text,
            "program" | "app" => Self::Program,
            "disabled" => Self::Disabled,
            "builtin" | "command" => Self::Builtin,
            "macro" => Self::Macro,
            "workflow" => Self::Workflow,
            _ => Self::Key,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Key => "key",
            Self::Combo => "combo",
            Self::Text => "text",
            Self::Program => "program",
            Self::Disabled => "disabled",
            Self::Builtin => "builtin",
            Self::Macro => "macro",
            Self::Workflow => "workflow",
        }
    }
}

/// 单条键盘映射规则配置 DTO。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeyboardRemapRule {
    pub id: String,
    pub trigger: String,
    pub target_type: RemapTargetType,
    pub target_value: String,
    pub label: String,
    pub enabled: bool,
    pub only_without_modifiers: bool,
    /// `#537` 全屏应用单条精准豁免开关（全局规则默认 `false`，分应用规则天然放行）。
    pub allow_in_fullscreen: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<ProgramLaunchSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command_param: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub macro_steps: Vec<MacroStepSpec>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workflow_id: Option<String>,
}

impl Default for KeyboardRemapRule {
    fn default() -> Self {
        Self {
            id: String::new(),
            trigger: String::new(),
            target_type: RemapTargetType::Key,
            target_value: String::new(),
            label: String::new(),
            enabled: true,
            only_without_modifiers: false,
            allow_in_fullscreen: false,
            program: None,
            command_param: None,
            macro_steps: Vec::new(),
            workflow_id: None,
        }
    }
}

impl KeyboardRemapRule {
    /// `#537` 铁律 2：判定单条规则是否需要向用户展示 `program` 目标全屏切出风险提示。
    #[inline]
    pub const fn needs_fullscreen_program_hint(&self) -> bool {
        self.allow_in_fullscreen && matches!(self.target_type, RemapTargetType::Program)
    }
}

/// CapsLock 引导层配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CapsLayerSettings {
    pub enabled: bool,
    pub tap_action: String,
    pub shift_caps_toggles_native: bool,
    pub rules: Vec<KeyboardRemapRule>,
}

impl Default for CapsLayerSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            tap_action: "toggle_caps".to_string(),
            shift_caps_toggles_native: true,
            rules: build_preset_caps_rules("arrows_ijkl"),
        }
    }
}

/// 分应用 / 多应用分组改键配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppRemapProfile {
    pub id: String,
    pub name: String,
    pub process_name: String,
    pub process_names: Vec<String>,
    pub enabled: bool,
    pub key_rules: Vec<KeyboardRemapRule>,
    pub shortcut_rules: Vec<KeyboardRemapRule>,
    pub caps_rules: Vec<KeyboardRemapRule>,
}

impl Default for AppRemapProfile {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            process_name: String::new(),
            process_names: Vec::new(),
            enabled: true,
            key_rules: Vec::new(),
            shortcut_rules: Vec::new(),
            caps_rules: Vec::new(),
        }
    }
}

/// 键盘映射完整配置（出厂默认关闭，零开销短路）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct KeyboardRemapperSettings {
    pub enabled: bool,
    pub excluded_apps: Vec<String>,
    pub passthrough_shortcuts: Vec<String>,
    pub key_rules: Vec<KeyboardRemapRule>,
    pub shortcut_rules: Vec<KeyboardRemapRule>,
    pub caps_layer: CapsLayerSettings,
    pub app_profiles: Vec<AppRemapProfile>,
}

impl Default for KeyboardRemapperSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            excluded_apps: vec![
                "cs2.exe".to_string(),
                "dota2.exe".to_string(),
                "valorant.exe".to_string(),
                "mstsc.exe".to_string(),
                "vmware.exe".to_string(),
            ],
            passthrough_shortcuts: Vec::new(),
            key_rules: Vec::new(),
            shortcut_rules: Vec::new(),
            caps_layer: CapsLayerSettings::default(),
            app_profiles: vec![AppRemapProfile {
                id: "vscode".to_string(),
                name: "VS Code".to_string(),
                process_name: "code.exe".to_string(),
                process_names: vec!["code.exe".to_string()],
                enabled: true,
                key_rules: Vec::new(),
                shortcut_rules: Vec::new(),
                caps_rules: vec![
                    make_rule("vscode-r", "R", RemapTargetType::Key, "F2", "Rename Symbol"),
                    make_rule(
                        "vscode-d",
                        "D",
                        RemapTargetType::Combo,
                        "Ctrl+D",
                        "Select Next Occurrence",
                    ),
                    make_rule(
                        "vscode-f",
                        "F",
                        RemapTargetType::Combo,
                        "Ctrl+Shift+F",
                        "Search Workspace",
                    ),
                ],
            }],
        }
    }
}

fn make_rule(
    id: &str,
    trigger: &str,
    target_type: RemapTargetType,
    target_value: &str,
    label: &str,
) -> KeyboardRemapRule {
    KeyboardRemapRule {
        id: id.to_string(),
        trigger: trigger.to_string(),
        target_type,
        target_value: target_value.to_string(),
        label: label.to_string(),
        enabled: true,
        ..Default::default()
    }
}

/// 构建 CapsLock 引导层经典布局预设 (`arrows_ijkl` | `arrows_vim` | `arrows_esdf`)。
pub fn build_preset_caps_rules(preset_id: &str) -> Vec<KeyboardRemapRule> {
    match preset_id {
        "arrows_vim" => vec![
            make_rule("vim-h", "H", RemapTargetType::Key, "Left", "Left"),
            make_rule("vim-j", "J", RemapTargetType::Key, "Down", "Down"),
            make_rule("vim-k", "K", RemapTargetType::Key, "Up", "Up"),
            make_rule("vim-l", "L", RemapTargetType::Key, "Right", "Right"),
            make_rule("vim-0", "0", RemapTargetType::Key, "Home", "Home"),
            make_rule("vim-4", "4", RemapTargetType::Key, "End", "End"),
            make_rule("vim-x", "X", RemapTargetType::Key, "Delete", "Delete"),
            make_rule("vim-u", "U", RemapTargetType::Combo, "Ctrl+Z", "Undo"),
            make_rule("vim-w", "W", RemapTargetType::Combo, "Ctrl+Right", "Next Word"),
            make_rule("vim-b", "B", RemapTargetType::Combo, "Ctrl+Left", "Prev Word"),
        ],
        "arrows_esdf" => vec![
            make_rule("esdf-e", "E", RemapTargetType::Key, "Up", "Up"),
            make_rule("esdf-d", "D", RemapTargetType::Key, "Down", "Down"),
            make_rule("esdf-s", "S", RemapTargetType::Key, "Left", "Left"),
            make_rule("esdf-f", "F", RemapTargetType::Key, "Right", "Right"),
            make_rule("esdf-w", "W", RemapTargetType::Key, "Home", "Home"),
            make_rule("esdf-r", "R", RemapTargetType::Key, "End", "End"),
            make_rule("esdf-a", "A", RemapTargetType::Key, "Backspace", "Backspace"),
            make_rule("esdf-g", "G", RemapTargetType::Key, "Delete", "Delete"),
        ],
        _ => vec![
            make_rule("ijkl-i", "I", RemapTargetType::Key, "Up", "Up"),
            make_rule("ijkl-k", "K", RemapTargetType::Key, "Down", "Down"),
            make_rule("ijkl-j", "J", RemapTargetType::Key, "Left", "Left"),
            make_rule("ijkl-l", "L", RemapTargetType::Key, "Right", "Right"),
            make_rule("ijkl-u", "U", RemapTargetType::Key, "Home", "Home"),
            make_rule("ijkl-o", "O", RemapTargetType::Key, "End", "End"),
            make_rule("ijkl-h", "H", RemapTargetType::Key, "Backspace", "Backspace"),
            make_rule("ijkl-semi", ";", RemapTargetType::Key, "Delete", "Delete"),
            make_rule("ijkl-p", "P", RemapTargetType::Key, "PgUp", "Page Up"),
            make_rule("ijkl-n", "N", RemapTargetType::Key, "PgDn", "Page Down"),
        ],
    }
}

/// 键盘映射派发后的强类型执行指令（清晰区分 `"T3RO"` 映射按键输出与 `"T3KR"` 内部维护动作）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyboardDispatchCommand {
    KeySynthesis(TaggedKeySynthesis),
    SendCombo {
        target_mods: u8,
        source_mods: u8,
        vk: u32,
        output_tag: usize,
    },
    SendText {
        text: String,
        source_mods: u8,
        control_tag: usize,
    },
    TapToggleCaps {
        output_tag: usize,
    },
    TapEscape {
        output_tag: usize,
    },
    LaunchProgram {
        spec: ProgramLaunchSpec,
    },
    ExecCommand {
        command_id: String,
        param: String,
    },
    ExecMacro {
        sequence: MacroSequenceSpec,
        strip_source_mods: bool,
        source_mods: u8,
    },
    ExecWorkflow {
        workflow_id: String,
        strip_source_mods: bool,
        source_mods: u8,
    },
}

/// 单次钩子键裁决结果（暴露是否命中 O(1) 全屏原子短路以便单测精确断言）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeyboardHookDecision {
    pub consumed: bool,
    pub short_circuited_fullscreen: bool,
    pub commands: Vec<KeyboardDispatchCommand>,
    pub raw_actions: Vec<RemapOutputAction>,
}

#[derive(Debug, Clone)]
struct CommandEntry {
    command_id: String,
    param: String,
}

struct EngineBundle {
    engine: RemapperEngine,
    program_table: Vec<ProgramLaunchSpec>,
    command_table: Vec<CommandEntry>,
    macro_table: Vec<MacroSequenceSpec>,
    workflow_table: Vec<String>,
    stripped_tracker: StrippedModifierTracker,
}

impl EngineBundle {
    fn new() -> Self {
        Self {
            engine: RemapperEngine::new(),
            program_table: Vec::new(),
            command_table: Vec::new(),
            macro_table: Vec::new(),
            workflow_table: Vec::new(),
            stripped_tracker: StrippedModifierTracker::new(),
        }
    }
}

/// 浏览外部程序文件路径的宿主回调（依赖倒置，由 P1 接入 P4 `ShellDialog`）。
pub type BrowseProgramHandler = Arc<dyn Fn(&Value) -> Value + Send + Sync>;

/// 启动外部程序规范的宿主回调（依赖倒置，由 P1 `input_exec::launch_program_spec` 接入真实试跑）。
pub type LaunchProgramHandler = Arc<dyn Fn(&ProgramLaunchSpec) -> Result<(), String> + Send + Sync>;

/// 从 JSON 值或纯路径字符串解析强类型 `ProgramLaunchSpec`（供键盘与鼠标映射共享）。
pub fn parse_program_launch_spec_from_value(raw: &Value) -> Option<ProgramLaunchSpec> {
    if let Some(s) = raw.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        if trimmed.starts_with('{')
            && let Ok(parsed) = serde_json::from_str::<Value>(trimmed)
            && parsed.is_object()
        {
            return parse_program_launch_spec_from_value(&parsed);
        }
        return Some(ProgramLaunchSpec {
            path: trimmed.to_string(),
            ..Default::default()
        });
    }
    let obj = raw.as_object()?;
    let path = obj
        .get("path")
        .or_else(|| obj.get("programPath"))
        .or_else(|| obj.get("exe"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if path.is_empty() {
        return None;
    }
    let args = obj
        .get("args")
        .or_else(|| obj.get("arguments"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let working_dir = obj
        .get("workingDir")
        .or_else(|| obj.get("working_dir"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let hide_window = obj
        .get("hideWindow")
        .or_else(|| obj.get("hide_window"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let run_as_admin = obj
        .get("runAsAdmin")
        .or_else(|| obj.get("run_as_admin"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let run_mode = obj
        .get("runMode")
        .or_else(|| obj.get("run_mode"))
        .and_then(Value::as_str)
        .map(ProgramRunMode::parse_loose)
        .unwrap_or_default();
    Some(ProgramLaunchSpec {
        path,
        args,
        working_dir,
        hide_window,
        run_as_admin,
        run_mode,
    })
}

/// 将 4 位逻辑源修饰掩码解析为 8 位左/右物理修饰键位图（优先探测物理实时按住态，离线测试回退左侧物理键）。
fn resolve_physical_mod_bits_for_mask(mod_mask: u8) -> u8 {
    if mod_mask == 0 {
        return 0;
    }
    let async_bits = query_async_physical_mod_bits();
    let mut result = 0u8;
    let groups: [(u8, u8, u8); 4] = [
        (REMAP_MOD_CTRL, 0b0000_0011, 0b0000_0001),
        (REMAP_MOD_ALT, 0b0000_1100, 0b0000_0100),
        (REMAP_MOD_SHIFT, 0b0011_0000, 0b0001_0000),
        (REMAP_MOD_WIN, 0b1100_0000, 0b0100_0000),
    ];
    for (group_bit, pair_mask, left_fallback) in groups {
        if (mod_mask & group_bit) == 0 {
            continue;
        }
        let held = async_bits & pair_mask;
        result |= if held != 0 { held } else { left_fallback };
    }
    result
}

fn query_async_physical_mod_bits() -> u8 {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        let mut bits = 0u8;
        for (slot, &vk) in PHYS_MOD_SLOT_VKS.iter().enumerate() {
            let down = (unsafe { GetAsyncKeyState(vk as i32) } as u16 & 0x8000) != 0;
            if down {
                bits |= 1u8 << slot;
            }
        }
        bits
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// 统一键盘映射宿主控制器（零 FFI 直连 `tools3000_kbd_remap_rs::RemapperEngine`）。
pub struct KeyboardRemapperController {
    settings: Mutex<KeyboardRemapperSettings>,
    bundle: Mutex<EngineBundle>,
    cached_fg_exe: Mutex<String>,
    browse_program_handler: Mutex<Option<BrowseProgramHandler>>,
    launch_program_handler: Mutex<Option<LaunchProgramHandler>>,
    enabled: AtomicBool,
    fullscreen_suspended: AtomicBool,
    has_fullscreen_allowed_rules: AtomicBool,
    has_active_state: AtomicBool,
    trigger_vk_bitmap: [AtomicU64; 4],
    fullscreen_short_circuit_hits: AtomicU64,
}

impl Default for KeyboardRemapperController {
    fn default() -> Self {
        Self::new(KeyboardRemapperSettings::default())
    }
}

impl KeyboardRemapperController {
    pub fn new(initial: KeyboardRemapperSettings) -> Self {
        let ctrl = Self {
            settings: Mutex::new(initial),
            bundle: Mutex::new(EngineBundle::new()),
            cached_fg_exe: Mutex::new(String::new()),
            browse_program_handler: Mutex::new(None),
            launch_program_handler: Mutex::new(None),
            enabled: AtomicBool::new(false),
            fullscreen_suspended: AtomicBool::new(false),
            has_fullscreen_allowed_rules: AtomicBool::new(false),
            has_active_state: AtomicBool::new(false),
            trigger_vk_bitmap: [
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
                AtomicU64::new(0),
            ],
            fullscreen_short_circuit_hits: AtomicU64::new(0),
        };
        ctrl.rebuild_engine_from_settings();
        ctrl
    }

    pub fn set_browse_program_handler(&self, handler: BrowseProgramHandler) {
        *self
            .browse_program_handler
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(handler);
    }

    /// 注入真实外部程序启动器回调（供 `keyboardRemapper.testLaunchProgram` 真实试跑）。
    pub fn set_launch_program_handler(&self, handler: LaunchProgramHandler) {
        *self
            .launch_program_handler
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(handler);
    }

    /// 查询当前被软释放的 8 位物理修饰键位图（供诊断与单元测试核验）。
    pub fn active_stripped_phys_bits(&self) -> u8 {
        self.bundle
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .stripped_tracker
            .active_phys_bits()
    }

    pub fn browse_program(&self, payload: &Value) -> Value {
        let handler = self
            .browse_program_handler
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(cb) = handler {
            return cb(payload);
        }
        json!({
            "success": true,
            "cancelled": true,
            "path": "",
        })
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Acquire)
    }

    #[inline]
    pub fn is_fullscreen_suspended(&self) -> bool {
        self.fullscreen_suspended.load(Ordering::Acquire)
    }

    #[inline]
    pub fn has_fullscreen_allowed_rules(&self) -> bool {
        self.has_fullscreen_allowed_rules.load(Ordering::Acquire)
    }

    #[inline]
    pub fn has_active_state(&self) -> bool {
        self.has_active_state.load(Ordering::Acquire)
    }

    #[inline]
    pub fn fullscreen_short_circuit_hits(&self) -> u64 {
        self.fullscreen_short_circuit_hits.load(Ordering::Acquire)
    }

    #[inline]
    pub fn is_trigger_vk_watched_fast(&self, vk: u32) -> bool {
        if vk == 0 || vk >= 256 {
            return false;
        }
        let word = self.trigger_vk_bitmap[(vk / 64) as usize].load(Ordering::Acquire);
        (word & (1u64 << (vk % 64))) != 0
    }

    pub fn update_foreground_process(&self, process_name: &str) {
        *self
            .cached_fg_exe
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = normalize_exe_base_lower(process_name);
    }

    /// `#537` 铁律 4：切入或切出全屏状态时必须立即复位按住键状态机与软释放追踪器，彻底防粘滞卡键。
    pub fn set_fullscreen_suspended(&self, suspended: bool) {
        let prev = self.fullscreen_suspended.swap(suspended, Ordering::AcqRel);
        if prev != suspended {
            let mut b = self.bundle.lock().unwrap_or_else(|p| p.into_inner());
            b.engine.set_fullscreen_suspended(suspended);
            b.stripped_tracker.reset();
            self.has_active_state.store(false, Ordering::Release);
            t3k_info!("[KeyboardRemapper] 全屏避让状态切换至 {suspended}，已复位按住键状态机");
        }
    }

    pub fn reset_runtime_state(&self) {
        let mut b = self.bundle.lock().unwrap_or_else(|p| p.into_inner());
        b.engine.reset_state();
        b.stripped_tracker.reset();
        self.has_active_state.store(false, Ordering::Release);
    }

    pub fn settings(&self) -> KeyboardRemapperSettings {
        self.settings
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn update_settings_struct(&self, next: KeyboardRemapperSettings) {
        {
            let mut s = self.settings.lock().unwrap_or_else(|p| p.into_inner());
            *s = next;
        }
        self.rebuild_engine_from_settings();
    }

    pub fn get_settings_json(&self) -> Value {
        let s = self.settings();
        let mut val = serde_json::to_value(&s).unwrap_or_else(|_| json!({}));
        // 附带 #537 全屏 program 目标提示元数据（供设置页/诊断精准提示用户切窗风险）
        let program_hint_ids: Vec<&str> = s
            .key_rules
            .iter()
            .chain(s.shortcut_rules.iter())
            .chain(s.caps_layer.rules.iter())
            .filter(|r| r.needs_fullscreen_program_hint())
            .map(|r| r.id.as_str())
            .collect();
        if let Some(obj) = val.as_object_mut() {
            obj.insert(
                "fullscreenProgramHintRuleIds".to_string(),
                json!(program_hint_ids),
            );
            obj.insert(
                "hasFullscreenAllowedRules".to_string(),
                json!(self.has_fullscreen_allowed_rules()),
            );
        }
        val
    }

    pub fn update_settings_json(&self, params: &Value) -> Value {
        let Some(obj) = params.as_object() else {
            return json!({ "success": false, "error": "invalid_params" });
        };
        let mut next = self.settings();
        if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
            next.enabled = v;
        }
        if let Some(arr) = obj.get("excludedApps").and_then(Value::as_array) {
            let mut list = Vec::new();
            for item in arr {
                if let Some(s) = item.as_str() {
                    let norm = normalize_exe_base_lower(s);
                    if !norm.is_empty() && !list.contains(&norm) {
                        list.push(norm);
                    }
                }
            }
            next.excluded_apps = list;
        }
        if let Some(arr) = obj.get("passthroughShortcuts").and_then(Value::as_array) {
            next.passthrough_shortcuts = arr
                .iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
        }
        if let Some(arr) = obj.get("keyRules").and_then(Value::as_array) {
            next.key_rules = parse_rule_list(arr, "key");
        }
        if let Some(arr) = obj.get("shortcutRules").and_then(Value::as_array) {
            next.shortcut_rules = parse_rule_list(arr, "sc");
        }
        if let Some(cl) = obj.get("capsLayer").and_then(Value::as_object) {
            if let Some(v) = cl.get("enabled").and_then(Value::as_bool) {
                next.caps_layer.enabled = v;
            }
            if let Some(v) = cl.get("tapAction").and_then(Value::as_str) {
                next.caps_layer.tap_action = normalize_tap_action(v).to_string();
            }
            if let Some(v) = cl.get("shiftCapsTogglesNative").and_then(Value::as_bool) {
                next.caps_layer.shift_caps_toggles_native = v;
            }
            if let Some(arr) = cl.get("rules").and_then(Value::as_array) {
                next.caps_layer.rules = parse_rule_list(arr, "caps");
            }
        }
        if let Some(arr) = obj.get("appProfiles").and_then(Value::as_array) {
            next.app_profiles = parse_app_profiles(arr);
        }

        self.update_settings_struct(next);
        let mut resp = self.get_settings_json();
        if let Some(m) = resp.as_object_mut() {
            m.insert("success".to_string(), json!(true));
        }
        resp
    }

    pub fn apply_preset(&self, preset_id: &str) -> Value {
        let mut next = self.settings();
        next.caps_layer.rules = build_preset_caps_rules(preset_id);
        self.update_settings_struct(next);
        let mut resp = self.get_settings_json();
        if let Some(m) = resp.as_object_mut() {
            m.insert("success".to_string(), json!(true));
            m.insert("preset".to_string(), json!(preset_id));
        }
        resp
    }

    /// 校验外部程序规范（纯预检，不启动外部窗口）。
    pub fn validate_program_launch(&self, raw: &Value) -> Value {
        let Some(spec) = parse_program_launch_spec_from_value(raw) else {
            return json!({ "success": false, "error": "empty_program_path" });
        };
        let media = t3k_system::classify_path_media(&spec.path);
        json!({
            "success": true,
            "path": spec.path,
            "mediaClass": media,
            "validated": true,
        })
    }

    /// 供 RPC `keyboardRemapper.testLaunchProgram` 调用：若注入了宿主启动器且未传 `dryRun: true` 则真实试跑，
    /// 否则回退到 `validate_program_launch` 纯校验。
    pub fn test_launch_program(&self, raw: &Value) -> Value {
        let Some(spec) = parse_program_launch_spec_from_value(raw) else {
            return json!({ "success": false, "error": "empty_program_path" });
        };
        let dry_run = raw.get("dryRun").and_then(Value::as_bool).unwrap_or(false);
        let media = t3k_system::classify_path_media(&spec.path);
        if dry_run {
            return json!({
                "success": true,
                "path": spec.path,
                "mediaClass": media,
                "validated": true,
                "launched": false,
            });
        }
        let handler = self
            .launch_program_handler
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(launcher) = handler {
            return match launcher(&spec) {
                Ok(()) => json!({
                    "success": true,
                    "path": spec.path,
                    "mediaClass": media,
                    "validated": true,
                    "launched": true,
                }),
                Err(err) => json!({
                    "success": false,
                    "path": spec.path,
                    "mediaClass": media,
                    "error": err,
                    "launched": false,
                }),
            };
        }
        json!({
            "success": true,
            "path": spec.path,
            "mediaClass": media,
            "validated": true,
            "launched": false,
        })
    }

    fn rebuild_engine_from_settings(&self) {
        let settings = self.settings();
        let mut b = self.bundle.lock().unwrap_or_else(|p| p.into_inner());
        b.engine.clear_rules();
        b.program_table.clear();
        b.command_table.clear();
        b.macro_table.clear();
        b.workflow_table.clear();
        b.stripped_tracker.reset();

        let tap_action = match normalize_tap_action(&settings.caps_layer.tap_action) {
            "esc" => CapsTapAction::Escape,
            "none" => CapsTapAction::None,
            _ => CapsTapAction::ToggleCaps,
        };
        b.engine.set_caps_options(
            settings.caps_layer.enabled,
            tap_action,
            settings.caps_layer.shift_caps_toggles_native,
        );

        for app in &settings.excluded_apps {
            if !app.is_empty() {
                b.engine.add_excluded_app(app);
            }
        }
        for pt in &settings.passthrough_shortcuts {
            if let Some((mods, vk)) = parse_combo_string(pt) {
                b.engine.add_passthrough_shortcut(mods, vk);
            }
        }

        // 全局规则
        register_rule_slice(&mut b, 0, "", &settings.key_rules);
        register_rule_slice(&mut b, 1, "", &settings.shortcut_rules);
        register_rule_slice(&mut b, 2, "", &settings.caps_layer.rules);

        // 分应用规则按确定性优先级从低到高注册（多应用分组逆序 -> 单应用专属逆序）
        let mut multi_profiles = Vec::new();
        let mut single_profiles = Vec::new();
        for prof in &settings.app_profiles {
            if !prof.enabled {
                continue;
            }
            let procs: Vec<String> = if !prof.process_names.is_empty() {
                prof.process_names
                    .iter()
                    .map(|p| normalize_exe_base_lower(p))
                    .filter(|p| !p.is_empty())
                    .collect()
            } else {
                let single = normalize_exe_base_lower(&prof.process_name);
                if single.is_empty() {
                    Vec::new()
                } else {
                    vec![single]
                }
            };
            if procs.is_empty() {
                continue;
            }
            if procs.len() > 1 {
                multi_profiles.push((prof, procs));
            } else {
                single_profiles.push((prof, procs));
            }
        }

        for (prof, procs) in multi_profiles.into_iter().rev() {
            for proc_exe in &procs {
                register_rule_slice(&mut b, 0, proc_exe, &prof.key_rules);
                register_rule_slice(&mut b, 1, proc_exe, &prof.shortcut_rules);
                register_rule_slice(&mut b, 2, proc_exe, &prof.caps_rules);
            }
        }
        for (prof, procs) in single_profiles.into_iter().rev() {
            for proc_exe in &procs {
                register_rule_slice(&mut b, 0, proc_exe, &prof.key_rules);
                register_rule_slice(&mut b, 1, proc_exe, &prof.shortcut_rules);
                register_rule_slice(&mut b, 2, proc_exe, &prof.caps_rules);
            }
        }

        let bitmap = b.engine.trigger_vk_bitmap();
        for (slot, word) in self.trigger_vk_bitmap.iter().zip(bitmap) {
            slot.store(word, Ordering::Release);
        }

        let fs_susp = self.fullscreen_suspended.load(Ordering::Acquire);
        b.engine.set_enabled(settings.enabled);
        b.engine.set_fullscreen_suspended(fs_susp);
        let has_fs = b.engine.has_fullscreen_allowed_rules();
        self.has_fullscreen_allowed_rules
            .store(has_fs, Ordering::Release);
        self.has_active_state.store(false, Ordering::Release);
        self.enabled.store(settings.enabled, Ordering::Release);
    }

    /// 底层键盘钩子核心入口（无 FFI 开销直连 `RemapperEngine::process_key`，输出全量带 `"T3RO"` / `"T3KR"` 分层标记）。
    pub fn handle_hook_key(
        &self,
        vk: u32,
        is_down: bool,
        mods_mask: u8,
        is_injected: bool,
        extra_info: usize,
        fg_exe_override: Option<&str>,
    ) -> KeyboardHookDecision {
        // 0. 零开销总开关短路
        if !self.enabled.load(Ordering::Acquire) {
            return KeyboardHookDecision::default();
        }
        // 1. 自身 T3RO / T3KR / T3KB / T3PQ / T3KT / T3FG 注入防自环拦截（F13..F24 显式放行；E2E 显式授权非自有注入放行）
        if !should_accept_low_level_key_event(
            vk,
            is_injected,
            extra_info,
            allow_injected_keyboard_from_env(),
        ) {
            return KeyboardHookDecision::default();
        }
        // 2. #537 铁律 1：全屏且零全屏豁免规则、无残留按住态 -> O(1) 原子短路直通，0 锁竞争！
        let has_active = self.has_active_state.load(Ordering::Acquire);
        if self.fullscreen_suspended.load(Ordering::Acquire)
            && !self.has_fullscreen_allowed_rules.load(Ordering::Acquire)
            && !has_active
        {
            self.fullscreen_short_circuit_hits
                .fetch_add(1, Ordering::Relaxed);
            return KeyboardHookDecision {
                consumed: false,
                short_circuited_fullscreen: true,
                commands: Vec::new(),
                raw_actions: Vec::new(),
            };
        }
        // 3. 256 位触发 VK 兴趣位图 <3ns 无锁直通无关按键
        if !has_active && !self.is_trigger_vk_watched_fast(vk) {
            return KeyboardHookDecision::default();
        }

        let fg_owned;
        let fg_exe = match fg_exe_override {
            Some(exe) => exe,
            None => {
                fg_owned = self
                    .cached_fg_exe
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                &fg_owned
            }
        };

        let mut b = self.bundle.lock().unwrap_or_else(|p| p.into_inner());
        let mut raw_actions = Vec::with_capacity(4);
        let consumed = b
            .engine
            .process_key(vk, is_down, mods_mask, fg_exe, &mut raw_actions);
        self.has_active_state
            .store(b.engine.has_active_state(), Ordering::Release);

        if !consumed {
            return KeyboardHookDecision {
                consumed: false,
                short_circuited_fullscreen: false,
                commands: Vec::new(),
                raw_actions,
            };
        }

        let mut commands = Vec::with_capacity(raw_actions.len() + 4);
        for act in &raw_actions {
            let strip = (act.flags & REMAP_ACTION_FLAG_STRIP_SOURCE_MODS) != 0;
            let is_repeat = (act.flags & REMAP_ACTION_FLAG_IS_REPEAT) != 0;
            match act.kind {
                k if k == RemapActionKind::KeyDown as u8 => {
                    // 接入 StrippedModifierTracker：带源修饰键映射为纯键按下时，精准软释放左右物理修饰键
                    if strip && act.source_mods != 0 && !is_repeat {
                        let stripped_bits = resolve_physical_mod_bits_for_mask(act.source_mods);
                        let newly_released =
                            b.stripped_tracker.acquire_for_key_down(vk, stripped_bits);
                        if newly_released != 0 {
                            for mvk in expand_physical_mod_bits_to_vks(newly_released) {
                                commands.push(KeyboardDispatchCommand::KeySynthesis(
                                    TaggedKeySynthesis::internal_control(mvk, true),
                                ));
                            }
                        }
                    }
                    commands.push(KeyboardDispatchCommand::KeySynthesis(
                        TaggedKeySynthesis::remapped_output(act.vk, false),
                    ));
                }
                k if k == RemapActionKind::KeyUp as u8 => {
                    commands.push(KeyboardDispatchCommand::KeySynthesis(
                        TaggedKeySynthesis::remapped_output(act.vk, true),
                    ));
                    // 触发键抬起时递减引用计数；仅当物理修饰键槽位计数归零时按真实按住态复原
                    let zeroed_bits = b.stripped_tracker.release_for_key_up(vk);
                    if zeroed_bits != 0 {
                        let async_phys = query_async_physical_mod_bits();
                        let restore_bits = if async_phys != 0 {
                            zeroed_bits & async_phys
                        } else {
                            zeroed_bits
                        };
                        for mvk in expand_physical_mod_bits_to_vks(restore_bits) {
                            commands.push(KeyboardDispatchCommand::KeySynthesis(
                                TaggedKeySynthesis::internal_control(mvk, false),
                            ));
                        }
                    }
                }
                k if k == RemapActionKind::SendCombo as u8 => {
                    commands.push(KeyboardDispatchCommand::SendCombo {
                        target_mods: act.target_mods,
                        source_mods: act.source_mods,
                        vk: act.vk,
                        output_tag: TAG_REMAPPER_OUTPUT,
                    });
                }
                k if k == RemapActionKind::SendTextIndex as u8 => {
                    if let Some(txt) = b.engine.get_text(act.payload_index) {
                        commands.push(KeyboardDispatchCommand::SendText {
                            text: txt.to_string(),
                            source_mods: act.source_mods,
                            control_tag: TAG_REMAPPER_INTERNAL,
                        });
                    }
                }
                k if k == RemapActionKind::TapToggleCaps as u8 => {
                    commands.push(KeyboardDispatchCommand::TapToggleCaps {
                        output_tag: TAG_REMAPPER_OUTPUT,
                    });
                }
                k if k == RemapActionKind::TapEscape as u8 => {
                    commands.push(KeyboardDispatchCommand::TapEscape {
                        output_tag: TAG_REMAPPER_OUTPUT,
                    });
                }
                k if k == RemapActionKind::LaunchProgramIndex as u8 => {
                    if let Some(spec) = b.program_table.get(act.payload_index as usize) {
                        commands.push(KeyboardDispatchCommand::LaunchProgram { spec: spec.clone() });
                    }
                }
                k if k == RemapActionKind::ExecCommandIndex as u8 => {
                    if let Some(cmd) = b.command_table.get(act.payload_index as usize) {
                        commands.push(KeyboardDispatchCommand::ExecCommand {
                            command_id: cmd.command_id.clone(),
                            param: cmd.param.clone(),
                        });
                    }
                }
                k if k == RemapActionKind::ExecMacroIndex as u8 => {
                    if let Some(seq) = b.macro_table.get(act.payload_index as usize) {
                        commands.push(KeyboardDispatchCommand::ExecMacro {
                            sequence: seq.clone(),
                            strip_source_mods: strip,
                            source_mods: act.source_mods,
                        });
                    }
                }
                k if k == RemapActionKind::ExecWorkflowIndex as u8 => {
                    if let Some(wf_id) = b.workflow_table.get(act.payload_index as usize) {
                        commands.push(KeyboardDispatchCommand::ExecWorkflow {
                            workflow_id: wf_id.clone(),
                            strip_source_mods: strip,
                            source_mods: act.source_mods,
                        });
                    }
                }
                _ => {}
            }
        }

        KeyboardHookDecision {
            consumed: true,
            short_circuited_fullscreen: false,
            commands,
            raw_actions,
        }
    }
}

fn register_rule_slice(
    b: &mut EngineBundle,
    rule_kind: u8,
    app_exe: &str,
    rules: &[KeyboardRemapRule],
) {
    for rule in rules {
        if !rule.enabled {
            continue;
        }
        let target = match rule.target_type {
            RemapTargetType::Disabled => RemapTarget::Disabled,
            RemapTargetType::Key => {
                let vk = parse_key_name_to_vk(&rule.target_value);
                if vk == 0 {
                    continue;
                }
                RemapTarget::Key(vk)
            }
            RemapTargetType::Combo => {
                let Some((mods, vk)) = parse_combo_string(&rule.target_value) else {
                    continue;
                };
                RemapTarget::Combo { mods, vk }
            }
            RemapTargetType::Text => {
                if rule.target_value.is_empty() {
                    continue;
                }
                let idx = b.engine.add_text(&rule.target_value);
                RemapTarget::Text(idx)
            }
            RemapTargetType::Program => {
                let spec = rule.program.clone().unwrap_or_else(|| ProgramLaunchSpec {
                    path: rule.target_value.trim().to_string(),
                    ..Default::default()
                });
                if spec.path.is_empty() {
                    continue;
                }
                let idx = b.program_table.len() as u32;
                b.program_table.push(spec);
                RemapTarget::Program(idx)
            }
            RemapTargetType::Builtin => {
                if rule.target_value.trim().is_empty() {
                    continue;
                }
                let idx = b.command_table.len() as u32;
                b.command_table.push(CommandEntry {
                    command_id: rule.target_value.trim().to_string(),
                    param: rule.command_param.clone().unwrap_or_default(),
                });
                RemapTarget::Command {
                    index: idx,
                    repeatable: false,
                }
            }
            RemapTargetType::Macro => {
                if rule.macro_steps.is_empty() {
                    continue;
                }
                let idx = b.macro_table.len() as u32;
                b.macro_table.push(MacroSequenceSpec {
                    steps: rule.macro_steps.clone(),
                });
                RemapTarget::Macro(idx)
            }
            RemapTargetType::Workflow => {
                let wf_id = rule
                    .workflow_id
                    .as_deref()
                    .unwrap_or(&rule.target_value)
                    .trim()
                    .to_string();
                if wf_id.is_empty() {
                    continue;
                }
                let idx = b.workflow_table.len() as u32;
                b.workflow_table.push(wf_id);
                RemapTarget::Workflow(idx)
            }
        };

        // #537 铁律 3：分应用专属规则天然全屏放行，全局规则严格受单条 allow_in_fullscreen 控制
        let allow_fs = rule.allow_in_fullscreen || !app_exe.is_empty();
        match rule_kind {
            0 => {
                let trig_vk = parse_key_name_to_vk(&rule.trigger);
                if trig_vk != 0 {
                    b.engine.add_key_rule_with_full_options(
                        app_exe,
                        trig_vk,
                        target,
                        rule.only_without_modifiers,
                        allow_fs,
                    );
                }
            }
            1 => {
                if let Some((mods, vk)) = parse_combo_string(&rule.trigger)
                    && mods != 0
                    && !is_os_protected_combo(mods, vk)
                {
                    b.engine
                        .add_shortcut_rule_with_options(app_exe, mods, vk, target, allow_fs);
                }
            }
            _ => {
                let trig_vk = parse_key_name_to_vk(&rule.trigger);
                if trig_vk != 0 {
                    b.engine
                        .add_caps_rule_with_options(app_exe, trig_vk, target, allow_fs);
                }
            }
        }
    }
}

fn normalize_tap_action(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "esc" | "escape" => "esc",
        "none" | "disabled" => "none",
        _ => "toggle_caps",
    }
}

fn parse_rule_list(arr: &[Value], id_prefix: &str) -> Vec<KeyboardRemapRule> {
    let mut out = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let trigger = obj
            .get("trigger")
            .or_else(|| obj.get("key"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if trigger.is_empty() {
            continue;
        }
        let target_type = RemapTargetType::parse_loose(
            obj.get("targetType")
                .and_then(Value::as_str)
                .unwrap_or("key"),
        );
        let mut target_value = obj
            .get("targetValue")
            .or_else(|| obj.get("target"))
            .map(|v| match v {
                Value::String(s) => s.clone(),
                Value::Number(n) => n.to_string(),
                _ => String::new(),
            })
            .unwrap_or_default();

        let mut program = None;
        let mut macro_steps = Vec::new();
        let mut workflow_id = None;

        match target_type {
            RemapTargetType::Program => {
                let prog_val = obj.get("program").cloned().unwrap_or_else(|| json!({}));
                let path = prog_val
                    .get("path")
                    .and_then(Value::as_str)
                    .unwrap_or(&target_value)
                    .trim()
                    .to_string();
                if path.is_empty() {
                    continue;
                }
                if target_value.is_empty() {
                    target_value = path.clone();
                }
                program = Some(ProgramLaunchSpec {
                    path,
                    args: prog_val
                        .get("args")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    working_dir: prog_val
                        .get("workingDir")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                    hide_window: prog_val
                        .get("hideWindow")
                        .and_then(Value::as_bool)
                        .unwrap_or(true),
                    run_as_admin: prog_val
                        .get("runAsAdmin")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    run_mode: ProgramRunMode::parse_loose(
                        prog_val
                            .get("runMode")
                            .and_then(Value::as_str)
                            .unwrap_or("activate_or_run"),
                    ),
                });
            }
            RemapTargetType::Disabled => target_value.clear(),
            RemapTargetType::Macro => {
                let raw_steps = obj
                    .get("macroSteps")
                    .cloned()
                    .unwrap_or_else(|| json!([]));
                macro_steps = parse_macro_steps_json(&raw_steps);
                if macro_steps.is_empty() {
                    continue;
                }
                target_value = format_macro_steps_summary(&macro_steps);
            }
            RemapTargetType::Workflow => {
                let wf = obj
                    .get("workflowId")
                    .and_then(Value::as_str)
                    .unwrap_or(&target_value)
                    .trim()
                    .to_string();
                if wf.is_empty() {
                    continue;
                }
                target_value = wf.clone();
                workflow_id = Some(wf);
            }
            _ => {
                if target_value.is_empty() {
                    continue;
                }
            }
        }

        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("{id_prefix}-{idx}"));
        let label = obj
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or(&target_value)
            .to_string();

        out.push(KeyboardRemapRule {
            id,
            trigger,
            target_type,
            target_value,
            label,
            enabled: obj.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            only_without_modifiers: obj
                .get("onlyWithoutModifiers")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            allow_in_fullscreen: obj
                .get("allowInFullscreen")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            program,
            command_param: obj
                .get("commandParam")
                .or_else(|| obj.get("builtinParam"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
            macro_steps,
            workflow_id,
        });
    }
    out
}

fn parse_app_profiles(arr: &[Value]) -> Vec<AppRemapProfile> {
    let mut out = Vec::new();
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let procs = normalize_profile_process_names(item);
        if procs.is_empty() {
            continue;
        }
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("profile-{idx}"));
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or(&procs[0])
            .to_string();
        out.push(AppRemapProfile {
            id,
            name,
            process_name: procs[0].clone(),
            process_names: procs,
            enabled: obj.get("enabled").and_then(Value::as_bool).unwrap_or(true),
            key_rules: obj
                .get("keyRules")
                .and_then(Value::as_array)
                .map(|a| parse_rule_list(a, "app-key"))
                .unwrap_or_default(),
            shortcut_rules: obj
                .get("shortcutRules")
                .and_then(Value::as_array)
                .map(|a| parse_rule_list(a, "app-sc"))
                .unwrap_or_default(),
            caps_rules: obj
                .get("capsRules")
                .and_then(Value::as_array)
                .map(|a| parse_rule_list(a, "app-caps"))
                .unwrap_or_default(),
        });
    }
    out
}

fn parse_allow_injected_env_value(val: Option<&std::ffi::OsStr>) -> bool {
    let Some(os) = val else {
        return false;
    };
    if os.is_empty() {
        return false;
    }
    match os.to_str() {
        Some(raw) => {
            let t = raw.trim();
            !t.is_empty() && t != "0" && !t.eq_ignore_ascii_case("false")
        }
        None => true,
    }
}

fn allow_injected_keyboard_from_env() -> bool {
    static ALLOW_INJECTED_KBD: OnceLock<bool> = OnceLock::new();
    *ALLOW_INJECTED_KBD.get_or_init(|| {
        parse_allow_injected_env_value(
            std::env::var_os("TOOLS3000_ALLOW_INJECTED_KEYBOARD").as_deref(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsStr;

    #[test]
    fn allow_injected_keyboard_guard_rejects_internal_tags_and_honors_flag() {
        // 1. 环境变量解析逻辑（不污染进程全局 env）
        assert!(!parse_allow_injected_env_value(None));
        assert!(!parse_allow_injected_env_value(Some(OsStr::new(""))));
        assert!(!parse_allow_injected_env_value(Some(OsStr::new("   "))));
        assert!(!parse_allow_injected_env_value(Some(OsStr::new("0"))));
        assert!(!parse_allow_injected_env_value(Some(OsStr::new("false"))));
        assert!(!parse_allow_injected_env_value(Some(OsStr::new("FALSE"))));
        assert!(parse_allow_injected_env_value(Some(OsStr::new("1"))));
        assert!(parse_allow_injected_env_value(Some(OsStr::new("true"))));

        // 2. 自身 T3RO 与内部合成标签即使 allow_injected=true 也必须无条件拒绝，杜绝自循环
        for tag in [
            TAG_REMAPPER_OUTPUT,
            TAG_REMAPPER_INTERNAL,
            t3k_hooks::constants::TAG_INTERNAL_KB,
            t3k_hooks::constants::TAG_INTERNAL_PASTE_QUEUE,
            t3k_hooks::constants::TAG_INTERNAL_TEXT_EXPANDER,
            t3k_hooks::constants::TAG_INTERNAL_WINDOWKIT_FG,
        ] {
            assert!(
                !should_accept_low_level_key_event(b'A' as u32, true, tag, true),
                "internal tag {tag:#x} must always be rejected even when allow_injected=true"
            );
        }

        // 3. 普通非 F13..=F24 注入按键：allow_injected=false 拒绝，allow_injected=true 放行
        assert!(!should_accept_low_level_key_event(b'A' as u32, true, 0, false));
        assert!(should_accept_low_level_key_event(b'A' as u32, true, 0, true));

        // 4. F13..=F24 与非注入物理按键均按原契约放行
        assert!(should_accept_low_level_key_event(0x7C, true, 0, false));
        assert!(should_accept_low_level_key_event(b'A' as u32, false, 0, false));
    }
}
