// ─────────────────────────────────────────────────────────────────────────────
// window_manager/runtime_dispatch.rs — WindowKit 动作分发、5 窗事件闭环与 IPC 命令路由
// ─────────────────────────────────────────────────────────────────────────────

use serde_json::Value;
use t3k_window_manager::core::config::{WindowKitConfig, WorkspaceProfile};
use t3k_window_manager::core::constants::{
    ACTION_APPLY_LAYOUT_BY_ID, ACTION_APPLY_LAYOUT_HOTKEY_DIGIT, ACTION_CAPTURE_WORKSPACE,
    ACTION_LAUNCH_WORKSPACE, ACTION_LAUNCH_WORKSPACE_ITEM, ACTION_MINIMIZE_TO_TRAY,
    ACTION_MOVE_NEXT_MONITOR, ACTION_MOVE_NEXT_ZONE, ACTION_MOVE_PREV_ZONE,
    ACTION_MOVE_ZONE_INDEX, ACTION_OPACITY_DOWN, ACTION_OPACITY_RESET, ACTION_OPACITY_UP,
    ACTION_OPEN_LAYOUT_EDITOR, ACTION_OPEN_LAYOUT_EDITOR_DIRECT, ACTION_OPEN_QUICK_SWITCH,
    ACTION_OPEN_WORKSPACE_HUB, ACTION_PREVIEW_BORDER_STYLE, ACTION_QUERY_MONITORS,
    ACTION_QUERY_RUNTIME_STATS, ACTION_RESCUE_OFFSCREEN_WINDOWS, ACTION_RESTORE_ALL_TRAY,
    ACTION_RESTORE_FROM_ZONE, ACTION_SHOW_ZONES_PREVIEW, ACTION_START_WORKSPACE_CAPTURE,
    ACTION_TOGGLE_ALWAYS_ON_TOP, ACTION_UNPIN_ALL_ALWAYS_ON_TOP, BORDER_STYLE_PREVIEW_MS,
    MUTED_FLAG_FULLSCREEN,
    MUTED_FLAG_REMOTE, TIMER_BORDER_PREVIEW_HIDE, TIMER_ZONES_PREVIEW_HIDE,
};
use t3k_window_manager::core::logger::{LogLevel, flush_logger, log_event, next_trace_id};
use t3k_window_manager::core::win_utils::enumerate_monitors;
use t3k_window_manager::features::always_on_top::{
    AlwaysOnTopToggleOutcome, notify_host_always_on_top_result,
};
use t3k_window_manager::features::layout_editor::OpenEditorRequest;
use t3k_window_manager::features::layout_hub::{HubEventOutcome, OpenHubRequest};
use t3k_window_manager::features::workspace_capture::StartCaptureRequest;
use t3k_window_manager::features::workspace_hub::{
    OpenWorkspaceHubRequest, WorkspaceHubOutcome, notify_host_open_workspace_manager,
    notify_host_workspace_dialog_jump,
};
use t3k_window_manager::features::workspaces::{
    SingleLaunchMode, launch_single_workspace_item_async, launch_workspace_async,
};
use t3k_window_manager::pal::SlintUiEvent;
use windows::Win32::UI::WindowsAndMessaging::{SetForegroundWindow, SetTimer};

use super::runtime::{
    ALT_DRAG_EVT_BEGIN_MOVE, ALT_DRAG_EVT_BEGIN_RESIZE, ALT_DRAG_EVT_END, ALT_DRAG_EVT_MOVE_TICK,
    WindowKitRuntime, configure_runtime_logger,
};
/// 将任意动作码或动作名（覆盖 `t3k_protocol::resolve_action_code` 全 27 项 camelCase/snake_case 及旧短别名）统一解析为 `ACTION_*`。
pub(crate) fn resolve_exec_action_code(code: usize, action: &str) -> usize {
    if code != 0 {
        return code;
    }
    let trimmed = action.trim();
    if trimmed.is_empty() {
        return 0;
    }
    if let Some(c) = t3k_protocol::resolve_action_code(trimmed) {
        return c;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "quick_switch" | "quickswitch" => ACTION_OPEN_QUICK_SWITCH,
        "layout_hub" | "layouthub" | "layout_editor" | "layouteditor" => ACTION_OPEN_LAYOUT_EDITOR,
        "layout_editor_direct" | "layouteditordirect" => ACTION_OPEN_LAYOUT_EDITOR_DIRECT,
        "workspace_hub" | "workspacehub" => ACTION_OPEN_WORKSPACE_HUB,
        "workspace_capture" | "workspacecapture" => ACTION_START_WORKSPACE_CAPTURE,
        "always_on_top" | "alwaysontop" => ACTION_TOGGLE_ALWAYS_ON_TOP,
        "snap_next" => ACTION_MOVE_NEXT_ZONE,
        "snap_prev" => ACTION_MOVE_PREV_ZONE,
        "snap_restore" => ACTION_RESTORE_FROM_ZONE,
        "next_monitor" => ACTION_MOVE_NEXT_MONITOR,
        "restore_tray" => ACTION_RESTORE_ALL_TRAY,
        "preview_focus_border" => ACTION_PREVIEW_BORDER_STYLE,
        "monitors" => ACTION_QUERY_MONITORS,
        _ => 0,
    }
}

