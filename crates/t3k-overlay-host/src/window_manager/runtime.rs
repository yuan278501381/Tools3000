// ─────────────────────────────────────────────────────────────────────────────
// window_manager/runtime.rs — P3 内置 WindowKit 5 窗运行时协调器
//
// 职责边界：
//   - 在 `--pipe` 常驻模式与 `--managed` 模式下激活 `t3k-window-manager` 运行时控制器；
//   - 通过 P1 `CoherenceBlockReader` (`read_coherence_context_bits`) 1ns 原子读感知输入上下文位，
//     绝对 0 `WH_KEYBOARD_LL` / `WH_MOUSE_LL` 钩子；
//   - 驱动 `QuickSwitchManager`, `SnapZonesManager`, `FocusBorderManager`, `LayoutHubManager`,
//     `LayoutEditorManager`, `WorkspaceHubManager`, `WorkspaceCaptureManager`, `AlwaysOnTopManager`,
//     `MultiMonitorManager`, `OpacityManager`, `AltDragManager` 并消费 `ui_native::drain_slint_events()`。
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

use serde_json::Value;
use t3k_isolation::RuntimeNamespace;
use t3k_system::resolve_app_data_directory;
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
    ACTION_TOGGLE_ALWAYS_ON_TOP, CONTROL_WINDOW_CLASS, FILE_ACTION_PAYLOAD, MUTED_FLAG_FULLSCREEN,
    MUTED_FLAG_REMOTE, WM_WK_EXECUTE_ACTION, WM_WK_GRACEFUL_SHUTDOWN, WM_WK_INTERNAL_ALT_TAB,
    WM_WK_INTERNAL_SLINT_EVENT, WM_WK_RELOAD_CONFIG, WM_WK_SET_MUTED_FLAGS,
};
use t3k_window_manager::core::logger::{
    LogLevel, configure_logger, flush_logger, log_event, next_trace_id,
};
use t3k_window_manager::core::win_utils::enumerate_monitors;
use t3k_window_manager::features::alt_drag::AltDragManager;
use t3k_window_manager::features::always_on_top::AlwaysOnTopManager;
use t3k_window_manager::features::focus_border::FocusBorderManager;
use t3k_window_manager::features::layout_editor::{LayoutEditorManager, OpenEditorRequest};
use t3k_window_manager::features::layout_hub::{HubEventOutcome, LayoutHubManager, OpenHubRequest};
use t3k_window_manager::features::multi_monitor::MultiMonitorManager;
use t3k_window_manager::features::opacity::OpacityManager;
use t3k_window_manager::features::quick_switch::QuickSwitchManager;
use t3k_window_manager::features::snap_zones::SnapZonesManager;
use t3k_window_manager::features::workspace_capture::{
    StartCaptureRequest, WorkspaceCaptureManager,
};
use t3k_window_manager::features::workspace_hub::{
    OpenWorkspaceHubRequest, WorkspaceHubManager, WorkspaceHubOutcome,
};
use t3k_window_manager::features::workspaces::{
    SingleLaunchMode, launch_single_workspace_item_async, launch_workspace_async,
};
use t3k_window_manager::pal::{SharedGraphics, SlintUiEvent};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetForegroundWindow, IsWindow,
    PostQuitMessage, RegisterClassExW, SetForegroundWindow, WINDOW_EX_STYLE, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::ipc_client::{CoherenceBlockReader, OverlayIpcClient};
use crate::native_win::to_wide_null;
use crate::ui_native::{self, drain_slint_events};
use crate::window_manager::read_coherence_context_bits;

