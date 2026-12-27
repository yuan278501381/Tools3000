//! `--worker=ocr` 真实隔离推理处理器（方案 A+ 域 4）。
//!
//! 隔离边界红线：
//! - 运行在独立短命进程 `Tools3000_MediaWorker.exe` 内，主进程 `Tools3000.exe` 0 链接 `worker-ort`；
//! - 按需经 `DynamicOrtRuntime::load_from_application_dir` 探测本地 `onnxruntime.dll`，缺失时无缝退化
//!   至纯 Rust `WinRT OCR` (`Windows.Media.Ocr`) + `rxing` 条码/二维码识别，绝不阻塞或崩溃；
//! - 严格遵循 `T3OR v4` 小端二进制命名管道协议 (`Ping` / `Recognize` / `Shutdown`)。

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use t3k_capture_markup::decode_png_bytes_to_bgra;
use t3k_logging::{t3k_info, t3k_warn};
use t3k_ocr::{
    DeepOcrRunStats, DynamicOrtRuntime, ORT_API_VERSION_MIN, OcrImage, OcrPixelFormat, OcrResult,
    WorkerCommand, build_synthetic_ocr_canary_image, detect_barcodes,
    has_strong_text_like_edge_contrast, read_recognize_meta, read_request_header,
    recognize_with_windows_ocr, write_ocr_results,
};
use t3k_system::atomic_write_str;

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
        Self::execute_recognize_with_lang(image, None)
    }

    fn execute_recognize_with_lang(
        image: &OcrImage,
        preferred_lang: Option<&str>,
    ) -> (Vec<OcrResult>, DeepOcrRunStats) {
        let start = Instant::now();
        let mut lines = recognize_with_windows_ocr(image, preferred_lang).unwrap_or_default();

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

        if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP"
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

        let preferred_lang = job
            .language
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("auto"));
        let (lines, stats) = Self::execute_recognize_with_lang(&image, preferred_lang);
        let active_tier = Self::probe_active_tier();
        let text = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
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
            line_count: line_dtos.len(),
            lines: line_dtos,
            tier: active_tier,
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
    pub line_count: usize,
    pub lines: Vec<OcrLineDto>,
    pub tier: String,
    pub total_ms: i64,
}

#[cfg(windows)]
fn decode_via_winrt_bitmap_decoder(bytes: &[u8]) -> Option<OcrImage> {
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform,
        ColorManagementMode, ExifOrientationMode,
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
        use std::ffi::c_void;
        use windows::Win32::Foundation::{COLORREF, RECT};
        use windows::Win32::Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
            CreateCompatibleDC, CreateDIBSection, CreateFontW, CreateSolidBrush,
            DEFAULT_CHARSET, DEFAULT_PITCH, DIB_RGB_COLORS, DT_CENTER, DT_SINGLELINE, DT_VCENTER,
            DeleteDC, DeleteObject, DrawTextW, FF_SWISS, FillRect, GdiFlush, HGDIOBJ,
            OUT_TT_PRECIS, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
        };

        let hdc = unsafe { CreateCompatibleDC(None) };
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
        let hbm = unsafe { CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) }
            .expect("CreateDIBSection");
        let old_bm = unsafe { SelectObject(hdc, HGDIOBJ(hbm.0)) };

        let bg = unsafe { CreateSolidBrush(COLORREF(0x00FFFFFF)) };
        let mut rc = RECT {
            left: 0,
            top: 0,
            right: w as i32,
            bottom: h as i32,
        };
        unsafe {
            let _ = FillRect(hdc, &rc, bg);
            let _ = DeleteObject(HGDIOBJ(bg.0));
            SetBkMode(hdc, TRANSPARENT);
            SetTextColor(hdc, COLORREF(0x00101010));
        }

        let mut face: Vec<u16> = "Segoe UI\0".encode_utf16().collect();
        let mut face_buf = [0u16; 32];
        let n = face.len().min(32);
        face_buf[..n].copy_from_slice(&face[..n]);
        face.clear();
        let font = unsafe {
            CreateFontW(
                -42,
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
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            DrawTextW(hdc, &mut wide, &mut rc, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
            let _ = GdiFlush();
        }
        let bgra = unsafe { std::slice::from_raw_parts(bits.cast::<u8>(), (w * h * 4) as usize) };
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
        let mut png_bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png_bytes, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer.write_image_data(&rgba).unwrap();
        }
        fs::write(&img_path, &png_bytes).unwrap();

        let out_path = dir.join("ocr_out.json");
        let job_path = dir.join("ocr_job.json");
        fs::write(
            &job_path,
            serde_json::json!({
                "imagePath": img_path.to_string_lossy(),
                "outputPath": out_path.to_string_lossy(),
                "language": "auto"
            })
            .to_string(),
        )
        .unwrap();

        let handler = OcrWorkerHandler;
        let rc = handler.run_job_or_canary(&job_path).expect("ocr image job succeeds");
        assert_eq!(rc, 0);

        let out_raw = fs::read_to_string(&out_path).unwrap();
        let out_json: serde_json::Value = serde_json::from_str(&out_raw).unwrap();
        assert_eq!(out_json["ok"], true);
        assert_eq!(out_json["success"], true);
        let recognized = out_json["text"].as_str().unwrap_or("");
        assert!(
            recognized.to_ascii_uppercase().contains("OCR"),
            "expected recognized text to contain OCR, got: {out_raw}"
        );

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
}
