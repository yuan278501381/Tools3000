//! P1 纯原生输入注入、前景窗口解析、简体/繁体转换、剪贴板图像读取与受控自启辅助 (`input_exec.rs`)。
//!
//! 严格遵守工程红线：
//! - 全部合成输入均打上分层签名（`TAG_INTERNAL_TEXT_EXPANDER` / `TAG_REMAPPER_OUTPUT` / `TAG_REMAPPER_INTERNAL` /
//!   `TAG_INTERNAL_MOUSE`），绝不触发自环；
//! - 宏延迟 / 外部程序启动 / COM Explorer 路径查询一律不阻塞 1000Hz 钩子回调；
//! - 严守 Rule-R6（COM 作用域绝不 `.detach()`）与 Rule-H1（0 进程内文件弹窗 / Shell 图标加载器）。

use std::ffi::{OsStr, c_void};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::json;
use t3k_actions::{BuiltinCommand, BuiltinCommandBus, CommandExecutionContext};
use t3k_clipboard::ScopedClipboardSession;
use t3k_gesture::{
    ActionType as GestureActionType, BuiltinCommand as GestureBuiltinCommand, GestureAction,
    KeyStroke as GestureKeyStroke, MouseEventType, TriggerMode as GestureTriggerMode,
};
use t3k_hooks::constants::{
    APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN, TAG_INTERNAL_KB,
    TAG_INTERNAL_MOUSE, TAG_INTERNAL_REMAPPER, TAG_INTERNAL_TEXT_EXPANDER, TAG_REMAPPER_OUTPUT,
    VK_BACK, VK_CAPITAL, VK_ESCAPE, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN,
    VK_RCONTROL, VK_RETURN, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_TAB,
};
use t3k_ipc::{AutoStartPolicy, FrameShmHeader, MessageBridge, SharedMemoryMapping};
use t3k_logging::t3k_warn;
use t3k_remapper::{
    KeyboardDispatchCommand, MacroStepSpec, MouseRemapActionKind, MouseRemapButton,
    MouseRemapDecision, MouseTargetType, ProgramLaunchSpec, TaggedKeySynthesis, parse_combo_string,
    parse_key_name_to_vk,
};
use t3k_text_expander::{LocalDateTime, TextExpanderRule};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM};
use windows::Win32::System::Com::{
    CLSCTX_ALL, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
    CoCreateInstance, CoInitializeEx, CoUninitialize, DISPATCH_PROPERTYGET, DISPPARAMS, IDispatch,
    IServiceProvider,
};
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, OpenProcess, PROCESS_INFORMATION,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    STARTF_USESHOWWINDOW, STARTUPINFOW,
};
use windows::Win32::System::Variant::{VARIANT, VT_BSTR, VariantClear};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayout, GetKeyboardState, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, MapVirtualKeyW,
    SendInput, ToUnicodeEx, VIRTUAL_KEY,
};
use windows::Win32::UI::Shell::{
    IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SID_STopLevelBrowser,
    SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, GetClassNameW, GetForegroundWindow, GetWindowTextW,
    GetWindowThreadProcessId, SW_HIDE, SW_SHOWNORMAL,
};
use windows::core::{BOOL, BSTR, GUID, Interface, PCWSTR, PWSTR};

const CF_DIB: u32 = 8;
const CF_DIBV5: u32 = 17;
const LCMAP_SIMPLIFIED_CHINESE: u32 = 0x0200_0000;
const LCMAP_TRADITIONAL_CHINESE: u32 = 0x0400_0000;
const LOCALE_USER_DEFAULT_NAME: &str = "!x-sys-default-locale";
const XBUTTON1_DATA: u32 = 0x0001;
const XBUTTON2_DATA: u32 = 0x0002;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LCMapStringEx(
        lpLocaleName: *const u16,
        dwMapFlags: u32,
        lpSrcStr: *const u16,
        cchSrc: i32,
        lpDestStr: *mut u16,
        cchDest: i32,
        lpVersionInformation: *const c_void,
        lpReserved: *const c_void,
        sortHandle: isize,
    ) -> i32;
    fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hMem: *mut c_void) -> i32;
    fn GlobalSize(hMem: *mut c_void) -> usize;
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClipboardFormatW(lpszFormat: *const u16) -> u32;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn GetClipboardData(uFormat: u32) -> *mut c_void;
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

// ── 1. Win32 SendInput 合成原语 ──────────────────────────────────────────────

#[inline]
fn is_extended_vk_win32(vk: u32) -> bool {
    matches!(
        vk,
        0x21..=0x28 | 0x2C..=0x2E | 0x5B..=0x5D | 0x6F | 0x90 | 0xA3 | 0xA5
    )
}

fn make_vk_input(vk: u32, is_key_up: bool, extended: bool, extra_info: usize) -> INPUT {
    let scan = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC) } as u16;
    let mut flags = Default::default();
    if is_key_up {
        flags |= KEYEVENTF_KEYUP;
    }
    if extended || is_extended_vk_win32(vk) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk as u16),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: extra_info,
            },
        },
    }
}

fn make_unicode_inputs(ch: char, extra_info: usize, out: &mut Vec<INPUT>) {
    let mut buf = [0u16; 2];
    for &unit in ch.encode_utf16(&mut buf).iter() {
        out.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE,
                    time: 0,
                    dwExtraInfo: extra_info,
                },
            },
        });
        out.push(INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: unit,
                    dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: extra_info,
                },
            },
        });
    }
}

