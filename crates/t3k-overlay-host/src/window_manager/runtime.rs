// ─────────────────────────────────────────────────────────────────────────────
// window_manager/runtime.rs — P3 内置 WindowKit 5 窗运行时协调器
//
// 职责边界：
//   - 在 `--pipe` 常驻模式与 `--managed` 模式下激活 `t3k-window-manager` 运行时控制器；
//   - 通过 P1 `CoherenceBlockReader` (`read_coherence_context_bits`) 1ns 原子读感知输入上下文位，
//     绝对 0 `WH_KEYBOARD_LL` / `WH_MOUSE_LL` 钩子；
//   - 安装 9 路 `SetWinEventHook` 追踪窗口拖拽/前景/位置/显隐/最小化/销毁，零延迟同步边框与自动吸附；
//   - 在 `control_wnd_proc` 完整消费 12 路 `WM_WK_INTERNAL_*` + 定时器，驱动 5 窗与全部引擎闭环。
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::RefCell;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::Ordering;

use serde_json::Value;
use t3k_isolation::RuntimeNamespace;
use t3k_system::external_window_lease::{
    EXTERNAL_WINDOW_LEASE_FILENAME, ExternalWindowMutationKind, SharedExternalWindowLeaseStore,
    safe_restore_external_hidden_hwnd, safe_restore_external_opacity_hwnd,
};
use t3k_system::memory::trim_working_set_guarded;
use t3k_system::resolve_app_data_directory;
use t3k_window_manager::core::config::{WindowKitConfig, ZoneLayoutType};
use t3k_window_manager::core::constants::{
    CONTROL_WINDOW_CLASS, FILE_ACTION_PAYLOAD, MUTED_FLAG_FULLSCREEN, MUTED_FLAG_REMOTE,
    QS_REVEAL_DELAY_MS, SLINT_IDLE_PURGE_DELAY_MS, SNAP_DRAG_POLL_INTERVAL_MS,
    TIMER_BORDER_PREVIEW_HIDE, TIMER_QS_REVEAL, TIMER_SLINT_IDLE_PURGE, TIMER_SNAP_DRAG_POLL,
    TIMER_WORKSPACE_PROGRESS_HIDE, TIMER_ZONES_PREVIEW_HIDE, WM_WK_EXECUTE_ACTION,
    WM_WK_GRACEFUL_SHUTDOWN, WM_WK_INTERNAL_ALT_DRAG_EVENT, WM_WK_INTERNAL_ALT_RELEASED,
    WM_WK_INTERNAL_ALT_TAB, WM_WK_INTERNAL_EDITOR_EVENT, WM_WK_INTERNAL_OPACITY_WHEEL,
    WM_WK_INTERNAL_QS_KEY, WM_WK_INTERNAL_QS_OUTSIDE_CLICK, WM_WK_INTERNAL_SLINT_EVENT,
    WM_WK_INTERNAL_SNAP_CYCLE_LAYOUT, WM_WK_INTERNAL_SNAP_RIGHT_CLICK,
    WM_WK_INTERNAL_TRAY_CALLBACK, WM_WK_INTERNAL_WORKSPACE_DONE,
    WM_WK_INTERNAL_WORKSPACE_PROGRESS, WM_WK_RELOAD_CONFIG, WM_WK_SET_MUTED_FLAGS,
};
use t3k_window_manager::core::logger::{
    LogLevel, configure_logger, flush_logger, log_event, next_trace_id,
};
use t3k_window_manager::core::win_utils::{is_top_level_window, set_hook_runtime_state};
use t3k_window_manager::features::alt_drag::AltDragManager;
use t3k_window_manager::features::always_on_top::{
    AlwaysOnTopManager, notify_host_always_on_top_result,
};
use t3k_window_manager::features::focus_border::FocusBorderManager;
use t3k_window_manager::features::layout_editor::{EditorCloseOutcome, LayoutEditorManager};
use t3k_window_manager::features::layout_hub::{LayoutHubManager, notify_host_hub_sync};
use t3k_window_manager::features::multi_monitor::MultiMonitorManager;
use t3k_window_manager::features::opacity::OpacityManager;
use t3k_window_manager::features::quick_switch::{
    QUICK_SWITCH_HAS_QUERY, QUICK_SWITCH_IS_OPEN, QUICK_SWITCH_SEARCH_LOCKED,
    QuickSwitchDelegatedAction, QuickSwitchManager,
};
use t3k_window_manager::features::snap_zones::{HOOK_SNAP_OVERLAY_VISIBLE, SnapZonesManager};
use t3k_window_manager::features::workspace_capture::WorkspaceCaptureManager;
use t3k_window_manager::features::workspace_hub::WorkspaceHubManager;
use t3k_window_manager::features::workspaces::{
    WorkspaceProgressOverlay, WorkspaceRuntimeEvent, drain_workspace_runtime_events,
    is_hwnd_suppressed_by_workspace_launch,
};
use t3k_window_manager::pal::SharedGraphics;
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, EVENT_OBJECT_CLOAKED, EVENT_OBJECT_DESTROY,
    EVENT_OBJECT_HIDE, EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND,
    EVENT_SYSTEM_MINIMIZEEND, EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MOVESIZEEND,
    EVENT_SYSTEM_MOVESIZESTART, GetCursorPos, GetForegroundWindow, IsWindow, KillTimer,
    OBJID_WINDOW, PostQuitMessage, RegisterClassExW, SC_CONTEXTHELP, SC_KEYMENU,
    SetForegroundWindow, SetTimer, WINDOW_EX_STYLE, WINEVENT_OUTOFCONTEXT,
    WINEVENT_SKIPOWNPROCESS, WM_CLOSE, WM_HELP, WM_SYSCOMMAND, WM_TIMER, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::PCWSTR;

use crate::ipc_client::{CoherenceBlockReader, OverlayIpcClient};
use crate::native_win::to_wide_null;
use crate::ui_native::{self, drain_slint_events};
use crate::window_manager::graphics_renderer::release_wm_shared_graphics_cold_path;
use crate::window_manager::read_coherence_context_bits;

