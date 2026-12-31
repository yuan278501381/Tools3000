//! `--worker=shell-dialog` 隔离系统文件/目录选择对话框处理器（方案 A+ 域 4）。
//!
//! 隔离边界：
//! - 仅在短命独立 `Tools3000_Worker.exe` 内执行 `IFileOpenDialog` / `IFileSaveDialog`，
//!   彻底防止第三方网盘/杀软 Shell 扩展及 .NET CLR 注入 P1 (`Tools3000.exe`) 或 P2 (`Tools3000_GpuiHost.exe`)；
//! - 支持单选文件、多选文件、选择目录、保存文件、预设扩展名过滤与初始目录，
//!   经 `--job=<json>` 读取参数并经 `atomic_write_str` 原子输出结构化结果。

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::atomic_write_str;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GetWindowThreadProcessId, IsWindow,
};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
use crate::watchdog::{StaComGuard, Win32FileDialogParams, run_win32_file_dialog};

/// 文件对话框操作模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ShellDialogMode {
    #[serde(alias = "open", alias = "openFile")]
    OpenFile,
    #[serde(alias = "open_multi", alias = "openFiles")]
    OpenFiles,
    #[serde(alias = "folder", alias = "pickFolder")]
    PickFolder,
    #[serde(alias = "save", alias = "saveFile")]
    SaveFile,
}

/// 扩展名过滤器条目（例如 `label = "PNG Images"`, `pattern = "*.png;*.webp"`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellDialogFilter {
    pub label: String,
    pub pattern: String,
}

fn default_true() -> bool {
    true
}

fn default_filter_index() -> u32 {
    1
}

/// `--worker=shell-dialog` 输入作业契约。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellDialogRequest {
    pub mode: ShellDialogMode,
    pub output_path: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub owner_hwnd: Option<u64>,
    #[serde(default)]
    pub initial_directory: Option<String>,
    #[serde(default)]
    pub default_file_name: Option<String>,
    #[serde(default)]
    pub default_extension: Option<String>,
    #[serde(default)]
    pub filters: Vec<ShellDialogFilter>,
    #[serde(default = "default_filter_index")]
    pub initial_filter_index: u32,
    #[serde(default)]
    pub allow_multi_select: bool,
    #[serde(default = "default_true")]
    pub dereference_links: bool,
    #[serde(default = "default_true")]
    pub dont_add_to_recent: bool,
    /// 自动化 E2E 测试注入：在隔离进程验证 STA COM 初始化后直接返回预设路径，不阻塞弹窗。
    #[serde(default)]
    pub auto_select_path_for_test: Option<String>,
    #[serde(default)]
    pub auto_select_paths_for_test: Vec<String>,
    #[serde(default)]
    pub trace_id: String,
}

/// `--worker=shell-dialog` 输出结构化结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShellDialogResult {
    pub ok: bool,
    pub accepted: bool,
    pub cancelled: bool,
    pub ran_out_of_process: bool,
    pub selected_filter_index: u32,
    pub selected_path: String,
    pub selected_paths: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// 校验 `owner_hwnd` 是否属于当前 Worker 进程的有效窗口；
/// 任何跨进程句柄（如 P3 `CAPTURE_HWND`）或失效句柄一律降级为 `0`，杜绝跨进程 Win32 模态队列耦合或报错。
pub fn sanitize_owner_hwnd(raw: Option<u64>) -> u64 {
    let Some(hwnd_val) = raw.filter(|&v| v != 0) else {
        return 0;
    };
    let hwnd = HWND(hwnd_val as *mut core::ffi::c_void);
    if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return 0;
    }
    let mut owner_pid = 0u32;
    let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner_pid)) };
    let self_pid = unsafe { GetCurrentProcessId() };
    if owner_pid != 0 && owner_pid == self_pid {
        hwnd_val
    } else {
        t3k_warn!(
            "[WARN] ShellDialog sanitized cross-process ownerHwnd={} (owner_pid={}, worker_pid={}) -> 0",
            hwnd_val,
            owner_pid,
            self_pid
        );
        0
    }
}

/// `--worker=shell-dialog` 模式处理器。
#[derive(Debug, Default)]
pub struct ShellDialogHandler;

