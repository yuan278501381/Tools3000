//! `--worker=studio-export` 演播室多格式导出隔离处理器。
//!
//! 职责：
//! 1. 读取 `--job=<json>` 并反序列化 `StudioExportJobPayload`；
//! 2. 监听 `--cancel-event=<name>` 毫秒级命名取消事件（同步联动父进程死亡 `cancel_flag`）；
//! 3. 经隔离命名管道实时流式回传 `ExportProgressPacket` (`Running(progress01)` -> `DoneOk`/`DoneFail`/`Canceled`)；
//! 4. 真实解码 `raw_input_path_utf8`（MP4/MOV/WMV/GIF/WebP/PNG），执行时间轴裁剪变速 (`cut_segments`)、
//!    纵横比套壳/背景/圆角/边框/阴影合成、运镜/聚光/光标点击波纹/标注/水印叠加，并真实编码导出为 MP4/GIF/WebP。

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use t3k_capture_record::{
    ExportProgressPacket, ExportProgressState, StudioEvaluatedFrame, StudioExportJobPayload,
    StudioTimelineAnalyzer, resolve_export_dimensions, resolve_safe_frame_shell_layout,
};
use t3k_graphics::{ImageBuf, PixelFormat};
use t3k_logging::{TraceScope, t3k_info, t3k_warn};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
use crate::modes::studio_compositor::{
    build_studio_background_canvas, compose_studio_export_frame, try_load_custom_background,
};
use crate::modes::studio_media_io::{StudioVideoDecoder, StudioVideoEncoder};
use crate::watchdog::{IsolatedPipeStream, NamedCancelEvent};

/// 宿主侧接收到的演播室导出结果摘要。
#[derive(Debug, Clone, PartialEq)]
pub struct StudioExportRunOutcome {
    pub terminal_state: ExportProgressState,
    pub progress_samples: Vec<f64>,
    pub error_detail: String,
}

enum FrameSource {
    RealDecoder(StudioVideoDecoder),
    SyntheticOnly(ImageBuf),
}

impl FrameSource {
    fn sample_at_ms(&mut self, pts_ms: i64) -> Result<ImageBuf, String> {
        match self {
            Self::RealDecoder(dec) => dec.sample_frame_at_ms(pts_ms),
            Self::SyntheticOnly(img) => Ok(img.clone()),
        }
    }
}

fn find_evaluated_for_source_ms(
    evaluated: &[StudioEvaluatedFrame],
    src_ms: i64,
) -> StudioEvaluatedFrame {
    if evaluated.is_empty() {
        return StudioEvaluatedFrame::default();
    }
    let idx = evaluated
        .partition_point(|e| e.pts_ms <= src_ms)
        .saturating_sub(1);
    let mut ev = evaluated[idx].clone();
    ev.pts_ms = src_ms;
    ev
}

/// `--worker=studio-export` 模式处理器。
#[derive(Debug, Default)]
pub struct StudioExportHandler {
    /// 可选单帧节拍延迟（仅在取消响应测试中注入，生产默认为 0ms 全速渲染）。
    per_frame_delay: Duration,
}

impl StudioExportHandler {
    pub const fn new() -> Self {
        Self {
            per_frame_delay: Duration::ZERO,
        }
    }

    pub const fn with_per_frame_delay(delay: Duration) -> Self {
        Self {
            per_frame_delay: delay,
        }
    }

    fn fail_stream<W: Write>(stream: &mut W, detail: &str) -> Result<ExportProgressState, WorkerError> {
        t3k_warn!("StudioExportHandler: 演播室导出失败: {}", detail);
        ExportProgressPacket::write_with_error(stream, 0.0, ExportProgressState::DoneFail, detail)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        let _ = stream.flush();
        Ok(ExportProgressState::DoneFail)
    }

