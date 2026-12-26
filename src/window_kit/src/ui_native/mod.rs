// ─────────────────────────────────────────────────────────────────────────────
// ui_native/mod.rs — Tools3000 WindowKit 纯原生 Win32 + Direct2D/DirectWrite + IMM32 运行时
//
// 架构准则:
//   1. 100% 零 Slint / 零 winit / 零外部 GUI 框架：纯 Win32 + Direct2D/DirectWrite + IMM32，
//      支持 RenderTier::SoftwareWarp 与 D2DERR_RECREATE_TARGET 自动无损降级；
//   2. 惰性按需启动：独立 Win32 UI 线程（Tools3000-NativeUI）与 SharedGraphics 仅在首次呼出
//      5 个窗口之一时创建，平时 0 线程 0 显存 0 额外内存；闲置 25s purge_idle_windows() 彻底
//      DestroyWindow + 释放 HwndRenderSurface/图标位图/SharedGraphics + trim_working_set_cold_path()；
//   3. 100% 保持原 ui_slint 全部公开数据契约、39 个事件变体、20 个控制函数签名与语义等价；
//   4. 全部 WndProc 与命令分发顶层套 catch_unwind 防崩溃连坐，守护独立常驻进程稳定运行。
// ─────────────────────────────────────────────────────────────────────────────

#![allow(clippy::too_many_arguments)]

pub mod chrome;
mod layout_hub_paint;
pub mod layout_hub_win;
mod quick_switch_paint;
pub mod quick_switch_win;
pub mod text_input;
pub mod theme;
pub mod widgets;
mod workspace_hub_paint;
pub mod workspace_hub_win;
pub mod workspace_overlays;

use crate::core::constants::WM_WK_INTERNAL_SLINT_EVENT;
use crate::core::geometry::RectI;
use crate::core::i18n::WindowKitLanguage;
use crate::core::win_utils::{to_wide, trim_working_set_cold_path};
use crate::render::d2d::SharedGraphics;
use crate::render::svg_path::IconCache;
use crate::ui_native::chrome::{ensure_window_class_registered, release_cached_cursors};
use crate::ui_native::layout_hub_win::{LayoutHubNativeWindow, HUB_SLOT};
use crate::ui_native::quick_switch_win::{QuickSwitchNativeWindow, QS_SLOT};
use crate::ui_native::workspace_hub_win::{WorkspaceHubNativeWindow, WS_HUB_SLOT};
use crate::ui_native::workspace_overlays::{
    WorkspaceCaptureNativeWindow, WorkspaceProgressNativeWindow, WS_CAP_SLOT, WS_PROG_SLOT,
};
use crate::{wk_info, wk_warn};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{mpsc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetMessageW, IsIconic, PostMessageW, PostQuitMessage, SetWindowPos, TranslateMessage,
    HWND_MESSAGE, HWND_NOTOPMOST, MSG, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP,
};

const UI_DISPATCHER_CLASS: &str = "Tools3000_WindowKit_UiDispatcher";
const WM_UI_DISPATCH: u32 = WM_APP + 310;
const WM_UI_SHUTDOWN: u32 = WM_APP + 311;