pub fn dispatch_inputs(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    #[cfg(windows)]
    unsafe {
        let _ = SendInput(inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

pub fn send_vk_event(vk: u32, is_key_up: bool, extended: bool, extra_info: usize) {
    if vk == 0 {
        return;
    }
    let inp = [make_vk_input(vk, is_key_up, extended, extra_info)];
    dispatch_inputs(&inp);
}

pub fn send_vk_tap(vk: u32, extra_info: usize) {
    if vk == 0 {
        return;
    }
    let ext = is_extended_vk_win32(vk);
    let inp = [
        make_vk_input(vk, false, ext, extra_info),
        make_vk_input(vk, true, ext, extra_info),
    ];
    dispatch_inputs(&inp);
}

fn push_modifier_mask_transitions(
    mods_mask: u8,
    is_key_up: bool,
    extra_info: usize,
    out: &mut Vec<INPUT>,
) {
    if (mods_mask & APP_MOD_MASK_CTRL) != 0 {
        out.push(make_vk_input(VK_LCONTROL, is_key_up, false, extra_info));
    }
    if (mods_mask & APP_MOD_MASK_ALT) != 0 {
        out.push(make_vk_input(VK_LMENU, is_key_up, false, extra_info));
    }
    if (mods_mask & APP_MOD_MASK_SHIFT) != 0 {
        out.push(make_vk_input(VK_LSHIFT, is_key_up, false, extra_info));
    }
    if (mods_mask & APP_MOD_MASK_WIN) != 0 {
        out.push(make_vk_input(VK_LWIN, is_key_up, true, extra_info));
    }
}

fn release_source_modifiers_if_needed(source_mods: u8, target_mods: u8, out: &mut Vec<INPUT>) {
    let to_release = source_mods & !target_mods;
    if (to_release & APP_MOD_MASK_CTRL) != 0 {
        out.push(make_vk_input(VK_LCONTROL, true, false, TAG_INTERNAL_REMAPPER));
        out.push(make_vk_input(VK_RCONTROL, true, true, TAG_INTERNAL_REMAPPER));
    }
    if (to_release & APP_MOD_MASK_ALT) != 0 {
        out.push(make_vk_input(VK_LMENU, true, false, TAG_INTERNAL_REMAPPER));
        out.push(make_vk_input(VK_RMENU, true, true, TAG_INTERNAL_REMAPPER));
    }
    if (to_release & APP_MOD_MASK_SHIFT) != 0 {
        out.push(make_vk_input(VK_LSHIFT, true, false, TAG_INTERNAL_REMAPPER));
        out.push(make_vk_input(VK_RSHIFT, true, false, TAG_INTERNAL_REMAPPER));
    }
    if (to_release & APP_MOD_MASK_WIN) != 0 {
        out.push(make_vk_input(VK_LWIN, true, true, TAG_INTERNAL_REMAPPER));
        out.push(make_vk_input(VK_RWIN, true, true, TAG_INTERNAL_REMAPPER));
    }
}

pub fn send_combo(target_mods: u8, source_mods: u8, vk: u32, output_tag: usize) {
    if vk == 0 {
        return;
    }
    let mut seq = Vec::with_capacity(16);
    release_source_modifiers_if_needed(source_mods, target_mods, &mut seq);
    push_modifier_mask_transitions(target_mods, false, output_tag, &mut seq);
    let ext = is_extended_vk_win32(vk);
    seq.push(make_vk_input(vk, false, ext, output_tag));
    seq.push(make_vk_input(vk, true, ext, output_tag));
    push_modifier_mask_transitions(target_mods, true, output_tag, &mut seq);
    dispatch_inputs(&seq);
}

pub fn send_unicode_text(text: &str, extra_info: usize, shift_enter_for_newline: bool) {
    if text.is_empty() {
        return;
    }
    let mut seq = Vec::with_capacity(text.len().saturating_mul(2).min(2048));
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\r' && chars.peek() == Some(&'\n') {
            let _ = chars.next();
            push_newline_input(shift_enter_for_newline, extra_info, &mut seq);
        } else if ch == '\n' || ch == '\r' {
            push_newline_input(shift_enter_for_newline, extra_info, &mut seq);
        } else if ch == '\t' {
            seq.push(make_vk_input(VK_TAB, false, false, extra_info));
            seq.push(make_vk_input(VK_TAB, true, false, extra_info));
        } else {
            make_unicode_inputs(ch, extra_info, &mut seq);
        }
        if seq.len() >= 256 {
            dispatch_inputs(&seq);
            seq.clear();
        }
    }
    dispatch_inputs(&seq);
}

fn push_newline_input(shift_enter: bool, extra_info: usize, out: &mut Vec<INPUT>) {
    if shift_enter {
        out.push(make_vk_input(VK_SHIFT, false, false, extra_info));
    }
    out.push(make_vk_input(VK_RETURN, false, false, extra_info));
    out.push(make_vk_input(VK_RETURN, true, false, extra_info));
    if shift_enter {
        out.push(make_vk_input(VK_SHIFT, true, false, extra_info));
    }
}

/// 文本扩展器替换注入：带 `TAG_INTERNAL_TEXT_EXPANDER` 签名发送退格 + 有界退格等待 + 展开文本 + 光标左移，绝不重入。
pub fn execute_text_expansion_injection(
    erase_backspaces: usize,
    expanded_text: &str,
    move_left_steps: usize,
) {
    let mut seq = Vec::with_capacity(
        (erase_backspaces * 2) + (expanded_text.len() * 2) + (move_left_steps * 2),
    );
    for _ in 0..erase_backspaces.min(256) {
        seq.push(make_vk_input(VK_BACK, false, false, TAG_INTERNAL_TEXT_EXPANDER));
        seq.push(make_vk_input(VK_BACK, true, false, TAG_INTERNAL_TEXT_EXPANDER));
    }
    if !seq.is_empty() {
        dispatch_inputs(&seq);
        seq.clear();
        if !expanded_text.is_empty() || move_left_steps > 0 {
            let wait_ms = t3k_text_expander::compute_post_backspace_delay_ms(erase_backspaces);
            if wait_ms > 0 {
                thread::sleep(Duration::from_millis(u64::from(wait_ms)));
            }
        }
    }
    send_unicode_text(expanded_text, TAG_INTERNAL_TEXT_EXPANDER, true);
    for _ in 0..move_left_steps.min(512) {
        seq.push(make_vk_input(VK_LEFT, false, true, TAG_INTERNAL_TEXT_EXPANDER));
        seq.push(make_vk_input(VK_LEFT, true, true, TAG_INTERNAL_TEXT_EXPANDER));
        if seq.len() >= 128 {
            dispatch_inputs(&seq);
            seq.clear();
        }
    }
    dispatch_inputs(&seq);
}

// ── 2. 键盘/鼠标映射命令执行 ──────────────────────────────────────────────────

#[cfg(windows)]
fn try_activate_or_toggle_existing_window(exe_path: &str, toggle_minimize: bool) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, IsIconic, IsWindowVisible, SW_MINIMIZE, SW_RESTORE, SetForegroundWindow,
        ShowWindow,
    };

    let target_name = exe_path
        .trim_matches('"')
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if target_name.is_empty() || !target_name.ends_with(".exe") {
        return false;
    }

    struct MatchCtx {
        target_name: String,
        found: Option<HWND>,
    }
    unsafe extern "system" fn enum_proc(hwnd: HWND, lp: LPARAM) -> BOOL {
        let ctx = unsafe { &mut *(lp.0 as *mut MatchCtx) };
        if ctx.found.is_some() {
            return BOOL(0);
        }
        if !unsafe { IsWindowVisible(hwnd).as_bool() } {
            return BOOL(1);
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == 0 {
            return BOOL(1);
        }
        let exe = query_process_exe_base_lower(pid);
        if exe == ctx.target_name {
            let mut title = [0u16; 16];
            let title_len = unsafe { GetWindowTextW(hwnd, &mut title) };
            if title_len > 0 {
                ctx.found = Some(hwnd);
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut ctx = MatchCtx {
        target_name,
        found: None,
    };
    let _ = unsafe { EnumWindows(Some(enum_proc), LPARAM((&mut ctx as *mut MatchCtx) as isize)) };
    let Some(hwnd) = ctx.found else {
        return false;
    };
    let fg = unsafe { GetForegroundWindow() };
    if toggle_minimize && fg == hwnd && !unsafe { IsIconic(hwnd).as_bool() } {
        unsafe {
            let _ = ShowWindow(hwnd, SW_MINIMIZE);
        }
        return true;
    }
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
    true
}

#[cfg(windows)]
#[link(name = "advapi32")]
unsafe extern "system" {
    fn CreateProcessAsUserW(
        hToken: HANDLE,
        lpApplicationName: *const u16,
        lpCommandLine: *mut u16,
        lpProcessAttributes: *const c_void,
        lpThreadAttributes: *const c_void,
        bInheritHandles: i32,
        dwCreationFlags: u32,
        lpEnvironment: *const c_void,
        lpCurrentDirectory: *const u16,
        lpStartupInfo: *const STARTUPINFOW,
        lpProcessInformation: *mut PROCESS_INFORMATION,
    ) -> i32;
}

/// 外部程序启动权限路由策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProgramLaunchRoute {
    /// 显式要求管理员权限 (`runAsAdmin = true`)：经 `ShellExecuteExW("runas")` 启动。
    ElevatedRunAs,
    /// 当前宿主已提权但目标无需管理员 (`!run_as_admin && host_elevated`)：强制降权至 Medium-IL 启动，避免子进程继承高权限导致 UIPI 隔离。
    DemotedMediumIl,
    /// 当前宿主非提权且目标无需管理员：普通权限直接启动。
    DirectUnprivileged,
}

#[inline]
pub(crate) const fn select_program_launch_route(
    run_as_admin: bool,
    host_is_elevated: bool,
) -> ProgramLaunchRoute {
    if run_as_admin {
        ProgramLaunchRoute::ElevatedRunAs
    } else if host_is_elevated {
        ProgramLaunchRoute::DemotedMediumIl
    } else {
        ProgramLaunchRoute::DirectUnprivileged
    }
}

#[cfg(windows)]
fn quote_win_arg(arg: &str) -> String {
    if !arg.is_empty() && !arg.chars().any(|c| c == ' ' || c == '\t' || c == '"') {
        return arg.to_string();
    }
    let mut out = String::with_capacity(arg.len() + 2);
    out.push('"');
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                for _ in 0..(backslashes * 2 + 1) {
                    out.push('\\');
                }
                out.push('"');
                backslashes = 0;
            }
            _ => {
                for _ in 0..backslashes {
                    out.push('\\');
                }
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    for _ in 0..(backslashes * 2) {
        out.push('\\');
    }
    out.push('"');
    out
}

#[cfg(windows)]
fn try_launch_via_desktop_shell_dispatch(spec: &ProgramLaunchSpec, path: &str) -> bool {
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    struct StaGuard(bool);
    impl Drop for StaGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let _sta = StaGuard(hr.is_ok());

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

    let file_bstr = BSTR::from(path);
    let v_args = VARIANT::from(BSTR::from(spec.args.trim()));
    let v_dir = VARIANT::from(BSTR::from(spec.working_dir.trim().trim_matches('"')));
    let v_op = VARIANT::from(BSTR::from("open"));
    let v_show = VARIANT::from(if spec.hide_window {
        SW_HIDE.0
    } else {
        SW_SHOWNORMAL.0
    });
    unsafe {
        shell_dispatch
            .ShellExecute(&file_bstr, &v_args, &v_dir, &v_op, &v_show)
            .is_ok()
    }
}

#[cfg(windows)]
fn try_launch_exe_demoted_medium_il(spec: &ProgramLaunchSpec, path: &str) -> bool {
    let Ok(token) = t3k_isolation::build_medium_il_demoted_token() else {
        return false;
    };
    let mut cmd_parts = vec![quote_win_arg(path)];
    if !spec.args.trim().is_empty() {
        for tok in split_command_args(&spec.args) {
            cmd_parts.push(quote_win_arg(&tok));
        }
    }
    let mut cmd_w = to_wide_null(&cmd_parts.join(" "));
    let app_w = to_wide_null(path);
    let dir_clean = spec.working_dir.trim().trim_matches('"');
    let dir_w = (!dir_clean.is_empty()).then(|| to_wide_null(dir_clean));

    let mut env_pairs: Vec<(String, String)> = std::env::vars().collect();
    env_pairs.sort_by_key(|a| a.0.to_ascii_lowercase());
    let mut env_block: Vec<u16> = Vec::new();
    for (k, v) in env_pairs {
        env_block.extend(OsStr::new(&format!("{k}={v}")).encode_wide());
        env_block.push(0);
    }
    env_block.push(0);

    let flags = CREATE_UNICODE_ENVIRONMENT.0
        | if spec.hide_window {
            CREATE_NO_WINDOW.0
        } else {
            0
        };
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: if spec.hide_window {
            SW_HIDE.0 as u16
        } else {
            SW_SHOWNORMAL.0 as u16
        },
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    let ok = unsafe {
        CreateProcessAsUserW(
            token.raw_handle(),
            app_w.as_ptr(),
            cmd_w.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            flags,
            env_block.as_ptr().cast(),
            dir_w.as_ref().map_or(std::ptr::null(), |v| v.as_ptr()),
            &si,
            &mut pi,
        )
    };
    if ok == 0 {
        return false;
    }
    unsafe {
        if !pi.hThread.is_invalid() && !pi.hThread.0.is_null() {
            let _ = CloseHandle(pi.hThread);
        }
        if !pi.hProcess.is_invalid() && !pi.hProcess.0.is_null() {
            let _ = CloseHandle(pi.hProcess);
        }
    }
    true
}

#[cfg(windows)]
fn shell_execute_program_spec(spec: &ProgramLaunchSpec, path: &str, verb: &str) -> bool {
    use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};

    let verb_w = to_wide_null(verb);
    let file_w = to_wide_null(path);
    let args_w = if spec.args.trim().is_empty() {
        None
    } else {
        Some(to_wide_null(spec.args.trim()))
    };
    let dir_w = if spec.working_dir.trim().is_empty() {
        None
    } else {
        Some(to_wide_null(spec.working_dir.trim()))
    };
    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: PCWSTR(verb_w.as_ptr()),
        lpFile: PCWSTR(file_w.as_ptr()),
        lpParameters: args_w
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        lpDirectory: dir_w
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr())),
        nShow: if spec.hide_window { SW_HIDE.0 } else { SW_SHOWNORMAL.0 },
        ..Default::default()
    };
    let ok = unsafe { ShellExecuteExW(&mut sei).is_ok() };
    if !sei.hProcess.is_invalid() && !sei.hProcess.0.is_null() {
        unsafe {
            let _ = CloseHandle(sei.hProcess);
        }
    }
    ok
}

