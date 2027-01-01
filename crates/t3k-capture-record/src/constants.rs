//! `t3k-capture-record` 全局不可变业务常量与协议标识（单一事实源 SSOT）。
//!
//! 严守零魔术字面量、零硬编码与零原生 Emoji 规范。

// ── 模块与 RPC 路由标识 ────────────────────────────────────────────────────────

pub const CAPTURE_RECORD_MODULE_ID: &str = "capture_record";
pub const CAPTURE_RECORD_I18N_NAMESPACE: &str = "recording";
pub const CAPTURE_RECORD_CONFIG_POINTER: &str = "/recording";
pub const CAPTURE_RECORD_CONFIG_SCHEMA_VERSION: u32 = 1;

pub const RPC_RECORDING_GET_SETTINGS: &str = "recording.getSettings";
pub const RPC_RECORDING_UPDATE_SETTINGS: &str = "recording.updateSettings";
pub const RPC_RECORDING_START_OVERLAY: &str = "recording.startOverlay";
pub const RPC_RECORDING_GET_CAPABILITIES: &str = "recording.getCapabilities";
pub const RPC_RECORDING_GET_ENCODER_CAPABILITIES: &str = "recording.getEncoderCapabilities";
pub const RPC_RECORDING_RESET_ENCODER_CACHE: &str = "recording.resetEncoderCache";

// ── 录屏默认采集策略 ───────────────────────────────────────────────────────────

/// 默认开启系统扬声器环回，默认关闭麦克风以保护隐私。
pub const DEFAULT_CAPTURE_SYSTEM_AUDIO: bool = true;
pub const DEFAULT_CAPTURE_MICROPHONE: bool = false;
pub const DEFAULT_RECORD_FPS: u32 = 30;
pub const MIN_RECORD_FPS: u32 = 1;
pub const MAX_RECORD_FPS: u32 = 120;
pub const DEFAULT_RECORD_BITRATE_MBPS: u32 = 8;
pub const MIN_RECORD_BITRATE_MBPS: u32 = 1;
pub const MAX_RECORD_BITRATE_MBPS: u32 = 100;
pub const DEFAULT_COUNTDOWN_SECONDS: u32 = 3;
pub const ALLOWED_COUNTDOWN_SECONDS: [u32; 4] = [0, 3, 5, 10];

// ── 双轨编码器标识与策略常量 (#536) ────────────────────────────────────────────

/// 纯 Windows 原生 D3D11 + Media Foundation 硬件编码器统一 ID。
pub const MF_D3D11_H264_ENCODER_ID: &str = "h264_d3d11_mf";
pub const MF_D3D11_HEVC_ENCODER_ID: &str = "hevc_d3d11_mf";

/// 超过 1920x1200 像素面积时在 H.264 候选表追加 HEVC 主动提质。
pub const HIGH_RES_HEVC_UPGRADE_AREA_PX: u64 = 1920 * 1200;

/// 熔断黑名单缓存默认有效期：7 天（驱动升级或 OS Build 变更会经 envKey 自动失效）。
pub const ENCODER_BLOCK_TTL_SECONDS: i64 = 7 * 24 * 3600;
pub const ENCODER_CACHE_FILE_NAME: &str = "record_encoder_cache.json";
pub const ENCODER_CACHE_SCHEMA_VERSION: u32 = 1;

// ── Media Foundation D3D11 硬件编码器边界常量 ─────────────────────────────────

pub const MF_MIN_VIDEO_DIM: u32 = 16;
pub const MF_MAX_VIDEO_DIM: u32 = 8192;
pub const MF_MIN_FPS: u32 = 1;
pub const MF_MAX_FPS: u32 = 240;
pub const MF_MIN_BITRATE_BPS: u64 = 200_000;
pub const MF_MAX_BITRATE_BPS: u64 = 120_000_000;
pub const MF_HNS_PER_SECOND: i64 = 10_000_000;
pub const MF_NV12_RING_POOL_SIZE: usize = 6;
pub const MF_AAC_BITRATE_BYTES_PER_SEC: u32 = 24_000;
pub const MF_DEFAULT_AUDIO_FRAME_SAMPLES: u32 = 1024;
pub const MF_VERSION_WIN7_PLUS: u32 = 0x0002_0070;
pub const MF_STARTUP_FULL: u32 = 0;
pub const MF_STARTUP_LITE: u32 = 1;

/// `#536` 双显卡实机红线：CreateVideoProcessorInputView 源 BGRA 纹理 BindFlags 必须为 0。
pub const MF_D3D11_VP_BGRA_BIND_FLAGS: u32 = 0;

// ── T3RE v1 隔离 Worker 二进制协议常量 ─────────────────────────────────────────

/// 二进制协议魔数 `"T3RE"` (0x54335245)。
pub const REC_PROTO_MAGIC: u32 = 0x5433_5245;
pub const REC_PROTO_VERSION: u32 = 1;

/// SHM 尾部探测状态槽固定字节数（用于崩溃/卡死时追踪罪魁祸首编码器并写入黑名单）。
pub const REC_PROBE_STATUS_SLOT_BYTES: usize = 48;

