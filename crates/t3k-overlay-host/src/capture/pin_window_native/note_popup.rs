//! 贴图备注字幕条、F2 原生编辑弹窗与原位改字行内编辑窗 (`pin_window_native/note_popup.rs`)。
//!
//! 关键修复与红线：
//! - `Tools3000_PinNoteCaptionWindow`：`WS_EX_NOACTIVATE` + `WDA_EXCLUDEFROMCAPTURE`；
//! - `Tools3000_PinNotePopup`：严禁 `ULW_ALPHA`，补齐 `WM_COMMAND (EN_CHANGE)` 实时刷新清空按钮状态，
//!   完整拦截 `SC_KEYMENU`/`SC_CONTEXTHELP`/`WM_HELP`；
//! - `Tools3000_PinTextReplaceEditPopup`：点击原位改字高亮行后弹出真实原生 `"EDIT"` 行内编辑窗，
//!   回车直接闭环调用 `apply_pin_text_replace_on_line`。

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};

use t3k_capture_pin::{compute_note_caption_placement, compute_note_popup_smart_placement};
use t3k_graphics::{ButtonPillState, ColorF, RectF, RectI, VectorIconId, draw_button_pill};
use t3k_window_manager::core::win_utils::to_wide;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS, CreateFontW, CreateSolidBrush,
    DEFAULT_CHARSET, DEFAULT_PITCH, DeleteObject, EndPaint, FF_SWISS, HBRUSH, HDC, HFONT,
    InvalidateRect, OUT_TT_PRECIS, PAINTSTRUCT, SetBkColor, SetTextColor,
};
use windows::Win32::UI::Controls::{EM_SETSEL, WM_MOUSELEAVE};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_ESCAPE, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, DefWindowProcW, EN_CHANGE, ES_AUTOHSCROLL, ES_LEFT,
    GWLP_USERDATA, GWLP_WNDPROC, GetClientRect, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowTextW, HMENU, IDC_ARROW, IDC_HAND, MoveWindow, PostMessageW, SW_HIDE, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
    SetWindowTextW, ShowWindow, WA_INACTIVE, WINDOW_EX_STYLE, WINDOW_STYLE, WM_ACTIVATE, WM_CHAR,
    WM_CLOSE, WM_COMMAND, WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETFONT, WM_SETFOCUS, WNDPROC, WS_CHILD,
    WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::PCWSTR;

use super::{
    CLASS_PIN_NOTE_CAPTION, CLASS_PIN_NOTE_POPUP, CLASS_PIN_TEXT_REPLACE_POPUP, PinBatchRestoreCtx,
    filter_pin_window_sys_help, lookup_pin_id_by_hwnd, register_hwnd_pin_id,
    unregister_hwnd_pin_id,
};
use crate::capture::pin_windows::{
    PinHostInstance, apply_pin_text_replace_on_line, cancel_pin_text_replace,
    handle_pin_f2_shortcut, handle_pin_note_commit, hide_pin_note_popup_by_id, pin_registry,
    query_work_area_for_rect,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, compute_effective_ui_scale_for_point,
    draw_themed_card_with_backdrop_d2d, draw_themed_text_d2d, draw_themed_text_with_options_d2d,
    ensure_class_registered, ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    now_epoch_ms, present_layered_glass_d2d_window, render_vector_icon_d2d, to_wide_null,
    with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{
    HwndRenderSurface, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect,
};
use crate::theme_sync::{
    OverlayThemeHub, apply_overlay_rounded_corners, handle_overlay_nc_message,
};

const POPUP_LOGICAL_W: f32 = 408.0;
const POPUP_LOGICAL_H: f32 = 112.0;
const POPUP_GAP_DIP: i32 = 10;
const NOTE_EDIT_CTRL_ID: usize = 1001;
const TR_EDIT_CTRL_ID: usize = 1002;
const WM_APP_DEFERRED_CAPTION_D2D: u32 = 0x8000 + 0x251;

#[derive(Clone, PartialEq, Eq)]
struct NoteCaptionSyncKey {
    hwnd_raw: usize,
    rect: RectI,
    caption: String,
    scale_bits: u32,
}

fn note_caption_last_sync_map() -> &'static Mutex<HashMap<u64, NoteCaptionSyncKey>> {
    static MAP: OnceLock<Mutex<HashMap<u64, NoteCaptionSyncKey>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

/// 清除指定贴图的备注字幕同步去重快照（隐藏、销毁或零重绘移窗时调用）。
pub(crate) fn clear_pin_note_caption_sync_cache(pin_id: u64) {
    if let Ok(mut g) = note_caption_last_sync_map().lock() {
        g.remove(&pin_id);
    }
}

/// 记录刚完成的备注字幕渲染快照，供 `sync_pin_note_caption_window_fast` 跳过同帧重复二次同步。
fn record_pin_note_caption_sync(pin_id: u64, key: NoteCaptionSyncKey) {
    if let Ok(mut g) = note_caption_last_sync_map().lock() {
        g.insert(pin_id, key);
    }
}

/// 判定快速字幕同步是否与刚落盘的完整同步完全一致（同句柄、同坐标、同文案、同缩放），命中即零开销跳过。
pub(crate) fn is_pin_note_caption_sync_redundant(
    pin_id: u64,
    hwnd_raw: usize,
    rect: RectI,
    caption: &str,
    ui_scale: f32,
) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    let scale_bits = ui_scale.to_bits();
    note_caption_last_sync_map()
        .lock()
        .ok()
        .and_then(|g| g.get(&pin_id).cloned())
        .is_some_and(|prev| {
            prev.hwnd_raw == hwnd_raw
                && prev.rect == rect
                && prev.caption == caption
                && prev.scale_bits == scale_bits
        })
}

/// 标记备注编辑弹窗已在代码侧关闭，阻止 `ShowWindow(SW_HIDE)` -> `WM_ACTIVATE(WA_INACTIVE)` 误触发二次空提交。
pub fn mark_pin_note_popup_closed(popup_hwnd_raw: usize) {
    if popup_hwnd_raw != 0
        && let Ok(mut map) = note_popup_states().lock()
        && let Some(st) = map.get_mut(&(popup_hwnd_raw as isize))
    {
        st.open = false;
    }
}

#[derive(Default)]
struct NotePopupUiState {
    edit_hwnd: isize,
    edit_font: isize,
    bg_brush: isize,
    bg_brush_rgb: u32,
    pin_id: u64,
    ui_scale: f32,
    open: bool,
    opened_tick_ms: u64,
    hovered_confirm: bool,
    hovered_clear: bool,
    pressed_confirm: bool,
    pressed_clear: bool,
}

fn note_popup_states() -> &'static Mutex<HashMap<isize, NotePopupUiState>> {
    static MAP: OnceLock<Mutex<HashMap<isize, NotePopupUiState>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

#[derive(Default)]
struct TextReplacePopupState {
    edit_hwnd: isize,
    edit_font: isize,
    bg_brush: isize,
    bg_brush_rgb: u32,
    pin_id: u64,
    line_idx: usize,
    open: bool,
}

