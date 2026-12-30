//! 录屏宿主侧音频采集与 `T3RE v1` 编码管道会话协调器 (`record_session.rs`)。
//!
//! 架构边界铁律：
//! - 零跨边界依赖：严禁引用 `t3k-media-worker` 或 `RecordEncodeHostClient`；
//! - 仅使用纯协议原语 `crate::worker_protocol::{RecCmdHeader, RecCommand, RecAudioChunkWire}`
//!   通过 `RecAudioChunkSink` / `RecordEncodePipeWriter<W: Write>` 写入命名管道或任意字节流；
//! - 在 P1 主进程保持 0 GPU、0 静态链接 FFmpeg，提供启停/暂停/恢复/实时电平回调与 100ns PTS 步进。

use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::constants::{MF_DEFAULT_AUDIO_FRAME_SAMPLES, MF_HNS_PER_SECOND};
use crate::wasapi_capture::{
    AudioCaptureOptions, AudioCaptureStatus, WASAPI_MIX_BLOCK_FRAMES, WASAPI_OUTPUT_CHANNELS,
    WASAPI_OUTPUT_SAMPLE_RATE, WasapiAudioCapture,
};
use crate::worker_protocol::{
    ProtocolError, RecAckWire, RecAudioChunkWire, RecCmdHeader, RecCommand, RecInitReplyWire,
    RecInitWire, read_ipc_string, write_ipc_string,
};

/// `RecAudioChunkWire::reserved` 标志：PTS 为采样索引（兼容历史样本计数语义）。
pub const REC_AUDIO_PTS_UNIT_SAMPLES: u32 = 0;
/// `RecAudioChunkWire::reserved` 标志：PTS 为 100ns (`HNS`) 时间戳。
pub const REC_AUDIO_PTS_UNIT_100NS: u32 = 1;

/// 将采样数换算为 100ns (`HNS`) 时间戳。
#[inline]
pub const fn samples_to_hns(samples: i64, sample_rate: u32) -> i64 {
    if sample_rate == 0 {
        return 0;
    }
    (samples * MF_HNS_PER_SECOND) / (sample_rate as i64)
}

/// 将 100ns (`HNS`) 时间戳换算为采样数。
#[inline]
pub const fn hns_to_samples(hns: i64, sample_rate: u32) -> i64 {
    if sample_rate == 0 {
        return 0;
    }
    (hns * (sample_rate as i64)) / MF_HNS_PER_SECOND
}

/// 纯协议音频块发送抽象（宿主侧零 Worker 依赖）。
pub trait RecAudioChunkSink: Send {
    fn send_audio_chunk(
        &mut self,
        samples_interleaved_f32: &[f32],
        nb_samples: u32,
        channels: u32,
        pts_100ns: i64,
    ) -> Result<bool, String>;

    fn flush_sink(&mut self) -> Result<(), String> {
        Ok(())
    }
}

/// 纯协议单向管道写入器：将 `RecCmdHeader(AudioChunk)` + `RecAudioChunkWire` + LE `f32` PCM 写入 `W`。
pub struct RecordEncodePipeWriter<W: Write + Send> {
    writer: W,
    raw_scratch: Vec<u8>,
    pts_unit_flag: u32,
    chunks_written: u64,
    samples_written: u64,
}

impl<W: Write + Send> RecordEncodePipeWriter<W> {
    pub fn new(writer: W) -> Self {
        Self {
            writer,
            raw_scratch: Vec::with_capacity(4096),
            pts_unit_flag: REC_AUDIO_PTS_UNIT_100NS,
            chunks_written: 0,
            samples_written: 0,
        }
    }

    /// 配置 `RecAudioChunkWire::reserved` 的 PTS 单位标志（默认 `REC_AUDIO_PTS_UNIT_100NS`）。
    pub fn with_pts_unit_flag(mut self, flag: u32) -> Self {
        self.pts_unit_flag = flag;
        self
    }

    pub const fn chunks_written(&self) -> u64 {
        self.chunks_written
    }

    pub const fn samples_written(&self) -> u64 {
        self.samples_written
    }

    pub fn into_inner(self) -> W {
        self.writer
    }

    /// 编码并写入一条完整的 `T3RE v1 AudioChunk` 协议帧。
    pub fn write_audio_chunk(
        &mut self,
        samples_interleaved_f32: &[f32],
        nb_samples: u32,
        channels: u32,
        pts: i64,
    ) -> Result<(), ProtocolError> {
        let expected_samples = (nb_samples as usize).saturating_mul(channels as usize);
        if expected_samples == 0 || samples_interleaved_f32.len() < expected_samples {
            return Err(ProtocolError::InvalidPayload("audio chunk sample count mismatch"));
        }
        let byte_count = (expected_samples * std::mem::size_of::<f32>()) as u32;

        RecCmdHeader::new(RecCommand::AudioChunk).write_to(&mut self.writer)?;
        let hdr = RecAudioChunkWire {
            pts,
            nb_samples: nb_samples as i32,
            channels: channels as i32,
            byte_count,
            reserved: self.pts_unit_flag,
        };
        hdr.write_to(&mut self.writer)?;

        self.raw_scratch.clear();
        self.raw_scratch.reserve(byte_count as usize);
        for &s in &samples_interleaved_f32[..expected_samples] {
            let safe = if s.is_finite() { s } else { 0.0 };
            self.raw_scratch.extend_from_slice(&safe.to_le_bytes());
        }
        self.writer.write_all(&self.raw_scratch)?;
        self.writer.flush()?;

        self.chunks_written = self.chunks_written.saturating_add(1);
        self.samples_written = self.samples_written.saturating_add(nb_samples as u64);
        Ok(())
    }
}