/// 解析焦点/置顶边框预览参数：按 `kind` 精准回退至 `cfg.always_on_top` 或 `cfg.focus_border`。
pub(crate) fn resolve_border_preview_params(
    payload: Option<&Value>,
    cfg: &WindowKitConfig,
) -> (String, i32, i32, f32) {
    let kind = payload
        .and_then(|v| v.get("kind"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let is_aot = kind.eq_ignore_ascii_case("alwaysOnTop") || kind.eq_ignore_ascii_case("pin");
    let default_color = if is_aot {
        &cfg.always_on_top.border_color
    } else {
        &cfg.focus_border.border_color
    };
    let default_width = if is_aot {
        cfg.always_on_top.border_width
    } else {
        cfg.focus_border.border_width
    };
    let color = payload
        .and_then(|v| v.get("borderColor").or_else(|| v.get("color")))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| default_color.clone());
    let width = payload
        .and_then(|v| {
            v.get("borderWidth")
                .or_else(|| v.get("borderThickness"))
                .or_else(|| v.get("thickness"))
                .or_else(|| v.get("width"))
        })
        .and_then(Value::as_i64)
        .map(|n| n as i32)
        .unwrap_or(default_width);
    let radius = payload
        .and_then(|v| v.get("cornerRadius").or_else(|| v.get("radius")))
        .and_then(Value::as_i64)
        .map(|n| n as i32)
        .unwrap_or(cfg.focus_border.corner_radius);
    let opacity = payload
        .and_then(|v| v.get("opacity"))
        .and_then(Value::as_f64)
        .map(|f| f as f32)
        .unwrap_or(cfg.focus_border.opacity);
    (color, width, radius, opacity)
}

/// 解析透明度增减步数：严禁传入 `step_percent` 导致 `delta_steps * step_percent` 双重相乘（恒传 `+1`/`-1`）。
#[inline]
pub(crate) const fn resolve_opacity_delta_steps(is_up: bool) -> i32 {
    if is_up { 1 } else { -1 }
}

impl WindowKitRuntime {
    pub fn handle_wm_execute_action(&mut self, code: usize, lp: isize) {
        let trace_id_owned = next_trace_id("wk");
        let trace_id = trace_id_owned.as_str();
        let payload = self.read_action_payload_json();
        self.execute_action_by_code(code, lp, "", payload.as_ref(), trace_id);
    }

    pub fn execute_action_by_code(
        &mut self,
        code: usize,
        lp: isize,
        action_str: &str,
        payload: Option<&Value>,
        trace_id: &str,
    ) {
        let resolved_code = resolve_exec_action_code(code, action_str);
        let target = self.resolve_target_hwnd(payload);
        if !self.cfg.log_dir.trim().is_empty() {
            log_event(
                LogLevel::Info,
                trace_id,
                "runtime",
                &format!(
                    "execute wm action code={} raw_code={} action='{}' lp={} target=0x{:x}",
                    resolved_code, code, action_str, lp, target.0 as usize
                ),
            );
            flush_logger();
        }
        match resolved_code {
            ACTION_TOGGLE_ALWAYS_ON_TOP => {
                let (resolved_target, outcome) = if !target.0.is_null() {
                    let out = self.always_on_top.toggle_window(
                        target,
                        &self.cfg,
                        &mut self.shared_gfx,
                        trace_id,
                    );
                    (target, out)
                } else {
                    self.always_on_top
                        .toggle_foreground(&self.cfg, &mut self.shared_gfx, trace_id)
                };
                let _ = notify_host_always_on_top_result(resolved_target, outcome, trace_id);
                self.reconcile_win_events();
            }
            ACTION_UNPIN_ALL_ALWAYS_ON_TOP => {
                let unpinned = self.always_on_top.unpin_all_managed(trace_id);
                self.reconcile_win_events();
                if unpinned > 0 {
                    let _ = notify_host_always_on_top_result(
                        windows::Win32::Foundation::HWND::default(),
                        AlwaysOnTopToggleOutcome::UnpinnedAll,
                        trace_id,
                    );
                }
            }
            ACTION_OPACITY_UP => {
                let delta_steps = resolve_opacity_delta_steps(true);
                if !target.0.is_null() {
                    let _ = unsafe { SetForegroundWindow(target) };
                    let _ = self
                        .opacity
                        .adjust_window(target, delta_steps, &self.cfg, trace_id);
                } else {
                    let _ = self
                        .opacity
                        .adjust_foreground(delta_steps, &self.cfg, trace_id);
                }
            }
            ACTION_OPACITY_DOWN => {
                let delta_steps = resolve_opacity_delta_steps(false);
                if !target.0.is_null() {
                    let _ = unsafe { SetForegroundWindow(target) };
                    let _ = self
                        .opacity
                        .adjust_window(target, delta_steps, &self.cfg, trace_id);
                } else {
                    let _ = self
                        .opacity
                        .adjust_foreground(delta_steps, &self.cfg, trace_id);
                }
            }
            ACTION_OPACITY_RESET => {
                if !target.0.is_null() {
                    let _ = unsafe { SetForegroundWindow(target) };
                    let _ = self.opacity.reset_window(target, &self.cfg, trace_id);
                } else {
                    let _ = self.opacity.reset_foreground(&self.cfg, trace_id);
                }
            }
            ACTION_MOVE_NEXT_ZONE => {
                if !target.0.is_null() {
                    let _ = unsafe { SetForegroundWindow(target) };
                    let _ = self
                        .snap_zones
                        .move_window_relative(target, 1, &self.cfg, trace_id);
                } else {
                    let _ = self
                        .snap_zones
                        .move_foreground_relative(1, &self.cfg, trace_id);
                }
            }
            ACTION_MOVE_PREV_ZONE => {
                if !target.0.is_null() {
                    let _ = unsafe { SetForegroundWindow(target) };
                    let _ = self
                        .snap_zones
                        .move_window_relative(target, -1, &self.cfg, trace_id);
                } else {
                    let _ = self
                        .snap_zones
                        .move_foreground_relative(-1, &self.cfg, trace_id);
                }
            }
            ACTION_MOVE_ZONE_INDEX => {
                let zone_idx = payload
                    .and_then(|v| v.get("zoneIndex").or_else(|| v.get("lParam")))
                    .and_then(Value::as_u64)
                    .map(|u| u as usize)
                    .unwrap_or_else(|| lp.max(0) as usize);
                if !target.0.is_null() {
                    let _ = unsafe { SetForegroundWindow(target) };
                    let _ = self
                        .snap_zones
                        .move_window_to_zone_index(target, zone_idx, &self.cfg, trace_id);
                } else {
                    let _ = self
                        .snap_zones
                        .move_foreground_to_zone_index(zone_idx, &self.cfg, trace_id);
                }
            }
            ACTION_RESTORE_FROM_ZONE => {
                if !target.0.is_null() {
                    let _ = unsafe { SetForegroundWindow(target) };
                    let _ = self
                        .snap_zones
                        .restore_window_from_zone(target, &self.cfg, trace_id);
                } else {
                    let _ = self
                        .snap_zones
                        .restore_foreground_from_zone(&self.cfg, trace_id);
                }
            }
            ACTION_RESCUE_OFFSCREEN_WINDOWS => {
                let _ = self
                    .multi_monitor
                    .rescue_offscreen_windows(&self.cfg, trace_id);
            }
            ACTION_MOVE_NEXT_MONITOR => {
                if !target.0.is_null() {
                    let _ = unsafe { SetForegroundWindow(target) };
                }
                let _ = self
                    .multi_monitor
                    .move_foreground_to_monitor(1, &self.cfg, trace_id);
            }
            ACTION_MINIMIZE_TO_TRAY => {
                if !target.0.is_null() {
                    let _ = self
                        .multi_monitor
                        .minimize_hwnd_to_tray(target, &self.cfg, trace_id);
                } else {
                    let _ = self
                        .multi_monitor
                        .minimize_foreground_to_tray(&self.cfg, trace_id);
                }
            }
            ACTION_RESTORE_ALL_TRAY => {
                let _ = self.multi_monitor.restore_all_tray(trace_id);
            }
            ACTION_OPEN_QUICK_SWITCH => {
                self.cancel_idle_purge_timer();
                let tray_wins = self.multi_monitor.list_tray_windows();
                self.quick_switch.toggle_programmatic(
                    &tray_wins,
                    &self.cfg,
                    self.shared_gfx.as_ref(),
                    trace_id,
                );
            }
            ACTION_SHOW_ZONES_PREVIEW => {
                let show = lp > 0 || !self.snap_zones.is_dragging();
                let _ = self.snap_zones.show_preview_overlay(
                    &self.cfg,
                    self.shared_gfx.as_ref(),
                    show,
                    trace_id,
                );
                if show && !self.control_hwnd.0.is_null() {
                    unsafe {
                        let _ = SetTimer(
                            Some(self.control_hwnd),
                            TIMER_ZONES_PREVIEW_HIDE,
                            1800,
                            None,
                        );
                    }
                }
            }
            ACTION_OPEN_LAYOUT_EDITOR => {
                self.open_layout_hub_from_payload(payload, trace_id);
            }
            ACTION_OPEN_LAYOUT_EDITOR_DIRECT => {
                self.open_layout_editor_from_payload(payload, trace_id);
            }
            ACTION_OPEN_WORKSPACE_HUB => {
                self.open_workspace_hub_from_payload(payload, trace_id);
            }
            ACTION_START_WORKSPACE_CAPTURE | ACTION_CAPTURE_WORKSPACE => {
                self.start_workspace_capture_from_payload(payload, trace_id);
            }
            ACTION_PREVIEW_BORDER_STYLE => {
                self.preview_border_style_from_payload(payload);
            }
            ACTION_APPLY_LAYOUT_HOTKEY_DIGIT => {
                let digit = payload
                    .and_then(|v| v.get("digit").or_else(|| v.get("lParam")))
                    .and_then(Value::as_u64)
                    .map(|u| u as u8)
                    .unwrap_or_else(|| lp.max(0) as u8);
                let _ = self
                    .snap_zones
                    .apply_layout_by_hotkey_digit(digit, &mut self.cfg, trace_id);
            }
            ACTION_APPLY_LAYOUT_BY_ID => {
                if let Some(id) = payload
                    .and_then(|v| v.get("layoutId"))
                    .and_then(Value::as_str)
                {
                    let _ = self
                        .snap_zones
                        .apply_layout_by_id(id, &mut self.cfg, trace_id);
                }
            }
            ACTION_LAUNCH_WORKSPACE | ACTION_LAUNCH_WORKSPACE_ITEM => {
                let single_item = resolved_code == ACTION_LAUNCH_WORKSPACE_ITEM;
                self.launch_workspace_from_payload(payload, lp, single_item, trace_id);
            }
            ACTION_QUERY_MONITORS | ACTION_QUERY_RUNTIME_STATS => {
                let _ = enumerate_monitors();
            }
            _ => {}
        }
    }

    fn open_layout_hub_from_payload(&mut self, payload: Option<&Value>, trace_id: &str) {
        self.cancel_idle_purge_timer();
        let req = OpenHubRequest {
            monitor_id: payload
                .and_then(|v| v.get("monitorId"))
                .and_then(Value::as_str)
                .map(str::to_string),
            desktop_id: payload
                .and_then(|v| v.get("desktopId"))
                .and_then(Value::as_str)
                .map(str::to_string),
            restore_settings_hwnd: payload
                .and_then(|v| v.get("restoreSettingsHwnd"))
                .and_then(Value::as_i64)
                .map(|n| n as isize),
            ui_lang: payload
                .and_then(|v| v.get("uiLang"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| self.cfg.ui_lang.clone()),
        };
        let _ = self
            .layout_hub
            .open(req, &self.cfg, self.shared_gfx.as_ref(), trace_id);
    }

    fn open_layout_editor_from_payload(&mut self, payload: Option<&Value>, trace_id: &str) {
        self.cancel_idle_purge_timer();
        let req = OpenEditorRequest {
            monitor_id: payload
                .and_then(|v| v.get("monitorId"))
                .and_then(Value::as_str)
                .map(str::to_string),
            desktop_id: payload
                .and_then(|v| v.get("desktopId"))
                .and_then(Value::as_str)
                .map(str::to_string),
            layout_id: payload
                .and_then(|v| v.get("layoutId"))
                .and_then(Value::as_str)
                .map(str::to_string),
            restore_settings_hwnd: payload
                .and_then(|v| v.get("restoreSettingsHwnd"))
                .and_then(Value::as_i64)
                .map(|n| n as isize),
            ui_lang: payload
                .and_then(|v| v.get("uiLang"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| self.cfg.ui_lang.clone()),
            return_to_hub: payload
                .and_then(|v| v.get("returnToHub"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            initial_mode: None,
            custom_name: payload
                .and_then(|v| v.get("customName"))
                .and_then(Value::as_str)
                .map(str::to_string),
            is_new_custom: payload
                .and_then(|v| v.get("isNewCustom"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
        };
        let _ = self
            .layout_editor
            .open(req, &self.cfg, self.shared_gfx.as_ref(), trace_id);
    }

    fn open_workspace_hub_from_payload(&mut self, payload: Option<&Value>, trace_id: &str) {
        self.cancel_idle_purge_timer();
        let req = OpenWorkspaceHubRequest {
            prev_hwnd: payload
                .and_then(|v| v.get("prevHwnd"))
                .and_then(Value::as_i64)
                .map(|n| n as isize)
                .unwrap_or(0),
            is_file_dialog: payload
                .and_then(|v| v.get("isFileDialog"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            target_process_name: payload
                .and_then(|v| v.get("targetProcessName"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string(),
            ui_lang: payload
                .and_then(|v| v.get("uiLang"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| self.cfg.ui_lang.clone()),
        };
        let _ = self.workspace_hub.toggle_or_open(req, &self.cfg, trace_id);
    }

    fn start_workspace_capture_from_payload(&mut self, payload: Option<&Value>, trace_id: &str) {
        self.cancel_idle_purge_timer();
        let req = StartCaptureRequest {
            workspace_id: payload
                .and_then(|v| v.get("workspaceId"))
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string),
            restore_settings_hwnd: payload
                .and_then(|v| v.get("restoreSettingsHwnd"))
                .and_then(Value::as_i64)
                .map(|n| n as isize),
            ui_lang: payload
                .and_then(|v| v.get("uiLang"))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| self.cfg.ui_lang.clone()),
        };
        let _ = self
            .workspace_capture
            .start(req, &self.cfg, self.shared_gfx.as_ref(), trace_id);
    }

    fn preview_border_style_from_payload(&mut self, payload: Option<&Value>) {
        let (color, width, radius, opacity) = resolve_border_preview_params(payload, &self.cfg);
        let ok = self.focus_border.preview_style_on_foreground(
            &color,
            width,
            radius,
            opacity,
            &self.cfg,
            self.shared_gfx.as_ref(),
        );
        if ok && !self.control_hwnd.0.is_null() {
            unsafe {
                let _ = SetTimer(
                    Some(self.control_hwnd),
                    TIMER_BORDER_PREVIEW_HIDE,
                    BORDER_STYLE_PREVIEW_MS,
                    None,
                );
            }
        }
    }

    pub(super) fn handle_ui_event(&mut self, ev: SlintUiEvent) {
        let trace_id = "p3_wk_ui";
        let cfg_dir = self.resolved_config_dir();
        match &ev {
            SlintUiEvent::QsSelectRow(_)
            | SlintUiEvent::QsActivateRow(_)
            | SlintUiEvent::QsCloseRow(_)
            | SlintUiEvent::QsFilterChanged(_)
            | SlintUiEvent::QsClearFilter
            | SlintUiEvent::QsSearchEngaged
            | SlintUiEvent::QsAction(_)
            | SlintUiEvent::QsKeyCommand { .. }
            | SlintUiEvent::QsDismissed
            | SlintUiEvent::QsBoundsChanged { .. } => {
                let action = self.quick_switch.handle_slint_event(
                    &ev,
                    &mut self.cfg,
                    &cfg_dir,
                    trace_id,
                );
                self.handle_quick_switch_delegated(action, trace_id);
            }
            SlintUiEvent::HubSelectMonitor(_)
            | SlintUiEvent::HubSelectDesktop(_)
            | SlintUiEvent::HubSelectLayout(_)
            | SlintUiEvent::HubOpenTemplateEditor(_)
            | SlintUiEvent::HubCustomMenuAction { .. }
            | SlintUiEvent::HubOpenCreateModal
            | SlintUiEvent::HubDraftPreviewChanged { .. }
            | SlintUiEvent::HubModalSave { .. }
            | SlintUiEvent::HubModalCancel
            | SlintUiEvent::HubModalDuplicate
            | SlintUiEvent::HubModalDelete
            | SlintUiEvent::HubModalOpenFullscreenZones
            | SlintUiEvent::HubCreateConfirm { .. }
            | SlintUiEvent::HubClosed => {
                match self.layout_hub.handle_slint_event(
                    &ev,
                    &mut self.cfg,
                    &cfg_dir,
                    self.shared_gfx.as_ref(),
                    trace_id,
                ) {
                    HubEventOutcome::None | HubEventOutcome::ConfigMutated => {}
                    HubEventOutcome::Closed => {
                        self.on_panel_closed_refresh_and_trim();
                    }
                    HubEventOutcome::LaunchFullEditor(req) => {
                        self.layout_hub.suspend_for_editor();
                        let _ = self.layout_editor.open(
                            req,
                            &self.cfg,
                            self.shared_gfx.as_ref(),
                            trace_id,
                        );
                    }
                }
            }
            SlintUiEvent::CaptureConfirm | SlintUiEvent::CaptureCancel => {
                let do_cap = matches!(ev, SlintUiEvent::CaptureConfirm);
                let closed = self.workspace_capture.handle_slint_decision(
                    do_cap,
                    &self.cfg,
                    &cfg_dir,
                    trace_id,
                );
                if closed {
                    self.on_panel_closed_refresh_and_trim();
                }
            }
            SlintUiEvent::WsHubSelectTab(_)
            | SlintUiEvent::WsHubSelectRow(_)
            | SlintUiEvent::WsHubActivateRow { .. }
            | SlintUiEvent::WsHubLaunchWorkspace(_)
            | SlintUiEvent::WsHubFilterChanged(_)
            | SlintUiEvent::WsHubClearFilter
            | SlintUiEvent::WsHubKeyCommand { .. }
            | SlintUiEvent::WsHubRequestCapture
            | SlintUiEvent::WsHubRequestManage
            | SlintUiEvent::WsHubTogglePin
            | SlintUiEvent::WsHubBoundsChanged { .. }
            | SlintUiEvent::WsHubFocusLost
            | SlintUiEvent::WsHubDismissed => {
                let outcome = self.workspace_hub.handle_slint_event(&ev, &self.cfg, trace_id);
                match outcome {
                    WorkspaceHubOutcome::None => {}
                    WorkspaceHubOutcome::Closed => {
                        self.on_panel_closed_refresh_and_trim();
                    }
                    WorkspaceHubOutcome::LaunchWorkspace { workspace_id } => {
                        if let Some(profile) = self
                            .cfg
                            .workspaces
                            .items
                            .iter()
                            .find(|w| w.id == workspace_id)
                            .cloned()
                        {
                            launch_workspace_async(
                                profile,
                                self.cfg.clone(),
                                self.control_hwnd,
                                trace_id.to_string(),
                            );
                        }
                        if !self.workspace_hub.is_open() {
                            self.on_panel_closed_refresh_and_trim();
                        }
                    }
                    WorkspaceHubOutcome::LaunchSingleItem {
                        entry,
                        mode,
                        keep_hub_open,
                    } => {
                        launch_single_workspace_item_async(
                            entry,
                            self.cfg.clone(),
                            self.control_hwnd,
                            mode,
                            trace_id.to_string(),
                        );
                        if !keep_hub_open {
                            self.on_panel_closed_refresh_and_trim();
                        }
                    }
                    WorkspaceHubOutcome::JumpFileDialog {
                        dialog_hwnd,
                        folder_path,
                    } => {
                        let _ = notify_host_workspace_dialog_jump(
                            &cfg_dir,
                            dialog_hwnd,
                            &folder_path,
                            trace_id,
                        );
                        self.on_panel_closed_refresh_and_trim();
                    }
                    WorkspaceHubOutcome::StartWorkspaceCapture => {
                        let _ = self.workspace_capture.start(
                            StartCaptureRequest {
                                workspace_id: None,
                                restore_settings_hwnd: None,
                                ui_lang: self.cfg.ui_lang.clone(),
                            },
                            &self.cfg,
                            self.shared_gfx.as_ref(),
                            trace_id,
                        );
                    }
                    WorkspaceHubOutcome::OpenWorkspaceManager => {
                        let _ = notify_host_open_workspace_manager(trace_id);
                        self.on_panel_closed_refresh_and_trim();
                    }
                }
            }
        }
    }

    pub fn dispatch_command(&mut self, method: &str, payload: &Value) {
        let trace_id_owned = next_trace_id("wk");
        let trace_id = trace_id_owned.as_str();
        if !self.cfg.log_dir.trim().is_empty() {
            log_event(
                LogLevel::Info,
                trace_id,
                "runtime",
                &format!("dispatch command method={method}"),
            );
            flush_logger();
        }
        match method {
            "toggleQuickSwitch" | "Quick Switch" => {
                self.cancel_idle_purge_timer();
                let tray_wins = self.multi_monitor.list_tray_windows();
                self.quick_switch.toggle_programmatic(
                    &tray_wins,
                    &self.cfg,
                    self.shared_gfx.as_ref(),
                    trace_id,
                );
            }
            "showSnapZones" | "Snap Zones Toggle" => {
                let show = !self.snap_zones.is_dragging();
                let _ = self.snap_zones.show_preview_overlay(
                    &self.cfg,
                    self.shared_gfx.as_ref(),
                    show,
                    trace_id,
                );
            }
            "hideSnapZones" => {
                self.snap_zones.hide_preview_overlay();
            }
            "openLayoutHub" | "Layout Hub" => {
                self.open_layout_hub_from_payload(Some(payload), trace_id);
            }
            "openWorkspaceHub" | "Workspace Hub" => {
                self.open_workspace_hub_from_payload(Some(payload), trace_id);
            }
            "openLayoutEditor" => {
                self.open_layout_editor_from_payload(Some(payload), trace_id);
            }
            "previewBorderStyle" => {
                self.preview_border_style_from_payload(Some(payload));
            }
            "startWorkspaceCapture" => {
                self.start_workspace_capture_from_payload(Some(payload), trace_id);
            }
            "Always On Top Toggle" => {
                let (resolved_target, outcome) = self
                    .always_on_top
                    .toggle_foreground(&self.cfg, &mut self.shared_gfx, trace_id);
                let _ = notify_host_always_on_top_result(resolved_target, outcome, trace_id);
                self.reconcile_win_events();
            }
            "syncConfig" => {
                if let Some(raw) = payload.get("configJson").and_then(|v| v.as_str())
                    && let Ok(parsed) = WindowKitConfig::from_json_str(raw)
                {
                    self.cfg = parsed;
                    configure_runtime_logger(&self.cfg);
                    flush_logger();
                }
                if !self.cfg.enabled || !self.cfg.features.always_on_top {
                    let unpinned = self.always_on_top.unpin_all_managed(trace_id);
                    if unpinned > 0 {
                        let _ = notify_host_always_on_top_result(
                            windows::Win32::Foundation::HWND::default(),
                            AlwaysOnTopToggleOutcome::UnpinnedAll,
                            trace_id,
                        );
                    }
                } else {
                    let _ = self.always_on_top.reconcile_persisted_leases_on_startup(
                        &self.cfg,
                        &mut self.shared_gfx,
                        trace_id,
                    );
                }
                if !self.cfg.enabled || !self.cfg.features.opacity {
                    self.opacity.restore_all();
                }
                self.reconcile_win_events();
                let muted = self.is_muted();
                let overlay_active = self.any_modal_overlay_open();
                let _ = self
                    .always_on_top
                    .sync_borders(&self.cfg, &mut self.shared_gfx, muted);
                let _ = self.focus_border.refresh(
                    &self.cfg,
                    &mut self.shared_gfx,
                    muted,
                    overlay_active,
                );
                self.quick_switch.refresh_theme_if_open(&self.cfg);
                self.layout_hub
                    .refresh_theme_if_open(&self.cfg, self.shared_gfx.as_ref());
                self.workspace_hub.refresh_theme_if_open(&self.cfg);
            }
            "execAction" => {
                let code = payload
                    .get("actionCode")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0) as usize;
                let lp = payload
                    .get("lParam")
                    .and_then(|v| v.as_i64())
                    .unwrap_or(0) as isize;
                let action_str = payload
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                self.execute_action_by_code(code, lp, action_str, Some(payload), trace_id);
            }
            // P1 统一输入仲裁器经 IPC 桥接的实时窗口管理交互指令
            "inputAltTab" => {
                let reverse = payload
                    .get("reverse")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let same_app = payload
                    .get("sameApp")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                self.handle_wm_internal_alt_tab(reverse, same_app);
            }
            "inputAltReleased" => {
                self.handle_wm_internal_alt_released();
            }
            "inputQsKey" => {
                let vk = payload.get("vk").and_then(Value::as_u64).unwrap_or(0) as u16;
                let mod_mask = payload
                    .get("modMask")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                self.handle_wm_internal_qs_key(vk, mod_mask);
            }
            "inputQsOutsideClick" => {
                let x = payload.get("x").and_then(Value::as_i64).unwrap_or(0) as i32;
                let y = payload.get("y").and_then(Value::as_i64).unwrap_or(0) as i32;
                self.handle_wm_internal_qs_outside_click(x, y);
            }
            "inputAltDrag" => {
                let kind = match payload.get("phase").and_then(Value::as_str) {
                    Some("beginMove") => ALT_DRAG_EVT_BEGIN_MOVE,
                    Some("beginResize") => ALT_DRAG_EVT_BEGIN_RESIZE,
                    Some("move") => ALT_DRAG_EVT_MOVE_TICK,
                    Some("end") => ALT_DRAG_EVT_END,
                    _ => payload.get("kind").and_then(Value::as_u64).unwrap_or(0) as usize,
                };
                let x = payload.get("x").and_then(Value::as_i64).map(|v| v as i32);
                let y = payload.get("y").and_then(Value::as_i64).map(|v| v as i32);
                let (px, py) = match (x, y) {
                    (Some(vx), Some(vy)) => (vx, vy),
                    _ => Self::resolve_point_from_lparam(0),
                };
                self.handle_alt_drag_action(kind, px, py);
            }
            "inputOpacityWheel" => {
                let delta = payload.get("delta").and_then(Value::as_i64).unwrap_or(0) as i16;
                self.handle_wm_internal_opacity_wheel(delta);
            }
            "inputSnapRightClick" => {
                self.snap_zones.on_right_click_during_drag();
            }
            "inputSnapCycleLayout" => {
                let step = payload.get("step").and_then(Value::as_i64).unwrap_or(0) as i32;
                self.handle_wm_internal_snap_cycle_layout(step);
            }
            "setMutedFlags" => {
                let next_flags = if let Some(raw) = payload.get("flags").and_then(Value::as_u64) {
                    raw as u32
                } else {
                    let mut bits = 0u32;
                    if payload
                        .get("fullscreen")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    {
                        bits |= MUTED_FLAG_FULLSCREEN as u32;
                    }
                    if payload
                        .get("remote")
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                    {
                        bits |= MUTED_FLAG_REMOTE as u32;
                    }
                    bits
                };
                self.muted_flags = next_flags;
                let muted = self.is_muted();
                if muted {
                    self.snap_zones.cancel_and_cleanup();
                }
                let overlay_open = self.any_modal_overlay_open();
                let _ = self
                    .always_on_top
                    .sync_borders(&self.cfg, &mut self.shared_gfx, muted);
                let _ = self.focus_border.refresh(
                    &self.cfg,
                    &mut self.shared_gfx,
                    muted,
                    overlay_open,
                );
            }
            _ => {}
        }
    }

    fn launch_workspace_from_payload(
        &mut self,
        payload: Option<&Value>,
        lp: isize,
        single_item: bool,
        trace_id: &str,
    ) {
        if let Some(profile) = resolve_workspace_profile(&self.cfg, payload, lp) {
            let profile = profile.clone();
            if single_item {
                let item_idx = payload
                    .and_then(|v| {
                        v.get("itemIndex")
                            .or_else(|| v.get("appIndex"))
                            .or_else(|| v.get("index"))
                    })
                    .and_then(|v| v.as_u64())
                    .map(|u| u as usize)
                    .unwrap_or_else(|| lp.max(0) as usize);
                let launch_mode = payload
                    .and_then(|v| v.get("mode"))
                    .and_then(Value::as_str)
                    .map(SingleLaunchMode::from_str_value)
                    .unwrap_or(SingleLaunchMode::Default);
                if let Some(entry) = profile.apps.get(item_idx).cloned() {
                    launch_single_workspace_item_async(
                        entry,
                        self.cfg.clone(),
                        self.control_hwnd,
                        launch_mode,
                        trace_id.to_string(),
                    );
                    return;
                }
            } else {
                launch_workspace_async(
                    profile,
                    self.cfg.clone(),
                    self.control_hwnd,
                    trace_id.to_string(),
                );
                return;
            }
        }
        self.open_workspace_hub_from_payload(payload, trace_id);
    }
}

pub(crate) fn resolve_workspace_profile<'a>(
    cfg: &'a WindowKitConfig,
    payload: Option<&Value>,
    lp: isize,
) -> Option<&'a WorkspaceProfile> {
    if let Some(ws_id) = payload
        .and_then(|v| v.get("workspaceId"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return cfg
            .workspaces
            .items
            .iter()
            .find(|w| w.id == ws_id || w.id.eq_ignore_ascii_case(ws_id));
    }
    let idx = payload
        .and_then(|v| v.get("workspaceIndex").or_else(|| v.get("index")))
        .and_then(|v| v.as_u64())
        .map(|u| u as usize)
        .or_else(|| (lp >= 0).then_some(lp as usize))?;
    cfg.workspaces.items.get(idx)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    #[test]
    fn resolve_workspace_profile_matches_workspace_id_and_falls_back_to_index() {
        let mut cfg = WindowKitConfig::default();
        cfg.workspaces.items.push(WorkspaceProfile {
            id: "e2e-ws-1".to_string(),
            name: "E2E Workspace".to_string(),
            bound_layout_id: String::new(),
            move_existing_windows: false,
            minimize_unrelated: None,
            unrelated_action: None,
            apps: Vec::new(),
        });
        cfg.workspaces.items.push(WorkspaceProfile {
            id: "ws-second".to_string(),
            name: "Second".to_string(),
            bound_layout_id: String::new(),
            move_existing_windows: false,
            minimize_unrelated: None,
            unrelated_action: None,
            apps: Vec::new(),
        });

        let matched =
            resolve_workspace_profile(&cfg, Some(&json!({ "workspaceId": "e2e-ws-1" })), 1)
                .expect("must match explicit workspaceId");
        assert_eq!(matched.id, "e2e-ws-1");

        // 指定了未知 workspaceId 时绝不误回退到索引，以触发 openWorkspaceHub 兜底
        assert!(
            resolve_workspace_profile(&cfg, Some(&json!({ "workspaceId": "missing-id" })), 0)
                .is_none()
        );

        // 未传 workspaceId 时回退 lp 索引
        let by_lp = resolve_workspace_profile(&cfg, None, 1).expect("must fallback to lp index");
        assert_eq!(by_lp.id, "ws-second");
        assert!(resolve_workspace_profile(&cfg, None, 99).is_none());
    }

    #[test]
    fn exec_action_resolution_opacity_steps_and_border_preview_contract() {
        assert_eq!(
            resolve_exec_action_code(0, "openQuickSwitch"),
            ACTION_OPEN_QUICK_SWITCH
        );
        assert_eq!(
            resolve_exec_action_code(0, "moveNextZone"),
            ACTION_MOVE_NEXT_ZONE
        );
        assert_eq!(
            resolve_exec_action_code(0, "openLayoutHub"),
            ACTION_OPEN_LAYOUT_EDITOR
        );
        assert_eq!(
            resolve_exec_action_code(0, "openLayoutEditorDirect"),
            ACTION_OPEN_LAYOUT_EDITOR_DIRECT
        );
        assert_eq!(
            resolve_exec_action_code(0, "previewBorderStyle"),
            ACTION_PREVIEW_BORDER_STYLE
        );
        assert_eq!(
            resolve_exec_action_code(0, "startWorkspaceCapture"),
            ACTION_START_WORKSPACE_CAPTURE
        );
        assert_eq!(resolve_exec_action_code(0, "quick_switch"), ACTION_OPEN_QUICK_SWITCH);
        assert_eq!(resolve_exec_action_code(ACTION_OPACITY_UP, "ignored"), ACTION_OPACITY_UP);

        // 透明度步进恒为 +1/-1，杜绝 step_percent 双重相乘
        assert_eq!(resolve_opacity_delta_steps(true), 1);
        assert_eq!(resolve_opacity_delta_steps(false), -1);

        // 边框预览参数优先读取 payload，缺失时回退用户配置
        let mut cfg = WindowKitConfig::default();
        cfg.focus_border.border_color = "#ff5500".to_string();
        cfg.focus_border.border_width = 4;
        cfg.focus_border.corner_radius = 12;
        cfg.focus_border.opacity = 0.82;
        assert_eq!(
            resolve_border_preview_params(None, &cfg),
            ("#ff5500".to_string(), 4, 12, 0.82)
        );
        assert_eq!(
            resolve_border_preview_params(
                Some(&json!({ "borderColor": "#10b981", "borderWidth": 3, "opacity": 0.9 })),
                &cfg
            ),
            ("#10b981".to_string(), 3, 12, 0.9)
        );

        // resolved_config_dir 永不为空路径
        let rt = WindowKitRuntime::default();
        assert!(!rt.resolved_config_dir().as_os_str().is_empty());
    }

    #[test]
    fn activate_configures_window_kit_logger_and_writes_trace_without_errors() {
        let uniq = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root_dir = std::env::temp_dir().join(format!("t3k_wk_logger_test_{uniq}"));
        let log_dir = root_dir.join("logs");
        let cfg_path = root_dir.join("window_kit.json");
        std::fs::create_dir_all(&root_dir).expect("create temp root");
        struct TempDirGuard(PathBuf);
        impl Drop for TempDirGuard {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = TempDirGuard(root_dir.clone());

        let cfg_json = json!({
            "enabled": true,
            "logDir": log_dir.to_string_lossy(),
            "logLevel": "info",
            "workspaces": { "items": [] }
        });
        std::fs::write(&cfg_path, cfg_json.to_string()).expect("write window_kit.json");

        let mut rt = WindowKitRuntime::default();
        rt.activate("T3kWkLogTest", 0, cfg_path.to_str());
        assert_eq!(rt.resolved_config_dir(), root_dir);
        rt.reload_config();
        rt.shutdown();

        let log_file = log_dir.join("window_kit.log");
        assert!(
            log_file.is_file(),
            "window_kit.log must be created at {:?}",
            log_file
        );
        let content = std::fs::read_to_string(&log_file).expect("read window_kit.log");
        assert!(content.contains("[info]"));
        assert!(content.contains("[wk-"));
        assert!(content.contains("[runtime]"));
        assert!(content.contains("activated"));
        assert!(content.contains("reloaded"));
        assert!(content.contains("shutdown"));
        assert!(!content.contains("[error]") && !content.contains("[ERROR]"));
    }
}