fn text_replace_popup_states() -> &'static Mutex<HashMap<isize, TextReplacePopupState>> {
    static MAP: OnceLock<Mutex<HashMap<isize, TextReplacePopupState>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

thread_local! {
    static NOTE_POPUP_SURFACES: RefCell<HashMap<isize, HwndRenderSurface>> = RefCell::new(HashMap::new());
}

static ORIG_EDIT_PROC: AtomicIsize = AtomicIsize::new(0);
static ORIG_TR_EDIT_PROC: AtomicIsize = AtomicIsize::new(0);

#[derive(Clone, Copy)]
struct PopupLayoutRects {
    header_icon: RectF,
    title_rect: RectF,
    input_box: RectF,
    clear_btn: RectF,
    confirm_btn: RectF,
    footer_rect: RectF,
}

fn compute_note_popup_layout(w: f32, h: f32, s: f32, rtl: bool) -> PopupLayoutRects {
    let pad = 14.0 * s;
    let header_h = 22.0 * s;
    let input_h = 38.0 * s;
    let confirm_w = 38.0 * s;
    let clear_sz = 22.0 * s;
    let gap = 8.0 * s;
    let header_top = 12.0 * s;
    let icon_sz = 16.0 * s;

    let (header_icon, title_rect) = if rtl {
        let ir = RectF::new(
            w - pad - icon_sz,
            header_top + (header_h - icon_sz) * 0.5,
            w - pad,
            header_top + (header_h + icon_sz) * 0.5,
        );
        let tr = RectF::new(pad, header_top, ir.left - 6.0 * s, header_top + header_h);
        (ir, tr)
    } else {
        let ir = RectF::new(
            pad,
            header_top + (header_h - icon_sz) * 0.5,
            pad + icon_sz,
            header_top + (header_h + icon_sz) * 0.5,
        );
        let tr = RectF::new(ir.right + 6.0 * s, header_top, w - pad, header_top + header_h);
        (ir, tr)
    };

    let input_top = header_top + header_h + 8.0 * s;
    let (confirm_btn, input_box, clear_btn) = if rtl {
        let cb = RectF::new(pad, input_top, pad + confirm_w, input_top + input_h);
        let ib = RectF::new(cb.right + gap, input_top, w - pad, input_top + input_h);
        let cl = RectF::new(
            ib.left + 7.0 * s,
            input_top + (input_h - clear_sz) * 0.5,
            ib.left + 7.0 * s + clear_sz,
            input_top + (input_h + clear_sz) * 0.5,
        );
        (cb, ib, cl)
    } else {
        let cb = RectF::new(w - pad - confirm_w, input_top, w - pad, input_top + input_h);
        let ib = RectF::new(pad, input_top, cb.left - gap, input_top + input_h);
        let cl = RectF::new(
            ib.right - 7.0 * s - clear_sz,
            input_top + (input_h - clear_sz) * 0.5,
            ib.right - 7.0 * s,
            input_top + (input_h + clear_sz) * 0.5,
        );
        (cb, ib, cl)
    };

    let footer_top = input_top + input_h + 7.0 * s;
    let footer_rect = RectF::new(pad, footer_top, w - pad, (footer_top + 16.0 * s).max(h - 8.0 * s));

    PopupLayoutRects {
        header_icon,
        title_rect,
        input_box,
        clear_btn,
        confirm_btn,
        footer_rect,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_note_caption_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    style: t3k_graphics::FloatingOverlayStyle,
    bg_ctx: Option<&t3k_graphics::GlassBackdropContext>,
    w: f32,
    h: f32,
    ui_scale: f32,
    rtl: bool,
    text: &str,
) {
    draw_themed_card_with_backdrop_d2d(rt, w, h, 8.0 * ui_scale, palette, style, bg_ctx);
    let icon_sz = 14.0 * ui_scale;
    let pad = 10.0 * ui_scale;
    let icon_rc = if rtl {
        RectF::new(w - pad - icon_sz, (h - icon_sz) * 0.5, w - pad, (h + icon_sz) * 0.5)
    } else {
        RectF::new(pad, (h - icon_sz) * 0.5, pad + icon_sz, (h + icon_sz) * 0.5)
    };
    render_vector_icon_d2d(
        gfx,
        rt,
        VectorIconId::ActionNote,
        icon_rc,
        palette.accent,
        Some(1.5 * ui_scale),
    );

    let text_rc = if rtl {
        RectF::new(pad, 2.0 * ui_scale, icon_rc.left - 6.0 * ui_scale, h - 2.0 * ui_scale)
    } else {
        RectF::new(icon_rc.right + 6.0 * ui_scale, 2.0 * ui_scale, w - pad, h - 2.0 * ui_scale)
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        text,
        text_rc,
        palette.primary_text,
        12.0 * ui_scale,
        TextWeight::Medium,
        if rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
        &TextDrawOptions {
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );
}

/// 同步贴图正下方独立微晶备注字幕胶囊 `Tools3000_PinNoteCaptionWindow`（`WS_EX_NOACTIVATE`）。
pub fn sync_pin_note_caption_window(inst: &mut PinHostInstance) -> Result<(), String> {
    sync_pin_note_caption_window_ex(inst, true)
}

pub fn sync_pin_note_caption_window_ex(
    inst: &mut PinHostInstance,
    capture_backdrop: bool,
) -> Result<(), String> {
    if !inst.note_caption.visible
        || inst.note_caption.caption.trim().is_empty()
        || inst.collapsed
        || inst.all_hidden
    {
        clear_pin_note_caption_sync_cache(inst.pin_id);
        hide_native_window(
            &format!("pin_caption_{}", inst.pin_id),
            inst.note_caption.hwnd_raw,
        );
        return Ok(());
    }

    let ui_scale = compute_effective_ui_scale_for_point((
        inst.rect.left + inst.rect.width() / 2,
        inst.rect.bottom,
    ))
    .clamp(1.0, 2.5);
    let cap_w = inst
        .rect
        .width()
        .clamp((156.0 * ui_scale).round() as i32, (420.0 * ui_scale).round() as i32);
    let cap_h = (30.0 * ui_scale).round() as i32;
    let work = query_work_area_for_rect(inst.rect);
    let avoid = if inst.floating_bar.visible && inst.floating_bar.anchor_rect.top >= inst.rect.bottom
    {
        Some(inst.floating_bar.anchor_rect)
    } else {
        None
    };
    let rect = compute_note_caption_placement(inst.rect, work, avoid, cap_w, cap_h, 6);
    inst.note_caption.rect = rect;

    let hwnd = ensure_layered_popup_window(
        &mut inst.note_caption.hwnd_raw,
        CLASS_PIN_NOTE_CAPTION,
        "Tools3000 Pin Note Caption",
        Some(pin_note_caption_wnd_proc),
        IDC_HAND,
        rect,
        false,
        true,
        true,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = if capture_backdrop {
        Some(make_backdrop_query(rect, &snap))
    } else {
        None
    };
    let text = inst.note_caption.caption.clone();
    let rtl = OverlayI18n::global().is_rtl();

    let res = present_layered_glass_d2d_window(
        &format!("pin_caption_{}", inst.pin_id),
        hwnd,
        rect,
        8,
        248,
        true,
        bq.as_ref(),
        |gfx, rt, palette, style, bg_ctx| {
            let w = cap_w as f32;
            let h = cap_h as f32;
            draw_pin_note_caption_scene_d2d(
                gfx, rt, palette, style, bg_ctx, w, h, ui_scale, rtl, &text,
            );
        },
    );
    if res.is_ok() {
        record_pin_note_caption_sync(
            inst.pin_id,
            NoteCaptionSyncKey {
                hwnd_raw: inst.note_caption.hwnd_raw,
                rect,
                caption: text,
                scale_bits: ui_scale.to_bits(),
            },
        );
    }
    res
}

pub fn sync_pin_note_caption_window_fast(inst: &mut PinHostInstance) -> Result<(), String> {
    sync_pin_note_caption_window_fast_with_work(inst, None)
}

pub(crate) fn sync_pin_note_caption_window_fast_with_work(
    inst: &mut PinHostInstance,
    work_override: Option<RectI>,
) -> Result<(), String> {
    if !inst.note_caption.visible
        || inst.note_caption.caption.trim().is_empty()
        || inst.collapsed
        || inst.all_hidden
    {
        clear_pin_note_caption_sync_cache(inst.pin_id);
        hide_native_window(
            &format!("pin_caption_{}", inst.pin_id),
            inst.note_caption.hwnd_raw,
        );
        return Ok(());
    }
    let ui_scale = compute_effective_ui_scale_for_point((
        inst.rect.left + inst.rect.width() / 2,
        inst.rect.bottom,
    ))
    .clamp(1.0, 2.5);
    let cap_w = inst
        .rect
        .width()
        .clamp((156.0 * ui_scale).round() as i32, (420.0 * ui_scale).round() as i32);
    let cap_h = (30.0 * ui_scale).round() as i32;
    let work = work_override.unwrap_or_else(|| query_work_area_for_rect(inst.rect));
    let avoid = if inst.floating_bar.visible && inst.floating_bar.anchor_rect.top >= inst.rect.bottom
    {
        Some(inst.floating_bar.anchor_rect)
    } else {
        None
    };
    let rect = compute_note_caption_placement(inst.rect, work, avoid, cap_w, cap_h, 6);
    if is_pin_note_caption_sync_redundant(
        inst.pin_id,
        inst.note_caption.hwnd_raw,
        rect,
        &inst.note_caption.caption,
        ui_scale,
    ) {
        inst.note_caption.rect = rect;
        return Ok(());
    }
    inst.note_caption.rect = rect;

    let hwnd = ensure_layered_popup_window(
        &mut inst.note_caption.hwnd_raw,
        CLASS_PIN_NOTE_CAPTION,
        "Tools3000 Pin Note Caption",
        Some(pin_note_caption_wnd_proc),
        IDC_HAND,
        rect,
        false,
        true,
        true,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED_CAPTION_D2D, WPARAM(0), LPARAM(0));
    }
    Ok(())
}

pub(crate) fn sync_pin_note_caption_window_fast_batch_ctx(
    inst: &mut PinHostInstance,
    work_override: Option<RectI>,
    ctx: &mut PinBatchRestoreCtx,
) -> Result<(), String> {
    if !inst.note_caption.visible
        || inst.note_caption.caption.trim().is_empty()
        || inst.collapsed
        || inst.all_hidden
    {
        hide_native_window(
            &format!("pin_caption_{}", inst.pin_id),
            inst.note_caption.hwnd_raw,
        );
        return Ok(());
    }
    let cap_w = inst.rect.width().clamp(156, 420);
    let cap_h = 30;
    let work = work_override.unwrap_or_else(|| query_work_area_for_rect(inst.rect));
    let rect = compute_note_caption_placement(inst.rect, work, None, cap_w, cap_h, 6);
    inst.note_caption.rect = rect;

    // 建窗阶段窗体尚未 UpdateLayeredWindow/ShowWindow（完全不可见），跳过同步 DWM SetWindowDisplayAffinity 跨进程往返；
    // 紧随投递的 WM_APP_DEFERRED_CAPTION_D2D -> sync_pin_note_caption_window_ex 将在首次上屏前自动补齐 WDA_EXCLUDEFROMCAPTURE。
    let hwnd = ctx.ensure_window(
        1,
        &mut inst.note_caption.hwnd_raw,
        rect,
        false,
        false,
        inst.pin_id,
        inst.hwnd_raw,
    )?;

    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED_CAPTION_D2D, WPARAM(0), LPARAM(0));
    }
    Ok(())
}