impl<W: Write + Send> RecAudioChunkSink for RecordEncodePipeWriter<W> {
    fn send_audio_chunk(
        &mut self,
        samples_interleaved_f32: &[f32],
        nb_samples: u32,
        channels: u32,
        pts_100ns: i64,
    ) -> Result<bool, String> {
        self.write_audio_chunk(samples_interleaved_f32, nb_samples, channels, pts_100ns)
            .map(|()| true)
            .map_err(|e| e.to_string())
    }

    fn flush_sink(&mut self) -> Result<(), String> {
        self.writer.flush().map_err(|e| e.to_string())
    }
}

/// 双向 `T3RE v1` 管道客户端（发送 `Init`/`AudioChunk`/`Finalize`/`Abort` 并成对消费 `RecAckWire` 防止管道死锁）。
pub struct RecordEncodePipeChannel<R: Read + Send, W: Write + Send> {
    reader: R,
    writer: RecordEncodePipeWriter<W>,
    acks_consumed: u64,
}

impl<R: Read + Send, W: Write + Send> RecordEncodePipeChannel<R, W> {
    pub fn new(reader: R, writer: W) -> Self {
        Self {
            reader,
            writer: RecordEncodePipeWriter::new(writer),
            acks_consumed: 0,
        }
    }

    pub const fn chunks_written(&self) -> u64 {
        self.writer.chunks_written()
    }

    pub const fn acks_consumed(&self) -> u64 {
        self.acks_consumed
    }

    /// 发送 `Init` 握手并返回编码器初始化回报。
    pub fn send_init(
        &mut self,
        init_wire: &RecInitWire,
        shm_name: &str,
        output_path_utf8: &str,
        trace_id: &str,
        blocked_codecs_csv: &str,
    ) -> Result<(RecInitReplyWire, String, String), ProtocolError> {
        RecCmdHeader::new(RecCommand::Init).write_to(&mut self.writer.writer)?;
        init_wire.write_to(&mut self.writer.writer)?;
        write_ipc_string(&mut self.writer.writer, shm_name)?;
        write_ipc_string(&mut self.writer.writer, output_path_utf8)?;
        write_ipc_string(&mut self.writer.writer, trace_id)?;
        write_ipc_string(&mut self.writer.writer, "")?;
        write_ipc_string(&mut self.writer.writer, blocked_codecs_csv)?;
        self.writer.writer.flush()?;

        let reply = RecInitReplyWire::read_from(&mut self.reader)?;
        let enc_name = read_ipc_string(&mut self.reader)?;
        let audio_name = read_ipc_string(&mut self.reader)?;
        Ok((reply, enc_name, audio_name))
    }

    /// 发送 `Finalize` 指令并消费最终 `RecAckWire`，返回 `(finalize_ok, close_ok)`。
    pub fn send_finalize(&mut self) -> Result<(bool, bool), ProtocolError> {
        RecCmdHeader::new(RecCommand::Finalize).write_to(&mut self.writer.writer)?;
        self.writer.writer.flush()?;
        let ack = RecAckWire::read_from(&mut self.reader)?;
        self.acks_consumed = self.acks_consumed.saturating_add(1);
        Ok((ack.ok != 0, ack.extra != 0))
    }

    /// 发送 `Abort` 指令中止会话。
    pub fn send_abort(&mut self) -> Result<(), ProtocolError> {
        RecCmdHeader::new(RecCommand::Abort).write_to(&mut self.writer.writer)?;
        self.writer.writer.flush()?;
        Ok(())
    }
}

impl<R: Read + Send, W: Write + Send> RecAudioChunkSink for RecordEncodePipeChannel<R, W> {
    fn send_audio_chunk(
        &mut self,
        samples_interleaved_f32: &[f32],
        nb_samples: u32,
        channels: u32,
        pts_100ns: i64,
    ) -> Result<bool, String> {
        self.writer
            .write_audio_chunk(samples_interleaved_f32, nb_samples, channels, pts_100ns)
            .map_err(|e| e.to_string())?;
        let ack = RecAckWire::read_from(&mut self.reader).map_err(|e| e.to_string())?;
        self.acks_consumed = self.acks_consumed.saturating_add(1);
        Ok(ack.ok != 0)
    }

    fn flush_sink(&mut self) -> Result<(), String> {
        self.writer.flush_sink()
    }
}

/// 单句柄双向流适配器（用于 Win32 Named Pipe / `File` 等单一 `Read + Write` 流直接成对发送帧并消费 `RecAckWire`）。
pub struct RecordEncodeDuplexChannel<S: Read + Write + Send> {
    stream: S,
    raw_scratch: Vec<u8>,
    pts_unit_flag: u32,
    chunks_written: u64,
    samples_written: u64,
    acks_consumed: u64,
}

