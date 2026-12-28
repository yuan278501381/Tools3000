//! 手势配置集 (`GestureProfile`) 与分层覆写解析模型。
//!
//! 严格对照原 C++ `src/gesture/GestureProfile.{h,cpp}`：
//! - 应用优先覆写 > 应用显式禁用阻断（绝不回退全局）> 全局无缝继承；
//! - 支持三态触发器开关 (`Default` / `Enabled` / `Disabled`)、前缀冲突检测与 Issue `#481` 迁移。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::action::{ActionType, BuiltinCommand, GestureAction, GestureMapping, KeyStroke};
use crate::constants::{
    DESKTOP_SPECIAL_PROFILE_NAME, EMPTY_SPACE_DOUBLE_CLICK_CODE, TASKBAR_SPECIAL_PROFILE_NAME,
};
use crate::input_policy::{
    ROCKER_CODE_LEFT_MIDDLE, ROCKER_CODE_LEFT_RIGHT, ROCKER_CODE_RIGHT_LEFT,
    ROCKER_CODE_RIGHT_MIDDLE, StrokeSuffixMask, extract_stroke_suffix_from_code,
    required_edge_trigger_key_for_upper_code, stroke_suffix_mask_bit_for_name,
};
use crate::reinject_guard::{GestureTriggerMask, SpecialTargetBypassState, TriggerMode};

/// 触发方式三态模型。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TriggerModeState {
    #[default]
    Default = 0,
    Enabled = 1,
    Disabled = 2,
}

impl TriggerModeState {
    pub fn parse_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "enabled" | "1" => Self::Enabled,
            "disabled" | "2" => Self::Disabled,
            _ => Self::Default,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
        }
    }
}

/// 单个手势配置集（全局默认、浏览器专用、桌面/任务栏或自定义应用专属）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GestureProfile {
    pub name: String,
    #[serde(default)]
    pub mappings: Vec<GestureMapping>,
    #[serde(default)]
    pub trigger_states: HashMap<String, TriggerModeState>,
}

