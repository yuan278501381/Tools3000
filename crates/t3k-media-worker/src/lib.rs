//! `t3k-media-worker` — Tools3000 方案 A+ 域 4 独立高危隔离进程 (`Tools3000_MediaWorker.exe`)。
//!
//! 职责边界：
//! - 承载高危 GPU 媒体编码 (`--worker=record-encode`)、演播室多格式导出 (`--worker=studio-export`)、
//!   媒体元数据探测 (`--worker=media-probe`)，以及后续 `t3k-ocr` (`--worker=ocr`) 与
//!   `t3k-capture-markup` (`--worker=inpaint`) 强类型扩展槽；
//! - 强制启用 `t3k-isolation` SessionID+UserSID 隔离管道与 Fail-Closed SDDL、Win32 Job Object
//!   (`KILL_ON_JOB_CLOSE | DIE_ON_UNHANDLED_EXCEPTION`) 与 `ParentProcessWatchdog` 毫秒级自净退场；
//! - 严守零 OpenCV、零静态链接 FFmpeg/ONNX 红线。

pub mod cli;
pub mod handler;
pub mod modes;
pub mod watchdog;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use t3k_isolation::{RuntimeNamespace, probe_current_session_identity};

pub use cli::{CliParseError, WorkerCliArgs, WorkerMode};
pub use handler::{WorkerContext, WorkerDispatcher, WorkerError, WorkerHandler};
pub use modes::{
    DualTrackRecordEncoderFactory, EncodedSessionSummary, InpaintJobContract,
    InpaintWorkerHandler, InpaintWorkerSlot, MediaProbeHandler, OcrJobContract, OcrWorkerHandler,
    OcrWorkerSlot, RecordEncodeHandler, RecordEncodeHostClient, RecordEncoderBackend,
    RecordEncoderFactory, RecordInitOutcome, RecordInitParams, StudioExportHandler,
    StudioExportHostReceiver, StudioExportRunOutcome, probe_media_file_metadata,
};
pub use watchdog::{
    IsolatedPipeStream, IsolatedWorkerEndpoints, NamedCancelEvent, ParentProcessWatchdog,
    SharedFrameRegion, WATCHDOG_GRACE_MS, WORKER_PIPE_BUFFER_BYTES, WatchdogExitPolicy,
    WorkerJobObject, next_unique_worker_suffix,
};

/// 构造装配齐备全部 5 大真实工作模式的默认 `WorkerDispatcher`。
pub fn build_default_dispatcher() -> WorkerDispatcher {
    let mut dispatcher = WorkerDispatcher::new();
    dispatcher
        .register(RecordEncodeHandler::default())
        .register(StudioExportHandler::new())
        .register(MediaProbeHandler)
        .register(OcrWorkerHandler)
        .register(InpaintWorkerHandler);
    dispatcher
}

/// 基于命令行参数构造标准 `WorkerContext`。
pub fn build_worker_context(args: WorkerCliArgs) -> WorkerContext {
    let namespace = RuntimeNamespace::from_env();
    let session_identity = probe_current_session_identity().ok();
    WorkerContext {
        args,
        cancel_flag: Arc::new(AtomicBool::new(false)),
        namespace,
        session_identity,
    }
}