impl<S: Read + Write + Send> RecordEncodeDuplexChannel<S> {
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            raw_scratch: Vec::with_capacity(4096),
            pts_unit_flag: REC_AUDIO_PTS_UNIT_100NS,
            chunks_written: 0,
            samples_written: 0,
            acks_consumed: 0,
        }
    }

    pub const fn chunks_written(&self) -> u64 {
        self.chunks_written
    }

    pub const fn samples_written(&self) -> u64 {
        self.samples_written
    }

    pub const fn acks_consumed(&self) -> u64 {
        self.acks_consumed
    }

    pub fn stream_mut(&mut self) -> &mut S {
        &mut self.stream
    }

    pub fn send_init(
        &mut self,
        init_wire: &RecInitWire,
        shm_name: &str,
        output_path_utf8: &str,
        trace_id: &str,
        blocked_codecs_csv: &str,
    ) -> Result<(RecInitReplyWire, String, String), ProtocolError> {
        RecCmdHeader::new(RecCommand::Init).write_to(&mut self.stream)?;
        init_wire.write_to(&mut self.stream)?;
        write_ipc_string(&mut self.stream, shm_name)?;
        write_ipc_string(&mut self.stream, output_path_utf8)?;
        write_ipc_string(&mut self.stream, trace_id)?;
        write_ipc_string(&mut self.stream, "")?;
        write_ipc_string(&mut self.stream, blocked_codecs_csv)?;
        self.stream.flush()?;

        let reply = RecInitReplyWire::read_from(&mut self.stream)?;
        let enc_name = read_ipc_string(&mut self.stream)?;
        let audio_name = read_ipc_string(&mut self.stream)?;
        Ok((reply, enc_name, audio_name))
    }

    pub fn send_finalize(&mut self) -> Result<(bool, bool), ProtocolError> {
        RecCmdHeader::new(RecCommand::Finalize).write_to(&mut self.stream)?;
        self.stream.flush()?;
        let ack = RecAckWire::read_from(&mut self.stream)?;
        self.acks_consumed = self.acks_consumed.saturating_add(1);
        Ok((ack.ok != 0, ack.extra != 0))
    }

    pub fn send_abort(&mut self) -> Result<(), ProtocolError> {
        RecCmdHeader::new(RecCommand::Abort).write_to(&mut self.stream)?;
        self.stream.flush()?;
        Ok(())
    }
}

impl<S: Read + Write + Send> RecAudioChunkSink for RecordEncodeDuplexChannel<S> {
    fn send_audio_chunk(
        &mut self,
        samples_interleaved_f32: &[f32],
        nb_samples: u32,
        channels: u32,
        pts_100ns: i64,
    ) -> Result<bool, String> {
        let expected_samples = (nb_samples as usize).saturating_mul(channels as usize);
        if expected_samples == 0 || samples_interleaved_f32.len() < expected_samples {
            return Err("audio chunk sample count mismatch".to_string());
        }
        let byte_count = (expected_samples * std::mem::size_of::<f32>()) as u32;

        RecCmdHeader::new(RecCommand::AudioChunk)
            .write_to(&mut self.stream)
            .map_err(|e| e.to_string())?;
        let hdr = RecAudioChunkWire {
            pts: pts_100ns,
            nb_samples: nb_samples as i32,
            channels: channels as i32,
            byte_count,
            reserved: self.pts_unit_flag,
        };
        hdr.write_to(&mut self.stream).map_err(|e| e.to_string())?;

        self.raw_scratch.clear();
        self.raw_scratch.reserve(byte_count as usize);
        for &s in &samples_interleaved_f32[..expected_samples] {
            let safe = if s.is_finite() { s } else { 0.0 };
            self.raw_scratch.extend_from_slice(&safe.to_le_bytes());
        }
        self.stream
            .write_all(&self.raw_scratch)
            .map_err(|e| e.to_string())?;
        self.stream.flush().map_err(|e| e.to_string())?;

        let ack = RecAckWire::read_from(&mut self.stream).map_err(|e| e.to_string())?;
        self.chunks_written = self.chunks_written.saturating_add(1);
        self.samples_written = self.samples_written.saturating_add(nb_samples as u64);
        self.acks_consumed = self.acks_consumed.saturating_add(1);
        Ok(ack.ok != 0)
    }

    fn flush_sink(&mut self) -> Result<(), String> {
        self.stream.flush().map_err(|e| e.to_string())
    }
}

/// 线程安全共享音频发送端适配器（便于视频帧与音频帧互斥共用同一双向管道）。
pub struct SharedAudioChunkSink<T: RecAudioChunkSink + ?Sized>(pub Arc<Mutex<T>>);

impl<T: RecAudioChunkSink + ?Sized> Clone for SharedAudioChunkSink<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T: RecAudioChunkSink + ?Sized> RecAudioChunkSink for SharedAudioChunkSink<T> {
    fn send_audio_chunk(
        &mut self,
        samples_interleaved_f32: &[f32],
        nb_samples: u32,
        channels: u32,
        pts_100ns: i64,
    ) -> Result<bool, String> {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.send_audio_chunk(samples_interleaved_f32, nb_samples, channels, pts_100ns)
    }

    fn flush_sink(&mut self) -> Result<(), String> {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        g.flush_sink()
    }
}

/// 可插拔音频采集源抽象（默认由 `WasapiAudioCapture` 实现，亦支持确定性测试源注入）。
pub trait AudioCaptureSource: Send {
    fn start_capture(&mut self, options: AudioCaptureOptions) -> bool;
    fn stop_capture(&mut self);
    fn set_paused(&self, paused: bool);
    fn reset_and_resume_for_sync_start(&self);
    fn set_volumes(&self, system_volume: f32, microphone_volume: f32);
    fn set_system_muted(&self, muted: bool);
    fn set_microphone_muted(&self, muted: bool);
    fn read_frames(&self, frame_count: usize, output: &mut Vec<f32>) -> bool;
    fn status(&self) -> AudioCaptureStatus;
}

