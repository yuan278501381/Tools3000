//! 贴图主窗原生输入消息过程 (`pin_window_native/wnd_input.rs`)。
//!
//! 1:1 复刻 `main:src/capture/PinWindowInput.cpp`：
//! - 8 向边缘/角点缩放命中、`WM_SETCURSOR` 精确光标 (`IDC_SIZEWE` / `IDC_SIZENS` / `IDC_SIZENWSE` / `IDC_SIZENESW`) 与反向锚点等比拖拽；
//! - 右键拖拽 / `Ctrl+左键` 拖拽超阈值立即启动原生 OLE `CF_HDROP` 拖出，短点右键弹微晶菜单并记录取色锚点；
//! - Live Text 后台静默 OCR 预热 + 智能左键分流（文字热区直接划选 / 双击选词 / 空白或 `Space` 移窗）；
//! - Click 触发模式下干净单击空白画布双向切换悬浮工具栏显隐；
//! - 局部裁剪 (`K`) 鼠标框选 / 双击确认 / `Enter` 确认 / `Esc` 取消，吸色 (`C` / `Shift+C`) 与 `Ctrl+S` P4 隔离另存为。

use std::cell::RefCell;
use std::mem::size_of;
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use t3k_capture_markup::PointI;
use t3k_capture_pin::{
    PinCanvasClickReleaseAction, PinCanvasClickReleaseInput, PinCursorKind, PinDoubleClickAction,
    PinEscapeAction, PinLeftPressMode, PinLiveTextState, PinResizeCursorKind, PinResizeDrag,
    PinShortcutAction, PinToolbarTriggerMode, has_exceeded_pin_drag_threshold,
    has_exceeded_right_drag_out_threshold, hit_test_pin_resize, requires_pin_drag_start_threshold,
    resolve_pin_canvas_click_release, resolve_pin_cursor_kind, resolve_pin_escape_action,
    resolve_pin_key_down, resolve_pin_left_press_mode,
};
use t3k_graphics::RectI;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::Ime::{ISC_SHOWUIALLCANDIDATEWINDOW, ISC_SHOWUICOMPOSITIONWINDOW};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetFocus, GetKeyState, ReleaseCapture, SetCapture, TME_LEAVE,
    TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL, VK_ESCAPE, VK_F2, VK_LMENU, VK_MENU, VK_RETURN,
    VK_RMENU, VK_SHIFT, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, GetWindowRect, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL,
    IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, KillTimer, LoadCursorW, MA_ACTIVATE, MSG,
    PM_NOREMOVE, PM_REMOVE, PeekMessageW, PostMessageW, SW_HIDE, SetCursor, SetTimer, ShowWindow,
    WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_IME_CHAR,
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETCURSOR,
    WM_SETFOCUS, WM_SYSCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER,
};
use windows::core::PCWSTR;

use super::wheel_zoom_stage::coalesce_pin_wheel_messages;
use super::{
    TIMER_FOLD_PEEK_ID, TIMER_HOVER_BRIDGE_ID, TIMER_HUD_EXPIRE_ID, TIMER_ZOOM_REFINE_ID,
    TIMER_ZOOM_STAGE_IDLE_RELEASE_ID, arm_pin_hover_bridge_timer, cancel_active_ime_composition,
    clear_pin_ime_cache_for_hwnd, emit_alt_menu_neutralize_pulse,
    fast_move_pin_during_drag_with_mods, filter_pin_window_sys_help,
    finalize_pin_drag_visuals_after_move, focus_pin_window, is_pin_text_input_active,
    lookup_pin_id_by_hwnd, resolve_pin_shortcut_vk, sync_pin_border_chrome, sync_pin_floating_bar,
    sync_pin_ime_state, sync_pin_main_window, unregister_hwnd_pin_id,
};
use crate::capture::live_window::drag_sprite::{
    query_monitor_refresh_hz, resolve_frame_pacing_interval_ms, resolve_remaining_pacing_delay_ms,
    should_defer_render_for_pacing,
};
use crate::capture::pin_windows::{
    PinRuntimePreferences, WM_APP_PIN_OCR_DONE, WM_APP_PIN_TRANSLATE_DONE,
    adjust_pin_opacity_by_delta, adjust_pin_zoom_by_factor, annotate_pin_selected_text,
    apply_pin_resize_drag_scale, assign_pin_to_group, auto_group_ungrouped_pins,
    begin_pin_text_replace_edit_at_client_pt, cancel_pin_crop_mode, cleanup_pin_zoom_resources,
    close_pin_window, commit_pin_crop, commit_pin_zoom_refine_if_due, consume_pending_pin_ocr,
    consume_pending_pin_translate, copy_all_pin_ocr_text, copy_pin_ocr_or_image,
    dismiss_pin_click_toolbar, ensure_pin_live_ocr_async, expire_pin_hud_if_due,
    flip_pin_horizontal, flip_pin_vertical, handle_pin_click_action, handle_pin_double_click,
    handle_pin_drag_end, handle_pin_edit_shortcut, handle_pin_f2_shortcut, handle_pin_hover_enter,
    handle_pin_middle_click, handle_pin_opacity_wheel_fine, handle_pin_zoom_wheel_coalesced,
    hit_test_pin_ocr_block_at_client_pt, navigate_pin_history, nudge_pin_position,
    on_pin_zoom_stage_idle_release, open_pin_context_menu, paste_pin_history_or_clipboard,
    pick_pin_color_at_client_point, pin_registry, redo_pin_markup, reset_pin_scale, rotate_pin_ccw,
    rotate_pin_cw, save_pin_image_with_dialog, select_all_pin_ocr_text,
    select_pin_ocr_word_at_client_pt, set_global_group_filter, set_pin_opacity,
    start_pin_crop_mode, start_pin_inplace_translate, start_pin_ole_file_drag,
    stop_pin_zoom_session, tick_pin_hover_bridge, toggle_pin_always_on_top,
    toggle_pin_border_chrome, toggle_pin_click_toolbar, toggle_pin_click_through, toggle_pin_fold,
    toggle_pin_gif_playback, toggle_pin_grayscale, toggle_pin_invert, toggle_pin_ocr_mode,
    toggle_pin_translation_overlay, undo_pin_markup, update_pin_crop_drag,
    update_pin_fold_peek_hover, update_pin_ocr_drag_selection,
};
use crate::native_win::{compute_effective_ui_scale_for_point, hide_native_window};

const MK_LBUTTON_FLAG: usize = 0x0001;
const MK_RBUTTON_FLAG: usize = 0x0002;
const MK_CONTROL_FLAG: usize = 0x0008;
const WM_APP_PIN_KILLFOCUS_DEFERRED: u32 = 0x8000 + 0x244;
/// 贴图 8 向边缘拖拽缩放 QPC 尾帧步调定时器（防止 1000Hz 高回报率鼠标每毫秒重建 DIBSection）。
const TIMER_RESIZE_PACE_ID: usize = 0x7410;