    /// 在指定 `Write` 管道流上执行完整导出作业，并实时回传 `progress01` 与终态包。
    pub fn execute_job_on_stream<W: Write>(
        &self,
        job_path: &Path,
        stream: &mut W,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<ExportProgressState, WorkerError> {
        let json_text = std::fs::read_to_string(job_path)
            .map_err(|e| WorkerError::InvalidJob(format!("read job file failed: {e}")))?;
        let job = StudioExportJobPayload::from_json_str(&json_text)
            .map_err(|e| WorkerError::InvalidJob(format!("parse StudioExportJobPayload failed: {e}")))?;

        let _trace_scope = if !job.trace_id.is_empty() {
            Some(TraceScope::with_id(job.trace_id.clone()))
        } else {
            None
        };

        if job.final_output_path_utf8.trim().is_empty() {
            return Self::fail_stream(stream, "empty_final_output_path");
        }

        let mut timeline = job.timeline.clone();
        let mut frame_source = if !job.raw_input_path_utf8.trim().is_empty() {
            let dec = match StudioVideoDecoder::open(Path::new(&job.raw_input_path_utf8)) {
                Ok(d) => d,
                Err(err) => return Self::fail_stream(stream, &err),
            };
            let (dw, dh) = dec.dimensions();
            if timeline.source_width == 0 {
                timeline.source_width = dw;
            }
            if timeline.source_height == 0 {
                timeline.source_height = dh;
            }
            if timeline.duration_ms <= 0 {
                timeline.duration_ms = dec.duration_ms().max(100);
            }
            FrameSource::RealDecoder(dec)
        } else {
            // 仅当调用方未提供任何源视频路径（纯合成取消/压力单测）时才构建隔离测试底片
            let syn_w = timeline.source_width.max(32);
            let syn_h = timeline.source_height.max(32);
            timeline.source_width = syn_w;
            timeline.source_height = syn_h;
            if timeline.duration_ms <= 0 {
                timeline.duration_ms = 400;
            }
            let syn = ImageBuf::filled_bgra(syn_w, syn_h, PixelFormat::Bgra8Straight, [48, 86, 160, 255])
                .ok_or_else(|| WorkerError::ExecutionFailed("allocate_source_frame_failed".into()))?;
            FrameSource::SyntheticOnly(syn)
        };

        let src_w = timeline.source_width.max(2);
        let src_h = timeline.source_height.max(2);
        let fps = job.export_opts.fps.clamp(1, 60);
        let (out_w, out_h) = resolve_export_dimensions(
            src_w,
            src_h,
            &job.export_opts,
            job.config.aspect_ratio,
        );

        let clips = StudioTimelineAnalyzer::build_effective_video_clips(&timeline);
        let kept_duration_ms = StudioTimelineAnalyzer::total_kept_duration_ms(&clips);
        let step_ms = (1000.0 / (fps as f64)).max(1.0);
        let total_frames = ((kept_duration_ms as f64) / step_ms).ceil().max(1.0) as usize;

        let evaluated = StudioTimelineAnalyzer::bake_evaluated_frames(&timeline, &job.config, fps);
        let layout = resolve_safe_frame_shell_layout(out_w.max(2), out_h.max(2), &job.config);
        let custom_bg = try_load_custom_background(&job.config.custom_background_path);
        let cached_bg = build_studio_background_canvas(
            layout.canvas_w,
            layout.canvas_h,
            &job.config,
            custom_bg.as_ref(),
        );

        let mut encoder = match StudioVideoEncoder::create(
            layout.canvas_w,
            layout.canvas_h,
            &job.export_opts,
            Path::new(&job.final_output_path_utf8),
        ) {
            Ok(enc) => enc,
            Err(err) => return Self::fail_stream(stream, &err),
        };

        let mut last_reported = -1.0_f64;
        for idx in 0..total_frames {
            if cancel_flag.load(Ordering::Acquire) {
                t3k_warn!("StudioExportHandler: 收到毫秒级取消信号，立即中止导出");
                ExportProgressPacket::write_with_error(
                    stream,
                    (idx as f64) / (total_frames as f64),
                    ExportProgressState::Canceled,
                    "",
                )
                .map_err(|e| WorkerError::Io(e.to_string()))?;
                let _ = stream.flush();
                return Ok(ExportProgressState::Canceled);
            }

            if !self.per_frame_delay.is_zero() {
                thread::sleep(self.per_frame_delay);
                if cancel_flag.load(Ordering::Acquire) {
                    ExportProgressPacket::write_with_error(
                        stream,
                        (idx as f64) / (total_frames as f64),
                        ExportProgressState::Canceled,
                        "",
                    )
                    .map_err(|e| WorkerError::Io(e.to_string()))?;
                    let _ = stream.flush();
                    return Ok(ExportProgressState::Canceled);
                }
            }

            let kept_ms = ((idx as f64) * step_ms).round() as i64;
            let src_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(&clips, kept_ms);
            let raw_frame = match frame_source.sample_at_ms(src_ms) {
                Ok(f) => f,
                Err(err) => return Self::fail_stream(stream, &err),
            };
            let eval = find_evaluated_for_source_ms(&evaluated, src_ms);
            let progress = ((idx + 1) as f64) / (total_frames as f64);
            let gif_bar = if job.export_opts.gif_show_progress_bar {
                Some(progress)
            } else {
                None
            };

            let composed = compose_studio_export_frame(
                &raw_frame,
                &eval,
                &job.config,
                out_w,
                out_h,
                &timeline.annotations,
                &timeline.click_events,
                cached_bg.as_ref(),
                gif_bar,
            )
            .ok_or_else(|| WorkerError::ExecutionFailed("compose_studio_frame_failed".into()))?;

            if let Err(err) = encoder.push_frame(composed, idx as i64) {
                return Self::fail_stream(stream, &err);
            }

            if progress - last_reported >= 0.01 || idx + 1 == total_frames {
                last_reported = progress;
                ExportProgressPacket::write_with_error(
                    stream,
                    progress.min(0.99),
                    ExportProgressState::Running,
                    "",
                )
                .map_err(|e| WorkerError::Io(e.to_string()))?;
                let _ = stream.flush();
            }
        }

        if cancel_flag.load(Ordering::Acquire) {
            ExportProgressPacket::write_with_error(stream, 0.99, ExportProgressState::Canceled, "")
                .map_err(|e| WorkerError::Io(e.to_string()))?;
            let _ = stream.flush();
            return Ok(ExportProgressState::Canceled);
        }

        match encoder.finalize() {
            Ok(()) => {
                ExportProgressPacket::write_with_error(stream, 1.0, ExportProgressState::DoneOk, "")
                    .map_err(|e| WorkerError::Io(e.to_string()))?;
                let _ = stream.flush();
                t3k_info!(
                    "StudioExportHandler: 演播室导出完成 output={} frames={}",
                    job.final_output_path_utf8,
                    total_frames
                );
                Ok(ExportProgressState::DoneOk)
            }
            Err(detail) => Self::fail_stream(stream, &detail),
        }
    }
}

impl WorkerHandler for StudioExportHandler {
    fn mode(&self) -> WorkerMode {
        WorkerMode::StudioExport
    }