impl AudioCaptureSource for WasapiAudioCapture {
    fn start_capture(&mut self, options: AudioCaptureOptions) -> bool {
        self.start(options)
    }
    fn stop_capture(&mut self) {
        self.stop();
    }
    fn set_paused(&self, paused: bool) {
        self.set_paused(paused);
    }
    fn reset_and_resume_for_sync_start(&self) {
        self.reset_and_resume_for_sync_start();
    }
    fn set_volumes(&self, system_volume: f32, microphone_volume: f32) {
        self.set_volumes(system_volume, microphone_volume);
    }
    fn set_system_muted(&self, muted: bool) {
        self.set_system_muted(muted);
    }
    fn set_microphone_muted(&self, muted: bool) {
        self.set_microphone_muted(muted);
    }
    fn read_frames(&self, frame_count: usize, output: &mut Vec<f32>) -> bool {
        self.read_frames(frame_count, output)
    }
    fn status(&self) -> AudioCaptureStatus {
        self.status()
    }
}

/// 无管道消费器（仅用于电平监控或纯视频录制时保持接口统一）。
#[derive(Debug, Default)]
pub struct NullAudioChunkSink {
    pub chunks_seen: u64,
    pub samples_seen: u64,
    pub last_pts_100ns: i64,
}

impl RecAudioChunkSink for NullAudioChunkSink {
    fn send_audio_chunk(
        &mut self,
        _samples_interleaved_f32: &[f32],
        nb_samples: u32,
        _channels: u32,
        pts_100ns: i64,
    ) -> Result<bool, String> {
        self.chunks_seen = self.chunks_seen.saturating_add(1);
        self.samples_seen = self.samples_seen.saturating_add(nb_samples as u64);
        self.last_pts_100ns = pts_100ns;
        Ok(true)
    }
}

/// 录制会话配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordSessionConfig {
    pub session_id: String,
    pub audio_options: AudioCaptureOptions,
    pub sample_rate: u32,
    pub channels: u32,
    pub chunk_frame_samples: u32,
    /// 是否在倒计时预热期间暂停推流（为 `true` 时采集源预热但绝不向编码器发包，
    /// 直到调用 `reset_and_resume_for_sync_start()` 才从 `pts = 0` 精确起推）。
    #[serde(default)]
    pub start_paused: bool,
}

impl Default for RecordSessionConfig {
    fn default() -> Self {
        Self {
            session_id: "rec_default".to_string(),
            audio_options: AudioCaptureOptions::default(),
            sample_rate: WASAPI_OUTPUT_SAMPLE_RATE,
            channels: WASAPI_OUTPUT_CHANNELS as u32,
            chunk_frame_samples: MF_DEFAULT_AUDIO_FRAME_SAMPLES,
            start_paused: false,
        }
    }
}

/// 录制会话实时运行快照（含电平与 100ns PTS 进度）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordSessionStatus {
    pub session_id: String,
    pub running: bool,
    pub paused: bool,
    pub elapsed_ms: u64,
    pub audio_chunks_sent: u64,
    pub audio_samples_sent: u64,
    pub last_audio_pts_100ns: i64,
    pub capture_status: AudioCaptureStatus,
    pub sink_error: String,
}

/// 录制实时电平回调类型。
pub type RecordSessionMeterCallback = Arc<dyn Fn(&RecordSessionStatus) + Send + Sync>;

#[derive(Default)]
struct ActiveClockState {
    accumulated_active_ms: u64,
    resumed_at: Option<Instant>,
}

impl ActiveClockState {
    fn start_now(&mut self) {
        self.accumulated_active_ms = 0;
        self.resumed_at = Some(Instant::now());
    }

    fn pause_now(&mut self) {
        if let Some(resumed) = self.resumed_at.take() {
            self.accumulated_active_ms = self
                .accumulated_active_ms
                .saturating_add(resumed.elapsed().as_millis() as u64);
        }
    }

    fn resume_now(&mut self) {
        if self.resumed_at.is_none() {
            self.resumed_at = Some(Instant::now());
        }
    }

    fn elapsed_ms(&self) -> u64 {
        let cur = self
            .resumed_at
            .map_or(0, |t| t.elapsed().as_millis() as u64);
        self.accumulated_active_ms.saturating_add(cur)
    }
}

struct SessionRuntimeShared {
    session_id: String,
    running: AtomicBool,
    paused: AtomicBool,
    stop_requested: AtomicBool,
    sync_reset_epoch: AtomicU64,
    audio_chunks_sent: AtomicU64,
    audio_samples_sent: AtomicU64,
    last_audio_pts_100ns: Mutex<i64>,
    sink_error: Mutex<String>,
    clock: Mutex<ActiveClockState>,
    wake_cv: Condvar,
    wake_mutex: Mutex<()>,
}

impl SessionRuntimeShared {
    fn new_inactive() -> Self {
        Self {
            session_id: String::new(),
            running: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            sync_reset_epoch: AtomicU64::new(0),
            audio_chunks_sent: AtomicU64::new(0),
            audio_samples_sent: AtomicU64::new(0),
            last_audio_pts_100ns: Mutex::new(0),
            sink_error: Mutex::new(String::new()),
            clock: Mutex::new(ActiveClockState::default()),
            wake_cv: Condvar::new(),
            wake_mutex: Mutex::new(()),
        }
    }

