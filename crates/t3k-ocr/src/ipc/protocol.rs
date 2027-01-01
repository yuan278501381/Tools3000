//! `T3OR v4` 二进制 IPC 协议编解码（与 C++ `OcrWorkerProtocol.h` 字节级 1:1 兼容）
//! 与两阶段智能热保活策略（Stage-1 软修剪 `45s/90s`；Stage-2 闲置退出 `300s/90s/120s/30s`）。

use std::io::{Read, Write};

use serde::{Deserialize, Serialize};
use t3k_isolation::RuntimeNamespace;

use crate::types::{DeepOcrRunStats, OcrError, OcrRecognitionStage, OcrResult, PixelRect};

/// 协议魔数 `"T3OR"` (`0x54334F52`)。
pub const PROTOCOL_MAGIC: u32 = 0x5433_4F52;
/// 协议版本 `4`。
pub const PROTOCOL_VERSION: u32 = 4;
pub const MAX_OCR_LINES: u32 = 100_000;
pub const MAX_CHAR_BOXES: u32 = 100_000;
pub const MAX_IPC_STRING_BYTES: u32 = 16 * 1024 * 1024;
pub const STATUS_OK: u32 = 0;
pub const STATUS_STAGE_EVENT: u32 = 100;
pub const STAGE_HEARTBEAT: u32 = 0;

// ── 两阶段智能热保活常量（与 CaptureWorkerCommon.h 1:1 对齐）────────────────────

pub const LOW_RAM_OCR_WORKER_SOFT_TRIM_SECONDS: i32 = 45;
pub const DEFAULT_OCR_WORKER_SOFT_TRIM_SECONDS: i32 = 90;
pub const POST_COMPILE_OCR_SOFT_TRIM_MS: u32 = 2_000;
pub const DEFAULT_OCR_WORKER_IDLE_SECONDS: i32 = 300;
pub const HIGH_RAM_OCR_WORKER_IDLE_SECONDS: i32 = 300;
pub const AUTO_EXIT_POLICY_OCR_IDLE_CAP_SECONDS: i32 = 90;
pub const OPENCV_CPU_OCR_WORKER_IDLE_SECONDS: i32 = 30;
pub const LOW_RAM_OR_RDP_OCR_WORKER_IDLE_SECONDS: i32 = 120;

pub const OCR_WORKER_IDLE_MINUTES_AUTO: i32 = -1;
pub const OCR_WORKER_IDLE_MINUTES_SESSION_RESIDENT: i32 = 0;
pub const OCR_WORKER_IDLE_MINUTES_MIN: i32 = 1;
pub const OCR_WORKER_IDLE_MINUTES_MAX: i32 = 1440;

pub const LOW_RAM_OCR_IDLE_THRESHOLD_BYTES: u64 = 10 * 1024 * 1024 * 1024;
pub const SOFT_TRIM_HIGH_RAM_THRESHOLD_BYTES: u64 = 14 * 1024 * 1024 * 1024;
pub const HIGH_RAM_OCR_IDLE_THRESHOLD_BYTES: u64 = 28 * 1024 * 1024 * 1024;

/// 独立 OCR Worker 控制指令（与 `worker_proto::Command` 1:1 对齐，扩展 `SetConfig = 4`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum WorkerCommand {
    Ping = 1,
    Recognize = 2,
    Shutdown = 3,
    SetConfig = 4,
}

impl WorkerCommand {
    pub const fn from_u32(v: u32) -> Option<Self> {
        match v {
            1 => Some(Self::Ping),
            2 => Some(Self::Recognize),
            3 => Some(Self::Shutdown),
            4 => Some(Self::SetConfig),
            _ => None,
        }
    }
}

/// `WorkerCommand::SetConfig` 可选配置载荷（UTF-8 JSON `{"language": ..., "modelDir": ..., "engine": ...}`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetConfigPayload {
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub model_dir: Option<String>,
    #[serde(default)]
    pub engine: Option<String>,
    #[serde(default)]
    pub model_tier: Option<String>,
    #[serde(default)]
    pub script_mode: Option<String>,
    #[serde(default)]
    pub compute_backend: Option<String>,
    #[serde(default)]
    pub safe_cpu_mode: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestHeader {
    pub magic: u32,
    pub version: u32,
    pub command: WorkerCommand,
    pub reserved: u32,
}

