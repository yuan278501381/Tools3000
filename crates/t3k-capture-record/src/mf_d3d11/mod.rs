//! 纯 Windows 原生 D3D11 + Media Foundation 真实 GPU 硬件编码封装（零外部依赖，x64 & ARM64 通用）。
//!
//! 严格固化 `#536` 全部双显卡实机红线：
//! 1. **冷启动 0 预载**：全部 `mfplat.dll` / `mfreadwrite.dll` / `d3d11.dll` / `dxgi.dll` 导出函数
//!    均经 `LoadLibraryExW(..., LOAD_LIBRARY_SEARCH_SYSTEM32)` + `GetProcAddress` 惰性动态解析，
//!    Windows N/KN 精简版缺失 Media Feature Pack 时无损降级，绝不触发延迟加载崩溃；
//! 2. **双显卡暗坑 #1 (`BindFlags = 0`)**：`CreateVideoProcessorInputView` 源 BGRA 纹理
//!    `BindFlags` 严格固定为 `0`（严禁传 `D3D11_BIND_SHADER_RESOURCE`，否则 Intel/NVIDIA 均返 `E_INVALIDARG`）；
//! 3. **双显卡暗坑 #2 (`Finalize()` 后禁止 `Flush()`)**：`IMFSinkWriter::Finalize()` 内部完成 MP4
//!    `moov` 封尾并关闭底层 `IMFByteStream`，严禁在 `Finalize()` 成功后再调用 `IMFByteStream::Flush()`
//!    引发伪失败 `close_ok = false`；
//! 4. **双显卡暗坑 #3 (双重防伪硬编核验)**：前置 `MFTEnumEx(..., MFT_ENUM_FLAG_HARDWARE)` +
//!    后置 `IMFSinkWriterEx::GetTransformForStream` 逐项审计 MFT 属性与友好名，100% 拒绝微软软件 MFT 伪装。

mod dynamic_api;
mod encoder;

use serde::{Deserialize, Serialize};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::{MFVideoFormat_H264, MFVideoFormat_HEVC};
use windows::core::GUID;

use crate::constants::{
    MF_D3D11_H264_ENCODER_ID, MF_D3D11_HEVC_ENCODER_ID, MF_D3D11_VP_BGRA_BIND_FLAGS,
};

pub use dynamic_api::probe_mf_d3d11_hardware_encoders;
pub use encoder::MfD3d11Encoder;

/// 原生 D3D11 + Media Foundation 目标编码格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MfVideoCodec {
    #[default]
    H264 = 0,
    Hevc = 1,
}

impl MfVideoCodec {
    pub const fn encoder_id(self) -> &'static str {
        match self {
            Self::H264 => MF_D3D11_H264_ENCODER_ID,
            Self::Hevc => MF_D3D11_HEVC_ENCODER_ID,
        }
    }

    pub(crate) const fn subtype_guid(self) -> GUID {
        match self {
            Self::H264 => MFVideoFormat_H264,
            Self::Hevc => MFVideoFormat_HEVC,
        }
    }
}

/// 传入 `MfD3d11Encoder::write_video_frame` 的原始像素排布。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MfPixelFormat {
    Bgra32,
    Bgr24,
}

impl MfPixelFormat {
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Bgra32 => 4,
            Self::Bgr24 => 3,
        }
    }
}

/// 原生 D3D11 + Media Foundation 硬件 MFT 探测结果（只读诊断）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MfHardwareEncoderProbeResult {
    pub mf_runtime_available: bool,
    pub d3d11_available: bool,
    pub d3d11_feature_level: u32,
    pub h264_hardware_mft_available: bool,
    pub hevc_hardware_mft_available: bool,
    pub adapter_vendor_id: u32,
    pub adapter_device_id: u32,
    pub adapter_name: String,
    pub h264_mft_names: Vec<String>,
    pub hevc_mft_names: Vec<String>,
    pub detail_error: String,
}

/// `MfD3d11Encoder` 初始化配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MfD3d11EncoderConfig {
    pub codec: MfVideoCodec,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_bps: u64,
    pub enable_audio: bool,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
    pub output_path_utf8: String,
}

impl Default for MfD3d11EncoderConfig {
    fn default() -> Self {
        Self {
            codec: MfVideoCodec::H264,
            width: 0,
            height: 0,
            fps: 30,
            bitrate_bps: 8_000_000,
            enable_audio: false,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            output_path_utf8: String::new(),
        }
    }
}

