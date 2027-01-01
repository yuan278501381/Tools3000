//! `T3RE v1` 二进制协议、SHM 尾部 `RecProbeStatusSlot(48B)` 与 Worker JSON 契约 (SSOT)。
//!
//! 协议涵盖：
//! 1. `RecCommand`: `Init=1`, `VideoFrame=2`, `AudioChunk=3`, `Finalize=4`, `Abort=5`；
//! 2. 全字段确定性小端编解码（0 未对齐引用，x64 与 ARM64 100% 字节级一致）；
//! 3. `RecProbeStatusSlot(48B)`：固定 48 字节结构体，附着于共享内存槽尾部或独立 probe 共享区，
//!    每次探测编码器前写入当前候选名、成功后清零，崩溃/挂死后宿主立即精准读取罪魁祸首写入黑名单；
//! 4. 静止重复帧零拷贝复用 (`StagedShmVideoFrame`)：帧像素只拷贝一次入 SHM，静止重复帧仅发送新 PTS；
//! 5. `ExportProgressPacket`、`StudioExportJobPayload`、`MediaProbeRequest`、`MediaProbeResult` 契约。

use std::io::{Read, Write};
use std::sync::atomic::{Ordering, fence};

use serde::{Deserialize, Serialize};

use crate::constants::{
    EXPORT_MAX_ERROR_DETAIL_BYTES, REC_MAX_AUDIO_CHUNK_BYTES, REC_MAX_IPC_STRING_BYTES,
    REC_MIN_FRAME_SLOT_BYTES, REC_PROBE_STATUS_SLOT_BYTES, REC_PROTO_MAGIC, REC_PROTO_VERSION,
};
#[cfg(feature = "full")]
use crate::studio_timeline::{StudioExportOptions, StudioRenderConfig, StudioTimelineData};

/// `T3RE v1` 录屏编码指令枚举。
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecCommand {
    Init = 1,
    VideoFrame = 2,
    AudioChunk = 3,
    Finalize = 4,
    Abort = 5,
}

impl RecCommand {
    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            1 => Some(Self::Init),
            2 => Some(Self::VideoFrame),
            3 => Some(Self::AudioChunk),
            4 => Some(Self::Finalize),
            5 => Some(Self::Abort),
            _ => None,
        }
    }
}

/// 视频像素传输格式标识（`T3RE v1` wire 编码）。
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecWirePixelFormat {
    Bgra32 = 0,
    Bgr24 = 1,
}

impl RecWirePixelFormat {
    pub const fn from_i32(v: i32) -> Option<Self> {
        match v {
            0 => Some(Self::Bgra32),
            1 => Some(Self::Bgr24),
            _ => None,
        }
    }

    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Bgra32 => 4,
            Self::Bgr24 => 3,
        }
    }
}

/// 协议错误分类。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtocolError {
    Io(String),
    InvalidMagic(u32),
    UnsupportedVersion(u32),
    UnknownCommand(u32),
    LengthLimitExceeded { len: usize, max: usize },
    InvalidUtf8,
    InvalidPayload(&'static str),
}

impl std::fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(e) => write!(f, "protocol io error: {e}"),
            Self::InvalidMagic(m) => write!(f, "invalid T3RE magic: 0x{m:08X}"),
            Self::UnsupportedVersion(v) => write!(f, "unsupported T3RE version: {v}"),
            Self::UnknownCommand(c) => write!(f, "unknown T3RE command: {c}"),
            Self::LengthLimitExceeded { len, max } => {
                write!(f, "ipc payload length {len} exceeds limit {max}")
            }
            Self::InvalidUtf8 => write!(f, "invalid utf-8 in ipc string"),
            Self::InvalidPayload(msg) => write!(f, "invalid protocol payload: {msg}"),
        }
    }
}

impl std::error::Error for ProtocolError {}

impl From<std::io::Error> for ProtocolError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

// ── 定长 Wire 结构体 ──────────────────────────────────────────────────────────

