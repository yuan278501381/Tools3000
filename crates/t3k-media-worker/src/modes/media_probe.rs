//! `--worker=media-probe` 视频元数据探测隔离处理器。
//!
//! 职责：
//! 1. 读取 `--job=<json>` (`MediaProbeRequest`)；
//! 2. 零外部依赖原生容器头快速解析（支持 GIF89a/GIF87a、MP4/MOV ISO-BMFF `ftyp`/`mvhd`/`tkhd`、
//!    WebM/Matroska EBML、PNG 头部），并在部署了 FFmpeg DLL 时按需动态增强校验；
//! 3. 原子写入 `MediaProbeResult` JSON 到目标 `outputPath`。

use std::fs;
use std::path::Path;

use t3k_capture_record::{FfmpegDynamicApi, MediaProbeRequest, MediaProbeResult};
use t3k_logging::t3k_info;
use t3k_system::atomic_write_str;

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};

/// 纯 Rust 零依赖媒体容器元数据探测器（支持 GIF / MP4 / MOV / WebM / PNG）。
pub fn probe_media_file_metadata(input_path: &Path) -> MediaProbeResult {
    let mut res = MediaProbeResult::default();
    let Ok(meta) = fs::metadata(input_path) else {
        return res;
    };
    if !meta.is_file() || meta.len() == 0 {
        return res;
    }

    let read_cap = (meta.len() as usize).min(256 * 1024);
    let Ok(bytes) = fs::read(input_path) else {
        return res;
    };
    let head = &bytes[..bytes.len().min(read_cap)];

    // 1. GIF89a / GIF87a
    if head.len() >= 10 && (head.starts_with(b"GIF89a") || head.starts_with(b"GIF87a")) {
        let w = u16::from_le_bytes([head[6], head[7]]) as u32;
        let h = u16::from_le_bytes([head[8], head[9]]) as u32;
        res.ok = w > 0 && h > 0;
        res.width = w;
        res.height = h;
        res.container_format = "gif".to_string();
        res.video_codec = "gif".to_string();
        let (frame_count, total_cs) = scan_gif_frames_and_duration_cs(&bytes);
        if total_cs > 0 {
            res.duration_sec = ((total_cs as f64) / 100.0 * 100.0).round() / 100.0;
            if frame_count > 0 {
                res.fps = (((frame_count as f64) / res.duration_sec) * 100.0).round() / 100.0;
            }
            res.bitrate_kbps =
                (((meta.len() as f64) * 8.0 / res.duration_sec) / 1000.0).round() as u64;
        }
        return res;
    }

    // 2. ISO-BMFF MP4 / MOV (`ftyp` box)
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        let major_brand = String::from_utf8_lossy(&head[8..12]).trim().to_string();
        res.ok = true;
        res.container_format = if major_brand.starts_with("qt") {
            "mov".to_string()
        } else {
            "mp4".to_string()
        };
        res.video_codec = detect_mp4_video_codec(&bytes).unwrap_or_else(|| "h264".to_string());
        if let Some(dur) = parse_mp4_mvhd_duration_sec(&bytes) {
            res.duration_sec = (dur * 100.0).round() / 100.0;
            if dur > 0.0 {
                res.bitrate_kbps = (((meta.len() as f64) * 8.0 / dur) / 1000.0).round() as u64;
            }
        }
        if let Some((w, h)) = parse_mp4_tkhd_dimensions(&bytes) {
            res.width = w;
            res.height = h;
        }
        return res;
    }

    // 3. WebM / Matroska (EBML 魔数 0x1A 0x45 0xDF 0xA3)
    if head.len() >= 4 && head[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        res.ok = true;
        res.container_format = "webm".to_string();
        res.video_codec = "vp9".to_string();
        return res;
    }

    // 4. PNG (方便单图快速识别)
    if head.len() >= 24 && &head[0..8] == b"\x89PNG\r\n\x1a\n" && &head[12..16] == b"IHDR" {
        res.ok = true;
        res.container_format = "png".to_string();
        res.video_codec = "png".to_string();
        res.width = u32::from_be_bytes([head[16], head[17], head[18], head[19]]);
        res.height = u32::from_be_bytes([head[20], head[21], head[22], head[23]]);
        return res;
    }

    // 5. 若系统部署了动态 FFmpeg 库，尝试兜底识别其他容器（AVI/MKV/FLV 等）
    let ff = FfmpegDynamicApi::global();
    if ff.has_avformat()
        && let Some(utf8) = input_path.to_str()
        && ff.can_open_media_file(utf8)
    {
        res.ok = true;
        res.container_format = input_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("unknown")
            .to_ascii_lowercase();
    }

    res
}

