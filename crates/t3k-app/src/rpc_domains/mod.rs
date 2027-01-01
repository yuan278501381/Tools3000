//! 域 1 主宿主 400/400 RPC 对账补齐与 R3 新增路由总装 (`rpc_domains/`)。
//!
//! 架构分层（8+1 高内聚子模块，单文件 `<= 1,500` 行）：
//! - `system_ops`：`app.*`, `config.*`, `general.*` (+ `getPolicyStatus`), `perf.trimMemory`, `plugins.setEnabled`, `system.*`
//! - `hotkey_i18n_stats`：`hotkey.*`, `i18n.*`, `stats.*`
//! - `search_shell`：`search.*` 29 条缺失路由（严守 `DEMAND_START` 红线）
//! - `capture_rpc`：`capture.*` 36 条缺失路由（P1 0 GPU，视觉交互委托 P3/P4）
//! - `ocr_rpc`：`ocr.*` 15 条缺失路由（模型盘扫描、受 `airgap_mode` 控制、委托 P3/P4）
//! - `quicklook_rpc`：`quicklook.*` 20 条缺失路由（Office/PDF 委托 P4 `office-pdf`）
//! - `translate_todo_backup_feedback`：`translate.*`, `todo.*`, `backup.*`, `feedback.*`, `history.*`
//! - `window_picasa_rpc`：`window.*`, `windowManager.*`, `picasaViewer.*`, `remote.*`, `screenAnnotator.clear`,
//!   `spotlight.resetDefaults`, `superPanel.show`, `superpanel.showQuickTranslate`, `workflow.setHotkey`
//!   及 R3 `clipboard.startOleDrag` / `workflow.{approveDraft,rejectDraft,approvalStatus}`

pub mod auto_theme_ops;
pub mod capture_rpc;
pub mod feedback_ops;
pub mod hotkey_i18n_stats;
pub mod ocr_models_mgr;
pub mod ocr_rpc;
pub mod quicklook_rpc;
pub mod resilient_downloader;
pub mod search_props;
pub mod search_shell;
pub mod shell_menu_ops;
pub mod system_ops;
pub mod translate_todo_backup_feedback;
pub mod update_ops;
pub mod window_picasa_rpc;

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_clipboard::ScopedClipboardSession;
use t3k_config::{ConfigDomainSyncBridge, ConfigStore};
use t3k_extension_sdk::RpcError;
use t3k_ipc::{HostEnvelope, MessageBridge, OutboundPriority};
use t3k_protocol::{ApprovalDraftQueue, PendingActionDraft, ProposedAction};
use t3k_system::fs_atomic::atomic_write_str;
use t3k_system::safe_path::{ProbeStatus, SafeProbeOptions, probe_path_safe};

use crate::compliance_guard::ComplianceGuard;
use crate::composition::HostCompositionRoot;
use crate::constants::EXE_WORKER;
use crate::managed_registry::{ManagedChildRegistry, ResidentRole, WorkerMode};
use crate::supervisor::resolve_host_bin_dir;

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(uFormat: u32, hMem: *mut c_void) -> *mut c_void;
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalAlloc(uFlags: u32, dwBytes: usize) -> *mut c_void;
    fn GlobalFree(hMem: *mut c_void) -> *mut c_void;
    fn GlobalLock(hMem: *mut c_void) -> *mut c_void;
    fn GlobalUnlock(hMem: *mut c_void) -> i32;
}

const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
static JOB_SEQ: AtomicU64 = AtomicU64::new(1);
static LAST_SHELL_MENU_WORKER_PID: AtomicU32 = AtomicU32::new(0);
static L3_APPROVAL_QUEUE: OnceLock<Mutex<ApprovalDraftQueue>> = OnceLock::new();

/// P1 `MessageBridge` 异步白名单（严禁在唯一管道读线程同步阻塞执行，100% 对齐 `main:SearchPlugin.cpp`
/// 并覆盖 QuickLook 预览与剪贴板历史查询）。
pub const ASYNC_RPC_METHODS: &[&str] = &[
    "app.checkForUpdates",
    "app.downloadUpdate",
    "app.exportLogs",
    "app.installUpdate",
    "system.migrateDataDir",
    "system.browseDataDirTarget",
    "system.browseFileLocksmithTarget",
    "system.showShellContextMenu",
    "system.showFileProperties",
    // 核心搜索全链路 RPC（对齐 main:SearchPlugin.cpp 全部 27+ 项，彻底消除 P1 读线程队头阻塞与取消失效）
    "search.query",
    "search.openViewport",
    "search.fetchViewportPage",
    "search.closeViewport",
    "search.cancel",
    "search.queryLocalInstant",
    "search.getIndexGeneration",
    "search.getSettings",
    "search.updateSettings",
    "search.saveSettings",
    "search.setIndexExcludeDrives",
    "search.getIndexedFoldersStatus",
    "search.syncIndexedFolder",
    "search.sync",
    "search.rebuildIndex",
    "search.getServiceStatus",
    "search.installSystemService",
    "search.trimMemory",
    "search.stopService",
    "search.getSearchHistory",
    "search.removeSearchHistory",
    "search.clearSearchHistory",
    "search.recordRun",
    "search.recordSearch",
    "search.getDrives",
    "search.batchGetIcons",
    "search.batchGetProperties",
    "search.getDbStats",
    "search.warmup",
    "search.renamePath",
    "search.showShellContextMenu",
    "search.showFileProperties",
    "search.openFileAsAdmin",
    "capture.browseDirectory",
    "capture.downloadInpaintModel",
    "capture.cancelInpaintModelDownload",
    "capture.pickWatermarkImage",
    "capture.runRegionWorkflow",
    "ocr.downloadModel",
    "ocr.downloadScriptPack",
    "ocr.testCustomVlm",
    "ocr.recognizeImageFile",
    "ocr.recognizeRegion",
    "ocr.recognizeVlm",
    // 同源防阻塞：QuickLook 同步预览/P4 Worker 探测绝不可阻塞 P1 管道读线程
    "quicklook.inspect",
    "quicklook.preview",
    "quicklook.extractArchive",
    "quicklook.probeVideo",
    "quicklook.renderOfficePdf",
    "quicklook.renderPdfPage",
    "quicklook.extractPdfText",
    "quicklook.ocrImage",
    "quicklook.videoState",
    "translate.testConnection",
    "translate.lookupWord",
    "translate.multiTranslate",
    "feedback.submit",
    "feedback.solvePow",
    "feedback.refreshHistory",
    "feedback.pickImageFiles",
    "feedback.pickMediaFiles",
    "feedback.readClipboardImage",
    "backup.browseDirectory",
    "backup.chooseLocalExportPath",
    "backup.chooseLocalImportFile",
    "backup.backupNow",
    "backup.testConnection",
    "backup.restoreSnapshot",
    "backup.inspectRemoteSnapshot",
    "backup.listSnapshots",
    "backup.syncNow",
    "windowManager.browseExecutable",
    "windowManager.browseFolder",
    "windowManager.captureWorkspace",
    "windowManager.startWorkspaceCapture",
    // 同源防阻塞：剪贴板历史查询与 OLE 拖放纳入异步池
    "clipboard.queryItems",
    "clipboard.queryTrash",
    "clipboard.startOleDrag",
    "dialog.pickFiles",
    "dialog.pickFolder",
    "dialog.saveFile",
    "spotlight.trigger",
    "spotlight.dismiss",
    "screenAnnotator.toggle",
];

/// 向 `HostCompositionRoot` 注册全部 204 条 `main` 补齐路由 + R3 新增合规/审批/拖拽路由。
pub fn register_all(root: &HostCompositionRoot) -> Result<(), String> {
    system_ops::register(root)?;
    auto_theme_ops::register(root)?;
    update_ops::register(root)?;
    feedback_ops::register(root)?;
    hotkey_i18n_stats::register(root)?;
    search_shell::register(root)?;
    capture_rpc::register(root)?;
    ocr_rpc::register(root)?;
    quicklook_rpc::register(root)?;
    translate_todo_backup_feedback::register(root)?;
    window_picasa_rpc::register(root)?;

    let bridge = root.bridge();
    for &async_method in ASYNC_RPC_METHODS {
        bridge.mark_method_async(async_method);
    }
    register_studio_cancel_rpc(root)?;
    register_lua_execute_rpc(root)?;
    Ok(())
}

pub(crate) fn l3_approval_queue() -> &'static Mutex<ApprovalDraftQueue> {
    L3_APPROVAL_QUEUE.get_or_init(|| Mutex::new(ApprovalDraftQueue::new()))
}

pub(crate) fn monotonic_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 统一断网模式 (`network.airgapMode`) 检查与审计拦截。
pub(crate) fn check_airgap(
    comp: &ComplianceGuard,
    cfg: &ConfigStore,
    action: &str,
    target: &str,
) -> Result<(), RpcError> {
    if comp.is_airgap_mode_enabled(cfg) {
        comp.record_audit(action, target, "E_AIRGAP_BLOCKED", "L0");
        return Err(RpcError::new(
            "E_AIRGAP_BLOCKED",
            format!("airgap mode blocks outbound operation: {action}"),
        ));
    }
    Ok(())
}

/// 统一 GPO 写锁 (`E_POLICY_LOCKED`) 校验 + `ConfigStore` 写入 + 脏域广播 + 审计记录。
pub(crate) fn check_and_set_pointer(
    comp: &ComplianceGuard,
    cfg: &ConfigStore,
    sync: &ConfigDomainSyncBridge,
    action: &str,
    pointer: &str,
    value: Value,
) -> Result<(), RpcError> {
    if let Err(err) = comp.check_write_pointer(pointer) {
        comp.record_audit(action, pointer, err.error_code(), "L2");
        return Err(RpcError::new(err.error_code(), err.to_string()));
    }
    cfg.set_value(pointer, value)
        .map_err(|e| RpcError::new("CONFIG_SET_FAILED", e))?;
    sync.on_config_key_changed(pointer);
    comp.record_audit(action, pointer, "ok", "L2");
    Ok(())
}

/// 按需发送控制指令给常驻子进程（P2 `GpuiHost` / P3 `OverlayHost`）；绝不用于绕过 `DEMAND_START` 拉起 `SearchService`。
#[allow(clippy::too_many_arguments)]
pub(crate) fn notify_resident(
    reg: &ManagedChildRegistry,
    bridge: &Arc<MessageBridge>,
    role: ResidentRole,
    target: &str,
    method: &str,
    payload: Value,
    preserve_focus: bool,
    wake_if_dormant: bool,
) -> Value {
    debug_assert!(role != ResidentRole::SearchService);
    let now = monotonic_now_ms();
    if wake_if_dormant && reg.resident_pid(role).is_none() {
        let _ = reg.ensure_resident(role, Some(Arc::clone(bridge)), None, preserve_focus, now);
    }
    if !preserve_focus {
        let _ = reg.grant_foreground_if_needed(role, false);
    }
    let env = HostEnvelope::cmd(target, method, payload);
    let dispatched = reg.send_resident_envelope(role, &env, OutboundPriority::ControlHigh);
    json!({
        "success": true,
        "dispatched": dispatched,
        "role": role.pipe_tag(),
        "residentPid": reg.resident_pid(role),
        "method": format!("{target}.{method}"),
    })
}

