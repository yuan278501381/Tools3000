//! 桌面与任务栏空白处左键双击 (`LDBL`) 检测状态机与 Fail-Closed 安全命中策略。
//!
//! 严格对照原 C++ `src/gesture/EmptySpaceDoubleClick.h`：
//! - 时间/空间容差匹配 + 防修饰键干扰 + 防拖拽后单击误判 + 防三连击双触发；
//! - 跨 PID 零误触 TrafficMonitor / EverythingToolbar 等第三方任务栏嵌入组件；
//! - Fail-Closed UIA/MSAA 空白处命中判定，绝不误触发桌面图标/重命名框/开始按钮/系统托盘。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::action::{ActionType, BuiltinCommand, GestureAction, GestureMapping};
use crate::constants::{
    DEFAULT_DOUBLE_CLICK_INTERVAL_MS, DESKTOP_SPECIAL_PROFILE_NAME, EMPTY_SPACE_DOUBLE_CLICK_CODE,
    MAX_DOUBLE_CLICK_INTERVAL_MS, MIN_DOUBLE_CLICK_INTERVAL_MS, MIN_DOUBLE_CLICK_RADIUS_PX,
    TASKBAR_SPECIAL_PROFILE_NAME,
};
use crate::geometry::TrackPoint;
use crate::profile::GestureProfile;

pub const UIA_CTRL_TYPE_LIST: i32 = 50008;
pub const UIA_CTRL_TYPE_TOOLBAR: i32 = 50021;
pub const UIA_CTRL_TYPE_CUSTOM: i32 = 50025;
pub const UIA_CTRL_TYPE_GROUP: i32 = 50026;
pub const UIA_CTRL_TYPE_WINDOW: i32 = 50032;
pub const UIA_CTRL_TYPE_PANE: i32 = 50033;

pub const MSAA_ROLE_WINDOW: i32 = 9;
pub const MSAA_ROLE_CLIENT: i32 = 10;
pub const MSAA_ROLE_PANE: i32 = 16;
pub const MSAA_ROLE_LIST: i32 = 33;

/// 空白处命中目标分类。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EmptySpaceHitTarget {
    #[default]
    None = 0,
    Desktop = 1,
    Taskbar = 2,
}

/// 双击时间与空间半径阈值。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DoubleClickThreshold {
    pub max_interval_ms: i64,
    pub max_delta_x: i32,
    pub max_delta_y: i32,
}

impl Default for DoubleClickThreshold {
    fn default() -> Self {
        Self {
            max_interval_ms: DEFAULT_DOUBLE_CLICK_INTERVAL_MS,
            max_delta_x: MIN_DOUBLE_CLICK_RADIUS_PX,
            max_delta_y: MIN_DOUBLE_CLICK_RADIUS_PX,
        }
    }
}

/// UIA 叶子元素与直接父元素元数据快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UiaEmptySpaceSnapshot {
    pub query_succeeded: bool,
    pub control_type: i32,
    pub class_name: String,
    pub automation_id: String,
    pub parent_class_name: String,
    pub parent_automation_id: String,
}

/// MSAA 桌面回退探针快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MsaaDesktopSnapshot {
    pub query_succeeded: bool,
    pub is_child_self: bool,
    pub role: i32,
}

/// 判断手势编码是否为 `"LDBL"`（忽略首尾空白与大小写）。
pub fn is_empty_space_double_click_code(code: &str) -> bool {
    code.trim().eq_ignore_ascii_case(EMPTY_SPACE_DOUBLE_CLICK_CODE)
}

/// 检查指定 Profile 是否启用了 `"LDBL"` 有效动作。
pub fn has_enabled_empty_space_double_click_in_profile(profile: &GestureProfile) -> bool {
    profile
        .find_mapping(EMPTY_SPACE_DOUBLE_CLICK_CODE)
        .is_some_and(|m| m.enabled && m.action.action_type != ActionType::None)
}

/// 综合判定桌面或任务栏配置集是否启用了任一 `"LDBL"` 映射。
pub fn has_any_enabled_empty_space_double_click_preset(
    profiles: &HashMap<String, GestureProfile>,
) -> bool {
    profiles
        .get(DESKTOP_SPECIAL_PROFILE_NAME)
        .is_some_and(has_enabled_empty_space_double_click_in_profile)
        || profiles
            .get(TASKBAR_SPECIAL_PROFILE_NAME)
            .is_some_and(has_enabled_empty_space_double_click_in_profile)
}

/// 纯逻辑左键双击时间/空间状态机（防修饰键干扰、防拖拽后误判、防三连击双触发）。
#[derive(Debug, Default, Clone, Copy)]
pub struct EmptySpaceDoubleClickMatcher {
    has_first_click: bool,
    left_pressed: bool,
    drag_exceeded_during_hold: bool,
    first_click_pt: TrackPoint,
    first_click_ms: i64,
}

impl EmptySpaceDoubleClickMatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn on_pointer_move(&mut self, pt: TrackPoint, threshold: DoubleClickThreshold) {
        if !self.left_pressed || self.drag_exceeded_during_hold {
            return;
        }
        let safe_dx = threshold.max_delta_x.max(1) as i64;
        let safe_dy = threshold.max_delta_y.max(1) as i64;
        let dx = (pt.x as i64 - self.first_click_pt.x as i64).abs();
        let dy = (pt.y as i64 - self.first_click_pt.y as i64).abs();
        if dx > safe_dx || dy > safe_dy {
            self.drag_exceeded_during_hold = true;
            self.has_first_click = false;
        }
    }

    pub fn on_left_up(&mut self, pt: TrackPoint, threshold: DoubleClickThreshold) {
        if self.left_pressed && self.has_first_click {
            let safe_dx = threshold.max_delta_x.max(1) as i64;
            let safe_dy = threshold.max_delta_y.max(1) as i64;
            let dx = (pt.x as i64 - self.first_click_pt.x as i64).abs();
            let dy = (pt.y as i64 - self.first_click_pt.y as i64).abs();
            if dx > safe_dx || dy > safe_dy {
                self.drag_exceeded_during_hold = true;
                self.has_first_click = false;
            }
        }
        self.left_pressed = false;
    }

    /// 处理左键按下事件：命中有效双击时返回 `true` 并立即消费复位（杜绝三连击双触发）。
    pub fn on_left_down(
        &mut self,
        pt: TrackPoint,
        now_ms: i64,
        modifiers: u8,
        threshold: DoubleClickThreshold,
    ) -> bool {
        if modifiers != 0 {
            self.reset();
            return false;
        }
        let safe_max_interval = threshold
            .max_interval_ms
            .clamp(MIN_DOUBLE_CLICK_INTERVAL_MS, MAX_DOUBLE_CLICK_INTERVAL_MS);
        let safe_dx = threshold.max_delta_x.max(1) as i64;
        let safe_dy = threshold.max_delta_y.max(1) as i64;

        if self.has_first_click && !self.drag_exceeded_during_hold {
            let dt = now_ms - self.first_click_ms;
            let dx = (pt.x as i64 - self.first_click_pt.x as i64).abs();
            let dy = (pt.y as i64 - self.first_click_pt.y as i64).abs();
            if dt >= 0 && dt <= safe_max_interval && dx <= safe_dx && dy <= safe_dy {
                self.has_first_click = false;
                self.left_pressed = true;
                self.drag_exceeded_during_hold = false;
                self.first_click_pt = pt;
                self.first_click_ms = now_ms;
                return true;
            }
        }

        self.has_first_click = true;
        self.left_pressed = true;
        self.drag_exceeded_during_hold = false;
        self.first_click_pt = pt;
        self.first_click_ms = now_ms;
        false
    }

    pub const fn has_pending_first_click(&self) -> bool {
        self.has_first_click
    }
}

/// 校验 Win32 窗口父链是否属于桌面空白处候选。
pub fn is_desktop_candidate_window_chain(
    hit_class: &str,
    ancestor_classes: &[&str],
    root_has_shell_def_view: bool,
    hit_pid: u32,
    root_pid: u32,
) -> bool {
    if hit_class.is_empty() {
        return false;
    }
    if hit_pid != 0 && root_pid != 0 && hit_pid != root_pid {
        return false;
    }
    let root_class = ancestor_classes.last().copied().unwrap_or(hit_class);
    let valid_root = root_class == "Progman" || (root_class == "WorkerW" && root_has_shell_def_view);
    if !valid_root {
        return false;
    }
    if hit_class.eq_ignore_ascii_case("Edit")
        || hit_class == "#32768"
        || hit_class.eq_ignore_ascii_case("Button")
    {
        return false;
    }
    if hit_class == "SysListView32" {
        return ancestor_classes.contains(&"SHELLDLL_DefView");
    }
    if hit_class == "SHELLDLL_DefView" || hit_class == "Progman" {
        return true;
    }
    hit_class == "WorkerW" && root_has_shell_def_view
}

/// 校验 Win32 窗口父链是否属于任务栏空白处候选（跨 PID 零误触第三方嵌入组件）。
pub fn is_taskbar_candidate_window_chain(
    hit_class: &str,
    ancestor_classes: &[&str],
    hit_pid: u32,
    root_pid: u32,
) -> bool {
    if hit_class.is_empty() {
        return false;
    }
    if hit_pid != 0 && root_pid != 0 && hit_pid != root_pid {
        return false;
    }
    let root_class = ancestor_classes.last().copied().unwrap_or(hit_class);
    if root_class != "Shell_TrayWnd" && root_class != "Shell_SecondaryTrayWnd" {
        return false;
    }
    let is_blocked = |cls: &str| {
        matches!(
            cls,
            "Start"
                | "TrayButton"
                | "TrayNotifyWnd"
                | "SysPager"
                | "ToolbarWindow32"
                | "TrayClockWClass"
                | "ClockButton"
                | "TrayShowDesktopButtonWClass"
                | "Button"
                | "SearchBox"
                | "TrayDummySearchControl"
                | "Edit"
                | "NotifyIconOverflowWindow"
                | "TopLevelWindowForOverflowXamlIsland"
                | "TaskListThumbnailWnd"
                | "XamlExplorerHostIslandWindow"
                | "#32768"
        )
    };
    if is_blocked(hit_class) {
        return false;
    }
    for &anc in ancestor_classes.iter().take(ancestor_classes.len().saturating_sub(1)) {
        if is_blocked(anc) {
            return false;
        }
    }
    true
}

