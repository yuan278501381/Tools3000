//! `--worker=ocr` 真实隔离推理处理器（方案 A+ 域 4）。
//!
//! 隔离边界红线：
//! - 运行在独立短命进程 `Tools3000_Worker.exe` 内，主进程 `Tools3000.exe` 0 链接 `worker-ort`；
//! - 优先按需经 `DeepOcrSession` (`onnxruntime.dll` + DirectML EP -> CPU EP + 96x320 Canary 自检)
//!   执行 PP-OCRv4/v5/v6 三段式真推理；当 `onnxruntime.dll`、模型包缺失或 Canary 失败时，
//!   无缝优雅降级至纯 Rust `WinRT OCR` (`Windows.Media.Ocr`) + `rxing` 条码/二维码识别；
//! - 严格保持 `T3OR v4` (`RecognizeMeta` 24B) 向后兼容，并支持 `WorkerCommand::SetConfig = 4` 管道配置下发。

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use t3k_capture_markup::decode_png_bytes_to_bgra;
use t3k_logging::{t3k_info, t3k_warn};
use t3k_ocr::policy::compute::normalize_compute_backend;
use t3k_ocr::{
    DeepOcrBackendKind, DeepOcrRunStats, DeepOcrSession, DynamicOrtRuntime, ORT_API_VERSION_MIN,
    OcrImage, OcrPixelFormat, OcrResult, SafeCpuCooldownLatch, SetConfigPayload, WorkerCommand,
    build_synthetic_ocr_canary_image, correct_line_ascii_homoglyphs, detect_barcodes,
    has_strong_text_like_edge_contrast, normalize_script_language, read_recognize_meta,
    read_request_header, read_set_config, recognize_with_windows_ocr, reconstruct_table,
    smart_merge_paragraphs_with_layout, write_ocr_results,
};
use t3k_system::atomic_write_str;

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
use crate::modes::extension_slots::OcrJobContract;
use crate::watchdog::IsolatedPipeStream;

const MAX_RECOGNIZE_IMAGE_BYTES: u64 = 128 * 1024 * 1024;
const PIPE_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const FALLBACK_TIER_WINRT: &str = "winrt_ocr+rxing";

static SHARED_DEEP_OCR_SESSION: OnceLock<Mutex<Option<DeepOcrSession>>> = OnceLock::new();
static SHARED_SAFE_CPU_LATCH: OnceLock<Mutex<SafeCpuCooldownLatch>> = OnceLock::new();

fn shared_session_mutex() -> &'static Mutex<Option<DeepOcrSession>> {
    SHARED_DEEP_OCR_SESSION.get_or_init(|| Mutex::new(None))
}

fn shared_safe_cpu_latch() -> &'static Mutex<SafeCpuCooldownLatch> {
    SHARED_SAFE_CPU_LATCH.get_or_init(|| Mutex::new(SafeCpuCooldownLatch::new()))
}

fn unix_now_seconds() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedOcrExecutionOptions {
    compute_backend: &'static str,
    safe_cpu_mode: bool,
    prefer_dml: bool,
    allow_server_refine: bool,
    deep_language: Option<String>,
    winrt_language: Option<String>,
    model_tier: String,
}

fn resolve_ocr_execution_options(
    language: Option<&str>,
    model_tier: Option<&str>,
    script_mode: Option<&str>,
    compute_backend: Option<&str>,
    safe_cpu_mode: bool,
    latch_latched: bool,
) -> ResolvedOcrExecutionOptions {
    let norm_backend = normalize_compute_backend(compute_backend.unwrap_or("auto"));
    let prefer_dml = !safe_cpu_mode
        && norm_backend != "cpu"
        && !(norm_backend == "auto" && latch_latched);

    let tier_norm = model_tier
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "mobile".to_string());
    let allow_server_refine = matches!(tier_norm.as_str(), "server" | "medium");

    let explicit_lang = language
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        .map(ToOwned::to_owned);
    let explicit_script = script_mode
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"))
        .map(ToOwned::to_owned);

    let deep_language = if explicit_script
        .as_deref()
        .and_then(|s| normalize_script_language(Some(s)))
        .is_some()
    {
        explicit_script.clone()
    } else {
        explicit_lang.clone()
    };

    let winrt_language = explicit_lang.or_else(|| {
        explicit_script.as_deref().and_then(|s| {
            match s.to_ascii_lowercase().as_str() {
                "korean" | "ko" => Some("ko".to_string()),
                "cyrillic" | "ru" => Some("ru".to_string()),
                "arabic" | "ar" => Some("ar".to_string()),
                "thai" | "th" => Some("th".to_string()),
                _ => None,
            }
        })
    });

    ResolvedOcrExecutionOptions {
        compute_backend: norm_backend,
        safe_cpu_mode,
        prefer_dml,
        allow_server_refine,
        deep_language,
        winrt_language,
        model_tier: tier_norm,
    }
}

/// 解析默认 OCR 模型目录（`explicit` -> `TOOLS3000_DATA_ROOT/models/ocr` -> `<exe_dir>/models/ocr`）。
pub fn resolve_default_ocr_model_dir(explicit: Option<&str>) -> Option<PathBuf> {
    if let Some(raw) = explicit.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(raw));
    }
    if let Some(root) = std::env::var_os("TOOLS3000_DATA_ROOT")
        && !root.is_empty()
    {
        return Some(PathBuf::from(root).join("models").join("ocr"));
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("models").join("ocr")))
}

