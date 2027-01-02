// ─────────────────────────────────────────────────────────────────────────────
// views/clipboard/drop_target_safety.rs — 4 重落点安全过滤、跨 UIPI 完整性探测、
// 终端粘贴热键分流与原生拖拽结果状态机（1:1 对齐 main:ClipboardNativeDrag.cpp）
// ─────────────────────────────────────────────────────────────────────────────

use std::ffi::c_void;
use std::path::Path;
use std::sync::OnceLock;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM,
};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW,
    PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongPtrW,
    GetWindowRect, GetWindowThreadProcessId, IsChild, IsWindow, IsWindowVisible,
    SendMessageTimeoutW, WindowFromPoint, GA_ROOT, GUITHREADINFO, GWL_EXSTYLE, HTBORDER,
    HTBOTTOM, HTBOTTOMLEFT, HTBOTTOMRIGHT, HTCAPTION, HTCLIENT, HTCLOSE, HTERROR, HTHELP, HTLEFT,
    HTMAXBUTTON, HTMENU, HTMINBUTTON, HTNOWHERE, HTRIGHT, HTSYSMENU, HTTOP, HTTOPLEFT, HTTOPRIGHT,
    SMTO_ABORTIFHUNG, SMTO_BLOCK, WM_NCHITTEST, WS_EX_NOACTIVATE,
};

use super::native_drag::{
    NATIVE_DRAG_STATUS_CANCELLED, NATIVE_DRAG_STATUS_DROPPED_BY_OLE,
    NATIVE_DRAG_STATUS_NEED_SMART_PASTE,
};

const GUI_CARETBLINKING_FLAG: u32 = 0x0000_0001;
const DRAGDROP_S_DROP_RAW: i32 = 0x0004_0100;
const SECURITY_MANDATORY_MEDIUM_RID: u32 = 0x2000;
const NCHITTEST_CHILD_TIMEOUT_MS: u32 = 60;
const NCHITTEST_ROOT_TIMEOUT_MS: u32 = 80;
const EDGE_MARGIN_DIP: f32 = 7.0;
const TOP_BAR_GUARD_BROWSER_DIP: f32 = 40.0;
const TOP_BAR_GUARD_DEFAULT_DIP: f32 = 38.0;
const WIN_CTRL_WIDTH_DIP: f32 = 150.0;
const WIN_CTRL_HEIGHT_DIP: f32 = 42.0;
const INLINE_EDIT_PAD_DIP: f32 = 18.0;
const SINGLE_LINE_EDIT_MAX_HEIGHT_DIP: f32 = 110.0;

/// 命令行终端 / TUI 粘贴热键分流类型（与 C++ `TerminalPasteKind` 及 P1 协议数值 1:1 对齐）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum TerminalPasteKind {
    #[default]
    NotTerminal = 0,
    ModernCtrlShiftV = 1,
    LegacyCtrlV = 2,
    ShiftInsert = 3,
}

impl TerminalPasteKind {
    #[inline]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }
}

/// 光标下落点与源剪贴板/绕过宿主的实时关系（对齐 main:CursorDropZoneRelation）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CursorDropZoneRelation {
    NormalExternal = 0,
    OverSourceSelf = 1,
    OverTextBypassHost = 2,
}

/// 窗口几何安全区间判定结果
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowRectDropGeometry {
    pub inside_outer_safe_bounds: bool,
    pub in_top_right_window_controls: bool,
    pub deep_inside_body: bool,
}

/// 窗口内活跃内联重命名 / 原生文本编辑框信息
#[derive(Debug, Clone, Copy, Default)]
pub struct ActiveInlineEditInfo {
    pub edit_hwnd_raw: isize,
    pub screen_rect: RECT,
    pub is_native_non_ole_edit: bool,
}

/// 4 重落点安全过滤完整解析结果
#[derive(Debug, Clone, Default)]
pub struct SafeDropTargetResolution {
    pub target_root_hwnd: isize,
    pub in_client_area: bool,
    pub terminal_kind: TerminalPasteKind,
    pub is_multiprocess_web_host: bool,
    pub preserve_active_inline_edit: bool,
    pub hit_native_non_ole_edit: bool,
    pub target_exe_lower: String,
    pub target_is_higher_il: bool,
    pub target_pid: u32,
}

/// 原生拖拽结果纯状态机输入（用于 100% 离线确定性单测）
#[derive(Debug, Clone, Copy)]
pub struct NativeDragOutcomeInput {
    pub drag_hr: i32,
    pub effect_nonzero: bool,
    pub cancelled_by_user: bool,
    pub released_left_in_callback: bool,
    pub watchdog_released_left: bool,
    pub primary_btn_down_after_drag: bool,
    pub has_safe_external_client_target: bool,
    pub effective_ole_retrieved: bool,
    pub target_is_higher_il: bool,
}