/// 准备并渲染备注编辑弹出框 `Tools3000_PinNotePopup`（纯锁内布局与建窗，严禁持锁激活抢焦）。
/// 返回 `(popup_hwnd_raw, edit_hwnd_raw, hide_floating_bar_raw)`，供调用方在释放 `pin_registry()` 锁后再激活/藏窗。
pub fn prepare_pin_note_popup_window(
    inst: &mut PinHostInstance,
) -> Result<(usize, usize, usize), String> {
    inst.floating_bar.visible = false;
    let hide_bar_raw = inst.floating_bar.hwnd_raw;

    let ui_scale = compute_effective_ui_scale_for_point((
        inst.rect.left + inst.rect.width() / 2,
        inst.rect.top + inst.rect.height() / 2,
    ))
    .clamp(1.0, 2.5);
    let w = (POPUP_LOGICAL_W * ui_scale).round() as i32;
    let h = (POPUP_LOGICAL_H * ui_scale).round() as i32;
    let work = query_work_area_for_rect(inst.rect);
    let gap = ((POPUP_GAP_DIP as f32) * ui_scale).round() as i32;
    let rect = compute_note_popup_smart_placement(inst.rect, work, None, w, h, gap);
    inst.note_popup.rect = rect;
    inst.note_popup.open = true;
    inst.note_popup.opened_tick_ms = now_epoch_ms();

    let hinst =
        ensure_class_registered(CLASS_PIN_NOTE_POPUP, Some(pin_note_popup_wnd_proc), IDC_ARROW)?;
    let existing = inst.note_popup.hwnd_raw;
    let hwnd = if existing != 0 {
        let hw = HWND(existing as *mut c_void);
        unsafe {
            let _ = SetWindowPos(
                hw,
                None,
                rect.left,
                rect.top,
                w,
                h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = MoveWindow(hw, rect.left, rect.top, w, h, true);
        }
        hw
    } else {
        let cls_w = to_wide_null(CLASS_PIN_NOTE_POPUP);
        let title_w = to_wide_null("Tools3000 Pin Note");
        let created = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP | WS_CLIPCHILDREN,
                rect.left,
                rect.top,
                w,
                h,
                None,
                None,
                Some(hinst),
                Some(inst.pin_id as *const c_void),
            )
        }
        .map_err(|e| format!("CreateWindowExW(PinNotePopup) failed: {e}"))?;
        inst.note_popup.hwnd_raw = created.0 as usize;
        created
    };
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let radius_px = (12.0 * ui_scale).round() as i32;
    let _ = apply_overlay_rounded_corners(hwnd, w, h, radius_px);

    let rtl = OverlayI18n::global().is_rtl();
    let layout = compute_note_popup_layout(w as f32, h as f32, ui_scale, rtl);
    let edit_hwnd = ensure_note_popup_edit_child(
        hwnd,
        inst.pin_id,
        layout,
        ui_scale,
        &inst.note_popup.draft_text,
    );

    if let Ok(mut map) = note_popup_states().lock() {
        let st = map.entry(hwnd.0 as isize).or_default();
        st.pin_id = inst.pin_id;
        st.ui_scale = ui_scale;
        st.edit_hwnd = edit_hwnd.0 as isize;
        st.open = true;
        st.opened_tick_ms = inst.note_popup.opened_tick_ms;
    }

    NOTE_POPUP_SURFACES.with(|cell| {
        let mut map = cell.borrow_mut();
        let surf = map
            .entry(hwnd.0 as isize)
            .or_insert_with(|| HwndRenderSurface::new(hwnd, w as u32, h as u32, 96));
        surf.resize(w as u32, h as u32, 96);
    });
    render_note_popup_d2d(hwnd);
    Ok((hwnd.0 as usize, edit_hwnd.0 as usize, hide_bar_raw))
}