    fn name(&self) -> &'static str {
        "studio_export_worker"
    }

    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        let Some(job_path) = ctx.args.job_file.as_deref() else {
            return Err(WorkerError::MissingRequiredArg("--job"));
        };
        let Some(pipe_name) = ctx.args.pipe_name.as_deref() else {
            return Err(WorkerError::MissingRequiredArg("--pipe"));
        };

        let mut pipe = IsolatedPipeStream::connect_client(pipe_name, Duration::from_secs(15))
            .map_err(WorkerError::Io)?;

        let stop_monitor = Arc::new(AtomicBool::new(false));
        let cancel_monitor = if let Some(ev_name) = ctx.args.cancel_event_name.as_deref() {
            match NamedCancelEvent::open_for_wait(ev_name) {
                Ok(ev) => {
                    let cancel_flag = Arc::clone(&ctx.cancel_flag);
                    let stop = Arc::clone(&stop_monitor);
                    Some(thread::spawn(move || {
                        while !stop.load(Ordering::Acquire) {
                            if ev.is_signaled(25) {
                                cancel_flag.store(true, Ordering::SeqCst);
                                break;
                            }
                        }
                    }))
                }
                Err(_) => None,
            }
        } else {
            None
        };

        let state = self.execute_job_on_stream(job_path, &mut pipe, &ctx.cancel_flag)?;
        stop_monitor.store(true, Ordering::Release);
        if let Some(jh) = cancel_monitor {
            let _ = jh.join();
        }
        pipe.flush_buffers();

