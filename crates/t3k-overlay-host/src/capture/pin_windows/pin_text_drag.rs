//! 屏幕贴图文本双轨动态拖出引擎、文件容器感知与跨 IL 无损剪贴板粘贴兜底 (`pin_windows/pin_text_drag.rs`)。
//!
//! 1:1 复刻 `main:src/capture/PinOleDragDrop.h` (commit `55c99ee1`)：
//! - `should_use_text_dual_track_drag`：存在源纯文本、无二次标注且未处于译图态时走文本双轨；
//! - `is_file_container_window` / `PinTextDataObject`：落点感知动态格式协商——
//!   - 悬停资源管理器/桌面 (`SHELLDLL_DefView`)/17 款第三方文件管理器与归档窗时，仅暴露 `CF_HDROP` 并惰性落盘 UTF-8 无 BOM `.txt`；
//!   - 悬停微信/QQ/编辑器等非文件容器时，仅暴露 `CF_UNICODETEXT` + `CF_TEXT` (`CP_ACP`)，严禁暴露 `CF_HDROP` 防微信误发 `.txt` 附件；
//!   - 悬停浏览器或 AI IDE 非 URL 文本区时返回空枚举集防网页文件遮罩，松手无缝跌落高权限 P1 第二引擎无损粘贴；
//! - `dispatch_pin_smart_drop_paste_fallback`：优先经 `OverlayIpcClient::notify_host("pin.smartDropPasteFallback", ...)`
//!   委派 High-IL P1 执行无损剪贴板备份/恢复 + 五步聚焦点击粘贴；离线单机态提供本地无损备份/恢复兜底。

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde_json::json;
use t3k_capture_pin::PinFileNamingPolicy;
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::{
    CloseHandle, DATA_S_SAMEFORMATETC, DRAGDROP_S_DROP, DV_E_DVASPECT, DV_E_FORMATETC, DV_E_LINDEX,
    DV_E_TYMED, E_INVALIDARG, E_NOTIMPL, E_OUTOFMEMORY, E_POINTER, ERROR_ACCESS_DENIED,
    GetLastError, GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, OLE_E_ADVISENOTSUPPORTED, POINT, RECT,
    S_FALSE, S_OK, WPARAM,
};
use windows::Win32::Globalization::{CP_ACP, WideCharToMultiByte};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows::Win32::System::Com::{
    DATADIR_GET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject, IDataObject_Impl,
    IEnumFORMATETC, IEnumFORMATETC_Impl, IEnumSTATDATA, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::{CF_HDROP, CF_TEXT, CF_UNICODETEXT};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAP_VIRTUAL_KEY_TYPE, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE,
    MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, MapVirtualKeyW, SendInput, VIRTUAL_KEY, VK_CONTROL,
    VK_INSERT, VK_LBUTTON, VK_LWIN, VK_MENU, VK_RBUTTON, VK_RCONTROL, VK_RMENU, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::Shell::DROPFILES;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, FindWindowExW, GA_ROOT, GUITHREADINFO, GetAncestor,
    GetClassNameW, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetParent,
    GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId, HTCAPTION, HTCLIENT, HTNOWHERE,
    HTTRANSPARENT, IsChild, IsWindow, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_SWAPBUTTON,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SMTO_ABORTIFHUNG, SMTO_BLOCK, SendMessageTimeoutW,
    SetForegroundWindow, WM_NCHITTEST, WindowFromPoint,
};
use windows::core::{BOOL, HRESULT, PWSTR, Ref, implement};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::now_epoch_ms;

const MAX_TEXT_DRAG_STEM_CODEPOINTS: usize = 48;
const MAX_CLIPBOARD_BACKUP_BYTES_PER_FORMAT: usize = 32 * 1024 * 1024;
const INTERNAL_MOUSE_INJECTED_TAG: usize = 0x5433_4B52;
const INTERNAL_KB_INJECTED_TAG: usize = 0x5433_4B42;
const SECURITY_MANDATORY_MEDIUM_RID: u32 = 0x2000;
const CF_OEMTEXT_U32: u32 = 7;
const CF_DIB_U32: u32 = 8;
const CF_LOCALE_U32: u32 = 16;
const CF_DIBV5_U32: u32 = 17;

/// 文本双轨外部落点安全解析结果
#[derive(Debug, Clone, Default)]
pub struct SafePinDropTarget {
    pub root_hwnd_raw: isize,
    pub in_client_area: bool,
    pub is_terminal: bool,
    pub terminal_kind: u8,
    pub is_web_host: bool,
    pub preserve_native_edit: bool,
    pub target_is_higher_il: bool,
    pub target_pid: u32,
    pub target_exe_lower: String,
}

/// 纯策略：判定当前贴图是否应走文本双轨智能拖出
#[inline]
pub const fn should_use_text_dual_track_drag(
    has_pinned_source_text: bool,
    has_markup_elements: bool,
    is_showing_translation: bool,
) -> bool {
    has_pinned_source_text && !has_markup_elements && !is_showing_translation
}

/// 纯策略：识别原生文本编辑子控件类名（如桌面/资源管理器 F2 重命名 Edit 框）
pub fn is_inline_text_edit_child_class(cls: &str) -> bool {
    cls.eq_ignore_ascii_case("Edit")
        || cls.eq_ignore_ascii_case("RichEdit20W")
        || cls.eq_ignore_ascii_case("RichEdit20A")
        || cls.eq_ignore_ascii_case("RICHEDIT50W")
        || cls.eq_ignore_ascii_case("RichEdit50W")
        || cls.eq_ignore_ascii_case("RichEditD2DPT")
        || cls.eq_ignore_ascii_case("Scintilla")
        || cls.eq_ignore_ascii_case("DirectUIEdit")
}

fn is_desktop_shell_root_class(cls: &str) -> bool {
    cls.eq_ignore_ascii_case("Progman") || cls.eq_ignore_ascii_case("WorkerW")
}

fn is_shell_taskbar_or_chrome_class(cls: &str) -> bool {
    cls.eq_ignore_ascii_case("Shell_TrayWnd")
        || cls.eq_ignore_ascii_case("Shell_SecondaryTrayWnd")
        || cls.eq_ignore_ascii_case("NotifyIconOverflowWindow")
        || cls.eq_ignore_ascii_case("TopLevelWindowForOverflowXamlIsland")
        || cls.eq_ignore_ascii_case("Windows.UI.Core.CoreWindow")
}

pub(crate) fn is_browser_process_exe_lower(exe_lower: &str) -> bool {
    matches!(
        exe_lower,
        "chrome.exe"
            | "msedge.exe"
            | "brave.exe"
            | "vivaldi.exe"
            | "arc.exe"
            | "opera.exe"
            | "firefox.exe"
            | "zen.exe"
            | "waterfox.exe"
    )
}

pub(crate) fn is_single_http_url_text(raw: &str) -> bool {
    let s = raw.trim();
    if s.len() < 10 || s.len() > 2048 {
        return false;
    }
    if s.bytes()
        .any(|b| b <= 0x20 || b == b'"' || b == b'<' || b == b'>')
    {
        return false;
    }
    let lower = s.to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://")
}

