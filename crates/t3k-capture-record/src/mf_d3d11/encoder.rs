//! `MfD3d11Encoder` 完整 COM 编码管线、GPU `ID3D11VideoProcessor` 转换与 `IMFSinkWriterEx` 硬件审计实现。

use std::ffi::c_void;

use t3k_logging::{t3k_error, t3k_info, t3k_warn};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE, D3D11_VIDEO_PROCESSOR_COLOR_SPACE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT,
    D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_STREAM,
    D3D11_VIDEO_USAGE_OPTIMAL_SPEED, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
    ID3D11VideoContext, ID3D11VideoDevice, ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
    ID3D11VideoProcessorInputView, ID3D11VideoProcessorOutputView,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12, DXGI_RATIONAL, DXGI_SAMPLE_DESC,
};
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFAttributes, IMFByteStream, IMFDXGIDeviceManager, IMFMediaBuffer, IMFMediaType,
    IMFSample, IMFSinkWriter, IMFSinkWriterEx, IMFTransform, MF_ACCESSMODE_WRITE,
    MF_FILEFLAGS_NONE, MF_LOW_LATENCY, MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION,
    MF_MT_AAC_PAYLOAD_TYPE, MF_MT_ALL_SAMPLES_INDEPENDENT, MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
    MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_MT_TRANSFER_FUNCTION, MF_MT_VIDEO_NOMINAL_RANGE, MF_MT_VIDEO_PRIMARIES,
    MF_MT_YUV_MATRIX, MF_OPENMODE_DELETE_IF_EXIST, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
    MF_SA_D3D11_AWARE, MF_SINK_WRITER_D3D_MANAGER, MF_SINK_WRITER_DISABLE_THROTTLING,
    MF_TRANSCODE_CONTAINERTYPE, MF_TRANSFORM_ASYNC, MFAudioFormat_AAC, MFAudioFormat_PCM,
    MFMediaType_Audio, MFMediaType_Video, MFNominalRange_16_235, MFSampleExtension_CleanPoint,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_HARDWARE_URL_Attribute, MFT_FRIENDLY_NAME_Attribute,
    MFTranscodeContainerType_MPEG4, MFVideoFormat_NV12, MFVideoInterlace_Progressive,
    MFVideoPrimaries_BT709, MFVideoTransFunc_709, MFVideoTransferMatrix_BT709,
};
use windows::core::{BOOL, GUID, Interface, PCWSTR};

use crate::constants::{
    MF_AAC_BITRATE_BYTES_PER_SEC, MF_DEFAULT_AUDIO_FRAME_SAMPLES, MF_HNS_PER_SECOND,
    MF_MAX_BITRATE_BPS, MF_MAX_FPS, MF_MAX_VIDEO_DIM, MF_MIN_BITRATE_BPS, MF_MIN_FPS,
    MF_MIN_VIDEO_DIM, MF_NV12_RING_POOL_SIZE,
};

use super::dynamic_api::{
    MfAndD3dDynamicApi, ScopedComAndMfSession, pick_primary_hardware_adapter,
    probe_mf_d3d11_hardware_encoders, read_mf_allocated_string,
    try_create_d3d11_device_for_adapter,
};
use super::{
    MfD3d11EncoderConfig, MfD3d11InitInfo, MfFinalizeContractOps, MfPixelFormat,
    MfTransformAuditInput, MfVideoCodec, build_video_processor_bgra_texture_desc,
    convert_bgr_to_nv12_bt709, execute_finalize_contract_no_flush_after_finalize,
    validate_video_processor_bgra_desc, verify_sink_writer_transform_is_real_hardware,
};

const AVENC_H264_PROFILE_MAIN: u32 = 77;
const AVENC_H264_PROFILE_HIGH: u32 = 100;

#[inline]
fn pack_u32_pair(high: u32, low: u32) -> u64 {
    ((high as u64) << 32) | (low as u64)
}

#[inline]
fn wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct GpuVideoProcessorPipeline {
    video_context: ID3D11VideoContext,
    video_processor: ID3D11VideoProcessor,
    bgra_upload_tex: ID3D11Texture2D,
    bgra_input_view: ID3D11VideoProcessorInputView,
    nv12_render_tex: ID3D11Texture2D,
    nv12_output_view: ID3D11VideoProcessorOutputView,
    nv12_pool: Vec<ID3D11Texture2D>,
    next_pool_idx: usize,
}

struct MfEncoderState {
    cfg: MfD3d11EncoderConfig,
    _session: ScopedComAndMfSession,
    _device: ID3D11Device,
    context: ID3D11DeviceContext,
    _dxgi_manager: IMFDXGIDeviceManager,
    gpu_vp: Option<GpuVideoProcessorPipeline>,
    byte_stream: Option<IMFByteStream>,
    sink_writer: Option<IMFSinkWriter>,
    video_stream_index: u32,
    audio_stream_index: u32,
    audio_enabled: bool,
    hardware_verified: bool,
    last_video_pts: i64,
    last_audio_pts: i64,
    bgra_scratch: Vec<u8>,
    pcm_scratch: Vec<i16>,
}

struct RealComFinalizeAdapter<'a> {
    sink_writer: &'a mut Option<IMFSinkWriter>,
    byte_stream: &'a mut Option<IMFByteStream>,
}

