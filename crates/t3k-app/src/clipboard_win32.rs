//! Win32 原生剪贴板采集、隐私保护、全格式写回、应用元数据提取与智能落点粘贴 (`clipboard_win32.rs`)。
//!
//! 工程红线：
//! - 严守 P1 冷启动 0 重型 GPU/WIC/D2D/DWrite DLL 静态导入红线：全部 PNG 编解码均使用纯 Rust `png` crate；
//! - 所有 OS 剪贴板访问统一包裹 `ScopedClipboardSession` + `begin/end_internal_clipboard_bypass`，
//!   并在 `CloseClipboard()` 之后采样 `GetClipboardSequenceNumber()` 杜绝自重采集；
//! - 全部后台线程使用具名 `std::thread::Builder::new().name(...)`。

use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};
use t3k_clipboard::{
    ClipboardCaptureDecision, ClipboardFormatSummary, ClipboardManager, ScopedClipboardSession,
    decide_clipboard_capture_policy, is_spreadsheet_format_name, normalize_process_key,
};
use t3k_hooks::constants::{TAG_INTERNAL_KB, TAG_INTERNAL_MOUSE};
use windows::Win32::Foundation::{CloseHandle, HWND};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP,
    MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput, VK_TAB,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetSystemMetrics, GetWindowThreadProcessId, IsWindow, SM_CXVIRTUALSCREEN,
    SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
};

use crate::input_exec::{ClipboardImagePng, encode_base64_bytes};

pub const CF_TEXT: u32 = 1;
pub const CF_BITMAP: u32 = 2;
pub const CF_SYLK: u32 = 4;
pub const CF_DIF: u32 = 5;
pub const CF_DIB: u32 = 8;
pub const CF_UNICODETEXT: u32 = 13;
pub const CF_HDROP: u32 = 15;
pub const CF_DIBV5: u32 = 17;
const GMEM_MOVEABLE: u32 = 0x0002;
const MAX_CLIPBOARD_BLOB_BYTES: usize = 64 * 1024 * 1024;
const MAX_RICH_TEXT_BYTES: usize = 512 * 1024;

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClipboardFormatW(lpszFormat: *const u16) -> u32;
    fn EnumClipboardFormats(format: u32) -> u32;
    fn GetClipboardFormatNameW(format: u32, lpszFormatName: *mut u16, cchMaxCount: i32) -> i32;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn GetClipboardData(uFormat: u32) -> *mut c_void;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(uFormat: u32, hMem: *mut c_void) -> *mut c_void;
    fn GetClipboardSequenceNumber() -> u32;
    fn GetClipboardOwner() -> *mut c_void;
    fn DestroyIcon(hIcon: *mut c_void) -> i32;
    fn GetIconInfo(hIcon: *mut c_void, piconinfo: *mut RawIconInfo) -> i32;
    fn GetDC(hWnd: *mut c_void) -> *mut c_void;
    fn ReleaseDC(hWnd: *mut c_void, hDC: *mut c_void) -> i32;
}

#[cfg(windows)]
#[link(name = "version")]
unsafe extern "system" {
    fn GetFileVersionInfoSizeW(lptstrFilename: *const u16, lpdwHandle: *mut u32) -> u32;
    fn GetFileVersionInfoW(
        lptstrFilename: *const u16,
        dwHandle: u32,
        dwLen: u32,
        lpData: *mut c_void,
    ) -> i32;
    fn VerQueryValueW(
        pBlock: *const c_void,
        lpSubBlock: *const u16,
        lplpBuffer: *mut *mut c_void,
        puLen: *mut u32,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut c_void;
    fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hMem: *mut c_void) -> i32;
    fn GlobalFree(hMem: *mut c_void) -> *mut c_void;
    fn GlobalSize(hMem: *mut c_void) -> usize;
    fn MultiByteToWideChar(
        codePage: u32,
        dwFlags: u32,
        lpMultiByteStr: *const u8,
        cbMultiByte: i32,
        lpWideCharStr: *mut u16,
        cchWideChar: i32,
    ) -> i32;
    fn CreateToolhelp32Snapshot(dwFlags: u32, th32ProcessID: u32) -> *mut c_void;
    fn Process32FirstW(hSnapshot: *mut c_void, lppe: *mut RawProcessEntry32W) -> i32;
    fn Process32NextW(hSnapshot: *mut c_void, lppe: *mut RawProcessEntry32W) -> i32;
}

#[repr(C)]
struct RawProcessEntry32W {
    dw_size: u32,
    cnt_usage: u32,
    th32_process_id: u32,
    th32_default_heap_id: usize,
    th32_module_id: u32,
    cnt_threads: u32,
    th32_parent_process_id: u32,
    pc_pri_class_base: i32,
    dw_flags: u32,
    sz_exe_file: [u16; 260],
}

#[cfg(windows)]
#[link(name = "gdi32")]
unsafe extern "system" {
    fn DeleteObject(ho: *mut c_void) -> i32;
    fn GetObjectW(h: *mut c_void, c: i32, pv: *mut c_void) -> i32;
    fn GetDIBits(
        hdc: *mut c_void,
        hbm: *mut c_void,
        start: u32,
        cLines: u32,
        lpvBits: *mut c_void,
        lpbmi: *mut RawBitmapInfoHeader,
        usage: u32,
    ) -> i32;
    fn CreateDIBitmap(
        hdc: *mut c_void,
        pbmih: *const c_void,
        fl_init: u32,
        pj_bits: *const c_void,
        pbmi: *const c_void,
        i_usage: u32,
    ) -> *mut c_void;
}

#[cfg(windows)]
#[link(name = "shell32")]
unsafe extern "system" {
    fn ExtractIconExW(
        lpszFile: *const u16,
        nIconIndex: i32,
        phiconLarge: *mut *mut c_void,
        phiconSmall: *mut *mut c_void,
        nIcons: u32,
    ) -> u32;
    fn ShellExecuteW(
        hwnd: *mut c_void,
        lpOperation: *const u16,
        lpFile: *const u16,
        lpParameters: *const u16,
        lpDirectory: *const u16,
        nShowCmd: i32,
    ) -> isize;
}

#[repr(C)]
#[derive(Default)]
struct RawIconInfo {
    f_icon: i32,
    x_hotspot: u32,
    y_hotspot: u32,
    hbm_mask: *mut c_void,
    hbm_color: *mut c_void,
}

#[repr(C)]
#[derive(Default)]
struct RawBitmap {
    bm_type: i32,
    bm_width: i32,
    bm_height: i32,
    bm_width_bytes: i32,
    bm_planes: u16,
    bm_bits_pixel: u16,
    bm_bits: *mut c_void,
}

#[repr(C)]
#[derive(Default)]
struct RawBitmapInfoHeader {
    bi_size: u32,
    bi_width: i32,
    bi_height: i32,
    bi_planes: u16,
    bi_bit_count: u16,
    bi_compression: u32,
    bi_size_image: u32,
    bi_x_pels_per_meter: i32,
    bi_y_pels_per_meter: i32,
    bi_clr_used: u32,
    bi_clr_important: u32,
}

/// 已注册的剪贴板扩展格式 ID 集合（进程生命周期缓存，仅初始化一次）。
#[derive(Debug, Clone, Copy)]
pub struct RegisteredClipboardFormats {
    pub exclude_monitor: u32,
    pub can_include_history: u32,
    pub viewer_ignore: u32,
    pub text_expander_nonce: u32,
    pub pin_meta: u32,
    pub png: u32,
    pub html: u32,
    pub rtf: u32,
    pub xml_spreadsheet: u32,
    pub biff12: u32,
    pub biff8: u32,
    pub biff5: u32,
    pub csv: u32,
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn registered_formats() -> RegisteredClipboardFormats {
    static CACHED: OnceLock<RegisteredClipboardFormats> = OnceLock::new();
    *CACHED.get_or_init(|| {
        let reg = |name: &str| -> u32 {
            let w = to_wide_null(name);
            unsafe { RegisterClipboardFormatW(w.as_ptr()) }
        };
        RegisteredClipboardFormats {
            exclude_monitor: reg("ExcludeClipboardContentFromMonitorProcessing"),
            can_include_history: reg("CanIncludeInClipboardHistory"),
            viewer_ignore: reg("Clipboard Viewer Ignore"),
            text_expander_nonce: reg("Tools3000_TextExpander_Nonce"),
            pin_meta: reg("Tools3000_PinMetadata"),
            png: reg("PNG"),
            html: reg("HTML Format"),
            rtf: reg("Rich Text Format"),
            xml_spreadsheet: reg("XML Spreadsheet"),
            biff12: reg("Biff12"),
            biff8: reg("Biff8"),
            biff5: reg("Biff5"),
            csv: reg("Csv"),
        }
    })
}

/// 内部旁路守卫：析构时（必须已在 `CloseClipboard` 之后）采样最终序列号，严防自重采集。
pub struct InternalClipboardBypassGuard<'a> {
    mgr: &'a ClipboardManager,
}

impl<'a> InternalClipboardBypassGuard<'a> {
    pub fn enter(mgr: &'a ClipboardManager) -> Self {
        mgr.begin_internal_clipboard_bypass();
        Self { mgr }
    }
}

