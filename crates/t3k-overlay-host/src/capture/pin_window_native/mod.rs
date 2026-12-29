//! 贴图家族 9+1 类原生 Win32 窗体过程与 D2D 绘制引擎 (`capture/pin_window_native/mod.rs`)。
//!
//! 类名清单：
//! 1. `Tools3000_PinWindow`（激活 `CS_DBLCLKS` + 零发丝线纯图画布 + 缩放/透明度 HUD 定时自动擦除 + 悬停走廊自动显隐）
//! 2. `Tools3000_PinBorderChromeWindow`（4 种边框风格 + `WDA_EXCLUDEFROMCAPTURE`）
//! 3. `Tools3000_PinFloatingBarWindow`（三态纯矢量悬浮操作栏 + 空隙防误触 + 悬停走廊）
//! 4. `Tools3000_PinContextMenu` + `Tools3000_PinContextSubmenu`
//! 5. `Tools3000_PinGroupBarOverlay`（激活 `CS_DBLCLKS` + 真实 `AutoPeek`）
//! 6. `Tools3000_PinFoldPeekWindow`
//! 7. `Tools3000_PinNoteCaptionWindow`
//! 8. `Tools3000_PinNotePopup`（含 `"EDIT"` 子控件与 `EN_CHANGE` 实时刷新清空按钮）
//! 9. `Tools3000_PinTranslateBarWindow`（源语/目标语菜单选择 + 重译 + 悬停自动隐显）
//! 10. `Tools3000_PinTextReplaceEditPopup`（原位改字行内 `"EDIT"` 编辑窗）

pub mod chrome_and_bar;
pub mod context_menu;
pub mod context_menu_model;
pub mod group_bar;
pub mod note_and_group;
pub mod note_popup;
pub mod translate_bar;

pub use chrome_and_bar::{sync_pin_border_chrome, sync_pin_floating_bar, sync_pin_fold_peek_window};
pub use context_menu::hide_pin_context_menu_window;
#[allow(unused_imports)]
pub use context_menu::{open_pin_standalone_submenu, sync_pin_context_menu};
#[allow(unused_imports)]
pub use note_and_group::{
    hide_pin_text_replace_edit_popup, mark_pin_note_popup_closed, refresh_global_group_bar_window,
    refresh_global_group_bar_window_ex, refresh_global_group_bar_window_fast,
    show_pin_note_popup_window, show_pin_text_replace_edit_popup, sync_pin_group_bar_window,
    sync_pin_note_caption_window, sync_pin_note_caption_window_fast,
    trigger_global_group_bar_transient_peek,
};
#[allow(unused_imports)]
pub use translate_bar::{sync_pin_translate_bar_window, sync_pin_translate_bar_window_fast};

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::{Mutex, OnceLock};

use t3k_capture_pin::{
    PinEscapeAction, PinShortcutAction, resolve_pin_escape_action, resolve_pin_key_down,
};
use t3k_graphics::{
    ColorF, ImageBuf, PixelFormat, RectF, RectI, VectorIconId, resize_area, resize_bilinear,
};
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Foundation::{
    GlobalFree, HANDLE, HGLOBAL, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES,
    D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, ID2D1Bitmap, ID2D1DeviceContext, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::BITMAPINFOHEADER;
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::Ime::{
    CPS_CANCEL, HIMC, IACE_DEFAULT, ISC_SHOWUIALLCANDIDATEWINDOW, ISC_SHOWUICOMPOSITIONWINDOW,
    ImmAssociateContextEx, ImmGetContext, ImmGetVirtualKey, ImmNotifyIME, ImmReleaseContext,
    NI_COMPOSITIONSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_KEYUP, MAPVK_VSC_TO_VK, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, SendInput,
    SetActiveWindow, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VIRTUAL_KEY,
    VK_CONTROL, VK_F2, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_MENU, VK_PROCESSKEY, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CS_DBLCLKS, CreateWindowExW, DefWindowProcW, GCL_STYLE, GetClassLongPtrW,
    GetCursorPos, GetForegroundWindow, GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId,
    HWND_NOTOPMOST, HWND_TOPMOST, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IsWindow, KillTimer,
    LoadCursorW, MA_ACTIVATE, SC_CONTEXTHELP, SC_KEYMENU, SM_REMOTESESSION, SW_HIDE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetClassLongPtrW,
    SetCursor, SetForegroundWindow, SetTimer, SetWindowDisplayAffinity, SetWindowPos, ShowWindow,
    WDA_EXCLUDEFROMCAPTURE, WM_CLOSE, WM_CREATE, WM_DESTROY, WM_HELP, WM_IME_CHAR,
    WM_IME_COMPOSITION, WM_IME_ENDCOMPOSITION, WM_IME_SETCONTEXT, WM_IME_STARTCOMPOSITION,
    WM_KEYDOWN, WM_KILLFOCUS, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONUP,
    WM_MOUSEACTIVATE, WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONUP, WM_SETFOCUS, WM_SYSCHAR,
    WM_SYSCOMMAND, WM_SYSKEYDOWN, WM_SYSKEYUP, WM_TIMER, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Interface, PCWSTR};

use crate::capture::pin_windows::{
    PinHostInstance, WM_APP_PIN_OCR_DONE, WM_APP_PIN_TRANSLATE_DONE, adjust_pin_opacity_by_delta,
    adjust_pin_zoom_by_factor, annotate_pin_selected_text, assign_pin_to_group,
    auto_group_ungrouped_pins, begin_pin_text_replace_edit_at_client_pt, close_pin_window,
    consume_pending_pin_ocr, consume_pending_pin_translate, copy_all_pin_ocr_text,
    copy_pin_ocr_or_image, expire_pin_hud_if_due, flip_pin_horizontal, flip_pin_vertical,
    handle_pin_click_action, handle_pin_double_click, handle_pin_drag_end,
    handle_pin_drag_move_with_mods, handle_pin_edit_shortcut, handle_pin_f2_shortcut,
    handle_pin_hover_enter, handle_pin_middle_click, handle_pin_opacity_wheel_fine,
    handle_pin_zoom_wheel_at, navigate_pin_history, nudge_pin_position, open_pin_context_menu,
    paste_pin_history_or_clipboard, pin_registry, redo_pin_markup, reset_pin_scale, rotate_pin_ccw,
    rotate_pin_cw, save_pin_image_to_disk, select_all_pin_ocr_text, set_global_group_filter,
    set_pin_opacity, start_pin_inplace_translate, tick_pin_hover_bridge, toggle_pin_always_on_top,
    toggle_pin_border_chrome, toggle_pin_click_through, toggle_pin_fold, toggle_pin_gif_playback,
    toggle_pin_grayscale, toggle_pin_invert, toggle_pin_ocr_mode, toggle_pin_translation_overlay,
    undo_pin_markup, update_pin_fold_peek_hover, update_pin_ocr_drag_selection,
};
use crate::native_win::{
    color_to_d2d, crop_image_buf, destroy_native_window, draw_themed_text_d2d,
    ensure_class_registered, ensure_layered_popup_window, hide_native_window, now_epoch_ms,
    present_bgra_layered_fast, present_bgra_layered_fast_untracked, present_layered_d2d_window,
    rect_f_to_d2d, render_vector_icon_d2d, to_wide_null,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};

pub const CLASS_PIN_WINDOW: &str = "Tools3000_PinWindow";
pub const CLASS_PIN_BORDER_CHROME: &str = "Tools3000_PinBorderChromeWindow";
pub const CLASS_PIN_FLOATING_BAR: &str = "Tools3000_PinFloatingBarWindow";
pub const CLASS_PIN_CONTEXT_MENU: &str = "Tools3000_PinContextMenu";
pub const CLASS_PIN_GROUP_BAR: &str = "Tools3000_PinGroupBarOverlay";
pub const CLASS_PIN_FOLD_PEEK: &str = "Tools3000_PinFoldPeekWindow";
pub const CLASS_PIN_NOTE_CAPTION: &str = "Tools3000_PinNoteCaptionWindow";
pub const CLASS_PIN_NOTE_POPUP: &str = "Tools3000_PinNotePopup";
pub const CLASS_PIN_TRANSLATE_BAR: &str = "Tools3000_PinTranslateBarWindow";
pub const CLASS_PIN_TEXT_REPLACE_POPUP: &str = "Tools3000_PinTextReplaceEditPopup";

const CF_DIB_FMT: u32 = 8;
const CF_UNICODETEXT_FMT: u32 = 13;
const TIMER_FOLD_PEEK_ID: usize = 0x5A01;
const TIMER_HUD_EXPIRE_ID: usize = 0x5A02;
const TIMER_HOVER_BRIDGE_ID: usize = 0x5A03;
pub const ALT_MENU_SUPPRESS_MASK_VK: u16 = 0xFC; // VK_NONAME
pub const INTERNAL_KEYBOARD_EXTRA_TAG: usize = 0x5433_4B42; // "T3KB"

/// 统一 `KeyboardPipeline` 拦截：屏蔽所有贴图家族窗口的 `SC_KEYMENU` / `SC_CONTEXTHELP` / `WM_HELP` 防抢焦。
#[inline]
pub(crate) fn filter_pin_window_sys_help(msg: u32, wparam: WPARAM) -> Option<LRESULT> {
    match msg {
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                Some(LRESULT(0))
            } else {
                None
            }
        }
        WM_HELP => Some(LRESULT(1)),
        _ => None,
    }
}