impl MfFinalizeContractOps for RealComFinalizeAdapter<'_> {
    fn sink_writer_finalize(&mut self) -> Result<(), i32> {
        let Some(sw) = self.sink_writer.as_ref() else {
            return Err(-1);
        };
        // SAFETY: 有效 IMFSinkWriter 执行 MP4 moov 封尾。
        unsafe { sw.Finalize() }.map_err(|e| e.code().0)
    }

    fn release_sink_writer(&mut self) {
        self.sink_writer.take();
    }

    fn byte_stream_flush(&mut self) -> Result<(), i32> {
        let Some(bs) = self.byte_stream.as_ref() else {
            return Ok(());
        };
        // SAFETY: 仅非 Finalize 路径允许调用；Finalize 契约绝不调用本方法。
        unsafe { bs.Flush() }.map_err(|e| e.code().0)
    }

    fn byte_stream_close(&mut self) -> Result<(), i32> {
        let Some(bs) = self.byte_stream.as_ref() else {
            return Ok(());
        };
        // SAFETY: 仅在 Finalize 失败兜底清理时关闭字节流。
        unsafe { bs.Close() }.map_err(|e| e.code().0)
    }

    fn release_byte_stream(&mut self) {
        self.byte_stream.take();
    }
}

/// 纯 Windows 原生 D3D11 + Media Foundation 硬件视频编码器。
pub struct MfD3d11Encoder {
    state: Option<MfEncoderState>,
}

impl Default for MfD3d11Encoder {
    fn default() -> Self {
        Self::new()
    }
}

impl MfD3d11Encoder {
    pub const fn new() -> Self {
        Self { state: None }
    }