/// `MfD3d11Encoder` 初始化成功/失败诊断摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MfD3d11InitInfo {
    pub ok: bool,
    pub hardware_verified: bool,
    pub video_processor_gpu_csc: bool,
    pub audio_enabled: bool,
    pub audio_frame_samples: u32,
    pub encoder_id: String,
    pub mft_friendly_name: String,
    pub adapter_name: String,
    pub audio_encoder_name: String,
    pub error: String,
}

// ── #536 三重实机暗坑的纯可测守护契约 ─────────────────────────────────────────

/// `#536` 暗坑 1 守护：构造用于 `CreateVideoProcessorInputView` 的 BGRA 源纹理描述符。
///
/// 强制设置 `BindFlags = 0`（严禁传 `D3D11_BIND_SHADER_RESOURCE`，否则 Intel / NVIDIA 驱动均返 `E_INVALIDARG`）。
pub fn build_video_processor_bgra_texture_desc(width: u32, height: u32) -> D3D11_TEXTURE2D_DESC {
    D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: MF_D3D11_VP_BGRA_BIND_FLAGS,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    }
}

/// `#536` 暗坑 1 静态/运行期审计：校验 `CreateVideoProcessorInputView` 源 BGRA 纹理必须满足 `BindFlags == 0` 且绝不含 `D3D11_BIND_SHADER_RESOURCE`。
pub fn validate_video_processor_bgra_desc(desc: &D3D11_TEXTURE2D_DESC) -> Result<(), &'static str> {
    if desc.Width == 0 || desc.Height == 0 {
        return Err("bgra_texture_zero_dimensions");
    }
    if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
        return Err("bgra_texture_invalid_format");
    }
    if (desc.BindFlags & (D3D11_BIND_SHADER_RESOURCE.0 as u32)) != 0 {
        return Err("forbidden_shader_resource_bind_flag_for_video_processor_input_view");
    }
    if desc.BindFlags != MF_D3D11_VP_BGRA_BIND_FLAGS {
        return Err("bgra_video_processor_bind_flags_must_be_zero");
    }
    Ok(())
}

/// `#536` 暗坑 2 守护：`IMFSinkWriter::Finalize()` 生命周期契约抽象。
///
/// `IMFSinkWriter::Finalize()` 内部会完成 MP4 封尾并关闭底层 `IMFByteStream`；
/// 任何在 `Finalize()` 后再调用 `IMFByteStream::Flush()` 的实现都会触发 `MF_E_SHUTDOWN` / `E_HANDLE`。
pub trait MfFinalizeContractOps {
    fn sink_writer_finalize(&mut self) -> Result<(), i32>;
    fn release_sink_writer(&mut self);
    fn byte_stream_flush(&mut self) -> Result<(), i32>;
    fn byte_stream_close(&mut self) -> Result<(), i32>;
    fn release_byte_stream(&mut self);
}

/// 执行 `#536` 规范化 `Finalize` 退场流程：
/// - `sink_writer_finalize()` 成功时：只释放 `SinkWriter` 与 `ByteStream`，**严禁调用 `byte_stream_flush()`**；
/// - `sink_writer_finalize()` 失败时：释放 `SinkWriter`，调用 `byte_stream_close()` 清理句柄，返回 `(false, false)`。
pub fn execute_finalize_contract_no_flush_after_finalize<T: MfFinalizeContractOps>(
    ops: &mut T,
) -> (bool, bool) {
    let fin_ok = ops.sink_writer_finalize().is_ok();
    ops.release_sink_writer();
    let mut close_ok = true;
    if !fin_ok {
        let _ = ops.byte_stream_close();
        close_ok = false;
    }
    ops.release_byte_stream();
    (fin_ok && close_ok, close_ok)
}

/// `#536` 暗坑 3 守护：判定 MFT 友好名称是否属于微软软件视频编码器（杜绝静默软编伪装硬编）。
pub fn is_microsoft_software_video_mft_name(friendly_name: &str) -> bool {
    if friendly_name.is_empty() {
        return false;
    }
    let low = friendly_name.to_ascii_lowercase();
    low.contains("microsoft h264 video encoder")
        || low.contains("microsoft h.264 video encoder")
        || low.contains("microsoft h265 video encoder")
        || low.contains("microsoft hevc video encoder")
        || low.contains("software")
}

/// 后置 `IMFSinkWriterEx::GetTransformForStream` 审计输入快照。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MfTransformAuditInput {
    pub friendly_name: String,
    pub hardware_url: String,
    pub d3d11_aware: bool,
    pub async_mft: bool,
}