pub fn launch_program_spec(spec: &ProgramLaunchSpec) {
    let path = spec.path.trim().trim_matches('"');
    if path.is_empty() {
        return;
    }

    // 1. 三态运行模式：GUI 程序在非 AlwaysNew 且非静默隐藏窗口模式下，优先激活或切换已有实例
    #[cfg(windows)]
    if !spec.hide_window && spec.run_mode != t3k_remapper::ProgramRunMode::AlwaysNew {
        let toggle = spec.run_mode == t3k_remapper::ProgramRunMode::ToggleOrRun;
        if try_activate_or_toggle_existing_window(path, toggle) {
            return;
        }
    }

    let host_elevated = {
        #[cfg(windows)]
        {
            crate::elevation::is_current_process_elevated()
        }
        #[cfg(not(windows))]
        {
            false
        }
    };
    let is_exe = path.to_ascii_lowercase().ends_with(".exe");

    match select_program_launch_route(spec.run_as_admin, host_elevated) {
        ProgramLaunchRoute::ElevatedRunAs => {
            #[cfg(windows)]
            if !shell_execute_program_spec(spec, path, "runas") {
                t3k_warn!("提权启动外部程序被取消或失败: path={path}");
            }
        }
        ProgramLaunchRoute::DemotedMediumIl => {
            #[cfg(windows)]
            {
                let launched = if is_exe && spec.hide_window {
                    try_launch_exe_demoted_medium_il(spec, path)
                        || try_launch_via_desktop_shell_dispatch(spec, path)
                } else {
                    try_launch_via_desktop_shell_dispatch(spec, path)
                        || (is_exe && try_launch_exe_demoted_medium_il(spec, path))
                };
                if !launched {
                    t3k_warn!("提权宿主降权 Medium-IL 启动外部程序失败（拒绝继承高权限回退）: path={path}");
                }
            }
        }
        ProgramLaunchRoute::DirectUnprivileged => {
            #[cfg(windows)]
            if !is_exe && shell_execute_program_spec(spec, path, "open") {
                return;
            }
            let mut cmd = Command::new(path);
            if !spec.args.trim().is_empty() {
                for tok in split_command_args(&spec.args) {
                    cmd.arg(tok);
                }
            }
            if !spec.working_dir.trim().is_empty() {
                cmd.current_dir(spec.working_dir.trim().trim_matches('"'));
            }
            if spec.hide_window {
                cmd.creation_flags(CREATE_NO_WINDOW.0);
            }
            if let Err(err) = cmd.spawn() {
                #[cfg(windows)]
                if shell_execute_program_spec(spec, path, "open") {
                    return;
                }
                t3k_warn!("键盘/鼠标映射启动外部程序失败: path={}, err={err}", path);
            }
        }
    }
}

/// 解析鼠标映射 `Program` 目标载荷（同时兼容 JSON 对象序列化串与原始路径字符串）。
pub fn parse_program_launch_spec_value(raw: &str) -> ProgramLaunchSpec {
    let trimmed = raw.trim();
    if trimmed.starts_with('{')
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed)
        && let Some(obj) = val.as_object()
    {
        let str_field = |k1: &str, k2: &str| -> String {
            obj.get(k1)
                .or_else(|| obj.get(k2))
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let bool_field = |k1: &str, k2: &str, default_val: bool| -> bool {
            obj.get(k1)
                .or_else(|| obj.get(k2))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(default_val)
        };
        let run_mode_raw = str_field("runMode", "run_mode");
        let run_mode = match run_mode_raw.trim().to_ascii_lowercase().as_str() {
            "toggle_or_run" | "toggle_min_restore" => t3k_remapper::ProgramRunMode::ToggleOrRun,
            "always_new" => t3k_remapper::ProgramRunMode::AlwaysNew,
            _ => t3k_remapper::ProgramRunMode::ActivateOrRun,
        };
        return ProgramLaunchSpec {
            path: str_field("path", "program"),
            args: str_field("args", "arguments"),
            working_dir: str_field("workingDir", "working_dir"),
            hide_window: bool_field("hideWindow", "hide_window", false),
            run_as_admin: bool_field("runAsAdmin", "run_as_admin", false),
            run_mode,
        };
    }
    ProgramLaunchSpec {
        path: trimmed.to_string(),
        hide_window: false,
        ..Default::default()
    }
}

fn split_command_args(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in raw.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn execute_macro_steps(steps: &[MacroStepSpec], strip_source_mods: bool, source_mods: u8) {
    if strip_source_mods && source_mods != 0 {
        let mut rel = Vec::new();
        release_source_modifiers_if_needed(source_mods, 0, &mut rel);
        dispatch_inputs(&rel);
    }
    for step in steps {
        if step.delay_ms > 0 {
            thread::sleep(Duration::from_millis(u64::from(step.delay_ms.min(10_000))));
        }
        match step.kind.trim().to_ascii_lowercase().as_str() {
            "delay" | "sleep" => {
                if let Ok(ms) = step.value.trim().parse::<u64>() {
                    thread::sleep(Duration::from_millis(ms.min(10_000)));
                }
            }
            "text" => {
                send_unicode_text(&step.value, TAG_REMAPPER_OUTPUT, false);
            }
            "key_down" | "keydown" => {
                let vk = parse_key_name_to_vk(&step.value);
                send_vk_event(vk, false, is_extended_vk_win32(vk), TAG_REMAPPER_OUTPUT);
            }
            "key_up" | "keyup" => {
                let vk = parse_key_name_to_vk(&step.value);
                send_vk_event(vk, true, is_extended_vk_win32(vk), TAG_REMAPPER_OUTPUT);
            }
            "combo" | "shortcut" => {
                if let Some((mods, vk)) = parse_combo_string(&step.value) {
                    send_combo(mods, 0, vk, TAG_REMAPPER_OUTPUT);
                }
            }
            _ => {
                if let Some((mods, vk)) = parse_combo_string(&step.value) {
                    send_combo(mods, 0, vk, TAG_REMAPPER_OUTPUT);
                } else {
                    let vk = parse_key_name_to_vk(&step.value);
                    send_vk_tap(vk, TAG_REMAPPER_OUTPUT);
                }
            }
        }
    }
}

pub fn execute_builtin_command_code(
    command_id: &str,
    param: &str,
    bus: &Arc<BuiltinCommandBus>,
    bridge: &Arc<MessageBridge>,
) {
    let (hwnd, exe, cls) = probe_foreground_window_info();
    let ctx = CommandExecutionContext {
        target_window_hwnd: hwnd as usize,
        target_class_name: cls,
        target_process_exe: exe,
        param: param.to_string(),
        prefer_foreground_window: true,
        ..Default::default()
    };
    if let Some(cmd) = BuiltinCommand::from_code(command_id) {
        let _ = bus.execute(cmd, &ctx);
        return;
    }
    // 尝试映射常见的热键/工具命令到 RPC 总线
    let _ = bridge.dispatch_sync(t3k_extension_sdk::RpcRequest {
        method: command_id.to_string(),
        trace_id: String::new(),
        payload: if param.trim().is_empty() {
            json!({})
        } else {
            json!({ "param": param })
        },
    });
}

/// 分发键盘映射决策命令列表（同步项立即经 `SendInput` 注入，耗时/宏/启动项异步离钩线程执行）。
pub fn execute_keyboard_commands(
    commands: Vec<KeyboardDispatchCommand>,
    bus: &Arc<BuiltinCommandBus>,
    bridge: &Arc<MessageBridge>,
) {
    for cmd in commands {
        match cmd {
            KeyboardDispatchCommand::KeySynthesis(synth) => {
                send_vk_event(synth.vk, synth.is_key_up, synth.extended, synth.extra_info);
            }
            KeyboardDispatchCommand::SendCombo {
                target_mods,
                source_mods,
                vk,
                output_tag,
            } => {
                send_combo(target_mods, source_mods, vk, output_tag);
            }
            KeyboardDispatchCommand::SendText {
                text,
                source_mods,
                control_tag,
            } => {
                if source_mods != 0 {
                    let mut rel = Vec::new();
                    release_source_modifiers_if_needed(source_mods, 0, &mut rel);
                    dispatch_inputs(&rel);
                }
                send_unicode_text(&text, control_tag, false);
            }
            KeyboardDispatchCommand::TapToggleCaps { output_tag } => {
                send_vk_tap(VK_CAPITAL, output_tag);
            }
            KeyboardDispatchCommand::TapEscape { output_tag } => {
                send_vk_tap(VK_ESCAPE, output_tag);
            }
            KeyboardDispatchCommand::LaunchProgram { spec } => {
                thread::spawn(move || launch_program_spec(&spec));
            }
            KeyboardDispatchCommand::ExecCommand { command_id, param } => {
                let bus_c = Arc::clone(bus);
                let br_c = Arc::clone(bridge);
                thread::spawn(move || execute_builtin_command_code(&command_id, &param, &bus_c, &br_c));
            }
            KeyboardDispatchCommand::ExecMacro {
                sequence,
                strip_source_mods,
                source_mods,
            } => {
                thread::spawn(move || execute_macro_steps(&sequence.steps, strip_source_mods, source_mods));
            }
            KeyboardDispatchCommand::ExecWorkflow { workflow_id, .. } => {
                let br_c = Arc::clone(bridge);
                thread::spawn(move || {
                    let _ = br_c.dispatch_sync(t3k_extension_sdk::RpcRequest {
                        method: "workflow.execute".to_string(),
                        trace_id: String::new(),
                        payload: json!({ "id": workflow_id }),
                    });
                });
            }
        }
    }
}

pub fn send_tagged_key_sequence(seq: &[TaggedKeySynthesis]) {
    if seq.is_empty() {
        return;
    }
    let inputs: Vec<INPUT> = seq
        .iter()
        .map(|s| make_vk_input(s.vk, s.is_key_up, s.extended, s.extra_info))
        .collect();
    dispatch_inputs(&inputs);
}

pub fn reinject_native_mouse_button_click(btn: MouseRemapButton) {
    let (down_flag, up_flag, mouse_data) = match btn {
        MouseRemapButton::Middle => (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0),
        MouseRemapButton::X1 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON1_DATA),
        MouseRemapButton::X2 => (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON2_DATA),
        MouseRemapButton::None | MouseRemapButton::TiltLeft | MouseRemapButton::TiltRight => return,
    };
    let inputs = [
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: mouse_data,
                    dwFlags: down_flag,
                    time: 0,
                    dwExtraInfo: TAG_INTERNAL_MOUSE,
                },
            },
        },
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: mouse_data,
                    dwFlags: up_flag,
                    time: 0,
                    dwExtraInfo: TAG_INTERNAL_MOUSE,
                },
            },
        },
    ];
    dispatch_inputs(&inputs);
}

