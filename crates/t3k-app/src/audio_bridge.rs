//! 录屏音频采集桥接器与前景应用/系统音量命令桥接器 (`audio_bridge.rs`)。
//!
//! 职责边界：
//! 1. **零跨边界依赖**：仅依赖 `t3k-capture-record` 纯协议层 (`RecordSessionCoordinator` / `RecAudioChunkSink`)
//!    与 `t3k-ipc` (`HostEnvelope`)，严禁引用 `t3k-media-worker` 或 `RecordEncodeHostClient`；
//! 2. **冷启动零预载**：构造期不激活 COM/WASAPI、不加载任何重型 DLL，仅在录屏开始或触发音量命令时按需激活；
//! 3. **录屏实时电平桥接 (`RecordingAudioBridge`)**：
//!    协调采集启停/暂停/恢复，并通过回调发出 `recording.updateTimer` 契约载荷
//!    (`{ "elapsedMs": u64, "micLevel": f32, "sysLevel": f32 }`) 供 M6 转发至 P3 悬浮窗；
//! 4. **内置音量命令桥接 (`register_builtin_audio_commands`)**：
//!    统一承接 `BuiltinCommand::AppVolumeUp/Down/Mute` 与 `VolumeUp/Down/Mute`，返回结构化反馈文本（零 Emoji）。

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_actions::{BuiltinCommand, BuiltinCommandBus, CommandExecutionContext};
use t3k_capture_record::{
    AppVolumeActionKind, AppVolumeController, AppVolumeResult, AudioCaptureOptions,
    AudioCaptureSource, AudioCaptureStatus, AudioDeviceInfo, DEFAULT_APP_VOLUME_STEP_PERCENT,
    RecAckWire, RecAudioChunkSink, RecCmdHeader, RecCommand, RecInitReplyWire, RecInitWire,
    RecVideoFrameWire, RecWirePixelFormat, RecordEncodeDuplexChannel, RecordEncodePipeChannel,
    RecordEncoderProbeCache, RecordFormat, RecordSessionConfig, RecordSessionCoordinator,
    RecordSessionMeterCallback, RecordSessionStatus, SharedAudioChunkSink,
    SystemMasterVolumeResult, constants::ENCODER_CACHE_FILE_NAME, current_unix_epoch_seconds,
    detect_primary_gpu_identity, enumerate_audio_devices, format_feedback_text, join_csv_tokens,
    split_csv_tokens,
};
use t3k_ipc::HostEnvelope;

/// 默认系统主音量步进百分比。
pub const DEFAULT_SYSTEM_VOLUME_STEP_PERCENT: i32 = 2;

/// 推送给 `recording.updateTimer` 的实时电平快照（字段与 P3 `ipc_dispatch.rs` 1:1 对齐）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingAudioMeterPayload {
    pub elapsed_ms: u64,
    pub mic_level: f32,
    pub sys_level: f32,
    pub mixed_level: f32,
    pub system_muted: bool,
    pub microphone_muted: bool,
}

impl RecordingAudioMeterPayload {
    pub fn from_session_status(st: &RecordSessionStatus) -> Self {
        Self {
            elapsed_ms: st.elapsed_ms,
            mic_level: st.capture_status.microphone_peak.clamp(0.0, 1.0),
            sys_level: st.capture_status.system_peak.clamp(0.0, 1.0),
            mixed_level: st.capture_status.mixed_peak.clamp(0.0, 1.0),
            system_muted: st.capture_status.system_muted,
            microphone_muted: st.capture_status.microphone_muted,
        }
    }

    /// 构造标准 `recording.updateTimer` JSON 载荷（含 `elapsedMs` / `micLevel` / `sysLevel`）。
    pub fn to_update_timer_json(&self) -> Value {
        json!({
            "elapsedMs": self.elapsed_ms,
            "micLevel": self.mic_level,
            "sysLevel": self.sys_level,
            "mixedLevel": self.mixed_level,
            "systemMuted": self.system_muted,
            "microphoneMuted": self.microphone_muted,
        })
    }

    /// 构造可直接发送给 `OverlayHost` 的 `HostEnvelope`。
    pub fn to_update_timer_envelope(&self) -> HostEnvelope {
        build_recording_update_timer_envelope(self.elapsed_ms, self.mic_level, self.sys_level)
    }
}

/// 构造 `recording.updateTimer` IPC 信封（供 M6 定时推送悬浮窗计时与双向音频电平）。
pub fn build_recording_update_timer_envelope(
    elapsed_ms: u64,
    mic_level: f32,
    sys_level: f32,
) -> HostEnvelope {
    HostEnvelope::cmd(
        "recording",
        "updateTimer",
        json!({
            "elapsedMs": elapsed_ms,
            "micLevel": mic_level.clamp(0.0, 1.0),
            "sysLevel": sys_level.clamp(0.0, 1.0),
        }),
    )
}

/// M6 可挂载的实时电平回调类型。
pub type RecordingMeterForwarder = Arc<dyn Fn(RecordingAudioMeterPayload) + Send + Sync>;

/// 音量调节 OSD 反馈回调类型。
pub type AudioOsdFeedbackCallback = Arc<dyn Fn(String) + Send + Sync>;

/// 动态语言判断谓词（返回 `true` 表示当前界面为简体/繁体中文）。
pub type AudioIsZhPredicate = Arc<dyn Fn() -> bool + Send + Sync>;

/// 挂载双向 `record-encode` 管道时的可选 `T3RE v1 Init` 握手参数。
#[derive(Debug, Clone)]
pub struct RecordEncodeDuplexInit<'a> {
    pub init_wire: RecInitWire,
    pub shm_name: &'a str,
    pub output_path_utf8: &'a str,
    pub trace_id: &'a str,
    pub blocked_codecs_csv: &'a str,
}

/// 已挂载的分体读写双向 `record-encode` 管道句柄（支持音频与外部视频共享同一通道并消费 `RecAckWire`）。
pub struct AttachedRecordEncodeDuplex<R: Read + Send + 'static, W: Write + Send + 'static> {
    pub channel: Arc<Mutex<RecordEncodePipeChannel<R, W>>>,
    pub init_outcome: Option<(RecInitReplyWire, String, String)>,
}

impl<R: Read + Send + 'static, W: Write + Send + 'static> AttachedRecordEncodeDuplex<R, W> {
    pub fn acks_consumed(&self) -> u64 {
        self.channel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .acks_consumed()
    }

    pub fn chunks_written(&self) -> u64 {
        self.channel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .chunks_written()
    }

    pub fn finalize(&self) -> Result<(bool, bool), String> {
        self.channel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send_finalize()
            .map_err(|e| e.to_string())
    }

    pub fn abort(&self) -> Result<(), String> {
        self.channel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send_abort()
            .map_err(|e| e.to_string())
    }
}

