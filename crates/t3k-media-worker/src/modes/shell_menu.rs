//! `--worker=shell-menu` 隔离 Windows Shell 右键菜单 (`IContextMenu`) 与文件属性页处理器。
//!
//! 隔离边界：
//! - 将高危第三方外壳扩展菜单 (`IContextMenu`) 与属性页 (`ShellExecuteExW("properties")`)
//!   彻底隔离到短命 `Tools3000_Worker.exe`；
//! - 严格使用 Unicode `*W` Win32 API，0 ANSI 调用、0 主进程 DLL 污染。

use std::ffi::OsStr;
use std::fs;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use serde::{Deserialize, Serialize};
use t3k_logging::t3k_info;
use t3k_system::atomic_write_str;
use windows::Win32::Foundation::{HINSTANCE, HWND, POINT};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::Common::ITEMIDLIST;
use windows::Win32::UI::Shell::{
    CMF_EXPLORE, CMF_EXTENDEDVERBS, CMF_NORMAL, CMINVOKECOMMANDINFOEX, IContextMenu, IShellFolder,
    SEE_MASK_FLAG_NO_UI, SEE_MASK_INVOKEIDLIST, SEE_MASK_UNICODE, SHELLEXECUTEINFOW,
    SHBindToParent, SHParseDisplayName, ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, GetCursorPos,
    HMENU, MSG, PM_REMOVE, PeekMessageW, PostQuitMessage, SW_HIDE, SW_SHOWNORMAL, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenuEx, TranslateMessage, DispatchMessageW,
    WINDOW_EX_STYLE, WS_POPUP,
};
use windows::core::{PCSTR, PCWSTR};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
use crate::watchdog::StaComGuard;

/// Shell 菜单执行动作。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellMenuAction {
    #[serde(alias = "contextMenu")]
    ContextMenu,
    #[serde(alias = "properties", alias = "fileProperties")]
    Properties,
}

/// `--worker=shell-menu` 输入作业契约。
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
    #[serde(default)]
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

struct OwnedPidl(*mut ITEMIDLIST);

impl Drop for OwnedPidl {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: SHParseDisplayName 分配的 PIDL 由 CoTaskMemFree 释放。
            unsafe {
                CoTaskMemFree(Some(self.0.cast()));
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

struct OwnedHiddenWindow(HWND);

impl Drop for OwnedHiddenWindow {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: 销毁当前线程创建的隐藏宿主窗口。
            unsafe {
                let _ = DestroyWindow(self.0);
            }
            self.0 = HWND::default();
        }
    }
}

fn create_hidden_menu_owner_window() -> Result<OwnedHiddenWindow, String> {
    let class_name = to_wide_null("STATIC");
    let title = to_wide_null("Tools3000_ShellMenuOwner");
    let hinst: HINSTANCE = unsafe { GetModuleHandleW(None) }
        .map(Into::into)
        .unwrap_or_default();
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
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
    .map_err(|e| format!("CreateWindowExW failed: {e}"))?;
    Ok(OwnedHiddenWindow(hwnd))
}

