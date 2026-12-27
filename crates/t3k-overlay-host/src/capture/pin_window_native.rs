//! 贴图家族 9 类原生 Win32 窗体过程与 D2D 绘制引擎 (`capture/pin_window_native.rs`)。
//!
//! 类名清单：
//! 1. `Tools3000_PinWindow`
//! 2. `Tools3000_PinBorderChromeWindow`
//! 3. `Tools3000_PinFloatingBarWindow`
//! 4. `Tools3000_PinContextMenu`
//! 5. `Tools3000_PinGroupBarOverlay`
//! 6. `Tools3000_PinFoldPeekWindow`
//! 7. `Tools3000_PinNoteCaptionWindow`
//! 8. `Tools3000_PinNotePopup` (含真实 Win32 `"EDIT"` 子控件，支持 Enter 提交 / Esc 取消)
//! 9. `Tools3000_PinTranslateBarWindow`

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI};
use t3k_window_manager::core::win_utils::to_wide;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::BITMAPINFOHEADER;
use windows::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
};
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::UI::Controls::EM_SETSEL;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, SetFocus, VK_CONTROL, VK_ESCAPE, VK_F2, VK_MENU, VK_RETURN,
    VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, CreateWindowExW, ES_AUTOHSCROLL, ES_LEFT, GWLP_USERDATA,
    GWLP_WNDPROC, GetClientRect, GetCursorPos, GetWindowLongPtrW, GetWindowTextLengthW,
    GetWindowTextW, IDC_ARROW, IDC_HAND, IDC_SIZEALL, MoveWindow, PostMessageW, SW_HIDE, SW_SHOW,
    SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
    ShowWindow, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CHAR, WM_CLOSE, WM_DESTROY, WM_KEYDOWN,
    WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_RBUTTONUP, WM_SETFONT, WNDPROC, WS_BORDER, WS_CHILD, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_VISIBLE,
};
use windows::core::PCWSTR;

use crate::capture::pin_windows::{
    PinHostInstance, handle_pin_click_action, handle_pin_drag_move, handle_pin_edit_shortcut,
    handle_pin_f2_shortcut, handle_pin_note_commit, handle_pin_opacity_wheel,
    handle_pin_zoom_wheel, hide_pin_note_popup_by_id, open_pin_context_menu,
};
use crate::native_win::{
    color_to_d2d, destroy_native_window, draw_image_buf_d2d, draw_themed_card_d2d,
    draw_themed_text_d2d, ensure_class_registered, ensure_layered_popup_window,
    hide_native_window, make_backdrop_query, present_bgra_layered_fast,
    present_layered_d2d_window, to_wide_null,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_PIN_WINDOW: &str = "Tools3000_PinWindow";
pub const CLASS_PIN_BORDER_CHROME: &str = "Tools3000_PinBorderChromeWindow";
pub const CLASS_PIN_FLOATING_BAR: &str = "Tools3000_PinFloatingBarWindow";
pub const CLASS_PIN_CONTEXT_MENU: &str = "Tools3000_PinContextMenu";
pub const CLASS_PIN_GROUP_BAR: &str = "Tools3000_PinGroupBarOverlay";
pub const CLASS_PIN_FOLD_PEEK: &str = "Tools3000_PinFoldPeekWindow";
pub const CLASS_PIN_NOTE_CAPTION: &str = "Tools3000_PinNoteCaptionWindow";
pub const CLASS_PIN_NOTE_POPUP: &str = "Tools3000_PinNotePopup";
pub const CLASS_PIN_TRANSLATE_BAR: &str = "Tools3000_PinTranslateBarWindow";

const CF_DIB_FMT: u32 = 8;

#[derive(Default)]
struct PinDragState {
    dragging_pin_id: u64,
    start_cursor: (i32, i32),
    start_rect: RectI,
}

fn drag_state() -> &'static Mutex<PinDragState> {
    static DRAG: OnceLock<Mutex<PinDragState>> = OnceLock::new();
    DRAG.get_or_init(|| Mutex::new(PinDragState::default()))
}