impl Drop for InternalClipboardBypassGuard<'_> {
    fn drop(&mut self) {
        let final_seq = unsafe { GetClipboardSequenceNumber() };
        self.mgr.end_internal_clipboard_bypass(final_seq);
    }
}

/// 判定已加锁的系统剪贴板是否包含 Windows 密码/隐私屏蔽格式。
///
/// - `ExcludeClipboardContentFromMonitorProcessing` / `Clipboard Viewer Ignore` /
///   `Tools3000_TextExpander_Nonce`：存在即拒绝；
/// - `CanIncludeInClipboardHistory`：存在且 DWORD == 0 时拒绝（DWORD != 0 放行）。
pub fn is_clipboard_sensitive_locked(fmts: RegisteredClipboardFormats) -> bool {
    unsafe {
        if fmts.exclude_monitor != 0 && IsClipboardFormatAvailable(fmts.exclude_monitor) != 0 {
            return true;
        }
        if fmts.viewer_ignore != 0 && IsClipboardFormatAvailable(fmts.viewer_ignore) != 0 {
            return true;
        }
        if fmts.text_expander_nonce != 0
            && IsClipboardFormatAvailable(fmts.text_expander_nonce) != 0
        {
            return true;
        }
        if fmts.can_include_history != 0
            && IsClipboardFormatAvailable(fmts.can_include_history) != 0
            && let Some(raw) = read_clipboard_bytes_raw_locked(fmts.can_include_history, 64)
            && raw.len() >= 4
        {
            let allowed = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
            if allowed == 0 {
                return true;
            }
        }
    }
    false
}

/// 零副作用枚举当前已打开剪贴板格式顺序与摘要（0 次 `GetClipboardData` 调用）。
pub fn enumerate_clipboard_formats_locked(
    fmts: RegisteredClipboardFormats,
) -> (Vec<u32>, ClipboardFormatSummary) {
    let mut order = Vec::with_capacity(16);
    let mut summary = ClipboardFormatSummary::default();
    let mut cur: u32 = 0;
    let mut name_buf = [0u16; 128];
    for _ in 0..128 {
        cur = unsafe { EnumClipboardFormats(cur) };
        if cur == 0 {
            break;
        }
        order.push(cur);
        match cur {
            CF_UNICODETEXT => summary.has_unicode_text = true,
            CF_TEXT => summary.has_plain_text = true,
            CF_SYLK | CF_DIF => summary.has_spreadsheet_format = true,
            CF_HDROP => summary.has_files = true,
            CF_DIB | CF_DIBV5 => summary.has_dib = true,
            _ => {
                if fmts.png != 0 && cur == fmts.png {
                    summary.has_png = true;
                } else if fmts.pin_meta != 0 && cur == fmts.pin_meta {
                    summary.has_pin_meta = true;
                } else if (fmts.xml_spreadsheet != 0 && cur == fmts.xml_spreadsheet)
                    || (fmts.biff12 != 0 && cur == fmts.biff12)
                    || (fmts.biff8 != 0 && cur == fmts.biff8)
                    || (fmts.biff5 != 0 && cur == fmts.biff5)
                    || (fmts.csv != 0 && cur == fmts.csv)
                {
                    summary.has_spreadsheet_format = true;
                } else if cur >= 0xC000 {
                    let len = unsafe {
                        GetClipboardFormatNameW(cur, name_buf.as_mut_ptr(), name_buf.len() as i32)
                    };
                    if len > 0 {
                        let name = String::from_utf16_lossy(&name_buf[..len as usize]);
                        if is_spreadsheet_format_name(&name) {
                            summary.has_spreadsheet_format = true;
                        }
                    }
                }
            }
        }
    }
    (order, summary)
}

fn read_clipboard_bytes_raw_locked(fmt: u32, max_bytes: usize) -> Option<Vec<u8>> {
    unsafe {
        if IsClipboardFormatAvailable(fmt) == 0 {
            return None;
        }
        let h = GetClipboardData(fmt);
        if h.is_null() {
            return None;
        }
        let size = GlobalSize(h);
        if size == 0 || size > max_bytes {
            return None;
        }
        let ptr = GlobalLock(h) as *const u8;
        if ptr.is_null() {
            return None;
        }
        let out = std::slice::from_raw_parts(ptr, size).to_vec();
        let _ = GlobalUnlock(h);
        Some(out)
    }
}

fn read_null_term_bytes_locked(fmt: u32, max_bytes: usize) -> Option<Vec<u8>> {
    let mut raw = read_clipboard_bytes_raw_locked(fmt, max_bytes)?;
    if let Some(pos) = raw.iter().position(|&b| b == 0) {
        raw.truncate(pos);
    }
    if raw.is_empty() { None } else { Some(raw) }
}

/// 解析窗口所属进程的完整可执行文件路径与文件名。
pub(crate) fn query_exe_path_for_hwnd(hwnd: HWND) -> Option<String> {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = vec![0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
    };
    let _ = unsafe { CloseHandle(handle) };
    if ok && len > 0 {
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    } else {
        None
    }
}

/// 查询窗口所属进程的可执行文件名（如 `chrome.exe`）。
pub fn query_exe_name_for_hwnd(hwnd: HWND) -> Option<String> {
    let full = query_exe_path_for_hwnd(hwnd)?;
    Path::new(&full)
        .file_name()
        .and_then(|s| s.to_str())
        .map(ToString::to_string)
}

fn query_exe_path_for_pid(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = vec![0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
    };
    let _ = unsafe { CloseHandle(handle) };
    if ok && len > 0 {
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    } else {
        None
    }
}

/// 查询当前系统剪贴板来源应用：优先 `GetClipboardOwner()`，缺省或属于本进程空壳时回退 `GetForegroundWindow()`。
/// 返回 `(exe_filename, exe_full_path)`。
pub fn resolve_clipboard_source_app() -> (String, String) {
    let self_pid = unsafe { GetCurrentProcessId() };
    let mut chosen_path: Option<String> = None;

    let owner = HWND(unsafe { GetClipboardOwner() });
    if !owner.0.is_null() {
        let mut owner_pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(owner, Some(&mut owner_pid));
        }
        if owner_pid != 0 && owner_pid != self_pid {
            chosen_path = query_exe_path_for_hwnd(owner);
        }
    }

    if chosen_path.is_none() {
        let fg = unsafe { GetForegroundWindow() };
        if !fg.0.is_null() {
            chosen_path = query_exe_path_for_hwnd(fg);
        }
    }

    if let Some(full) = chosen_path {
        let name = Path::new(&full)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_string();
        if !name.is_empty() {
            remember_app_exe_path(&name, &full);
            return (name, full);
        }
    }
    (String::new(), String::new())
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedAppMeta {
    name: String,
    exe_path: String,
    icon_data_url: String,
}

const MAX_CACHED_SOURCE_APPS: usize = 256;

#[derive(Default)]
struct AppMetaDiskStore {
    loaded_dir: Option<PathBuf>,
    entries: HashMap<String, CachedAppMeta>,
}

fn app_meta_cache() -> &'static Mutex<AppMetaDiskStore> {
    static CACHE: OnceLock<Mutex<AppMetaDiskStore>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(AppMetaDiskStore::default()))
}

/// 惰性从 `<clip_data_dir>/app_meta.json` 加载持久化的来源应用名称与图标缓存。
pub fn ensure_app_meta_loaded_from_disk(clip_data_dir: &Path) {
    let mut store = app_meta_cache().lock().unwrap_or_else(|p| p.into_inner());
    if store.loaded_dir.as_deref() == Some(clip_data_dir) {
        return;
    }
    store.loaded_dir = Some(clip_data_dir.to_path_buf());
    let meta_path = clip_data_dir.join("app_meta.json");
    if let Ok(raw) = std::fs::read_to_string(&meta_path)
        && let Ok(parsed) = serde_json::from_str::<HashMap<String, CachedAppMeta>>(&raw)
    {
        for (k, v) in parsed {
            let norm = normalize_process_key(&k);
            if !norm.is_empty() {
                store.entries.entry(norm).or_insert(v);
            }
        }
    }
}

fn persist_app_meta_locked(store: &AppMetaDiskStore) {
    let Some(ref dir) = store.loaded_dir else {
        return;
    };
    let meta_path = dir.join("app_meta.json");
    if let Ok(bytes) = serde_json::to_vec(&store.entries) {
        let _ = t3k_system::fs_atomic::atomic_write_bytes(&meta_path, &bytes, false);
    }
}