// ─────────────────────────────────────────────────────────────────────────────
// 1. 跨线程公开数据契约（与原 ui_slint 100% 字节级同名同构）
// ─────────────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct SlintThemeSpec {
    pub dark: bool,
    pub accent_hex: String,
    pub lang: WindowKitLanguage,
    pub ui_scale: f32,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct QuickSwitchRowData {
    pub index: i32,
    pub title: String,
    pub app_name: String,
    pub icon_rgba: Option<(u32, u32, Vec<u8>)>,
    pub number_label: String,
    pub is_minimized: bool,
    pub is_pinned: bool,
    pub is_tray: bool,
    pub state_badge: String,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct QuickSwitchViewState {
    pub session_gen: u64,
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub items: Vec<QuickSwitchRowData>,
    pub items_changed: bool,
    pub selected_index: i32,
    pub selected_title: String,
    pub selected_app_name: String,
    pub selected_icon_rgba: Option<(u32, u32, Vec<u8>)>,
    pub selected_is_pinned: bool,
    pub filter_text: String,
    pub search_visible: bool,
    pub search_locked: bool,
    pub show_numbers: bool,
    pub show_app_names: bool,
    pub compact_list: bool,
    pub same_app_mode: bool,
    pub scope_title: String,
    pub list_width_ratio: f32,
    pub show_live_preview: bool,
    pub preview_in_desktop_position: bool,
    pub preview_target_hwnd: isize,
    pub preview_target_minimized: bool,
    pub preview_target_norm_rect: Option<(f32, f32, f32, f32)>,
    pub reposition_window: bool,
}

#[derive(Debug, Clone)]
pub struct LayoutThumbData {
    pub rx: f32,
    pub ry: f32,
    pub rw: f32,
    pub rh: f32,
    pub layer: i32,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct LayoutMonitorData {
    pub index: i32,
    pub badge_num: String,
    pub resolution: String,
    pub scale_text: String,
    pub friendly_name: String,
    pub selected: bool,
}

#[derive(Debug, Clone)]
pub struct LayoutDesktopData {
    pub id: String,
    pub label: String,
    pub active: bool,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct LayoutCardData {
    pub id: String,
    pub name: String,
    pub is_builtin: bool,
    pub is_no_layout: bool,
    pub is_layered: bool,
    pub is_active: bool,
    pub hotkey_badge: String,
    pub thumbs: Vec<LayoutThumbData>,
}

#[derive(Debug, Clone)]
pub struct LayoutHubViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub reposition_window: bool,
    pub monitors: Vec<LayoutMonitorData>,
    pub desktops: Vec<LayoutDesktopData>,
    pub template_layouts: Vec<LayoutCardData>,
    pub custom_layouts: Vec<LayoutCardData>,
    pub modal_mode: i32,
    pub modal_title: String,
    pub draft_layout_id: String,
    pub draft_name: String,
    pub draft_zone_count: i32,
    pub draft_show_spacing: bool,
    pub draft_spacing: i32,
    pub draft_highlight_distance: i32,
    pub draft_hotkey_index: i32,
    pub draft_default_horizontal: bool,
    pub draft_default_vertical: bool,
    pub draft_create_canvas: bool,
    pub draft_is_layered: bool,
    pub draft_thumbs: Vec<LayoutThumbData>,
}

#[derive(Debug, Clone)]
pub struct WorkspaceCaptureViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub detected_windows: usize,
    pub busy: bool,
}

#[derive(Debug, Clone)]
pub struct WorkspaceProgressViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub workspace_name: String,
    pub status_text: String,
    pub progress: f32,
}

#[derive(Debug, Clone)]
pub struct WorkspaceHubTabData {
    pub id: String,
    pub label: String,
    pub count: i32,
    pub selected: bool,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct WorkspaceHubRowData {
    pub index: i32,
    pub workspace_id: String,
    pub workspace_name: String,
    pub app_index: i32,
    pub title: String,
    pub subtitle: String,
    pub kind_badge: String,
    pub number_label: String,
    pub icon_rgba: Option<(u32, u32, Vec<u8>)>,
    pub is_folder: bool,
    pub has_directory: bool,
    pub is_running: bool,
}

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct WorkspaceHubViewState {
    pub theme: SlintThemeSpec,
    pub window_rect: RectI,
    pub has_any_workspaces: bool,
    pub tabs: Vec<WorkspaceHubTabData>,
    pub items: Vec<WorkspaceHubRowData>,
    pub items_changed: bool,
    pub selected_index: i32,
    pub active_workspace_id: String,
    pub active_workspace_name: String,
    pub active_workspace_count: i32,
    pub filter_text: String,
    pub is_dialog_context: bool,
    pub dialog_banner_text: String,
    pub pinned: bool,
    pub maximized: bool,
    pub status_toast: String,
    pub reposition_window: bool,
}

#[derive(Debug, Clone)]
pub enum SlintUiEvent {
    // QuickSwitch 事件
    QsSelectRow(i32),
    QsActivateRow(i32),
    QsCloseRow(i32),
    QsFilterChanged(String),
    QsClearFilter,
    QsSearchEngaged,
    QsAction(String),
    QsKeyCommand {
        key: String,
        shift: bool,
    },
    QsDismissed,
    QsBoundsChanged {
        rect: RectI,
        list_width_ratio: f32,
    },

    // LayoutHub 事件
    HubSelectMonitor(i32),
    HubSelectDesktop(String),
    HubSelectLayout(String),
    HubOpenTemplateEditor(String),
    HubCustomMenuAction {
        action: String,
        layout_id: String,
    },
    HubOpenCreateModal,
    HubDraftPreviewChanged {
        zone_count: i32,
        show_spacing: bool,
        spacing: i32,
        highlight_distance: i32,
    },
    HubModalSave {
        name: String,
        zone_count: i32,
        show_spacing: bool,
        spacing: i32,
        highlight_distance: i32,
        hotkey_index: i32,
        default_horizontal: bool,
        default_vertical: bool,
    },
    HubModalCancel,
    HubModalDuplicate,
    HubModalDelete,
    HubModalOpenFullscreenZones,
    HubCreateConfirm {
        name: String,
        is_canvas: bool,
    },
    HubClosed,