/// 与剪贴板一致的浏览器/AI IDE 纯文本 OLE 绕过判定（防网页「将文件拖放到此处」遮罩与 Electron 外层空吞）
pub fn should_bypass_ole_text_drop_for_pin_host(exe_lower: &str, single_http_url: bool) -> bool {
    if is_browser_process_exe_lower(exe_lower) {
        return true;
    }
    if single_http_url {
        return false;
    }
    matches!(
        exe_lower,
        "antigravity.exe"
            | "cursor.exe"
            | "windsurf.exe"
            | "trae.exe"
            | "zed.exe"
            | "claude.exe"
            | "chatgpt.exe"
            | "doubao.exe"
            | "kimi.exe"
            | "yuanbao.exe"
            | "cherry-studio.exe"
            | "chatbox.exe"
            | "clash party.exe"
            | "clash-verge.exe"
            | "flclash.exe"
            | "mihomo-party.exe"
    )
}

/// 纯策略：1:1 对齐 `main:isFileContainerWindow`，识别资源管理器、桌面 (`SHELLDLL_DefView`) 与 18 款文件/归档管理器
pub fn is_file_container_window(
    class_name: &str,
    exe_lower: &str,
    is_desktop_shell_with_def_view: bool,
) -> bool {
    if is_desktop_shell_with_def_view && is_desktop_shell_root_class(class_name) {
        return true;
    }
    if class_name.eq_ignore_ascii_case("CabinetWClass")
        || class_name.eq_ignore_ascii_case("ExploreWClass")
        || class_name.eq_ignore_ascii_case("dopus.lister")
        || class_name.eq_ignore_ascii_case("TTOTAL_CMD")
        || class_name.eq_ignore_ascii_case("WinRarWindow")
    {
        return true;
    }
    if class_name.eq_ignore_ascii_case("FM")
        && (exe_lower.is_empty() || exe_lower.eq_ignore_ascii_case("7zfm.exe"))
    {
        return true;
    }
    matches!(
        exe_lower,
        "dopus.exe"
            | "totalcmd.exe"
            | "totalcmd64.exe"
            | "files.exe"
            | "onecommander.exe"
            | "xyplorer.exe"
            | "q-dir.exe"
            | "q-dir_x64.exe"
            | "freecommander.exe"
            | "freecommanderxe.exe"
            | "listary.exe"
            | "7zfm.exe"
            | "winrar.exe"
            | "bandizip.exe"
            | "doublecmd.exe"
            | "multicommander.exe"
            | "peazip.exe"
            | "explorer++.exe"
    )
}

/// 纯策略：分类贴图落点终端粘贴热键 (`0=NotTerminal/CtrlV`, `1=CtrlShiftV`, `2=LegacyCtrlV`, `3=ShiftInsert`)
pub fn classify_pin_terminal_paste_kind(root_class: &str, exe_lower: &str) -> (u8, bool) {
    if root_class.eq_ignore_ascii_case("CASCADIA_HOSTING_WINDOW_CLASS")
        || root_class.eq_ignore_ascii_case("org.wezfurlong.wezterm")
        || root_class.eq_ignore_ascii_case("WarpTerminal")
        || matches!(
            exe_lower,
            "windowsterminal.exe"
                | "wt.exe"
                | "openconsole.exe"
                | "wezterm-gui.exe"
                | "alacritty.exe"
                | "kitty.exe"
                | "warp.exe"
                | "tabby.exe"
                | "hyper.exe"
                | "rio.exe"
                | "ghostty.exe"
                | "windterm.exe"
        )
    {
        return (1, true);
    }
    if root_class.eq_ignore_ascii_case("mintty")
        || root_class.eq_ignore_ascii_case("PuTTY")
        || matches!(
            exe_lower,
            "mintty.exe" | "putty.exe" | "xshell.exe" | "mobaxterm.exe"
        )
    {
        return (3, true);
    }
    if root_class.eq_ignore_ascii_case("ConsoleWindowClass")
        || root_class.eq_ignore_ascii_case("VirtualConsoleClass")
        || matches!(
            exe_lower,
            "conhost.exe"
                | "cmd.exe"
                | "powershell.exe"
                | "pwsh.exe"
                | "conemu64.exe"
                | "conemu.exe"
        )
    {
        return (2, true);
    }
    (0, false)
}

/// 纯策略：判定贴图拖出结束时是否应触发高权限智能落点粘贴兜底（兼顾跨 UIPI 异常返回与防双次粘贴铁律）
#[allow(clippy::too_many_arguments)]
pub const fn should_engage_pin_drop_paste_fallback(
    drag_hr: i32,
    effect_nonzero: bool,
    cancelled_by_user: bool,
    effective_released_button: bool,
    ole_consumed_by_target: bool,
    is_over_file_container: bool,
    is_safe_external_client: bool,
    target_is_higher_il: bool,
) -> bool {
    if cancelled_by_user || !effective_released_button {
        return false;
    }
    if is_over_file_container || !is_safe_external_client {
        return false;
    }
    if !target_is_higher_il
        && drag_hr == DRAGDROP_S_DROP.0
        && (effect_nonzero || ole_consumed_by_target)
    {
        return false;
    }
    true
}

fn truncate_utf8_codepoints(s: &str, max_cp: usize) -> String {
    s.chars().take(max_cp).collect()
}

