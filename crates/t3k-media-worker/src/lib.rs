//! `t3k-media-worker` — Tools3000 P4 独立高危隔离工作进程 (`Tools3000_Worker.exe`)。
//!
//! 职责边界：
//! - 承载 10 大高危隔离工作模式：
//!   1. `record-encode`：录屏音视频硬编/软编 (`T3RE v1` + SHM)；
//!   2. `studio-export`：演播室多格式导出；
//!   3. `media-probe`：媒体元数据探测；
//!   4. `ocr`：`T3OR v4` + 动态 ORT / WinRT / rxing；
//!   5. `inpaint`：图像智能消除 (`--job` JSON 调度 FMM Telea / AI 精修)；
//!   6. `shell-dialog`：隔离执行 Win32 `IFileOpenDialog` / `IFileSaveDialog`；
//!   7. `shell-menu`：隔离执行 `IContextMenu` 与文件属性页；
//!   8. `office-pdf`：隔离 QuickLook Office/PDF 文档元信息探测与页面渲染；
//!   9. `ole-drag`：独立 STA COM 线程执行 `OleInitialize` + `IDataObject` + `IDropSource` + `DoDragDrop`；
//!   10. `rich-preview`：隔离 QuickLook CAD/设计/3D/压缩包/字体/LNK 探测与解压；
//! - 强制启用 `t3k-isolation` SessionID+UserSID 隔离管道与 Fail-Closed SDDL、Win32 Job Object
//!   (`KILL_ON_JOB_CLOSE | DIE_ON_UNHANDLED_EXCEPTION`) 与 `ParentProcessWatchdog` 毫秒级自净退场；
//! - 严守零 OpenCV、零静态链接 FFmpeg/ONNX 红线。

pub mod cli;
pub mod handler;
pub mod modes;
pub mod watchdog;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use t3k_isolation::{RuntimeNamespace, probe_current_session_identity, sanitize_namespace_prefix};

pub use cli::{CliParseError, WorkerCliArgs, WorkerMode};
pub use handler::{
    RichPreviewWorkerHandler, WorkerContext, WorkerDispatcher, WorkerError, WorkerHandler,
};
pub use modes::{
    DualTrackRecordEncoderFactory, EncodedSessionSummary, InpaintJobContract,
    InpaintWorkerHandler, InpaintWorkerSlot, MediaProbeHandler, OcrJobContract, OcrWorkerHandler,
    OcrWorkerSlot, OfficePdfAction, OfficePdfHandler, OfficePdfRequest, OfficePdfResult,
    OleDragHandler, OleDragPayloadKind, OleDragRequest, OleDragResult, RecordEncodeHandler,
    RecordEncodeHostClient, RecordEncoderBackend, RecordEncoderFactory, RecordInitOutcome,
    RecordInitParams, RichPreviewAction, RichPreviewHandler, RichPreviewRequest,
    RichPreviewResponse, ShellDialogFilter, ShellDialogHandler, ShellDialogMode,
    ShellDialogRequest, ShellDialogResult, ShellMenuAction, ShellMenuHandler, ShellMenuRequest,
    ShellMenuResult, StudioExportHandler, StudioExportHostReceiver, StudioExportRunOutcome,
    probe_media_file_metadata,
};
pub use watchdog::{
    IsolatedPipeStream, IsolatedWorkerEndpoints, NamedCancelEvent, ParentProcessWatchdog,
    SharedFrameRegion, WATCHDOG_GRACE_MS, WORKER_PIPE_BUFFER_BYTES, WatchdogExitPolicy,
    WorkerJobObject, next_unique_worker_suffix,
};

/// 构造装配齐备全部 10 大真实工作模式的默认 `WorkerDispatcher`。
pub fn build_default_dispatcher() -> WorkerDispatcher {
    let mut dispatcher = WorkerDispatcher::new();
    dispatcher
        .register(RecordEncodeHandler::default())
        .register(StudioExportHandler::new())
        .register(MediaProbeHandler)
        .register(OcrWorkerHandler)
        .register(InpaintWorkerHandler)
        .register(ShellDialogHandler)
        .register(ShellMenuHandler)
        .register(OfficePdfHandler)
        .register(OleDragHandler)
        .register(RichPreviewWorkerHandler);
    dispatcher
}

/// 基于命令行参数构造标准 `WorkerContext`（优先应用 `--namespace` 覆盖）。
pub fn build_worker_context(args: WorkerCliArgs) -> WorkerContext {
    let mut namespace = RuntimeNamespace::from_env();
    if let Some(ns_arg) = args.namespace.as_deref()
        && let Some(clean) = sanitize_namespace_prefix(ns_arg)
    {
        if clean != t3k_isolation::constants::PROD_NAMESPACE_PREFIX {
            namespace.allow_scm_service = false;
        }
        namespace.prefix = clean;
    }
    let session_identity = probe_current_session_identity().ok();
    WorkerContext {
        args,
        cancel_flag: Arc::new(AtomicBool::new(false)),
        namespace,
        session_identity,
    }
}