/// 9 款现代网页浏览器进程名判定（对齐 main:isBrowserProcessName）
pub fn is_browser_process_name(exe_lower: &str) -> bool {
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

/// 判定载荷是否为单条合法 HTTP(S) URL（不含内部空白与尖括号/引号）
pub fn is_single_http_url_text(raw: &str) -> bool {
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

/// 1:1 对齐 `main:shouldBypassOleTextDropForHost`：
/// - 9 款现代浏览器所有文本（含 URL）一律绕过 OLE，彻底阻断 Google 搜索框「将文件拖放到此处」遮罩；
/// - 16 款 AI IDE / 客户端对单条 http(s):// 链接保留原生 OLE 以生成 `@Link` 上下文胶囊，普通非 URL 文本走第二引擎。
pub fn should_bypass_ole_text_drop_for_exe(exe_lower: &str, single_http_url: bool) -> bool {
    if is_browser_process_name(exe_lower) {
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

/// 1:1 对齐 `main:shouldRecordOleDataRetrieval`（commit 93f755dd / 008390fa）：
/// - 光标位于源剪贴板窗自身上方时绝不计入；
/// - 图片/文件载荷 (`!is_pure_text`) 面向外部调用 `GetData` 计入消费，防止 OLE 成功后又触发第二引擎双贴；
/// - 纯文本载荷落入绕过宿主时不计入消费，确保无缝跌落第二引擎。
pub fn should_record_ole_data_retrieval(
    over_source_clipboard: bool,
    is_pure_text: bool,
    target_exe_lower: &str,
    payload_is_single_http_url: bool,
) -> bool {
    if over_source_clipboard {
        return false;
    }
    if !is_pure_text {
        return true;
    }
    !should_bypass_ole_text_drop_for_exe(target_exe_lower, payload_is_single_http_url)
}

#[inline]
fn is_non_console_gui_window_class(root_class_name: &str) -> bool {
    let trimmed = root_class_name.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.starts_with("WindowsForms10.")
        || trimmed.starts_with("HwndWrapper[")
        || trimmed.eq_ignore_ascii_case("#32770")
}

/// 1:1 对齐 `main:classifyTerminalPasteTarget`：识别三类终端粘贴热键分流
pub fn classify_terminal_paste_target(
    root_class_name: &str,
    process_exe_lower: &str,
) -> TerminalPasteKind {
    if root_class_name.eq_ignore_ascii_case("CASCADIA_HOSTING_WINDOW_CLASS")
        || root_class_name.eq_ignore_ascii_case("org.wezfurlong.wezterm")
        || root_class_name.eq_ignore_ascii_case("WarpTerminal")
    {
        return TerminalPasteKind::ModernCtrlShiftV;
    }
    if root_class_name.eq_ignore_ascii_case("ConsoleWindowClass")
        || root_class_name.eq_ignore_ascii_case("VirtualConsoleClass")
    {
        return TerminalPasteKind::LegacyCtrlV;
    }
    if root_class_name.eq_ignore_ascii_case("mintty")
        || root_class_name.eq_ignore_ascii_case("PuTTY")
    {
        return TerminalPasteKind::ShiftInsert;
    }

    match process_exe_lower {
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
        | "windterm.exe" => TerminalPasteKind::ModernCtrlShiftV,
        "conhost.exe" | "cmd.exe" | "powershell.exe" | "pwsh.exe" | "conemu64.exe"
        | "conemu.exe" => {
            if is_non_console_gui_window_class(root_class_name) {
                TerminalPasteKind::NotTerminal
            } else {
                TerminalPasteKind::LegacyCtrlV
            }
        }
        "mintty.exe" | "putty.exe" | "xshell.exe" | "mobaxterm.exe" => {
            TerminalPasteKind::ShiftInsert
        }
        _ => TerminalPasteKind::NotTerminal,
    }
}

/// 1:1 对齐 `main:isSafeDropHitTestResult`：排除标题栏按钮/菜单/缩放边，对无边框现代窗腹地放行 `HTCAPTION`
pub const fn is_safe_drop_hit_test_result(hit_test: isize, deep_inside_window_body: bool) -> bool {
    if hit_test == HTCAPTION as isize {
        return deep_inside_window_body;
    }
    !matches!(
        hit_test as i32,
        v if v == HTCLOSE as i32
            || v == HTMINBUTTON as i32
            || v == HTMAXBUTTON as i32
            || v == HTHELP as i32
            || v == HTSYSMENU as i32
            || v == HTMENU as i32
            || v == HTLEFT as i32
            || v == HTRIGHT as i32
            || v == HTTOP as i32
            || v == HTTOPLEFT as i32
            || v == HTTOPRIGHT as i32
            || v == HTBOTTOM as i32
            || v == HTBOTTOMLEFT as i32
            || v == HTBOTTOMRIGHT as i32
            || v == HTBORDER as i32
            || v == HTNOWHERE as i32
            || v == HTERROR
    )
}

/// 纯函数：计算窗口 7px 缩放边缘、右上角 `150x42*dpi` 窗控禁区与顶栏下方腹地判定
#[allow(clippy::too_many_arguments)]
pub fn evaluate_window_rect_drop_geometry(
    pt_x: i32,
    pt_y: i32,
    rc_left: i32,
    rc_top: i32,
    rc_right: i32,
    rc_bottom: i32,
    dpi_scale: f32,
    is_browser: bool,
) -> WindowRectDropGeometry {
    let safe_dpi = dpi_scale.clamp(1.0, 4.0);
    let edge_margin = (EDGE_MARGIN_DIP * safe_dpi).round() as i32;
    let top_bar_guard = ((if is_browser {
        TOP_BAR_GUARD_BROWSER_DIP
    } else {
        TOP_BAR_GUARD_DEFAULT_DIP
    }) * safe_dpi)
        .round() as i32;
    let win_btns_w = (WIN_CTRL_WIDTH_DIP * safe_dpi).round() as i32;
    let win_btns_h = (WIN_CTRL_HEIGHT_DIP * safe_dpi).round() as i32;

    let inside_outer_safe_bounds = pt_x > rc_left + edge_margin
        && pt_x < rc_right - edge_margin
        && pt_y > rc_top + edge_margin
        && pt_y < rc_bottom - edge_margin;
    let in_top_right_window_controls =
        pt_x >= rc_right - win_btns_w && pt_y <= rc_top + win_btns_h;
    let deep_inside_body = pt_y > rc_top + top_bar_guard;

    WindowRectDropGeometry {
        inside_outer_safe_bounds,
        in_top_right_window_controls,
        deep_inside_body,
    }
}

/// 纯函数：判定屏幕坐标是否命中或紧邻内联重命名编辑框矩形
pub fn is_point_near_inline_edit_rect(pt_x: i32, pt_y: i32, rc: RECT, pad_px: i32) -> bool {
    if rc.right <= rc.left || rc.bottom <= rc.top {
        return false;
    }
    let pad = pad_px.max(0);
    pt_x >= rc.left - pad
        && pt_x <= rc.right + pad
        && pt_y >= rc.top - pad
        && pt_y <= rc.bottom + pad
}

/// 纯函数：判定编辑框是否为单行内联重命名高度（<= 110*dpi）
pub fn is_single_line_inline_edit_rect(rc: RECT, dpi_scale: f32) -> bool {
    let w = rc.right - rc.left;
    let h = rc.bottom - rc.top;
    if w < 8 || h < 8 {
        return false;
    }
    let max_h = (SINGLE_LINE_EDIT_MAX_HEIGHT_DIP * dpi_scale.clamp(1.0, 4.0)).round() as i32;
    h <= max_h
}

/// 纯函数：判定松手时是否应保活聚焦中的内联重命名框（跳过物理单击防打碎全选）
pub fn should_preserve_focused_inline_edit_on_drop(
    target_already_foreground: bool,
    has_focused_inline_edit: bool,
    edit_screen_rect: RECT,
    drop_x: i32,
    drop_y: i32,
    dpi_scale: f32,
    require_single_line_height: bool,
) -> bool {
    if !target_already_foreground || !has_focused_inline_edit {
        return false;
    }
    if require_single_line_height && !is_single_line_inline_edit_rect(edit_screen_rect, dpi_scale) {
        return false;
    }
    let pad_px = (INLINE_EDIT_PAD_DIP * dpi_scale.clamp(1.0, 4.0)).round() as i32;
    is_point_near_inline_edit_rect(drop_x, drop_y, edit_screen_rect, pad_px)
}

/// 纯状态机：融合 OLE 返回值、Watchdog 跨 UIPI 松手态、完整性级别差异与安全落点过滤，
/// 返回 `(status, need_smart_paste)`，杜绝跨 UIPI 时误判为 `CANCELLED(1)`。
pub const fn resolve_native_drag_outcome(input: NativeDragOutcomeInput) -> (i32, bool) {
    if input.cancelled_by_user {
        return (NATIVE_DRAG_STATUS_CANCELLED, false);
    }
    // 跨 UIPI 场景下 AttachThreadInput 失败或目标抢占捕获时，QueryContinueDrag 可能漏掉末次松手回调；
    // 只要 Watchdog 确认物理左键抬起，或 DoDragDrop 返回后左键确已松开且命中合法目标（特别是跨高完整性目标），
    // 即判定为正常松手而非用户取消。
    let effective_released = input.released_left_in_callback
        || input.watchdog_released_left
        || (!input.primary_btn_down_after_drag
            && (input.drag_hr == DRAGDROP_S_DROP_RAW || input.target_is_higher_il));

    if !effective_released {
        return (NATIVE_DRAG_STATUS_CANCELLED, false);
    }

    if !input.target_is_higher_il
        && input.drag_hr == DRAGDROP_S_DROP_RAW
        && input.effect_nonzero
        && input.effective_ole_retrieved
    {
        return (NATIVE_DRAG_STATUS_DROPPED_BY_OLE, false);
    }

    if input.has_safe_external_client_target {
        return (NATIVE_DRAG_STATUS_NEED_SMART_PASTE, true);
    }

    (NATIVE_DRAG_STATUS_CANCELLED, false)
}

pub fn is_desktop_shell_class(cls: &str) -> bool {
    cls.eq_ignore_ascii_case("Progman") || cls.eq_ignore_ascii_case("WorkerW")
}

pub fn is_non_desktop_shell_chrome_class(cls: &str) -> bool {
    cls.eq_ignore_ascii_case("Shell_TrayWnd")
        || cls.eq_ignore_ascii_case("Shell_SecondaryTrayWnd")
        || cls.eq_ignore_ascii_case("NotifyIconOverflowWindow")
        || cls.eq_ignore_ascii_case("TopLevelWindowForOverflowXamlIsland")
}

pub fn is_inline_edit_control_class(cls: &str) -> bool {
    cls.eq_ignore_ascii_case("Edit")
        || cls.eq_ignore_ascii_case("RichEdit20W")
        || cls.eq_ignore_ascii_case("RichEdit20A")
        || cls.eq_ignore_ascii_case("RICHEDIT50W")
        || cls.eq_ignore_ascii_case("RichEdit50W")
        || cls.eq_ignore_ascii_case("RichEditD2DPT")
        || cls.eq_ignore_ascii_case("Scintilla")
        || cls.eq_ignore_ascii_case("DirectUIEdit")
        || cls.eq_ignore_ascii_case("DirectUIHWND")
}

pub fn is_native_non_ole_edit_class(cls: &str) -> bool {
    cls.eq_ignore_ascii_case("Edit")
        || cls.eq_ignore_ascii_case("DirectUIEdit")
        || cls.eq_ignore_ascii_case("RichEdit20W")
        || cls.eq_ignore_ascii_case("RichEdit20A")
        || cls.eq_ignore_ascii_case("RICHEDIT50W")
        || cls.eq_ignore_ascii_case("RichEdit50W")
}

fn is_transient_internal_overlay_class(cls: &str) -> bool {
    cls.starts_with("Tools3000_")
        && !cls.eq_ignore_ascii_case("Tools3000_MainWindow")
        && !cls.eq_ignore_ascii_case("Tools3000_SettingsWindow")
        && !cls.eq_ignore_ascii_case("Tools3000_TodoWindow")
}

pub unsafe fn query_window_class_name(hwnd: HWND) -> String {
    unsafe {
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() {
            return String::new();
        }
        let mut buf = [0u16; 128];
        let len = GetClassNameW(hwnd, &mut buf);
        if len <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }
}

pub unsafe fn query_process_exe_lower_for_hwnd(hwnd: HWND) -> String {
    unsafe {
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() {
            return String::new();
        }
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 {
            return String::new();
        }
        let Ok(hproc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return String::new();
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            hproc,
            PROCESS_NAME_FORMAT(0),
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(hproc);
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
}

pub unsafe fn query_window_dpi_scale(hwnd: HWND) -> f32 {
    unsafe {
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() {
            return 1.0;
        }
        let dpi = GetDpiForWindow(hwnd);
        if dpi == 0 {
            1.0
        } else {
            (dpi as f32 / 96.0).clamp(1.0, 4.0)
        }
    }
}

unsafe fn query_token_integrity_rid(token: HANDLE) -> Option<u32> {
    unsafe {
        let mut needed: u32 = 0;
        let _ = GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut needed);
        if needed == 0 || needed > 4096 {
            return None;
        }
        let mut buf = vec![0u8; needed as usize];
        if GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr() as *mut c_void),
            needed,
            &mut needed,
        )
        .is_err()
        {
            return None;
        }
        let label = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        if label.Label.Sid.0.is_null() {
            return None;
        }
        let count_ptr = GetSidSubAuthorityCount(label.Label.Sid);
        if count_ptr.is_null() || *count_ptr == 0 {
            return None;
        }
        let last_idx = u32::from(*count_ptr - 1);
        let rid_ptr = GetSidSubAuthority(label.Label.Sid, last_idx);
        if rid_ptr.is_null() {
            None
        } else {
            Some(*rid_ptr)
        }
    }
}

fn current_process_integrity_rid() -> u32 {
    static CUR_RID: OnceLock<u32> = OnceLock::new();
    *CUR_RID.get_or_init(|| unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_ok() {
            let rid = query_token_integrity_rid(token).unwrap_or(SECURITY_MANDATORY_MEDIUM_RID);
            let _ = CloseHandle(token);
            rid
        } else {
            SECURITY_MANDATORY_MEDIUM_RID
        }
    })
}

/// 探测目标窗口所属进程是否高于当前进程完整性级别（例如 Medium-IL P2 拖向 High-IL `Antigravity.exe`）。
/// 当 `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` 成功但 `OpenProcessToken(TOKEN_QUERY)` 返回
/// `ERROR_ACCESS_DENIED` 时，亦明确判定为跨 UIPI 更高完整性目标。
pub unsafe fn is_target_higher_integrity_than_current(hwnd: HWND) -> bool {
    unsafe {
        if hwnd.0.is_null() || !IsWindow(Some(hwnd)).as_bool() {
            return false;
        }
        let mut target_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, Some(&mut target_pid));
        if target_pid == 0 || target_pid == std::process::id() {
            return false;
        }
        let cur_rid = current_process_integrity_rid();
        let Ok(hproc) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, target_pid) else {
            return GetLastError() == ERROR_ACCESS_DENIED && cur_rid <= SECURITY_MANDATORY_MEDIUM_RID;
        };
        let mut token = HANDLE::default();
        let higher = if OpenProcessToken(hproc, TOKEN_QUERY, &mut token).is_ok() {
            let rid = query_token_integrity_rid(token).unwrap_or(cur_rid);
            let _ = CloseHandle(token);
            rid > cur_rid
        } else {
            GetLastError() == ERROR_ACCESS_DENIED && cur_rid <= SECURITY_MANDATORY_MEDIUM_RID
        };
        let _ = CloseHandle(hproc);
        higher
    }
}

