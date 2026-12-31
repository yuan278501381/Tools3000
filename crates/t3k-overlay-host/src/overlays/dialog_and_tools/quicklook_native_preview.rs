//! QuickLook 原生双宿主后端 (`QL-01`):
//! 1. `MfPlayVideoHost`：运行时动态加载 `mfplay.dll`（零 `mfplay.lib` 静态依赖），在独立 STA
//!    线程承载 `IMFPMediaPlayer` 硬件加速视频播放、进度/尺寸上报、音量/静音/跳转/暂停控制。
//! 2. `ShellPreviewHandlerHost`：在独立 STA 线程通过 `AssocQueryStringW` + 注册表兜底解析
//!    Windows Shell `IPreviewHandler` CLSID，按 `IInitializeWithStream`（内存零锁）->
//!    `IInitializeWithFile` -> `IInitializeWithItem` 三级初始化，并具备 5500ms 启动看门狗。
//!
//! 严禁阻塞 P3 主消息循环；宿主窗口默认 `WS_EX_NOACTIVATE` + `NonRudeHWND`，支持 `sync_rect`
//! 实时同步坐标、`is_owned_by_host` 归属判定与零残留销毁。

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use t3k_graphics::RectI;
use t3k_system::safe_path::{SafeProbeOptions, probe_path_safe};
use windows::Win32::Foundation::{
    COLORREF, CloseHandle, FreeLibrary, GlobalFree, HMODULE, HWND, LPARAM, LRESULT, RECT, SIZE,
    WPARAM,
};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateSolidBrush, DeleteObject, EndPaint, FillRect, PAINTSTRUCT,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_SEQUENTIAL_SCAN, FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, GetFileSizeEx, OPEN_EXISTING, ReadFile,
};
use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, CLSIDFromString, COINIT_APARTMENTTHREADED,
    CoCreateInstance, CoInitializeEx, CoUninitialize, IStream, STGM_READ,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW, LoadLibraryW,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Registry::{
    HKEY_CLASSES_ROOT, KEY_READ, REG_EXPAND_SZ, REG_SZ, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
};
use windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithFile, IInitializeWithStream};
use windows::Win32::UI::Shell::{
    IInitializeWithItem, IPreviewHandler, IPreviewHandlerVisuals, IShellItem,
    SHCreateItemFromParsingName,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    GA_ROOT, GWLP_USERDATA, GetAncestor, GetClientRect, GetMessageW, GetWindowLongPtrW, HWND_TOPMOST,
    IDC_ARROW, IDC_HAND, IsChild, IsWindow, KillTimer, LoadCursorW, MA_NOACTIVATE, MSG,
    PostMessageW, PostQuitMessage, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetPropW, SetTimer, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_LBUTTONUP,
    WM_MOUSEACTIVATE, WM_PAINT, WM_SIZE, WM_TIMER, WNDCLASSEXW, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows_core::{BOOL, GUID, HRESULT, Interface, PCSTR, PCWSTR, PWSTR};

use crate::ipc_client::OverlayIpcClient;

pub const CLASS_QUICKLOOK_VIDEO_HOST: &str = "Tools3000_QuickLookVideoHost";
pub const CLASS_QUICKLOOK_PREVIEW_HOST: &str = "Tools3000_QuickLookPreviewHost";

pub const VIDEO_HOST_LAUNCH_TIMEOUT_MS: u64 = 5_000;
pub const PREVIEW_HOST_LAUNCH_TIMEOUT_MS: u64 = 5_500;
const MAX_IN_MEMORY_STREAM_BYTES: u64 = 64 * 1024 * 1024;
const PREVIEW_HANDLER_IID_STR: &str = "{8895b1c6-b41f-4c1c-a562-0d564250836f}";

const TIMER_ID_VIDEO_PROGRESS: usize = 0x5101;
const TIMER_VIDEO_PROGRESS_MS: u32 = 200;
const TIMER_ID_PREVIEW_OWNER_CHECK: usize = 0x5201;
const TIMER_PREVIEW_OWNER_CHECK_MS: u32 = 250;

const WM_VIDEO_INTERNAL_MFP_EVENT: u32 = WM_APP + 95;
const WM_QL_VIDEO_CTRL_PLAY: u32 = WM_APP + 101;
const WM_QL_VIDEO_CTRL_PAUSE: u32 = WM_APP + 102;
const WM_QL_VIDEO_CTRL_TOGGLE: u32 = WM_APP + 103;
const WM_QL_VIDEO_CTRL_SEEK: u32 = WM_APP + 104;
const WM_QL_VIDEO_CTRL_VOLUME: u32 = WM_APP + 105;
const WM_QL_VIDEO_CTRL_MUTE: u32 = WM_APP + 106;
const WM_QL_VIDEO_CTRL_SHOW: u32 = WM_APP + 107;
const WM_QL_VIDEO_CTRL_HIDE: u32 = WM_APP + 108;
const WM_QL_VIDEO_CTRL_SYNC_RECT: u32 = WM_APP + 109;
const WM_QL_VIDEO_CTRL_CLOSE: u32 = WM_APP + 110;

const WM_QL_PREVIEW_CTRL_SHOW: u32 = WM_APP + 121;
const WM_QL_PREVIEW_CTRL_HIDE: u32 = WM_APP + 122;
const WM_QL_PREVIEW_CTRL_SYNC_RECT: u32 = WM_APP + 123;
const WM_QL_PREVIEW_CTRL_CLOSE: u32 = WM_APP + 124;

// ======================== 原生 MFPlay COM ABI 定义 (对标 Windows SDK mfplay.h) ========================

const MFP_OPTION_NONE: u32 = 0;
const MF_VIDEO_AR_MODE_PRESERVE_PICTURE: u32 = 0x4;

const MFP_MEDIAPLAYER_STATE_PLAYING: i32 = 2;

const MFP_EVENT_TYPE_PLAY: i32 = 0;
const MFP_EVENT_TYPE_PAUSE: i32 = 1;
const MFP_EVENT_TYPE_STOP: i32 = 2;
const MFP_EVENT_TYPE_POSITION_SET: i32 = 3;
const MFP_EVENT_TYPE_MEDIAITEM_SET: i32 = 6;
const MFP_EVENT_TYPE_ERROR: i32 = 10;
const MFP_EVENT_TYPE_PLAYBACK_ENDED: i32 = 11;

const VT_EMPTY: u16 = 0;
const VT_I8: u16 = 20;
const VT_UI8: u16 = 21;

const IID_IUNKNOWN: GUID = GUID::from_u128(0x00000000_0000_0000_c000_000000000046);
const IID_IMFPMEDIAPLAYERCALLBACK: GUID = GUID::from_u128(0x766c8ffb_5fdb_4fea_a28d_b912996f51bd);
const GUID_NULL: GUID = GUID::from_u128(0);

#[repr(C)]
#[derive(Clone, Copy)]
struct RawPropVariant {
    vt: u16,
    reserved1: u16,
    reserved2: u16,
    reserved3: u16,
    lo: u64,
    hi: u64,
}

const _: () = assert!(std::mem::size_of::<RawPropVariant>() == 24);

impl Default for RawPropVariant {
    fn default() -> Self {
        Self {
            vt: VT_EMPTY,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            lo: 0,
            hi: 0,
        }
    }
}

impl RawPropVariant {
    fn from_hns_i8(hns: i64) -> Self {
        Self {
            vt: VT_I8,
            lo: hns as u64,
            ..Self::default()
        }
    }

    fn as_ms(&self) -> Option<u64> {
        match self.vt {
            VT_I8 => {
                let signed = self.lo as i64;
                if signed >= 0 {
                    Some((signed as u64) / 10_000)
                } else {
                    None
                }
            }
            VT_UI8 => Some(self.lo / 10_000),
            _ => None,
        }
    }
}

#[repr(C)]
struct MfpEventHeader {
    e_event_type: i32,
    hr_event: HRESULT,
    p_media_player: *mut RawImfpMediaPlayer,
    e_state: i32,
    p_property_store: *mut c_void,
}

#[repr(C)]
struct RawImfpMediaPlayer {
    lp_vtbl: *const RawImfpMediaPlayerVtbl,
}

#[repr(C)]
struct RawImfpMediaPlayerVtbl {
    query_interface: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut RawImfpMediaPlayer) -> u32,
    release: unsafe extern "system" fn(*mut RawImfpMediaPlayer) -> u32,
    play: unsafe extern "system" fn(*mut RawImfpMediaPlayer) -> HRESULT,
    pause: unsafe extern "system" fn(*mut RawImfpMediaPlayer) -> HRESULT,
    stop: unsafe extern "system" fn(*mut RawImfpMediaPlayer) -> HRESULT,
    frame_step: unsafe extern "system" fn(*mut RawImfpMediaPlayer) -> HRESULT,
    set_position: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *const GUID, *const RawPropVariant) -> HRESULT,
    get_position: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *const GUID, *mut RawPropVariant) -> HRESULT,
    get_duration: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *const GUID, *mut RawPropVariant) -> HRESULT,
    set_rate: unsafe extern "system" fn(*mut RawImfpMediaPlayer, f32) -> HRESULT,
    get_rate: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut f32) -> HRESULT,
    get_supported_rates: unsafe extern "system" fn(*mut RawImfpMediaPlayer, BOOL, *mut f32, *mut f32) -> HRESULT,
    get_state: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut i32) -> HRESULT,
    create_media_item_from_url: unsafe extern "system" fn(*mut RawImfpMediaPlayer, PCWSTR, BOOL, usize, *mut *mut RawImfpMediaItem) -> HRESULT,
    create_media_item_from_object: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut c_void, BOOL, usize, *mut *mut RawImfpMediaItem) -> HRESULT,
    set_media_item: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut RawImfpMediaItem) -> HRESULT,
    clear_media_item: unsafe extern "system" fn(*mut RawImfpMediaPlayer) -> HRESULT,
    get_media_item: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut *mut RawImfpMediaItem) -> HRESULT,
    get_volume: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut f32) -> HRESULT,
    set_volume: unsafe extern "system" fn(*mut RawImfpMediaPlayer, f32) -> HRESULT,
    get_balance: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut f32) -> HRESULT,
    set_balance: unsafe extern "system" fn(*mut RawImfpMediaPlayer, f32) -> HRESULT,
    get_mute: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut BOOL) -> HRESULT,
    set_mute: unsafe extern "system" fn(*mut RawImfpMediaPlayer, BOOL) -> HRESULT,
    get_native_video_size: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut SIZE, *mut SIZE) -> HRESULT,
    get_ideal_video_size: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut SIZE, *mut SIZE) -> HRESULT,
    set_video_source_rect: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *const c_void) -> HRESULT,
    get_video_source_rect: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut c_void) -> HRESULT,
    set_aspect_ratio_mode: unsafe extern "system" fn(*mut RawImfpMediaPlayer, u32) -> HRESULT,
    get_aspect_ratio_mode: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut u32) -> HRESULT,
    get_video_window: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut HWND) -> HRESULT,
    update_video: unsafe extern "system" fn(*mut RawImfpMediaPlayer) -> HRESULT,
    set_border_color: unsafe extern "system" fn(*mut RawImfpMediaPlayer, COLORREF) -> HRESULT,
    get_border_color: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut COLORREF) -> HRESULT,
    insert_effect: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut c_void, BOOL) -> HRESULT,
    remove_effect: unsafe extern "system" fn(*mut RawImfpMediaPlayer, *mut c_void) -> HRESULT,
    remove_all_effects: unsafe extern "system" fn(*mut RawImfpMediaPlayer) -> HRESULT,
    shutdown: unsafe extern "system" fn(*mut RawImfpMediaPlayer) -> HRESULT,
}