pub fn reinject_gesture_trigger_click(ev_kind: MouseEventType) {
    let (down_flag, up_flag, mouse_data) = match ev_kind {
        MouseEventType::RightDown | MouseEventType::RightUp => {
            (MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, 0)
        }
        MouseEventType::MiddleDown | MouseEventType::MiddleUp => {
            (MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, 0)
        }
        MouseEventType::X1Down | MouseEventType::X1Up => {
            (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON1_DATA)
        }
        MouseEventType::X2Down | MouseEventType::X2Up => {
            (MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, XBUTTON2_DATA)
        }
        _ => (MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, 0),
    };
    let inputs = [
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: mouse_data,
                    dwFlags: down_flag,
                    time: 0,
                    dwExtraInfo: TAG_INTERNAL_MOUSE,
                },
            },
        },
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: mouse_data,
                    dwFlags: up_flag,
                    time: 0,
                    dwExtraInfo: TAG_INTERNAL_MOUSE,
                },
            },
        },
    ];
    dispatch_inputs(&inputs);
}

pub fn execute_mouse_remap_decision(
    dec: MouseRemapDecision,
    bus: &Arc<BuiltinCommandBus>,
    bridge: &Arc<MessageBridge>,
) {
    match dec.action {
        MouseRemapActionKind::None | MouseRemapActionKind::SuppressOnly => {}
        MouseRemapActionKind::ReplayNativeClick => {
            let btn = dec.replay_button;
            thread::spawn(move || reinject_native_mouse_button_click(btn));
        }
        MouseRemapActionKind::DispatchRule => {
            if !dec.output_key_sequence.is_empty() {
                send_tagged_key_sequence(&dec.output_key_sequence);
                return;
            }
            let Some(rule) = dec.matched_rule else {
                return;
            };
            match rule.target_type {
                MouseTargetType::Key => {
                    let vk = parse_key_name_to_vk(&rule.target_value);
                    send_vk_tap(vk, TAG_REMAPPER_OUTPUT);
                }
                MouseTargetType::Combo => {
                    if let Some((mods, vk)) = parse_combo_string(&rule.target_value) {
                        send_combo(mods, dec.trigger_modifiers, vk, TAG_REMAPPER_OUTPUT);
                    }
                }
                MouseTargetType::Text => {
                    send_unicode_text(&rule.target_value, TAG_REMAPPER_OUTPUT, false);
                }
                MouseTargetType::Program => {
                    let spec = parse_program_launch_spec_value(&rule.target_value);
                    thread::spawn(move || launch_program_spec(&spec));
                }
                MouseTargetType::Builtin => {
                    let bus_c = Arc::clone(bus);
                    let br_c = Arc::clone(bridge);
                    let cmd = rule.target_value;
                    thread::spawn(move || execute_builtin_command_code(&cmd, "", &bus_c, &br_c));
                }
                MouseTargetType::Workflow => {
                    let br_c = Arc::clone(bridge);
                    let wf_id = rule.target_value;
                    thread::spawn(move || {
                        let _ = br_c.dispatch_sync(t3k_extension_sdk::RpcRequest {
                            method: "workflow.execute".to_string(),
                            trace_id: String::new(),
                            payload: json!({ "id": wf_id }),
                        });
                    });
                }
                MouseTargetType::Disabled => {}
            }
        }
    }
}

/// 在工作线程中执行已识别的手势动作 (`SendKeys` / `SendText` / `BuiltinCommand` / `RunProgram` / `ShellCommand`)。
pub fn execute_gesture_action<F>(
    action: GestureAction,
    bus: &Arc<BuiltinCommandBus>,
    bridge: &Arc<MessageBridge>,
    dispatch_hotkey: F,
) where
    F: Fn(&str) + Send + Sync + 'static,
{
    let bus_c = Arc::clone(bus);
    let br_c = Arc::clone(bridge);
    thread::spawn(move || match action.action_type {
        GestureActionType::None => {}
        GestureActionType::SendKeys => {
            send_gesture_keystroke(&action.key_stroke);
        }
        GestureActionType::SendText => {
            send_unicode_text(&action.text, TAG_INTERNAL_KB, action.send_text_shift_enter);
        }
        GestureActionType::BuiltinCommand => {
            match action.builtin_cmd {
                GestureBuiltinCommand::NavigateBack => {
                    send_combo(APP_MOD_MASK_ALT, 0, 0x25, TAG_INTERNAL_KB);
                }
                GestureBuiltinCommand::NavigateForward => {
                    send_combo(APP_MOD_MASK_ALT, 0, 0x27, TAG_INTERNAL_KB);
                }
                GestureBuiltinCommand::OpenTaskManager => {
                    send_combo(APP_MOD_MASK_CTRL | APP_MOD_MASK_SHIFT, 0, 0x1B, TAG_INTERNAL_KB);
                }
                GestureBuiltinCommand::OpenClipboardHistory => {
                    dispatch_hotkey("Toggle Clipboard");
                }
                GestureBuiltinCommand::TakeScreenshot
                | GestureBuiltinCommand::TakeScreenshotFromGestureBounds => {
                    dispatch_hotkey("Screenshot");
                }
                GestureBuiltinCommand::StartRecording => {
                    dispatch_hotkey("Record");
                }
                GestureBuiltinCommand::OcrCapture => {
                    dispatch_hotkey("OCR");
                }
                GestureBuiltinCommand::ToggleSearch => {
                    dispatch_hotkey("Toggle Search");
                }
                GestureBuiltinCommand::QuickTranslate => {
                    dispatch_hotkey("Translate Selection");
                }
                other => {
                    let mapped_code = other
                        .to_actions_bus_code()
                        .map(str::to_string)
                        .unwrap_or_else(|| format!("builtin.{}", other.as_code()));
                    execute_builtin_command_code(&mapped_code, &action.builtin_param, &bus_c, &br_c);
                }
            }
        }
        GestureActionType::RunProgram => {
            let spec = ProgramLaunchSpec {
                path: action.program_path,
                args: action.program_args,
                ..Default::default()
            };
            launch_program_spec(&spec);
        }
        GestureActionType::ShellCommand => {
            let cmd_text = action.shell_command.trim();
            if cmd_text.is_empty() {
                return;
            }
            let (exe, flag) = if action.shell_type.eq_ignore_ascii_case("cmd") {
                ("cmd.exe", "/C")
            } else {
                ("powershell.exe", "-NoProfile")
            };
            let mut cmd = Command::new(exe);
            cmd.creation_flags(CREATE_NO_WINDOW.0);
            if exe == "powershell.exe" {
                cmd.args(["-NoProfile", "-Command", cmd_text]);
            } else {
                cmd.args([flag, cmd_text]);
            }
            if !action.shell_working_dir.trim().is_empty() {
                cmd.current_dir(action.shell_working_dir.trim());
            }
            let _ = cmd.spawn();
        }
        GestureActionType::LuaScript => {
            let _ = br_c.dispatch_sync(t3k_extension_sdk::RpcRequest {
                method: "workflow.execute".to_string(),
                trace_id: String::new(),
                payload: json!({
                    "id": action.builtin_param,
                    "script": action.lua_script,
                }),
            });
        }
    });
}