/// 已挂载的单一双向流 `record-encode` 管道句柄（用于 Win32 Named Pipe / `File`）。
pub struct AttachedRecordEncodeStream<S: Read + Write + Send + 'static> {
    pub channel: Arc<Mutex<RecordEncodeDuplexChannel<S>>>,
    pub init_outcome: Option<(RecInitReplyWire, String, String)>,
}

impl<S: Read + Write + Send + 'static> AttachedRecordEncodeStream<S> {
    pub fn acks_consumed(&self) -> u64 {
        self.channel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .acks_consumed()
    }

    pub fn chunks_written(&self) -> u64 {
        self.channel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .chunks_written()
    }

    pub fn finalize(&self) -> Result<(bool, bool), String> {
        self.channel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send_finalize()
            .map_err(|e| e.to_string())
    }

    pub fn abort(&self) -> Result<(), String> {
        self.channel
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send_abort()
            .map_err(|e| e.to_string())
    }

    /// 向已连接的 `record-encode` 管道发送一帧 `RecCommand::VideoFrame` 元数据并等待 `RecAckWire`。
    pub fn send_video_frame(&self, frame: &RecVideoFrameWire) -> Result<bool, String> {
        let mut ch = self.channel.lock().unwrap_or_else(|e| e.into_inner());
        let stream = ch.stream_mut();
        RecCmdHeader::new(RecCommand::VideoFrame)
            .write_to(stream)
            .map_err(|e| e.to_string())?;
        frame.write_to(stream).map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())?;
        let ack = RecAckWire::read_from(stream).map_err(|e| e.to_string())?;
        Ok(ack.ok != 0)
    }
}

/// 从 `overlay.delegateWorker("record-encode", "video-frame", payload)` 解析 32 字节帧描述头。
pub(crate) fn parse_video_frame_wire(payload: &Value) -> RecVideoFrameWire {
    let pts = payload
        .get("pts")
        .or_else(|| payload.get("ptsUs"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let width = payload.get("width").and_then(Value::as_i64).unwrap_or(0) as i32;
    let height = payload.get("height").and_then(Value::as_i64).unwrap_or(0) as i32;
    let stride = payload
        .get("stride")
        .and_then(Value::as_i64)
        .unwrap_or((width.max(0) as i64) * 4) as i32;
    let pf_val = payload.get("pixelFormat");
    let pixel_format = match pf_val.and_then(Value::as_i64) {
        Some(n) => n as i32,
        None => match pf_val
            .and_then(Value::as_str)
            .unwrap_or("bgra32")
            .trim()
            .to_ascii_lowercase()
            .as_str()
        {
            "bgr24" | "bgr8" => RecWirePixelFormat::Bgr24 as i32,
            _ => RecWirePixelFormat::Bgra32 as i32,
        },
    };
    let is_key_frame = if payload
        .get("isKeyFrame")
        .and_then(|v| v.as_bool().or_else(|| v.as_i64().map(|n| n != 0)))
        .unwrap_or(false)
    {
        1
    } else {
        0
    };
    let reuse_previous_frame = if payload
        .get("reusePreviousFrame")
        .or_else(|| payload.get("reusedStatic"))
        .and_then(|v| v.as_bool().or_else(|| v.as_i64().map(|n| n != 0)))
        .unwrap_or(false)
    {
        1
    } else {
        0
    };
    RecVideoFrameWire {
        pts,
        width,
        height,
        stride,
        pixel_format,
        is_key_frame,
        reuse_previous_frame,
    }
}

pub(crate) fn send_record_encode_video_frame_rpc<S: Read + Write + Send + 'static>(
    stream: Option<&AttachedRecordEncodeStream<S>>,
    payload: &Value,
) -> Value {
    let wf = parse_video_frame_wire(payload);
    if wf.width <= 0 || wf.height <= 0 || wf.stride <= 0 {
        return json!({
            "success": false,
            "mode": "record-encode",
            "action": "video-frame",
            "error": "invalid video frame dimensions",
        });
    }
    match stream {
        Some(s) => match s.send_video_frame(&wf) {
            Ok(ok) => json!({
                "success": ok,
                "mode": "record-encode",
                "action": "video-frame",
                "pts": wf.pts,
            }),
            Err(err) => json!({
                "success": false,
                "mode": "record-encode",
                "action": "video-frame",
                "error": err,
            }),
        },
        None => json!({
            "success": false,
            "mode": "record-encode",
            "action": "video-frame",
            "error": "no active record-encode session",
        }),
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RecordEncodeInitParams {
    pub init_wire: RecInitWire,
    pub shm_name: String,
    pub shm_total_bytes: usize,
    pub output_path_utf8: String,
    pub trace_id: String,
    pub blocked_codecs_csv: String,
}

impl RecordEncodeInitParams {
    pub(crate) fn as_duplex_init(&self) -> RecordEncodeDuplexInit<'_> {
        RecordEncodeDuplexInit {
            init_wire: self.init_wire,
            shm_name: &self.shm_name,
            output_path_utf8: &self.output_path_utf8,
            trace_id: &self.trace_id,
            blocked_codecs_csv: &self.blocked_codecs_csv,
        }
    }
}

/// 从载荷与 `/recording` 配置中按优先级列表解析布尔开关（载荷优先于配置，同时兼容新旧字段别名）。
pub(crate) fn resolve_recording_bool_flag(
    payload: &Value,
    rec_cfg: &Value,
    keys: &[&str],
    default: bool,
) -> bool {
    for &k in keys {
        if let Some(v) = payload.get(k).and_then(Value::as_bool) {
            return v;
        }
    }
    for &k in keys {
        if let Some(v) = rec_cfg.get(k).and_then(Value::as_bool) {
            return v;
        }
    }
    default
}

/// 从载荷与 `/recording` 配置中按优先级列表解析无符号整数（载荷优先于配置，同时兼容新旧字段别名）。
pub(crate) fn resolve_recording_u64(
    payload: &Value,
    rec_cfg: &Value,
    keys: &[&str],
    default: u64,
) -> u64 {
    for &k in keys {
        if let Some(v) = payload.get(k).and_then(Value::as_u64) {
            return v;
        }
    }
    for &k in keys {
        if let Some(v) = rec_cfg.get(k).and_then(Value::as_u64) {
            return v;
        }
    }
    default
}

/// 从载荷与 `/recording` 配置中按优先级列表解析非空字符串。
pub(crate) fn resolve_recording_str<'a>(
    payload: &'a Value,
    rec_cfg: &'a Value,
    keys: &[&str],
) -> Option<&'a str> {
    for &k in keys {
        if let Some(s) = payload.get(k).and_then(Value::as_str) {
            return Some(s);
        }
    }
    for &k in keys {
        if let Some(s) = rec_cfg.get(k).and_then(Value::as_str) {
            return Some(s);
        }
    }
    None
}

