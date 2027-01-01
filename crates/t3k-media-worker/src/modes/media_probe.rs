//! `--worker=media-probe` 视频元数据探测隔离处理器。
//!
//! 职责：
//! 1. 读取 `--job=<json>` (`MediaProbeRequest`)；
//! 2. 零外部依赖原生容器头快速解析（支持 RIFF/WAVE `.wav`、GIF89a/GIF87a、
//!    MP4/MOV ISO-BMFF `ftyp`/`mvhd`/`tkhd`、WebM/Matroska EBML、PNG 头部），
//!    并在部署了 FFmpeg DLL 时按需动态增强校验；
//! 3. 原子写入 `MediaProbeResult` JSON 到目标 `outputPath`。

use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use t3k_capture_record::{FfmpegDynamicApi, MediaProbeRequest, MediaProbeResult};
use t3k_logging::t3k_info;
use t3k_system::atomic_write_str;

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};

const HEAD_PROBE_BYTES: usize = 256 * 1024;
const MAX_GIF_FULL_READ_BYTES: u64 = 64 * 1024 * 1024;
const MAX_MP4_MOOV_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
struct WavFmtInfo {
    format_tag: u16,
    channels: u16,
    sample_rate: u32,
    avg_bytes_per_sec: u32,
    #[allow(dead_code)]
    bits_per_sample: u16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WavProbeInfo {
    fmt: Option<WavFmtInfo>,
    data_bytes: Option<u64>,
}

/// 纯 Rust 零依赖媒体容器元数据探测器（支持 WAV / GIF / MP4 / MOV / WebM / PNG）。
pub fn probe_media_file_metadata(input_path: &Path) -> MediaProbeResult {
    let mut res = MediaProbeResult::default();
    let Ok(meta) = fs::metadata(input_path) else {
        return res;
    };
    let file_len = meta.len();
    if !meta.is_file() || file_len == 0 {
        return res;
    }

    let Ok(mut file) = File::open(input_path) else {
        return res;
    };
    let head_cap = file_len.min(HEAD_PROBE_BYTES as u64) as usize;
    let mut head = Vec::with_capacity(head_cap);
    if file
        .by_ref()
        .take(head_cap as u64)
        .read_to_end(&mut head)
        .is_err()
    {
        return res;
    }

    // 1. RIFF / WAVE (.wav)
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        let wav_info = if file_len <= head.len() as u64 {
            let mut cursor = Cursor::new(head.as_slice());
            parse_wav_from_reader(&mut cursor, file_len)
        } else {
            parse_wav_from_reader(&mut file, file_len)
        };
        if let Some(info) = wav_info {
            res.ok = true;
            res.container_format = "wav".to_string();
            if let Some(fmt) = info.fmt {
                res.audio_codec = wav_codec_name(fmt.format_tag);
                res.audio_channels = fmt.channels as u32;
                res.audio_sample_rate = fmt.sample_rate;
                let data_bytes = info.data_bytes.unwrap_or(0);
                if fmt.avg_bytes_per_sec > 0 && data_bytes > 0 {
                    let raw_dur = (data_bytes as f64) / (fmt.avg_bytes_per_sec as f64);
                    res.duration_sec = (raw_dur * 100.0).round() / 100.0;
                    res.bitrate_kbps =
                        (((fmt.avg_bytes_per_sec as f64) * 8.0) / 1000.0).round() as u64;
                }
            }
            return res;
        }
    }