/// 16 字节 `T3RE v1` 指令头。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecCmdHeader {
    pub magic: u32,
    pub version: u32,
    pub command: RecCommand,
    pub reserved: u32,
}

impl RecCmdHeader {
    pub const WIRE_BYTES: usize = 16;

    pub const fn new(command: RecCommand) -> Self {
        Self {
            magic: REC_PROTO_MAGIC,
            version: REC_PROTO_VERSION,
            command,
            reserved: 0,
        }
    }

    pub fn encode_le(&self) -> [u8; Self::WIRE_BYTES] {
        let mut buf = [0u8; Self::WIRE_BYTES];
        buf[0..4].copy_from_slice(&self.magic.to_le_bytes());
        buf[4..8].copy_from_slice(&self.version.to_le_bytes());
        buf[8..12].copy_from_slice(&(self.command as u32).to_le_bytes());
        buf[12..16].copy_from_slice(&self.reserved.to_le_bytes());
        buf
    }

    pub fn decode_le(buf: &[u8; Self::WIRE_BYTES]) -> Result<Self, ProtocolError> {
        let magic = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        if magic != REC_PROTO_MAGIC {
            return Err(ProtocolError::InvalidMagic(magic));
        }
        let version = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
        if version != REC_PROTO_VERSION {
            return Err(ProtocolError::UnsupportedVersion(version));
        }
        let cmd_raw = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
        let command =
            RecCommand::from_u32(cmd_raw).ok_or(ProtocolError::UnknownCommand(cmd_raw))?;
        let reserved = u32::from_le_bytes([buf[12], buf[13], buf[14], buf[15]]);
        Ok(Self {
            magic,
            version,
            command,
            reserved,
        })
    }

    pub fn write_to<W: Write>(&self, writer: &mut W) -> Result<(), ProtocolError> {
        writer.write_all(&self.encode_le())?;
        Ok(())
    }

    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self, ProtocolError> {
        let mut buf = [0u8; Self::WIRE_BYTES];
        reader.read_exact(&mut buf)?;
        Self::decode_le(&buf)
    }
}

/// 48 字节初始化参数结构（与 C++ `RecInitWire` 内存布局 1:1 对齐）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecInitWire {
    pub format: i32,
    pub width: i32,
    pub height: i32,
    pub fps: i32,
    pub bitrate_mbps: i32,
    pub enable_audio: i32,
    pub audio_sample_rate: i32,
    pub audio_channels: i32,
    pub frame_slot_bytes: u64,
    pub encoder_mode: i32,
    pub reserved: i32,
}

impl RecInitWire {
    pub const WIRE_BYTES: usize = 48;

    pub fn encode_le(&self) -> [u8; Self::WIRE_BYTES] {
        let mut b = [0u8; Self::WIRE_BYTES];
        b[0..4].copy_from_slice(&self.format.to_le_bytes());
        b[4..8].copy_from_slice(&self.width.to_le_bytes());
        b[8..12].copy_from_slice(&self.height.to_le_bytes());
        b[12..16].copy_from_slice(&self.fps.to_le_bytes());
        b[16..20].copy_from_slice(&self.bitrate_mbps.to_le_bytes());
        b[20..24].copy_from_slice(&self.enable_audio.to_le_bytes());
        b[24..28].copy_from_slice(&self.audio_sample_rate.to_le_bytes());
        b[28..32].copy_from_slice(&self.audio_channels.to_le_bytes());
        b[32..40].copy_from_slice(&self.frame_slot_bytes.to_le_bytes());
        b[40..44].copy_from_slice(&self.encoder_mode.to_le_bytes());
        b[44..48].copy_from_slice(&self.reserved.to_le_bytes());
        b
    }

