//! WindowKit 控制动作码 (`WK_ACTION_*` 1..27)、功能开关集 (`WindowKitFeatures`) 与统一动作名解析器 (SSOT)。

/// WindowKit 1..27 控制动作码。
pub const WK_ACTION_TOGGLE_ALWAYS_ON_TOP: usize = 1;
pub const WK_ACTION_OPACITY_UP: usize = 2;
pub const WK_ACTION_OPACITY_DOWN: usize = 3;
pub const WK_ACTION_OPACITY_RESET: usize = 4;
pub const WK_ACTION_MOVE_NEXT_ZONE: usize = 5;
pub const WK_ACTION_MOVE_PREV_ZONE: usize = 6;
pub const WK_ACTION_MOVE_ZONE_INDEX: usize = 7;
pub const WK_ACTION_RESTORE_FROM_ZONE: usize = 8;
pub const WK_ACTION_RESCUE_OFFSCREEN: usize = 9;
pub const WK_ACTION_MOVE_NEXT_MONITOR: usize = 10;
pub const WK_ACTION_MINIMIZE_TO_TRAY: usize = 11;
pub const WK_ACTION_RESTORE_ALL_TRAY: usize = 12;
pub const WK_ACTION_OPEN_QUICK_SWITCH: usize = 13;
pub const WK_ACTION_CAPTURE_WORKSPACE: usize = 14;
pub const WK_ACTION_LAUNCH_WORKSPACE: usize = 15;
pub const WK_ACTION_IMPORT_POWERTOYS_ZONES: usize = 16;
pub const WK_ACTION_QUERY_MONITORS: usize = 17;
pub const WK_ACTION_QUERY_RUNTIME_STATS: usize = 18;
pub const WK_ACTION_SHOW_ZONES_PREVIEW: usize = 19;
pub const WK_ACTION_OPEN_LAYOUT_EDITOR: usize = 20;
pub const WK_ACTION_APPLY_LAYOUT_HOTKEY_DIGIT: usize = 21;
pub const WK_ACTION_START_WORKSPACE_CAPTURE: usize = 22;
pub const WK_ACTION_PREVIEW_BORDER_STYLE: usize = 23;
pub const WK_ACTION_OPEN_LAYOUT_EDITOR_DIRECT: usize = 24;
pub const WK_ACTION_APPLY_LAYOUT_BY_ID: usize = 25;
pub const WK_ACTION_OPEN_WORKSPACE_HUB: usize = 26;
pub const WK_ACTION_LAUNCH_WORKSPACE_ITEM: usize = 27;
pub const WK_ACTION_UNPIN_ALL_ALWAYS_ON_TOP: usize = 28;

/// WindowKit 8 个子功能开关（出厂默认全部 `false`，零进程零内存零热键）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct WindowKitFeatures {
    pub snap_zones: bool,
    pub workspaces: bool,
    pub quick_switch: bool,
    pub always_on_top: bool,
    pub opacity: bool,
    pub alt_drag: bool,
    pub focus_border: bool,
    pub multi_monitor: bool,
}

impl WindowKitFeatures {
    #[inline]
    pub const fn any_enabled(&self) -> bool {
        self.snap_zones
            || self.workspaces
            || self.quick_switch
            || self.always_on_top
            || self.opacity
            || self.alt_drag
            || self.focus_border
            || self.multi_monitor
    }
}

/// 判断给定主开关与子功能集是否需要拉起 WindowKit (`Tools3000_Overlay.exe`)。
#[inline]
pub const fn has_any_active_feature(master_enabled: bool, features: &WindowKitFeatures) -> bool {
    master_enabled && features.any_enabled()
}