pub unsafe fn is_target_foreground_active(target: HWND) -> bool {
    unsafe {
        if target.0.is_null() || !IsWindow(Some(target)).as_bool() {
            return false;
        }
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        if fg == target {
            return true;
        }
        let fg_root = GetAncestor(fg, GA_ROOT);
        if fg_root == target {
            return true;
        }
        let target_root = GetAncestor(target, GA_ROOT);
        !target_root.0.is_null() && (fg == target_root || fg_root == target_root)
    }
}

/// 探测目标顶层窗当前是否存在可见且聚焦中的内联重命名 / 原生文本编辑控件
pub unsafe fn query_active_inline_edit_in_window(root: HWND) -> Option<ActiveInlineEditInfo> {
    unsafe {
        if root.0.is_null() || !IsWindow(Some(root)).as_bool() || !IsWindowVisible(root).as_bool() {
            return None;
        }
        let mut root_pid = 0u32;
        let tid = GetWindowThreadProcessId(root, Some(&mut root_pid));
        if tid == 0 {
            return None;
        }
        let mut gui = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        if GetGUIThreadInfo(tid, &mut gui).is_err() {
            return None;
        }
        let root_cls = query_window_class_name(root);
        let root_is_desktop = is_desktop_shell_class(&root_cls);

        for cand in [gui.hwndFocus, gui.hwndCaret] {
            if cand.0.is_null()
                || !IsWindow(Some(cand)).as_bool()
                || !IsWindowVisible(cand).as_bool()
            {
                continue;
            }
            let cls = query_window_class_name(cand);
            if !is_inline_edit_control_class(&cls) {
                continue;
            }
            let cand_root = GetAncestor(cand, GA_ROOT);
            let mut belongs =
                cand == root || cand_root == root || IsChild(root, cand).as_bool();
            if !belongs && root_is_desktop && !cand_root.0.is_null() {
                let mut cand_pid = 0u32;
                GetWindowThreadProcessId(cand_root, Some(&mut cand_pid));
                if cand_pid != 0
                    && cand_pid == root_pid
                    && is_desktop_shell_class(&query_window_class_name(cand_root))
                {
                    belongs = true;
                }
            }
            if !belongs {
                continue;
            }
            let mut rc = RECT::default();
            if GetWindowRect(cand, &mut rc).is_err() || rc.right <= rc.left || rc.bottom <= rc.top {
                continue;
            }
            let has_caret =
                gui.hwndCaret == cand || (gui.flags.0 & GUI_CARETBLINKING_FLAG) != 0;
            if root_is_desktop && !has_caret {
                continue;
            }
            return Some(ActiveInlineEditInfo {
                edit_hwnd_raw: cand.0 as isize,
                screen_rect: rc,
                is_native_non_ole_edit: is_native_non_ole_edit_class(&cls),
            });
        }
        None
    }
}