/// 释锁后显现并聚焦备注编辑弹出框（避免持 `pin_registry` 锁时触发同步 `WM_KILLFOCUS`）。
pub fn activate_pin_note_popup_window(
    pin_id: u64,
    hwnd_raw: usize,
    edit_raw: usize,
    hide_bar_raw: usize,
) {
    if hide_bar_raw != 0 {
        hide_native_window(&format!("pin_bar_{pin_id}"), hide_bar_raw);
    }
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let edit_hwnd = HWND(edit_raw as *mut c_void);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = InvalidateRect(Some(hwnd), None, false);
        let _ = SetForegroundWindow(hwnd);
        if !edit_hwnd.0.is_null() {
            let _ = SetFocus(Some(edit_hwnd));
            let len = GetWindowTextLengthW(edit_hwnd) as isize;
            let _ = PostMessageW(Some(edit_hwnd), EM_SETSEL, WPARAM(len as usize), LPARAM(len));
        }
    }
}

/// 打开或更新带真实 `"EDIT"` 子控件的备注编辑弹出框 `Tools3000_PinNotePopup`（仅限锁外直接调用）。
#[allow(dead_code)]
pub fn show_pin_note_popup_window(inst: &mut PinHostInstance) -> Result<(), String> {
    let pin_id = inst.pin_id;
    let (hwnd_raw, edit_raw, hide_bar_raw) = prepare_pin_note_popup_window(inst)?;
    activate_pin_note_popup_window(pin_id, hwnd_raw, edit_raw, hide_bar_raw);
    Ok(())
}

fn input_slot_colors(is_dark: bool, high_contrast: bool) -> (ColorF, u32, u32) {
    if high_contrast {
        if is_dark {
            (ColorF::from_hex(0x000000, 1.0), 0x000000, 0xFFFFFF)
        } else {
            (ColorF::from_hex(0xFFFFFF, 1.0), 0xFFFFFF, 0x000000)
        }
    } else if is_dark {
        (ColorF::from_hex(0x13161D, 1.0), 0x1D1613, 0xF1F5F9)
    } else {
        (ColorF::from_hex(0xF8FAFC, 1.0), 0xFCFAF8, 0x0F172A)
    }
}

fn ensure_note_popup_edit_child(
    parent: HWND,
    pin_id: u64,
    layout: PopupLayoutRects,
    ui_scale: f32,
    initial_text: &str,
) -> HWND {
    let existing = note_popup_states()
        .lock()
        .ok()
        .and_then(|g| g.get(&(parent.0 as isize)).map(|s| HWND(s.edit_hwnd as *mut c_void)));
    let edit = existing.unwrap_or_default();

    let box_l = layout.input_box.left.round() as i32;
    let box_t = layout.input_box.top.round() as i32;
    let box_r = layout.input_box.right.round() as i32;
    let box_b = layout.input_box.bottom.round() as i32;
    let pad_l = (12.0 * ui_scale).round() as i32;
    let pad_r = (32.0 * ui_scale).round() as i32;
    let edit_w = ((box_r - box_l) - pad_l - pad_r).max(80);
    let edit_h = (20.0 * ui_scale).round().clamp(16.0, (box_b - box_t - 6).max(16) as f32) as i32;
    let edit_x = box_l + pad_l;
    let edit_y = box_t + ((box_b - box_t) - edit_h) / 2;

    if edit.0.is_null() {
        let cls_w = to_wide("EDIT");
        let init_w = to_wide(initial_text);
        let style = WINDOW_STYLE(
            WS_CHILD.0 | WS_VISIBLE.0 | (ES_LEFT as u32) | (ES_AUTOHSCROLL as u32),
        );
        let eh = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(init_w.as_ptr()),
                style,
                edit_x,
                edit_y,
                edit_w,
                edit_h,
                Some(parent),
                Some(HMENU(NOTE_EDIT_CTRL_ID as *mut c_void)),
                None,
                None,
            )
        }
        .unwrap_or_default();
        if !eh.0.is_null() {
            let prev = unsafe {
                SetWindowLongPtrW(
                    eh,
                    GWLP_WNDPROC,
                    pin_note_edit_subclass_proc as *const () as isize,
                )
            };
            if ORIG_EDIT_PROC.load(Ordering::Acquire) == 0 && prev != 0 {
                ORIG_EDIT_PROC.store(prev, Ordering::Release);
            }
            let fam_w = to_wide(OverlayI18n::global().preferred_font_family());
            let font_h = -((14.0 * ui_scale).round() as i32);
            let hfont: HFONT = unsafe {
                CreateFontW(
                    font_h,
                    0,
                    0,
                    0,
                    500,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_TT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                    PCWSTR(fam_w.as_ptr()),
                )
            };
            unsafe {
                SetWindowLongPtrW(eh, GWLP_USERDATA, parent.0 as isize);
                if !hfont.0.is_null() {
                    let _ = PostMessageW(Some(eh), WM_SETFONT, WPARAM(hfont.0 as usize), LPARAM(1));
                }
            }
            if let Ok(mut g) = note_popup_states().lock() {
                let st = g.entry(parent.0 as isize).or_default();
                st.edit_hwnd = eh.0 as isize;
                st.edit_font = hfont.0 as isize;
                st.pin_id = pin_id;
            }
        }
        eh
    } else {
        let wide = to_wide(initial_text);
        unsafe {
            let _ = SetWindowPos(
                edit,
                None,
                edit_x,
                edit_y,
                edit_w,
                edit_h,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            let _ = SetWindowTextW(edit, PCWSTR(wide.as_ptr()));
        }
        edit
    }
}