impl GestureProfile {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            mappings: Vec::new(),
            trigger_states: HashMap::new(),
        }
    }

    pub fn add_mapping(&mut self, mut mapping: GestureMapping) {
        if mapping.id.is_empty() {
            mapping.id = mapping.gesture_code.clone();
        }
        if let Some(existing) = self
            .mappings
            .iter_mut()
            .find(|m| m.gesture_code == mapping.gesture_code)
        {
            *existing = mapping;
        } else {
            self.mappings.push(mapping);
        }
    }

    pub fn remove_mapping(&mut self, gesture_code: &str) -> bool {
        let before = self.mappings.len();
        self.mappings.retain(|m| m.gesture_code != gesture_code);
        self.mappings.len() != before
    }

    pub fn set_mapping_enabled(&mut self, gesture_code: &str, enabled: bool) -> bool {
        if let Some(m) = self
            .mappings
            .iter_mut()
            .find(|m| m.gesture_code == gesture_code)
        {
            m.enabled = enabled;
            return true;
        }
        false
    }

    pub fn find_mapping(&self, gesture_code: &str) -> Option<&GestureMapping> {
        self.mappings
            .iter()
            .find(|m| m.gesture_code == gesture_code)
    }

    pub fn find_action(&self, gesture_code: &str) -> Option<&GestureAction> {
        self.find_mapping(gesture_code)
            .filter(|m| m.enabled)
            .map(|m| &m.action)
    }

    pub fn reorder_mappings(&mut self, ordered_codes: &[String]) {
        let mut by_code: HashMap<String, GestureMapping> = self
            .mappings
            .drain(..)
            .map(|m| (m.gesture_code.clone(), m))
            .collect();
        for code in ordered_codes {
            if let Some(item) = by_code.remove(code) {
                self.mappings.push(item);
            }
        }
        let mut rest: Vec<GestureMapping> = by_code.into_values().collect();
        rest.sort_by(|a, b| a.gesture_code.cmp(&b.gesture_code));
        self.mappings.extend(rest);
    }

    /// 检测前缀冲突（如 `"L"` 与 `"L-U"`）。
    pub fn detect_conflicts(&self, gesture_code: &str) -> Vec<String> {
        let mut conflicts = Vec::new();
        let needle_dash = format!("{gesture_code}-");
        for m in &self.mappings {
            if m.gesture_code == gesture_code {
                continue;
            }
            let existing_dash = format!("{}-", m.gesture_code);
            if m.gesture_code.starts_with(&needle_dash) || gesture_code.starts_with(&existing_dash)
            {
                conflicts.push(m.gesture_code.clone());
            }
        }
        conflicts
    }

    pub fn get_trigger_state(&self, trigger_key: &str) -> TriggerModeState {
        self.trigger_states
            .get(trigger_key)
            .copied()
            .unwrap_or(TriggerModeState::Default)
    }

    pub fn set_trigger_state(&mut self, trigger_key: impl Into<String>, state: TriggerModeState) {
        self.trigger_states.insert(trigger_key.into(), state);
    }

    /// 兼容原版 C++ `config.json` 与 GPUI 设置页的 Profile JSON 解析器。
    pub fn from_json_compat(v: &serde_json::Value) -> Option<Self> {
        let obj = v.as_object()?;
        let name = obj
            .get("name")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("default")
            .to_string();
        let mut prof = Self::new(name);
        if let Some(arr) = obj.get("mappings").and_then(serde_json::Value::as_array) {
            for item in arr {
                if let Some(m) = GestureMapping::from_json_compat(item) {
                    prof.add_mapping(m);
                }
            }
        }
        if let Some(ts) = obj
            .get("triggerStates")
            .and_then(serde_json::Value::as_object)
        {
            for (k, val) in ts {
                if let Some(s) = val.as_str() {
                    prof.set_trigger_state(k.clone(), TriggerModeState::parse_str(s));
                }
            }
        }
        Some(prof)
    }

    /// 导出与原版 C++ / GPUI 设置页 100% 兼容的 Profile JSON。
    pub fn to_compat_json(&self) -> serde_json::Value {
        let mappings: Vec<serde_json::Value> =
            self.mappings.iter().map(GestureMapping::to_compat_json).collect();
        let mut trigger_states = serde_json::Map::new();
        for (k, st) in &self.trigger_states {
            trigger_states.insert(k.clone(), serde_json::json!(st.as_str()));
        }
        serde_json::json!({
            "name": self.name,
            "mappings": mappings,
            "triggerStates": trigger_states,
        })
    }

    /// 创建出厂默认全局 Profile（对齐原版核心预设：8 方向、滚轮、双键摇杆与边缘滚轮）。
    pub fn create_default_global() -> Self {
        let mut p = Self::new("default");
        let defaults = [
            ("L", GestureAction::builtin("后退", BuiltinCommand::NavigateBack)),
            ("R", GestureAction::builtin("前进", BuiltinCommand::NavigateForward)),
            ("U", GestureAction::builtin("回到顶部", BuiltinCommand::ScrollToTop)),
            ("D", GestureAction::builtin("滚动到底部", BuiltinCommand::ScrollToBottom)),
            ("D-R", GestureAction::builtin("关闭标签页", BuiltinCommand::CloseTab)),
            ("D-L", GestureAction::builtin("恢复关闭标签页", BuiltinCommand::ReopenClosedTab)),
            ("U-L", GestureAction::builtin("最大化/还原窗口", BuiltinCommand::MaximizeRestoreWindow)),
            ("U-R", GestureAction::builtin("最小化窗口", BuiltinCommand::MinimizeWindow)),
            ("WheelUp", GestureAction::send_keys("上一个标签页", "Ctrl+Shift+Tab")),
            ("WheelDown", GestureAction::send_keys("下一个标签页", "Ctrl+Tab")),
            (ROCKER_CODE_RIGHT_LEFT, GestureAction::builtin("后退", BuiltinCommand::NavigateBack)),
            (ROCKER_CODE_LEFT_RIGHT, GestureAction::builtin("前进", BuiltinCommand::NavigateForward)),
            (ROCKER_CODE_RIGHT_MIDDLE, GestureAction::builtin("关闭标签页", BuiltinCommand::CloseTab)),
            ("TopEdge+WheelUp", GestureAction::builtin("音量加", BuiltinCommand::VolumeUp)),
            ("TopEdge+WheelDown", GestureAction::builtin("音量减", BuiltinCommand::VolumeDown)),
            ("BottomEdge+WheelUp", GestureAction::builtin("上一个虚拟桌面", BuiltinCommand::PrevVirtualDesktop)),
            ("BottomEdge+WheelDown", GestureAction::builtin("下一个虚拟桌面", BuiltinCommand::NextVirtualDesktop)),
            ("LeftEdge+WheelUp", GestureAction::builtin("调高屏幕亮度", BuiltinCommand::BrightnessUp)),
            ("LeftEdge+WheelDown", GestureAction::builtin("调低屏幕亮度", BuiltinCommand::BrightnessDown)),
            ("RightEdge+WheelUp", GestureAction::builtin("调高当前应用音量", BuiltinCommand::AppVolumeUp)),
            ("RightEdge+WheelDown", GestureAction::builtin("调低当前应用音量", BuiltinCommand::AppVolumeDown)),
        ];
        for (code, action) in defaults {
            p.add_mapping(GestureMapping {
                id: code.to_string(),
                enabled: true,
                instant_execute: false,
                silent_toast: false,
                gesture_code: code.to_string(),
                action,
            });
        }
        p
    }

    /// 创建浏览器专用 Profile。
    pub fn create_browser_profile() -> Self {
        let mut p = Self::new("browser");
        p.add_mapping(GestureMapping {
            id: "U-D".to_string(),
            enabled: true,
            instant_execute: false,
            silent_toast: false,
            gesture_code: "U-D".to_string(),
            action: GestureAction::send_keys("刷新页面", "Ctrl+R"),
        });
        p
    }

    /// 创建桌面专属 Profile（含默认关闭的空白处左键双击 `LDBL` 预设）。
    pub fn create_desktop_profile() -> Self {
        let mut p = Self::new(DESKTOP_SPECIAL_PROFILE_NAME);
        p.set_trigger_state("right", TriggerModeState::Disabled);
        p.add_mapping(GestureMapping {
            id: EMPTY_SPACE_DOUBLE_CLICK_CODE.to_string(),
            enabled: false,
            instant_execute: true,
            silent_toast: true,
            gesture_code: EMPTY_SPACE_DOUBLE_CLICK_CODE.to_string(),
            action: GestureAction::builtin("呼出搜索", BuiltinCommand::ToggleSearch),
        });
        p
    }

    /// 创建任务栏专属 Profile（含默认关闭的空白处左键双击 `LDBL` 预设）。
    pub fn create_taskbar_profile() -> Self {
        let mut p = Self::new(TASKBAR_SPECIAL_PROFILE_NAME);
        p.set_trigger_state("right", TriggerModeState::Disabled);
        p.add_mapping(GestureMapping {
            id: EMPTY_SPACE_DOUBLE_CLICK_CODE.to_string(),
            enabled: false,
            instant_execute: true,
            silent_toast: true,
            gesture_code: EMPTY_SPACE_DOUBLE_CLICK_CODE.to_string(),
            action: GestureAction::builtin("任务管理器", BuiltinCommand::OpenTaskManager),
        });
        p
    }
}