pub unsafe fn normalize_valid_drop_target_hwnd(
    candidate: HWND,
    source_clipboard_hwnd: HWND,
) -> Option<HWND> {
    unsafe {
        if candidate.0.is_null() || !IsWindow(Some(candidate)).as_bool() {
            return None;
        }
        let mut root = GetAncestor(candidate, GA_ROOT);
        if root.0.is_null() || !IsWindow(Some(root)).as_bool() {
            root = candidate;
        }
        if !source_clipboard_hwnd.0.is_null()
            && (root == source_clipboard_hwnd || IsChild(source_clipboard_hwnd, root).as_bool())
        {
            return None;
        }
        if !IsWindowVisible(root).as_bool() {
            return None;
        }
        let cls = query_window_class_name(root);
        if is_non_desktop_shell_chrome_class(&cls) || is_transient_internal_overlay_class(&cls) {
            return None;
        }
        if cls == "Tools3000_ClipboardWindow" {
            return None;
        }
        let ex_style = GetWindowLongPtrW(root, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_NOACTIVATE.0) != 0 && !is_desktop_shell_class(&cls) {
            return None;
        }
        Some(root)
    }
}

#[inline]
fn pack_screen_point_lparam(pt: POINT) -> LPARAM {
    let ux = (pt.x.clamp(-32768, 32767) as i16) as u16 as u32;
    let uy = (pt.y.clamp(-32768, 32767) as i16) as u16 as u32;
    LPARAM((ux | (uy << 16)) as isize)
}