    // WorkspaceCapture 事件
    CaptureConfirm,
    CaptureCancel,

    // WorkspaceHub 事件
    WsHubSelectTab(String),
    WsHubSelectRow(i32),
    WsHubActivateRow {
        index: i32,
        mode: String,
    },
    WsHubLaunchWorkspace(String),
    WsHubFilterChanged(String),
    WsHubClearFilter,
    WsHubKeyCommand {
        key: String,
        alt: bool,
        ctrl: bool,
        shift: bool,
    },
    WsHubRequestCapture,
    WsHubRequestManage,
    WsHubTogglePin,
    WsHubBoundsChanged {
        rect: RectI,
        scale: f32,
        maximized: bool,
    },
    WsHubFocusLost,
    WsHubDismissed,
}

// ─────────────────────────────────────────────────────────────────────────────
// 2. 全局会话代次守卫、跨线程消息通道与惰性专用 Win32 UI 线程
// ─────────────────────────────────────────────────────────────────────────────

static CONTROL_HWND: AtomicIsize = AtomicIsize::new(0);
static DISPATCHER_HWND: AtomicIsize = AtomicIsize::new(0);
static UI_STARTED: AtomicBool = AtomicBool::new(false);
static UI_SHUTTING_DOWN: AtomicBool = AtomicBool::new(false);

static QS_SESSION_SEQ: AtomicU64 = AtomicU64::new(0);
static QS_ACTIVE_SESSION_GEN: AtomicU64 = AtomicU64::new(0);
pub(crate) static QS_NO_ACTIVATE_MODE: AtomicBool = AtomicBool::new(false);
pub(crate) static QS_NO_ACTIVATE_HWND: AtomicIsize = AtomicIsize::new(0);

#[inline]
pub(crate) fn should_use_no_activate_for_quick_switch(search_locked: bool) -> bool {
    !search_locked
}

pub fn begin_quick_switch_session() -> u64 {
    let generation = QS_SESSION_SEQ
        .fetch_add(1, Ordering::AcqRel)
        .wrapping_add(1)
        .max(1);
    QS_ACTIVE_SESSION_GEN.store(generation, Ordering::Release);
    generation
}

pub fn invalidate_quick_switch_session(expected_gen: u64) {
    if expected_gen != 0 {
        let _ = QS_ACTIVE_SESSION_GEN.compare_exchange(
            expected_gen,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

#[inline]
pub(crate) fn is_quick_switch_session_active(active_gen: u64, task_gen: u64) -> bool {
    task_gen != 0 && active_gen == task_gen
}

#[inline]
pub(crate) fn should_hide_quick_switch_for_gen(active_gen: u64, closing_gen: u64) -> bool {
    active_gen == 0 || active_gen == closing_gen
}

enum UiCommand {
    ShowQuickSwitch(QuickSwitchViewState),
    FocusQuickSwitchSearch(u64),
    HideQuickSwitchAndActivate {
        target_hwnd_raw: isize,
        closing_gen: u64,
    },
    ShowLayoutHub(LayoutHubViewState),
    HideLayoutHub,
    RaiseLayoutHubAbovePreview,
    ShowWorkspaceCapture(WorkspaceCaptureViewState),
    HideWorkspaceCapture,
    ShowWorkspaceProgress(WorkspaceProgressViewState),
    HideWorkspaceProgress,
    ShowWorkspaceHub(WorkspaceHubViewState),
    KeepWorkspaceHubOnTop(bool),
    HideWorkspaceHubAndRestore(isize),
    PurgeIdleWindows,
}

fn event_queue() -> &'static Mutex<VecDeque<SlintUiEvent>> {
    static Q: OnceLock<Mutex<VecDeque<SlintUiEvent>>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn command_queue() -> &'static Mutex<VecDeque<UiCommand>> {
    static Q: OnceLock<Mutex<VecDeque<UiCommand>>> = OnceLock::new();
    Q.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn runtime_thread() -> &'static Mutex<Option<JoinHandle<()>>> {
    static H: OnceLock<Mutex<Option<JoinHandle<()>>>> = OnceLock::new();
    H.get_or_init(|| Mutex::new(None))
}

pub fn set_control_hwnd(hwnd: HWND) {
    CONTROL_HWND.store(hwnd.0 as isize, Ordering::Release);
}

pub(crate) fn push_ui_event(evt: SlintUiEvent) {
    if let Ok(mut q) = event_queue().lock() {
        q.push_back(evt);
    }
    let raw = CONTROL_HWND.load(Ordering::Acquire);
    if raw != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(raw as *mut c_void)),
                WM_WK_INTERNAL_SLINT_EVENT,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

pub fn drain_slint_events() -> Vec<SlintUiEvent> {
    if let Ok(mut q) = event_queue().lock() {
        q.drain(..).collect()
    } else {
        Vec::new()
    }
}

thread_local! {
    static UI_SHARED_GFX: RefCell<Option<SharedGraphics>> = const { RefCell::new(None) };
    static UI_ICON_CACHE: RefCell<IconCache> = RefCell::new(IconCache::new());
}

/// 供 5 个原生窗口在 UI 线程绘制/测宽时惰性获取 SharedGraphics 与 IconCache
pub(crate) fn with_shared_gfx<F>(f: F)
where
    F: FnOnce(&SharedGraphics, &IconCache),
{
    UI_SHARED_GFX.with(|gfx_cell| {
        let mut gfx_opt = gfx_cell.borrow_mut();
        if let Some(gfx) = SharedGraphics::ensure(&mut gfx_opt) {
            UI_ICON_CACHE.with(|ic_cell| {
                let icons = ic_cell.borrow();
                f(gfx, &icons);
            });
        }
    });
}

fn ensure_ui_thread() -> bool {
    if UI_SHUTTING_DOWN.load(Ordering::Acquire) {
        return false;
    }
    if UI_STARTED.load(Ordering::Acquire) {
        return true;
    }

    let mut guard = match runtime_thread().lock() {
        Ok(g) => g,
        Err(_) => return false,
    };
    if UI_STARTED.load(Ordering::Acquire) {
        return true;
    }

    let (tx, rx) = mpsc::sync_channel::<isize>(1);
    let handle = match thread::Builder::new()
        .name("Tools3000-NativeUI".to_string())
        .spawn(move || {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            }
            let dispatcher_raw = match create_dispatcher_hwnd() {
                Ok(h) => h.0 as isize,
                Err(e) => {
                    wk_warn!("nativeUi", "ui_native", "create dispatcher failed: {}", e);
                    let _ = tx.send(0);
                    unsafe {
                        CoUninitialize();
                    }
                    return;
                }
            };
            DISPATCHER_HWND.store(dispatcher_raw, Ordering::Release);
            wk_info!(
                "nativeUi",
                "ui_native",
                "pure native Win32/D2D UI thread ready hwnd=0x{:x}",
                dispatcher_raw
            );
            let _ = tx.send(dispatcher_raw);

            let mut msg = MSG::default();
            unsafe {
                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&msg);
                    let _ = DispatchMessageW(&msg);
                }
            }

            cleanup_all_windows_and_graphics();
            let disp = DISPATCHER_HWND.swap(0, Ordering::AcqRel);
            if disp != 0 {
                unsafe {
                    let _ = DestroyWindow(HWND(disp as *mut c_void));
                }
            }
            unsafe {
                CoUninitialize();
            }
        }) {
        Ok(h) => h,
        Err(_) => return false,
    };