/// 从 EXE 版本资源提取 `FileDescription` / `ProductName` 友好名称（回退文件名美化）。
fn query_exe_version_friendly_name(exe_path: &str) -> Option<String> {
    if exe_path.trim().is_empty() || !Path::new(exe_path).is_file() {
        return None;
    }
    let wide = to_wide_null(exe_path);
    let mut handle = 0u32;
    let size = unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), &mut handle) };
    if size == 0 || size > 4 * 1024 * 1024 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(wide.as_ptr(), 0, size, buf.as_mut_ptr().cast()) } == 0 {
        return None;
    }

    let mut lang_cp = vec![(0x0804u16, 0x04B0u16), (0x0409u16, 0x04B0u16), (0x0409u16, 0x04E4u16)];
    let trans_q = to_wide_null(r"\VarFileInfo\Translation");
    let mut trans_ptr: *mut c_void = std::ptr::null_mut();
    let mut trans_len = 0u32;
    if unsafe {
        VerQueryValueW(
            buf.as_ptr().cast(),
            trans_q.as_ptr(),
            &mut trans_ptr,
            &mut trans_len,
        )
    } != 0
        && !trans_ptr.is_null()
        && trans_len >= 4
    {
        let pair = unsafe { std::slice::from_raw_parts(trans_ptr as *const u16, 2) };
        lang_cp.insert(0, (pair[0], pair[1]));
    }

    for (lang, cp) in lang_cp {
        for field in ["FileDescription", "ProductName"] {
            let sub = to_wide_null(&format!(r"\StringFileInfo\{lang:04x}{cp:04x}\{field}"));
            let mut val_ptr: *mut c_void = std::ptr::null_mut();
            let mut val_len = 0u32;
            if unsafe {
                VerQueryValueW(
                    buf.as_ptr().cast(),
                    sub.as_ptr(),
                    &mut val_ptr,
                    &mut val_len,
                )
            } != 0
                && !val_ptr.is_null()
                && val_len > 1
            {
                let slice = unsafe {
                    std::slice::from_raw_parts(val_ptr as *const u16, (val_len - 1) as usize)
                };
                let s = String::from_utf16_lossy(slice)
                    .trim_matches(|c: char| c == '\0' || c.is_whitespace())
                    .to_string();
                if !s.is_empty() && !s.eq_ignore_ascii_case("TODO") {
                    return Some(s);
                }
            }
        }
    }
    None
}

/// 通过进程快照批量反查正在运行进程的完整路径，用于历史记录中未记录路径的应用补齐图标。
fn resolve_running_process_paths_batch(missing_keys: &[String]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if missing_keys.is_empty() {
        return out;
    }
    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap.is_null() || snap as isize == -1 {
        return out;
    }
    let mut pe = RawProcessEntry32W {
        dw_size: std::mem::size_of::<RawProcessEntry32W>() as u32,
        cnt_usage: 0,
        th32_process_id: 0,
        th32_default_heap_id: 0,
        th32_module_id: 0,
        cnt_threads: 0,
        th32_parent_process_id: 0,
        pc_pri_class_base: 0,
        dw_flags: 0,
        sz_exe_file: [0u16; 260],
    };
    let mut ok = unsafe { Process32FirstW(snap, &mut pe) } != 0;
    while ok && out.len() < missing_keys.len() {
        let nul_pos = pe
            .sz_exe_file
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(pe.sz_exe_file.len());
        let exe = String::from_utf16_lossy(&pe.sz_exe_file[..nul_pos]);
        let key = normalize_process_key(&exe);
        if !out.contains_key(&key)
            && missing_keys.iter().any(|m| m == &key)
            && let Some(full) = query_exe_path_for_pid(pe.th32_process_id)
        {
            out.insert(key, full);
        }
        ok = unsafe { Process32NextW(snap, &mut pe) } != 0;
    }
    unsafe {
        let _ = CloseHandle(windows::Win32::Foundation::HANDLE(snap));
    }
    out
}

fn friendly_app_name_from_exe(raw_source_app: &str) -> String {
    let key = normalize_process_key(raw_source_app);
    match key.as_str() {
        "chrome.exe" => "Google Chrome".to_string(),
        "msedge.exe" => "Microsoft Edge".to_string(),
        "firefox.exe" => "Firefox".to_string(),
        "code.exe" => "VS Code".to_string(),
        "cursor.exe" => "Cursor".to_string(),
        "windsurf.exe" => "Windsurf".to_string(),
        "antigravity.exe" => "Antigravity".to_string(),
        "claude.exe" => "Claude".to_string(),
        "wechat.exe" | "weixin.exe" => "WeChat".to_string(),
        "qq.exe" => "QQ".to_string(),
        "feishu.exe" | "lark.exe" => "Feishu".to_string(),
        "dingtalk.exe" => "DingTalk".to_string(),
        "explorer.exe" => "Explorer".to_string(),
        "notepad.exe" => "Notepad".to_string(),
        "windowsterminal.exe" => "Windows Terminal".to_string(),
        "pwsh.exe" | "powershell.exe" => "PowerShell".to_string(),
        "cmd.exe" => "Command Prompt".to_string(),
        "excel.exe" => "Microsoft Excel".to_string(),
        "winword.exe" => "Microsoft Word".to_string(),
        "powerpnt.exe" => "PowerPoint".to_string(),
        "wps.exe" | "et.exe" | "wpp.exe" => "WPS Office".to_string(),
        "tools3000.exe" | "tools3000_gpuihost.exe" | "tools3000_overlayhost.exe" => {
            "Tools3000".to_string()
        }
        _ => {
            let stem = key.strip_suffix(".exe").unwrap_or(&key);
            if stem.is_empty() {
                raw_source_app.trim().to_string()
            } else {
                let mut chars = stem.chars();
                match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                }
            }
        }
    }
}

/// 记住进程名 -> 完整路径映射，供后续按需提取图标并推送 `upsertAppMeta`。
pub fn remember_app_exe_path(exe_name: &str, exe_full_path: &str) {
    let key = normalize_process_key(exe_name);
    if key.is_empty() || exe_full_path.trim().is_empty() {
        return;
    }
    let mut store = app_meta_cache().lock().unwrap_or_else(|p| p.into_inner());
    if let Some(entry) = store.entries.get_mut(&key) {
        if entry.exe_path.is_empty() {
            entry.exe_path = exe_full_path.to_string();
        }
        return;
    }
    if store.entries.len() >= MAX_CACHED_SOURCE_APPS
        && let Some(first_k) = store.entries.keys().next().cloned()
    {
        store.entries.remove(&first_k);
    }
    store.entries.insert(
        key,
        CachedAppMeta {
            name: friendly_app_name_from_exe(exe_name),
            exe_path: exe_full_path.to_string(),
            icon_data_url: String::new(),
        },
    );
}

/// 从 EXE 提取 16x16/20x20 小图标并经纯 Rust `png` 编码为 `data:image/png;base64,...`（0 GPU/WIC DLL）。
fn extract_exe_small_icon_data_url(exe_path: &str) -> String {
    if exe_path.trim().is_empty() || !Path::new(exe_path).is_file() {
        return String::new();
    }
    let wide = to_wide_null(exe_path);
    let mut small_icon: *mut c_void = std::ptr::null_mut();
    let count = unsafe {
        ExtractIconExW(
            wide.as_ptr(),
            0,
            std::ptr::null_mut(),
            &mut small_icon,
            1,
        )
    };
    if count == 0 || small_icon.is_null() {
        return String::new();
    }
    let result = icon_handle_to_png_data_url(small_icon);
    unsafe {
        let _ = DestroyIcon(small_icon);
    }
    result.unwrap_or_default()
}

fn icon_handle_to_png_data_url(hicon: *mut c_void) -> Option<String> {
    let mut info = RawIconInfo::default();
    if unsafe { GetIconInfo(hicon, &mut info) } == 0 {
        return None;
    }
    struct IconBitmapGuard(*mut c_void, *mut c_void);
    impl Drop for IconBitmapGuard {
        fn drop(&mut self) {
            unsafe {
                if !self.0.is_null() {
                    let _ = DeleteObject(self.0);
                }
                if !self.1.is_null() {
                    let _ = DeleteObject(self.1);
                }
            }
        }
    }
    let _guard = IconBitmapGuard(info.hbm_color, info.hbm_mask);
    if info.hbm_color.is_null() {
        return None;
    }

    let mut bm = RawBitmap::default();
    let got = unsafe {
        GetObjectW(
            info.hbm_color,
            std::mem::size_of::<RawBitmap>() as i32,
            (&mut bm as *mut RawBitmap).cast::<c_void>(),
        )
    };
    if got == 0 || bm.bm_width <= 0 || bm.bm_height <= 0 || bm.bm_width > 256 || bm.bm_height > 256
    {
        return None;
    }
    let w = bm.bm_width as u32;
    let h = bm.bm_height as u32;
    let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
    let mut bmi = RawBitmapInfoHeader {
        bi_size: std::mem::size_of::<RawBitmapInfoHeader>() as u32,
        bi_width: bm.bm_width,
        bi_height: -bm.bm_height, // top-down
        bi_planes: 1,
        bi_bit_count: 32,
        bi_compression: 0, // BI_RGB
        ..Default::default()
    };
    let hdc = unsafe { GetDC(std::ptr::null_mut()) };
    if hdc.is_null() {
        return None;
    }
    let scan_lines = unsafe {
        GetDIBits(
            hdc,
            info.hbm_color,
            0,
            h,
            bgra.as_mut_ptr().cast::<c_void>(),
            &mut bmi,
            0, // DIB_RGB_COLORS
        )
    };
    unsafe {
        let _ = ReleaseDC(std::ptr::null_mut(), hdc);
    }
    if scan_lines <= 0 {
        return None;
    }

    let has_any_alpha = bgra.as_chunks::<4>().0.iter().any(|px| px[3] != 0);
    let mut rgba = vec![0u8; bgra.len()];
    for (src, dst) in bgra
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
    {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = if has_any_alpha { src[3] } else { 255 };
    }
    let png_bytes = encode_rgba_to_png(w, h, &rgba)?;
    Some(format!(
        "data:image/png;base64,{}",
        encode_base64_bytes(&png_bytes)
    ))
}