fn is_windows_reserved_stem(stem: &str) -> bool {
    let base = stem.split('.').next().unwrap_or(stem);
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

/// 纯策略：为文本贴图 `.txt` 拖出提取安全文件名主干（优先自定义备注 > 首行非空白正文，最大 48 码点）
pub fn derive_text_drag_file_stem_utf8(text: &str, preferred_note_utf8: &str) -> String {
    let finalize = |raw: String, max_cp: usize| -> String {
        if raw.is_empty() {
            return String::new();
        }
        let mut s = truncate_utf8_codepoints(&raw, max_cp);
        s = s.trim_matches(|c| matches!(c, ' ' | '.' | '_')).to_string();
        if s.is_empty() {
            return String::new();
        }
        if is_windows_reserved_stem(&s) {
            s.push('_');
        }
        s
    };

    let safe_note = PinFileNamingPolicy::sanitize_note_for_filename(preferred_note_utf8);
    if !safe_note.is_empty() {
        return finalize(safe_note, PinFileNamingPolicy::MAX_FILENAME_CODEPOINTS);
    }

    let first_non_empty = text
        .lines()
        .map(|ln| ln.trim_matches(|c: char| c.is_whitespace() || c == '\u{3000}'))
        .find(|ln| !ln.is_empty())
        .unwrap_or("");
    if first_non_empty.is_empty() {
        return String::new();
    }
    let safe_line = PinFileNamingPolicy::sanitize_note_for_filename(first_non_empty);
    finalize(safe_line, MAX_TEXT_DRAG_STEM_CODEPOINTS)
}

/// 写出 UTF-8 无 BOM 文本拖出文件至 `%TEMP%\Tools3000\DragOut\t_<ts>_<seq>\<stem>.txt`
pub fn write_temp_pin_text_drag_file(
    text: &str,
    preferred_note_utf8: &str,
) -> Result<PathBuf, String> {
    if text.is_empty() {
        return Err("empty text for pin drag out".to_string());
    }
    let root = super::drag_out::resolve_drag_out_root_dir_pub()?;
    super::drag_out::cleanup_stale_drag_out_entries_pub(&root);
    let seq = super::drag_out::next_drag_temp_seq_pub();
    let sub_dir = root.join(format!("t_{}_{}", now_epoch_ms(), seq));
    std::fs::create_dir_all(&sub_dir).map_err(|e| format!("create text drag dir failed: {e}"))?;
    let stem = derive_text_drag_file_stem_utf8(text, preferred_note_utf8);
    let final_stem = if stem.is_empty() {
        "Tools3000_PinText".to_string()
    } else {
        stem
    };
    let out_path = sub_dir.join(format!("{final_stem}.txt"));
    t3k_system::fs_atomic::atomic_write_bytes(&out_path, text.as_bytes(), false)
        .map_err(|e| format!("write temp text drag file failed: {e}"))?;
    Ok(out_path)
}

/// 使用 Win32 `WideCharToMultiByte(CP_ACP)` 正确编码系统 ANSI `CF_TEXT`（含 NUL 终止符）
pub fn encode_text_to_system_acp_nul(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() {
        return Some(vec![0u8]);
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    let needed = unsafe {
        WideCharToMultiByte(CP_ACP, 0, &wide, None, windows::core::PCSTR::null(), None)
    };
    if needed <= 0 {
        return None;
    }
    let mut ansi = vec![0u8; needed as usize + 1];
    let written = unsafe {
        WideCharToMultiByte(
            CP_ACP,
            0,
            &wide,
            Some(&mut ansi[..needed as usize]),
            windows::core::PCSTR::null(),
            None,
        )
    };
    if written <= 0 {
        return None;
    }
    ansi.truncate(written as usize);
    ansi.push(0);
    Some(ansi)
}

pub(crate) fn query_window_class_name(hwnd: HWND) -> String {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return String::new();
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

pub(crate) fn query_process_exe_lower(hwnd: HWND) -> String {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return String::new();
    }
    let mut pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return String::new();
    }
    let Ok(hproc) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            hproc,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok()
    };
    unsafe {
        let _ = CloseHandle(hproc);
    }
    if !ok || len == 0 {
        return String::new();
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    Path::new(&full)
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default()
}

fn query_token_integrity_rid(token: HANDLE) -> Option<u32> {
    let mut needed = 0u32;
    let _ = unsafe { GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut needed) };
    if needed == 0 || needed > 4096 {
        return None;
    }
    let mut buf = vec![0u8; needed as usize];
    if unsafe {
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr().cast::<c_void>()),
            needed,
            &mut needed,
        )
    }
    .is_err()
    {
        return None;
    }
    let label = unsafe { &*(buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()) };
    if label.Label.Sid.0.is_null() {
        return None;
    }
    let cnt = unsafe { GetSidSubAuthorityCount(label.Label.Sid) };
    if cnt.is_null() || unsafe { *cnt } == 0 {
        return None;
    }
    let idx = u32::from(unsafe { *cnt } - 1);
    let rid = unsafe { GetSidSubAuthority(label.Label.Sid, idx) };
    (!rid.is_null()).then(|| unsafe { *rid })
}

fn current_process_integrity_rid() -> u32 {
    static CUR_RID: OnceLock<u32> = OnceLock::new();
    *CUR_RID.get_or_init(|| {
        let mut token = HANDLE::default();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_ok() {
            let rid = query_token_integrity_rid(token).unwrap_or(SECURITY_MANDATORY_MEDIUM_RID);
            unsafe {
                let _ = CloseHandle(token);
            }
            rid
        } else {
            SECURITY_MANDATORY_MEDIUM_RID
        }
    })
}

pub(crate) fn is_target_higher_integrity_than_current(hwnd: HWND) -> bool {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return false;
    }
    let mut pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let cur = current_process_integrity_rid();
    let Ok(hproc) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return unsafe { GetLastError() } == ERROR_ACCESS_DENIED
            && cur <= SECURITY_MANDATORY_MEDIUM_RID;
    };
    let mut token = HANDLE::default();
    let higher = if unsafe { OpenProcessToken(hproc, TOKEN_QUERY, &mut token) }.is_ok() {
        let rid = query_token_integrity_rid(token).unwrap_or(cur);
        unsafe {
            let _ = CloseHandle(token);
        }
        rid > cur
    } else {
        let err = unsafe { GetLastError() };
        err == ERROR_ACCESS_DENIED && cur <= SECURITY_MANDATORY_MEDIUM_RID
    };
    unsafe {
        let _ = CloseHandle(hproc);
    }
    higher
}

fn is_point_near_rect_px(pt: POINT, rc: RECT, pad: i32) -> bool {
    rc.right > rc.left
        && rc.bottom > rc.top
        && pt.x >= rc.left - pad
        && pt.x <= rc.right + pad
        && pt.y >= rc.top - pad
        && pt.y <= rc.bottom + pad
}

fn window_dpi_scale(hwnd: HWND) -> f32 {
    // dpi-ssot: external Explorer HWND physical rect hit-test padding
    let dpi = unsafe { GetDpiForWindow(hwnd) };
    if dpi == 0 {
        1.0
    } else {
        (dpi as f32 / 96.0).clamp(1.0, 4.0)
    }
}

