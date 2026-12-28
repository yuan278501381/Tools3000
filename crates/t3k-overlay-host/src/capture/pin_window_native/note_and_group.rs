//! 贴图备注字幕条、F2 原生编辑弹窗与分组管理栏 (`pin_window_native/note_and_group.rs`)。
//!
//! 涵盖：
//! - `Tools3000_PinNoteCaptionWindow`：`WS_EX_NOACTIVATE` 紧贴贴图正下方 (`rect.bottom + 6`) 微晶字幕胶囊；
//! - `Tools3000_PinNotePopup`：严禁使用 `ULW_ALPHA`！采用 `WS_POPUP | WS_CLIPCHILDREN` +
//!   DWM 圆角 + `HwndRenderSurface` (`ID2D1HwndRenderTarget` in `WM_PAINT`) + `WM_CTLCOLOREDIT` 自绘槽底 +
//!   真实 Win32 `"EDIT"` 子控件 + 5 级避让 + 140ms 失焦宽限护栏，严格通过 `pin-note-focus-avoidance.e2e.ps1`；
//! - `Tools3000_PinGroupBarOverlay`：顶部居中分组导览胶囊（全部 / 组 1..N 彩色圆点 / 未分组 / 新建 / 整理 / 重命名 / 解散）。

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};

use t3k_capture_pin::{
    GROUP_PALETTE_HEXES, compute_note_caption_placement, compute_note_popup_smart_placement,
};
use t3k_graphics::{
    ButtonPillState, ColorF, RectF, RectI, VectorIconId, draw_button_pill, parse_hex_color,
};
use t3k_window_manager::core::win_utils::to_wide;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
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
    CallWindowProcW, CreateWindowExW, DefWindowProcW, ES_AUTOHSCROLL, ES_LEFT,
    GWLP_USERDATA, GWLP_WNDPROC, GetClientRect, GetCursorPos, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowTextW, IDC_ARROW, IDC_HAND, MoveWindow, PostMessageW,
    SW_HIDE, SW_SHOW, SWP_NOACTIVATE, SWP_NOZORDER, SetForegroundWindow, SetWindowLongPtrW,
    SetWindowPos, SetWindowTextW, ShowWindow, WA_INACTIVE, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_ACTIVATE, WM_CHAR, WM_CLOSE, WM_CTLCOLOREDIT, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_PAINT, WM_SETFONT,
    WM_SETFOCUS, WNDPROC, WS_CHILD, WS_CLIPCHILDREN, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
    WS_VISIBLE,
};
use windows::core::PCWSTR;