    // 2. GIF89a / GIF87a
    if head.len() >= 10 && (head.starts_with(b"GIF89a") || head.starts_with(b"GIF87a")) {
        let w = u16::from_le_bytes([head[6], head[7]]) as u32;
        let h = u16::from_le_bytes([head[8], head[9]]) as u32;
        res.ok = w > 0 && h > 0;
        res.width = w;
        res.height = h;
        res.container_format = "gif".to_string();
        res.video_codec = "gif".to_string();
        let scan_buf: Cow<'_, [u8]> =
            if file_len <= head.len() as u64 || file_len > MAX_GIF_FULL_READ_BYTES {
                Cow::Borrowed(&head)
            } else {
                read_bounded_from_start(&mut file, file_len)
                    .map(Cow::Owned)
                    .unwrap_or(Cow::Borrowed(&head))
            };
        let (frame_count, total_cs) = scan_gif_frames_and_duration_cs(&scan_buf);
        if total_cs > 0 {
            res.duration_sec = ((total_cs as f64) / 100.0 * 100.0).round() / 100.0;
            if frame_count > 0 {
                res.fps = (((frame_count as f64) / res.duration_sec) * 100.0).round() / 100.0;
            }
            res.bitrate_kbps = (((file_len as f64) * 8.0 / res.duration_sec) / 1000.0).round() as u64;
        }
        return res;
    }

    // 3. ISO-BMFF MP4 / MOV (`ftyp` box)
    if head.len() >= 12 && &head[4..8] == b"ftyp" {
        let major_brand = String::from_utf8_lossy(&head[8..12]).trim().to_string();
        res.ok = true;
        res.container_format = if major_brand.starts_with("qt") {
            "mov".to_string()
        } else {
            "mp4".to_string()
        };
        let moov_buf: Cow<'_, [u8]> =
            if file_len <= head.len() as u64 || find_box_payload(&head, b"moov").is_some() {
                Cow::Borrowed(&head)
            } else {
                read_mp4_moov_box(&mut file, file_len)
                    .map(Cow::Owned)
                    .unwrap_or(Cow::Borrowed(&head))
            };
        res.video_codec = detect_mp4_video_codec(&moov_buf).unwrap_or_else(|| "h264".to_string());
        if let Some(dur) = parse_mp4_mvhd_duration_sec(&moov_buf) {
            res.duration_sec = (dur * 100.0).round() / 100.0;
            if dur > 0.0 {
                res.bitrate_kbps = (((file_len as f64) * 8.0 / dur) / 1000.0).round() as u64;
            }
        }
        if let Some((w, h)) = parse_mp4_tkhd_dimensions(&moov_buf) {
            res.width = w;
            res.height = h;
        }
        return res;
    }

    // 4. WebM / Matroska (EBML 魔数 0x1A 0x45 0xDF 0xA3)
    if head.len() >= 4 && head[0..4] == [0x1A, 0x45, 0xDF, 0xA3] {
        res.ok = true;
        res.container_format = "webm".to_string();
        res.video_codec = "vp9".to_string();
        return res;
    }

    // 5. PNG (方便单图快速识别)
    if head.len() >= 24 && &head[0..8] == b"\x89PNG\r\n\x1a\n" && &head[12..16] == b"IHDR" {
        res.ok = true;
        res.container_format = "png".to_string();
        res.video_codec = "png".to_string();
        res.width = u32::from_be_bytes([head[16], head[17], head[18], head[19]]);
        res.height = u32::from_be_bytes([head[20], head[21], head[22], head[23]]);
        return res;
    }