    pub fn decode_le(b: &[u8; Self::WIRE_BYTES]) -> Self {
        Self {
            format: i32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            width: i32::from_le_bytes([b[4], b[5], b[6], b[7]]),
            height: i32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            fps: i32::from_le_bytes([b[12], b[13], b[14], b[15]]),
            bitrate_mbps: i32::from_le_bytes([b[16], b[17], b[18], b[19]]),
            enable_audio: i32::from_le_bytes([b[20], b[21], b[22], b[23]]),
            audio_sample_rate: i32::from_le_bytes([b[24], b[25], b[26], b[27]]),
            audio_channels: i32::from_le_bytes([b[28], b[29], b[30], b[31]]),
            frame_slot_bytes: u64::from_le_bytes([
                b[32], b[33], b[34], b[35], b[36], b[37], b[38], b[39],
            ]),
            encoder_mode: i32::from_le_bytes([b[40], b[41], b[42], b[43]]),
            reserved: i32::from_le_bytes([b[44], b[45], b[46], b[47]]),
        }
    }

    pub fn write_to<W: Write>(&self, writer: &mut W) -> Result<(), ProtocolError> {
        writer.write_all(&self.encode_le())?;
        Ok(())
    }

    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self, ProtocolError> {
        let mut buf = [0u8; Self::WIRE_BYTES];
        reader.read_exact(&mut buf)?;
        Ok(Self::decode_le(&buf))
    }
}

/// 16 字节初始化应答结构。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecInitReplyWire {
    pub ok: i32,
    pub hardware_encoder: i32,
    pub audio_enabled: i32,
    pub audio_frame_samples: i32,
}

impl RecInitReplyWire {
    pub const WIRE_BYTES: usize = 16;

    pub fn encode_le(&self) -> [u8; Self::WIRE_BYTES] {
        let mut b = [0u8; Self::WIRE_BYTES];
        b[0..4].copy_from_slice(&self.ok.to_le_bytes());
        b[4..8].copy_from_slice(&self.hardware_encoder.to_le_bytes());
        b[8..12].copy_from_slice(&self.audio_enabled.to_le_bytes());
        b[12..16].copy_from_slice(&self.audio_frame_samples.to_le_bytes());
        b
    }

    pub fn decode_le(b: &[u8; Self::WIRE_BYTES]) -> Self {
        Self {
            ok: i32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            hardware_encoder: i32::from_le_bytes([b[4], b[5], b[6], b[7]]),
            audio_enabled: i32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            audio_frame_samples: i32::from_le_bytes([b[12], b[13], b[14], b[15]]),
        }
    }

    pub fn write_to<W: Write>(&self, writer: &mut W) -> Result<(), ProtocolError> {
        writer.write_all(&self.encode_le())?;
        Ok(())
    }

    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self, ProtocolError> {
        let mut buf = [0u8; Self::WIRE_BYTES];
        reader.read_exact(&mut buf)?;
        Ok(Self::decode_le(&buf))
    }
}

/// 32 字节视频帧提交元数据结构（像素数据位于 SHM，实现静止重复帧零拷贝复用）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecVideoFrameWire {
    pub pts: i64,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub pixel_format: i32,
    pub is_key_frame: i32,
    /// `1` 表示复用 SHM 中上一帧像素（零拷贝静止重复帧），`0` 表示新写入帧。
    pub reuse_previous_frame: i32,
}

impl RecVideoFrameWire {
    pub const WIRE_BYTES: usize = 32;

    pub fn encode_le(&self) -> [u8; Self::WIRE_BYTES] {
        let mut b = [0u8; Self::WIRE_BYTES];
        b[0..8].copy_from_slice(&self.pts.to_le_bytes());
        b[8..12].copy_from_slice(&self.width.to_le_bytes());
        b[12..16].copy_from_slice(&self.height.to_le_bytes());
        b[16..20].copy_from_slice(&self.stride.to_le_bytes());
        b[20..24].copy_from_slice(&self.pixel_format.to_le_bytes());
        b[24..28].copy_from_slice(&self.is_key_frame.to_le_bytes());
        b[28..32].copy_from_slice(&self.reuse_previous_frame.to_le_bytes());
        b
    }