    match rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(raw) if raw != 0 => {
            *guard = Some(handle);
            UI_STARTED.store(true, Ordering::Release);
            true
        }
        _ => {
            let _ = handle.join();
            false
        }
    }
}

fn post_ui_command(cmd: UiCommand) -> bool {
    if !ensure_ui_thread() {
        return false;
    }
    if let Ok(mut q) = command_queue().lock() {
        q.push_back(cmd);
    }
    let disp = DISPATCHER_HWND.load(Ordering::Acquire);
    if disp == 0 {
        return false;
    }
    unsafe {
        PostMessageW(
            Some(HWND(disp as *mut c_void)),
            WM_UI_DISPATCH,
            WPARAM(0),
            LPARAM(0),
        )
        .is_ok()
    }
}

fn create_dispatcher_hwnd() -> Result<HWND, String> {
    ensure_window_class_registered(UI_DISPATCHER_CLASS, Some(dispatcher_wnd_proc))?;
    let cls_w = to_wide(UI_DISPATCHER_CLASS);
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(cls_w.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(hinst.into()),
            None,
        )
        .map_err(|e| format!("CreateWindowExW(dispatcher) failed: {e}"))?;
        if hwnd.0.is_null() {
            return Err("dispatcher HWND is null".to_string());
        }
        Ok(hwnd)
    }
}

unsafe extern "system" fn dispatcher_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let res = catch_unwind(AssertUnwindSafe(|| match msg {
        WM_UI_DISPATCH => {
            drain_and_execute_commands();
            LRESULT(0)
        }
        WM_UI_SHUTDOWN => {
            cleanup_all_windows_and_graphics();
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }));
    res.unwrap_or_else(|_| unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) })
}

fn drain_and_execute_commands() {
    let cmds: Vec<UiCommand> = match command_queue().lock() {
        Ok(mut q) => q.drain(..).collect(),
        Err(_) => return,
    };
    for cmd in cmds {
        let _ = catch_unwind(AssertUnwindSafe(|| execute_ui_command(cmd)));
    }
}

