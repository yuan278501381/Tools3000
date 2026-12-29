//! `--worker=shell-menu` 隔离 Windows Shell 右键菜单 (`IContextMenu` / `IContextMenu2` / `IContextMenu3`)、
//! 文件属性页 (`ShellExecuteExW("properties")`) 与外壳执行 (`execute` / `openDefault` / `showInFolder`) 处理器。
//!
//! 隔离边界：
//! - 将高危第三方外壳扩展菜单 (`IContextMenu*`) 与属性页彻底隔离到短命 `Tools3000_Worker.exe`；
//! - 注册 `Tools3000_ShellMenuHost` 自定义 WndProc 转发 `WM_INITMENUPOPUP`/`WM_DRAWITEM`/`WM_MEASUREITEM`/`WM_MENUCHAR`
//!   与 `WM_CANCELMODE -> EndMenu`，兼容「打开方式/发送到/7-Zip/Git」等 owner-draw 与级联子菜单；
//! - 属性页与菜单触发的无模式对话框通过同进程可见顶层窗保活循环（400ms 宽限 / 400ms 关闭防抖 / 最长 30min）优雅托管，
//!   并在进入保活前先原子写回结果 JSON，避免父进程同步等待超时；
//! - 严格使用 Unicode `*W` Win32 API，0 ANSI 调用、0 主进程 DLL 污染。

use std::cell::RefCell;
use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use t3k_logging::t3k_info;
use t3k_system::atomic_write_str;
use windows::Win32::Foundation::{
    GlobalFree, HANDLE, HINSTANCE, HMODULE, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM,
};
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, GetFileAttributesW, INVALID_FILE_ATTRIBUTES,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMF_CANRENAME, CMF_EXPLORE, CMF_EXTENDEDVERBS, CMF_NORMAL, CMIC_MASK_PTINVOKE,
    CMIC_MASK_SHIFT_DOWN, CMINVOKECOMMANDINFOEX, DEFCONTEXTMENU, IContextMenu, IContextMenu2,
    IContextMenu3, ILCreateFromPathW, ILFree, IShellFolder, SEE_MASK_FLAG_NO_UI,
    SEE_MASK_INVOKEIDLIST, SEE_MASK_NOASYNC, SHBindToParent, SHCreateDefaultContextMenu,
    SHGetDesktopFolder, SHELLEXECUTEINFOW, SHOpenFolderAndSelectItems, SHParseDisplayName,
    ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, AppendMenuW, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, EndMenu, EnumWindows,
    GetCursorPos, GetMenuItemCount, GetWindowRect, GetWindowThreadProcessId, HMENU, HWND_TOPMOST,
    IsWindow, IsWindowVisible, MF_SEPARATOR, MF_STRING, MSG, MWMO_INPUTAVAILABLE,
    MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, PostMessageW, QS_ALLINPUT,
    RegisterClassExW, SW_SHOWNORMAL, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetForegroundWindow,
    SetWindowPos, TPM_LEFTALIGN, TPM_LEFTBUTTON, TPM_RETURNCMD, TPM_RIGHTBUTTON, TPM_TOPALIGN,
    TPM_VERPOSANIMATION, TrackPopupMenuEx, TranslateMessage, UnregisterClassW, WM_CANCELMODE,
    WM_DRAWITEM, WM_INITMENUPOPUP, WM_MEASUREITEM, WM_MENUCHAR, WM_NULL, WM_QUIT, WNDCLASSEXW,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::{BOOL, Interface, PCSTR, PCWSTR};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
use crate::watchdog::StaComGuard;

/// Win32 `ShObjIdl_core.h` 规范常量 `CMIC_MASK_UNICODE` (`0x00004000`)。
const CMIC_MASK_UNICODE: u32 = 0x0000_4000;

/// 自定义隐藏宿主窗口类名（与 `main:ShellContextMenuService.cpp` 对齐）。
const HELPER_CLASS_NAME: &str = "Tools3000_ShellMenuHost";

/// 降级自愈菜单命令 ID。
const CMD_FALLBACK_OPEN: usize = 10_001;
const CMD_FALLBACK_EXPLORE: usize = 10_002;
const CMD_FALLBACK_COPY_PATH: usize = 10_003;
const CMD_FALLBACK_PROPERTIES: usize = 10_004;

/// 属性页 / 菜单派生无模式对话框保活时序常量。
const DIALOG_INITIAL_GRACE_MS: u64 = 400;
const DIALOG_CLOSE_DEBOUNCE_MS: u64 = 400;
const DIALOG_MAX_LIFETIME_MS: u64 = 30 * 60 * 1000;

thread_local! {
    static ACTIVE_CONTEXT_MENU_2: RefCell<Option<IContextMenu2>> = const { RefCell::new(None) };
    static ACTIVE_CONTEXT_MENU_3: RefCell<Option<IContextMenu3>> = const { RefCell::new(None) };
}