#[derive(Default)]
struct PinResizePacerState {
    last_resize_start: Option<Instant>,
    timer_armed: bool,
    pending: Option<(u64, PinResizeDrag, f32)>,
}

thread_local! {
    static PIN_RESIZE_PACER: RefCell<PinResizePacerState> = RefCell::new(PinResizePacerState::default());
}

fn clear_pin_resize_pacer(hwnd: HWND) {
    PIN_RESIZE_PACER.with(|c| {
        let mut st = c.borrow_mut();
        if st.timer_armed {
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_RESIZE_PACE_ID);
            }
        }
        *st = PinResizePacerState::default();
    });
}

#[derive(Default)]
struct PinPointerState {
    dragging_pin_id: u64,
    drag_moved_beyond: bool,
    selecting_ocr_pin_id: u64,
    cropping_pin_id: u64,
    resizing_pin_id: u64,
    resize_drag: PinResizeDrag,
    pending_ctrl_drag_pin_id: u64,
    pending_ctrl_drag_down: PointI,
    pending_right_drag_pin_id: u64,
    pending_right_drag_down: PointI,
    right_drag_consumed: bool,
    start_cursor: (i32, i32),
    start_client: (i32, i32),
    start_rect: RectI,
    started_on_canvas: bool,
    had_selection_on_press: bool,
    was_resizing: bool,
}

impl PinPointerState {
    fn clear_left_ops(&mut self) {
        self.dragging_pin_id = 0;
        self.drag_moved_beyond = false;
        self.selecting_ocr_pin_id = 0;
        self.cropping_pin_id = 0;
        self.resizing_pin_id = 0;
        self.resize_drag = PinResizeDrag::default();
        self.pending_ctrl_drag_pin_id = 0;
        self.started_on_canvas = false;
        self.had_selection_on_press = false;
        self.was_resizing = false;
    }
}

fn pointer_state() -> &'static Mutex<PinPointerState> {
    static STATE: OnceLock<Mutex<PinPointerState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(PinPointerState::default()))
}

#[inline]
fn is_vk_down(vk: u16) -> bool {
    unsafe { GetKeyState(vk as i32) < 0 || GetAsyncKeyState(vk as i32) < 0 }
}

#[inline]
fn cursor_id_for_resize(kind: PinResizeCursorKind) -> PCWSTR {
    match kind {
        PinResizeCursorKind::SizeWE => IDC_SIZEWE,
        PinResizeCursorKind::SizeNS => IDC_SIZENS,
        PinResizeCursorKind::SizeNWSE => IDC_SIZENWSE,
        PinResizeCursorKind::SizeNESW => IDC_SIZENESW,
    }
}

/// 求解给定贴图在指定屏幕坐标下是否命中 8 向边缘/角点缩放热区（严格尊重文字热区防误触规则）。
fn hit_test_pin_resize_at_screen(hwnd: HWND, pin_id: u64, screen_pt: PointI) -> PinResizeDrag {
    let alt_held = is_vk_down(VK_MENU.0);
    if alt_held {
        return PinResizeDrag::default();
    }
    let space_held = is_vk_down(VK_SPACE.0);
    let prefs = PinRuntimePreferences::load();
    let mut wr = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut wr) }.is_err() {
        return PinResizeDrag::default();
    }
    let bounds = RectI::new(wr.left, wr.top, wr.right, wr.bottom);
    let dpi_scale = compute_effective_ui_scale_for_point((screen_pt.x, screen_pt.y)).clamp(1.0, 4.0);

    let (eligible, cur_scale, is_text_card, ocr_ready) = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let Some(inst) = reg.instances.get(&pin_id) else {
            return PinResizeDrag::default();
        };
        let ok = !inst.collapsed
            && !inst.crop_mode
            && !inst.click_through
            && !inst.locked
            && !inst.text_replace_mode
            && !inst.ocr_selection_mode;
        (ok, inst.zoom_scale, inst.is_text_card, !inst.ocr_lines.is_empty())
    };
    if !eligible {
        return PinResizeDrag::default();
    }
    let drag = hit_test_pin_resize(bounds, screen_pt, dpi_scale, cur_scale);
    if !drag.is_active() {
        return drag;
    }

    // 选字优先模式下，若光标正处于已识别 OCR 文字热区且未按住 Space 强制移窗，不触发边缘缩放
    let client_x = screen_pt.x - bounds.left;
    let client_y = screen_pt.y - bounds.top;
    let drag_first = prefs.drag_first_mode || is_text_card;
    if !drag_first
        && !space_held
        && prefs.live_text_enabled
        && ocr_ready
        && hit_test_pin_ocr_block_at_client_pt(pin_id, client_x, client_y)
    {
        return PinResizeDrag::default();
    }
    drag
}

fn build_live_text_state(
    pin_id: u64,
    client_x: i32,
    client_y: i32,
    is_dragging: bool,
    is_selecting_text: bool,
) -> Option<(PinLiveTextState, bool, bool, PinToolbarTriggerMode)> {
    let prefs = PinRuntimePreferences::load();
    let alt_held = is_vk_down(VK_MENU.0);
    let space_held = !cfg!(test) && is_vk_down(VK_SPACE.0);
    let hit_text = hit_test_pin_ocr_block_at_client_pt(pin_id, client_x, client_y);

    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let inst = reg.instances.get(&pin_id)?;
    let ocr_ready = !inst.ocr_lines.is_empty();
    let state = PinLiveTextState {
        is_folded: inst.collapsed,
        is_dragging,
        is_selecting_text,
        hover_interactive_button: false,
        alt_held: alt_held && (prefs.live_text_enabled || inst.ocr_selection_mode || ocr_ready),
        text_selection_mode: inst.ocr_selection_mode,
        live_text_enabled: prefs.live_text_enabled,
        ocr_ready,
        hit_text_block: hit_text,
        is_text_card: inst.is_text_card,
        space_held,
        drag_first_mode: prefs.drag_first_mode,
    };
    Some((
        state,
        inst.crop_mode,
        inst.text_replace_mode,
        inst.toolbar_trigger_mode,
    ))
}