/// 分层覆写解析来源。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum EffectiveMappingOrigin {
    #[default]
    None,
    AppOverride,
    AppDisabled,
    GlobalInherited,
    GlobalDisabled,
}

/// 分层覆写解析结果（SSOT）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EffectiveMappingResult {
    pub origin: EffectiveMappingOrigin,
    pub mapping: Option<GestureMapping>,
    pub source_profile_name: String,
}

impl EffectiveMappingResult {
    pub fn is_active(&self) -> bool {
        matches!(
            self.origin,
            EffectiveMappingOrigin::AppOverride | EffectiveMappingOrigin::GlobalInherited
        ) && self.mapping.as_ref().is_some_and(|m| m.enabled)
    }

    pub const fn is_explicitly_blocked_by_app(&self) -> bool {
        matches!(self.origin, EffectiveMappingOrigin::AppDisabled)
    }
}

/// 分层覆盖解析 SSOT：应用显式禁用阻断绝不回退全局；应用未定义则无缝继承全局启用条目。
pub fn resolve_effective_mapping(
    profile: Option<&GestureProfile>,
    global_profile: Option<&GestureProfile>,
    gesture_code: &str,
) -> EffectiveMappingResult {
    if let Some(prof) = profile
        && prof.name != "default"
        && let Some(m) = prof.find_mapping(gesture_code)
    {
        return EffectiveMappingResult {
            origin: if m.enabled {
                EffectiveMappingOrigin::AppOverride
            } else {
                EffectiveMappingOrigin::AppDisabled
            },
            mapping: Some(m.clone()),
            source_profile_name: prof.name.clone(),
        };
    }

    if let Some(g) = global_profile
        && let Some(m) = g.find_mapping(gesture_code)
    {
        return EffectiveMappingResult {
            origin: if m.enabled {
                EffectiveMappingOrigin::GlobalInherited
            } else {
                EffectiveMappingOrigin::GlobalDisabled
            },
            mapping: Some(m.clone()),
            source_profile_name: g.name.clone(),
        };
    }

    EffectiveMappingResult::default()
}