fn is_desktop_actively_renaming_at_point(desktop_root: HWND, screen_pt: POINT) -> bool {
    if desktop_root.0.is_null() || !unsafe { IsWindow(Some(desktop_root)).as_bool() } {
        return false;
    }
    let tid = unsafe { GetWindowThreadProcessId(desktop_root, None) };
    if tid == 0 {
        return false;
    }
    let mut gti = GUITHREADINFO {
        cbSize: core::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_err()
        || gti.hwndFocus.0.is_null()
        || !unsafe { IsWindow(Some(gti.hwndFocus)).as_bool() }
    {
        return false;
    }
    if !is_inline_text_edit_child_class(&query_window_class_name(gti.hwndFocus)) {
        return false;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(gti.hwndFocus, &mut rc) }.is_err() {
        return false;
    }
    let pad = (18.0 * window_dpi_scale(desktop_root)).round() as i32;
    is_point_near_rect_px(screen_pt, rc, pad)
}

fn has_desktop_def_view_shell_layer(hit: HWND, root: HWND, screen_pt: POINT) -> bool {
    if root.0.is_null() || !unsafe { IsWindow(Some(root)).as_bool() } {
        return false;
    }
    if !is_desktop_shell_root_class(&query_window_class_name(root)) {
        return false;
    }
    if is_desktop_actively_renaming_at_point(root, screen_pt) {
        return false;
    }
    let mut walk = hit;
    for _ in 0..6 {
        if walk.0.is_null() || !unsafe { IsWindow(Some(walk)).as_bool() } {
            break;
        }
        if query_window_class_name(walk).eq_ignore_ascii_case("SHELLDLL_DefView") {
            return true;
        }
        if walk == root {
            break;
        }
        walk = unsafe { GetParent(walk) }.unwrap_or(HWND(core::ptr::null_mut()));
    }
    unsafe { FindWindowExW(Some(root), None, windows::core::w!("SHELLDLL_DefView"), None) }.is_ok()
}

pub(crate) fn is_point_over_file_container_window(
    screen_pt: POINT,
    source_pin_hwnd: HWND,
) -> bool {
    let hit = unsafe { WindowFromPoint(screen_pt) };
    if hit.0.is_null() || !unsafe { IsWindow(Some(hit)).as_bool() } {
        return false;
    }
    let mut root = unsafe { GetAncestor(hit, GA_ROOT) };
    if root.0.is_null() {
        root = hit;
    }
    if !source_pin_hwnd.0.is_null()
        && (hit == source_pin_hwnd
            || root == source_pin_hwnd
            || unsafe { IsChild(source_pin_hwnd, hit).as_bool() })
    {
        return false;
    }
    if is_inline_text_edit_child_class(&query_window_class_name(hit)) {
        return false;
    }
    let root_cls = query_window_class_name(root);
    if is_shell_taskbar_or_chrome_class(&root_cls) {
        return false;
    }
    let has_def_view = has_desktop_def_view_shell_layer(hit, root, screen_pt);
    let exe_lower = query_process_exe_lower(root);
    is_file_container_window(&root_cls, &exe_lower, has_def_view)
}

#[inline]
fn pack_screen_pt_lparam(pt: POINT) -> LPARAM {
    let ux = (pt.x.clamp(-32768, 32767) as i16) as u16 as u32;
    let uy = (pt.y.clamp(-32768, 32767) as i16) as u16 as u32;
    LPARAM((ux | (uy << 16)) as isize)
}

fn is_safe_pin_client_hit_test(hit_code: isize, deep_inside_body: bool) -> bool {
    match hit_code as i32 {
        v if v == HTCLIENT as i32 => true,
        v if v == HTCAPTION as i32 || v == HTTRANSPARENT || v == HTNOWHERE as i32 => {
            deep_inside_body
        }
        _ => false,
    }
}

/// 4 重落点安全过滤：排除自身/同进程浮层、任务栏、桌面空白（放行 F2 重命名）、7px 边框与右上 `150x42*dpi` 窗控禁区
pub fn resolve_safe_external_pin_drop_target(
    screen_pt: POINT,
    source_pin_hwnd: HWND,
    exclude_file_containers: bool,
) -> SafePinDropTarget {
    let mut out = SafePinDropTarget::default();
    let hit = unsafe { WindowFromPoint(screen_pt) };
    if hit.0.is_null() || !unsafe { IsWindow(Some(hit)).as_bool() } {
        return out;
    }
    let mut root = unsafe { GetAncestor(hit, GA_ROOT) };
    if root.0.is_null() {
        root = hit;
    }
    if !source_pin_hwnd.0.is_null()
        && (hit == source_pin_hwnd
            || root == source_pin_hwnd
            || unsafe { IsChild(source_pin_hwnd, hit).as_bool() })
    {
        return out;
    }
    let mut target_pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(root, Some(&mut target_pid));
    }
    if target_pid == 0 || target_pid == std::process::id() {
        return out;
    }

    let root_cls = query_window_class_name(root);
    if is_shell_taskbar_or_chrome_class(&root_cls) {
        return out;
    }

    let hit_cls = query_window_class_name(hit);
    let hit_native_edit = is_inline_text_edit_child_class(&hit_cls);

    if is_desktop_shell_root_class(&root_cls) {
        if hit_native_edit || is_desktop_actively_renaming_at_point(root, screen_pt) {
            out.root_hwnd_raw = root.0 as isize;
            out.in_client_area = true;
            out.preserve_native_edit = true;
            out.target_pid = target_pid;
        }
        return out;
    }

    let exe_lower = query_process_exe_lower(root);
    if exclude_file_containers && !hit_native_edit && is_file_container_window(&root_cls, &exe_lower, false)
    {
        return out;
    }

    out.root_hwnd_raw = root.0 as isize;
    out.target_pid = target_pid;
    out.target_exe_lower = exe_lower.clone();
    out.target_is_higher_il = is_target_higher_integrity_than_current(root);
    let (tk, is_term) = classify_pin_terminal_paste_kind(&root_cls, &exe_lower);
    out.terminal_kind = tk;
    out.is_terminal = is_term;

    let is_chromium = root_cls.eq_ignore_ascii_case("Chrome_WidgetWin_1");
    let is_mozilla = root_cls.eq_ignore_ascii_case("MozillaWindowClass");
    out.is_web_host = is_chromium || is_mozilla || is_browser_process_exe_lower(&exe_lower);

    if hit_native_edit {
        out.in_client_area = true;
        out.preserve_native_edit = unsafe { GetForegroundWindow() == root };
        return out;
    }

    let mut rc = RECT::default();
    if unsafe { GetWindowRect(root, &mut rc) }.is_err() {
        return out;
    }
    let dpi = window_dpi_scale(root);
    let edge_margin = (7.0 * dpi).round() as i32;
    let top_bar_guard = ((if out.is_web_host { 40.0 } else { 38.0 }) * dpi).round() as i32;
    let win_btns_w = (150.0 * dpi).round() as i32;
    let win_btns_h = (42.0 * dpi).round() as i32;

    let inside_outer = screen_pt.x > rc.left + edge_margin
        && screen_pt.x < rc.right - edge_margin
        && screen_pt.y > rc.top + edge_margin
        && screen_pt.y < rc.bottom - edge_margin;
    let in_top_right = screen_pt.x >= rc.right - win_btns_w && screen_pt.y <= rc.top + win_btns_h;
    if !inside_outer || in_top_right {
        return out;
    }

    let deep_inside = screen_pt.y > rc.top + top_bar_guard;
    if (is_chromium || is_mozilla) && deep_inside {
        out.in_client_area = true;
        return out;
    }

    let query_target = if hit != root
        && !hit_cls.eq_ignore_ascii_case("DRAG_BAR_WINDOW_CLASS")
        && !hit_cls.eq_ignore_ascii_case("NonClientIslandWindow")
    {
        hit
    } else {
        root
    };
    let mut hit_test: usize = HTCLIENT as usize;
    let res = unsafe {
        SendMessageTimeoutW(
            query_target,
            WM_NCHITTEST,
            WPARAM(0),
            pack_screen_pt_lparam(screen_pt),
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            80,
            Some(&mut hit_test),
        )
    };
    out.in_client_area = if res.0 != 0 {
        is_safe_pin_client_hit_test(hit_test as isize, deep_inside)
    } else {
        deep_inside
    };
    out
}

// ── PinTextDataObject：落点感知动态格式协商 COM IDataObject ────────────────────────

pub type FileContainerProbeFn = Arc<dyn Fn() -> bool + Send + Sync>;

#[implement(IEnumFORMATETC)]
struct PinTextFormatEnumerator {
    formats: Vec<u16>,
    index: AtomicUsize,
}

impl IEnumFORMATETC_Impl for PinTextFormatEnumerator_Impl {
    fn Next(&self, celt: u32, rgelt: *mut FORMATETC, pceltfetched: *mut u32) -> HRESULT {
        if rgelt.is_null() {
            return E_POINTER;
        }
        let mut fetched = 0u32;
        while fetched < celt {
            let cur = self.index.load(Ordering::Acquire);
            if cur >= self.formats.len() {
                break;
            }
            self.index.store(cur + 1, Ordering::Release);
            let fmt = FORMATETC {
                cfFormat: self.formats[cur],
                ptd: core::ptr::null_mut(),
                dwAspect: DVASPECT_CONTENT.0,
                lindex: -1,
                tymed: TYMED_HGLOBAL.0 as u32,
            };
            unsafe {
                rgelt.add(fetched as usize).write(fmt);
            }
            fetched += 1;
        }
        if !pceltfetched.is_null() {
            unsafe {
                *pceltfetched = fetched;
            }
        }
        if fetched == celt { S_OK } else { S_FALSE }
    }