/// 批量为来源应用构建 `upsertAppMeta` 增量映射（命中内存/磁盘缓存零 I/O；缺省时按需进程快照+版本资源+提取图标并原子落盘 `app_meta.json`）。
pub fn build_app_meta_map_for_sources(raw_sources: &[String]) -> HashMap<String, Value> {
    let mut out = HashMap::new();
    let mut unique_keys: Vec<(String, String)> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for raw in raw_sources {
        let key = normalize_process_key(raw);
        if !key.is_empty() && seen.insert(key.clone()) {
            unique_keys.push((key, raw.clone()));
        }
    }
    if unique_keys.is_empty() {
        return out;
    }

    let mut need_path_lookup: Vec<String> = Vec::new();
    {
        let store = app_meta_cache().lock().unwrap_or_else(|p| p.into_inner());
        for (key, raw) in &unique_keys {
            let has_path = store
                .entries
                .get(key)
                .is_some_and(|e| !e.exe_path.is_empty())
                || Path::new(raw).is_absolute();
            if !has_path {
                need_path_lookup.push(key.clone());
            }
        }
    }
    let resolved_paths = if need_path_lookup.is_empty() {
        HashMap::new()
    } else {
        resolve_running_process_paths_batch(&need_path_lookup)
    };

    let mut dirty = false;
    for (key, raw) in unique_keys {
        let maybe_path = resolved_paths.get(&key).cloned().or_else(|| {
            Path::new(&raw)
                .is_absolute()
                .then_some(raw.clone())
        });
        let cached = {
            let mut store = app_meta_cache().lock().unwrap_or_else(|p| p.into_inner());
            let entry = store.entries.entry(key.clone()).or_insert_with(|| {
                dirty = true;
                CachedAppMeta {
                    name: friendly_app_name_from_exe(&raw),
                    exe_path: maybe_path.clone().unwrap_or_default(),
                    icon_data_url: String::new(),
                }
            });
            if entry.exe_path.is_empty()
                && let Some(ref p) = maybe_path
            {
                entry.exe_path = p.clone();
                dirty = true;
            }
            if !entry.exe_path.is_empty() && entry.icon_data_url.is_empty() {
                if let Some(ver_name) = query_exe_version_friendly_name(&entry.exe_path) {
                    entry.name = ver_name;
                }
                entry.icon_data_url = extract_exe_small_icon_data_url(&entry.exe_path);
                dirty = true;
            }
            entry.clone()
        };
        out.insert(
            key,
            json!({
                "name": cached.name,
                "exePath": cached.exe_path,
                "iconDataUrl": cached.icon_data_url,
            }),
        );
    }

    if dirty {
        let store = app_meta_cache().lock().unwrap_or_else(|p| p.into_inner());
        persist_app_meta_locked(&store);
    }
    out
}

/// 纯函数：将 RGBA 像素按源 alpha 合成至纯白底（消除透明图粘贴至微信/Office 出现黑边）。
pub fn composite_rgba_over_white_in_place(rgba: &mut [u8]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = px[3] as u32;
        if a == 255 {
            continue;
        }
        if a == 0 {
            px[0] = 255;
            px[1] = 255;
            px[2] = 255;
            px[3] = 255;
            continue;
        }
        let inv = 255 - a;
        px[0] = ((px[0] as u32 * a + 255 * inv + 127) / 255) as u8;
        px[1] = ((px[1] as u32 * a + 255 * inv + 127) / 255) as u8;
        px[2] = ((px[2] as u32 * a + 255 * inv + 127) / 255) as u8;
        px[3] = 255;
    }
}

/// 纯 Rust PNG 解码为紧致 8-bit RGBA（支持 RGB/RGBA/Grayscale/GrayscaleAlpha/Indexed/16-bit）。
pub fn decode_png_to_rgba(png_bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if png_bytes.len() < 24 || &png_bytes[0..8] != b"\x89PNG\r\n\x1a\n" {
        return None;
    }
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).ok()?;
    let w = info.width;
    let h = info.height;
    if w == 0 || h == 0 || w > 16384 || h > 16384 {
        return None;
    }
    let bytes = &buf[..info.buffer_size()];
    let pixel_count = (w as usize).checked_mul(h as usize)?;
    let rgba = match info.color_type {
        png::ColorType::Rgba => {
            if bytes.len() < pixel_count * 4 {
                return None;
            }
            bytes[..pixel_count * 4].to_vec()
        }
        png::ColorType::Rgb => {
            if bytes.len() < pixel_count * 3 {
                return None;
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for chunk in bytes[..pixel_count * 3].as_chunks::<3>().0 {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            if bytes.len() < pixel_count * 2 {
                return None;
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for chunk in bytes[..pixel_count * 2].as_chunks::<2>().0 {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            if bytes.len() < pixel_count {
                return None;
            }
            let mut out = Vec::with_capacity(pixel_count * 4);
            for &g in &bytes[..pixel_count] {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        _ => return None,
    };
    Some((w, h, rgba))
}

/// 纯 Rust 将 8-bit RGBA 像素编码为紧凑压缩 PNG 字节流。
pub fn encode_rgba_to_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || rgba.len() < (width as usize) * (height as usize) * 4 {
        return None;
    }
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().ok()?;
        writer
            .write_image_data(&rgba[..(width as usize) * (height as usize) * 4])
            .ok()?;
    }
    Some(out)
}

/// 纯函数：将 PNG 字节流解码并白底合成为 24bpp 底向上 (bottom-up) `CF_DIB` 载荷。
pub fn png_bytes_to_dib_24bpp_white_bg(png_bytes: &[u8]) -> Option<Vec<u8>> {
    let (w, h, mut rgba) = decode_png_to_rgba(png_bytes)?;
    composite_rgba_over_white_in_place(&mut rgba);
    Some(rgba_to_dib_24bpp_bottom_up(w, h, &rgba))
}

/// 纯函数：将已完成白底合成的 RGBA 构建为标准 40 字节 `BITMAPINFOHEADER` + 24bpp bottom-up BGR 像素。
pub fn rgba_to_dib_24bpp_bottom_up(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row_bytes = (width as usize) * 3;
    let stride = (row_bytes + 3) & !3;
    let pixel_bytes = stride * (height as usize);
    let mut dib = vec![0u8; 40 + pixel_bytes];

    dib[0..4].copy_from_slice(&40u32.to_le_bytes()); // biSize
    dib[4..8].copy_from_slice(&(width as i32).to_le_bytes()); // biWidth
    dib[8..12].copy_from_slice(&(height as i32).to_le_bytes()); // biHeight (positive = bottom-up)
    dib[12..14].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib[14..16].copy_from_slice(&24u16.to_le_bytes()); // biBitCount
    dib[16..20].copy_from_slice(&0u32.to_le_bytes()); // biCompression = BI_RGB
    dib[20..24].copy_from_slice(&(pixel_bytes as u32).to_le_bytes()); // biSizeImage

    let dst_pixels = &mut dib[40..];
    for y in 0..height as usize {
        let src_row_idx = (height as usize) - 1 - y;
        let src_row = &rgba[src_row_idx * (width as usize) * 4..];
        let dst_row = &mut dst_pixels[y * stride..y * stride + row_bytes];
        for x in 0..width as usize {
            let so = x * 4;
            let doff = x * 3;
            dst_row[doff] = src_row[so + 2]; // B
            dst_row[doff + 1] = src_row[so + 1]; // G
            dst_row[doff + 2] = src_row[so]; // R
        }
    }
    dib
}

/// 纯函数：将 `CF_DIB` / `CF_DIBV5` 字节块转为标准压缩 PNG（透明 32bpp 自动白底合成防黑边）。
pub fn dib_bytes_to_png_white_bg(dib: &[u8]) -> Option<ClipboardImagePng> {
    if dib.len() < 40 {
        return None;
    }
    let header_size = u32::from_le_bytes([dib[0], dib[1], dib[2], dib[3]]) as usize;
    if header_size < 40 || dib.len() < header_size {
        return None;
    }
    let width_i = i32::from_le_bytes([dib[4], dib[5], dib[6], dib[7]]);
    let height_i = i32::from_le_bytes([dib[8], dib[9], dib[10], dib[11]]);
    let bit_count = u16::from_le_bytes([dib[14], dib[15]]);
    let compression = u32::from_le_bytes([dib[16], dib[17], dib[18], dib[19]]);
    if width_i <= 0 || height_i == 0 || width_i > 12288 || height_i.abs() > 12288 {
        return None;
    }
    let width = width_i as u32;
    let height = height_i.unsigned_abs();
    let top_down = height_i < 0;

    let mask_bytes = if compression == 3 && header_size == 40 {
        12
    } else {
        0
    };
    let px_offset = header_size + mask_bytes;
    let stride = ((width as usize) * (bit_count as usize)).div_ceil(32) * 4;
    if dib.len() < px_offset + stride * (height as usize) {
        return None;
    }
    let px_data = &dib[px_offset..];
    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];

    match bit_count {
        32 => {
            // 先扫描是否存在非零 alpha：传统 GDI 32bpp DIB 常见全 0 alpha 实为不透明
            let mut has_nonzero_alpha = false;
            let mut has_partial_or_zero_alpha = false;
            for dst_y in 0..height as usize {
                let src_y = if top_down {
                    dst_y
                } else {
                    (height as usize) - 1 - dst_y
                };
                let srow = &px_data[src_y * stride..src_y * stride + stride];
                let drow =
                    &mut rgba[dst_y * (width as usize) * 4..(dst_y + 1) * (width as usize) * 4];
                for x in 0..width as usize {
                    let o = x * 4;
                    let a = srow[o + 3];
                    if a != 0 {
                        has_nonzero_alpha = true;
                    }
                    if a < 255 {
                        has_partial_or_zero_alpha = true;
                    }
                    drow[o] = srow[o + 2];
                    drow[o + 1] = srow[o + 1];
                    drow[o + 2] = srow[o];
                    drow[o + 3] = a;
                }
            }
            if !has_nonzero_alpha {
                for px in rgba.as_chunks_mut::<4>().0 {
                    px[3] = 255;
                }
            } else if has_partial_or_zero_alpha {
                composite_rgba_over_white_in_place(&mut rgba);
            }
        }
        24 => {
            for dst_y in 0..height as usize {
                let src_y = if top_down {
                    dst_y
                } else {
                    (height as usize) - 1 - dst_y
                };
                let srow = &px_data[src_y * stride..src_y * stride + stride];
                let drow =
                    &mut rgba[dst_y * (width as usize) * 4..(dst_y + 1) * (width as usize) * 4];
                for x in 0..width as usize {
                    let so = x * 3;
                    let doff = x * 4;
                    drow[doff] = srow[so + 2];
                    drow[doff + 1] = srow[so + 1];
                    drow[doff + 2] = srow[so];
                    drow[doff + 3] = 255;
                }
            }
        }
        _ => return None,
    }

    let png_bytes = encode_rgba_to_png(width, height, &rgba)?;
    Some(ClipboardImagePng {
        width,
        height,
        png_bytes,
    })
}

/// 在已持有系统剪贴板锁的前提下采集图像（优先无损保留原始 `PNG` 含透明通道，回退 `CF_DIBV5` / `CF_DIB` 并透明白底合成）。
pub fn read_clipboard_image_png_locked(cf_png: u32) -> Option<ClipboardImagePng> {
    if cf_png != 0
        && let Some(raw_png) = read_clipboard_bytes_raw_locked(cf_png, MAX_CLIPBOARD_BLOB_BYTES)
        && raw_png.len() >= 24
        && &raw_png[0..8] == b"\x89PNG\r\n\x1a\n"
        && &raw_png[12..16] == b"IHDR"
    {
        let w = u32::from_be_bytes([raw_png[16], raw_png[17], raw_png[18], raw_png[19]]);
        let h = u32::from_be_bytes([raw_png[20], raw_png[21], raw_png[22], raw_png[23]]);
        if w > 0 && h > 0 {
            return Some(ClipboardImagePng {
                width: w,
                height: h,
                png_bytes: raw_png,
            });
        }
    }

    let dib = read_clipboard_bytes_raw_locked(CF_DIBV5, MAX_CLIPBOARD_BLOB_BYTES)
        .or_else(|| read_clipboard_bytes_raw_locked(CF_DIB, MAX_CLIPBOARD_BLOB_BYTES))?;
    dib_bytes_to_png_white_bg(&dib)
}

/// 在已持有剪贴板锁前提下读取文本：优先 `CF_UNICODETEXT`，缺失时按系统 ANSI 代码页 (`CP_ACP`) 回退 `CF_TEXT`。
fn read_clipboard_text_with_ansi_fallback_locked() -> Option<String> {
    if let Some(u) = crate::runtime_inbound::read_clipboard_unicode_text_locked() {
        return Some(u);
    }
    let raw = read_null_term_bytes_locked(CF_TEXT, MAX_CLIPBOARD_BLOB_BYTES)?;
    if raw.is_empty() {
        return None;
    }
    const CP_ACP: u32 = 0;
    let needed = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            raw.as_ptr(),
            raw.len() as i32,
            std::ptr::null_mut(),
            0,
        )
    };
    if needed <= 0 {
        return std::str::from_utf8(&raw).ok().map(ToString::to_string);
    }
    let mut wbuf = vec![0u16; needed as usize];
    let written = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            raw.as_ptr(),
            raw.len() as i32,
            wbuf.as_mut_ptr(),
            needed,
        )
    };
    if written <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&wbuf[..written as usize]))
}