use super::{
    CLASS_PIN_GROUP_BAR, CLASS_PIN_NOTE_CAPTION, CLASS_PIN_NOTE_POPUP, PinBatchRestoreCtx,
    lookup_pin_id_by_hwnd, register_hwnd_pin_id, unregister_hwnd_pin_id,
};
use crate::capture::pin_windows::{
    PinGroupBarDisplayMode, PinHostInstance, arrange_all_pins, create_new_group_and_assign,
    dissolve_pin_group, handle_pin_f2_shortcut, handle_pin_note_commit, hide_pin_note_popup_by_id,
    pin_registry, query_work_area_for_rect, rename_pin_group, set_global_group_filter,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, compute_effective_ui_scale_for_point,
    draw_themed_card_with_backdrop_d2d, draw_themed_text_d2d, draw_themed_text_with_options_d2d,
    ensure_class_registered, ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    now_epoch_ms, present_layered_glass_d2d_window, query_primary_work_area, render_vector_icon_d2d,
    to_wide_null, with_overlay_gfx,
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
const CLASS_GROUP_INLINE_EDIT_POPUP: &str = "Tools3000_PinGroupInlineEditPopup";
const WM_APP_DEFERRED_CAPTION_D2D: u32 = 0x8000 + 0x251;
const WM_APP_DEFERRED_GROUP_BAR_D2D: u32 = 0x8000 + 0x252;

/// 标记备注编辑弹窗已在代码侧关闭，阻止紧随其后的 `ShowWindow(SW_HIDE)` -> `WM_ACTIVATE(WA_INACTIVE)` 误触发二次空提交。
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

thread_local! {
    static NOTE_POPUP_SURFACES: RefCell<HashMap<isize, HwndRenderSurface>> = RefCell::new(HashMap::new());
}

static ORIG_EDIT_PROC: AtomicIsize = AtomicIsize::new(0);
static ORIG_GROUP_EDIT_PROC: AtomicIsize = AtomicIsize::new(0);
static GROUP_EDIT_CHILD_HWND: AtomicIsize = AtomicIsize::new(0);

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
    render_vector_icon_d2d(gfx, rt, VectorIconId::ActionNote, icon_rc, palette.accent, Some(1.5 * ui_scale));

    let text_rc = if rtl {
        RectF::new(pad, 2.0, icon_rc.left - 6.0 * ui_scale, h - 2.0)
    } else {
        RectF::new(icon_rc.right + 6.0 * ui_scale, 2.0, w - pad, h - 2.0)
    };
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        text,
        text_rc,
        palette.primary_text,
        12.0,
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

/// 同步贴图正下方独立微晶备注字幕胶囊 `Tools3000_PinNoteCaptionWindow`（`WS_EX_NOACTIVATE` 绝不抢焦）。
pub fn sync_pin_note_caption_window(inst: &mut PinHostInstance) -> Result<(), String> {
    sync_pin_note_caption_window_ex(inst, true)
}

/// 可选是否实时捕获桌面毛玻璃背板的备注字幕同步入口（50ms 账本批量重建可关闭桌面抓拍以保零阻塞）。
pub fn sync_pin_note_caption_window_ex(
    inst: &mut PinHostInstance,
    capture_backdrop: bool,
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
        true, // WDA_EXCLUDEFROMCAPTURE：对齐 main:PinNoteCaptionWindow.cpp:117 截屏自动隐身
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

    present_layered_glass_d2d_window(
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
    )
}

/// 50ms 账本重建专用的高速备注字幕窗建窗与异步 D2D 升清（零 D2D/DWrite/GDI 阻塞）。
pub fn sync_pin_note_caption_window_fast(inst: &mut PinHostInstance) -> Result<(), String> {
    sync_pin_note_caption_window_fast_with_work(inst, None)
}

/// 支持批量重建复用显示器工作区的备注字幕窗高速建窗入口。
pub(crate) fn sync_pin_note_caption_window_fast_with_work(
    inst: &mut PinHostInstance,
    work_override: Option<RectI>,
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

    let hwnd = ensure_layered_popup_window(
        &mut inst.note_caption.hwnd_raw,
        CLASS_PIN_NOTE_CAPTION,
        "Tools3000 Pin Note Caption",
        Some(pin_note_caption_wnd_proc),
        IDC_HAND,
        rect,
        false,
        true,
        true, // WDA_EXCLUDEFROMCAPTURE：对齐 main:PinNoteCaptionWindow.cpp:117 截屏自动隐身
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED_CAPTION_D2D, WPARAM(0), LPARAM(0));
    }
    Ok(())
}

/// 批量账本恢复专用：零类查锁 + 批量 HWND 注册的备注字幕窗高速建窗入口。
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

    let hwnd = ctx.ensure_window(
        1,
        &mut inst.note_caption.hwnd_raw,
        rect,
        false,
        true, // WDA_EXCLUDEFROMCAPTURE：对齐 main:PinNoteCaptionWindow.cpp:117 截屏自动隐身
        inst.pin_id,
    )?;

    unsafe {
        let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED_CAPTION_D2D, WPARAM(0), LPARAM(0));
    }
    Ok(())
}

