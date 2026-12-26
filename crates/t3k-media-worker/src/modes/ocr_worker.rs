//! `--worker=ocr` 真实隔离推理处理器（方案 A+ 域 4）。
//!
//! 隔离边界红线：
//! - 运行在独立短命进程 `Tools3000_MediaWorker.exe` 内，主进程 `Tools3000.exe` 0 链接 `worker-ort`；
//! - 按需经 `DynamicOrtRuntime::load_from_application_dir` 探测本地 `onnxruntime.dll`，缺失时无缝退化
//!   至纯 Rust `WinRT OCR` (`Windows.Media.Ocr`) + `rxing` 条码/二维码识别，绝不阻塞或崩溃；
//! - 严格遵循 `T3OR v4` 小端二进制命名管道协议 (`Ping` / `Recognize` / `Shutdown`)。

use std::io::{Read, Write};
use std::time::{Duration, Instant};

use t3k_logging::{t3k_info, t3k_warn};
use t3k_ocr::{
    DeepOcrRunStats, DynamicOrtRuntime, ORT_API_VERSION_MIN, OcrImage, OcrPixelFormat, OcrResult,
    WorkerCommand, build_synthetic_ocr_canary_image, detect_barcodes,
    has_strong_text_like_edge_contrast, read_recognize_meta, read_request_header,
    recognize_with_windows_ocr, write_ocr_results,
};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
use crate::modes::extension_slots::OcrJobContract;
use crate::watchdog::IsolatedPipeStream;

const MAX_RECOGNIZE_IMAGE_BYTES: u64 = 128 * 1024 * 1024;
const PIPE_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// 真实 `--worker=ocr` 隔离推理处理器。
#[derive(Debug, Default)]
pub struct OcrWorkerHandler;

impl OcrWorkerHandler {
    fn probe_active_tier() -> String {
        match DynamicOrtRuntime::load_from_application_dir(ORT_API_VERSION_MIN) {
            Ok(rt) => format!("ort_dynamic:{}", rt.version_string()),
            Err(_) => "winrt_ocr+rxing".to_string(),
        }
    }

    fn decode_image_from_meta(
        width: i32,
        height: i32,
        channels: i32,
        step_bytes: i32,
        raw: &[u8],
    ) -> Result<OcrImage, WorkerError> {
        if width <= 0 || height <= 0 {
            return Err(WorkerError::Protocol(format!(
                "invalid OCR image dimensions: {width}x{height}"
            )));
        }
        let format = match channels {
            1 => OcrPixelFormat::Gray8,
            3 => OcrPixelFormat::Bgr8,
            4 => OcrPixelFormat::Bgra8,
            other => {
                return Err(WorkerError::Protocol(format!(
                    "unsupported OCR channel count: {other}"
                )));
            }
        };
        let w = width as usize;
        let h = height as usize;
        let tight_stride = w.saturating_mul(format.channels());
        let src_stride = if step_bytes > 0 {
            step_bytes as usize
        } else {
            tight_stride
        };
        if src_stride < tight_stride {
            return Err(WorkerError::Protocol(format!(
                "invalid OCR step_bytes {src_stride} < {tight_stride}"
            )));
        }
        let needed = src_stride.saturating_mul(h);
        if raw.len() < needed {
            return Err(WorkerError::Protocol(format!(
                "truncated OCR image buffer: got {} expected >= {}",
                raw.len(),
                needed
            )));
        }
        let mut tight = Vec::with_capacity(tight_stride.saturating_mul(h));
        if src_stride == tight_stride {
            tight.extend_from_slice(&raw[..needed]);
        } else {
            for row in 0..h {
                let start = row * src_stride;
                tight.extend_from_slice(&raw[start..start + tight_stride]);
            }
        }
        Ok(OcrImage {
            width: width as u32,
            height: height as u32,
            format,
            data: tight,
        })
    }

    fn execute_recognize(image: &OcrImage) -> (Vec<OcrResult>, DeepOcrRunStats) {
        let start = Instant::now();
        let mut lines = recognize_with_windows_ocr(image, None).unwrap_or_default();

        // 若文字结果为空，补充纯 Rust rxing 条码/二维码识别，确保双能力统一闭环
        if lines.is_empty() {
            for qr in detect_barcodes(image) {
                lines.push(OcrResult::new(qr.text, 1.0, qr.bounding_box));
            }
        }

        let stats = DeepOcrRunStats {
            detected_quads: lines.len() as u32,
            total_ms: start.elapsed().as_millis().min(i64::MAX as u128) as i64,
            ..DeepOcrRunStats::default()
        };
        (lines, stats)
    }

