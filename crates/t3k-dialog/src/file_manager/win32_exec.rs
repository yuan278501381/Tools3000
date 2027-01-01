//! Win32 第三方文件管理器提权 Medium-IL 降权启动与静默执行子模块。
//!
//! 1:1 对齐 `main:src/core/utils/FileManagerLauncher.cpp:520-665`：
//! 1. 提权环境下优先经桌面 `IShellWindows(SWC_DESKTOP)` -> `IShellFolderViewDual::Application` ->
//!    `IShellDispatch2::ShellExecute` 以 Medium-IL 降权启动第三方管理器（保原生 OLE 拖放）；
//! 2. 次选复制桌面 `explorer.exe` (`GetShellWindow`) 主令牌调用 `CreateProcessWithTokenW` 降权启动；
//! 3. 再回退 `ShellExecuteExW(SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC)`（杜绝原生模态错误框）；
//! 4. 最终兜底 `CreateProcessW`（绕开全部 Shell 动词与 COM 注册表）。

#![cfg(windows)]

use std::ffi::c_void;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance, CoInitializeEx,
    CoUninitialize, IServiceProvider,
};
use windows::Win32::System::Threading::{
    CREATE_UNICODE_ENVIRONMENT, CreateProcessW, OpenProcess, PROCESS_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SEE_MASK_FLAG_NO_UI,
    SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SID_STopLevelBrowser, SVGIO_BACKGROUND, SWC_DESKTOP,
    SWFO_NEEDDISPATCH, ShellExecuteExW, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetShellWindow, GetWindowThreadProcessId, IsWindow, SW_SHOWNORMAL,
};
use windows::core::{BSTR, Interface, PCWSTR, PWSTR};

const TOKEN_QUERY_ACCESS: u32 = 0x0008;
const TOKEN_DUPLICATE_ACCESS: u32 = 0x0002;
const TOKEN_ASSIGN_PRIMARY_ACCESS: u32 = 0x0001;
const TOKEN_ADJUST_DEFAULT_ACCESS: u32 = 0x0080;
const TOKEN_ADJUST_SESSIONID_ACCESS: u32 = 0x0100;
const TOKEN_ELEVATION_CLASS: u32 = 20;
const SECURITY_IMPERSONATION_LEVEL_IMPERSONATION: u32 = 2;
const TOKEN_TYPE_PRIMARY: u32 = 1;
const LOGON_WITH_PROFILE_NONE: u32 = 0;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentProcess() -> *mut c_void;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(
        processhandle: *mut c_void,
        desiredaccess: u32,
        tokenhandle: *mut *mut c_void,
    ) -> i32;
    fn GetTokenInformation(
        tokenhandle: *mut c_void,
        tokeninformationclass: u32,
        tokeninformation: *mut c_void,
        tokeninformationlength: u32,
        returnlength: *mut u32,
    ) -> i32;
    fn DuplicateTokenEx(
        hexistingtoken: *mut c_void,
        dwdesiredaccess: u32,
        lptokenattributes: *const c_void,
        impersonationlevel: u32,
        tokentype: u32,
        phnewtoken: *mut *mut c_void,
    ) -> i32;
    fn CreateProcessWithTokenW(
        htoken: *mut c_void,
        dwlogonflags: u32,
        lpapplicationname: *const u16,
        lpcommandline: *mut u16,
        dwcreationflags: u32,
        lpenvironment: *const c_void,
        lpcurrentdirectory: *const u16,
        lpstartupinfo: *const STARTUPINFOW,
        lpprocessinformation: *mut PROCESS_INFORMATION,
    ) -> i32;
}

fn to_wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct ScopedSta(bool);
impl ScopedSta {
    fn new() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Self(hr.is_ok())
    }
}
impl Drop for ScopedSta {
    fn drop(&mut self) {
        if self.0 {
            unsafe { CoUninitialize() };
        }
    }
}

fn is_process_handle_elevated(proc_h: *mut c_void) -> Option<bool> {
    let mut tok: *mut c_void = std::ptr::null_mut();
    if unsafe { OpenProcessToken(proc_h, TOKEN_QUERY_ACCESS, &mut tok) } == 0 || tok.is_null() {
        return None;
    }
    let mut elev = 0u32;
    let mut ret_len = 0u32;
    let ok = unsafe {
        GetTokenInformation(
            tok,
            TOKEN_ELEVATION_CLASS,
            (&mut elev as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
            &mut ret_len,
        )
    };
    unsafe {
        let _ = CloseHandle(HANDLE(tok));
    }
    if ok != 0 { Some(elev != 0) } else { None }
}

fn is_current_process_elevated() -> bool {
    is_process_handle_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false)
}

/// 经桌面 Explorer `IShellDispatch2::ShellExecute` 以 Medium-IL 降权启动。
fn try_launch_via_desktop_shell_dispatch(clean_exe: &str, args: &str) -> bool {
    let _sta = ScopedSta::new();
    let Ok(shell_windows) =
        (unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) })
    else {
        return false;
    };
    let mut hwnd_desk = 0i32;
    let empty = VARIANT::default();
    let Ok(disp) = (unsafe {
        shell_windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd_desk, SWFO_NEEDDISPATCH)
    }) else {
        return false;
    };
    let Ok(sp) = disp.cast::<IServiceProvider>() else {
        return false;
    };
    let Ok(browser) = (unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) }) else {
        return false;
    };
    let Ok(view) = (unsafe { browser.QueryActiveShellView() }) else {
        return false;
    };
    let Ok(folder_view_dual) =
        (unsafe { view.GetItemObject::<IShellFolderViewDual>(SVGIO_BACKGROUND) })
    else {
        return false;
    };
    let Ok(app_disp) = (unsafe { folder_view_dual.Application() }) else {
        return false;
    };
    let Ok(shell_dispatch) = app_disp.cast::<IShellDispatch2>() else {
        return false;
    };

    let file_bstr = BSTR::from(clean_exe);
    let v_args = VARIANT::from(BSTR::from(args));
    let v_dir = VARIANT::from(BSTR::from(""));
    let v_op = VARIANT::from(BSTR::from("open"));
    let v_show = VARIANT::from(SW_SHOWNORMAL.0);

    unsafe {
        shell_dispatch
            .ShellExecute(&file_bstr, &v_args, &v_dir, &v_op, &v_show)
            .is_ok()
    }
}