impl ShellDialogHandler {
    pub fn execute_request(req: &ShellDialogRequest) -> Result<ShellDialogResult, WorkerError> {
        if req.output_path.trim().is_empty() {
            return Err(WorkerError::InvalidJob(
                "shell-dialog outputPath must be non-empty".to_string(),
            ));
        }

        let effective_multi = req.allow_multi_select || req.mode == ShellDialogMode::OpenFiles;

        // 自动化 E2E 沙箱旁路：先真实完成 STA COM 初始化校验，再返回确定性预设路径
        if req.auto_select_path_for_test.is_some() || !req.auto_select_paths_for_test.is_empty() {
            let _com = StaComGuard::init().map_err(WorkerError::ExecutionFailed)?;
            let mut paths = req.auto_select_paths_for_test.clone();
            if paths.is_empty()
                && let Some(single) = req.auto_select_path_for_test.as_ref()
                && !single.trim().is_empty()
            {
                paths.push(single.clone());
            }
            if !effective_multi && paths.len() > 1 {
                paths.truncate(1);
            }
            let accepted = !paths.is_empty();
            let first = paths.first().cloned().unwrap_or_default();
            return Ok(ShellDialogResult {
                ok: true,
                accepted,
                cancelled: !accepted,
                ran_out_of_process: true,
                selected_filter_index: req.initial_filter_index.max(1),
                selected_path: first,
                selected_paths: paths,
                error: None,
            });
        }

        let safe_owner_hwnd = sanitize_owner_hwnd(req.owner_hwnd);
        if safe_owner_hwnd == 0 {
            let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        }

        let params = Win32FileDialogParams {
            is_save: req.mode == ShellDialogMode::SaveFile,
            pick_folder: req.mode == ShellDialogMode::PickFolder,
            allow_multi_select: effective_multi,
            dereference_links: req.dereference_links,
            dont_add_to_recent: req.dont_add_to_recent,
            owner_hwnd: safe_owner_hwnd,
            title: req.title.clone(),
            initial_directory: req.initial_directory.clone(),
            default_file_name: req.default_file_name.clone(),
            default_extension: req.default_extension.clone(),
            filters: req
                .filters
                .iter()
                .filter(|f| !f.label.trim().is_empty() && !f.pattern.trim().is_empty())
                .map(|f| (f.label.clone(), f.pattern.clone()))
                .collect(),
            initial_filter_index: req.initial_filter_index.max(1),
        };

        let outcome = run_win32_file_dialog(&params).map_err(WorkerError::ExecutionFailed)?;
        let selected_path = outcome.selected_paths.first().cloned().unwrap_or_default();
        Ok(ShellDialogResult {
            ok: true,
            accepted: outcome.accepted,
            cancelled: outcome.cancelled,
            ran_out_of_process: true,
            selected_filter_index: outcome.selected_filter_index,
            selected_path,
            selected_paths: outcome.selected_paths,
            error: None,
        })
    }
}

impl WorkerHandler for ShellDialogHandler {
    fn mode(&self) -> WorkerMode {
        WorkerMode::ShellDialog
    }

    fn name(&self) -> &'static str {
        "shell_dialog_worker"
    }

    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }
        let Some(job_path) = ctx.args.job_file.as_deref() else {
            return Err(WorkerError::MissingRequiredArg("--job"));
        };
        let raw = fs::read_to_string(job_path)
            .map_err(|e| WorkerError::InvalidJob(format!("read shell-dialog job failed: {e}")))?;
        let req: ShellDialogRequest = serde_json::from_str(&raw)
            .map_err(|e| WorkerError::InvalidJob(format!("parse ShellDialogRequest failed: {e}")))?;
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }

        let result = Self::execute_request(&req)?;
        let json_out = serde_json::to_string_pretty(&result)
            .map_err(|e| WorkerError::ExecutionFailed(e.to_string()))?;
        atomic_write_str(Path::new(&req.output_path), &json_out)
            .map_err(|e| WorkerError::Io(format!("write shell-dialog result failed: {e}")))?;

        t3k_info!(
            "ShellDialogHandler: mode={:?} accepted={} count={} trace={}",
            req.mode,
            result.accepted,
            result.selected_paths.len(),
            req.trace_id
        );
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::GetDesktopWindow;

    #[test]
    fn hist_072_sanitize_owner_hwnd_rejects_null_invalid_and_cross_process_windows() {
        assert_eq!(sanitize_owner_hwnd(None), 0);
        assert_eq!(sanitize_owner_hwnd(Some(0)), 0);
        assert_eq!(sanitize_owner_hwnd(Some(0xDEAD_BEEF)), 0);

        let desktop = unsafe { GetDesktopWindow() };
        if !desktop.0.is_null() {
            assert_eq!(
                sanitize_owner_hwnd(Some(desktop.0 as usize as u64)),
                0,
                "跨进程窗口句柄绝不可透传给 Worker IFileSaveDialog::Show"
            );
        }
    }
}
