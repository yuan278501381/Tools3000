// ─────────────────────────────────────────────────────────────────────────────
// ui_native/mod.rs — Tools3000 P3 统一原生 Win32 + Direct2D/DirectWrite + IMM32 运行时
//
// 职责：
//   1. 100% 零 Slint / 零 GPUI：纯 Win32 + Direct2D/DirectWrite + IMM32 承接原 WindowKit 5 窗；
//   2. 复用 t3k_window_manager::pal 公开视图契约与 39 个 SlintUiEvent 变体（SSOT）；
//   3. 保持 20 个控制函数与 2 项窗口状态/样式单元测试 100% 无损迁移。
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

use crate::render::d2d::SharedGraphics;
use crate::render::svg_path::IconCache;
use crate::ui_native::chrome::{ensure_window_class_registered, release_cached_cursors};
use crate::ui_native::layout_hub_win::{HUB_SLOT, LayoutHubNativeWindow};
use crate::ui_native::quick_switch_win::{QS_SLOT, QuickSwitchNativeWindow};
use crate::ui_native::workspace_hub_win::{WS_HUB_SLOT, WorkspaceHubNativeWindow};
use crate::ui_native::workspace_overlays::{
    WS_CAP_SLOT, WS_PROG_SLOT, WorkspaceCaptureNativeWindow, WorkspaceProgressNativeWindow,
};
use std::cell::RefCell;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use t3k_logging::{LogLevel, log_message};
use t3k_window_manager::core::constants::WM_WK_INTERNAL_SLINT_EVENT;
use t3k_window_manager::core::win_utils::{
    activate_window_or_popup, find_uwp_core_window, get_window_class_name, get_window_process_info,
    is_window_effectively_foreground, to_wide,
};
pub use t3k_window_manager::pal::{
    LayoutCardData, LayoutHubViewState, QuickSwitchViewState, SlintUiEvent,
    WorkspaceCaptureViewState, WorkspaceHubViewState, WorkspaceProgressViewState,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    GetMessageW, HWND_MESSAGE, HWND_NOTOPMOST, IsIconic, MSG, PostMessageW, PostQuitMessage,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos, TranslateMessage, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP,
};
use windows::core::PCWSTR;

const UI_DISPATCHER_CLASS: &str = "Tools3000_WindowKit_UiDispatcher";
const WM_UI_DISPATCH: u32 = WM_APP + 310;
const WM_UI_SHUTDOWN: u32 = WM_APP + 311;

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
    RefreshTheme,
    PurgeIdleWindows,
    PurgeIdleWindowsSync(Arc<(Mutex<bool>, Condvar)>),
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
                    log_message(LogLevel::Warn, &format!("[ui_native] 创建调度窗失败: {e}"));
                    let _ = tx.send(0);
                    unsafe {
                        CoUninitialize();
                    }
                    return;
                }
            };
            DISPATCHER_HWND.store(dispatcher_raw, Ordering::Release);
            log_message(
                LogLevel::Info,
                &format!("[ui_native] 纯原生 Win32/D2D 5 窗线程就绪 hwnd=0x{dispatcher_raw:x}"),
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
                    log_message(LogLevel::Warn, &format!("[ui_native] QuickSwitch 显示失败: {e}"));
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
                if should_hide {
                    QS_SLOT.with(|c| {
                        if let Some(win) = c.borrow_mut().as_mut() {
                            win.hide_and_clear_buffers();
                        }
                    });
                }
                if let Some(tgt) = target {
                    let ok = activate_window_or_popup(tgt);
                    if !ok {
                        log_qs_activation_fallback("no-activate", target_hwnd_raw, tgt, ok);
                    }
                }
                return;
            }

            if should_hide && target.is_some() {
                let qs_hwnd = QS_SLOT.with(|c| c.borrow().as_ref().map(|w| w.hwnd()));
                if let Some(h) = qs_hwnd
                    && !h.0.is_null() {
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

            if let Some(tgt) = target {
                let _ = activate_window_or_popup(tgt);
            }

            if should_hide {
                QS_SLOT.with(|c| {
                    if let Some(win) = c.borrow_mut().as_mut() {
                        win.hide_and_clear_buffers();
                    }
                });
            }

            if let Some(tgt) = target {
                let core_hwnd = find_uwp_core_window(tgt).map(|(h, _, _)| h);
                if !is_window_effectively_foreground(tgt, core_hwnd) {
                    let ok = activate_window_or_popup(tgt);
                    log_qs_activation_fallback("post-hide-bounce", target_hwnd_raw, tgt, ok);
                }
            }
        }
        UiCommand::ShowLayoutHub(state) => {
            HUB_SLOT.with(|c| {
                let mut slot = c.borrow_mut();
                if let Err(e) = LayoutHubNativeWindow::show_or_update(&mut slot, state) {
                    log_message(LogLevel::Warn, &format!("[ui_native] LayoutHub 显示失败: {e}"));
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
                        log_message(
                            LogLevel::Warn,
                            &format!("[ui_native] WorkspaceCapture 显示失败: {e}"),
                        );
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
                    if let Err(e) =
                        WorkspaceProgressNativeWindow::show_or_update(&mut slot, state, gfx)
                    {
                        log_message(
                            LogLevel::Warn,
                            &format!("[ui_native] WorkspaceProgress 显示失败: {e}"),
                        );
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
                    log_message(
                        LogLevel::Warn,
                        &format!("[ui_native] WorkspaceHub 显示失败: {e}"),
                    );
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
                if let Some(h) = hub_hwnd
                    && !h.0.is_null() {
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
            if let Some(tgt) = target {
                let _ = activate_window_or_popup(tgt);
            }
            WS_HUB_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.hide_and_clear();
                }
            });
        }
        UiCommand::RefreshTheme => {
            QS_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.refresh_theme();
                }
            });
            HUB_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.refresh_theme();
                }
            });
            WS_CAP_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.refresh_theme();
                }
            });
            WS_PROG_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.refresh_theme();
                }
            });
            WS_HUB_SLOT.with(|c| {
                if let Some(win) = c.borrow_mut().as_mut() {
                    win.refresh_theme();
                }
            });
        }
        UiCommand::PurgeIdleWindows => {
            purge_idle_windows_on_ui_thread();
        }
        UiCommand::PurgeIdleWindowsSync(done) => {
            purge_idle_windows_on_ui_thread();
            let (lock, cv) = &*done;
            let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
            *g = true;
            cv.notify_all();
        }
    }
}

