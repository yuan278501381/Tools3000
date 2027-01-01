//! `--worker=studio-export` 演播室多格式有声导出隔离处理器。
//!
//! 职责：
//! 1. 读取 `--job=<json>` 并反序列化 `StudioExportJobPayload`；
//! 2. 监听 `--cancel-event=<name>` 毫秒级命名取消事件（同步联动父进程死亡 `cancel_flag`）；
//! 3. 经隔离命名管道实时流式回传 `ExportProgressPacket` (`Running(progress01)` -> `DoneOk`/`DoneFail`/`Canceled`)；
//! 4. 真实解码 `raw_input_path_utf8` 视频与源音轨，执行时间轴裁剪变速 (`cut_segments`)、
//!    音频裁剪/逐段倍速重采样/增益/软限幅、49 款官方背景与全量标注/3D运镜/运动模糊/矢量光标合成，
//!    并按需导出 MP4(H.264/HEVC+AAC)、WebM(VP9+Opus)、GIF(HD/WeChat<=4.8MB)、Animated WebP，
//!    先写同目录 `.tmp` 临时文件再原子重命名（目标被占用时自动 `_1`/`_2` 救援落盘）。

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use t3k_capture_record::{
    ExportProgressPacket, ExportProgressState, StudioEvaluatedFrame, StudioExportFormat,
    StudioExportJobPayload, StudioExportQuality, StudioTimelineAnalyzer, StudioVideoClip,
    resolve_export_dimensions, resolve_safe_frame_shell_layout,
};
use t3k_graphics::{ImageBuf, PixelFormat};
use t3k_logging::{TraceScope, t3k_info, t3k_warn};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
use crate::modes::studio_audio_mux::{
    STUDIO_AUDIO_CHANNELS, STUDIO_AUDIO_SAMPLE_RATE, build_edited_audio_track,
    extract_source_audio_track,
};
use crate::modes::studio_compositor::{
    StudioCompositorMotionState, build_studio_background_canvas,
    compose_studio_export_frame_with_motion, try_load_custom_background,
};
use crate::modes::studio_media_io::{
    StudioVideoDecoder, StudioVideoEncoder, commit_temp_output_atomically_or_rescue,
    make_sibling_temp_path, write_gif_with_2pass_delta,
};
use crate::watchdog::{IsolatedPipeStream, NamedCancelEvent};

/// 微信聊天动图自动播放硬体积上限（4.8 MB = 4_800_000 字节）。
pub(crate) const WECHAT_GIF_MAX_BYTES: u64 = 4_800_000;
/// 微信聊天动图单次建议帧数安全上限（避免长片段超过微信帧数阈值）。
const WECHAT_GIF_MAX_FRAMES: usize = 260;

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

fn format_supports_audio(fmt: StudioExportFormat) -> bool {
    matches!(
        fmt,
        StudioExportFormat::Mp4H264 | StudioExportFormat::Mp4Hevc | StudioExportFormat::WebmVp9
    )
}

fn format_supports_srt_sidecar(fmt: StudioExportFormat) -> bool {
    format_supports_audio(fmt)
}

/// 判断两帧合成画面是否近乎静止（统一委派至 `t3k_graphics::ops::frames_nearly_identical_simd`，对齐单通道差 <= 2 且均值差 < 0.14）。
pub(crate) fn is_frame_nearly_identical(a: &ImageBuf, b: &ImageBuf) -> bool {
    t3k_graphics::ops::frames_nearly_identical_simd(a, b, 0.14)
}

/// 静态画面 VFR 抽帧去重状态机：
/// - 静止期间每 `max_static_skip_frames`（最长 2s）才编码一次；
/// - 当动作恢复前，先补落 `idx - 1` 静止锚帧，保证静止时长与运镜起手零偏移；
/// - 结束时固定冲刷 `deferred_tail` 尾帧，精确保留成片总时长。
pub(crate) struct StaticFrameVfrReducer {
    max_static_skip_frames: i64,
    last_encoded_frame: Option<ImageBuf>,
    last_encoded_pts: i64,
    deferred_tail: Option<(ImageBuf, i64)>,
}

impl StaticFrameVfrReducer {
    pub(crate) fn new(max_static_skip_frames: i64) -> Self {
        Self {
            max_static_skip_frames: max_static_skip_frames.max(1),
            last_encoded_frame: None,
            last_encoded_pts: -1,
            deferred_tail: None,
        }
    }

    /// 推入一帧合成结果，返回本次需要真正送入编码器的 `(frame, pts)` 列表（0..=2 帧）。
    pub(crate) fn feed(&mut self, frame: ImageBuf, pts: i64) -> Vec<(ImageBuf, i64)> {
        if self.max_static_skip_frames <= 1 {
            self.last_encoded_pts = pts;
            return vec![(frame, pts)];
        }
        if self.last_encoded_pts >= 0
            && (pts - self.last_encoded_pts) < self.max_static_skip_frames
            && self
                .last_encoded_frame
                .as_ref()
                .is_some_and(|prev| is_frame_nearly_identical(&frame, prev))
        {
            self.deferred_tail = Some((frame, pts));
            return Vec::new();
        }

        let mut out = Vec::with_capacity(2);
        if let Some((anchor, _)) = self.deferred_tail.take()
            && self.last_encoded_pts >= 0
            && (pts - self.last_encoded_pts) > 1
        {
            let anchor_pts = pts - 1;
            self.last_encoded_pts = anchor_pts;
            out.push((anchor, anchor_pts));
        }
        self.last_encoded_frame = Some(frame.clone());
        self.last_encoded_pts = pts;
        out.push((frame, pts));
        out
    }

    /// 冲刷末尾滞留的静止尾帧（保证总时长与尾帧 PTS 不丢失）。
    pub(crate) fn flush_tail(&mut self) -> Option<(ImageBuf, i64)> {
        self.deferred_tail.take().map(|(frame, pts)| {
            self.last_encoded_pts = pts;
            (frame, pts)
        })
    }
}

/// `--worker=studio-export` 模式处理器。
#[derive(Debug, Default)]
pub struct StudioExportHandler {
    /// 可选单帧节拍延迟（仅在取消响应测试中注入，生产默认为 0ms 全速渲染）。
    per_frame_delay: Duration,
    /// 可选微信 GIF 体积上限覆写（默认 `WECHAT_GIF_MAX_BYTES = 4_800_000`，仅单测用于快速验证压缩护栏）。
    wechat_gif_max_bytes: Option<u64>,
}

impl StudioExportHandler {
    pub const fn new() -> Self {
        Self {
            per_frame_delay: Duration::ZERO,
            wechat_gif_max_bytes: None,
        }
    }

    pub const fn with_per_frame_delay(delay: Duration) -> Self {
        Self {
            per_frame_delay: delay,
            wechat_gif_max_bytes: None,
        }
    }

    #[cfg(test)]
    pub(crate) const fn with_wechat_gif_budget_for_test(max_bytes: u64) -> Self {
        Self {
            per_frame_delay: Duration::ZERO,
            wechat_gif_max_bytes: Some(max_bytes),
        }
    }

    fn effective_wechat_gif_max_bytes(&self) -> u64 {
        self.wechat_gif_max_bytes.unwrap_or(WECHAT_GIF_MAX_BYTES)
    }

    fn fail_stream<W: Write>(
        stream: &mut W,
        detail: &str,
    ) -> Result<ExportProgressState, WorkerError> {
        t3k_warn!("StudioExportHandler: 演播室导出失败: {}", detail);
        ExportProgressPacket::write_with_error(stream, 0.0, ExportProgressState::DoneFail, detail)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        let _ = stream.flush();
        Ok(ExportProgressState::DoneFail)
    }