fn send_gesture_keystroke(ks: &GestureKeyStroke) {
    let vk = u32::from(ks.virtual_key);
    if vk == 0 {
        return;
    }
    let mut mods = 0u8;
    if (ks.modifiers & t3k_gesture::constants::MOUSE_MOD_CTRL) != 0 {
        mods |= APP_MOD_MASK_CTRL;
    }
    if (ks.modifiers & t3k_gesture::constants::MOUSE_MOD_ALT) != 0 {
        mods |= APP_MOD_MASK_ALT;
    }
    if (ks.modifiers & t3k_gesture::constants::MOUSE_MOD_SHIFT) != 0 {
        mods |= APP_MOD_MASK_SHIFT;
    }
    if (ks.modifiers & t3k_gesture::constants::MOUSE_MOD_WIN) != 0 {
        mods |= APP_MOD_MASK_WIN;
    }
    send_combo(mods, 0, vk, TAG_INTERNAL_KB);
}

// ── 3. Keycast 组合键格式化 & TextExpander 键盘布局字符翻译 ─────────────────────

pub fn format_keycast_combo_from_vk(vk: u32, mod_mask: u8) -> String {
    crate::keycast_bridge::format_keycast_combo_complete(vk, mod_mask)
}

/// 将虚拟键码按当前键盘布局与修饰态转换为实际输入字符（Ctrl/Alt/Win 组合热键不进入文本扩展缓冲）。
pub fn vk_to_typed_char(vk: u32, scan_code: u32, mod_mask: u8) -> Option<char> {
    if (mod_mask & (APP_MOD_MASK_CTRL | APP_MOD_MASK_ALT | APP_MOD_MASK_WIN)) != 0 {
        return None;
    }
    #[cfg(windows)]
    {
        let mut kb_state = [0u8; 256];
        if unsafe { GetKeyboardState(&mut kb_state) }.is_ok() {
            if (mod_mask & APP_MOD_MASK_SHIFT) != 0 {
                kb_state[0x10] = 0x80;
            }
            let fg = unsafe { GetForegroundWindow() };
            let tid = if fg.0.is_null() {
                0
            } else {
                unsafe { GetWindowThreadProcessId(fg, None) }
            };
            let hkl = unsafe { GetKeyboardLayout(tid) };
            let mut out = [0u16; 4];
            let rc = unsafe { ToUnicodeEx(vk, scan_code, &kb_state, &mut out, 0, Some(hkl)) };
            if rc == 1
                && let Some(ch) = char::from_u32(u32::from(out[0]))
                && !ch.is_control()
            {
                return Some(ch);
            }
        }
    }
    let shift = (mod_mask & APP_MOD_MASK_SHIFT) != 0;
    if (b'A' as u32..=b'Z' as u32).contains(&vk) {
        let base = (vk as u8) as char;
        return Some(if shift {
            base
        } else {
            base.to_ascii_lowercase()
        });
    }
    if (b'0' as u32..=b'9' as u32).contains(&vk) && !shift {
        return char::from_u32(vk);
    }
    match (vk, shift) {
        (0x20, _) => Some(' '),
        (0x0D, _) => Some('\n'),
        (0x09, _) => Some('\t'),
        (0xBA, false) => Some(';'),
        (0xBA, true) => Some(':'),
        (0xBB, false) => Some('='),
        (0xBB, true) => Some('+'),
        (0xBC, false) => Some(','),
        (0xBD, false) => Some('-'),
        (0xBD, true) => Some('_'),
        (0xBE, false) => Some('.'),
        (0xBF, false) => Some('/'),
        (0xBF, true) => Some('?'),
        _ => None,
    }
}

// ── 4. 前景窗口缓存查询 & Explorer 当前目录解析 ─────────────────────────────

static FG_CACHE_HWND: AtomicIsize = AtomicIsize::new(0);
static FG_CACHE_INFO: OnceLock<Mutex<(isize, String, String)>> = OnceLock::new();

pub fn probe_foreground_window_info() -> (isize, String, String) {
    #[cfg(windows)]
    {
        let hwnd = unsafe { GetForegroundWindow() };
        let hwnd_raw = hwnd.0 as isize;
        if hwnd_raw == 0 {
            return (0, String::new(), String::new());
        }
        let cache = FG_CACHE_INFO.get_or_init(|| Mutex::new((0, String::new(), String::new())));
        if FG_CACHE_HWND.load(Ordering::Acquire) == hwnd_raw
            && let Ok(g) = cache.try_lock()
            && g.0 == hwnd_raw
        {
            return g.clone();
        }
        let mut pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        let mut cls_buf = [0u16; 128];
        let cls_len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
        let cls = if cls_len > 0 {
            String::from_utf16_lossy(&cls_buf[..cls_len as usize])
        } else {
            String::new()
        };
        let exe = if pid != 0 {
            query_process_exe_base_lower(pid)
        } else {
            String::new()
        };
        if let Ok(mut g) = cache.lock() {
            *g = (hwnd_raw, exe.clone(), cls.clone());
            FG_CACHE_HWND.store(hwnd_raw, Ordering::Release);
        }
        (hwnd_raw, exe, cls)
    }
    #[cfg(not(windows))]
    {
        (0, String::new(), String::new())
    }
}

fn query_process_exe_base_lower(pid: u32) -> String {
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    struct Guard(HANDLE);
    impl Drop for Guard {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    let _g = Guard(h);
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    if unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }
        .is_ok()
        && len > 0
    {
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit(['\\', '/'])
            .next()
            .unwrap_or(&full)
            .to_ascii_lowercase()
    } else {
        String::new()
    }
}

#[cfg(windows)]
unsafe extern "system" fn enum_explorer_child_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let out = unsafe { &mut *(lparam.0 as *mut Option<String>) };
    if out.is_some() {
        return BOOL(0);
    }
    let mut cls_buf = [0u16; 64];
    let cls_len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
    if cls_len <= 0 {
        return BOOL(1);
    }
    let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
    if cls != "ToolbarWindow32" {
        return BOOL(1);
    }
    let mut txt_buf = [0u16; 1024];
    let txt_len = unsafe { GetWindowTextW(hwnd, &mut txt_buf) };
    if txt_len <= 0 {
        return BOOL(1);
    }
    let txt = String::from_utf16_lossy(&txt_buf[..txt_len as usize]);
    // 匹配 Windows 10/11 资源管理器地址栏文本（如 "地址: C:\Users\..." 或 "Address: C:\Users\..."）
    if let Some((_, candidate)) = txt.split_once(": ") {
        let p = candidate.trim();
        if Path::new(p).is_dir() {
            *out = Some(p.to_string());
            return BOOL(0);
        }
    }
    BOOL(1)
}

fn decode_file_url_to_local_path(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file:///")?;
    let bytes = rest.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            )
        {
            decoded.push(((h << 4) | l) as u8);
            i += 3;
            continue;
        }
        decoded.push(bytes[i]);
        i += 1;
    }
    let path_str = String::from_utf8(decoded).ok()?.replace('/', "\\");
    if Path::new(&path_str).is_dir() {
        Some(path_str)
    } else {
        None
    }
}

fn query_shell_windows_path_for_hwnd(target_hwnd: isize) -> Option<String> {
    let hr_init = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    struct ComUninit(bool);
    impl Drop for ComUninit {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let _com_guard = ComUninit(hr_init.is_ok());

    let shell_windows: IShellWindows =
        unsafe { CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER) }.ok()?;
    let count = unsafe { shell_windows.Count() }.ok()?;
    for idx in 0..count.min(64) {
        let var_idx = VARIANT::from(idx);
        let disp_res: Result<IDispatch, _> = unsafe { shell_windows.Item(&var_idx) };
        let Ok(disp) = disp_res else {
            continue;
        };
        if let Some(hwnd_val) = read_idispatch_i64_prop(&disp, "HWND")
            && hwnd_val as isize == target_hwnd
            && let Some(url) = read_idispatch_bstr_prop(&disp, "LocationURL")
            && let Some(local) = decode_file_url_to_local_path(&url)
        {
            return Some(local);
        }
    }
    None
}

fn read_idispatch_prop_variant(disp: &IDispatch, prop_name: &str) -> Option<VARIANT> {
    let name_w = to_wide_null(prop_name);
    let mut dispid: i32 = 0;
    let names = [PCWSTR::from_raw(name_w.as_ptr())];
    unsafe {
        disp.GetIDsOfNames(&GUID::zeroed(), names.as_ptr(), 1, 0x0400, &mut dispid)
            .ok()?;
    }
    let dp = DISPPARAMS::default();
    let mut res = VARIANT::default();
    unsafe {
        disp.Invoke(
            dispid,
            &GUID::zeroed(),
            0x0400,
            DISPATCH_PROPERTYGET,
            &dp,
            Some(&mut res),
            None,
            None,
        )
        .ok()?;
    }
    Some(res)
}

fn read_idispatch_i64_prop(disp: &IDispatch, prop_name: &str) -> Option<i64> {
    let mut var = read_idispatch_prop_variant(disp, prop_name)?;
    let out = i64::try_from(&var).ok().or_else(|| i32::try_from(&var).ok().map(i64::from));
    unsafe {
        let _ = VariantClear(&mut var);
    }
    out
}