fn pump_pending_messages_briefly() {
    let mut msg = MSG::default();
    for _ in 0..32 {
        let has = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool();
        if !has {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn invoke_properties_dialog(path: &str, owner_hwnd: Option<u64>) -> Result<(), String> {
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
    pump_pending_messages_briefly();
    Ok(())
}

fn bind_context_menu_for_path(path: &str) -> Result<(IContextMenu, OwnedPidl), String> {
    let wide = to_wide_null(path);
    let mut abs_pidl: *mut ITEMIDLIST = core::ptr::null_mut();
    let mut sfgao = 0u32;
    unsafe { SHParseDisplayName(PCWSTR(wide.as_ptr()), None, &mut abs_pidl, 0, Some(&mut sfgao)) }
        .map_err(|e| format!("SHParseDisplayName failed for {path}: {e}"))?;
    let owned_pidl = OwnedPidl(abs_pidl);

    let mut child_pidl: *mut ITEMIDLIST = core::ptr::null_mut();
    let parent: IShellFolder =
        unsafe { SHBindToParent(owned_pidl.0, Some(&mut child_pidl)) }
            .map_err(|e| format!("SHBindToParent failed for {path}: {e}"))?;
    if child_pidl.is_null() {
        return Err(format!("SHBindToParent returned null child PIDL for {path}"));
    }

    let children = [child_pidl as *const ITEMIDLIST];
    let ctx_menu: IContextMenu = unsafe { parent.GetUIObjectOf(HWND::default(), &children, None) }
        .map_err(|e| format!("IShellFolder::GetUIObjectOf(IContextMenu) failed: {e}"))?;
    Ok((ctx_menu, owned_pidl))
}

fn show_shell_context_menu(
    path: &str,
    screen_x: Option<i32>,
    screen_y: Option<i32>,
    extended_verbs: bool,
) -> Result<(bool, bool), String> {
    let (ctx_menu, _pidl) = bind_context_menu_for_path(path)?;
    let popup = OwnedPopupMenu(
        unsafe { CreatePopupMenu() }.map_err(|e| format!("CreatePopupMenu failed: {e}"))?,
    );

    const CMD_FIRST: u32 = 1;
    const CMD_LAST: u32 = 0x7FFF;
    let mut flags = CMF_NORMAL | CMF_EXPLORE;
    if extended_verbs {
        flags |= CMF_EXTENDEDVERBS;
    }

    let q_hr = unsafe { ctx_menu.QueryContextMenu(popup.0, 0, CMD_FIRST, CMD_LAST, flags) };
    if q_hr.is_err() {
        return Err(format!("IContextMenu::QueryContextMenu failed: {q_hr:?}"));
    }

    let (x, y) = match (screen_x, screen_y) {
        (Some(px), Some(py)) => (px, py),
        _ => {
            let mut pt = POINT::default();
            unsafe {
                let _ = GetCursorPos(&mut pt);
            }
            (pt.x, pt.y)
        }
    };

    let owner = create_hidden_menu_owner_window()?;
    unsafe {
        let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(owner.0, SW_HIDE);
        let _ = windows::Win32::UI::WindowsAndMessaging::SetForegroundWindow(owner.0);
    }

    let cmd = unsafe {
        TrackPopupMenuEx(
            popup.0,
            TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0,
            x,
            y,
            owner.0,
            None,
        )
    };
    let _ = unsafe { DefWindowProcW(owner.0, 0, Default::default(), Default::default()) };
    if cmd.0 <= 0 {
        unsafe {
            PostQuitMessage(0);
        }
        return Ok((false, true));
    }

    let verb_id = (cmd.0 as u32).saturating_sub(CMD_FIRST) as usize;
    let ici = CMINVOKECOMMANDINFOEX {
        cbSize: core::mem::size_of::<CMINVOKECOMMANDINFOEX>() as u32,
        fMask: SEE_MASK_UNICODE,
        hwnd: owner.0,
        lpVerb: PCSTR(verb_id as *const u8),
        lpVerbW: PCWSTR(verb_id as *const u16),
        nShow: SW_SHOWNORMAL.0,
        ptInvoke: POINT { x, y },
        ..Default::default()
    };
    unsafe { ctx_menu.InvokeCommand(&ici as *const CMINVOKECOMMANDINFOEX as *const _) }
        .map_err(|e| format!("IContextMenu::InvokeCommand failed: {e}"))?;
    pump_pending_messages_briefly();
    Ok((true, false))
}

/// `--worker=shell-menu` 模式处理器。
#[derive(Debug, Default)]
pub struct ShellMenuHandler;

impl ShellMenuHandler {
    pub fn execute_request(req: &ShellMenuRequest) -> Result<ShellMenuResult, WorkerError> {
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
                let _ = bind_context_menu_for_path(&paths[0])
                    .map_err(WorkerError::ExecutionFailed)?;
            }
            return Ok(ShellMenuResult {
                ok: true,
                invoked: false,
                cancelled: false,
                action: req.action,
                resolved_paths: paths,
                error: None,
            });
        }

        match req.action {
            ShellMenuAction::Properties => {
                invoke_properties_dialog(&paths[0], req.owner_hwnd)
                    .map_err(WorkerError::ExecutionFailed)?;
                Ok(ShellMenuResult {
                    ok: true,
                    invoked: true,
                    cancelled: false,
                    action: req.action,
                    resolved_paths: paths,
                    error: None,
                })
            }
            ShellMenuAction::ContextMenu => {
                let (invoked, cancelled) = show_shell_context_menu(
                    &paths[0],
                    req.screen_x,
                    req.screen_y,
                    req.extended_verbs,
                )
                .map_err(WorkerError::ExecutionFailed)?;
                Ok(ShellMenuResult {
                    ok: true,
                    invoked,
                    cancelled,
                    action: req.action,
                    resolved_paths: paths,
                    error: None,
                })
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
        let req: ShellMenuRequest = serde_json::from_str(&raw)
            .map_err(|e| WorkerError::InvalidJob(format!("parse ShellMenuRequest failed: {e}")))?;
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }

        let result = Self::execute_request(&req)?;
        let json_out = serde_json::to_string_pretty(&result)
            .map_err(|e| WorkerError::ExecutionFailed(e.to_string()))?;
        atomic_write_str(Path::new(&req.output_path), &json_out)
            .map_err(|e| WorkerError::Io(format!("write shell-menu result failed: {e}")))?;

        t3k_info!(
            "ShellMenuHandler: action={:?} invoked={} paths={} trace={}",
            req.action,
            result.invoked,
            result.resolved_paths.len(),
            req.trace_id
        );
        Ok(0)
    }
}
