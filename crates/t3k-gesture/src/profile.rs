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

    /// 创建出厂默认全局 Profile。
    pub fn create_default_global() -> Self {
        let mut p = Self::new("default");
        let defaults = [
            ("L", GestureAction::builtin("后退", BuiltinCommand::NavigateBack)),
            ("R", GestureAction::builtin("前进", BuiltinCommand::NavigateForward)),
            ("U", GestureAction::send_keys("向上滚动 / 顶部", "Home")),
            ("D", GestureAction::send_keys("向下滚动 / 底部", "End")),
            ("D-R", GestureAction::builtin("关闭标签页", BuiltinCommand::CloseTab)),
            ("D-L", GestureAction::builtin("恢复关闭标签页", BuiltinCommand::ReopenClosedTab)),
            ("U-L", GestureAction::builtin("最大化/还原窗口", BuiltinCommand::MaximizeRestoreWindow)),
            ("U-R", GestureAction::builtin("最小化窗口", BuiltinCommand::MinimizeWindow)),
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