/// 后置 `IMFSinkWriterEx` 真实硬件编码 MFT 核验纯策略（杜绝微软软件 MFT 伪报硬编）。
pub fn verify_sink_writer_transform_is_real_hardware(
    audit: &MfTransformAuditInput,
) -> Result<(), String> {
    if is_microsoft_software_video_mft_name(&audit.friendly_name) {
        return Err(format!(
            "mf_silent_software_fallback_rejected:{}",
            audit.friendly_name
        ));
    }
    if !audit.hardware_url.is_empty() || audit.d3d11_aware || audit.async_mft {
        Ok(())
    } else {
        Err("mf_encoder_not_verified_as_hardware".to_string())
    }
}

/// BT.709 Studio Range (Y: 16..235, UV: 16..240) BGRA32/BGR24 -> NV12 快速 CPU 回退转换。
///
/// 当显卡驱动不支持 `ID3D11VideoProcessor` 时用于色彩空间转换（视频编码仍严格由硬件 MFT 执行）。
#[allow(clippy::too_many_arguments)]
pub fn convert_bgr_to_nv12_bt709(
    src: &[u8],
    width: u32,
    height: u32,
    src_stride: usize,
    bpp: usize,
    dst_y: &mut [u8],
    y_stride: usize,
    dst_uv: &mut [u8],
    uv_stride: usize,
) -> bool {
    let w = width as usize;
    let h = height as usize;
    if w < 2 || h < 2 || (w & 1) != 0 || (h & 1) != 0 || (bpp != 3 && bpp != 4) {
        return false;
    }
    if src_stride < w * bpp || y_stride < w || uv_stride < w {
        return false;
    }
    if src.len() < src_stride * (h - 1) + w * bpp
        || dst_y.len() < y_stride * (h - 1) + w
        || dst_uv.len() < uv_stride * (h / 2 - 1) + w
    {
        return false;
    }

    for y in (0..h).step_by(2) {
        let s_row0 = &src[y * src_stride..];
        let s_row1 = &src[(y + 1) * src_stride..];
        let (row0_all, row1_all) = dst_y[y * y_stride..].split_at_mut(y_stride);
        let d_y0 = &mut row0_all[..w];
        let d_y1 = &mut row1_all[..w];
        let d_uv = &mut dst_uv[(y / 2) * uv_stride..(y / 2) * uv_stride + w];

        for x in (0..w).step_by(2) {
            let o0 = x * bpp;
            let o1 = (x + 1) * bpp;
            let (b00, g00, r00) = (
                s_row0[o0] as i32,
                s_row0[o0 + 1] as i32,
                s_row0[o0 + 2] as i32,
            );
            let (b01, g01, r01) = (
                s_row0[o1] as i32,
                s_row0[o1 + 1] as i32,
                s_row0[o1 + 2] as i32,
            );
            let (b10, g10, r10) = (
                s_row1[o0] as i32,
                s_row1[o0 + 1] as i32,
                s_row1[o0 + 2] as i32,
            );
            let (b11, g11, r11) = (
                s_row1[o1] as i32,
                s_row1[o1 + 1] as i32,
                s_row1[o1 + 2] as i32,
            );

            d_y0[x] = ((((47 * r00 + 157 * g00 + 16 * b00 + 128) >> 8) + 16).clamp(16, 235)) as u8;
            d_y0[x + 1] =
                ((((47 * r01 + 157 * g01 + 16 * b01 + 128) >> 8) + 16).clamp(16, 235)) as u8;
            d_y1[x] = ((((47 * r10 + 157 * g10 + 16 * b10 + 128) >> 8) + 16).clamp(16, 235)) as u8;
            d_y1[x + 1] =
                ((((47 * r11 + 157 * g11 + 16 * b11 + 128) >> 8) + 16).clamp(16, 235)) as u8;

            let r_avg = (r00 + r01 + r10 + r11 + 2) >> 2;
            let g_avg = (g00 + g01 + g10 + g11 + 2) >> 2;
            let b_avg = (b00 + b01 + b10 + b11 + 2) >> 2;

            let u = ((-26 * r_avg - 87 * g_avg + 112 * b_avg + 128) >> 8) + 128;
            let v = ((112 * r_avg - 102 * g_avg - 10 * b_avg + 128) >> 8) + 128;
            d_uv[x] = u.clamp(16, 240) as u8;
            d_uv[x + 1] = v.clamp(16, 240) as u8;
        }
    }
    true
}