/// 单帧共享内存槽最小分配字节数（64 KiB）。
pub const REC_MIN_FRAME_SLOT_BYTES: usize = 64 * 1024;

/// IPC 字符串最大安全载荷（16 MiB）与单块音频最大安全载荷（8 MiB）。
pub const REC_MAX_IPC_STRING_BYTES: usize = 16 * 1024 * 1024;
pub const REC_MAX_AUDIO_CHUNK_BYTES: usize = 8 * 1024 * 1024;

/// 导出进度错误详情最大回传长度（1 KiB）。
pub const EXPORT_MAX_ERROR_DETAIL_BYTES: usize = 1024;

/// 各类超时预算（毫秒）。
pub const REC_INIT_TIMEOUT_MS: u32 = 6_000;
pub const REC_FRAME_TIMEOUT_MS: u32 = 30_000;
pub const REC_FINAL_TIMEOUT_MS: u32 = 30_000;
pub const TOTAL_HW_PROBE_BUDGET_MS: u64 = 4_500;

// ── 48kHz 语音增强 DSP 常量 ───────────────────────────────────────────────────

pub const VOICE_DEFAULT_SAMPLE_RATE: u32 = 48_000;
pub const VOICE_MIN_SAMPLE_RATE: u32 = 8_000;
pub const VOICE_HPF_CUTOFF_HZ: f64 = 85.0;
pub const VOICE_HPF_Q: f64 = std::f64::consts::FRAC_1_SQRT_2;
pub const VOICE_MUD_CUT_HZ: f64 = 260.0;
pub const VOICE_MUD_CUT_Q: f64 = 1.15;
pub const VOICE_MUD_CUT_GAIN_DB: f64 = -2.2;
pub const VOICE_PRESENCE_BOOST_HZ: f64 = 3_400.0;
pub const VOICE_PRESENCE_BOOST_Q: f64 = 0.90;
pub const VOICE_PRESENCE_BOOST_GAIN_DB: f64 = 3.2;
pub const VOICE_GATE_FLOOR_GAIN: f32 = 0.16;
pub const VOICE_MAKEUP_GAIN: f32 = 1.32;
pub const VOICE_COMP_THRESHOLD: f32 = 0.22;
pub const VOICE_LIMITER_CEILING: f32 = 0.89;
pub const VOICE_SOFT_KNEE_START: f32 = 0.75;

// ── 演播室崩溃恢复与渲染容错常量 (#556) ───────────────────────────────────────

pub const STUDIO_SESSION_SCHEMA_VERSION: u32 = 1;
pub const STUDIO_DEBOUNCE_DELAY_MS: u32 = 500;
pub const STUDIO_MAX_RECOVERY_AGE_SECONDS: i64 = 7 * 24 * 3600;
pub const STUDIO_MAX_SESSION_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// 连续自动恢复未达稳态的最大次数；达到即触发毒丸隔离，100% 保留原始 MP4。
pub const STUDIO_MAX_RECOVERY_ATTEMPTS_BEFORE_QUARANTINE: u32 = 2;
/// 窗口稳态运行满 4000ms 后复位清零恢复计数。
pub const STUDIO_RECOVERY_STABILITY_CONFIRM_DELAY_MS: u64 = 4_000;
pub const STUDIO_RECOVERY_DIR_NAME: &str = "studio_recovery";
pub const STUDIO_QUARANTINE_DIR_NAME: &str = "quarantine";
pub const STUDIO_SESSION_FILE_NAME: &str = "session.t3kstudio.json";

/// Direct2D 连续渲染失败熔断阈值（1次原后端重建 -> 2次切软件 D2D -> 3次熔断安全退场）。
pub const STUDIO_MAX_CONSECUTIVE_RENDER_FAILURES: u32 = 3;
pub const STUDIO_PREVIEW_MIN_SIDE_PX: u32 = 320;
pub const STUDIO_PREVIEW_FAST_MAX_LONG_EDGE_PX: u32 = 1_360;
pub const STUDIO_PREVIEW_MIN_LONG_EDGE_PX: u32 = 1_280;
pub const STUDIO_PREVIEW_MAX_LONG_EDGE_PX: u32 = 3_200;

/// `#556` 极扁分辨率安全边界下限（防止 rows < 48 或 w < 64 时出现 clamp(min > max) 反转）。
pub const STUDIO_ULTRA_FLAT_MIN_SAFE_WIDTH: u32 = 64;
pub const STUDIO_ULTRA_FLAT_MIN_SAFE_HEIGHT: u32 = 48;

/// Direct2D / DXGI 设备丢失标准 HRESULT 常量（跨架构无 DLL 导入）。
pub const HRESULT_D2DERR_RECREATE_TARGET: i32 = 0x8899_000Cu32 as i32;
pub const HRESULT_DXGI_ERROR_DEVICE_REMOVED: i32 = 0x887A_0005u32 as i32;
pub const HRESULT_DXGI_ERROR_DEVICE_RESET: i32 = 0x887A_0007u32 as i32;