/// 统一解析系统音频与麦克风开关（同时兼容标准键名 `captureSystemAudio`/`captureMicrophone`
/// 与旧别名 `recordSysAudio`/`recordMic`/`systemAudio`/`microphone`）。
pub(crate) fn resolve_recording_audio_flags(payload: &Value, rec_cfg: &Value) -> (bool, bool) {
    let sys = resolve_recording_bool_flag(
        payload,
        rec_cfg,
        &["captureSystemAudio", "recordSysAudio", "systemAudio"],
        true,
    );
    let mic = resolve_recording_bool_flag(
        payload,
        rec_cfg,
        &["captureMicrophone", "recordMic", "microphone"],
        false,
    );
    (sys, mic)
}

/// 统一解析倒计时秒数（严格尊重载荷显式传入的 `0`，绝不回退默认 3 秒）。
pub(crate) fn resolve_recording_countdown_sec(payload: &Value, rec_cfg: &Value) -> u32 {
    resolve_recording_u64(
        payload,
        rec_cfg,
        &["countdownSec", "countdownSeconds", "countdown"],
        0,
    )
    .min(60) as u32
}

/// 统一解析码率（Mbps），同时兼容标准键 `bitrate` 与旧别名 `bitrateMbps`。
pub(crate) fn resolve_recording_bitrate_mbps(payload: &Value, rec_cfg: &Value) -> i32 {
    resolve_recording_u64(payload, rec_cfg, &["bitrate", "bitrateMbps"], 12).clamp(1, 200) as i32
}

/// 从 `data_dir` 的持久化编码器黑名单缓存（兼容 `record_encoder_cache.json` 与 `encoder_probe_cache.json`）
/// 及载荷显式名单中合并生成去重有序的 `blocked_codecs_csv`。
pub(crate) fn load_blocked_codecs_csv_for_env(
    data_dir: &Path,
    job_payload: &Value,
    env_key: &str,
    now_epoch_sec: i64,
) -> String {
    let mut blocked = BTreeSet::<String>::new();
    if let Some(explicit) = job_payload
        .get("blockedCodecsCsv")
        .or_else(|| job_payload.get("blockedCodecs"))
        .and_then(Value::as_str)
    {
        for tok in split_csv_tokens(explicit) {
            blocked.insert(tok);
        }
    }

    if !env_key.is_empty() {
        for file_name in [ENCODER_CACHE_FILE_NAME, "encoder_probe_cache.json"] {
            let cache_path = data_dir.join(file_name);
            if cache_path.is_file() {
                let cache = RecordEncoderProbeCache::with_path(cache_path);
                for codec in cache.get_blocked_codecs(env_key, now_epoch_sec) {
                    blocked.insert(codec);
                }
            }
        }
    }

    let ordered: Vec<String> = blocked.into_iter().collect();
    join_csv_tokens(&ordered)
}

pub(crate) fn build_record_encode_init_params(
    namespace_prefix: &str,
    data_dir: &Path,
    rec_cfg: &Value,
    job_payload: &Value,
) -> RecordEncodeInitParams {
    let gpu = detect_primary_gpu_identity();
    build_record_encode_init_params_with_env_key(
        namespace_prefix,
        data_dir,
        rec_cfg,
        job_payload,
        &gpu.env_key,
        current_unix_epoch_seconds(),
    )
}

pub(crate) fn build_record_encode_init_params_with_env_key(
    namespace_prefix: &str,
    data_dir: &Path,
    rec_cfg: &Value,
    job_payload: &Value,
    env_key: &str,
    now_epoch_sec: i64,
) -> RecordEncodeInitParams {
    let rect = job_payload.get("rect");
    let raw_w = rect
        .and_then(|r| r.get("width"))
        .or_else(|| job_payload.get("width"))
        .and_then(Value::as_u64)
        .unwrap_or(1280)
        .clamp(16, 7680) as u32;
    let raw_h = rect
        .and_then(|r| r.get("height"))
        .or_else(|| job_payload.get("height"))
        .and_then(Value::as_u64)
        .unwrap_or(720)
        .clamp(16, 4320) as u32;
    let width = raw_w & !1;
    let height = raw_h & !1;

    let fmt_str = resolve_recording_str(job_payload, rec_cfg, &["format"]).unwrap_or("mp4");
    let record_fmt = RecordFormat::parse_str(fmt_str).unwrap_or(RecordFormat::Mp4H264);
    let fps = resolve_recording_u64(job_payload, rec_cfg, &["fps"], 60).clamp(1, 120) as i32;
    let bitrate_mbps = resolve_recording_bitrate_mbps(job_payload, rec_cfg);
    let enc_mode_str =
        resolve_recording_str(job_payload, rec_cfg, &["encoderMode"]).unwrap_or("auto");
    let encoder_mode = t3k_capture_record::RecordEncoderMode::parse_str(enc_mode_str).to_wire_i32();
    let (capture_sys, capture_mic) = resolve_recording_audio_flags(job_payload, rec_cfg);
    let enable_audio = if (capture_sys || capture_mic) && record_fmt != RecordFormat::Gif {
        1
    } else {
        0
    };

    let session_id = job_payload
        .get("sessionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("rec_active");
    let shm_name = job_payload
        .get("shmName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            format!(
                r"Local\{}_rec_shm_{}_{}",
                namespace_prefix,
                std::process::id(),
                session_id
            )
        });
    let (frame_slot_bytes, shm_total_bytes) =
        t3k_capture_record::compute_shm_layout_with_probe_slot(width, height).unwrap_or((
            width as usize * height as usize * 4,
            width as usize * height as usize * 4 + 48,
        ));

    let ext = match record_fmt {
        RecordFormat::Gif => "gif",
        RecordFormat::WebmVp9 => "webm",
        RecordFormat::Mp4H264 | RecordFormat::Mp4H265 => "mp4",
    };
    let output_path_utf8 = job_payload
        .get("outputPath")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            let dir = rec_cfg
                .get("saveDirectory")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| data_dir.join("recordings"));
            let _ = std::fs::create_dir_all(&dir);
            dir.join(format!("{session_id}.{ext}"))
                .display()
                .to_string()
        });

    let trace_id = job_payload
        .get("traceId")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let blocked_codecs_csv =
        load_blocked_codecs_csv_for_env(data_dir, job_payload, env_key, now_epoch_sec);

    RecordEncodeInitParams {
        init_wire: RecInitWire {
            format: record_fmt.to_wire_i32(),
            width: width as i32,
            height: height as i32,
            fps,
            bitrate_mbps,
            enable_audio,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            frame_slot_bytes: frame_slot_bytes as u64,
            encoder_mode,
            reserved: 0,
        },
        shm_name,
        shm_total_bytes,
        output_path_utf8,
        trace_id,
        blocked_codecs_csv,
    }
}