    fn elapsed_ms(&self) -> u64 {
        self.clock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .elapsed_ms()
    }
}

/// 录制音频会话协调器：驱动 `AudioCaptureSource`、节拍推进 100ns PTS、推送 `RecAudioChunkWire` 至编码管道。
pub struct RecordSessionCoordinator {
    capture: Arc<Mutex<Box<dyn AudioCaptureSource>>>,
    shared: Arc<SessionRuntimeShared>,
    pump_thread: Option<JoinHandle<()>>,
}

impl Default for RecordSessionCoordinator {
    fn default() -> Self {
        Self::new()
    }
}

impl RecordSessionCoordinator {
    pub fn new() -> Self {
        Self::with_capture_source(Box::new(WasapiAudioCapture::new()))
    }

    /// 使用自定义 `AudioCaptureSource` 构造协调器（默认生产路径使用 `WasapiAudioCapture`）。
    pub fn with_capture_source(source: Box<dyn AudioCaptureSource>) -> Self {
        Self {
            capture: Arc::new(Mutex::new(source)),
            shared: Arc::new(SessionRuntimeShared::new_inactive()),
            pump_thread: None,
        }
    }

    /// 启动录制音频会话（即使底层无声卡设备也允许挂载空会话并返回 `audio_active = false`，
    /// 期间仍按周期触发 `meter_cb` 上报 `mic=0.0, sys=0.0` 与扣除了暂停时长的 `elapsed_ms`）。
    pub fn start(
        &mut self,
        cfg: RecordSessionConfig,
        mut sink: Box<dyn RecAudioChunkSink>,
        meter_cb: Option<RecordSessionMeterCallback>,
    ) -> bool {
        self.stop();

        let initial_paused = cfg.start_paused || cfg.audio_options.start_paused;
        let audio_active = {
            let mut cap = self.capture.lock().unwrap_or_else(|e| e.into_inner());
            if cfg.audio_options.system_audio || cfg.audio_options.microphone {
                let mut opts = cfg.audio_options.clone();
                opts.start_paused = initial_paused;
                let ok = cap.start_capture(opts);
                if ok {
                    if initial_paused {
                        cap.set_paused(true);
                    } else {
                        cap.reset_and_resume_for_sync_start();
                    }
                }
                ok
            } else {
                false
            }
        };

        let mut clock_init = ActiveClockState::default();
        if !initial_paused {
            clock_init.start_now();
        }

        self.shared = Arc::new(SessionRuntimeShared {
            session_id: cfg.session_id.clone(),
            running: AtomicBool::new(true),
            paused: AtomicBool::new(initial_paused),
            stop_requested: AtomicBool::new(false),
            sync_reset_epoch: AtomicU64::new(0),
            audio_chunks_sent: AtomicU64::new(0),
            audio_samples_sent: AtomicU64::new(0),
            last_audio_pts_100ns: Mutex::new(0),
            sink_error: Mutex::new(String::new()),
            clock: Mutex::new(clock_init),
            wake_cv: Condvar::new(),
            wake_mutex: Mutex::new(()),
        });

        let capture_ref = Arc::clone(&self.capture);
        let shared_ref = Arc::clone(&self.shared);
        let sample_rate = cfg.sample_rate.max(8_000);
        let channels = cfg.channels.clamp(1, 2);
        let chunk_frames = cfg
            .chunk_frame_samples
            .max(WASAPI_MIX_BLOCK_FRAMES as u32) as usize;
        let session_id = cfg.session_id;

        if let Ok(handle) = thread::Builder::new()
            .name("t3k-record-audio-pump".to_string())
            .spawn(move || {
                let mut pcm_buf = Vec::with_capacity(chunk_frames * (channels as usize));
                let mut audio_sample_index: i64 = 0;
                let mut accounted_dropped: u64 = 0;
                let mut observed_sync_epoch = shared_ref.sync_reset_epoch.load(Ordering::Acquire);
                let mut last_meter_emit = Instant::now() - Duration::from_millis(50);

                while !shared_ref.stop_requested.load(Ordering::Acquire) {
                    let cur_sync_epoch = shared_ref.sync_reset_epoch.load(Ordering::Acquire);
                    if cur_sync_epoch != observed_sync_epoch {
                        observed_sync_epoch = cur_sync_epoch;
                        audio_sample_index = 0;
                        accounted_dropped = 0;
                    }

                    let is_paused = shared_ref.paused.load(Ordering::Acquire);
                    if is_paused {
                        let g = shared_ref.wake_mutex.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = shared_ref.wake_cv.wait_timeout(g, Duration::from_millis(25));
                        continue;
                    }

                    let mut did_work = false;
                    if audio_active {
                        let read_ok = {
                            let cap = capture_ref.lock().unwrap_or_else(|e| e.into_inner());
                            cap.read_frames(chunk_frames, &mut pcm_buf)
                        };
                        if read_ok {
                            did_work = true;
                            let pts_100ns = samples_to_hns(audio_sample_index, sample_rate);
                            audio_sample_index += chunk_frames as i64;

                            match sink.send_audio_chunk(
                                &pcm_buf,
                                chunk_frames as u32,
                                channels,
                                pts_100ns,
                            ) {
                                Ok(true) => {
                                    shared_ref.audio_chunks_sent.fetch_add(1, Ordering::Relaxed);
                                    shared_ref
                                        .audio_samples_sent
                                        .fetch_add(chunk_frames as u64, Ordering::Relaxed);
                                    *shared_ref
                                        .last_audio_pts_100ns
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner()) = pts_100ns;
                                }
                                Ok(false) => {
                                    *shared_ref
                                        .sink_error
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner()) =
                                        "audio_sink_rejected_chunk".to_string();
                                }
                                Err(err) => {
                                    *shared_ref
                                        .sink_error
                                        .lock()
                                        .unwrap_or_else(|e| e.into_inner()) = err;
                                }
                            }
                        }
                    }

                    let cap_status = if audio_active {
                        let st = capture_ref
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .status();
                        if st.dropped_frames > accounted_dropped {
                            let delta = st.dropped_frames - accounted_dropped;
                            audio_sample_index += delta as i64;
                            accounted_dropped = st.dropped_frames;
                        }
                        st
                    } else {
                        AudioCaptureStatus::default()
                    };

                    if last_meter_emit.elapsed() >= Duration::from_millis(50) {
                        last_meter_emit = Instant::now();
                        if let Some(cb) = meter_cb.as_ref() {
                            let status = RecordSessionStatus {
                                session_id: session_id.clone(),
                                running: true,
                                paused: false,
                                elapsed_ms: shared_ref.elapsed_ms(),
                                audio_chunks_sent: shared_ref
                                    .audio_chunks_sent
                                    .load(Ordering::Relaxed),
                                audio_samples_sent: shared_ref
                                    .audio_samples_sent
                                    .load(Ordering::Relaxed),
                                last_audio_pts_100ns: *shared_ref
                                    .last_audio_pts_100ns
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner()),
                                capture_status: cap_status,
                                sink_error: shared_ref
                                    .sink_error
                                    .lock()
                                    .unwrap_or_else(|e| e.into_inner())
                                    .clone(),
                            };
                            cb(&status);
                        }
                    }

                    if !did_work {
                        let g = shared_ref.wake_mutex.lock().unwrap_or_else(|e| e.into_inner());
                        let _ = shared_ref.wake_cv.wait_timeout(g, Duration::from_millis(8));
                    }
                }