fn hwnd_to_pin_map() -> &'static Mutex<HashMap<isize, u64>> {
    static MAP: OnceLock<Mutex<HashMap<isize, u64>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn note_edit_controls() -> &'static Mutex<HashMap<isize, (isize, u64)>> {
    static MAP: OnceLock<Mutex<HashMap<isize, (isize, u64)>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

static ORIG_EDIT_PROC: AtomicIsize = AtomicIsize::new(0);

pub fn register_hwnd_pin_id(hwnd: HWND, pin_id: u64) {
    if !hwnd.is_invalid()
        && !hwnd.0.is_null()
        && let Ok(mut g) = hwnd_to_pin_map().lock()
    {
        g.insert(hwnd.0 as isize, pin_id);
    }
}

pub fn lookup_pin_id_by_hwnd(hwnd: HWND) -> Option<u64> {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return None;
    }
    hwnd_to_pin_map()
        .lock()
        .ok()
        .and_then(|g| g.get(&(hwnd.0 as isize)).copied())
}

pub fn unregister_hwnd_pin_id(hwnd: HWND) {
    if !hwnd.is_invalid()
        && !hwnd.0.is_null()
        && let Ok(mut g) = hwnd_to_pin_map().lock()
    {
        g.remove(&(hwnd.0 as isize));
    }
}

/// 从 Windows 剪贴板读取 `CF_DIB` 并解码为 BGRA8 `ImageBuf`。
pub fn read_clipboard_dib_as_image_buf() -> Option<ImageBuf> {
    unsafe {
        if IsClipboardFormatAvailable(CF_DIB_FMT).is_err() {
            return None;
        }
        if OpenClipboard(None).is_err() {
            return None;
        }
        struct ClipGuard;
        impl Drop for ClipGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = CloseClipboard();
                }
            }
        }
        let _cg = ClipGuard;

        let handle = GetClipboardData(CF_DIB_FMT).ok()?;
        let hmem = windows::Win32::Foundation::HGLOBAL(handle.0);
        let size = GlobalSize(hmem);
        if size < std::mem::size_of::<BITMAPINFOHEADER>() {
            return None;
        }
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            return None;
        }
        struct LockGuard(windows::Win32::Foundation::HGLOBAL);
        impl Drop for LockGuard {
            fn drop(&mut self) {
                unsafe {
                    let _ = GlobalUnlock(self.0);
                }
            }
        }
        let _lg = LockGuard(hmem);

        let hdr = &*(ptr as *const BITMAPINFOHEADER);
        let w = hdr.biWidth.unsigned_abs();
        let h_raw = hdr.biHeight;
        let top_down = h_raw < 0;
        let h = h_raw.unsigned_abs();
        let bpp = hdr.biBitCount;
        if w == 0 || h == 0 || (bpp != 24 && bpp != 32) {
            return None;
        }

        let hdr_bytes = (hdr.biSize as usize).max(std::mem::size_of::<BITMAPINFOHEADER>());
        // BI_BITFIELDS = 3 会有 12 字节颜色掩码
        let mask_bytes = if hdr.biCompression == 3 && hdr_bytes == 40 {
            12
        } else {
            0
        };
        let px_offset = hdr_bytes + mask_bytes;
        let src_stride = ((w as usize) * (bpp as usize)).div_ceil(32) * 4;
        if px_offset + src_stride * (h as usize) > size {
            return None;
        }
        let px_base = (ptr as *const u8).add(px_offset);
        let mut out = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight)?;
        let dst_stride = out.stride();
        let dst_bytes = out.as_bytes_mut();

        for y in 0..(h as usize) {
            let src_y = if top_down { y } else { (h as usize) - 1 - y };
            let srow = std::slice::from_raw_parts(px_base.add(src_y * src_stride), src_stride);
            let drow = &mut dst_bytes[y * dst_stride..y * dst_stride + (w as usize) * 4];
            if bpp == 32 {
                drow.copy_from_slice(&srow[..(w as usize) * 4]);
                // 若全部 Alpha 均为 0（GDI DIB 常见），补足不透明 255
                let any_alpha = drow.as_chunks::<4>().0.iter().any(|p| p[3] != 0);
                if !any_alpha {
                    for p in drow.as_chunks_mut::<4>().0 {
                        p[3] = 255;
                    }
                }
            } else {
                for x in 0..(w as usize) {
                    drow[x * 4] = srow[x * 3];
                    drow[x * 4 + 1] = srow[x * 3 + 1];
                    drow[x * 4 + 2] = srow[x * 3 + 2];
                    drow[x * 4 + 3] = 255;
                }
            }
        }
        Some(out)
    }
}