pub fn resolve_effective_action(
    profile: Option<&GestureProfile>,
    global_profile: Option<&GestureProfile>,
    gesture_code: &str,
) -> Option<GestureAction> {
    let res = resolve_effective_mapping(profile, global_profile, gesture_code);
    if res.is_active() {
        res.mapping.map(|m| m.action)
    } else {
        None
    }
}

/// Issue `#481` 一次性安全迁移：移除旧版 browser Profile 出厂误覆写的 `D-R -> Ctrl+V`，
/// 绝不误删用户自定义的任何 `D-R` 映射。
pub fn migrate_legacy_browser_profile_dr(browser_profile: &mut GestureProfile) -> bool {
    if browser_profile.name != "browser" {
        return false;
    }
    let ctrl_v = KeyStroke::parse_str("Ctrl+V");
    let should_remove = browser_profile.find_mapping("D-R").is_some_and(|m| {
        m.action.action_type == ActionType::SendKeys
            && m.action.key_stroke == ctrl_v
            && (m.action.name.is_empty()
                || m.action.name.eq_ignore_ascii_case("paste")
                || m.action.name == "粘贴")
    });
    if should_remove {
        browser_profile.remove_mapping("D-R")
    } else {
        false
    }
}

/// 单一事实源：基于持久化的顶层主触发模式与全量 Profiles 计算底层钩子有效激活触发位掩码（双向可升可降）。
pub fn compute_active_trigger_mask(
    configured_mode: TriggerMode,
    profiles: &HashMap<String, GestureProfile>,
) -> u32 {
    let default_prof = profiles.get("default");

    let has_enabled_mapping_for_button = |trigger_key: &str, token_upper: &str| -> bool {
        let plus_token = format!("+{token_upper}");
        for prof in profiles.values() {
            if prof.get_trigger_state(trigger_key) == TriggerModeState::Disabled {
                continue;
            }
            for m in &prof.mappings {
                if !m.enabled || m.action.action_type == ActionType::None {
                    continue;
                }
                let up = m.gesture_code.to_ascii_uppercase();
                if up.starts_with("TOPEDGE+")
                    || up.starts_with("BOTTOMEDGE+")
                    || up.starts_with("LEFTEDGE+")
                    || up.starts_with("RIGHTEDGE+")
                {
                    continue;
                }
                if up.starts_with(token_upper) || up.contains(&plus_token) {
                    return true;
                }
            }
        }
        false
    };

    let has_enabled_mapping_for_edge = |edge_key: &str| -> bool {
        for prof in profiles.values() {
            if prof.get_trigger_state(edge_key) == TriggerModeState::Disabled {
                continue;
            }
            for m in &prof.mappings {
                if !m.enabled || m.action.action_type == ActionType::None {
                    continue;
                }
                let up = m.gesture_code.to_ascii_uppercase();
                if required_edge_trigger_key_for_upper_code(&up) == Some(edge_key) {
                    return true;
                }
            }
        }
        false
    };

    let is_trigger_enabled = |key: &str, default_val: bool| -> bool {
        for prof in profiles.values() {
            if prof.get_trigger_state(key) == TriggerModeState::Enabled {
                return true;
            }
        }
        if default_prof.is_some_and(|d| d.get_trigger_state(key) == TriggerModeState::Disabled) {
            return false;
        }
        default_val
    };

    let default_right = !matches!(
        configured_mode,
        TriggerMode::MiddleOnly | TriggerMode::X1Only | TriggerMode::X2Only
    );
    let default_middle = configured_mode == TriggerMode::MiddleOnly
        || has_enabled_mapping_for_button("middle", "MIDDLE+");
    let default_x1 =
        configured_mode == TriggerMode::X1Only || has_enabled_mapping_for_button("xbutton1", "X1+");
    let default_x2 =
        configured_mode == TriggerMode::X2Only || has_enabled_mapping_for_button("xbutton2", "X2+");

    let entries: &[(&str, u32, bool)] = &[
        ("right", GestureTriggerMask::RIGHT, default_right),
        ("middle", GestureTriggerMask::MIDDLE, default_middle),
        ("xbutton1", GestureTriggerMask::X1, default_x1),
        ("xbutton2", GestureTriggerMask::X2, default_x2),
        ("left", GestureTriggerMask::LEFT, false),
        ("edge_top_slide", GestureTriggerMask::EDGE_TOP_SLIDE, has_enabled_mapping_for_edge("edge_top_slide")),
        ("edge_bottom_slide", GestureTriggerMask::EDGE_BOTTOM_SLIDE, has_enabled_mapping_for_edge("edge_bottom_slide")),
        ("edge_left_slide", GestureTriggerMask::EDGE_LEFT_SLIDE, has_enabled_mapping_for_edge("edge_left_slide")),
        ("edge_right_slide", GestureTriggerMask::EDGE_RIGHT_SLIDE, has_enabled_mapping_for_edge("edge_right_slide")),
        ("edge_top_wheel", GestureTriggerMask::EDGE_TOP_WHEEL, has_enabled_mapping_for_edge("edge_top_wheel")),
        ("edge_bottom_wheel", GestureTriggerMask::EDGE_BOTTOM_WHEEL, has_enabled_mapping_for_edge("edge_bottom_wheel")),
        ("edge_left_wheel", GestureTriggerMask::EDGE_LEFT_WHEEL, has_enabled_mapping_for_edge("edge_left_wheel")),
        ("edge_right_wheel", GestureTriggerMask::EDGE_RIGHT_WHEEL, has_enabled_mapping_for_edge("edge_right_wheel")),
        ("edge_top_middle_click", GestureTriggerMask::EDGE_TOP_MIDDLE_CLICK, has_enabled_mapping_for_edge("edge_top_middle_click")),
        ("edge_bottom_middle_click", GestureTriggerMask::EDGE_BOTTOM_MIDDLE_CLICK, has_enabled_mapping_for_edge("edge_bottom_middle_click")),
        ("edge_left_middle_click", GestureTriggerMask::EDGE_LEFT_MIDDLE_CLICK, has_enabled_mapping_for_edge("edge_left_middle_click")),
        ("edge_right_middle_click", GestureTriggerMask::EDGE_RIGHT_MIDDLE_CLICK, has_enabled_mapping_for_edge("edge_right_middle_click")),
        ("edge_top_right", GestureTriggerMask::EDGE_TOP_RIGHT, false),
        ("edge_top_middle", GestureTriggerMask::EDGE_TOP_MIDDLE, false),
        ("edge_top_left", GestureTriggerMask::EDGE_TOP_LEFT, false),
    ];

    let mut mask = GestureTriggerMask::NONE;
    for &(key, bit, def) in entries {
        if is_trigger_enabled(key, def) {
            mask |= bit;
        }
    }
    mask
}