/// 剪贴板非阻塞采集结果（支持 5 级退避重试与后台错峰大图读取）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipboardCaptureOutcome {
    Captured { id: u64, source_app: String },
    BusyRetryNeeded,
    DeferredImageScheduled,
    Skipped,
}

/// 完整响应一次已通过去抖门禁的剪贴板更新（0ms 非阻塞试探，不冻结主消息泵）：
/// - `OpenClipboard` 忙时立即返回 `BusyRetryNeeded` 交由 5 级退避定时器重试；
/// - 隐私格式拦截 + 来源应用识别 + 表格保护 + `CF_TEXT` 兜底；
/// - 大图/非原生 DIB 在后台线程错峰读取（校验 `seq == GetClipboardSequenceNumber()` 及 `maxImageMb`）避免触发外部软件 Delayed Rendering 卡顿；
/// - 粘贴队列处于录制态时，自动将新入库条目追加至粘贴队列。
pub fn capture_clipboard_update_into_manager_ex(
    mgr: &std::sync::Arc<ClipboardManager>,
    owner_hwnd: usize,
    on_deferred_ingested: Option<std::sync::Arc<dyn Fn(u64) + Send + Sync>>,
) -> ClipboardCaptureOutcome {
    ensure_app_meta_loaded_from_disk(mgr.data_dir());
    let settings = mgr.get_settings();
    if !settings.enabled {
        return ClipboardCaptureOutcome::Skipped;
    }

    let (source_app, _source_exe_path) = resolve_clipboard_source_app();
    if t3k_clipboard::is_excluded_process_name(&source_app, &settings.excluded_apps) {
        return ClipboardCaptureOutcome::Skipped;
    }

    let fmts = registered_formats();
    let mut session = ScopedClipboardSession::new_win32();
    // 0ms 非阻塞试探：严禁在主线程 Sleep 阻塞消息泵，被占时立即返回走 5 级退避定时器
    if !session.open(owner_hwnd, 1, 0, Some(Duration::ZERO)) {
        return ClipboardCaptureOutcome::BusyRetryNeeded;
    }

    if is_clipboard_sensitive_locked(fmts) {
        return ClipboardCaptureOutcome::Skipped;
    }

    let seq_snapshot = unsafe { GetClipboardSequenceNumber() };
    let (format_order, summary) = enumerate_clipboard_formats_locked(fmts);
    let decision = decide_clipboard_capture_policy(
        &format_order,
        &summary,
        &source_app,
        settings.capture_images,
        settings.capture_files,
        fmts.png,
        fmts.pin_meta,
    );

    let max_img_bytes = (settings.max_image_mb.clamp(1, 64) as usize) * 1024 * 1024;
    let maybe_record_queue = |id: u64| {
        if id != 0 && mgr.paste_queue().is_recording_fast() {
            let _ = mgr.enqueue_history_ids(&[id], true);
        }
    };

    match decision {
        ClipboardCaptureDecision::CaptureFiles => {
            let Some(paths) = crate::runtime_inbound::read_clipboard_drop_paths_locked() else {
                return ClipboardCaptureOutcome::Skipped;
            };
            drop(session);
            let (id, _) = mgr.ingest_files(&paths, &source_app);
            if id != 0 {
                maybe_record_queue(id);
                ClipboardCaptureOutcome::Captured { id, source_app }
            } else {
                ClipboardCaptureOutcome::Skipped
            }
        }
        ClipboardCaptureDecision::CaptureImage => {
            // 错峰后台线程读取图像（避开与外部软件 Ctrl+C->Ctrl+V 抢锁及 Delayed Rendering 冻结主线程）
            drop(session);
            let mgr_bg = std::sync::Arc::clone(mgr);
            let src_bg = source_app.clone();
            let cf_png = fmts.png;
            let _ = thread::Builder::new()
                .name("t3k-clip-img-defer".to_string())
                .spawn(move || {
                    thread::sleep(Duration::from_millis(55));
                    let cur_seq = unsafe { GetClipboardSequenceNumber() };
                    if cur_seq != seq_snapshot {
                        return;
                    }
                    let mut bg_session = ScopedClipboardSession::new_win32();
                    if !bg_session.open(0, 4, 20, Some(Duration::from_millis(250))) {
                        return;
                    }
                    if unsafe { GetClipboardSequenceNumber() } != seq_snapshot {
                        return;
                    }
                    let Some(img) = read_clipboard_image_png_locked(cf_png) else {
                        return;
                    };
                    drop(bg_session);
                    if img.png_bytes.len() > max_img_bytes {
                        return;
                    }
                    let id = mgr_bg.ingest_image_png(
                        &img.png_bytes,
                        img.width,
                        img.height,
                        &src_bg,
                        "",
                        None,
                    );
                    if id != 0 {
                        if mgr_bg.paste_queue().is_recording_fast() {
                            let _ = mgr_bg.enqueue_history_ids(&[id], true);
                        }
                        if let Some(cb) = on_deferred_ingested {
                            cb(id);
                        }
                    }
                });
            ClipboardCaptureOutcome::DeferredImageScheduled
        }
        ClipboardCaptureDecision::CapturePlainTextOnly => {
            // Excel / WPS 单元格复制：仅采集纯文本，绝不触碰延迟渲染 HTML/RTF/DIB！
            let Some(text) = read_clipboard_text_with_ansi_fallback_locked() else {
                return ClipboardCaptureOutcome::Skipped;
            };
            drop(session);
            let id = mgr.ingest_text(&text, &source_app, None, None);
            if id != 0 {
                maybe_record_queue(id);
                ClipboardCaptureOutcome::Captured { id, source_app }
            } else {
                ClipboardCaptureOutcome::Skipped
            }
        }
        ClipboardCaptureDecision::CaptureRichText => {
            let Some(text) = read_clipboard_text_with_ansi_fallback_locked() else {
                return ClipboardCaptureOutcome::Skipped;
            };
            let html = if fmts.html != 0 {
                read_null_term_bytes_locked(fmts.html, MAX_RICH_TEXT_BYTES).filter(|raw| {
                    std::str::from_utf8(raw)
                        .ok()
                        .is_some_and(t3k_clipboard::is_valid_cf_html_payload)
                })
            } else {
                None
            };
            let rtf = if fmts.rtf != 0 {
                read_null_term_bytes_locked(fmts.rtf, MAX_RICH_TEXT_BYTES)
            } else {
                None
            };
            drop(session);
            let id = mgr.ingest_text(&text, &source_app, html.as_deref(), rtf.as_deref());
            if id != 0 {
                maybe_record_queue(id);
                ClipboardCaptureOutcome::Captured { id, source_app }
            } else {
                ClipboardCaptureOutcome::Skipped
            }
        }
    }
}