impl RequestHeader {
    pub const fn new(command: WorkerCommand) -> Self {
        Self {
            magic: PROTOCOL_MAGIC,
            version: PROTOCOL_VERSION,
            command,
            reserved: 0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecognizeMeta {
    pub width: i32,
    pub height: i32,
    pub channels: i32,
    pub step_bytes: i32,
    pub image_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageEventFrame {
    pub stage: OcrRecognitionStage,
    pub count: u32,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OcrWorkerResponse {
    pub lines: Vec<OcrResult>,
    pub stats: DeepOcrRunStats,
    pub active_tier: String,
}

// ── 小端二进制读写辅助 ────────────────────────────────────────────────────────

fn write_u32_le<W: Write>(w: &mut W, v: u32) -> Result<(), OcrError> {
    w.write_all(&v.to_le_bytes())
        .map_err(|e| OcrError::IoError(e.to_string()))
}

fn write_i32_le<W: Write>(w: &mut W, v: i32) -> Result<(), OcrError> {
    w.write_all(&v.to_le_bytes())
        .map_err(|e| OcrError::IoError(e.to_string()))
}

fn write_i64_le<W: Write>(w: &mut W, v: i64) -> Result<(), OcrError> {
    w.write_all(&v.to_le_bytes())
        .map_err(|e| OcrError::IoError(e.to_string()))
}

fn write_u64_le<W: Write>(w: &mut W, v: u64) -> Result<(), OcrError> {
    w.write_all(&v.to_le_bytes())
        .map_err(|e| OcrError::IoError(e.to_string()))
}

fn write_f32_le<W: Write>(w: &mut W, v: f32) -> Result<(), OcrError> {
    w.write_all(&v.to_le_bytes())
        .map_err(|e| OcrError::IoError(e.to_string()))
}

fn read_u32_le<R: Read>(r: &mut R) -> Result<u32, OcrError> {
    let mut buf = [0u8; 4];
    r.read_exact(&mut buf)
        .map_err(|e| OcrError::IoError(e.to_string()))?;
    Ok(u32::from_le_bytes(buf))
}

fn read_i32_le<R: Read>(r: &mut R) -> Result<i32, OcrError> {
    let mut buf = [0u8; 4];
    r.read_exact(&mut buf)
        .map_err(|e| OcrError::IoError(e.to_string()))?;
    Ok(i32::from_le_bytes(buf))
}

fn read_i64_le<R: Read>(r: &mut R) -> Result<i64, OcrError> {
    let mut buf = [0u8; 8];
    r.read_exact(&mut buf)
        .map_err(|e| OcrError::IoError(e.to_string()))?;
    Ok(i64::from_le_bytes(buf))
}

fn read_u64_le<R: Read>(r: &mut R) -> Result<u64, OcrError> {
    let mut buf = [0u8; 8];
    r.read_exact(&mut buf)
        .map_err(|e| OcrError::IoError(e.to_string()))?;
    Ok(u64::from_le_bytes(buf))
}

fn read_f32_le<R: Read>(r: &mut R) -> Result<f32, OcrError> {
    let mut buf = [0u8; 4];
    r.read_exact(&mut buf)
        .map_err(|e| OcrError::IoError(e.to_string()))?;
    Ok(f32::from_le_bytes(buf))
}

fn write_string<W: Write>(w: &mut W, s: &str) -> Result<(), OcrError> {
    let len = s.len();
    if len > MAX_IPC_STRING_BYTES as usize {
        return Err(OcrError::ProtocolError("string exceeds max ipc bytes".to_string()));
    }
    write_u32_le(w, len as u32)?;
    if len > 0 {
        w.write_all(s.as_bytes())
            .map_err(|e| OcrError::IoError(e.to_string()))?;
    }
    Ok(())
}

fn read_string<R: Read>(r: &mut R) -> Result<String, OcrError> {
    let len = read_u32_le(r)?;
    if len > MAX_IPC_STRING_BYTES {
        return Err(OcrError::ProtocolError(format!(
            "string length {len} exceeds limit"
        )));
    }
    if len == 0 {
        return Ok(String::new());
    }
    let mut buf = vec![0u8; len as usize];
    r.read_exact(&mut buf)
        .map_err(|e| OcrError::IoError(e.to_string()))?;
    String::from_utf8(buf).map_err(|e| OcrError::ProtocolError(format!("invalid utf8: {e}")))
}

/// 写入请求头（16 字节）。
pub fn write_request_header<W: Write>(w: &mut W, hdr: RequestHeader) -> Result<(), OcrError> {
    write_u32_le(w, hdr.magic)?;
    write_u32_le(w, hdr.version)?;
    write_u32_le(w, hdr.command as u32)?;
    write_u32_le(w, hdr.reserved)
}

/// 读取并校验请求头。
pub fn read_request_header<R: Read>(r: &mut R) -> Result<RequestHeader, OcrError> {
    let magic = read_u32_le(r)?;
    let version = read_u32_le(r)?;
    let cmd_raw = read_u32_le(r)?;
    let reserved = read_u32_le(r)?;
    if magic != PROTOCOL_MAGIC || version != PROTOCOL_VERSION {
        return Err(OcrError::ProtocolError(format!(
            "bad header magic=0x{magic:08X} version={version}"
        )));
    }
    let command = WorkerCommand::from_u32(cmd_raw)
        .ok_or_else(|| OcrError::ProtocolError(format!("unknown command {cmd_raw}")))?;
    Ok(RequestHeader {
        magic,
        version,
        command,
        reserved,
    })
}

/// 写入 `Recognize` 图像元数据帧（24 字节）。
pub fn write_recognize_meta<W: Write>(w: &mut W, meta: RecognizeMeta) -> Result<(), OcrError> {
    write_i32_le(w, meta.width)?;
    write_i32_le(w, meta.height)?;
    write_i32_le(w, meta.channels)?;
    write_i32_le(w, meta.step_bytes)?;
    write_u64_le(w, meta.image_bytes)
}

/// 读取 `Recognize` 图像元数据帧。
pub fn read_recognize_meta<R: Read>(r: &mut R) -> Result<RecognizeMeta, OcrError> {
    Ok(RecognizeMeta {
        width: read_i32_le(r)?,
        height: read_i32_le(r)?,
        channels: read_i32_le(r)?,
        step_bytes: read_i32_le(r)?,
        image_bytes: read_u64_le(r)?,
    })
}

/// 写入 `WorkerCommand::SetConfig` 载荷（4 字节小端长度 + UTF-8 JSON）。
pub fn write_set_config<W: Write>(w: &mut W, cfg: &SetConfigPayload) -> Result<(), OcrError> {
    let json =
        serde_json::to_string(cfg).map_err(|e| OcrError::ProtocolError(e.to_string()))?;
    write_string(w, &json)
}

/// 读取 `WorkerCommand::SetConfig` 载荷。
pub fn read_set_config<R: Read>(r: &mut R) -> Result<SetConfigPayload, OcrError> {
    let raw = read_string(r)?;
    serde_json::from_str(&raw)
        .map_err(|e| OcrError::ProtocolError(format!("invalid SetConfig JSON: {e}")))
}

/// 写入前导状态阶段事件帧（`status = 100`）。
pub fn write_stage_event<W: Write>(
    w: &mut W,
    stage: OcrRecognitionStage,
    count: u32,
    detail: &str,
) -> Result<(), OcrError> {
    write_u32_le(w, PROTOCOL_MAGIC)?;
    write_u32_le(w, PROTOCOL_VERSION)?;
    write_u32_le(w, STATUS_STAGE_EVENT)?;
    write_u32_le(w, 0)?;
    write_u32_le(w, stage as u32)?;
    write_u32_le(w, count)?;
    write_string(w, detail)
}

/// 写入纯续期心跳帧（`status = 100`, `stage = 0`）。
pub fn write_stage_heartbeat<W: Write>(w: &mut W, detail: &str) -> Result<(), OcrError> {
    write_stage_event(w, OcrRecognitionStage::Heartbeat, 0, detail)
}

/// 写入完整 `T3OR v4` OCR 识别结果响应帧。
pub fn write_ocr_results<W: Write>(
    w: &mut W,
    lines: &[OcrResult],
    stats: &DeepOcrRunStats,
    active_tier: &str,
) -> Result<(), OcrError> {
    if lines.len() > MAX_OCR_LINES as usize {
        return Err(OcrError::ProtocolError("too many ocr lines".to_string()));
    }
    write_u32_le(w, PROTOCOL_MAGIC)?;
    write_u32_le(w, PROTOCOL_VERSION)?;
    write_u32_le(w, STATUS_OK)?;
    write_u32_le(w, lines.len() as u32)?;

    // WireRunStats (72 bytes)
    write_i64_le(w, stats.total_ms)?;
    write_i64_le(w, stats.load_ms)?;
    write_i64_le(w, stats.det_ms)?;
    write_i64_le(w, stats.pack_ms)?;
    write_i64_le(w, stats.rec_ms)?;
    write_i64_le(w, stats.refine_ms)?;
    write_u32_le(w, stats.detected_quads)?;
    write_u32_le(w, stats.strip_count)?;
    write_u32_le(w, stats.server_refine_candidate_count)?;
    write_u32_le(w, stats.server_refined_count)?;
    write_u32_le(w, stats.active_sessions)?;
    write_u32_le(w, if stats.auto_script_switched { 1 } else { 0 })?;

    write_string(w, &stats.bucket_profile)?;
    write_string(w, &stats.detected_script)?;
    write_string(w, active_tier)?;
    write_string(w, &stats.engine_generation)?;
    write_string(w, &stats.active_backend)?;

    for line in lines {
        if line.char_boxes.len() > MAX_CHAR_BOXES as usize
            || line.text.len() > MAX_IPC_STRING_BYTES as usize
        {
            return Err(OcrError::ProtocolError("line payload exceeds protocol limits".to_string()));
        }
        write_f32_le(w, line.confidence)?;
        write_i32_le(w, line.box_rect.x)?;
        write_i32_le(w, line.box_rect.y)?;
        write_i32_le(w, line.box_rect.width)?;
        write_i32_le(w, line.box_rect.height)?;
        write_i32_le(w, line.layout_region_id)?;
        write_i32_le(w, line.aligned_row_id)?;
        write_u32_le(w, line.text.len() as u32)?;
        write_u32_le(w, line.char_boxes.len() as u32)?;
        if !line.text.is_empty() {
            w.write_all(line.text.as_bytes())
                .map_err(|e| OcrError::IoError(e.to_string()))?;
        }
        for cb in &line.char_boxes {
            write_i32_le(w, cb.x)?;
            write_i32_le(w, cb.y)?;
            write_i32_le(w, cb.width)?;
            write_i32_le(w, cb.height)?;
        }
    }
    Ok(())
}

/// 读取完整 `T3OR v4` 响应流：自动消费任意数量前导阶段事件帧（`100`）与心跳帧（`0`），
/// 非心跳事件通过 `on_stage` 实时回调（心跳仅续期不扰 UI），最后解析正文结果。
pub fn read_ocr_results_with_stages<R, F>(
    r: &mut R,
    mut on_stage: F,
) -> Result<(OcrWorkerResponse, u32), OcrError>
where
    R: Read,
    F: FnMut(StageEventFrame),
{
    let mut heartbeat_count = 0u32;
    let line_count = loop {
        let magic = read_u32_le(r)?;
        let version = read_u32_le(r)?;
        let status = read_u32_le(r)?;
        let count = read_u32_le(r)?;
        if magic != PROTOCOL_MAGIC || version != PROTOCOL_VERSION {
            return Err(OcrError::ProtocolError(format!(
                "bad response header magic=0x{magic:08X} version={version}"
            )));
        }
        if status == STATUS_STAGE_EVENT {
            let stage_raw = read_u32_le(r)?;
            let ev_count = read_u32_le(r)?;
            let detail = read_string(r)?;
            if stage_raw == STAGE_HEARTBEAT {
                heartbeat_count = heartbeat_count.saturating_add(1);
            } else if let Some(stage) = OcrRecognitionStage::from_u32(stage_raw) {
                on_stage(StageEventFrame {
                    stage,
                    count: ev_count,
                    detail,
                });
            }
            continue;
        }
        if status != STATUS_OK {
            return Err(OcrError::RuntimeFailure(format!(
                "worker returned error status={status}"
            )));
        }
        if count > MAX_OCR_LINES {
            return Err(OcrError::ProtocolError(format!(
                "line_count {count} exceeds limit"
            )));
        }
        break count;
    };

    let mut stats = DeepOcrRunStats {
        total_ms: read_i64_le(r)?,
        load_ms: read_i64_le(r)?,
        det_ms: read_i64_le(r)?,
        pack_ms: read_i64_le(r)?,
        rec_ms: read_i64_le(r)?,
        refine_ms: read_i64_le(r)?,
        detected_quads: read_u32_le(r)?,
        strip_count: read_u32_le(r)?,
        server_refine_candidate_count: read_u32_le(r)?,
        server_refined_count: read_u32_le(r)?,
        active_sessions: read_u32_le(r)?,
        auto_script_switched: (read_u32_le(r)? & 1) != 0,
        ..Default::default()
    };
    stats.bucket_profile = read_string(r)?;
    stats.detected_script = read_string(r)?;
    let active_tier = read_string(r)?;
    stats.active_tier = active_tier.clone();
    stats.engine_generation = read_string(r)?;
    stats.active_backend = read_string(r)?;

    let mut lines = Vec::with_capacity(line_count as usize);
    for _ in 0..line_count {
        let confidence = read_f32_le(r)?;
        let box_rect = PixelRect::new(
            read_i32_le(r)?,
            read_i32_le(r)?,
            read_i32_le(r)?,
            read_i32_le(r)?,
        );
        let layout_region_id = read_i32_le(r)?;
        let aligned_row_id = read_i32_le(r)?;
        let text_bytes = read_u32_le(r)?;
        let char_box_count = read_u32_le(r)?;
        if text_bytes > MAX_IPC_STRING_BYTES || char_box_count > MAX_CHAR_BOXES {
            return Err(OcrError::ProtocolError("corrupt line header".to_string()));
        }
        let text = if text_bytes == 0 {
            String::new()
        } else {
            let mut buf = vec![0u8; text_bytes as usize];
            r.read_exact(&mut buf)
                .map_err(|e| OcrError::IoError(e.to_string()))?;
            String::from_utf8(buf)
                .map_err(|e| OcrError::ProtocolError(format!("invalid line utf8: {e}")))?
        };
        let mut char_boxes = Vec::with_capacity(char_box_count as usize);
        for _ in 0..char_box_count {
            char_boxes.push(PixelRect::new(
                read_i32_le(r)?,
                read_i32_le(r)?,
                read_i32_le(r)?,
                read_i32_le(r)?,
            ));
        }
        lines.push(OcrResult {
            text,
            confidence,
            box_rect,
            char_boxes,
            layout_region_id,
            aligned_row_id,
        });
    }

    Ok((
        OcrWorkerResponse {
            lines,
            stats,
            active_tier,
        },
        heartbeat_count,
    ))
}

/// 构造多用户会话物理隔离的 OCR Worker 命名管道地址（防止多并发 RDP 串台）。
pub fn build_scoped_ocr_worker_pipe_name(
    ns: &RuntimeNamespace,
    session_id: u32,
    user_sid: &str,
) -> String {
    ns.scoped_pipe_name("ocr_worker", session_id, user_sid)
}

// ── 两阶段智能热保活调度策略（SSOT）────────────────────────────────────────────

/// 根据物理内存总量与远程桌面会话环境解析硬件自适应 Stage-2 闲置退场超时（秒）。
#[inline]
pub const fn resolve_adaptive_ocr_worker_idle_seconds(
    total_phys_memory_bytes: u64,
    is_remote_session: bool,
    explicit_override_seconds: i32,
) -> i32 {
    if explicit_override_seconds > 0 {
        return explicit_override_seconds;
    }
    if is_remote_session
        || (total_phys_memory_bytes > 0
            && total_phys_memory_bytes <= LOW_RAM_OCR_IDLE_THRESHOLD_BYTES)
    {
        return LOW_RAM_OR_RDP_OCR_WORKER_IDLE_SECONDS;
    }
    if total_phys_memory_bytes >= HIGH_RAM_OCR_IDLE_THRESHOLD_BYTES {
        return HIGH_RAM_OCR_WORKER_IDLE_SECONDS;
    }
    DEFAULT_OCR_WORKER_IDLE_SECONDS
}

/// 联动内存策略 (`auto_exit` 封顶 90s / `warm_standby` 保留硬件基准)。
#[inline]
pub fn resolve_policy_adjusted_ocr_worker_idle_seconds(
    hardware_base_idle_sec: i32,
    memory_policy_id: &str,
) -> i32 {
    let safe_base = hardware_base_idle_sec.max(1);
    if memory_policy_id == "auto_exit" {
        safe_base.min(AUTO_EXIT_POLICY_OCR_IDLE_CAP_SECONDS)
    } else {
        safe_base
    }
}

/// 规范化用户配置的 `/ocr/workerIdleMinutes`（`<0 -> -1` 自动，`0 -> 0` 本次会话常驻，`1..=1440` 自定义）。
#[inline]
pub const fn normalize_ocr_worker_idle_minutes(raw_minutes: i32) -> i32 {
    if raw_minutes < 0 {
        OCR_WORKER_IDLE_MINUTES_AUTO
    } else if raw_minutes == 0 {
        OCR_WORKER_IDLE_MINUTES_SESSION_RESIDENT
    } else if raw_minutes > OCR_WORKER_IDLE_MINUTES_MAX {
        OCR_WORKER_IDLE_MINUTES_MAX
    } else {
        raw_minutes
    }
}

/// 综合硬件基准、内存策略与用户自定义分钟数计算最终生效闲置退出秒数。
pub fn resolve_effective_ocr_worker_idle_seconds(
    hardware_base_idle_sec: i32,
    memory_policy_id: &str,
    user_idle_minutes: i32,
) -> i32 {
    let norm = normalize_ocr_worker_idle_minutes(user_idle_minutes);
    if norm == OCR_WORKER_IDLE_MINUTES_SESSION_RESIDENT {
        0
    } else if norm > 0 {
        norm * 60
    } else {
        resolve_policy_adjusted_ocr_worker_idle_seconds(hardware_base_idle_sec, memory_policy_id)
    }
}

/// 按实际推理后端动态收敛自动模式退场时间（CPU 回退后端自动封顶 30s 及时释放激活堆）。
pub fn resolve_backend_adjusted_ocr_worker_idle_seconds(
    base_idle_sec: i32,
    user_explicit_idle: bool,
    active_backend: &str,
) -> i32 {
    if base_idle_sec == 0 || user_explicit_idle {
        return base_idle_sec;
    }
    let safe_base = base_idle_sec.max(1);
    if active_backend == "opencv_dnn_cpu" || active_backend == "ort_cpu_fallback" {
        safe_base.min(OPENCV_CPU_OCR_WORKER_IDLE_SECONDS)
    } else {
        safe_base
    }
}

/// 解析 Stage-1 软修剪周期（`<14GiB` 或 RDP 为 `45s`，`>=14GiB` 物理机为 `90s`）。
#[inline]
pub const fn resolve_adaptive_ocr_worker_soft_trim_seconds(
    total_phys_memory_bytes: u64,
    is_remote_session: bool,
) -> i32 {
    if is_remote_session
        || (total_phys_memory_bytes > 0
            && total_phys_memory_bytes < SOFT_TRIM_HIGH_RAM_THRESHOLD_BYTES)
    {
        LOW_RAM_OCR_WORKER_SOFT_TRIM_SECONDS
    } else {
        DEFAULT_OCR_WORKER_SOFT_TRIM_SECONDS
    }
}

/// OCR Worker 两阶段保活/退场时间表。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OcrWorkerIdleSchedule {
    pub enable_soft_trim: bool,
    pub stage1_seconds: i32,
    pub stage2_seconds: i32,
    pub disable_idle_exit: bool,
}

/// 计算两阶段保活时间表（Stage-1 软修剪 `45s/90s` -> Stage-2 闲置退出 `300s/90s/120s/30s`）。
#[inline]
pub const fn compute_ocr_worker_idle_schedule(
    idle_seconds: i32,
    soft_trim_seconds: i32,
) -> OcrWorkerIdleSchedule {
    if idle_seconds == 0 {
        let safe_soft = if soft_trim_seconds > 0 {
            soft_trim_seconds
        } else {
            DEFAULT_OCR_WORKER_SOFT_TRIM_SECONDS
        };
        return OcrWorkerIdleSchedule {
            enable_soft_trim: true,
            stage1_seconds: safe_soft,
            stage2_seconds: 0,
            disable_idle_exit: true,
        };
    }
    let safe_idle = if idle_seconds < 1 { 1 } else { idle_seconds };
    let enable_soft = soft_trim_seconds > 0
        && safe_idle > soft_trim_seconds
        && !(safe_idle <= LOW_RAM_OR_RDP_OCR_WORKER_IDLE_SECONDS
            && soft_trim_seconds >= LOW_RAM_OR_RDP_OCR_WORKER_IDLE_SECONDS);
    if enable_soft {
        OcrWorkerIdleSchedule {
            enable_soft_trim: true,
            stage1_seconds: soft_trim_seconds,
            stage2_seconds: safe_idle - soft_trim_seconds,
            disable_idle_exit: false,
        }
    } else {
        OcrWorkerIdleSchedule {
            enable_soft_trim: false,
            stage1_seconds: safe_idle,
            stage2_seconds: 0,
            disable_idle_exit: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn t3or_v4_roundtrip_with_leading_stage_events_and_heartbeats() {
        let mut wire = Vec::new();
        // 1. 写入请求头与元数据
        write_request_header(&mut wire, RequestHeader::new(WorkerCommand::Recognize)).unwrap();
        write_recognize_meta(
            &mut wire,
            RecognizeMeta {
                width: 640,
                height: 360,
                channels: 3,
                step_bytes: 1920,
                image_bytes: 691_200,
            },
        )
        .unwrap();

        let mut req_cur = Cursor::new(&wire);
        let hdr = read_request_header(&mut req_cur).unwrap();
        assert_eq!(hdr.command, WorkerCommand::Recognize);
        let meta = read_recognize_meta(&mut req_cur).unwrap();
        assert_eq!(meta.width, 640);
        assert_eq!(meta.image_bytes, 691_200);

        // 2. 写入前导心跳 + 阶段事件 + 正式 OCR 响应
        let mut resp_wire = Vec::new();
        write_stage_heartbeat(&mut resp_wire, "compiling_dml").unwrap();
        write_stage_event(
            &mut resp_wire,
            OcrRecognitionStage::LowConfidenceRefining,
            3,
            "medium_rec",
        )
        .unwrap();
        write_stage_heartbeat(&mut resp_wire, "refining").unwrap();

        let lines = vec![OcrResult {
            text: "Tools3000 极速识图".into(),
            confidence: 0.98,
            box_rect: PixelRect::new(10, 20, 180, 24),
            char_boxes: vec![PixelRect::new(10, 20, 14, 24); 14],
            layout_region_id: 1,
            aligned_row_id: 2,
        }];
        let stats = DeepOcrRunStats {
            total_ms: 42,
            det_ms: 15,
            rec_ms: 20,
            detected_quads: 1,
            strip_count: 1,
            auto_script_switched: true,
            bucket_profile: "960x640+16x320".into(),
            detected_script: "cjk".into(),
            engine_generation: "v6".into(),
            active_backend: "ort_dml_gpu".into(),
            ..Default::default()
        };
        write_ocr_results(&mut resp_wire, &lines, &stats, "mobile").unwrap();

        let mut stages = Vec::new();
        let (decoded, heartbeats) =
            read_ocr_results_with_stages(&mut Cursor::new(&resp_wire), |ev| stages.push(ev))
                .unwrap();

        assert_eq!(heartbeats, 2);
        assert_eq!(stages.len(), 1);
        assert_eq!(stages[0].stage, OcrRecognitionStage::LowConfidenceRefining);
        assert_eq!(stages[0].count, 3);
        assert_eq!(decoded.active_tier, "mobile");
        assert_eq!(decoded.lines.len(), 1);
        assert_eq!(decoded.lines[0].text, "Tools3000 极速识图");
        assert_eq!(decoded.lines[0].char_boxes.len(), 14);
        assert!(decoded.stats.auto_script_switched);
        assert_eq!(decoded.stats.active_backend, "ort_dml_gpu");
    }

    #[test]
    fn two_stage_keepalive_schedule_matches_hardware_and_memory_policy() {
        // 16GB 物理机默认: Stage-1 90s + Stage-2 210s (合计 300s)
        let ram_16g = 16u64 * 1024 * 1024 * 1024;
        let soft_16g = resolve_adaptive_ocr_worker_soft_trim_seconds(ram_16g, false);
        let idle_16g = resolve_adaptive_ocr_worker_idle_seconds(ram_16g, false, 0);
        assert_eq!(soft_16g, 90);
        assert_eq!(idle_16g, 300);
        let sched_16g = compute_ocr_worker_idle_schedule(idle_16g, soft_16g);
        assert_eq!(
            sched_16g,
            OcrWorkerIdleSchedule {
                enable_soft_trim: true,
                stage1_seconds: 90,
                stage2_seconds: 210,
                disable_idle_exit: false,
            }
        );

        // 8GB 低内存或 RDP: Stage-1 45s + Stage-2 75s (合计 120s)
        let ram_8g = 8u64 * 1024 * 1024 * 1024;
        let soft_8g = resolve_adaptive_ocr_worker_soft_trim_seconds(ram_8g, false);
        let idle_8g = resolve_adaptive_ocr_worker_idle_seconds(ram_8g, false, 0);
        assert_eq!(soft_8g, 45);
        assert_eq!(idle_8g, 120);
        assert_eq!(
            compute_ocr_worker_idle_schedule(idle_8g, soft_8g),
            OcrWorkerIdleSchedule {
                enable_soft_trim: true,
                stage1_seconds: 45,
                stage2_seconds: 75,
                disable_idle_exit: false,
            }
        );

        // auto_exit 策略封顶 90s; CPU 回退后端封顶 30s; 会话常驻 (0) 仅软修剪不退出
        assert_eq!(
            resolve_effective_ocr_worker_idle_seconds(300, "auto_exit", -1),
            90
        );
        assert_eq!(
            resolve_backend_adjusted_ocr_worker_idle_seconds(300, false, "opencv_dnn_cpu"),
            30
        );
        let resident = compute_ocr_worker_idle_schedule(0, 90);
        assert!(resident.enable_soft_trim);
        assert!(resident.disable_idle_exit);
        assert_eq!(resident.stage1_seconds, 90);
    }

    #[test]
    fn set_config_command_roundtrip_preserves_language_and_model_dir() {
        let mut wire = Vec::new();
        write_request_header(&mut wire, RequestHeader::new(WorkerCommand::SetConfig)).unwrap();
        let cfg = SetConfigPayload {
            language: Some("cyrillic".to_string()),
            model_dir: Some(r"D:\Tools3000Data\models\ocr".to_string()),
            engine: None,
            model_tier: None,
            script_mode: None,
            compute_backend: None,
            safe_cpu_mode: None,
        };
        write_set_config(&mut wire, &cfg).unwrap();

        let mut cur = Cursor::new(&wire);
        let hdr = read_request_header(&mut cur).unwrap();
        assert_eq!(hdr.command, WorkerCommand::SetConfig);
        assert_eq!(hdr.version, PROTOCOL_VERSION);
        let decoded = read_set_config(&mut cur).unwrap();
        assert_eq!(decoded, cfg);
    }
}