/// 真实 `--worker=ocr` 隔离推理处理器。
#[derive(Debug, Default)]
pub struct OcrWorkerHandler;

impl OcrWorkerHandler {
    fn cached_session_matches_dir(cached_dir: Option<&Path>, requested_dir: Option<&Path>) -> bool {
        matches!((cached_dir, requested_dir), (Some(cached), Some(req)) if cached == req)
    }

    fn probe_active_tier(model_dir: Option<&Path>, prefer_dml: bool) -> String {
        if let Ok(mut guard) = shared_session_mutex().lock() {
            if Self::cached_session_matches_dir(guard.as_ref().map(|s| s.model_dir()), model_dir)
                && let Some(sess) = guard.as_ref()
                && (prefer_dml || sess.backend_kind() != DeepOcrBackendKind::OrtDirectMl)
            {
                return sess.active_tier().to_string();
            }
            *guard = None;
        }
        if let Some(dir) = model_dir
            && dir.is_dir()
            && DynamicOrtRuntime::load_from_application_or_model_dir(
                Some(dir),
                ORT_API_VERSION_MIN,
            )
            .is_ok()
            && let Ok(sess) = DeepOcrSession::try_open(dir, None, prefer_dml)
        {
            let tier = sess.active_tier().to_string();
            if let Ok(mut guard) = shared_session_mutex().lock() {
                *guard = Some(sess);
            }
            return tier;
        }
        FALLBACK_TIER_WINRT.to_string()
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

    fn execute_recognize_with_config(
        image: &OcrImage,
        model_dir: Option<&Path>,
        opts: &ResolvedOcrExecutionOptions,
    ) -> (Vec<OcrResult>, DeepOcrRunStats, String) {
        let start = Instant::now();
        let now_sec = unix_now_seconds();

        // 1. 优先尝试 DeepOcrSession (PP-OCRv4/v5/v6 + 依据 computeBackend/safeCpuMode/SafeCpuCooldownLatch 路由 DML/CPU EP)
        if let Some(dir) = model_dir
            && dir.is_dir()
        {
            let deep_attempt = (|| -> Result<(Vec<OcrResult>, DeepOcrRunStats, String), String> {
                let mut guard = shared_session_mutex()
                    .lock()
                    .map_err(|_| "session mutex poisoned".to_string())?;
                let needs_open = guard.as_ref().is_none_or(|sess| {
                    sess.model_dir() != dir
                        || (!opts.prefer_dml
                            && sess.backend_kind() == DeepOcrBackendKind::OrtDirectMl)
                        || (opts.prefer_dml
                            && opts.compute_backend == "gpu"
                            && sess.backend_kind() == DeepOcrBackendKind::OrtCpu)
                });
                if needs_open {
                    *guard = None;
                    let sess = DeepOcrSession::try_open(
                        dir,
                        opts.deep_language.as_deref(),
                        opts.prefer_dml,
                    )
                    .map_err(|e| e.to_string())?;
                    *guard = Some(sess);
                }
                let sess = guard.as_mut().expect("session populated");
                sess.set_model_tier(Some(&opts.model_tier));
                let page = sess
                    .recognize_with_options(
                        image,
                        opts.deep_language.as_deref(),
                        opts.allow_server_refine,
                    )
                    .map_err(|e| e.to_string())?;
                if sess.is_safe_cpu_latched(now_sec)
                    && let Ok(mut latch) = shared_safe_cpu_latch().lock()
                {
                    latch.engage(now_sec, "deep_ocr_session_safe_cpu_latched");
                }
                Ok((page.lines, page.stats, page.tier))
            })();

            match deep_attempt {
                Ok((mut lines, mut stats, tier)) => {
                    for qr in detect_barcodes(image) {
                        if !lines.iter().any(|l| l.text == qr.text) {
                            lines.push(OcrResult::new(qr.text, 1.0, qr.bounding_box));
                        }
                    }
                    stats.detected_quads = lines.len() as u32;
                    return (lines, stats, tier);
                }
                Err(reason) => {
                    if opts.prefer_dml
                        && reason.contains("DirectML")
                        && let Ok(mut latch) = shared_safe_cpu_latch().lock()
                    {
                        latch.engage(now_sec, reason.clone());
                    }
                    t3k_warn!(
                        "OcrWorkerHandler DeepOcrSession 不可用或自检未通过，优雅降级至 WinRT OCR: {}",
                        reason
                    );
                }
            }
        }

        // 2. 优雅降级路径：纯 Rust WinRT OCR + rxing 条码/二维码 + 同形字纠偏
        let mut lines =
            recognize_with_windows_ocr(image, opts.winrt_language.as_deref()).unwrap_or_default();
        for line in &mut lines {
            let _ = correct_line_ascii_homoglyphs(line, Some(image));
        }

        for qr in detect_barcodes(image) {
            if !lines.iter().any(|l| l.text == qr.text) {
                lines.push(OcrResult::new(qr.text, 1.0, qr.bounding_box));
            }
        }

        let stats = DeepOcrRunStats {
            detected_quads: lines.len() as u32,
            total_ms: start.elapsed().as_millis().min(i64::MAX as u128) as i64,
            active_tier: FALLBACK_TIER_WINRT.to_string(),
            active_backend: FALLBACK_TIER_WINRT.to_string(),
            ..DeepOcrRunStats::default()
        };
        (lines, stats, FALLBACK_TIER_WINRT.to_string())
    }

    fn decode_image_bytes_to_ocr_image(bytes: &[u8]) -> Result<OcrImage, WorkerError> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n")
            && let Ok(img) = decode_png_bytes_to_bgra(bytes)
        {
            let w = img.width();
            let h = img.height();
            let mut tight = Vec::with_capacity((w as usize) * (h as usize) * 4);
            for y in 0..h {
                let row = img.row(y);
                let tight_len = (w as usize) * 4;
                tight.extend_from_slice(&row[..tight_len]);
            }
            return Ok(OcrImage {
                width: w,
                height: h,
                format: OcrPixelFormat::Bgra8,
                data: tight,
            });
        }

        if bytes.len() >= 12
            && &bytes[0..4] == b"RIFF"
            && &bytes[8..12] == b"WEBP"
            && let Ok(mut dec) = image_webp::WebPDecoder::new(Cursor::new(bytes))
        {
            let (w, h) = dec.dimensions();
            let has_alpha = dec.has_alpha();
            let mut raw = vec![0u8; dec.output_buffer_size().unwrap_or(0)];
            if w > 0 && h > 0 && !raw.is_empty() && dec.read_image(&mut raw).is_ok() {
                let ch = if has_alpha { 4 } else { 3 };
                let mut bgra = Vec::with_capacity((w as usize) * (h as usize) * 4);
                for px in raw.chunks_exact(ch) {
                    let a = if has_alpha { px[3] } else { 255 };
                    bgra.extend_from_slice(&[px[2], px[1], px[0], a]);
                }
                return Ok(OcrImage {
                    width: w,
                    height: h,
                    format: OcrPixelFormat::Bgra8,
                    data: bgra,
                });
            }
        }

        if (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"))
            && let Ok(mut dec) = {
                let mut opts = gif::DecodeOptions::new();
                opts.set_color_output(gif::ColorOutput::RGBA);
                opts.read_info(Cursor::new(bytes))
            }
            && let Ok(Some(frame)) = dec.read_next_frame()
        {
            let w = u32::from(frame.width);
            let h = u32::from(frame.height);
            let mut bgra = Vec::with_capacity((w as usize) * (h as usize) * 4);
            for px in frame.buffer.as_chunks::<4>().0 {
                bgra.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
            }
            return Ok(OcrImage {
                width: w,
                height: h,
                format: OcrPixelFormat::Bgra8,
                data: bgra,
            });
        }

        #[cfg(windows)]
        if let Some(img) = decode_via_winrt_bitmap_decoder(bytes) {
            return Ok(img);
        }

        Err(WorkerError::InvalidJob(
            "unsupported or corrupted OCR input image format".to_string(),
        ))
    }

    pub fn execute_image_file_job(job: &OcrImageFileJob) -> Result<OcrImageJobResult, WorkerError> {
        let img_path_str = job.resolved_image_path().ok_or_else(|| {
            WorkerError::InvalidJob("OCR job missing non-empty 'imagePath'".to_string())
        })?;
        let img_path = Path::new(img_path_str);
        let meta = fs::metadata(img_path)
            .map_err(|e| WorkerError::Io(format!("stat OCR imagePath failed: {e}")))?;
        if meta.len() == 0 || meta.len() > MAX_RECOGNIZE_IMAGE_BYTES {
            return Err(WorkerError::InvalidJob(format!(
                "OCR image size {} out of bounds",
                meta.len()
            )));
        }
        let bytes = fs::read(img_path)
            .map_err(|e| WorkerError::Io(format!("read OCR imagePath failed: {e}")))?;
        let image = Self::decode_image_bytes_to_ocr_image(&bytes)?;

        let model_dir = resolve_default_ocr_model_dir(job.model_dir.as_deref());
        let latch_latched = shared_safe_cpu_latch()
            .lock()
            .map(|l| l.is_latched(unix_now_seconds()))
            .unwrap_or(false);
        let exec_opts = resolve_ocr_execution_options(
            job.language.as_deref(),
            job.model_tier.as_deref(),
            job.script_mode.as_deref(),
            job.compute_backend.as_deref(),
            job.safe_cpu_mode.unwrap_or(false),
            latch_latched,
        );

        let (lines, stats, active_tier) =
            Self::execute_recognize_with_config(&image, model_dir.as_deref(), &exec_opts);

        let text = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let merged = smart_merge_paragraphs_with_layout(&lines, None);
        let table_grid = reconstruct_table(&lines);

        let line_dtos = lines
            .into_iter()
            .map(|l| OcrLineDto {
                text: l.text,
                confidence: l.confidence,
                box_rect: OcrRectDto {
                    x: l.box_rect.x,
                    y: l.box_rect.y,
                    width: l.box_rect.width,
                    height: l.box_rect.height,
                },
            })
            .collect::<Vec<_>>();

        let out_path_str = job
            .output_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                let ts = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                std::env::temp_dir()
                    .join(format!("t3k_ocr_result_{}_{}.json", std::process::id(), ts))
                    .to_string_lossy()
                    .into_owned()
            });