/// 兼容旧签名的同步捕获包装（用于非重试单次调用点）。
pub fn capture_clipboard_update_into_manager(
    mgr: &ClipboardManager,
    owner_hwnd: usize,
) -> Option<(u64, String)> {
    ensure_app_meta_loaded_from_disk(mgr.data_dir());
    let settings = mgr.get_settings();
    if !settings.enabled {
        return None;
    }

    let (source_app, _source_exe_path) = resolve_clipboard_source_app();
    if t3k_clipboard::is_excluded_process_name(&source_app, &settings.excluded_apps) {
        return None;
    }

    let fmts = registered_formats();
    let mut session = ScopedClipboardSession::new_win32();
    if !session.open(owner_hwnd, 3, 15, None) {
        return None;
    }

    if is_clipboard_sensitive_locked(fmts) {
        return None;
    }

    let (format_order, summary) = enumerate_clipboard_formats_locked(fmts);
    let decision = decide_clipboard_capture_policy(
        &format_order,
        &summary,
        &source_app,
        settings.capture_images,
        settings.capture_files,
        fmts.png,
        fmts.pin_meta,
    );
    let max_img_bytes = (settings.max_image_mb.clamp(1, 64) as usize) * 1024 * 1024;

    match decision {
        ClipboardCaptureDecision::CaptureFiles => {
            let paths = crate::runtime_inbound::read_clipboard_drop_paths_locked()?;
            drop(session);
            let (id, _) = mgr.ingest_files(&paths, &source_app);
            if id != 0 && mgr.paste_queue().is_recording_fast() {
                let _ = mgr.enqueue_history_ids(&[id], true);
            }
            (id != 0).then_some((id, source_app))
        }
        ClipboardCaptureDecision::CaptureImage => {
            let img = read_clipboard_image_png_locked(fmts.png)?;
            drop(session);
            if img.png_bytes.len() > max_img_bytes {
                return None;
            }
            let id = mgr.ingest_image_png(&img.png_bytes, img.width, img.height, &source_app, "", None);
            if id != 0 && mgr.paste_queue().is_recording_fast() {
                let _ = mgr.enqueue_history_ids(&[id], true);
            }
            (id != 0).then_some((id, source_app))
        }
        ClipboardCaptureDecision::CapturePlainTextOnly => {
            let text = read_clipboard_text_with_ansi_fallback_locked()?;
            drop(session);
            let id = mgr.ingest_text(&text, &source_app, None, None);
            if id != 0 && mgr.paste_queue().is_recording_fast() {
                let _ = mgr.enqueue_history_ids(&[id], true);
            }
            (id != 0).then_some((id, source_app))
        }
        ClipboardCaptureDecision::CaptureRichText => {
            let text = read_clipboard_text_with_ansi_fallback_locked()?;
            let html = if fmts.html != 0 {
                read_null_term_bytes_locked(fmts.html, MAX_RICH_TEXT_BYTES).filter(|raw| {
                    std::str::from_utf8(raw)
                        .ok()
                        .is_some_and(t3k_clipboard::is_valid_cf_html_payload)
                })
            } else {
                None
            };
            let rtf = if fmts.rtf != 0 {
                read_null_term_bytes_locked(fmts.rtf, MAX_RICH_TEXT_BYTES)
            } else {
                None
            };
            drop(session);
            let id = mgr.ingest_text(&text, &source_app, html.as_deref(), rtf.as_deref());
            if id != 0 && mgr.paste_queue().is_recording_fast() {
                let _ = mgr.enqueue_history_ids(&[id], true);
            }
            (id != 0).then_some((id, source_app))
        }
    }
}

/// 纯函数：构造 Win32 `CF_HDROP` (`DROPFILES` + UTF-16LE 双空终结路径列表) 原始字节块。
pub fn build_hdrop_bytes(paths: &[String]) -> Vec<u8> {
    // DROPFILES = { pFiles: u32 (20), pt: (i32, i32), fNC: i32, fWide: i32 (1) }
    let mut wide_chars: Vec<u16> = Vec::new();
    for p in paths {
        let trimmed = p.trim();
        if trimmed.is_empty() {
            continue;
        }
        wide_chars.extend(trimmed.encode_utf16());
        wide_chars.push(0);
    }
    if wide_chars.is_empty() {
        return Vec::new();
    }
    wide_chars.push(0); // 双空终止符

    let header_bytes = 20usize;
    let payload_bytes = wide_chars.len() * 2;
    let mut out = vec![0u8; header_bytes + payload_bytes];
    out[0..4].copy_from_slice(&(header_bytes as u32).to_le_bytes()); // pFiles = 20
    out[16..20].copy_from_slice(&1u32.to_le_bytes()); // fWide = TRUE
    for (idx, unit) in wide_chars.into_iter().enumerate() {
        let off = header_bytes + idx * 2;
        out[off..off + 2].copy_from_slice(&unit.to_le_bytes());
    }
    out
}

unsafe fn alloc_global_bytes(data: &[u8]) -> *mut c_void {
    if data.is_empty() {
        return std::ptr::null_mut();
    }
    let h = unsafe { GlobalAlloc(GMEM_MOVEABLE, data.len()) };
    if h.is_null() {
        return std::ptr::null_mut();
    }
    let ptr = unsafe { GlobalLock(h) };
    if ptr.is_null() {
        unsafe {
            let _ = GlobalFree(h);
        }
        return std::ptr::null_mut();
    }
    unsafe {
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr.cast::<u8>(), data.len());
        let _ = GlobalUnlock(h);
    }
    h
}

/// 写回纯文本及可选富文本 (`HTML Format` / `Rich Text Format`) 至系统剪贴板。
pub fn write_text_and_rich_to_os_clipboard(
    mgr: &ClipboardManager,
    text: &str,
    html_bytes: Option<&[u8]>,
    rtf_bytes: Option<&[u8]>,
) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let mut text_raw = Vec::with_capacity(wide.len() * 2);
    for u in wide {
        text_raw.extend_from_slice(&u.to_le_bytes());
    }
    let html_nul = html_bytes.filter(|b| !b.is_empty()).map(|b| {
        let mut v = b.to_vec();
        if v.last().copied() != Some(0) {
            v.push(0);
        }
        v
    });
    let rtf_nul = rtf_bytes.filter(|b| !b.is_empty()).map(|b| {
        let mut v = b.to_vec();
        if v.last().copied() != Some(0) {
            v.push(0);
        }
        v
    });

    let fmts = registered_formats();
    let _bypass = InternalClipboardBypassGuard::enter(mgr);
    let mut session = ScopedClipboardSession::new_win32();
    if !session.open(0, 5, 10, Some(Duration::from_millis(200))) {
        return false;
    }
    unsafe {
        let _ = EmptyClipboard();
        let mut any_ok = false;
        let h_txt = alloc_global_bytes(&text_raw);
        if !h_txt.is_null() {
            if !SetClipboardData(CF_UNICODETEXT, h_txt).is_null() {
                any_ok = true;
            } else {
                let _ = GlobalFree(h_txt);
            }
        }
        if fmts.html != 0
            && let Some(ref hb) = html_nul
        {
            let h_html = alloc_global_bytes(hb);
            if !h_html.is_null() && SetClipboardData(fmts.html, h_html).is_null() {
                let _ = GlobalFree(h_html);
            }
        }
        if fmts.rtf != 0
            && let Some(ref rb) = rtf_nul
        {
            let h_rtf = alloc_global_bytes(rb);
            if !h_rtf.is_null() && SetClipboardData(fmts.rtf, h_rtf).is_null() {
                let _ = GlobalFree(h_rtf);
            }
        }
        any_ok
    }
}