fn execute_ui_command(cmd: UiCommand) {
    match cmd {
        UiCommand::ShowQuickSwitch(state) => {
            if !is_quick_switch_session_active(
                QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
                state.session_gen,
            ) {
                return;
            }
            QS_SLOT.with(|c| {
                let mut slot = c.borrow_mut();
                if let Err(e) = QuickSwitchNativeWindow::show_or_update(&mut slot, state) {
                    wk_warn!("nativeUi", "ui_native", "QuickSwitch show failed: {}", e);
                }
            });
        }
        UiCommand::FocusQuickSwitchSearch(expected_gen) => {
            if !is_quick_switch_session_active(
                QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
                expected_gen,
            ) {
                return;
            }
            QS_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.upgrade_to_focused_search();
                }
            });
        }
        UiCommand::HideQuickSwitchAndActivate {
            target_hwnd_raw,
            closing_gen,
        } => {
            let active_now = QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire);
            let should_hide = should_hide_quick_switch_for_gen(active_now, closing_gen);
            let target = if target_hwnd_raw != 0 {
                Some(HWND(target_hwnd_raw as *mut c_void))
            } else {
                None
            };
            let was_no_activate = QS_NO_ACTIVATE_MODE.swap(false, Ordering::AcqRel);

            if was_no_activate {
                // Alt+Tab 零抢焦态：面板从未占有前台，先瞬隐再激活目标窗口（0 焦点回弹）
                if should_hide {
                    QS_SLOT.with(|c| {
                        if let Some(win) = c.borrow_mut().as_mut() {
                            win.hide_and_clear_buffers();
                        }
                    });
                }
                if let Some(tgt) = target {
                    let ok = crate::core::win_utils::activate_window_or_popup(tgt);
                    if !ok {
                        log_qs_activation_fallback("no-activate", target_hwnd_raw, tgt, ok);
                    }
                }
                return;
            }

            // 交互聚焦态：同线程原子化「退 TOPMOST -> 激活目标 -> 隐藏 -> UWP 防回弹二次复核」
            if should_hide && target.is_some() {
                let qs_hwnd = QS_SLOT.with(|c| c.borrow().as_ref().map(|w| w.hwnd()));
                if let Some(h) = qs_hwnd {
                    if !h.0.is_null() {
                        unsafe {
                            let _ = SetWindowPos(
                                h,
                                Some(HWND_NOTOPMOST),
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
            }

            if let Some(tgt) = target {
                let _ = crate::core::win_utils::activate_window_or_popup(tgt);
            }

            if should_hide {
                QS_SLOT.with(|c| {
                    if let Some(win) = c.borrow_mut().as_mut() {
                        win.hide_and_clear_buffers();
                    }
                });
            }

            if let Some(tgt) = target {
                let core_hwnd = crate::core::win_utils::find_uwp_core_window(tgt).map(|(h, _, _)| h);
                if !crate::core::win_utils::is_window_effectively_foreground(tgt, core_hwnd) {
                    let ok = crate::core::win_utils::activate_window_or_popup(tgt);
                    log_qs_activation_fallback("post-hide-bounce", target_hwnd_raw, tgt, ok);
                }
            }
        }
        UiCommand::ShowLayoutHub(state) => {
            HUB_SLOT.with(|c| {
                let mut slot = c.borrow_mut();
                if let Err(e) = LayoutHubNativeWindow::show_or_update(&mut slot, state) {
                    wk_warn!("nativeUi", "ui_native", "LayoutHub show failed: {}", e);
                }
            });
        }
        UiCommand::HideLayoutHub => {
            HUB_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.hide();
                }
            });
        }
        UiCommand::RaiseLayoutHubAbovePreview => {
            HUB_SLOT.with(|c| {
                if let Some(win) = c.borrow().as_ref() {
                    win.raise_above_preview();
                }
            });
        }
        UiCommand::ShowWorkspaceCapture(state) => {
            with_shared_gfx(|gfx, _| {
                WS_CAP_SLOT.with(|c| {
                    let mut slot = c.borrow_mut();
                    if let Err(e) = WorkspaceCaptureNativeWindow::show_or_update(&mut slot, state, gfx) {
                        wk_warn!("nativeUi", "ui_native", "WorkspaceCapture show failed: {}", e);
                    }
                });
            });
        }
        UiCommand::HideWorkspaceCapture => {
            WS_CAP_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.hide();
                }
            });
        }
        UiCommand::ShowWorkspaceProgress(state) => {
            with_shared_gfx(|gfx, _| {
                WS_PROG_SLOT.with(|c| {
                    let mut slot = c.borrow_mut();
                    if let Err(e) = WorkspaceProgressNativeWindow::show_or_update(&mut slot, state, gfx) {
                        wk_warn!("nativeUi", "ui_native", "WorkspaceProgress show failed: {}", e);
                    }
                });
            });
        }
        UiCommand::HideWorkspaceProgress => {
            WS_PROG_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.hide();
                }
            });
        }
        UiCommand::ShowWorkspaceHub(state) => {
            WS_HUB_SLOT.with(|c| {
                let mut slot = c.borrow_mut();
                if let Err(e) = WorkspaceHubNativeWindow::show_or_update(&mut slot, state) {
                    wk_warn!("nativeUi", "ui_native", "WorkspaceHub show failed: {}", e);
                }
            });
        }
        UiCommand::KeepWorkspaceHubOnTop(reclaim_focus) => {
            WS_HUB_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.keep_on_top(reclaim_focus);
                }
            });
        }
        UiCommand::HideWorkspaceHubAndRestore(restore_hwnd_raw) => {
            let target = if restore_hwnd_raw != 0 {
                Some(HWND(restore_hwnd_raw as *mut c_void))
            } else {
                None
            };
            if target.is_some() {
                let hub_hwnd = WS_HUB_SLOT.with(|c| c.borrow().as_ref().map(|w| w.hwnd()));
                if let Some(h) = hub_hwnd {
                    if !h.0.is_null() {
                        unsafe {
                            let _ = SetWindowPos(
                                h,
                                Some(HWND_NOTOPMOST),
                                0,
                                0,
                                0,
                                0,
                                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
            }
            if let Some(tgt) = target {
                let _ = crate::core::win_utils::activate_window_or_popup(tgt);
            }
            WS_HUB_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.hide_and_clear();
                }
            });
        }
        UiCommand::PurgeIdleWindows => {
            purge_idle_windows_on_ui_thread();
        }
    }
}