/// 委托 P4 短命隔离舱 (`Tools3000_Worker.exe --worker=<mode> --job=<json>`) 执行高危 Shell/Media/Dialog/OLE 任务，
/// 有限超时等待子进程退出、检查退出码并读取解析 `outputPath` JSON 合并回 RPC 响应。
pub(crate) fn dispatch_p4_worker_job(
    reg: &ManagedChildRegistry,
    data_dir: &Path,
    mode: WorkerMode,
    job_payload: Value,
) -> Value {
    dispatch_p4_worker_job_with_opts(reg, &resolve_host_bin_dir(), data_dir, mode, job_payload, 60_000)
}

pub(crate) fn normalize_shell_dialog_job_and_result(
    job_payload: Option<&mut Value>,
    result: Option<&mut Value>,
) {
    if let Some(Value::Object(obj)) = job_payload {
        let has_initial_dir = obj
            .get("initialDirectory")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        if !has_initial_dir {
            let fallback_dir = ["initialPath", "initialDir", "dir", "directory"]
                .iter()
                .find_map(|k| {
                    obj.get(*k)
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                });
            if let Some(dir) = fallback_dir {
                obj.insert("initialDirectory".to_string(), json!(dir));
            }
        }
    }

    if let Some(Value::Object(obj)) = result {
        let cancelled = obj
            .get("cancelled")
            .and_then(Value::as_bool)
            .or_else(|| obj.get("canceled").and_then(Value::as_bool))
            .unwrap_or(false);
        let runtime_failed = obj.get("timedOut").and_then(Value::as_bool) == Some(true)
            || obj.get("workerAvailable").and_then(Value::as_bool) == Some(false)
            || obj
                .get("exitCode")
                .and_then(Value::as_i64)
                .is_some_and(|c| c != 0)
            || (obj.get("ranOutOfProcess").and_then(Value::as_bool) == Some(false)
                && obj.get("error").is_some());
        let ok_flag = if runtime_failed {
            false
        } else {
            obj.get("ok")
                .and_then(Value::as_bool)
                .unwrap_or_else(|| obj.get("success").and_then(Value::as_bool).unwrap_or(true))
        };
        let success = ok_flag && !cancelled;

        let mut selected_paths: Vec<String> = obj
            .get("selectedPaths")
            .or_else(|| obj.get("paths"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();

        let selected_path = obj
            .get("selectedPath")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                obj.get("path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            })
            .or_else(|| selected_paths.first().cloned());

        if selected_paths.is_empty()
            && let Some(ref p) = selected_path
        {
            selected_paths.push(p.clone());
        }

        obj.insert("success".to_string(), json!(success));
        obj.entry("ok".to_string()).or_insert_with(|| json!(ok_flag));
        obj.entry("accepted".to_string())
            .or_insert_with(|| json!(success));
        obj.insert("cancelled".to_string(), json!(cancelled));
        obj.insert("canceled".to_string(), json!(cancelled));

        let sp_str = selected_path.as_deref().unwrap_or("");
        if obj
            .get("selectedPath")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
        {
            obj.insert("selectedPath".to_string(), json!(sp_str));
        }
        if obj
            .get("path")
            .and_then(Value::as_str)
            .is_none_or(|s| s.trim().is_empty())
        {
            obj.insert("path".to_string(), json!(sp_str));
        }
        if let Some(ref p) = selected_path
            && obj
                .get("exePath")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
        {
            obj.insert("exePath".to_string(), json!(p));
        }
        if obj
            .get("selectedPaths")
            .and_then(Value::as_array)
            .is_none_or(|a| a.is_empty())
        {
            obj.insert("selectedPaths".to_string(), json!(selected_paths));
        }
        if obj
            .get("paths")
            .and_then(Value::as_array)
            .is_none_or(|a| a.is_empty())
        {
            obj.insert("paths".to_string(), json!(selected_paths));
        }
    }
}

pub(crate) fn dispatch_p4_worker_job_with_opts(
    reg: &ManagedChildRegistry,
    bin_dir: &Path,
    data_dir: &Path,
    mode: WorkerMode,
    mut job_payload: Value,
    timeout_ms: u32,
) -> Value {
    let seq = JOB_SEQ.fetch_add(1, Ordering::Relaxed);
    let jobs_dir = data_dir.join("tmp_worker_jobs");
    let _ = std::fs::create_dir_all(&jobs_dir);
    let job_path = jobs_dir.join(format!("job_{}_{}_{}.json", mode.as_flag(), std::process::id(), seq));
    let out_path = jobs_dir.join(format!("out_{}_{}_{}.json", mode.as_flag(), std::process::id(), seq));

    if mode == WorkerMode::ShellDialog {
        normalize_shell_dialog_job_and_result(Some(&mut job_payload), None);
    }
    if let Some(obj) = job_payload.as_object_mut() {
        obj.entry("outputPath".to_string())
            .or_insert_with(|| json!(out_path.display().to_string()));
        if mode == WorkerMode::Ocr {
            let model_dir = data_dir.join("models").join("ocr").display().to_string();
            obj.entry("modelDir".to_string())
                .or_insert_with(|| json!(model_dir));
            obj.entry("language".to_string())
                .or_insert_with(|| json!("auto"));
        }
    }
    let resolved_out_path = job_payload
        .get("outputPath")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .unwrap_or_else(|| out_path.clone());

    let worker_exe = bin_dir.join(EXE_WORKER);
    if !worker_exe.is_file() {
        let mut err_val = json!({
            "success": false,
            "cancelled": false,
            "ranOutOfProcess": false,
            "workerAvailable": false,
            "mode": mode.as_flag(),
            "jobPath": job_path.display().to_string(),
            "outputPath": resolved_out_path.display().to_string(),
            "error": "Tools3000_Worker.exe not present in bin directory",
        });
        if mode == WorkerMode::ShellDialog {
            normalize_shell_dialog_job_and_result(None, Some(&mut err_val));
        }
        return err_val;
    }

    if let Ok(text) = serde_json::to_string_pretty(&job_payload)
        && atomic_write_str(&job_path, &text).is_err()
    {
        let mut err_val = json!({
            "success": false,
            "error": "failed to write worker job file",
        });
        if mode == WorkerMode::ShellDialog {
            normalize_shell_dialog_job_and_result(None, Some(&mut err_val));
        }
        return err_val;
    }

    let mut extra_args = vec![
        "--job".to_string(),
        job_path.display().to_string(),
    ];

    struct CancelEvGuard(Option<usize>);
    impl Drop for CancelEvGuard {
        fn drop(&mut self) {
            if let Some(raw) = self.0.take() {
                unregister_studio_cancel_event(raw);
                unsafe {
                    let _ = windows::Win32::Foundation::CloseHandle(
                        windows::Win32::Foundation::HANDLE(raw as *mut c_void),
                    );
                }
            }
        }
    }
    let mut _cancel_ev_guard = CancelEvGuard(None);
    let mut studio_pipe_setup: Option<(usize, String)> = None;
    #[cfg(windows)]
    if mode == WorkerMode::StudioExport {
        let pipe_name = format!(r"\\.\pipe\t3k_studio_export_{}_{}", std::process::id(), seq);
        let cancel_name = format!(r"Local\t3k_studio_export_cancel_{}_{}", std::process::id(), seq);
        let sid = t3k_isolation::query_current_process_user_sid().unwrap_or_default();
        let sddl = if sid.is_empty() {
            String::new()
        } else {
            t3k_isolation::build_current_user_pipe_sddl(&sid, true)
        };
        if let Ok(raw_pipe) = crate::runtime_inbound::create_duplex_named_pipe_server(&pipe_name, &sddl) {
            extra_args.push("--pipe".to_string());
            extra_args.push(pipe_name.clone());
            _cancel_ev_guard.0 = create_studio_cancel_event(&cancel_name, &sddl);
            if let Some(raw_ev) = _cancel_ev_guard.0 {
                register_studio_cancel_event(raw_ev);
                extra_args.push("--cancel-event".to_string());
                extra_args.push(cancel_name);
            }
            studio_pipe_setup = Some((raw_pipe.0 as usize, pipe_name));
        }
    }

    let (spawn_res, wait_res, studio_pipe_summary) = std::thread::scope(|scope| {
        let mut reader_handle = None;
        let mut pipe_unblock: Option<(String, Arc<std::sync::atomic::AtomicBool>)> = None;

        #[cfg(windows)]
        if let Some((raw_pipe_val, pipe_name)) = studio_pipe_setup {
            let connected = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let conn_c = Arc::clone(&connected);
            reader_handle = Some(scope.spawn(move || {
                let h = windows::Win32::Foundation::HANDLE(raw_pipe_val as *mut c_void);
                let Ok(mut stream) = crate::runtime_inbound::accept_duplex_named_pipe(h) else {
                    return (None, String::new(), 0.0);
                };
                conn_c.store(true, Ordering::Release);
                let mut last_state = None;
                let mut last_err = String::new();
                let mut last_pct = 0.0f64;
                while let Ok((pkt, detail)) = t3k_capture_record::ExportProgressPacket::read_with_error(&mut stream) {
                    last_pct = pkt.progress01;
                    last_state = Some(pkt.state);
                    if !detail.is_empty() {
                        last_err = detail.clone();
                    }
                    let state_str = match pkt.state {
                        t3k_capture_record::ExportProgressState::Running => "running",
                        t3k_capture_record::ExportProgressState::DoneOk => "done_ok",
                        t3k_capture_record::ExportProgressState::DoneFail => "done_fail",
                        t3k_capture_record::ExportProgressState::Canceled => "canceled",
                    };
                    let _ = reg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope {
                            kind: "event".to_string(),
                            id: 0,
                            target: "studio".to_string(),
                            method: "studio.exportProgress".to_string(),
                            payload: json!({
                                "progress01": pkt.progress01,
                                "state": state_str,
                                "error": detail,
                            }),
                            trace_id: Some(String::new()),
                        },
                        OutboundPriority::Normal,
                    );
                    if pkt.state != t3k_capture_record::ExportProgressState::Running {
                        break;
                    }
                }
                (last_state, last_err, last_pct)
            }));
            pipe_unblock = Some((pipe_name, connected));
        }

        let spawn_res = reg.spawn_ephemeral_worker(mode, &extra_args);
        let wait_res = match &spawn_res {
            Ok(o) => Some(reg.wait_for_pid_exit(o.pid, timeout_ms)),
            Err(_) => None,
        };
        if let Some((pipe_name, connected)) = pipe_unblock
            && !connected.load(Ordering::Acquire)
        {
            // Worker 在建连前即已退出或超时：主动触发一次空连接并立即关闭，解阻 accept 并让读取线程遇到 EOF 安全退出；
            // 若 Worker 已经连入并写完包，则绝不提前截断，让 reader_handle 读尽内核缓冲直到 EOF。
            let _ = std::fs::OpenOptions::new().read(true).write(true).open(&pipe_name);
        }
        let summary = reader_handle.and_then(|h| h.join().ok());
        (spawn_res, wait_res, summary)
    });

    let outcome = match spawn_res {
        Ok(o) => o,
        Err(err) => {
            let _ = std::fs::remove_file(&job_path);
            let mut err_val = json!({
                "success": false,
                "ranOutOfProcess": false,
                "mode": mode.as_flag(),
                "error": err,
            });
            if mode == WorkerMode::ShellDialog {
                normalize_shell_dialog_job_and_result(None, Some(&mut err_val));
            }
            return err_val;
        }
    };
    let wait_res = wait_res.expect("wait_res populated when spawn succeeded");
    let mut base = serde_json::Map::new();
    base.insert("ranOutOfProcess".to_string(), json!(true));
    base.insert("workerPid".to_string(), json!(outcome.pid));
    base.insert("demotedMediumIl".to_string(), json!(outcome.launched_demoted_medium_il));
    base.insert("boundToJobObject".to_string(), json!(outcome.bound_to_job_object));
    base.insert("foregroundGranted".to_string(), json!(outcome.foreground_granted));
    base.insert("mode".to_string(), json!(mode.as_flag()));

    let mut result_val = match wait_res {
        Ok(None) => {
            let _ = reg.terminate_pid(outcome.pid);
            reg.reap_pid(outcome.pid);
            base.insert("success".to_string(), json!(false));
            base.insert("timedOut".to_string(), json!(true));
            base.insert(
                "error".to_string(),
                json!(format!("P4 worker timed out after {timeout_ms}ms")),
            );
            Value::Object(base)
        }
        Err(err) => {
            reg.reap_pid(outcome.pid);
            base.insert("success".to_string(), json!(false));
            base.insert("error".to_string(), json!(err));
            Value::Object(base)
        }
        Ok(Some(exit_code)) => {
            base.insert("exitCode".to_string(), json!(exit_code));
            let parsed_out = if mode == WorkerMode::StudioExport {
                None
            } else {
                std::fs::read_to_string(&resolved_out_path)
                    .ok()
                    .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            };
            if let Some(Value::Object(out_map)) = parsed_out {
                for (k, v) in out_map {
                    if !matches!(
                        k.as_str(),
                        "ranOutOfProcess"
                            | "workerPid"
                            | "demotedMediumIl"
                            | "boundToJobObject"
                            | "foregroundGranted"
                            | "mode"
                            | "exitCode"
                    ) {
                        base.insert(k, v);
                    }
                }
            }
            if let Some((st_opt, pipe_err, pct)) = studio_pipe_summary {
                base.insert("progress01".to_string(), json!(pct));
                if let Some(st) = st_opt {
                    let st_name = match st {
                        t3k_capture_record::ExportProgressState::Running => "running",
                        t3k_capture_record::ExportProgressState::DoneOk => "done_ok",
                        t3k_capture_record::ExportProgressState::DoneFail => "done_fail",
                        t3k_capture_record::ExportProgressState::Canceled => "canceled",
                    };
                    base.insert("exportState".to_string(), json!(st_name));
                    if st == t3k_capture_record::ExportProgressState::Canceled {
                        base.insert("cancelled".to_string(), json!(true));
                    }
                }
                if !pipe_err.is_empty() {
                    base.insert("error".to_string(), json!(pipe_err));
                }
            }
            if mode == WorkerMode::StudioExport
                && let Some(final_p) = job_payload.get("finalOutputPathUtf8").and_then(Value::as_str)
            {
                base.insert("outputPath".to_string(), json!(final_p));
                if let Ok(m) = std::fs::metadata(final_p) {
                    base.insert("fileBytes".to_string(), json!(m.len()));
                }
            }
            if exit_code != 0 {
                base.insert("success".to_string(), json!(false));
                base.entry("error".to_string()).or_insert_with(|| {
                    json!(format!("P4 worker exited with non-zero code {exit_code}"))
                });
            } else {
                base.entry("success".to_string()).or_insert_with(|| json!(true));
            }
            Value::Object(base)
        }
    };

    if mode == WorkerMode::ShellDialog {
        normalize_shell_dialog_job_and_result(None, Some(&mut result_val));
    }

    let _ = std::fs::remove_file(&job_path);
    if resolved_out_path == out_path {
        let _ = std::fs::remove_file(&out_path);
    }
    result_val
}

static ACTIVE_STUDIO_CANCEL_EVENTS: OnceLock<Mutex<Vec<usize>>> = OnceLock::new();

fn studio_cancel_events_slot() -> &'static Mutex<Vec<usize>> {
    ACTIVE_STUDIO_CANCEL_EVENTS.get_or_init(|| Mutex::new(Vec::new()))
}

fn register_studio_cancel_event(raw: usize) {
    if raw == 0 {
        return;
    }
    let mut g = studio_cancel_events_slot()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    if !g.contains(&raw) {
        g.push(raw);
    }
}

fn unregister_studio_cancel_event(raw: usize) {
    let mut g = studio_cancel_events_slot()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    g.retain(|&h| h != raw);
}

/// 触发当前所有活跃 `StudioExport` 任务的取消事件，供 `overlay.cancelStudioExport` 调用。
pub(crate) fn cancel_active_studio_exports() -> usize {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetEvent(hEvent: isize) -> i32;
        }
        let handles: Vec<usize> = studio_cancel_events_slot()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let mut count = 0usize;
        for raw in handles {
            if raw != 0 && unsafe { SetEvent(raw as isize) } != 0 {
                count += 1;
            }
        }
        count
    }
    #[cfg(not(windows))]
    {
        0
    }
}