/// 复制桌面 `explorer.exe` 主令牌经 `CreateProcessWithTokenW` 以 Medium-IL 降权启动。
fn try_launch_via_explorer_token(exe_path: Option<&str>, cmd_line: &str) -> bool {
    let shell_wnd = unsafe { GetShellWindow() };
    if shell_wnd.0.is_null() || !unsafe { IsWindow(Some(shell_wnd)).as_bool() } {
        return false;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(shell_wnd, Some(&mut pid));
    }
    if pid == 0 {
        return false;
    }
    let Ok(proc_h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    if is_process_handle_elevated(proc_h.0).unwrap_or(false) {
        unsafe {
            let _ = CloseHandle(proc_h);
        }
        return false;
    }
    let mut src_tok: *mut c_void = std::ptr::null_mut();
    let ok_open = unsafe {
        OpenProcessToken(
            proc_h.0,
            TOKEN_DUPLICATE_ACCESS | TOKEN_QUERY_ACCESS,
            &mut src_tok,
        )
    };
    unsafe {
        let _ = CloseHandle(proc_h);
    }
    if ok_open == 0 || src_tok.is_null() {
        return false;
    }
    let mut dup_tok: *mut c_void = std::ptr::null_mut();
    let desired = TOKEN_QUERY_ACCESS
        | TOKEN_DUPLICATE_ACCESS
        | TOKEN_ASSIGN_PRIMARY_ACCESS
        | TOKEN_ADJUST_DEFAULT_ACCESS
        | TOKEN_ADJUST_SESSIONID_ACCESS;
    let ok_dup = unsafe {
        DuplicateTokenEx(
            src_tok,
            desired,
            std::ptr::null(),
            SECURITY_IMPERSONATION_LEVEL_IMPERSONATION,
            TOKEN_TYPE_PRIMARY,
            &mut dup_tok,
        )
    };
    unsafe {
        let _ = CloseHandle(HANDLE(src_tok));
    }
    if ok_dup == 0 || dup_tok.is_null() {
        return false;
    }

    let exe_w = exe_path.map(to_wide_nul);
    let exe_ptr = exe_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr());
    let mut cmd_w = to_wide_nul(cmd_line);
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: SW_SHOWNORMAL.0 as u16,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    let ok = unsafe {
        CreateProcessWithTokenW(
            dup_tok,
            LOGON_WITH_PROFILE_NONE,
            exe_ptr,
            cmd_w.as_mut_ptr(),
            CREATE_UNICODE_ENVIRONMENT.0,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        )
    };
    unsafe {
        let _ = CloseHandle(HANDLE(dup_tok));
    }
    if ok != 0 {
        unsafe {
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
        true
    } else {
        false
    }
}

pub(crate) fn spawn_process_w(exe_path: Option<&str>, cmd_line: &str) -> bool {
    let exe_w = exe_path.map(to_wide_nul);
    let exe_ptr = exe_w
        .as_ref()
        .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
    let mut cmd_w = to_wide_nul(cmd_line);
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: SW_SHOWNORMAL.0 as u16,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    let ok = unsafe {
        CreateProcessW(
            exe_ptr,
            Some(PWSTR(cmd_w.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_UNICODE_ENVIRONMENT,
            None,
            PCWSTR::null(),
            &si,
            &mut pi,
        )
    };
    if ok.is_ok() {
        unsafe {
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
        true
    } else {
        false
    }
}

/// 静默拉起第三方文件管理器（提权环境优先 Medium-IL 降权启动保 OLE 拖放，失败再回退 `ShellExecuteExW(NO_UI)` -> `CreateProcessW`）。
pub(crate) fn launch_third_party_silent(clean_exe: &str, args: &str, is_bare_explorer: bool) -> bool {
    let cmd = if args.is_empty() {
        format!("\"{clean_exe}\"")
    } else {
        format!("\"{clean_exe}\" {args}")
    };
    let app_opt = if is_bare_explorer {
        None
    } else {
        Some(clean_exe)
    };

    if is_current_process_elevated() {
        if try_launch_via_desktop_shell_dispatch(clean_exe, args) {
            return true;
        }
        if try_launch_via_explorer_token(app_opt, &cmd) {
            return true;
        }
    }

    // 使用 SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC，消灭原生模态错误对话框
    let verb_w = to_wide_nul("open");
    let file_w = to_wide_nul(clean_exe);
    let params_w = if args.is_empty() {
        None
    } else {
        Some(to_wide_nul(args))
    };
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpVerb: PCWSTR(verb_w.as_ptr()),
        lpFile: PCWSTR(file_w.as_ptr()),
        lpParameters: params_w
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    if unsafe { ShellExecuteExW(&mut sei).is_ok() } {
        return true;
    }

    spawn_process_w(app_opt, &cmd)
}