fn log_qs_activation_fallback(stage: &str, target_hwnd_raw: isize, tgt: HWND, ok: bool) {
    let actual_fg = unsafe { GetForegroundWindow() };
    let fg_cls = if !actual_fg.0.is_null() {
        crate::core::win_utils::get_window_class_name(actual_fg)
    } else {
        String::from("NULL")
    };
    let (fg_pid, fg_proc, _) = if !actual_fg.0.is_null() {
        crate::core::win_utils::get_window_process_info(actual_fg)
    } else {
        (0, String::from("none"), String::new())
    };
    let tgt_iconic = unsafe { IsIconic(tgt).as_bool() };
    wk_info!(
        "nativeUi",
        "ui_native",
        "QuickSwitch {} activation hwnd=0x{:x} ok={} actual_fg=0x{:x} cls={} proc={}({}) tgt_iconic={}",
        stage,
        target_hwnd_raw,
        ok,
        actual_fg.0 as isize,
        fg_cls,
        fg_proc,
        fg_pid,
        tgt_iconic
    );
}

fn purge_idle_windows_on_ui_thread() {
    let mut purged = 0usize;
    let mut any_alive = false;

    QS_SLOT.with(|c| {
        let mut opt = c.borrow_mut();
        if let Some(win) = opt.as_mut() {
            if !win.is_visible() {
                win.destroy();
                *opt = None;
                purged += 1;
            } else {
                any_alive = true;
            }
        }
    });
    HUB_SLOT.with(|c| {
        let mut opt = c.borrow_mut();
        if let Some(win) = opt.as_mut() {
            if !win.is_visible() {
                win.destroy();
                *opt = None;
                purged += 1;
            } else {
                any_alive = true;
            }
        }
    });
    WS_CAP_SLOT.with(|c| {
        let mut opt = c.borrow_mut();
        if let Some(win) = opt.as_mut() {
            if !win.is_visible() {
                win.destroy();
                *opt = None;
                purged += 1;
            } else {
                any_alive = true;
            }
        }
    });
    WS_PROG_SLOT.with(|c| {
        let mut opt = c.borrow_mut();
        if let Some(win) = opt.as_mut() {
            if !win.is_visible() {
                win.destroy();
                *opt = None;
                purged += 1;
            } else {
                any_alive = true;
            }
        }
    });
    WS_HUB_SLOT.with(|c| {
        let mut opt = c.borrow_mut();
        if let Some(win) = opt.as_mut() {
            if !win.is_visible() {
                win.destroy();
                *opt = None;
                purged += 1;
            } else {
                any_alive = true;
            }
        }
    });

    // 若全部 5 窗均已销毁，连带释放 SharedGraphics / IconCache / 自定义抓手 HCURSOR
    if !any_alive {
        UI_ICON_CACHE.with(|c| c.borrow().clear());
        UI_SHARED_GFX.with(|c| {
            *c.borrow_mut() = None;
        });
        release_cached_cursors();
    }

    if purged > 0 {
        wk_info!(
            "nativeUi",
            "ui_native",
            "purged {} idle native D2D window(s) and released surfaces (any_alive={})",
            purged,
            any_alive
        );
        trim_working_set_cold_path();
    }
}