/// 将动作名（同时兼容 snake_case 与 camelCase）映射为 WindowKit 1..27 控制动作码。
pub fn resolve_action_code(action_name: &str) -> Option<usize> {
    let code = match action_name {
        "toggle_always_on_top" | "toggleAlwaysOnTop" => WK_ACTION_TOGGLE_ALWAYS_ON_TOP,
        "opacity_up" | "opacityUp" => WK_ACTION_OPACITY_UP,
        "opacity_down" | "opacityDown" => WK_ACTION_OPACITY_DOWN,
        "opacity_reset" | "opacityReset" => WK_ACTION_OPACITY_RESET,
        "move_next_zone" | "moveNextZone" => WK_ACTION_MOVE_NEXT_ZONE,
        "move_prev_zone" | "movePrevZone" => WK_ACTION_MOVE_PREV_ZONE,
        "move_zone_index" | "snapForegroundToZone" => WK_ACTION_MOVE_ZONE_INDEX,
        "restore_from_zone" | "restoreFromZone" => WK_ACTION_RESTORE_FROM_ZONE,
        "rescue_offscreen" | "gatherOffscreen" => WK_ACTION_RESCUE_OFFSCREEN,
        "move_next_monitor" | "moveNextMonitor" => WK_ACTION_MOVE_NEXT_MONITOR,
        "minimize_to_tray" | "minimizeToTray" => WK_ACTION_MINIMIZE_TO_TRAY,
        "restore_all_tray" | "restoreAllTray" => WK_ACTION_RESTORE_ALL_TRAY,
        "open_quick_switch" | "showQuickSwitch" | "openQuickSwitch" => WK_ACTION_OPEN_QUICK_SWITCH,
        "capture_workspace" | "captureWorkspace" => WK_ACTION_CAPTURE_WORKSPACE,
        "launch_workspace" | "launchWorkspace" => WK_ACTION_LAUNCH_WORKSPACE,
        "import_powertoys_zones" => WK_ACTION_IMPORT_POWERTOYS_ZONES,
        "query_monitors" => WK_ACTION_QUERY_MONITORS,
        "query_runtime_stats" => WK_ACTION_QUERY_RUNTIME_STATS,
        "show_zones_preview" | "showZoneOverlayPreview" => WK_ACTION_SHOW_ZONES_PREVIEW,
        "open_layout_editor" | "openLayoutEditor" | "open_layout_hub" | "openLayoutHub" => {
            WK_ACTION_OPEN_LAYOUT_EDITOR
        }
        "apply_layout_hotkey_digit" | "applyLayoutHotkeyDigit" => {
            WK_ACTION_APPLY_LAYOUT_HOTKEY_DIGIT
        }
        "start_workspace_capture" | "startWorkspaceCapture" => WK_ACTION_START_WORKSPACE_CAPTURE,
        "preview_border_style" | "previewBorderStyle" => WK_ACTION_PREVIEW_BORDER_STYLE,
        "open_layout_editor_direct" | "openLayoutEditorDirect" => {
            WK_ACTION_OPEN_LAYOUT_EDITOR_DIRECT
        }
        "apply_layout_by_id" | "applyLayoutById" => WK_ACTION_APPLY_LAYOUT_BY_ID,
        "open_workspace_hub" | "openWorkspaceHub" => WK_ACTION_OPEN_WORKSPACE_HUB,
        "launch_workspace_item" | "launchWorkspaceItem" => WK_ACTION_LAUNCH_WORKSPACE_ITEM,
        "unpin_all_always_on_top" | "unpinAllAlwaysOnTop" => WK_ACTION_UNPIN_ALL_ALWAYS_ON_TOP,
        _ => return None,
    };
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_all_windowkit_actions_and_feature_flags() {
        assert!(!has_any_active_feature(true, &WindowKitFeatures::default()));
        assert!(has_any_active_feature(
            true,
            &WindowKitFeatures {
                snap_zones: true,
                ..Default::default()
            }
        ));
        assert!(!has_any_active_feature(
            false,
            &WindowKitFeatures {
                snap_zones: true,
                ..Default::default()
            }
        ));
        assert_eq!(
            resolve_action_code("toggle_always_on_top"),
            Some(WK_ACTION_TOGGLE_ALWAYS_ON_TOP)
        );
        assert_eq!(
            resolve_action_code("openWorkspaceHub"),
            Some(WK_ACTION_OPEN_WORKSPACE_HUB)
        );
        assert_eq!(
            resolve_action_code("unpin_all_always_on_top"),
            Some(WK_ACTION_UNPIN_ALL_ALWAYS_ON_TOP)
        );
        assert_eq!(
            resolve_action_code("unpinAllAlwaysOnTop"),
            Some(WK_ACTION_UNPIN_ALL_ALWAYS_ON_TOP)
        );
        assert_eq!(
            resolve_action_code("unpin_all_always_on_top"),
            Some(WK_ACTION_UNPIN_ALL_ALWAYS_ON_TOP)
        );
        assert_eq!(
            resolve_action_code("unpinAllAlwaysOnTop"),
            Some(WK_ACTION_UNPIN_ALL_ALWAYS_ON_TOP)
        );
        assert_eq!(resolve_action_code("unknown"), None);
    }
}