pub(super) const ALT_DRAG_EVT_BEGIN_MOVE: usize = 1;
pub(super) const ALT_DRAG_EVT_BEGIN_RESIZE: usize = 2;
pub(super) const ALT_DRAG_EVT_MOVE_TICK: usize = 3;
pub(super) const ALT_DRAG_EVT_END: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct ReportedLiveState {
    qs_open: bool,
    qs_search_locked: bool,
    qs_has_query: bool,
    snap_overlay_visible: bool,
    snap_dragging: bool,
    has_multiple_snap_layouts: bool,
    pinned_count: usize,
    tray_minimized_count: usize,
}

/// 统一运行期 WindowKit 5 窗控制器（严格驻留主消息循环线程，确保 Win32 HWND 0 跨线程越界）。
pub struct WindowKitRuntime {
    pub active: bool,
    pub control_hwnd: HWND,
    pub config_path: Option<PathBuf>,
    pub config_dir: PathBuf,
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
    pub workspace_progress: WorkspaceProgressOverlay,
    pub always_on_top: AlwaysOnTopManager,
    pub multi_monitor: MultiMonitorManager,
    pub opacity: OpacityManager,
    pub alt_drag: AltDragManager,
    winevent_movesize: Option<HWINEVENTHOOK>,
    winevent_focus: Option<HWINEVENTHOOK>,
    winevent_location: Option<HWINEVENTHOOK>,
    winevent_minimize: Option<HWINEVENTHOOK>,
    winevent_hide: Option<HWINEVENTHOOK>,
    winevent_cloaked: Option<HWINEVENTHOOK>,
    winevent_show: Option<HWINEVENTHOOK>,
    winevent_destroy: Option<HWINEVENTHOOK>,
    last_reported_live_state: ReportedLiveState,
}