    pub fn decode_le(b: &[u8; Self::WIRE_BYTES]) -> Self {
        Self {
            pts: i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
            width: i32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            height: i32::from_le_bytes([b[12], b[13], b[14], b[15]]),
            stride: i32::from_le_bytes([b[16], b[17], b[18], b[19]]),
            pixel_format: i32::from_le_bytes([b[20], b[21], b[22], b[23]]),
            is_key_frame: i32::from_le_bytes([b[24], b[25], b[26], b[27]]),
            reuse_previous_frame: i32::from_le_bytes([b[28], b[29], b[30], b[31]]),
        }
    }

    pub fn write_to<W: Write>(&self, writer: &mut W) -> Result<(), ProtocolError> {
        writer.write_all(&self.encode_le())?;
        Ok(())
    }

    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self, ProtocolError> {
        let mut buf = [0u8; Self::WIRE_BYTES];
        reader.read_exact(&mut buf)?;
        Ok(Self::decode_le(&buf))
    }
}

/// 24 字节音频分片头结构（紧随其后为 `byte_count` 字节交错 f32 PCM）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecAudioChunkWire {
    pub pts: i64,
    pub nb_samples: i32,
    pub channels: i32,
    pub byte_count: u32,
    pub reserved: u32,
}

impl RecAudioChunkWire {
    pub const WIRE_BYTES: usize = 24;

    pub fn encode_le(&self) -> [u8; Self::WIRE_BYTES] {
        let mut b = [0u8; Self::WIRE_BYTES];
        b[0..8].copy_from_slice(&self.pts.to_le_bytes());
        b[8..12].copy_from_slice(&self.nb_samples.to_le_bytes());
        b[12..16].copy_from_slice(&self.channels.to_le_bytes());
        b[16..20].copy_from_slice(&self.byte_count.to_le_bytes());
        b[20..24].copy_from_slice(&self.reserved.to_le_bytes());
        b
    }

    pub fn decode_le(b: &[u8; Self::WIRE_BYTES]) -> Self {
        Self {
            pts: i64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]),
            nb_samples: i32::from_le_bytes([b[8], b[9], b[10], b[11]]),
            channels: i32::from_le_bytes([b[12], b[13], b[14], b[15]]),
            byte_count: u32::from_le_bytes([b[16], b[17], b[18], b[19]]),
            reserved: u32::from_le_bytes([b[20], b[21], b[22], b[23]]),
        }
    }

    pub fn write_to<W: Write>(&self, writer: &mut W) -> Result<(), ProtocolError> {
        if (self.byte_count as usize) > REC_MAX_AUDIO_CHUNK_BYTES {
            return Err(ProtocolError::LengthLimitExceeded {
                len: self.byte_count as usize,
                max: REC_MAX_AUDIO_CHUNK_BYTES,
            });
        }
        writer.write_all(&self.encode_le())?;
        Ok(())
    }

    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self, ProtocolError> {
        let mut buf = [0u8; Self::WIRE_BYTES];
        reader.read_exact(&mut buf)?;
        let hdr = Self::decode_le(&buf);
        if (hdr.byte_count as usize) > REC_MAX_AUDIO_CHUNK_BYTES {
            return Err(ProtocolError::LengthLimitExceeded {
                len: hdr.byte_count as usize,
                max: REC_MAX_AUDIO_CHUNK_BYTES,
            });
        }
        Ok(hdr)
    }
}

/// 8 字节指令确认回包（`Finalize` 时 `extra != 0` 表示 `close_ok == true`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecAckWire {
    pub ok: i32,
    pub extra: i32,
}

impl RecAckWire {
    pub const WIRE_BYTES: usize = 8;

    pub const fn ok(extra: i32) -> Self {
        Self { ok: 1, extra }
    }

    pub const fn fail(extra: i32) -> Self {
        Self { ok: 0, extra }
    }

