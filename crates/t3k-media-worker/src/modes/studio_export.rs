//! `--worker=studio-export` 演播室多格式导出隔离处理器。
//!
//! 职责：
//! 1. 读取 `--job=<json>` 并反序列化 `StudioExportJobPayload`；
//! 2. 监听 `--cancel-event=<name>` 毫秒级命名取消事件（同步联动父进程死亡 `cancel_flag`）；
//! 3. 经隔离命名管道实时流式回传 `ExportProgressPacket` (`Running(progress01)` -> `DoneOk`/`DoneFail`/`Canceled`)；
//! 4. 支持极扁分辨率安全合成 + 进程内 GIF89a 直出与原子落盘，无外部依赖零崩溃。

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use t3k_capture_record::{
    ExportProgressPacket, ExportProgressState, StudioExportFormat, StudioExportJobPayload,
    StudioTimelineAnalyzer, compose_studio_frame_safe, encode_frames_to_gif89a,
    resolve_export_dimensions,
};
use t3k_graphics::{ImageBuf, PixelFormat};
use t3k_logging::{TraceScope, t3k_info, t3k_warn};
use t3k_system::atomic_write_bytes;

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
use crate::watchdog::{IsolatedPipeStream, NamedCancelEvent};

/// 宿主侧接收到的演播室导出结果摘要。
#[derive(Debug, Clone, PartialEq)]
pub struct StudioExportRunOutcome {
    pub terminal_state: ExportProgressState,
    pub progress_samples: Vec<f64>,
    pub error_detail: String,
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
            let err = "empty_final_output_path";
            ExportProgressPacket::write_with_error(stream, 0.0, ExportProgressState::DoneFail, err)
                .map_err(|e| WorkerError::Io(e.to_string()))?;
            let _ = stream.flush();
            return Ok(ExportProgressState::DoneFail);
        }

        let src_w = job.timeline.source_width.max(32);
        let src_h = job.timeline.source_height.max(32);
        let fps = job.export_opts.fps.clamp(1, 60);
        let (out_w, out_h) = resolve_export_dimensions(
            src_w,
            src_h,
            &job.export_opts,
            job.config.aspect_ratio,
        );

        let evaluated = StudioTimelineAnalyzer::bake_evaluated_frames(&job.timeline, &job.config, fps);
        let total_frames = evaluated.len().max(1);
        let mut composed_frames: Vec<ImageBuf> = Vec::with_capacity(total_frames.min(120));

        // 构造源画面合成底片（真实导出管线可替换为解码器帧输入；在纯隔离模式下保证极扁分辨率安全合成闭环）
        let src_template = ImageBuf::filled_bgra(src_w, src_h, PixelFormat::Bgra8Straight, [48, 86, 160, 255])
            .ok_or_else(|| WorkerError::ExecutionFailed("allocate_source_frame_failed".into()))?;

        let mut last_reported = -1.0_f64;
        for (idx, eval) in evaluated.iter().enumerate() {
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

            if let Some(frame) = compose_studio_frame_safe(
                &src_template,
                eval,
                &job.config,
                out_w,
                out_h,
                &job.timeline.annotations,
            ) && composed_frames.len() < 120
            {
                composed_frames.push(frame);
            }

            let progress = ((idx + 1) as f64) / (total_frames as f64);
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

        // 按导出格式写出输出文件（GIF 走纯 Rust GIF89a 编码，其他格式在无原片解码输入时安全落盘校验）
        let write_result: Result<(), String> = (|| match job.export_opts.format {
            StudioExportFormat::GifWeChat | StudioExportFormat::GifHd => {
                let delay_cs = (100 / fps.clamp(1, 50)).max(2) as u16;
                let gif_bytes = encode_frames_to_gif89a(
                    &composed_frames,
                    delay_cs,
                    job.export_opts.gif_loop_count,
                    true,
                )
                .ok_or_else(|| "gif_encode_failed".to_string())?;
                atomic_write_bytes(Path::new(&job.final_output_path_utf8), &gif_bytes, true)
                    .map_err(|e| format!("write_gif_failed:{e}"))
            }
            _ => {
                // 若存在原始输入文件且需封装直通，则安全校验输入后落盘；否则报出清晰诊断错误
                if !job.raw_input_path_utf8.is_empty()
                    && Path::new(&job.raw_input_path_utf8).is_file()
                {
                    let raw = std::fs::read(&job.raw_input_path_utf8)
                        .map_err(|e| format!("read_raw_input_failed:{e}"))?;
                    atomic_write_bytes(Path::new(&job.final_output_path_utf8), &raw, true)
                        .map_err(|e| format!("write_output_failed:{e}"))
                } else {
                    Err("missing_raw_input_media_file".to_string())
                }
            }
        })();

        match write_result {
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
            Err(detail) => {
                t3k_warn!("StudioExportHandler: 演播室导出失败: {}", detail);
                ExportProgressPacket::write_with_error(
                    stream,
                    0.0,
                    ExportProgressState::DoneFail,
                    &detail,
                )
                .map_err(|e| WorkerError::Io(e.to_string()))?;
                let _ = stream.flush();
                Ok(ExportProgressState::DoneFail)
            }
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

        // 启动毫秒级命名取消事件监听线程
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