    // 6. 若系统部署了动态 FFmpeg 库，尝试兜底识别其他容器（AVI/MKV/FLV 等）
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

fn wav_codec_name(format_tag: u16) -> String {
    match format_tag {
        1 => "pcm".to_string(),
        3 => "ieee_float".to_string(),
        6 => "alaw".to_string(),
        7 => "mulaw".to_string(),
        0xFFFE => "extensible".to_string(),
        other => format!("wav_audio_0x{other:04X}"),
    }
}

fn parse_wav_from_reader<R: Read + Seek>(reader: &mut R, total_len: u64) -> Option<WavProbeInfo> {
    if total_len < 12 {
        return None;
    }
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut riff_hdr = [0u8; 12];
    reader.read_exact(&mut riff_hdr).ok()?;
    if &riff_hdr[0..4] != b"RIFF" || &riff_hdr[8..12] != b"WAVE" {
        return None;
    }

    let mut info = WavProbeInfo {
        fmt: None,
        data_bytes: None,
    };

    let mut pos: u64 = 12;
    while let Some(hdr_end) = pos.checked_add(8) {
        if hdr_end > total_len {
            break;
        }
        if reader.seek(SeekFrom::Start(pos)).is_err() {
            break;
        }
        let mut chunk_hdr = [0u8; 8];
        if reader.read_exact(&mut chunk_hdr).is_err() {
            break;
        }
        let chunk_id = [chunk_hdr[0], chunk_hdr[1], chunk_hdr[2], chunk_hdr[3]];
        let chunk_size =
            u32::from_le_bytes([chunk_hdr[4], chunk_hdr[5], chunk_hdr[6], chunk_hdr[7]]) as u64;
        let payload_start = hdr_end;
        let avail = total_len.saturating_sub(payload_start);

        if chunk_id == *b"fmt " {
            if chunk_size >= 16 && avail >= 16 {
                let mut fmt_buf = [0u8; 16];
                if reader.read_exact(&mut fmt_buf).is_ok() {
                    info.fmt = Some(WavFmtInfo {
                        format_tag: u16::from_le_bytes([fmt_buf[0], fmt_buf[1]]),
                        channels: u16::from_le_bytes([fmt_buf[2], fmt_buf[3]]),
                        sample_rate: u32::from_le_bytes([
                            fmt_buf[4], fmt_buf[5], fmt_buf[6], fmt_buf[7],
                        ]),
                        avg_bytes_per_sec: u32::from_le_bytes([
                            fmt_buf[8], fmt_buf[9], fmt_buf[10], fmt_buf[11],
                        ]),
                        bits_per_sample: u16::from_le_bytes([fmt_buf[14], fmt_buf[15]]),
                    });
                }
            }
        } else if chunk_id == *b"data" && info.data_bytes.is_none() {
            info.data_bytes = Some(chunk_size.min(avail));
        }

        if info.fmt.is_some() && info.data_bytes.is_some() {
            break;
        }

        let Some(padded_size) = chunk_size.checked_add(chunk_size & 1) else {
            break;
        };
        let Some(next_pos) = payload_start.checked_add(padded_size) else {
            break;
        };
        if next_pos > total_len {
            break;
        }
        pos = next_pos;
    }

    Some(info)
}

fn read_bounded_from_start(file: &mut File, limit: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(0)).ok()?;
    let mut buf = Vec::with_capacity(limit as usize);
    file.by_ref().take(limit).read_to_end(&mut buf).ok()?;
    Some(buf)
}