pub(crate) unsafe extern "system" fn pin_window_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(res) = filter_pin_window_sys_help(msg, wparam) {
        return res;
    }

    let allow_text = is_pin_text_input_active(hwnd);
    if !allow_text {
        match msg {
            WM_IME_SETCONTEXT => {
                let mask = (ISC_SHOWUICOMPOSITIONWINDOW | ISC_SHOWUIALLCANDIDATEWINDOW) as isize;
                let filtered = LPARAM(lparam.0 & !mask);
                return unsafe { DefWindowProcW(hwnd, msg, wparam, filtered) };
            }
            WM_IME_STARTCOMPOSITION | WM_IME_COMPOSITION => {
                cancel_active_ime_composition(hwnd);
                return LRESULT(0);
            }
            WM_IME_ENDCOMPOSITION | WM_IME_CHAR => {
                return LRESULT(0);
            }
            _ => {}
        }
    }

    match msg {
        WM_CREATE => LRESULT(0),
        WM_SETFOCUS => {
            sync_pin_ime_state(hwnd, allow_text, true);
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd)
                && let Ok(mut reg) = pin_registry().try_lock()
                && let Some(inst) = reg.instances.get_mut(&pin_id)
            {
                inst.border_chrome.focused = true;
                if inst.border_chrome.visible && !inst.collapsed {
                    let _ = sync_pin_border_chrome(inst);
                }
            }
            LRESULT(0)
        }
        WM_KILLFOCUS => {
            if let Ok(mut p) = pointer_state().try_lock() {
                p.pending_right_drag_pin_id = 0;
                p.resizing_pin_id = 0;
                p.resize_drag = PinResizeDrag::default();
            }
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let next_hwnd = wparam.0;
                match pin_registry().try_lock() {
                    Ok(mut reg) => {
                        let mut hide_bar_raw = 0usize;
                        if let Some(inst) = reg.instances.get_mut(&pin_id) {
                            let keep_click_bar = (next_hwnd != 0
                                && next_hwnd == inst.floating_bar.hwnd_raw)
                                || (next_hwnd != 0 && next_hwnd == inst.translate_bar.hwnd_raw)
                                || inst.context_menu.visible
                                || inst.note_popup.open;
                            if !keep_click_bar && inst.click_toolbar_pinned {
                                inst.click_toolbar_pinned = false;
                                if !inst.ocr_selection_mode && !inst.text_replace_mode {
                                    inst.floating_bar.visible = false;
                                    inst.floating_bar.sticky = false;
                                    inst.floating_bar.hover_index = None;
                                    hide_bar_raw = inst.floating_bar.hwnd_raw;
                                }
                            }
                            if inst.border_chrome.focused {
                                inst.border_chrome.focused = false;
                                if inst.border_chrome.visible
                                    && !inst.collapsed
                                    && !inst.all_hidden
                                {
                                    let _ = sync_pin_border_chrome(inst);
                                }
                            }
                        }
                        drop(reg);
                        if hide_bar_raw != 0 {
                            hide_native_window(&format!("pin_bar_{pin_id}"), hide_bar_raw);
                        }
                    }
                    Err(std::sync::TryLockError::WouldBlock) => {
                        // 同线程持 pin_registry 锁期间由 ShowWindow/SetForegroundWindow 同步重入：
                        // 绝不可回退调用会阻塞 .lock() 的 dismiss_pin_click_toolbar，改为投递异步消息延后收尾。
                        unsafe {
                            let _ = PostMessageW(
                                Some(hwnd),
                                WM_APP_PIN_KILLFOCUS_DEFERRED,
                                WPARAM(pin_id as usize),
                                LPARAM(next_hwnd as isize),
                            );
                        }
                    }
                    Err(std::sync::TryLockError::Poisoned(_)) => {}
                }
            }
            LRESULT(0)
        }
        WM_APP_PIN_KILLFOCUS_DEFERRED => {
            let pin_id = wparam.0 as u64;
            let next_hwnd = lparam.0 as usize;
            if unsafe { GetFocus() } == hwnd {
                return LRESULT(0);
            }
            let mut hide_bar_raw = 0usize;
            if let Ok(mut reg) = pin_registry().try_lock()
                && let Some(inst) = reg.instances.get_mut(&pin_id)
            {
                let keep_click_bar = (next_hwnd != 0 && next_hwnd == inst.floating_bar.hwnd_raw)
                    || (next_hwnd != 0 && next_hwnd == inst.translate_bar.hwnd_raw)
                    || inst.context_menu.visible
                    || inst.note_popup.open;
                if !keep_click_bar && inst.click_toolbar_pinned {
                    inst.click_toolbar_pinned = false;
                    if !inst.ocr_selection_mode && !inst.text_replace_mode {
                        inst.floating_bar.visible = false;
                        inst.floating_bar.sticky = false;
                        inst.floating_bar.hover_index = None;
                        hide_bar_raw = inst.floating_bar.hwnd_raw;
                    }
                }
                if inst.border_chrome.focused {
                    inst.border_chrome.focused = false;
                    if inst.border_chrome.visible && !inst.collapsed && !inst.all_hidden {
                        let _ = sync_pin_border_chrome(inst);
                    }
                }
            }
            if hide_bar_raw != 0 {
                hide_native_window(&format!("pin_bar_{pin_id}"), hide_bar_raw);
            }
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => {
            focus_pin_window(hwnd);
            LRESULT(MA_ACTIVATE as isize)
        }
        WM_SYSCHAR => LRESULT(0),
        WM_SYSKEYUP => {
            let vk = wparam.0 as u16;
            if vk == VK_MENU.0 || vk == VK_LMENU.0 || vk == VK_RMENU.0 {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_SETCURSOR => {
            // 若同线程已持有 pin_registry 锁（如 ShowWindow/SetWindowPos 同步重入），直接交还 DefWindowProc 防止自死锁
            if pin_registry().try_lock().is_err() {
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            }
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                // 1) 正在执行 8 向缩放时固定对应方向光标
                if let Ok(p) = pointer_state().try_lock()
                    && p.resizing_pin_id == pin_id
                    && p.resize_drag.is_active()
                {
                    if let Ok(cur) = unsafe { LoadCursorW(None, cursor_id_for_resize(p.resize_drag.cursor_kind())) } {
                        unsafe {
                            let _ = SetCursor(Some(cur));
                        }
                    }
                    return LRESULT(1);
                }

                let mut pt = POINT::default();
                let mut wr = RECT::default();
                if unsafe { GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut wr).is_ok() } {
                    let client_x = pt.x - wr.left;
                    let client_y = pt.y - wr.top;
                    let (is_drag, is_sel) = pointer_state()
                        .try_lock()
                        .map(|p| (p.dragging_pin_id == pin_id, p.selecting_ocr_pin_id == pin_id))
                        .unwrap_or((false, false));

                    if let Some((live_state, crop_mode, tr_mode, _)) =
                        build_live_text_state(pin_id, client_x, client_y, is_drag, is_sel)
                    {
                        if crop_mode {
                            if let Ok(cur) = unsafe { LoadCursorW(None, IDC_CROSS) } {
                                unsafe {
                                    let _ = SetCursor(Some(cur));
                                }
                            }
                            return LRESULT(1);
                        }
                        if tr_mode {
                            if let Ok(cur) = unsafe { LoadCursorW(None, IDC_IBEAM) } {
                                unsafe {
                                    let _ = SetCursor(Some(cur));
                                }
                            }
                            return LRESULT(1);
                        }
                        // 2) 非拖拽态悬停命中 8 向边缘/角点缩放热区 -> 精准缩放光标
                        if !is_drag && !is_sel {
                            let hit_resize = hit_test_pin_resize_at_screen(
                                hwnd,
                                pin_id,
                                PointI::new(pt.x, pt.y),
                            );
                            if hit_resize.is_active() {
                                if let Ok(cur) = unsafe {
                                    LoadCursorW(None, cursor_id_for_resize(hit_resize.cursor_kind()))
                                } {
                                    unsafe {
                                        let _ = SetCursor(Some(cur));
                                    }
                                }
                                return LRESULT(1);
                            }
                        }
                        // 3) Live Text 智能指针分流：文字热区 -> IDC_IBEAM，空白/Space -> IDC_SIZEALL
                        let cur_id = match resolve_pin_cursor_kind(&live_state) {
                            PinCursorKind::HandButton => IDC_HAND,
                            PinCursorKind::TextBeam => IDC_IBEAM,
                            PinCursorKind::MoveWindow => IDC_SIZEALL,
                        };
                        if let Ok(cur) = unsafe { LoadCursorW(None, cur_id) } {
                            unsafe {
                                let _ = SetCursor(Some(cur));
                            }
                        }
                        return LRESULT(1);
                    }
                }
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_LBUTTONDOWN => {
            sync_pin_ime_state(hwnd, allow_text, true);
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                stop_pin_zoom_session(pin_id, true, false);
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let client_x = (lparam.0 & 0xFFFF) as i16 as i32;
                let client_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                focus_pin_window(hwnd);

                let (crop_mode, is_text_replace, is_folded, had_sel) = {
                    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    reg.instances
                        .get(&pin_id)
                        .map(|i| {
                            (
                                i.crop_mode && !i.collapsed,
                                i.text_replace_mode && !i.collapsed,
                                i.collapsed,
                                !i.ocr_selected_rects.is_empty(),
                            )
                        })
                        .unwrap_or((false, false, false, false))
                };

                // 1) 局部裁剪态：拖拽画裁剪框
                if crop_mode {
                    if let Ok(mut p) = pointer_state().lock() {
                        p.clear_left_ops();
                        p.cropping_pin_id = pin_id;
                        p.start_client = (client_x, client_y);
                    }
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                    update_pin_crop_drag(pin_id, (client_x, client_y), (client_x, client_y));
                    return LRESULT(0);
                }

                // 2) 原位改字态：点击文字行打开行内编辑框
                if is_text_replace
                    && begin_pin_text_replace_edit_at_client_pt(pin_id, client_x, client_y)
                {
                    return LRESULT(0);
                }

                // 3) 8 向边缘/角点拖拽缩放优先命中
                let hit_resize =
                    hit_test_pin_resize_at_screen(hwnd, pin_id, PointI::new(pt.x, pt.y));
                if hit_resize.is_active() {
                    if let Ok(mut p) = pointer_state().lock() {
                        p.clear_left_ops();
                        p.resizing_pin_id = pin_id;
                        p.resize_drag = hit_resize;
                        p.was_resizing = true;
                    }
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                    return LRESULT(0);
                }

                // 4) Ctrl + 左键按住拖拽贴图画布：超阈值触发原生 OLE 文件拖出（不移动贴图窗口）
                let ctrl_held = (wparam.0 & MK_CONTROL_FLAG) != 0 || is_vk_down(VK_CONTROL.0);
                let alt_held = is_vk_down(VK_MENU.0);
                if !is_folded && ctrl_held && !alt_held {
                    if let Ok(mut p) = pointer_state().lock() {
                        p.clear_left_ops();
                        p.pending_ctrl_drag_pin_id = pin_id;
                        p.pending_ctrl_drag_down = PointI::new(pt.x, pt.y);
                    }
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                    return LRESULT(0);
                }

                // 5) Live Text 智能左键分流：文字热区/Alt -> 划选文字；空白/Space -> 清选区并拖拽移窗
                if let Some((live_state, _, _, _)) =
                    build_live_text_state(pin_id, client_x, client_y, false, false)
                {
                    if !is_folded
                        && ((alt_held && live_state.live_text_enabled)
                            || live_state.text_selection_mode)
                        && !live_state.ocr_ready
                    {
                        ensure_pin_live_ocr_async(pin_id, true);
                    }
                    let press_mode = resolve_pin_left_press_mode(&live_state, false);
                    if press_mode == PinLeftPressMode::StartLiveTextSelection {
                        if let Ok(mut p) = pointer_state().lock() {
                            p.clear_left_ops();
                            p.selecting_ocr_pin_id = pin_id;
                            p.start_cursor = (pt.x, pt.y);
                            p.start_client = (client_x, client_y);
                            p.started_on_canvas = !alt_held;
                            p.had_selection_on_press = had_sel;
                        }
                        unsafe {
                            let _ = SetCapture(hwnd);
                        }
                        update_pin_ocr_drag_selection(
                            pin_id,
                            (client_x, client_y),
                            (client_x, client_y),
                        );
                        return LRESULT(0);
                    }
                }

                // 空白处左键按下：若已有选中文字先清空，随即启动移窗（Click 模式保持点击阈值防误抖）
                if had_sel
                    && let Ok(mut reg) = pin_registry().lock()
                    && let Some(inst) = reg.instances.get_mut(&pin_id)
                {
                    inst.ocr_selected_rects.clear();
                    inst.ocr_selected_text.clear();
                    let _ = sync_pin_main_window(inst, false);
                    if inst.floating_bar.visible {
                        let _ = sync_pin_floating_bar(inst);
                    }
                }
                if let Ok(mut p) = pointer_state().lock() {
                    let mut rc = RECT::default();
                    let _ = unsafe { GetWindowRect(hwnd, &mut rc) };
                    p.clear_left_ops();
                    p.dragging_pin_id = pin_id;
                    p.start_cursor = (pt.x, pt.y);
                    p.start_client = (client_x, client_y);
                    p.start_rect = RectI::new(rc.left, rc.top, rc.right, rc.bottom);
                    p.started_on_canvas = !is_folded;
                    p.had_selection_on_press = had_sel;
                }
                unsafe {
                    let _ = SetCapture(hwnd);
                }
                handle_pin_click_action(pin_id);
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                stop_pin_zoom_session(pin_id, true, false);
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let busy_left = (wparam.0 & MK_LBUTTON_FLAG) != 0
                    || pointer_state()
                        .try_lock()
                        .is_ok_and(|p| {
                            p.dragging_pin_id != 0
                                || p.selecting_ocr_pin_id != 0
                                || p.resizing_pin_id != 0
                                || p.cropping_pin_id != 0
                                || p.pending_ctrl_drag_pin_id != 0
                        });
                let can_right_drag = !busy_left
                    && pin_registry()
                        .try_lock()
                        .ok()
                        .and_then(|r| {
                            r.instances
                                .get(&pin_id)
                                .map(|i| !i.crop_mode && !i.text_replace_mode)
                        })
                        .unwrap_or(false);
                if can_right_drag {
                    if let Ok(mut p) = pointer_state().lock() {
                        p.pending_right_drag_pin_id = pin_id;
                        p.pending_right_drag_down = PointI::new(pt.x, pt.y);
                        p.right_drag_consumed = false;
                    }
                    unsafe {
                        let _ = SetCapture(hwnd);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            // 1000Hz 鼠标合批：PM_REMOVE 合并最多 32 条同按压态连续 WM_MOUSEMOVE，杜绝贴图拖拽/缩放积压队列
            let mut latest_wparam = wparam;
            let mut latest_lparam = lparam;
            let initial_buttons = wparam.0 & 0x001F;
            let mut peek = MSG::default();
            for _ in 0..32 {
                if !unsafe {
                    PeekMessageW(&mut peek, Some(hwnd), WM_MOUSEMOVE, WM_MOUSEMOVE, PM_NOREMOVE)
                }
                .as_bool()
                {
                    break;
                }
                if (peek.wParam.0 & 0x001F) != initial_buttons {
                    break;
                }
                if !unsafe {
                    PeekMessageW(&mut peek, Some(hwnd), WM_MOUSEMOVE, WM_MOUSEMOVE, PM_REMOVE)
                }
                .as_bool()
                {
                    break;
                }
                latest_wparam = peek.wParam;
                latest_lparam = peek.lParam;
            }

            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }

            let mut cur_screen = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cur_screen) };
            let cur_pt = PointI::new(cur_screen.x, cur_screen.y);
            let cx = (latest_lparam.0 & 0xFFFF) as i16 as i32;
            let cy = ((latest_lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let dpi_scale = compute_effective_ui_scale_for_point((cur_pt.x, cur_pt.y)).clamp(1.0, 4.0);

            // 1) 右键按住拖拽超阈值 -> 启动原生 OLE 文件拖出（0 冲突，松手不再弹菜单）
            let trigger_right_drag = {
                if let Ok(mut p) = pointer_state().lock() {
                    if p.pending_right_drag_pin_id != 0 {
                        if (latest_wparam.0 & MK_RBUTTON_FLAG) == 0 {
                            p.pending_right_drag_pin_id = 0;
                            None
                        } else if has_exceeded_right_drag_out_threshold(
                            p.pending_right_drag_down,
                            cur_pt,
                            dpi_scale,
                        ) {
                            let pid = p.pending_right_drag_pin_id;
                            p.pending_right_drag_pin_id = 0;
                            p.right_drag_consumed = true;
                            Some(pid)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(pid) = trigger_right_drag {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let _ = start_pin_ole_file_drag(pid, true);
                return LRESULT(0);
            }

            // 2) Ctrl + 左键按住拖拽超阈值 -> 启动原生 OLE 文件拖出
            let trigger_ctrl_drag = {
                if let Ok(mut p) = pointer_state().lock() {
                    if p.pending_ctrl_drag_pin_id != 0 {
                        if (latest_wparam.0 & MK_LBUTTON_FLAG) == 0 {
                            p.pending_ctrl_drag_pin_id = 0;
                            None
                        } else if has_exceeded_right_drag_out_threshold(
                            p.pending_ctrl_drag_down,
                            cur_pt,
                            dpi_scale,
                        ) {
                            let pid = p.pending_ctrl_drag_pin_id;
                            p.pending_ctrl_drag_pin_id = 0;
                            Some(pid)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            };
            if let Some(pid) = trigger_ctrl_drag {
                unsafe {
                    let _ = ReleaseCapture();
                }
                let _ = start_pin_ole_file_drag(pid, false);
                return LRESULT(0);
            }

            // 3) 8 向边缘拖拽等比缩放（接入 QPC 刷新率自适应步调，杜绝 1000Hz 重建 DIBSection）
            let active_resize = pointer_state()
                .lock()
                .ok()
                .and_then(|mut p| {
                    if p.resizing_pin_id != 0 && p.resize_drag.is_active() {
                        if (latest_wparam.0 & MK_LBUTTON_FLAG) == 0 {
                            p.resizing_pin_id = 0;
                            p.resize_drag = PinResizeDrag::default();
                            None
                        } else {
                            p.resize_drag.has_resized = true;
                            Some((p.resizing_pin_id, p.resize_drag))
                        }
                    } else {
                        None
                    }
                });
            if let Some((pid, drag)) = active_resize {
                let dims = pin_registry()
                    .lock()
                    .ok()
                    .and_then(|r| r.instances.get(&pid).map(|i| (i.base_width, i.base_height)));
                if let Some((bw, bh)) = dims {
                    let next_scale = drag.scale_at(cur_pt, bw, bh);
                    let hmon = unsafe { MonitorFromPoint(cur_screen, MONITOR_DEFAULTTONEAREST) };
                    let pacing_ms = resolve_frame_pacing_interval_ms(query_monitor_refresh_hz(hmon));
                    let run_now = PIN_RESIZE_PACER.with(|cell| {
                        let mut st = cell.borrow_mut();
                        let elapsed = st
                            .last_resize_start
                            .map_or(1_000_000.0, |t| t.elapsed().as_secs_f64() * 1000.0);
                        if should_defer_render_for_pacing(elapsed, pacing_ms, false) {
                            st.pending = Some((pid, drag, next_scale));
                            if !st.timer_armed {
                                st.timer_armed = true;
                                let delay = resolve_remaining_pacing_delay_ms(elapsed, pacing_ms);
                                unsafe {
                                    let _ = SetTimer(Some(hwnd), TIMER_RESIZE_PACE_ID, delay, None);
                                }
                            }
                            false
                        } else {
                            if st.timer_armed {
                                st.timer_armed = false;
                                unsafe {
                                    let _ = KillTimer(Some(hwnd), TIMER_RESIZE_PACE_ID);
                                }
                            }
                            st.pending = None;
                            st.last_resize_start = Some(Instant::now());
                            true
                        }
                    });
                    if run_now {
                        apply_pin_resize_drag_scale(pid, drag, next_scale, false);
                    }
                }
                return LRESULT(0);
            }

            // 4) 局部裁剪拖拽更新
            let active_crop = pointer_state()
                .lock()
                .ok()
                .and_then(|p| (p.cropping_pin_id != 0).then_some((p.cropping_pin_id, p.start_client)));
            if let Some((pid, start_c)) = active_crop {
                update_pin_crop_drag(pid, start_c, (cx, cy));
                return LRESULT(0);
            }

            // 5) OCR 文字划选拖拽
            let active_ocr = pointer_state().lock().ok().and_then(|mut p| {
                if p.selecting_ocr_pin_id != 0 {
                    if has_exceeded_pin_drag_threshold(
                        PointI::new(p.start_cursor.0, p.start_cursor.1),
                        cur_pt,
                        dpi_scale,
                    ) {
                        p.drag_moved_beyond = true;
                    }
                    Some((p.selecting_ocr_pin_id, p.start_client))
                } else {
                    None
                }
            });
            if let Some((pid, start_c)) = active_ocr {
                update_pin_ocr_drag_selection(pid, start_c, (cx, cy));
                return LRESULT(0);
            }

            // 6) 贴图移窗拖拽（Click 模式与折叠态严格遵守 4 DIP 启动阈值）
            let active_drag = pointer_state().lock().ok().and_then(|mut p| {
                if p.dragging_pin_id != 0 {
                    let exceeded = p.drag_moved_beyond
                        || has_exceeded_pin_drag_threshold(
                            PointI::new(p.start_cursor.0, p.start_cursor.1),
                            cur_pt,
                            dpi_scale,
                        );
                    if exceeded {
                        p.drag_moved_beyond = true;
                    }
                    Some((p.dragging_pin_id, p.start_cursor, p.start_rect, exceeded))
                } else {
                    None
                }
            });
            if let Some((pid, start_cursor, start_rect, exceeded)) = active_drag {
                let need_threshold = pin_registry()
                    .try_lock()
                    .ok()
                    .and_then(|r| {
                        r.instances.get(&pid).map(|i| {
                            requires_pin_drag_start_threshold(i.toolbar_trigger_mode, i.collapsed)
                        })
                    })
                    .unwrap_or(false);
                if !need_threshold || exceeded {
                    let alt_held = is_vk_down(VK_MENU.0);
                    fast_move_pin_during_drag_with_mods(
                        pid,
                        start_rect,
                        cur_pt.x - start_cursor.0,
                        cur_pt.y - start_cursor.1,
                        alt_held,
                    );
                }
                return LRESULT(0);
            }

            // 7) 常规悬停：折叠偷窥 / 悬浮工具栏自动显隐 / 后台静默 Live Text OCR 预热
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let collapsed = pin_registry()
                    .lock()
                    .ok()
                    .and_then(|r| r.instances.get(&pin_id).map(|i| i.collapsed))
                    .unwrap_or(false);
                if collapsed {
                    update_pin_fold_peek_hover(pin_id, true);
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_FOLD_PEEK_ID, 130, None);
                    }
                } else {
                    handle_pin_hover_enter(pin_id);
                    ensure_pin_live_ocr_async(pin_id, false);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == TIMER_ZOOM_REFINE_ID {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_ZOOM_REFINE_ID);
                }
                if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                    let _ = commit_pin_zoom_refine_if_due(pin_id);
                }
                return LRESULT(0);
            }
            if wparam.0 == TIMER_ZOOM_STAGE_IDLE_RELEASE_ID {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_ZOOM_STAGE_IDLE_RELEASE_ID);
                }
                if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                    on_pin_zoom_stage_idle_release(pin_id);
                }
                return LRESULT(0);
            }
            if wparam.0 == TIMER_RESIZE_PACE_ID {
                let pending = PIN_RESIZE_PACER.with(|cell| {
                    let mut st = cell.borrow_mut();
                    st.timer_armed = false;
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_RESIZE_PACE_ID);
                    }
                    let p = st.pending.take();
                    if p.is_some() {
                        st.last_resize_start = Some(Instant::now());
                    }
                    p
                });
                if let Some((pid, drag, next_scale)) = pending {
                    apply_pin_resize_drag_scale(pid, drag, next_scale, false);
                }
                return LRESULT(0);
            }
            if wparam.0 == TIMER_FOLD_PEEK_ID
                && let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd)
            {
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let mut rc = RECT::default();
                let inside = unsafe { GetWindowRect(hwnd, &mut rc).is_ok() }
                    && pt.x >= rc.left
                    && pt.x <= rc.right
                    && pt.y >= rc.top
                    && pt.y <= rc.bottom;
                update_pin_fold_peek_hover(pin_id, inside);
                if !inside {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_FOLD_PEEK_ID);
                    }
                }
            } else if wparam.0 == TIMER_HUD_EXPIRE_ID
                && let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd)
            {
                if expire_pin_hud_if_due(pin_id) {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_HUD_EXPIRE_ID);
                    }
                }
            } else if wparam.0 == TIMER_HOVER_BRIDGE_ID
                && let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd)
            {
                let mut pt = POINT::default();
                let cursor = if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    (pt.x, pt.y)
                } else {
                    (i32::MIN / 2, i32::MIN / 2)
                };
                if !tick_pin_hover_bridge(pin_id, cursor) {
                    unsafe {
                        let _ = KillTimer(Some(hwnd), TIMER_HOVER_BRIDGE_ID);
                    }
                }
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_FOLD_PEEK_ID);
                }
                update_pin_fold_peek_hover(pin_id, false);
                arm_pin_hover_bridge_timer(hwnd.0 as usize);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let mut cur_screen = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cur_screen) };
            let dpi_scale =
                compute_effective_ui_scale_for_point((cur_screen.x, cur_screen.y)).clamp(1.0, 4.0);

            // 必须先提取并消费 pointer_state，再调 ReleaseCapture()：
            // 否则 Win32 同步派发 WM_CAPTURECHANGED 会先清空 dragging/resizing/started_on_canvas！
            let (
                ended_drag,
                ended_resize,
                ended_crop,
                moved_beyond,
                started_on_canvas,
                had_sel_on_press,
                was_resizing,
            ) = {
                if let Ok(mut p) = pointer_state().lock() {
                    let moved = p.drag_moved_beyond
                        || has_exceeded_pin_drag_threshold(
                            PointI::new(p.start_cursor.0, p.start_cursor.1),
                            PointI::new(cur_screen.x, cur_screen.y),
                            dpi_scale,
                        );
                    let res = (
                        p.dragging_pin_id,
                        (p.resizing_pin_id != 0 && p.resize_drag.has_resized)
                            .then_some((p.resizing_pin_id, p.resize_drag)),
                        p.cropping_pin_id,
                        moved,
                        p.started_on_canvas,
                        p.had_selection_on_press,
                        p.was_resizing,
                    );
                    p.clear_left_ops();
                    res
                } else {
                    (0, None, 0, false, false, false, false)
                }
            };
            unsafe {
                let _ = ReleaseCapture();
            }

            let pending_resize_scale = PIN_RESIZE_PACER.with(|c| c.borrow().pending.map(|(_, _, sc)| sc));
            clear_pin_resize_pacer(hwnd);
            if let Some((pid, drag)) = ended_resize {
                let cur_scale = pending_resize_scale.or_else(|| {
                    pin_registry()
                        .lock()
                        .ok()
                        .and_then(|r| r.instances.get(&pid).map(|i| i.zoom_scale))
                });
                if let Some(sc) = cur_scale {
                    apply_pin_resize_drag_scale(pid, drag, sc, true);
                }
                return LRESULT(0);
            }
            if ended_crop != 0 {
                if let Ok(mut reg) = pin_registry().lock()
                    && let Some(inst) = reg.instances.get_mut(&ended_crop)
                {
                    inst.crop_dragging = false;
                }
                return LRESULT(0);
            }
            if ended_drag != 0 && moved_beyond {
                finalize_pin_drag_visuals_after_move(ended_drag);
                handle_pin_drag_end(ended_drag);
            }
            // Click 模式下干净单击空白画布松手 -> 双向切换悬浮工具栏显隐
            if started_on_canvas && let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let click_input = pin_registry().lock().ok().and_then(|r| {
                    let inst = r.instances.get(&pin_id)?;
                    Some(PinCanvasClickReleaseInput {
                        trigger_mode: inst.toolbar_trigger_mode,
                        is_folded: inst.collapsed,
                        is_crop_mode: inst.crop_mode,
                        is_editing_text_replace: inst.text_replace_mode,
                        moved_beyond_threshold: moved_beyond,
                        was_resizing,
                        hit_interactive_button: false,
                        had_selection_on_press: had_sel_on_press,
                        has_text_selection_now: !inst.ocr_selected_text.is_empty(),
                    })
                });
                if let Some(inp) = click_input
                    && resolve_pin_canvas_click_release(inp)
                        == PinCanvasClickReleaseAction::ToggleClickToolbar
                {
                    let _ = toggle_pin_click_toolbar(pin_id);
                }
            }
            LRESULT(0)
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            clear_pin_resize_pacer(hwnd);
            if let Ok(mut p) = pointer_state().lock() {
                p.clear_left_ops();
                p.pending_right_drag_pin_id = 0;
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                dismiss_pin_click_toolbar(pin_id);

                // 1) 裁剪态双击裁剪区内部 -> 立即提交局部裁剪
                let in_crop_box = pin_registry()
                    .lock()
                    .ok()
                    .and_then(|r| {
                        let i = r.instances.get(&pin_id)?;
                        if !i.crop_mode {
                            return None;
                        }
                        let (s, e) = (i.crop_client_start?, i.crop_client_end?);
                        let l = s.0.min(e.0);
                        let r_x = s.0.max(e.0);
                        let t = s.1.min(e.1);
                        let b = s.1.max(e.1);
                        Some(r_x - l >= 4 && b - t >= 4 && cx >= l && cx <= r_x && cy >= t && cy <= b)
                    })
                    .unwrap_or(false);
                if in_crop_box {
                    let _ = commit_pin_crop(pin_id);
                    return LRESULT(0);
                }

                // 2) 原位改字态双击文字行
                if begin_pin_text_replace_edit_at_client_pt(pin_id, cx, cy) {
                    return LRESULT(0);
                }

                // 3) 展开态命中已识别文字热区（且双击动作非 Close）-> 双击精准选词
                let allow_dbl_word_sel = pin_registry()
                    .lock()
                    .ok()
                    .and_then(|r| {
                        let i = r.instances.get(&pin_id)?;
                        Some(
                            !i.collapsed
                                && !i.ocr_lines.is_empty()
                                && !matches!(i.double_click_action, PinDoubleClickAction::Close),
                        )
                    })
                    .unwrap_or(false);
                if allow_dbl_word_sel && select_pin_ocr_word_at_client_pt(pin_id, cx, cy) {
                    return LRESULT(0);
                }

                // 4) 常规可配置双击动作
                handle_pin_double_click(pin_id);
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                handle_pin_middle_click(pin_id);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            let consumed = pointer_state()
                .lock()
                .ok()
                .map(|mut p| {
                    p.pending_right_drag_pin_id = 0;
                    let c = p.right_drag_consumed;
                    p.right_drag_consumed = false;
                    c
                })
                .unwrap_or(false);
            unsafe {
                let _ = ReleaseCapture();
            }
            if consumed {
                return LRESULT(0);
            }
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                focus_pin_window(hwnd);
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                if let Ok(mut reg) = pin_registry().lock()
                    && let Some(inst) = reg.instances.get_mut(&pin_id)
                {
                    inst.last_right_click_client_pt = Some((cx, cy));
                }
                open_pin_context_menu(pin_id, pt.x, pt.y);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                // 合批队列中连续积压的同修饰键 WM_MOUSEWHEEL，并用异步物理键态精准识别非焦点悬停 Alt/Ctrl/Shift
                let (total_delta, mods, cursor_pt) =
                    coalesce_pin_wheel_messages(hwnd, wparam, lparam);
                if mods.ctrl || mods.shift {
                    handle_pin_opacity_wheel_fine(
                        pin_id,
                        total_delta.clamp(i16::MIN as i32, i16::MAX as i32) as i16,
                        mods.alt,
                    );
                } else {
                    handle_pin_zoom_wheel_coalesced(pin_id, total_delta, mods.alt, Some(cursor_pt));
                }
                if mods.alt {
                    emit_alt_menu_neutralize_pulse();
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            sync_pin_ime_state(hwnd, allow_text, false);
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let vk = resolve_pin_shortcut_vk(hwnd, wparam.0 as u16, lparam.0, allow_text);
                let ctrl = is_vk_down(VK_CONTROL.0);
                let shift = is_vk_down(VK_SHIFT.0);
                let alt = msg == WM_SYSKEYDOWN || is_vk_down(VK_MENU.0);

                // 局部裁剪模态键盘优先拦截：Enter 确认，Esc / K 取消
                let in_crop = pin_registry()
                    .lock()
                    .ok()
                    .and_then(|r| r.instances.get(&pin_id).map(|i| i.crop_mode))
                    .unwrap_or(false);
                if in_crop {
                    if vk == VK_RETURN.0 {
                        let _ = commit_pin_crop(pin_id);
                        return LRESULT(0);
                    }
                    if vk == VK_ESCAPE.0 || (!ctrl && !alt && !shift && vk == b'K' as u16) {
                        cancel_pin_crop_mode(pin_id);
                        return LRESULT(0);
                    }
                    return LRESULT(0);
                }

                if !ctrl && !alt && !shift && vk == VK_F2.0 {
                    dismiss_pin_click_toolbar(pin_id);
                    handle_pin_f2_shortcut(pin_id);
                    return LRESULT(0);
                }
                let has_text_ctx = {
                    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    reg.instances
                        .get(&pin_id)
                        .is_some_and(|i| i.ocr_selection_mode || !i.ocr_selected_text.is_empty())
                };
                let decision = resolve_pin_key_down(vk, ctrl, shift, alt, has_text_ctx);
                match decision.action {
                    PinShortcutAction::EscapeOrClose => {
                        let esc_action = {
                            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                            reg.instances.get(&pin_id).map(|inst| {
                                (
                                    inst.text_replace_mode,
                                    resolve_pin_escape_action(
                                        !inst.ocr_selected_text.is_empty(),
                                        inst.ocr_selection_mode,
                                        inst.click_toolbar_pinned,
                                    ),
                                )
                            })
                        };
                        match esc_action {
                            Some((true, _)) => {
                                crate::capture::pin_windows::cancel_pin_text_replace(pin_id);
                            }
                            Some((_, PinEscapeAction::ClearTextSelection)) => {
                                let mut reg =
                                    pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                                    inst.ocr_selected_rects.clear();
                                    inst.ocr_selected_text.clear();
                                    let _ = sync_pin_main_window(inst, false);
                                    if inst.floating_bar.visible {
                                        let _ = sync_pin_floating_bar(inst);
                                    }
                                }
                            }
                            Some((_, PinEscapeAction::ExitTextSelectionMode)) => {
                                toggle_pin_ocr_mode(pin_id);
                            }
                            _ => {
                                let _ = close_pin_window(pin_id);
                            }
                        }
                    }
                    PinShortcutAction::ClosePin => {
                        let _ = close_pin_window(pin_id);
                    }
                    PinShortcutAction::EditMarkup => handle_pin_edit_shortcut(pin_id),
                    PinShortcutAction::StartCropMode => start_pin_crop_mode(pin_id),
                    PinShortcutAction::PickPixelColor => {
                        let mut pt = POINT::default();
                        let mut wr = RECT::default();
                        let sample_pt = if unsafe {
                            GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut wr).is_ok()
                        } && pt.x >= wr.left
                            && pt.x < wr.right
                            && pt.y >= wr.top
                            && pt.y < wr.bottom
                        {
                            (pt.x - wr.left, pt.y - wr.top)
                        } else {
                            ((wr.right - wr.left) / 2, (wr.bottom - wr.top) / 2)
                        };
                        let _ = pick_pin_color_at_client_point(
                            pin_id,
                            sample_pt,
                            decision.complementary_color_format,
                        );
                    }
                    PinShortcutAction::UndoPinMarkup => undo_pin_markup(pin_id),
                    PinShortcutAction::RedoPinMarkup => redo_pin_markup(pin_id),
                    PinShortcutAction::InvertColors => toggle_pin_invert(pin_id),
                    PinShortcutAction::ToggleGrayscale => toggle_pin_grayscale(pin_id),
                    PinShortcutAction::ToggleFold => toggle_pin_fold(pin_id),
                    PinShortcutAction::ToggleClickThrough => toggle_pin_click_through(pin_id),
                    PinShortcutAction::ToggleAlwaysOnTop => toggle_pin_always_on_top(pin_id),
                    PinShortcutAction::ToggleBorderlessPure => toggle_pin_border_chrome(pin_id),
                    PinShortcutAction::ToggleGifPlayback => {
                        let _ = toggle_pin_gif_playback(pin_id);
                    }
                    PinShortcutAction::RotateClockwise90 => rotate_pin_cw(pin_id),
                    PinShortcutAction::RotateCounterClockwise90 => rotate_pin_ccw(pin_id),
                    PinShortcutAction::FlipHorizontal => flip_pin_horizontal(pin_id),
                    PinShortcutAction::FlipVertical => flip_pin_vertical(pin_id),
                    PinShortcutAction::SetOpacity => set_pin_opacity(pin_id, decision.opacity_value),
                    PinShortcutAction::AdjustOpacity => {
                        adjust_pin_opacity_by_delta(pin_id, decision.opacity_delta);
                    }
                    PinShortcutAction::ResetScaleAndOpacity => {
                        reset_pin_scale(pin_id);
                        set_pin_opacity(pin_id, 1.0);
                    }
                    PinShortcutAction::ZoomIn | PinShortcutAction::ZoomOut => {
                        adjust_pin_zoom_by_factor(pin_id, decision.scale_factor);
                    }
                    PinShortcutAction::Nudge => {
                        nudge_pin_position(pin_id, decision.nudge_dx, decision.nudge_dy);
                    }
                    PinShortcutAction::CopySelectedOrImage => {
                        let _ = copy_pin_ocr_or_image(pin_id);
                    }
                    PinShortcutAction::CopyAllText => {
                        let _ = copy_all_pin_ocr_text(pin_id);
                    }
                    PinShortcutAction::SelectAllText => select_all_pin_ocr_text(pin_id),
                    PinShortcutAction::PasteHistoryOrClipboard => {
                        paste_pin_history_or_clipboard(pin_id);
                    }
                    PinShortcutAction::HistoryPrev => navigate_pin_history(pin_id, -1),
                    PinShortcutAction::HistoryNext => navigate_pin_history(pin_id, 1),
                    PinShortcutAction::ExtractText => toggle_pin_ocr_mode(pin_id),
                    PinShortcutAction::TranslateInPlace => {
                        start_pin_inplace_translate(pin_id, None);
                    }
                    PinShortcutAction::ToggleTranslationOverlay => {
                        let _ = toggle_pin_translation_overlay(pin_id);
                    }
                    PinShortcutAction::AnnotateSelectedHighlight => {
                        annotate_pin_selected_text(pin_id, "highlight");
                    }
                    PinShortcutAction::AnnotateSelectedWavy => {
                        annotate_pin_selected_text(pin_id, "wavy");
                    }
                    PinShortcutAction::AnnotateSelectedUnderline => {
                        annotate_pin_selected_text(pin_id, "underline");
                    }
                    PinShortcutAction::SaveImage => save_pin_image_with_dialog(pin_id),
                    PinShortcutAction::AssignOrToggleGroup => {
                        assign_pin_to_group(pin_id, decision.group_index);
                    }
                    PinShortcutAction::RemoveFromGroup => assign_pin_to_group(pin_id, 0),
                    PinShortcutAction::AutoGroupUngrouped => auto_group_ungrouped_pins(pin_id),
                    PinShortcutAction::FilterByGroup => {
                        set_global_group_filter(decision.group_index);
                    }
                    PinShortcutAction::ShowAllGroups => set_global_group_filter(-1),
                    PinShortcutAction::None => {}
                }
            }
            LRESULT(0)
        }
        WM_APP_PIN_OCR_DONE => {
            let pin_id = wparam.0 as u64;
            consume_pending_pin_ocr(pin_id);
            LRESULT(0)
        }
        WM_APP_PIN_TRANSLATE_DONE => {
            let pin_id = wparam.0 as u64;
            consume_pending_pin_translate(pin_id);
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let _ = close_pin_window(pin_id);
            } else {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            clear_pin_resize_pacer(hwnd);
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                cleanup_pin_zoom_resources(pin_id, hwnd.0 as usize);
            }
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_FOLD_PEEK_ID);
                let _ = KillTimer(Some(hwnd), TIMER_HUD_EXPIRE_ID);
                let _ = KillTimer(Some(hwnd), TIMER_HOVER_BRIDGE_ID);
                let _ = KillTimer(Some(hwnd), TIMER_ZOOM_REFINE_ID);
                let _ = KillTimer(Some(hwnd), TIMER_ZOOM_STAGE_IDLE_RELEASE_ID);
            }
            clear_pin_ime_cache_for_hwnd(hwnd);
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