    fn Skip(&self, celt: u32) -> windows::core::Result<()> {
        let cur = self.index.load(Ordering::Acquire);
        let next = cur.saturating_add(celt as usize);
        if next <= self.formats.len() {
            self.index.store(next, Ordering::Release);
            Ok(())
        } else {
            self.index.store(self.formats.len(), Ordering::Release);
            Err(windows::core::Error::from(S_FALSE))
        }
    }

    fn Reset(&self) -> windows::core::Result<()> {
        self.index.store(0, Ordering::Release);
        Ok(())
    }

    fn Clone(&self) -> windows::core::Result<IEnumFORMATETC> {
        Ok(PinTextFormatEnumerator {
            formats: self.formats.clone(),
            index: AtomicUsize::new(self.index.load(Ordering::Acquire)),
        }
        .into())
    }
}

pub(crate) struct PinTextDataTracker {
    pub ole_text_read: AtomicBool,
    pub ole_file_read: AtomicBool,
    pub last_read_pid: AtomicU32,
}

impl PinTextDataTracker {
    pub fn new() -> Self {
        Self {
            ole_text_read: AtomicBool::new(false),
            ole_file_read: AtomicBool::new(false),
            last_read_pid: AtomicU32::new(0),
        }
    }

    pub fn any_read_for_pid(&self, target_pid: u32) -> bool {
        if !self.ole_text_read.load(Ordering::Acquire)
            && !self.ole_file_read.load(Ordering::Acquire)
        {
            return false;
        }
        let last = self.last_read_pid.load(Ordering::Acquire);
        target_pid == 0 || last == 0 || last == target_pid
    }
}

#[implement(IDataObject)]
pub(crate) struct PinTextDataObject {
    text: String,
    preferred_note_utf8: String,
    source_pin_hwnd_raw: isize,
    is_single_url: bool,
    file_container_probe: Option<FileContainerProbeFn>,
    lazy_temp_txt: Mutex<Option<PathBuf>>,
    tracker: Arc<PinTextDataTracker>,
}

impl PinTextDataObject {
    pub(crate) fn new(
        text: String,
        preferred_note_utf8: String,
        source_pin_hwnd: HWND,
        file_container_probe: Option<FileContainerProbeFn>,
        tracker: Arc<PinTextDataTracker>,
    ) -> Self {
        let is_single_url = is_single_http_url_text(&text);
        Self {
            text,
            preferred_note_utf8,
            source_pin_hwnd_raw: source_pin_hwnd.0 as isize,
            is_single_url,
            file_container_probe,
            lazy_temp_txt: Mutex::new(None),
            tracker,
        }
    }

    fn is_over_file_container_now(&self) -> bool {
        if let Some(ref probe) = self.file_container_probe {
            return probe();
        }
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return false;
        }
        is_point_over_file_container_window(pt, HWND(self.source_pin_hwnd_raw as *mut c_void))
    }

    fn cursor_context(&self) -> (bool, bool, u32) {
        if self.file_container_probe.is_some() {
            return (false, false, 0);
        }
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_err() {
            return (false, false, 0);
        }
        let hit = unsafe { WindowFromPoint(pt) };
        if hit.0.is_null() || !unsafe { IsWindow(Some(hit)).as_bool() } {
            return (false, false, 0);
        }
        let mut root = unsafe { GetAncestor(hit, GA_ROOT) };
        if root.0.is_null() {
            root = hit;
        }
        let src = HWND(self.source_pin_hwnd_raw as *mut c_void);
        if !src.0.is_null()
            && (hit == src || root == src || unsafe { IsChild(src, hit).as_bool() })
        {
            return (true, false, 0);
        }
        let mut pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(root, Some(&mut pid));
        }
        let exe = query_process_exe_lower(root);
        let bypass = !exe.is_empty()
            && should_bypass_ole_text_drop_for_pin_host(&exe, self.is_single_url);
        (false, bypass, pid)
    }

    fn ensure_temp_txt_file(&self) -> Option<PathBuf> {
        let mut g = self.lazy_temp_txt.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(ref p) = *g {
            return Some(p.clone());
        }
        let created = write_temp_pin_text_drag_file(&self.text, &self.preferred_note_utf8).ok()?;
        *g = Some(created.clone());
        Some(created)
    }

    fn validate(&self, pformatetc: *const FORMATETC, over_file_container: bool, bypass_text: bool) -> HRESULT {
        if pformatetc.is_null() {
            return E_INVALIDARG;
        }
        let fmt = unsafe { &*pformatetc };
        if fmt.dwAspect != DVASPECT_CONTENT.0 && fmt.dwAspect != 0 {
            return DV_E_DVASPECT;
        }
        if fmt.lindex != -1 && fmt.lindex != 0 {
            return DV_E_LINDEX;
        }
        if (fmt.tymed & (TYMED_HGLOBAL.0 as u32)) == 0 {
            return DV_E_TYMED;
        }
        if over_file_container {
            return if fmt.cfFormat == CF_HDROP.0 {
                S_OK
            } else {
                DV_E_FORMATETC
            };
        }
        if bypass_text {
            return DV_E_FORMATETC;
        }
        if fmt.cfFormat == CF_UNICODETEXT.0 || fmt.cfFormat == CF_TEXT.0 {
            S_OK
        } else {
            DV_E_FORMATETC
        }
    }
}

fn alloc_share_hglobal_copy(bytes: &[u8]) -> Result<HGLOBAL, HRESULT> {
    let h = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len().max(1)) }
        .map_err(|_| E_OUTOFMEMORY)?;
    let ptr = unsafe { GlobalLock(h) };
    if ptr.is_null() {
        unsafe {
            let _ = GlobalFree(Some(h));
        }
        return Err(E_OUTOFMEMORY);
    }
    unsafe {
        core::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
        let _ = GlobalUnlock(h);
    }
    Ok(h)
}