    pub fn encode_le(&self) -> [u8; Self::WIRE_BYTES] {
        let mut b = [0u8; Self::WIRE_BYTES];
        b[0..4].copy_from_slice(&self.ok.to_le_bytes());
        b[4..8].copy_from_slice(&self.extra.to_le_bytes());
        b
    }

    pub fn decode_le(b: &[u8; Self::WIRE_BYTES]) -> Self {
        Self {
            ok: i32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            extra: i32::from_le_bytes([b[4], b[5], b[6], b[7]]),
        }
    }

    pub fn write_to<W: Write>(&self, writer: &mut W) -> Result<(), ProtocolError> {
        writer.write_all(&self.encode_le())?;
        Ok(())
    }

    pub fn read_from<R: Read>(reader: &mut R) -> Result<Self, ProtocolError> {
        let mut buf = [0u8; Self::WIRE_BYTES];
        reader.read_exact(&mut buf)?;
        Ok(Self::decode_le(&buf))
    }
}

/// 长度前缀 UTF-8 IPC 字符串写入（4B LE 长度 + UTF-8 字节）。
pub fn write_ipc_string<W: Write>(writer: &mut W, text: &str) -> Result<(), ProtocolError> {
    let bytes = text.as_bytes();
    if bytes.len() > REC_MAX_IPC_STRING_BYTES {
        return Err(ProtocolError::LengthLimitExceeded {
            len: bytes.len(),
            max: REC_MAX_IPC_STRING_BYTES,
        });
    }
    writer.write_all(&(bytes.len() as u32).to_le_bytes())?;
    if !bytes.is_empty() {
        writer.write_all(bytes)?;
    }
    Ok(())
}

/// 长度前缀 UTF-8 IPC 字符串读取（防超长 OOM）。
pub fn read_ipc_string<R: Read>(reader: &mut R) -> Result<String, ProtocolError> {
    let mut len_buf = [0u8; 4];
    reader.read_exact(&mut len_buf)?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > REC_MAX_IPC_STRING_BYTES {
        return Err(ProtocolError::LengthLimitExceeded {
            len,
            max: REC_MAX_IPC_STRING_BYTES,
        });
    }
    if len == 0 {
        return Ok(String::new());
    }
    let mut data = vec![0u8; len];
    reader.read_exact(&mut data)?;
    String::from_utf8(data).map_err(|_| ProtocolError::InvalidUtf8)
}

// ── SHM 尾部 RecProbeStatusSlot (48B) 与静止重复帧零拷贝复用 ───────────────────

/// 固定 48 字节 SHM 尾部编码器探测状态槽（与 C++ `RecProbeStatusSlot` 严格同构）。
///
/// 当隔离编码子进程正在打开某 GPU 硬件编码器而卡死或驱动触发 AV 崩溃时，
/// 宿主进程直接从共享内存尾部 48 字节读取正在探测的编码器名并永久加入黑名单。
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecProbeStatusSlot {
    pub active_codec: [u8; REC_PROBE_STATUS_SLOT_BYTES],
}

const _: () = assert!(std::mem::size_of::<RecProbeStatusSlot>() == REC_PROBE_STATUS_SLOT_BYTES);

impl Default for RecProbeStatusSlot {
    fn default() -> Self {
        Self::new()
    }
}

impl RecProbeStatusSlot {
    pub const BYTE_SIZE: usize = REC_PROBE_STATUS_SLOT_BYTES;

    pub const fn new() -> Self {
        Self {
            active_codec: [0u8; REC_PROBE_STATUS_SLOT_BYTES],
        }
    }

    pub fn write_active_codec(&mut self, codec_name: &str) {
        self.active_codec.fill(0);
        let bytes = codec_name.as_bytes();
        let copy_len = bytes.len().min(REC_PROBE_STATUS_SLOT_BYTES - 1);
        self.active_codec[..copy_len].copy_from_slice(&bytes[..copy_len]);
        fence(Ordering::SeqCst);
    }

    pub fn clear(&mut self) {
        self.active_codec.fill(0);
        fence(Ordering::SeqCst);
    }