/// 50ms 账本重建专用的高速 BGRA SHM 贴图上屏（零 D2D/DWrite COM 阻塞，`SWP_NOACTIVATE` 保焦）。
pub fn sync_pin_main_window_fast(inst: &mut PinHostInstance) -> Result<(), String> {
    let rect = inst.rect;
    let hwnd = ensure_layered_popup_window(
        &mut inst.hwnd_raw,
        CLASS_PIN_WINDOW,
        "Tools3000 Pin",
        Some(pin_window_wnd_proc),
        IDC_SIZEALL,
        rect,
        inst.click_through,
        true,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    if inst.collapsed {
        hide_native_window(&format!("pin_{}", inst.pin_id), inst.hwnd_raw);
        return Ok(());
    }
    let alpha = (inst.opacity.clamp(0.1, 1.0) * 255.0).round() as u8;
    present_bgra_layered_fast(
        &format!("pin_{}", inst.pin_id),
        hwnd,
        rect,
        8,
        alpha,
        true,
        &inst.image,
    )
}

/// 创建/更新并绘制 `Tools3000_PinWindow` 原生窗口（`SWP_NOACTIVATE` 保焦）。
pub fn sync_pin_main_window(inst: &mut PinHostInstance, no_activate: bool) -> Result<(), String> {
    let rect = inst.rect;
    let hwnd = ensure_layered_popup_window(
        &mut inst.hwnd_raw,
        CLASS_PIN_WINDOW,
        "Tools3000 Pin",
        Some(pin_window_wnd_proc),
        IDC_SIZEALL,
        rect,
        inst.click_through,
        no_activate,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    if inst.collapsed {
        hide_native_window(&format!("pin_{}", inst.pin_id), inst.hwnd_raw);
        return sync_pin_fold_peek_window(inst);
    }
    hide_native_window(&format!("pin_fold_{}", inst.pin_id), inst.fold_peek.hwnd_raw);

    let alpha = (inst.opacity.clamp(0.1, 1.0) * 255.0).round() as u8;
    let img = inst.image.clone();
    let locked = inst.locked;
    present_layered_d2d_window(
        &format!("pin_{}", inst.pin_id),
        hwnd,
        rect,
        8,
        alpha,
        no_activate,
        None,
        |_gfx, rt, palette, _style| {
            let w = rect.width().max(1) as f32;
            let h = rect.height().max(1) as f32;
            draw_image_buf_d2d(rt, &img, RectF::new(0.0, 0.0, w, h), 1.0);
            let border_col = if locked {
                palette.accent
            } else {
                palette.panel_border
            };
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(border_col), None) } {
                let rr = rounded_rect(rect_f(0.5, 0.5, w - 0.5, h - 0.5), 8.0);
                unsafe {
                    rt.DrawRoundedRectangle(&rr, &br, if locked { 2.0 } else { 1.0 }, None);
                }
            }
        },
    )?;

    sync_pin_note_caption_window(inst)?;
    Ok(())
}