fn build_hdrop_bytes_for_single_file(path: &Path) -> Vec<u8> {
    let header_size = core::mem::size_of::<DROPFILES>();
    let mut wide: Vec<u16> = OsStr::new(path).encode_wide().collect();
    wide.push(0);
    wide.push(0);
    let mut out = vec![0u8; header_size + wide.len() * 2];
    let df = DROPFILES {
        pFiles: header_size as u32,
        pt: POINT { x: 0, y: 0 },
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    unsafe {
        core::ptr::copy_nonoverlapping(
            (&df as *const DROPFILES).cast::<u8>(),
            out.as_mut_ptr(),
            header_size,
        );
        core::ptr::copy_nonoverlapping(
            wide.as_ptr().cast::<u8>(),
            out[header_size..].as_mut_ptr(),
            wide.len() * 2,
        );
    }
    out
}

impl IDataObject_Impl for PinTextDataObject_Impl {
    fn GetData(&self, pformatetc: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        let over_fc = self.is_over_file_container_now();
        let (on_self, bypass_text, pid) = self.cursor_context();
        let hr = self.validate(pformatetc, over_fc, bypass_text && !over_fc);
        if hr.is_err() {
            return Err(windows::core::Error::from(hr));
        }
        let cf = unsafe { (*pformatetc).cfFormat };
        let hglobal = if cf == CF_HDROP.0 {
            let path = self
                .ensure_temp_txt_file()
                .ok_or_else(|| windows::core::Error::from(DV_E_FORMATETC))?;
            let bytes = build_hdrop_bytes_for_single_file(&path);
            let h = alloc_share_hglobal_copy(&bytes).map_err(windows::core::Error::from)?;
            if !on_self {
                self.tracker.ole_file_read.store(true, Ordering::Release);
                if pid != 0 {
                    self.tracker.last_read_pid.store(pid, Ordering::Release);
                }
            }
            h
        } else if cf == CF_UNICODETEXT.0 {
            let wide: Vec<u16> = self.text.encode_utf16().chain(core::iter::once(0)).collect();
            let raw = unsafe {
                core::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2)
            };
            let h = alloc_share_hglobal_copy(raw).map_err(windows::core::Error::from)?;
            if !on_self && !bypass_text {
                self.tracker.ole_text_read.store(true, Ordering::Release);
                if pid != 0 {
                    self.tracker.last_read_pid.store(pid, Ordering::Release);
                }
            }
            h
        } else if cf == CF_TEXT.0 {
            let ansi = encode_text_to_system_acp_nul(&self.text)
                .ok_or_else(|| windows::core::Error::from(DV_E_FORMATETC))?;
            let h = alloc_share_hglobal_copy(&ansi).map_err(windows::core::Error::from)?;
            if !on_self && !bypass_text {
                self.tracker.ole_text_read.store(true, Ordering::Release);
                if pid != 0 {
                    self.tracker.last_read_pid.store(pid, Ordering::Release);
                }
            }
            h
        } else {
            return Err(windows::core::Error::from(DV_E_FORMATETC));
        };

        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: hglobal },
            pUnkForRelease: core::mem::ManuallyDrop::new(None),
        })
    }

    fn GetDataHere(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *mut STGMEDIUM,
    ) -> windows::core::Result<()> {
        Err(windows::core::Error::from(E_NOTIMPL))
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
        let over_fc = self.is_over_file_container_now();
        let (_, bypass_text, _) = self.cursor_context();
        self.validate(pformatetc, over_fc, bypass_text && !over_fc)
    }

    fn GetCanonicalFormatEtc(
        &self,
        pformatectin: *const FORMATETC,
        pformatetcout: *mut FORMATETC,
    ) -> HRESULT {
        if pformatetcout.is_null() {
            return E_INVALIDARG;
        }
        if !pformatectin.is_null() {
            unsafe {
                *pformatetcout = *pformatectin;
            }
        }
        unsafe {
            (*pformatetcout).ptd = core::ptr::null_mut();
        }
        DATA_S_SAMEFORMATETC
    }

    fn SetData(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *const STGMEDIUM,
        _frelease: BOOL,
    ) -> windows::core::Result<()> {
        Err(windows::core::Error::from(E_NOTIMPL))
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> windows::core::Result<IEnumFORMATETC> {
        if dwdirection != DATADIR_GET.0 as u32 {
            return Err(windows::core::Error::from(E_NOTIMPL));
        }
        let over_fc = self.is_over_file_container_now();
        let (_, bypass_text, _) = self.cursor_context();
        let formats = if over_fc {
            vec![CF_HDROP.0]
        } else if bypass_text {
            Vec::new()
        } else {
            vec![CF_UNICODETEXT.0, CF_TEXT.0]
        };
        Ok(PinTextFormatEnumerator {
            formats,
            index: AtomicUsize::new(0),
        }
        .into())
    }

    fn DAdvise(
        &self,
        _pformatetc: *const FORMATETC,
        _advf: u32,
        _padvsink: Ref<'_, IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(windows::core::Error::from(OLE_E_ADVISENOTSUPPORTED))
    }

    fn DUnadvise(&self, _dwconnection: u32) -> windows::core::Result<()> {
        Err(windows::core::Error::from(OLE_E_ADVISENOTSUPPORTED))
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(windows::core::Error::from(OLE_E_ADVISENOTSUPPORTED))
    }
}

// ── 跨 IL 智能落点粘贴兜底调度（优先高权限 P1 IPC，离线态本地无损备份/恢复） ──────────────

pub(crate) enum PinFallbackPayload {
    Text(String),
    ImagePath(PathBuf),
}

pub(crate) fn dispatch_pin_smart_drop_paste_fallback(
    payload: PinFallbackPayload,
    target: SafePinDropTarget,
    drop_pt: POINT,
    source_pin_hwnd: HWND,
    triggered_by_right_button: bool,
) {
    if target.root_hwnd_raw == 0 || !target.in_client_area {
        return;
    }
    // 1. 优先委派高权限 P1 执行（彻底打通 P3/P1 跨 IL 权限壁垒，并借助 InternalClipboardBypassGuard 0 污染历史）
    if OverlayIpcClient::global().has_pipe_session() {
        let mut msg = json!({
            "targetRootHwnd": target.root_hwnd_raw as i64,
            "sourcePinHwnd": source_pin_hwnd.0 as isize as i64,
            "dropX": drop_pt.x,
            "dropY": drop_pt.y,
            "rightButton": triggered_by_right_button,
            "terminalKind": target.terminal_kind,
            "isWebHost": target.is_web_host,
            "preserveInlineEdit": target.preserve_native_edit,
        });
        match payload {
            PinFallbackPayload::Text(ref t) => {
                msg["kind"] = json!("text");
                msg["text"] = json!(t);
            }
            PinFallbackPayload::ImagePath(ref p) => {
                msg["kind"] = json!("image");
                msg["imagePath"] = json!(p.to_string_lossy());
            }
        }
        if OverlayIpcClient::global().notify_host("pin.smartDropPasteFallback", msg) {
            t3k_info!(
                "PinOleDragDrop: 已委派高权限 P1 执行无损智能落点粘贴兜底 ({}, {}, target={})",
                drop_pt.x,
                drop_pt.y,
                target.target_exe_lower
            );
            return;
        }
    }

    // 2. 无 P1 管道（独立运行态）时执行本地无损剪贴板备份/恢复兜底（仅文本安全兜底）
    if let PinFallbackPayload::Text(text) = payload {
        dispatch_local_text_drop_paste_fallback_async(
            text,
            target,
            drop_pt,
            triggered_by_right_button,
        );
    }
}

struct LocalClipboardBackup {
    format: u32,
    bytes: Vec<u8>,
}

fn is_safe_local_backup_format(fmt: u32) -> bool {
    if matches!(
        fmt,
        1 | 7 | 8 | 13 | 15 | 16 | 17 // CF_TEXT / OEM / DIB / UNICODE / HDROP / LOCALE / DIBV5
    ) || matches!(fmt, CF_OEMTEXT_U32 | CF_DIB_U32 | CF_LOCALE_U32 | CF_DIBV5_U32)
    {
        return true;
    }
    static HTML_FMT: OnceLock<u32> = OnceLock::new();
    static RTF_FMT: OnceLock<u32> = OnceLock::new();
    static PNG_FMT: OnceLock<u32> = OnceLock::new();
    let html = *HTML_FMT.get_or_init(|| unsafe {
        RegisterClipboardFormatW(windows::core::w!("HTML Format"))
    });
    let rtf = *RTF_FMT.get_or_init(|| unsafe {
        RegisterClipboardFormatW(windows::core::w!("Rich Text Format"))
    });
    let png = *PNG_FMT.get_or_init(|| unsafe { RegisterClipboardFormatW(windows::core::w!("PNG")) });
    (html != 0 && fmt == html) || (rtf != 0 && fmt == rtf) || (png != 0 && fmt == png)
}