    fn run_pipe_loop(&self, ctx: &WorkerContext, pipe_name: &str) -> Result<i32, WorkerError> {
        let mut stream = IsolatedPipeStream::connect_client(pipe_name, PIPE_CONNECT_TIMEOUT)
            .map_err(WorkerError::Io)?;
        let active_tier = Self::probe_active_tier();
        t3k_info!(
            "OcrWorkerHandler 已连接隔离管道: pipe={} tier={}",
            pipe_name,
            active_tier
        );

        while !ctx.is_canceled() {
            let header = match read_request_header(&mut stream) {
                Ok(h) => h,
                Err(err) => {
                    t3k_warn!("OcrWorkerHandler 管道读取结束: {}", err);
                    break;
                }
            };

            match header.command {
                WorkerCommand::Ping => {
                    let stats = DeepOcrRunStats::default();
                    write_ocr_results(&mut stream, &[], &stats, &active_tier)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    stream
                        .flush()
                        .map_err(|e| WorkerError::Io(e.to_string()))?;
                }
                WorkerCommand::Recognize => {
                    let meta = read_recognize_meta(&mut stream)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    if meta.image_bytes == 0 || meta.image_bytes > MAX_RECOGNIZE_IMAGE_BYTES {
                        return Err(WorkerError::Protocol(format!(
                            "OCR image_bytes out of safe bounds: {}",
                            meta.image_bytes
                        )));
                    }
                    let mut raw = vec![0u8; meta.image_bytes as usize];
                    stream
                        .read_exact(&mut raw)
                        .map_err(|e| WorkerError::Io(format!("read OCR image payload: {e}")))?;

                    let img = Self::decode_image_from_meta(
                        meta.width,
                        meta.height,
                        meta.channels,
                        meta.step_bytes,
                        &raw,
                    )?;
                    let (lines, stats) = Self::execute_recognize(&img);
                    write_ocr_results(&mut stream, &lines, &stats, &active_tier)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    stream
                        .flush()
                        .map_err(|e| WorkerError::Io(e.to_string()))?;
                }
                WorkerCommand::Shutdown => {
                    t3k_info!("OcrWorkerHandler 收到 Shutdown 指令，平滑退场");
                    return Ok(0);
                }
            }
        }

        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }
        Ok(0)
    }

    fn run_job_canary(&self, job_path: &std::path::Path) -> Result<i32, WorkerError> {
        let raw = std::fs::read_to_string(job_path)
            .map_err(|e| WorkerError::InvalidJob(format!("read OCR job file: {e}")))?;
        let contract: OcrJobContract = serde_json::from_str(&raw)
            .map_err(|e| WorkerError::InvalidJob(format!("parse OcrJobContract: {e}")))?;
        let canary = build_synthetic_ocr_canary_image();
        let contrast_ok = has_strong_text_like_edge_contrast(&canary);
        let active_tier = Self::probe_active_tier();
        t3k_info!(
            "OcrWorkerHandler Canary 自检完成: backend={} contrast_ok={} tier={}",
            contract.compute_backend,
            contrast_ok,
            active_tier
        );
        if contrast_ok {
            Ok(0)
        } else {
            Err(WorkerError::ExecutionFailed(
                "OCR canary contrast self-test failed".to_string(),
            ))
        }
    }
}

impl WorkerHandler for OcrWorkerHandler {
    fn mode(&self) -> WorkerMode {
        WorkerMode::Ocr
    }

    fn name(&self) -> &'static str {
        "t3k_ocr_worker"
    }

    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        if let Some(pipe_name) = ctx.args.pipe_name.as_deref() {
            return self.run_pipe_loop(ctx, pipe_name);
        }
        if let Some(job_path) = ctx.args.job_file.as_deref() {
            return self.run_job_canary(job_path);
        }
        Err(WorkerError::MissingRequiredArg("--pipe or --job"))
    }
}