#[repr(C)]
struct RawImfpMediaItem {
    lp_vtbl: *const RawImfpMediaItemVtbl,
}

#[repr(C)]
struct RawImfpMediaItemVtbl {
    query_interface: unsafe extern "system" fn(*mut RawImfpMediaItem, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut RawImfpMediaItem) -> u32,
    release: unsafe extern "system" fn(*mut RawImfpMediaItem) -> u32,
    get_media_player: unsafe extern "system" fn(*mut RawImfpMediaItem, *mut *mut RawImfpMediaPlayer) -> HRESULT,
    get_url: unsafe extern "system" fn(*mut RawImfpMediaItem, *mut PWSTR) -> HRESULT,
    get_object: unsafe extern "system" fn(*mut RawImfpMediaItem, *mut *mut c_void) -> HRESULT,
    get_user_data: unsafe extern "system" fn(*mut RawImfpMediaItem, *mut usize) -> HRESULT,
    set_user_data: unsafe extern "system" fn(*mut RawImfpMediaItem, usize) -> HRESULT,
    get_start_stop_position: unsafe extern "system" fn(*mut RawImfpMediaItem, *mut GUID, *mut RawPropVariant, *mut GUID, *mut RawPropVariant) -> HRESULT,
    set_start_stop_position: unsafe extern "system" fn(*mut RawImfpMediaItem, *const GUID, *const RawPropVariant, *const GUID, *const RawPropVariant) -> HRESULT,
    has_video: unsafe extern "system" fn(*mut RawImfpMediaItem, *mut BOOL, *mut BOOL) -> HRESULT,
    has_audio: unsafe extern "system" fn(*mut RawImfpMediaItem, *mut BOOL, *mut BOOL) -> HRESULT,
    is_protected: unsafe extern "system" fn(*mut RawImfpMediaItem, *mut BOOL) -> HRESULT,
    get_duration: unsafe extern "system" fn(*mut RawImfpMediaItem, *const GUID, *mut RawPropVariant) -> HRESULT,
}

#[repr(C)]
struct RawImfpMediaPlayerCallbackVtbl {
    query_interface: unsafe extern "system" fn(*mut MfpCallbackObject, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut MfpCallbackObject) -> u32,
    release: unsafe extern "system" fn(*mut MfpCallbackObject) -> u32,
    on_media_player_event: unsafe extern "system" fn(*mut MfpCallbackObject, *const MfpEventHeader),
}

#[repr(C)]
struct MfpCallbackObject {
    lp_vtbl: *const RawImfpMediaPlayerCallbackVtbl,
    ref_count: AtomicU32,
    target_hwnd: AtomicUsize,
}

static MFP_CALLBACK_VTBL: RawImfpMediaPlayerCallbackVtbl = RawImfpMediaPlayerCallbackVtbl {
    query_interface: mfp_cb_query_interface,
    add_ref: mfp_cb_add_ref,
    release: mfp_cb_release,
    on_media_player_event: mfp_cb_on_event,
};

unsafe extern "system" fn mfp_cb_query_interface(
    this: *mut MfpCallbackObject,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() {
        return HRESULT(-2147467261i32); // E_POINTER
    }
    if !riid.is_null() {
        let g = unsafe { *riid };
        if g == IID_IUNKNOWN || g == IID_IMFPMEDIAPLAYERCALLBACK {
            unsafe { *ppv = this.cast() };
            let _ = unsafe { mfp_cb_add_ref(this) };
            return HRESULT(0);
        }
    }
    unsafe { *ppv = std::ptr::null_mut() };
    HRESULT(-2147467262i32) // E_NOINTERFACE
}

unsafe extern "system" fn mfp_cb_add_ref(this: *mut MfpCallbackObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    unsafe { (*this).ref_count.fetch_add(1, Ordering::AcqRel) + 1 }
}

unsafe extern "system" fn mfp_cb_release(this: *mut MfpCallbackObject) -> u32 {
    if this.is_null() {
        return 0;
    }
    let prev = unsafe { (*this).ref_count.fetch_sub(1, Ordering::AcqRel) };
    if prev == 1 {
        let _ = unsafe { Box::from_raw(this) };
        0
    } else {
        prev.saturating_sub(1)
    }
}

unsafe extern "system" fn mfp_cb_on_event(
    this: *mut MfpCallbackObject,
    event_header: *const MfpEventHeader,
) {
    if this.is_null() || event_header.is_null() {
        return;
    }
    let raw_hwnd = unsafe { (*this).target_hwnd.load(Ordering::Acquire) };
    if raw_hwnd == 0 {
        return;
    }
    let hwnd = HWND(raw_hwnd as *mut c_void);
    if !unsafe { IsWindow(Some(hwnd)) }.as_bool() {
        return;
    }
    let ev = unsafe { &*event_header };
    let _ = unsafe {
        PostMessageW(
            Some(hwnd),
            WM_VIDEO_INTERNAL_MFP_EVENT,
            WPARAM(ev.e_event_type as usize),
            LPARAM(ev.hr_event.0 as isize),
        )
    };
}

type PfnMfpCreateMediaPlayer = unsafe extern "system" fn(
    pwsz_url: PCWSTR,
    f_start_playback: BOOL,
    creation_options: u32,
    p_callback: *mut MfpCallbackObject,
    hwnd: HWND,
    pp_media_player: *mut *mut RawImfpMediaPlayer,
) -> HRESULT;

type PfnAssocQueryStringW = unsafe extern "system" fn(
    flags: u32,
    str_kind: i32,
    psz_assoc: PCWSTR,
    psz_extra: PCWSTR,
    psz_out: PWSTR,
    pcch_out: *mut u32,
) -> HRESULT;

const ASSOCF_INIT_DEFAULTTOSTAR: u32 = 0x0000_0004;
const ASSOCF_NOTRUNCATE: u32 = 0x0000_0020;
const ASSOCSTR_SHELLEXTENSION: i32 = 16;

fn post_hwnd_ctrl(hwnd_raw: usize, msg: u32, wparam: usize) {
    if hwnd_raw != 0 {
        let _ = unsafe {
            PostMessageW(Some(HWND(hwnd_raw as *mut c_void)), msg, WPARAM(wparam), LPARAM(0))
        };
    }
}