fn cleanup_all_windows_and_graphics() {
    QS_SLOT.with(|c| { if let Some(mut w) = c.borrow_mut().take() { w.destroy(); } });
    HUB_SLOT.with(|c| { if let Some(mut w) = c.borrow_mut().take() { w.destroy(); } });
    WS_CAP_SLOT.with(|c| { if let Some(mut w) = c.borrow_mut().take() { w.destroy(); } });
    WS_PROG_SLOT.with(|c| { if let Some(mut w) = c.borrow_mut().take() { w.destroy(); } });
    WS_HUB_SLOT.with(|c| { if let Some(mut w) = c.borrow_mut().take() { w.destroy(); } });
    UI_ICON_CACHE.with(|c| c.borrow().clear());
    UI_SHARED_GFX.with(|c| { *c.borrow_mut() = None; });
    release_cached_cursors();
}

// ─────────────────────────────────────────────────────────────────────────────
// 3. 全部 20 个公开控制函数（100% 保持原 ui_slint 函数签名与语义等价）
// ─────────────────────────────────────────────────────────────────────────────

pub fn shutdown_slint_runtime() {
    UI_SHUTTING_DOWN.store(true, Ordering::Release);
    if !UI_STARTED.load(Ordering::Acquire) {
        return;
    }
    let disp = DISPATCHER_HWND.load(Ordering::Acquire);
    if disp != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(disp as *mut c_void)),
                WM_UI_SHUTDOWN,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
    if let Ok(mut guard) = runtime_thread().lock() {
        if let Some(h) = guard.take() {
            let _ = h.join();
        }
    }
    UI_STARTED.store(false, Ordering::Release);
}

pub fn focus_quick_switch_search(expected_gen: u64) {
    if !UI_STARTED.load(Ordering::Acquire)
        || !is_quick_switch_session_active(
            QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
            expected_gen,
        )
    {
        return;
    }
    let _ = post_ui_command(UiCommand::FocusQuickSwitchSearch(expected_gen));
}

pub fn show_or_update_quick_switch(state: QuickSwitchViewState) -> bool {
    if !is_quick_switch_session_active(
        QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
        state.session_gen,
    ) {
        return false;
    }
    post_ui_command(UiCommand::ShowQuickSwitch(state))
}

pub fn hide_quick_switch(closing_gen: u64) {
    hide_quick_switch_and_activate(0, closing_gen);
}

pub fn hide_quick_switch_and_activate(target_hwnd_raw: isize, closing_gen: u64) {
    invalidate_quick_switch_session(closing_gen);
    if !UI_STARTED.load(Ordering::Acquire) {
        if target_hwnd_raw != 0 {
            let _ = crate::core::win_utils::activate_window_or_popup(HWND(
                target_hwnd_raw as *mut c_void,
            ));
        }
        return;
    }
    let _ = post_ui_command(UiCommand::HideQuickSwitchAndActivate {
        target_hwnd_raw,
        closing_gen,
    });
}

pub fn show_or_update_layout_hub(state: LayoutHubViewState) -> bool {
    post_ui_command(UiCommand::ShowLayoutHub(state))
}

pub fn hide_layout_hub() {
    if !UI_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = post_ui_command(UiCommand::HideLayoutHub);
}

pub fn raise_layout_hub_above_preview() {
    if !UI_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = post_ui_command(UiCommand::RaiseLayoutHubAbovePreview);
}

pub fn show_or_update_workspace_capture(state: WorkspaceCaptureViewState) -> bool {
    post_ui_command(UiCommand::ShowWorkspaceCapture(state))
}

pub fn hide_workspace_capture() {
    if !UI_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = post_ui_command(UiCommand::HideWorkspaceCapture);
}

pub fn show_or_update_workspace_progress(state: WorkspaceProgressViewState) {
    let _ = post_ui_command(UiCommand::ShowWorkspaceProgress(state));
}

pub fn hide_workspace_progress() {
    if !UI_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = post_ui_command(UiCommand::HideWorkspaceProgress);
}

pub fn keep_workspace_hub_on_top(reclaim_focus_if_cursor_inside: bool) {
    if !UI_STARTED.load(Ordering::Acquire) {
        return;
    }
    let _ = post_ui_command(UiCommand::KeepWorkspaceHubOnTop(
        reclaim_focus_if_cursor_inside,
    ));
}