fn register_studio_cancel_rpc(root: &HostCompositionRoot) -> Result<(), String> {
    root.register_host_fn("overlay.cancelStudioExport", |_req| {
        let signaled = cancel_active_studio_exports();
        Ok(json!({ "success": true, "signaledCount": signaled }))
    })
}

fn register_lua_execute_rpc(root: &HostCompositionRoot) -> Result<(), String> {
    let coord_lua = root.coordinator();
    root.register_host_fn("lua.execute", move |req| {
        coord_lua.invoke_lua_execute(&req.payload)
    })
}

#[cfg(windows)]
fn create_studio_cancel_event(name: &str, sddl: &str) -> Option<usize> {
    use windows::Win32::Foundation::{HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{
        ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
    };
    use windows::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
    use windows::core::PCWSTR;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateEventW(
            lpEventAttributes: *const c_void,
            bManualReset: i32,
            bInitialState: i32,
            lpName: *const u16,
        ) -> isize;
    }

    let wide: Vec<u16> = OsStr::new(name).encode_wide().chain(std::iter::once(0)).collect();
    let mut sd = PSECURITY_DESCRIPTOR::default();
    let sa_opt = if !sddl.trim().is_empty() {
        let wide_sddl: Vec<u16> = OsStr::new(sddl).encode_wide().chain(std::iter::once(0)).collect();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                PCWSTR(wide_sddl.as_ptr()),
                SDDL_REVISION_1,
                &mut sd,
                None,
            )
        }
        .is_ok()
            && !sd.0.is_null()
        {
            Some(SECURITY_ATTRIBUTES {
                nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
                lpSecurityDescriptor: sd.0,
                bInheritHandle: windows::core::BOOL(0),
            })
        } else {
            None
        }
    } else {
        None
    };

    let sa_ptr = sa_opt
        .as_ref()
        .map_or(std::ptr::null(), |sa| (sa as *const SECURITY_ATTRIBUTES).cast::<c_void>());
    let raw = unsafe { CreateEventW(sa_ptr, 1, 0, wide.as_ptr()) };
    if !sd.0.is_null() {
        unsafe {
            let _ = LocalFree(Some(HLOCAL(sd.0)));
        }
    }
    if raw == 0 { None } else { Some(raw as usize) }
}

/// 经 `t3k_clipboard::ScopedClipboardSession` 安全写入 Unicode 文本（绝不裸调 `OpenClipboard`）。
pub(crate) fn copy_unicode_text_safely(text: &str) -> Result<(), String> {
    let mut session = ScopedClipboardSession::new_win32();
    if !session.open(0, 3, 15, None) {
        return Err("open clipboard failed".to_string());
    }
    #[cfg(windows)]
    {
        let wide: Vec<u16> = OsStr::new(text)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let byte_len = wide.len().saturating_mul(2);
        unsafe {
            let _ = EmptyClipboard();
            let h = GlobalAlloc(GMEM_MOVEABLE, byte_len);
            if h.is_null() {
                return Err("GlobalAlloc failed".to_string());
            }
            let ptr = GlobalLock(h) as *mut u16;
            if ptr.is_null() {
                let _ = GlobalFree(h);
                return Err("GlobalLock failed".to_string());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            let _ = GlobalUnlock(h);
            if SetClipboardData(CF_UNICODETEXT, h).is_null() {
                let _ = GlobalFree(h);
                return Err("SetClipboardData(CF_UNICODETEXT) failed".to_string());
            }
        }
    }
    Ok(())
}

/// 验证并安全探测本地路径（阻断云盘离线占位符阻塞）。
pub(crate) fn probe_local_path_nonblocking(raw: &str) -> Result<PathBuf, RpcError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(RpcError::new("INVALID_PARAMS", "missing 'path'"));
    }
    let path = PathBuf::from(trimmed);
    let res = probe_path_safe(&path, &SafeProbeOptions::default());
    if res.status != ProbeStatus::Ok && res.win32_error != 0 {
        return Err(RpcError::new(
            "PATH_PROBE_FAILED",
            format!("path probe blocked: {:?} (win32={})", res.status, res.win32_error),
        ));
    }
    Ok(path)
}

/// QuickLook 专用非阻塞路径校验：仅拒空路径，将网络离线/超时/云占位交给 `QuickLookPreviewPayload` / `RichPreview` 生成降级卡片。
pub(crate) fn probe_local_path_for_quicklook(raw: &str) -> Result<PathBuf, RpcError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(RpcError::new("INVALID_PARAMS", "missing 'path'"));
    }
    Ok(PathBuf::from(trimmed))
}