fn read_mp4_moov_box(file: &mut File, file_len: u64) -> Option<Vec<u8>> {
    let mut pos = 0u64;
    while let Some(hdr_end) = pos.checked_add(8) {
        if hdr_end > file_len {
            break;
        }
        file.seek(SeekFrom::Start(pos)).ok()?;
        let mut hdr = [0u8; 8];
        file.read_exact(&mut hdr).ok()?;
        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
        let fourcc = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let (header_len, box_size) = if size32 == 0 {
            (8u64, file_len.saturating_sub(pos))
        } else if size32 == 1 {
            if pos.checked_add(16).is_none_or(|e| e > file_len) {
                break;
            }
            let mut ext = [0u8; 8];
            file.read_exact(&mut ext).ok()?;
            (16u64, u64::from_be_bytes(ext))
        } else {
            (8u64, size32)
        };
        if box_size < header_len {
            break;
        }
        let Some(box_end) = pos.checked_add(box_size) else {
            break;
        };
        if box_end > file_len {
            break;
        }
        if fourcc == *b"moov" {
            let payload_len = box_size - header_len;
            if payload_len > MAX_MP4_MOOV_BYTES {
                return None;
            }
            let mut payload = vec![0u8; payload_len as usize];
            file.read_exact(&mut payload).ok()?;
            return Some(payload);
        }
        pos = box_end;
    }
    None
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
            "MediaProbeHandler: 探测完成 input={} ok={} {}x{} video={} audio={} container={}",
            req.input_path,
            result.ok,
            result.width,
            result.height,
            result.video_codec,
            result.audio_codec,
            result.container_format
        );
        Ok(if result.ok { 0 } else { 1 })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::build_worker_context;
    use crate::cli::WorkerCliArgs;

    fn unique_test_dir(prefix: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "t3k_media_probe_{prefix}_{}_{}",
            std::process::id(),
            n
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn make_riff_chunk(id: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(8 + payload.len() + (payload.len() & 1));
        out.extend_from_slice(id);
        out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        out.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            out.push(0);
        }
        out
    }

    fn make_fmt_payload(
        format_tag: u16,
        channels: u16,
        sample_rate: u32,
        avg_bytes_per_sec: u32,
        block_align: u16,
        bits_per_sample: u16,
    ) -> Vec<u8> {
        let mut p = Vec::with_capacity(16);
        p.extend_from_slice(&format_tag.to_le_bytes());
        p.extend_from_slice(&channels.to_le_bytes());
        p.extend_from_slice(&sample_rate.to_le_bytes());
        p.extend_from_slice(&avg_bytes_per_sec.to_le_bytes());
        p.extend_from_slice(&block_align.to_le_bytes());
        p.extend_from_slice(&bits_per_sample.to_le_bytes());
        p
    }

    fn wrap_wave_riff(chunks: &[&[u8]]) -> Vec<u8> {
        let body_len: usize = chunks.iter().map(|c| c.len()).sum();
        let riff_size = (4 + body_len) as u32;
        let mut out = Vec::with_capacity(12 + body_len);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&riff_size.to_le_bytes());
        out.extend_from_slice(b"WAVE");
        for chunk in chunks {
            out.extend_from_slice(chunk);
        }
        out
    }

    #[test]
    fn wav_standard_pcm_and_codecs_parse_correctly() {
        let dir = unique_test_dir("pcm");
        let wav_path = dir.join("standard_pcm.wav");

        // 2ch, 44100 Hz, 16-bit PCM -> avg_bytes_per_sec = 176400, 1.00s -> 176400 bytes
        let fmt = make_riff_chunk(b"fmt ", &make_fmt_payload(1, 2, 44_100, 176_400, 4, 16));
        let data = make_riff_chunk(b"data", &vec![0u8; 176_400]);
        let wav = wrap_wave_riff(&[&fmt, &data]);
        fs::write(&wav_path, &wav).unwrap();

        let res = probe_media_file_metadata(&wav_path);
        assert!(res.ok);
        assert_eq!(res.container_format, "wav");
        assert_eq!(res.audio_codec, "pcm");
        assert_eq!(res.audio_channels, 2);
        assert_eq!(res.audio_sample_rate, 44_100);
        assert!((res.duration_sec - 1.0).abs() < 1e-6);
        assert_eq!(res.bitrate_kbps, 1411);

        // 验证 format_tag 映射与 data 在 fmt 之前的乱序布局
        let cases = [
            (3u16, "ieee_float"),
            (6u16, "alaw"),
            (7u16, "mulaw"),
            (0xFFFEu16, "extensible"),
            (0x0011u16, "wav_audio_0x0011"),
        ];
        for (tag, expected_codec) in cases {
            let data_first = make_riff_chunk(b"data", &vec![0u8; 96_000]);
            let fmt_after = make_riff_chunk(b"fmt ", &make_fmt_payload(tag, 1, 48_000, 96_000, 2, 16));
            let bytes = wrap_wave_riff(&[&data_first, &fmt_after]);
            let mut cur = Cursor::new(bytes.as_slice());
            let parsed = parse_wav_from_reader(&mut cur, bytes.len() as u64).unwrap();
            let fmt_info = parsed.fmt.unwrap();
            assert_eq!(wav_codec_name(fmt_info.format_tag), expected_codec);
            assert_eq!(fmt_info.bits_per_sample, 16);
            assert_eq!(parsed.data_bytes, Some(96_000));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wav_with_odd_padded_junk_and_list_chunks_before_fmt_parses_correctly() {
        let dir = unique_test_dir("odd_junk");
        let wav_path = dir.join("odd_junk.wav");

        // 奇数长度 JUNK (5B -> padded 6B) 与 LIST (11B -> padded 12B) 置于 fmt 之前
        let junk = make_riff_chunk(b"JUNK", b"12345");
        let list = make_riff_chunk(b"LIST", b"INFOICMTabc");
        let fmt = make_riff_chunk(b"fmt ", &make_fmt_payload(1, 1, 48_000, 96_000, 2, 16));
        // 2.555 秒 -> 245280 bytes, 四舍五入保留 2 位小数 = 2.56
        let data = make_riff_chunk(b"data", &vec![0u8; 245_280]);
        let wav = wrap_wave_riff(&[&junk, &list, &fmt, &data]);
        assert!(wav.len() > HEAD_PROBE_BYTES || wav.len() > 240_000);
        fs::write(&wav_path, &wav).unwrap();

        let res = probe_media_file_metadata(&wav_path);
        assert!(res.ok);
        assert_eq!(res.container_format, "wav");
        assert_eq!(res.audio_codec, "pcm");
        assert_eq!(res.audio_channels, 1);
        assert_eq!(res.audio_sample_rate, 48_000);
        assert!((res.duration_sec - 2.56).abs() < 1e-6);
        assert_eq!(res.bitrate_kbps, 768);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wav_large_file_beyond_head_cap_streams_safely() {
        let dir = unique_test_dir("large_wav");
        let wav_path = dir.join("large_300k.wav");

        // 前置 270 KiB JUNK 超过 HEAD_PROBE_BYTES (256 KiB)，验证 File Seek 分支能找到后续 fmt + data
        let junk = make_riff_chunk(b"JUNK", &vec![0xAAu8; 270 * 1024 + 3]);
        let fmt = make_riff_chunk(b"fmt ", &make_fmt_payload(3, 2, 48_000, 384_000, 8, 32));
        let data = make_riff_chunk(b"data", &vec![0u8; 192_000]);
        let wav = wrap_wave_riff(&[&junk, &fmt, &data]);
        fs::write(&wav_path, &wav).unwrap();

        let res = probe_media_file_metadata(&wav_path);
        assert!(res.ok);
        assert_eq!(res.container_format, "wav");
        assert_eq!(res.audio_codec, "ieee_float");
        assert_eq!(res.audio_channels, 2);
        assert_eq!(res.audio_sample_rate, 48_000);
        assert!((res.duration_sec - 0.5).abs() < 1e-6);
        assert_eq!(res.bitrate_kbps, 3072);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wav_truncated_malformed_and_oversized_chunk_guards_against_oob_and_loops() {
        // 1. 截断 RIFF 头 (< 12B)
        let truncated_hdr = b"RIFF\x24\x00\x00\x00WA";
        let mut cur1 = Cursor::new(truncated_hdr.as_slice());
        assert!(parse_wav_from_reader(&mut cur1, truncated_hdr.len() as u64).is_none());

        // 2. 非 WAVE RIFF (例如 AVI)
        let avi_hdr = b"RIFF\x24\x00\x00\x00AVI ";
        let mut cur2 = Cursor::new(avi_hdr.as_slice());
        assert!(parse_wav_from_reader(&mut cur2, avi_hdr.len() as u64).is_none());

        // 3. 超大 chunk_size = u32::MAX (防死循环与越界)
        let mut oversized = Vec::new();
        oversized.extend_from_slice(b"RIFF");
        oversized.extend_from_slice(&u32::MAX.to_le_bytes());
        oversized.extend_from_slice(b"WAVE");
        oversized.extend_from_slice(b"JUNK");
        oversized.extend_from_slice(&u32::MAX.to_le_bytes());
        oversized.extend_from_slice(&[0u8; 16]);
        let mut cur3 = Cursor::new(oversized.as_slice());
        let parsed3 = parse_wav_from_reader(&mut cur3, oversized.len() as u64).unwrap();
        assert!(parsed3.fmt.is_none());
        assert!(parsed3.data_bytes.is_none());

        // 4. fmt chunk 声明 16B 但实际文件截断到只剩 6B
        let mut trunc_fmt = Vec::new();
        trunc_fmt.extend_from_slice(b"RIFF");
        trunc_fmt.extend_from_slice(&32u32.to_le_bytes());
        trunc_fmt.extend_from_slice(b"WAVE");
        trunc_fmt.extend_from_slice(b"fmt ");
        trunc_fmt.extend_from_slice(&16u32.to_le_bytes());
        trunc_fmt.extend_from_slice(&[1, 0, 2, 0, 0x44, 0xAC]);
        let mut cur4 = Cursor::new(trunc_fmt.as_slice());
        let parsed4 = parse_wav_from_reader(&mut cur4, trunc_fmt.len() as u64).unwrap();
        assert!(parsed4.fmt.is_none());

        // 5. 畸形 data chunk_size = u32::MAX 时钳位到可用字节而非溢出
        let fmt = make_riff_chunk(b"fmt ", &make_fmt_payload(1, 2, 44_100, 176_400, 4, 16));
        let mut bad_data = Vec::new();
        bad_data.extend_from_slice(&fmt);
        bad_data.extend_from_slice(b"data");
        bad_data.extend_from_slice(&u32::MAX.to_le_bytes());
        bad_data.extend_from_slice(&[0u8; 32]);
        let wav_bad_data = wrap_wave_riff(&[&bad_data]);
        let mut cur5 = Cursor::new(wav_bad_data.as_slice());
        let parsed5 = parse_wav_from_reader(&mut cur5, wav_bad_data.len() as u64).unwrap();
        assert!(parsed5.fmt.is_some());
        assert_eq!(parsed5.data_bytes, Some(32));
    }

    #[test]
    fn media_probe_handler_run_writes_wav_json_and_returns_zero() {
        let dir = unique_test_dir("handler_run");
        let wav_path = dir.join("alarm_sample.wav");
        let job_path = dir.join("job.json");
        let out_path = dir.join("out.json");

        let fmt = make_riff_chunk(b"fmt ", &make_fmt_payload(1, 2, 22_050, 88_200, 4, 16));
        let data = make_riff_chunk(b"data", &vec![0u8; 44_100]);
        let wav = wrap_wave_riff(&[&fmt, &data]);
        fs::write(&wav_path, &wav).unwrap();

        let req = MediaProbeRequest {
            input_path: wav_path.to_string_lossy().into_owned(),
            output_path: out_path.to_string_lossy().into_owned(),
            max_frames: 1,
            max_thumb_width: 240,
        };
        fs::write(&job_path, serde_json::to_string(&req).unwrap()).unwrap();

        let ctx = build_worker_context(WorkerCliArgs {
            mode: WorkerMode::MediaProbe,
            pipe_name: None,
            parent_pid: None,
            job_file: Some(job_path),
            cancel_event_name: None,
            idle_seconds: None,
            trace_id: None,
            namespace: None,
        });
        let exit_code = MediaProbeHandler.run(&ctx).expect("run MediaProbeHandler");
        assert_eq!(exit_code, 0);

        let parsed: MediaProbeResult =
            serde_json::from_str(&fs::read_to_string(&out_path).unwrap()).unwrap();
        assert!(parsed.ok);
        assert_eq!(parsed.container_format, "wav");
        assert_eq!(parsed.audio_codec, "pcm");
        assert_eq!(parsed.audio_channels, 2);
        assert_eq!(parsed.audio_sample_rate, 22_050);
        assert!((parsed.duration_sec - 0.5).abs() < 1e-6);
        assert_eq!(parsed.bitrate_kbps, 706);

        let _ = fs::remove_dir_all(&dir);
    }
}