fn read_idispatch_bstr_prop(disp: &IDispatch, prop_name: &str) -> Option<String> {
    let mut var = read_idispatch_prop_variant(disp, prop_name)?;
    let out = unsafe {
        if var.Anonymous.Anonymous.vt == VT_BSTR {
            let b: &windows::core::BSTR = &var.Anonymous.Anonymous.Anonymous.bstrVal;
            Some(String::from_utf16_lossy(b))
        } else {
            None
        }
    };
    unsafe {
        let _ = VariantClear(&mut var);
    }
    out
}

/// 查询指定窗口的活跃文件夹路径（委托 `t3k_dialog::Win32ExplorerTracker::detect_active_folder_for_window`，
/// 完整覆盖 Windows Explorer 多标签与 15 类第三方文件管理器并经 `SafePathProber` 安全探测）。
pub fn query_active_folder_for_window(hwnd: usize) -> Option<String> {
    if hwnd == 0 {
        return None;
    }
    if let Some(detected) = t3k_dialog::Win32ExplorerTracker::new().detect_active_folder_for_window(hwnd)
        && !detected.trim().is_empty()
    {
        return Some(detected);
    }
    None
}

/// 查询当前前景文件管理器窗口（含 Win11 多标签 Explorer、桌面与全部第三方 FM）的激活文件夹路径。
pub fn query_active_explorer_folder_path() -> Option<String> {
    #[cfg(windows)]
    {
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.0.is_null() {
            return None;
        }
        if let Some(detected) = query_active_folder_for_window(hwnd.0 as usize) {
            return Some(detected);
        }
        // 兼容兜底：经典 Explorer COM / 地址栏探测
        let mut cls_buf = [0u16; 128];
        let cls_len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
        if cls_len <= 0 {
            return None;
        }
        let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
        if matches!(cls.as_str(), "Progman" | "WorkerW") {
            if let Some(home) = std::env::var_os("USERPROFILE") {
                let desktop = PathBuf::from(home).join("Desktop");
                if t3k_system::safe_path::probe_path_safe(
                    &desktop,
                    &t3k_system::safe_path::SafeProbeOptions::default(),
                )
                .is_accessible_directory()
                {
                    return Some(desktop.display().to_string());
                }
            }
            return None;
        }
        if !matches!(cls.as_str(), "CabinetWClass" | "ExploreWClass") {
            return None;
        }
        if let Some(p) = query_shell_windows_path_for_hwnd(hwnd.0 as isize) {
            return Some(p);
        }
        let mut found: Option<String> = None;
        let ptr = (&mut found as *mut Option<String>) as isize;
        let _ = unsafe { EnumChildWindows(Some(hwnd), Some(enum_explorer_child_proc), LPARAM(ptr)) };
        found
    }
    #[cfg(not(windows))]
    {
        None
    }
}

// ── 5. 简体 / 繁体中文互转 (`LCMapStringEx`) ─────────────────────────────────