/// 专用不强杀的 `ShellMenu` Worker 派发（允许属性页 / 异步 `InvokeCommand` 长期保活，仅在重开右键菜单时清理旧菜单 Worker）。
pub(crate) fn dispatch_shell_menu_worker(
    reg: &Arc<ManagedChildRegistry>,
    data_dir: &Path,
    mut job_payload: Value,
    track_as_menu: bool,
    dry_run: bool,
) -> Value {
    if dry_run {
        return dispatch_p4_worker_job(reg, data_dir, WorkerMode::ShellMenu, job_payload);
    }
    let bin_dir = resolve_host_bin_dir();
    let worker_exe = bin_dir.join(EXE_WORKER);
    if !worker_exe.is_file() {
        return json!({
            "success": false,
            "ranOutOfProcess": false,
            "workerAvailable": false,
            "mode": WorkerMode::ShellMenu.as_flag(),
            "error": "Tools3000_Worker.exe not present in bin directory",
        });
    }

    // 重开右键菜单时先温和清理上一轮遗留菜单 Worker，绝不误杀属性页 Worker
    if track_as_menu {
        let prev_pid = LAST_SHELL_MENU_WORKER_PID.swap(0, Ordering::AcqRel);
        if prev_pid != 0 {
            let _ = reg.terminate_pid(prev_pid);
            reg.reap_pid(prev_pid);
        }
    }

    let seq = JOB_SEQ.fetch_add(1, Ordering::Relaxed);
    let jobs_dir = data_dir.join("tmp_worker_jobs");
    let _ = std::fs::create_dir_all(&jobs_dir);
    let job_path = jobs_dir.join(format!("job_shell_menu_{}_{}.json", std::process::id(), seq));
    let out_path = jobs_dir.join(format!("out_shell_menu_{}_{}.json", std::process::id(), seq));
    if let Some(obj) = job_payload.as_object_mut() {
        obj.entry("outputPath".to_string())
            .or_insert_with(|| json!(out_path.display().to_string()));
    }
    if let Ok(text) = serde_json::to_string_pretty(&job_payload)
        && atomic_write_str(&job_path, &text).is_err()
    {
        return json!({
            "success": false,
            "error": "failed to write shell-menu worker job file",
        });
    }

    let extra_args = vec!["--job".to_string(), job_path.display().to_string()];
    let outcome = match reg.spawn_ephemeral_worker(WorkerMode::ShellMenu, &extra_args) {
        Ok(o) => o,
        Err(err) => {
            let _ = std::fs::remove_file(&job_path);
            return json!({
                "success": false,
                "ranOutOfProcess": false,
                "mode": WorkerMode::ShellMenu.as_flag(),
                "error": err,
            });
        }
    };
    let pid = outcome.pid;
    if track_as_menu {
        LAST_SHELL_MENU_WORKER_PID.store(pid, Ordering::Release);
    }

    // 后台长期等待自然退出并回收句柄与临时文件（绝不 60s 强杀，确保属性页/解压/压缩等长操作不被中断）
    let reg_reap = Arc::clone(reg);
    let job_cleanup = job_path.clone();
    let out_cleanup = out_path.clone();
    let _ = std::thread::Builder::new()
        .name(format!("t3k-shellmenu-reap-{pid}"))
        .spawn(move || {
            loop {
                match reg_reap.wait_for_pid_exit(pid, 60_000) {
                    Ok(Some(_)) | Err(_) => break,
                    Ok(None) => continue,
                }
            }
            if track_as_menu {
                let _ = LAST_SHELL_MENU_WORKER_PID.compare_exchange(
                    pid,
                    0,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
            reg_reap.reap_pid(pid);
            let _ = std::fs::remove_file(&job_cleanup);
            let _ = std::fs::remove_file(&out_cleanup);
        });

    json!({
        "success": true,
        "ranOutOfProcess": true,
        "keepAlive": true,
        "workerPid": pid,
        "demotedMediumIl": outcome.launched_demoted_medium_il,
        "boundToJobObject": outcome.bound_to_job_object,
        "foregroundGranted": outcome.foreground_granted,
        "mode": WorkerMode::ShellMenu.as_flag(),
    })
}

/// 打开目录或选中文件（统一委派 `FileManagerLauncher`，失败时安全回退 `explorer.exe`）。
pub(crate) fn open_folder_or_select(path: &Path, select_item: bool) -> Result<(), String> {
    open_folder_or_select_with_config(None, path, select_item)
}

fn open_folder_or_select_explorer_fallback(path: &Path, select_item: bool) -> Result<(), String> {
    let mut cmd = Command::new("explorer.exe");
    if select_item {
        cmd.arg(format!("/select,{}", path.display()));
    } else {
        cmd.arg(path);
    }
    cmd.spawn()
        .map(|_| ())
        .map_err(|e| format!("launch explorer failed: {e}"))
}

/// 依据 `/general/fileManager` 配置经 `FileManagerLauncher` 打开目录或在父目录定位文件，失败时安全回退 `explorer.exe`。
pub(crate) fn open_folder_or_select_with_config(
    cfg: Option<&t3k_config::ConfigStore>,
    path: &Path,
    select_item: bool,
) -> Result<(), String> {
    let fm_val = cfg.and_then(|c| c.get_value("/general/fileManager"));
    let fm_cfg = t3k_dialog::FileManagerLauncher::config_from_json(fm_val.as_ref());
    let target = path.display().to_string();
    let launched = if select_item {
        t3k_dialog::FileManagerLauncher::reveal_item_in_folder(&fm_cfg, &target)
    } else if path.is_dir() {
        t3k_dialog::FileManagerLauncher::open_directory(&fm_cfg, &target)
    } else {
        t3k_dialog::FileManagerLauncher::reveal_item_in_folder(&fm_cfg, &target)
    };
    if launched {
        Ok(())
    } else {
        open_folder_or_select_explorer_fallback(path, select_item)
    }
}

/// 校验并安全打开白名单协议 URL（仅放行 `http://` / `https://` / `ms-settings:` / `mailto:`）。
pub(crate) fn open_whitelisted_url(raw_url: &str) -> Result<(), RpcError> {
    let trimmed = raw_url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let allowed = lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("ms-settings:")
        || lower.starts_with("mailto:");
    if !allowed || trimmed.contains(['"', '\r', '\n']) {
        return Err(RpcError::new("INVALID_URL", "unsupported or unsafe URL scheme"));
    }
    Command::new("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", trimmed])
        .spawn()
        .map(|_| ())
        .map_err(|e| RpcError::new("OPEN_URL_FAILED", e.to_string()))
}

/// 递归规范化 JSON 值（对象键按字典序排序），确保跨通道计算的摘要 100% 确定性一致。
pub(crate) fn canonicalize_json_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted = std::collections::BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.clone(), canonicalize_json_value(v));
            }
            let mut out = serde_json::Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k, v);
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(canonicalize_json_value).collect()),
        other => other.clone(),
    }
}

/// 基于规范 JSON `{ "id": wf_id, "input": ..., "context": ... }` 计算 L3 工作流参数绑定 SHA-256 摘要。
pub(crate) fn compute_l3_workflow_payload_hash(wf_id: &str, payload: &Value) -> String {
    let input_val = payload.get("input").and_then(Value::as_str).unwrap_or("");
    let ctx_val = payload
        .get("context")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let canonical = canonicalize_json_value(&json!({
        "id": wf_id.trim(),
        "input": input_val,
        "context": ctx_val,
    }));
    let serialized = serde_json::to_string(&canonical).unwrap_or_default();
    t3k_update::compute_sha256_hex(serialized.as_bytes())
}

/// 将任意高危动作流草稿提交至 L3 人类审批队列（队列上限 5、500ms 防误触冷静期，非阻塞推送 P2）。
#[cfg(test)]
pub(crate) fn submit_l3_approval_draft(
    reg: &Arc<ManagedChildRegistry>,
    bridge: &Arc<MessageBridge>,
    summary: &str,
    actions: Vec<ProposedAction>,
    trace_id: &str,
) -> Result<Value, RpcError> {
    submit_l3_approval_draft_with_binding(reg, bridge, summary, actions, trace_id, None, None)
}

pub(crate) fn submit_l3_approval_draft_with_binding(
    reg: &Arc<ManagedChildRegistry>,
    bridge: &Arc<MessageBridge>,
    summary: &str,
    actions: Vec<ProposedAction>,
    trace_id: &str,
    workflow_id: Option<&str>,
    payload_hash: Option<&str>,
) -> Result<Value, RpcError> {
    let now = monotonic_now_ms();
    let seq = JOB_SEQ.fetch_add(1, Ordering::Relaxed);
    let draft_id = format!("draft-{}-{seq}", std::process::id());
    let mut draft = PendingActionDraft::new(
        draft_id.clone(),
        std::process::id(),
        trace_id.to_string(),
        summary.to_string(),
        actions,
        now,
    );
    let norm_wf = workflow_id.map(str::trim).filter(|s| !s.is_empty());
    let norm_hash = payload_hash.map(str::trim).filter(|s| !s.is_empty());
    if norm_wf.is_some() || norm_hash.is_some() {
        draft = draft.with_binding(norm_wf.unwrap_or(""), norm_hash.unwrap_or(""));
    }
    let expires_at = draft.expires_at_ms;
    {
        let mut q = l3_approval_queue().lock().unwrap_or_else(|p| p.into_inner());
        q.enqueue(draft.clone(), now)
            .map_err(|e| RpcError::new(e.code.as_str(), e.message))?;
    }
    let mut event_payload = json!({
        "draftId": draft.draft_id,
        "summary": draft.summary,
        "actions": draft.actions.iter().map(|a| json!({
            "kind": a.kind,
            "target": a.target,
            "command": a.command_preview,
            "reason": a.risk_note,
        })).collect::<Vec<_>>(),
        "expiresAtMs": expires_at,
    });
    if let Some(wf) = norm_wf {
        event_payload["workflowId"] = json!(wf);
    }
    // 绝不在提交流程同步阻塞等待 P2 启动/渲染（若 P2 在线直接发信封，否则后台唤醒通知）。
    let env = HostEnvelope::cmd("workflow", "pendingApproval", event_payload);
    if !reg.send_resident_envelope(ResidentRole::GpuiHost, &env, OutboundPriority::ControlHigh) {
        let reg_bg = Arc::clone(reg);
        let br_bg = Arc::clone(bridge);
        let _ = std::thread::Builder::new()
            .name("t3k-l3-notify".into())
            .spawn(move || {
                if reg_bg
                    .ensure_resident(ResidentRole::GpuiHost, Some(br_bg), None, true, now)
                    .is_ok()
                {
                    let _ = reg_bg.send_resident_envelope(
                        ResidentRole::GpuiHost,
                        &env,
                        OutboundPriority::ControlHigh,
                    );
                }
            });
    }
    Ok(json!({
        "ok": true,
        "success": true,
        "status": "pending_approval",
        "draftId": draft_id,
        "expiresAtMs": expires_at,
        "expiresAt": expires_at,
    }))
}