/// 零越界为指定窗口所属窗口类激活 `CS_DBLCLKS`，彻底修复 `WM_LBUTTONDBLCLK` 100% 失效。
pub(crate) fn enable_class_dblclks(hwnd: HWND) {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return;
    }
    unsafe {
        let old = GetClassLongPtrW(hwnd, GCL_STYLE);
        if (old as u32 & CS_DBLCLKS.0) == 0 {
            let next = (old as isize) | (CS_DBLCLKS.0 as isize);
            let _ = SetClassLongPtrW(hwnd, GCL_STYLE, next);
        }
    }
}

/// 为指定贴图主窗挂接 HUD 到期自动擦除定时器，绝不永久残留在贴图画面上。
pub fn arm_pin_hud_expire_timer(hwnd_raw: usize, duration_ms: u32) {
    if hwnd_raw == 0 {
        return;
    }
    let hw = HWND(hwnd_raw as *mut c_void);
    if unsafe { IsWindow(Some(hw)).as_bool() } {
        unsafe {
            let _ = SetTimer(Some(hw), TIMER_HUD_EXPIRE_ID, duration_ms.saturating_add(30), None);
        }
    }
}

/// 为指定贴图主窗挂接 60ms 安全悬停走廊巡检定时器（控制悬浮工具栏与翻译条延迟自动隐藏）。
pub fn arm_pin_hover_bridge_timer(hwnd_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    let hw = HWND(hwnd_raw as *mut c_void);
    if unsafe { IsWindow(Some(hw)).as_bool() } {
        unsafe {
            let _ = SetTimer(Some(hw), TIMER_HOVER_BRIDGE_ID, 60, None);
        }
    }
}

/// 构造 `0xFC` (`VK_NONAME`) 菜单中和脉冲（KeyDown + KeyUp + `T3KB` 内部标签）。
pub fn build_alt_menu_neutralize_inputs() -> [INPUT; 2] {
    [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(ALT_MENU_SUPPRESS_MASK_VK),
                    wScan: 0,
                    dwFlags: KEYBD_EVENT_FLAGS(0),
                    time: 0,
                    dwExtraInfo: INTERNAL_KEYBOARD_EXTRA_TAG,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(ALT_MENU_SUPPRESS_MASK_VK),
                    wScan: 0,
                    dwFlags: KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: INTERNAL_KEYBOARD_EXTRA_TAG,
                },
            },
        },
    ]
}

/// 在消费 `Alt+滚轮` 后注入无害 `0xFC` (`VK_NONAME`) 菜单中和脉冲。
pub fn emit_alt_menu_neutralize_pulse() {
    if crate::ipc_client::OverlayIpcClient::global().has_pipe_session() {
        let _ = crate::ipc_client::OverlayIpcClient::global()
            .notify_host("pin.neutralizeAltMenu", serde_json::json!({}));
    } else {
        let inputs = build_alt_menu_neutralize_inputs();
        unsafe {
            let _ = SendInput(&inputs, size_of::<INPUT>() as i32);
        }
    }
}

fn pin_ime_state_cache() -> &'static Mutex<HashMap<isize, bool>> {
    static CACHE: OnceLock<Mutex<HashMap<isize, bool>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

#[inline]
fn normalize_modifier_vk(vk: u16) -> u16 {
    if vk == VK_LSHIFT.0 || vk == VK_RSHIFT.0 {
        VK_SHIFT.0
    } else if vk == VK_LCONTROL.0 || vk == VK_RCONTROL.0 {
        VK_CONTROL.0
    } else if vk == VK_LMENU.0 || vk == VK_RMENU.0 {
        VK_MENU.0
    } else {
        vk
    }
}

fn cancel_active_ime_composition(hwnd: HWND) {
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    unsafe {
        let himc = ImmGetContext(hwnd);
        if !himc.is_invalid() && !himc.0.is_null() {
            let _ = ImmNotifyIME(himc, NI_COMPOSITIONSTR, CPS_CANCEL, 0);
            let _ = ImmReleaseContext(hwnd, himc);
        }
    }
}