/// 可热替换音频块接收端（支持先 `start_session(..., None, ...)` 后挂载 `record-encode` 双向管道）。
#[derive(Clone, Default)]
pub struct HotSwappableAudioSink(pub Arc<Mutex<Option<Box<dyn RecAudioChunkSink>>>>);

impl HotSwappableAudioSink {
    pub fn new(slot: Arc<Mutex<Option<Box<dyn RecAudioChunkSink>>>>) -> Self {
        Self(slot)
    }
}

impl RecAudioChunkSink for HotSwappableAudioSink {
    fn send_audio_chunk(
        &mut self,
        samples_interleaved_f32: &[f32],
        nb_samples: u32,
        channels: u32,
        pts_100ns: i64,
    ) -> Result<bool, String> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_mut() {
            Some(inner) => {
                inner.send_audio_chunk(samples_interleaved_f32, nb_samples, channels, pts_100ns)
            }
            None => Ok(true),
        }
    }

    fn flush_sink(&mut self) -> Result<(), String> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        match guard.as_mut() {
            Some(inner) => inner.flush_sink(),
            None => Ok(()),
        }
    }
}

/// 录屏音频会话桥接器（线程安全，供 `P1RuntimeCoordinator` / M6 直接持有）。
pub struct RecordingAudioBridge {
    session: Mutex<RecordSessionCoordinator>,
    latest_meter: Arc<Mutex<RecordingAudioMeterPayload>>,
    attached_sink: Arc<Mutex<Option<Box<dyn RecAudioChunkSink>>>>,
}

impl Default for RecordingAudioBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl RecordingAudioBridge {
    pub fn new() -> Self {
        Self {
            session: Mutex::new(RecordSessionCoordinator::new()),
            latest_meter: Arc::new(Mutex::new(RecordingAudioMeterPayload::default())),
            attached_sink: Arc::new(Mutex::new(None)),
        }
    }

    /// 使用可注入音频采集源构造桥接器（默认生产路径请使用 `RecordingAudioBridge::new()`）。
    pub fn with_capture_source(source: Box<dyn AudioCaptureSource>) -> Self {
        Self {
            session: Mutex::new(RecordSessionCoordinator::with_capture_source(source)),
            latest_meter: Arc::new(Mutex::new(RecordingAudioMeterPayload::default())),
            attached_sink: Arc::new(Mutex::new(None)),
        }
    }

    /// 零流启动开销枚举当前可用音频输出/输入设备。
    pub fn enumerate_devices() -> Vec<AudioDeviceInfo> {
        enumerate_audio_devices()
    }

    /// 查询当前热替换槽位是否已挂载编码管道。
    pub fn is_duplex_attached(&self) -> bool {
        self.attached_sink
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// 挂载分离读写的双向 `record-encode` 管道（可选执行 `T3RE v1 Init` 握手），
    /// 无论在 `start_session` 之前还是之后调用，运行中的采集泵都会即时切换到该管道发送 `AudioChunk` 并消费 `RecAckWire`。
    pub fn attach_record_encode_duplex<R: Read + Send + 'static, W: Write + Send + 'static>(
        &self,
        reader: R,
        writer: W,
        init_req: Option<RecordEncodeDuplexInit<'_>>,
    ) -> Result<AttachedRecordEncodeDuplex<R, W>, String> {
        let mut ch = RecordEncodePipeChannel::new(reader, writer);
        let init_outcome = if let Some(req) = init_req {
            let res = ch
                .send_init(
                    &req.init_wire,
                    req.shm_name,
                    req.output_path_utf8,
                    req.trace_id,
                    req.blocked_codecs_csv,
                )
                .map_err(|e| e.to_string())?;
            if res.0.ok == 0 {
                return Err("record_encode_init_rejected".to_string());
            }
            Some(res)
        } else {
            None
        };
        let shared = Arc::new(Mutex::new(ch));
        let prev = {
            let mut guard = self.attached_sink.lock().unwrap_or_else(|e| e.into_inner());
            guard.replace(Box::new(SharedAudioChunkSink(Arc::clone(&shared))))
        };
        drop(prev);
        Ok(AttachedRecordEncodeDuplex {
            channel: shared,
            init_outcome,
        })
    }

    /// 挂载单一双向 `Read + Write` 流作为 `record-encode` 通道（支持运行中热接入，自动消费 `RecAckWire` 防死锁）。
    pub fn attach_record_encode_stream<S: Read + Write + Send + 'static>(
        &self,
        stream: S,
        init_req: Option<RecordEncodeDuplexInit<'_>>,
    ) -> Result<AttachedRecordEncodeStream<S>, String> {
        let mut ch = RecordEncodeDuplexChannel::new(stream);
        let init_outcome = if let Some(req) = init_req {
            let res = ch
                .send_init(
                    &req.init_wire,
                    req.shm_name,
                    req.output_path_utf8,
                    req.trace_id,
                    req.blocked_codecs_csv,
                )
                .map_err(|e| e.to_string())?;
            if res.0.ok == 0 {
                return Err("record_encode_init_rejected".to_string());
            }
            Some(res)
        } else {
            None
        };
        let shared = Arc::new(Mutex::new(ch));
        let prev = {
            let mut guard = self.attached_sink.lock().unwrap_or_else(|e| e.into_inner());
            guard.replace(Box::new(SharedAudioChunkSink(Arc::clone(&shared))))
        };
        drop(prev);
        Ok(AttachedRecordEncodeStream {
            channel: shared,
            init_outcome,
        })
    }

    /// 卸载当前挂接的编码管道接收端（安全在锁外释放旧句柄）。
    pub fn detach_record_encode_duplex(&self) {
        let prev = self
            .attached_sink
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        drop(prev);
    }

    /// 启动录屏音频采集与纯协议管道推送；若未传入外部 `sink`，则挂载 `HotSwappableAudioSink`，
    /// 支持在录屏启动后再由 `attach_record_encode_duplex` / `attach_record_encode_stream` 无缝热接入管道。
    pub fn start_session(
        &self,
        config: RecordSessionConfig,
        sink: Option<Box<dyn RecAudioChunkSink>>,
        forwarder: Option<RecordingMeterForwarder>,
    ) -> bool {
        let sink_box: Box<dyn RecAudioChunkSink> = sink
            .unwrap_or_else(|| Box::new(HotSwappableAudioSink(Arc::clone(&self.attached_sink))));
        let latest = Arc::clone(&self.latest_meter);
        let meter_cb: RecordSessionMeterCallback = Arc::new(move |status: &RecordSessionStatus| {
            let payload = RecordingAudioMeterPayload::from_session_status(status);
            *latest.lock().unwrap_or_else(|e| e.into_inner()) = payload;
            if let Some(cb) = forwarder.as_ref() {
                cb(payload);
            }
        });

        let mut sess = self.session.lock().unwrap_or_else(|e| e.into_inner());
        sess.start(config, sink_box, Some(meter_cb))
    }