struct ActiveMenuHandlersGuard;

impl ActiveMenuHandlersGuard {
    fn install(cm2: Option<IContextMenu2>, cm3: Option<IContextMenu3>) -> Self {
        ACTIVE_CONTEXT_MENU_2.with(|slot| *slot.borrow_mut() = cm2);
        ACTIVE_CONTEXT_MENU_3.with(|slot| *slot.borrow_mut() = cm3);
        Self
    }
}

impl Drop for ActiveMenuHandlersGuard {
    fn drop(&mut self) {
        ACTIVE_CONTEXT_MENU_3.with(|slot| *slot.borrow_mut() = None);
        ACTIVE_CONTEXT_MENU_2.with(|slot| *slot.borrow_mut() = None);
    }
}

/// Shell 菜单执行动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellMenuAction {
    #[serde(alias = "contextMenu")]
    ContextMenu,
    #[serde(alias = "properties", alias = "fileProperties")]
    Properties,
    #[serde(
        alias = "openDefault",
        alias = "open_default",
        alias = "open",
        alias = "showInFolder",
        alias = "show_in_folder",
        alias = "revealInFolder",
        alias = "reveal_in_folder"
    )]
    Execute,
}

/// `--worker=shell-menu` 输入作业契约（保持字段向后兼容）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellMenuRequest {
    pub action: ShellMenuAction,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub paths: Vec<String>,
    pub output_path: String,
    #[serde(default)]
    pub owner_hwnd: Option<u64>,
    #[serde(default)]
    pub screen_x: Option<i32>,
    #[serde(default)]
    pub screen_y: Option<i32>,
    #[serde(default, alias = "extended")]
    pub extended_verbs: bool,
    /// 自动化测试模式：完成 STA COM 与 Shell PIDL 解析校验后不弹出阻塞菜单/系统模态框直接回报。
    #[serde(default)]
    pub dry_run_for_test: bool,
    #[serde(default)]
    pub trace_id: String,
}

impl ShellMenuRequest {
    pub fn normalized_paths(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .paths
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        if out.is_empty()
            && let Some(p) = self.path.as_deref().map(str::trim).filter(|s| !s.is_empty())
        {
            out.push(p.to_string());
        }
        out
    }
}

/// `--worker=shell-menu` 可选扩展执行参数（从原始 JSON 附加提取，避免破坏既有 `ShellMenuRequest` 字面量构造）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellMenuExtraOptions {
    /// 当动作源自 `showInFolder` / `revealInFolder` 时置 `true`，执行在资源管理器中定位选中。
    pub reveal_in_folder: bool,
    /// `Execute` 模式的自定义动词（如 `"open"` / `"runas"`）。
    pub verb: Option<String>,
    /// `Execute` 模式的命令行参数。
    pub args: Option<String>,
    /// `Execute` 模式的工作目录。
    pub working_dir: Option<String>,
    /// `Execute` 模式是否抑制系统错误弹窗（附加 `SEE_MASK_FLAG_NO_UI`）。
    pub suppress_ui_errors: bool,
    /// 原生菜单深浅主题模式（`"system"` / `"dark"` / `"light"`）。
    pub theme_mode: String,
    /// 降级菜单语言偏好（`Some(true)` 中文，`Some(false)` 英文，`None` 按系统语言默认中文）。
    pub is_zh: Option<bool>,
    /// 是否由调用方延迟在写完 `output_path` 后再执行无模式窗口保活（用于 `run()` 防父进程干等）。
    pub defer_dialog_pump: bool,
}