pub fn show_or_update_workspace_hub(state: WorkspaceHubViewState) -> bool {
    post_ui_command(UiCommand::ShowWorkspaceHub(state))
}

pub fn hide_workspace_hub_and_restore(restore_hwnd_raw: isize) {
    if !UI_STARTED.load(Ordering::Acquire) {
        if restore_hwnd_raw != 0 {
            let _ = crate::core::win_utils::activate_window_or_popup(HWND(
                restore_hwnd_raw as *mut c_void,
            ));
        }
        return;
    }
    let _ = post_ui_command(UiCommand::HideWorkspaceHubAndRestore(restore_hwnd_raw));
}

pub fn purge_idle_windows() {
    if !UI_STARTED.load(Ordering::Acquire) || UI_SHUTTING_DOWN.load(Ordering::Acquire) {
        return;
    }
    let _ = post_ui_command(UiCommand::PurgeIdleWindows);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui_native::chrome::{strip_frameless_caption_style, strip_frameless_ex_style};
    use windows::Win32::UI::WindowsAndMessaging::{
        WS_BORDER, WS_CAPTION, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_DLGFRAME, WS_EX_CLIENTEDGE,
        WS_EX_DLGMODALFRAME, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_WINDOWEDGE,
        WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
    };

    #[test]
    fn quick_switch_session_gen_blocks_stale_show_and_protects_new_session() {
        let g1 = begin_quick_switch_session();
        assert!(g1 > 0);
        assert!(is_quick_switch_session_active(
            QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire),
            g1
        ));

        invalidate_quick_switch_session(g1);
        let active_after_close = QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire);
        assert_eq!(active_after_close, 0);
        assert!(!is_quick_switch_session_active(active_after_close, g1));
        assert!(should_hide_quick_switch_for_gen(active_after_close, g1));

        let g2 = begin_quick_switch_session();
        assert!(g2 > g1);
        let active_g2 = QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire);
        assert!(!is_quick_switch_session_active(active_g2, g1));
        assert!(is_quick_switch_session_active(active_g2, g2));
        assert!(!should_hide_quick_switch_for_gen(active_g2, g1));
        assert!(should_hide_quick_switch_for_gen(active_g2, g2));

        invalidate_quick_switch_session(g1);
        assert_eq!(QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire), g2);
        invalidate_quick_switch_session(g2);
        assert_eq!(QS_ACTIVE_SESSION_GEN.load(Ordering::Acquire), 0);

        assert!(should_use_no_activate_for_quick_switch(false));
        assert!(!should_use_no_activate_for_quick_switch(true));
    }

    #[test]
    fn frameless_style_sanitizer_strips_caption_while_preserving_8way_resize() {
        let raw_style = WS_CAPTION.0
            | WS_BORDER.0
            | WS_DLGFRAME.0
            | WS_SYSMENU.0
            | WS_THICKFRAME.0
            | WS_CLIPSIBLINGS.0
            | WS_CLIPCHILDREN.0
            | WS_MAXIMIZEBOX.0
            | WS_MINIMIZEBOX.0
            | WS_VISIBLE.0;
        let clean = strip_frameless_caption_style(raw_style);
        assert_eq!(clean & WS_CAPTION.0, 0);
        assert_eq!(clean & WS_DLGFRAME.0, 0);
        assert_eq!(clean & WS_BORDER.0, 0);
        assert_eq!(clean & WS_SYSMENU.0, 0);
        assert_ne!(clean & WS_THICKFRAME.0, 0);
        assert_ne!(clean & WS_CLIPSIBLINGS.0, 0);
        assert_ne!(clean & WS_CLIPCHILDREN.0, 0);
        assert_ne!(clean & WS_VISIBLE.0, 0);

        let raw_ex = WS_EX_WINDOWEDGE.0
            | WS_EX_DLGMODALFRAME.0
            | WS_EX_CLIENTEDGE.0
            | WS_EX_TOOLWINDOW.0
            | WS_EX_TOPMOST.0
            | WS_EX_NOACTIVATE.0;
        let clean_ex = strip_frameless_ex_style(raw_ex);
        assert_eq!(clean_ex & WS_EX_WINDOWEDGE.0, 0);
        assert_eq!(clean_ex & WS_EX_DLGMODALFRAME.0, 0);
        assert_eq!(clean_ex & WS_EX_CLIENTEDGE.0, 0);
        assert_ne!(clean_ex & WS_EX_TOOLWINDOW.0, 0);
        assert_ne!(clean_ex & WS_EX_TOPMOST.0, 0);
        assert_ne!(clean_ex & WS_EX_NOACTIVATE.0, 0);
    }
}