/// 打开或更新带真实 `"EDIT"` 子控件的备注编辑弹出框 `Tools3000_PinNotePopup`。
///
/// 严禁使用 `ULW_ALPHA` (`WS_EX_LAYERED`)！采用 `WS_POPUP | WS_CLIPCHILDREN` + DWM 圆角 +
/// `ID2D1HwndRenderTarget` (`WM_PAINT`) + `WM_CTLCOLOREDIT` 自绘槽底，确保 `"EDIT"` 100% 可见与中文 IME/SendInput 直达。
pub fn show_pin_note_popup_window(inst: &mut PinHostInstance) -> Result<(), String> {
    // 互斥约束：打开备注编辑器时强制收起外部悬浮工具栏防遮挡
    inst.floating_bar.visible = false;
    hide_native_window(
        &format!("pin_bar_{}", inst.pin_id),
        inst.floating_bar.hwnd_raw,
    );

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

    let hinst = ensure_class_registered(CLASS_PIN_NOTE_POPUP, Some(pin_note_popup_wnd_proc), IDC_ARROW)?;
    let existing = inst.note_popup.hwnd_raw;
    let hwnd = if existing != 0 {
        let hw = HWND(existing as *mut c_void);
        unsafe {
            let _ = SetWindowPos(hw, None, rect.left, rect.top, w, h, SWP_NOZORDER);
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
        (ColorF::from_hex(0x13161D, 1.0), 0x1D1613, 0xF1F5F9) // COLORREF is 0x00BBGGRR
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
        let style = WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | (ES_LEFT as u32) | (ES_AUTOHSCROLL as u32));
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
                None,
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
            let _ = SetWindowPos(edit, None, edit_x, edit_y, edit_w, edit_h, SWP_NOZORDER | SWP_NOACTIVATE);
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
        .and_then(|g| g.get(&(hwnd.0 as isize)).map(|s| (s.ui_scale, s.edit_hwnd, s.hovered_confirm, s.hovered_clear)))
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
                // 1. 实底面板背景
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

                // 2. 头部图标与标题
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
                    12.5,
                    TextWeight::SemiBold,
                    if rtl { TextAlign::Trailing } else { TextAlign::Leading },
                    TextParaAlign::Center,
                );

                // 3. 输入槽底与强调描边
                let ib = layout.input_box;
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(slot_col), None) }
                    && let Ok(bd) =
                        unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
                {
                    let rr = rounded_rect(rect_f(ib.left, ib.top, ib.right, ib.bottom), 8.0 * ui_scale);
                    unsafe {
                        rt.FillRoundedRectangle(&rr, &br);
                        rt.DrawRoundedRectangle(&rr, &bd, 1.25 * ui_scale, None);
                    }
                }

                // 4. 清空按钮（非空时显式呈现）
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

                // 5. 主题色确认按钮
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

                // 6. 底部按键提示
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    &footer,
                    layout.footer_rect,
                    palette.muted_text,
                    11.8,
                    TextWeight::Medium,
                    if rtl { TextAlign::Trailing } else { TextAlign::Leading },
                    TextParaAlign::Center,
                );
            });
        });
    });
}

// ── 顶部居中贴图分组导览栏 (`Tools3000_PinGroupBarOverlay`) ─────────────────────

#[derive(Clone, Copy)]
pub(crate) enum GroupChipAction {
    Filter(i32),
    CreateNew,
    Arrange,
    RenameActive(i32),
    DissolveActive(i32),
}

#[derive(Clone)]
pub(crate) struct GroupChip {
    pub action: GroupChipAction,
    pub label: String,
    pub dot_color: Option<ColorF>,
    pub active: bool,
    pub rect: RectF,
}