/// 写回文件列表 (`CF_HDROP`) 至系统剪贴板。
pub fn write_files_to_os_clipboard(mgr: &ClipboardManager, paths: &[String]) -> bool {
    let hdrop = build_hdrop_bytes(paths);
    if hdrop.is_empty() {
        return false;
    }
    let _bypass = InternalClipboardBypassGuard::enter(mgr);
    let mut session = ScopedClipboardSession::new_win32();
    if !session.open(0, 5, 10, Some(Duration::from_millis(200))) {
        return false;
    }
    unsafe {
        let _ = EmptyClipboard();
        let h = alloc_global_bytes(&hdrop);
        if h.is_null() {
            false
        } else if SetClipboardData(CF_HDROP, h).is_null() {
            let _ = GlobalFree(h);
            false
        } else {
            true
        }
    }
}

/// 从 24bpp Bottom-Up DIB 字节块在锁外构造 GDI `HBITMAP`（供 `CF_BITMAP` 三格式齐发）。
pub(crate) fn create_hbitmap_from_dib_24bpp(dib: &[u8]) -> *mut c_void {
    const CBM_INIT: u32 = 4;
    const DIB_RGB_COLORS: u32 = 0;
    if dib.len() <= 40 {
        return std::ptr::null_mut();
    }
    unsafe {
        let screen_dc = GetDC(std::ptr::null_mut());
        if screen_dc.is_null() {
            return std::ptr::null_mut();
        }
        let hbm = CreateDIBitmap(
            screen_dc,
            dib.as_ptr().cast::<c_void>(),
            CBM_INIT,
            dib.as_ptr().add(40).cast::<c_void>(),
            dib.as_ptr().cast::<c_void>(),
            DIB_RGB_COLORS,
        );
        let _ = ReleaseDC(std::ptr::null_mut(), screen_dc);
        hbm
    }
}

/// 写回图片（锁外预先构造 24bpp 白底 `CF_DIB` + GDI `CF_BITMAP` + 无损 `PNG`，持锁写入 `< 0.2ms`）。
pub fn write_image_png_to_os_clipboard(mgr: &ClipboardManager, png_bytes: &[u8]) -> bool {
    if png_bytes.is_empty() {
        return false;
    }
    let dib_bytes = png_bytes_to_dib_24bpp_white_bg(png_bytes);
    let pre_hbmp = dib_bytes
        .as_deref()
        .map(create_hbitmap_from_dib_24bpp)
        .unwrap_or(std::ptr::null_mut());
    let fmts = registered_formats();
    let _bypass = InternalClipboardBypassGuard::enter(mgr);
    let mut session = ScopedClipboardSession::new_win32();
    if !session.open(0, 5, 10, Some(Duration::from_millis(200))) {
        if !pre_hbmp.is_null() {
            unsafe {
                let _ = DeleteObject(pre_hbmp);
            }
        }
        return false;
    }
    unsafe {
        let _ = EmptyClipboard();
        let mut any_ok = false;
        if fmts.png != 0 {
            let h_png = alloc_global_bytes(png_bytes);
            if !h_png.is_null() {
                if !SetClipboardData(fmts.png, h_png).is_null() {
                    any_ok = true;
                } else {
                    let _ = GlobalFree(h_png);
                }
            }
        }
        if !pre_hbmp.is_null() {
            if !SetClipboardData(CF_BITMAP, pre_hbmp).is_null() {
                any_ok = true;
            } else {
                let _ = DeleteObject(pre_hbmp);
            }
        }
        if let Some(ref dib) = dib_bytes {
            let h_dib = alloc_global_bytes(dib);
            if !h_dib.is_null() {
                if !SetClipboardData(CF_DIB, h_dib).is_null() {
                    any_ok = true;
                } else {
                    let _ = GlobalFree(h_dib);
                }
            }
        }
        any_ok
    }
}

/// 根据剪贴板历史条目 JSON 全格式写回系统剪贴板（支持 `image` / `files` / `text` + `HTML`/`RTF` / `color`）。
pub fn write_history_item_to_os_clipboard(
    mgr: &ClipboardManager,
    item: &Value,
    plain_text: bool,
) -> bool {
    let kind = item.get("kind").and_then(Value::as_str).unwrap_or("text");
    let blobs_dir = mgr.blobs_dir();

    match kind {
        "image" => {
            let rel = item
                .get("imageFile")
                .or_else(|| item.get("imagePath"))
                .or_else(|| item.get("blobFile"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            if rel.is_empty() {
                return false;
            }
            let full = resolve_blob_path(&blobs_dir, rel);
            let Ok(bytes) = std::fs::read(&full) else {
                return false;
            };
            write_image_png_to_os_clipboard(mgr, &bytes)
        }
        "files" => {
            let raw = item
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| item.get("preview").and_then(Value::as_str))
                .unwrap_or("");
            let paths: Vec<String> = raw
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect();
            if paths.is_empty() {
                return false;
            }
            if plain_text {
                write_text_and_rich_to_os_clipboard(mgr, &paths.join("\n"), None, None)
            } else {
                write_files_to_os_clipboard(mgr, &paths)
            }
        }
        _ => {
            let text = item
                .get("text")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| item.get("preview").and_then(Value::as_str))
                .or_else(|| item.get("colorHex").and_then(Value::as_str))
                .unwrap_or("");
            if text.is_empty() {
                return false;
            }
            let html = if !plain_text {
                item.get("htmlFile")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .and_then(|rel| std::fs::read(resolve_blob_path(&blobs_dir, rel)).ok())
            } else {
                None
            };
            let rtf = if !plain_text {
                item.get("rtfFile")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .and_then(|rel| std::fs::read(resolve_blob_path(&blobs_dir, rel)).ok())
            } else {
                None
            };
            write_text_and_rich_to_os_clipboard(mgr, text, html.as_deref(), rtf.as_deref())
        }
    }
}

pub fn resolve_blob_path(blobs_dir: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        blobs_dir.join(p)
    }
}

/// 发送一次带内部标记 `TAG_INTERNAL_KB` 与真实硬件扫描码的 `Ctrl+V`（真实采样并释放物理残留 `Alt`/`Shift`/`Win`）。
pub fn send_ctrl_v_once() {
    let live_mods = crate::clipboard_win32_focus::ModifierKeySnapshot::sample_live();
    let mut inputs = crate::clipboard_win32_focus::build_modifier_release_inputs(
        live_mods,
        false,
        false,
        true,
        TAG_INTERNAL_KB,
    );
    inputs.extend(crate::clipboard_win32_focus::build_ctrl_v_only_inputs(
        TAG_INTERNAL_KB,
    ));
    unsafe {
        let _ = SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

/// 发送一次带内部标记 `TAG_INTERNAL_KB` 的 `Tab` 键（供粘贴队列自动连填使用）。
pub fn send_tab_once() {
    let make_key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_TAB,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: TAG_INTERNAL_KB,
            },
        },
    };
    let seq = [make_key(KEYBD_EVENT_FLAGS(0)), make_key(KEYEVENTF_KEYUP)];
    unsafe {
        let _ = SendInput(&seq, std::mem::size_of::<INPUT>() as i32);
    }
}

pub fn schedule_synthetic_ctrl_v_paste(delay_ms: u64, restore_target_hwnd: isize) {
    let _ = delay_ms;
    crate::clipboard_win32_focus::schedule_synthetic_ctrl_v_paste_v2(
        restore_target_hwnd,
        restore_target_hwnd != 0,
        None,
    );
}

/// 判定目标进程是否为多进程 Chromium / Electron / WebView 宿主（覆盖 Chrome/Edge/Cursor/Antigravity/Claude 等 25 款宿主）。
pub fn is_multiprocess_web_host_exe(exe_name: &str) -> bool {
    matches!(
        normalize_process_key(exe_name).as_str(),
        "chrome.exe"
            | "msedge.exe"
            | "brave.exe"
            | "opera.exe"
            | "vivaldi.exe"
            | "arc.exe"
            | "firefox.exe"
            | "code.exe"
            | "code - insiders.exe"
            | "cursor.exe"
            | "windsurf.exe"
            | "antigravity.exe"
            | "claude.exe"
            | "trae.exe"
            | "zed.exe"
            | "wechat.exe"
            | "weixin.exe"
            | "qq.exe"
            | "feishu.exe"
            | "lark.exe"
            | "dingtalk.exe"
            | "slack.exe"
            | "discord.exe"
            | "notion.exe"
            | "obsidian.exe"
            | "figma.exe"
            | "ms-teams.exe"
            | "teams.exe"
            | "telegram.exe"
            | "electron.exe"
    )
}

pub fn is_terminal_host_exe(exe_name: &str) -> bool {
    crate::clipboard_ui_bridge::smart_drop_paste::classify_terminal_paste_target("", exe_name)
        .is_terminal()
}