    /// 使用通用参数快捷启动录屏音频采集（自动透传 `audio_options.start_paused` 用于倒计时锁相）。
    pub fn start_with_options(
        &self,
        session_id: impl Into<String>,
        audio_options: AudioCaptureOptions,
        sink: Option<Box<dyn RecAudioChunkSink>>,
        forwarder: Option<RecordingMeterForwarder>,
    ) -> bool {
        let start_paused = audio_options.start_paused;
        let cfg = RecordSessionConfig {
            session_id: session_id.into(),
            audio_options,
            start_paused,
            ..RecordSessionConfig::default()
        };
        self.start_session(cfg, sink, forwarder)
    }

    pub fn pause(&self) {
        self.session.lock().unwrap_or_else(|e| e.into_inner()).pause();
    }

    pub fn resume(&self) {
        self.session.lock().unwrap_or_else(|e| e.into_inner()).resume();
    }

    /// 倒计时归零 + DWM 消隐后触发零点锁相：清空预热残留并将音视频 PTS 重置为 0 开始推流。
    pub fn reset_and_resume_for_sync_start(&self) {
        self.session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .reset_and_resume_for_sync_start();
    }

    pub fn stop(&self) {
        self.session.lock().unwrap_or_else(|e| e.into_inner()).stop();
        self.detach_record_encode_duplex();
    }

    pub fn set_volumes(&self, system_volume: f32, microphone_volume: f32) {
        self.session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_volumes(system_volume, microphone_volume);
    }

    pub fn set_system_muted(&self, muted: bool) {
        self.session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_system_muted(muted);
    }

    pub fn set_microphone_muted(&self, muted: bool) {
        self.session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .set_microphone_muted(muted);
    }

    pub fn capture_status(&self) -> AudioCaptureStatus {
        self.session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status()
            .capture_status
    }

    pub fn session_status(&self) -> RecordSessionStatus {
        self.session
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .status()
    }

    pub fn latest_meter(&self) -> RecordingAudioMeterPayload {
        let st = self.session_status();
        let payload = RecordingAudioMeterPayload::from_session_status(&st);
        *self.latest_meter.lock().unwrap_or_else(|e| e.into_inner()) = payload;
        payload
    }
}

fn parse_step_param(param: &str, default_step: i32) -> i32 {
    param
        .trim()
        .parse::<i32>()
        .ok()
        .filter(|&v| v > 0 && v <= 100)
        .unwrap_or(default_step)
}

/// 统一执行音频相关 `BuiltinCommand`（`AppVolumeUp/Down/Mute` 与 `VolumeUp/Down/Mute`）。
pub fn handle_audio_builtin_command(
    cmd: BuiltinCommand,
    ctx: &CommandExecutionContext,
    app_vol: &Arc<AppVolumeController>,
    is_zh: bool,
    on_feedback: Option<&AudioOsdFeedbackCallback>,
) -> Result<String, String> {
    let target_hwnd = ctx.target_window_hwnd as isize;
    match cmd {
        BuiltinCommand::AppVolumeUp | BuiltinCommand::AppVolumeDown => {
            let step = parse_step_param(&ctx.param, DEFAULT_APP_VOLUME_STEP_PERCENT);
            let delta = if cmd == BuiltinCommand::AppVolumeUp {
                step
            } else {
                -step
            };
            let cb_opt = on_feedback.map(|cb| {
                let cb_cloned = Arc::clone(cb);
                Arc::new(move |res: AppVolumeResult| {
                    let msg = format_feedback_text(&res, is_zh);
                    cb_cloned(msg);
                }) as Arc<dyn Fn(AppVolumeResult) + Send + Sync>
            });
            app_vol.adjust_volume_async(target_hwnd, delta, cb_opt);
            Ok(format!("app_volume_delta:{delta}"))
        }
        BuiltinCommand::AppVolumeMute => {
            let cb_opt = on_feedback.map(|cb| {
                let cb_cloned = Arc::clone(cb);
                Arc::new(move |res: AppVolumeResult| {
                    let msg = format_feedback_text(&res, is_zh);
                    cb_cloned(msg);
                }) as Arc<dyn Fn(AppVolumeResult) + Send + Sync>
            });
            app_vol.toggle_mute_async(target_hwnd, cb_opt);
            Ok("app_volume_toggle_mute".to_string())
        }
        BuiltinCommand::VolumeUp | BuiltinCommand::VolumeDown => {
            let step = parse_step_param(&ctx.param, DEFAULT_SYSTEM_VOLUME_STEP_PERCENT);
            let delta = if cmd == BuiltinCommand::VolumeUp {
                step
            } else {
                -step
            };
            let res: SystemMasterVolumeResult =
                AppVolumeController::adjust_system_master_volume(delta);
            if let Some(cb) = on_feedback {
                let msg = if res.succeeded {
                    if res.muted {
                        if is_zh {
                            "系统音量 - 已静音".to_string()
                        } else {
                            "System Volume - Muted".to_string()
                        }
                    } else if is_zh {
                        format!("系统音量 - {}%", res.volume_percent)
                    } else {
                        format!("System Volume - {}%", res.volume_percent)
                    }
                } else if is_zh {
                    "系统音量控制不可用".to_string()
                } else {
                    "System Volume Unavailable".to_string()
                };
                cb(msg);
            }
            Ok(format!("system_volume_percent:{}", res.volume_percent))
        }
        BuiltinCommand::VolumeMute => {
            let res = AppVolumeController::toggle_system_master_mute();
            if let Some(cb) = on_feedback {
                let msg = if res.succeeded {
                    if res.muted {
                        if is_zh {
                            "系统音量 - 已静音".to_string()
                        } else {
                            "System Volume - Muted".to_string()
                        }
                    } else if is_zh {
                        format!("系统音量 - 已取消静音 ({}%)", res.volume_percent)
                    } else {
                        format!("System Volume - Unmuted ({}%)", res.volume_percent)
                    }
                } else if is_zh {
                    "系统音量控制不可用".to_string()
                } else {
                    "System Volume Unavailable".to_string()
                };
                cb(msg);
            }
            Ok(format!("system_volume_muted:{}", res.muted))
        }
        _ => Err("unsupported_audio_builtin_command".to_string()),
    }
}

/// 将 `AppVolumeUp/Down/Mute` 与 `VolumeUp/Down/Mute` 批量注册至 `BuiltinCommandBus`（固定语种兼容入口）。
pub fn register_builtin_audio_commands(
    bus: &BuiltinCommandBus,
    app_vol: Arc<AppVolumeController>,
    is_zh: bool,
    on_feedback: Option<AudioOsdFeedbackCallback>,
) {
    register_builtin_audio_commands_dynamic(bus, app_vol, Arc::new(move || is_zh), on_feedback);
}