pub(crate) fn layout_group_bar_chips(
    mut chips: Vec<GroupChip>,
    scale: f32,
    rtl: bool,
) -> (Vec<GroupChip>, i32, i32) {
    let pad_x = (8.0 * scale).round();
    let pad_y = (5.0 * scale).round();
    let gap = (5.0 * scale).round();
    let chip_h = (26.0 * scale).round();
    let mut x = pad_x;
    for c in &mut chips {
        let dot_extra = if c.dot_color.is_some() { 14.0 * scale } else { 0.0 };
        let char_w = c.label.chars().map(|ch| if ch.is_ascii() { 7.5 } else { 13.0 }).sum::<f32>();
        let cw = (char_w * scale + 18.0 * scale + dot_extra).max(52.0 * scale);
        c.rect = RectF::new(x, pad_y, x + cw, pad_y + chip_h);
        x += cw + gap;
    }
    let total_w = (x - gap + pad_x).round() as i32;
    let total_h = (chip_h + pad_y * 2.0).round() as i32;
    if rtl {
        let fw = total_w as f32;
        for c in &mut chips {
            c.rect = RectF::new(fw - c.rect.right, c.rect.top, fw - c.rect.left, c.rect.bottom);
        }
    }
    (chips, total_w, total_h)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_group_bar_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &windows::Win32::Graphics::Direct2D::ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    style: t3k_graphics::FloatingOverlayStyle,
    bg_ctx: Option<&t3k_graphics::GlassBackdropContext>,
    bar_w: f32,
    bar_h: f32,
    ui_scale: f32,
    rtl: bool,
    chips: &[GroupChip],
    hovered_chip: Option<usize>,
) {
    draw_themed_card_with_backdrop_d2d(
        rt,
        bar_w,
        bar_h,
        10.0 * ui_scale,
        palette,
        style,
        bg_ctx,
    );
    for (idx, chip) in chips.iter().enumerate() {
        draw_button_pill(
            rt,
            chip.rect,
            7.0 * ui_scale,
            &ButtonPillState {
                is_hovered: hovered_chip == Some(idx),
                is_active: chip.active,
                is_danger: false,
                is_confirm: false,
                alpha: 1.0,
            },
            palette,
        );
        let mut text_rc = chip.rect;
        if let Some(dot) = chip.dot_color {
            let cx = if rtl {
                chip.rect.right - 10.0 * ui_scale
            } else {
                chip.rect.left + 10.0 * ui_scale
            };
            let cy = (chip.rect.top + chip.rect.bottom) * 0.5;
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(dot), None) } {
                let ell = windows::Win32::Graphics::Direct2D::D2D1_ELLIPSE {
                    point: windows_numerics::Vector2 { x: cx, y: cy },
                    radiusX: 4.5 * ui_scale,
                    radiusY: 4.5 * ui_scale,
                };
                unsafe {
                    rt.FillEllipse(&ell, &br);
                }
            }
            if rtl {
                text_rc.right -= 12.0 * ui_scale;
            } else {
                text_rc.left += 12.0 * ui_scale;
            }
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            &chip.label,
            text_rc,
            if chip.active {
                palette.accent
            } else {
                palette.primary_text
            },
            12.0,
            if chip.active {
                TextWeight::SemiBold
            } else {
                TextWeight::Medium
            },
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }
}

fn compute_global_group_bar_chips(scale: f32, rtl: bool) -> (bool, i32, Vec<GroupChip>, i32, i32) {
    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let total = reg.instances.len();
    let mut ungrouped = 0usize;
    let mut counts: BTreeMap<i32, usize> = BTreeMap::new();
    for inst in reg.instances.values() {
        if let Ok(g) = inst.group_id.parse::<i32>()
            && g > 0
        {
            *counts.entry(g).or_insert(0) += 1;
        } else {
            ungrouped += 1;
        }
    }
    let has_grouped = !counts.is_empty();
    let active_filter = reg.global_group_bar.active_filter;
    let mode = reg.global_group_bar.mode;
    let visible = !reg.all_hidden_flag
        && total > 0
        && (has_grouped || active_filter != -1)
        && match mode {
            PinGroupBarDisplayMode::Always => true,
            PinGroupBarDisplayMode::AutoPeek => true,
            PinGroupBarDisplayMode::Off => false,
        };
    if !visible {
        return (false, active_filter, Vec::new(), 0, 0);
    }

    let i18n = OverlayI18n::global();
    let mut chips = Vec::new();
    chips.push(GroupChip {
        action: GroupChipAction::Filter(-1),
        label: format!("{} ({total})", i18n.tr("全部", "All")),
        dot_color: None,
        active: active_filter == -1,
        rect: RectF::default(),
    });
    for (&gid, &cnt) in &counts {
        let g_str = gid.to_string();
        let custom_name = reg
            .group_manager
            .custom_meta
            .get(&gid)
            .and_then(|m| m.custom_name.clone())
            .filter(|s| !s.is_empty());
        let base_name = custom_name.unwrap_or_else(|| i18n.tr_fmt("{0}组", "Group {0}", &[&g_str]));
        let dot = parse_hex_color(GROUP_PALETTE_HEXES[((gid - 1) as usize) % GROUP_PALETTE_HEXES.len()]);
        chips.push(GroupChip {
            action: GroupChipAction::Filter(gid),
            label: format!("{base_name} ({cnt})"),
            dot_color: dot,
            active: active_filter == gid,
            rect: RectF::default(),
        });
    }
    if ungrouped > 0 {
        chips.push(GroupChip {
            action: GroupChipAction::Filter(0),
            label: format!("{} ({ungrouped})", i18n.tr("未分组", "Ungrouped")),
            dot_color: Some(ColorF::from_hex(0x64748B, 1.0)),
            active: active_filter == 0,
            rect: RectF::default(),
        });
    }
    chips.push(GroupChip {
        action: GroupChipAction::CreateNew,
        label: i18n.tr("+ 新组", "+ Group"),
        dot_color: None,
        active: false,
        rect: RectF::default(),
    });
    chips.push(GroupChip {
        action: GroupChipAction::Arrange,
        label: i18n.tr("整理本组", "Arrange"),
        dot_color: None,
        active: false,
        rect: RectF::default(),
    });
    if active_filter >= 1 {
        chips.push(GroupChip {
            action: GroupChipAction::RenameActive(active_filter),
            label: i18n.tr("改名", "Rename"),
            dot_color: None,
            active: false,
            rect: RectF::default(),
        });
        chips.push(GroupChip {
            action: GroupChipAction::DissolveActive(active_filter),
            label: i18n.tr("解散本组 (保留贴图)", "Ungroup (Keep Pins)"),
            dot_color: None,
            active: false,
            rect: RectF::default(),
        });
    }
    drop(reg);

    let (chips, total_w, total_h) = layout_group_bar_chips(chips, scale, rtl);
    (true, active_filter, chips, total_w, total_h)
}