/// 统一运行期 WindowKit 5 窗控制器（严格驻留主消息循环线程，确保 Win32 HWND 0 跨线程越界）。
pub struct WindowKitRuntime {
    pub active: bool,
    pub control_hwnd: HWND,
    pub config_path: Option<PathBuf>,
    pub muted_flags: u32,
    pub cfg: WindowKitConfig,
    pub coherence: Option<CoherenceBlockReader>,
    pub last_context_bits: u32,
    pub shared_gfx: Option<SharedGraphics>,
    pub quick_switch: QuickSwitchManager,
    pub snap_zones: SnapZonesManager,
    pub focus_border: FocusBorderManager,
    pub layout_hub: LayoutHubManager,
    pub layout_editor: LayoutEditorManager,
    pub workspace_hub: WorkspaceHubManager,
    pub workspace_capture: WorkspaceCaptureManager,
    pub always_on_top: AlwaysOnTopManager,
    pub multi_monitor: MultiMonitorManager,
    pub opacity: OpacityManager,
    pub alt_drag: AltDragManager,
}

impl Default for WindowKitRuntime {
    fn default() -> Self {
        Self {
            active: false,
            control_hwnd: HWND::default(),
            config_path: None,
            muted_flags: 0,
            cfg: WindowKitConfig::default(),
            coherence: None,
            last_context_bits: 0,
            shared_gfx: Some(SharedGraphics::default()),
            quick_switch: QuickSwitchManager::new(HWND::default()),
            snap_zones: SnapZonesManager::new(),
            focus_border: FocusBorderManager::new(),
            layout_hub: LayoutHubManager::new(HWND::default()),
            layout_editor: LayoutEditorManager::new(HWND::default()),
            workspace_hub: WorkspaceHubManager::new(),
            workspace_capture: WorkspaceCaptureManager::new(HWND::default()),
            always_on_top: AlwaysOnTopManager::new(),
            multi_monitor: MultiMonitorManager::new(HWND::default()),
            opacity: OpacityManager::new(),
            alt_drag: AltDragManager::new(),
        }
    }
}

thread_local! {
    static WM_RUNTIME: RefCell<WindowKitRuntime> = RefCell::new(WindowKitRuntime::default());
}

pub fn activate_runtime_on_main_thread(
    ns_prefix: &str,
    parent_pid: u32,
    config_path: Option<&str>,
) {
    WM_RUNTIME.with(|cell| {
        cell.borrow_mut().activate(ns_prefix, parent_pid, config_path);
    });
}

pub fn tick_runtime_on_main_thread() {
    WM_RUNTIME.with(|cell| {
        cell.borrow_mut().tick();
    });
}

pub fn dispatch_runtime_command_on_main_thread(method: &str, payload: &Value) {
    WM_RUNTIME.with(|cell| {
        cell.borrow_mut().dispatch_command(method, payload);
    });
}

pub fn shutdown_runtime_on_main_thread() {
    WM_RUNTIME.with(|cell| {
        cell.borrow_mut().shutdown();
    });
}