impl ShellMenuExtraOptions {
    /// 从原始作业 JSON 中提取附加选项（兼容 `t3k-overlay-host` 与 `t3k-app` 既有字段命名）。
    pub fn from_raw_json(val: &serde_json::Value) -> Self {
        let raw_action = val
            .get("action")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let reveal_from_action = matches!(
            raw_action.as_str(),
            "showinfolder" | "show_in_folder" | "revealinfolder" | "reveal_in_folder"
        );
        let reveal_flag = val
            .get("revealInFolder")
            .or_else(|| val.get("showInFolder"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let verb = val
            .get("verb")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let args = val
            .get("args")
            .or_else(|| val.get("parameters"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let working_dir = val
            .get("workingDir")
            .or_else(|| val.get("working_dir"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let suppress_ui_errors = val
            .get("suppressUiErrors")
            .or_else(|| val.get("suppress_ui_errors"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let theme_mode = val
            .get("themeMode")
            .or_else(|| val.get("theme_mode"))
            .or_else(|| val.get("theme"))
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .unwrap_or("system")
            .to_string();
        let is_zh = val
            .get("isZh")
            .or_else(|| val.get("is_zh"))
            .and_then(serde_json::Value::as_bool)
            .or_else(|| {
                val.get("language")
                    .or_else(|| val.get("locale"))
                    .and_then(serde_json::Value::as_str)
                    .map(|lang| lang.to_ascii_lowercase().starts_with("zh"))
            });
        Self {
            reveal_in_folder: reveal_from_action || reveal_flag,
            verb,
            args,
            working_dir,
            suppress_ui_errors,
            theme_mode,
            is_zh,
            defer_dialog_pump: false,
        }
    }
}

/// `--worker=shell-menu` 输出结构化结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellMenuResult {
    pub ok: bool,
    pub invoked: bool,
    pub cancelled: bool,
    pub action: ShellMenuAction,
    pub resolved_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn is_automated_test_env() -> bool {
    for key in [
        "TOOLS3000_AUTOMATED_TEST",
        "TOOLS3000_E2E_MODE",
        "CI",
        "GITHUB_ACTIONS",
    ] {
        if let Ok(v) = std::env::var(key) {
            let trimmed = v.trim();
            if !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false") {
                return true;
            }
        }
    }
    false
}

/// 通过 `uxtheme.dll` 序号 135 (`SetPreferredAppMode`) 与 136 (`FlushMenuThemes`) 对齐原生右键菜单深浅主题。
pub fn apply_native_menu_theme(theme_mode: &str) {
    let preferred_app_mode: i32 = match theme_mode.trim().to_ascii_lowercase().as_str() {
        "dark" => 2,  // ForceDark
        "light" => 3, // ForceLight
        _ => 1,       // AllowDark (follow system)
    };

    type FnSetPreferredAppMode = unsafe extern "system" fn(i32) -> i32;
    type FnFlushMenuThemes = unsafe extern "system" fn();

    let dll_name = to_wide_null("uxtheme.dll");
    let hmodule: HMODULE = unsafe {
        LoadLibraryExW(
            PCWSTR(dll_name.as_ptr()),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .or_else(|_| GetModuleHandleW(PCWSTR(dll_name.as_ptr())))
        .unwrap_or_default()
    };
    if hmodule.0.is_null() {
        return;
    }

    unsafe {
        if let Some(proc) = GetProcAddress(hmodule, PCSTR(135usize as *const u8)) {
            let f: FnSetPreferredAppMode = core::mem::transmute(proc);
            let _ = f(preferred_app_mode);
        }
        if let Some(proc) = GetProcAddress(hmodule, PCSTR(136usize as *const u8)) {
            let f: FnFlushMenuThemes = core::mem::transmute(proc);
            f();
        }
    }
}

/// 解析目标弹窗屏幕坐标：`screenX >= 0 && screenY >= 0` 使用传入值，否则回退 `GetCursorPos`。
pub fn resolve_menu_popup_coords(screen_x: Option<i32>, screen_y: Option<i32>) -> (i32, i32) {
    match (screen_x, screen_y) {
        (Some(px), Some(py)) if px >= 0 && py >= 0 => (px, py),
        _ => {
            let mut pt = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
            }
            (pt.x, pt.y)
        }
    }
}

struct OwnedPidl(*mut ITEMIDLIST);

impl Drop for OwnedPidl {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: SHParseDisplayName / ILCreateFromPathW 分配的 PIDL 由 ILFree/CoTaskMemFree 释放。
            unsafe {
                ILFree(Some(self.0 as *const ITEMIDLIST));
            }
            self.0 = core::ptr::null_mut();
        }
    }
}

struct OwnedPopupMenu(HMENU);

impl Drop for OwnedPopupMenu {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: CreatePopupMenu 创建的菜单句柄配对销毁。
            unsafe {
                let _ = DestroyMenu(self.0);
            }
            self.0 = HMENU::default();
        }
    }
}

struct OwnedHelperWindow {
    hwnd: HWND,
    hinst: HINSTANCE,
    class_name: Vec<u16>,
}

impl Drop for OwnedHelperWindow {
    fn drop(&mut self) {
        if !self.hwnd.0.is_null() {
            unsafe {
                if IsWindow(Some(self.hwnd)).as_bool() {
                    let _ = DestroyWindow(self.hwnd);
                }
            }
            self.hwnd = HWND::default();
        }
        unsafe {
            let _ = UnregisterClassW(PCWSTR(self.class_name.as_ptr()), Some(self.hinst));
        }
    }
}

unsafe extern "system" fn helper_window_proc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_CANCELMODE {
        unsafe {
            let _ = EndMenu();
        }
        return LRESULT(0);
    }

    if matches!(
        message,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) {
        let mut handled_result: Option<LRESULT> = None;
        ACTIVE_CONTEXT_MENU_3.with(|slot| {
            if let Some(cm3) = slot.borrow().as_ref() {
                let mut res = LRESULT(0);
                if unsafe { cm3.HandleMenuMsg2(message, wparam, lparam, Some(&mut res)) }.is_ok() {
                    handled_result = Some(res);
                }
            }
        });
        if let Some(res) = handled_result {
            return res;
        }

        let mut handled_v2 = false;
        ACTIVE_CONTEXT_MENU_2.with(|slot| {
            if let Some(cm2) = slot.borrow().as_ref()
                && unsafe { cm2.HandleMenuMsg(message, wparam, lparam) }.is_ok()
            {
                handled_v2 = true;
            }
        });
        if handled_v2 {
            return LRESULT(0);
        }
    }

    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

fn create_hidden_menu_owner_window() -> Result<OwnedHelperWindow, String> {
    let class_name = to_wide_null(HELPER_CLASS_NAME);
    let title = to_wide_null("");
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None) }
        .map(Into::into)
        .unwrap_or_default();

    let wc = WNDCLASSEXW {
        cbSize: core::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(helper_window_proc),
        hInstance: hinst,
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassExW(&wc);
    }

    let hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST,
            PCWSTR(class_name.as_ptr()),
            PCWSTR(title.as_ptr()),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(hinst),
            None,
        )
    }
    .map_err(|e| {
        unsafe {
            let _ = UnregisterClassW(PCWSTR(class_name.as_ptr()), Some(hinst));
        }
        format!("CreateWindowExW({HELPER_CLASS_NAME}) failed: {e}")
    })?;

    Ok(OwnedHelperWindow {
        hwnd,
        hinst,
        class_name,
    })
}