    pub fn read_active_codec(&self) -> String {
        fence(Ordering::SeqCst);
        let nul_pos = self
            .active_codec
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(REC_PROBE_STATUS_SLOT_BYTES - 1);
        String::from_utf8_lossy(&self.active_codec[..nul_pos]).into_owned()
    }

    pub fn write_into_shm_tail(shm: &mut [u8], codec_name: &str) -> bool {
        if shm.len() < REC_PROBE_STATUS_SLOT_BYTES {
            return false;
        }
        let tail_start = shm.len() - REC_PROBE_STATUS_SLOT_BYTES;
        let mut slot = Self::new();
        slot.write_active_codec(codec_name);
        shm[tail_start..].copy_from_slice(&slot.active_codec);
        fence(Ordering::SeqCst);
        true
    }

    pub fn read_from_shm_tail(shm: &[u8]) -> Option<Self> {
        if shm.len() < REC_PROBE_STATUS_SLOT_BYTES {
            return None;
        }
        fence(Ordering::SeqCst);
        let tail_start = shm.len() - REC_PROBE_STATUS_SLOT_BYTES;
        let mut slot = Self::new();
        slot.active_codec.copy_from_slice(&shm[tail_start..]);
        Some(slot)
    }
}

/// 计算单帧共享内存总字节数 = 帧数据槽 (`>= 64 KiB`) + 尾部 `RecProbeStatusSlot(48B)`。
pub fn compute_shm_layout_with_probe_slot(width: u32, height: u32) -> Option<(usize, usize)> {
    let frame_bytes = (width as usize).checked_mul(height as usize)?.checked_mul(4)?;
    let frame_slot_bytes = frame_bytes.max(REC_MIN_FRAME_SLOT_BYTES);
    let total_bytes = frame_slot_bytes.checked_add(REC_PROBE_STATUS_SLOT_BYTES)?;
    Some((frame_slot_bytes, total_bytes))
}

/// 静止重复帧零拷贝复用暂存控制器。
///
/// 首次捕获新画面调用 `stage_into_shm` 写入共享内存像素槽并记录帧元数据；
/// 当后续时间戳画面静止不变时，调用 `make_repeat_frame_wire(pts, is_key_frame)` 零拷贝复用 SHM 像素。
#[derive(Debug, Default, Clone, Copy)]
pub struct StagedShmVideoFrame {
    width: u32,
    height: u32,
    stride: usize,
    pixel_format: Option<RecWirePixelFormat>,
    copy_count: u64,
    reuse_count: u64,
}