/// UIA 桌面空白处 Fail-Closed 校验。
#[inline]
pub const fn is_desktop_empty_space_uia_hit(snap: &UiaEmptySpaceSnapshot) -> bool {
    snap.query_succeeded
        && matches!(
            snap.control_type,
            UIA_CTRL_TYPE_LIST | UIA_CTRL_TYPE_PANE | UIA_CTRL_TYPE_WINDOW
        )
}

/// MSAA 桌面空白处 Fail-Closed 校验。
#[inline]
pub const fn is_desktop_empty_space_msaa_hit(snap: &MsaaDesktopSnapshot) -> bool {
    snap.query_succeeded
        && snap.is_child_self
        && matches!(
            snap.role,
            MSAA_ROLE_LIST | MSAA_ROLE_CLIENT | MSAA_ROLE_WINDOW | MSAA_ROLE_PANE
        )
}

/// UIA Win10/Win11 任务栏空白处 Fail-Closed 校验。
pub fn is_taskbar_empty_space_uia_hit(snap: &UiaEmptySpaceSnapshot) -> bool {
    if !snap.query_succeeded {
        return false;
    }
    const BLOCKED: &[&str] = &[
        "systemtray",
        "traynotify",
        "trayclock",
        "notification",
        "controlcenter",
        "chevron",
        "showdesktop",
        "startbutton",
        "search",
        "taskview",
        "widgets",
        "widget",
        "copilot",
        "chat",
        "appid:",
        "tasklistbutton",
        "tasklistlabeled",
        "togglebutton",
        "omnibutton",
        "normalbutton",
        "clock",
        "inputindicator",
        "penworkspace",
        "touchkeyboard",
        "virtualtouchpad",
        "meetnow",
        "newsandinterests",
        "cortana",
        "overflow",
    ];
    let texts = [
        snap.class_name.to_ascii_lowercase(),
        snap.automation_id.to_ascii_lowercase(),
        snap.parent_class_name.to_ascii_lowercase(),
        snap.parent_automation_id.to_ascii_lowercase(),
    ];
    if texts
        .iter()
        .any(|t| !t.is_empty() && BLOCKED.iter().any(|b| t.contains(b)))
    {
        return false;
    }
    if matches!(snap.control_type, UIA_CTRL_TYPE_PANE | UIA_CTRL_TYPE_WINDOW) {
        return true;
    }
    if snap.control_type == UIA_CTRL_TYPE_TOOLBAR {
        return matches!(
            snap.class_name.as_str(),
            "MSTaskListWClass"
                | "MSTaskSwWClass"
                | "ReBarWindow32"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
        );
    }
    if matches!(snap.control_type, UIA_CTRL_TYPE_GROUP | UIA_CTRL_TYPE_CUSTOM) {
        const ALLOWED: &[&str] = &[
            "taskbarframe",
            "taskbarbackground",
            "rootgrid",
            "desktopwindowcontentbridge",
            "shell_traywnd",
            "shell_secondarytraywnd",
        ];
        return ALLOWED
            .iter()
            .any(|a| texts[0].contains(a) || texts[1].contains(a));
    }
    false
}

/// 一次性安全迁移存量用户配置：向桌面/任务栏 Profile 注入默认关闭的 `LDBL` 预设。
pub fn migrate_empty_space_double_click_presets(
    profiles: &mut HashMap<String, GestureProfile>,
) -> bool {
    let mut changed = false;
    let specs = [
        (
            DESKTOP_SPECIAL_PROFILE_NAME,
            "呼出搜索",
            BuiltinCommand::ToggleSearch,
        ),
        (
            TASKBAR_SPECIAL_PROFILE_NAME,
            "任务管理器",
            BuiltinCommand::OpenTaskManager,
        ),
    ];
    for (prof_name, title, cmd) in specs {
        if let Some(prof) = profiles.get_mut(prof_name)
            && prof.find_mapping(EMPTY_SPACE_DOUBLE_CLICK_CODE).is_none()
        {
            prof.add_mapping(GestureMapping {
                id: EMPTY_SPACE_DOUBLE_CLICK_CODE.to_string(),
                enabled: false,
                instant_execute: true,
                silent_toast: true,
                gesture_code: EMPTY_SPACE_DOUBLE_CLICK_CODE.to_string(),
                action: GestureAction::builtin(title, cmd),
            });
            changed = true;
        }
    }
    changed
}