fn drain_pending_messages() -> bool {
    let mut msg = MSG::default();
    while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
        if msg.message == WM_QUIT {
            return true;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    false
}

fn has_visible_top_level_dialog_for_current_pid() -> bool {
    struct EnumCtx {
        pid: u32,
        found: bool,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut EnumCtx) };
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid != ctx.pid {
            return BOOL(1);
        }
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return BOOL(1);
        }
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok()
            && (rc.right - rc.left) > 16
            && (rc.bottom - rc.top) > 16
        {
            ctx.found = true;
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut ctx = EnumCtx {
        pid: unsafe { GetCurrentProcessId() },
        found: false,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM((&mut ctx as *mut EnumCtx) as isize));
    }
    ctx.found
}

/// 属性页 / 右键菜单派生的无模式系统窗口保活消息泵：
/// - 初始宽限 400ms 等待无模式窗体完成创建与显示；
/// - 检测到同进程可见顶层窗（宽 > 16 且高 > 16）后持续保活，关闭后经 400ms 防抖退出；
/// - 最长保活 30 分钟上限，自动化测试环境立即返回。
pub fn pump_standalone_worker_dialogs_if_any() {
    if is_automated_test_env() {
        return;
    }
    let start = Instant::now();
    let max_lifetime = Duration::from_millis(DIALOG_MAX_LIFETIME_MS);
    let initial_grace = Duration::from_millis(DIALOG_INITIAL_GRACE_MS);
    let close_debounce = Duration::from_millis(DIALOG_CLOSE_DEBOUNCE_MS);

    let mut ever_saw_dialog = false;
    let mut absent_since: Option<Instant> = None;

    loop {
        if drain_pending_messages() {
            return;
        }
        let elapsed = start.elapsed();
        if elapsed >= max_lifetime {
            break;
        }

        if has_visible_top_level_dialog_for_current_pid() {
            ever_saw_dialog = true;
            absent_since = None;
        } else if !ever_saw_dialog {
            if elapsed >= initial_grace {
                break;
            }
        } else {
            let since = *absent_since.get_or_insert_with(Instant::now);
            if since.elapsed() >= close_debounce {
                break;
            }
        }

        let wait_ms = if ever_saw_dialog { 150u32 } else { 25u32 };
        unsafe {
            let _ = MsgWaitForMultipleObjectsEx(None, wait_ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        }
    }
}

fn copy_text_to_clipboard(owner: HWND, text: &str) {
    let wide = to_wide_null(text);
    let byte_len = wide.len() * core::mem::size_of::<u16>();

    for _ in 0..6 {
        if unsafe { OpenClipboard(Some(owner)) }.is_ok() {
            let _ = unsafe { EmptyClipboard() };
            if let Ok(hmem) = unsafe { GlobalAlloc(GMEM_MOVEABLE, byte_len) } {
                let ptr = unsafe { GlobalLock(hmem) };
                if !ptr.is_null() {
                    unsafe {
                        core::ptr::copy_nonoverlapping(
                            wide.as_ptr() as *const u8,
                            ptr as *mut u8,
                            byte_len,
                        );
                        let _ = GlobalUnlock(hmem);
                    }
                    if unsafe {
                        SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hmem.0)))
                    }
                    .is_err()
                    {
                        unsafe {
                            let _ = GlobalFree(Some(hmem));
                        }
                    }
                } else {
                    unsafe {
                        let _ = GlobalFree(Some(hmem));
                    }
                }
            }
            unsafe {
                let _ = CloseClipboard();
            }
            return;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn create_fallback_menu(path: &str, is_zh: bool) -> Result<OwnedPopupMenu, String> {
    let popup = OwnedPopupMenu(
        unsafe { CreatePopupMenu() }.map_err(|e| format!("CreatePopupMenu(fallback) failed: {e}"))?,
    );
    let wide_path = to_wide_null(path);
    let attrs = unsafe { GetFileAttributesW(PCWSTR(wide_path.as_ptr())) };
    let is_dir = attrs != INVALID_FILE_ATTRIBUTES && (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0;

    let open_label = if is_dir {
        if is_zh { "打开文件夹(&O)" } else { "&Open Folder" }
    } else if is_zh {
        "打开(&O)"
    } else {
        "&Open"
    };
    let explore_label = if is_zh {
        "在文件资源管理器中定位(&E)"
    } else {
        "Reveal in File &Explorer"
    };
    let copy_label = if is_zh {
        "复制文件路径(&C)"
    } else {
        "&Copy File Path"
    };
    let props_label = if is_zh { "属性(&R)" } else { "P&roperties" };

    let open_w = to_wide_null(open_label);
    let explore_w = to_wide_null(explore_label);
    let copy_w = to_wide_null(copy_label);
    let props_w = to_wide_null(props_label);

    unsafe {
        let _ = AppendMenuW(popup.0, MF_STRING, CMD_FALLBACK_OPEN, PCWSTR(open_w.as_ptr()));
        let _ = AppendMenuW(
            popup.0,
            MF_STRING,
            CMD_FALLBACK_EXPLORE,
            PCWSTR(explore_w.as_ptr()),
        );
        let _ = AppendMenuW(popup.0, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            popup.0,
            MF_STRING,
            CMD_FALLBACK_COPY_PATH,
            PCWSTR(copy_w.as_ptr()),
        );
        let _ = AppendMenuW(popup.0, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(
            popup.0,
            MF_STRING,
            CMD_FALLBACK_PROPERTIES,
            PCWSTR(props_w.as_ptr()),
        );
    }
    Ok(popup)
}

fn reveal_item_in_folder(path: &str) -> Result<(), String> {
    let wide = to_wide_null(path);
    let pidl_raw = unsafe { ILCreateFromPathW(PCWSTR(wide.as_ptr())) };
    if !pidl_raw.is_null() {
        let owned = OwnedPidl(pidl_raw);
        let hr = unsafe { SHOpenFolderAndSelectItems(owned.0 as *const ITEMIDLIST, None, 0) };
        if hr.is_ok() {
            return Ok(());
        }
    }

    let explorer = to_wide_null("explorer.exe");
    let params = to_wide_null(&format!("/select,\"{path}\""));
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: core::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpFile: PCWSTR(explorer.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut sei) }
        .map_err(|e| format!("ShellExecuteExW(explorer /select) failed for {path}: {e}"))
}

fn execute_shell_item(path: &str, opts: &ShellMenuExtraOptions) -> Result<(), String> {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    if opts.reveal_in_folder {
        return reveal_item_in_folder(path);
    }

    let file_w = to_wide_null(path);
    let verb_w = opts.verb.as_deref().map(to_wide_null);
    let args_w = opts.args.as_deref().map(to_wide_null);
    let dir_w = opts.working_dir.as_deref().map(to_wide_null);

    // 遵循 #579：短命子进程严禁 SEE_MASK_ASYNCOK，统一使用 SEE_MASK_NOASYNC 同步完成启动后再退出。
    let mut mask = SEE_MASK_NOASYNC;
    if opts.suppress_ui_errors {
        mask |= SEE_MASK_FLAG_NO_UI;
    }

    let mut sei = SHELLEXECUTEINFOW {
        cbSize: core::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: mask,
        lpVerb: verb_w
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        lpFile: PCWSTR(file_w.as_ptr()),
        lpParameters: args_w
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        lpDirectory: dir_w
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut sei) }
        .map_err(|e| format!("ShellExecuteExW(execute) failed for {path}: {e}"))
}

fn invoke_properties_dialog(
    path: &str,
    owner_hwnd: Option<u64>,
    theme_mode: &str,
    pump_dialogs: bool,
) -> Result<(), String> {
    apply_native_menu_theme(theme_mode);
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
    let verb = to_wide_null("properties");
    let file = to_wide_null(path);
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: core::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST | SEE_MASK_FLAG_NO_UI,
        hwnd: owner_hwnd
            .map(|v| HWND(v as *mut core::ffi::c_void))
            .unwrap_or_default(),
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut sei) }
        .map_err(|e| format!("ShellExecuteExW(properties) failed for {path}: {e}"))?;
    if pump_dialogs {
        pump_standalone_worker_dialogs_if_any();
    }
    Ok(())
}