impl Default for WindowKitRuntime {
    fn default() -> Self {
        Self {
            active: false,
            control_hwnd: HWND::default(),
            config_path: None,
            config_dir: PathBuf::new(),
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
            workspace_progress: WorkspaceProgressOverlay::new(),
            always_on_top: AlwaysOnTopManager::new(),
            multi_monitor: MultiMonitorManager::new(HWND::default()),
            opacity: OpacityManager::new(),
            alt_drag: AltDragManager::new(),
            winevent_movesize: None,
            winevent_focus: None,
            winevent_location: None,
            winevent_minimize: None,
            winevent_hide: None,
            winevent_cloaked: None,
            winevent_show: None,
            winevent_destroy: None,
            last_reported_live_state: ReportedLiveState::default(),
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

/// OverlayHost L2 深度冷路径退场时调用：仅在全部 WM 面板关闭时立刻清理闲置热窗与 WM 独立图形资源。
pub fn purge_idle_window_manager_surfaces_for_l2() {
    WM_RUNTIME.with(|cell| {
        if let Ok(rt) = cell.try_borrow()
            && rt.active
            && rt.all_native_panels_closed()
        {
            rt.cancel_idle_purge_timer();
            ui_native::purge_idle_windows();
            if !rt.cfg.features.focus_border
                && rt.always_on_top.pinned_count() == 0
                && !rt.snap_zones.is_dragging()
            {
                release_wm_shared_graphics_cold_path();
            }
        }
    });
}

/// 判断窗口管理模块是否要求 P3 保持常驻（仅执行 L1/L2 内存修剪而不退出进程）。
pub fn should_stay_resident_on_main_thread() -> bool {
    WM_RUNTIME.with(|cell| {
        cell.try_borrow()
            .map(|rt| {
                rt.active
                    && (rt.cfg.should_stay_resident()
                        || rt.always_on_top.pinned_count() > 0
                        || !rt.multi_monitor.list_tray_windows().is_empty()
                        || rt.any_modal_overlay_open()
                        || rt.workspace_capture.is_open()
                        || rt.workspace_progress.is_visible())
            })
            .unwrap_or(false)
    })
}

/// 判断窗口管理模块当前是否有正在交互的可见原生浮窗/编辑器/红框捕获会话。
pub fn has_active_window_manager_ui_on_main_thread() -> bool {
    WM_RUNTIME.with(|cell| {
        cell.try_borrow()
            .map(|rt| {
                rt.active
                    && (rt.any_modal_overlay_open()
                        || rt.workspace_capture.is_open()
                        || rt.workspace_progress.is_visible()
                        || rt.snap_zones.is_dragging())
            })
            .unwrap_or(false)
    })
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _event_thread: u32,
    _event_time: u32,
) {
    if id_object != OBJID_WINDOW.0 || id_child != 0 || hwnd.0.is_null() {
        return;
    }
    WM_RUNTIME.with(|cell| {
        if let Ok(mut rt) = cell.try_borrow_mut() {
            rt.handle_win_event(event, hwnd);
        }
    });
}

unsafe extern "system" fn control_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_HELP => LRESULT(0),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_WK_RELOAD_CONFIG => {
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.reload_config();
                }
            });
            LRESULT(0)
        }
        WM_WK_EXECUTE_ACTION => {
            let code = wparam.0;
            let lp = lparam.0;
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.handle_wm_execute_action(code, lp);
                }
            });
            LRESULT(0)
        }
        WM_WK_SET_MUTED_FLAGS => {
            let flags = wparam.0 as u32;
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.muted_flags = flags;
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_ALT_TAB => {
            let reverse = wparam.0 != 0;
            let same_app = lparam.0 != 0;
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.handle_wm_internal_alt_tab(reverse, same_app);
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_ALT_RELEASED => {
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.handle_wm_internal_alt_released();
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_QS_KEY => {
            let vk = wparam.0 as u16;
            let mod_mask = lparam.0 as u32;
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.handle_wm_internal_qs_key(vk, mod_mask);
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_QS_OUTSIDE_CLICK => {
            let x = (wparam.0 as u32) as i32;
            let y = lparam.0 as i32;
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.handle_wm_internal_qs_outside_click(x, y);
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_SLINT_EVENT => {
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.drain_and_handle_ui_events();
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_ALT_DRAG_EVENT => {
            let kind = wparam.0;
            let lp = lparam.0;
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.handle_wm_internal_alt_drag_event(kind, lp);
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_OPACITY_WHEEL => {
            let delta = lparam.0 as i16;
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.handle_wm_internal_opacity_wheel(delta);
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_SNAP_RIGHT_CLICK => {
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.snap_zones.on_right_click_during_drag();
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_SNAP_CYCLE_LAYOUT => {
            let step = lparam.0 as i32;
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.handle_wm_internal_snap_cycle_layout(step);
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_TRAY_CALLBACK => {
            let uid = wparam.0 as u32;
            let mouse_msg = (lparam.0 as u32) & 0xFFFF;
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    let trace = next_trace_id("tray");
                    let lang = rt.cfg.resolved_language();
                    rt.multi_monitor
                        .handle_tray_callback(uid, mouse_msg, lang, &trace);
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_WORKSPACE_PROGRESS => {
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.handle_wm_internal_workspace_progress();
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_WORKSPACE_DONE => {
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    if rt.workspace_hub.is_open() {
                        rt.workspace_hub.on_single_launch_completed();
                    } else {
                        rt.on_panel_closed_refresh_and_trim();
                    }
                }
            });
            LRESULT(0)
        }
        WM_WK_INTERNAL_EDITOR_EVENT => {
            let wp = wparam.0;
            let lp = lparam.0;
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.handle_wm_internal_editor_event(wp, lp);
                }
            });
            LRESULT(0)
        }
        WM_TIMER => {
            let timer_id = wparam.0;
            WM_RUNTIME.with(|cell| {
                if let Ok(mut rt) = cell.try_borrow_mut() {
                    rt.handle_timer(timer_id);
                }
            });
            LRESULT(0)
        }
        WM_WK_GRACEFUL_SHUTDOWN | WM_CLOSE => {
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
    let hinst = HINSTANCE(hmod.0);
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

pub(super) fn configure_runtime_logger(cfg: &WindowKitConfig) {
    let dir = cfg.log_dir.trim();
    if !dir.is_empty() {
        configure_logger(
            Some(Path::new(dir)),
            LogLevel::from_str_config(&cfg.log_level),
        );
    }
}

fn install_win_event(min_ev: u32, max_ev: u32) -> Option<HWINEVENTHOOK> {
    let h = unsafe {
        SetWinEventHook(
            min_ev,
            max_ev,
            None,
            Some(win_event_proc),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        )
    };
    if h.is_invalid() { None } else { Some(h) }
}

fn unhook_slot(slot: &mut Option<HWINEVENTHOOK>) {
    if let Some(h) = slot.take() {
        unsafe {
            let _ = UnhookWinEvent(h);
        }
    }
}

/// 启动自愈：若上次 OverlayHost 异常崩溃残留了外部窗口透明度或托盘隐藏租约，按 `(hwnd, pid, creation_time)` 精准还原并清空。
fn heal_orphaned_opacity_and_tray_leases_on_startup(
    store: &SharedExternalWindowLeaseStore,
    trace_id: &str,
) {
    let mut restored_opacity = 0usize;
    for rec in store.take_all_by_kind(&ExternalWindowMutationKind::Opacity) {
        let added_layered = rec.added_ex_style != 0;
        if safe_restore_external_opacity_hwnd(
            rec.hwnd,
            rec.pid,
            rec.process_creation_time,
            added_layered,
        ) {
            restored_opacity += 1;
        }
    }
    let mut restored_tray = 0usize;
    for rec in store.take_all_by_kind(&ExternalWindowMutationKind::MinimizeToTray) {
        if safe_restore_external_hidden_hwnd(rec.hwnd, rec.pid, rec.process_creation_time) {
            restored_tray += 1;
        }
    }
    if restored_opacity > 0 || restored_tray > 0 {
        log_event(
            LogLevel::Info,
            trace_id,
            "runtime",
            &format!(
                "healed orphaned external window leases on startup: opacity={restored_opacity}, tray={restored_tray}"
            ),
        );
    }
}

impl WindowKitRuntime {
    pub fn resolved_config_dir(&self) -> PathBuf {
        if !self.config_dir.as_os_str().is_empty() {
            return self.config_dir.clone();
        }
        if let Some(ref p) = self.config_path
            && let Some(parent) = p.parent()
            && !parent.as_os_str().is_empty()
        {
            return parent.to_path_buf();
        }
        resolve_app_data_directory(&RuntimeNamespace::from_env()).path
    }

    pub fn is_muted(&self) -> bool {
        (self.last_context_bits & 0x01) != 0
            || (self.muted_flags & ((MUTED_FLAG_FULLSCREEN | MUTED_FLAG_REMOTE) as u32)) != 0
    }

    pub fn any_modal_overlay_open(&self) -> bool {
        self.quick_switch.is_open()
            || self.workspace_hub.is_open()
            || self.layout_hub.is_visible()
            || self.layout_editor.is_open()
    }

    fn all_native_panels_closed(&self) -> bool {
        !self.quick_switch.is_open()
            && !self.layout_hub.is_open()
            && !self.workspace_hub.is_open()
            && !self.workspace_capture.is_open()
            && !self.workspace_progress.is_visible()
            && !self.layout_editor.is_open()
    }

    pub(super) fn cancel_idle_purge_timer(&self) {
        if !self.control_hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(self.control_hwnd), TIMER_SLINT_IDLE_PURGE);
            }
        }
    }

    pub(super) fn on_panel_closed_refresh_and_trim(&mut self) {
        if !self.quick_switch.is_open() {
            set_hook_runtime_state(false, false, 0);
        }
        self.push_live_state_to_p1(true);
        let muted = self.is_muted();
        let overlay_open = self.any_modal_overlay_open();
        let _ = self
            .focus_border
            .refresh(&self.cfg, &mut self.shared_gfx, muted, overlay_open);
        if self.all_native_panels_closed() {
            if !self.control_hwnd.0.is_null() {
                // 180s 热窗复用策略（与历史剪贴板冷回收对齐，对标世界级原生切窗器）：
                // 面板关闭后保留隐藏热 HWND + D2D RenderTarget 3 分钟，二次 Alt+Tab 0ms 瞬开零冷建；
                // 闲置到期或息屏/L2 冷路径由 TIMER_SLINT_IDLE_PURGE 统一回收显存与物理工作集。
                unsafe {
                    let _ = SetTimer(
                        Some(self.control_hwnd),
                        TIMER_SLINT_IDLE_PURGE,
                        SLINT_IDLE_PURGE_DELAY_MS,
                        None,
                    );
                }
            } else {
                ui_native::purge_idle_windows();
            }
        }
    }

    pub(super) fn reconcile_win_events(&mut self) {
        let f = &self.cfg.features;
        let enabled = self.cfg.enabled;
        let need_borders = enabled
            && (f.focus_border || (f.always_on_top && self.always_on_top.pinned_count() > 0));
        let need_movesize = enabled && (f.snap_zones || need_borders);
        let need_focus_event = enabled && (f.quick_switch || f.focus_border || f.always_on_top);
        let need_show_event = enabled
            && ((f.snap_zones && self.cfg.snap_zones.remember_last_zone)
                || (f.multi_monitor && self.cfg.multi_monitor.center_new_windows));
        let need_destroy_event =
            enabled && (f.quick_switch || f.snap_zones || f.multi_monitor || need_borders);

        if need_movesize {
            if self.winevent_movesize.is_none() {
                self.winevent_movesize =
                    install_win_event(EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND);
            }
        } else {
            unhook_slot(&mut self.winevent_movesize);
            if !self.control_hwnd.0.is_null() {
                unsafe {
                    let _ = KillTimer(Some(self.control_hwnd), TIMER_SNAP_DRAG_POLL);
                }
            }
            self.snap_zones.cancel_and_cleanup();
        }

        if need_focus_event {
            if self.winevent_focus.is_none() {
                self.winevent_focus =
                    install_win_event(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND);
            }
        } else {
            unhook_slot(&mut self.winevent_focus);
        }

        if need_borders {
            if self.winevent_location.is_none() {
                self.winevent_location =
                    install_win_event(EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE);
            }
            if self.winevent_minimize.is_none() {
                self.winevent_minimize =
                    install_win_event(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND);
            }
            if self.winevent_hide.is_none() {
                self.winevent_hide = install_win_event(EVENT_OBJECT_HIDE, EVENT_OBJECT_HIDE);
            }
            if self.winevent_cloaked.is_none() {
                self.winevent_cloaked =
                    install_win_event(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_CLOAKED);
            }
        } else {
            unhook_slot(&mut self.winevent_location);
            unhook_slot(&mut self.winevent_minimize);
            unhook_slot(&mut self.winevent_hide);
            unhook_slot(&mut self.winevent_cloaked);
        }

        if need_show_event {
            if self.winevent_show.is_none() {
                self.winevent_show = install_win_event(EVENT_OBJECT_SHOW, EVENT_OBJECT_SHOW);
            }
        } else {
            unhook_slot(&mut self.winevent_show);
        }

        if need_destroy_event {
            if self.winevent_destroy.is_none() {
                self.winevent_destroy =
                    install_win_event(EVENT_OBJECT_DESTROY, EVENT_OBJECT_DESTROY);
            }
        } else {
            unhook_slot(&mut self.winevent_destroy);
        }
    }

    fn unhook_all_win_events(&mut self) {
        unhook_slot(&mut self.winevent_movesize);
        unhook_slot(&mut self.winevent_focus);
        unhook_slot(&mut self.winevent_location);
        unhook_slot(&mut self.winevent_minimize);
        unhook_slot(&mut self.winevent_hide);
        unhook_slot(&mut self.winevent_cloaked);
        unhook_slot(&mut self.winevent_show);
        unhook_slot(&mut self.winevent_destroy);
    }

    fn handle_win_event(&mut self, event: u32, hwnd: HWND) {
        if !self.active {
            return;
        }
        match event {
            EVENT_SYSTEM_MOVESIZESTART => {
                if self.always_on_top.pinned_count() > 0 {
                    self.always_on_top.on_move_size_start(hwnd);
                }
                if self.cfg.features.focus_border {
                    self.focus_border.on_move_size_start(hwnd);
                }
                if self
                    .snap_zones
                    .on_move_size_start(hwnd, &self.cfg, self.is_muted())
                    && !self.control_hwnd.0.is_null()
                {
                    unsafe {
                        let _ = SetTimer(
                            Some(self.control_hwnd),
                            TIMER_SNAP_DRAG_POLL,
                            SNAP_DRAG_POLL_INTERVAL_MS,
                            None,
                        );
                    }
                }
            }
            EVENT_SYSTEM_MOVESIZEEND => {
                self.always_on_top.on_move_size_end(hwnd);
                self.focus_border.on_move_size_end();
                if !self.control_hwnd.0.is_null() {
                    unsafe {
                        let _ = KillTimer(Some(self.control_hwnd), TIMER_SNAP_DRAG_POLL);
                    }
                }
                let trace_id = next_trace_id("snap");
                let _ = self
                    .snap_zones
                    .on_move_size_end(hwnd, &self.cfg, &trace_id);
                if self.snap_zones.take_pending_layout_sync() {
                    let cfg_dir = self.resolved_config_dir();
                    notify_host_hub_sync(&self.cfg, &cfg_dir, true, false, &trace_id);
                }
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
            }
            EVENT_OBJECT_SHOW => {
                if !self.layout_editor.is_open()
                    && is_top_level_window(hwnd)
                    && !is_hwnd_suppressed_by_workspace_launch(hwnd)
                {
                    let trace_id = next_trace_id("show");
                    let snapped = self.snap_zones.on_window_shown(
                        hwnd,
                        &self.cfg,
                        self.is_muted(),
                        &trace_id,
                    );
                    if !snapped {
                        let _ = self.multi_monitor.maybe_center_new_window(
                            hwnd,
                            &self.cfg,
                            self.is_muted(),
                            &trace_id,
                        );
                    }
                }
            }
            EVENT_SYSTEM_FOREGROUND
            | EVENT_OBJECT_LOCATIONCHANGE
            | EVENT_OBJECT_DESTROY
            | EVENT_OBJECT_HIDE
            | EVENT_OBJECT_CLOAKED
            | EVENT_SYSTEM_MINIMIZESTART
            | EVENT_SYSTEM_MINIMIZEEND => {
                if event == EVENT_SYSTEM_FOREGROUND && self.cfg.features.quick_switch {
                    self.quick_switch.record_foreground_hwnd(hwnd);
                    if self.quick_switch.is_visible() {
                        let trace_fg = next_trace_id("qs");
                        if self
                            .quick_switch
                            .on_external_foreground_changed(hwnd, &trace_fg)
                        {
                            self.on_panel_closed_refresh_and_trim();
                        }
                    }
                }
                if event == EVENT_OBJECT_DESTROY {
                    self.quick_switch.on_window_destroyed(hwnd);
                    self.snap_zones.on_window_destroyed(hwnd);
                    self.multi_monitor.on_window_destroyed(hwnd);
                }
                if !self.cfg.features.always_on_top && !self.cfg.features.focus_border {
                    return;
                }
                if matches!(
                    event,
                    EVENT_SYSTEM_MINIMIZESTART
                        | EVENT_OBJECT_HIDE
                        | EVENT_OBJECT_CLOAKED
                        | EVENT_OBJECT_DESTROY
                ) {
                    self.focus_border.on_target_vanished(hwnd);
                }
                if event == EVENT_OBJECT_LOCATIONCHANGE {
                    let raw = hwnd.0 as isize;
                    let is_focus_win = raw == self.focus_border.current_target_raw()
                        || hwnd == unsafe { GetForegroundWindow() };
                    if !is_focus_win && self.always_on_top.pinned_count() == 0 {
                        return;
                    }
                }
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
            }
            _ => {}
        }
    }

    pub fn activate(&mut self, ns_prefix: &str, parent_pid: u32, config_path: Option<&str>) {
        self.config_path = config_path.map(PathBuf::from);
        self.config_dir = config_path
            .and_then(|p| Path::new(p).parent())
            .filter(|dir| !dir.as_os_str().is_empty())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| resolve_app_data_directory(&RuntimeNamespace::from_env()).path);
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
                self.layout_editor.set_control_hwnd(ctrl);
                self.layout_hub.set_control_hwnd(ctrl);
                self.workspace_capture.set_control_hwnd(ctrl);
            }
        }
        if parent_pid != 0 {
            let coh = CoherenceBlockReader::open_for_parent(ns_prefix, parent_pid);
            if coh.is_attached() {
                self.coherence = Some(coh);
            }
        }
        self.quick_switch.seed_initial_mru();
        let lease_path = self
            .resolved_config_dir()
            .join(EXTERNAL_WINDOW_LEASE_FILENAME);
        let shared_lease_store = SharedExternalWindowLeaseStore::open(lease_path);
        self.always_on_top
            .attach_shared_lease_store(shared_lease_store.clone());
        self.opacity
            .attach_shared_lease_store(shared_lease_store.clone());
        self.multi_monitor
            .attach_shared_lease_store(shared_lease_store.clone());
        self.active = true;
        let startup_trace = next_trace_id("wk");
        let _ = self.always_on_top.reconcile_persisted_leases_on_startup(
            &self.cfg,
            &mut self.shared_gfx,
            &startup_trace,
        );
        heal_orphaned_opacity_and_tray_leases_on_startup(&shared_lease_store, &startup_trace);
        self.reconcile_win_events();
        if !self.cfg.log_dir.trim().is_empty() {
            let trace_id = startup_trace;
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
            if !self.cfg.enabled || !self.cfg.features.always_on_top {
                let _ = self.always_on_top.unpin_all_managed("reload_config");
            }
            if !self.cfg.enabled || !self.cfg.features.opacity {
                self.opacity.restore_all();
            }
            self.reconcile_win_events();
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
        self.quick_switch.drain_async_icon_updates(&self.cfg);
        let events = drain_slint_events();
        for ev in events {
            self.handle_ui_event(ev);
        }
    }

    pub(super) fn read_action_payload_json(&self) -> Option<Value> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        let cfg_dir = self.resolved_config_dir();
        candidates.push(cfg_dir.join(FILE_ACTION_PAYLOAD));
        let data_dir = resolve_app_data_directory(&RuntimeNamespace::from_env()).path;
        if data_dir != cfg_dir {
            candidates.push(data_dir.join(FILE_ACTION_PAYLOAD));
        }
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

    pub(super) fn resolve_target_hwnd(&self, payload: Option<&Value>) -> HWND {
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

    pub(super) fn handle_quick_switch_delegated(
        &mut self,
        action: QuickSwitchDelegatedAction,
        trace_id: &str,
    ) {
        match action {
            QuickSwitchDelegatedAction::None => {}
            QuickSwitchDelegatedAction::Closed => {
                self.on_panel_closed_refresh_and_trim();
            }
            QuickSwitchDelegatedAction::TogglePinWindow(raw) => {
                let target = HWND(raw as *mut c_void);
                let outcome = self.always_on_top.toggle_window(
                    target,
                    &self.cfg,
                    &mut self.shared_gfx,
                    trace_id,
                );
                let _ = notify_host_always_on_top_result(target, outcome, trace_id);
                self.reconcile_win_events();
                self.quick_switch.refresh_theme_if_open(&self.cfg);
            }
            QuickSwitchDelegatedAction::MoveWindowToNextZone(raw) => {
                let target = HWND(raw as *mut c_void);
                let _ = self
                    .snap_zones
                    .move_window_relative(target, 1, &self.cfg, trace_id);
            }
            QuickSwitchDelegatedAction::MinimizeWindowToTray(raw) => {
                let target = HWND(raw as *mut c_void);
                let _ = self
                    .multi_monitor
                    .minimize_hwnd_to_tray(target, &self.cfg, trace_id);
            }
            QuickSwitchDelegatedAction::RestoreTrayWindowAndClose(raw) => {
                let target = HWND(raw as *mut c_void);
                let _ = self.multi_monitor.restore_by_hwnd(target, trace_id);
                self.on_panel_closed_refresh_and_trim();
            }
        }
    }

    pub fn handle_wm_internal_alt_tab(&mut self, reverse: bool, same_app: bool) {
        if self.is_muted() {
            if !self.control_hwnd.0.is_null() {
                unsafe {
                    let _ = KillTimer(Some(self.control_hwnd), TIMER_QS_REVEAL);
                }
            }
            if self.quick_switch.is_open() {
                let trace = next_trace_id("qs");
                self.quick_switch.close_and_release(&trace);
                self.on_panel_closed_refresh_and_trim();
            } else {
                // P1 在转发 inputAltTab 时已乐观置位 qs_open=true；静音拦截时必须强制回推 qsOpen=false，严防 P1 永久吞键！
                self.push_live_state_to_p1(true);
            }
            return;
        }
        self.cancel_idle_purge_timer();
        set_hook_runtime_state(false, true, 0);
        let trace = next_trace_id("qs");
        if same_app {
            let fg = self.resolve_target_hwnd(self.read_action_payload_json().as_ref());
            if !fg.0.is_null() {
                let _ = unsafe { SetForegroundWindow(fg) };
            }
            self.quick_switch
                .on_same_app_step(reverse, &self.cfg, self.shared_gfx.as_ref(), &trace);
        } else {
            let tray_wins = self.multi_monitor.list_tray_windows();
            self.quick_switch.on_alt_tab_step(
                reverse,
                &tray_wins,
                &self.cfg,
                self.shared_gfx.as_ref(),
                &trace,
            );
        }
        if !self.control_hwnd.0.is_null() {
            if self.quick_switch.is_pending_reveal() {
                unsafe {
                    let _ = SetTimer(
                        Some(self.control_hwnd),
                        TIMER_QS_REVEAL,
                        QS_REVEAL_DELAY_MS,
                        None,
                    );
                }
            } else {
                unsafe {
                    let _ = KillTimer(Some(self.control_hwnd), TIMER_QS_REVEAL);
                }
            }
        }
        // 若因无足够候选窗等原因未开启面板，必须立刻强制回推 qsOpen=false 撤销 P1 乐观置位
        self.push_live_state_to_p1(!self.quick_switch.is_open());
    }

    pub fn handle_wm_internal_alt_released(&mut self) {
        if !self.control_hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(self.control_hwnd), TIMER_QS_REVEAL);
            }
        }
        set_hook_runtime_state(false, false, 0);
        let trace = next_trace_id("qs");
        let action = self.quick_switch.on_alt_released(&trace);
        self.handle_quick_switch_delegated(action, &trace);
        // 强制权威对账：轻点 Alt+Tab 零闪烁速切在同 tick 内 PendingReveal -> Closed 时，
        // last_reported_live_state.qs_open 仍为 false；若不做 force 推送，增量去重会漏发 qsOpen=false，
        // 导致 P1 乐观置位的 qs_open 永久卡死为 true 并黑洞吞噬全系统键盘输入！
        self.push_live_state_to_p1(true);
    }

    pub fn handle_wm_internal_qs_key(&mut self, vk: u16, mod_mask: u32) {
        let trace = next_trace_id("qs");
        if !self.quick_switch.is_open() {
            log_event(
                LogLevel::Warn,
                &trace,
                "runtime",
                &format!(
                    "detected P1/P3 QuickSwitch desync on inputQsKey (vk=0x{:X}, mod=0x{:X}, open=false); force-pushing qsOpen=false",
                    vk, mod_mask
                ),
            );
            self.push_live_state_to_p1(true);
            return;
        }
        let action = self
            .quick_switch
            .handle_hook_key(vk, mod_mask, &self.cfg, &trace);
        if !self.quick_switch.is_pending_reveal() && !self.control_hwnd.0.is_null() {
            unsafe {
                let _ = KillTimer(Some(self.control_hwnd), TIMER_QS_REVEAL);
            }
        }
        self.handle_quick_switch_delegated(action, &trace);
        if !self.quick_switch.is_open() {
            self.push_live_state_to_p1(true);
        }
    }

    pub fn handle_wm_internal_qs_outside_click(&mut self, x: i32, y: i32) {
        if self.quick_switch.is_visible() {
            let trace = next_trace_id("qs");
            if self.quick_switch.handle_outside_mouse_click(x, y, &trace) {
                self.on_panel_closed_refresh_and_trim();
            }
        } else if !self.quick_switch.is_open() {
            // P1 误认为 qs_open=true 而转发外部点击时，立即回推权威 qsOpen=false 自愈
            self.push_live_state_to_p1(true);
        }
    }

    pub(super) fn resolve_point_from_lparam(lp: isize) -> (i32, i32) {
        if lp != 0 {
            let x = (lp as u32 & 0xFFFF) as i16 as i32;
            let y = (((lp as u32) >> 16) & 0xFFFF) as i16 as i32;
            return (x, y);
        }
        let mut pt = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut pt);
        }
        (pt.x, pt.y)
    }

    pub fn handle_wm_internal_alt_drag_event(&mut self, kind: usize, lp: isize) {
        let (x, y) = Self::resolve_point_from_lparam(lp);
        self.handle_alt_drag_action(kind, x, y);
    }

    pub(super) fn handle_alt_drag_action(&mut self, kind: usize, x: i32, y: i32) {
        match kind {
            ALT_DRAG_EVT_BEGIN_MOVE => {
                let trace = next_trace_id("drag");
                if self.alt_drag.begin(false, x, y, &self.cfg, &trace)
                    && self.cfg.alt_drag.snap_to_zones
                    && self.cfg.features.snap_zones
                    && let Some(moved_hwnd) = self.alt_drag.active_move_hwnd()
                    && self
                        .snap_zones
                        .on_move_size_start(moved_hwnd, &self.cfg, self.is_muted())
                    && !self.control_hwnd.0.is_null()
                {
                    unsafe {
                        let _ = SetTimer(
                            Some(self.control_hwnd),
                            TIMER_SNAP_DRAG_POLL,
                            SNAP_DRAG_POLL_INTERVAL_MS,
                            None,
                        );
                    }
                }
            }
            ALT_DRAG_EVT_BEGIN_RESIZE => {
                let trace = next_trace_id("drag");
                let _ = self.alt_drag.begin(true, x, y, &self.cfg, &trace);
            }
            ALT_DRAG_EVT_MOVE_TICK => {
                self.alt_drag.update(x, y);
            }
            ALT_DRAG_EVT_END => {
                if let Some(moved_hwnd) = self.alt_drag.end()
                    && self.snap_zones.is_dragging()
                {
                    if !self.control_hwnd.0.is_null() {
                        unsafe {
                            let _ = KillTimer(Some(self.control_hwnd), TIMER_SNAP_DRAG_POLL);
                        }
                    }
                    let trace = next_trace_id("snap");
                    let _ = self
                        .snap_zones
                        .on_move_size_end(moved_hwnd, &self.cfg, &trace);
                    if self.snap_zones.take_pending_layout_sync() {
                        let cfg_dir = self.resolved_config_dir();
                        notify_host_hub_sync(&self.cfg, &cfg_dir, true, false, &trace);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn handle_wm_internal_opacity_wheel(&mut self, delta: i16) {
        let trace = next_trace_id("opac");
        let _ = self.opacity.adjust_under_cursor(delta, &self.cfg, &trace);
    }

    pub fn handle_wm_internal_snap_cycle_layout(&mut self, step: i32) {
        let trace = next_trace_id("snap");
        if self
            .snap_zones
            .cycle_layout_during_drag(step, &mut self.cfg, &trace)
            .is_some()
        {
            self.snap_zones
                .on_drag_tick(&self.cfg, self.shared_gfx.as_ref(), self.is_muted());
        }
    }

    pub fn handle_wm_internal_workspace_progress(&mut self) {
        let trace = next_trace_id("ws");
        let cfg_dir = self.resolved_config_dir();
        for ev in drain_workspace_runtime_events() {
            match ev {
                WorkspaceRuntimeEvent::BindSnapLayout {
                    monitor_id,
                    desktop_id,
                    layout_id,
                } => {
                    self.cfg
                        .snap_zones
                        .bind_monitor_layout(&monitor_id, &desktop_id, &layout_id);
                    notify_host_hub_sync(&self.cfg, &cfg_dir, true, false, &trace);
                }
                WorkspaceRuntimeEvent::MinimizeWindowToTray { hwnd_raw } => {
                    let target = HWND(hwnd_raw as *mut c_void);
                    let _ = self
                        .multi_monitor
                        .minimize_hwnd_to_tray(target, &self.cfg, &trace);
                }
                WorkspaceRuntimeEvent::ApplySceneWindowState {
                    hwnd_raw,
                    always_on_top,
                    opacity_percent,
                } => {
                    let target = HWND(hwnd_raw as *mut c_void);
                    if always_on_top {
                        let _ = self.always_on_top.ensure_pinned_hwnd(
                            target,
                            &self.cfg,
                            &mut self.shared_gfx,
                            &trace,
                        );
                        self.reconcile_win_events();
                    }
                    if opacity_percent < 100 {
                        let _ = self.opacity.set_window_percent(
                            target,
                            opacity_percent,
                            &self.cfg,
                            &trace,
                        );
                    }
                }
                WorkspaceRuntimeEvent::Progress {
                    workspace_name,
                    placed,
                    total,
                    collapsed_screens,
                    finished,
                } => {
                    self.workspace_progress.show_progress(
                        &workspace_name,
                        placed,
                        total,
                        collapsed_screens,
                        finished,
                        &self.cfg,
                        self.shared_gfx.as_ref(),
                    );
                    if finished && !self.control_hwnd.0.is_null() {
                        unsafe {
                            let _ = SetTimer(
                                Some(self.control_hwnd),
                                TIMER_WORKSPACE_PROGRESS_HIDE,
                                1600,
                                None,
                            );
                        }
                    }
                }
            }
        }
    }

    pub fn handle_wm_internal_editor_event(&mut self, wp: usize, lp: isize) {
        let trace = next_trace_id("edit");
        let cfg_dir = self.resolved_config_dir();
        match self.layout_editor.handle_event(
            wp,
            lp,
            &mut self.cfg,
            &cfg_dir,
            self.shared_gfx.as_ref(),
            &trace,
        ) {
            EditorCloseOutcome::StillOpen => {}
            EditorCloseOutcome::Closed { return_to_hub, .. } => {
                if return_to_hub && self.layout_hub.is_open() {
                    self.layout_hub
                        .resume_from_editor(&self.cfg, self.shared_gfx.as_ref());
                } else {
                    self.on_panel_closed_refresh_and_trim();
                }
            }
        }
    }

    fn handle_timer(&mut self, timer_id: usize) {
        match timer_id {
            TIMER_SNAP_DRAG_POLL => {
                if self.snap_zones.is_dragging() {
                    self.snap_zones
                        .on_drag_tick(&self.cfg, self.shared_gfx.as_ref(), self.is_muted());
                } else if !self.control_hwnd.0.is_null() {
                    unsafe {
                        let _ = KillTimer(Some(self.control_hwnd), TIMER_SNAP_DRAG_POLL);
                    }
                }
            }
            TIMER_QS_REVEAL => {
                if !self.control_hwnd.0.is_null() {
                    unsafe {
                        let _ = KillTimer(Some(self.control_hwnd), TIMER_QS_REVEAL);
                    }
                }
                let trace = next_trace_id("qs");
                let _ = self.quick_switch.reveal_pending_card(&self.cfg, &trace);
                self.push_live_state_to_p1(!self.quick_switch.is_open());
            }
            TIMER_ZONES_PREVIEW_HIDE => {
                if !self.control_hwnd.0.is_null() {
                    unsafe {
                        let _ = KillTimer(Some(self.control_hwnd), TIMER_ZONES_PREVIEW_HIDE);
                    }
                }
                self.snap_zones.hide_preview_overlay();
            }
            TIMER_BORDER_PREVIEW_HIDE => {
                if !self.control_hwnd.0.is_null() {
                    unsafe {
                        let _ = KillTimer(Some(self.control_hwnd), TIMER_BORDER_PREVIEW_HIDE);
                    }
                }
                let muted = self.is_muted();
                let overlay_open = self.any_modal_overlay_open();
                let _ = self.focus_border.refresh(
                    &self.cfg,
                    &mut self.shared_gfx,
                    muted,
                    overlay_open,
                );
            }
            TIMER_WORKSPACE_PROGRESS_HIDE => {
                if !self.control_hwnd.0.is_null() {
                    unsafe {
                        let _ = KillTimer(Some(self.control_hwnd), TIMER_WORKSPACE_PROGRESS_HIDE);
                    }
                }
                self.workspace_progress.hide_and_destroy();
                self.on_panel_closed_refresh_and_trim();
            }
            TIMER_SLINT_IDLE_PURGE => {
                if !self.control_hwnd.0.is_null() {
                    unsafe {
                        let _ = KillTimer(Some(self.control_hwnd), TIMER_SLINT_IDLE_PURGE);
                    }
                }
                if self.all_native_panels_closed() {
                    ui_native::purge_idle_windows();
                    if !cfg!(test)
                        && !self.cfg.features.focus_border
                        && self.always_on_top.pinned_count() == 0
                        && !self.snap_zones.is_dragging()
                    {
                        release_wm_shared_graphics_cold_path();
                        let _ = trim_working_set_guarded(false, false);
                    }
                }
            }
            _ => {}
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
        let muted = self.is_muted();

        // 2. 驱动 `ui_native` 5 窗回传事件队列
        self.drain_and_handle_ui_events();

        // 3. 步进焦点边框、置顶脉冲、快切与吸附动画
        if self.quick_switch.is_open() {
            let watchdog_action = self.quick_switch.tick_alt_release_watchdog();
            self.handle_quick_switch_delegated(watchdog_action, "p3_wk_watchdog");
            let _ = self
                .quick_switch
                .tick_animation(&self.cfg, self.shared_gfx.as_ref());
        }
        if self.snap_zones.has_active_animation() {
            let _ = self
                .snap_zones
                .tick_animation(&self.cfg, self.shared_gfx.as_ref());
        }
        if self.always_on_top.has_active_animation() {
            let _ = self
                .always_on_top
                .tick_animation(&self.cfg, &mut self.shared_gfx, true);
        }
        let overlay_open = self.any_modal_overlay_open();
        if self.focus_border.has_active_animation() {
            let _ = self.focus_border.tick_animation(
                &self.cfg,
                &mut self.shared_gfx,
                muted,
                overlay_open,
            );
        }
        // 始终调用 focus_border.refresh（开关关闭时内部负责隐框释放），并避让全部 4 类模态浮窗
        let _ = self.focus_border.refresh(
            &self.cfg,
            &mut self.shared_gfx,
            muted,
            overlay_open,
        );

        // 4. 变更时回传轻量运行态快照至 P1（驱动 P1 QuickSwitch/SnapZones 低级钩子仲裁位与真实置顶/托盘计数）
        self.push_live_state_to_p1(false);
    }

    fn snapshot_live_state(&self) -> ReportedLiveState {
        let non_empty_layouts = self
            .cfg
            .snap_zones
            .layouts
            .iter()
            .filter(|l| l.layout_type != ZoneLayoutType::None)
            .count();
        ReportedLiveState {
            qs_open: self.quick_switch.is_open() || QUICK_SWITCH_IS_OPEN.load(Ordering::Acquire),
            qs_search_locked: QUICK_SWITCH_SEARCH_LOCKED.load(Ordering::Acquire),
            qs_has_query: QUICK_SWITCH_HAS_QUERY.load(Ordering::Acquire),
            snap_overlay_visible: HOOK_SNAP_OVERLAY_VISIBLE.load(Ordering::Acquire),
            snap_dragging: self.snap_zones.is_dragging(),
            has_multiple_snap_layouts: non_empty_layouts > 1,
            pinned_count: self.always_on_top.pinned_count(),
            tray_minimized_count: self.multi_monitor.list_tray_windows().len(),
        }
    }

    /// 将 P3 权威运行态快照回传给 P1；`force == true` 时绕过增量去重，确保 P1 乐观置位在同 tick 速切或失步时 100% 对账自愈。
    fn push_live_state_to_p1(&mut self, force: bool) {
        let cur_state = self.snapshot_live_state();
        if force || cur_state != self.last_reported_live_state {
            self.last_reported_live_state = cur_state;
            let ev = serde_json::json!({
                "qsOpen": cur_state.qs_open,
                "qsSearchLocked": cur_state.qs_search_locked,
                "qsHasQuery": cur_state.qs_has_query,
                "snapOverlayVisible": cur_state.snap_overlay_visible,
                "snapDragging": cur_state.snap_dragging,
                "hasMultipleSnapLayouts": cur_state.has_multiple_snap_layouts,
                "pinnedCount": cur_state.pinned_count,
                "trayMinimizedCount": cur_state.tray_minimized_count,
            });
            let _ = t3k_window_manager::pal::emit_host_event("runtimeState", &ev.to_string());
        }
    }

    pub fn shutdown(&mut self) {
        if !self.active {
            return;
        }
        self.active = false;
        self.unhook_all_win_events();
        let _ = self.alt_drag.end();
        self.quick_switch.destroy();
        self.focus_border.destroy();
        let _ = self.always_on_top.unpin_all_managed("shutdown");
        self.opacity.restore_all();
        self.snap_zones.cancel_and_cleanup();
        self.layout_hub.close("shutdown");
        self.layout_editor.close_discard("shutdown");
        self.workspace_hub.close_and_release(false, "shutdown");
        self.workspace_progress.hide_and_destroy();
        let _ = self.multi_monitor.restore_all_tray("shutdown");
        ui_native::set_control_hwnd(HWND::default());
        if !self.control_hwnd.0.is_null() {
            let h = self.control_hwnd;
            self.control_hwnd = HWND::default();
            unsafe {
                let _ = KillTimer(Some(h), TIMER_SNAP_DRAG_POLL);
                let _ = KillTimer(Some(h), TIMER_QS_REVEAL);
                let _ = KillTimer(Some(h), TIMER_ZONES_PREVIEW_HIDE);
                let _ = KillTimer(Some(h), TIMER_BORDER_PREVIEW_HIDE);
                let _ = KillTimer(Some(h), TIMER_WORKSPACE_PROGRESS_HIDE);
                let _ = KillTimer(Some(h), TIMER_SLINT_IDLE_PURGE);
                let _ = DestroyWindow(h);
            }
        }
        ui_native::shutdown_slint_runtime();
        release_wm_shared_graphics_cold_path();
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

}
