//! 为后续 `t3k-ocr` (`--worker=ocr`) 与 `t3k-capture-markup` (`--worker=inpaint`) 预留的
//! 干净强类型 `WorkerHandler` 扩展槽与标准化作业契约。
//!
//! 严守零反向依赖原则：本 crate 不依赖 ONNX Runtime、OpenCV 或任何未合入的上层 AI crate；
//! 后续模块只需实现 `WorkerHandler` 并注册进 `WorkerDispatcher` 即可无缝接管对应模式。

use serde::{Deserialize, Serialize};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};

/// `--worker=ocr` 标准化作业契约（供后续 `t3k-ocr` 复用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrJobContract {
    pub pipe_name: String,
    pub compute_backend: String,
    pub idle_seconds: u32,
    pub trace_id: String,
}

/// `--worker=inpaint` 标准化作业契约（供 `t3k-capture-markup` 复用）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InpaintJobContract {
    pub input_image_path: String,
    pub mask_image_path: String,
    pub output_image_path: String,
    #[serde(default)]
    pub strength: Option<i32>,
    pub trace_id: String,
}

/// 预留 `--worker=ocr` 强类型扩展槽默认实现（未注入真实 `t3k-ocr` 处理器时清晰报告 `HandlerNotInstalled`）。
#[derive(Debug, Default)]
pub struct OcrWorkerSlot;

impl WorkerHandler for OcrWorkerSlot {
    fn mode(&self) -> WorkerMode {
        WorkerMode::Ocr
    }

    fn name(&self) -> &'static str {
        "ocr_extension_slot"
    }

    fn run(&self, _ctx: &WorkerContext) -> Result<i32, WorkerError> {
        Err(WorkerError::HandlerNotInstalled(WorkerMode::Ocr))
    }
}

/// 预留 `--worker=inpaint` 强类型扩展槽默认实现（未注入真实 `t3k-capture-markup` 处理器时清晰报告 `HandlerNotInstalled`）。
#[derive(Debug, Default)]
pub struct InpaintWorkerSlot;

impl WorkerHandler for InpaintWorkerSlot {
    fn mode(&self) -> WorkerMode {
        WorkerMode::Inpaint
    }

    fn name(&self) -> &'static str {
        "inpaint_extension_slot"
    }

    fn run(&self, _ctx: &WorkerContext) -> Result<i32, WorkerError> {
        Err(WorkerError::HandlerNotInstalled(WorkerMode::Inpaint))
    }
}