fn apply_sync_rect_to_hwnd(hwnd: HWND, s: &SharedRectSync) {
    let w = s.rect.width().max(1);
    let h = s.rect.height().max(1);
    let flags = if s.visible { SWP_NOACTIVATE | SWP_SHOWWINDOW } else { SWP_NOACTIVATE };
    let _ = unsafe { SetWindowPos(hwnd, Some(HWND_TOPMOST), s.rect.left, s.rect.top, w, h, flags) };
    if !s.visible {
        let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

fn load_system_dll(name: &str) -> Option<HMODULE> {
    let w = to_wide_null(name);
    if let Ok(m) = unsafe { LoadLibraryExW(PCWSTR(w.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
        && !m.is_invalid()
    {
        return Some(m);
    }
    unsafe { LoadLibraryW(PCWSTR(w.as_ptr())) }
        .ok()
        .filter(|m| !m.is_invalid())
}

fn create_native_host_window(
    class_name: &str,
    wnd_proc: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
    cursor: PCWSTR,
    left: i32,
    top: i32,
    w: i32,
    h: i32,
) -> Option<HWND> {
    let class_w = to_wide_null(class_name);
    let hinst = unsafe { GetModuleHandleW(None) }.unwrap_or_default();
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        style: CS_HREDRAW | CS_VREDRAW,
        lpfnWndProc: Some(wnd_proc),
        hInstance: hinst.into(),
        hCursor: unsafe { LoadCursorW(None, cursor) }.unwrap_or_default(),
        lpszClassName: PCWSTR(class_w.as_ptr()),
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassExW(&wc);
    }
    let host_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            PCWSTR(class_w.as_ptr()),
            PCWSTR::null(),
            WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            left,
            top,
            w,
            h,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    }
    .ok()?;
    let prop_w = to_wide_null("NonRudeHWND");
    let _ = unsafe {
        SetPropW(
            host_hwnd,
            PCWSTR(prop_w.as_ptr()),
            Some(windows::Win32::Foundation::HANDLE(std::ptr::dangling_mut::<c_void>())),
        )
    };
    Some(host_hwnd)
}

// ======================== 1. 原生视频播放宿主 (MfPlayVideoHost) ========================

/// 对齐 GPUI `native_media_host.rs` `quicklook.videoState` 协议的实时状态快照。
#[derive(Debug, Clone)]
pub struct NativeVideoStateSnapshot {
    pub session_id: u32,
    pub active: bool,
    pub ready: bool,
    pub failed: bool,
    pub ended: bool,
    pub playing: bool,
    pub muted: bool,
    pub volume_pct: u32,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub video_width: u32,
    pub video_height: u32,
    pub worker_hwnd: usize,
    pub owner_hwnd: usize,
}

impl Default for NativeVideoStateSnapshot {
    fn default() -> Self {
        Self {
            session_id: 0,
            active: false,
            ready: false,
            failed: false,
            ended: false,
            playing: false,
            muted: false,
            volume_pct: 80,
            position_ms: 0,
            duration_ms: 0,
            video_width: 0,
            video_height: 0,
            worker_hwnd: 0,
            owner_hwnd: 0,
        }
    }
}

impl NativeVideoStateSnapshot {
    pub fn to_json(&self) -> serde_json::Value {
        json!({
            "ok": true,
            "sessionId": self.session_id,
            "active": self.active,
            "ready": self.ready,
            "failed": self.failed,
            "ended": self.ended,
            "playing": self.playing,
            "muted": self.muted,
            "volumePct": self.volume_pct,
            "positionMs": self.position_ms,
            "durationMs": self.duration_ms,
            "videoWidth": self.video_width,
            "videoHeight": self.video_height,
            "workerHwnd": self.worker_hwnd,
        })
    }
}

#[derive(Debug, Clone)]
struct SharedRectSync {
    rect: RectI,
    visible: bool,
}

struct VideoWorkerRuntime {
    host_hwnd: HWND,
    owner_hwnd: usize,
    session_id: u32,
    auto_play: bool,
    player: *mut RawImfpMediaPlayer,
    shared_state: Arc<Mutex<NativeVideoStateSnapshot>>,
    pending_rect: Arc<Mutex<SharedRectSync>>,
    ready: bool,
    failed: bool,
    ended: bool,
    playing: bool,
    muted: bool,
    volume_pct: u32,
    duration_ms: u64,
}

impl VideoWorkerRuntime {
    fn sync_shared(&self, pos_ms: Option<u64>, width: Option<u32>, height: Option<u32>) {
        if let Ok(mut s) = self.shared_state.lock() {
            s.ready = self.ready;
            s.failed = self.failed;
            s.ended = self.ended;
            s.playing = self.playing;
            s.muted = self.muted;
            s.volume_pct = self.volume_pct;
            s.duration_ms = self.duration_ms;
            if let Some(p) = pos_ms {
                s.position_ms = p;
            }
            if let Some(w) = width {
                s.video_width = w;
            }
            if let Some(h) = height {
                s.video_height = h;
            }
        }
    }

    fn apply_volume_and_mute(&self) {
        if self.player.is_null() {
            return;
        }
        let vol = (self.volume_pct.min(100) as f32 / 100.0).clamp(0.0, 1.0);
        unsafe {
            let vtbl = &*(*self.player).lp_vtbl;
            let _ = (vtbl.set_volume)(self.player, vol);
            let _ = (vtbl.set_mute)(self.player, BOOL(if self.muted { 1 } else { 0 }));
        }
    }

    fn poll_progress(&mut self) {
        if self.player.is_null() || !self.ready {
            return;
        }
        let mut st: i32 = 0;
        let mut pv = RawPropVariant::default();
        unsafe {
            let vtbl = &*(*self.player).lp_vtbl;
            if (vtbl.get_state)(self.player, &mut st).is_ok() {
                self.playing = st == MFP_MEDIAPLAYER_STATE_PLAYING;
            }
            let pos = if (vtbl.get_position)(self.player, &GUID_NULL, &mut pv).is_ok() {
                pv.as_ms().map(|p| if self.duration_ms > 0 { p.min(self.duration_ms) } else { p })
            } else {
                None
            };
            self.sync_shared(pos, None, None);
        }
    }

    fn seek_to_ms(&mut self, target_ms: u64) {
        if self.player.is_null() || !self.ready {
            return;
        }
        let clamped = if self.duration_ms > 0 {
            target_ms.min(self.duration_ms)
        } else {
            target_ms
        };
        let pv = RawPropVariant::from_hns_i8(clamped.saturating_mul(10_000) as i64);
        unsafe {
            let vtbl = &*(*self.player).lp_vtbl;
            if (vtbl.set_position)(self.player, &GUID_NULL, &pv).is_ok() {
                self.ended = false;
                self.sync_shared(Some(clamped), None, None);
            }
        }
    }

    fn handle_mfp_event(&mut self, ev_type: i32, hr: HRESULT) {
        if hr.is_err() || ev_type == MFP_EVENT_TYPE_ERROR {
            self.failed = true;
            self.ready = false;
            self.playing = false;
            self.sync_shared(None, None, None);
            let _ = unsafe { DestroyWindow(self.host_hwnd) };
            return;
        }

        match ev_type {
            MFP_EVENT_TYPE_MEDIAITEM_SET => {
                if self.player.is_null() {
                    return;
                }
                let mut item: *mut RawImfpMediaItem = std::ptr::null_mut();
                let mut has_video = false;
                unsafe {
                    let p_vtbl = &*(*self.player).lp_vtbl;
                    if (p_vtbl.get_media_item)(self.player, &mut item).is_ok()
                        && let Some(item_nn) = std::ptr::NonNull::new(item)
                    {
                        let item_ptr = item_nn.as_ptr();
                        if let Some(vtbl_nn) = std::ptr::NonNull::new((*item_ptr).lp_vtbl.cast_mut()) {
                            let i_vtbl = vtbl_nn.as_ref();
                            let mut hv = BOOL(0);
                            let mut sel = BOOL(0);
                            if (i_vtbl.has_video)(item_ptr, &mut hv, &mut sel).is_ok()
                                && hv.as_bool()
                            {
                                has_video = true;
                            }
                            let mut dur_pv = RawPropVariant::default();
                            if (i_vtbl.get_duration)(item_ptr, &GUID_NULL, &mut dur_pv).is_ok()
                                && let Some(ms) = dur_pv.as_ms()
                            {
                                self.duration_ms = ms;
                            }
                            let _ = (i_vtbl.release)(item_ptr);
                        }
                    }
                }
                if !has_video {
                    self.failed = true;
                    self.sync_shared(None, None, None);
                    let _ = unsafe { DestroyWindow(self.host_hwnd) };
                    return;
                }

                let mut width_opt = None;
                let mut height_opt = None;
                unsafe {
                    let p_vtbl = &*(*self.player).lp_vtbl;
                    let _ = (p_vtbl.set_aspect_ratio_mode)(
                        self.player,
                        MF_VIDEO_AR_MODE_PRESERVE_PICTURE,
                    );
                    let _ = (p_vtbl.set_border_color)(self.player, COLORREF(0x0010_0c0a));
                    self.apply_volume_and_mute();

                    let mut native_sz = SIZE::default();
                    let mut ar_sz = SIZE::default();
                    if (p_vtbl.get_native_video_size)(self.player, &mut native_sz, &mut ar_sz).is_ok() {
                        let w = (if ar_sz.cx > 0 { ar_sz.cx } else { native_sz.cx }).max(0) as u32;
                        let h = (if ar_sz.cy > 0 { ar_sz.cy } else { native_sz.cy }).max(0) as u32;
                        if w > 0 && h > 0 {
                            width_opt = Some(w);
                            height_opt = Some(h);
                        }
                    }

                    self.ready = true;
                    self.ended = false;
                    if self.auto_play {
                        let _ = (p_vtbl.play)(self.player);
                        self.playing = true;
                    } else {
                        let _ = (p_vtbl.pause)(self.player);
                        self.playing = false;
                    }
                    let _ = (p_vtbl.update_video)(self.player);
                    let _ = ShowWindow(self.host_hwnd, SW_SHOWNOACTIVATE);
                    let _ = SetWindowPos(
                        self.host_hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    let _ = SetTimer(
                        Some(self.host_hwnd),
                        TIMER_ID_VIDEO_PROGRESS,
                        TIMER_VIDEO_PROGRESS_MS,
                        None,
                    );
                }
                self.sync_shared(Some(0), width_opt, height_opt);
                notify_native_host_state("video", self.session_id, self.host_hwnd.0 as usize, true, false);
            }
            MFP_EVENT_TYPE_PLAY => {
                self.ended = false;
                self.playing = true;
                self.poll_progress();
            }
            MFP_EVENT_TYPE_PAUSE | MFP_EVENT_TYPE_STOP => {
                self.playing = false;
                self.poll_progress();
            }
            MFP_EVENT_TYPE_POSITION_SET => {
                self.poll_progress();
            }
            MFP_EVENT_TYPE_PLAYBACK_ENDED => {
                self.playing = false;
                self.ended = true;
                self.sync_shared(Some(self.duration_ms), None, None);
            }
            _ => {}
        }
    }
}

unsafe extern "system" fn video_host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut VideoWorkerRuntime;
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            if !ptr.is_null() {
                let st = unsafe { &*ptr };
                if !st.player.is_null() && st.ready {
                    unsafe {
                        let _ = ((*(*st.player).lp_vtbl).update_video)(st.player);
                    }
                } else {
                    let br = unsafe { CreateSolidBrush(COLORREF(0x0010_0c0a)) };
                    if !br.is_invalid() {
                        unsafe {
                            let _ = FillRect(hdc, &ps.rcPaint, br);
                            let _ = DeleteObject(br.into());
                        }
                    }
                }
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        WM_SIZE => {
            if !ptr.is_null() {
                let st = unsafe { &*ptr };
                if !st.player.is_null() {
                    unsafe {
                        let _ = ((*(*st.player).lp_vtbl).update_video)(st.player);
                    }
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                if st.ready && !st.player.is_null() {
                    if st.playing {
                        unsafe {
                            let _ = ((*(*st.player).lp_vtbl).pause)(st.player);
                        }
                        st.playing = false;
                    } else {
                        if st.ended {
                            st.seek_to_ms(0);
                        }
                        unsafe {
                            let _ = ((*(*st.player).lp_vtbl).play)(st.player);
                        }
                        st.playing = true;
                    }
                    st.poll_progress();
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID_VIDEO_PROGRESS => {
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                if st.owner_hwnd != 0
                    && !unsafe { IsWindow(Some(HWND(st.owner_hwnd as *mut c_void))) }.as_bool()
                {
                    let _ = unsafe { DestroyWindow(hwnd) };
                    return LRESULT(0);
                }
                if st.ready {
                    st.poll_progress();
                }
            }
            LRESULT(0)
        }
        WM_VIDEO_INTERNAL_MFP_EVENT => {
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                st.handle_mfp_event(wparam.0 as i32, HRESULT(lparam.0 as i32));
            }
            LRESULT(0)
        }
        WM_QL_VIDEO_CTRL_PLAY => {
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                if st.ready && !st.player.is_null() {
                    if st.ended {
                        st.seek_to_ms(0);
                    }
                    unsafe {
                        let _ = ((*(*st.player).lp_vtbl).play)(st.player);
                    }
                    st.playing = true;
                    st.poll_progress();
                }
            }
            LRESULT(0)
        }
        WM_QL_VIDEO_CTRL_PAUSE => {
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                if st.ready && !st.player.is_null() {
                    unsafe {
                        let _ = ((*(*st.player).lp_vtbl).pause)(st.player);
                    }
                    st.playing = false;
                    st.poll_progress();
                }
            }
            LRESULT(0)
        }
        WM_QL_VIDEO_CTRL_TOGGLE => {
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                if st.ready && !st.player.is_null() {
                    if st.playing {
                        unsafe {
                            let _ = ((*(*st.player).lp_vtbl).pause)(st.player);
                        }
                        st.playing = false;
                    } else {
                        if st.ended {
                            st.seek_to_ms(0);
                        }
                        unsafe {
                            let _ = ((*(*st.player).lp_vtbl).play)(st.player);
                        }
                        st.playing = true;
                    }
                    st.poll_progress();
                }
            }
            LRESULT(0)
        }
        WM_QL_VIDEO_CTRL_SEEK => {
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                st.seek_to_ms(wparam.0 as u64);
            }
            LRESULT(0)
        }
        WM_QL_VIDEO_CTRL_VOLUME => {
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                st.volume_pct = (wparam.0 as u32).min(100);
                if st.volume_pct > 0 && st.muted {
                    st.muted = false;
                }
                st.apply_volume_and_mute();
                st.poll_progress();
            }
            LRESULT(0)
        }
        WM_QL_VIDEO_CTRL_MUTE => {
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                st.muted = wparam.0 != 0;
                st.apply_volume_and_mute();
                st.poll_progress();
            }
            LRESULT(0)
        }
        WM_QL_VIDEO_CTRL_HIDE => {
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            LRESULT(0)
        }
        WM_QL_VIDEO_CTRL_SHOW => {
            let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            };
            if !ptr.is_null() {
                let st = unsafe { &*ptr };
                if !st.player.is_null() {
                    unsafe {
                        let _ = ((*(*st.player).lp_vtbl).update_video)(st.player);
                    }
                }
            }
            LRESULT(0)
        }
        WM_QL_VIDEO_CTRL_SYNC_RECT => {
            if !ptr.is_null() {
                let st = unsafe { &*ptr };
                if let Some(s) = st.pending_rect.lock().ok().map(|g| g.clone()) {
                    apply_sync_rect_to_hwnd(hwnd, &s);
                    if s.visible && !st.player.is_null() {
                        unsafe {
                            let _ = ((*(*st.player).lp_vtbl).update_video)(st.player);
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_QL_VIDEO_CTRL_CLOSE | WM_CLOSE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_ID_VIDEO_PROGRESS) };
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                if !st.player.is_null() {
                    unsafe {
                        let vtbl = &*(*st.player).lp_vtbl;
                        let _ = (vtbl.shutdown)(st.player);
                        let _ = (vtbl.release)(st.player);
                    }
                    st.player = std::ptr::null_mut();
                }
                if let Ok(mut s) = st.shared_state.lock() {
                    s.active = false;
                    s.playing = false;
                    s.worker_hwnd = 0;
                }
            }
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// 独立 STA 线程承载的 Media Foundation `mfplay.dll` 视频宿主控制器。
#[derive(Debug, Clone, Default)]
pub struct MfPlayVideoHost {
    session_seq: u32,
    started_at: Option<Instant>,
    worker_hwnd: Arc<AtomicUsize>,
    shared_state: Arc<Mutex<NativeVideoStateSnapshot>>,
    pending_rect: Arc<Mutex<SharedRectSync>>,
}

impl Default for SharedRectSync {
    fn default() -> Self {
        Self {
            rect: RectI::new(0, 0, 640, 360),
            visible: true,
        }
    }
}

impl MfPlayVideoHost {
    pub fn start(
        &mut self,
        owner_hwnd: usize,
        path: &str,
        rect: RectI,
        auto_play: bool,
        volume_pct: u32,
        muted: bool,
    ) -> u32 {
        self.stop();
        self.session_seq = self.session_seq.wrapping_add(1).max(1);
        let session_id = self.session_seq;
        self.started_at = Some(Instant::now());

        let worker_hwnd_slot = Arc::new(AtomicUsize::new(0));
        let shared_state = Arc::new(Mutex::new(NativeVideoStateSnapshot {
            session_id,
            active: true,
            ready: false,
            failed: false,
            ended: false,
            playing: auto_play,
            muted,
            volume_pct: volume_pct.min(100),
            position_ms: 0,
            duration_ms: 0,
            video_width: 0,
            video_height: 0,
            worker_hwnd: 0,
            owner_hwnd,
        }));
        let pending_rect = Arc::new(Mutex::new(SharedRectSync { rect, visible: true }));

        self.worker_hwnd = Arc::clone(&worker_hwnd_slot);
        self.shared_state = Arc::clone(&shared_state);
        self.pending_rect = Arc::clone(&pending_rect);

        let path_owned = path.to_string();
        let _ = std::thread::Builder::new()
            .name(format!("t3k-ql-mfplay-{session_id}"))
            .spawn(move || {
                run_mfplay_sta_thread(
                    session_id,
                    owner_hwnd,
                    path_owned,
                    rect,
                    auto_play,
                    volume_pct.min(100),
                    muted,
                    worker_hwnd_slot,
                    shared_state,
                    pending_rect,
                );
            });

        session_id
    }

    pub fn stop(&mut self) {
        let hwnd_raw = self.worker_hwnd.swap(0, Ordering::AcqRel);
        if hwnd_raw != 0 {
            let hwnd = HWND(hwnd_raw as *mut c_void);
            if unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                let _ = unsafe {
                    PostMessageW(Some(hwnd), WM_QL_VIDEO_CTRL_CLOSE, WPARAM(0), LPARAM(0))
                };
            }
        }
        self.started_at = None;
        if let Ok(mut s) = self.shared_state.lock() {
            let prev_sid = s.session_id;
            let was_active = s.active;
            s.active = false;
            s.playing = false;
            s.worker_hwnd = 0;
            if was_active {
                notify_native_host_state("video", prev_sid, 0, false, s.failed);
            }
        }
    }

    pub fn sync_rect(&self, owner_hwnd: usize, rect: RectI, visible: bool) {
        if let Ok(s) = self.shared_state.lock()
            && (!s.active || (owner_hwnd != 0 && s.owner_hwnd != 0 && s.owner_hwnd != owner_hwnd))
        {
            return;
        }
        if let Ok(mut pr) = self.pending_rect.lock() {
            pr.rect = rect;
            pr.visible = visible;
        }
        let hwnd_raw = self.worker_hwnd.load(Ordering::Acquire);
        if hwnd_raw != 0 {
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    WM_QL_VIDEO_CTRL_SYNC_RECT,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    }

    pub fn apply_control(&mut self, action: &str, payload: &serde_json::Value) {
        let hwnd_raw = self.worker_hwnd.load(Ordering::Acquire);
        match action {
            "play" => {
                post_hwnd_ctrl(hwnd_raw, WM_QL_VIDEO_CTRL_PLAY, 0);
                if let Ok(mut s) = self.shared_state.lock() {
                    s.playing = true;
                }
            }
            "pause" => {
                post_hwnd_ctrl(hwnd_raw, WM_QL_VIDEO_CTRL_PAUSE, 0);
                if let Ok(mut s) = self.shared_state.lock() {
                    s.playing = false;
                }
            }
            "toggle" => {
                post_hwnd_ctrl(hwnd_raw, WM_QL_VIDEO_CTRL_TOGGLE, 0);
                if let Ok(mut s) = self.shared_state.lock() {
                    s.playing = !s.playing;
                }
            }
            "seek" => {
                let target_ms = payload
                    .get("seekMs")
                    .or_else(|| payload.get("positionMs"))
                    .and_then(|v| v.as_u64())
                    .unwrap_or(0);
                post_hwnd_ctrl(hwnd_raw, WM_QL_VIDEO_CTRL_SEEK, target_ms as usize);
                if let Ok(mut s) = self.shared_state.lock() {
                    s.position_ms = if s.duration_ms > 0 { target_ms.min(s.duration_ms) } else { target_ms };
                }
            }
            "volume" => {
                let vol = payload.get("volumePct").and_then(|v| v.as_u64()).map(|v| v.min(100) as u32).unwrap_or(80);
                post_hwnd_ctrl(hwnd_raw, WM_QL_VIDEO_CTRL_VOLUME, vol as usize);
                if let Ok(mut s) = self.shared_state.lock() {
                    s.volume_pct = vol;
                    if vol > 0 {
                        s.muted = false;
                    }
                }
            }
            "mute" | "unmute" | "toggleMute" => {
                let next_muted = match action {
                    "unmute" => false,
                    "toggleMute" => self.shared_state.lock().map(|s| !s.muted).unwrap_or(true),
                    _ => payload.get("muted").and_then(|v| v.as_bool()).unwrap_or(true),
                };
                post_hwnd_ctrl(hwnd_raw, WM_QL_VIDEO_CTRL_MUTE, usize::from(next_muted));
                if let Ok(mut s) = self.shared_state.lock() {
                    s.muted = next_muted;
                }
            }
            "show" => post_hwnd_ctrl(hwnd_raw, WM_QL_VIDEO_CTRL_SHOW, 0),
            "hide" => post_hwnd_ctrl(hwnd_raw, WM_QL_VIDEO_CTRL_HIDE, 0),
            "stop" => self.stop(),
            _ => {}
        }
    }

    pub fn snapshot(&self) -> NativeVideoStateSnapshot {
        self.shared_state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    pub fn worker_hwnd(&self) -> usize {
        self.worker_hwnd.load(Ordering::Acquire)
    }

    pub fn is_owned_by_host(&self, hwnd: usize) -> bool {
        is_hwnd_within_host(self.worker_hwnd(), hwnd)
    }

    /// 5 秒启动看门狗：避免异常编码容器让前端永久卡在加载态。
    pub fn poll_watchdog(&mut self) -> bool {
        let Some(started) = self.started_at else {
            return false;
        };
        let timed_out = if let Ok(s) = self.shared_state.lock() {
            s.active && !s.ready && !s.failed && started.elapsed() >= Duration::from_millis(VIDEO_HOST_LAUNCH_TIMEOUT_MS)
        } else {
            false
        };
        if timed_out {
            if let Ok(mut s) = self.shared_state.lock() {
                s.failed = true;
            }
            self.stop();
            return true;
        }
        false
    }
}

#[allow(clippy::too_many_arguments)]
fn run_mfplay_sta_thread(
    session_id: u32,
    owner_hwnd: usize,
    path: String,
    rect: RectI,
    auto_play: bool,
    volume_pct: u32,
    muted: bool,
    worker_hwnd_slot: Arc<AtomicUsize>,
    shared_state: Arc<Mutex<NativeVideoStateSnapshot>>,
    pending_rect: Arc<Mutex<SharedRectSync>>,
) {
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let com_inited = com_hr.is_ok();

    let mark_failed = |shared: &Arc<Mutex<NativeVideoStateSnapshot>>| {
        if let Ok(mut s) = shared.lock() {
            s.active = false;
            s.failed = true;
            s.playing = false;
            s.worker_hwnd = 0;
        }
        notify_native_host_state("video", session_id, 0, false, true);
    };

    let probe = probe_path_safe(Path::new(&path), &SafeProbeOptions::default());
    if !probe.is_accessible_file() {
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    }

    let Some(h_mfplay) = load_system_dll("mfplay.dll") else {
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    };

    let proc_opt = unsafe { GetProcAddress(h_mfplay, PCSTR(c"MFPCreateMediaPlayer".as_ptr().cast())) };
    let Some(proc_fn) = proc_opt else {
        let _ = unsafe { FreeLibrary(h_mfplay) };
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    };
    let create_player: PfnMfpCreateMediaPlayer = unsafe { std::mem::transmute(proc_fn) };

    let w = rect.width().max(160);
    let h = rect.height().max(100);
    let Some(host_hwnd) = create_native_host_window(
        CLASS_QUICKLOOK_VIDEO_HOST,
        video_host_wnd_proc,
        IDC_HAND,
        rect.left,
        rect.top,
        w,
        h,
    ) else {
        let _ = unsafe { FreeLibrary(h_mfplay) };
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    };

    worker_hwnd_slot.store(host_hwnd.0 as usize, Ordering::Release);
    if let Ok(mut s) = shared_state.lock() {
        s.worker_hwnd = host_hwnd.0 as usize;
    }

    let mut runtime = Box::new(VideoWorkerRuntime {
        host_hwnd,
        owner_hwnd,
        session_id,
        auto_play,
        player: std::ptr::null_mut(),
        shared_state: Arc::clone(&shared_state),
        pending_rect,
        ready: false,
        failed: false,
        ended: false,
        playing: false,
        muted,
        volume_pct,
        duration_ms: 0,
    });
    let runtime_ptr = (&mut *runtime) as *mut VideoWorkerRuntime;
    unsafe {
        SetWindowLongPtrW(host_hwnd, GWLP_USERDATA, runtime_ptr as isize);
    }

    let cb = Box::into_raw(Box::new(MfpCallbackObject {
        lp_vtbl: &MFP_CALLBACK_VTBL,
        ref_count: AtomicU32::new(1),
        target_hwnd: AtomicUsize::new(host_hwnd.0 as usize),
    }));

    let url_w = to_wide_null(&probe.resolved_path);
    let mut player: *mut RawImfpMediaPlayer = std::ptr::null_mut();
    let hr = unsafe {
        create_player(
            PCWSTR(url_w.as_ptr()),
            BOOL(0),
            MFP_OPTION_NONE,
            cb,
            host_hwnd,
            &mut player,
        )
    };
    if hr.is_err() || player.is_null() {
        unsafe {
            (*cb).target_hwnd.store(0, Ordering::Release);
            let _ = mfp_cb_release(cb);
            let _ = DestroyWindow(host_hwnd);
            let _ = FreeLibrary(h_mfplay);
        }
        worker_hwnd_slot.store(0, Ordering::Release);
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    }

    runtime.player = player;
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        (*cb).target_hwnd.store(0, Ordering::Release);
        let _ = mfp_cb_release(cb);
        SetWindowLongPtrW(host_hwnd, GWLP_USERDATA, 0);
        let _ = FreeLibrary(h_mfplay);
    }
    worker_hwnd_slot.store(0, Ordering::Release);
    if com_inited {
        unsafe { CoUninitialize() };
    }
}

// ======================== 2. 原生 COM IPreviewHandler 宿主 (ShellPreviewHandlerHost) ========================

/// 校验字符串是否为合法 `{8-4-4-4-12}` COM GUID 格式。
pub fn is_valid_guid_string(s: &str) -> bool {
    let bytes = s.as_bytes();
    if bytes.len() != 38 || bytes[0] != b'{' || bytes[37] != b'}' {
        return false;
    }
    for (idx, &b) in bytes.iter().enumerate().skip(1).take(36) {
        if matches!(idx, 9 | 14 | 19 | 24) {
            if b != b'-' {
                return false;
            }
        } else if !b.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

fn query_hkcr_default_string(subkey: &str) -> Option<String> {
    let subkey_w = to_wide_null(subkey);
    let mut hkey = windows::Win32::System::Registry::HKEY::default();
    if unsafe { RegOpenKeyExW(HKEY_CLASSES_ROOT, PCWSTR(subkey_w.as_ptr()), Some(0), KEY_READ, &mut hkey) }.is_err() {
        return None;
    }
    let mut buf = [0u16; 128];
    let mut bytes = (buf.len() * std::mem::size_of::<u16>()) as u32;
    let mut reg_type = windows::Win32::System::Registry::REG_VALUE_TYPE(0);
    let ok = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR::null(),
            None,
            Some(&mut reg_type),
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    }
    .is_ok();
    let _ = unsafe { RegCloseKey(hkey) };
    if !ok || (reg_type != REG_SZ && reg_type != REG_EXPAND_SZ) || bytes < 2 {
        return None;
    }
    let chars = (bytes as usize / 2).min(buf.len());
    let s = String::from_utf16_lossy(&buf[..chars]);
    Some(s.trim_end_matches('\0').trim().to_string())
}

/// 跨 Shell AssocQueryStringW 与 HKCR 注册表查询 Office/CAD 扩展名绑定的 `IPreviewHandler` CLSID。
pub fn query_shell_preview_handler_clsid(ext_with_dot: &str) -> Option<String> {
    let normalized = ext_with_dot.trim();
    if normalized.len() < 2 || !normalized.starts_with('.') {
        return None;
    }

    // 1. 首选 shlwapi.dll::AssocQueryStringW（自动解析 UserChoice / ProgID / SystemFileAssociations）
    if let Some(h_shlwapi) = load_system_dll("shlwapi.dll") {
        let res = (|| {
            let fn_ptr = unsafe {
                GetProcAddress(h_shlwapi, PCSTR(c"AssocQueryStringW".as_ptr().cast()))
            }?;
            let assoc_query: PfnAssocQueryStringW = unsafe { std::mem::transmute(fn_ptr) };
            let ext_w = to_wide_null(normalized);
            let iid_w = to_wide_null(PREVIEW_HANDLER_IID_STR);
            let mut out = [0u16; 128];
            let mut cch = out.len() as u32;
            let hr = unsafe {
                assoc_query(
                    ASSOCF_INIT_DEFAULTTOSTAR | ASSOCF_NOTRUNCATE,
                    ASSOCSTR_SHELLEXTENSION,
                    PCWSTR(ext_w.as_ptr()),
                    PCWSTR(iid_w.as_ptr()),
                    PWSTR(out.as_mut_ptr()),
                    &mut cch,
                )
            };
            if hr.is_ok() && out[0] != 0 {
                let len = out.iter().position(|&c| c == 0).unwrap_or(out.len());
                let cand = String::from_utf16_lossy(&out[..len]).trim().to_string();
                if is_valid_guid_string(&cand) {
                    return Some(cand);
                }
            }
            None
        })();
        let _ = unsafe { FreeLibrary(h_shlwapi) };
        if res.is_some() {
            return res;
        }
    }

    // 2. 兜底查询 HKCR\<ext>\ShellEx\{8895b1c6-...}
    let direct = format!("{normalized}\\ShellEx\\{PREVIEW_HANDLER_IID_STR}");
    if let Some(cand) = query_hkcr_default_string(&direct)
        && is_valid_guid_string(&cand)
    {
        return Some(cand);
    }

    // 3. 兜底查询 HKCR\SystemFileAssociations\<ext>\ShellEx\{8895b1c6-...}
    let sys_assoc = format!("SystemFileAssociations\\{normalized}\\ShellEx\\{PREVIEW_HANDLER_IID_STR}");
    if let Some(cand) = query_hkcr_default_string(&sys_assoc)
        && is_valid_guid_string(&cand)
    {
        return Some(cand);
    }

    None
}

/// 零磁盘锁内存 `IStream` 构建器（最大 64 MiB，预览期间允许用户重命名/移动/删除源文件）。
fn create_in_memory_istream_zero_lock(file_path: &str) -> Option<IStream> {
    let path_w = to_wide_null(file_path);
    let h_file = unsafe {
        CreateFileW(
            PCWSTR(path_w.as_ptr()),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_SEQUENTIAL_SCAN,
            None,
        )
    }
    .ok()?;

    let mut sz = 0i64;
    if unsafe { GetFileSizeEx(h_file, &mut sz) }.is_err()
        || sz <= 0
        || (sz as u64) > MAX_IN_MEMORY_STREAM_BYTES
    {
        let _ = unsafe { CloseHandle(h_file) };
        return None;
    }
    let total = sz as usize;
    let Ok(h_mem) = (unsafe { GlobalAlloc(GMEM_MOVEABLE, total) }) else {
        let _ = unsafe { CloseHandle(h_file) };
        return None;
    };
    let ptr = unsafe { GlobalLock(h_mem) };
    if ptr.is_null() {
        let _ = unsafe { GlobalFree(Some(h_mem)) };
        let _ = unsafe { CloseHandle(h_file) };
        return None;
    }

    let mut offset = 0usize;
    let dst = unsafe { std::slice::from_raw_parts_mut(ptr.cast::<u8>(), total) };
    while offset < total {
        let chunk = (total - offset).min(1024 * 1024);
        let mut read_now = 0u32;
        if unsafe { ReadFile(h_file, Some(&mut dst[offset..offset + chunk]), Some(&mut read_now), None) }.is_err()
            || read_now == 0
        {
            break;
        }
        offset += read_now as usize;
    }
    let _ = unsafe { GlobalUnlock(h_mem) };
    let _ = unsafe { CloseHandle(h_file) };

    if offset != total {
        let _ = unsafe { GlobalFree(Some(h_mem)) };
        return None;
    }

    match unsafe { CreateStreamOnHGlobal(h_mem, true) } {
        Ok(stream) => Some(stream),
        Err(_) => {
            let _ = unsafe { GlobalFree(Some(h_mem)) };
            None
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ShellPreviewStateSnapshot {
    pub session_id: u32,
    pub active: bool,
    pub ready: bool,
    pub failed: bool,
    pub clsid: String,
    pub worker_hwnd: usize,
    pub owner_hwnd: usize,
}

struct PreviewWorkerRuntime {
    handler: Option<IPreviewHandler>,
    _mem_stream: Option<IStream>,
    owner_hwnd: usize,
    dark_theme: bool,
    pending_rect: Arc<Mutex<SharedRectSync>>,
    shared_state: Arc<Mutex<ShellPreviewStateSnapshot>>,
}

unsafe extern "system" fn preview_host_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut PreviewWorkerRuntime;
    match msg {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = unsafe { BeginPaint(hwnd, &mut ps) };
            let dark = !ptr.is_null() && unsafe { (*ptr).dark_theme };
            let bg = if dark { COLORREF(0x0020_1a18) } else { COLORREF(0x00fc_fafa) };
            let br = unsafe { CreateSolidBrush(bg) };
            if !br.is_invalid() {
                unsafe {
                    let _ = FillRect(hdc, &ps.rcPaint, br);
                    let _ = DeleteObject(br.into());
                }
            }
            let _ = unsafe { EndPaint(hwnd, &ps) };
            LRESULT(0)
        }
        WM_SIZE => {
            if !ptr.is_null() {
                let st = unsafe { &*ptr };
                if let Some(ref handler) = st.handler {
                    let mut rc = RECT::default();
                    if unsafe { GetClientRect(hwnd, &mut rc) }.is_ok() {
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                            let _ = handler.SetRect(&rc);
                        }));
                    }
                }
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == TIMER_ID_PREVIEW_OWNER_CHECK => {
            if !ptr.is_null() {
                let st = unsafe { &*ptr };
                if st.owner_hwnd != 0
                    && !unsafe { IsWindow(Some(HWND(st.owner_hwnd as *mut c_void))) }.as_bool()
                {
                    let _ = unsafe { DestroyWindow(hwnd) };
                    return LRESULT(0);
                }
            }
            LRESULT(0)
        }
        WM_QL_PREVIEW_CTRL_HIDE => {
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            LRESULT(0)
        }
        WM_QL_PREVIEW_CTRL_SHOW => {
            let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
            let _ = unsafe {
                SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                )
            };
            LRESULT(0)
        }
        WM_QL_PREVIEW_CTRL_SYNC_RECT => {
            if !ptr.is_null() {
                let st = unsafe { &*ptr };
                if let Some(s) = st.pending_rect.lock().ok().map(|g| g.clone()) {
                    apply_sync_rect_to_hwnd(hwnd, &s);
                    if s.visible
                        && let Some(ref handler) = st.handler
                    {
                        let mut rc = RECT::default();
                        if unsafe { GetClientRect(hwnd, &mut rc) }.is_ok() {
                            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                                let _ = handler.SetRect(&rc);
                            }));
                        }
                    }
                }
            }
            LRESULT(0)
        }
        WM_QL_PREVIEW_CTRL_CLOSE | WM_CLOSE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            let _ = unsafe { KillTimer(Some(hwnd), TIMER_ID_PREVIEW_OWNER_CHECK) };
            if !ptr.is_null() {
                let st = unsafe { &mut *ptr };
                if let Some(handler) = st.handler.take() {
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
                        let _ = handler.Unload();
                    }));
                }
                st._mem_stream = None;
                if let Ok(mut s) = st.shared_state.lock() {
                    s.active = false;
                    s.worker_hwnd = 0;
                }
            }
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// 独立 STA COM 线程承载的 Office/CAD `IPreviewHandler` 宿主控制器。
#[derive(Debug, Clone, Default)]
pub struct ShellPreviewHandlerHost {
    session_seq: u32,
    started_at: Option<Instant>,
    worker_hwnd: Arc<AtomicUsize>,
    shared_state: Arc<Mutex<ShellPreviewStateSnapshot>>,
    pending_rect: Arc<Mutex<SharedRectSync>>,
}

