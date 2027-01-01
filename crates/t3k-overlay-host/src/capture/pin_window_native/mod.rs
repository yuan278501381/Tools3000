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
pub mod wheel_zoom_fast;
pub mod wheel_zoom_stage;
mod wnd_input;

pub use chrome_and_bar::{sync_pin_border_chrome, sync_pin_floating_bar, sync_pin_fold_peek_window};
#[allow(unused_imports)]
pub use context_menu::{
    hide_pin_context_menu_window, open_pin_standalone_submenu, sync_pin_context_menu,
};
#[allow(unused_imports)]
pub use note_and_group::{
    activate_pin_note_popup_window, activate_pin_text_replace_edit_popup,
    hide_pin_text_replace_edit_popup, mark_pin_note_popup_closed,
    mark_pin_text_replace_edit_popup_closed, prepare_pin_note_popup_window,
    prepare_pin_text_replace_edit_popup, refresh_global_group_bar_window,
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
    PinMemoryGovernor, PinSnapPolicy, compute_pin_effective_corner_radius_px,
};
use t3k_graphics::{ColorF, ImageBuf, PixelFormat, RectF, RectI, VectorIconId};
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Foundation::{
    GlobalFree, HANDLE, HGLOBAL, HINSTANCE, HWND, LRESULT, WPARAM,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC, D2D1_LAYER_PARAMETERS,
    ID2D1Bitmap, ID2D1DeviceContext, ID2D1RenderTarget,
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
use windows::Win32::UI::Input::Ime::{
    CPS_CANCEL, HIMC, IACE_DEFAULT, ImmAssociateContextEx, ImmGetContext, ImmGetVirtualKey,
    ImmNotifyIME, ImmReleaseContext, NI_COMPOSITIONSTR,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    MAPVK_VSC_TO_VK, MAPVK_VSC_TO_VK_EX, MapVirtualKeyW, SendInput, SetActiveWindow, SetFocus,
    VIRTUAL_KEY, VK_CONTROL, VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_MENU, VK_PROCESSKEY, VK_RCONTROL,
    VK_RMENU, VK_RSHIFT, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CS_DBLCLKS, CreateWindowExW, GCL_STYLE, GetClassLongPtrW,
    GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST,
    IDC_HAND, IDC_SIZEALL, IsWindow, SC_CONTEXTHELP, SC_KEYMENU, SM_REMOTESESSION, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetClassLongPtrW, SetForegroundWindow,
    SetTimer, SetWindowDisplayAffinity, SetWindowPos, WDA_EXCLUDEFROMCAPTURE, WM_HELP,
    WM_SYSCOMMAND, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Interface, PCWSTR};

use crate::capture::pin_windows::{
    PinHostInstance, pin_registry, query_work_area_for_rect, sync_pin_metadata_throttled,
};
use crate::native_win::{
    color_to_d2d, compute_effective_ui_scale_for_point, crop_image_buf, destroy_native_window,
    draw_themed_text_d2d, ensure_class_registered, ensure_layered_popup_window, hide_native_window,
    present_bgra_layered_fast, present_bgra_layered_fast_untracked, present_layered_d2d_window,
    rect_f_to_d2d, render_vector_icon_d2d, to_wide_null,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use wnd_input::pin_window_wnd_proc;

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
pub(crate) const TIMER_FOLD_PEEK_ID: usize = 0x5A01;
pub(crate) const TIMER_HUD_EXPIRE_ID: usize = 0x5A02;
pub(crate) const TIMER_HOVER_BRIDGE_ID: usize = 0x5A03;
pub(crate) const TIMER_ZOOM_REFINE_ID: usize = 0x5A04;
pub(crate) const TIMER_ZOOM_STAGE_IDLE_RELEASE_ID: usize = 0x5A05;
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

pub(crate) fn clear_pin_ime_cache_for_hwnd(hwnd: HWND) {
    if let Ok(mut c) = pin_ime_state_cache().lock() {
        c.remove(&(hwnd.0 as isize));
    }
}

pub(crate) fn cancel_active_ime_composition(hwnd: HWND) {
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

pub(crate) fn sync_pin_ime_state(hwnd: HWND, allow_text_input: bool, force: bool) {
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

pub(crate) fn resolve_pin_shortcut_vk(hwnd: HWND, vk: u16, lparam: isize, allow_text_input: bool) -> u16 {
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

pub(crate) fn is_pin_text_input_active(hwnd: HWND) -> bool {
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

struct CachedPinBatchClasses {
    hinst_raw: isize,
    main_cls_w: Vec<u16>,
    main_title_w: Vec<u16>,
    note_cls_w: Vec<u16>,
    note_title_w: Vec<u16>,
    tr_cls_w: Vec<u16>,
    tr_title_w: Vec<u16>,
}

fn cached_pin_batch_classes() -> Result<(PinBatchClassCache, PinBatchClassCache, PinBatchClassCache), String> {
    static CLASSES: OnceLock<CachedPinBatchClasses> = OnceLock::new();
    if let Some(c) = CLASSES.get() {
        let hinst = HINSTANCE(c.hinst_raw as *mut c_void);
        return Ok((
            PinBatchClassCache {
                hinst,
                cls_w: c.main_cls_w.clone(),
                title_w: c.main_title_w.clone(),
            },
            PinBatchClassCache {
                hinst,
                cls_w: c.note_cls_w.clone(),
                title_w: c.note_title_w.clone(),
            },
            PinBatchClassCache {
                hinst,
                cls_w: c.tr_cls_w.clone(),
                title_w: c.tr_title_w.clone(),
            },
        ));
    }
    let main_cls = PinBatchClassCache::new(
        CLASS_PIN_WINDOW,
        "Tools3000 Pin",
        Some(pin_window_wnd_proc),
        IDC_SIZEALL,
    )?;
    let note_cls = PinBatchClassCache::new(
        CLASS_PIN_NOTE_CAPTION,
        "Tools3000 Pin Note Caption",
        Some(note_and_group::pin_note_caption_wnd_proc_pub),
        IDC_HAND,
    )?;
    let tr_cls = PinBatchClassCache::new(
        CLASS_PIN_TRANSLATE_BAR,
        "Tools3000 Pin Translate",
        Some(translate_bar::pin_translate_bar_wnd_proc_pub),
        IDC_HAND,
    )?;
    let _ = CLASSES.set(CachedPinBatchClasses {
        hinst_raw: main_cls.hinst.0 as isize,
        main_cls_w: main_cls.cls_w.clone(),
        main_title_w: main_cls.title_w.clone(),
        note_cls_w: note_cls.cls_w.clone(),
        note_title_w: note_cls.title_w.clone(),
        tr_cls_w: tr_cls.cls_w.clone(),
        tr_title_w: tr_cls.title_w.clone(),
    });
    Ok((main_cls, note_cls, tr_cls))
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
    cached_ui_scale: Option<(RectI, f32)>,
    pub(crate) hwnd_pins: Vec<(isize, u64)>,
}

impl PinBatchRestoreCtx {
    pub(crate) fn new(expected_pins: usize) -> Result<Self, String> {
        let caps = RuntimeCapabilitiesHub::global().snapshot();
        let is_remote = caps.is_remote_session || unsafe { GetSystemMetrics(SM_REMOTESESSION) != 0 };
        let (main_cls, note_cls, tr_cls) = cached_pin_batch_classes()?;
        Ok(Self {
            main_cls,
            note_cls,
            tr_cls,
            cur_tid: unsafe { GetCurrentThreadId() },
            wda_exclude_supported: !is_remote && caps.os_build >= 19041,
            dblclks_applied: false,
            cached_ui_scale: None,
            hwnd_pins: Vec::with_capacity(expected_pins * 3),
        })
    }

    /// 批量恢复期按监视器工作区缓存有效 UI 缩放，避免同屏 N 张贴图重复查询 DPI 与系统字体缩放。
    pub(crate) fn resolve_ui_scale_cached(&mut self, pt: (i32, i32), work: Option<RectI>) -> f32 {
        if let Some((cached_work, scale)) = self.cached_ui_scale
            && pt.0 >= cached_work.left
            && pt.0 < cached_work.right
            && pt.1 >= cached_work.top
            && pt.1 < cached_work.bottom
        {
            return scale;
        }
        let scale = compute_effective_ui_scale_for_point(pt).clamp(1.0, 2.5);
        if let Some(w) = work {
            self.cached_ui_scale = Some((w, scale));
        }
        scale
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
        parent_hwnd_raw: usize,
    ) -> Result<HWND, String> {
        let cache = match which {
            0 => &self.main_cls,
            1 => &self.note_cls,
            _ => &self.tr_cls,
        };
        let is_deferred_child = which != 0 && parent_hwnd_raw != 0;
        // 主贴图窗由随后的 UpdateLayeredWindow + SetWindowPos(HWND_TOPMOST) 一次性落位并置顶，
        // 创建期省去冗余 WS_EX_TOPMOST 与大尺寸重定向位图分配；
        // 附属延迟渲染窗（备注字幕/翻译条）在首帧异步 D2D 消息到达前先作为主窗不可见 WS_CHILD 轻量占位，
        // 彻底避免同步热路径中 16 次高昂的顶层 DWM Surface 创建往返。
        let mut ex = if is_deferred_child {
            windows::Win32::UI::WindowsAndMessaging::WINDOW_EX_STYLE(0)
        } else {
            WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_NOACTIVATE
        };
        if !is_deferred_child && click_through {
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
            let (win_style, parent_opt, cx, cy, cw, ch) = if is_deferred_child {
                (
                    windows::Win32::UI::WindowsAndMessaging::WS_CHILD,
                    Some(HWND(parent_hwnd_raw as *mut c_void)),
                    0,
                    0,
                    1,
                    1,
                )
            } else {
                (WS_POPUP, None, rect.left, rect.top, 1, 1)
            };
            let created = unsafe {
                CreateWindowExW(
                    ex,
                    PCWSTR(cache.cls_w.as_ptr()),
                    PCWSTR(cache.title_w.as_ptr()),
                    win_style,
                    cx,
                    cy,
                    cw,
                    ch,
                    parent_opt,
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
        if !is_deferred_child && exclude_from_capture && self.wda_exclude_supported {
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

/// 计算 D2D 位图二维瓦片切分网格：未超硬件上限时返回单块，超长/超宽大图（如 `>16384px`）切分为 `<= max_bmp.min(4096)` 瓦片防白板。
pub(crate) fn compute_d2d_bitmap_tile_rects(src_w: u32, src_h: u32, max_bmp: u32) -> Vec<RectI> {
    if src_w == 0 || src_h == 0 {
        return Vec::new();
    }
    let safe_max = max_bmp.max(256);
    if src_w <= safe_max && src_h <= safe_max {
        return vec![RectI::from_xywh(0, 0, src_w as i32, src_h as i32)];
    }
    let step = safe_max.min(4096) as i32;
    let sw = src_w as i32;
    let sh = src_h as i32;
    let mut tiles = Vec::new();
    let mut ty = 0;
    while ty < sh {
        let th = (sh - ty).min(step);
        let mut tx = 0;
        while tx < sw {
            let tw = (sw - tx).min(step);
            tiles.push(RectI::from_xywh(tx, ty, tw, th));
            tx += step;
        }
        ty += step;
    }
    tiles
}

/// 高清缩放渲染（优先 `ID2D1DeviceContext::DrawBitmap(HIGH_QUALITY_CUBIC)`，自动接入 `should_downscale_to_lod` 与 `>16384px` 瓦片分片防白板）。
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
    let eff_scale = (dst.width() / (img.width().max(1) as f32))
        .min(dst.height() / (img.height().max(1) as f32));
    let use_lod = PinMemoryGovernor::should_downscale_to_lod(img.width(), img.height(), eff_scale);

    let owned_upload: Option<ImageBuf> = if (dc_opt.is_none() || use_lod)
        && (dw != img.width() || dh != img.height())
    {
        wheel_zoom_fast::resample_premul_high_quality(img, dw, dh)
            .or_else(|| Some(img.convert_to(PixelFormat::Bgra8Premul)))
    } else if img.format() == PixelFormat::Bgra8Premul {
        None
    } else {
        Some(img.convert_to(PixelFormat::Bgra8Premul))
    };
    let upload_img: &ImageBuf = owned_upload.as_ref().unwrap_or(img);

    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let safe_op = if opacity.is_finite() {
        opacity.clamp(0.05, 1.0)
    } else {
        1.0
    };
    let max_bmp = unsafe { rt.GetMaximumBitmapSize() }.max(256);
    let tiles = compute_d2d_bitmap_tile_rects(upload_img.width(), upload_img.height(), max_bmp);
    if tiles.len() <= 1 {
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
        return;
    }

    // >16384px / 超出 D2D 最大位图尺寸时执行二维瓦片逐块上传绘制，彻底消除白板
    let src_bytes = upload_img.as_bytes();
    let src_stride = upload_img.stride();
    let sx_scale = dst.width() / (upload_img.width().max(1) as f32);
    let sy_scale = dst.height() / (upload_img.height().max(1) as f32);
    for tile in tiles {
        let tw = tile.width().max(1) as usize;
        let th = tile.height().max(1) as usize;
        let mut sub = vec![0u8; tw * th * 4];
        for row in 0..th {
            let s_off = ((tile.top as usize) + row) * src_stride + (tile.left as usize) * 4;
            let d_off = row * tw * 4;
            sub[d_off..d_off + tw * 4].copy_from_slice(&src_bytes[s_off..s_off + tw * 4]);
        }
        let Ok(bmp): Result<ID2D1Bitmap, _> = (unsafe {
            rt.CreateBitmap(
                D2D_SIZE_U {
                    width: tw as u32,
                    height: th as u32,
                },
                Some(sub.as_ptr().cast()),
                (tw * 4) as u32,
                &props,
            )
        }) else {
            continue;
        };
        let tile_dst = rect_f(
            dst.left + (tile.left as f32) * sx_scale,
            dst.top + (tile.top as f32) * sy_scale,
            dst.left + (tile.right as f32) * sx_scale,
            dst.top + (tile.bottom as f32) * sy_scale,
        );
        if let Some(ref dc) = dc_opt {
            unsafe {
                dc.DrawBitmap(
                    &bmp,
                    Some(&tile_dst),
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
                    Some(&tile_dst),
                    safe_op,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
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
        0,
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
    let corner_r = 10.0f32.min(w.min(h) * 0.45);
    let pushed = if corner_r > 0.5
        && let Ok(clip_geo) = unsafe {
            gfx.d2d_factory
                .CreateRoundedRectangleGeometry(&rounded_rect(rect_f(0.0, 0.0, w, h), corner_r))
        }
        && let Ok(mask) = clip_geo.cast()
    {
        let layer_params = D2D1_LAYER_PARAMETERS {
            contentBounds: rect_f(0.0, 0.0, w, h),
            geometricMask: core::mem::ManuallyDrop::new(Some(mask)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: windows_numerics::Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: core::mem::ManuallyDrop::new(None),
            layerOptions: Default::default(),
        };
        unsafe {
            rt.PushLayer(&layer_params, None);
        }
        Some(layer_params)
    } else {
        None
    };

    draw_image_buf_high_quality_d2d(rt, thumb_img, RectF::new(0.0, 0.0, w, h), 1.0);
    if let Some(params) = pushed {
        unsafe {
            rt.PopLayer();
        }
        let _ = core::mem::ManuallyDrop::into_inner(params.geometricMask);
    }

    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) } {
        let rr = rounded_rect(rect_f(0.75, 0.75, w - 0.75, h - 0.75), corner_r);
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

/// 绘制主贴图画布（向后兼容 `visual_snapshot.rs` 签名）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_main_window_scene_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    w: f32,
    h: f32,
    full_img: &ImageBuf,
    zoom_scale: f32,
    locked: bool,
    ocr_mode: bool,
    ocr_rects: &[RectI],
    tr_lines: &[crate::capture::inplace_translate_flow::OcrLineBox],
    hud_text: Option<&str>,
) {
    draw_pin_main_window_scene_ex_d2d(
        gfx,
        rt,
        palette,
        w,
        h,
        full_img,
        zoom_scale,
        7.5,
        locked,
        ocr_mode,
        ocr_rects,
        tr_lines,
        false,
        None,
        hud_text,
        None,
    );
}

/// 绘制展开态主贴图画布（硬件抗锯齿圆角裁剪对齐外围光边 + 局部裁剪框 + 吸色色块 HUD）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_pin_main_window_scene_ex_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    w: f32,
    h: f32,
    full_img: &ImageBuf,
    zoom_scale: f32,
    corner_radius: f32,
    locked: bool,
    ocr_mode: bool,
    ocr_rects: &[RectI],
    tr_lines: &[crate::capture::inplace_translate_flow::OcrLineBox],
    crop_mode: bool,
    crop_rect_client: Option<RectI>,
    hud_text: Option<&str>,
    color_swatch: Option<ColorF>,
) {
    let hud_scale = if hud_text.is_some() {
        crate::native_win::compute_effective_ui_scale(None).clamp(1.0, 2.5)
    } else {
        1.0
    };
    draw_pin_main_window_scene_with_scale_d2d(
        gfx,
        rt,
        palette,
        w,
        h,
        full_img,
        zoom_scale,
        corner_radius,
        hud_scale,
        locked,
        ocr_mode,
        ocr_rects,
        tr_lines,
        crop_mode,
        crop_rect_client,
        hud_text,
        color_swatch,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_pin_main_window_scene_with_scale_d2d(
    gfx: &crate::render::d2d::SharedGraphics,
    rt: &ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    w: f32,
    h: f32,
    full_img: &ImageBuf,
    zoom_scale: f32,
    corner_radius: f32,
    hud_ui_scale: f32,
    _locked: bool,
    _ocr_mode: bool,
    ocr_rects: &[RectI],
    tr_lines: &[crate::capture::inplace_translate_flow::OcrLineBox],
    crop_mode: bool,
    crop_rect_client: Option<RectI>,
    hud_text: Option<&str>,
    color_swatch: Option<ColorF>,
) {
    let pushed = if corner_radius > 0.5
        && let Ok(clip_geo) = unsafe {
            gfx.d2d_factory
                .CreateRoundedRectangleGeometry(&rounded_rect(rect_f(0.0, 0.0, w, h), corner_radius))
        }
        && let Ok(mask) = clip_geo.cast()
    {
        let layer_params = D2D1_LAYER_PARAMETERS {
            contentBounds: rect_f(0.0, 0.0, w, h),
            geometricMask: core::mem::ManuallyDrop::new(Some(mask)),
            maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            maskTransform: windows_numerics::Matrix3x2::identity(),
            opacity: 1.0,
            opacityBrush: core::mem::ManuallyDrop::new(None),
            layerOptions: Default::default(),
        };
        unsafe {
            rt.PushLayer(&layer_params, None);
        }
        Some(layer_params)
    } else {
        None
    };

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

    // 局部裁剪模态叠加层：暗幕挖空 + 主题色边框 + 四角精标
    if crop_mode
        && let Ok(mask_br) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.45)), None)
        }
    {
        if let Some(cr) = crop_rect_client
            && cr.width() >= 4
            && cr.height() >= 4
        {
            let cl = (cr.left as f32).clamp(0.0, w);
            let ct = (cr.top as f32).clamp(0.0, h);
            let crx = (cr.right as f32).clamp(cl, w);
            let cb = (cr.bottom as f32).clamp(ct, h);
            unsafe {
                rt.FillRectangle(&rect_f(0.0, 0.0, w, ct), &mask_br);
                rt.FillRectangle(&rect_f(0.0, cb, w, h), &mask_br);
                rt.FillRectangle(&rect_f(0.0, ct, cl, cb), &mask_br);
                rt.FillRectangle(&rect_f(crx, ct, w, cb), &mask_br);
            }
            if let Ok(border_br) =
                unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) }
            {
                unsafe {
                    rt.DrawRectangle(&rect_f(cl, ct, crx, cb), &border_br, 2.0, None);
                }
            }
        } else {
            unsafe {
                rt.FillRectangle(&rect_f(0.0, 0.0, w, h), &mask_br);
            }
        }
    }

    // 缩放/透明度/翻译/吸色瞬态微晶 HUD（到期由 TIMER_HUD_EXPIRE_ID 自动清除）
    if let Some(hud) = hud_text
        && w >= 72.0
        && h >= 44.0
    {
        let hud_scale = hud_ui_scale.clamp(1.0, 2.5);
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
        let swatch_extra = if color_swatch.is_some() {
            18.0 * hud_scale
        } else {
            0.0
        };
        let pad = 8.0 * hud_scale;
        let avail_w = (w - pad * 1.5).max(24.0);
        let min_pill_w = (54.0 * hud_scale).min(avail_w);
        let pill_w = (measured_w + 18.0 * hud_scale + swatch_extra).clamp(min_pill_w, avail_w);
        let pill_h = (24.0 * hud_scale).min((h - pad * 1.5).max(20.0));
        let pill_rc = RectF::new(pad, pad, pad + pill_w, pad + pill_h);
        if let Ok(bg) = unsafe {
            rt.CreateSolidColorBrush(
                &color_to_d2d(ColorF::rgba(0.08, 0.09, 0.12, 0.84)),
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
        let text_rc = if let Some(swatch) = color_swatch {
            let sz = 12.0 * hud_scale;
            let sx = pill_rc.left + 7.0 * hud_scale;
            let sy = (pill_rc.top + pill_rc.bottom - sz) * 0.5;
            if let Ok(sw_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(swatch), None) } {
                let srr = rounded_rect(rect_f(sx, sy, sx + sz, sy + sz), 3.0 * hud_scale);
                unsafe {
                    rt.FillRoundedRectangle(&srr, &sw_br);
                }
            }
            RectF::new(sx + sz + 5.0 * hud_scale, pill_rc.top, pill_rc.right - 4.0, pill_rc.bottom)
        } else {
            pill_rc
        };
        draw_themed_text_d2d(
            gfx,
            rt,
            hud,
            text_rc,
            ColorF::WHITE,
            font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
        );
    }

    if let Some(params) = pushed {
        unsafe {
            rt.PopLayer();
        }
        let _ = core::mem::ManuallyDrop::into_inner(params.geometricMask);
    }
}

/// 创建/更新并绘制 `Tools3000_PinWindow` 原生窗口（激活 `CS_DBLCLKS` + 与外围光边同心圆角裁剪）。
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
    let crop_mode = inst.crop_mode;
    let crop_rect_client = if inst.crop_mode
        && let (Some(s), Some(e)) = (inst.crop_client_start, inst.crop_client_end)
    {
        Some(RectI::new(s.0.min(e.0), s.1.min(e.1), s.0.max(e.0), s.1.max(e.1)))
    } else {
        None
    };
    let now_ms = crate::native_win::now_epoch_ms();
    let hud_text = if inst.zoom_hud_until_ms > now_ms && !inst.zoom_hud_text.is_empty() {
        Some(inst.zoom_hud_text.clone())
    } else {
        None
    };
    let color_swatch = if hud_text.is_some() {
        inst.color_pick_swatch
    } else {
        None
    };

    let ui_scale =
        compute_effective_ui_scale_for_point((rect.left, rect.top)).clamp(1.0, 3.0);
    let corner_radius = compute_pin_effective_corner_radius_px(
        collapsed,
        inst.border_chrome.show_border,
        inst.border_chrome.show_shadow,
        inst.border_chrome.style,
        inst.click_through,
        ui_scale,
        rect.width().max(1),
        rect.height().max(1),
    );
    let corner_radius_px = corner_radius.round() as i32;
    let pin_tag = format!("pin_{}", inst.pin_id);

    if collapsed {
        inst.with_active_render_image(|full_img| {
            let cropped_opt = fold_crop.and_then(|plan| crop_image_buf(full_img, plan.src_rect));
            let thumb_img: &ImageBuf = cropped_opt.as_ref().unwrap_or(full_img);
            present_layered_d2d_window(
                &pin_tag,
                hwnd,
                rect,
                corner_radius_px.max(10),
                alpha,
                no_activate,
                None,
                |gfx, rt, palette, _style| {
                    let w = rect.width().max(1) as f32;
                    let h = rect.height().max(1) as f32;
                    draw_pin_collapsed_scene_d2d(gfx, rt, palette, w, h, thumb_img);
                },
            )
        })?;
        return Ok(());
    }

    inst.ensure_lod_image_if_needed();
    inst.with_active_render_image_lod(|full_img| {
        present_layered_d2d_window(
            &pin_tag,
            hwnd,
            rect,
            corner_radius_px,
            alpha,
            no_activate,
            None,
            |gfx, rt, palette, _style| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                draw_pin_main_window_scene_with_scale_d2d(
                    gfx,
                    rt,
                    palette,
                    w,
                    h,
                    full_img,
                    zoom_scale,
                    corner_radius,
                    ui_scale,
                    locked,
                    ocr_mode,
                    &ocr_rects,
                    &tr_lines,
                    crop_mode,
                    crop_rect_client,
                    hud_text.as_deref(),
                    color_swatch,
                );
            },
        )
    })?;

    if !inst.note_caption.caption.trim().is_empty() || inst.note_caption.hwnd_raw != 0 {
        sync_pin_note_caption_window(inst)?;
    }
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

/// 纯函数（防回退契约）：判定贴图纯位移是否可走零重绘硬件 `SetWindowPos(SWP_NOSIZE)` 快路径。
/// 只要主句柄有效、窗口宽高未变且未跨越不同 DPI 显示器，拖拽期间严禁重建整张大图 DIB 或重绘子窗！
#[inline]
pub fn can_use_zero_redraw_pin_move(
    prev_rect: RectI,
    next_rect: RectI,
    hwnd_raw: usize,
    prev_dpi_scale: f32,
    next_dpi_scale: f32,
) -> bool {
    hwnd_raw != 0
        && prev_rect.width() == next_rect.width()
        && prev_rect.height() == next_rect.height()
        && (prev_dpi_scale - next_dpi_scale).abs() < 0.01
}

/// 纯函数：将子窗矩形按 `(dx, dy)` 零重绘平移。
#[inline]
pub fn offset_pin_child_rect(rect: RectI, dx: i32, dy: i32) -> RectI {
    RectI::new(rect.left + dx, rect.top + dy, rect.right + dx, rect.bottom + dy)
}

#[inline]
fn move_pin_window_pos_only(hwnd_raw: usize, x: i32, y: i32) {
    if hwnd_raw == 0 {
        return;
    }
    let h = HWND(hwnd_raw as *mut c_void);
    if unsafe { IsWindow(Some(h)) }.as_bool() {
        unsafe {
            let _ = SetWindowPos(
                h,
                None,
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
}

/// 贴图拖拽期零重绘极速移窗：仅变更 `(x, y)` 时直接用 `SetWindowPos(SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE)`
/// 硬件同步移动主窗与全部可见关联子窗（边框、悬浮条、翻译条、备注字幕），彻底消除 1000Hz 大图 DIB 重建与重绘！
pub fn fast_move_pin_during_drag_with_mods(
    pin_id: u64,
    start_rect: RectI,
    dx: i32,
    dy: i32,
    alt_held: bool,
) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let other_rects: Vec<RectI> = reg
        .instances
        .iter()
        .filter(|(id, p)| **id != pin_id && !p.all_hidden)
        .map(|(_, p)| p.rect)
        .collect();

    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    if inst.locked {
        return;
    }
    let prev_rect = inst.rect;
    let raw_pos = t3k_capture_markup::PointI::new(start_rect.left + dx, start_rect.top + dy);
    let w = start_rect.width().max(1);
    let h = start_rect.height().max(1);
    let work = query_work_area_for_rect(RectI::from_xywh(raw_pos.x, raw_pos.y, w, h));
    let prev_scale = compute_effective_ui_scale_for_point((
        prev_rect.left + prev_rect.width() / 2,
        prev_rect.top + prev_rect.height() / 2,
    ));
    let next_scale = compute_effective_ui_scale_for_point((raw_pos.x + w / 2, raw_pos.y + h / 2));
    let snap_px = PinSnapPolicy::compute_magnetic_snap_distance_px(6, next_scale, alt_held);
    let snapped = PinSnapPolicy::apply_magnetic_snap(raw_pos, w, h, work, &other_rects, snap_px);
    let next_rect = RectI::from_xywh(snapped.x, snapped.y, w, h);

    if next_rect == prev_rect {
        return;
    }
    let step_dx = next_rect.left - prev_rect.left;
    let step_dy = next_rect.top - prev_rect.top;
    inst.rect = next_rect;
    if inst.collapsed && (dx.abs() > 2 || dy.abs() > 2) {
        inst.fold_capsule_moved = true;
    }

    if can_use_zero_redraw_pin_move(prev_rect, next_rect, inst.hwnd_raw, prev_scale, next_scale) {
        move_pin_window_pos_only(inst.hwnd_raw, next_rect.left, next_rect.top);
        if inst.border_chrome.visible && !inst.collapsed && inst.border_chrome.hwnd_raw != 0 {
            let nb = offset_pin_child_rect(inst.border_chrome.rect, step_dx, step_dy);
            inst.border_chrome.rect = nb;
            move_pin_window_pos_only(inst.border_chrome.hwnd_raw, nb.left, nb.top);
        }
        if inst.floating_bar.visible
            && !inst.note_popup.open
            && !inst.collapsed
            && inst.floating_bar.hwnd_raw != 0
        {
            inst.floating_bar.anchor_rect =
                offset_pin_child_rect(inst.floating_bar.anchor_rect, step_dx, step_dy);
            let nw = offset_pin_child_rect(inst.floating_bar.win_rect, step_dx, step_dy);
            inst.floating_bar.win_rect = nw;
            move_pin_window_pos_only(inst.floating_bar.hwnd_raw, nw.left, nw.top);
        }
        if inst.translate_bar.visible && !inst.collapsed && inst.translate_bar.hwnd_raw != 0 {
            let nt = offset_pin_child_rect(inst.translate_bar.rect, step_dx, step_dy);
            inst.translate_bar.rect = nt;
            move_pin_window_pos_only(inst.translate_bar.hwnd_raw, nt.left, nt.top);
        }
        if inst.note_caption.visible
            && !inst.note_caption.caption.trim().is_empty()
            && !inst.collapsed
            && inst.note_caption.hwnd_raw != 0
        {
            let nc = offset_pin_child_rect(inst.note_caption.rect, step_dx, step_dy);
            inst.note_caption.rect = nc;
            note_popup::clear_pin_note_caption_sync_cache(inst.pin_id);
            move_pin_window_pos_only(inst.note_caption.hwnd_raw, nc.left, nc.top);
        }
        sync_pin_metadata_throttled(inst, false);
        return;
    }

    // 跨不同 DPI 屏或首次初始化：回退完整高质量同步（且 `note_caption` 已内置去重绝不双画）
    let _ = sync_pin_main_window(inst, false);
    if inst.border_chrome.visible && !inst.collapsed {
        let _ = sync_pin_border_chrome(inst);
    }
    if inst.floating_bar.visible && !inst.note_popup.open && !inst.collapsed {
        let _ = sync_pin_floating_bar(inst);
    }
    if inst.translate_bar.visible && !inst.collapsed {
        let _ = sync_pin_translate_bar_window(inst);
    }
    sync_pin_metadata_throttled(inst, false);
}

/// 贴图零重绘拖拽松手后执行单次精调（确保悬浮条/翻译条/备注条在屏边工作区正确翻边与刷新磨砂背景）。
pub fn finalize_pin_drag_visuals_after_move(pin_id: u64) {
    let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
    let Some(inst) = reg.instances.get_mut(&pin_id) else {
        return;
    };
    if inst.collapsed || inst.all_hidden {
        return;
    }
    if inst.floating_bar.visible && !inst.note_popup.open {
        let _ = sync_pin_floating_bar(inst);
    }
    if inst.translate_bar.visible {
        let _ = sync_pin_translate_bar_window(inst);
    }
    if inst.note_caption.visible && !inst.note_caption.caption.trim().is_empty() {
        let _ = sync_pin_note_caption_window(inst);
    }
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
    note_popup::clear_pin_note_caption_sync_cache(inst.pin_id);
    crate::capture::pin_windows::cleanup_pin_zoom_resources(inst.pin_id, inst.hwnd_raw);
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
    note_popup::clear_pin_note_caption_sync_cache(inst.pin_id);
    crate::capture::pin_windows::cleanup_pin_zoom_resources(inst.pin_id, inst.hwnd_raw);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::pin_windows::{adjust_pin_zoom_by_factor, handle_pin_drag_move_with_mods};
    use windows::Win32::Foundation::{LRESULT, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{SC_CONTEXTHELP, SC_KEYMENU, WM_HELP, WM_SYSCOMMAND};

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
        use windows::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongW, WS_EX_TOPMOST};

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

    #[test]
    fn zero_redraw_pin_move_requires_same_size_same_dpi_and_valid_hwnd() {
        let prev = RectI::from_xywh(100, 200, 480, 320);
        let moved = RectI::from_xywh(240, 280, 480, 320);
        let resized = RectI::from_xywh(240, 280, 500, 320);

        assert!(can_use_zero_redraw_pin_move(prev, moved, 0x1234, 1.5, 1.5));
        assert!(!can_use_zero_redraw_pin_move(prev, moved, 0, 1.5, 1.5));
        assert!(!can_use_zero_redraw_pin_move(prev, resized, 0x1234, 1.5, 1.5));
        assert!(!can_use_zero_redraw_pin_move(prev, moved, 0x1234, 1.5, 2.0));

        let child = RectI::from_xywh(94, 194, 492, 332);
        assert_eq!(
            offset_pin_child_rect(child, 140, 80),
            RectI::from_xywh(234, 274, 492, 332)
        );
    }

    #[test]
    fn pin_note_caption_dedup_cache_skips_identical_fast_sync() {
        let pid = 990_001;
        let rc = RectI::from_xywh(200, 520, 240, 30);
        note_popup::clear_pin_note_caption_sync_cache(pid);
        assert!(!note_popup::is_pin_note_caption_sync_redundant(
            pid, 0x5555, rc, "hello", 1.25
        ));
        assert!(!note_popup::is_pin_note_caption_sync_redundant(
            pid, 0, rc, "hello", 1.25
        ));
    }

    #[test]
    fn d2d_bitmap_tile_rects_split_oversized_above_16384_without_gaps() {
        let single = compute_d2d_bitmap_tile_rects(1920, 1080, 16384);
        assert_eq!(single, vec![RectI::from_xywh(0, 0, 1920, 1080)]);

        // 超长 1080x20000 截图（>16384px）自动切分为 <=4096 高度的连续瓦片
        let tall = compute_d2d_bitmap_tile_rects(1080, 20000, 16384);
        assert_eq!(tall.len(), 5);
        assert_eq!(tall[0], RectI::from_xywh(0, 0, 1080, 4096));
        assert_eq!(tall[4], RectI::from_xywh(0, 16384, 1080, 3616));

        // 验证真实 D2D 离屏渲染对 >16384px 巨图不会白板（像素非全零）
        let _ui_guard = crate::native_win::lock_test_ui();
        let huge = ImageBuf::filled_bgra(16, 17000, PixelFormat::Bgra8Premul, [30, 140, 230, 255])
            .expect("16x17000 image");
        let rendered = crate::native_win::with_overlay_gfx(|gfx| {
            crate::visual_snapshot::render_d2d_offscreen_premul(gfx, 16, 256, |rt| {
                draw_image_buf_high_quality_d2d(rt, &huge, RectF::new(0.0, 0.0, 16.0, 256.0), 1.0);
            })
        })
        .expect("SharedGraphics available")
        .expect("offscreen render");
        let center_off = 128 * rendered.stride() + 8 * 4;
        assert!(rendered.as_bytes()[center_off + 3] > 200);
        assert!(rendered.as_bytes()[center_off + 2] > 150);
    }
}