    /// 编码参数合法性边界校验（纯函数，便于单测全覆盖）。
    pub fn validate_config(cfg: &MfD3d11EncoderConfig) -> Result<(), &'static str> {
        if cfg.width < MF_MIN_VIDEO_DIM
            || cfg.height < MF_MIN_VIDEO_DIM
            || cfg.width > MF_MAX_VIDEO_DIM
            || cfg.height > MF_MAX_VIDEO_DIM
        {
            return Err("invalid_video_dimensions");
        }
        if (cfg.width & 1) != 0 || (cfg.height & 1) != 0 {
            return Err("odd_video_dimensions_unsupported");
        }
        if cfg.fps < MF_MIN_FPS || cfg.fps > MF_MAX_FPS {
            return Err("invalid_fps");
        }
        if cfg.bitrate_bps < MF_MIN_BITRATE_BPS {
            return Err("invalid_bitrate");
        }
        if cfg.output_path_utf8.trim().is_empty() {
            return Err("empty_output_path");
        }
        if cfg.enable_audio {
            if cfg.audio_sample_rate != 44_100 && cfg.audio_sample_rate != 48_000 {
                return Err("unsupported_audio_sample_rate");
            }
            if cfg.audio_channels != 1 && cfg.audio_channels != 2 {
                return Err("unsupported_audio_channels");
            }
        }
        Ok(())
    }

    /// 初始化 D3D11 设备、硬件 MFT 与 MP4 SinkWriter；任何无法核实真实硬件 MFT 的场景一律返回错误。
    pub fn initialize(
        &mut self,
        cfg: MfD3d11EncoderConfig,
    ) -> Result<MfD3d11InitInfo, Box<MfD3d11InitInfo>> {
        self.abort_and_close();
        let mut info = MfD3d11InitInfo {
            encoder_id: cfg.codec.encoder_id().to_string(),
            audio_frame_samples: MF_DEFAULT_AUDIO_FRAME_SAMPLES,
            ..MfD3d11InitInfo::default()
        };

        if let Err(err) = Self::validate_config(&cfg) {
            info.error = err.to_string();
            return Err(Box::new(info));
        }

        // 第 1 重防线：前置 MFT_ENUM_FLAG_HARDWARE 硬件枚举
        let probe = probe_mf_d3d11_hardware_encoders();
        let has_hw = match cfg.codec {
            MfVideoCodec::H264 => probe.h264_hardware_mft_available,
            MfVideoCodec::Hevc => probe.hevc_hardware_mft_available,
        };
        if !probe.mf_runtime_available || !probe.d3d11_available || !has_hw {
            info.error = if !probe.detail_error.is_empty() {
                probe.detail_error
            } else {
                "no_hardware_video_mft".to_string()
            };
            return Err(Box::new(info));
        }

        let api = MfAndD3dDynamicApi::get();
        let session = match ScopedComAndMfSession::start() {
            Ok(s) => s,
            Err(e) => {
                info.error = e;
                return Err(Box::new(info));
            }
        };

        let (adapter, _vid, _did, adapter_name) = match pick_primary_hardware_adapter(api) {
            Ok(v) => v,
            Err(e) => {
                info.error = e;
                return Err(Box::new(info));
            }
        };
        let (device, context, _fl) = match try_create_d3d11_device_for_adapter(api, &adapter) {
            Ok(v) => v,
            Err(e) => {
                info.error = e;
                return Err(Box::new(info));
            }
        };

        let create_mgr = api.mf_create_dxgi_device_manager.unwrap();
        let mut reset_token: u32 = 0;
        let mut raw_mgr: *mut c_void = std::ptr::null_mut();
        // SAFETY: 动态创建 IMFDXGIDeviceManager 并绑定当前 D3D11 设备。
        let hr = unsafe { create_mgr(&mut reset_token, &mut raw_mgr) };
        if hr.is_err() || raw_mgr.is_null() {
            info.error = format!("mf_create_dxgi_manager_failed:0x{:08X}", hr.0 as u32);
            return Err(Box::new(info));
        }
        // SAFETY: 接管已 AddRef 的 IMFDXGIDeviceManager。
        let dxgi_manager: IMFDXGIDeviceManager = unsafe { IMFDXGIDeviceManager::from_raw(raw_mgr) };
        if let Err(e) = unsafe { dxgi_manager.ResetDevice(&device, reset_token) } {
            info.error = format!("mf_dxgi_manager_reset_failed:0x{:08X}", e.code().0 as u32);
            return Err(Box::new(info));
        }

        let gpu_vp = try_init_gpu_video_processor(&device, &context, cfg.width, cfg.height, cfg.fps);

        let profiles: &[bool] = match cfg.codec {
            MfVideoCodec::H264 => &[true, false],
            MfVideoCodec::Hevc => &[false],
        };

        let mut built = None;
        let mut last_err = String::new();
        for &use_high in profiles {
            match create_sink_writer_and_verify_hardware(
                api,
                &cfg,
                &dxgi_manager,
                cfg.enable_audio,
                use_high,
            ) {
                Ok(v) => {
                    built = Some(v);
                    break;
                }
                Err(e) => {
                    last_err = e;
                    if cfg.enable_audio
                        && !last_err.contains("silent_software_fallback")
                        && let Ok(v) = create_sink_writer_and_verify_hardware(
                            api,
                            &cfg,
                            &dxgi_manager,
                            false,
                            use_high,
                        )
                    {
                        built = Some(v);
                        break;
                    }
                }
            }
        }

        let Some((
            byte_stream,
            sink_writer,
            video_stream_index,
            audio_stream_index,
            audio_enabled,
            mut verified_mft_name,
        )) = built
        else {
            info.error = last_err;
            return Err(Box::new(info));
        };

        if verified_mft_name.is_empty() {
            let list = match cfg.codec {
                MfVideoCodec::H264 => &probe.h264_mft_names,
                MfVideoCodec::Hevc => &probe.hevc_mft_names,
            };
            if let Some(first) = list.first() {
                verified_mft_name = first.clone();
            }
        }

        info.ok = true;
        info.hardware_verified = true;
        info.video_processor_gpu_csc = gpu_vp.is_some();
        info.audio_enabled = audio_enabled;
        info.mft_friendly_name = verified_mft_name;
        info.adapter_name = adapter_name;
        info.audio_encoder_name = if audio_enabled {
            "mf_aac".to_string()
        } else {
            String::new()
        };

        t3k_info!(
            "MfD3d11Encoder: 真实 GPU 硬件编码器初始化成功 (id={}, mft={}, gpu={}, {}x{}@{}, gpu_csc={}, audio={})",
            info.encoder_id,
            info.mft_friendly_name,
            info.adapter_name,
            cfg.width,
            cfg.height,
            cfg.fps,
            info.video_processor_gpu_csc,
            audio_enabled
        );

        self.state = Some(MfEncoderState {
            cfg,
            _session: session,
            _device: device,
            context,
            _dxgi_manager: dxgi_manager,
            gpu_vp,
            byte_stream: Some(byte_stream),
            sink_writer: Some(sink_writer),
            video_stream_index,
            audio_stream_index,
            audio_enabled,
            hardware_verified: true,
            last_video_pts: -1,
            last_audio_pts: -1,
            bgra_scratch: Vec::new(),
            pcm_scratch: Vec::new(),
        });

        Ok(info)
    }

    /// 写入一帧 BGRA32 或 BGR24 视频帧（优先 GPU `ID3D11VideoProcessor` 零拷贝转 NV12）。
    #[allow(clippy::too_many_arguments)]
    pub fn write_video_frame(
        &mut self,
        data: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        format: MfPixelFormat,
        pts: i64,
        is_key_frame: bool,
    ) -> bool {
        let Some(st) = self.state.as_mut() else {
            return false;
        };
        let Some(sink_writer) = st.sink_writer.as_ref() else {
            return false;
        };
        let min_row = (width as usize).saturating_mul(format.bytes_per_pixel());
        if width != st.cfg.width
            || height != st.cfg.height
            || stride < min_row
            || data.len() < stride.saturating_mul((height - 1) as usize) + min_row
        {
            return false;
        }

        let api = MfAndD3dDynamicApi::get();
        let safe_pts = if st.last_video_pts >= 0 && pts <= st.last_video_pts {
            st.last_video_pts + 1
        } else {
            pts
        };
        st.last_video_pts = safe_pts;

        let sample_time_hns = (safe_pts * MF_HNS_PER_SECOND) / (st.cfg.fps as i64);
        let sample_dur_hns = (MF_HNS_PER_SECOND / (st.cfg.fps as i64)).max(1);

        let mut media_buf: Option<IMFMediaBuffer> = None;

        if let Some(vp) = st.gpu_vp.as_mut() {
            let (upload_ptr, upload_stride) = if format == MfPixelFormat::Bgra32 {
                (data.as_ptr(), stride as u32)
            } else {
                let dst_row = (width as usize) * 4;
                st.bgra_scratch.resize(dst_row * (height as usize), 0);
                for y in 0..(height as usize) {
                    let s = &data[y * stride..];
                    let d = &mut st.bgra_scratch[y * dst_row..y * dst_row + dst_row];
                    for x in 0..(width as usize) {
                        d[x * 4] = s[x * 3];
                        d[x * 4 + 1] = s[x * 3 + 1];
                        d[x * 4 + 2] = s[x * 3 + 2];
                        d[x * 4 + 3] = 255;
                    }
                }
                (st.bgra_scratch.as_ptr(), dst_row as u32)
            };

            // SAFETY: upload_ptr 指向有效 width*height 帧缓冲，上传到 BindFlags=0 的 BGRA 纹理。
            unsafe {
                st.context.UpdateSubresource(
                    &vp.bgra_upload_tex,
                    0,
                    None,
                    upload_ptr.cast(),
                    upload_stride,
                    0,
                );
            }

            let mut streams = [D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: BOOL(1),
                pInputSurface: std::mem::ManuallyDrop::new(Some(vp.bgra_input_view.clone())),
                ..Default::default()
            }];
            // SAFETY: 在 GPU 上将 BGRA32 直接 Blt 转换为 NV12。
            let blt_ok = unsafe {
                vp.video_context
                    .VideoProcessorBlt(&vp.video_processor, &vp.nv12_output_view, 0, &streams)
            }
            .is_ok();
            // SAFETY: pInputSurface 仅在此处析构一次，匹配上方的 ManuallyDrop::new。
            unsafe {
                std::mem::ManuallyDrop::drop(&mut streams[0].pInputSurface);
            }

            if blt_ok && !vp.nv12_pool.is_empty() {
                let pool_tex = &vp.nv12_pool[vp.next_pool_idx % vp.nv12_pool.len()];
                vp.next_pool_idx = vp.next_pool_idx.wrapping_add(1);
                // SAFETY: 复制到环形池纹理，避免覆盖异步硬件 MFT 正在编码的表面。
                unsafe { st.context.CopyResource(pool_tex, &vp.nv12_render_tex) };

                if let Some(create_surf_buf) = api.mf_create_dxgi_surface_buffer {
                    let mut raw_buf: *mut c_void = std::ptr::null_mut();
                    let hr = unsafe {
                        create_surf_buf(
                            &ID3D11Texture2D::IID,
                            pool_tex.as_raw(),
                            0,
                            BOOL(0),
                            &mut raw_buf,
                        )
                    };
                    if hr.is_ok() && !raw_buf.is_null() {
                        let mb: IMFMediaBuffer = unsafe { IMFMediaBuffer::from_raw(raw_buf) };
                        if let Ok(b2d) = mb.cast::<IMF2DBuffer>()
                            && let Ok(len) = unsafe { b2d.GetContiguousLength() }
                            && len > 0
                        {
                            let _ = unsafe { mb.SetCurrentLength(len) };
                        }
                        media_buf = Some(mb);
                    }
                }
            }
        }

        // GPU 路径不可用时回退至 BT.709 CPU 转换（编码器本身依然是真实硬件 MFT）
        if media_buf.is_none() {
            let y_bytes = (width as usize) * (height as usize);
            let uv_bytes = (width as usize) * ((height as usize) / 2);
            let total_bytes = (y_bytes + uv_bytes) as u32;
            let Some(create_mem_buf) = api.mf_create_memory_buffer else {
                return false;
            };
            let mut raw_buf: *mut c_void = std::ptr::null_mut();
            let hr = unsafe { create_mem_buf(total_bytes, &mut raw_buf) };
            if hr.is_err() || raw_buf.is_null() {
                return false;
            }
            let mb: IMFMediaBuffer = unsafe { IMFMediaBuffer::from_raw(raw_buf) };
            let mut dst_ptr: *mut u8 = std::ptr::null_mut();
            let mut max_len: u32 = 0;
            if unsafe { mb.Lock(&mut dst_ptr, Some(&mut max_len), None) }.is_err()
                || dst_ptr.is_null()
                || max_len < total_bytes
            {
                if !dst_ptr.is_null() {
                    let _ = unsafe { mb.Unlock() };
                }
                return false;
            }
            // SAFETY: Lock 返回的有效可写缓冲区大小 >= total_bytes。
            let full_slice =
                unsafe { std::slice::from_raw_parts_mut(dst_ptr, total_bytes as usize) };
            let (dst_y, dst_uv) = full_slice.split_at_mut(y_bytes);
            let ok = convert_bgr_to_nv12_bt709(
                data,
                width,
                height,
                stride,
                format.bytes_per_pixel(),
                dst_y,
                width as usize,
                dst_uv,
                width as usize,
            );
            let _ = unsafe { mb.Unlock() };
            if !ok {
                return false;
            }
            let _ = unsafe { mb.SetCurrentLength(total_bytes) };
            media_buf = Some(mb);
        }

        let Some(mb) = media_buf else {
            return false;
        };
        let Some(create_sample) = api.mf_create_sample else {
            return false;
        };
        let mut raw_sample: *mut c_void = std::ptr::null_mut();
        if unsafe { create_sample(&mut raw_sample) }.is_err() || raw_sample.is_null() {
            return false;
        }
        let sample: IMFSample = unsafe { IMFSample::from_raw(raw_sample) };
        if unsafe { sample.AddBuffer(&mb) }.is_err() {
            return false;
        }
        unsafe {
            let _ = sample.SetSampleTime(sample_time_hns);
            let _ = sample.SetSampleDuration(sample_dur_hns);
            if is_key_frame {
                let _ = sample.SetUINT32(&MFSampleExtension_CleanPoint, 1);
            }
            if let Err(e) = sink_writer.WriteSample(st.video_stream_index, &sample) {
                t3k_error!(
                    "MfD3d11Encoder: WriteSample(video) 失败: 0x{:08X}",
                    e.code().0 as u32
                );
                return false;
            }
        }
        true
    }

    /// 写入一块交错 f32 PCM 立体声音频帧并编码为 AAC。
    pub fn write_audio_samples(
        &mut self,
        interleaved_float_pcm: &[f32],
        nb_samples: u32,
        channels: u32,
        pts: i64,
    ) -> bool {
        let Some(st) = self.state.as_mut() else {
            return false;
        };
        if !st.audio_enabled || nb_samples == 0 || channels != st.cfg.audio_channels {
            return false;
        }
        let Some(sink_writer) = st.sink_writer.as_ref() else {
            return false;
        };
        let total_samples = (nb_samples as usize).saturating_mul(channels as usize);
        if interleaved_float_pcm.len() < total_samples {
            return false;
        }

        let safe_pts = if st.last_audio_pts >= 0 && pts < st.last_audio_pts {
            st.last_audio_pts
        } else {
            pts
        };
        st.last_audio_pts = safe_pts + (nb_samples as i64);

        st.pcm_scratch.resize(total_samples, 0);
        for (dst, &src) in st
            .pcm_scratch
            .iter_mut()
            .zip(interleaved_float_pcm.iter().take(total_samples))
        {
            let clamped = if src.is_finite() {
                src.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            *dst = (clamped * 32767.0).round() as i16;
        }

        let byte_count = (total_samples * std::mem::size_of::<i16>()) as u32;
        let api = MfAndD3dDynamicApi::get();
        let (Some(create_mem_buf), Some(create_sample)) =
            (api.mf_create_memory_buffer, api.mf_create_sample)
        else {
            return false;
        };

        let mut raw_buf: *mut c_void = std::ptr::null_mut();
        if unsafe { create_mem_buf(byte_count, &mut raw_buf) }.is_err() || raw_buf.is_null() {
            return false;
        }
        let mb: IMFMediaBuffer = unsafe { IMFMediaBuffer::from_raw(raw_buf) };
        let mut dst_ptr: *mut u8 = std::ptr::null_mut();
        let mut max_len: u32 = 0;
        if unsafe { mb.Lock(&mut dst_ptr, Some(&mut max_len), None) }.is_err()
            || dst_ptr.is_null()
            || max_len < byte_count
        {
            if !dst_ptr.is_null() {
                let _ = unsafe { mb.Unlock() };
            }
            return false;
        }
        // SAFETY: 复制 i16 PCM 字节到已锁定的 IMFMediaBuffer。
        unsafe {
            std::ptr::copy_nonoverlapping(
                st.pcm_scratch.as_ptr().cast::<u8>(),
                dst_ptr,
                byte_count as usize,
            );
            let _ = mb.Unlock();
            let _ = mb.SetCurrentLength(byte_count);
        }

        let mut raw_sample: *mut c_void = std::ptr::null_mut();
        if unsafe { create_sample(&mut raw_sample) }.is_err() || raw_sample.is_null() {
            return false;
        }
        let sample: IMFSample = unsafe { IMFSample::from_raw(raw_sample) };
        let sample_time_hns = (safe_pts * MF_HNS_PER_SECOND) / (st.cfg.audio_sample_rate as i64);
        let sample_dur_hns =
            ((nb_samples as i64) * MF_HNS_PER_SECOND) / (st.cfg.audio_sample_rate as i64);

        unsafe {
            if sample.AddBuffer(&mb).is_err() {
                return false;
            }
            let _ = sample.SetSampleTime(sample_time_hns);
            let _ = sample.SetSampleDuration(sample_dur_hns);
            if let Err(e) = sink_writer.WriteSample(st.audio_stream_index, &sample) {
                t3k_warn!(
                    "MfD3d11Encoder: WriteSample(audio) 失败: 0x{:08X}",
                    e.code().0 as u32
                );
                return false;
            }
        }
        true
    }

    /// 冲刷编码缓冲并写入 MP4 封装尾。
    ///
    /// 严格执行 `#536` 契约：`IMFSinkWriter::Finalize()` 内部已关闭流，**绝不在 `Finalize()` 后再调 `IMFByteStream::Flush()`**。
    pub fn finalize(&mut self) -> (bool, bool) {
        let Some(mut st) = self.state.take() else {
            return (false, true);
        };
        let mut adapter = RealComFinalizeAdapter {
            sink_writer: &mut st.sink_writer,
            byte_stream: &mut st.byte_stream,
        };
        execute_finalize_contract_no_flush_after_finalize(&mut adapter)
    }

    /// 异常中止并立即释放全部 D3D11 / Media Foundation / 文件流句柄资源。
    pub fn abort_and_close(&mut self) {
        if let Some(mut st) = self.state.take() {
            st.sink_writer.take();
            if let Some(bs) = st.byte_stream.take() {
                unsafe {
                    let _ = bs.Close();
                }
            }
        }
    }

    pub fn is_active(&self) -> bool {
        self.state.is_some()
    }

    pub fn is_audio_enabled(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.audio_enabled)
    }

    pub fn is_hardware_verified(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.hardware_verified)
    }
}