impl ShellPreviewHandlerHost {
    pub fn start(
        &mut self,
        owner_hwnd: usize,
        path: &str,
        rect: RectI,
        dark_theme: bool,
    ) -> Result<u32, String> {
        self.stop();
        let ext = std::path::Path::new(path)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e.to_ascii_lowercase()))
            .unwrap_or_default();
        let Some(clsid_str) = query_shell_preview_handler_clsid(&ext) else {
            return Err(format!("No Shell IPreviewHandler registered for extension '{ext}'"));
        };

        self.session_seq = self.session_seq.wrapping_add(1).max(1);
        let session_id = self.session_seq;
        self.started_at = Some(Instant::now());

        let worker_hwnd_slot = Arc::new(AtomicUsize::new(0));
        let shared_state = Arc::new(Mutex::new(ShellPreviewStateSnapshot {
            session_id,
            active: true,
            ready: false,
            failed: false,
            clsid: clsid_str.clone(),
            worker_hwnd: 0,
            owner_hwnd,
        }));
        let pending_rect = Arc::new(Mutex::new(SharedRectSync { rect, visible: true }));

        self.worker_hwnd = Arc::clone(&worker_hwnd_slot);
        self.shared_state = Arc::clone(&shared_state);
        self.pending_rect = Arc::clone(&pending_rect);

        let path_owned = path.to_string();
        let _ = std::thread::Builder::new()
            .name(format!("t3k-ql-preview-{session_id}"))
            .spawn(move || {
                run_preview_handler_sta_thread(
                    session_id,
                    owner_hwnd,
                    clsid_str,
                    path_owned,
                    rect,
                    dark_theme,
                    worker_hwnd_slot,
                    shared_state,
                    pending_rect,
                );
            });

        Ok(session_id)
    }

    pub fn stop(&mut self) {
        let hwnd_raw = self.worker_hwnd.swap(0, Ordering::AcqRel);
        if hwnd_raw != 0 {
            let hwnd = HWND(hwnd_raw as *mut c_void);
            if unsafe { IsWindow(Some(hwnd)) }.as_bool() {
                let _ = unsafe {
                    PostMessageW(Some(hwnd), WM_QL_PREVIEW_CTRL_CLOSE, WPARAM(0), LPARAM(0))
                };
            }
        }
        self.started_at = None;
        if let Ok(mut s) = self.shared_state.lock() {
            let prev_sid = s.session_id;
            let was_active = s.active;
            s.active = false;
            s.worker_hwnd = 0;
            if was_active {
                notify_native_host_state("office", prev_sid, 0, false, s.failed);
            }
        }
    }

    pub fn sync_rect(&self, owner_hwnd: usize, rect: RectI, visible: bool) {
        if let Ok(s) = self.shared_state.lock()
            && (!s.active || (owner_hwnd != 0 && s.owner_hwnd != 0 && s.owner_hwnd != owner_hwnd))
        {
            return;
        }
        if let Ok(mut pr) = self.pending_rect.lock() {
            pr.rect = rect;
            pr.visible = visible;
        }
        let hwnd_raw = self.worker_hwnd.load(Ordering::Acquire);
        if hwnd_raw != 0 {
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(hwnd_raw as *mut c_void)),
                    WM_QL_PREVIEW_CTRL_SYNC_RECT,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
    }

    pub fn set_visible(&self, visible: bool) {
        let hwnd_raw = self.worker_hwnd.load(Ordering::Acquire);
        if hwnd_raw != 0 {
            let msg = if visible {
                WM_QL_PREVIEW_CTRL_SHOW
            } else {
                WM_QL_PREVIEW_CTRL_HIDE
            };
            let _ = unsafe { PostMessageW(Some(HWND(hwnd_raw as *mut c_void)), msg, WPARAM(0), LPARAM(0)) };
        }
    }

    pub fn worker_hwnd(&self) -> usize {
        self.worker_hwnd.load(Ordering::Acquire)
    }

    pub fn is_owned_by_host(&self, hwnd: usize) -> bool {
        is_hwnd_within_host(self.worker_hwnd(), hwnd)
    }

    pub fn snapshot(&self) -> ShellPreviewStateSnapshot {
        self.shared_state
            .lock()
            .map(|s| s.clone())
            .unwrap_or_default()
    }

    /// 5.5 秒启动看门狗（对标 main:QuickLookPreviewHost.cpp）：第三方 Shell Handler 卡死时自动止损。
    pub fn poll_watchdog(&mut self) -> bool {
        let Some(started) = self.started_at else {
            return false;
        };
        let timed_out = if let Ok(s) = self.shared_state.lock() {
            s.active
                && !s.ready
                && !s.failed
                && started.elapsed() >= Duration::from_millis(PREVIEW_HOST_LAUNCH_TIMEOUT_MS)
        } else {
            false
        };
        if timed_out {
            if let Ok(mut s) = self.shared_state.lock() {
                s.failed = true;
            }
            self.stop();
            return true;
        }
        false
    }
}