pub fn convert_chinese_script_win32(text: &str, to_traditional: bool) -> String {
    if text.is_empty() {
        return String::new();
    }
    #[cfg(windows)]
    {
        let src_w: Vec<u16> = text.encode_utf16().collect();
        let Ok(src_len) = i32::try_from(src_w.len()) else {
            return text.to_string();
        };
        let locale_w = to_wide_null(LOCALE_USER_DEFAULT_NAME);
        let flags = if to_traditional {
            LCMAP_TRADITIONAL_CHINESE
        } else {
            LCMAP_SIMPLIFIED_CHINESE
        };
        let needed = unsafe {
            LCMapStringEx(
                locale_w.as_ptr(),
                flags,
                src_w.as_ptr(),
                src_len,
                std::ptr::null_mut(),
                0,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        if needed <= 0 {
            return text.to_string();
        }
        let mut dst_w = vec![0u16; needed as usize];
        let written = unsafe {
            LCMapStringEx(
                locale_w.as_ptr(),
                flags,
                src_w.as_ptr(),
                src_len,
                dst_w.as_mut_ptr(),
                needed,
                std::ptr::null(),
                std::ptr::null(),
                0,
            )
        };
        if written > 0 {
            return String::from_utf16_lossy(&dst_w[..written as usize]);
        }
    }
    text.to_string()
}

// ── 6. 真实剪贴板图像读取 (`feedback.readClipboardImage`) ───────────────────

pub struct ClipboardImagePng {
    pub width: u32,
    pub height: u32,
    pub png_bytes: Vec<u8>,
}

pub fn read_clipboard_image_png() -> Option<ClipboardImagePng> {
    let mut session = ScopedClipboardSession::new_win32();
    if !session.open(0, 3, 15, None) {
        return None;
    }
    #[cfg(windows)]
    {
        let png_fmt_name = to_wide_null("PNG");
        let cf_png = unsafe { RegisterClipboardFormatW(png_fmt_name.as_ptr()) };
        if cf_png != 0
            && unsafe { IsClipboardFormatAvailable(cf_png) != 0 }
            && let Some(raw_png) = read_clipboard_raw_bytes_locked(cf_png)
            && raw_png.len() >= 24
            && &raw_png[0..8] == b"\x89PNG\r\n\x1a\n"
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

        let dib_bytes = if unsafe { IsClipboardFormatAvailable(CF_DIBV5) != 0 } {
            read_clipboard_raw_bytes_locked(CF_DIBV5)
        } else if unsafe { IsClipboardFormatAvailable(CF_DIB) != 0 } {
            read_clipboard_raw_bytes_locked(CF_DIB)
        } else {
            None
        }?;
        dib_to_png(&dib_bytes)
    }
    #[cfg(not(windows))]
    {
        None
    }
}

#[cfg(windows)]
fn read_clipboard_raw_bytes_locked(fmt: u32) -> Option<Vec<u8>> {
    unsafe {
        let h = GetClipboardData(fmt);
        if h.is_null() {
            return None;
        }
        let size = GlobalSize(h);
        if size == 0 || size > 64 * 1024 * 1024 {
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

pub fn encode_base64_bytes(input: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = if chunk.len() > 1 { chunk[1] as usize } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as usize } else { 0 };
        out.push(ALPHABET[b0 >> 2] as char);
        out.push(ALPHABET[((b0 & 0x03) << 4) | (b1 >> 4)] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[((b1 & 0x0F) << 2) | (b2 >> 6)] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[b2 & 0x3F] as char
        } else {
            '='
        });
    }
    out
}

pub fn dib_to_png(dib: &[u8]) -> Option<ClipboardImagePng> {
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
    if width_i <= 0 || height_i == 0 || width_i > 8192 || height_i.abs() > 8192 {
        return None;
    }
    let width = width_i as u32;
    let height = height_i.unsigned_abs();
    let top_down = height_i < 0;

    let mask_bytes = if compression == 3 && header_size == 40 { 12 } else { 0 };
    let px_offset = header_size + mask_bytes;
    let stride = ((width as usize) * (bit_count as usize)).div_ceil(32) * 4;
    if dib.len() < px_offset + stride * (height as usize) {
        return None;
    }
    let px_data = &dib[px_offset..];

    let mut rgba = vec![0u8; (width as usize) * (height as usize) * 4];
    for dst_y in 0..height as usize {
        let src_y = if top_down {
            dst_y
        } else {
            (height as usize) - 1 - dst_y
        };
        let srow = &px_data[src_y * stride..src_y * stride + stride];
        let drow = &mut rgba[dst_y * (width as usize) * 4..(dst_y + 1) * (width as usize) * 4];
        match bit_count {
            32 => {
                for x in 0..width as usize {
                    let o = x * 4;
                    drow[o] = srow[o + 2];
                    drow[o + 1] = srow[o + 1];
                    drow[o + 2] = srow[o];
                    drow[o + 3] = if srow[o + 3] == 0 { 255 } else { srow[o + 3] };
                }
            }
            24 => {
                for x in 0..width as usize {
                    let so = x * 3;
                    let doff = x * 4;
                    drow[doff] = srow[so + 2];
                    drow[doff + 1] = srow[so + 1];
                    drow[doff + 2] = srow[so];
                    drow[doff + 3] = 255;
                }
            }
            _ => return None,
        }
    }

    let png_bytes = encode_rgba_png_uncompressed(width, height, &rgba);
    Some(ClipboardImagePng {
        width,
        height,
        png_bytes,
    })
}

fn encode_rgba_png_uncompressed(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row_bytes = (width as usize) * 4;
    let raw_scanlines_len = (row_bytes + 1) * (height as usize);
    let mut zlib_stream = Vec::with_capacity(raw_scanlines_len + 64);
    zlib_stream.push(0x78);
    zlib_stream.push(0x01);

    let mut scanlines = Vec::with_capacity(raw_scanlines_len);
    for y in 0..height as usize {
        scanlines.push(0u8); // filter type 0 (None)
        scanlines.extend_from_slice(&rgba[y * row_bytes..(y + 1) * row_bytes]);
    }

    let mut offset = 0usize;
    while offset < scanlines.len() {
        let remaining = scanlines.len() - offset;
        let blk_len = remaining.min(65_535);
        let is_final = if offset + blk_len >= scanlines.len() { 1u8 } else { 0u8 };
        zlib_stream.push(is_final);
        let len_u16 = blk_len as u16;
        zlib_stream.extend_from_slice(&len_u16.to_le_bytes());
        zlib_stream.extend_from_slice(&(!len_u16).to_le_bytes());
        zlib_stream.extend_from_slice(&scanlines[offset..offset + blk_len]);
        offset += blk_len;
    }
    let adler = adler32(&scanlines);
    zlib_stream.extend_from_slice(&adler.to_be_bytes());

    let mut png = Vec::with_capacity(8 + 25 + 12 + zlib_stream.len() + 12);
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // RGBA
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    push_png_chunk(&mut png, b"IHDR", &ihdr);
    push_png_chunk(&mut png, b"IDAT", &zlib_stream);
    push_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn push_png_chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(tag);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(tag);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

// ── 7. Windows 开机自启计划任务受控配置 (`autoStart.set`) ────────────────────

#[derive(Debug, Clone)]
pub struct AutoStartApplyOutcome {
    pub applied_to_os: bool,
    pub mode: &'static str,
    pub task_path: String,
    pub detail: String,
}

pub fn apply_windows_autostart(
    enabled: bool,
    current_exe: &Path,
    namespace_prefix: &str,
    probe_mode: bool,
) -> Result<AutoStartApplyOutcome, String> {
    apply_windows_autostart_with_privilege(enabled, current_exe, namespace_prefix, probe_mode, true)
}

pub fn apply_windows_autostart_with_privilege(
    enabled: bool,
    current_exe: &Path,
    namespace_prefix: &str,
    probe_mode: bool,
    run_as_admin: bool,
) -> Result<AutoStartApplyOutcome, String> {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "CurrentUser".to_string());
    let task_path = AutoStartPolicy::full_task_path_for_user(&user);

    let sandbox_or_test = cfg!(test)
        || probe_mode
        || AutoStartPolicy::is_test_mode_env()
        || namespace_prefix != "Tools3000";
    let decision = AutoStartPolicy::resolve_registration_target(current_exe, None, sandbox_or_test);

    let target_exe = match decision {
        t3k_ipc::AutoStartTargetDecision::SkipTestMode => {
            return Ok(AutoStartApplyOutcome {
                applied_to_os: false,
                mode: "sandbox_skipped",
                task_path,
                detail: "skipped OS task scheduler mutation in test/sandbox mode".to_string(),
            });
        }
        t3k_ipc::AutoStartTargetDecision::BlockedNonProduction => {
            return Ok(AutoStartApplyOutcome {
                applied_to_os: false,
                mode: "blocked_non_production",
                task_path,
                detail: "blocked dev/non-production binary from mutating scheduled task".to_string(),
            });
        }
        t3k_ipc::AutoStartTargetDecision::RegisterExecutable(p)
        | t3k_ipc::AutoStartTargetDecision::FallbackToProduction(p) => p,
    };

    #[cfg(windows)]
    {
        if enabled {
            let args_str = if run_as_admin {
                "--minimized"
            } else {
                "--minimized --no-elevate"
            };
            let tr_cmd = format!("\"{}\" {args_str}", target_exe.display());
            let run_level = if run_as_admin {
                "HighestAvailable"
            } else {
                "LeastPrivilege"
            };
            let xml_escape = |s: &str| -> String {
                s.replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('"', "&quot;")
                    .replace('\'', "&apos;")
            };
            let exe_xml = xml_escape(&target_exe.display().to_string());
            let xml_body = format!(
                concat!(
                    "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n",
                    "<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n",
                    "  <RegistrationInfo>\r\n",
                    "    <Author>Tools3000</Author>\r\n",
                    "    <Description>Tools3000 AutoStart Task</Description>\r\n",
                    "  </RegistrationInfo>\r\n",
                    "  <Triggers>\r\n",
                    "    <LogonTrigger><Enabled>true</Enabled></LogonTrigger>\r\n",
                    "  </Triggers>\r\n",
                    "  <Principals>\r\n",
                    "    <Principal id=\"Author\">\r\n",
                    "      <LogonType>InteractiveToken</LogonType>\r\n",
                    "      <RunLevel>{run_level}</RunLevel>\r\n",
                    "    </Principal>\r\n",
                    "  </Principals>\r\n",
                    "  <Settings>\r\n",
                    "    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n",
                    "    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n",
                    "    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n",
                    "    <AllowHardTerminate>false</AllowHardTerminate>\r\n",
                    "    <StartWhenAvailable>true</StartWhenAvailable>\r\n",
                    "    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\r\n",
                    "    <AllowStartOnDemand>true</AllowStartOnDemand>\r\n",
                    "    <Enabled>true</Enabled>\r\n",
                    "    <Hidden>false</Hidden>\r\n",
                    "    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n",
                    "    <Priority>5</Priority>\r\n",
                    "  </Settings>\r\n",
                    "  <Actions Context=\"Author\">\r\n",
                    "    <Exec>\r\n",
                    "      <Command>{exe_xml}</Command>\r\n",
                    "      <Arguments>{args_str}</Arguments>\r\n",
                    "    </Exec>\r\n",
                    "  </Actions>\r\n",
                    "</Task>\r\n"
                ),
                run_level = run_level,
                exe_xml = exe_xml,
                args_str = args_str,
            );
            let mut utf16_bytes = Vec::with_capacity(2 + xml_body.len() * 2);
            utf16_bytes.extend_from_slice(&[0xFF, 0xFE]);
            for u in xml_body.encode_utf16() {
                utf16_bytes.extend_from_slice(&u.to_le_bytes());
            }
            let tmp_xml = std::env::temp_dir().join(format!(
                "t3k_autostart_task_{}.xml",
                std::process::id()
            ));
            let xml_ok = std::fs::write(&tmp_xml, &utf16_bytes).is_ok();
            let out = if xml_ok {
                let r = Command::new("schtasks.exe")
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .args([
                        "/Create",
                        "/TN",
                        &task_path,
                        "/XML",
                        &tmp_xml.display().to_string(),
                        "/F",
                    ])
                    .output()
                    .map_err(|e| format!("spawn schtasks /Create /XML failed: {e}"))?;
                let _ = std::fs::remove_file(&tmp_xml);
                r
            } else {
                let rl = if run_as_admin { "HIGHEST" } else { "LIMITED" };
                Command::new("schtasks.exe")
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .args([
                        "/Create",
                        "/TN",
                        &task_path,
                        "/TR",
                        &tr_cmd,
                        "/SC",
                        "ONLOGON",
                        "/RL",
                        rl,
                        "/F",
                    ])
                    .output()
                    .map_err(|e| format!("spawn schtasks /Create failed: {e}"))?
            };
            if out.status.success() {
                // 清理旧版 HKCU Run 残留防止双启
                let _ = Command::new("reg.exe")
                    .creation_flags(CREATE_NO_WINDOW.0)
                    .args([
                        "DELETE",
                        r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                        "/v",
                        "Tools3000",
                        "/f",
                    ])
                    .output();
                return Ok(AutoStartApplyOutcome {
                    applied_to_os: true,
                    mode: "scheduled_task",
                    task_path,
                    detail: "scheduled task created with battery/no-timeout XML settings".to_string(),
                });
            }
            // 无管理员权限时降级写入 HKCU Run 键值
            let reg_out = Command::new("reg.exe")
                .creation_flags(CREATE_NO_WINDOW.0)
                .args([
                    "ADD",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "Tools3000",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &tr_cmd,
                    "/f",
                ])
                .output()
                .map_err(|e| format!("spawn reg.exe ADD failed: {e}"))?;
            if reg_out.status.success() {
                return Ok(AutoStartApplyOutcome {
                    applied_to_os: true,
                    mode: "hkcu_run",
                    task_path,
                    detail: "registered via HKCU Run fallback".to_string(),
                });
            }
            Err(format!(
                "autostart registration failed: schtasks={:?}, reg={:?}",
                String::from_utf8_lossy(&out.stderr),
                String::from_utf8_lossy(&reg_out.stderr)
            ))
        } else {
            let out = Command::new("schtasks.exe")
                .creation_flags(CREATE_NO_WINDOW.0)
                .args(["/Delete", "/TN", &task_path, "/F"])
                .output();
            let _ = Command::new("reg.exe")
                .creation_flags(CREATE_NO_WINDOW.0)
                .args([
                    "DELETE",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "Tools3000",
                    "/f",
                ])
                .output();
            let ok = out.is_ok_and(|o| o.status.success());
            Ok(AutoStartApplyOutcome {
                applied_to_os: true,
                mode: if ok { "scheduled_task_deleted" } else { "cleared" },
                task_path,
                detail: "autostart entries removed".to_string(),
            })
        }
    }
    #[cfg(not(windows))]
    {
        let _ = target_exe;
        Ok(AutoStartApplyOutcome {
            applied_to_os: false,
            mode: "unsupported",
            task_path,
            detail: "unsupported OS".to_string(),
        })
    }
}

pub fn current_local_datetime() -> LocalDateTime {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct SystemTimeWin {
            year: u16,
            month: u16,
            day_of_week: u16,
            day: u16,
            hour: u16,
            minute: u16,
            second: u16,
            milliseconds: u16,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetLocalTime(lpSystemTime: *mut SystemTimeWin);
        }
        let mut st = SystemTimeWin::default();
        unsafe { GetLocalTime(&mut st) };
        let unix_seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        LocalDateTime {
            year: i32::from(st.year),
            month: u32::from(st.month),
            day: u32::from(st.day),
            hour: u32::from(st.hour),
            minute: u32::from(st.minute),
            second: u32::from(st.second),
            weekday: i32::from(st.day_of_week),
            unix_seconds,
        }
    }
    #[cfg(not(windows))]
    {
        LocalDateTime::default()
    }
}

pub fn text_expander_rules_fingerprint(rules: &[TextExpanderRule]) -> u64 {
    let mut h = DefaultHasher::new();
    rules.len().hash(&mut h);
    for r in rules {
        r.id.hash(&mut h);
        r.trigger.hash(&mut h);
        r.replacement.hash(&mut h);
        r.label.hash(&mut h);
        r.enabled.hash(&mut h);
        r.mode.hash(&mut h);
        r.case_sensitive.hash(&mut h);
        r.fullwidth_sensitive.hash(&mut h);
        r.keep_delimiter.hash(&mut h);
        r.match_mode.hash(&mut h);
        r.content_mode.hash(&mut h);
        r.lua_script.hash(&mut h);
        r.external_script.language.hash(&mut h);
        r.external_script.code.hash(&mut h);
        r.external_script.interpreter_path.hash(&mut h);
        r.external_script.timeout_ms.hash(&mut h);
        r.app_scope_mode.hash(&mut h);
        r.apps.hash(&mut h);
    }
    h.finish()
}

pub fn win32_msg_to_gesture_event(msg: u32, mouse_data: u32) -> Option<MouseEventType> {
    match msg {
        0x0204 => Some(MouseEventType::RightDown),
        0x0205 => Some(MouseEventType::RightUp),
        0x0207 => Some(MouseEventType::MiddleDown),
        0x0208 => Some(MouseEventType::MiddleUp),
        0x020B => {
            let xbtn = (mouse_data >> 16) & 0xFFFF;
            match xbtn {
                1 => Some(MouseEventType::X1Down),
                2 => Some(MouseEventType::X2Down),
                _ => None,
            }
        }
        0x020C => {
            let xbtn = (mouse_data >> 16) & 0xFFFF;
            match xbtn {
                1 => Some(MouseEventType::X1Up),
                2 => Some(MouseEventType::X2Up),
                _ => None,
            }
        }
        _ => None,
    }
}

pub fn is_gesture_trigger_down(ev: MouseEventType, mode: GestureTriggerMode) -> bool {
    match mode {
        GestureTriggerMode::RightOnly => ev == MouseEventType::RightDown,
        GestureTriggerMode::MiddleOnly => ev == MouseEventType::MiddleDown,
        GestureTriggerMode::Both => matches!(ev, MouseEventType::RightDown | MouseEventType::MiddleDown),
        GestureTriggerMode::X1Only => ev == MouseEventType::X1Down,
        GestureTriggerMode::X2Only => ev == MouseEventType::X2Down,
        GestureTriggerMode::All => matches!(
            ev,
            MouseEventType::RightDown
                | MouseEventType::MiddleDown
                | MouseEventType::X1Down
                | MouseEventType::X2Down
        ),
    }
}

pub fn is_matching_gesture_up(down: MouseEventType, up: MouseEventType) -> bool {
    matches!(
        (down, up),
        (MouseEventType::RightDown, MouseEventType::RightUp)
            | (MouseEventType::MiddleDown, MouseEventType::MiddleUp)
            | (MouseEventType::X1Down, MouseEventType::X1Up)
            | (MouseEventType::X2Down, MouseEventType::X2Up)
    )
}

pub fn read_staging_bgra_shm(shm_name: &str, stride: u32, height: u32) -> Option<Vec<u8>> {
    if !shm_name.starts_with(r"Local\") {
        return None;
    }
    let expected = (stride as usize).checked_mul(height as usize)?;
    if expected == 0 || expected > 128 * 1024 * 1024 {
        return None;
    }
    let total = std::mem::size_of::<FrameShmHeader>().checked_add(expected)?;
    let mapping = SharedMemoryMapping::open_named(shm_name, total, false).ok()?;
    let ptr = mapping.as_ptr();
    let hdr = unsafe { &*(ptr as *const FrameShmHeader) };
    if !hdr.is_valid() {
        return None;
    }
    if hdr.stride != stride
        || hdr.height != height
        || u64::from(hdr.payload_bytes) < expected as u64
    {
        return None;
    }
    let src = unsafe { ptr.add(std::mem::size_of::<FrameShmHeader>()) };
    let mut buf = vec![0u8; expected];
    unsafe { std::ptr::copy_nonoverlapping(src, buf.as_mut_ptr(), expected) };
    Some(buf)
}

pub fn decode_base64_bytes(input: &str) -> Result<Vec<u8>, String> {
    fn val(b: u8) -> Option<u8> {
        match b {
            b'A'..=b'Z' => Some(b - b'A'),
            b'a'..=b'z' => Some(b - b'a' + 26),
            b'0'..=b'9' => Some(b - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let clean: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if !clean.len().is_multiple_of(4) {
        return Err("invalid base64 length".to_string());
    }
    let mut out = Vec::with_capacity((clean.len() / 4) * 3);
    for chunk in clean.as_chunks::<4>().0 {
        let a = val(chunk[0]).ok_or_else(|| "invalid base64 char".to_string())?;
        let b = val(chunk[1]).ok_or_else(|| "invalid base64 char".to_string())?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2]).ok_or_else(|| "invalid base64 char".to_string())?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3]).ok_or_else(|| "invalid base64 char".to_string())?;
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

#[inline]
pub(crate) fn monotonic_ms() -> u64 {
    unsafe { GetTickCount64() }
}

/// 真实通过 Win32 `SendInput` 批量发送 11 项急救松键/松鼠事件（8 修饰键 KEYUP + 3 鼠标键 UP），
/// 彻底解除远控/切屏/异常导致的卡键粘滞（供 `remote.emergencyFlush` 与托盘急救共用）。
pub fn execute_emergency_modifier_flush() -> usize {
    #[cfg(windows)]
    {
        let inputs = t3k_hooks::remote_master::build_emergency_flush_inputs();
        if inputs.is_empty() {
            return 0;
        }
        unsafe {
            windows::Win32::UI::Input::KeyboardAndMouse::SendInput(
                &inputs,
                std::mem::size_of::<windows::Win32::UI::Input::KeyboardAndMouse::INPUT>() as i32,
            ) as usize
        }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[inline]
pub(crate) fn monotonic_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn win32_chinese_script_conversion_transforms_simplified_and_traditional() {
        let trad = convert_chinese_script_win32("简体中文测试软件设置", true);
        assert_eq!(trad, "簡體中文測試軟件設置");
        let simp = convert_chinese_script_win32("簡體中文測試軟件設置", false);
        assert_eq!(simp, "简体中文测试软件设置");
    }

    #[test]
    fn dib_to_png_produces_valid_png_signature_and_dimensions() {
        // 构造最小 2x2 32bpp top-down DIB
        let mut dib = vec![0u8; 40 + 16];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&2i32.to_le_bytes());
        dib[8..12].copy_from_slice(&(-2i32).to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib[40..44].copy_from_slice(&[255, 0, 0, 255]); // blue pixel BGRA
        let png = dib_to_png(&dib).expect("dib_to_png");
        assert_eq!(png.width, 2);
        assert_eq!(png.height, 2);
        assert!(png.png_bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        let decoded = t3k_capture_markup::decode_png_bytes_to_bgra(&png.png_bytes).expect("decode");
        assert_eq!(decoded.width(), 2);
        assert_eq!(decoded.height(), 2);
    }

    #[test]
    fn autostart_helper_never_mutates_host_scheduler_in_sandbox_or_test() {
        let res = apply_windows_autostart(
            true,
            Path::new(r"C:\Program Files\Tools3000\Tools3000.exe"),
            "Tools3000",
            false,
        )
        .unwrap();
        assert!(!res.applied_to_os);
        assert_eq!(res.mode, "sandbox_skipped");
    }

    #[test]
    fn read_staging_bgra_shm_validates_local_prefix_and_frame_shm_header() {
        // 1. 非 Local\ 前缀直接拒绝
        assert!(read_staging_bgra_shm(r"Global\T3kInvalidPrefix", 8, 2).is_none());
        assert!(read_staging_bgra_shm("PlainNameWithoutLocal", 8, 2).is_none());

        // 2. 构造命名共享内存但未初始化有效 FrameShmHeader -> 必须拒绝
        let name = format!(r"Local\T3kStagingShmTest_{}", std::process::id());
        let payload_len = 16usize;
        let total = std::mem::size_of::<FrameShmHeader>() + payload_len;
        let mut mapping = SharedMemoryMapping::create_named_rw(&name, total).expect("create shm");
        let base_ptr = mapping.as_mut_ptr().expect("writable shm ptr");
        unsafe {
            std::ptr::write_bytes(base_ptr, 0, total);
        }
        assert!(read_staging_bgra_shm(&name, 8, 2).is_none());

        // 3. 写入合法 FrameShmHeader::init_bgra 与像素载荷 -> 成功读出精确字节
        unsafe {
            let hdr = &mut *(base_ptr as *mut FrameShmHeader);
            hdr.init_bgra(2, 2, 8, 96, 96, 0);
            let dst = base_ptr.add(std::mem::size_of::<FrameShmHeader>());
            let expected: Vec<u8> = (1u8..=16u8).collect();
            std::ptr::copy_nonoverlapping(expected.as_ptr(), dst, payload_len);
        }
        let read_back = read_staging_bgra_shm(&name, 8, 2).expect("valid staging shm should read");
        assert_eq!(read_back, (1u8..=16u8).collect::<Vec<u8>>());
    }

    #[test]
    fn program_launch_route_enforces_medium_il_demotion_when_host_elevated() {
        assert_eq!(
            select_program_launch_route(false, true),
            ProgramLaunchRoute::DemotedMediumIl
        );
        assert_eq!(
            select_program_launch_route(true, true),
            ProgramLaunchRoute::ElevatedRunAs
        );
        assert_eq!(
            select_program_launch_route(true, false),
            ProgramLaunchRoute::ElevatedRunAs
        );
        assert_eq!(
            select_program_launch_route(false, false),
            ProgramLaunchRoute::DirectUnprivileged
        );
    }
}