/// 刷新屏幕顶部居中的贴图分组导览胶囊栏 `Tools3000_PinGroupBarOverlay`。
pub fn refresh_global_group_bar_window() {
    refresh_global_group_bar_window_ex(true);
}

/// 支持跳过桌面抓拍的分组导览栏刷新入口。
pub fn refresh_global_group_bar_window_ex(capture_backdrop: bool) {
    refresh_global_group_bar_window_inner(capture_backdrop, false);
}

/// 50ms 账本重建专用的高速分组导览栏建窗入口（仅同步几何/建窗并投递异步 D2D 绘制，零 D2D/DWrite 阻塞）。
pub fn refresh_global_group_bar_window_fast() {
    refresh_global_group_bar_window_inner(false, true);
}

fn refresh_global_group_bar_window_inner(capture_backdrop: bool, defer_d2d: bool) {
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        if reg.global_group_bar.mode == PinGroupBarDisplayMode::Off
            && reg.global_group_bar.hwnd_raw == 0
        {
            reg.global_group_bar.visible = false;
            return;
        }
    }
    let work = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances
            .values()
            .find(|inst| !inst.all_hidden)
            .map(|inst| query_work_area_for_rect(inst.rect))
    }
    .unwrap_or_else(|| {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            query_work_area_for_rect(RectI::from_xywh(pt.x, pt.y, 1, 1))
        } else {
            query_primary_work_area()
        }
    });
    let ui_scale =
        compute_effective_ui_scale_for_point((work.left + work.width() / 2, work.top + 20))
            .clamp(1.0, 2.5);
    let rtl = OverlayI18n::global().is_rtl();
    let (visible, _active_filter, chips, bar_w, bar_h) =
        compute_global_group_bar_chips(ui_scale, rtl);

    let (mut hwnd_raw, hovered_chip) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.global_group_bar.visible = visible;
        (reg.global_group_bar.hwnd_raw, reg.global_group_bar.hovered_chip)
    };

    if !visible || bar_w <= 0 || bar_h <= 0 {
        hide_native_window("pin_global_group_bar", hwnd_raw);
        return;
    }

    let x = work.left + (work.width() - bar_w) / 2;
    let y = work.top + 10;
    let bar_rect = RectI::from_xywh(x, y, bar_w, bar_h);
    let Ok(hwnd) = ensure_layered_popup_window(
        &mut hwnd_raw,
        CLASS_PIN_GROUP_BAR,
        "Tools3000 Pin Group",
        Some(pin_global_group_bar_wnd_proc),
        IDC_HAND,
        bar_rect,
        false,
        true,
        false,
        0,
    ) else {
        return;
    };
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.global_group_bar.hwnd_raw = hwnd_raw;
        reg.global_group_bar.rect = bar_rect;
    }

    if defer_d2d {
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_APP_DEFERRED_GROUP_BAR_D2D, WPARAM(0), LPARAM(0));
        }
        return;
    }

    let snap = OverlayThemeHub::global().snapshot();
    let bq = if capture_backdrop {
        Some(make_backdrop_query(bar_rect, &snap))
    } else {
        None
    };
    let _ = present_layered_glass_d2d_window(
        "pin_global_group_bar",
        hwnd,
        bar_rect,
        10,
        248,
        true,
        bq.as_ref(),
        |gfx, rt, palette, style, bg_ctx| {
            draw_pin_group_bar_scene_d2d(
                gfx,
                rt,
                palette,
                style,
                bg_ctx,
                bar_w as f32,
                bar_h as f32,
                ui_scale,
                rtl,
                &chips,
                hovered_chip,
            );
        },
    );
}