    fn cancel_stream<W: Write>(
        stream: &mut W,
        progress: f64,
    ) -> Result<ExportProgressState, WorkerError> {
        t3k_warn!("StudioExportHandler: 收到毫秒级取消信号，立即中止导出");
        ExportProgressPacket::write_with_error(
            stream,
            progress.clamp(0.0, 0.99),
            ExportProgressState::Canceled,
            "",
        )
        .map_err(|e| WorkerError::Io(e.to_string()))?;
        let _ = stream.flush();
        Ok(ExportProgressState::Canceled)
    }

    /// 渲染并编码微信动图（`GifWeChat`），内置 `<= 4.8 MB` 闭环自动步进降分辨率/降帧率/关抖动护栏。
    #[allow(clippy::too_many_arguments)]
    fn run_wechat_gif_export<W: Write>(
        &self,
        job: &StudioExportJobPayload,
        timeline: &t3k_capture_record::StudioTimelineData,
        clips: &[StudioVideoClip],
        kept_duration_ms: i64,
        frame_source: &mut FrameSource,
        custom_bg: Option<&ImageBuf>,
        initial_w: u32,
        initial_h: u32,
        stream: &mut W,
        cancel_flag: &Arc<AtomicBool>,
    ) -> Result<ExportProgressState, WorkerError> {
        let final_path = Path::new(&job.final_output_path_utf8);
        let temp_path = make_sibling_temp_path(final_path, "wechat_gif");
        let max_bytes = self.effective_wechat_gif_max_bytes();

        let dur_sec = ((kept_duration_ms as f64) / 1000.0).max(0.1);
        let max_safe_fps = ((WECHAT_GIF_MAX_FRAMES as f64) / dur_sec).floor() as u32;
        let mut cur_fps = job
            .export_opts
            .fps
            .clamp(5, 15)
            .min(max_safe_fps.clamp(5, 15));
        let mut cur_w = (initial_w & !1).max(16);
        let mut cur_h = (initial_h & !1).max(16);
        let mut enable_dither = job.export_opts.quality != StudioExportQuality::Compact;

        // 限制微信动图长边绝对 <= 800px
        let long_edge = cur_w.max(cur_h);
        if long_edge > 800 {
            let s = 800.0 / (long_edge as f64);
            cur_w = ((((cur_w as f64) * s).round() as u32) & !1).max(16);
            cur_h = ((((cur_h as f64) * s).round() as u32) & !1).max(16);
        }

        let mut last_reported = -1.0_f64;
        let mut actual_bytes = u64::MAX;
        let mut last_rendered_frames: Vec<ImageBuf> = Vec::new();
        let mut last_canvas_dims: (u32, u32) = (cur_w, cur_h);
        let mut last_delay_cs: u16 = 10;

        for attempt in 0..5u32 {
            if cancel_flag.load(Ordering::Acquire) {
                let _ = std::fs::remove_file(&temp_path);
                return Self::cancel_stream(stream, last_reported.max(0.0));
            }

            let step_ms = (1000.0 / (cur_fps.max(1) as f64)).max(1.0);
            let total_frames = ((kept_duration_ms as f64) / step_ms).ceil().max(1.0) as usize;
            let delay_cs = (100 / cur_fps.clamp(1, 50)).max(2) as u16;

            let evaluated = StudioTimelineAnalyzer::bake_evaluated_frames(
                timeline,
                &job.config,
                cur_fps.max(1),
            );
            let layout = resolve_safe_frame_shell_layout(cur_w.max(2), cur_h.max(2), &job.config);
            let cached_bg = build_studio_background_canvas(
                layout.canvas_w,
                layout.canvas_h,
                &job.config,
                custom_bg,
            );
            let mut motion_state = StudioCompositorMotionState::new();
            let mut rendered_frames = Vec::with_capacity(total_frames);

            let prog_base = if attempt == 0 { 0.0 } else { 0.80 + (attempt as f64 - 1.0) * 0.045 };
            let prog_span = if attempt == 0 { 0.80 } else { 0.045 };

            for idx in 0..total_frames {
                if cancel_flag.load(Ordering::Acquire) {
                    let _ = std::fs::remove_file(&temp_path);
                    return Self::cancel_stream(stream, prog_base + prog_span * (idx as f64 / total_frames as f64));
                }
                if !self.per_frame_delay.is_zero() {
                    thread::sleep(self.per_frame_delay);
                    if cancel_flag.load(Ordering::Acquire) {
                        let _ = std::fs::remove_file(&temp_path);
                        return Self::cancel_stream(stream, prog_base);
                    }
                }

                let kept_ms = ((idx as f64) * step_ms).round() as i64;
                let src_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(clips, kept_ms);
                let raw_frame = match frame_source.sample_at_ms(src_ms) {
                    Ok(f) => f,
                    Err(err) => {
                        let _ = std::fs::remove_file(&temp_path);
                        return Self::fail_stream(stream, &err);
                    }
                };
                let eval = find_evaluated_for_source_ms(&evaluated, src_ms);
                let frame_p01 = ((idx + 1) as f64) / (total_frames as f64);
                let gif_bar = if job.export_opts.gif_show_progress_bar {
                    Some(frame_p01)
                } else {
                    None
                };

                let composed = compose_studio_export_frame_with_motion(
                    &raw_frame,
                    &eval,
                    &job.config,
                    cur_w,
                    cur_h,
                    &timeline.annotations,
                    &timeline.click_events,
                    cached_bg.as_ref(),
                    gif_bar,
                    Some(&mut motion_state),
                )
                .ok_or_else(|| WorkerError::ExecutionFailed("compose_studio_frame_failed".into()))?;
                rendered_frames.push(composed);

                let reported = (prog_base + prog_span * frame_p01).min(0.98);
                if reported - last_reported >= 0.02 || idx + 1 == total_frames {
                    last_reported = reported;
                    ExportProgressPacket::write_with_error(
                        stream,
                        reported,
                        ExportProgressState::Running,
                        "",
                    )
                    .map_err(|e| WorkerError::Io(e.to_string()))?;
                    let _ = stream.flush();
                }
            }

            let encode_res = write_gif_with_2pass_delta(
                &rendered_frames,
                layout.canvas_w,
                layout.canvas_h,
                delay_cs,
                job.export_opts.gif_loop_count,
                enable_dither,
                &temp_path,
            );
            match encode_res {
                Ok(bytes_len) => {
                    actual_bytes = bytes_len;
                    last_rendered_frames = rendered_frames;
                    last_canvas_dims = (layout.canvas_w, layout.canvas_h);
                    last_delay_cs = delay_cs;
                }
                Err(err) => {
                    let _ = std::fs::remove_file(&temp_path);
                    return Self::fail_stream(stream, &err);
                }
            }

            if actual_bytes <= max_bytes {
                break;
            }

            t3k_info!(
                "StudioExportHandler: GifWeChat 第 {} 遍体积 {}B 超出上限 {}B，自动步进收敛尺寸与帧率",
                attempt + 1,
                actual_bytes,
                max_bytes
            );

            // 步进收敛：关闭抖动大幅提升 LZW 压缩率 + 按面积开方比例缩小宽高 + 降帧率
            enable_dither = false;
            let ratio = ((max_bytes as f64) * 0.84 / (actual_bytes as f64))
                .sqrt()
                .clamp(0.50, 0.82);
            let next_w = ((((cur_w as f64) * ratio).round() as u32) & !1).max(64);
            let next_h = ((((cur_h as f64) * ratio).round() as u32) & !1).max(64);
            cur_w = next_w.min(cur_w);
            cur_h = next_h.min(cur_h);
            cur_fps = cur_fps.saturating_sub(2).max(4);
        }

        // 极端超长全噪点兜底：按步长抽帧（同比拉大 delay_cs 保持 1.0x 原速）直至 <= max_bytes
        let mut thinned = last_rendered_frames;
        let mut eff_delay_cs = last_delay_cs;
        while actual_bytes > max_bytes && thinned.len() > 2 && !cancel_flag.load(Ordering::Acquire)
        {
            thinned = thinned
                .into_iter()
                .enumerate()
                .filter(|(i, _)| i.is_multiple_of(2))
                .map(|(_, f)| f)
                .collect();
            eff_delay_cs = eff_delay_cs.saturating_mul(2).min(200);
            match write_gif_with_2pass_delta(
                &thinned,
                last_canvas_dims.0,
                last_canvas_dims.1,
                eff_delay_cs,
                job.export_opts.gif_loop_count,
                false,
                &temp_path,
            ) {
                Ok(bytes_len) => actual_bytes = bytes_len,
                Err(err) => {
                    let _ = std::fs::remove_file(&temp_path);
                    return Self::fail_stream(stream, &err);
                }
            }
        }

        if cancel_flag.load(Ordering::Acquire) {
            let _ = std::fs::remove_file(&temp_path);
            return Self::cancel_stream(stream, 0.99);
        }

        let committed_path: PathBuf =
            match commit_temp_output_atomically_or_rescue(&temp_path, final_path) {
                Ok(p) => p,
                Err(err) => return Self::fail_stream(stream, &err),
            };

        ExportProgressPacket::write_with_error(stream, 1.0, ExportProgressState::DoneOk, "")
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        let _ = stream.flush();
        t3k_info!(
            "StudioExportHandler: 微信 GIF 导出完成 output={} bytes={} ({}x{}@{}fps)",
            committed_path.display(),
            actual_bytes,
            cur_w,
            cur_h,
            cur_fps
        );
        Ok(ExportProgressState::DoneOk)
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
        let has_real_input = !job.raw_input_path_utf8.trim().is_empty();
        let mut frame_source = if has_real_input {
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
            let syn = ImageBuf::filled_bgra(
                syn_w,
                syn_h,
                PixelFormat::Bgra8Straight,
                [48, 86, 160, 255],
            )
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
        let custom_bg = try_load_custom_background(&job.config.custom_background_path);

        // 微信聊天动图走专属闭环体积护栏（<= 4.8 MB + 长边 <= 800px）
        if job.export_opts.format == StudioExportFormat::GifWeChat {
            return self.run_wechat_gif_export(
                &job,
                &timeline,
                &clips,
                kept_duration_ms,
                &mut frame_source,
                custom_bg.as_ref(),
                out_w,
                out_h,
                stream,
                cancel_flag,
            );
        }

        // 有声容器（MP4/HEVC/WebM）按需提取原片音轨 -> 按 clips 剪裁/逐段倍速重采样/增益软限幅
        let edited_audio = if has_real_input
            && format_supports_audio(job.export_opts.format)
            && !job.config.audio_muted
        {
            match extract_source_audio_track(Path::new(&job.raw_input_path_utf8)) {
                Ok(Some(src_audio)) => build_edited_audio_track(&src_audio, &clips, &job.config),
                Ok(None) => None,
                Err(err) => {
                    t3k_warn!(
                        "StudioExportHandler: 源音频提取异常（安全降级无声导出）: {}",
                        err
                    );
                    None
                }
            }
        } else {
            None
        };

        let step_ms = (1000.0 / (fps as f64)).max(1.0);
        let total_frames = ((kept_duration_ms as f64) / step_ms).ceil().max(1.0) as usize;
        let evaluated = StudioTimelineAnalyzer::bake_evaluated_frames(&timeline, &job.config, fps);
        let layout = resolve_safe_frame_shell_layout(out_w.max(2), out_h.max(2), &job.config);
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
            edited_audio.is_some(),
        ) {
            Ok(enc) => enc,
            Err(err) => return Self::fail_stream(stream, &err),
        };

        let mut motion_state = StudioCompositorMotionState::new();
        let max_static_skip = if encoder.supports_vfr() {
            ((fps as i64) * 2).max(4)
        } else {
            1
        };
        let mut vfr_reducer = StaticFrameVfrReducer::new(max_static_skip);
        let mut encoded_video_frames: usize = 0;
        let mut audio_frame_cursor: usize = 0;
        let total_audio_frames = edited_audio.as_ref().map_or(0, |a| a.total_frames());
        let audio_ch = STUDIO_AUDIO_CHANNELS as usize;

        let mut last_reported = -1.0_f64;
        for idx in 0..total_frames {
            if cancel_flag.load(Ordering::Acquire) {
                return Self::cancel_stream(stream, (idx as f64) / (total_frames as f64));
            }

            if !self.per_frame_delay.is_zero() {
                thread::sleep(self.per_frame_delay);
                if cancel_flag.load(Ordering::Acquire) {
                    return Self::cancel_stream(stream, (idx as f64) / (total_frames as f64));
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

            let composed = compose_studio_export_frame_with_motion(
                &raw_frame,
                &eval,
                &job.config,
                out_w,
                out_h,
                &timeline.annotations,
                &timeline.click_events,
                cached_bg.as_ref(),
                gif_bar,
                Some(&mut motion_state),
            )
            .ok_or_else(|| WorkerError::ExecutionFailed("compose_studio_frame_failed".into()))?;

            for (emit_frame, emit_pts) in vfr_reducer.feed(composed, idx as i64) {
                if let Err(err) = encoder.push_frame(emit_frame, emit_pts) {
                    return Self::fail_stream(stream, &err);
                }
                encoded_video_frames += 1;
            }

            // 音画时间交错推送：先推送本帧视频（确保首帧硬件回退已稳定），再推送对应时间段音频块
            if let Some(ref audio) = edited_audio
                && audio_frame_cursor < total_audio_frames
            {
                let next_kept_ms = (((idx + 1) as f64) * step_ms).round() as i64;
                let target_audio_frame = (((next_kept_ms as f64)
                    * (STUDIO_AUDIO_SAMPLE_RATE as f64))
                    / 1000.0)
                    .round() as usize;
                let end_frame = target_audio_frame.min(total_audio_frames);
                if end_frame > audio_frame_cursor {
                    let slice =
                        &audio.samples_f32[audio_frame_cursor * audio_ch..end_frame * audio_ch];
                    if let Err(err) = encoder.push_audio_chunk(slice, audio_frame_cursor as i64) {
                        return Self::fail_stream(stream, &err);
                    }
                    audio_frame_cursor = end_frame;
                }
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

        // 冲刷静态帧 VFR 尾帧（精确保留静止末帧时间戳与成片总时长）
        if let Some((tail_frame, tail_pts)) = vfr_reducer.flush_tail() {
            if let Err(err) = encoder.push_frame(tail_frame, tail_pts) {
                return Self::fail_stream(stream, &err);
            }
            encoded_video_frames += 1;
        }

        // 推送剩余尾段音频帧，确保音轨时长 100% 覆盖 kept_duration_ms
        if let Some(ref audio) = edited_audio
            && audio_frame_cursor < total_audio_frames
        {
            let slice =
                &audio.samples_f32[audio_frame_cursor * audio_ch..total_audio_frames * audio_ch];
            if let Err(err) = encoder.push_audio_chunk(slice, audio_frame_cursor as i64) {
                return Self::fail_stream(stream, &err);
            }
        }

        if cancel_flag.load(Ordering::Acquire) {
            return Self::cancel_stream(stream, 0.99);
        }

        match encoder.finalize() {
            Ok(committed_path) => {
                if job.config.export_srt_sidecar
                    && !timeline.captions.is_empty()
                    && format_supports_srt_sidecar(job.export_opts.format)
                {
                    let srt_path = committed_path.with_extension("srt");
                    let _ = StudioTimelineAnalyzer::export_srt_file(
                        &srt_path,
                        &timeline.captions,
                        &timeline.cut_segments,
                    );
                }
                ExportProgressPacket::write_with_error(stream, 1.0, ExportProgressState::DoneOk, "")
                    .map_err(|e| WorkerError::Io(e.to_string()))?;
                let _ = stream.flush();
                t3k_info!(
                    "StudioExportHandler: 演播室导出完成 output={} total_frames={} encoded_frames={} audio={}",
                    committed_path.display(),
                    total_frames,
                    encoded_video_frames,
                    edited_audio.is_some()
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
    use std::f32::consts::TAU;
    use std::io::Cursor;
    use std::time::{SystemTime, UNIX_EPOCH};
    use t3k_capture_record::{
        FfmpegDynamicApi, MfVideoCodec, STUDIO_BACKDROP_PRESETS, StudioAnnotationItem,
        StudioAnnotationKind, StudioAspectRatio, StudioClickEffectStyle, StudioClickEvent,
        StudioCursorKind, StudioCursorSample, StudioCutSegment, StudioExportFormat,
        StudioExportOptions, StudioRenderConfig, StudioTimelineData, StudioZoomMode,
        StudioZoomSegment, encode_frames_to_gif89a,
    };

    use crate::modes::studio_audio_mux::probe_mf_audio_video_tracks;
    use crate::modes::studio_compositor::{
        build_studio_background_canvas, compose_studio_export_frame, resolve_studio_wallpaper_path,
        try_load_custom_background,
    };
    use crate::modes::studio_media_io::MfHybridMp4Writer;

    fn unique_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("t3k_studio_exp_{tag}_{}_{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_color_sample_gif(path: &Path) {
        let f0 =
            ImageBuf::filled_bgra(80, 60, PixelFormat::Bgra8Straight, [20, 20, 230, 255]).unwrap();
        let f1 =
            ImageBuf::filled_bgra(80, 60, PixelFormat::Bgra8Straight, [20, 220, 20, 255]).unwrap();
        let f2 =
            ImageBuf::filled_bgra(80, 60, PixelFormat::Bgra8Straight, [20, 230, 240, 255]).unwrap();
        let bytes = encode_frames_to_gif89a(&[f0, f1, f2], 20, 0, false).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    /// 构造带真实 440Hz 正弦波 AAC 音轨的源 MP4 文件，用于端到端有声裁剪变速回归测试。
    fn make_mp4_with_sine_audio(path: &Path, width: u32, height: u32, fps: u32, duration_ms: i64) {
        let mut writer = MfHybridMp4Writer::open(
            MfVideoCodec::H264,
            width,
            height,
            fps,
            2_000_000,
            true,
            path,
        )
        .expect("open source mp4 writer with audio");

        let total_frames = ((duration_ms as f64) * (fps as f64) / 1000.0).round() as i64;
        let total_audio_frames = ((duration_ms as f64) * 48.0).round() as usize;
        let mut audio_cursor = 0usize;

        for idx in 0..total_frames {
            let phase = (idx as f32) / (total_frames.max(1) as f32);
            let bgra = [
                (40.0 + phase * 180.0) as u8,
                (180.0 - phase * 100.0) as u8,
                (80.0 + phase * 120.0) as u8,
                255,
            ];
            let frame = ImageBuf::filled_bgra(width, height, PixelFormat::Bgra8Straight, bgra).unwrap();
            writer.write_frame(&frame, idx).expect("write src video frame");

            let target_audio = (((idx + 1) as f64 * 48_000.0) / (fps as f64)).round() as usize;
            let end_audio = target_audio.min(total_audio_frames);
            while audio_cursor < end_audio {
                let n = (end_audio - audio_cursor).min(1024);
                let mut pcm = Vec::with_capacity(n * 2);
                for k in 0..n {
                    let s_idx = audio_cursor + k;
                    let t = (s_idx as f32) / 48_000.0;
                    let v = (TAU * 440.0 * t).sin() * 0.45;
                    pcm.push(v);
                    pcm.push(v);
                }
                writer
                    .write_audio_samples(&pcm, n as u32, 2, audio_cursor as i64)
                    .expect("write src audio chunk");
                audio_cursor += n;
            }
        }
        writer.finalize().expect("finalize source mp4 with audio");
    }

    #[test]
    fn studio_export_preserves_trims_and_speeds_up_real_mp4_audio_track() {
        let dir = unique_dir("audio_trim_speed");
        let src_mp4 = dir.join("source_with_sine.mp4");
        // 源片：2000ms @ 20fps + 440Hz 立体声 AAC 音轨
        make_mp4_with_sine_audio(&src_mp4, 160, 120, 20, 2000);

        // 先校验源片自身经 MF 探针可读出视频轨 + 非空正弦波音频轨
        let src_probe = probe_mf_audio_video_tracks(&src_mp4).expect("probe source mp4");
        assert!(src_probe.has_video && src_probe.video_frame_count >= 20);
        assert!(
            src_probe.has_audio && src_probe.audio_rms > 0.10,
            "source mp4 must have non-silent audio, got {:?}",
            src_probe
        );

        // 剪辑方案：
        // - [0..600ms]: 1.0x -> 600ms
        // - [600..1200ms]: 删除 (speed_factor=0.0) -> 0ms
        // - [1200..2000ms]: 2.0x 变速 -> 400ms
        // 预期成片有效时长 kept_duration_ms = 1000ms！
        let out_mp4 = dir.join("exported_trimmed_2x.mp4");
        let job_path = dir.join("job_audio.json");
        let payload = StudioExportJobPayload {
            raw_input_path_utf8: src_mp4.to_string_lossy().into_owned(),
            final_output_path_utf8: out_mp4.to_string_lossy().into_owned(),
            trace_id: "ut-mp4-audio-trim-2x".to_string(),
            timeline: StudioTimelineData {
                source_width: 0,
                source_height: 0,
                fps: 20,
                duration_ms: 2000,
                cut_segments: vec![
                    StudioCutSegment {
                        start_ms: 600,
                        end_ms: 1200,
                        speed_factor: 0.0,
                        enabled: true,
                    },
                    StudioCutSegment {
                        start_ms: 1200,
                        end_ms: 2000,
                        speed_factor: 2.0,
                        enabled: true,
                    },
                ],
                ..StudioTimelineData::default()
            },
            config: StudioRenderConfig {
                audio_volume: 1.2,
                audio_muted: false,
                ..StudioRenderConfig::default()
            },
            export_opts: StudioExportOptions {
                format: StudioExportFormat::Mp4H264,
                fps: 20,
                ..StudioExportOptions::default()
            },
        };
        std::fs::write(&job_path, payload.to_json_string().unwrap()).unwrap();

        let mut pipe_buf = Vec::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let state = StudioExportHandler::new()
            .execute_job_on_stream(&job_path, &mut pipe_buf, &cancel)
            .unwrap();
        let outcome =
            StudioExportHostReceiver::read_until_terminal(&mut Cursor::new(pipe_buf), |_| {})
                .unwrap();
        assert_eq!(
            state,
            ExportProgressState::DoneOk,
            "audio export failed: {}",
            outcome.error_detail
        );

        let out_probe = probe_mf_audio_video_tracks(&out_mp4).expect("probe exported mp4");
        assert!(out_probe.has_video && out_probe.video_frame_count >= 15);
        assert!(
            out_probe.has_audio,
            "exported MP4 MUST contain a real audio track, got {:?}",
            out_probe
        );
        assert!(
            out_probe.audio_rms > 0.10,
            "exported MP4 audio track MUST be non-silent, rms={}",
            out_probe.audio_rms
        );
        assert!(
            (out_probe.audio_duration_ms - 1000).abs() < 150,
            "exported MP4 audio duration ({}ms) must align with kept_duration_ms=1000ms (<150ms err)",
            out_probe.audio_duration_ms
        );

        // 2. 验证 audio_muted = true 时导出的 MP4 彻底静音（无音轨）且视频正常
        let out_muted = dir.join("exported_muted.mp4");
        let job_muted = dir.join("job_muted.json");
        let mut muted_payload = payload.clone();
        muted_payload.final_output_path_utf8 = out_muted.to_string_lossy().into_owned();
        muted_payload.config.audio_muted = true;
        std::fs::write(&job_muted, muted_payload.to_json_string().unwrap()).unwrap();
        let mut muted_pipe = Vec::new();
        assert_eq!(
            StudioExportHandler::new()
                .execute_job_on_stream(&job_muted, &mut muted_pipe, &cancel)
                .unwrap(),
            ExportProgressState::DoneOk
        );
        let muted_probe = probe_mf_audio_video_tracks(&out_muted).expect("probe muted mp4");
        assert!(muted_probe.has_video && !muted_probe.has_audio);

        // 3. 验证无声原片 MP4（原片本身无音轨）安全导出 MP4 绝不报错
        let out_silent_reexport = dir.join("reexported_silent.mp4");
        let job_silent = dir.join("job_silent.json");
        let mut silent_payload = payload;
        silent_payload.raw_input_path_utf8 = out_muted.to_string_lossy().into_owned();
        silent_payload.final_output_path_utf8 = out_silent_reexport.to_string_lossy().into_owned();
        silent_payload.timeline.cut_segments.clear();
        silent_payload.timeline.duration_ms = 0;
        std::fs::write(&job_silent, silent_payload.to_json_string().unwrap()).unwrap();
        let mut silent_pipe = Vec::new();
        assert_eq!(
            StudioExportHandler::new()
                .execute_job_on_stream(&job_silent, &mut silent_pipe, &cancel)
                .unwrap(),
            ExportProgressState::DoneOk
        );
        let silent_probe =
            probe_mf_audio_video_tracks(&out_silent_reexport).expect("probe silent reexport");
        assert!(silent_probe.has_video && !silent_probe.has_audio);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn studio_export_wechat_gif_clamps_long_edge_and_enforces_size_budget_and_lock_rescue() {
        let dir = unique_dir("wechat_and_rescue");
        let src_gif = dir.join("noisy_large.gif");

        // 构造 960x540 高对比彩色棋盘动态源 GIF，验证 GifWeChat 长边自动钳位 <= 800px 且触发预算收敛
        let mut raw_frames = Vec::new();
        for f in 0..8u32 {
            let mut img = ImageBuf::new_zeroed(960, 540, PixelFormat::Bgra8Straight).unwrap();
            for y in 0..540u32 {
                let row = img.row_mut(y);
                for x in 0..960u32 {
                    let o = (x as usize) * 4;
                    let v = ((x.wrapping_mul(17) ^ y.wrapping_mul(31) ^ f.wrapping_mul(97)) & 0xFF) as u8;
                    row[o] = v;
                    row[o + 1] = v.wrapping_mul(3);
                    row[o + 2] = v.wrapping_add((f * 31) as u8);
                    row[o + 3] = 255;
                }
            }
            raw_frames.push(img);
        }
        let bytes = encode_frames_to_gif89a(&raw_frames, 10, 0, false).unwrap();
        std::fs::write(&src_gif, bytes).unwrap();

        let out_gif = dir.join("wechat_out.gif");
        let job_path = dir.join("job_wechat.json");
        let payload = StudioExportJobPayload {
            raw_input_path_utf8: src_gif.to_string_lossy().into_owned(),
            final_output_path_utf8: out_gif.to_string_lossy().into_owned(),
            trace_id: "ut-wechat-gif".to_string(),
            timeline: StudioTimelineData {
                source_width: 960,
                source_height: 540,
                fps: 15,
                duration_ms: 800,
                ..StudioTimelineData::default()
            },
            config: StudioRenderConfig::default(),
            export_opts: StudioExportOptions {
                format: StudioExportFormat::GifWeChat,
                fps: 15,
                ..StudioExportOptions::default()
            },
        };
        std::fs::write(&job_path, payload.to_json_string().unwrap()).unwrap();

        // 1. 正常 4.8MB 上限 + 强制 250KB 小预算触发步进收敛测试
        let mut pipe_buf = Vec::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let state = StudioExportHandler::with_wechat_gif_budget_for_test(250_000)
            .execute_job_on_stream(&job_path, &mut pipe_buf, &cancel)
            .unwrap();
        assert_eq!(state, ExportProgressState::DoneOk);
        let file_size = std::fs::metadata(&out_gif).unwrap().len();
        assert!(
            file_size <= 250_000,
            "GifWeChat size must respect budget (<=250KB, global cap={WECHAT_GIF_MAX_BYTES}B), got {file_size}B"
        );
        let dec = StudioVideoDecoder::open(&out_gif).unwrap();
        let (ow, oh) = dec.dimensions();
        assert!(
            ow.max(oh) <= 800,
            "GifWeChat long edge must be <= 800px, got {ow}x{oh}"
        );

        // 2. 目标文件被独占锁占用时验证自动 `_1` 序号救援落盘绝不白费渲染
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            let locked_target = dir.join("locked_clip.gif");
            let _lock_holder = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .share_mode(0)
                .open(&locked_target)
                .expect("create exclusively locked target");

            let rescue_job = dir.join("job_rescue.json");
            let mut p2 = payload.clone();
            p2.final_output_path_utf8 = locked_target.to_string_lossy().into_owned();
            std::fs::write(&rescue_job, p2.to_json_string().unwrap()).unwrap();

            let mut p_buf = Vec::new();
            let st = StudioExportHandler::new()
                .execute_job_on_stream(&rescue_job, &mut p_buf, &cancel)
                .unwrap();
            assert_eq!(st, ExportProgressState::DoneOk);
            let rescued = dir.join("locked_clip_1.gif");
            assert!(
                rescued.is_file() && std::fs::metadata(&rescued).unwrap().len() > 64,
                "must rescue output to locked_clip_1.gif when locked_clip.gif is occupied"
            );
        }

        // 3. WebmVp9：有 FFmpeg DLL 则生成真实 EBML WebM，缺失 DLL 则返回明确可诊断错误绝不崩溃
        let out_webm = dir.join("exported.webm");
        let job_webm = dir.join("job_webm.json");
        let mut p3 = payload;
        p3.final_output_path_utf8 = out_webm.to_string_lossy().into_owned();
        p3.export_opts.format = StudioExportFormat::WebmVp9;
        std::fs::write(&job_webm, p3.to_json_string().unwrap()).unwrap();
        let mut w_pipe = Vec::new();
        let w_state = StudioExportHandler::new()
            .execute_job_on_stream(&job_webm, &mut w_pipe, &cancel)
            .unwrap();
        let w_out =
            StudioExportHostReceiver::read_until_terminal(&mut Cursor::new(w_pipe), |_| {}).unwrap();
        if FfmpegDynamicApi::global().has_encode_mux_api()
            && FfmpegDynamicApi::global().has_encoder("libvpx-vp9")
        {
            assert_eq!(w_state, ExportProgressState::DoneOk, "webm failed: {}", w_out.error_detail);
            let raw = std::fs::read(&out_webm).unwrap();
            assert!(raw.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]));
        } else {
            assert_eq!(w_state, ExportProgressState::DoneFail);
            assert!(
                w_out.error_detail.contains("ffmpeg") || w_out.error_detail.contains("vp9"),
                "unexpected webm error detail: {}",
                w_out.error_detail
            );
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compositor_renders_all_49_backdrops_jpg_custom_bg_effects_and_full_annotations() {
        // 1. 遍历全部 49 款官方背景预设（21 壁纸 + 28 渐变/纯色），验证均可成功渲染且非纯黑
        for preset in STUDIO_BACKDROP_PRESETS {
            let cfg = StudioRenderConfig {
                background_preset_key: preset.key.to_string(),
                background_blur: if preset.key == "obsidian_gold" { 8.0 } else { 0.0 },
                ..StudioRenderConfig::default()
            };
            let bg = build_studio_background_canvas(96, 54, &cfg, None)
                .unwrap_or_else(|| panic!("failed to render backdrop {}", preset.key));
            assert_eq!(bg.width(), 96);
            assert_eq!(bg.height(), 54);
            let any_non_zero = bg.as_bytes().as_chunks::<4>().0.iter().any(|p| p[0] > 0 || p[1] > 0 || p[2] > 0);
            assert!(any_non_zero, "backdrop {} rendered all black", preset.key);
        }

        // 2. 验证真实 JPG 自定义壁纸（复用仓库 resources/wallpapers/obsidian_gold.jpg）可被 WIC 完整解码
        if let Some(jpg_path) = resolve_studio_wallpaper_path("obsidian_gold.jpg") {
            let jpg_img = try_load_custom_background(&jpg_path.to_string_lossy())
                .expect("WIC must decode real JPG custom background");
            assert!(jpg_img.width() >= 100 && jpg_img.height() >= 100);
        }

        // 3. 验证背景模糊、圆角/阴影/内描边、Motion3D、4 款点击特效、矢量光标及全量标注（箭头/步骤号/模糊遮罩/聚光/中英文文字）
        let mut raw = ImageBuf::new_zeroed(240, 160, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..160 {
            let row = raw.row_mut(y);
            for x in 0..240 {
                let o = (x as usize) * 4;
                // 左半蓝红棋盘格用于检验 BlurMask 真像素混合，右半深灰便于检验文字与箭头亮像素
                if x < 100 {
                    let bright = ((x / 4 + y / 4) % 2) == 0;
                    row[o] = if bright { 220 } else { 20 };
                    row[o + 1] = if bright { 60 } else { 20 };
                    row[o + 2] = if bright { 30 } else { 230 };
                } else {
                    row[o] = 48;
                    row[o + 1] = 48;
                    row[o + 2] = 52;
                }
                row[o + 3] = 255;
            }
        }

        let eval = StudioEvaluatedFrame {
            pts_ms: 500,
            source_width: 240.0,
            source_height: 160.0,
            camera: t3k_capture_record::StudioCameraFrameState {
                center_x: 120.0,
                center_y: 80.0,
                zoom: 1.0,
                crop_x: 0.0,
                crop_y: 0.0,
                crop_w: 240.0,
                crop_h: 160.0,
                tilt_yaw_deg: 0.0,
                tilt_pitch_deg: 0.0,
            },
            smooth_cursor_x: 180.0,
            smooth_cursor_y: 120.0,
            cursor_kind: StudioCursorKind::Hand,
            spotlight_alpha: 0.0,
            active_caption: String::new(),
            ..StudioEvaluatedFrame::default()
        };

        let base_cfg = StudioRenderConfig {
            auto_frame_enabled: true,
            padding_ratio: 0.10,
            corner_radius: 16.0,
            shadow_intensity: 0.8,
            inset_border_width: 4.0,
            inset_border_color_hex: "#FFFFFF".to_string(),
            background_preset_key: "mesh_champagne_gold".to_string(),
            cursor_highlight_halo: true,
            show_click_ripple: true,
            click_effect_style: StudioClickEffectStyle::DualRipple,
            ..StudioRenderConfig::default()
        };

        // 3a. 无标注基线 vs 含 BlurMask + Arrow + StepBadge("7") + Text("测试Hi") 合成像素对比
        let baseline = compose_studio_export_frame(
            &raw,
            &eval,
            &base_cfg,
            320,
            220,
            &[],
            &[],
            None,
            None,
        )
        .unwrap();

        let annotations = vec![
            StudioAnnotationItem {
                kind: StudioAnnotationKind::BlurMask,
                start_ms: 0,
                end_ms: 1000,
                x0: 0.05,
                y0: 0.10,
                x1: 0.35,
                y1: 0.45,
                ..StudioAnnotationItem::default()
            },
            StudioAnnotationItem {
                kind: StudioAnnotationKind::BoldArrow,
                start_ms: 0,
                end_ms: 1000,
                x0: 0.45,
                y0: 0.20,
                x1: 0.85,
                y1: 0.20,
                color_hex: "#22C55E".to_string(),
                stroke_width: 4.0,
                ..StudioAnnotationItem::default()
            },
            StudioAnnotationItem {
                kind: StudioAnnotationKind::StepBadge,
                start_ms: 0,
                end_ms: 1000,
                x0: 0.48,
                y0: 0.45,
                x1: 0.62,
                y1: 0.65,
                color_hex: "#2563EB".to_string(),
                text: "7".to_string(),
                ..StudioAnnotationItem::default()
            },
            StudioAnnotationItem {
                kind: StudioAnnotationKind::TextBubble,
                start_ms: 0,
                end_ms: 1000,
                x0: 0.45,
                y0: 0.70,
                x1: 0.92,
                y1: 0.94,
                color_hex: "#F59E0B".to_string(),
                text: "测试Hi".to_string(),
                ..StudioAnnotationItem::default()
            },
        ];

        let clicks = vec![StudioClickEvent {
            pts_ms: 420,
            x: 180.0,
            y: 120.0,
            is_right: false,
        }];

        let with_ann = compose_studio_export_frame(
            &raw,
            &eval,
            &base_cfg,
            320,
            220,
            &annotations,
            &clicks,
            None,
            None,
        )
        .unwrap();

        // 断言圆角外角保留了暖金色背景而非内嵌棋盘格蓝/红像素
        let layout = resolve_safe_frame_shell_layout(320, 220, &base_cfg);
        let top_left_corner_px = &with_ann.row(layout.pad_y)[(layout.pad_x as usize) * 4..(layout.pad_x as usize) * 4 + 4];
        assert!(
            top_left_corner_px[2] > 140 && top_left_corner_px[1] > 120,
            "rounded corner outer pixel should show warm backdrop/shadow, got {:?}",
            top_left_corner_px
        );

        // 断言 BlurMask 区域既改变了原高频棋盘格（方差显著降低），又保留了底图混合色而非纯灰(128,128,128)
        let bx = layout.pad_x + (layout.inner_w as f32 * 0.20) as u32;
        let by = layout.pad_y + (layout.inner_h as f32 * 0.25) as u32;
        let blur_px = &with_ann.row(by)[(bx as usize) * 4..(bx as usize) * 4 + 4];
        assert!(
            blur_px[0] > 70 && blur_px[2] > 70 && blur_px[1] < 90,
            "BlurMask must blend underlying red/blue pixels, not solid gray, got {:?}",
            blur_px
        );

        // 断言 BoldArrow 末端三角形箭头区域包含绿色像素（非空且不限于1像素细线）
        let mut green_arrow_pixels = 0usize;
        for y in (layout.pad_y + (layout.inner_h as f32 * 0.12) as u32)
            ..(layout.pad_y + (layout.inner_h as f32 * 0.28) as u32)
        {
            let row = with_ann.row(y);
            for x in (layout.pad_x + (layout.inner_w as f32 * 0.72) as u32)
                ..(layout.pad_x + (layout.inner_w as f32 * 0.88) as u32)
            {
                let p = &row[(x as usize) * 4..(x as usize) * 4 + 4];
                if p[1] > 150 && p[1] > p[2] + 60 {
                    green_arrow_pixels += 1;
                }
            }
        }
        assert!(
            green_arrow_pixels >= 35,
            "BoldArrow head must render solid triangle pixels, got {green_arrow_pixels}"
        );

        // 断言 StepBadge 内部中心存在清晰白色数字字形像素（不只是纯蓝圆）
        let mut badge_white_glyph_px = 0usize;
        let bcx = layout.pad_x + (layout.inner_w as f32 * 0.55) as u32;
        let bcy = layout.pad_y + (layout.inner_h as f32 * 0.55) as u32;
        for y in (bcy.saturating_sub(8))..=(bcy + 8) {
            let row = with_ann.row(y);
            for x in (bcx.saturating_sub(8))..=(bcx + 8) {
                let p = &row[(x as usize) * 4..(x as usize) * 4 + 4];
                if p[0] > 210 && p[1] > 210 && p[2] > 210 {
                    badge_white_glyph_px += 1;
                }
            }
        }
        assert!(
            badge_white_glyph_px >= 6,
            "StepBadge must rasterize centered white digit pixels, got {badge_white_glyph_px}"
        );

        // 断言 TextBubble 内部包含真实渲染的白色中英文文字像素（不再是空框！）
        let mut text_white_px = 0usize;
        for y in (layout.pad_y + (layout.inner_h as f32 * 0.74) as u32)
            ..(layout.pad_y + (layout.inner_h as f32 * 0.90) as u32)
        {
            let row = with_ann.row(y);
            for x in (layout.pad_x + (layout.inner_w as f32 * 0.49) as u32)
                ..(layout.pad_x + (layout.inner_w as f32 * 0.88) as u32)
            {
                let p = &row[(x as usize) * 4..(x as usize) * 4 + 4];
                if p[0] > 190 && p[1] > 190 && p[2] > 190 {
                    text_white_px += 1;
                }
            }
        }
        assert!(
            text_white_px >= 25,
            "TextBubble must render real CJK/ASCII text pixels inside box, got {text_white_px}"
        );

        // 断言整帧确实与无标注基线显著不同
        assert_ne!(baseline.as_bytes(), with_ann.as_bytes());

        // 4. 验证 Motion3D 透视投影与 motion_blur_enabled 正常渲染不崩溃且相对 2D 产生透视差异
        let mut eval_3d = eval.clone();
        eval_3d.camera.zoom = 1.4;
        eval_3d.camera.center_x = 175.0;
        eval_3d.camera.center_y = 60.0;
        eval_3d.camera.tilt_yaw_deg = 5.5;
        eval_3d.camera.tilt_pitch_deg = 3.2;
        let cfg_3d = StudioRenderConfig {
            zoom_mode: StudioZoomMode::Motion3D,
            motion_blur_enabled: true,
            ..base_cfg.clone()
        };
        let mut ms = StudioCompositorMotionState::new();
        let f2d = compose_studio_export_frame_with_motion(
            &raw,
            &eval,
            &cfg_3d,
            320,
            220,
            &[],
            &[],
            None,
            None,
            Some(&mut ms),
        )
        .unwrap();
        let f3d = compose_studio_export_frame_with_motion(
            &raw,
            &eval_3d,
            &cfg_3d,
            320,
            220,
            &[],
            &[],
            None,
            None,
            Some(&mut ms),
        )
        .unwrap();
        assert_ne!(f2d.as_bytes(), f3d.as_bytes());

        // 5. 验证面积降采样（Box/Area）彻底消灭高频棋盘格最近邻混叠锯齿：
        // 1x1 交替纯黑(0)/纯白(255)棋盘格缩小 2x -> 面积平均应产出均匀中灰 (~127)，绝非 0/255
        let mut checker = ImageBuf::new_zeroed(64, 64, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..64u32 {
            let row = checker.row_mut(y);
            for x in 0..64u32 {
                let v = if ((x + y) & 1) == 0 { 0u8 } else { 255u8 };
                let o = (x as usize) * 4;
                row[o..o + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        let down = crate::modes::studio_compositor::resample_crop_region_high_quality(
            &checker, 0.0, 0.0, 64.0, 64.0, 32, 32,
        )
        .unwrap();
        let mid_px = &down.row(16)[16 * 4..16 * 4 + 4];
        assert!(
            (115..=140).contains(&mid_px[0]) && (115..=140).contains(&mid_px[2]),
            "Box/Area downsampling of 1px checkerboard must yield smooth mid-gray ~127, got {:?}",
            mid_px
        );

        // 6. 验证全部 4 形态光标、4 款点击特效及 Spotlight/DashedLine/GlowLine/RoundedBox/CircleRing/SketchCircle/TextPlain/TextDashed/TextNeon 零崩溃完整渲染
        let extra_anns = vec![
            StudioAnnotationItem { kind: StudioAnnotationKind::Spotlight, start_ms: 0, end_ms: 1000, x0: 0.2, y0: 0.2, x1: 0.5, y1: 0.5, ..StudioAnnotationItem::default() },
            StudioAnnotationItem { kind: StudioAnnotationKind::DashedLine, start_ms: 0, end_ms: 1000, x0: 0.1, y0: 0.6, x1: 0.4, y1: 0.8, ..StudioAnnotationItem::default() },
            StudioAnnotationItem { kind: StudioAnnotationKind::GlowLine, start_ms: 0, end_ms: 1000, x0: 0.5, y0: 0.1, x1: 0.9, y1: 0.2, ..StudioAnnotationItem::default() },
            StudioAnnotationItem { kind: StudioAnnotationKind::RoundedBox, start_ms: 0, end_ms: 1000, x0: 0.5, y0: 0.25, x1: 0.85, y1: 0.45, ..StudioAnnotationItem::default() },
            StudioAnnotationItem { kind: StudioAnnotationKind::CircleRing, start_ms: 0, end_ms: 1000, x0: 0.1, y0: 0.1, x1: 0.3, y1: 0.3, ..StudioAnnotationItem::default() },
            StudioAnnotationItem { kind: StudioAnnotationKind::SketchCircle, start_ms: 0, end_ms: 1000, x0: 0.6, y0: 0.5, x1: 0.9, y1: 0.7, ..StudioAnnotationItem::default() },
            StudioAnnotationItem { kind: StudioAnnotationKind::TextPlain, start_ms: 0, end_ms: 1000, x0: 0.1, y0: 0.7, x1: 0.4, y1: 0.85, text: "Plain".to_string(), ..StudioAnnotationItem::default() },
            StudioAnnotationItem { kind: StudioAnnotationKind::TextDashed, start_ms: 0, end_ms: 1000, x0: 0.5, y0: 0.7, x1: 0.8, y1: 0.85, text: "Dashed".to_string(), ..StudioAnnotationItem::default() },
            StudioAnnotationItem { kind: StudioAnnotationKind::TextNeon, start_ms: 0, end_ms: 1000, x0: 0.2, y0: 0.82, x1: 0.6, y1: 0.96, text: "Neon霓虹".to_string(), ..StudioAnnotationItem::default() },
        ];
        for (kind, style) in [
            (StudioCursorKind::Arrow, StudioClickEffectStyle::CrystalPulse),
            (StudioCursorKind::IBeam, StudioClickEffectStyle::SoftTouch),
            (StudioCursorKind::Hand, StudioClickEffectStyle::DualRipple),
            (StudioCursorKind::Cross, StudioClickEffectStyle::TactileOnly),
        ] {
            let mut ev = eval.clone();
            ev.cursor_kind = kind;
            let cfg_s = StudioRenderConfig {
                click_effect_style: style,
                ..base_cfg.clone()
            };
            let out_s = compose_studio_export_frame(&raw, &ev, &cfg_s, 240, 160, &extra_anns, &clicks, None, None).unwrap();
            assert_eq!(out_s.width(), 240);
        }
    }

    #[test]
    fn studio_export_decodes_real_input_trims_timeline_composes_and_exports_gif_webp_mp4() {
        let dir = unique_dir("real_pipeline");
        let raw_gif = dir.join("source.gif");
        make_color_sample_gif(&raw_gif);

        let job_gif = dir.join("job_gif.json");
        let out_gif = dir.join("exported.gif");
        let payload_gif = StudioExportJobPayload {
            raw_input_path_utf8: raw_gif.to_string_lossy().into_owned(),
            final_output_path_utf8: out_gif.to_string_lossy().into_owned(),
            trace_id: "ut-real-gif".to_string(),
            timeline: StudioTimelineData {
                source_width: 0,
                source_height: 0,
                fps: 10,
                duration_ms: 0,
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

        let mut dec_out = StudioVideoDecoder::open(&out_gif).unwrap();
        let (ow, oh) = dec_out.dimensions();
        assert!(ow > oh, "16:9 aspect ratio must yield landscape output, got {ow}x{oh}");
        assert!(
            dec_out.duration_ms() <= 450,
            "trimmed output duration must exclude cut [0..200]ms, got {}ms",
            dec_out.duration_ms()
        );
        let first_out = dec_out.sample_frame_at_ms(0).unwrap();
        let px = &first_out.row(oh / 2 + 8)[((ow / 2 + 10) as usize) * 4..((ow / 2 + 10) as usize) * 4 + 4];
        assert!(
            px[1] > 150 && px[1] > px[0] + 50,
            "expected decoded green video pixel, got BGRA={px:?}"
        );
        let corner = &first_out.row(1)[4..8];
        assert_ne!(corner, &[48, 86, 160, 255]);

        // Animated WebP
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

        // MP4 H.264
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
        assert!(
            mp4_bytes.len() > 128 && &mp4_bytes[4..8] == b"ftyp",
            "must write genuine MP4 container, not copy GIF bytes"
        );
        let mut dec_mp4 = StudioVideoDecoder::open(&out_mp4).unwrap();
        let mp4_f0 = dec_mp4.sample_frame_at_ms(0).unwrap();
        assert_eq!(mp4_f0.width(), ow);
        assert_eq!(mp4_f0.height(), oh);

        // 缺失输入文件必须明确报错 DoneFail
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
        let outcome =
            StudioExportHostReceiver::read_until_terminal(&mut Cursor::new(fail_pipe), |_| {})
                .unwrap();
        assert_eq!(outcome.terminal_state, ExportProgressState::DoneFail);
        assert!(outcome.error_detail.contains("missing_raw_input_media_file"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn studio_export_static_scene_vfr_reduces_encoded_frames_and_preserves_tail_pts() {
        let static_frame = ImageBuf::filled_bgra(64, 64, PixelFormat::Bgra8Straight, [24, 48, 96, 255]).unwrap();
        let active_frame = ImageBuf::filled_bgra(64, 64, PixelFormat::Bgra8Straight, [220, 60, 40, 255]).unwrap();
        assert!(is_frame_nearly_identical(&static_frame, &static_frame));
        assert!(!is_frame_nearly_identical(&static_frame, &active_frame));

        let mut reducer = StaticFrameVfrReducer::new(60); // 30fps * 2s = 60
        let mut emitted_pts = Vec::new();
        // 0..30: 30 帧连续静止画面 -> 仅编码首帧 PTS=0；第 30 帧恢复动作 -> 补写静态锚帧 PTS=29 与动作帧 PTS=30；
        // 31..45: 再次静止 15 帧 -> 末尾 flush_tail 保留尾帧 PTS=44。
        for i in 0..45i64 {
            let f = if i == 30 {
                active_frame.clone()
            } else {
                static_frame.clone()
            };
            for (_, pts) in reducer.feed(f, i) {
                emitted_pts.push(pts);
            }
        }
        if let Some((_, tail_pts)) = reducer.flush_tail() {
            emitted_pts.push(tail_pts);
        }
        assert!(
            emitted_pts.len() < 10,
            "VFR reducer must dramatically drop static frame count from 45 to {}, got {:?}",
            emitted_pts.len(),
            emitted_pts
        );
        assert_eq!(emitted_pts.first().copied(), Some(0));
        assert!(emitted_pts.contains(&29), "static anchor frame pts=29 before motion must be preserved");
        assert!(emitted_pts.contains(&30), "motion frame pts=30 must be preserved");
        assert_eq!(emitted_pts.last().copied(), Some(44), "tail frame pts=44 must be preserved");
    }

    #[test]
    fn studio_export_writes_cut_aligned_srt_sidecar() {
        use t3k_capture_record::StudioCaptionSegment;

        let dir = unique_dir("srt_sidecar");
        let raw_gif = dir.join("source.gif");
        make_color_sample_gif(&raw_gif);

        let out_mp4 = dir.join("with_subtitles.mp4");
        let job_json = dir.join("job_srt.json");
        let payload = StudioExportJobPayload {
            raw_input_path_utf8: raw_gif.to_string_lossy().into_owned(),
            final_output_path_utf8: out_mp4.to_string_lossy().into_owned(),
            trace_id: "ut-srt-sidecar".to_string(),
            timeline: StudioTimelineData {
                source_width: 0,
                source_height: 0,
                fps: 10,
                duration_ms: 600,
                cut_segments: vec![StudioCutSegment {
                    start_ms: 0,
                    end_ms: 200,
                    speed_factor: 0.0,
                    enabled: true,
                }],
                captions: vec![
                    StudioCaptionSegment {
                        start_ms: 20,
                        end_ms: 180,
                        text: "已剪除段字幕".to_string(),
                    },
                    StudioCaptionSegment {
                        start_ms: 220,
                        end_ms: 560,
                        text: "保留段有效字幕".to_string(),
                    },
                ],
                ..StudioTimelineData::default()
            },
            config: StudioRenderConfig {
                export_srt_sidecar: true,
                auto_captions_enabled: false,
                ..StudioRenderConfig::default()
            },
            export_opts: StudioExportOptions {
                format: StudioExportFormat::Mp4H264,
                fps: 10,
                ..StudioExportOptions::default()
            },
        };
        std::fs::write(&job_json, payload.to_json_string().unwrap()).unwrap();

        let mut pipe = Vec::new();
        let cancel = Arc::new(AtomicBool::new(false));
        let st = StudioExportHandler::new()
            .execute_job_on_stream(&job_json, &mut pipe, &cancel)
            .unwrap();
        assert_eq!(st, ExportProgressState::DoneOk);

        let srt_path = out_mp4.with_extension("srt");
        assert!(srt_path.is_file(), "export_srt_sidecar must write sibling .srt file");
        let srt_bytes = std::fs::read(&srt_path).unwrap();
        assert!(srt_bytes.starts_with(&[0xEF, 0xBB, 0xBF]));
        let srt_txt = String::from_utf8_lossy(&srt_bytes[3..]);
        assert!(!srt_txt.contains("已剪除段字幕"));
        assert!(srt_txt.contains("保留段有效字幕"));
        assert!(srt_txt.contains("00:00:00,020 --> 00:00:00,360"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compositor_consumes_baked_spotlight_rect_and_click_squish_tilt_for_wysiwyg() {
        let src = ImageBuf::filled_bgra(320, 180, PixelFormat::Bgra8Straight, [200, 200, 200, 255])
            .unwrap();
        let cfg = StudioRenderConfig {
            zoom_mode: t3k_capture_record::studio_timeline::StudioZoomMode::Motion3D,
            smooth_cursor_enabled: true,
            cursor_scale: 1.5,
            padding_ratio: 0.0,
            corner_radius: 0.0,
            auto_frame_enabled: false,
            focus_spotlight_dim: 0.45,
            ..StudioRenderConfig::default()
        };
        let eval = StudioEvaluatedFrame {
            pts_ms: 560,
            source_width: 320.0,
            source_height: 180.0,
            camera: t3k_capture_record::studio_timeline::StudioCameraFrameState {
                center_x: 160.0,
                center_y: 90.0,
                zoom: 1.5,
                crop_x: 53.33,
                crop_y: 30.0,
                crop_w: 213.33,
                crop_h: 120.0,
                tilt_yaw_deg: 3.4,
                tilt_pitch_deg: -1.6,
            },
            smooth_cursor_x: 160.0,
            smooth_cursor_y: 90.0,
            click_scale: 0.79,
            click_tilt_deg: -3.4,
            spotlight_alpha: 1.0,
            spotlight_center_x: 160.0,
            spotlight_center_y: 90.0,
            spotlight_half_w: 48.0,
            spotlight_half_h: 28.0,
            ..StudioEvaluatedFrame::default()
        };
        let out = super::super::studio_compositor::compose_studio_export_frame_with_motion(
            &src,
            &eval,
            &cfg,
            320,
            180,
            &[],
            &[],
            None,
            None,
            None,
        )
        .unwrap();
        let pixels = out.as_bytes();
        assert_eq!(pixels.len(), 320 * 180 * 4);
        // Spotlight interior pixel (away from exact cursor at 160,90) stays brighter than darkened outer corner
        let inside_idx = ((90 * 320) + 190) * 4;
        let outside_idx = ((10 * 320) + 10) * 4;
        assert!(
            pixels[inside_idx] > pixels[outside_idx] + 20,
            "spotlight interior pixel ({}) must be visibly brighter than darkened exterior ({})",
            pixels[inside_idx],
            pixels[outside_idx]
        );
    }
}