impl Drop for MfD3d11Encoder {
    fn drop(&mut self) {
        self.abort_and_close();
    }
}

fn try_init_gpu_video_processor(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    width: u32,
    height: u32,
    fps: u32,
) -> Option<GpuVideoProcessorPipeline> {
    let video_device: ID3D11VideoDevice = device.cast().ok()?;
    let video_context: ID3D11VideoContext = context.cast().ok()?;

    let content_desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: DXGI_RATIONAL {
            Numerator: fps,
            Denominator: 1,
        },
        InputWidth: width,
        InputHeight: height,
        OutputFrameRate: DXGI_RATIONAL {
            Numerator: fps,
            Denominator: 1,
        },
        OutputWidth: width,
        OutputHeight: height,
        Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
    };

    let vp_enum: ID3D11VideoProcessorEnumerator =
        unsafe { video_device.CreateVideoProcessorEnumerator(&content_desc) }.ok()?;
    let in_support =
        unsafe { vp_enum.CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM) }.ok()?;
    let out_support = unsafe { vp_enum.CheckVideoProcessorFormat(DXGI_FORMAT_NV12) }.ok()?;
    if (in_support & (D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0 as u32)) == 0
        || (out_support & (D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 as u32)) == 0
    {
        return None;
    }

    let video_processor = unsafe { video_device.CreateVideoProcessor(&vp_enum, 0) }.ok()?;

    // `#536` 核心守护：源 BGRA 纹理 BindFlags 必须为 0（严禁 D3D11_BIND_SHADER_RESOURCE）
    let bgra_desc = build_video_processor_bgra_texture_desc(width, height);
    validate_video_processor_bgra_desc(&bgra_desc).ok()?;

    let mut bgra_upload_tex: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&bgra_desc, None, Some(&mut bgra_upload_tex)) }.ok()?;
    let bgra_upload_tex = bgra_upload_tex?;

    let iv_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
        FourCC: 0,
        ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_VPIV {
                MipSlice: 0,
                ArraySlice: 0,
            },
        },
    };
    let mut bgra_input_view: Option<ID3D11VideoProcessorInputView> = None;
    unsafe {
        video_device.CreateVideoProcessorInputView(
            &bgra_upload_tex,
            &vp_enum,
            &iv_desc,
            Some(&mut bgra_input_view),
        )
    }
    .ok()?;
    let bgra_input_view = bgra_input_view?;

    let nv12_desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_NV12,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut nv12_render_tex: Option<ID3D11Texture2D> = None;
    unsafe { device.CreateTexture2D(&nv12_desc, None, Some(&mut nv12_render_tex)) }.ok()?;
    let nv12_render_tex = nv12_render_tex?;

    let ov_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
        ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
        },
    };
    let mut nv12_output_view: Option<ID3D11VideoProcessorOutputView> = None;
    unsafe {
        video_device.CreateVideoProcessorOutputView(
            &nv12_render_tex,
            &vp_enum,
            &ov_desc,
            Some(&mut nv12_output_view),
        )
    }
    .ok()?;
    let nv12_output_view = nv12_output_view?;

    let mut pool_desc = nv12_desc;
    pool_desc.BindFlags = 0;
    let mut nv12_pool = Vec::with_capacity(MF_NV12_RING_POOL_SIZE);
    for _ in 0..MF_NV12_RING_POOL_SIZE {
        let mut tex: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(&pool_desc, None, Some(&mut tex)) }.ok()?;
        nv12_pool.push(tex?);
    }

    let in_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
        _bitfield: (1u32 << 2) | (2u32 << 5),
    };
    let out_cs = D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
        _bitfield: (1u32 << 2) | (1u32 << 5),
    };
    unsafe {
        video_context.VideoProcessorSetStreamColorSpace(&video_processor, 0, &in_cs);
        video_context.VideoProcessorSetOutputColorSpace(&video_processor, &out_cs);
        video_context.VideoProcessorSetStreamAutoProcessingMode(&video_processor, 0, false);
    }

    Some(GpuVideoProcessorPipeline {
        video_context,
        video_processor,
        bgra_upload_tex,
        bgra_input_view,
        nv12_render_tex,
        nv12_output_view,
        nv12_pool,
        next_pool_idx: 0,
    })
}