/// 扫描全量启用映射中已绑定的轨迹末端后缀掩码。
pub fn compute_bound_stroke_suffix_mask(profiles: &HashMap<String, GestureProfile>) -> u32 {
    let mut mask = StrokeSuffixMask::NONE;
    for prof in profiles.values() {
        for m in &prof.mappings {
            if !m.enabled || m.action.action_type == ActionType::None {
                continue;
            }
            if let Some((_, suffix)) = extract_stroke_suffix_from_code(&m.gesture_code) {
                mask |= stroke_suffix_mask_bit_for_name(suffix);
            }
        }
    }
    mask
}

/// 计算 4 组双键摇杆是否处于有效绑定状态 `(rl, lr, rm, lm)`。
pub fn compute_rocker_bound_flags(
    active_profile: Option<&GestureProfile>,
    global_profile: Option<&GestureProfile>,
) -> (bool, bool, bool, bool) {
    let is_bound = |code: &str| -> bool {
        let res = resolve_effective_mapping(active_profile, global_profile, code);
        res.is_active()
            && res
                .mapping
                .is_some_and(|m| m.action.action_type != ActionType::None)
    };
    (
        is_bound(ROCKER_CODE_RIGHT_LEFT),
        is_bound(ROCKER_CODE_LEFT_RIGHT),
        is_bound(ROCKER_CODE_RIGHT_MIDDLE),
        is_bound(ROCKER_CODE_LEFT_MIDDLE),
    )
}