fn bind_context_menu_for_path(
    path: &str,
    helper_hwnd: HWND,
) -> Result<(IContextMenu, OwnedPidl), String> {
    let wide = to_wide_null(path);
    let pidl_from_il = unsafe { ILCreateFromPathW(PCWSTR(wide.as_ptr())) };
    let owned_pidl = if !pidl_from_il.is_null() {
        OwnedPidl(pidl_from_il)
    } else {
        let mut abs_pidl: *mut ITEMIDLIST = core::ptr::null_mut();
        let mut sfgao = 0u32;
        unsafe {
            SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut abs_pidl, 0, Some(&mut sfgao))
        }
        .map_err(|e| format!("SHParseDisplayName failed for {path}: {e}"))?;
        if abs_pidl.is_null() {
            return Err(format!("SHParseDisplayName returned null PIDL for {path}"));
        }
        OwnedPidl(abs_pidl)
    };

    let mut child_pidl: *mut ITEMIDLIST = core::ptr::null_mut();
    if let Ok(parent) =
        unsafe { SHBindToParent::<IShellFolder>(owned_pidl.0, Some(&mut child_pidl)) }
        && !child_pidl.is_null()
    {
        let children = [child_pidl as *const ITEMIDLIST];
        if let Ok(ctx_menu) =
            unsafe { parent.GetUIObjectOf::<IContextMenu>(helper_hwnd, &children, None) }
        {
            return Ok((ctx_menu, owned_pidl));
        }

        // 回退 1：SHCreateDefaultContextMenu（覆盖部分非标准命名空间 / 虚拟外壳项）
        let mut child_mut = child_pidl;
        let mut dcm = DEFCONTEXTMENU {
            hwnd: helper_hwnd,
            psf: core::mem::ManuallyDrop::new(Some(parent)),
            cidl: 1,
            apidl: &mut child_mut,
            ..Default::default()
        };
        let default_res = unsafe { SHCreateDefaultContextMenu::<IContextMenu>(&dcm) };
        unsafe {
            core::mem::ManuallyDrop::drop(&mut dcm.psf);
        }
        if let Ok(ctx_menu) = default_res {
            return Ok((ctx_menu, owned_pidl));
        }
    }

    // 回退 2：通过 SHGetDesktopFolder 绑定完整绝对 PIDL
    if let Ok(desktop) = unsafe { SHGetDesktopFolder() } {
        let arr = [owned_pidl.0 as *const ITEMIDLIST];
        if let Ok(ctx_menu) =
            unsafe { desktop.GetUIObjectOf::<IContextMenu>(helper_hwnd, &arr, None) }
        {
            return Ok((ctx_menu, owned_pidl));
        }
    }

    Err(format!(
        "Failed to bind IContextMenu (GetUIObjectOf/SHCreateDefaultContextMenu/SHGetDesktopFolder) for {path}"
    ))
}