/// 同步边框高亮窗 `Tools3000_PinBorderChromeWindow`。
pub fn sync_pin_border_chrome(inst: &mut PinHostInstance) -> Result<(), String> {
    if !inst.border_chrome.visible || inst.collapsed {
        hide_native_window(
            &format!("pin_border_{}", inst.pin_id),
            inst.border_chrome.hwnd_raw,
        );
        return Ok(());
    }
    let b_rect = RectI::new(
        inst.rect.left - 3,
        inst.rect.top - 3,
        inst.rect.right + 3,
        inst.rect.bottom + 3,
    );
    inst.border_chrome.rect = b_rect;
    let hwnd = ensure_layered_popup_window(
        &mut inst.border_chrome.hwnd_raw,
        CLASS_PIN_BORDER_CHROME,
        "Tools3000 Pin Border",
        Some(passive_layered_wnd_proc),
        IDC_ARROW,
        b_rect,
        true,
        true,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);
    present_layered_d2d_window(
        &format!("pin_border_{}", inst.pin_id),
        hwnd,
        b_rect,
        10,
        245,
        true,
        None,
        |_gfx, rt, palette, _| {
            let w = b_rect.width().max(1) as f32;
            let h = b_rect.height().max(1) as f32;
            let col = if palette.is_high_contrast {
                palette.primary_text
            } else {
                palette.accent
            };
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(col), None) } {
                let rr = rounded_rect(rect_f(1.5, 1.5, w - 1.5, h - 1.5), 10.0);
                unsafe {
                    rt.DrawRoundedRectangle(&rr, &br, 2.5, None);
                }
            }
        },
    )
}

/// 同步贴图悬浮操作条 `Tools3000_PinFloatingBarWindow`。
pub fn sync_pin_floating_bar(inst: &mut PinHostInstance) -> Result<(), String> {
    if !inst.floating_bar.visible || inst.note_popup.open || inst.collapsed {
        hide_native_window(
            &format!("pin_bar_{}", inst.pin_id),
            inst.floating_bar.hwnd_raw,
        );
        return Ok(());
    }
    let bar_w = 276;
    let bar_h = 38;
    let x = inst.rect.left + ((inst.rect.width() - bar_w) / 2);
    let y = (inst.rect.top - bar_h - 8).max(8);
    let bar_rect = RectI::new(x, y, x + bar_w, y + bar_h);
    inst.floating_bar.anchor_rect = bar_rect;

    let hwnd = ensure_layered_popup_window(
        &mut inst.floating_bar.hwnd_raw,
        CLASS_PIN_FLOATING_BAR,
        "Tools3000 Pin Floating Bar",
        Some(pin_floating_bar_wnd_proc),
        IDC_HAND,
        bar_rect,
        false,
        true,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let snap = OverlayThemeHub::global().snapshot();
    let bq = make_backdrop_query(bar_rect, &snap);
    let locked = inst.locked;
    present_layered_d2d_window(
        &format!("pin_bar_{}", inst.pin_id),
        hwnd,
        bar_rect,
        10,
        248,
        true,
        Some(&bq),
        |gfx, rt, palette, style| {
            draw_themed_card_d2d(rt, bar_w as f32, bar_h as f32, 10.0, palette, style);
            let labels = [
                "Copy",
                "Edit",
                "Note",
                if locked { "Unlock" } else { "Lock" },
                "Fold",
                "Close",
            ];
            let btn_w = (bar_w as f32 - 12.0) / labels.len() as f32;
            for (idx, lbl) in labels.iter().enumerate() {
                let bx = 6.0 + idx as f32 * btn_w;
                let rc = RectF::new(bx, 4.0, bx + btn_w, bar_h as f32 - 4.0);
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    lbl,
                    rc,
                    palette.primary_text,
                    12.0,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                );
            }
        },
    )
}