/// 供 `show_group_bar` 兼容入口同步单组胶囊 `Tools3000_PinGroupBarOverlay`。
pub fn sync_pin_group_bar_window(
    hwnd_raw: &mut usize,
    group_id: &str,
    member_count: usize,
    bar_rect: RectI,
    visible: bool,
) -> Result<(), String> {
    if !visible {
        hide_native_window(&format!("pin_group_{group_id}"), *hwnd_raw);
        return Ok(());
    }
    let hwnd = ensure_layered_popup_window(
        hwnd_raw,
        CLASS_PIN_GROUP_BAR,
        "Tools3000 Pin Group",
        Some(pin_global_group_bar_wnd_proc),
        IDC_ARROW,
        bar_rect,
        false,
        true,
        false,
        0,
    )?;
    let rtl = OverlayI18n::global().is_rtl();
    let title = OverlayI18n::global().tr_fmt(
        "第 {0} 组 ({1})",
        "Group {0} ({1})",
        &[group_id, &member_count.to_string()],
    );
    present_layered_glass_d2d_window(
        &format!("pin_group_{group_id}"),
        hwnd,
        bar_rect,
        8,
        245,
        true,
        None,
        |gfx, rt, palette, style, bg_ctx| {
            let w = bar_rect.width().max(1) as f32;
            let h = bar_rect.height().max(1) as f32;
            draw_themed_card_with_backdrop_d2d(rt, w, h, 8.0, palette, style, bg_ctx);
            draw_themed_text_d2d(
                gfx,
                rt,
                &title,
                RectF::new(10.0, 2.0, w - 10.0, h - 2.0),
                palette.accent,
                12.0,
                TextWeight::SemiBold,
                if rtl {
                    TextAlign::Trailing
                } else {
                    TextAlign::Leading
                },
                TextParaAlign::Center,
            );
        },
    )
}

