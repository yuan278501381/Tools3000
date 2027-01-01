//! SuperPanel 呼出上下文采集与智能推荐载荷构造（`P0-01`）。
//!
//! 职责：
//! 1. 在不干扰前景焦点的前提下，非破坏性采集前台进程、窗口标题、焦点可编辑状态、光标坐标、
//!    当前剪贴板文本/文件列表/位图标记；
//! 2. 调用 `superpanel.recommend` 生成带 `context`、`contextKind`、`contextPreview` 与 `actions`
//!    的完整面板载荷；
//! 3. 缓存最近一次 `DetectedContextSnapshot` 供后续动作执行上下文复用。

use std::ffi::c_void;
use std::path::Path;
use std::sync::{OnceLock, RwLock};

use serde_json::{Value, json};
use t3k_actions::{ActionContextKind, DetectedContextSnapshot, classify_context};
use t3k_clipboard::ScopedClipboardSession;
use t3k_extension_sdk::RpcRequest;

use super::super::runtime_wiring::P1RuntimeCoordinator;

const CF_BITMAP: u32 = 2;
const CF_DIB: u32 = 8;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const MAX_PREVIEW_CHARS: usize = 2_048;

static LAST_SUPERPANEL_CONTEXT: OnceLock<RwLock<DetectedContextSnapshot>> = OnceLock::new();

fn context_cache() -> &'static RwLock<DetectedContextSnapshot> {
    LAST_SUPERPANEL_CONTEXT.get_or_init(|| RwLock::new(DetectedContextSnapshot::default()))
}

pub(crate) fn last_captured_context() -> DetectedContextSnapshot {
    context_cache()
        .read()
        .map(|g| g.clone())
        .unwrap_or_default()
}

#[cfg(windows)]
fn sample_clipboard_snapshot_readonly(owner_hwnd: usize) -> (String, Vec<String>, bool) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn IsClipboardFormatAvailable(format: u32) -> i32;
        fn GetClipboardData(uFormat: u32) -> *mut c_void;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(hMem: *mut c_void) -> i32;
        fn GlobalSize(hMem: *mut c_void) -> usize;
    }
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn DragQueryFileW(hDrop: *mut c_void, iFile: u32, lpszFile: *mut u16, cch: u32) -> u32;
    }

    let has_text = unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT) } != 0;
    let has_drop = unsafe { IsClipboardFormatAvailable(CF_HDROP) } != 0;
    let has_image = unsafe { IsClipboardFormatAvailable(CF_DIB) } != 0
        || unsafe { IsClipboardFormatAvailable(CF_BITMAP) } != 0;
    if !has_text && !has_drop {
        return (String::new(), Vec::new(), has_image);
    }

    let mut session = ScopedClipboardSession::new_win32();
    if !session.open(owner_hwnd, 2, 5, None) {
        return (String::new(), Vec::new(), has_image);
    }

    let mut clip_text = String::new();
    if has_text {
        let h = unsafe { GetClipboardData(CF_UNICODETEXT) };
        if !h.is_null() {
            let ptr = unsafe { GlobalLock(h) } as *const u16;
            let bytes = unsafe { GlobalSize(h) };
            if !ptr.is_null() && bytes >= 2 {
                let max_u16 = (bytes / 2).min(MAX_PREVIEW_CHARS + 1);
                let slice = unsafe { std::slice::from_raw_parts(ptr, max_u16) };
                let nul = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
                clip_text = String::from_utf16_lossy(&slice[..nul]);
            }
            if !ptr.is_null() {
                unsafe {
                    let _ = GlobalUnlock(h);
                }
            }
        }
    }

    let mut files = Vec::new();
    if has_drop {
        let h = unsafe { GetClipboardData(CF_HDROP) };
        if !h.is_null() {
            let count = unsafe { DragQueryFileW(h, 0xFFFF_FFFF, std::ptr::null_mut(), 0) };
            for idx in 0..count.min(32) {
                let len = unsafe { DragQueryFileW(h, idx, std::ptr::null_mut(), 0) };
                if len > 0 && len < 4096 {
                    let mut buf = vec![0u16; (len as usize) + 1];
                    let got = unsafe { DragQueryFileW(h, idx, buf.as_mut_ptr(), len + 1) };
                    if got > 0 {
                        let s = String::from_utf16_lossy(&buf[..got as usize]);
                        if !s.trim().is_empty() {
                            files.push(s);
                        }
                    }
                }
            }
        }
    }

    (clip_text, files, has_image)
}