/// 同步贴图右键菜单 `Tools3000_PinContextMenu`。
pub fn sync_pin_context_menu(inst: &mut PinHostInstance) -> Result<(), String> {
    if !inst.context_menu.visible {
        hide_native_window(
            &format!("pin_menu_{}", inst.pin_id),
            inst.context_menu.hwnd_raw,
        );
        return Ok(());
    }
    let item_h = 30;
    let w = 168;
    let h = (inst.context_menu.items.len().max(1) as i32) * item_h + 12;
    let rect = RectI::new(
        inst.context_menu.screen_x,
        inst.context_menu.screen_y,
        inst.context_menu.screen_x + w,
        inst.context_menu.screen_y + h,
    );
    let hwnd = ensure_layered_popup_window(
        &mut inst.context_menu.hwnd_raw,
        CLASS_PIN_CONTEXT_MENU,
        "Tools3000 Pin Context Menu",
        Some(pin_context_menu_wnd_proc),
        IDC_ARROW,
        rect,
        false,
        false,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let items = inst.context_menu.items.clone();
    present_layered_d2d_window(
        &format!("pin_menu_{}", inst.pin_id),
        hwnd,
        rect,
        8,
        250,
        false,
        None,
        |gfx, rt, palette, style| {
            draw_themed_card_d2d(rt, w as f32, h as f32, 8.0, palette, style);
            for (idx, item) in items.iter().enumerate() {
                let y = 6.0 + (idx as f32) * item_h as f32;
                draw_themed_text_d2d(
                    gfx,
                    rt,
                    item,
                    RectF::new(14.0, y, w as f32 - 12.0, y + item_h as f32),
                    palette.primary_text,
                    12.5,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                );
            }
        },
    )
}

/// 同步贴图折叠窥视窗 `Tools3000_PinFoldPeekWindow`。
pub fn sync_pin_fold_peek_window(inst: &mut PinHostInstance) -> Result<(), String> {
    if !inst.collapsed {
        hide_native_window(
            &format!("pin_fold_{}", inst.pin_id),
            inst.fold_peek.hwnd_raw,
        );
        return Ok(());
    }
    let rect = RectI::new(
        inst.rect.left,
        inst.rect.top,
        inst.rect.left + 96,
        inst.rect.top + 36,
    );
    inst.fold_peek.peek_rect = rect;
    inst.fold_peek.visible = true;
    let hwnd = ensure_layered_popup_window(
        &mut inst.fold_peek.hwnd_raw,
        CLASS_PIN_FOLD_PEEK,
        "Tools3000 Pin Fold Peek",
        Some(passive_layered_wnd_proc),
        IDC_HAND,
        rect,
        false,
        true,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);
    let label = format!("Pin #{}", inst.pin_id);
    present_layered_d2d_window(
        &format!("pin_fold_{}", inst.pin_id),
        hwnd,
        rect,
        8,
        245,
        true,
        None,
        |gfx, rt, palette, style| {
            draw_themed_card_d2d(rt, 96.0, 36.0, 8.0, palette, style);
            draw_themed_text_d2d(
                gfx,
                rt,
                &label,
                RectF::new(8.0, 4.0, 88.0, 32.0),
                palette.primary_text,
                12.0,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
            );
        },
    )
}

/// 同步贴图正下方独立备注字幕胶囊 `Tools3000_PinNoteCaptionWindow`。
pub fn sync_pin_note_caption_window(inst: &mut PinHostInstance) -> Result<(), String> {
    if !inst.note_caption.visible || inst.note_caption.caption.trim().is_empty() || inst.collapsed
    {
        hide_native_window(
            &format!("pin_caption_{}", inst.pin_id),
            inst.note_caption.hwnd_raw,
        );
        return Ok(());
    }
    let cap_w = inst.rect.width().clamp(140, 420);
    let cap_h = 30;
    let x = inst.rect.left + ((inst.rect.width() - cap_w) / 2);
    let y = inst.rect.bottom + 6;
    let rect = RectI::new(x, y, x + cap_w, y + cap_h);
    inst.note_caption.rect = rect;

    let hwnd = ensure_layered_popup_window(
        &mut inst.note_caption.hwnd_raw,
        CLASS_PIN_NOTE_CAPTION,
        "Tools3000 Pin Note Caption",
        Some(passive_layered_wnd_proc),
        IDC_ARROW,
        rect,
        false,
        true,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);

    let text = inst.note_caption.caption.clone();
    present_layered_d2d_window(
        &format!("pin_caption_{}", inst.pin_id),
        hwnd,
        rect,
        8,
        245,
        true,
        None,
        |gfx, rt, palette, style| {
            draw_themed_card_d2d(rt, cap_w as f32, cap_h as f32, 8.0, palette, style);
            draw_themed_text_d2d(
                gfx,
                rt,
                &text,
                RectF::new(10.0, 2.0, cap_w as f32 - 10.0, cap_h as f32 - 2.0),
                palette.primary_text,
                12.0,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
            );
        },
    )
}

/// 打开或更新带真实 `"EDIT"` 子控件的备注编辑弹出框 `Tools3000_PinNotePopup`（主动夺取前台焦点可直打字）。
pub fn show_pin_note_popup_window(inst: &mut PinHostInstance) -> Result<(), String> {
    // 互斥约束：打开备注编辑器时强制收起外部工具栏防遮挡
    inst.floating_bar.visible = false;
    hide_native_window(
        &format!("pin_bar_{}", inst.pin_id),
        inst.floating_bar.hwnd_raw,
    );

    let w = 280;
    let h = 44;
    let x = inst.rect.left + ((inst.rect.width() - w) / 2);
    let y = inst.rect.bottom + 8;
    let rect = RectI::new(x, y, x + w, y + h);
    inst.note_popup.rect = rect;
    inst.note_popup.open = true;

    let hinst = ensure_class_registered(CLASS_PIN_NOTE_POPUP, Some(pin_note_popup_wnd_proc), IDC_ARROW)?;
    let existing = inst.note_popup.hwnd_raw;
    let hwnd = if existing != 0 {
        let hw = HWND(existing as *mut c_void);
        unsafe {
            let _ = SetWindowPos(hw, None, rect.left, rect.top, w, h, SWP_NOMOVE | SWP_NOSIZE);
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
                windows::Win32::UI::WindowsAndMessaging::WS_POPUP | WS_BORDER,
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

    // 确保拥有真实 Win32 EDIT 子控件
    let edit_hwnd = ensure_note_popup_edit_child(hwnd, inst.pin_id, w, h, &inst.note_popup.draft_text);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        if !edit_hwnd.0.is_null() {
            let _ = SetFocus(Some(edit_hwnd));
            let len = GetWindowTextLengthW(edit_hwnd) as isize;
            let _ = PostMessageW(Some(edit_hwnd), EM_SETSEL, WPARAM(len as usize), LPARAM(len));
        }
    }
    Ok(())
}

fn ensure_note_popup_edit_child(
    parent: HWND,
    pin_id: u64,
    w: i32,
    h: i32,
    initial_text: &str,
) -> HWND {
    let existing = note_edit_controls()
        .lock()
        .ok()
        .and_then(|g| g.get(&(parent.0 as isize)).map(|(e, _)| HWND(*e as *mut c_void)));
    let edit = if let Some(eh) = existing {
        if !eh.0.is_null() {
            eh
        } else {
            HWND::default()
        }
    } else {
        HWND::default()
    };

    if edit.0.is_null() {
        let cls_w = to_wide("EDIT");
        let empty_w = to_wide(initial_text);
        let style = WINDOW_STYLE(WS_CHILD.0 | WS_VISIBLE.0 | (ES_LEFT as u32) | (ES_AUTOHSCROLL as u32));
        let eh = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(empty_w.as_ptr()),
                style,
                8,
                8,
                (w - 16).max(80),
                (h - 16).max(24),
                Some(parent),
                None,
                None,
                None,
            )
        }
        .unwrap_or_default();
        if !eh.0.is_null() {
            let prev = unsafe { SetWindowLongPtrW(eh, GWLP_WNDPROC, pin_note_edit_subclass_proc as *const () as isize) };
            if ORIG_EDIT_PROC.load(Ordering::Acquire) == 0 && prev != 0 {
                ORIG_EDIT_PROC.store(prev, Ordering::Release);
            }
            unsafe {
                SetWindowLongPtrW(eh, GWLP_USERDATA, parent.0 as isize);
                let _ = PostMessageW(Some(eh), WM_SETFONT, WPARAM(0), LPARAM(1));
            }
            if let Ok(mut g) = note_edit_controls().lock() {
                g.insert(parent.0 as isize, (eh.0 as isize, pin_id));
            }
        }
        eh
    } else {
        let wide = to_wide(initial_text);
        unsafe {
            let _ = SetWindowTextW(edit, PCWSTR(wide.as_ptr()));
        }
        edit
    }
}