fn set_local_privacy_flags_locked() {
    static EXCLUDE: OnceLock<u32> = OnceLock::new();
    static NO_HIST: OnceLock<u32> = OnceLock::new();
    let f1 = *EXCLUDE.get_or_init(|| unsafe {
        RegisterClipboardFormatW(windows::core::w!(
            "ExcludeClipboardContentFromMonitorProcessing"
        ))
    });
    let f2 = *NO_HIST.get_or_init(|| unsafe {
        RegisterClipboardFormatW(windows::core::w!("CanIncludeInClipboardHistory"))
    });
    for fmt in [f1, f2] {
        if fmt != 0
            && let Ok(h) = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4) }
            && unsafe { SetClipboardData(fmt, Some(HANDLE(h.0))) }.is_err()
        {
            unsafe {
                let _ = GlobalFree(Some(h));
            }
        }
    }
}

fn open_clipboard_retry() -> bool {
    for _ in 0..8 {
        if unsafe { OpenClipboard(None) }.is_ok() {
            return true;
        }
        thread::sleep(Duration::from_millis(12));
    }
    false
}

fn dispatch_local_text_drop_paste_fallback_async(
    text: String,
    target: SafePinDropTarget,
    drop_pt: POINT,
    right_button: bool,
) {
    let _ = thread::Builder::new()
        .name("t3k-pin-text-fallback".to_string())
        .spawn(move || {
            let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) != 0 };
            let release_vk = if right_button {
                if swapped { VK_LBUTTON } else { VK_RBUTTON }
            } else if swapped {
                VK_RBUTTON
            } else {
                VK_LBUTTON
            };
            for _ in 0..10 {
                if (unsafe { GetAsyncKeyState(i32::from(release_vk.0)) } as u16 & 0x8000) == 0 {
                    break;
                }
                thread::sleep(Duration::from_millis(8));
            }
            let target_hwnd = HWND(target.root_hwnd_raw as *mut c_void);
            if !unsafe { IsWindow(Some(target_hwnd)).as_bool() } {
                return;
            }
            if !open_clipboard_retry() {
                t3k_warn!("PinOleDragDrop: 本地兜底跳过（剪贴板繁忙）");
                return;
            }
            let mut backup = Vec::new();
            let mut had_prior = false;
            let mut fmt = 0u32;
            loop {
                fmt = unsafe { EnumClipboardFormats(fmt) };
                if fmt == 0 {
                    break;
                }
                had_prior = true;
                if !is_safe_local_backup_format(fmt) {
                    continue;
                }
                if let Ok(hdata) = unsafe { GetClipboardData(fmt) } {
                    let hmem = HGLOBAL(hdata.0);
                    let sz = unsafe { GlobalSize(hmem) };
                    if sz > 0 && sz <= MAX_CLIPBOARD_BACKUP_BYTES_PER_FORMAT {
                        let ptr = unsafe { GlobalLock(hmem) };
                        if !ptr.is_null() {
                            let bytes = unsafe { core::slice::from_raw_parts(ptr.cast::<u8>(), sz) }.to_vec();
                            backup.push(LocalClipboardBackup { format: fmt, bytes });
                            let _ = unsafe { GlobalUnlock(hmem) };
                        }
                    }
                }
            }
            let wrote_ok = if unsafe { EmptyClipboard() }.is_ok() {
                let wide: Vec<u16> = text.encode_utf16().chain(core::iter::once(0)).collect();
                let raw = unsafe {
                    core::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2)
                };
                match alloc_share_hglobal_copy(raw) {
                    Ok(h) => {
                        if unsafe { SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(h.0))) }.is_ok() {
                            set_local_privacy_flags_locked();
                            true
                        } else {
                            unsafe {
                                let _ = GlobalFree(Some(h));
                            }
                            false
                        }
                    }
                    Err(_) => false,
                }
            } else {
                false
            };
            let _ = unsafe { CloseClipboard() };
            if !wrote_ok {
                return;
            }
            let seq_after = unsafe { GetClipboardSequenceNumber() };

            if unsafe { GetForegroundWindow() != target_hwnd } {
                unsafe {
                    let _ = AllowSetForegroundWindow(ASFW_ANY);
                    let _ = SetForegroundWindow(target_hwnd);
                }
                for _ in 0..18 {
                    if unsafe { GetForegroundWindow() == target_hwnd } {
                        break;
                    }
                    thread::sleep(Duration::from_millis(10));
                }
                thread::sleep(Duration::from_millis(28));
            } else if target.is_web_host && !target.preserve_native_edit {
                thread::sleep(Duration::from_millis(28));
            }

            if !target.is_terminal && !target.preserve_native_edit {
                send_local_fallback_click(drop_pt);
                thread::sleep(Duration::from_millis(if target.is_web_host { 105 } else { 45 }));
            } else {
                thread::sleep(Duration::from_millis(24));
            }

            let fg_now = unsafe { GetForegroundWindow() };
            let mut fg_pid = 0u32;
            if !fg_now.0.is_null() {
                unsafe {
                    let _ = GetWindowThreadProcessId(fg_now, Some(&mut fg_pid));
                }
            }
            if fg_pid != 0 && fg_pid != std::process::id() {
                send_local_terminal_paste(target.terminal_kind);
                thread::sleep(Duration::from_millis(180));
            }

            if seq_after != 0 && unsafe { GetClipboardSequenceNumber() } == seq_after && open_clipboard_retry() {
                if unsafe { GetClipboardSequenceNumber() } == seq_after && unsafe { EmptyClipboard() }.is_ok() {
                    if had_prior {
                        for entry in &backup {
                            if let Ok(h) = alloc_share_hglobal_copy(&entry.bytes)
                                && unsafe { SetClipboardData(entry.format, Some(HANDLE(h.0))) }.is_err()
                            {
                                unsafe {
                                    let _ = GlobalFree(Some(h));
                                }
                            }
                        }
                    }
                    set_local_privacy_flags_locked();
                }
                let _ = unsafe { CloseClipboard() };
            }
        });
}

fn send_local_fallback_click(pt: POINT) {
    let vx = unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) };
    let vy = unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) };
    let vw = unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) }.max(1);
    let vh = unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) }.max(1);
    let abs_x = (((pt.x - vx) as f64) * 65535.0 / ((vw - 1).max(1) as f64))
        .round()
        .clamp(0.0, 65535.0) as i32;
    let abs_y = (((pt.y - vy) as f64) * 65535.0 / ((vh - 1).max(1) as f64))
        .round()
        .clamp(0.0, 65535.0) as i32;
    let emit = |flag: MOUSE_EVENT_FLAGS| {
        let inp = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: abs_x,
                    dy: abs_y,
                    mouseData: 0,
                    dwFlags: flag | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
                    time: 0,
                    dwExtraInfo: INTERNAL_MOUSE_INJECTED_TAG,
                },
            },
        };
        unsafe {
            let _ = SendInput(&[inp], core::mem::size_of::<INPUT>() as i32);
        }
    };
    emit(MOUSEEVENTF_MOVE);
    thread::sleep(Duration::from_millis(10));
    emit(MOUSEEVENTF_LEFTDOWN);
    thread::sleep(Duration::from_millis(14));
    emit(MOUSEEVENTF_LEFTUP);
}