unsafe extern "system" fn control_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_WK_RELOAD_CONFIG => {
            WM_RUNTIME.with(|cell| {
                cell.borrow_mut().reload_config();
            });
            LRESULT(0)
        }
        WM_WK_EXECUTE_ACTION => {
            let code = wparam.0;
            let lp = lparam.0;
            WM_RUNTIME.with(|cell| {
                cell.borrow_mut().handle_wm_execute_action(code, lp);
            });
            LRESULT(0)
        }
        WM_WK_SET_MUTED_FLAGS => {
            let flags = wparam.0 as u32;
            WM_RUNTIME.with(|cell| {
                cell.borrow_mut().muted_flags = flags;
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_ALT_TAB => {
            let same_app = lparam.0 != 0;
            WM_RUNTIME.with(|cell| {
                cell.borrow_mut().handle_wm_internal_alt_tab(same_app);
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_SLINT_EVENT => {
            WM_RUNTIME.with(|cell| {
                cell.borrow_mut().drain_and_handle_ui_events();
            });
            LRESULT(0)
        }
        WM_WK_GRACEFUL_SHUTDOWN | windows::Win32::UI::WindowsAndMessaging::WM_CLOSE => {
            let trace_id = next_trace_id("wk");
            log_event(
                LogLevel::Info,
                &trace_id,
                "runtime",
                "received graceful shutdown message",
            );
            flush_logger();
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn create_control_window() -> HWND {
    let Ok(hmod) = (unsafe { GetModuleHandleW(PCWSTR::null()) }) else {
        return HWND::default();
    };
    let hinst = windows::Win32::Foundation::HINSTANCE(hmod.0);
    let cls_w = to_wide_null(CONTROL_WINDOW_CLASS);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(control_wnd_proc),
        hInstance: hinst,
        lpszClassName: PCWSTR(cls_w.as_ptr()),
        ..Default::default()
    };
    let _ = unsafe { RegisterClassExW(&wc) };
    let title_w = to_wide_null(CONTROL_WINDOW_CLASS);
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0),
            PCWSTR(cls_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst),
            Some(null_mut()),
        )
    }
    .unwrap_or_default()
}

fn configure_runtime_logger(cfg: &WindowKitConfig) {
    let dir = cfg.log_dir.trim();
    if !dir.is_empty() {
        configure_logger(
            Some(Path::new(dir)),
            LogLevel::from_str_config(&cfg.log_level),
        );
    }
}

impl WindowKitRuntime {
    pub fn activate(&mut self, ns_prefix: &str, parent_pid: u32, config_path: Option<&str>) {
        self.config_path = config_path.map(PathBuf::from);
        if let Some(p) = config_path
            && let Ok(loaded) = WindowKitConfig::load_from_file(Path::new(p))
        {
            self.cfg = loaded;
        }
        configure_runtime_logger(&self.cfg);
        if self.control_hwnd.0.is_null() {
            let ctrl = create_control_window();
            if !ctrl.0.is_null() {
                self.control_hwnd = ctrl;
                ui_native::set_control_hwnd(ctrl);
                self.multi_monitor.set_control_hwnd(ctrl);
                self.quick_switch.set_control_hwnd(ctrl);
            }
        }
        if parent_pid != 0 {
            let coh = CoherenceBlockReader::open_for_parent(ns_prefix, parent_pid);
            if coh.is_attached() {
                self.coherence = Some(coh);
            }
        }
        self.quick_switch.seed_initial_mru();
        self.active = true;
        if !self.cfg.log_dir.trim().is_empty() {
            let trace_id = next_trace_id("wk");
            log_event(
                LogLevel::Info,
                &trace_id,
                "runtime",
                &format!(
                    "window_manager runtime activated (ns={}, parentPid={}, workspaces={}, logLevel={})",
                    ns_prefix,
                    parent_pid,
                    self.cfg.workspaces.items.len(),
                    self.cfg.log_level
                ),
            );
            flush_logger();
        }
    }

    pub fn reload_config(&mut self) {
        if let Some(ref p) = self.config_path
            && let Ok(loaded) = WindowKitConfig::load_from_file(p)
        {
            self.cfg = loaded;
            configure_runtime_logger(&self.cfg);
            self.quick_switch.refresh_theme_if_open(&self.cfg);
            self.layout_hub
                .refresh_theme_if_open(&self.cfg, self.shared_gfx.as_ref());
            self.workspace_hub.refresh_theme_if_open(&self.cfg);
            if !self.cfg.log_dir.trim().is_empty() {
                let trace_id = next_trace_id("wk");
                log_event(
                    LogLevel::Info,
                    &trace_id,
                    "runtime",
                    &format!(
                        "reloaded window_manager config (workspaces={}, logLevel={})",
                        self.cfg.workspaces.items.len(),
                        self.cfg.log_level
                    ),
                );
                flush_logger();
            }
        }
    }

    fn drain_and_handle_ui_events(&mut self) {
        let events = drain_slint_events();
        for ev in events {
            self.handle_ui_event(ev);
        }
    }

    fn read_action_payload_json(&self) -> Option<Value> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(ref p) = self.config_path
            && let Some(dir) = p.parent()
        {
            candidates.push(dir.join(FILE_ACTION_PAYLOAD));
        }
        let data_dir = resolve_app_data_directory(&RuntimeNamespace::from_env()).path;
        candidates.push(data_dir.join(FILE_ACTION_PAYLOAD));
        for cand in candidates {
            if cand.is_file()
                && let Ok(raw) = std::fs::read_to_string(&cand)
                && let Ok(val) = serde_json::from_str::<Value>(&raw)
            {
                return Some(val);
            }
        }
        None
    }

    fn resolve_target_hwnd(&self, payload: Option<&Value>) -> HWND {
        if let Some(raw) = payload
            .and_then(|v| v.get("targetHwnd"))
            .and_then(|v| v.as_i64())
            && raw != 0
        {
            let h = HWND(raw as *mut c_void);
            if unsafe { IsWindow(Some(h)).as_bool() } {
                return h;
            }
        }
        unsafe { GetForegroundWindow() }
    }

    pub fn handle_wm_internal_alt_tab(&mut self, same_app: bool) {
        let tray_wins = self.multi_monitor.list_tray_windows();
        let fg = self.resolve_target_hwnd(self.read_action_payload_json().as_ref());
        if same_app {
            if !fg.0.is_null() {
                let _ = unsafe { SetForegroundWindow(fg) };
            }
            self.quick_switch.on_same_app_step(
                false,
                &self.cfg,
                self.shared_gfx.as_ref(),
                "p3_wk_same_app",
            );
        } else {
            self.quick_switch.toggle_programmatic(
                &tray_wins,
                &self.cfg,
                self.shared_gfx.as_ref(),
                "p3_wk_alt_tab",
            );
        }
    }

    pub fn handle_wm_execute_action(&mut self, code: usize, lp: isize) {
        let trace_id_owned = next_trace_id("wk");
        let trace_id = trace_id_owned.as_str();
        let payload = self.read_action_payload_json();
        let target = self.resolve_target_hwnd(payload.as_ref());
        if !self.cfg.log_dir.trim().is_empty() {
            log_event(
                LogLevel::Info,
                trace_id,
                "runtime",
                &format!(
                    "execute wm action code={} lp={} target=0x{:x}",
                    code, lp, target.0 as usize
                ),
            );
            flush_logger();
        }
        match code {
            ACTION_TOGGLE_ALWAYS_ON_TOP => {
                if !target.0.is_null() {
                    let _ = self.always_on_top.toggle_window(
                        target,
                        &self.cfg,
                        &mut self.shared_gfx,
                        trace_id,
                    );
                } else {
                    let _ = self
                        .always_on_top
                        .toggle_foreground(&self.cfg, &mut self.shared_gfx, trace_id);
                }
            }
            ACTION_OPACITY_UP => {
                let step = (self.cfg.opacity.step_percent as i32).max(5);
                if !target.0.is_null() {
                    let _ = unsafe { SetForegroundWindow(target) };
                    let _ = self.opacity.adjust_window(target, step, &self.cfg, trace_id);
                } else {
                    let _ = self.opacity.adjust_foreground(step, &self.cfg, trace_id);
                }
            }
            ACTION_OPACITY_DOWN => {
                let step = (self.cfg.opacity.step_percent as i32).max(5);
                if !target.0.is_null() {
                    let _ = unsafe { SetForegroundWindow(target) };
                    let _ = self.opacity.adjust_window(target, -step, &self.cfg, trace_id);
                } else {
                    let _ = self.opacity.adjust_foreground(-step, &self.cfg, trace_id);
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
                    let _ = self.snap_zones.move_foreground_relative(1, &self.cfg, trace_id);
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
                let zone_idx = (lp.max(0)) as usize;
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
                let _ = self.multi_monitor.rescue_offscreen_windows(&self.cfg, trace_id);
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
            }
            ACTION_OPEN_LAYOUT_EDITOR => {
                self.dispatch_command("openLayoutHub", &Value::Null);
            }
            ACTION_OPEN_LAYOUT_EDITOR_DIRECT => {
                self.dispatch_command("openLayoutEditor", &Value::Null);
            }
            ACTION_OPEN_WORKSPACE_HUB => {
                self.dispatch_command("openWorkspaceHub", &Value::Null);
            }
            ACTION_START_WORKSPACE_CAPTURE => {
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
            ACTION_PREVIEW_BORDER_STYLE => {
                let _ = self.focus_border.preview_style_on_foreground(
                    &self.cfg.focus_border.border_color,
                    self.cfg.focus_border.border_width,
                    self.cfg.focus_border.corner_radius,
                    self.cfg.focus_border.opacity,
                    &self.cfg,
                    self.shared_gfx.as_ref(),
                );
            }
            ACTION_APPLY_LAYOUT_HOTKEY_DIGIT => {
                let _ = self
                    .snap_zones
                    .apply_layout_by_hotkey_digit(lp.max(0) as u8, &mut self.cfg, trace_id);
            }
            ACTION_APPLY_LAYOUT_BY_ID => {
                if let Some(id) = payload
                    .as_ref()
                    .and_then(|v| v.get("layoutId"))
                    .and_then(|v| v.as_str())
                {
                    let _ = self.snap_zones.apply_layout_by_id(id, &mut self.cfg, trace_id);
                }
            }
            ACTION_CAPTURE_WORKSPACE => {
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
            ACTION_LAUNCH_WORKSPACE | ACTION_LAUNCH_WORKSPACE_ITEM => {
                let single_item = code == ACTION_LAUNCH_WORKSPACE_ITEM;
                self.launch_workspace_from_payload(payload.as_ref(), lp, single_item, trace_id);
            }
            ACTION_QUERY_MONITORS | ACTION_QUERY_RUNTIME_STATS => {
                let _ = enumerate_monitors();
            }
            _ => {
                self.dispatch_exec_action(code, "", payload.as_ref().unwrap_or(&Value::Null));
            }
        }
    }

    pub fn tick(&mut self) {
        if !self.active {
            return;
        }

        // 1. 消费 Channel 2 CoherenceBlockReader（1ns 原子读 P1 上下文位，0 低级钩子）
        if let Some(ref coh) = self.coherence {
            self.last_context_bits = read_coherence_context_bits(coh);
        } else {
            self.last_context_bits = OverlayIpcClient::global().read_host_context_bits() as u32;
        }
        let muted = (self.last_context_bits & 0x01) != 0
            || (self.muted_flags & ((MUTED_FLAG_FULLSCREEN | MUTED_FLAG_REMOTE) as u32)) != 0;

        // 2. 驱动 `ui_native` 5 窗回传事件队列
        self.drain_and_handle_ui_events();

        // 3. 步进焦点边框、置顶脉冲、快切与吸附动画
        if self.quick_switch.is_open() {
            let _ = self.quick_switch.tick_alt_release_watchdog();
            let _ = self.quick_switch.tick_animation(&self.cfg, self.shared_gfx.as_ref());
        }
        if self.snap_zones.has_active_animation() {
            let _ = self.snap_zones.tick_animation(&self.cfg, self.shared_gfx.as_ref());
        }
        if self.always_on_top.has_active_animation() {
            let _ = self.always_on_top.tick_animation(&self.cfg, &mut self.shared_gfx, true);
        }
        if self.cfg.features.focus_border {
            let _ = self.focus_border.refresh(
                &self.cfg,
                &mut self.shared_gfx,
                muted,
                self.quick_switch.is_open(),
            );
        }
    }

    fn handle_ui_event(&mut self, ev: SlintUiEvent) {
        let trace_id = "p3_wk_ui";
        let cfg_dir = Path::new("");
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
                let _ = self.quick_switch.handle_slint_event(&ev, &mut self.cfg, cfg_dir, trace_id);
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
                let outcome = self.layout_hub.handle_slint_event(
                    &ev,
                    &mut self.cfg,
                    cfg_dir,
                    self.shared_gfx.as_ref(),
                    trace_id,
                );
                if let HubEventOutcome::LaunchFullEditor(req) = outcome {
                    self.layout_hub.suspend_for_editor();
                    let _ = self
                        .layout_editor
                        .open(req, &self.cfg, self.shared_gfx.as_ref(), trace_id);
                }
            }
            SlintUiEvent::CaptureConfirm | SlintUiEvent::CaptureCancel => {
                let do_cap = matches!(ev, SlintUiEvent::CaptureConfirm);
                let _ = self
                    .workspace_capture
                    .handle_slint_decision(do_cap, &self.cfg, cfg_dir, trace_id);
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
                if matches!(outcome, WorkspaceHubOutcome::StartWorkspaceCapture) {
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
                let req = OpenHubRequest {
                    monitor_id: None,
                    desktop_id: None,
                    restore_settings_hwnd: None,
                    ui_lang: self.cfg.ui_lang.clone(),
                };
                let _ = self
                    .layout_hub
                    .open(req, &self.cfg, self.shared_gfx.as_ref(), trace_id);
            }
            "openWorkspaceHub" | "Workspace Hub" => {
                let req = OpenWorkspaceHubRequest {
                    prev_hwnd: 0,
                    is_file_dialog: false,
                    target_process_name: String::new(),
                    ui_lang: self.cfg.ui_lang.clone(),
                };
                let _ = self.workspace_hub.toggle_or_open(req, &self.cfg, trace_id);
            }
            "openLayoutEditor" => {
                let layout_id = payload
                    .get("layoutId")
                    .and_then(|v| v.as_str())
                    .map(str::to_string);
                let req = OpenEditorRequest {
                    monitor_id: None,
                    desktop_id: None,
                    layout_id,
                    restore_settings_hwnd: None,
                    ui_lang: self.cfg.ui_lang.clone(),
                    return_to_hub: false,
                    initial_mode: None,
                    custom_name: None,
                    is_new_custom: false,
                };
                let _ = self
                    .layout_editor
                    .open(req, &self.cfg, self.shared_gfx.as_ref(), trace_id);
            }
            "Always On Top Toggle" => {
                let _ = self
                    .always_on_top
                    .toggle_foreground(&self.cfg, &mut self.shared_gfx, trace_id);
            }
            "syncConfig" => {
                if let Some(raw) = payload.get("configJson").and_then(|v| v.as_str())
                    && let Ok(parsed) = WindowKitConfig::from_json_str(raw)
                {
                    self.cfg = parsed;
                    configure_runtime_logger(&self.cfg);
                    flush_logger();
                }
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
                let action_str = payload
                    .get("action")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                self.dispatch_exec_action(code, action_str, payload);
            }
            _ => {}
        }
    }

    fn dispatch_exec_action(&mut self, code: usize, action: &str, payload: &Value) {
        let trace_id = "p3_wk_exec";
        let target = self.resolve_target_hwnd(Some(payload));
        if code == ACTION_OPEN_QUICK_SWITCH || action.eq_ignore_ascii_case("quick_switch") {
            let tray_wins = self.multi_monitor.list_tray_windows();
            self.quick_switch.toggle_programmatic(
                &tray_wins,
                &self.cfg,
                self.shared_gfx.as_ref(),
                trace_id,
            );
        } else if code == ACTION_OPEN_LAYOUT_EDITOR
            || code == ACTION_OPEN_LAYOUT_EDITOR_DIRECT
            || action.eq_ignore_ascii_case("layout_editor")
            || action.eq_ignore_ascii_case("layout_editor_direct")
        {
            self.dispatch_command("openLayoutEditor", &Value::Null);
        } else if action.eq_ignore_ascii_case("layout_hub") {
            self.dispatch_command("openLayoutHub", &Value::Null);
        } else if code == ACTION_OPEN_WORKSPACE_HUB
            || action.eq_ignore_ascii_case("workspace_hub")
        {
            self.dispatch_command("openWorkspaceHub", &Value::Null);
        } else if code == ACTION_CAPTURE_WORKSPACE
            || code == ACTION_START_WORKSPACE_CAPTURE
            || action.eq_ignore_ascii_case("workspace_capture")
        {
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
        } else if code == ACTION_LAUNCH_WORKSPACE
            || code == ACTION_LAUNCH_WORKSPACE_ITEM
            || action.eq_ignore_ascii_case("launch_workspace")
        {
            let single_item = code == ACTION_LAUNCH_WORKSPACE_ITEM;
            self.launch_workspace_from_payload(Some(payload), 0, single_item, trace_id);
        } else if code == ACTION_TOGGLE_ALWAYS_ON_TOP
            || action.eq_ignore_ascii_case("always_on_top")
        {
            if !target.0.is_null() {
                let _ = self.always_on_top.toggle_window(
                    target,
                    &self.cfg,
                    &mut self.shared_gfx,
                    trace_id,
                );
            } else {
                let _ = self
                    .always_on_top
                    .toggle_foreground(&self.cfg, &mut self.shared_gfx, trace_id);
            }
        } else if code == ACTION_MOVE_NEXT_ZONE || action.eq_ignore_ascii_case("snap_next") {
            if !target.0.is_null() {
                let _ = self
                    .snap_zones
                    .move_window_relative(target, 1, &self.cfg, trace_id);
            } else {
                let _ = self.snap_zones.move_foreground_relative(1, &self.cfg, trace_id);
            }
        } else if code == ACTION_MOVE_PREV_ZONE || action.eq_ignore_ascii_case("snap_prev") {
            if !target.0.is_null() {
                let _ = self
                    .snap_zones
                    .move_window_relative(target, -1, &self.cfg, trace_id);
            } else {
                let _ = self
                    .snap_zones
                    .move_foreground_relative(-1, &self.cfg, trace_id);
            }
        } else if code == ACTION_MOVE_ZONE_INDEX {
            let zone_idx = payload
                .get("zoneIndex")
                .or_else(|| payload.get("lParam"))
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as usize;
            if !target.0.is_null() {
                let _ = self
                    .snap_zones
                    .move_window_to_zone_index(target, zone_idx, &self.cfg, trace_id);
            } else {
                let _ = self
                    .snap_zones
                    .move_foreground_to_zone_index(zone_idx, &self.cfg, trace_id);
            }
        } else if code == ACTION_RESTORE_FROM_ZONE || action.eq_ignore_ascii_case("snap_restore") {
            if !target.0.is_null() {
                let _ = self
                    .snap_zones
                    .restore_window_from_zone(target, &self.cfg, trace_id);
            } else {
                let _ = self
                    .snap_zones
                    .restore_foreground_from_zone(&self.cfg, trace_id);
            }
        } else if code == ACTION_SHOW_ZONES_PREVIEW
            || action.eq_ignore_ascii_case("show_zones_preview")
        {
            let show = !self.snap_zones.is_dragging();
            let _ = self.snap_zones.show_preview_overlay(
                &self.cfg,
                self.shared_gfx.as_ref(),
                show,
                trace_id,
            );
        } else if code == ACTION_MOVE_NEXT_MONITOR
            || action.eq_ignore_ascii_case("next_monitor")
        {
            let _ = self
                .multi_monitor
                .move_foreground_to_monitor(1, &self.cfg, trace_id);
        } else if code == ACTION_MINIMIZE_TO_TRAY
            || action.eq_ignore_ascii_case("minimize_to_tray")
        {
            let _ = self
                .multi_monitor
                .minimize_foreground_to_tray(&self.cfg, trace_id);
        } else if code == ACTION_RESTORE_ALL_TRAY || action.eq_ignore_ascii_case("restore_tray") {
            let _ = self.multi_monitor.restore_all_tray(trace_id);
        } else if code == ACTION_RESCUE_OFFSCREEN_WINDOWS
            || action.eq_ignore_ascii_case("rescue_offscreen")
        {
            let _ = self.multi_monitor.rescue_offscreen_windows(&self.cfg, trace_id);
        } else if code == ACTION_PREVIEW_BORDER_STYLE
            || action.eq_ignore_ascii_case("preview_focus_border")
        {
            let _ = self.focus_border.preview_style_on_foreground(
                "#3b82f6",
                2,
                8,
                1.0,
                &self.cfg,
                self.shared_gfx.as_ref(),
            );
        } else if code == ACTION_OPACITY_UP || action.eq_ignore_ascii_case("opacity_up") {
            if !target.0.is_null() {
                let _ = self.opacity.adjust_window(target, 10, &self.cfg, trace_id);
            } else {
                let _ = self.opacity.adjust_foreground(10, &self.cfg, trace_id);
            }
        } else if code == ACTION_OPACITY_DOWN || action.eq_ignore_ascii_case("opacity_down") {
            if !target.0.is_null() {
                let _ = self.opacity.adjust_window(target, -10, &self.cfg, trace_id);
            } else {
                let _ = self.opacity.adjust_foreground(-10, &self.cfg, trace_id);
            }
        } else if code == ACTION_OPACITY_RESET || action.eq_ignore_ascii_case("opacity_reset") {
            if !target.0.is_null() {
                let _ = self.opacity.reset_window(target, &self.cfg, trace_id);
            } else {
                let _ = self.opacity.reset_foreground(&self.cfg, trace_id);
            }
        } else if code == ACTION_QUERY_MONITORS
            || code == ACTION_QUERY_RUNTIME_STATS
            || action.eq_ignore_ascii_case("monitors")
        {
            let _ = enumerate_monitors();
        }
        let _ = &self.alt_drag;
    }

    pub fn shutdown(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        self.quick_switch.destroy();
        self.focus_border.destroy();
        self.always_on_top.cleanup_overlays();
        self.snap_zones.cancel_and_cleanup();
        self.layout_hub.close("shutdown");
        self.layout_editor.close_discard("shutdown");
        self.workspace_hub.close_and_release(false, "shutdown");
        let _ = self.multi_monitor.restore_all_tray("shutdown");
        ui_native::set_control_hwnd(HWND::default());
        if !self.control_hwnd.0.is_null() {
            let h = self.control_hwnd;
            self.control_hwnd = HWND::default();
            unsafe {
                let _ = DestroyWindow(h);
            }
        }
        ui_native::shutdown_slint_runtime();
        if !self.cfg.log_dir.trim().is_empty() {
            let trace_id = next_trace_id("wk");
            log_event(
                LogLevel::Info,
                &trace_id,
                "runtime",
                "window_manager runtime shutdown completed",
            );
            flush_logger();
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
                    .and_then(|v| v.get("itemIndex").or_else(|| v.get("appIndex")))
                    .and_then(|v| v.as_u64())
                    .map(|u| u as usize)
                    .unwrap_or_else(|| lp.max(0) as usize);
                if let Some(entry) = profile.apps.get(item_idx).cloned() {
                    launch_single_workspace_item_async(
                        entry,
                        self.cfg.clone(),
                        self.control_hwnd,
                        SingleLaunchMode::Default,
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
        self.dispatch_command("openWorkspaceHub", &Value::Null);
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

        let matched = resolve_workspace_profile(&cfg, Some(&json!({ "workspaceId": "e2e-ws-1" })), 1)
            .expect("must match explicit workspaceId");
        assert_eq!(matched.id, "e2e-ws-1");

        // 指定了未知 workspaceId 时绝不误回退到索引，以触发 openWorkspaceHub 兜底
        assert!(resolve_workspace_profile(&cfg, Some(&json!({ "workspaceId": "missing-id" })), 0).is_none());

        // 未传 workspaceId 时回退 lp 索引
        let by_lp = resolve_workspace_profile(&cfg, None, 1).expect("must fallback to lp index");
        assert_eq!(by_lp.id, "ws-second");
        assert!(resolve_workspace_profile(&cfg, None, 99).is_none());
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
        rt.reload_config();
        rt.shutdown();

        let log_file = log_dir.join("window_kit.log");
        assert!(log_file.is_file(), "window_kit.log must be created at {:?}", log_file);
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