/// 将 `AppVolumeUp/Down/Mute` 与 `VolumeUp/Down/Mute` 批量注册至 `BuiltinCommandBus`（支持运行期热切语言谓词与 OSD 回调）。
pub fn register_builtin_audio_commands_dynamic(
    bus: &BuiltinCommandBus,
    app_vol: Arc<AppVolumeController>,
    is_zh_fn: AudioIsZhPredicate,
    on_feedback: Option<AudioOsdFeedbackCallback>,
) {
    for cmd in [
        BuiltinCommand::AppVolumeUp,
        BuiltinCommand::AppVolumeDown,
        BuiltinCommand::AppVolumeMute,
        BuiltinCommand::VolumeUp,
        BuiltinCommand::VolumeDown,
        BuiltinCommand::VolumeMute,
    ] {
        let ctrl = Arc::clone(&app_vol);
        let fb = on_feedback.clone();
        let lang = Arc::clone(&is_zh_fn);
        bus.register_fn(cmd, move |ctx| {
            handle_audio_builtin_command(cmd, ctx, &ctrl, lang(), fb.as_ref())
        });
    }
}

/// 使用 `Arc<AtomicBool>` 实时语种标记注册音量命令（供 M6 热切语言联动）。
pub fn register_builtin_audio_commands_with_flag(
    bus: &BuiltinCommandBus,
    app_vol: Arc<AppVolumeController>,
    is_zh_flag: Arc<AtomicBool>,
    on_feedback: Option<AudioOsdFeedbackCallback>,
) {
    register_builtin_audio_commands_dynamic(
        bus,
        app_vol,
        Arc::new(move || is_zh_flag.load(Ordering::Acquire)),
        on_feedback,
    );
}