        let result = OcrImageJobResult {
            ok: true,
            success: true,
            image_path: img_path_str.to_string(),
            output_path: out_path_str.clone(),
            text,
            merged_text: merged.text,
            is_table: table_grid.is_table,
            table_tsv: table_grid.is_table.then(|| table_grid.to_tsv("\n")),
            table_markdown: table_grid.is_table.then(|| table_grid.to_markdown()),
            table_html: table_grid.is_table.then(|| table_grid.to_html_table()),
            line_count: line_dtos.len(),
            lines: line_dtos,
            tier: active_tier,
            active_backend: stats.active_backend,
            total_ms: stats.total_ms,
        };
        let json_out = serde_json::to_string_pretty(&result)
            .map_err(|e| WorkerError::ExecutionFailed(e.to_string()))?;
        atomic_write_str(Path::new(&out_path_str), &json_out)
            .map_err(|e| WorkerError::Io(format!("write OCR outputPath failed: {e}")))?;

        Ok(result)
    }

    fn run_pipe_loop(&self, ctx: &WorkerContext, pipe_name: &str) -> Result<i32, WorkerError> {
        let mut stream = IsolatedPipeStream::connect_client(pipe_name, PIPE_CONNECT_TIMEOUT)
            .map_err(WorkerError::Io)?;
        let mut current_lang: Option<String> = None;
        let mut current_model_dir: Option<PathBuf> = resolve_default_ocr_model_dir(None);
        let mut current_engine: Option<String> = None;
        let mut current_model_tier: Option<String> = None;
        let mut current_script_mode: Option<String> = None;
        let mut current_compute_backend: Option<String> = None;
        let mut current_safe_cpu_mode = false;
        let mut active_tier = Self::probe_active_tier(current_model_dir.as_deref(), true);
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
                    let stats = DeepOcrRunStats {
                        active_tier: active_tier.clone(),
                        active_backend: active_tier.clone(),
                        ..DeepOcrRunStats::default()
                    };
                    write_ocr_results(&mut stream, &[], &stats, &active_tier)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    stream
                        .flush()
                        .map_err(|e| WorkerError::Io(e.to_string()))?;
                }
                WorkerCommand::SetConfig => {
                    let cfg: SetConfigPayload = read_set_config(&mut stream)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    current_lang = cfg
                        .language
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"));
                    if let Some(dir) = cfg
                        .model_dir
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        current_model_dir = Some(PathBuf::from(dir));
                    }
                    if let Some(eng) = cfg.engine.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                        current_engine = Some(eng.to_ascii_lowercase());
                    }
                    if let Some(tier) = cfg
                        .model_tier
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        current_model_tier = Some(tier.to_ascii_lowercase());
                    }
                    if let Some(script) = cfg
                        .script_mode
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        current_script_mode = Some(script.to_ascii_lowercase());
                    }
                    if let Some(backend) = cfg
                        .compute_backend
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        current_compute_backend = Some(backend.to_ascii_lowercase());
                    }
                    if let Some(safe) = cfg.safe_cpu_mode {
                        current_safe_cpu_mode = safe;
                    }
                    let force_winrt = current_engine
                        .as_deref()
                        .is_some_and(|e| matches!(e, "windows" | "winrt"));
                    let prefer_dml = !current_safe_cpu_mode
                        && normalize_compute_backend(
                            current_compute_backend.as_deref().unwrap_or("auto"),
                        ) != "cpu";
                    active_tier = if force_winrt {
                        FALLBACK_TIER_WINRT.to_string()
                    } else {
                        Self::probe_active_tier(current_model_dir.as_deref(), prefer_dml)
                    };
                    let stats = DeepOcrRunStats {
                        active_tier: active_tier.clone(),
                        active_backend: active_tier.clone(),
                        ..DeepOcrRunStats::default()
                    };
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
                    let latch_latched = shared_safe_cpu_latch()
                        .lock()
                        .map(|l| l.is_latched(unix_now_seconds()))
                        .unwrap_or(false);
                    let exec_opts = resolve_ocr_execution_options(
                        current_lang.as_deref(),
                        current_model_tier.as_deref(),
                        current_script_mode.as_deref(),
                        current_compute_backend.as_deref(),
                        current_safe_cpu_mode,
                        latch_latched,
                    );
                    let force_winrt = current_engine
                        .as_deref()
                        .is_some_and(|e| matches!(e, "windows" | "winrt"));
                    let eff_model_dir = if force_winrt {
                        None
                    } else {
                        current_model_dir.as_deref()
                    };
                    let (lines, stats, used_tier) = Self::execute_recognize_with_config(
                        &img,
                        eff_model_dir,
                        &exec_opts,
                    );
                    active_tier = used_tier;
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

    fn run_job_or_canary(&self, job_path: &Path) -> Result<i32, WorkerError> {
        let raw = fs::read_to_string(job_path)
            .map_err(|e| WorkerError::InvalidJob(format!("read OCR job file: {e}")))?;
        let val: serde_json::Value = serde_json::from_str(&raw)
            .map_err(|e| WorkerError::InvalidJob(format!("parse OCR job JSON: {e}")))?;
        if val
            .get("imagePath")
            .or_else(|| val.get("inputPath"))
            .and_then(|v| v.as_str())
            .is_some_and(|s| !s.trim().is_empty())
        {
            let job: OcrImageFileJob = serde_json::from_value(val)
                .map_err(|e| WorkerError::InvalidJob(format!("parse OcrImageFileJob: {e}")))?;
            let res = Self::execute_image_file_job(&job)?;
            t3k_info!(
                "OcrWorkerHandler 文件 OCR 完成: lines={} tier={} totalMs={}",
                res.line_count,
                res.tier,
                res.total_ms
            );
            return Ok(0);
        }

        let contract: OcrJobContract = serde_json::from_value(val)
            .map_err(|e| WorkerError::InvalidJob(format!("parse OcrJobContract: {e}")))?;
        let canary = build_synthetic_ocr_canary_image();
        let contrast_ok = has_strong_text_like_edge_contrast(&canary);
        let default_dir = resolve_default_ocr_model_dir(None);
        let latch_latched = shared_safe_cpu_latch()
            .lock()
            .map(|l| l.is_latched(unix_now_seconds()))
            .unwrap_or(false);
        let prefer_dml = !normalize_compute_backend(&contract.compute_backend).eq("cpu")
            && !latch_latched;
        let active_tier = Self::probe_active_tier(default_dir.as_deref(), prefer_dml);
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

/// `--worker=ocr --job <json>` 图像文件识别作业输入契约。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrImageFileJob {
    #[serde(default)]
    pub image_path: Option<String>,
    #[serde(default)]
    pub input_path: Option<String>,
    #[serde(default)]
    pub output_path: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default, rename = "modelDir")]
    pub model_dir: Option<String>,
    #[serde(default)]
    pub model_tier: Option<String>,
    #[serde(default)]
    pub script_mode: Option<String>,
    #[serde(default)]
    pub compute_backend: Option<String>,
    #[serde(default)]
    pub safe_cpu_mode: Option<bool>,
}