/// 同步贴图分组栏 `Tools3000_PinGroupBarOverlay`。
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
        Some(passive_layered_wnd_proc),
        IDC_ARROW,
        bar_rect,
        false,
        true,
        false,
        0,
    )?;
    let title = format!("Group {group_id} ({member_count})");
    present_layered_d2d_window(
        &format!("pin_group_{group_id}"),
        hwnd,
        bar_rect,
        8,
        245,
        true,
        None,
        |gfx, rt, palette, style| {
            let w = bar_rect.width().max(1) as f32;
            let h = bar_rect.height().max(1) as f32;
            draw_themed_card_d2d(rt, w, h, 8.0, palette, style);
            draw_themed_text_d2d(
                gfx,
                rt,
                &title,
                RectF::new(10.0, 2.0, w - 10.0, h - 2.0),
                palette.accent,
                12.0,
                TextWeight::SemiBold,
                TextAlign::Leading,
                TextParaAlign::Center,
            );
        },
    )
}

/// 同步贴图翻译控制条 `Tools3000_PinTranslateBarWindow`。
pub fn sync_pin_translate_bar_window(inst: &mut PinHostInstance) -> Result<(), String> {
    if !inst.translate_bar.visible {
        hide_native_window(
            &format!("pin_tr_{}", inst.pin_id),
            inst.translate_bar.hwnd_raw,
        );
        return Ok(());
    }
    let rect = RectI::new(
        inst.rect.left,
        inst.rect.bottom + 40,
        inst.rect.left + 240,
        inst.rect.bottom + 74,
    );
    inst.translate_bar.rect = rect;
    let hwnd = ensure_layered_popup_window(
        &mut inst.translate_bar.hwnd_raw,
        CLASS_PIN_TRANSLATE_BAR,
        "Tools3000 Pin Translate",
        Some(passive_layered_wnd_proc),
        IDC_HAND,
        rect,
        false,
        true,
        false,
        inst.pin_id as isize,
    )?;
    register_hwnd_pin_id(hwnd, inst.pin_id);
    let label = format!("Translate -> {}", inst.translate_bar.target_lang);
    present_layered_d2d_window(
        &format!("pin_tr_{}", inst.pin_id),
        hwnd,
        rect,
        8,
        245,
        true,
        None,
        |gfx, rt, palette, style| {
            draw_themed_card_d2d(rt, 240.0, 34.0, 8.0, palette, style);
            draw_themed_text_d2d(
                gfx,
                rt,
                &label,
                RectF::new(10.0, 2.0, 230.0, 32.0),
                palette.primary_text,
                12.0,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
            );
        },
    )
}