pub(crate) fn encode_base64_bytes(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as usize;
        let b1 = chunk.get(1).copied().unwrap_or(0) as usize;
        let b2 = chunk.get(2).copied().unwrap_or(0) as usize;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(triple >> 18) & 0x3F] as char);
        out.push(TABLE[(triple >> 12) & 0x3F] as char);
        out.push(if chunk.len() > 1 {
            TABLE[(triple >> 6) & 0x3F] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[triple & 0x3F] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use t3k_extension_sdk::RpcRequest;
    use t3k_isolation::RuntimeNamespace;

    use super::*;

    fn make_full_test_root(tag: &str) -> HostCompositionRoot {
        use std::sync::atomic::{AtomicU64, Ordering};
        static RPC_TEST_SEQ: AtomicU64 = AtomicU64::new(1);
        let seq = RPC_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kRpcDomains_{tag}_{}_{}_{}", std::process::id(), nanos, seq);
        ns.allow_scm_service = false;
        let data_dir = std::env::temp_dir().join(&ns.prefix);
        let _ = std::fs::remove_dir_all(&data_dir);
        HostCompositionRoot::bootstrap(crate::composition::HostBootConfig::for_probe(
            ns, data_dir,
        ))
        .expect("bootstrap")
    }

    #[test]
    fn registers_all_400_main_baseline_rpcs_with_zero_conflict() {
        let root = make_full_test_root("Parity400");
        let baseline_raw = include_str!("../../../../scripts/gates/rpc_baseline_main.json");
        let parsed: Value = serde_json::from_str(baseline_raw).expect("parse baseline json");
        let methods = parsed["methods"].as_array().expect("methods array");
        assert_eq!(methods.len(), 400);

        let mut registered: BTreeSet<String> = BTreeSet::new();
        for m in root.registered_modules() {
            for rpc in m.rpc_methods {
                registered.insert(rpc);
            }
        }
        for rpc in root.host_rpc_methods() {
            registered.insert(rpc);
        }

        let mut missing = Vec::new();
        for m in methods {
            let name = m.as_str().unwrap();
            if !registered.contains(name) {
                missing.push(name.to_string());
            }
        }
        assert!(missing.is_empty(), "缺失基线 RPC ({}): {:?}", missing.len(), missing);

        // 校验 R3 新增路由同时存在
        for r3 in [
            "general.getPolicyStatus",
            "clipboard.startOleDrag",
            "workflow.proposeDraft",
            "workflow.approveDraft",
            "workflow.rejectDraft",
            "workflow.approvalStatus",
            "workflow.getApprovalStatus",
        ] {
            assert!(registered.contains(r3), "缺失 R3 路由: {r3}");
        }

        // 校验 workflow.proposeDraft 非阻塞受理 {summary, actions} 并可由 getApprovalStatus 查回
        let prop = root.dispatch_rpc(RpcRequest {
            method: "workflow.proposeDraft".to_string(),
            trace_id: "t-prop".to_string(),
            payload: json!({
                "summary": "run sample workflow",
                "actions": [{ "kind": "builtin", "target": "builtin.copy_text", "commandPreview": "copy()" }],
            }),
        });
        assert!(prop.ok, "proposeDraft failed: {:?}", prop.error);
        let prop_data = prop.data.unwrap();
        assert_eq!(prop_data["status"], json!("pending_approval"));
        let draft_id = prop_data["draftId"].as_str().unwrap().to_string();

        let gst = root.dispatch_rpc(RpcRequest {
            method: "workflow.getApprovalStatus".to_string(),
            trace_id: "t-gst".to_string(),
            payload: json!({ "draftId": draft_id }),
        });
        assert!(gst.ok);
        assert_eq!(gst.data.unwrap()["status"], json!("pending_approval"));
    }

    #[test]
    fn airgap_l3_calmdown_and_key_domain_routes_behave_deterministically() {
        let root = make_full_test_root("Behavior");

        // 1. general.getPolicyStatus 返回真实策略状态
        let pol = root.dispatch_rpc(RpcRequest {
            method: "general.getPolicyStatus".to_string(),
            trace_id: "r-pol".to_string(),
            payload: json!({}),
        });
        assert!(pol.ok);
        assert_eq!(pol.data.unwrap()["airgapMode"], json!(false));

        // 2. 开启断网模式后，app.downloadUpdate / system.openUrl 必须返回 E_AIRGAP_BLOCKED
        let _ = root.config().set_value("/network/airgapMode", json!(true));
        let dl = root.dispatch_rpc(RpcRequest {
            method: "app.downloadUpdate".to_string(),
            trace_id: "r-dl".to_string(),
            payload: json!({}),
        });
        assert!(!dl.ok);
        assert_eq!(dl.error.unwrap().code, "E_AIRGAP_BLOCKED");
        let _ = root.config().set_value("/network/airgapMode", json!(false));

        // 3. L3 审批队列：500ms 冷静期拦截与拒绝/状态查询
        let sub = submit_l3_approval_draft(
            &root.registry(),
            &root.bridge(),
            "test script",
            vec![ProposedAction {
                kind: "lua".to_string(),
                target: "demo".to_string(),
                command_preview: "demo()".to_string(),
                risk_note: "test".to_string(),
            }],
            "r-l3",
        )
        .unwrap();
        let draft_id = sub["draftId"].as_str().unwrap().to_string();
        let approve_early = root.dispatch_rpc(RpcRequest {
            method: "workflow.approveDraft".to_string(),
            trace_id: "r-l3-app".to_string(),
            payload: json!({ "draftId": draft_id }),
        });
        assert!(!approve_early.ok);
        assert_eq!(approve_early.error.unwrap().code, "E_APPROVAL_CALMDOWN_ACTIVE");

        let rej = root.dispatch_rpc(RpcRequest {
            method: "workflow.rejectDraft".to_string(),
            trace_id: "r-l3-rej".to_string(),
            payload: json!({ "draftId": draft_id }),
        });
        assert!(rej.ok);

        let st = root.dispatch_rpc(RpcRequest {
            method: "workflow.approvalStatus".to_string(),
            trace_id: "r-l3-st".to_string(),
            payload: json!({ "draftId": draft_id }),
        });
        assert!(st.ok);
        assert_eq!(st.data.unwrap()["status"], json!("rejected"));
    }

    #[test]
    fn dispatch_p4_worker_job_waits_and_merges_output_json_or_reports_nonzero_exit() {
        use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
        use crate::managed_registry::{
            ManagedProcessBackend, ManagedSpawnOutcome, ManagedSpawnRequest,
        };

        struct MockWorkerBackend {
            exit_code: AtomicU32,
            next_pid: AtomicU32,
            write_output: bool,
        }

        impl ManagedProcessBackend for MockWorkerBackend {
            fn is_current_process_elevated(&self) -> bool {
                false
            }
            fn spawn(&self, req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
                let pid = self.next_pid.fetch_add(1, AtomicOrdering::Relaxed);
                if self.write_output
                    && let Some(idx) = req.args.iter().position(|a| a == "--job")
                    && let Some(job_path) = req.args.get(idx + 1)
                    && let Ok(raw) = std::fs::read_to_string(job_path)
                    && let Ok(v) = serde_json::from_str::<Value>(&raw)
                    && let Some(out_p) = v.get("outputPath").and_then(Value::as_str)
                {
                    let _ = std::fs::write(
                        out_p,
                        r#"{"paths":["C:\\demo\\a.png"],"cancelled":false,"pages":3,"text":"ok"}"#,
                    );
                }
                Ok(ManagedSpawnOutcome {
                    pid,
                    launched_demoted_medium_il: true,
                    bound_to_job_object: true,
                    foreground_granted: true,
                })
            }
            fn is_pid_alive(&self, _pid: u32) -> bool {
                false
            }
            fn terminate_pid(&self, _pid: u32) -> bool {
                true
            }
            fn allow_set_foreground(&self, _pid: u32) -> bool {
                true
            }
            fn wait_for_exit(&self, _pid: u32, _timeout_ms: u32) -> Result<Option<u32>, String> {
                Ok(Some(self.exit_code.load(AtomicOrdering::Relaxed)))
            }
        }

        let dir = std::env::temp_dir().join(format!("t3k_p4_dispatch_{}", std::process::id()));
        let bin_dir = dir.join("bin");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(bin_dir.join(EXE_WORKER), b"stub").unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kP4Dispatch_{}", std::process::id());
        ns.allow_scm_service = false;

        let ok_backend = Arc::new(MockWorkerBackend {
            exit_code: AtomicU32::new(0),
            next_pid: AtomicU32::new(8200),
            write_output: true,
        });
        let reg_ok = ManagedChildRegistry::with_backend(ns.clone(), bin_dir.clone(), dir.clone(), ok_backend);
        let res = dispatch_p4_worker_job_with_opts(
            &reg_ok,
            &bin_dir,
            &dir,
            WorkerMode::ShellDialog,
            json!({ "mode": "pick_files" }),
            5000,
        );
        assert_eq!(res["success"], json!(true));
        assert_eq!(res["exitCode"], json!(0));
        assert_eq!(res["paths"], json!(["C:\\demo\\a.png"]));
        assert_eq!(res["cancelled"], json!(false));
        assert_eq!(res["pages"], json!(3));

        // 非零退出码时必须返回 success=false 并带 error 诊断
        let fail_backend = Arc::new(MockWorkerBackend {
            exit_code: AtomicU32::new(2),
            next_pid: AtomicU32::new(8300),
            write_output: false,
        });
        let reg_fail = ManagedChildRegistry::with_backend(ns, bin_dir.clone(), dir.clone(), fail_backend);
        let fail_res = dispatch_p4_worker_job_with_opts(
            &reg_fail,
            &bin_dir,
            &dir,
            WorkerMode::Ocr,
            json!({ "mode": "ocr" }),
            5000,
        );
        assert_eq!(fail_res["success"], json!(false));
        assert_eq!(fail_res["exitCode"], json!(2));
        assert!(fail_res["error"].as_str().unwrap_or("").contains("non-zero"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn m6_integration_contracts_quicklook_migration_ocr_shell_and_audio_work_end_to_end() {
        let root = make_full_test_root("M6Contracts");
        let tmp = std::env::temp_dir().join(format!("t3k_m6_rpc_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // 1. quicklook.inspect 必须返回顶层扁平 GPUI 字段，禁止嵌套 "preview" 包装
        let sample_txt = tmp.join("readme.txt");
        std::fs::write(&sample_txt, "hello m6 quicklook").unwrap();
        let ql = root.dispatch_rpc(RpcRequest {
            method: "quicklook.inspect".to_string(),
            trace_id: "m6-ql".to_string(),
            payload: json!({ "path": sample_txt.display().to_string() }),
        });
        assert!(ql.ok);
        let ql_data = ql.data.unwrap();
        assert!(ql_data.get("preview").is_none(), "quicklook.inspect must be flat");
        for req_key in [
            "exists",
            "path",
            "name",
            "extension",
            "type",
            "isDirectory",
            "size",
            "formattedSize",
            "modified",
            "dataUri",
            "imageWidth",
            "imageHeight",
            "designMeta",
            "designFallback",
            "dxfData",
            "meshData",
            "archiveData",
            "fontData",
            "lnkInfo",
            "error",
        ] {
            assert!(ql_data.get(req_key).is_some(), "missing flat key: {req_key}");
        }
        assert_eq!(ql_data["exists"], json!(true));
        assert_eq!(ql_data["extension"], json!("txt"));
        assert_eq!(ql_data["type"], json!("code"));
        assert_eq!(ql_data["content"], json!("hello m6 quicklook"));

        // 2. system.inspectDataDirTarget 必须返回完整 14 字段 + system.migrateDataDir dryRunForTest 写盘作业描述
        let target_dir = tmp.join("custom_data_target");
        let insp = root.dispatch_rpc(RpcRequest {
            method: "system.inspectDataDirTarget".to_string(),
            trace_id: "m6-insp".to_string(),
            payload: json!({ "path": target_dir.display().to_string() }),
        });
        assert!(insp.ok);
        let insp_data = insp.data.unwrap();
        for f in [
            "ok",
            "reason",
            "reasonMessage",
            "currentDir",
            "rawTargetDir",
            "effectiveTargetDir",
            "defaultDataDir",
            "adoptDir",
            "hasExistingData",
            "requiresSubdir",
            "canAdopt",
            "canMigrate",
            "sourceBytes",
            "targetFreeBytes",
        ] {
            assert!(insp_data.get(f).is_some(), "missing inspect field: {f}");
        }
        assert_eq!(insp_data["ok"], json!(true));

        let mig = root.dispatch_rpc(RpcRequest {
            method: "system.migrateDataDir".to_string(),
            trace_id: "m6-mig".to_string(),
            payload: json!({
                "targetPath": target_dir.display().to_string(),
                "dryRunForTest": true,
            }),
        });
        assert!(mig.ok);
        let mig_data = mig.data.unwrap();
        assert_eq!(mig_data["success"], json!(true));
        assert_eq!(mig_data["dryRun"], json!(true));
        let job_file = PathBuf::from(mig_data["jobFilePath"].as_str().unwrap());
        assert!(job_file.is_file());
        let _ = std::fs::remove_file(&job_file);

        // 3. system.updateShellMenuConfig & picasaViewer.{associateAll, unassociateAll} 走 ShellIntegrationManager (sandbox dry_run)
        let sh = root.dispatch_rpc(RpcRequest {
            method: "system.updateShellMenuConfig".to_string(),
            trace_id: "m6-shell".to_string(),
            payload: json!({ "searchFolder": true, "dryRunForTest": true }),
        });
        assert!(sh.ok);
        let sh_data = sh.data.unwrap();
        assert_eq!(sh_data["shellSync"]["dryRun"], json!(true));
        assert_eq!(sh_data["shellSync"]["ok"], json!(true));

        let pa = root.dispatch_rpc(RpcRequest {
            method: "picasaViewer.associateAll".to_string(),
            trace_id: "m6-pa".to_string(),
            payload: json!({ "dryRunForTest": true }),
        });
        assert!(pa.ok);
        assert_eq!(pa.data.unwrap()["report"]["associated"], json!(true));

        // 4. windowManager.getVirtualDesktops 经 VirtualDesktopController 返回结构化桌面集合
        let vd = root.dispatch_rpc(RpcRequest {
            method: "windowManager.getVirtualDesktops".to_string(),
            trace_id: "m6-vd".to_string(),
            payload: json!({}),
        });
        assert!(vd.ok);
        let vd_data = vd.data.unwrap();
        assert!(vd_data["count"].as_u64().unwrap_or(0) >= 1);

        // 5. recording.getCapabilities 含 audioDevices + BuiltinCommandBus 已注册音频命令
        let cap = root.dispatch_rpc(RpcRequest {
            method: "recording.getCapabilities".to_string(),
            trace_id: "m6-rec".to_string(),
            payload: json!({}),
        });
        assert!(cap.ok);
        assert!(cap.data.unwrap().get("audioDevices").is_some());

        let bus_res = root.coordinator().actions_bus().execute(
            t3k_actions::BuiltinCommand::AppVolumeMute,
            &t3k_actions::CommandExecutionContext::default(),
        );
        assert!(bus_res.dispatched);

        // 6. translate.lookupWord 断网阻断 + ocr.recognizeVlm 推荐回退本地 P4 OCR (含 modelDir)
        let _ = root.config().set_value("/network/airgapMode", json!(true));
        let lw = root.dispatch_rpc(RpcRequest {
            method: "translate.lookupWord".to_string(),
            trace_id: "m6-lw".to_string(),
            payload: json!({ "word": "hello" }),
        });
        assert!(!lw.ok);
        assert_eq!(lw.error.unwrap().code, "E_AIRGAP_BLOCKED");

        let sample_png = tmp.join("sample_vlm.png");
        let png_bytes = crate::clipboard_win32::encode_rgba_to_png(1, 1, &[255, 255, 255, 255])
            .expect("encode synthetic 1x1 png fixture");
        std::fs::write(&sample_png, &png_bytes).unwrap();

        let vlm_blocked = root.dispatch_rpc(RpcRequest {
            method: "ocr.recognizeVlm".to_string(),
            trace_id: "m6-vlm-block".to_string(),
            payload: json!({
                "path": sample_png.display().to_string(),
                "baseUrl": "https://api.example.com/v1",
                "model": "gpt-4o-mini",
            }),
        });
        assert!(!vlm_blocked.ok);
        assert_eq!(vlm_blocked.error.unwrap().code, "E_AIRGAP_BLOCKED");

        let vlm = root.dispatch_rpc(RpcRequest {
            method: "ocr.recognizeVlm".to_string(),
            trace_id: "m6-vlm".to_string(),
            payload: json!({
                "path": sample_png.display().to_string(),
                "baseUrl": "https://api.example.com/v1",
                "model": "gpt-4o-mini",
                "fallbackLocal": true,
            }),
        });
        assert!(vlm.ok);
        let vlm_data = vlm.data.unwrap();
        assert_eq!(vlm_data["fallbackUsed"], json!(true));
        assert!(matches!(
            vlm_data["vlmErrorCode"].as_str(),
            Some("airgap_blocked" | "E_AIRGAP_BLOCKED")
        ));
        let _ = root.config().set_value("/network/airgapMode", json!(false));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn m6_gate2_regression_contracts_all_tracks_work_end_to_end() {
        let root = make_full_test_root("M6Gate2");
        let tmp = std::env::temp_dir().join(format!("t3k_m6_g2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // 1. Track 1: translate.testConnection 必须脱敏 ?key=... 与 apiKey，绝不明文回显
        let tc = root.dispatch_rpc(RpcRequest {
            method: "translate.testConnection".to_string(),
            trace_id: "g2-tc".to_string(),
            payload: json!({
                "engine": "google",
                "endpoint": "http://127.0.0.1:9/v1/test?key=SUPER_SECRET_QKEY",
                "apiKey": "SK_LIVE_SECRET_HEADER",
            }),
        });
        assert!(tc.ok);
        let tc_str = tc.data.unwrap().to_string();
        assert!(!tc_str.contains("SUPER_SECRET_QKEY"), "query key leaked: {tc_str}");
        assert!(!tc_str.contains("SK_LIVE_SECRET_HEADER"), "apiKey leaked: {tc_str}");

        // 2. Track 2: general.getFileManagerConfig & general.testFileManager 返回完整结构并拦截无效自定义 exe
        let fm_cfg = root.dispatch_rpc(RpcRequest {
            method: "general.getFileManagerConfig".to_string(),
            trace_id: "g2-fmc".to_string(),
            payload: json!({}),
        });
        assert!(fm_cfg.ok);
        let fm_data = fm_cfg.data.unwrap();
        assert!(fm_data.get("detected").is_some());
        assert!(fm_data.get("effective").is_some());
        assert!(fm_data.get("systemDefaultPresetId").is_some());

        let fm_test = root.dispatch_rpc(RpcRequest {
            method: "general.testFileManager".to_string(),
            trace_id: "g2-fmt".to_string(),
            payload: json!({
                "mode": "custom",
                "customExePath": tmp.join("missing_fm.exe").display().to_string(),
            }),
        });
        assert!(fm_test.ok);
        let fmt_data = fm_test.data.unwrap();
        assert_eq!(fmt_data["success"], json!(false));
        assert_eq!(fmt_data["errorCode"], json!("CUSTOM_EXE_NOT_FOUND"));

        // 3. Track 5: general.getSettings 必须含 GPUI 数据目录展示字段
        let gen_set = root.dispatch_rpc(RpcRequest {
            method: "general.getSettings".to_string(),
            trace_id: "g2-gs".to_string(),
            payload: json!({}),
        });
        assert!(gen_set.ok);
        let gs_data = gen_set.data.unwrap();
        for key in [
            "dataDirectory",
            "defaultDataDirectory",
            "isPortableMode",
            "isPortable",
            "isCustomDataDir",
            "customDataDirFallbackActive",
            "configuredCustomDataDirectory",
        ] {
            assert!(gs_data.get(key).is_some(), "missing general.getSettings field: {key}");
        }

        // 4. Track 5: system.migrateDataDir 支持 mode="adopt"（低磁盘空间仍允许接管且 cleanup_source=false）与 mode="reset_default"
        let adopt_dir = tmp.join("existing_data");
        std::fs::create_dir_all(adopt_dir.join("config")).unwrap();
        std::fs::write(adopt_dir.join("config").join("config.json"), b"{}").unwrap();
        let adopt_res = root.dispatch_rpc(RpcRequest {
            method: "system.migrateDataDir".to_string(),
            trace_id: "g2-adopt".to_string(),
            payload: json!({
                "mode": "adopt",
                "targetPath": adopt_dir.display().to_string(),
                "simulatedTargetFreeBytesForTest": 1u64,
                "dryRunForTest": true,
            }),
        });
        assert!(adopt_res.ok, "adopt failed: {:?}", adopt_res.error);
        let adopt_data = adopt_res.data.unwrap();
        assert_eq!(adopt_data["mode"], json!("adopt"));
        let adopt_job_path = PathBuf::from(adopt_data["jobFilePath"].as_str().unwrap());
        let adopt_job_json: Value =
            serde_json::from_str(&std::fs::read_to_string(&adopt_job_path).unwrap()).unwrap();
        assert_eq!(adopt_job_json["mode"], json!("adopt"));
        assert_eq!(adopt_job_json["cleanupSource"], json!(false));
        let _ = std::fs::remove_file(&adopt_job_path);

        let reset_res = root.dispatch_rpc(RpcRequest {
            method: "system.migrateDataDir".to_string(),
            trace_id: "g2-reset".to_string(),
            payload: json!({
                "mode": "reset_default",
                "dryRunForTest": true,
            }),
        });
        assert!(reset_res.ok, "reset_default failed: {:?}", reset_res.error);
        let reset_data = reset_res.data.unwrap();
        assert_eq!(reset_data["mode"], json!("reset_default"));
        let reset_job_path = PathBuf::from(reset_data["jobFilePath"].as_str().unwrap());
        let _ = std::fs::remove_file(&reset_job_path);

        // 5. Track 5: quicklook.inspect 对不可达路径返回降级卡片而不是 Err(PATH_PROBE_FAILED)；extractArchive 空 entryPath 归一
        let missing_ql = root.dispatch_rpc(RpcRequest {
            method: "quicklook.inspect".to_string(),
            trace_id: "g2-ql-miss".to_string(),
            payload: json!({ "path": tmp.join("nonexistent_doc.md").display().to_string() }),
        });
        assert!(missing_ql.ok);
        assert_eq!(missing_ql.data.unwrap()["exists"], json!(false));

        let fake_zip = tmp.join("demo.zip");
        std::fs::write(&fake_zip, b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0").unwrap();
        let ext = root.dispatch_rpc(RpcRequest {
            method: "quicklook.extractArchive".to_string(),
            trace_id: "g2-ext".to_string(),
            payload: json!({
                "path": fake_zip.display().to_string(),
                "entryPath": "",
            }),
        });
        assert!(ext.ok);
        assert!(ext.data.unwrap().get("outputDir").is_some());

        // 6. Track 4: /recording 新字段 + overlay.delegateWorker(record-encode) 安全处理 + 动态语言切换
        let _ = root.config().set_value(
            "/recording",
            json!({
                "captureSystemAudio": false,
                "captureMicrophone": false,
                "systemAudioVolume": 150,
                "microphoneVolume": 60,
                "voiceEnhance": false,
            }),
        );
        root.coordinator().handle_resident_inbound(
            ResidentRole::OverlayHost,
            &t3k_ipc::HostEnvelope::event("recording", "startConfirm", json!({ "sessionId": "g2_s1" })),
        );
        let st = root.coordinator().audio_bridge().session_status();
        assert!(st.running);
        assert_eq!(st.session_id, "g2_s1");
        assert!(!st.capture_status.system_audio_active);
        assert!(!st.capture_status.microphone_active);
        root.coordinator().handle_resident_inbound(
            ResidentRole::OverlayHost,
            &t3k_ipc::HostEnvelope::event(
                "host",
                "overlay.delegateWorker",
                json!({ "workerMode": "record-encode", "action": "stop" }),
            ),
        );
        assert!(!root.coordinator().audio_bridge().session_status().running);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn studio_export_passes_pipe_and_cancel_event_and_collects_progress() {
        use std::sync::atomic::{AtomicU32, Ordering as AtomicOrdering};
        use crate::managed_registry::{
            ManagedProcessBackend, ManagedSpawnOutcome, ManagedSpawnRequest,
        };

        struct StudioPipeMock {
            next_pid: AtomicU32,
        }
        impl ManagedProcessBackend for StudioPipeMock {
            fn is_current_process_elevated(&self) -> bool { false }
            fn spawn(&self, req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
                let pid = self.next_pid.fetch_add(1, AtomicOrdering::Relaxed);
                let pipe_idx = req.args.iter().position(|a| a == "--pipe").expect("--pipe passed");
                let cancel_idx = req.args.iter().position(|a| a == "--cancel-event").expect("--cancel-event passed");
                assert!(req.args.iter().any(|a| a == "--job"));
                let pipe_name = req.args[pipe_idx + 1].clone();
                assert!(!req.args[cancel_idx + 1].is_empty());
                std::thread::spawn(move || {
                    if let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).open(&pipe_name) {
                        use std::io::Write;
                        let _ = t3k_capture_record::ExportProgressPacket::write_with_error(
                            &mut f, 0.5, t3k_capture_record::ExportProgressState::Running, "",
                        );
                        let _ = t3k_capture_record::ExportProgressPacket::write_with_error(
                            &mut f, 1.0, t3k_capture_record::ExportProgressState::DoneOk, "",
                        );
                        let _ = f.flush();
                    }
                });
                Ok(ManagedSpawnOutcome {
                    pid,
                    launched_demoted_medium_il: true,
                    bound_to_job_object: true,
                    foreground_granted: true,
                })
            }
            fn is_pid_alive(&self, _pid: u32) -> bool { false }
            fn terminate_pid(&self, _pid: u32) -> bool { true }
            fn allow_set_foreground(&self, _pid: u32) -> bool { true }
            fn wait_for_exit(&self, _pid: u32, _timeout_ms: u32) -> Result<Option<u32>, String> {
                std::thread::sleep(std::time::Duration::from_millis(80));
                Ok(Some(0))
            }
        }

        let dir = std::env::temp_dir().join(format!("t3k_studio_export_test_{}", std::process::id()));
        let bin_dir = dir.join("bin");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(bin_dir.join(EXE_WORKER), b"stub").unwrap();
        let out_mp4 = dir.join("out.mp4");
        std::fs::write(&out_mp4, vec![1u8; 2048]).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kStudioPipe_{}", std::process::id());
        ns.allow_scm_service = false;
        let reg = ManagedChildRegistry::with_backend(
            ns,
            bin_dir.clone(),
            dir.clone(),
            Arc::new(StudioPipeMock { next_pid: AtomicU32::new(9100) }),
        );
        let resp = dispatch_p4_worker_job_with_opts(
            &reg,
            &bin_dir,
            &dir,
            WorkerMode::StudioExport,
            json!({
                "rawInputPathUtf8": dir.join("raw.mp4").display().to_string(),
                "finalOutputPathUtf8": out_mp4.display().to_string(),
            }),
            5000,
        );
        assert_eq!(resp["success"], json!(true));
        assert_eq!(resp["exportState"], json!("done_ok"));
        assert_eq!(resp["progress01"], json!(1.0));
        assert_eq!(resp["fileBytes"], json!(2048));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn studio_export_drains_buffered_packets_after_fast_worker_exit_and_cancel_event_is_openable() {
        use std::sync::atomic::AtomicU32;
        use t3k_isolation::RuntimeNamespace;
        use crate::managed_registry::{ManagedChildRegistry, ManagedProcessBackend, ManagedSpawnOutcome, ManagedSpawnRequest};

        // 1. 验证 Medium-IL SDDL 取消事件可创建、被 OpenEventW 打开，且 cancel_active_studio_exports 可触发它
        let sid = t3k_isolation::query_current_process_user_sid().unwrap_or_default();
        let sddl = if sid.is_empty() {
            String::new()
        } else {
            t3k_isolation::build_current_user_pipe_sddl(&sid, true)
        };
        let ev_name = format!(r"Local\t3k_studio_cancel_unit_{}", std::process::id());
        let raw_ev = create_studio_cancel_event(&ev_name, &sddl).expect("create cancel event with SDDL");
        register_studio_cancel_event(raw_ev);

        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn OpenEventW(dwDesiredAccess: u32, bInheritHandle: i32, lpName: *const u16) -> isize;
            fn WaitForSingleObject(hHandle: isize, dwMilliseconds: u32) -> u32;
        }
        let ev_w: Vec<u16> = OsStr::new(&ev_name).encode_wide().chain(std::iter::once(0)).collect();
        let opened = unsafe { OpenEventW(0x0010_0002, 0, ev_w.as_ptr()) }; // SYNCHRONIZE | EVENT_MODIFY_STATE
        assert_ne!(opened, 0, "OpenEventW must succeed with Medium-IL user SDDL");
        assert_eq!(unsafe { WaitForSingleObject(opened, 0) }, 0x0000_0102); // WAIT_TIMEOUT
        assert!(cancel_active_studio_exports() >= 1);
        assert_eq!(unsafe { WaitForSingleObject(opened, 0) }, 0); // WAIT_OBJECT_0
        unregister_studio_cancel_event(raw_ev);
        unsafe {
            let _ = windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(opened as *mut c_void));
            let _ = windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(raw_ev as *mut c_void));
        }

        // 2. 验证 Worker 写完 ExportProgressPacket 后立即零延迟退出，reader_handle 仍能完整读取不丢包
        struct FastExitStudioMock { next_pid: AtomicU32 }
        impl ManagedProcessBackend for FastExitStudioMock {
            fn is_current_process_elevated(&self) -> bool { false }
            fn spawn(&self, req: &ManagedSpawnRequest) -> Result<ManagedSpawnOutcome, String> {
                let pid = self.next_pid.fetch_add(1, Ordering::Relaxed);
                let pipe = req.args.windows(2).find(|w| w[0] == "--pipe").map(|w| w[1].clone()).unwrap();
                let mut f = std::fs::OpenOptions::new().read(true).write(true).open(&pipe).unwrap();
                use std::io::Write;
                let _ = t3k_capture_record::ExportProgressPacket::write_with_error(
                    &mut f,
                    1.0,
                    t3k_capture_record::ExportProgressState::DoneOk,
                    "",
                );
                let _ = f.flush();
                drop(f);
                Ok(ManagedSpawnOutcome {
                    pid,
                    launched_demoted_medium_il: true,
                    bound_to_job_object: true,
                    foreground_granted: true,
                })
            }
            fn is_pid_alive(&self, _pid: u32) -> bool { false }
            fn terminate_pid(&self, _pid: u32) -> bool { true }
            fn allow_set_foreground(&self, _pid: u32) -> bool { true }
            fn wait_for_exit(&self, _pid: u32, _timeout_ms: u32) -> Result<Option<u32>, String> {
                Ok(Some(0)) // 零延迟立即返回退出，模拟极快结束竞态
            }
        }

        let dir = std::env::temp_dir().join(format!("t3k_studio_fast_exit_{}", std::process::id()));
        let bin_dir = dir.join("bin");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&bin_dir).unwrap();
        std::fs::write(bin_dir.join(EXE_WORKER), b"stub").unwrap();
        let out_mp4 = dir.join("out_fast.mp4");
        std::fs::write(&out_mp4, vec![2u8; 4096]).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kStudioFast_{}", std::process::id());
        ns.allow_scm_service = false;
        let reg = ManagedChildRegistry::with_backend(
            ns,
            bin_dir.clone(),
            dir.clone(),
            Arc::new(FastExitStudioMock { next_pid: AtomicU32::new(9200) }),
        );
        let resp = dispatch_p4_worker_job_with_opts(
            &reg,
            &bin_dir,
            &dir,
            WorkerMode::StudioExport,
            json!({
                "rawInputPathUtf8": dir.join("raw.mp4").display().to_string(),
                "finalOutputPathUtf8": out_mp4.display().to_string(),
            }),
            5000,
        );
        assert_eq!(resp["success"], json!(true));
        assert_eq!(resp["exportState"], json!("done_ok"));
        assert_eq!(resp["progress01"], json!(1.0));
        assert_eq!(resp["fileBytes"], json!(4096));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn async_rpc_whitelist_covers_all_core_search_quicklook_and_clipboard_methods() {
        for required in [
            "search.query",
            "search.openViewport",
            "search.fetchViewportPage",
            "search.closeViewport",
            "search.cancel",
            "search.queryLocalInstant",
            "search.getIndexGeneration",
            "search.getDbStats",
            "search.getSettings",
            "search.updateSettings",
            "search.getServiceStatus",
            "search.warmup",
            "search.rebuildIndex",
            "search.sync",
            "search.batchGetIcons",
            "search.batchGetProperties",
            "quicklook.inspect",
            "quicklook.preview",
            "clipboard.queryItems",
            "clipboard.queryTrash",
        ] {
            assert!(
                ASYNC_RPC_METHODS.contains(&required),
                "ASYNC_RPC_METHODS must include '{required}' to prevent P1 pipe reader head-of-line blocking"
            );
        }
    }

    #[test]
    fn l3_draft_atomic_consumption_blocks_replay_and_parameter_tampering() {
        let root = make_full_test_root("L3Atomic");

        // 1. 提案并绑定 workflowId="preset.clean_copy" 与规范参数 (input + context)
        let prop1 = root.dispatch_rpc(RpcRequest {
            method: "workflow.proposeDraft".to_string(),
            trace_id: "l3-p1".to_string(),
            payload: json!({
                "summary": "clean text",
                "workflowId": "preset.clean_copy",
                "input": "hello   world",
                "context": { "activeApp": "notepad.exe" },
                "actions": [{ "kind": "workflow", "target": "preset.clean_copy" }],
            }),
        });
        assert!(prop1.ok, "proposeDraft failed: {:?}", prop1.error);
        let d1 = prop1.data.unwrap()["draftId"].as_str().unwrap().to_string();

        // 越过 500ms 冷静期后人类批准（不传 workflowId，仅核准入队）
        std::thread::sleep(std::time::Duration::from_millis(550));
        let app1 = root.dispatch_rpc(RpcRequest {
            method: "workflow.approveDraft".to_string(),
            trace_id: "l3-a1".to_string(),
            payload: json!({ "draftId": d1 }),
        });
        assert!(app1.ok, "approveDraft failed: {:?}", app1.error);
        let app1_data = app1.data.unwrap();
        assert!(app1_data.get("executionOk").is_none());

        // 1a. 参数篡改 (input 被改) 必须被 l3_verifier 拒绝 E_APPROVAL_REQUIRED
        let tampered_input = root.dispatch_rpc(RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "l3-t1".to_string(),
            payload: json!({
                "id": "preset.clean_copy",
                "input": "TAMPERED",
                "context": { "activeApp": "notepad.exe" },
                "approvedDraftId": d1,
                "externalChannel": true,
            }),
        });
        assert!(!tampered_input.ok);
        assert_eq!(tampered_input.error.unwrap().code, "E_APPROVAL_REQUIRED");

        // 1b. 跨工作流篡改 (id 被改) 必须被拒绝
        let tampered_wf = root.dispatch_rpc(RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "l3-t2".to_string(),
            payload: json!({
                "id": "preset.send_to_todo",
                "input": "hello   world",
                "context": { "activeApp": "notepad.exe" },
                "approvedDraftId": d1,
                "externalChannel": true,
            }),
        });
        assert!(!tampered_wf.ok);
        assert_eq!(tampered_wf.error.unwrap().code, "E_APPROVAL_REQUIRED");

        // 1c. 原始匹配参数首次执行放行成功，并原子置为 Executed
        let exec_ok = root.dispatch_rpc(RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "l3-e1".to_string(),
            payload: json!({
                "id": "preset.clean_copy",
                "input": "hello   world",
                "context": { "activeApp": "notepad.exe" },
                "approvedDraftId": d1,
                "externalChannel": true,
            }),
        });
        assert!(exec_ok.ok, "expected first approved execution to pass: {:?}", exec_ok.error);

        let st_after = root.dispatch_rpc(RpcRequest {
            method: "workflow.approvalStatus".to_string(),
            trace_id: "l3-st1".to_string(),
            payload: json!({ "draftId": d1 }),
        });
        assert_eq!(st_after.data.unwrap()["status"], json!("executed"));

        // 1d. 120s 内二次重放同 draftId 必须被拒 E_APPROVAL_REQUIRED
        let replay = root.dispatch_rpc(RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "l3-r1".to_string(),
            payload: json!({
                "id": "preset.clean_copy",
                "input": "hello   world",
                "context": { "activeApp": "notepad.exe" },
                "approvedDraftId": d1,
                "externalChannel": true,
            }),
        });
        assert!(!replay.ok);
        assert_eq!(replay.error.unwrap().code, "E_APPROVAL_REQUIRED");

        // 2. approveDraft 传非空 workflowId 时自动带 requireApproval=true 执行并消费草案，防止事后重放
        let prop2 = root.dispatch_rpc(RpcRequest {
            method: "workflow.proposeDraft".to_string(),
            trace_id: "l3-p2".to_string(),
            payload: json!({
                "summary": "auto exec on approve",
                "actions": [{ "kind": "workflow", "target": "preset.clean_copy" }],
            }),
        });
        assert!(prop2.ok);
        let d2 = prop2.data.unwrap()["draftId"].as_str().unwrap().to_string();
        std::thread::sleep(std::time::Duration::from_millis(550));
        let app2 = root.dispatch_rpc(RpcRequest {
            method: "workflow.approveDraft".to_string(),
            trace_id: "l3-a2".to_string(),
            payload: json!({ "draftId": d2, "workflowId": "preset.clean_copy" }),
        });
        assert!(app2.ok);
        assert_eq!(app2.data.unwrap()["executionOk"], json!(true));

        let replay2 = root.dispatch_rpc(RpcRequest {
            method: "workflow.execute".to_string(),
            trace_id: "l3-r2".to_string(),
            payload: json!({
                "id": "preset.clean_copy",
                "approvedDraftId": d2,
                "externalChannel": true,
            }),
        });
        assert!(!replay2.ok);
        assert_eq!(replay2.error.unwrap().code, "E_APPROVAL_REQUIRED");
    }

    #[test]
    fn p0_g3_shell_dialog_adapter_normalizes_inputs_mirrors_aliases_and_reserves_lua_execute() {
        for (alias, dir) in [
            ("initialPath", r"C:\init\a"),
            ("initialDir", r"C:\init\b"),
            ("dir", r"C:\init\c"),
            ("directory", r"C:\init\d"),
        ] {
            let mut job = json!({ "mode": "pick_folder", alias: dir });
            normalize_shell_dialog_job_and_result(Some(&mut job), None);
            assert_eq!(job["initialDirectory"], json!(dir));
        }

        // 1. 成功选中多文件：保留规范字段并镜像 path / paths / canceled / exePath
        let mut ok_res = json!({
            "ok": true,
            "accepted": true,
            "cancelled": false,
            "selectedPath": r"C:\tools\app.exe",
            "selectedPaths": [r"C:\tools\app.exe", r"C:\tools\helper.dll"],
        });
        normalize_shell_dialog_job_and_result(None, Some(&mut ok_res));
        assert_eq!(ok_res["success"], json!(true));
        assert_eq!(ok_res["ok"], json!(true));
        assert_eq!(ok_res["accepted"], json!(true));
        assert_eq!(ok_res["cancelled"], json!(false));
        assert_eq!(ok_res["canceled"], json!(false));
        assert_eq!(ok_res["selectedPath"], json!(r"C:\tools\app.exe"));
        assert_eq!(ok_res["path"], json!(r"C:\tools\app.exe"));
        assert_eq!(ok_res["exePath"], json!(r"C:\tools\app.exe"));
        assert_eq!(
            ok_res["paths"],
            json!([r"C:\tools\app.exe", r"C:\tools\helper.dll"])
        );

        // 2. 用户取消（exitCode=0 但 ok=false, cancelled=true）：success 必须为 false，且空路径不写 exePath
        let mut cancel_res = json!({
            "exitCode": 0,
            "ok": false,
            "accepted": false,
            "cancelled": true,
            "selectedPath": "",
            "selectedPaths": [],
        });
        normalize_shell_dialog_job_and_result(None, Some(&mut cancel_res));
        assert_eq!(cancel_res["success"], json!(false));
        assert_eq!(cancel_res["cancelled"], json!(true));
        assert_eq!(cancel_res["canceled"], json!(true));
        assert_eq!(cancel_res["path"], json!(""));
        assert_eq!(cancel_res["paths"], json!([]));
        assert!(cancel_res.get("exePath").is_none());

        // 3. lua.execute 生产路由默认由 P1RuntimeCoordinator::bootstrap/wire_hot_corner_interceptor 装配，
        //    未装配时安全拒绝 (LUA_RUNTIME_UNAVAILABLE)，注入自定义钩子后可直接调用
        let root = make_full_test_root("LuaHook");
        let default_wired = root.dispatch_rpc(RpcRequest {
            method: "lua.execute".to_string(),
            trace_id: "lua-0".to_string(),
            payload: json!({ "script": "return 1 + 1" }),
        });
        if cfg!(feature = "lua-runtime") {
            assert!(default_wired.ok, "HostCompositionRoot 默认应装配 lua.execute");
            assert_eq!(default_wired.data.unwrap()["success"], json!(true));
        } else {
            assert!(!default_wired.ok);
            assert_eq!(default_wired.error.unwrap().code, "LUA_RUNTIME_UNAVAILABLE");
        }

        root.coordinator().clear_lua_execute_handler_for_test();
        let unattached = root.dispatch_rpc(RpcRequest {
            method: "lua.execute".to_string(),
            trace_id: "lua-1".to_string(),
            payload: json!({ "script": "return 1 + 1" }),
        });
        assert!(!unattached.ok);
        assert_eq!(unattached.error.unwrap().code, "LUA_RUNTIME_UNAVAILABLE");

        root.coordinator()
            .set_lua_execute_handler(Arc::new(|payload| {
                let code = payload.get("script").and_then(Value::as_str).unwrap_or("");
                Ok(json!({ "success": true, "echo": code }))
            }));
        let attached = root.dispatch_rpc(RpcRequest {
            method: "lua.execute".to_string(),
            trace_id: "lua-2".to_string(),
            payload: json!({ "script": "print('ok')" }),
        });
        assert!(attached.ok);
        assert_eq!(attached.data.unwrap()["echo"], json!("print('ok')"));
    }
}