/// 统一计算任务栏 / 桌面特殊目标的 0ms 直通状态。
pub fn resolve_special_target_bypass(
    scope_evaluated: Option<&str>,
    profiles: &HashMap<String, GestureProfile>,
    default_special_profile: &str,
    missing_profile_disables_right: bool,
) -> SpecialTargetBypassState {
    let Some(scope_name) = scope_evaluated else {
        return SpecialTargetBypassState {
            right: true,
            middle: true,
            all: true,
        };
    };
    let default_prof = profiles.get("default");
    let target_name = if scope_name.is_empty() {
        default_special_profile
    } else {
        scope_name
    };
    let target_prof = profiles.get(target_name);
    let is_disabled = |key: &str, missing_disables: bool| -> bool {
        match target_prof {
            None => {
                missing_disables
                    || default_prof
                        .is_some_and(|d| d.get_trigger_state(key) == TriggerModeState::Disabled)
            }
            Some(tp) => match tp.get_trigger_state(key) {
                TriggerModeState::Disabled => true,
                TriggerModeState::Enabled => false,
                TriggerModeState::Default => default_prof
                    .is_some_and(|d| d.get_trigger_state(key) == TriggerModeState::Disabled),
            },
        }
    };
    SpecialTargetBypassState {
        right: is_disabled("right", missing_profile_disables_right),
        middle: is_disabled("middle", false),
        all: false,
    }
}