fn sync_pin_ime_state(hwnd: HWND, allow_text_input: bool, force: bool) {
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        if let Ok(mut c) = pin_ime_state_cache().lock() {
            c.remove(&(hwnd.0 as isize));
        }
        return;
    }
    if !force
        && let Ok(c) = pin_ime_state_cache().lock()
        && c.get(&(hwnd.0 as isize)).copied() == Some(allow_text_input)
    {
        return;
    }
    if !allow_text_input {
        cancel_active_ime_composition(hwnd);
        unsafe {
            let _ = ImmAssociateContextEx(hwnd, HIMC::default(), 0);
        }
    } else {
        unsafe {
            let _ = ImmAssociateContextEx(hwnd, HIMC::default(), IACE_DEFAULT);
        }
    }
    if let Ok(mut c) = pin_ime_state_cache().lock() {
        c.insert(hwnd.0 as isize, allow_text_input);
    }
}

/// 解析中文 IME 吞键产生的 `VK_PROCESSKEY (0xE5)` 为真实快捷键虚键。
pub fn resolve_pin_shortcut_vk_from_process_key(
    vk: u16,
    lparam: isize,
    imm_vk: u16,
    allow_text_input: bool,
) -> u16 {
    if allow_text_input || vk != VK_PROCESSKEY.0 {
        return vk;
    }
    if imm_vk != 0 && imm_vk != VK_PROCESSKEY.0 {
        return normalize_modifier_vk(imm_vk);
    }
    let scan_code = ((lparam as usize >> 16) & 0xFF) as u32;
    if scan_code == 0 {
        return vk;
    }
    let is_extended = ((lparam as usize) & (1usize << 24)) != 0;
    let mut mapped = 0u32;
    if is_extended {
        mapped = unsafe { MapVirtualKeyW(0xE000 | scan_code, MAPVK_VSC_TO_VK_EX) };
    }
    if mapped == 0 {
        mapped = unsafe { MapVirtualKeyW(scan_code, MAPVK_VSC_TO_VK_EX) };
    }
    if mapped == 0 {
        mapped = unsafe { MapVirtualKeyW(scan_code, MAPVK_VSC_TO_VK) };
    }
    if mapped != 0 && mapped as u16 != VK_PROCESSKEY.0 {
        return normalize_modifier_vk(mapped as u16);
    }
    vk
}

fn resolve_pin_shortcut_vk(hwnd: HWND, vk: u16, lparam: isize, allow_text_input: bool) -> u16 {
    if allow_text_input || vk != VK_PROCESSKEY.0 {
        return vk;
    }
    let imm_vk = if !hwnd.is_invalid() && unsafe { IsWindow(Some(hwnd)).as_bool() } {
        unsafe { ImmGetVirtualKey(hwnd) as u16 }
    } else {
        0
    };
    resolve_pin_shortcut_vk_from_process_key(vk, lparam, imm_vk, allow_text_input)
}

fn is_pin_text_input_active(hwnd: HWND) -> bool {
    let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) else {
        return false;
    };
    pin_registry()
        .try_lock()
        .ok()
        .and_then(|r| r.instances.get(&pin_id).map(|i| i.text_replace_mode))
        .unwrap_or(false)
}

pub(crate) fn focus_pin_window(hwnd: HWND) {
    if hwnd.is_invalid() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return;
    }
    unsafe {
        let fg = GetForegroundWindow();
        let fg_tid = if !fg.is_invalid() && !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let self_tid = GetCurrentThreadId();
        let attached = fg_tid != 0
            && fg_tid != self_tid
            && AttachThreadInput(fg_tid, self_tid, true).as_bool();
        let _ = SetForegroundWindow(hwnd);
        let _ = BringWindowToTop(hwnd);
        if attached {
            let _ = AttachThreadInput(fg_tid, self_tid, false);
        }
        let _ = SetActiveWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}