fn create_sink_writer_and_verify_hardware(
    api: &MfAndD3dDynamicApi,
    cfg: &MfD3d11EncoderConfig,
    dxgi_manager: &IMFDXGIDeviceManager,
    try_audio: bool,
    use_high_profile: bool,
) -> Result<(IMFByteStream, IMFSinkWriter, u32, u32, bool, String), String> {
    let create_file = api.mf_create_file.ok_or("mf_create_file_missing")?;
    let create_attrs = api.mf_create_attributes.ok_or("mf_create_attrs_missing")?;
    let create_writer = api
        .mf_create_sink_writer_from_url
        .ok_or("mf_create_writer_missing")?;
    let create_type = api.mf_create_media_type.ok_or("mf_create_type_missing")?;

    let w_path = wide_null(&cfg.output_path_utf8);
    let mut raw_bs: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        create_file(
            MF_ACCESSMODE_WRITE,
            MF_OPENMODE_DELETE_IF_EXIST,
            MF_FILEFLAGS_NONE,
            PCWSTR(w_path.as_ptr()),
            &mut raw_bs,
        )
    };
    if hr.is_err() || raw_bs.is_null() {
        return Err(format!("mf_create_file_failed:0x{:08X}", hr.0 as u32));
    }
    let byte_stream: IMFByteStream = unsafe { IMFByteStream::from_raw(raw_bs) };

    let mut raw_attrs: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { create_attrs(&mut raw_attrs, 8) };
    if hr.is_err() || raw_attrs.is_null() {
        return Err(format!("mf_create_attributes_failed:0x{:08X}", hr.0 as u32));
    }
    let attrs: IMFAttributes = unsafe { IMFAttributes::from_raw(raw_attrs) };
    unsafe {
        let _ = attrs.SetUINT32(&MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS, 1);
        let _ = attrs.SetUINT32(&MF_SINK_WRITER_DISABLE_THROTTLING, 1);
        let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
        let _ = attrs.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4);
        let _ = attrs.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, dxgi_manager);
    }

    let hint_url = wide_null("output.mp4");
    let mut raw_writer: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        create_writer(
            PCWSTR(hint_url.as_ptr()),
            byte_stream.as_raw(),
            attrs.as_raw(),
            &mut raw_writer,
        )
    };
    if hr.is_err() || raw_writer.is_null() {
        return Err(format!("mf_create_sink_writer_failed:0x{:08X}", hr.0 as u32));
    }
    let sink_writer: IMFSinkWriter = unsafe { IMFSinkWriter::from_raw(raw_writer) };

    // 1. 输出视频流 (H.264 / HEVC)
    let mut raw_out_video: *mut c_void = std::ptr::null_mut();
    if unsafe { create_type(&mut raw_out_video) }.is_err() || raw_out_video.is_null() {
        return Err("mf_create_video_out_type_failed".to_string());
    }
    let out_video: IMFMediaType = unsafe { IMFMediaType::from_raw(raw_out_video) };
    let clamped_bitrate = cfg.bitrate_bps.clamp(MF_MIN_BITRATE_BPS, MF_MAX_BITRATE_BPS) as u32;
    let subtype = cfg.codec.subtype_guid();
    unsafe {
        let _ = out_video.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
        let _ = out_video.SetGUID(&MF_MT_SUBTYPE, &subtype);
        let _ = out_video.SetUINT32(&MF_MT_AVG_BITRATE, clamped_bitrate);
        let _ = out_video.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32);
        let _ = out_video.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(cfg.width, cfg.height));
        let _ = out_video.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(cfg.fps, 1));
        let _ = out_video.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1));
        let _ = out_video.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
        let _ = out_video.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
        let _ = out_video.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
        let _ = out_video.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
        if cfg.codec == MfVideoCodec::H264 {
            let profile = if use_high_profile {
                AVENC_H264_PROFILE_HIGH
            } else {
                AVENC_H264_PROFILE_MAIN
            };
            let _ = out_video.SetUINT32(&MF_MT_MPEG2_PROFILE, profile);
        }
    }

    let video_stream_index = unsafe { sink_writer.AddStream(&out_video) }
        .map_err(|e| format!("mf_add_video_stream_failed:0x{:08X}", e.code().0 as u32))?;

    // 2. 输入视频流 (NV12)
    let mut raw_in_video: *mut c_void = std::ptr::null_mut();
    if unsafe { create_type(&mut raw_in_video) }.is_err() || raw_in_video.is_null() {
        return Err("mf_create_video_in_type_failed".to_string());
    }
    let in_video: IMFMediaType = unsafe { IMFMediaType::from_raw(raw_in_video) };
    unsafe {
        let _ = in_video.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video);
        let _ = in_video.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12);
        let _ = in_video.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32);
        let _ = in_video.SetUINT64(&MF_MT_FRAME_SIZE, pack_u32_pair(cfg.width, cfg.height));
        let _ = in_video.SetUINT64(&MF_MT_FRAME_RATE, pack_u32_pair(cfg.fps, 1));
        let _ = in_video.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack_u32_pair(1, 1));
        let _ = in_video.SetUINT32(&MF_MT_DEFAULT_STRIDE, cfg.width);
        let _ = in_video.SetUINT32(&MF_MT_YUV_MATRIX, MFVideoTransferMatrix_BT709.0 as u32);
        let _ = in_video.SetUINT32(&MF_MT_VIDEO_PRIMARIES, MFVideoPrimaries_BT709.0 as u32);
        let _ = in_video.SetUINT32(&MF_MT_TRANSFER_FUNCTION, MFVideoTransFunc_709.0 as u32);
        let _ = in_video.SetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE, MFNominalRange_16_235.0 as u32);
    }

    unsafe { sink_writer.SetInputMediaType(video_stream_index, &in_video, None) }
        .map_err(|e| format!("mf_set_video_input_type_failed:0x{:08X}", e.code().0 as u32))?;

    // 3. 可选 AAC 48kHz 立体声音轨
    let mut audio_stream_index = 0u32;
    let mut audio_enabled = false;
    if try_audio {
        let mut raw_out_audio: *mut c_void = std::ptr::null_mut();
        let mut raw_in_audio: *mut c_void = std::ptr::null_mut();
        if unsafe { create_type(&mut raw_out_audio) }.is_ok()
            && !raw_out_audio.is_null()
            && unsafe { create_type(&mut raw_in_audio) }.is_ok()
            && !raw_in_audio.is_null()
        {
            let out_audio: IMFMediaType = unsafe { IMFMediaType::from_raw(raw_out_audio) };
            let in_audio: IMFMediaType = unsafe { IMFMediaType::from_raw(raw_in_audio) };
            let block_align = cfg.audio_channels * 2;
            unsafe {
                let _ = out_audio.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio);
                let _ = out_audio.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC);
                let _ = out_audio.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
                let _ = out_audio.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, cfg.audio_sample_rate);
                let _ = out_audio.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, cfg.audio_channels);
                let _ = out_audio.SetUINT32(
                    &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                    MF_AAC_BITRATE_BYTES_PER_SEC,
                );
                let _ = out_audio.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0);
                let _ = out_audio.SetUINT32(&MF_MT_AAC_AUDIO_PROFILE_LEVEL_INDICATION, 0x29);

                let _ = in_audio.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio);
                let _ = in_audio.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM);
                let _ = in_audio.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16);
                let _ = in_audio.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, cfg.audio_sample_rate);
                let _ = in_audio.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, cfg.audio_channels);
                let _ = in_audio.SetUINT32(&MF_MT_ALL_SAMPLES_INDEPENDENT, 1);
                let _ = in_audio.SetUINT32(
                    &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
                    cfg.audio_sample_rate * block_align,
                );
            }
            if let Ok(idx) = unsafe { sink_writer.AddStream(&out_audio) } {
                unsafe { sink_writer.SetInputMediaType(idx, &in_audio, None) }
                    .map_err(|_| "mf_set_audio_input_type_failed".to_string())?;
                audio_stream_index = idx;
                audio_enabled = true;
            }
        }
    }

    // 4. 启动写入并执行第 2 重防线：IMFSinkWriterEx::GetTransformForStream 真实硬件 MFT 审计
    unsafe { sink_writer.BeginWriting() }
        .map_err(|e| format!("mf_begin_writing_failed:0x{:08X}", e.code().0 as u32))?;

    let sink_writer_ex: IMFSinkWriterEx = sink_writer
        .cast()
        .map_err(|_| "mf_sink_writer_ex_unavailable".to_string())?;

    let mut found_encoder = false;
    let mut mft_name = String::new();
    for transform_idx in 0..16u32 {
        let mut category = GUID::zeroed();
        let mut transform: Option<IMFTransform> = None;
        let res = unsafe {
            sink_writer_ex.GetTransformForStream(
                video_stream_index,
                transform_idx,
                Some(&mut category),
                &mut transform,
            )
        };
        if res.is_err() {
            break;
        }
        let Some(mft) = transform else {
            break;
        };
        if category != MFT_CATEGORY_VIDEO_ENCODER {
            continue;
        }
        found_encoder = true;
        let mft_attrs = unsafe { mft.GetAttributes() }
            .map_err(|_| "mf_encoder_attributes_unavailable".to_string())?;
        let friendly = read_mf_allocated_string(&mft_attrs, &MFT_FRIENDLY_NAME_Attribute);
        let hw_url = read_mf_allocated_string(&mft_attrs, &MFT_ENUM_HARDWARE_URL_Attribute);
        let d3d11_aware = unsafe { mft_attrs.GetUINT32(&MF_SA_D3D11_AWARE) }.unwrap_or(0) != 0;
        let async_mft = unsafe { mft_attrs.GetUINT32(&MF_TRANSFORM_ASYNC) }.unwrap_or(0) != 0;
        let audit = MfTransformAuditInput {
            friendly_name: friendly.clone(),
            hardware_url: hw_url,
            d3d11_aware,
            async_mft,
        };
        verify_sink_writer_transform_is_real_hardware(&audit)?;
        mft_name = friendly;
        break;
    }

    if !found_encoder {
        return Err("mf_encoder_transform_not_found".to_string());
    }

    Ok((
        byte_stream,
        sink_writer,
        video_stream_index,
        audio_stream_index,
        audio_enabled,
        mft_name,
    ))
}