/// 同步执行应用音量调节（供测试或非异步调用点使用）。
pub fn execute_app_volume_sync(
    controller: &AppVolumeController,
    target_hwnd: isize,
    kind: AppVolumeActionKind,
    delta_percent: i32,
) -> AppVolumeResult {
    controller.execute_sync(target_hwnd, kind, delta_percent)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recording_update_timer_envelope_contains_mic_and_sys_levels() {
        let env = build_recording_update_timer_envelope(12_345, 0.42, 0.78);
        assert_eq!(env.target, "recording");
        assert_eq!(env.method, "updateTimer");
        assert_eq!(env.payload["elapsedMs"], json!(12_345));
        let mic = env.payload["micLevel"].as_f64().unwrap();
        let sys = env.payload["sysLevel"].as_f64().unwrap();
        assert!((mic - 0.42).abs() < 1e-4);
        assert!((sys - 0.78).abs() < 1e-4);

        let meter = RecordingAudioMeterPayload {
            elapsed_ms: 500,
            mic_level: 1.5, // 超界钳位校验
            sys_level: -0.2,
            ..RecordingAudioMeterPayload::default()
        };
        let env2 = meter.to_update_timer_envelope();
        assert_eq!(env2.payload["micLevel"], json!(1.0));
        assert_eq!(env2.payload["sysLevel"], json!(0.0));
    }

    #[test]
    fn recording_audio_bridge_session_lifecycle_and_enumerate_devices() {
        let devices = RecordingAudioBridge::enumerate_devices();
        for d in &devices {
            assert!(!d.id.is_empty());
        }

        let bridge = RecordingAudioBridge::new();
        let _active = bridge.start_with_options(
            "bridge_rec_1",
            AudioCaptureOptions {
                system_audio: false,
                microphone: false,
                ..AudioCaptureOptions::default()
            },
            None,
            None,
        );
        assert!(bridge.session_status().running);
        bridge.pause();
        assert!(bridge.session_status().paused);
        bridge.resume();
        assert!(!bridge.session_status().paused);
        bridge.stop();
        assert!(!bridge.session_status().running);
    }

    #[test]
    fn builtin_audio_commands_register_and_execute_without_panics() {
        let bus = BuiltinCommandBus::new();
        let ctrl = Arc::new(AppVolumeController::new());
        register_builtin_audio_commands(&bus, Arc::clone(&ctrl), true, None);

        let ctx = CommandExecutionContext {
            target_window_hwnd: 0,
            param: "5".to_string(),
            ..CommandExecutionContext::default()
        };
        let r1 = bus.execute(BuiltinCommand::AppVolumeUp, &ctx);
        assert!(r1.dispatched);
        let r2 = bus.execute(BuiltinCommand::AppVolumeDown, &ctx);
        assert!(r2.dispatched);
        let r3 = bus.execute(BuiltinCommand::AppVolumeMute, &ctx);
        assert!(r3.dispatched);

        // 非音频命令应被安全拒绝
        let err_res = handle_audio_builtin_command(
            BuiltinCommand::ShowDesktop,
            &ctx,
            &ctrl,
            true,
            None,
        );
        assert!(err_res.is_err());
        assert_eq!(parse_step_param("10", 5), 10);
        assert_eq!(parse_step_param("999", 5), 5);
        ctrl.shutdown();
    }

    #[test]
    fn dynamic_language_predicate_updates_feedback_language_at_runtime() {
        let bus = BuiltinCommandBus::new();
        let ctrl = Arc::new(AppVolumeController::new());
        let is_zh = Arc::new(AtomicBool::new(true));
        let msgs = Arc::new(Mutex::new(Vec::<String>::new()));
        let msgs_cb = Arc::clone(&msgs);
        let fb: AudioOsdFeedbackCallback = Arc::new(move |text| {
            msgs_cb.lock().unwrap().push(text);
        });

        register_builtin_audio_commands_with_flag(&bus, Arc::clone(&ctrl), Arc::clone(&is_zh), Some(fb));
        let ctx = CommandExecutionContext {
            target_window_hwnd: 0,
            param: "5".to_string(),
            ..CommandExecutionContext::default()
        };
        let _ = bus.execute(BuiltinCommand::AppVolumeUp, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(60));

        is_zh.store(false, Ordering::Release);
        let _ = bus.execute(BuiltinCommand::AppVolumeUp, &ctx);
        std::thread::sleep(std::time::Duration::from_millis(60));
        ctrl.shutdown();

        let captured = msgs.lock().unwrap();
        assert_eq!(captured.len(), 2);
        assert!(captured[0].contains("当前无活跃音频") || captured[0].contains("音量"));
        assert!(captured[1].contains("No active audio") || captured[1].contains("Volume"));
    }

    #[test]
    fn attach_record_encode_duplex_consumes_rec_ack_wire() {
        let (host_read, mut worker_write) = std::io::pipe().unwrap();
        let (mut worker_read, host_write) = std::io::pipe().unwrap();

        let worker = std::thread::spawn(move || {
            use t3k_capture_record::{RecAckWire, RecAudioChunkWire, RecCmdHeader, RecCommand};
            let hdr = RecCmdHeader::read_from(&mut worker_read).unwrap();
            assert_eq!(hdr.command, RecCommand::AudioChunk);
            let ac = RecAudioChunkWire::read_from(&mut worker_read).unwrap();
            let mut buf = vec![0u8; ac.byte_count as usize];
            std::io::Read::read_exact(&mut worker_read, &mut buf).unwrap();
            RecAckWire::ok(0).write_to(&mut worker_write).unwrap();
        });

        let bridge = RecordingAudioBridge::new();
        let attached = bridge
            .attach_record_encode_duplex(host_read, host_write, None)
            .unwrap();
        {
            let mut ch = attached.channel.lock().unwrap();
            assert!(ch.send_audio_chunk(&vec![0.25f32; 480 * 2], 480, 2, 0).unwrap());
        }
        assert_eq!(attached.chunks_written(), 1);
        assert_eq!(attached.acks_consumed(), 1);
        worker.join().unwrap();
    }

    struct TestSineAudioSource {
        active: AtomicBool,
        phase: Mutex<usize>,
    }

    impl TestSineAudioSource {
        fn new() -> Self {
            Self {
                active: AtomicBool::new(false),
                phase: Mutex::new(0),
            }
        }
    }

    impl AudioCaptureSource for TestSineAudioSource {
        fn start_capture(&mut self, _options: AudioCaptureOptions) -> bool {
            self.active.store(true, Ordering::Release);
            true
        }

        fn stop_capture(&mut self) {
            self.active.store(false, Ordering::Release);
        }

        fn set_paused(&self, _paused: bool) {}

        fn reset_and_resume_for_sync_start(&self) {}

        fn set_volumes(&self, _system_volume: f32, _microphone_volume: f32) {}

        fn set_system_muted(&self, _muted: bool) {}

        fn set_microphone_muted(&self, _muted: bool) {}

        fn read_frames(&self, frame_count: usize, output: &mut Vec<f32>) -> bool {
            if !self.active.load(Ordering::Acquire) {
                return false;
            }
            let mut p = self.phase.lock().unwrap();
            output.clear();
            output.reserve(frame_count * 2);
            for i in 0..frame_count {
                let sample = (((*p + i) as f32) * 0.05).sin() * 0.3;
                output.push(sample);
                output.push(sample);
            }
            *p += frame_count;
            std::thread::sleep(std::time::Duration::from_millis(5));
            true
        }

        fn status(&self) -> AudioCaptureStatus {
            AudioCaptureStatus {
                system_audio_active: self.active.load(Ordering::Acquire),
                system_peak: 0.3,
                mixed_peak: 0.3,
                ..AudioCaptureStatus::default()
            }
        }
    }

    #[test]
    fn hot_swappable_sink_attaches_after_start_with_options_without_deadlock() {
        let bridge = RecordingAudioBridge::with_capture_source(Box::new(TestSineAudioSource::new()));

        // 先收到 startConfirm 调用 start_with_options(..., None, ...)，此时尚未挂载管道
        let active = bridge.start_with_options(
            "late_attach_session",
            AudioCaptureOptions {
                system_audio: true,
                microphone: false,
                ..AudioCaptureOptions::default()
            },
            None,
            None,
        );
        assert!(active);
        assert!(!bridge.is_duplex_attached());

        // 让泵线程在未挂载阶段先跑若干音频块（应由 HotSwappableAudioSink 安全静默消费）
        let deadline_pre = std::time::Instant::now() + std::time::Duration::from_millis(500);
        while bridge.session_status().audio_chunks_sent < 2
            && std::time::Instant::now() < deadline_pre
        {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(bridge.session_status().audio_chunks_sent >= 2);
        assert!(bridge.session_status().sink_error.is_empty());

        // 随后 Worker 管道就绪，调用 attach_record_encode_duplex 热接入正在运行的泵线程
        let (host_read, mut worker_write) = std::io::pipe().unwrap();
        let (mut worker_read, host_write) = std::io::pipe().unwrap();
        let received_chunks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let received_ref = Arc::clone(&received_chunks);

        let worker = std::thread::spawn(move || {
            use t3k_capture_record::{RecAckWire, RecAudioChunkWire, RecCmdHeader, RecCommand};
            while let Ok(hdr) = RecCmdHeader::read_from(&mut worker_read) {
                match hdr.command {
                    RecCommand::AudioChunk => {
                        let ac = RecAudioChunkWire::read_from(&mut worker_read).unwrap();
                        let mut buf = vec![0u8; ac.byte_count as usize];
                        std::io::Read::read_exact(&mut worker_read, &mut buf).unwrap();
                        received_ref.fetch_add(1, Ordering::AcqRel);
                        if RecAckWire::ok(0).write_to(&mut worker_write).is_err() {
                            break;
                        }
                    }
                    RecCommand::Finalize => {
                        let _ = RecAckWire::ok(1).write_to(&mut worker_write);
                        break;
                    }
                    _ => break,
                }
            }
        });

        let attached = bridge
            .attach_record_encode_duplex(host_read, host_write, None)
            .unwrap();
        assert!(bridge.is_duplex_attached());

        // 验证热接入后实时音频块立即经管道送达 Worker 并成对消费 RecAckWire
        let deadline_post = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while attached.acks_consumed() < 3 && std::time::Instant::now() < deadline_post {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            attached.acks_consumed() >= 3,
            "hot-attached duplex pipe should receive audio chunks and consume ACKs"
        );
        assert!(received_chunks.load(Ordering::Acquire) >= 3);

        // 先从采集侧卸载槽位（泵线程无死锁继续跑或静默返回），再发 Finalize 优雅收尾并 stop
        bridge.detach_record_encode_duplex();
        assert!(!bridge.is_duplex_attached());
        let (fin_ok, close_ok) = attached.finalize().unwrap();
        assert!(fin_ok && close_ok);
        bridge.stop();
        assert!(!bridge.session_status().running);
        assert!(bridge.session_status().sink_error.is_empty());
        worker.join().unwrap();
    }

    #[test]
    fn attached_stream_sends_video_frame_and_parses_wire_payload() {
        let wf = parse_video_frame_wire(&json!({
            "pts": 42,
            "width": 1280,
            "height": 720,
            "stride": 5120,
            "pixelFormat": "bgra32",
            "isKeyFrame": true,
            "reusePreviousFrame": false
        }));
        assert_eq!(wf.pts, 42);
        assert_eq!(wf.width, 1280);
        assert_eq!(wf.height, 720);
        assert_eq!(wf.stride, 5120);
        assert_eq!(wf.pixel_format, RecWirePixelFormat::Bgra32 as i32);
        assert_eq!(wf.is_key_frame, 1);
        assert_eq!(wf.reuse_previous_frame, 0);

        let wf_reuse = parse_video_frame_wire(&json!({
            "pts": 43,
            "width": 1280,
            "height": 720,
            "reusePreviousFrame": true
        }));
        assert_eq!(wf_reuse.reuse_previous_frame, 1);

        let bad = send_record_encode_video_frame_rpc::<std::fs::File>(None, &json!({
            "width": 0, "height": 720
        }));
        assert_eq!(bad["success"], json!(false));
    }

    #[test]
    fn build_record_encode_init_params_aligns_aliases_audio_gate_and_persisted_blacklist() {
        let dir = std::env::temp_dir().join(format!(
            "t3k_rec_init_policy_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let env_key = "v10de_d2684_drv1_os22631";
        let now_sec = 1_750_000_000i64;
        let cache = RecordEncoderProbeCache::in_directory(&dir);
        assert!(cache.record_codec_timeout_or_hang(env_key, "h264_nvenc", "driver_hang", now_sec));
        let alt_cache = RecordEncoderProbeCache::with_path(dir.join("encoder_probe_cache.json"));
        assert!(alt_cache.record_codec_timeout_or_hang(
            env_key,
            "hevc_d3d11_mf",
            "mft_crash",
            now_sec
        ));

        // 1. 旧别名 recordSysAudio=false & recordMic=false -> enable_audio 必为 0，bitrateMbps=18 生效，黑名单自动合并
        let silent_mp4 = build_record_encode_init_params_with_env_key(
            "T3kTest",
            &dir,
            &json!({}),
            &json!({
                "format": "mp4",
                "bitrateMbps": 18,
                "recordSysAudio": false,
                "recordMic": false,
                "blockedCodecsCsv": "h264_amf",
                "rect": { "width": 1280, "height": 720 }
            }),
            env_key,
            now_sec + 10,
        );
        assert_eq!(silent_mp4.init_wire.enable_audio, 0);
        assert_eq!(silent_mp4.init_wire.bitrate_mbps, 18);
        assert_eq!(
            silent_mp4.blocked_codecs_csv,
            "h264_amf,h264_nvenc,hevc_d3d11_mf"
        );

        // 2. GIF 即使开启系统声与麦克风，enable_audio 仍必为 0
        let gif_with_audio = build_record_encode_init_params_with_env_key(
            "T3kTest",
            &dir,
            &json!({}),
            &json!({
                "format": "gif",
                "captureSystemAudio": true,
                "captureMicrophone": true,
                "rect": { "width": 640, "height": 480 }
            }),
            env_key,
            now_sec + 10,
        );
        assert_eq!(gif_with_audio.init_wire.enable_audio, 0);
        assert_eq!(gif_with_audio.init_wire.format, RecordFormat::Gif.to_wire_i32());

        // 3. WebM + recordMic=true -> format=WebmVp9 且 enable_audio=1
        let webm_mic = build_record_encode_init_params_with_env_key(
            "T3kTest",
            &dir,
            &json!({}),
            &json!({
                "format": "webm",
                "recordSysAudio": false,
                "recordMic": true,
                "bitrate": 14,
                "rect": { "width": 1280, "height": 720 }
            }),
            env_key,
            now_sec + 10,
        );
        assert_eq!(webm_mic.init_wire.format, RecordFormat::WebmVp9.to_wire_i32());
        assert_eq!(webm_mic.init_wire.enable_audio, 1);
        assert_eq!(webm_mic.init_wire.bitrate_mbps, 14);

        // 4. countdownSec=0 绝不回退配置中的 3 秒
        assert_eq!(
            resolve_recording_countdown_sec(
                &json!({ "countdownSec": 0 }),
                &json!({ "countdownSeconds": 3 })
            ),
            0
        );
        assert_eq!(
            resolve_recording_countdown_sec(
                &json!({}),
                &json!({ "countdownSeconds": 5 })
            ),
            5
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn audio_bridge_countdown_sync_start_holds_packets_until_sync_and_starts_at_pts_zero() {
        struct SyncProbeSource {
            active: AtomicBool,
            paused: AtomicBool,
        }

        impl AudioCaptureSource for SyncProbeSource {
            fn start_capture(&mut self, options: AudioCaptureOptions) -> bool {
                self.active.store(true, Ordering::Release);
                self.paused.store(options.start_paused, Ordering::Release);
                true
            }
            fn stop_capture(&mut self) {
                self.active.store(false, Ordering::Release);
            }
            fn set_paused(&self, paused: bool) {
                self.paused.store(paused, Ordering::Release);
            }
            fn reset_and_resume_for_sync_start(&self) {
                self.paused.store(false, Ordering::Release);
            }
            fn set_volumes(&self, _system_volume: f32, _microphone_volume: f32) {}
            fn set_system_muted(&self, _muted: bool) {}
            fn set_microphone_muted(&self, _muted: bool) {}
            fn read_frames(&self, frame_count: usize, output: &mut Vec<f32>) -> bool {
                if !self.active.load(Ordering::Acquire) || self.paused.load(Ordering::Acquire) {
                    return false;
                }
                output.clear();
                output.resize(frame_count * 2, 0.25);
                std::thread::sleep(std::time::Duration::from_millis(4));
                true
            }
            fn status(&self) -> AudioCaptureStatus {
                AudioCaptureStatus {
                    system_audio_active: self.active.load(Ordering::Acquire),
                    ..AudioCaptureStatus::default()
                }
            }
        }

        struct CapturePtsSink(Arc<Mutex<Vec<i64>>>);
        impl RecAudioChunkSink for CapturePtsSink {
            fn send_audio_chunk(
                &mut self,
                _samples: &[f32],
                _nb_samples: u32,
                _channels: u32,
                pts_100ns: i64,
            ) -> Result<bool, String> {
                self.0.lock().unwrap().push(pts_100ns);
                Ok(true)
            }
        }

        let pts_log = Arc::new(Mutex::new(Vec::<i64>::new()));
        let bridge = RecordingAudioBridge::with_capture_source(Box::new(SyncProbeSource {
            active: AtomicBool::new(false),
            paused: AtomicBool::new(false),
        }));

        assert!(bridge.start_with_options(
            "bridge_countdown",
            AudioCaptureOptions {
                system_audio: true,
                microphone: false,
                start_paused: true,
                ..AudioCaptureOptions::default()
            },
            Some(Box::new(CapturePtsSink(Arc::clone(&pts_log)))),
            None,
        ));

        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(
            pts_log.lock().unwrap().is_empty(),
            "倒计时期间 RecordingAudioBridge 不得向编码器送出任何音频包"
        );

        bridge.reset_and_resume_for_sync_start();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while pts_log.lock().unwrap().len() < 2 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        bridge.stop();

        let captured = pts_log.lock().unwrap();
        assert!(captured.len() >= 2);
        assert_eq!(captured[0], 0, "syncStart 后首包音频 PTS 必须严格为 0");
    }
}