#[allow(clippy::too_many_arguments)]
fn run_preview_handler_sta_thread(
    session_id: u32,
    owner_hwnd: usize,
    clsid_str: String,
    path: String,
    rect: RectI,
    dark_theme: bool,
    worker_hwnd_slot: Arc<AtomicUsize>,
    shared_state: Arc<Mutex<ShellPreviewStateSnapshot>>,
    pending_rect: Arc<Mutex<SharedRectSync>>,
) {
    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let com_inited = com_hr.is_ok();

    let mark_failed = |shared: &Arc<Mutex<ShellPreviewStateSnapshot>>| {
        if let Ok(mut s) = shared.lock() {
            s.active = false;
            s.failed = true;
            s.worker_hwnd = 0;
        }
        notify_native_host_state("office", session_id, 0, false, true);
    };

    let probe = probe_path_safe(Path::new(&path), &SafeProbeOptions::default());
    if !probe.is_accessible_file() {
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    }
    let effective_path = probe.resolved_path;

    let clsid_w = to_wide_null(&clsid_str);
    let Ok(clsid) = (unsafe { CLSIDFromString(PCWSTR(clsid_w.as_ptr())) }) else {
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    };
    if clsid == GUID_NULL {
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    }

    let w = rect.width().max(120);
    let h = rect.height().max(80);
    let Some(host_hwnd) = create_native_host_window(
        CLASS_QUICKLOOK_PREVIEW_HOST,
        preview_host_wnd_proc,
        IDC_ARROW,
        rect.left,
        rect.top,
        w,
        h,
    ) else {
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    };

    worker_hwnd_slot.store(host_hwnd.0 as usize, Ordering::Release);
    if let Ok(mut s) = shared_state.lock() {
        s.worker_hwnd = host_hwnd.0 as usize;
    }

    let Ok(handler): windows_core::Result<IPreviewHandler> =
        (unsafe { CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER | CLSCTX_INPROC_SERVER) })
    else {
        let _ = unsafe { DestroyWindow(host_hwnd) };
        worker_hwnd_slot.store(0, Ordering::Release);
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    };

    let mut initialized = false;
    let mut mem_stream: Option<IStream> = None;

    // 优先级 1：内存 IStream 零锁加载
    if let Ok(init_stream) = handler.cast::<IInitializeWithStream>()
        && let Some(stream) = create_in_memory_istream_zero_lock(&effective_path)
        && unsafe { init_stream.Initialize(&stream, STGM_READ.0) }.is_ok()
    {
        mem_stream = Some(stream);
        initialized = true;
    }

    // 优先级 2：IInitializeWithFile
    if !initialized
        && let Ok(init_file) = handler.cast::<IInitializeWithFile>()
    {
        let path_w = to_wide_null(&effective_path);
        if unsafe { init_file.Initialize(PCWSTR(path_w.as_ptr()), STGM_READ.0) }.is_ok() {
            initialized = true;
        }
    }

    // 优先级 3：IInitializeWithItem
    if !initialized
        && let Ok(init_item) = handler.cast::<IInitializeWithItem>()
    {
        let path_w = to_wide_null(&effective_path);
        if let Ok(item) =
            unsafe { SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(path_w.as_ptr()), None) }
            && unsafe { init_item.Initialize(&item, STGM_READ.0) }.is_ok()
        {
            initialized = true;
        }
    }

    if !initialized {
        let _ = unsafe { handler.Unload() };
        let _ = unsafe { DestroyWindow(host_hwnd) };
        worker_hwnd_slot.store(0, Ordering::Release);
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    }

    // 注入明暗主题配色（可选接口）
    if let Ok(visuals) = handler.cast::<IPreviewHandlerVisuals>() {
        let bg = if dark_theme { COLORREF(0x0020_1a18) } else { COLORREF(0x00fc_fafa) };
        let fg = if dark_theme { COLORREF(0x00f4_eeec) } else { COLORREF(0x001b_1818) };
        unsafe {
            let _ = visuals.SetBackgroundColor(bg);
            let _ = visuals.SetTextColor(fg);
        }
    }

    let client_rc = RECT {
        left: 0,
        top: 0,
        right: w,
        bottom: h,
    };
    let preview_ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
        handler.SetWindow(host_hwnd, &client_rc).is_ok() && handler.DoPreview().is_ok()
    }))
    .unwrap_or(false);
    if !preview_ok {
        let _ = unsafe { handler.Unload() };
        let _ = unsafe { DestroyWindow(host_hwnd) };
        worker_hwnd_slot.store(0, Ordering::Release);
        mark_failed(&shared_state);
        if com_inited {
            unsafe { CoUninitialize() };
        }
        return;
    }

    let mut runtime = Box::new(PreviewWorkerRuntime {
        handler: Some(handler),
        _mem_stream: mem_stream,
        owner_hwnd,
        dark_theme,
        pending_rect,
        shared_state: Arc::clone(&shared_state),
    });
    let runtime_ptr = (&mut *runtime) as *mut PreviewWorkerRuntime;
    unsafe {
        SetWindowLongPtrW(host_hwnd, GWLP_USERDATA, runtime_ptr as isize);
        let _ = ShowWindow(host_hwnd, SW_SHOWNOACTIVATE);
        let _ = SetWindowPos(
            host_hwnd,
            Some(HWND_TOPMOST),
            rect.left,
            rect.top,
            w,
            h,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        if let Some(ref h) = runtime.handler {
            let _ = h.SetRect(&client_rc);
        }
        let _ = SetTimer(
            Some(host_hwnd),
            TIMER_ID_PREVIEW_OWNER_CHECK,
            TIMER_PREVIEW_OWNER_CHECK_MS,
            None,
        );
    }

    if let Ok(mut s) = shared_state.lock() {
        s.ready = true;
    }
    notify_native_host_state("office", session_id, host_hwnd.0 as usize, true, false);

    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        SetWindowLongPtrW(host_hwnd, GWLP_USERDATA, 0);
    }
    worker_hwnd_slot.store(0, Ordering::Release);
    if com_inited {
        unsafe { CoUninitialize() };
    }
}