#[cfg(not(windows))]
fn sample_clipboard_snapshot_readonly(_owner_hwnd: usize) -> (String, Vec<String>, bool) {
    (String::new(), Vec::new(), false)
}

fn query_foreground_window_meta() -> (String, String, bool, i32, i32) {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{MAX_PATH, POINT};
        use windows::Win32::System::Threading::{
            OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
            QueryFullProcessImageNameW,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            GUITHREADINFO, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo,
            GetWindowTextW, GetWindowThreadProcessId,
        };
        use windows::core::PWSTR;

        let mut pt = POINT::default();
        let _ = unsafe { GetCursorPos(&mut pt) };
        let fg = unsafe { GetForegroundWindow() };
        if fg.0.is_null() {
            return (String::new(), String::new(), false, pt.x, pt.y);
        }

        let mut title_buf = [0u16; 256];
        let title_len = unsafe { GetWindowTextW(fg, &mut title_buf) }.max(0) as usize;
        let title = String::from_utf16_lossy(&title_buf[..title_len.min(title_buf.len())]);

        let mut pid = 0u32;
        let tid = unsafe { GetWindowThreadProcessId(fg, Some(&mut pid)) };

        let mut process_name = String::new();
        if pid != 0
            && let Ok(h_proc) = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }
        {
            let mut path_buf = vec![0u16; MAX_PATH as usize];
            let mut len = path_buf.len() as u32;
            if unsafe {
                QueryFullProcessImageNameW(
                    h_proc,
                    PROCESS_NAME_WIN32,
                    PWSTR(path_buf.as_mut_ptr()),
                    &mut len,
                )
            }
            .is_ok()
            {
                let full = String::from_utf16_lossy(&path_buf[..len as usize]);
                process_name = Path::new(&full)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&full)
                    .to_string();
            }
            let _ = unsafe { windows::Win32::Foundation::CloseHandle(h_proc) };
        }

        let mut gti = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        let has_caret = tid != 0 && unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_ok()
            && !gti.hwndCaret.0.is_null();

        (process_name, title, has_caret, pt.x, pt.y)
    }
    #[cfg(not(windows))]
    {
        (String::new(), String::new(), false, 0, 0)
    }
}

/// 采集当前桌面上下文并请求 `superpanel.recommend`，返回直接可推往 P2 `superpanel.show` 的载荷。
pub(crate) fn capture_and_recommend_superpanel_payload(
    coord: &P1RuntimeCoordinator,
    source_name: &str,
) -> Value {
    let (fg_proc, fg_title, is_editable, cx, cy) = query_foreground_window_meta();
    let (clip_text, selected_files, has_clip_img) =
        sample_clipboard_snapshot_readonly(coord.bound_hwnd_raw() as usize);
    let selected_text =
        super::selection_translate::probe_uia_selected_text_at(cx, cy).unwrap_or_default();

    let mut snap = DetectedContextSnapshot {
        kind: ActionContextKind::General,
        selected_text,
        selected_files,
        clipboard_text: clip_text,
        has_clipboard_image: has_clip_img,
        foreground_process: fg_proc,
        foreground_title: fg_title,
        is_editable_focus: is_editable,
        cursor_x: cx,
        cursor_y: cy,
    };
    snap.kind = classify_context(&snap);

    if let Ok(mut guard) = context_cache().write() {
        *guard = snap.clone();
    }

    let ui_lang = coord
        .config_store()
        .get_value("/general/language")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "zh".to_string());
    let is_zh = ui_lang.to_ascii_lowercase().starts_with("zh");

    let resp = coord.bridge().dispatch_sync(RpcRequest {
        method: "superpanel.recommend".to_string(),
        trace_id: "hk-superpanel".to_string(),
        payload: json!({
            "context": snap,
            "isChineseUi": is_zh,
            "query": "",
        }),
    });

    if resp.ok
        && let Some(mut data) = resp.data
        && let Some(obj) = data.as_object_mut()
    {
        obj.insert("source".to_string(), json!(source_name));
        obj.entry("context".to_string()).or_insert_with(|| json!(snap));
        return data;
    }

    json!({
        "source": source_name,
        "context": snap,
        "contextKind": snap.kind,
        "actions": [],
    })
}