/// 销毁贴图实例关联的全部 Win32 句柄（跨线程安全，绝不死锁）。
pub fn destroy_pin_host_windows(inst: &PinHostInstance) {
    let mut raw_list = [
        inst.hwnd_raw,
        inst.border_chrome.hwnd_raw,
        inst.floating_bar.hwnd_raw,
        inst.context_menu.hwnd_raw,
        inst.fold_peek.hwnd_raw,
        inst.note_caption.hwnd_raw,
        inst.note_popup.hwnd_raw,
        inst.translate_bar.hwnd_raw,
    ];
    for raw in &mut raw_list {
        if *raw != 0 {
            let hw = HWND(*raw as *mut c_void);
            unregister_hwnd_pin_id(hw);
            destroy_native_window("pin_host_child", raw);
        }
    }
}

unsafe extern "system" fn pin_window_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                if let Ok(mut d) = drag_state().lock() {
                    let mut rc = RECT::default();
                    let _ = unsafe {
                        windows::Win32::UI::WindowsAndMessaging::GetWindowRect(hwnd, &mut rc)
                    };
                    d.dragging_pin_id = pin_id;
                    d.start_cursor = (pt.x, pt.y);
                    d.start_rect = RectI::new(rc.left, rc.top, rc.right, rc.bottom);
                }
                let _ = unsafe { SetForegroundWindow(hwnd) };
                handle_pin_click_action(pin_id);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Ok(d) = drag_state().lock()
                && d.dragging_pin_id != 0
            {
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let dx = pt.x - d.start_cursor.0;
                let dy = pt.y - d.start_cursor.1;
                let pid = d.dragging_pin_id;
                let base = d.start_rect;
                drop(d);
                handle_pin_drag_move(pid, base, dx, dy);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Ok(mut d) = drag_state().lock() {
                d.dragging_pin_id = 0;
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK | WM_MBUTTONUP => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let _ = crate::capture::pin_windows::close_pin_window(pin_id);
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                open_pin_context_menu(pin_id, pt.x, pt.y);
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let delta = ((wparam.0 >> 16) as u16) as i16;
                let alt_down = unsafe {
                    GetKeyState(VK_MENU.0 as i32) < 0 || GetAsyncKeyState(VK_MENU.0 as i32) < 0
                };
                let ctrl_or_shift = unsafe {
                    GetKeyState(VK_CONTROL.0 as i32) < 0
                        || GetAsyncKeyState(VK_CONTROL.0 as i32) < 0
                        || GetKeyState(VK_SHIFT.0 as i32) < 0
                        || GetAsyncKeyState(VK_SHIFT.0 as i32) < 0
                };
                if ctrl_or_shift && !alt_down {
                    handle_pin_opacity_wheel(pin_id, delta);
                } else {
                    handle_pin_zoom_wheel(pin_id, delta, alt_down);
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let vk = wparam.0 as u16;
                if vk == VK_ESCAPE.0 {
                    let _ = crate::capture::pin_windows::close_pin_window(pin_id);
                } else if vk == VK_F2.0 {
                    handle_pin_f2_shortcut(pin_id);
                } else if vk == b'E' as u16 {
                    handle_pin_edit_shortcut(pin_id);
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let _ = crate::capture::pin_windows::close_pin_window(pin_id);
            } else {
                unsafe {
                    let _ = ShowWindow(hwnd, SW_HIDE);
                }
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe {
            windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
        },
    }
}

unsafe extern "system" fn pin_floating_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONUP => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let x = (lparam.0 & 0xFFFF) as i16 as i32;
                let mut rc = RECT::default();
                let _ = unsafe { GetClientRect(hwnd, &mut rc) };
                let bw = (rc.right - rc.left).max(1);
                let idx = (x * 6) / bw;
                match idx {
                    1 => handle_pin_edit_shortcut(pin_id),
                    2 => handle_pin_f2_shortcut(pin_id),
                    3 => {
                        crate::capture::pin_windows::toggle_pin_lock(pin_id);
                    }
                    4 => {
                        crate::capture::pin_windows::toggle_pin_fold(pin_id);
                    }
                    5 => {
                        let _ = crate::capture::pin_windows::close_pin_window(pin_id);
                    }
                    _ => {}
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
        _ => unsafe {
            windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
        },
    }
}

unsafe extern "system" fn pin_context_menu_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONUP => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                let idx = ((y - 6).max(0)) / 30;
                crate::capture::pin_windows::execute_pin_context_menu_item(pin_id, idx as usize);
            }
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        _ => unsafe {
            windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
        },
    }
}

unsafe extern "system" fn pin_note_popup_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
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
            if let Ok(mut g) = note_edit_controls().lock() {
                g.remove(&(hwnd.0 as isize));
            }
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe {
            windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
        },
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
    }
    let orig = ORIG_EDIT_PROC.load(Ordering::Acquire);
    if orig != 0 {
        let proc: WNDPROC = unsafe { std::mem::transmute::<isize, WNDPROC>(orig) };
        unsafe { CallWindowProcW(proc, hwnd, msg, wparam, lparam) }
    } else {
        unsafe {
            windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }
}

fn read_edit_text_for_popup(popup_hwnd: HWND) -> String {
    let edit_opt = note_edit_controls()
        .lock()
        .ok()
        .and_then(|g| g.get(&(popup_hwnd.0 as isize)).map(|(e, _)| HWND(*e as *mut c_void)));
    if let Some(edit) = edit_opt {
        read_edit_text_direct(edit)
    } else {
        String::new()
    }
}

fn read_edit_text_direct(edit: HWND) -> String {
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

unsafe extern "system" fn passive_layered_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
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
        _ => unsafe {
            windows::Win32::UI::WindowsAndMessaging::DefWindowProcW(hwnd, msg, wparam, lparam)
        },
    }
}