/// 在顶部导览栏原位打开分组重命名输入窗。
pub fn begin_group_inline_rename(group_id: i32, chip_screen_rect: RectI) {
    let Ok(hinst) = ensure_class_registered(
        CLASS_GROUP_INLINE_EDIT_POPUP,
        Some(pin_group_inline_edit_wnd_proc),
        IDC_ARROW,
    ) else {
        return;
    };
    let existing = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.global_group_bar.renaming_group_id = Some(group_id);
        reg.global_group_bar.edit_popup_hwnd_raw
    };
    let w = chip_screen_rect.width().max(120);
    let h = chip_screen_rect.height().max(28);
    let hwnd = if existing != 0 {
        let hw = HWND(existing as *mut c_void);
        unsafe {
            let _ = MoveWindow(hw, chip_screen_rect.left, chip_screen_rect.top, w, h, true);
        }
        hw
    } else {
        let cls_w = to_wide_null(CLASS_GROUP_INLINE_EDIT_POPUP);
        let title_w = to_wide_null("Tools3000 Group Rename");
        let Ok(created) = (unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP | WS_CLIPCHILDREN,
                chip_screen_rect.left,
                chip_screen_rect.top,
                w,
                h,
                None,
                None,
                Some(hinst),
                None,
            )
        }) else {
            return;
        };
        if let Ok(mut reg) = pin_registry().lock() {
            reg.global_group_bar.edit_popup_hwnd_raw = created.0 as usize;
        }
        created
    };
    let _ = apply_overlay_rounded_corners(hwnd, w, h, 6);

    let init_name = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.group_manager
            .custom_meta
            .get(&group_id)
            .and_then(|m| m.custom_name.clone())
            .unwrap_or_default()
    };

    let mut edit = HWND(GROUP_EDIT_CHILD_HWND.load(Ordering::Acquire) as *mut c_void);
    if edit.0.is_null() {
        let cls_w = to_wide("EDIT");
        let init_w = to_wide(&init_name);
        if let Ok(eh) = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(init_w.as_ptr()),
                WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | (ES_LEFT as u32) | (ES_AUTOHSCROLL as u32)),
                4,
                3,
                (w - 8).max(60),
                (h - 6).max(20),
                Some(hwnd),
                None,
                None,
                None,
            )
        } {
            let prev = unsafe {
                SetWindowLongPtrW(
                    eh,
                    GWLP_WNDPROC,
                    pin_group_edit_subclass_proc as *const () as isize,
                )
            };
            if ORIG_GROUP_EDIT_PROC.load(Ordering::Acquire) == 0 && prev != 0 {
                ORIG_GROUP_EDIT_PROC.store(prev, Ordering::Release);
            }
            unsafe {
                SetWindowLongPtrW(eh, GWLP_USERDATA, hwnd.0 as isize);
            }
            GROUP_EDIT_CHILD_HWND.store(eh.0 as isize, Ordering::Release);
            edit = eh;
        }
    } else {
        let wide = to_wide(&init_name);
        unsafe {
            let _ = MoveWindow(edit, 4, 3, (w - 8).max(60), (h - 6).max(20), true);
            let _ = SetWindowTextW(edit, PCWSTR(wide.as_ptr()));
        }
    }

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        if !edit.0.is_null() {
            let _ = SetFocus(Some(edit));
            let _ = PostMessageW(Some(edit), EM_SETSEL, WPARAM(0), LPARAM(-1));
        }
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
    if let Some(res) = handle_overlay_nc_message(hwnd, msg, wparam, lparam) {
        return res;
    }
    match msg {
        WM_ERASEBKGND => LRESULT(1),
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
                    // 仅在未被外层提交/关闭逻辑持有锁时提交，杜绝单线程重入死锁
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

unsafe extern "system" fn pin_global_group_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_DEFERRED_GROUP_BAR_D2D => {
            refresh_global_group_bar_window_ex(false);
            LRESULT(0)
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
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
            let rtl = OverlayI18n::global().is_rtl();
            let (_, _, chips, _, _) = compute_global_group_bar_chips(ui_scale, rtl);
            let hit = chips
                .iter()
                .position(|c| x >= c.rect.left && x <= c.rect.right && y >= c.rect.top && y <= c.rect.bottom);
            let changed = {
                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if reg.global_group_bar.hovered_chip != hit {
                    reg.global_group_bar.hovered_chip = hit;
                    true
                } else {
                    false
                }
            };
            if changed {
                refresh_global_group_bar_window();
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let changed = {
                let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                if reg.global_group_bar.hovered_chip.is_some() {
                    reg.global_group_bar.hovered_chip = None;
                    true
                } else {
                    false
                }
            };
            if changed {
                refresh_global_group_bar_window();
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
            let rtl = OverlayI18n::global().is_rtl();
            let (_, _, chips, _, _) = compute_global_group_bar_chips(ui_scale, rtl);
            let bar_rc = {
                pin_registry()
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .global_group_bar
                    .rect
            };
            if let Some(chip) = chips
                .iter()
                .find(|c| x >= c.rect.left && x <= c.rect.right && y >= c.rect.top && y <= c.rect.bottom)
                && let GroupChipAction::Filter(gid) = chip.action
                && gid >= 1
            {
                let chip_screen = RectI::new(
                    bar_rc.left + chip.rect.left.round() as i32,
                    bar_rc.top + chip.rect.top.round() as i32,
                    bar_rc.left + chip.rect.right.round() as i32,
                    bar_rc.top + chip.rect.bottom.round() as i32,
                );
                begin_group_inline_rename(gid, chip_screen);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let x = (lparam.0 & 0xFFFF) as i16 as f32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
            let mut pt = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pt) };
            let ui_scale = compute_effective_ui_scale_for_point((pt.x, pt.y)).clamp(1.0, 2.5);
            let rtl = OverlayI18n::global().is_rtl();
            let (_, _, chips, _, _) = compute_global_group_bar_chips(ui_scale, rtl);
            let bar_rc = {
                pin_registry()
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .global_group_bar
                    .rect
            };
            if let Some(chip) = chips
                .iter()
                .find(|c| x >= c.rect.left && x <= c.rect.right && y >= c.rect.top && y <= c.rect.bottom)
            {
                match chip.action {
                    GroupChipAction::Filter(gid) => set_global_group_filter(gid),
                    GroupChipAction::CreateNew => {
                        let first_id = {
                            pin_registry()
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .instances
                                .keys()
                                .copied()
                                .next()
                        };
                        if let Some(pid) = first_id {
                            let _ = create_new_group_and_assign(pid);
                        }
                    }
                    GroupChipAction::Arrange => arrange_all_pins(),
                    GroupChipAction::RenameActive(gid) => {
                        let chip_screen = RectI::new(
                            bar_rc.left + chip.rect.left.round() as i32,
                            bar_rc.top + chip.rect.top.round() as i32,
                            bar_rc.left + chip.rect.right.round() as i32,
                            bar_rc.top + chip.rect.bottom.round() as i32,
                        );
                        begin_group_inline_rename(gid, chip_screen);
                    }
                    GroupChipAction::DissolveActive(gid) => dissolve_pin_group(gid),
                }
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

unsafe extern "system" fn pin_group_inline_edit_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE {
                let child = GROUP_EDIT_CHILD_HWND.load(Ordering::Acquire);
                if lparam.0 != child {
                    commit_group_inline_rename(hwnd, true);
                }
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
            GROUP_EDIT_CHILD_HWND.store(0, Ordering::Release);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

unsafe extern "system" fn pin_group_edit_subclass_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_KEYDOWN || msg == WM_CHAR {
        let vk = wparam.0 as u16;
        let parent = HWND(unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut c_void);
        if vk == VK_RETURN.0 {
            if msg == WM_KEYDOWN {
                commit_group_inline_rename(parent, true);
            }
            return LRESULT(0);
        }
        if vk == VK_ESCAPE.0 {
            if msg == WM_KEYDOWN {
                commit_group_inline_rename(parent, false);
            }
            return LRESULT(0);
        }
    }
    let orig = ORIG_GROUP_EDIT_PROC.load(Ordering::Acquire);
    if orig != 0 {
        let proc: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(orig) };
        unsafe { CallWindowProcW(proc, hwnd, msg, wparam, lparam) }
    } else {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
}

fn commit_group_inline_rename(popup_hwnd: HWND, save: bool) {
    let gid_opt = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.global_group_bar.renaming_group_id.take()
    };
    let child_raw = GROUP_EDIT_CHILD_HWND.load(Ordering::Acquire);
    if save && let Some(gid) = gid_opt && child_raw != 0 {
        let text = read_edit_text_direct(HWND(child_raw as *mut c_void));
        rename_pin_group(gid, text);
    }
    if !popup_hwnd.0.is_null() {
        unsafe {
            let _ = ShowWindow(popup_hwnd, SW_HIDE);
        }
    }
}

pub(crate) fn read_edit_text_for_popup(popup_hwnd: HWND) -> String {
    let edit_opt = note_popup_states()
        .lock()
        .ok()
        .and_then(|g| g.get(&(popup_hwnd.0 as isize)).map(|s| HWND(s.edit_hwnd as *mut c_void)));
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