fn render_note_popup_d2d(hwnd: HWND) {
    let mut rc = RECT::default();
    if unsafe { GetClientRect(hwnd, &mut rc) }.is_err() {
        return;
    }
    let w = (rc.right - rc.left).max(1) as f32;
    let h = (rc.bottom - rc.top).max(1) as f32;

    let state = note_popup_states()
        .lock()
        .ok()
        .and_then(|g| {
            g.get(&(hwnd.0 as isize))
                .map(|s| (s.ui_scale, s.edit_hwnd, s.hovered_confirm, s.hovered_clear))
        })
        .unwrap_or((1.0, 0, false, false));
    let (ui_scale, edit_raw, hov_confirm, hov_clear) = state;
    let edit_hwnd = HWND(edit_raw as *mut c_void);
    let has_text = !edit_hwnd.0.is_null() && unsafe { GetWindowTextLengthW(edit_hwnd) > 0 };

    let snap = OverlayThemeHub::global().snapshot();
    let palette = OverlayThemeHub::global().current_palette();
    let rtl = OverlayI18n::global().is_rtl();
    let layout = compute_note_popup_layout(w, h, ui_scale, rtl);
    let i18n = OverlayI18n::global();
    let title = i18n.tr("贴图备注 (F2)", "Pin Note (F2)");
    let footer = i18n.tr("Enter 保存 · Esc 取消", "Enter Save · Esc Cancel");
    let (slot_col, _, _) = input_slot_colors(palette.is_dark, snap.capabilities.high_contrast);

    let _ = with_overlay_gfx(|gfx| {
        NOTE_POPUP_SURFACES.with(|cell| {
            let mut map = cell.borrow_mut();
            let surf = map
                .entry(hwnd.0 as isize)
                .or_insert_with(|| HwndRenderSurface::new(hwnd, w as u32, h as u32, 96));
            surf.resize(w as u32, h as u32, 96);
            let _ = surf.render(gfx, ui_scale, |rt, _brush, _epoch| {
                let bg_col = if snap.capabilities.high_contrast {
                    palette.panel_bg
                } else if palette.is_dark {
                    ColorF::from_hex(0x1E2129, 1.0)
                } else {
                    ColorF::from_hex(0xFFFFFF, 1.0)
                };
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) } {
                    unsafe {
                        rt.FillRectangle(&rect_f(0.0, 0.0, w, h), &br);
                    }
                }
                if let Ok(bd) =
                    unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_border), None) }
                {
                    unsafe {
                        rt.DrawRectangle(&rect_f(0.5, 0.5, w - 0.5, h - 0.5), &bd, 1.0, None);
                    }
                }

                render_vector_icon_d2d(
                    gfx,
                    rt,
                    VectorIconId::ActionNote,
                    layout.header_icon,
                    palette.accent,
                    Some(1.6 * ui_scale),
                );
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &title,
                    layout.title_rect,
                    palette.primary_text,
                    12.5 * ui_scale,
                    TextWeight::SemiBold,
                    if rtl { TextAlign::Trailing } else { TextAlign::Leading },
                    TextParaAlign::Center,
                );

                let ib = layout.input_box;
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(slot_col), None) }
                    && let Ok(bd) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                {
                    let rr =
                        rounded_rect(rect_f(ib.left, ib.top, ib.right, ib.bottom), 8.0 * ui_scale);
                    unsafe {
                        rt.FillRoundedRectangle(&rr, &br);
                        rt.DrawRoundedRectangle(&rr, &bd, 1.25 * ui_scale, None);
                    }
                }

                if has_text {
                    draw_button_pill(
                        rt,
                        layout.clear_btn,
                        5.0 * ui_scale,
                        &ButtonPillState {
                            is_hovered: hov_clear,
                            is_active: false,
                            is_danger: false,
                            is_confirm: false,
                            alpha: 1.0,
                        },
                        &palette,
                    );
                    render_vector_icon_d2d(
                        gfx,
                        rt,
                        VectorIconId::ActionClose,
                        layout.clear_btn,
                        palette.secondary_text,
                        Some(1.5 * ui_scale),
                    );
                }

                draw_button_pill(
                    rt,
                    layout.confirm_btn,
                    8.0 * ui_scale,
                    &ButtonPillState {
                        is_hovered: hov_confirm,
                        is_active: false,
                        is_danger: false,
                        is_confirm: true,
                        alpha: 1.0,
                    },
                    &palette,
                );
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    VectorIconId::ActionCheck,
                    layout.confirm_btn,
                    palette.on_accent,
                    Some(2.0 * ui_scale),
                );

                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &footer,
                    layout.footer_rect,
                    palette.muted_text,
                    11.8 * ui_scale,
                    TextWeight::Medium,
                    if rtl { TextAlign::Trailing } else { TextAlign::Leading },
                    TextParaAlign::Center,
                );
            });
        });
    });
}

// ── 原位改字行内编辑弹窗 (`Tools3000_PinTextReplaceEditPopup`) ──────────────────