                let _ = sink.flush_sink();
            })
        {
            self.pump_thread = Some(handle);
        }

        audio_active
    }

    pub fn pause(&mut self) {
        if !self.shared.running.load(Ordering::Acquire) || self.shared.paused.load(Ordering::Acquire) {
            return;
        }
        self.shared
            .clock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pause_now();
        self.shared.paused.store(true, Ordering::Release);
        self.capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_paused(true);
        self.shared.wake_cv.notify_all();
    }

    pub fn resume(&mut self) {
        if !self.shared.running.load(Ordering::Acquire) || !self.shared.paused.load(Ordering::Acquire) {
            return;
        }
        self.shared
            .clock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .resume_now();
        self.capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_paused(false);
        self.shared.paused.store(false, Ordering::Release);
        self.shared.wake_cv.notify_all();
    }

    /// 倒计时归零 + DWM 消隐后触发音画零点锁相：
    /// 清空底层采集预热残留缓冲区、将音视频时间基准重置为 `pts = 0` 并恢复向编码器推流。
    pub fn reset_and_resume_for_sync_start(&mut self) {
        if !self.shared.running.load(Ordering::Acquire) {
            return;
        }
        self.capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reset_and_resume_for_sync_start();
        self.shared
            .clock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .start_now();
        self.shared.audio_chunks_sent.store(0, Ordering::Release);
        self.shared.audio_samples_sent.store(0, Ordering::Release);
        *self
            .shared
            .last_audio_pts_100ns
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = 0;
        self.shared.sync_reset_epoch.fetch_add(1, Ordering::AcqRel);
        self.shared.paused.store(false, Ordering::Release);
        self.shared.wake_cv.notify_all();
    }

    pub fn set_volumes(&self, system_volume: f32, microphone_volume: f32) {
        self.capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_volumes(system_volume, microphone_volume);
    }

    pub fn set_system_muted(&self, muted: bool) {
        self.capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_system_muted(muted);
    }

    pub fn set_microphone_muted(&self, muted: bool) {
        self.capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_microphone_muted(muted);
    }

    pub fn elapsed_ms(&self) -> u64 {
        self.shared.elapsed_ms()
    }

    pub fn status(&self) -> RecordSessionStatus {
        let cap_status = self
            .capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status();
        RecordSessionStatus {
            session_id: self.shared.session_id.clone(),
            running: self.shared.running.load(Ordering::Acquire),
            paused: self.shared.paused.load(Ordering::Acquire),
            elapsed_ms: self.elapsed_ms(),
            audio_chunks_sent: self.shared.audio_chunks_sent.load(Ordering::Relaxed),
            audio_samples_sent: self.shared.audio_samples_sent.load(Ordering::Relaxed),
            last_audio_pts_100ns: *self
                .shared
                .last_audio_pts_100ns
                .lock()
                .unwrap_or_else(|e| e.into_inner()),
            capture_status: cap_status,
            sink_error: self
                .shared
                .sink_error
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone(),
        }
    }

    pub fn stop(&mut self) {
        self.shared.stop_requested.store(true, Ordering::Release);
        self.shared.running.store(false, Ordering::Release);
        self.shared.wake_cv.notify_all();
        if let Some(handle) = self.pump_thread.take() {
            let _ = handle.join();
        }
        self.capture
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stop_capture();
        self.shared
            .clock
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pause_now();
    }
}

impl Drop for RecordSessionCoordinator {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;