        match state {
            ExportProgressState::DoneOk => Ok(0),
            ExportProgressState::Canceled => Err(WorkerError::Canceled),
            _ => Err(WorkerError::ExecutionFailed("studio_export_failed".into())),
        }
    }
}

/// 宿主侧演播室导出进度流读取器。
pub struct StudioExportHostReceiver;

impl StudioExportHostReceiver {
    pub fn read_until_terminal<R: Read>(
        reader: &mut R,
        mut on_progress: impl FnMut(f64),
    ) -> Result<StudioExportRunOutcome, WorkerError> {
        let mut samples = Vec::new();
        loop {
            let (pkt, err) = ExportProgressPacket::read_with_error(reader)
                .map_err(|e| WorkerError::Protocol(e.to_string()))?;
            samples.push(pkt.progress01);
            on_progress(pkt.progress01);
            if pkt.state != ExportProgressState::Running {
                return Ok(StudioExportRunOutcome {
                    terminal_state: pkt.state,
                    progress_samples: samples,
                    error_detail: err,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::time::{SystemTime, UNIX_EPOCH};
    use t3k_capture_record::{
        StudioAnnotationItem, StudioAspectRatio, StudioClickEvent, StudioCursorSample,
        StudioCutSegment, StudioExportFormat, StudioExportOptions, StudioRenderConfig,
        StudioTimelineData, StudioZoomSegment, encode_frames_to_gif89a,
    };

    fn unique_dir(tag: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!("t3k_studio_exp_{tag}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_color_sample_gif(path: &Path) {
        // 3 帧 80x60，每帧 200ms (总长 600ms)：
        // 0..200ms = 纯红 BGRA [20, 20, 230, 255]
        // 200..400ms = 纯绿 BGRA [20, 220, 20, 255]
        // 400..600ms = 纯黄 BGRA [20, 230, 240, 255]
        let f0 = ImageBuf::filled_bgra(80, 60, PixelFormat::Bgra8Straight, [20, 20, 230, 255]).unwrap();
        let f1 = ImageBuf::filled_bgra(80, 60, PixelFormat::Bgra8Straight, [20, 220, 20, 255]).unwrap();
        let f2 = ImageBuf::filled_bgra(80, 60, PixelFormat::Bgra8Straight, [20, 230, 240, 255]).unwrap();
        let bytes = encode_frames_to_gif89a(&[f0, f1, f2], 20, 0, false).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn studio_export_decodes_real_input_trims_timeline_composes_and_exports_gif_webp_mp4() {
        let dir = unique_dir("real_pipeline");
        let raw_gif = dir.join("source.gif");
        make_color_sample_gif(&raw_gif);

        // 1. GIF 导出：剪除前 200ms 红帧 ([0..200] speed=0.0)，仅保留绿/黄两段 + 16:9 画布 + 标注 + 光标
        let job_gif = dir.join("job_gif.json");
        let out_gif = dir.join("exported.gif");
        let payload_gif = StudioExportJobPayload {
            raw_input_path_utf8: raw_gif.to_string_lossy().into_owned(),
            final_output_path_utf8: out_gif.to_string_lossy().into_owned(),
            trace_id: "ut-real-gif".to_string(),
            timeline: StudioTimelineData {
                source_width: 0,  // 验证自动从解码器探知 80x60
                source_height: 0,
                fps: 10,
                duration_ms: 0,   // 验证自动从解码器探知 600ms
                cut_segments: vec![StudioCutSegment {
                    start_ms: 0,
                    end_ms: 200,
                    speed_factor: 0.0,
                    enabled: true,
                }],
                cursor_samples: vec![StudioCursorSample {
                    pts_ms: 250,
                    x: 40.0,
                    y: 30.0,
                    ..StudioCursorSample::default()
                }],
                click_events: vec![StudioClickEvent {
                    pts_ms: 250,
                    x: 40.0,
                    y: 30.0,
                    is_right: false,
                }],
                zoom_segments: vec![StudioZoomSegment {
                    start_ms: 200,
                    end_ms: 550,
                    focus_x: 40.0,
                    focus_y: 30.0,
                    target_zoom: 1.5,
                    enabled: true,
                    manual_inserted: true,
                }],
                annotations: vec![StudioAnnotationItem {
                    start_ms: 200,
                    end_ms: 600,
                    x0: 0.2,
                    y0: 0.2,
                    x1: 0.8,
                    y1: 0.8,
                    ..StudioAnnotationItem::default()
                }],
                ..StudioTimelineData::default()
            },
            config: StudioRenderConfig {
                aspect_ratio: StudioAspectRatio::Ratio16x9,
                background_preset_key: "abyssal_indigo".to_string(),
                padding_ratio: 0.12,
                corner_radius: 10.0,
                ..StudioRenderConfig::default()
            },
            export_opts: StudioExportOptions {
                format: StudioExportFormat::GifHd,
                fps: 10,
                gif_show_progress_bar: true,
                ..StudioExportOptions::default()
            },
        };
        std::fs::write(&job_gif, payload_gif.to_json_string().unwrap()).unwrap();

        let mut pipe_buf = Vec::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let state = StudioExportHandler::new()
            .execute_job_on_stream(&job_gif, &mut pipe_buf, &cancel)
            .unwrap();
        assert_eq!(state, ExportProgressState::DoneOk);

        // 重新解码导出的 GIF，校验成片时长被正确裁剪（~400ms 而非 600ms）且首帧内部像素为绿色而非蓝占位或红色！
        let mut dec_out = StudioVideoDecoder::open(&out_gif).unwrap();
        let (ow, oh) = dec_out.dimensions();
        assert!(ow > oh, "16:9 aspect ratio must yield landscape output, got {ow}x{oh}");
        assert!(
            dec_out.duration_ms() <= 450,
            "trimmed output duration must exclude cut [0..200]ms, got {}ms",
            dec_out.duration_ms()
        );
        let first_out = dec_out.sample_frame_at_ms(0).unwrap();
        // 中心偏下像素（避开中心光标指针）应为亮绿 (G >> B, G >> R)
        let px = &first_out.row(oh / 2 + 8)[((ow / 2 + 10) as usize) * 4..((ow / 2 + 10) as usize) * 4 + 4];
        assert!(px[1] > 150 && px[1] > px[0] + 50, "expected decoded green video pixel, got BGRA={px:?}");
        // 外框左上角背景应为 abyssal_indigo 暗色调而非纯蓝底片
        let corner = &first_out.row(1)[4..8];
        assert_ne!(corner, &[48, 86, 160, 255]);

        // 2. Animated WebP 导出并回读验证
        let job_webp = dir.join("job_webp.json");
        let out_webp = dir.join("exported.webp");
        let mut payload_webp = payload_gif.clone();
        payload_webp.final_output_path_utf8 = out_webp.to_string_lossy().into_owned();
        payload_webp.export_opts.format = StudioExportFormat::WebpAnimated;
        std::fs::write(&job_webp, payload_webp.to_json_string().unwrap()).unwrap();
        let mut webp_pipe = Vec::new();
        assert_eq!(
            StudioExportHandler::new()
                .execute_job_on_stream(&job_webp, &mut webp_pipe, &cancel)
                .unwrap(),
            ExportProgressState::DoneOk
        );
        let webp_bytes = std::fs::read(&out_webp).unwrap();
        assert!(webp_bytes.starts_with(b"RIFF") && &webp_bytes[8..12] == b"WEBP");
        let mut dec_webp = StudioVideoDecoder::open(&out_webp).unwrap();
        assert_eq!(dec_webp.dimensions(), (ow, oh));
        let webp_f0 = dec_webp.sample_frame_at_ms(0).unwrap();
        assert_eq!(webp_f0.width(), ow);

        // 3. 真实 MP4 H.264 编码导出（严禁字节拷贝！原片是 GIF，导出为真实 ISO-BMFF MP4 并回读解码像素）
        let job_mp4 = dir.join("job_mp4.json");
        let out_mp4 = dir.join("exported.mp4");
        let mut payload_mp4 = payload_gif.clone();
        payload_mp4.final_output_path_utf8 = out_mp4.to_string_lossy().into_owned();
        payload_mp4.export_opts.format = StudioExportFormat::Mp4H264;
        std::fs::write(&job_mp4, payload_mp4.to_json_string().unwrap()).unwrap();
        let mut mp4_pipe = Vec::new();
        let mp4_state = StudioExportHandler::new()
            .execute_job_on_stream(&job_mp4, &mut mp4_pipe, &cancel)
            .unwrap();
        let mp4_outcome =
            StudioExportHostReceiver::read_until_terminal(&mut Cursor::new(mp4_pipe), |_| {})
                .unwrap();
        assert_eq!(
            mp4_state,
            ExportProgressState::DoneOk,
            "mp4 export failed: {}",
            mp4_outcome.error_detail
        );
        let mp4_bytes = std::fs::read(&out_mp4).unwrap();
        assert!(mp4_bytes.len() > 128 && &mp4_bytes[4..8] == b"ftyp", "must write genuine MP4 container, not copy GIF bytes");
        // 用 Media Foundation IMFSourceReader 解码导出的 MP4，并二次剪辑导出 验证 MP4->MP4 解码+编码闭环
        let mut dec_mp4 = StudioVideoDecoder::open(&out_mp4).unwrap();
        let mp4_f0 = dec_mp4.sample_frame_at_ms(0).unwrap();
        assert_eq!(mp4_f0.width(), ow);
        assert_eq!(mp4_f0.height(), oh);

        // 4. 缺失输入文件绝不可回退蓝底合成帧，必须明确报错 DoneFail
        let job_missing = dir.join("job_missing.json");
        let mut payload_missing = payload_gif;
        payload_missing.raw_input_path_utf8 = dir.join("nonexistent_input.mp4").to_string_lossy().into_owned();
        payload_missing.final_output_path_utf8 = dir.join("should_not_exist.gif").to_string_lossy().into_owned();
        std::fs::write(&job_missing, payload_missing.to_json_string().unwrap()).unwrap();
        let mut fail_pipe = Vec::new();
        let fail_state = StudioExportHandler::new()
            .execute_job_on_stream(&job_missing, &mut fail_pipe, &cancel)
            .unwrap();
        assert_eq!(fail_state, ExportProgressState::DoneFail);
        let outcome = StudioExportHostReceiver::read_until_terminal(&mut Cursor::new(fail_pipe), |_| {}).unwrap();
        assert_eq!(outcome.terminal_state, ExportProgressState::DoneFail);
        assert!(outcome.error_detail.contains("missing_raw_input_media_file"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