/// 准备原位改字行内编辑窗（纯锁内创建/更新，严禁持锁抢焦）；返回 `(popup_hwnd_raw, edit_hwnd_raw)`。
pub fn prepare_pin_text_replace_edit_popup(
    inst: &mut PinHostInstance,
    line_idx: usize,
) -> Result<(usize, usize), String> {
    let Some(line) = inst
        .text_replace_state
        .line_boxes
        .get(line_idx)
        .or_else(|| inst.ocr_lines.get(line_idx))
        .cloned()
    else {
        return Err("text replace line index out of range".to_string());
    };

    let scale = inst.zoom_scale.max(0.1);
    let sx = inst.rect.left + ((line.rect.left as f32) * scale).round() as i32;
    let sy = inst.rect.top + ((line.rect.top as f32) * scale).round() as i32;
    let sw = (((line.rect.width().max(60) as f32) * scale).round() as i32).clamp(160, 520);
    let sh = (((line.rect.height().max(26) as f32) * scale).round() as i32).clamp(32, 64);

    let work = query_work_area_for_rect(inst.rect);
    let x = sx.clamp(work.left + 6, (work.right - sw - 6).max(work.left + 6));
    let y = sy.clamp(work.top + 6, (work.bottom - sh - 6).max(work.top + 6));

    let hinst = ensure_class_registered(
        CLASS_PIN_TEXT_REPLACE_POPUP,
        Some(pin_text_replace_popup_wnd_proc),
        IDC_ARROW,
    )?;

    let existing = inst.text_replace_edit_hwnd_raw;
    let hwnd = if existing != 0 {
        let hw = HWND(existing as *mut c_void);
        unsafe {
            let _ = MoveWindow(hw, x, y, sw, sh, true);
        }
        hw
    } else {
        let cls_w = to_wide_null(CLASS_PIN_TEXT_REPLACE_POPUP);
        let title_w = to_wide_null("Tools3000 Pin Text Replace");
        let created = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP | WS_CLIPCHILDREN,
                x,
                y,
                sw,
                sh,
                None,
                None,
                Some(hinst),
                Some(inst.pin_id as *const c_void),
            )
        }
        .map_err(|e| format!("CreateWindowExW(PinTextReplacePopup) failed: {e}"))?;
        inst.text_replace_edit_hwnd_raw = created.0 as usize;
        created
    };
    register_hwnd_pin_id(hwnd, inst.pin_id);
    let _ = apply_overlay_rounded_corners(hwnd, sw, sh, 6);

    let ui_scale = compute_effective_ui_scale_for_point((x, y)).clamp(1.0, 2.5);
    let existing_edit = text_replace_popup_states()
        .lock()
        .ok()
        .and_then(|g| g.get(&(hwnd.0 as isize)).map(|s| HWND(s.edit_hwnd as *mut c_void)))
        .unwrap_or_default();

    let edit_hwnd = if existing_edit.0.is_null() {
        let cls_w = to_wide("EDIT");
        let init_w = to_wide(&line.text);
        let style = WINDOW_STYLE(
            WS_CHILD.0 | WS_VISIBLE.0 | (ES_LEFT as u32) | (ES_AUTOHSCROLL as u32),
        );
        let eh = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(init_w.as_ptr()),
                style,
                6,
                4,
                (sw - 12).max(80),
                (sh - 8).max(20),
                Some(hwnd),
                Some(HMENU(TR_EDIT_CTRL_ID as *mut c_void)),
                None,
                None,
            )
        }
        .unwrap_or_default();
        if !eh.0.is_null() {
            let prev = unsafe {
                SetWindowLongPtrW(
                    eh,
                    GWLP_WNDPROC,
                    pin_tr_edit_subclass_proc as *const () as isize,
                )
            };
            if ORIG_TR_EDIT_PROC.load(Ordering::Acquire) == 0 && prev != 0 {
                ORIG_TR_EDIT_PROC.store(prev, Ordering::Release);
            }
            let fam_w = to_wide(OverlayI18n::global().preferred_font_family());
            let font_h = -((14.0 * ui_scale).round() as i32);
            let hfont: HFONT = unsafe {
                CreateFontW(
                    font_h,
                    0,
                    0,
                    0,
                    500,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_TT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    (DEFAULT_PITCH.0 | FF_SWISS.0) as u32,
                    PCWSTR(fam_w.as_ptr()),
                )
            };
            unsafe {
                SetWindowLongPtrW(eh, GWLP_USERDATA, hwnd.0 as isize);
                if !hfont.0.is_null() {
                    let _ = PostMessageW(Some(eh), WM_SETFONT, WPARAM(hfont.0 as usize), LPARAM(1));
                }
            }
            if let Ok(mut g) = text_replace_popup_states().lock() {
                let st = g.entry(hwnd.0 as isize).or_default();
                st.edit_hwnd = eh.0 as isize;
                st.edit_font = hfont.0 as isize;
            }
        }
        eh
    } else {
        let wide = to_wide(&line.text);
        unsafe {
            let _ = MoveWindow(existing_edit, 6, 4, (sw - 12).max(80), (sh - 8).max(20), true);
            let _ = SetWindowTextW(existing_edit, PCWSTR(wide.as_ptr()));
        }
        existing_edit
    };

    if let Ok(mut g) = text_replace_popup_states().lock() {
        let st = g.entry(hwnd.0 as isize).or_default();
        st.pin_id = inst.pin_id;
        st.line_idx = line_idx;
        st.edit_hwnd = edit_hwnd.0 as isize;
        st.open = true;
    }

    Ok((hwnd.0 as usize, edit_hwnd.0 as usize))
}

/// 释锁后显现并聚焦原位改字行内编辑窗（避免持 `pin_registry` 锁时触发同步 `WM_KILLFOCUS`）。
pub fn activate_pin_text_replace_edit_popup(hwnd_raw: usize, edit_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = HWND(hwnd_raw as *mut c_void);
    let edit_hwnd = HWND(edit_raw as *mut c_void);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        if !edit_hwnd.0.is_null() {
            let _ = SetFocus(Some(edit_hwnd));
            let _ = PostMessageW(Some(edit_hwnd), EM_SETSEL, WPARAM(0), LPARAM(-1));
        }
    }
}

/// 打开原位改字行内编辑窗（仅限锁外直接调用）。
#[allow(dead_code)]
pub fn show_pin_text_replace_edit_popup(
    inst: &mut PinHostInstance,
    line_idx: usize,
) -> Result<(), String> {
    let (hwnd_raw, edit_raw) = prepare_pin_text_replace_edit_popup(inst, line_idx)?;
    activate_pin_text_replace_edit_popup(hwnd_raw, edit_raw);
    Ok(())
}

/// 仅标记原位改字编辑窗状态关闭并返回待隐藏 HWND（供调用方释锁后再调 `hide_native_window`）。
pub fn mark_pin_text_replace_edit_popup_closed(inst: &mut PinHostInstance) -> usize {
    let raw = inst.text_replace_edit_hwnd_raw;
    if raw != 0
        && let Ok(mut g) = text_replace_popup_states().lock()
        && let Some(st) = g.get_mut(&(raw as isize))
    {
        st.open = false;
    }
    raw
}

#[allow(dead_code)]
pub fn hide_pin_text_replace_edit_popup(inst: &mut PinHostInstance) {
    let raw = mark_pin_text_replace_edit_popup_closed(inst);
    if raw != 0 {
        hide_native_window(&format!("pin_tr_edit_{}", inst.pin_id), raw);
    }
}

// ── Win32 窗口过程 ────────────────────────────────────────────────────────────

pub(crate) unsafe extern "system" fn pin_note_caption_wnd_proc_pub(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { pin_note_caption_wnd_proc(hwnd, msg, wparam, lparam) }
}