fn send_local_terminal_paste(terminal_kind: u8) {
    let mut inputs = Vec::with_capacity(12);
    let push_key = |v: &mut Vec<INPUT>, vk: u16, flags: KEYBD_EVENT_FLAGS| {
        let scan = unsafe { MapVirtualKeyW(u32::from(vk), MAP_VIRTUAL_KEY_TYPE(0)) as u16 };
        let ext = if vk == VK_INSERT.0 || vk == VK_RCONTROL.0 || vk == VK_RMENU.0 {
            flags | KEYEVENTF_EXTENDEDKEY
        } else {
            flags
        };
        v.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(vk),
                    wScan: scan,
                    dwFlags: ext,
                    time: 0,
                    dwExtraInfo: INTERNAL_KB_INJECTED_TAG,
                },
            },
        });
    };
    for vk in [VK_CONTROL, VK_MENU, VK_SHIFT, VK_LWIN, VK_RWIN] {
        if (unsafe { GetAsyncKeyState(i32::from(vk.0)) } as u16 & 0x8000) != 0 {
            push_key(&mut inputs, vk.0, KEYEVENTF_KEYUP);
        }
    }
    match terminal_kind {
        1 => {
            push_key(&mut inputs, VK_CONTROL.0, KEYBD_EVENT_FLAGS(0));
            push_key(&mut inputs, VK_SHIFT.0, KEYBD_EVENT_FLAGS(0));
            push_key(&mut inputs, b'V' as u16, KEYBD_EVENT_FLAGS(0));
            push_key(&mut inputs, b'V' as u16, KEYEVENTF_KEYUP);
            push_key(&mut inputs, VK_SHIFT.0, KEYEVENTF_KEYUP);
            push_key(&mut inputs, VK_CONTROL.0, KEYEVENTF_KEYUP);
        }
        3 => {
            push_key(&mut inputs, VK_SHIFT.0, KEYBD_EVENT_FLAGS(0));
            push_key(&mut inputs, VK_INSERT.0, KEYBD_EVENT_FLAGS(0));
            push_key(&mut inputs, VK_INSERT.0, KEYEVENTF_KEYUP);
            push_key(&mut inputs, VK_SHIFT.0, KEYEVENTF_KEYUP);
        }
        _ => {
            push_key(&mut inputs, VK_CONTROL.0, KEYBD_EVENT_FLAGS(0));
            push_key(&mut inputs, b'V' as u16, KEYBD_EVENT_FLAGS(0));
            push_key(&mut inputs, b'V' as u16, KEYEVENTF_KEYUP);
            push_key(&mut inputs, VK_CONTROL.0, KEYEVENTF_KEYUP);
        }
    }
    unsafe {
        let _ = SendInput(&inputs, core::mem::size_of::<INPUT>() as i32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_dual_track_policy_matches_main_pin_ole_drag_drop() {
        assert!(should_use_text_dual_track_drag(true, false, false));
        assert!(!should_use_text_dual_track_drag(false, false, false));
        assert!(!should_use_text_dual_track_drag(true, true, false));
        assert!(!should_use_text_dual_track_drag(true, false, true));
    }

    #[test]
    fn file_container_detection_separates_explorer_and_wechat_browser_agy() {
        assert!(is_file_container_window("CabinetWClass", "explorer.exe", false));
        assert!(is_file_container_window("Progman", "explorer.exe", true));
        assert!(!is_file_container_window("Progman", "explorer.exe", false));
        assert!(is_file_container_window("dopus.lister", "dopus.exe", false));
        assert!(is_file_container_window("TTOTAL_CMD", "totalcmd64.exe", false));
        assert!(is_file_container_window("FM", "7zfm.exe", false));
        assert!(is_file_container_window("SomeClass", "files.exe", false));

        // 微信 / AGY / Chrome 绝不误判为文件容器（杜绝拖入微信变成 .txt 附件）
        assert!(!is_file_container_window("WeChatMainWndForPC", "wechat.exe", false));
        assert!(!is_file_container_window("Chrome_WidgetWin_1", "antigravity.exe", false));
        assert!(!is_file_container_window("Chrome_WidgetWin_1", "chrome.exe", false));
    }

    #[test]
    fn pin_text_data_object_switches_formats_dynamically_by_drop_zone() {
        let over_fc = Arc::new(AtomicBool::new(false));
        let probe_flag = Arc::clone(&over_fc);
        let tracker = Arc::new(PinTextDataTracker::new());
        let data_obj: IDataObject = PinTextDataObject::new(
            "Hello Tools3000 中文".to_string(),
            "说明备注".to_string(),
            HWND(core::ptr::null_mut()),
            Some(Arc::new(move || probe_flag.load(Ordering::Acquire))),
            Arc::clone(&tracker),
        )
        .into();

        let hdrop_fmt = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: core::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let unicode_fmt = FORMATETC {
            cfFormat: CF_UNICODETEXT.0,
            ptd: core::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };

        // 1. 悬停微信/AGY/编辑器（非文件容器）：仅暴露文本，严禁暴露 CF_HDROP
        over_fc.store(false, Ordering::Release);
        assert_eq!(unsafe { data_obj.QueryGetData(&unicode_fmt) }, S_OK);
        assert_eq!(unsafe { data_obj.QueryGetData(&hdrop_fmt) }, DV_E_FORMATETC);

        // 2. 悬停资源管理器/桌面（文件容器）：仅暴露 CF_HDROP，绝不暴露纯文本
        over_fc.store(true, Ordering::Release);
        assert_eq!(unsafe { data_obj.QueryGetData(&hdrop_fmt) }, S_OK);
        assert_eq!(unsafe { data_obj.QueryGetData(&unicode_fmt) }, DV_E_FORMATETC);
    }

    #[test]
    fn text_drag_file_stem_sanitizes_reserved_names_and_prefers_note() {
        assert_eq!(derive_text_drag_file_stem_utf8("hello\nworld", "架构文档"), "架构文档");
        assert_eq!(derive_text_drag_file_stem_utf8("\n  CON  \nsecond", ""), "CON_");
        assert_eq!(
            derive_text_drag_file_stem_utf8("first line: a/b?c\nsecond", ""),
            "first line_ a_b_c"
        );
    }

    #[test]
    fn pin_drop_paste_fallback_guard_prevents_double_paste_and_rescues_cross_il() {
        // OLE 已被消费 -> 绝不二次粘贴
        assert!(!should_engage_pin_drop_paste_fallback(
            DRAGDROP_S_DROP.0,
            true,
            false,
            true,
            true,
            false,
            true,
            false
        ));
        // 文件容器 -> 绝不发 Ctrl+V
        assert!(!should_engage_pin_drop_paste_fallback(
            DRAGDROP_S_DROP.0,
            false,
            false,
            true,
            false,
            true,
            true,
            false
        ));
        // 跨 High-IL 目标被 UIPI 拦截 -> 精准兜底
        assert!(should_engage_pin_drop_paste_fallback(
            0x0004_0101u32 as i32,
            false,
            false,
            true,
            false,
            false,
            true,
            true
        ));
    }
}