/// 1:1 复刻 `main:resolveSafeExternalDropTarget` 4 重落点安全过滤：
/// 1. 排除自身剪贴板窗、任务栏、桌面空白壁纸与瞬态内部浮层；
/// 2. 精准识别桌面/资源管理器/第三方管理器 F2 重命名内联 Edit 框（保活免单击）；
/// 3. 剔除 7px 缩放边缘与右上角 `150x42*dpi` 窗控按钮禁区；
/// 4. `SendMessageTimeoutW(WM_NCHITTEST, 80ms)` + 现代无边框窗腹地放行 `HTCAPTION`。
pub unsafe fn resolve_safe_external_drop_target(
    screen_pt: POINT,
    source_clipboard_hwnd: HWND,
) -> SafeDropTargetResolution {
    unsafe {
        let mut out = SafeDropTargetResolution::default();
        let hit = WindowFromPoint(screen_pt);
        if hit.0.is_null() || !IsWindow(Some(hit)).as_bool() {
            return out;
        }
        let Some(root) = normalize_valid_drop_target_hwnd(hit, source_clipboard_hwnd) else {
            return out;
        };

        let mut target_pid = 0u32;
        GetWindowThreadProcessId(root, Some(&mut target_pid));
        out.target_pid = target_pid;
        out.target_is_higher_il = is_target_higher_integrity_than_current(root);

        let root_cls = query_window_class_name(root);
        let is_desktop = is_desktop_shell_class(&root_cls);
        let dpi = query_window_dpi_scale(root);

        let edit_info = query_active_inline_edit_in_window(root);
        let edit_pad = (INLINE_EDIT_PAD_DIP * dpi).round() as i32;
        let hit_near_active_edit = edit_info.is_some_and(|info| {
            let eh = HWND(info.edit_hwnd_raw as *mut c_void);
            hit == eh
                || IsChild(eh, hit).as_bool()
                || is_point_near_inline_edit_rect(screen_pt.x, screen_pt.y, info.screen_rect, edit_pad)
        });

        // 桌面铁律：严禁落点粘贴到壁纸空白处，仅当命中 F2 重命名 Edit 框时精准放行
        if is_desktop {
            if let Some(info) = edit_info
                && hit_near_active_edit
            {
                out.target_root_hwnd = root.0 as isize;
                out.in_client_area = true;
                out.preserve_active_inline_edit = true;
                out.hit_native_non_ole_edit = info.is_native_non_ole_edit;
            }
            return out;
        }

        let exe_lower = query_process_exe_lower_for_hwnd(root);
        out.target_root_hwnd = root.0 as isize;
        out.terminal_kind = classify_terminal_paste_target(&root_cls, &exe_lower);
        let is_chromium = root_cls.eq_ignore_ascii_case("Chrome_WidgetWin_1");
        let is_mozilla = root_cls.eq_ignore_ascii_case("MozillaWindowClass");
        out.is_multiprocess_web_host =
            is_chromium || is_mozilla || is_browser_process_name(&exe_lower);
        out.target_exe_lower = exe_lower.clone();

        if let Some(info) = edit_info
            && hit_near_active_edit
        {
            let already_fg = is_target_foreground_active(root);
            if should_preserve_focused_inline_edit_on_drop(
                already_fg,
                true,
                info.screen_rect,
                screen_pt.x,
                screen_pt.y,
                dpi,
                false,
            ) {
                out.in_client_area = true;
                out.preserve_active_inline_edit = true;
                out.hit_native_non_ole_edit = info.is_native_non_ole_edit;
                return out;
            }
            if info.is_native_non_ole_edit {
                out.hit_native_non_ole_edit = true;
            }
        }

        let mut rc = RECT::default();
        if GetWindowRect(root, &mut rc).is_err() {
            return out;
        }
        let geom = evaluate_window_rect_drop_geometry(
            screen_pt.x,
            screen_pt.y,
            rc.left,
            rc.top,
            rc.right,
            rc.bottom,
            dpi,
            is_browser_process_name(&exe_lower),
        );
        if !geom.inside_outer_safe_bounds || geom.in_top_right_window_controls {
            out.in_client_area = false;
            return out;
        }

        // Chromium / Firefox / Electron 单顶层窗腹地快速放行（同时天然免疫跨 UIPI SendMessageTimeout 阻断）
        if (is_chromium || is_mozilla) && geom.deep_inside_body {
            out.in_client_area = true;
            return out;
        }

        let hit_lparam = pack_screen_point_lparam(screen_pt);
        if hit != root {
            let hit_cls = query_window_class_name(hit);
            if !hit_cls.eq_ignore_ascii_case("DRAG_BAR_WINDOW_CLASS")
                && !hit_cls.eq_ignore_ascii_case("NonClientIslandWindow")
            {
                let mut child_hit: usize = HTCLIENT as usize;
                let res = SendMessageTimeoutW(
                    hit,
                    WM_NCHITTEST,
                    WPARAM(0),
                    hit_lparam,
                    SMTO_ABORTIFHUNG | SMTO_BLOCK,
                    NCHITTEST_CHILD_TIMEOUT_MS,
                    Some(&mut child_hit),
                );
                out.in_client_area = if res.0 != 0 {
                    is_safe_drop_hit_test_result(child_hit as isize, geom.deep_inside_body)
                } else {
                    geom.deep_inside_body || !out.target_is_higher_il
                };
                return out;
            }
        }

        let mut root_hit: usize = HTCLIENT as usize;
        let res = SendMessageTimeoutW(
            root,
            WM_NCHITTEST,
            WPARAM(0),
            hit_lparam,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            NCHITTEST_ROOT_TIMEOUT_MS,
            Some(&mut root_hit),
        );
        out.in_client_area = if res.0 != 0 {
            is_safe_drop_hit_test_result(root_hit as isize, geom.deep_inside_body)
        } else {
            geom.deep_inside_body
        };
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_layer_window_geometry_excludes_resize_edges_and_top_right_controls() {
        // 1000x700 窗口 @ 100% DPI
        let g_edge_left = evaluate_window_rect_drop_geometry(105, 300, 100, 100, 1100, 800, 1.0, false);
        assert!(!g_edge_left.inside_outer_safe_bounds);

        let g_close_btn = evaluate_window_rect_drop_geometry(1080, 120, 100, 100, 1100, 800, 1.0, false);
        assert!(g_close_btn.in_top_right_window_controls);

        // 150% DPI 下右上角禁区按比例放大至 225x63
        let g_close_hi_dpi =
            evaluate_window_rect_drop_geometry(900, 150, 100, 100, 1100, 800, 1.5, true);
        assert!(g_close_hi_dpi.in_top_right_window_controls);

        // 窗口正文腹地完全安全
        let g_body = evaluate_window_rect_drop_geometry(500, 320, 100, 100, 1100, 800, 1.5, true);
        assert!(g_body.inside_outer_safe_bounds);
        assert!(!g_body.in_top_right_window_controls);
        assert!(g_body.deep_inside_body);
    }

    #[test]
    fn hit_test_filter_blocks_chrome_buttons_and_allows_frameless_body_caption() {
        assert!(is_safe_drop_hit_test_result(HTCLIENT as isize, false));
        assert!(!is_safe_drop_hit_test_result(HTCLOSE as isize, true));
        assert!(!is_safe_drop_hit_test_result(HTMINBUTTON as isize, true));
        assert!(!is_safe_drop_hit_test_result(HTMAXBUTTON as isize, true));
        assert!(!is_safe_drop_hit_test_result(HTLEFT as isize, true));
        assert!(!is_safe_drop_hit_test_result(HTCAPTION as isize, false));
        assert!(is_safe_drop_hit_test_result(HTCAPTION as isize, true));
    }

    #[test]
    fn terminal_paste_classification_covers_all_three_families() {
        assert_eq!(
            classify_terminal_paste_target("CASCADIA_HOSTING_WINDOW_CLASS", ""),
            TerminalPasteKind::ModernCtrlShiftV
        );
        assert_eq!(
            classify_terminal_paste_target("Chrome_WidgetWin_1", "wezterm-gui.exe"),
            TerminalPasteKind::ModernCtrlShiftV
        );
        assert_eq!(
            classify_terminal_paste_target("ConsoleWindowClass", "cmd.exe"),
            TerminalPasteKind::LegacyCtrlV
        );
        assert_eq!(
            classify_terminal_paste_target("", "pwsh.exe"),
            TerminalPasteKind::LegacyCtrlV
        );
        assert_eq!(
            classify_terminal_paste_target("WindowsForms10.Window.8.app.0.141b42a", "pwsh.exe"),
            TerminalPasteKind::NotTerminal
        );
        assert_eq!(
            classify_terminal_paste_target("mintty", "mintty.exe"),
            TerminalPasteKind::ShiftInsert
        );
        assert_eq!(
            classify_terminal_paste_target("", "putty.exe"),
            TerminalPasteKind::ShiftInsert
        );
        assert_eq!(
            classify_terminal_paste_target("Chrome_WidgetWin_1", "antigravity.exe"),
            TerminalPasteKind::NotTerminal
        );
    }

    #[test]
    fn inline_edit_preservation_and_ole_retrieval_guard_match_main() {
        let rc = RECT {
            left: 200,
            top: 300,
            right: 420,
            bottom: 332,
        };
        assert!(should_preserve_focused_inline_edit_on_drop(
            true, true, rc, 210, 315, 1.0, true
        ));
        assert!(!should_preserve_focused_inline_edit_on_drop(
            false, true, rc, 210, 315, 1.0, true
        ));
        assert!(!should_preserve_focused_inline_edit_on_drop(
            true, true, rc, 600, 600, 1.0, true
        ));

        // 自身预读绝不计入；图片/文件外部读取计入；浏览器与 AGY 非 URL 纯文本不计入
        assert!(!should_record_ole_data_retrieval(true, false, "wechat.exe", false));
        assert!(should_record_ole_data_retrieval(false, false, "antigravity.exe", false));
        assert!(should_record_ole_data_retrieval(false, true, "antigravity.exe", true));
        assert!(!should_record_ole_data_retrieval(false, true, "antigravity.exe", false));
        assert!(!should_record_ole_data_retrieval(false, true, "chrome.exe", true));
    }

    #[test]
    fn native_drag_outcome_machine_rescues_cross_uipi_high_il_and_watchdog_release() {
        // 1. Medium-IL P2 -> High-IL AGY：UIPI 拦截导致 DoDragDrop 异常返回且未触发回调，但左键已松且目标合法 -> NEED_SMART_PASTE
        assert_eq!(
            resolve_native_drag_outcome(NativeDragOutcomeInput {
                drag_hr: 0x0004_0101u32 as i32, // DRAGDROP_S_CANCEL from UIPI capture abort
                effect_nonzero: false,
                cancelled_by_user: false,
                released_left_in_callback: false,
                watchdog_released_left: false,
                primary_btn_down_after_drag: false,
                has_safe_external_client_target: true,
                effective_ole_retrieved: false,
                target_is_higher_il: true,
            }),
            (NATIVE_DRAG_STATUS_NEED_SMART_PASTE, true)
        );

        // 2. Watchdog 确认左键抬起 -> 即使回调未置 released_left 也不误判 CANCELLED
        assert_eq!(
            resolve_native_drag_outcome(NativeDragOutcomeInput {
                drag_hr: DRAGDROP_S_DROP_RAW,
                effect_nonzero: false,
                cancelled_by_user: false,
                released_left_in_callback: false,
                watchdog_released_left: true,
                primary_btn_down_after_drag: false,
                has_safe_external_client_target: true,
                effective_ole_retrieved: false,
                target_is_higher_il: false,
            }),
            (NATIVE_DRAG_STATUS_NEED_SMART_PASTE, true)
        );

        // 3. 用户主动 Esc / 右键取消 -> 永远 CANCELLED
        assert_eq!(
            resolve_native_drag_outcome(NativeDragOutcomeInput {
                drag_hr: DRAGDROP_S_DROP_RAW,
                effect_nonzero: false,
                cancelled_by_user: true,
                released_left_in_callback: true,
                watchdog_released_left: true,
                primary_btn_down_after_drag: false,
                has_safe_external_client_target: true,
                effective_ole_retrieved: false,
                target_is_higher_il: true,
            }),
            (NATIVE_DRAG_STATUS_CANCELLED, false)
        );

        // 4. 拖到窗控关闭按钮 / 桌面空白 / 自身 (has_safe_external_client_target = false) -> 绝不触发智能粘贴
        assert_eq!(
            resolve_native_drag_outcome(NativeDragOutcomeInput {
                drag_hr: DRAGDROP_S_DROP_RAW,
                effect_nonzero: false,
                cancelled_by_user: false,
                released_left_in_callback: true,
                watchdog_released_left: false,
                primary_btn_down_after_drag: false,
                has_safe_external_client_target: false,
                effective_ole_retrieved: false,
                target_is_higher_il: false,
            }),
            (NATIVE_DRAG_STATUS_CANCELLED, false)
        );

        // 5. 同级 Medium-IL 微信原生 OLE 成功且确实读取数据 -> DROPPED_BY_OLE
        assert_eq!(
            resolve_native_drag_outcome(NativeDragOutcomeInput {
                drag_hr: DRAGDROP_S_DROP_RAW,
                effect_nonzero: true,
                cancelled_by_user: false,
                released_left_in_callback: true,
                watchdog_released_left: false,
                primary_btn_down_after_drag: false,
                has_safe_external_client_target: true,
                effective_ole_retrieved: true,
                target_is_higher_il: false,
            }),
            (NATIVE_DRAG_STATUS_DROPPED_BY_OLE, false)
        );
    }
}