impl OcrImageFileJob {
    fn resolved_image_path(&self) -> Option<&str> {
        self.image_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                self.input_path
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrRectDto {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrLineDto {
    pub text: String,
    pub confidence: f32,
    pub box_rect: OcrRectDto,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OcrImageJobResult {
    pub ok: bool,
    pub success: bool,
    pub image_path: String,
    pub output_path: String,
    pub text: String,
    #[serde(default)]
    pub merged_text: String,
    #[serde(default)]
    pub is_table: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_tsv: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_markdown: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_html: Option<String>,
    pub line_count: usize,
    pub lines: Vec<OcrLineDto>,
    pub tier: String,
    #[serde(default)]
    pub active_backend: String,
    pub total_ms: i64,
}

#[cfg(windows)]
fn decode_via_winrt_bitmap_decoder(bytes: &[u8]) -> Option<OcrImage> {
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
        ExifOrientationMode,
    };
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let stream = InMemoryRandomAccessStream::new().ok()?;
    let writer = DataWriter::CreateDataWriter(&stream).ok()?;
    writer.WriteBytes(bytes).ok()?;
    writer.StoreAsync().ok()?.join().ok()?;
    writer.FlushAsync().ok()?.join().ok()?;
    stream.Seek(0).ok()?;

    let decoder = BitmapDecoder::CreateAsync(&stream).ok()?.join().ok()?;
    let w = decoder.PixelWidth().ok()?;
    let h = decoder.PixelHeight().ok()?;
    if w == 0 || h == 0 || w > 32_768 || h > 32_768 {
        return None;
    }
    let transform = BitmapTransform::new().ok()?;
    let provider = decoder
        .GetPixelDataTransformedAsync(
            BitmapPixelFormat::Bgra8,
            BitmapAlphaMode::Premultiplied,
            &transform,
            ExifOrientationMode::RespectExifOrientation,
            ColorManagementMode::ColorManageToSRgb,
        )
        .ok()?
        .join()
        .ok()?;
    let data = provider.DetachPixelData().ok()?;
    let tight = data.as_slice().to_vec();
    if tight.len() < (w as usize) * (h as usize) * 4 {
        return None;
    }
    Some(OcrImage {
        width: w,
        height: h,
        format: OcrPixelFormat::Bgra8,
        data: tight,
    })
}

impl WorkerHandler for OcrWorkerHandler {
    fn mode(&self) -> WorkerMode {
        WorkerMode::Ocr
    }

    fn name(&self) -> &'static str {
        "t3k_ocr_worker"
    }

    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        if ctx.is_canceled() {
            return Err(WorkerError::Canceled);
        }
        if let Some(pipe_name) = ctx.args.pipe_name.as_deref() {
            return self.run_pipe_loop(ctx, pipe_name);
        }
        if let Some(job_path) = ctx.args.job_file.as_deref() {
            return self.run_job_or_canary(job_path);
        }
        Err(WorkerError::MissingRequiredArg("--pipe or --job"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "t3k_ocr_worker_test_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(windows)]
    fn render_sample_text_rgba(text: &str, w: u32, h: u32) -> Vec<u8> {
        render_cells_rgba(&[(text, 0, 0, w as i32, h as i32)], w, h)
    }

    #[cfg(windows)]
    fn render_cells_rgba(cells: &[(&str, i32, i32, i32, i32)], w: u32, h: u32) -> Vec<u8> {
        crate::modes::gdi_rasterizer::with_gdi_raster_lock(|| {
            use std::ffi::c_void;
            use windows::Win32::Foundation::{COLORREF, RECT};
            use windows::Win32::Graphics::Gdi::{
                BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
                CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush,
                DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE,
                DT_VCENTER, DeleteDC, DeleteObject, FF_SWISS, FillRect, GdiFlush, HGDIOBJ,
                OUT_TT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
            };

            let hdc = unsafe { CreateCompatibleDC(None) };
            assert!(!hdc.is_invalid(), "CreateCompatibleDC");
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w as i32,
                    biHeight: -(h as i32),
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let hbm =
                unsafe { CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }
                    .expect("CreateDIBSection");
            assert!(!hbm.is_invalid() && !bits.is_null(), "CreateDIBSection bits");
            let old_bm = unsafe { SelectObject(hdc, HGDIOBJ(hbm.0)) };

            let bg = unsafe { CreateSolidBrush(COLORREF(0x00FFFFFF)) };
            let rc_full = RECT {
                left: 0,
                top: 0,
                right: w as i32,
                bottom: h as i32,
            };
            unsafe {
                let _ = FillRect(hdc, &rc_full, bg);
                let _ = DeleteObject(HGDIOBJ(bg.0));
                SetBkMode(hdc, TRANSPARENT);
                SetTextColor(hdc, COLORREF(0x00101010));
            }

            let face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
            let mut face_buf = [0u16; 32];
            let n = face.len().min(32);
            face_buf[..n].copy_from_slice(&face[..n]);
            let font = unsafe {
                CreateFontW(
                    -36,
                    0,
                    0,
                    0,
                    700,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_TT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    DEFAULT_PITCH.0 as u32 | FF_SWISS.0 as u32,
                    windows::core::PCWSTR(face_buf.as_ptr()),
                )
            };
            let old_font = unsafe { SelectObject(hdc, HGDIOBJ(font.0)) };
            for &(text, x, y, cw, ch) in cells {
                let mut rc = RECT {
                    left: x,
                    top: y,
                    right: x + cw,
                    bottom: y + ch,
                };
                unsafe {
                    crate::modes::gdi_rasterizer::draw_text_w_nul_safe(
                        hdc,
                        text,
                        &mut rc,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
                    );
                }
            }
            unsafe {
                let _ = GdiFlush();
            }
            let bgra =
                unsafe { std::slice::from_raw_parts(bits.cast::<u8>(), (w * h * 4) as usize) };
            let mut rgba = Vec::with_capacity(bgra.len());
            for px in bgra.as_chunks::<4>().0 {
                rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
            }
            unsafe {
                SelectObject(hdc, old_font);
                let _ = DeleteObject(HGDIOBJ(font.0));
                SelectObject(hdc, old_bm);
                let _ = DeleteObject(HGDIOBJ(hbm.0));
                let _ = DeleteDC(hdc);
            }
            rgba
        })
    }

    fn write_png(path: &Path, w: u32, h: u32, rgba: &[u8]) {
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(rgba).unwrap();
        }
        fs::write(path, &png_bytes).unwrap();
    }

    #[test]
    fn ocr_worker_job_recognizes_image_path_and_writes_output_json() {
        let dir = temp_dir("img_job");
        let w = 640u32;
        let h = 160u32;
        #[cfg(windows)]
        let rgba = render_sample_text_rgba("HELLO WORLD OCR TEST", w, h);
        #[cfg(not(windows))]
        let rgba = vec![255u8; (w * h * 4) as usize];
        let img_path = dir.join("sample_text.png");
        write_png(&img_path, w, h, &rgba);

        let out_path = dir.join("ocr_out.json");
        let job_path = dir.join("ocr_job.json");
        let missing_models = dir.join("absent_models");
        fs::write(
            &job_path,
            serde_json::json!({
                "imagePath": img_path.to_string_lossy(),
                "outputPath": out_path.to_string_lossy(),
                "language": "auto",
                "modelDir": missing_models.to_string_lossy()
            })
            .to_string(),
        )
        .unwrap();

        let handler = OcrWorkerHandler;
        let rc = handler
            .run_job_or_canary(&job_path)
            .expect("ocr image job succeeds");
        assert_eq!(rc, 0);

        let out_raw = fs::read_to_string(&out_path).unwrap();
        let out_json: serde_json::Value = serde_json::from_str(&out_raw).unwrap();
        assert_eq!(out_json["ok"], true);
        assert_eq!(out_json["success"], true);
        assert_eq!(out_json["tier"], FALLBACK_TIER_WINRT);
        assert!(out_json.get("mergedText").is_some());
        assert!(out_json.get("isTable").is_some());
        let recognized = out_json["text"].as_str().unwrap_or("");
        assert!(
            recognized.to_ascii_uppercase().contains("OCR"),
            "expected recognized text to contain OCR, got: {out_raw}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ocr_worker_reconstructs_table_when_grid_detected() {
        let dir = temp_dir("table_job");
        let w = 720u32;
        let h = 220u32;
        #[cfg(windows)]
        let rgba = render_cells_rgba(
            &[
                ("ALPHA", 20, 20, 240, 70),
                ("BETA", 420, 20, 240, 70),
                ("100", 20, 120, 240, 70),
                ("200", 420, 120, 240, 70),
            ],
            w,
            h,
        );
        #[cfg(not(windows))]
        let rgba = vec![255u8; (w * h * 4) as usize];
        let img_path = dir.join("table.png");
        write_png(&img_path, w, h, &rgba);

        let out_path = dir.join("table_out.json");
        let job_path = dir.join("table_job.json");
        fs::write(
            &job_path,
            serde_json::json!({
                "imagePath": img_path.to_string_lossy(),
                "outputPath": out_path.to_string_lossy(),
                "language": "en-US",
                "modelDir": dir.join("missing").to_string_lossy()
            })
            .to_string(),
        )
        .unwrap();

        let handler = OcrWorkerHandler;
        assert_eq!(handler.run_job_or_canary(&job_path).unwrap(), 0);
        let out_json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&out_path).unwrap()).unwrap();
        assert_eq!(out_json["ok"], true);
        if out_json["isTable"] == true {
            assert!(
                out_json["tableTsv"]
                    .as_str()
                    .unwrap_or("")
                    .contains('\t')
            );
            assert!(
                out_json["tableMarkdown"]
                    .as_str()
                    .unwrap_or("")
                    .contains('|')
            );
            assert!(
                out_json["tableHtml"]
                    .as_str()
                    .unwrap_or("")
                    .contains("<table")
            );
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ocr_worker_preserves_canary_job_contract() {
        let dir = temp_dir("canary_job");
        let job_path = dir.join("canary.json");
        let contract = OcrJobContract {
            pipe_name: r"\\.\pipe\unused".to_string(),
            idle_seconds: 30,
            compute_backend: "cpu".to_string(),
            trace_id: "canary-1".to_string(),
        };
        fs::write(&job_path, serde_json::to_string(&contract).unwrap()).unwrap();
        let handler = OcrWorkerHandler;
        assert_eq!(handler.run_job_or_canary(&job_path).unwrap(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ocr_worker_pipe_set_config_and_recognize_roundtrip() {
        use std::thread;
        use t3k_isolation::RuntimeNamespace;
        use t3k_ocr::{
            RecognizeMeta, RequestHeader, generate_qr_code_image, read_ocr_results_with_stages,
            write_recognize_meta, write_request_header, write_set_config,
        };

        let ns = RuntimeNamespace::from_lookup(|_| None);
        let endpoints =
            crate::watchdog::IsolatedWorkerEndpoints::for_current_session(&ns, "ocr_cfg_test")
                .unwrap();
        let mut server =
            IsolatedPipeStream::create_server(&endpoints.pipe_name, &endpoints.sddl).unwrap();

        let pipe_clone = endpoints.pipe_name;
        let worker = thread::spawn(move || {
            let cli = crate::cli::WorkerCliArgs {
                mode: WorkerMode::Ocr,
                pipe_name: Some(pipe_clone),
                parent_pid: None,
                job_file: None,
                cancel_event_name: None,
                idle_seconds: Some(30),
                trace_id: Some("trace-set-cfg".to_string()),
                namespace: None,
            };
            let ctx = crate::build_worker_context(cli);
            OcrWorkerHandler.run(&ctx)
        });

        server.accept().unwrap();

        // 1. SetConfig 下发 language 与不存在的 modelDir -> 应干净切回 fallback tier 并正常应答
        write_request_header(&mut server, RequestHeader::new(WorkerCommand::SetConfig)).unwrap();
        write_set_config(
            &mut server,
            &SetConfigPayload {
                language: Some("en-US".to_string()),
                model_dir: Some(r"C:\nonexistent_t3k_models_dir_a".to_string()),
                engine: None,
                model_tier: None,
                script_mode: None,
                compute_backend: None,
                safe_cpu_mode: None,
            },
        )
        .unwrap();
        server.flush().unwrap();
        let (cfg_ack, _) = read_ocr_results_with_stages(&mut server, |_| {}).unwrap();
        assert_eq!(cfg_ack.active_tier, FALLBACK_TIER_WINRT);

        // 1b. 再次 SetConfig 切换不同 modelDir 与空 modelDir -> probe_active_tier 应重新探测且不滞后
        write_request_header(&mut server, RequestHeader::new(WorkerCommand::SetConfig)).unwrap();
        write_set_config(
            &mut server,
            &SetConfigPayload {
                language: Some("zh-CN".to_string()),
                model_dir: Some(r"C:\nonexistent_t3k_models_dir_b".to_string()),
                engine: Some("windows".to_string()),
                model_tier: Some("mobile".to_string()),
                script_mode: Some("auto".to_string()),
                compute_backend: Some("cpu".to_string()),
                safe_cpu_mode: Some(true),
            },
        )
        .unwrap();
        server.flush().unwrap();
        let (cfg_ack_b, _) = read_ocr_results_with_stages(&mut server, |_| {}).unwrap();
        assert_eq!(cfg_ack_b.active_tier, FALLBACK_TIER_WINRT);
        assert_eq!(OcrWorkerHandler::probe_active_tier(None, true), FALLBACK_TIER_WINRT);

        // 2. Recognize 二维码图片
        let qr = generate_qr_code_image("https://tools3000.local/set-config-ok", 200).unwrap();
        write_request_header(&mut server, RequestHeader::new(WorkerCommand::Recognize)).unwrap();
        write_recognize_meta(
            &mut server,
            RecognizeMeta {
                width: qr.width as i32,
                height: qr.height as i32,
                channels: qr.format.channels() as i32,
                step_bytes: (qr.width as usize * qr.format.channels()) as i32,
                image_bytes: qr.data.len() as u64,
            },
        )
        .unwrap();
        server.write_all(&qr.data).unwrap();
        server.flush().unwrap();

        let (rec_resp, _) = read_ocr_results_with_stages(&mut server, |_| {}).unwrap();
        assert!(
            rec_resp
                .lines
                .iter()
                .any(|l| l.text.contains("https://tools3000.local/set-config-ok"))
        );

        // 3. Shutdown
        write_request_header(&mut server, RequestHeader::new(WorkerCommand::Shutdown)).unwrap();
        server.flush().unwrap();
        drop(server);
        assert_eq!(worker.join().unwrap().unwrap(), 0);
    }

    #[test]
    fn probe_active_tier_cache_requires_exact_model_dir_match() {
        let dir_a = Path::new(r"C:\models\ocr_a");
        let dir_b = Path::new(r"C:\models\ocr_b");
        assert!(OcrWorkerHandler::cached_session_matches_dir(
            Some(dir_a),
            Some(dir_a)
        ));
        assert!(!OcrWorkerHandler::cached_session_matches_dir(
            Some(dir_a),
            Some(dir_b)
        ));
        assert!(!OcrWorkerHandler::cached_session_matches_dir(
            Some(dir_a),
            None
        ));
        assert!(!OcrWorkerHandler::cached_session_matches_dir(
            None,
            Some(dir_a)
        ));
        assert!(!OcrWorkerHandler::cached_session_matches_dir(None, None));
    }

    #[test]
    fn ocr_image_file_job_preserves_tier_script_backend_and_safe_cpu_mode() {
        let raw = serde_json::json!({
            "imagePath": r"C:\tmp\test.png",
            "language": "auto",
            "modelDir": r"C:\models\ocr",
            "modelTier": "medium",
            "scriptMode": "korean",
            "computeBackend": "cpu",
            "safeCpuMode": true
        });
        let job: OcrImageFileJob = serde_json::from_value(raw).unwrap();
        assert_eq!(job.model_tier.as_deref(), Some("medium"));
        assert_eq!(job.script_mode.as_deref(), Some("korean"));
        assert_eq!(job.compute_backend.as_deref(), Some("cpu"));
        assert_eq!(job.safe_cpu_mode, Some(true));

        let cpu_opts = resolve_ocr_execution_options(
            job.language.as_deref(),
            job.model_tier.as_deref(),
            job.script_mode.as_deref(),
            job.compute_backend.as_deref(),
            job.safe_cpu_mode.unwrap_or(false),
            false,
        );
        assert!(!cpu_opts.prefer_dml);
        assert!(cpu_opts.allow_server_refine);
        assert_eq!(cpu_opts.deep_language.as_deref(), Some("korean"));
        assert_eq!(cpu_opts.winrt_language.as_deref(), Some("ko"));

        // SafeCpuCooldownLatch 锁存期间 auto 模式绝不尝试 DML
        let latched_opts =
            resolve_ocr_execution_options(Some("auto"), Some("mobile"), None, Some("auto"), false, true);
        assert!(!latched_opts.prefer_dml);
        assert!(!latched_opts.allow_server_refine);
    }

    #[test]
    fn ocr_worker_handles_sap_form_table_fixture_without_panic() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("tests")
            .join("fixtures")
            .join("ocr")
            .join("sap_form_table.jpg");
        if !fixture.is_file() {
            return;
        }
        let dir = temp_dir("sap_fixture");
        let out_path = dir.join("sap_out.json");
        let job = OcrImageFileJob {
            image_path: Some(fixture.to_string_lossy().into_owned()),
            output_path: Some(out_path.to_string_lossy().into_owned()),
            language: Some("auto".to_string()),
            model_dir: Some(dir.join("absent_models").to_string_lossy().into_owned()),
            model_tier: Some("mobile".to_string()),
            script_mode: Some("auto".to_string()),
            compute_backend: Some("cpu".to_string()),
            safe_cpu_mode: Some(true),
            ..Default::default()
        };
        let res = OcrWorkerHandler::execute_image_file_job(&job)
            .expect("sap_form_table.jpg must finish cleanly without panic");
        assert!(res.ok && res.success);
        assert!(out_path.is_file());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ocr_worker_preprocess_enhances_dark_markdown_codebadges_fixture() {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("tests")
            .join("fixtures")
            .join("ocr")
            .join("dark_markdown_codebadges.png");
        if !fixture.is_file() {
            return;
        }
        let bytes = fs::read(&fixture).unwrap();
        let img = OcrWorkerHandler::decode_image_bytes_to_ocr_image(&bytes).unwrap();
        let (preprocessed, report) = t3k_ocr::preprocess_image_for_ocr(&img);
        assert_eq!(preprocessed.width, img.width);
        assert_eq!(preprocessed.height, img.height);
        assert!(
            report.local_dark_bands_enhanced || t3k_ocr::is_dark_background_image(&img),
            "dark_markdown_codebadges.png should trigger local dark band or dark background detection"
        );
        if report.any_applied() {
            assert_ne!(
                preprocessed.data, img.data,
                "preprocessing must alter pixels when enhancement triggers"
            );
        }
    }
}
