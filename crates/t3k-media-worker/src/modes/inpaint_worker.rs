//! `--worker=inpaint` 真实隔离图像智能消除处理器（方案 A+ 域 4）。
//!
//! 职责边界：
//! - 消费 `InpaintJobContract` JSON 作业文件（`--job=<path>`）；
//! - 纯 Rust 解码源 PNG 与遮罩 PNG，执行 `t3k-capture-markup::inpaint_region_auto`
//!   （2D 最小二乘渐变平面拟合 / FMM Telea 金字塔算法，100% 零 OpenCV）；
//! - 经 `t3k-system::fs_atomic::atomic_write_bytes` 原子写盘，绝不产出半残文件。

use std::path::Path;

use t3k_capture_markup::{
    decode_png_bytes_to_bgra, encode_image_png_bytes, inpaint_region_auto,
};
use t3k_graphics::{ImageBuf, PixelFormat};
use t3k_logging::t3k_info;
use t3k_system::fs_atomic::atomic_write_bytes;

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
use crate::modes::extension_slots::InpaintJobContract;

const DEFAULT_INPAINT_STRENGTH: i32 = 8;

/// 真实 `--worker=inpaint` 隔离图像消除处理器。
#[derive(Debug, Default)]
pub struct InpaintWorkerHandler;

impl InpaintWorkerHandler {
    fn bgra_mask_to_gray8(mask_bgra: &ImageBuf) -> Result<ImageBuf, WorkerError> {
        let w = mask_bgra.width();
        let h = mask_bgra.height();
        let mut out = ImageBuf::new_zeroed(w, h, PixelFormat::Gray8).ok_or_else(|| {
            WorkerError::ExecutionFailed("failed to allocate Gray8 inpaint mask".to_string())
        })?;

        for y in 0..h {
            let src = mask_bgra.row(y);
            let dst = out.row_mut(y);
            for (x, pixel) in dst.iter_mut().enumerate().take(w as usize) {
                let o = x * 4;
                let max_rgb = src[o].max(src[o + 1]).max(src[o + 2]);
                *pixel = if max_rgb >= 128 { 255 } else { 0 };
            }
        }
        Ok(out)
    }

    pub fn execute_contract(contract: &InpaintJobContract) -> Result<(), WorkerError> {
        let input_bytes = std::fs::read(&contract.input_image_path)
            .map_err(|e| WorkerError::Io(format!("read inpaint input image: {e}")))?;
        let mask_bytes = std::fs::read(&contract.mask_image_path)
            .map_err(|e| WorkerError::Io(format!("read inpaint mask image: {e}")))?;

        let input_bgra = decode_png_bytes_to_bgra(&input_bytes)
            .map_err(|e| WorkerError::InvalidJob(format!("failed to decode inpaint input PNG: {e}")))?;
        let mask_bgra = decode_png_bytes_to_bgra(&mask_bytes)
            .map_err(|e| WorkerError::InvalidJob(format!("failed to decode inpaint mask PNG: {e}")))?;

        if input_bgra.width() != mask_bgra.width() || input_bgra.height() != mask_bgra.height() {
            return Err(WorkerError::InvalidJob(format!(
                "inpaint input ({}x{}) and mask ({}x{}) dimensions mismatch",
                input_bgra.width(),
                input_bgra.height(),
                mask_bgra.width(),
                mask_bgra.height()
            )));
        }

        let mask_gray8 = Self::bgra_mask_to_gray8(&mask_bgra)?;
        let strength = contract.strength.unwrap_or(DEFAULT_INPAINT_STRENGTH).clamp(1, 32);
        let (repaired, tier, _) =
            inpaint_region_auto(&input_bgra, &mask_gray8, strength, false)
                .ok_or_else(|| {
                    WorkerError::ExecutionFailed(
                        "inpaint_region_auto returned empty result".to_string(),
                    )
                })?;

        let out_png = encode_image_png_bytes(&repaired, png::Compression::Fast)
            .map_err(|e| WorkerError::ExecutionFailed(format!("failed to encode repaired PNG: {e}")))?;
        atomic_write_bytes(Path::new(&contract.output_image_path), &out_png, true)
            .map_err(|e| WorkerError::Io(format!("atomic write repaired PNG: {e}")))?;

        t3k_info!(
            "InpaintWorkerHandler 修复完成: {}x{} tier={:?} trace={}",
            repaired.width(),
            repaired.height(),
            tier,
            contract.trace_id
        );
        Ok(())
    }
}

impl WorkerHandler for InpaintWorkerHandler {
    fn mode(&self) -> WorkerMode {
        WorkerMode::Inpaint
    }

    fn name(&self) -> &'static str {
        "t3k_inpaint_worker"
    }

    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }
        let Some(job_path) = ctx.args.job_file.as_deref() else {
            return Err(WorkerError::MissingRequiredArg("--job"));
        };
        let raw = std::fs::read_to_string(job_path)
            .map_err(|e| WorkerError::InvalidJob(format!("read inpaint job json: {e}")))?;
        let contract: InpaintJobContract = serde_json::from_str(&raw)
            .map_err(|e| WorkerError::InvalidJob(format!("parse InpaintJobContract: {e}")))?;
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }
        Self::execute_contract(&contract)?;
        Ok(0)
    }
}