/// 判断任意 HWND 是否属于指定原生预览宿主窗口或其内部子控件树（避免失焦误关 QuickLook）。
pub fn is_hwnd_within_host(host_hwnd_raw: usize, candidate_hwnd_raw: usize) -> bool {
    if host_hwnd_raw == 0 || candidate_hwnd_raw == 0 {
        return false;
    }
    if host_hwnd_raw == candidate_hwnd_raw {
        return true;
    }
    let host = HWND(host_hwnd_raw as *mut c_void);
    let cand = HWND(candidate_hwnd_raw as *mut c_void);
    unsafe {
        if IsChild(host, cand).as_bool() {
            return true;
        }
        let root = GetAncestor(cand, GA_ROOT);
        !root.0.is_null() && root.0 as usize == host_hwnd_raw
    }
}

fn notify_native_host_state(
    kind: &str,
    session_id: u32,
    worker_hwnd: usize,
    ready: bool,
    failed: bool,
) {
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "quicklook.nativeHostState",
            json!({
                "kind": kind,
                "sessionId": session_id,
                "workerHwnd": worker_hwnd,
                "ready": ready,
                "failed": failed,
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_string_validation_matches_windows_clsid_format() {
        assert!(is_valid_guid_string("{8895b1c6-b41f-4c1c-a562-0d564250836f}"));
        assert!(is_valid_guid_string("{84F66100-FF7C-4fb4-B0C0-02CD7FB668FE}"));
        assert!(!is_valid_guid_string("8895b1c6-b41f-4c1c-a562-0d564250836f"));
        assert!(!is_valid_guid_string("{8895b1c6-b41f-4c1c-a562-0d564250836g}"));
        assert!(!is_valid_guid_string(""));
    }

    #[test]
    fn raw_prop_variant_hns_conversion_is_exact() {
        let pv = RawPropVariant::from_hns_i8(12_345 * 10_000);
        assert_eq!(pv.as_ms(), Some(12_345));
        let neg = RawPropVariant::from_hns_i8(-100);
        assert_eq!(neg.as_ms(), None);
    }

    #[test]
    fn native_video_state_json_contains_gpui_contract_fields() {
        let snap = NativeVideoStateSnapshot {
            session_id: 7,
            active: true,
            ready: true,
            failed: false,
            ended: false,
            playing: true,
            muted: false,
            volume_pct: 65,
            position_ms: 4200,
            duration_ms: 90000,
            video_width: 1920,
            video_height: 1080,
            worker_hwnd: 0x1234,
            owner_hwnd: 0x5678,
        };
        let v = snap.to_json();
        assert_eq!(v["ok"], json!(true));
        assert_eq!(v["sessionId"], json!(7));
        assert_eq!(v["active"], json!(true));
        assert_eq!(v["ready"], json!(true));
        assert_eq!(v["playing"], json!(true));
        assert_eq!(v["volumePct"], json!(65));
        assert_eq!(v["positionMs"], json!(4200));
        assert_eq!(v["durationMs"], json!(90000));
        assert_eq!(v["videoWidth"], json!(1920));
        assert_eq!(v["videoHeight"], json!(1080));
        assert_eq!(v["workerHwnd"], json!(0x1234));
    }

    #[test]
    fn host_hwnd_ownership_identifies_self_and_rejects_zero() {
        assert!(is_hwnd_within_host(0x2000, 0x2000));
        assert!(!is_hwnd_within_host(0, 0x2000));
        assert!(!is_hwnd_within_host(0x2000, 0));
    }

    #[test]
    fn preview_handler_watchdog_triggers_when_launch_stalls() {
        let mut host = ShellPreviewHandlerHost {
            session_seq: 1,
            started_at: Some(Instant::now() - Duration::from_millis(PREVIEW_HOST_LAUNCH_TIMEOUT_MS + 100)),
            worker_hwnd: Arc::new(AtomicUsize::new(0)),
            shared_state: Arc::new(Mutex::new(ShellPreviewStateSnapshot {
                session_id: 1,
                active: true,
                ready: false,
                failed: false,
                ..Default::default()
            })),
            pending_rect: Arc::new(Mutex::new(SharedRectSync::default())),
        };
        assert!(host.poll_watchdog());
        let snap = host.snapshot();
        assert!(!snap.active);
        assert!(snap.failed);
    }
}