fn log_qs_activation_fallback(stage: &str, target_hwnd_raw: isize, tgt: HWND, ok: bool) {
    let actual_fg = unsafe { GetForegroundWindow() };
    let fg_cls = if !actual_fg.0.is_null() {
        get_window_class_name(actual_fg)
    } else {
        String::from("NULL")
    };
    let (fg_pid, fg_proc, _) = if !actual_fg.0.is_null() {
        get_window_process_info(actual_fg)
    } else {
        (0, String::from("none"), String::new())
    };
    let tgt_iconic = unsafe { IsIconic(tgt).as_bool() };
    log_message(
        LogLevel::Info,
        &format!(
            "[ui_native] QuickSwitch {stage} 激活 hwnd=0x{target_hwnd_raw:x} ok={ok} actual_fg=0x{:x} cls={fg_cls} proc={fg_proc}({fg_pid}) tgt_iconic={tgt_iconic}",
            actual_fg.0 as isize
        ),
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

    if !any_alive {
        UI_ICON_CACHE.with(|c| c.borrow().clear());
        UI_SHARED_GFX.with(|c| {
            *c.borrow_mut() = None;
        });
        release_cached_cursors();
    }

    if purged > 0 {
        log_message(
            LogLevel::Info,
            &format!("[ui_native] 已清理 {purged} 个闲置 D2D 窗体并归还显存 (any_alive={any_alive})"),
        );
        // 严禁在 ui_native 后台线程直接调用主线程 TLS 相关的 on_all_windows_closed_cold_path()，
        // 仅执行线程安全的 DXGI 缓存轻修剪，深度 GPU 设备归零统一由主 UI 线程 L2 协调完成。
        t3k_graphics::SharedGpuContext::global().trim_cold_path();
    }
}

fn cleanup_all_windows_and_graphics() {
    QS_SLOT.with(|c| {
        if let Some(mut w) = c.borrow_mut().take() {
            w.destroy();
        }
    });
    HUB_SLOT.with(|c| {
        if let Some(mut w) = c.borrow_mut().take() {
            w.destroy();
        }
    });
    WS_CAP_SLOT.with(|c| {
        if let Some(mut w) = c.borrow_mut().take() {
            w.destroy();
        }
    });
    WS_PROG_SLOT.with(|c| {
        if let Some(mut w) = c.borrow_mut().take() {
            w.destroy();
        }
    });
    WS_HUB_SLOT.with(|c| {
        if let Some(mut w) = c.borrow_mut().take() {
            w.destroy();
        }
    });
    UI_ICON_CACHE.with(|c| c.borrow().clear());
    UI_SHARED_GFX.with(|c| {
        *c.borrow_mut() = None;
    });
    release_cached_cursors();
}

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
    if let Ok(mut guard) = runtime_thread().lock()
        && let Some(h) = guard.take() {
            let _ = h.join();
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
            let _ = activate_window_or_popup(HWND(target_hwnd_raw as *mut c_void));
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
            let _ = activate_window_or_popup(HWND(restore_hwnd_raw as *mut c_void));
        }
        return;
    }
    let _ = post_ui_command(UiCommand::HideWorkspaceHubAndRestore(restore_hwnd_raw));
}

/// 主题快照或系统环境能力变化时，向所有已打开的 WindowKit 5 窗实时同步五档材质与强调色（UI 线程未启动时 0 开销早退）。
pub fn refresh_theme_for_open_windows() {
    if !UI_STARTED.load(Ordering::Acquire) || UI_SHUTTING_DOWN.load(Ordering::Acquire) {
        return;
    }
    let _ = post_ui_command(UiCommand::RefreshTheme);
}

pub fn purge_idle_windows() {
    if !UI_STARTED.load(Ordering::Acquire) || UI_SHUTTING_DOWN.load(Ordering::Acquire) {
        return;
    }
    let _ = post_ui_command(UiCommand::PurgeIdleWindows);
}

/// 供主 UI 线程 L2 深度释放前同步等待 `ui_native` 线程销毁全部隐藏 D2D 窗体并释放 `UI_SHARED_GFX`（有界超时防死锁）。
pub fn purge_idle_windows_sync(timeout_ms: u64) -> bool {
    if !UI_STARTED.load(Ordering::Acquire) || UI_SHUTTING_DOWN.load(Ordering::Acquire) {
        return true;
    }
    let done = Arc::new((Mutex::new(false), Condvar::new()));
    if !post_ui_command(UiCommand::PurgeIdleWindowsSync(Arc::clone(&done))) {
        return false;
    }
    let (lock, cv) = &*done;
    let guard = lock.lock().unwrap_or_else(|p| p.into_inner());
    if *guard {
        return true;
    }
    let (g2, _) = cv
        .wait_timeout_while(guard, Duration::from_millis(timeout_ms), |v| !*v)
        .unwrap_or_else(|p| p.into_inner());
    *g2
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