    #[test]
    fn hns_conversion_is_exact_for_10ms_and_reversible() {
        // 480 帧 @ 48kHz = 10ms = 100,000 (100ns units)
        assert_eq!(samples_to_hns(480, 48_000), 100_000);
        assert_eq!(hns_to_samples(100_000, 48_000), 480);
        assert_eq!(samples_to_hns(48_000, 48_000), 10_000_000);
    }

    #[test]
    fn record_encode_pipe_writer_roundtrips_audio_chunk_with_100ns_pts() {
        let mut raw_pipe = Vec::<u8>::new();
        let mut writer = RecordEncodePipeWriter::new(&mut raw_pipe);

        let samples_1 = vec![0.25f32; 480 * 2];
        let pts_1 = samples_to_hns(0, 48_000);
        assert!(writer.send_audio_chunk(&samples_1, 480, 2, pts_1).unwrap());

        let samples_2 = vec![-0.50f32; 480 * 2];
        let pts_2 = samples_to_hns(480, 48_000);
        assert!(writer.send_audio_chunk(&samples_2, 480, 2, pts_2).unwrap());
        assert_eq!(writer.chunks_written(), 2);
        assert_eq!(writer.samples_written(), 960);

        let mut cursor = Cursor::new(raw_pipe);
        for (expected_pts, expected_val) in [(0i64, 0.25f32), (100_000i64, -0.50f32)] {
            let cmd = RecCmdHeader::read_from(&mut cursor).unwrap();
            assert_eq!(cmd.command, RecCommand::AudioChunk);
            let wire = RecAudioChunkWire::read_from(&mut cursor).unwrap();
            assert_eq!(wire.pts, expected_pts);
            assert_eq!(wire.nb_samples, 480);
            assert_eq!(wire.channels, 2);
            assert_eq!(wire.byte_count, 480 * 2 * 4);
            assert_eq!(wire.reserved, REC_AUDIO_PTS_UNIT_100NS);

            let mut pcm_bytes = vec![0u8; wire.byte_count as usize];
            cursor.read_exact(&mut pcm_bytes).unwrap();
            let first = f32::from_le_bytes([pcm_bytes[0], pcm_bytes[1], pcm_bytes[2], pcm_bytes[3]]);
            assert!((first - expected_val).abs() < 1e-6);
        }
    }

    #[test]
    fn record_session_coordinator_lifecycle_pause_resume_stop() {
        let mut session = RecordSessionCoordinator::new();
        let cfg = RecordSessionConfig {
            session_id: "test_rec_1".to_string(),
            audio_options: AudioCaptureOptions {
                system_audio: false,
                microphone: false,
                ..AudioCaptureOptions::default()
            },
            ..RecordSessionConfig::default()
        };
        let sink = Box::new(NullAudioChunkSink::default());
        let _active = session.start(cfg, sink, None);
        assert!(session.status().running);

        session.pause();
        assert!(session.status().paused);

        session.resume();
        assert!(!session.status().paused);

        session.stop();
        assert!(!session.status().running);
    }

    #[test]
    fn record_session_emits_meter_without_audio_and_excludes_pause_duration() {
        let mut session = RecordSessionCoordinator::new();
        let cfg = RecordSessionConfig {
            session_id: "test_silent_meter".to_string(),
            audio_options: AudioCaptureOptions {
                system_audio: false,
                microphone: false,
                ..AudioCaptureOptions::default()
            },
            ..RecordSessionConfig::default()
        };

        let meters = Arc::new(Mutex::new(Vec::<RecordSessionStatus>::new()));
        let meters_cb = Arc::clone(&meters);
        let active = session.start(
            cfg,
            Box::new(NullAudioChunkSink::default()),
            Some(Arc::new(move |st| {
                meters_cb.lock().unwrap().push(st.clone());
            })),
        );
        assert!(!active);

        thread::sleep(Duration::from_millis(120));
        session.pause();
        let paused_elapsed = session.elapsed_ms();
        thread::sleep(Duration::from_millis(150));
        // 暂停期间挂钟耗时 150ms，但活跃录制计时不得明显增长
        let still_paused = session.elapsed_ms();
        assert!(
            still_paused.saturating_sub(paused_elapsed) <= 20,
            "elapsed advanced during pause: {paused_elapsed} -> {still_paused}"
        );

        session.resume();
        thread::sleep(Duration::from_millis(70));
        session.stop();

        let captured = meters.lock().unwrap();
        assert!(
            !captured.is_empty(),
            "无音频录制期间也必须定时触发电平回调上报 mic=0.0, sys=0.0"
        );
        for st in captured.iter() {
            assert_eq!(st.capture_status.system_peak, 0.0);
            assert_eq!(st.capture_status.microphone_peak, 0.0);
            assert!(st.elapsed_ms <= 260, "elapsed_ms 含暂停虚增: {}", st.elapsed_ms);
        }
    }