impl StagedShmVideoFrame {
    pub const fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            stride: 0,
            pixel_format: None,
            copy_count: 0,
            reuse_count: 0,
        }
    }

    pub const fn copy_count(&self) -> u64 {
        self.copy_count
    }

    pub const fn reuse_count(&self) -> u64 {
        self.reuse_count
    }

    pub const fn has_staged_frame(&self) -> bool {
        self.pixel_format.is_some()
    }

    /// 将新一帧像素写入共享内存数据槽（不触碰尾部 48B `RecProbeStatusSlot`）。
    pub fn stage_into_shm(
        &mut self,
        shm_frame_slot: &mut [u8],
        src_data: &[u8],
        width: u32,
        height: u32,
        src_stride: usize,
        format: RecWirePixelFormat,
    ) -> Result<(), ProtocolError> {
        if width == 0 || height == 0 {
            return Err(ProtocolError::InvalidPayload("zero video frame dimensions"));
        }
        let packed_stride = (width as usize)
            .checked_mul(format.bytes_per_pixel())
            .ok_or(ProtocolError::InvalidPayload("stride overflow"))?;
        if src_stride < packed_stride {
            return Err(ProtocolError::InvalidPayload("src_stride smaller than tight row"));
        }
        let total_bytes = packed_stride
            .checked_mul(height as usize)
            .ok_or(ProtocolError::InvalidPayload("frame byte size overflow"))?;
        if total_bytes > shm_frame_slot.len() {
            return Err(ProtocolError::InvalidPayload("frame exceeds shm slot capacity"));
        }
        let required_src = src_stride
            .checked_mul((height - 1) as usize)
            .and_then(|v| v.checked_add(packed_stride))
            .ok_or(ProtocolError::InvalidPayload("src length overflow"))?;
        if src_data.len() < required_src {
            return Err(ProtocolError::InvalidPayload("src buffer truncated"));
        }

        if src_stride == packed_stride {
            shm_frame_slot[..total_bytes].copy_from_slice(&src_data[..total_bytes]);
        } else {
            for y in 0..(height as usize) {
                let s0 = y * src_stride;
                let d0 = y * packed_stride;
                shm_frame_slot[d0..d0 + packed_stride]
                    .copy_from_slice(&src_data[s0..s0 + packed_stride]);
            }
        }
        self.width = width;
        self.height = height;
        self.stride = packed_stride;
        self.pixel_format = Some(format);
        self.copy_count += 1;
        Ok(())
    }

    /// 生成新写入帧的 `RecVideoFrameWire`。
    pub fn make_fresh_frame_wire(&self, pts: i64, is_key_frame: bool) -> Option<RecVideoFrameWire> {
        let fmt = self.pixel_format?;
        Some(RecVideoFrameWire {
            pts,
            width: self.width as i32,
            height: self.height as i32,
            stride: self.stride as i32,
            pixel_format: fmt as i32,
            is_key_frame: i32::from(is_key_frame),
            reuse_previous_frame: 0,
        })
    }

    /// 静止重复帧零拷贝复用：直接复用当前 SHM 数据槽中的像素，仅推进 `pts`！
    pub fn make_repeat_frame_wire(
        &mut self,
        pts: i64,
        is_key_frame: bool,
    ) -> Option<RecVideoFrameWire> {
        let fmt = self.pixel_format?;
        self.reuse_count += 1;
        Some(RecVideoFrameWire {
            pts,
            width: self.width as i32,
            height: self.height as i32,
            stride: self.stride as i32,
            pixel_format: fmt as i32,
            is_key_frame: i32::from(is_key_frame),
            reuse_previous_frame: 1,
        })
    }
}

// ── StudioExport 进度回传协议 & JSON 契约 ────────────────────────────────────

/// `studio-export` 隔离导出进度状态。
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportProgressState {
    Running = 0,
    DoneOk = 1,
    DoneFail = 2,
    Canceled = 3,
}

impl ExportProgressState {
    pub const fn from_i32(v: i32) -> Option<Self> {
        match v {
            0 => Some(Self::Running),
            1 => Some(Self::DoneOk),
            2 => Some(Self::DoneFail),
            3 => Some(Self::Canceled),
            _ => None,
        }
    }
}

/// 16 字节 `studio-export` 实时进度回传包（`DoneFail` 时后接 `error_bytes <= 1024` UTF-8 诊断文本）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExportProgressPacket {
    pub progress01: f64,
    pub state: ExportProgressState,
    pub error_bytes: u32,
}

impl ExportProgressPacket {
    pub const WIRE_BYTES: usize = 16;

    pub fn encode_le(&self) -> [u8; Self::WIRE_BYTES] {
        let mut b = [0u8; Self::WIRE_BYTES];
        b[0..8].copy_from_slice(&self.progress01.clamp(0.0, 1.0).to_le_bytes());
        b[8..12].copy_from_slice(&(self.state as i32).to_le_bytes());
        b[12..16].copy_from_slice(&(self.error_bytes as i32).to_le_bytes());
        b
    }