fn handle_fallback_command(
    cmd: usize,
    path: &str,
    owner: HWND,
    theme_mode: &str,
) -> Result<bool, String> {
    match cmd {
        CMD_FALLBACK_OPEN => {
            execute_shell_item(path, &ShellMenuExtraOptions::default())?;
            Ok(false)
        }
        CMD_FALLBACK_EXPLORE => {
            reveal_item_in_folder(path)?;
            Ok(false)
        }
        CMD_FALLBACK_COPY_PATH => {
            copy_text_to_clipboard(owner, path);
            Ok(false)
        }
        CMD_FALLBACK_PROPERTIES => {
            invoke_properties_dialog(path, Some(owner.0 as usize as u64), theme_mode, false)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn show_shell_context_menu(
    path: &str,
    screen_x: Option<i32>,
    screen_y: Option<i32>,
    extended_verbs: bool,
    opts: &ShellMenuExtraOptions,
) -> Result<(bool, bool, bool), String> {
    apply_native_menu_theme(&opts.theme_mode);

    let owner = create_hidden_menu_owner_window()?;
    let (x, y) = resolve_menu_popup_coords(screen_x, screen_y);

    unsafe {
        let _ = SetWindowPos(
            owner.hwnd,
            Some(HWND_TOPMOST),
            x,
            y,
            1,
            1,
            SWP_SHOWWINDOW | SWP_NOACTIVATE,
        );
    }

    const CMD_FIRST: u32 = 1;
    const CMD_LAST: u32 = 0x7FFF;

    let mut ctx_menu_holder: Option<(IContextMenu, OwnedPidl)> = None;
    let mut shell_popup: Option<OwnedPopupMenu> = None;
    let mut fallback_popup: Option<OwnedPopupMenu> = None;
    let mut menu_handlers_guard: Option<ActiveMenuHandlersGuard> = None;
    let mut is_fallback = false;

    if let Ok((ctx_menu, pidl)) = bind_context_menu_for_path(path, owner.hwnd)
        && let Ok(raw_menu) = unsafe { CreatePopupMenu() }
    {
        let popup = OwnedPopupMenu(raw_menu);
        let mut flags = CMF_NORMAL | CMF_EXPLORE | CMF_CANRENAME;
        if extended_verbs {
            flags |= CMF_EXTENDEDVERBS;
        }
        let cm2: Option<IContextMenu2> = ctx_menu.cast().ok();
        let cm3: Option<IContextMenu3> = ctx_menu.cast().ok();
        let q_hr = unsafe { ctx_menu.QueryContextMenu(popup.0, 0, CMD_FIRST, CMD_LAST, flags) };
        if q_hr.is_ok() && unsafe { GetMenuItemCount(Some(popup.0)) } > 0 {
            menu_handlers_guard = Some(ActiveMenuHandlersGuard::install(cm2, cm3));
            shell_popup = Some(popup);
            ctx_menu_holder = Some((ctx_menu, pidl));
        }
    }

    let active_hmenu = if let Some(ref p) = shell_popup {
        p.0
    } else {
        is_fallback = true;
        let is_zh = opts.is_zh.unwrap_or(true);
        let fb = create_fallback_menu(path, is_zh)?;
        let h = fb.0;
        fallback_popup = Some(fb);
        h
    };

    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = SetWindowPos(owner.hwnd, Some(HWND_TOPMOST), x, y, 1, 1, SWP_SHOWWINDOW);
        let _ = SetForegroundWindow(owner.hwnd);
    }
    let _ = drain_pending_messages();

    if is_automated_test_env() {
        drop(menu_handlers_guard);
        drop(fallback_popup);
        drop(shell_popup);
        drop(ctx_menu_holder);
        return Ok((false, false, false));
    }

    let tpm_flags = (TPM_RETURNCMD
        | TPM_RIGHTBUTTON
        | TPM_LEFTBUTTON
        | TPM_LEFTALIGN
        | TPM_TOPALIGN
        | TPM_VERPOSANIMATION)
        .0;
    let cmd = unsafe { TrackPopupMenuEx(active_hmenu, tpm_flags, x, y, owner.hwnd, None) };

    // 弹出菜单结束后立即解除 thread_local COM 指针并派发 WM_NULL（严禁 PostQuitMessage(0)）。
    drop(menu_handlers_guard);
    unsafe {
        let _ = PostMessageW(Some(owner.hwnd), WM_NULL, WPARAM(0), LPARAM(0));
    }

    if cmd.0 <= 0 {
        drop(fallback_popup);
        drop(shell_popup);
        drop(ctx_menu_holder);
        return Ok((false, true, false));
    }

    let mut needs_dialog_pump = false;
    if is_fallback {
        needs_dialog_pump =
            handle_fallback_command(cmd.0 as usize, path, owner.hwnd, &opts.theme_mode)?;
    } else if let Some((ref ctx_menu, _)) = ctx_menu_holder {
        let verb_id = (cmd.0 as u32).saturating_sub(CMD_FIRST) as usize;
        let mut mask = CMIC_MASK_UNICODE | CMIC_MASK_PTINVOKE;
        if extended_verbs {
            mask |= CMIC_MASK_SHIFT_DOWN;
        }
        let ici = CMINVOKECOMMANDINFOEX {
            cbSize: core::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
            fMask: mask,
            hwnd: owner.hwnd,
            lpVerb: PCSTR(verb_id as *const u8),
            lpVerbW: PCWSTR(verb_id as *const u16),
            nShow: SW_SHOWNORMAL.0,
            ptInvoke: POINT { x, y },
            ..Default::default()
        };
        unsafe { ctx_menu.InvokeCommand(&ici as *const CMINVOKECOMMANDINFOEX as *const _) }
            .map_err(|e| format!("IContextMenu::InvokeCommand failed: {e}"))?;

        // 120ms 预热泵让命令派生的属性页/子对话框完成初始化，随后移交同进程顶层窗保活循环。
        let warmup_until = Instant::now() + Duration::from_millis(120);
        while Instant::now() < warmup_until {
            if drain_pending_messages() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        needs_dialog_pump = true;
    }

    drop(fallback_popup);
    drop(shell_popup);
    drop(ctx_menu_holder);
    drop(owner);

    if needs_dialog_pump && !opts.defer_dialog_pump {
        pump_standalone_worker_dialogs_if_any();
    }
    Ok((true, false, needs_dialog_pump))
}

/// `--worker=shell-menu` 模式处理器。
#[derive(Debug, Default)]
pub struct ShellMenuHandler;

impl ShellMenuHandler {
    pub fn execute_request(req: &ShellMenuRequest) -> Result<ShellMenuResult, WorkerError> {
        let opts = ShellMenuExtraOptions::default();
        let (result, _) = Self::execute_request_with_options(req, &opts)?;
        Ok(result)
    }

    /// 带扩展选项执行 `shell-menu` 请求，返回 `(结果, 是否需要在写完结果后保活无模式弹窗)`。
    pub fn execute_request_with_options(
        req: &ShellMenuRequest,
        opts: &ShellMenuExtraOptions,
    ) -> Result<(ShellMenuResult, bool), WorkerError> {
        if req.output_path.trim().is_empty() {
            return Err(WorkerError::InvalidJob(
                "shell-menu outputPath must be non-empty".to_string(),
            ));
        }
        let paths = req.normalized_paths();
        if paths.is_empty() {
            return Err(WorkerError::InvalidJob(
                "shell-menu requires at least one non-empty path".to_string(),
            ));
        }
        for p in &paths {
            if !Path::new(p).exists() {
                return Err(WorkerError::Io(format!(
                    "shell-menu target path does not exist: {p}"
                )));
            }
        }

        let _com = StaComGuard::init().map_err(WorkerError::ExecutionFailed)?;

        if req.dry_run_for_test {
            if req.action == ShellMenuAction::ContextMenu {
                let _ = bind_context_menu_for_path(&paths[0], HWND::default())
                    .map_err(WorkerError::ExecutionFailed)?;
            }
            return Ok((
                ShellMenuResult {
                    ok: true,
                    invoked: false,
                    cancelled: false,
                    action: req.action,
                    resolved_paths: paths,
                    error: None,
                },
                false,
            ));
        }

        match req.action {
            ShellMenuAction::Execute => {
                execute_shell_item(&paths[0], opts).map_err(WorkerError::ExecutionFailed)?;
                Ok((
                    ShellMenuResult {
                        ok: true,
                        invoked: true,
                        cancelled: false,
                        action: req.action,
                        resolved_paths: paths,
                        error: None,
                    },
                    false,
                ))
            }
            ShellMenuAction::Properties => {
                invoke_properties_dialog(
                    &paths[0],
                    req.owner_hwnd,
                    &opts.theme_mode,
                    !opts.defer_dialog_pump,
                )
                .map_err(WorkerError::ExecutionFailed)?;
                Ok((
                    ShellMenuResult {
                        ok: true,
                        invoked: true,
                        cancelled: false,
                        action: req.action,
                        resolved_paths: paths,
                        error: None,
                    },
                    opts.defer_dialog_pump,
                ))
            }
            ShellMenuAction::ContextMenu => {
                let (invoked, cancelled, needs_pump) = show_shell_context_menu(
                    &paths[0],
                    req.screen_x,
                    req.screen_y,
                    req.extended_verbs,
                    opts,
                )
                .map_err(WorkerError::ExecutionFailed)?;
                Ok((
                    ShellMenuResult {
                        ok: true,
                        invoked,
                        cancelled,
                        action: req.action,
                        resolved_paths: paths,
                        error: None,
                    },
                    needs_pump && opts.defer_dialog_pump,
                ))
            }
        }
    }
}

impl WorkerHandler for ShellMenuHandler {
    fn mode(&self) -> WorkerMode {
        WorkerMode::ShellMenu
    }

    fn name(&self) -> &'static str {
        "shell_menu_worker"
    }

    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }
        let Some(job_path) = ctx.args.job_file.as_deref() else {
            return Err(WorkerError::MissingRequiredArg("--job"));
        };
        let raw = fs::read_to_string(job_path)
            .map_err(|e| WorkerError::InvalidJob(format!("read shell-menu job failed: {e}")))?;
        let raw_value: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| WorkerError::InvalidJob(format!("parse shell-menu json failed: {e}")))?;
        let req: ShellMenuRequest = serde_json::from_value(raw_value.clone())
            .map_err(|e| WorkerError::InvalidJob(format!("parse ShellMenuRequest failed: {e}")))?;
        let mut opts = ShellMenuExtraOptions::from_raw_json(&raw_value);
        opts.defer_dialog_pump = true;

        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }

        let (result, needs_dialog_pump) = Self::execute_request_with_options(&req, &opts)?;
        let json_out = serde_json::to_string_pretty(&result)
            .map_err(|e| WorkerError::ExecutionFailed(e.to_string()))?;
        atomic_write_str(Path::new(&req.output_path), &json_out)
            .map_err(|e| WorkerError::Io(format!("write shell-menu result failed: {e}")))?;

        t3k_info!(
            "ShellMenuHandler: action={:?} invoked={} cancelled={} paths={} keepAlive={} trace={}",
            req.action,
            result.invoked,
            result.cancelled,
            result.resolved_paths.len(),
            needs_dialog_pump,
            req.trace_id
        );

        // 在结果文件落盘后再进入无模式属性页/对话框保活循环，既保证父进程即时获得响应，又防止属性页随进程退出闪退。
        if needs_dialog_pump {
            pump_standalone_worker_dialogs_if_any();
        }
        Ok(0)
    }
}