    #[test]
    fn countdown_start_paused_emits_zero_audio_chunks_and_sync_start_begins_at_pts_zero() {
        struct FakeSyncCaptureSource {
            started: AtomicBool,
            paused: AtomicBool,
            sys_muted: AtomicBool,
            mic_muted: AtomicBool,
            sync_reset_calls: Arc<AtomicU64>,
            sample_counter: Mutex<usize>,
        }

        impl AudioCaptureSource for FakeSyncCaptureSource {
            fn start_capture(&mut self, options: AudioCaptureOptions) -> bool {
                self.started.store(true, Ordering::Release);
                self.paused.store(options.start_paused, Ordering::Release);
                true
            }
            fn stop_capture(&mut self) {
                self.started.store(false, Ordering::Release);
            }
            fn set_paused(&self, paused: bool) {
                self.paused.store(paused, Ordering::Release);
            }
            fn reset_and_resume_for_sync_start(&self) {
                self.sync_reset_calls.fetch_add(1, Ordering::AcqRel);
                *self.sample_counter.lock().unwrap() = 0;
                self.paused.store(false, Ordering::Release);
            }
            fn set_volumes(&self, _system_volume: f32, _microphone_volume: f32) {}
            fn set_system_muted(&self, muted: bool) {
                self.sys_muted.store(muted, Ordering::Release);
            }
            fn set_microphone_muted(&self, muted: bool) {
                self.mic_muted.store(muted, Ordering::Release);
            }
            fn read_frames(&self, frame_count: usize, output: &mut Vec<f32>) -> bool {
                if !self.started.load(Ordering::Acquire) || self.paused.load(Ordering::Acquire) {
                    return false;
                }
                let mut c = self.sample_counter.lock().unwrap();
                output.clear();
                let sys_amp = if self.sys_muted.load(Ordering::Acquire) {
                    0.0
                } else {
                    0.25
                };
                let mic_amp = if self.mic_muted.load(Ordering::Acquire) {
                    0.0
                } else {
                    0.15
                };
                let val = sys_amp + mic_amp;
                output.resize(frame_count * 2, val);
                *c += frame_count;
                thread::sleep(Duration::from_millis(4));
                true
            }
            fn status(&self) -> AudioCaptureStatus {
                AudioCaptureStatus {
                    system_audio_active: self.started.load(Ordering::Acquire),
                    microphone_active: self.started.load(Ordering::Acquire),
                    system_muted: self.sys_muted.load(Ordering::Acquire),
                    microphone_muted: self.mic_muted.load(Ordering::Acquire),
                    ..AudioCaptureStatus::default()
                }
            }
        }

        struct RecordingSink {
            packets: Arc<Mutex<Vec<(i64, u32, f32)>>>,
        }

        impl RecAudioChunkSink for RecordingSink {
            fn send_audio_chunk(
                &mut self,
                samples_interleaved_f32: &[f32],
                nb_samples: u32,
                _channels: u32,
                pts_100ns: i64,
            ) -> Result<bool, String> {
                let first = samples_interleaved_f32.first().copied().unwrap_or(0.0);
                self.packets.lock().unwrap().push((pts_100ns, nb_samples, first));
                Ok(true)
            }
        }

        let sync_calls = Arc::new(AtomicU64::new(0));
        let packets = Arc::new(Mutex::new(Vec::<(i64, u32, f32)>::new()));
        let src = FakeSyncCaptureSource {
            started: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            sys_muted: AtomicBool::new(false),
            mic_muted: AtomicBool::new(false),
            sync_reset_calls: Arc::clone(&sync_calls),
            sample_counter: Mutex::new(99_999),
        };
        let mut session = RecordSessionCoordinator::with_capture_source(Box::new(src));
        let cfg = RecordSessionConfig {
            session_id: "countdown_sync_test".to_string(),
            audio_options: AudioCaptureOptions {
                system_audio: true,
                microphone: true,
                start_paused: true,
                ..AudioCaptureOptions::default()
            },
            sample_rate: 48_000,
            channels: 2,
            chunk_frame_samples: 480,
            start_paused: true,
        };
        assert!(session.start(
            cfg,
            Box::new(RecordingSink {
                packets: Arc::clone(&packets),
            }),
            None,
        ));
        assert!(session.status().paused);

        // 模拟倒计时预热 120ms：必须 0 包送达编码器，且活跃计时 elapsed_ms == 0
        thread::sleep(Duration::from_millis(120));
        assert_eq!(
            packets.lock().unwrap().len(),
            0,
            "倒计时预热期间绝不可向编码器推送任何音频包"
        );
        assert_eq!(session.elapsed_ms(), 0);
        assert_eq!(sync_calls.load(Ordering::Acquire), 0);

        // P3 发出 recording.syncStart -> 清空预热并零点起推
        session.reset_and_resume_for_sync_start();
        assert!(!session.status().paused);
        assert_eq!(sync_calls.load(Ordering::Acquire), 1);

        let deadline = Instant::now() + Duration::from_secs(2);
        while packets.lock().unwrap().len() < 3 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }

        // 测试运行期实时静音切换
        session.set_microphone_muted(true);
        session.set_system_muted(true);
        let pre_mute_count = packets.lock().unwrap().len();
        let deadline_mute = Instant::now() + Duration::from_secs(2);
        while packets.lock().unwrap().len() < pre_mute_count + 2 && Instant::now() < deadline_mute {
            thread::sleep(Duration::from_millis(5));
        }

        session.stop();

        let captured = packets.lock().unwrap();
        assert!(captured.len() >= 3);
        assert_eq!(captured[0].0, 0, "syncStart 后首包音频 PTS 必须严格为 0");
        assert_eq!(
            captured[1].0,
            samples_to_hns(480, 48_000),
            "syncStart 后第二包 PTS 必须精确步进 10ms (100_000 HNS)"
        );
        assert!((captured[0].2 - 0.40).abs() < 1e-5);
        assert_eq!(
            captured.last().unwrap().2,
            0.0,
            "静音后送达编码器的 PCM 必须严格为 0.0 静音帧"
        );
    }
}