#[derive(Default)]
struct PinDragState {
    dragging_pin_id: u64,
    selecting_ocr_pin_id: u64,
    start_cursor: (i32, i32),
    start_client: (i32, i32),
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

pub fn register_hwnd_pin_id(hwnd: HWND, pin_id: u64) {
    if !hwnd.is_invalid()
        && !hwnd.0.is_null()
        && let Ok(mut g) = hwnd_to_pin_map().lock()
    {
        g.insert(hwnd.0 as isize, pin_id);
    }
}

pub(crate) fn register_hwnd_pin_ids_batch(pairs: &[(isize, u64)]) {
    if pairs.is_empty() {
        return;
    }
    if let Ok(mut g) = hwnd_to_pin_map().lock() {
        g.reserve(pairs.len());
        for &(hwnd_raw, pin_id) in pairs {
            if hwnd_raw != 0 {
                g.insert(hwnd_raw, pin_id);
            }
        }
    }
}

pub(crate) struct PinBatchClassCache {
    hinst: HINSTANCE,
    cls_w: Vec<u16>,
    title_w: Vec<u16>,
}

impl PinBatchClassCache {
    fn new(
        class_name: &str,
        title: &str,
        wnd_proc: windows::Win32::UI::WindowsAndMessaging::WNDPROC,
        cursor_id: PCWSTR,
    ) -> Result<Self, String> {
        let hinst = ensure_class_registered(class_name, wnd_proc, cursor_id)?;
        Ok(Self {
            hinst,
            cls_w: to_wide_null(class_name),
            title_w: to_wide_null(title),
        })
    }
}

pub(crate) struct PinBatchRestoreCtx {
    pub(crate) main_cls: PinBatchClassCache,
    pub(crate) note_cls: PinBatchClassCache,
    pub(crate) tr_cls: PinBatchClassCache,
    cur_tid: u32,
    wda_exclude_supported: bool,
    dblclks_applied: bool,
    pub(crate) hwnd_pins: Vec<(isize, u64)>,
}

impl PinBatchRestoreCtx {
    pub(crate) fn new(expected_pins: usize) -> Result<Self, String> {
        let caps = RuntimeCapabilitiesHub::global().snapshot();
        let is_remote = caps.is_remote_session || unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };
        Ok(Self {
            main_cls: PinBatchClassCache::new(
                CLASS_PIN_WINDOW,
                "Tools3000 Pin",
                Some(pin_window_wnd_proc),
                IDC_SIZEALL,
            )?,
            note_cls: PinBatchClassCache::new(
                CLASS_PIN_NOTE_CAPTION,
                "Tools3000 Pin Note Caption",
                Some(note_and_group::pin_note_caption_wnd_proc_pub),
                IDC_HAND,
            )?,
            tr_cls: PinBatchClassCache::new(
                CLASS_PIN_TRANSLATE_BAR,
                "Tools3000 Pin Translate",
                Some(translate_bar::pin_translate_bar_wnd_proc_pub),
                IDC_HAND,
            )?,
            cur_tid: unsafe { GetCurrentThreadId() },
            wda_exclude_supported: !is_remote && caps.os_build >= 19041,
            dblclks_applied: false,
            hwnd_pins: Vec::with_capacity(expected_pins * 3),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn ensure_window(
        &mut self,
        which: u8,
        existing: &mut usize,
        rect: RectI,
        click_through: bool,
        exclude_from_capture: bool,
        pin_id: u64,
    ) -> Result<HWND, String> {
        let cache = match which {
            0 => &self.main_cls,
            1 => &self.note_cls,
            _ => &self.tr_cls,
        };
        let mut ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE;
        if click_through {
            ex |= WS_EX_TRANSPARENT;
        }
        let hwnd = if *existing != 0 {
            let h = HWND(*existing as *mut c_void);
            let owner_tid = unsafe { GetWindowThreadProcessId(h, None) };
            if unsafe { IsWindow(Some(h)).as_bool() } && owner_tid == self.cur_tid {
                h
            } else {
                *existing = 0;
                HWND::default()
            }
        } else {
            HWND::default()
        };
        let w = rect.width().max(1);
        let h = rect.height().max(1);
        let was_created = hwnd.0.is_null();
        let hwnd = if was_created {
            let created = unsafe {
                CreateWindowExW(
                    ex,
                    PCWSTR(cache.cls_w.as_ptr()),
                    PCWSTR(cache.title_w.as_ptr()),
                    WS_POPUP,
                    rect.left,
                    rect.top,
                    w,
                    h,
                    None,
                    None,
                    Some(cache.hinst),
                    Some((pin_id as isize) as *const c_void),
                )
            }
            .map_err(|e| format!("CreateWindowExW(batch:{which}) failed: {e}"))?;
            *existing = created.0 as usize;
            created
        } else {
            let flags = if cfg!(test) {
                SWP_NOACTIVATE | SWP_NOZORDER
            } else {
                SWP_NOACTIVATE | SWP_NOOWNERZORDER
            };
            let insert_after = if cfg!(test) { None } else { Some(HWND_TOPMOST) };
            unsafe {
                let _ = SetWindowPos(hwnd, insert_after, rect.left, rect.top, w, h, flags);
            }
            hwnd
        };
        if which == 0 && !self.dblclks_applied {
            enable_class_dblclks(hwnd);
            self.dblclks_applied = true;
        }
        if exclude_from_capture && self.wda_exclude_supported {
            unsafe {
                let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
            }
        }
        self.hwnd_pins.push((hwnd.0 as isize, pin_id));
        Ok(hwnd)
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

/// 将 UTF-8 文本写入 Windows 剪贴板 `CF_UNICODETEXT`。
pub fn write_unicode_text_to_clipboard(text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);

        let mut opened = false;
        for attempt in 0..6u8 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            if attempt < 5 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        if !opened {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(CF_UNICODETEXT_FMT, Some(HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        if !ok {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
        }
        ok
    }
}

/// 从 Windows 剪贴板读取 `CF_UNICODETEXT` 为 UTF-8 字符串。
pub fn read_clipboard_unicode_text() -> Option<String> {
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT_FMT).is_err() {
            return None;
        }
        let mut opened = false;
        for attempt in 0..6u8 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            if attempt < 5 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        if !opened {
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

        let handle = GetClipboardData(CF_UNICODETEXT_FMT).ok()?;
        let hmem = HGLOBAL(handle.0);
        let size_bytes = GlobalSize(hmem);
        if size_bytes < 2 {
            return None;
        }
        let ptr = GlobalLock(hmem) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let max_u16 = size_bytes / 2;
        let slice = std::slice::from_raw_parts(ptr, max_u16);
        let end = slice.iter().position(|&c| c == 0).unwrap_or(max_u16);
        let text = String::from_utf16_lossy(&slice[..end]);
        let _ = GlobalUnlock(hmem);
        Some(text)
    }
}

/// 从 Windows 剪贴板读取 `CF_DIB` 并解码为 BGRA8 `ImageBuf`。
pub fn read_clipboard_dib_as_image_buf() -> Option<ImageBuf> {
    unsafe {
        if IsClipboardFormatAvailable(CF_DIB_FMT).is_err() {
            return None;
        }
        let mut opened = false;
        for attempt in 0..6u8 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            if attempt < 5 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        if !opened {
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
        let hmem = HGLOBAL(handle.0);
        let size = GlobalSize(hmem);
        if size < size_of::<BITMAPINFOHEADER>() {
            return None;
        }
        let ptr = GlobalLock(hmem);
        if ptr.is_null() {
            return None;
        }
        struct LockGuard(HGLOBAL);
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

        let hdr_bytes = (hdr.biSize as usize).max(size_of::<BITMAPINFOHEADER>());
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

/// 高清缩放渲染（优先 `ID2D1DeviceContext::DrawBitmap(HIGH_QUALITY_CUBIC)`，否则面积/双线性重采样）。
pub(crate) fn draw_image_buf_high_quality_d2d(
    rt: &ID2D1RenderTarget,
    img: &ImageBuf,
    dst: RectF,
    opacity: f32,
) {
    if img.width() == 0 || img.height() == 0 || dst.width() <= 0.0 || dst.height() <= 0.0 {
        return;
    }
    let dw = dst.width().round().max(1.0) as u32;
    let dh = dst.height().round().max(1.0) as u32;
    let dc_opt = rt.cast::<ID2D1DeviceContext>().ok();

    let upload_img: ImageBuf = if dc_opt.is_none() && (dw != img.width() || dh != img.height()) {
        let straight = img.convert_to(PixelFormat::Bgra8Straight);
        let resampled = if dw < img.width() && dh < img.height() {
            resize_area(&straight, dw, dh)
        } else {
            resize_bilinear(&straight, dw, dh)
        };
        resampled
            .unwrap_or(straight)
            .convert_to(PixelFormat::Bgra8Premul)
    } else {
        img.convert_to(PixelFormat::Bgra8Premul)
    };

    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let size = D2D_SIZE_U {
        width: upload_img.width(),
        height: upload_img.height(),
    };
    let Ok(bmp): Result<ID2D1Bitmap, _> = (unsafe {
        rt.CreateBitmap(
            size,
            Some(upload_img.as_bytes().as_ptr().cast()),
            upload_img.stride() as u32,
            &props,
        )
    }) else {
        return;
    };
    let dst_rc = rect_f_to_d2d(dst);
    let safe_op = if opacity.is_finite() {
        opacity.clamp(0.05, 1.0)
    } else {
        1.0
    };
    if let Some(dc) = dc_opt {
        unsafe {
            dc.DrawBitmap(
                &bmp,
                Some(&dst_rc),
                safe_op,
                D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                None,
                None,
            );
        }
    } else {
        unsafe {
            rt.DrawBitmap(
                &bmp,
                Some(&dst_rc),
                safe_op,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
    }
}

/// 50ms 账本重建专用的高速 BGRA SHM 贴图上屏（零 D2D/DWrite COM 阻塞，`SWP_NOACTIVATE` 保焦）。
pub fn sync_pin_main_window_fast(inst: &mut PinHostInstance) -> Result<(), String> {
    sync_pin_main_window_fast_inner(inst, true)
}

pub(crate) fn sync_pin_main_window_fast_batch_ctx(
    inst: &mut PinHostInstance,
    ctx: &mut PinBatchRestoreCtx,
) -> Result<(), String> {
    let rect = inst.rect;
    let hwnd = ctx.ensure_window(
        0,
        &mut inst.hwnd_raw,
        rect,
        inst.click_through,
        false,
        inst.pin_id,
    )?;
    if inst.text_replace_mode {
        sync_pin_ime_state(hwnd, true, false);
    }
    if inst.all_hidden {
        hide_native_window(&format!("pin_{}", inst.pin_id), inst.hwnd_raw);
        return Ok(());
    }
    let alpha = (inst.opacity.clamp(0.1, 1.0) * 255.0).round() as u8;
    inst.with_active_render_image(|img| {
        present_bgra_layered_fast_untracked(hwnd, rect, alpha, true, img)
    })
}

#[allow(dead_code)]
pub(crate) fn sync_pin_main_window_fast_batch(inst: &mut PinHostInstance) -> Result<(), String> {
    sync_pin_main_window_fast_inner(inst, false)
}

fn sync_pin_main_window_fast_inner(
    inst: &mut PinHostInstance,
    track_visible: bool,
) -> Result<(), String> {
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
    enable_class_dblclks(hwnd);
    register_hwnd_pin_id(hwnd, inst.pin_id);
    if inst.text_replace_mode {
        sync_pin_ime_state(hwnd, true, false);
    }

    if inst.all_hidden {
        hide_native_window(&format!("pin_{}", inst.pin_id), inst.hwnd_raw);
        return Ok(());
    }
    let alpha = (inst.opacity.clamp(0.1, 1.0) * 255.0).round() as u8;
    inst.with_active_render_image(|img| {
        if track_visible {
            let tag = format!("pin_{}", inst.pin_id);
            present_bgra_layered_fast(&tag, hwnd, rect, 8, alpha, true, img)
        } else {
            present_bgra_layered_fast_untracked(hwnd, rect, alpha, true, img)
        }
    })
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_collapsed_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    w: f32,
    h: f32,
    thumb_img: &ImageBuf,
) {
    draw_image_buf_high_quality_d2d(rt, thumb_img, RectF::new(0.0, 0.0, w, h), 1.0);
    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) } {
        let rr = rounded_rect(rect_f(0.75, 0.75, w - 0.75, h - 0.75), 10.0);
        unsafe {
            rt.DrawRoundedRectangle(&rr, &br, 1.5, None);
        }
    }
    let badge = RectF::new(w - 22.0, 4.0, w - 4.0, 22.0);
    if let Ok(bg) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg), None) } {
        let rr = rounded_rect(rect_f(badge.left, badge.top, badge.right, badge.bottom), 5.0);
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
        }
    }
    render_vector_icon_d2d(
        gfx,
        rt,
        VectorIconId::ActionPin,
        badge,
        palette.accent,
        Some(1.4),
    );
}

/// 绘制主贴图画布（纯净零发丝线边框污染！所有边框与投影由带 `WDA_EXCLUDEFROMCAPTURE` 的 `PinBorderChromeWindow` 独立承载）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_main_window_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &ID2D1RenderTarget,
    _palette: &t3k_graphics::ThemePalette,
    w: f32,
    h: f32,
    full_img: &ImageBuf,
    zoom_scale: f32,
    _locked: bool,
    _ocr_mode: bool,
    ocr_rects: &[RectI],
    tr_lines: &[crate::capture::inplace_translate_flow::OcrLineBox],
    hud_text: Option<&str>,
) {
    draw_image_buf_high_quality_d2d(rt, full_img, RectF::new(0.0, 0.0, w, h), 1.0);

    // OCR 划选半透明蓝色高亮
    if !ocr_rects.is_empty()
        && let Ok(sel_br) = unsafe {
            rt.CreateSolidColorBrush(
                &color_to_d2d(ColorF::rgba(0.23, 0.51, 0.96, 0.36)),
                None,
            )
        }
    {
        for r in ocr_rects {
            let rc = rect_f(
                (r.left as f32) * zoom_scale,
                (r.top as f32) * zoom_scale,
                (r.right as f32) * zoom_scale,
                (r.bottom as f32) * zoom_scale,
            );
            unsafe {
                rt.FillRectangle(&rc, &sel_br);
            }
        }
    }

    // 文字替换模式：高亮可选文字行边框（点击即弹窗原位改字）
    if !tr_lines.is_empty()
        && let Ok(tr_br) = unsafe {
            rt.CreateSolidColorBrush(
                &color_to_d2d(ColorF::rgba(0.06, 0.72, 0.50, 0.78)),
                None,
            )
        }
    {
        for line in tr_lines {
            let rc = rect_f(
                (line.rect.left as f32) * zoom_scale,
                (line.rect.top as f32) * zoom_scale,
                (line.rect.right as f32) * zoom_scale,
                (line.rect.bottom as f32) * zoom_scale,
            );
            unsafe {
                rt.DrawRectangle(&rc, &tr_br, 1.5, None);
            }
        }
    }

    // 缩放/透明度/翻译切换瞬态微晶 HUD（到期由 TIMER_HUD_EXPIRE_ID 自动清除）
    if let Some(hud) = hud_text
        && w >= 72.0
        && h >= 44.0
    {
        let hud_scale = crate::native_win::compute_effective_ui_scale(None).clamp(1.0, 2.5);
        let font_px = 11.8 * hud_scale;
        let measured_w = crate::studio_ocr::glass_tooltip::measure_themed_text_width_px(
            gfx,
            hud,
            font_px,
            TextWeight::SemiBold,
            None,
            true,
            true,
        );
        let pad = 8.0 * hud_scale;
        let pill_w = (measured_w + 18.0 * hud_scale)
            .clamp(54.0 * hud_scale, (w - pad * 1.5).max(54.0));
        let pill_h = (24.0 * hud_scale).min((h - pad * 1.5).max(20.0));
        let pill_rc = RectF::new(pad, pad, pad + pill_w, pad + pill_h);
        if let Ok(bg) = unsafe {
            rt.CreateSolidColorBrush(
                &color_to_d2d(ColorF::rgba(0.08, 0.09, 0.12, 0.82)),
                None,
            )
        } {
            let rr = rounded_rect(
                rect_f(pill_rc.left, pill_rc.top, pill_rc.right, pill_rc.bottom),
                6.0 * hud_scale,
            );
            unsafe {
                rt.FillRoundedRectangle(&rr, &bg);
            }
        }
        draw_themed_text_d2d(
            gfx,
            rt,
            hud,
            pill_rc,
            ColorF::WHITE,
            font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }
}

/// 创建/更新并绘制 `Tools3000_PinWindow` 原生窗口（激活 `CS_DBLCLKS` + 无边框污染纯净画布）。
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
    enable_class_dblclks(hwnd);
    register_hwnd_pin_id(hwnd, inst.pin_id);
    sync_pin_ime_state(hwnd, inst.text_replace_mode, false);

    if inst.all_hidden {
        hide_native_window(&format!("pin_{}", inst.pin_id), inst.hwnd_raw);
        return Ok(());
    }

    let alpha = (inst.opacity.clamp(0.1, 1.0) * 255.0).round() as u8;
    let full_img = inst.active_render_image();
    let collapsed = inst.collapsed;
    let fold_crop = inst.fold_crop_plan;
    let locked = inst.locked;
    let zoom_scale = inst.zoom_scale;
    let ocr_rects = inst.ocr_selected_rects.clone();
    let ocr_mode = inst.ocr_selection_mode;
    let tr_lines = if inst.text_replace_mode {
        inst.text_replace_state.line_boxes.clone()
    } else {
        Vec::new()
    };
    let hud_text = if inst.zoom_hud_until_ms > now_epoch_ms() && !inst.zoom_hud_text.is_empty() {
        Some(inst.zoom_hud_text.clone())
    } else {
        None
    };

    if collapsed {
        let thumb_img = fold_crop
            .and_then(|plan| crop_image_buf(&full_img, plan.src_rect))
            .unwrap_or_else(|| full_img.clone());
        present_layered_d2d_window(
            &format!("pin_{}", inst.pin_id),
            hwnd,
            rect,
            10,
            alpha,
            no_activate,
            None,
            |gfx, rt, palette, _style| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                draw_pin_collapsed_scene_d2d(gfx, rt, palette, w, h, &thumb_img);
            },
        )?;
        return Ok(());
    }

    present_layered_d2d_window(
        &format!("pin_{}", inst.pin_id),
        hwnd,
        rect,
        0,
        alpha,
        no_activate,
        None,
        |gfx, rt, palette, _style| {
            let w = rect.width().max(1) as f32;
            let h = rect.height().max(1) as f32;
            draw_pin_main_window_scene_d2d(
                gfx,
                rt,
                palette,
                w,
                h,
                &full_img,
                zoom_scale,
                locked,
                ocr_mode,
                &ocr_rects,
                &tr_lines,
                hud_text.as_deref(),
            );
        },
    )?;

    sync_pin_note_caption_window(inst)?;
    if !inst.always_on_top {
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_NOTOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
    Ok(())
}

/// 销毁贴图实例关联的全部 9+1 个 Win32 窗口句柄并全部清零，彻底杜绝悬垂句柄泄露与幽灵残窗。
pub fn destroy_and_clear_pin_host_windows(inst: &mut PinHostInstance) {
    let destroy_slot = |tag: &str, raw: &mut usize| {
        if *raw != 0 {
            let hw = HWND(*raw as *mut c_void);
            if let Ok(mut c) = pin_ime_state_cache().lock() {
                c.remove(&(hw.0 as isize));
            }
            unregister_hwnd_pin_id(hw);
            destroy_native_window(tag, raw);
            *raw = 0;
        }
    };
    mark_pin_note_popup_closed(inst.note_popup.hwnd_raw);
    destroy_slot("pin_tr_edit", &mut inst.text_replace_edit_hwnd_raw);
    destroy_slot("pin_note_popup", &mut inst.note_popup.hwnd_raw);
    destroy_slot("pin_note_caption", &mut inst.note_caption.hwnd_raw);
    destroy_slot("pin_submenu", &mut inst.context_menu.submenu_hwnd_raw);
    destroy_slot("pin_menu", &mut inst.context_menu.hwnd_raw);
    destroy_slot("pin_bar", &mut inst.floating_bar.hwnd_raw);
    destroy_slot("pin_tr_bar", &mut inst.translate_bar.hwnd_raw);
    destroy_slot("pin_fold_peek", &mut inst.fold_peek.hwnd_raw);
    destroy_slot("pin_border", &mut inst.border_chrome.hwnd_raw);
    destroy_slot("pin_main", &mut inst.hwnd_raw);

    inst.border_chrome.visible = false;
    inst.floating_bar.visible = false;
    inst.context_menu.visible = false;
    inst.context_menu.active_submenu.visible = false;
    inst.fold_peek.visible = false;
    inst.note_caption.visible = false;
    inst.note_popup.open = false;
    inst.translate_bar.visible = false;
}

/// 向后兼容只读引用销毁入口（彻底销毁全部 9+1 个关联窗口句柄）。
#[allow(dead_code)]
pub fn destroy_pin_host_windows(inst: &PinHostInstance) {
    let mut raw_list = [
        inst.text_replace_edit_hwnd_raw,
        inst.note_popup.hwnd_raw,
        inst.note_caption.hwnd_raw,
        inst.context_menu.submenu_hwnd_raw,
        inst.context_menu.hwnd_raw,
        inst.floating_bar.hwnd_raw,
        inst.translate_bar.hwnd_raw,
        inst.fold_peek.hwnd_raw,
        inst.border_chrome.hwnd_raw,
        inst.hwnd_raw,
    ];
    mark_pin_note_popup_closed(inst.note_popup.hwnd_raw);
    for raw in &mut raw_list {
        if *raw != 0 {
            let hw = HWND(*raw as *mut c_void);
            if let Ok(mut c) = pin_ime_state_cache().lock() {
                c.remove(&(hw.0 as isize));
            }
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
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd)
                && let Ok(mut reg) = pin_registry().try_lock()
                && let Some(inst) = reg.instances.get_mut(&pin_id)
                && inst.border_chrome.focused
            {
                inst.border_chrome.focused = false;
                if inst.border_chrome.visible && !inst.collapsed {
                    let _ = sync_pin_border_chrome(inst);
                }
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
        WM_LBUTTONDOWN => {
            sync_pin_ime_state(hwnd, allow_text, true);
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let client_x = (lparam.0 & 0xFFFF) as i16 as i32;
                let client_y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;

                let (is_ocr, is_text_replace) = {
                    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    reg.instances
                        .get(&pin_id)
                        .map(|i| (i.ocr_selection_mode && !i.collapsed, i.text_replace_mode && !i.collapsed))
                        .unwrap_or((false, false))
                };

                if is_text_replace && begin_pin_text_replace_edit_at_client_pt(pin_id, client_x, client_y) {
                    return LRESULT(0);
                }

                if is_ocr {
                    if let Ok(mut d) = drag_state().lock() {
                        d.selecting_ocr_pin_id = pin_id;
                        d.start_client = (client_x, client_y);
                    }
                    update_pin_ocr_drag_selection(pin_id, (client_x, client_y), (client_x, client_y));
                    return LRESULT(0);
                }

                if let Ok(mut d) = drag_state().lock() {
                    let mut rc = RECT::default();
                    let _ = unsafe { GetWindowRect(hwnd, &mut rc) };
                    d.dragging_pin_id = pin_id;
                    d.start_cursor = (pt.x, pt.y);
                    d.start_rect = RectI::new(rc.left, rc.top, rc.right, rc.bottom);
                }
                focus_pin_window(hwnd);
                handle_pin_click_action(pin_id);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            unsafe {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
            }
            let (dragging_id, ocr_sel_id, start_cursor, start_client, start_rect) = {
                if let Ok(d) = drag_state().lock() {
                    (
                        d.dragging_pin_id,
                        d.selecting_ocr_pin_id,
                        d.start_cursor,
                        d.start_client,
                        d.start_rect,
                    )
                } else {
                    (0, 0, (0, 0), (0, 0), RectI::default())
                }
            };

            if ocr_sel_id != 0 {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                update_pin_ocr_drag_selection(ocr_sel_id, start_client, (cx, cy));
                return LRESULT(0);
            }

            if dragging_id != 0 {
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let alt_held = unsafe {
                    GetKeyState(VK_MENU.0 as i32) < 0 || GetAsyncKeyState(VK_MENU.0 as i32) < 0
                };
                handle_pin_drag_move_with_mods(
                    dragging_id,
                    start_rect,
                    pt.x - start_cursor.0,
                    pt.y - start_cursor.1,
                    alt_held,
                );
                return LRESULT(0);
            }

            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let (collapsed, ocr_mode, tr_mode) = {
                    let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
                    reg.instances
                        .get(&pin_id)
                        .map(|i| (i.collapsed, i.ocr_selection_mode, i.text_replace_mode))
                        .unwrap_or((false, false, false))
                };
                if ocr_mode || tr_mode {
                    if let Ok(cur) = unsafe { LoadCursorW(None, IDC_IBEAM) } {
                        unsafe {
                            let _ = SetCursor(Some(cur));
                        }
                    }
                } else if collapsed {
                    update_pin_fold_peek_hover(pin_id, true);
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_FOLD_PEEK_ID, 130, None);
                    }
                } else {
                    // 鼠标移入贴图：按配置自动显现悬浮工具栏与已翻译贴图的翻译条，并启动安全走廊防闪烁巡检
                    handle_pin_hover_enter(pin_id);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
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
            let mut ended_drag = 0u64;
            if let Ok(mut d) = drag_state().lock() {
                ended_drag = d.dragging_pin_id;
                d.dragging_pin_id = 0;
                d.selecting_ocr_pin_id = 0;
            }
            if ended_drag != 0 {
                handle_pin_drag_end(ended_drag);
            }
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let cx = (lparam.0 & 0xFFFF) as i16 as i32;
                let cy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
                if !begin_pin_text_replace_edit_at_client_pt(pin_id, cx, cy) {
                    handle_pin_double_click(pin_id);
                }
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
                let mut pt = POINT::default();
                let _ = unsafe { GetCursorPos(&mut pt) };
                let alt_down = unsafe {
                    GetKeyState(VK_MENU.0 as i32) < 0 || GetAsyncKeyState(VK_MENU.0 as i32) < 0
                };
                let ctrl_or_shift = unsafe {
                    GetKeyState(VK_CONTROL.0 as i32) < 0
                        || GetAsyncKeyState(VK_CONTROL.0 as i32) < 0
                        || GetKeyState(VK_SHIFT.0 as i32) < 0
                        || GetAsyncKeyState(VK_SHIFT.0 as i32) < 0
                };
                if ctrl_or_shift {
                    handle_pin_opacity_wheel_fine(pin_id, delta, alt_down);
                } else {
                    handle_pin_zoom_wheel_at(
                        pin_id,
                        delta,
                        alt_down,
                        Some((pt.x as f64, pt.y as f64)),
                    );
                }
                if alt_down {
                    emit_alt_menu_neutralize_pulse();
                }
            }
            LRESULT(0)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            sync_pin_ime_state(hwnd, allow_text, false);
            if let Some(pin_id) = lookup_pin_id_by_hwnd(hwnd) {
                let vk = resolve_pin_shortcut_vk(hwnd, wparam.0 as u16, lparam.0, allow_text);
                let ctrl = unsafe {
                    GetKeyState(VK_CONTROL.0 as i32) < 0
                        || GetAsyncKeyState(VK_CONTROL.0 as i32) < 0
                };
                let shift = unsafe {
                    GetKeyState(VK_SHIFT.0 as i32) < 0
                        || GetAsyncKeyState(VK_SHIFT.0 as i32) < 0
                };
                let alt = msg == WM_SYSKEYDOWN
                    || unsafe {
                        GetKeyState(VK_MENU.0 as i32) < 0
                            || GetAsyncKeyState(VK_MENU.0 as i32) < 0
                    };
                if !ctrl && !alt && !shift && vk == VK_F2.0 {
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
                                        false,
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
                    PinShortcutAction::SaveImage => {
                        let _ = save_pin_image_to_disk(pin_id);
                    }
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
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_FOLD_PEEK_ID);
                let _ = KillTimer(Some(hwnd), TIMER_HUD_EXPIRE_ID);
                let _ = KillTimer(Some(hwnd), TIMER_HOVER_BRIDGE_ID);
            }
            if let Ok(mut c) = pin_ime_state_cache().lock() {
                c.remove(&(hwnd.0 as isize));
            }
            unregister_hwnd_pin_id(hwnd);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_menu_neutralize_inputs_emit_0xfc_down_up_with_internal_tag() {
        let inputs = build_alt_menu_neutralize_inputs();
        assert_eq!(inputs[0].r#type, INPUT_KEYBOARD);
        assert_eq!(inputs[1].r#type, INPUT_KEYBOARD);
        unsafe {
            assert_eq!(inputs[0].Anonymous.ki.wVk, VIRTUAL_KEY(0xFC));
            assert_eq!(inputs[0].Anonymous.ki.dwFlags, KEYBD_EVENT_FLAGS(0));
            assert_eq!(inputs[0].Anonymous.ki.dwExtraInfo, 0x5433_4B42);
            assert_eq!(inputs[1].Anonymous.ki.wVk, VIRTUAL_KEY(0xFC));
            assert_eq!(inputs[1].Anonymous.ki.dwFlags, KEYEVENTF_KEYUP);
            assert_eq!(inputs[1].Anonymous.ki.dwExtraInfo, 0x5433_4B42);
        }
    }

    #[test]
    fn process_key_resolves_e_shortcut_and_respects_allow_text() {
        let resolved_imm = resolve_pin_shortcut_vk_from_process_key(
            VK_PROCESSKEY.0,
            0x0012_0001,
            b'E' as u16,
            false,
        );
        assert_eq!(resolved_imm, b'E' as u16);

        let passthrough = resolve_pin_shortcut_vk_from_process_key(
            VK_PROCESSKEY.0,
            0x0012_0001,
            b'E' as u16,
            true,
        );
        assert_eq!(passthrough, VK_PROCESSKEY.0);

        let resolved_scan =
            resolve_pin_shortcut_vk_from_process_key(VK_PROCESSKEY.0, 0x0012_0001, 0, false);
        assert_eq!(resolved_scan, b'E' as u16);
    }

    #[test]
    fn filter_sys_help_blocks_keymenu_contexthelp_and_wm_help() {
        assert_eq!(
            filter_pin_window_sys_help(WM_SYSCOMMAND, WPARAM(SC_KEYMENU as usize)),
            Some(LRESULT(0))
        );
        assert_eq!(
            filter_pin_window_sys_help(WM_SYSCOMMAND, WPARAM(SC_CONTEXTHELP as usize)),
            Some(LRESULT(0))
        );
        assert_eq!(
            filter_pin_window_sys_help(WM_HELP, WPARAM(0)),
            Some(LRESULT(1))
        );
    }

    #[test]
    fn pin_chrome_windows_honor_main_wda_policy() {
        use crate::capture::pin_windows::{close_pin_window, create_pin_from_image};
        use crate::native_win::resolve_safe_display_affinity;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE,
        };

        let _ui = crate::native_win::lock_test_ui();
        let img = ImageBuf::new_zeroed(48, 48, PixelFormat::Bgra8Straight).unwrap();
        let pin_id = create_pin_from_image(
            None,
            img,
            RectI::from_xywh(120, 120, 48, 48),
            "memo note".to_string(),
            "wda_test".to_string(),
            false,
        )
        .expect("create_pin_from_image");

        let (main_raw, border_raw, bar_raw, caption_raw) = {
            let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get_mut(&pin_id).expect("pin exists");
            inst.border_chrome.visible = true;
            inst.floating_bar.visible = true;
            inst.note_caption.visible = true;
            inst.note_caption.caption = "memo note".to_string();
            let _ = sync_pin_main_window(inst, true);
            let _ = sync_pin_border_chrome(inst);
            let _ = sync_pin_floating_bar(inst);
            let _ = sync_pin_note_caption_window(inst);
            (
                inst.hwnd_raw,
                inst.border_chrome.hwnd_raw,
                inst.floating_bar.hwnd_raw,
                inst.note_caption.hwnd_raw,
            )
        };

        let caps = t3k_system::RuntimeCapabilitiesHub::global().snapshot();
        let expect_excl =
            resolve_safe_display_affinity(true, caps.is_remote_session, caps.os_build).0;

        let check_aff = |raw: usize| -> Option<u32> {
            if raw == 0 {
                return None;
            }
            let mut aff = 0u32;
            unsafe {
                GetWindowDisplayAffinity(HWND(raw as *mut c_void), &mut aff)
                    .ok()
                    .map(|_| aff)
            }
        };

        if let Some(a) = check_aff(main_raw) {
            assert_ne!(a, WDA_EXCLUDEFROMCAPTURE.0, "PinWindow main must be WDA_NONE");
        }
        if let Some(a) = check_aff(bar_raw) {
            assert_ne!(
                a, WDA_EXCLUDEFROMCAPTURE.0,
                "PinFloatingBarWindow must be WDA_NONE"
            );
        }
        if let Some(a) = check_aff(border_raw) {
            assert_eq!(a, expect_excl, "PinBorderChromeWindow must exclude capture");
        }
        if let Some(a) = check_aff(caption_raw) {
            assert_eq!(a, expect_excl, "PinNoteCaptionWindow must exclude capture");
        }

        let _ = close_pin_window(pin_id);
    }

    #[test]
    fn pin_always_on_top_and_lock_are_decoupled_with_topmost_and_lock_guards() {
        use crate::capture::pin_windows::{
            close_pin_window, create_pin_from_image, toggle_pin_always_on_top, toggle_pin_lock,
        };
        use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongW};

        let _ui = crate::native_win::lock_test_ui();
        let img = ImageBuf::new_zeroed(64, 64, PixelFormat::Bgra8Straight).unwrap();
        let start_rect = RectI::from_xywh(160, 160, 64, 64);
        let pin_id = create_pin_from_image(
            None,
            img,
            start_rect,
            String::new(),
            "topmost_lock_decouple".to_string(),
            false,
        )
        .expect("create pin");

        toggle_pin_always_on_top(pin_id);
        let hwnd_raw = {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&pin_id).unwrap();
            assert!(!inst.always_on_top);
            assert!(!inst.locked);
            inst.hwnd_raw
        };
        let ex1 = unsafe { GetWindowLongW(HWND(hwnd_raw as *mut c_void), GWL_EXSTYLE) } as u32;
        assert_eq!(ex1 & WS_EX_TOPMOST.0, 0, "HWND_NOTOPMOST must clear WS_EX_TOPMOST");

        toggle_pin_always_on_top(pin_id);
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&pin_id).unwrap();
            assert!(inst.always_on_top);
            assert!(!inst.locked);
        }
        let ex2 = unsafe { GetWindowLongW(HWND(hwnd_raw as *mut c_void), GWL_EXSTYLE) } as u32;
        assert_ne!(ex2 & WS_EX_TOPMOST.0, 0, "HWND_TOPMOST must restore WS_EX_TOPMOST");

        toggle_pin_lock(pin_id);
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&pin_id).unwrap();
            assert!(inst.locked);
            assert!(inst.always_on_top);
        }
        handle_pin_drag_move_with_mods(pin_id, start_rect, 40, 30, false);
        adjust_pin_zoom_by_factor(pin_id, 1.5);
        {
            let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            let inst = reg.instances.get(&pin_id).unwrap();
            assert_eq!(inst.rect, start_rect);
            assert!((inst.zoom_scale - 1.0).abs() < 1e-4);
        }

        let _ = close_pin_window(pin_id);
    }
}