unsafe extern "system" fn pin_note_caption_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(res) = filter_pin_window_sys_help(msg, wparam) {
        return res;
    }
    match msg {
        WM_APP_DEFERRED_CAPTION_D2D => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if let Some(inst) = reg.instances.get_mut(&pin_id) {
                    let _ = sync_pin_note_caption_window_ex(inst, false);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                handle_pin_f2_shortcut(pin_id);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn pin_note_popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(res) = filter_pin_window_sys_help(msg, wparam) {
        return res;
    }
    if let Some(res) = handle_overlay_nc_message(hwnd, msg, wparam, lparam) {
        return res;
    }
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_COMMAND => {
            // 1:1 复刻 main:PinNotePopup.cpp：监听 EDIT 的 EN_CHANGE 实时刷新右侧清空按钮显隐态！
            let ctrl_id = wparam.0 & 0xFFFF;
            let notify_code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if ctrl_id == NOTE_EDIT_CTRL_ID && notify_code == EN_CHANGE {
                render_note_popup_d2d(hwnd);
                unsafe {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let _ = unsafe { BeginPaint(hwnd, &mut ps) };
            unsafe {
                let _ = EndPaint(hwnd, &ps);
            }
            render_note_popup_d2d(hwnd);
            LRESULT(0)
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let snap = OverlayThemeHub::global().snapshot();
            let (_, slot_rgb, text_rgb) =
                input_slot_colors(snap.effective_dark, snap.capabilities.high_contrast);
            unsafe {
                let _ = SetBkColor(hdc, COLORREF(slot_rgb));
                let _ = SetTextColor(hdc, COLORREF(text_rgb));
            }
            let hbrush = if let Ok(mut map) = note_popup_states().lock() {
                let st = map.entry(hwnd.0 as isize).or_default();
                if st.bg_brush == 0 || st.bg_brush_rgb != slot_rgb {
                    if st.bg_brush != 0 {
                        unsafe {
                            let _ = DeleteObject(HBRUSH(st.bg_brush as *mut c_void).into());
                        }
                    }
                    let created = unsafe { CreateSolidBrush(COLORREF(slot_rgb)) };
                    st.bg_brush = created.0 as isize;
                    st.bg_brush_rgb = slot_rgb;
                }
                st.bg_brush
            } else {
                0
            };
            LRESULT(hbrush)
        }
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            let w = (rc.right - rc.left).max(1) as f32;
            let h = (rc.bottom - rc.top).max(1) as f32;
            let rtl = OverlayI18n::global().is_rtl();
            let mut changed = false;
            if let Ok(mut map) = note_popup_states().lock()
                && let Some(st) = map.get_mut(&(hwnd.0 as isize))
            {
                let lay = compute_note_popup_layout(w, h, st.ui_scale, rtl);
                let hc = x >= lay.confirm_btn.left
                    && x <= lay.confirm_btn.right
                    && y >= lay.confirm_btn.top
                    && y <= lay.confirm_btn.bottom;
                let hcl = x >= lay.clear_btn.left
                    && x <= lay.clear_btn.right
                    && y >= lay.clear_btn.top
                    && y <= lay.clear_btn.bottom;
                if st.hovered_confirm != hc || st.hovered_clear != hcl {
                    st.hovered_confirm = hc;
                    st.hovered_clear = hcl;
                    changed = true;
                }
            }
            if changed {
                render_note_popup_d2d(hwnd);
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let mut changed = false;
            if let Ok(mut map) = note_popup_states().lock()
                && let Some(st) = map.get_mut(&(hwnd.0 as isize))
                && (st.hovered_confirm || st.hovered_clear)
            {
                st.hovered_confirm = false;
                st.hovered_clear = false;
                changed = true;
            }
            if changed {
                render_note_popup_d2d(hwnd);
            }
            LRESULT(0)
        }
        WM_SETFOCUS => {
            let edit_raw = note_popup_states()
                .lock()
                .ok()
                .and_then(|g| g.get(&(hwnd.0 as isize)).map(|s| s.edit_hwnd))
                .unwrap_or(0);
            if edit_raw != 0 {
                unsafe {
                    let _ = SetFocus(Some(HWND(edit_raw as *mut c_void)));
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            let w = (rc.right - rc.left).max(1) as f32;
            let h = (rc.bottom - rc.top).max(1) as f32;
            let rtl = OverlayI18n::global().is_rtl();
            let mut focus_edit = 0isize;
            let mut capture_self = false;
            if let Ok(mut map) = note_popup_states().lock()
                && let Some(st) = map.get_mut(&(hwnd.0 as isize))
            {
                let lay = compute_note_popup_layout(w, h, st.ui_scale, rtl);
                let in_confirm = x >= lay.confirm_btn.left
                    && x <= lay.confirm_btn.right
                    && y >= lay.confirm_btn.top
                    && y <= lay.confirm_btn.bottom;
                let in_clear = x >= lay.clear_btn.left
                    && x <= lay.clear_btn.right
                    && y >= lay.clear_btn.top
                    && y <= lay.clear_btn.bottom;
                if in_confirm || in_clear {
                    st.pressed_confirm = in_confirm;
                    st.pressed_clear = in_clear;
                    capture_self = true;
                } else {
                    focus_edit = st.edit_hwnd;
                }
            }
            if capture_self {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
                return LRESULT(0);
            }
            if focus_edit != 0 {
                unsafe {
                    let _ = SetFocus(Some(HWND(focus_edit as *mut c_void)));
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            unsafe {
                let _ = ReleaseCapture();
            }
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut rc = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut rc) };
            let w = (rc.right - rc.left).max(1) as f32;
            let h = (rc.bottom - rc.top).max(1) as f32;
            let rtl = OverlayI18n::global().is_rtl();
            let action = if let Ok(mut map) = note_popup_states().lock()
                && let Some(st) = map.get_mut(&(hwnd.0 as isize))
            {
                let lay = compute_note_popup_layout(w, h, st.ui_scale, rtl);
                let pc = st.pressed_confirm;
                let pcl = st.pressed_clear;
                st.pressed_confirm = false;
                st.pressed_clear = false;
                if pc
                    && x >= lay.confirm_btn.left
                    && x <= lay.confirm_btn.right
                    && y >= lay.confirm_btn.top
                    && y <= lay.confirm_btn.bottom
                {
                    Some((1u8, st.pin_id, st.edit_hwnd))
                } else if pcl
                    && x >= lay.clear_btn.left
                    && x <= lay.clear_btn.right
                    && y >= lay.clear_btn.top
                    && y <= lay.clear_btn.bottom
                {
                    Some((2u8, st.pin_id, st.edit_hwnd))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((kind, pin_id, edit_raw)) = action {
                if kind == 1 {
                    let text = read_edit_text_for_popup(hwnd);
                    handle_pin_note_commit(pin_id, text);
                } else if kind == 2 && edit_raw != 0 {
                    let eh = HWND(edit_raw as *mut c_void);
                    let empty_w = to_wide("");
                    unsafe {
                        let _ = SetWindowTextW(eh, PCWSTR(empty_w.as_ptr()));
                        let _ = SetFocus(Some(eh));
                    }
                    render_note_popup_d2d(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE {
                if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                    let (edit_raw, opened_ms, is_open) = note_popup_states()
                        .lock()
                        .ok()
                        .and_then(|g| {
                            g.get(&(hwnd.0 as isize))
                                .map(|s| (s.edit_hwnd, s.opened_tick_ms, s.open))
                        })
                        .unwrap_or((0, 0, false));
                    if !is_open {
                        return LRESULT(0);
                    }
                    let next_hwnd = lparam.0;
                    if next_hwnd != 0 && next_hwnd == edit_raw {
                        return LRESULT(0);
                    }
                    let elapsed = now_epoch_ms().saturating_sub(opened_ms);
                    if elapsed < 140 {
                        unsafe {
                            let _ = SetForegroundWindow(hwnd);
                            if edit_raw != 0 {
                                let _ = SetFocus(Some(HWND(edit_raw as *mut c_void)));
                            }
                        }
                        return LRESULT(0);
                    }
                    if let Ok(mut map) = note_popup_states().lock()
                        && let Some(st) = map.get_mut(&(hwnd.0 as isize))
                    {
                        st.open = false;
                    }
                    if let Ok(guard) = pin_registry().try_lock() {
                        drop(guard);
                        let text = read_edit_text_for_popup(hwnd);
                        handle_pin_note_commit(pin_id, text);
                    }
                }
            } else {
                let edit_raw = note_popup_states()
                    .lock()
                    .ok()
                    .and_then(|map| map.get(&(hwnd.0 as isize)).map(|st| st.edit_hwnd))
                    .unwrap_or(0);
                if edit_raw != 0 {
                    unsafe {
                        let _ = SetFocus(Some(HWND(edit_raw as *mut c_void)));
                    }
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            let vk = wparam.0 as u16;
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                if vk == VK_RETURN.0 {
                    let text = read_edit_text_for_popup(hwnd);
                    handle_pin_note_commit(pin_id, text);
                    return LRESULT(0);
                } else if vk == VK_ESCAPE.0 {
                    hide_pin_note_popup_by_id(pin_id);
                    return LRESULT(0);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                hide_pin_note_popup_by_id(pin_id);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            NOTE_POPUP_SURFACES.with(|cell| {
                cell.borrow_mut().remove(&(hwnd.0 as isize));
            });
            if let Ok(mut g) = note_popup_states().lock()
                && let Some(st) = g.remove(&(hwnd.0 as isize))
            {
                if st.edit_font != 0 {
                    unsafe {
                        let _ = DeleteObject(HFONT(st.edit_font as *mut c_void).into());
                    }
                }
                if st.bg_brush != 0 {
                    unsafe {
                        let _ = DeleteObject(HBRUSH(st.bg_brush as *mut c_void).into());
                    }
                }
            }
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn pin_note_edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN || msg == WM_CHAR {
        let vk = wparam.0 as u16;
        let parent_raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
        let parent = HWND(parent_raw as *mut c_void);
        if vk == VK_RETURN.0 {
            if msg == WM_KEYDOWN
                && let Some(pin_id) = lookup_pin_id_by_hwnd(parent)
            {
                let text = read_edit_text_direct(hwnd);
                handle_pin_note_commit(pin_id, text);
            }
            return LRESULT(0);
        }
        if vk == VK_ESCAPE.0 {
            if msg == WM_KEYDOWN
                && let Some(pin_id) = lookup_pin_id_by_hwnd(parent)
            {
                hide_pin_note_popup_by_id(pin_id);
            }
            return LRESULT(0);
        }
        if msg == WM_KEYDOWN && vk == b'A' as u16 && unsafe { GetKeyState(VK_CONTROL.0 as i32) < 0 }
        {
            unsafe {
                let _ = PostMessageW(Some(hwnd), EM_SETSEL, WPARAM(0), LPARAM(-1));
            }
            return LRESULT(0);
        }
        if msg == WM_CHAR && wparam.0 == 1 {
            return LRESULT(0);
        }
    }
    let orig = ORIG_EDIT_PROC.load(Ordering::Acquire);
    if orig != 0 {
        let proc: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(orig) };
        unsafe { CallWindowProcW(proc, hwnd, msg, wparam, lparam) }
    } else {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

unsafe extern "system" fn pin_text_replace_popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if let Some(res) = filter_pin_window_sys_help(msg, wparam) {
        return res;
    }
    match msg {
        WM_COMMAND => {
            let ctrl_id = wparam.0 & 0xFFFF;
            let notify_code = ((wparam.0 >> 16) & 0xFFFF) as u32;
            if ctrl_id == TR_EDIT_CTRL_ID && notify_code == EN_CHANGE {
                let info = text_replace_popup_states()
                    .lock()
                    .ok()
                    .and_then(|g| g.get(&(hwnd.0 as isize)).map(|s| (s.pin_id, s.edit_hwnd)));
                if let Some((pin_id, edit_raw)) = info
                    && edit_raw != 0
                {
                    let draft = read_edit_text_direct(HWND(edit_raw as *mut c_void));
                    if let Ok(mut reg) = pin_registry().try_lock()
                        && let Some(inst) = reg.instances.get_mut(&pin_id)
                    {
                        inst.text_replace_state.draft_text = draft;
                    }
                }
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_CTLCOLOREDIT => {
            let hdc = HDC(wparam.0 as *mut c_void);
            let snap = OverlayThemeHub::global().snapshot();
            let (_, slot_rgb, text_rgb) =
                input_slot_colors(snap.effective_dark, snap.capabilities.high_contrast);
            unsafe {
                let _ = SetBkColor(hdc, COLORREF(slot_rgb));
                let _ = SetTextColor(hdc, COLORREF(text_rgb));
            }
            let hbrush = if let Ok(mut map) = text_replace_popup_states().lock() {
                let st = map.entry(hwnd.0 as isize).or_default();
                if st.bg_brush == 0 || st.bg_brush_rgb != slot_rgb {
                    if st.bg_brush != 0 {
                        unsafe {
                            let _ = DeleteObject(HBRUSH(st.bg_brush as *mut c_void).into());
                        }
                    }
                    let created = unsafe { CreateSolidBrush(COLORREF(slot_rgb)) };
                    st.bg_brush = created.0 as isize;
                    st.bg_brush_rgb = slot_rgb;
                }
                st.bg_brush
            } else {
                0
            };
            LRESULT(hbrush)
        }
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Ok(mut g) = text_replace_popup_states().lock()
                && let Some(st) = g.remove(&(hwnd.0 as isize))
            {
                if st.edit_font != 0 {
                    unsafe {
                        let _ = DeleteObject(HFONT(st.edit_font as *mut c_void).into());
                    }
                }
                if st.bg_brush != 0 {
                    unsafe {
                        let _ = DeleteObject(HBRUSH(st.bg_brush as *mut c_void).into());
                    }
                }
            }
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn pin_tr_edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN || msg == WM_CHAR {
        let vk = wparam.0 as u16;
        let parent_raw = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) };
        if vk == VK_RETURN.0 {
            if msg == WM_KEYDOWN {
                let target = text_replace_popup_states()
                    .lock()
                    .ok()
                    .and_then(|g| g.get(&parent_raw).map(|s| (s.pin_id, s.line_idx)));
                if let Some((pin_id, line_idx)) = target {
                    let text = read_edit_text_direct(hwnd);
                    let _ = apply_pin_text_replace_on_line(pin_id, line_idx, &text);
                }
            }
            return LRESULT(0);
        }
        if vk == VK_ESCAPE.0 {
            if msg == WM_KEYDOWN {
                let pid = text_replace_popup_states()
                    .lock()
                    .ok()
                    .and_then(|g| g.get(&parent_raw).map(|s| s.pin_id));
                if let Some(pin_id) = pid {
                    cancel_pin_text_replace(pin_id);
                }
            }
            return LRESULT(0);
        }
    }
    let orig = ORIG_TR_EDIT_PROC.load(Ordering::Acquire);
    if orig != 0 {
        let proc: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(orig) };
        unsafe { CallWindowProcW(proc, hwnd, msg, wparam, lparam) }
    } else {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

pub(crate) fn read_edit_text_for_popup(popup_hwnd: HWND) -> String {
    let edit_opt = note_popup_states()
        .lock()
        .ok()
        .and_then(|g| {
            g.get(&(popup_hwnd.0 as isize))
                .map(|s| HWND(s.edit_hwnd as *mut c_void))
        });
    if let Some(edit) = edit_opt {
        read_edit_text_direct(edit)
    } else {
        String::new()
    }
}

pub(crate) fn read_edit_text_direct(edit: HWND) -> String {
    if edit.0.is_null() {
        return String::new();
    }
    let len = unsafe { GetWindowTextLengthW(edit) };
    if len <= 0 {
        return String::new();
    }
    let mut buf = vec![0u16; (len as usize) + 2];
    let copied = unsafe { GetWindowTextW(edit, &mut buf) };
    String::from_utf16_lossy(&buf[..copied.max(0) as usize])
}