fn scan_gif_frames_and_duration_cs(bytes: &[u8]) -> (u32, u64) {
    let mut frames = 0u32;
    let mut total_cs = 0u64;
    let mut i = 0usize;
    while i + 8 <= bytes.len() {
        // Graphic Control Extension: 21 F9 04 <packed> <delay_lo> <delay_hi> <trans> 00
        if bytes[i] == 0x21 && bytes[i + 1] == 0xF9 && bytes[i + 2] == 0x04 {
            let delay = u16::from_le_bytes([bytes[i + 4], bytes[i + 5]]) as u64;
            total_cs += delay.max(2);
            frames += 1;
            i += 8;
        } else {
            i += 1;
        }
    }
    (frames, total_cs)
}

fn find_box_payload<'a>(data: &'a [u8], fourcc: &[u8; 4]) -> Option<&'a [u8]> {
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let size = u32::from_be_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]])
            as usize;
        let tag = &data[pos + 4..pos + 8];
        let box_end = if size == 0 {
            data.len()
        } else if size >= 8 && pos + size <= data.len() {
            pos + size
        } else {
            break;
        };
        if tag == fourcc {
            return Some(&data[pos + 8..box_end]);
        }
        // 递归检查容器盒 moov / trak
        if matches!(tag, b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl")
            && let Some(found) = find_box_payload(&data[pos + 8..box_end], fourcc)
        {
            return Some(found);
        }
        pos = box_end;
    }
    None
}

fn parse_mp4_mvhd_duration_sec(data: &[u8]) -> Option<f64> {
    let payload = find_box_payload(data, b"mvhd")?;
    let version = *payload.first()?;
    if version == 0 && payload.len() >= 20 {
        let timescale =
            u32::from_be_bytes([payload[12], payload[13], payload[14], payload[15]]) as f64;
        let duration =
            u32::from_be_bytes([payload[16], payload[17], payload[18], payload[19]]) as f64;
        if timescale > 0.0 {
            return Some(duration / timescale);
        }
    } else if version == 1 && payload.len() >= 32 {
        let timescale =
            u32::from_be_bytes([payload[20], payload[21], payload[22], payload[23]]) as f64;
        let duration = u64::from_be_bytes([
            payload[24],
            payload[25],
            payload[26],
            payload[27],
            payload[28],
            payload[29],
            payload[30],
            payload[31],
        ]) as f64;
        if timescale > 0.0 {
            return Some(duration / timescale);
        }
    }
    None
}

fn parse_mp4_tkhd_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    let payload = find_box_payload(data, b"tkhd")?;
    let version = *payload.first()?;
    let offset = if version == 1 { 88 } else { 76 };
    if payload.len() < offset + 8 {
        return None;
    }
    // 16.16 定点数宽高
    let w = u32::from_be_bytes([
        payload[offset],
        payload[offset + 1],
        payload[offset + 2],
        payload[offset + 3],
    ]) >> 16;
    let h = u32::from_be_bytes([
        payload[offset + 4],
        payload[offset + 5],
        payload[offset + 6],
        payload[offset + 7],
    ]) >> 16;
    if w > 0 && h > 0 {
        Some((w, h))
    } else {
        None
    }
}

fn detect_mp4_video_codec(data: &[u8]) -> Option<String> {
    if data.windows(4).any(|w| w == b"hvc1" || w == b"hev1") {
        Some("hevc".to_string())
    } else if data.windows(4).any(|w| w == b"avc1" || w == b"avc3") {
        Some("h264".to_string())
    } else if data.windows(4).any(|w| w == b"av01") {
        Some("av1".to_string())
    } else {
        None
    }
}

/// `--worker=media-probe` 模式处理器。
#[derive(Debug, Default)]
pub struct MediaProbeHandler;

impl WorkerHandler for MediaProbeHandler {
    fn mode(&self) -> WorkerMode {
        WorkerMode::MediaProbe
    }

    fn name(&self) -> &'static str {
        "media_probe_worker"
    }

    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        let Some(job_path) = ctx.args.job_file.as_deref() else {
            return Err(WorkerError::MissingRequiredArg("--job"));
        };
        let raw_job = fs::read_to_string(job_path)
            .map_err(|e| WorkerError::InvalidJob(format!("read media-probe job failed: {e}")))?;
        let req: MediaProbeRequest = serde_json::from_str(&raw_job)
            .map_err(|e| WorkerError::InvalidJob(format!("parse media-probe job failed: {e}")))?;
        if req.input_path.trim().is_empty() || req.output_path.trim().is_empty() {
            return Err(WorkerError::InvalidJob(
                "inputPath and outputPath must be non-empty".to_string(),
            ));
        }

        let result = probe_media_file_metadata(Path::new(&req.input_path));
        let json_out = serde_json::to_string_pretty(&result)
            .map_err(|e| WorkerError::ExecutionFailed(e.to_string()))?;
        atomic_write_str(Path::new(&req.output_path), &json_out)
            .map_err(|e| WorkerError::Io(format!("write probe output failed: {e}")))?;

        t3k_info!(
            "MediaProbeHandler: 探测完成 input={} ok={} {}x{} codec={}",
            req.input_path,
            result.ok,
            result.width,
            result.height,
            result.video_codec
        );
        Ok(if result.ok { 0 } else { 1 })
    }
}