    pub fn decode_le(b: &[u8; Self::WIRE_BYTES]) -> Result<Self, ProtocolError> {
        let raw_p = f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
        let progress01 = if raw_p.is_finite() {
            raw_p.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let state_raw = i32::from_le_bytes([b[8], b[9], b[10], b[11]]);
        let state = ExportProgressState::from_i32(state_raw)
            .ok_or(ProtocolError::InvalidPayload("unknown export progress state"))?;
        let err_raw = i32::from_le_bytes([b[12], b[13], b[14], b[15]]);
        if err_raw < 0 || (err_raw as usize) > EXPORT_MAX_ERROR_DETAIL_BYTES {
            return Err(ProtocolError::LengthLimitExceeded {
                len: err_raw.max(0) as usize,
                max: EXPORT_MAX_ERROR_DETAIL_BYTES,
            });
        }
        Ok(Self {
            progress01,
            state,
            error_bytes: err_raw as u32,
        })
    }

    pub fn write_with_error<W: Write>(
        writer: &mut W,
        progress01: f64,
        state: ExportProgressState,
        error_detail: &str,
    ) -> Result<(), ProtocolError> {
        let detail_bytes = if state == ExportProgressState::DoneFail {
            let max_len = error_detail.len().min(EXPORT_MAX_ERROR_DETAIL_BYTES);
            // 保证按 UTF-8 字符边界截断
            let mut cut = max_len;
            while cut > 0 && !error_detail.is_char_boundary(cut) {
                cut -= 1;
            }
            &error_detail.as_bytes()[..cut]
        } else {
            &[]
        };
        let pkt = Self {
            progress01: progress01.clamp(0.0, 1.0),
            state,
            error_bytes: detail_bytes.len() as u32,
        };
        writer.write_all(&pkt.encode_le())?;
        if !detail_bytes.is_empty() {
            writer.write_all(detail_bytes)?;
        }
        Ok(())
    }

    pub fn read_with_error<R: Read>(reader: &mut R) -> Result<(Self, String), ProtocolError> {
        let mut buf = [0u8; Self::WIRE_BYTES];
        reader.read_exact(&mut buf)?;
        let pkt = Self::decode_le(&buf)?;
        let mut err_text = String::new();
        if pkt.error_bytes > 0 {
            let mut raw = vec![0u8; pkt.error_bytes as usize];
            reader.read_exact(&mut raw)?;
            err_text = String::from_utf8_lossy(&raw).into_owned();
        }
        Ok((pkt, err_text))
    }
}

/// 演播室导出作业 JSON 载荷契约（与 C++ `StudioExportJobPayload` 100% 兼容）。
#[cfg(feature = "full")]
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StudioExportJobPayload {
    pub raw_input_path_utf8: String,
    pub final_output_path_utf8: String,
    #[serde(default)]
    pub trace_id: String,
    #[serde(default)]
    pub timeline: StudioTimelineData,
    #[serde(default)]
    pub config: StudioRenderConfig,
    #[serde(default)]
    pub export_opts: StudioExportOptions,
}

#[cfg(feature = "full")]
impl StudioExportJobPayload {
    pub fn to_json_string(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string_pretty(self)
    }

    pub fn from_json_str(text: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(text)
    }
}

/// `media-probe` 作业请求 JSON 契约。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaProbeRequest {
    pub input_path: String,
    pub output_path: String,
    #[serde(default = "default_probe_max_frames")]
    pub max_frames: u32,
    #[serde(default = "default_probe_max_thumb_width")]
    pub max_thumb_width: u32,
}

const fn default_probe_max_frames() -> u32 {
    5
}

const fn default_probe_max_thumb_width() -> u32 {
    420
}

/// `media-probe` 单张关键帧缩略图条目。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaProbeThumbnail {
    pub timestamp_sec: f64,
    pub data_uri: String,
}

/// `media-probe` 探测输出 JSON 契约（与 C++ `MediaProbeWorker.cpp` 100% 字段对齐）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaProbeResult {
    pub ok: bool,
    pub duration_sec: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub bitrate_kbps: u64,
    pub video_codec: String,
    pub audio_codec: String,
    pub audio_channels: u32,
    pub audio_sample_rate: u32,
    pub container_format: String,
    #[serde(default)]
    pub thumbnails: Vec<MediaProbeThumbnail>,
}