pub(crate) fn send_segmented_desktop_click(screen_x: i32, screen_y: i32) {
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);

    let norm_x = ((screen_x - vx) as f64) * 65535.0 / ((vw - 1).max(1) as f64);
    let norm_y = ((screen_y - vy) as f64) * 65535.0 / ((vh - 1).max(1) as f64);
    let abs_x = norm_x.round().clamp(0.0, 65535.0) as i32;
    let abs_y = norm_y.round().clamp(0.0, 65535.0) as i32;

    let emit = |flag: MOUSE_EVENT_FLAGS| {
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: abs_x,
                    dy: abs_y,
                    mouseData: 0,
                    dwFlags: flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    time: 0,
                    dwExtraInfo: TAG_INTERNAL_MOUSE,
                },
            },
        };
        unsafe {
            let _ = SendInput(&[input], std::mem::size_of::<INPUT>() as i32);
        }
    };

    emit(MOUSEEVENTF_MOVE);
    thread::sleep(Duration::from_millis(10));
    emit(MOUSEEVENTF_LEFTDOWN);
    thread::sleep(Duration::from_millis(14));
    emit(MOUSEEVENTF_LEFTUP);
}

/// 智能落点粘贴异步执行器（向后兼容入口，内部统一路由至五步确定性管线 `smart_drop_paste::schedule_smart_drop_paste_v2`）。
pub fn schedule_smart_drop_paste(
    target_root_hwnd: isize,
    drop_x: i32,
    drop_y: i32,
    source_clipboard_hwnd: isize,
) {
    crate::clipboard_ui_bridge::smart_drop_paste::schedule_smart_drop_paste_v2(
        crate::clipboard_ui_bridge::smart_drop_paste::SmartDropPasteRequest {
            target_root_hwnd,
            drop_x,
            drop_y,
            source_clipboard_hwnd,
            terminal_kind: crate::clipboard_ui_bridge::smart_drop_paste::TerminalPasteKind::NotTerminal,
            is_multiprocess_web_host: false,
            preserve_inline_edit: false,
            keep_open_restore_topmost: false,
            wait_source_hidden: false,
            target_is_higher_il: false,
            keyboard_hook: None,
        },
    );
}

/// 在资源管理器中打开目录并高亮选中文件（目录直接打开）。
pub fn open_folder_and_select(path_str: &str) -> bool {
    let trimmed = path_str.trim();
    if trimmed.is_empty() {
        return false;
    }
    let p = Path::new(trimmed);
    let verb = to_wide_null("open");
    if p.is_dir() {
        let file = to_wide_null(trimmed);
        let rc = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        return rc > 32;
    }
    let explorer = to_wide_null("explorer.exe");
    let params = if p.exists() {
        to_wide_null(&format!("/select,\"{trimmed}\""))
    } else if let Some(parent) = p.parent().filter(|par| par.is_dir()) {
        to_wide_null(&format!("\"{}\"", parent.display()))
    } else {
        return false;
    };
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            explorer.as_ptr(),
            params.as_ptr(),
            std::ptr::null(),
            1,
        )
    };
    rc > 32
}

/// 图片打开策略：尊重系统默认关联，若未关联或关联本身即内置看图器则直接走降权内置看图器。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageOpenStrategy {
    BuiltinPicasaViewer,
    SystemDefaultAssociation,
}

/// 依据扩展名系统默认关联可执行文件路径决定看图策略（纯函数，1:1 对齐 `v1.7.25`）。
pub fn resolve_image_open_strategy(
    associated_exe: Option<&str>,
    picasa_exe_name: &str,
) -> ImageOpenStrategy {
    let Some(raw) = associated_exe else {
        return ImageOpenStrategy::BuiltinPicasaViewer;
    };
    let trimmed = raw.trim().trim_matches('"');
    if trimmed.is_empty() {
        return ImageOpenStrategy::BuiltinPicasaViewer;
    }
    let matches_picasa = Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(picasa_exe_name));
    if matches_picasa {
        ImageOpenStrategy::BuiltinPicasaViewer
    } else {
        ImageOpenStrategy::SystemDefaultAssociation
    }
}

/// 同步兜底入口：使用同目录内置看图器 (`Tools3000_Picasa_Viewer.exe`) 或系统关联看图器打开图片文件。
pub fn open_image_in_viewer(image_path: &Path) -> bool {
    if !image_path.is_file() {
        return false;
    }
    if let Ok(cur_exe) = std::env::current_exe()
        && let Some(dir) = cur_exe.parent()
    {
        let viewer = dir.join(crate::managed_registry::EXE_VIEWER);
        if viewer.is_file()
            && std::process::Command::new(&viewer)
                .arg(image_path)
                .spawn()
                .is_ok()
        {
            return true;
        }
    }
    crate::rpc_domains::search_shell::open_path_via_system_shell_demoted(
        &image_path.to_string_lossy(),
    )
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transparent_png_to_24bpp_white_bg_dib_composites_cleanly() {
        // 2x2 RGBA：左上纯红不透明，右上半透蓝(a=128)，左下全透明(a=0)，右下纯黑不透明
        let rgba: Vec<u8> = vec![
            255, 0, 0, 255, // (0, 0)
            0, 0, 255, 128, // (1, 0)
            0, 255, 0, 0, // (0, 1) -> 透明 -> 白底 (255,255,255)
            0, 0, 0, 255, // (1, 1) -> 黑底
        ];
        let png_bytes = encode_rgba_to_png(2, 2, &rgba).expect("encode png");
        let dib = png_bytes_to_dib_24bpp_white_bg(&png_bytes).expect("png -> dib");

        // Header checks: 40B, 2x2 bottom-up, 24bpp
        assert_eq!(u32::from_le_bytes(dib[0..4].try_into().unwrap()), 40);
        assert_eq!(i32::from_le_bytes(dib[4..8].try_into().unwrap()), 2);
        assert_eq!(i32::from_le_bytes(dib[8..12].try_into().unwrap()), 2);
        assert_eq!(u16::from_le_bytes(dib[14..16].try_into().unwrap()), 24);
        // 2px * 3B = 6B -> 4B aligned stride = 8B; total pixels = 16B
        assert_eq!(dib.len(), 40 + 16);

        // Bottom row (y=0 in DIB = row 1 in RGBA): (0,1) transparent -> white (255,255,255); (1,1) black (0,0,0)
        let row0 = &dib[40..48];
        assert_eq!(&row0[0..3], &[255, 255, 255]);
        assert_eq!(&row0[3..6], &[0, 0, 0]);

        // Top row (y=1 in DIB = row 0 in RGBA): (0,0) red BGR=(0,0,255); (1,0) half blue over white
        let row1 = &dib[48..56];
        assert_eq!(&row1[0..3], &[0, 0, 255]);
        assert!(row1[3] >= 250 && row1[4] >= 120 && row1[5] >= 120);
    }

    #[test]
    fn dib_bytes_to_png_roundtrip_handles_32bpp_alpha_and_24bpp() {
        // 构造 2x1 32bpp bottom-up DIB：左侧全透明 (0,0,0,0)，右侧不透明红 (B=0,G=0,R=255,A=255)
        let mut dib = vec![0u8; 40 + 8];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&2i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib[40..44].copy_from_slice(&[0, 0, 0, 0]);
        dib[44..48].copy_from_slice(&[0, 0, 255, 255]);

        let out = dib_bytes_to_png_white_bg(&dib).expect("32bpp dib -> png");
        assert_eq!((out.width, out.height), (2, 1));
        let (w, h, rgba) = decode_png_to_rgba(&out.png_bytes).expect("decode back");
        assert_eq!((w, h), (2, 1));
        // 左侧透明像素已白底合成，杜绝黑底
        assert_eq!(&rgba[0..4], &[255, 255, 255, 255]);
        assert_eq!(&rgba[4..8], &[255, 0, 0, 255]);
    }

    #[test]
    fn build_hdrop_bytes_encodes_dropfiles_wide_double_null() {
        let hdrop = build_hdrop_bytes(&[
            "C:\\Users\\demo\\a.png".to_string(),
            "D:\\docs\\report.pdf".to_string(),
        ]);
        assert_eq!(u32::from_le_bytes(hdrop[0..4].try_into().unwrap()), 20);
        assert_eq!(u32::from_le_bytes(hdrop[16..20].try_into().unwrap()), 1);
        let units: Vec<u16> = hdrop[20..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        // 结尾必须是双空 0, 0
        assert_eq!(&units[units.len() - 2..], &[0u16, 0u16]);
        let decoded = String::from_utf16_lossy(&units);
        assert!(decoded.contains("C:\\Users\\demo\\a.png\0D:\\docs\\report.pdf\0\0"));
    }

    #[test]
    fn multiprocess_web_host_matcher_covers_25_plus_key_apps() {
        for exe in [
            "chrome.exe",
            "msedge.exe",
            "Cursor.exe",
            "Antigravity.exe",
            "Claude.exe",
            "Code.exe",
            "WeChat.exe",
            "QQ.exe",
            "Feishu.exe",
            "Notion.exe",
            "Obsidian.exe",
            "Slack.exe",
            "Discord.exe",
            "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
        ] {
            assert!(
                is_multiprocess_web_host_exe(exe),
                "expected web host match for {exe}"
            );
        }
        assert!(!is_multiprocess_web_host_exe("notepad.exe"));
        assert!(is_terminal_host_exe("WindowsTerminal.exe"));
    }
}
