//! `--worker=record-encode` 隔离录屏编码处理器（`T3RE v1` + SHM 像素槽 + 尾部 `48B RecProbeStatusSlot`）。
//!
//! 职责：
//! 1. 通过隔离命名管道接收 `Init` / `VideoFrame` / `AudioChunk` / `Finalize` / `Abort` 指令；
//! 2. 通过 `SharedFrameRegion` 零拷贝读取 SHM 像素槽（含静止重复帧复用）并在尾部 48B 槽位实时广播当前探测编码器；
//! 3. 按 `#536` 双轨策略优先选择真实 `MfD3d11Encoder` 硬件编码器 -> 动态 FFmpeg -> 轻量内置编码器（严禁伪报硬编）；
//! 4. 提供宿主侧 `RecordEncodeHostClient`，方便上层调度与端到端真实 Named Pipe + SHM 测试。

use std::ffi::{CString, c_int, c_void};
use std::io::{Read, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use t3k_capture_record::constants::{
    MF_DEFAULT_AUDIO_FRAME_SAMPLES, REC_INIT_TIMEOUT_MS, TOTAL_HW_PROBE_BUDGET_MS,
};
use t3k_capture_record::ffmpeg_ffi::{
    AV_CODEC_FLAG_GLOBAL_HEADER, AV_CODEC_ID_AAC, AV_CODEC_ID_OPUS, AV_COL_PRI_BT709,
    AV_COL_RANGE_MPEG, AV_COL_SPC_BT709, AV_COL_TRC_BT709, AV_OPT_SEARCH_CHILDREN,
    AV_PICTURE_TYPE_I, AV_PICTURE_TYPE_NONE, AV_SAMPLE_FMT_FLT, AV_SAMPLE_FMT_FLTP, AVERROR_EAGAIN,
    AVERROR_EOF, AVFMT_GLOBALHEADER, AVFMT_NOFILE, AVIO_FLAG_WRITE, AvChannelLayout,
    AvFormatContextPrefix, AvFramePrefix, AvPacketPrefix, AvPixelFormat, AvRational,
    AvStreamPrefix,
};
use t3k_capture_record::{
    FfmpegDynamicApi, MfD3d11Encoder, MfD3d11EncoderConfig, MfPixelFormat, MfVideoCodec,
    REC_AUDIO_PTS_UNIT_100NS, RecAckWire, RecAudioChunkWire, RecCmdHeader, RecCommand,
    RecInitReplyWire, RecInitWire, RecVideoFrameWire, RecWirePixelFormat, RecordEncoderMode,
    RecordFormat, StagedShmVideoFrame, build_dual_track_encoder_candidate_plan,
    convert_bgr_to_nv12_bt709, detect_primary_gpu_identity, hns_to_samples,
    is_hardware_encoder_codec_name, is_native_d3d11_mf_codec, probe_mf_d3d11_hardware_encoders,
    read_ipc_string, resolve_actual_hardware_encoder_flag, run_with_timeout_budget,
    split_csv_tokens, write_ipc_string,
};
use t3k_logging::{TraceScope, t3k_info, t3k_warn};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
use crate::modes::record_encode_gif::{
    InProcGifEncoderBackend, convert_bgr_to_yuv420p_bt709_direct, validate_shm_frame_bounds,
};
use crate::watchdog::{IsolatedPipeStream, SharedFrameRegion};

/// 解包后的 `Init` 参数。
#[derive(Debug, Clone)]
pub struct RecordInitParams {
    pub format: RecordFormat,
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub enable_audio: bool,
    pub audio_sample_rate: u32,
    pub audio_channels: u32,
    pub encoder_mode: RecordEncoderMode,
    pub output_path_utf8: String,
    pub blocked_codecs: Vec<String>,
}

/// 编码后端初始化回报。
#[derive(Debug, Clone)]
pub struct RecordInitOutcome {
    pub encoder_name: String,
    pub hardware_encoder: bool,
    pub audio_enabled: bool,
    pub audio_encoder_name: String,
    pub audio_frame_samples: u32,
}

/// 编码会话结束摘要（供可观测性与测试断言）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EncodedSessionSummary {
    pub video_frames_encoded: u64,
    pub reused_static_frames: u64,
    pub audio_chunks_encoded: u64,
    pub audio_samples_encoded: u64,
}

/// 可插拔单会话录屏编码后端抽象（便于生产双轨 MF/FFmpeg 与单元测试确定性注入，单线程独占避免 COM 跨线程违规）。
pub trait RecordEncoderBackend {
    fn encode_video_frame(
        &mut self,
        shm_pixels: &[u8],
        frame: &RecVideoFrameWire,
    ) -> Result<(), String>;

    fn encode_audio_chunk(
        &mut self,
        interleaved_f32_pcm: &[f32],
        chunk: &RecAudioChunkWire,
    ) -> Result<(), String>;

    /// 冲刷封装尾并关闭输出文件，返回 `close_ok`。
    fn finalize(&mut self) -> Result<bool, String>;

    fn abort(&mut self);
}

/// 编码后端工厂抽象（在打开每个候选编码器前回调 `on_probe_codec` 写 SHM 尾部 `48B RecProbeStatusSlot`）。
pub trait RecordEncoderFactory: Send + Sync {
    fn create_session(
        &self,
        params: &RecordInitParams,
        on_probe_codec: &mut dyn FnMut(&str),
    ) -> Result<(Box<dyn RecordEncoderBackend>, RecordInitOutcome), String>;
}

// ── 生产双轨编码后端工厂（MF D3D11 -> 动态 FFmpeg -> 内置 GIF89a） ────────────

/// 真实双轨录屏编码器工厂。
pub struct DualTrackRecordEncoderFactory;

impl DualTrackRecordEncoderFactory {
    fn select_and_open_candidate_with_budget<S, TProbe, FProbe, FTryCand>(
        encoder_mode: RecordEncoderMode,
        plan: &[S],
        hw_probe_budget_ms: u64,
        init_timeout_ms: u64,
        probe_mf_fn: FProbe,
        mut try_open_cand: FTryCand,
    ) -> Result<(Box<dyn RecordEncoderBackend>, RecordInitOutcome), String>
    where
        S: AsRef<str>,
        TProbe: Send + 'static,
        FProbe: FnOnce() -> TProbe + Send + 'static,
        FTryCand:
            FnMut(&str, Option<&TProbe>) -> Option<(Box<dyn RecordEncoderBackend>, RecordInitOutcome)>,
    {
        let probe_started = Instant::now();
        let mf_probe = if encoder_mode != RecordEncoderMode::SoftwareOnly {
            let timed = run_with_timeout_budget(hw_probe_budget_ms, probe_mf_fn);
            if timed.timed_out {
                t3k_warn!(
                    "DualTrackRecordEncoderFactory: MF D3D11 探测超出 {}ms 预算，主动放弃硬编探测并降级软编",
                    hw_probe_budget_ms
                );
            }
            timed.value
        } else {
            None
        };

        for cand_item in plan {
            let cand = cand_item.as_ref();
            let elapsed_ms = probe_started.elapsed().as_millis() as u64;
            let is_hw = is_hardware_encoder_codec_name(cand) || is_native_d3d11_mf_codec(cand);
            if is_hw && (elapsed_ms >= hw_probe_budget_ms || elapsed_ms >= init_timeout_ms) {
                t3k_warn!(
                    "DualTrackRecordEncoderFactory: 已耗时 {}ms（探测预算={}ms / 总超时={}ms），跳过硬件候选 {} 直降软编",
                    elapsed_ms,
                    hw_probe_budget_ms,
                    init_timeout_ms,
                    cand
                );
                continue;
            }
            if elapsed_ms >= init_timeout_ms && cand != "libx264" && cand != "libopenh264" {
                continue;
            }
            if let Some(res) = try_open_cand(cand, mf_probe.as_ref()) {
                return Ok(res);
            }
        }

        Err("no_supported_media_encoder_runtime_available".to_string())
    }
}

impl RecordEncoderFactory for DualTrackRecordEncoderFactory {
    fn create_session(
        &self,
        params: &RecordInitParams,
        on_probe_codec: &mut dyn FnMut(&str),
    ) -> Result<(Box<dyn RecordEncoderBackend>, RecordInitOutcome), String> {
        let gpu = detect_primary_gpu_identity();
        let plan = build_dual_track_encoder_candidate_plan(
            params.format,
            params.width,
            params.height,
            params.encoder_mode,
            gpu.vendor,
            &params.blocked_codecs,
        );
        if plan.is_empty() {
            return Err("no_encoder_candidates_available".to_string());
        }

        // 1. GIF 走轻量纯 Rust GIF89a 编码器
        if params.format == RecordFormat::Gif {
            on_probe_codec("gif");
            let backend = InProcGifEncoderBackend::new(
                params.width,
                params.height,
                params.fps,
                &params.output_path_utf8,
            )?;
            on_probe_codec("");
            return Ok((
                Box::new(backend),
                RecordInitOutcome {
                    encoder_name: "gif_inproc".to_string(),
                    hardware_encoder: false,
                    audio_enabled: false,
                    audio_encoder_name: String::new(),
                    audio_frame_samples: MF_DEFAULT_AUDIO_FRAME_SAMPLES,
                },
            ));
        }

        let ff_api = FfmpegDynamicApi::global();
        let area = (params.width as f64) * (params.height as f64);
        let area_scale = (area / (1920.0 * 1080.0)).clamp(0.5, 6.0);
        let min_area_bitrate = (area_scale * 8_500_000.0).round() as u64;
        let target_bitrate = ((params.bitrate_mbps as u64) * 1_000_000).max(min_area_bitrate);

        Self::select_and_open_candidate_with_budget(
            params.encoder_mode,
            &plan,
            TOTAL_HW_PROBE_BUDGET_MS,
            REC_INIT_TIMEOUT_MS as u64,
            probe_mf_d3d11_hardware_encoders,
            |cand, mf_probe_opt| {
                let mf_probe = mf_probe_opt.cloned();
                // 轨道 2：纯 Windows 原生 D3D11 + Media Foundation 真实硬件 MFT
                if is_native_d3d11_mf_codec(cand) {
                    let is_hevc = cand.starts_with("hevc");
                    let has_hw_mft = mf_probe.as_ref().is_some_and(|p| {
                        if is_hevc {
                            p.hevc_hardware_mft_available
                        } else {
                            p.h264_hardware_mft_available
                        }
                    });
                    if !has_hw_mft {
                        return None;
                    }
                    on_probe_codec(cand);
                    let mf_cfg = MfD3d11EncoderConfig {
                        codec: if is_hevc {
                            MfVideoCodec::Hevc
                        } else {
                            MfVideoCodec::H264
                        },
                        width: params.width,
                        height: params.height,
                        fps: params.fps,
                        bitrate_bps: target_bitrate,
                        enable_audio: params.enable_audio,
                        audio_sample_rate: params.audio_sample_rate,
                        audio_channels: params.audio_channels,
                        output_path_utf8: params.output_path_utf8.clone(),
                    };
                    let mut enc = MfD3d11Encoder::new();
                    if let Ok(info) = enc.initialize(mf_cfg)
                        && info.ok
                        && info.hardware_verified
                    {
                        on_probe_codec("");
                        let hw_flag = resolve_actual_hardware_encoder_flag(
                            &info.encoder_id,
                            0,
                            info.hardware_verified,
                        );
                        return Some((
                            Box::new(MfD3d11BackendAdapter {
                                inner: enc,
                                audio_sample_rate: params.audio_sample_rate,
                            }),
                            RecordInitOutcome {
                                encoder_name: info.encoder_id,
                                hardware_encoder: hw_flag,
                                audio_enabled: info.audio_enabled,
                                audio_encoder_name: info.audio_encoder_name,
                                audio_frame_samples: info.audio_frame_samples,
                            },
                        ));
                    }
                    on_probe_codec("");
                    return None;
                }

                // 轨道 1 / 兼容层 / 软编：按需动态加载 FFmpeg 音视频编码 + MP4/MKV/WebM 复用
                if ff_api.has_encode_mux_api() {
                    on_probe_codec(cand);
                    if let Ok((backend, outcome)) = FfmpegMuxEncoderBackend::try_open(
                        ff_api,
                        params,
                        cand,
                        target_bitrate,
                        &mf_probe,
                    ) {
                        on_probe_codec("");
                        return Some((Box::new(backend), outcome));
                    }
                    on_probe_codec("");
                }
                None
            },
        )
    }
}

/// 根据目标封装路径与录制格式解析 FFmpeg 容器短名（支持 `.mp4` / `.mkv` / `.webm`）。
pub fn resolve_mux_container_name(format: RecordFormat, output_path_utf8: &str) -> &'static str {
    let low = output_path_utf8.trim().to_ascii_lowercase();
    if low.ends_with(".mkv") {
        "matroska"
    } else if low.ends_with(".webm") || format == RecordFormat::WebmVp9 {
        "webm"
    } else {
        "mp4"
    }
}

/// 将 wire `RecAudioChunkWire::pts` 归一化为采样索引（兼容 `REC_AUDIO_PTS_UNIT_SAMPLES=0` 与 `REC_AUDIO_PTS_UNIT_100NS=1`）。
#[inline]
pub fn normalize_audio_chunk_sample_pts(chunk: &RecAudioChunkWire, sample_rate: u32) -> i64 {
    if chunk.reserved == REC_AUDIO_PTS_UNIT_100NS {
        hns_to_samples(chunk.pts.max(0), sample_rate.max(1))
    } else {
        chunk.pts.max(0)
    }
}

struct MfD3d11BackendAdapter {
    inner: MfD3d11Encoder,
    audio_sample_rate: u32,
}

impl RecordEncoderBackend for MfD3d11BackendAdapter {
    fn encode_video_frame(
        &mut self,
        shm_pixels: &[u8],
        frame: &RecVideoFrameWire,
    ) -> Result<(), String> {
        let fmt = RecWirePixelFormat::from_i32(frame.pixel_format)
            .ok_or_else(|| "invalid_wire_pixel_format".to_string())?;
        let w = u32::try_from(frame.width).map_err(|_| "invalid_width".to_string())?;
        let h = u32::try_from(frame.height).map_err(|_| "invalid_height".to_string())?;
        let stride = usize::try_from(frame.stride).map_err(|_| "invalid_stride".to_string())?;

        validate_shm_frame_bounds(shm_pixels, stride, w, h, fmt.bytes_per_pixel())?;

        let mf_fmt = match fmt {
            RecWirePixelFormat::Bgra32 => MfPixelFormat::Bgra32,
            RecWirePixelFormat::Bgr24 => MfPixelFormat::Bgr24,
        };
        if self.inner.write_video_frame(
            shm_pixels,
            w,
            h,
            stride,
            mf_fmt,
            frame.pts,
            frame.is_key_frame != 0,
        ) {
            Ok(())
        } else {
            Err("mf_write_video_frame_failed".to_string())
        }
    }

    fn encode_audio_chunk(
        &mut self,
        interleaved_f32_pcm: &[f32],
        chunk: &RecAudioChunkWire,
    ) -> Result<(), String> {
        let nb = u32::try_from(chunk.nb_samples).map_err(|_| "invalid_nb_samples".to_string())?;
        let ch = u32::try_from(chunk.channels).map_err(|_| "invalid_channels".to_string())?;
        let sample_pts = normalize_audio_chunk_sample_pts(chunk, self.audio_sample_rate);
        if self
            .inner
            .write_audio_samples(interleaved_f32_pcm, nb, ch, sample_pts)
        {
            Ok(())
        } else {
            Err("mf_write_audio_samples_failed".to_string())
        }
    }

    fn finalize(&mut self) -> Result<bool, String> {
        let (ok, close_ok) = self.inner.finalize();
        if ok {
            Ok(close_ok)
        } else {
            Err("mf_finalize_failed".to_string())
        }
    }

    fn abort(&mut self) {
        self.inner.abort_and_close();
    }
}

/// 动态加载 FFmpeg (`avformat` + `avcodec` + `swresample`) 音视频编码与 MP4/MKV/WebM 复用后端。
struct FfmpegMuxEncoderBackend {
    api: &'static FfmpegDynamicApi,
    fmt_ctx: *mut c_void,
    video_ctx: *mut c_void,
    video_stream: *mut c_void,
    video_frame: *mut c_void,
    video_pkt: *mut c_void,
    video_pix_fmt: AvPixelFormat,
    video_tb: AvRational,
    audio_ctx: *mut c_void,
    audio_stream: *mut c_void,
    audio_frame: *mut c_void,
    audio_pkt: *mut c_void,
    audio_swr: *mut c_void,
    audio_tb: AvRational,
    audio_sample_rate: u32,
    audio_channels: u32,
    audio_frame_size: usize,
    audio_fifo: Vec<f32>,
    next_audio_pts: i64,
    width: u32,
    height: u32,
    header_written: bool,
}

// SAFETY: FfmpegMuxEncoderBackend 单会话独占 FFmpeg 上下文指针，不跨线程并发访问。
unsafe impl Send for FfmpegMuxEncoderBackend {}

impl FfmpegMuxEncoderBackend {
    fn try_open(
        api: &'static FfmpegDynamicApi,
        params: &RecordInitParams,
        codec_name: &str,
        target_bitrate: u64,
        mf_probe: &Option<t3k_capture_record::MfHardwareEncoderProbeResult>,
    ) -> Result<(Self, RecordInitOutcome), String> {
        if !api.has_encode_mux_api() {
            return Err("ffmpeg_encode_mux_api_unavailable".to_string());
        }
        let codec_ptr = api.find_encoder_by_name(codec_name);
        if codec_ptr.is_null() {
            return Err(format!("ffmpeg_encoder_not_found:{codec_name}"));
        }

        let container_name = resolve_mux_container_name(params.format, &params.output_path_utf8);
        let c_fmt = CString::new(container_name).map_err(|_| "invalid_container_name")?;
        let c_out = CString::new(params.output_path_utf8.as_str()).map_err(|_| "invalid_output_path")?;

        let mut fmt_ctx: *mut c_void = std::ptr::null_mut();
        // SAFETY: c_fmt 与 c_out 为合法 NUL 结尾 ASCII/UTF-8 路径。
        let alloc_res = unsafe {
            api.avformat_alloc_output_context2(
                &mut fmt_ctx,
                std::ptr::null(),
                c_fmt.as_ptr(),
                c_out.as_ptr(),
            )
        };
        let Some(mut fmt_nn) = std::ptr::NonNull::new(fmt_ctx.cast::<AvFormatContextPrefix>())
        else {
            return Err(format!("avformat_alloc_output_context2_failed:{alloc_res}"));
        };
        if alloc_res < 0 {
            unsafe { api.avformat_free_context(fmt_nn.as_ptr().cast()) };
            return Err(format!("avformat_alloc_output_context2_failed:{alloc_res}"));
        }

        let oformat_flags = unsafe {
            let fc = fmt_nn.as_ref();
            if let Some(ofmt) = std::ptr::NonNull::new(fc.oformat.cast_mut()) {
                ofmt.as_ref().flags
            } else {
                0
            }
        };

        let is_hw_nv12 = codec_name.ends_with("_mf")
            || codec_name.contains("_nvenc")
            || codec_name.contains("_amf")
            || codec_name.contains("_qsv");
        let pix_fmt = if is_hw_nv12 {
            AvPixelFormat::Nv12
        } else {
            AvPixelFormat::Yuv420p
        };

        let mut video_ctx = unsafe { api.avcodec_alloc_context3(codec_ptr) };
        if video_ctx.is_null() {
            unsafe { api.avformat_free_context(fmt_ctx) };
            return Err("avcodec_alloc_context3_failed".to_string());
        }

        let video_tb = AvRational {
            num: 1,
            den: params.fps.max(1) as c_int,
        };
        let gop = if codec_name.ends_with("_mf") {
            0i64
        } else {
            (params.fps.max(1) * 2) as i64
        };

        unsafe {
            let _ = api.av_opt_set_image_size(
                video_ctx,
                c"video_size".as_ptr(),
                params.width as c_int,
                params.height as c_int,
                0,
            );
            let _ = api.av_opt_set_pixel_fmt(video_ctx, c"pixel_fmt".as_ptr(), pix_fmt as c_int, 0);
            let _ = api.av_opt_set_q(video_ctx, c"time_base".as_ptr(), video_tb, 0);
            let _ = api.av_opt_set_int(video_ctx, c"b".as_ptr(), target_bitrate as i64, 0);
            let _ = api.av_opt_set_int(video_ctx, c"g".as_ptr(), gop, 0);
            let _ = api.av_opt_set_int(video_ctx, c"bf".as_ptr(), 0, 0);
            if (oformat_flags & AVFMT_GLOBALHEADER) != 0 {
                let mut cur_flags = 0i64;
                let _ = api.av_opt_get_int(video_ctx, c"flags".as_ptr(), 0, &mut cur_flags);
                let _ = api.av_opt_set_int(
                    video_ctx,
                    c"flags".as_ptr(),
                    cur_flags | AV_CODEC_FLAG_GLOBAL_HEADER,
                    0,
                );
            }

            if codec_name.contains("_nvenc") {
                let _ = api.av_opt_set(
                    video_ctx,
                    c"preset".as_ptr(),
                    c"p4".as_ptr(),
                    AV_OPT_SEARCH_CHILDREN,
                );
                let _ = api.av_opt_set(
                    video_ctx,
                    c"tune".as_ptr(),
                    c"ll".as_ptr(),
                    AV_OPT_SEARCH_CHILDREN,
                );
                let _ = api.av_opt_set_int(
                    video_ctx,
                    c"zerolatency".as_ptr(),
                    1,
                    AV_OPT_SEARCH_CHILDREN,
                );
            } else if codec_name.contains("_amf") {
                let _ = api.av_opt_set(
                    video_ctx,
                    c"usage".as_ptr(),
                    c"lowlatency".as_ptr(),
                    AV_OPT_SEARCH_CHILDREN,
                );
            } else if codec_name == "libx264" {
                let _ = api.av_opt_set(
                    video_ctx,
                    c"preset".as_ptr(),
                    c"veryfast".as_ptr(),
                    AV_OPT_SEARCH_CHILDREN,
                );
                let _ = api.av_opt_set(
                    video_ctx,
                    c"tune".as_ptr(),
                    c"zerolatency".as_ptr(),
                    AV_OPT_SEARCH_CHILDREN,
                );
            } else if codec_name == "libx265" {
                let _ = api.av_opt_set(
                    video_ctx,
                    c"preset".as_ptr(),
                    c"ultrafast".as_ptr(),
                    AV_OPT_SEARCH_CHILDREN,
                );
            }
        }

        let mut mf_pass = 0;
        let mut mf_hw_verified = false;
        let is_mf = codec_name.ends_with("_mf");
        if is_mf {
            let has_hw_mft = mf_probe.as_ref().is_some_and(|p| {
                if codec_name.starts_with("hevc") {
                    p.hevc_hardware_mft_available
                } else {
                    p.h264_hardware_mft_available
                }
            });
            if has_hw_mft {
                unsafe {
                    let _ = api.av_opt_set_int(
                        video_ctx,
                        c"hw_encoding".as_ptr(),
                        1,
                        AV_OPT_SEARCH_CHILDREN,
                    );
                }
                if unsafe { api.avcodec_open2(video_ctx, codec_ptr, std::ptr::null_mut()) } < 0 {
                    mf_pass = 1;
                    unsafe {
                        let _ = api.av_opt_set_int(
                            video_ctx,
                            c"hw_encoding".as_ptr(),
                            0,
                            AV_OPT_SEARCH_CHILDREN,
                        );
                    }
                    if unsafe { api.avcodec_open2(video_ctx, codec_ptr, std::ptr::null_mut()) } < 0 {
                        unsafe {
                            api.avcodec_free_context(&mut video_ctx);
                            api.avformat_free_context(fmt_ctx);
                        }
                        return Err(format!("avcodec_open2_failed:{codec_name}"));
                    }
                } else {
                    mf_hw_verified = true;
                }
            } else {
                mf_pass = 1;
                if unsafe { api.avcodec_open2(video_ctx, codec_ptr, std::ptr::null_mut()) } < 0 {
                    unsafe {
                        api.avcodec_free_context(&mut video_ctx);
                        api.avformat_free_context(fmt_ctx);
                    }
                    return Err(format!("avcodec_open2_failed:{codec_name}"));
                }
            }
        } else if unsafe { api.avcodec_open2(video_ctx, codec_ptr, std::ptr::null_mut()) } < 0 {
            unsafe {
                api.avcodec_free_context(&mut video_ctx);
                api.avformat_free_context(fmt_ctx);
            }
            return Err(format!("avcodec_open2_failed:{codec_name}"));
        }

        let video_stream = unsafe { api.avformat_new_stream(fmt_ctx, codec_ptr) };
        if video_stream.is_null() {
            unsafe {
                api.avcodec_free_context(&mut video_ctx);
                api.avformat_free_context(fmt_ctx);
            }
            return Err("avformat_new_stream_video_failed".to_string());
        }
        unsafe {
            let st = &mut *(video_stream.cast::<AvStreamPrefix>());
            if api.avcodec_parameters_from_context(st.codecpar, video_ctx) < 0 {
                api.avcodec_free_context(&mut video_ctx);
                api.avformat_free_context(fmt_ctx);
                return Err("avcodec_parameters_from_context_video_failed".to_string());
            }
            st.time_base = video_tb;
        }

        let mut backend = Self {
            api,
            fmt_ctx,
            video_ctx,
            video_stream,
            video_frame: std::ptr::null_mut(),
            video_pkt: std::ptr::null_mut(),
            video_pix_fmt: pix_fmt,
            video_tb,
            audio_ctx: std::ptr::null_mut(),
            audio_stream: std::ptr::null_mut(),
            audio_frame: std::ptr::null_mut(),
            audio_pkt: std::ptr::null_mut(),
            audio_swr: std::ptr::null_mut(),
            audio_tb: AvRational {
                num: 1,
                den: params.audio_sample_rate.max(8000) as c_int,
            },
            audio_sample_rate: params.audio_sample_rate.max(8000),
            audio_channels: params.audio_channels.clamp(1, 2),
            audio_frame_size: MF_DEFAULT_AUDIO_FRAME_SAMPLES as usize,
            audio_fifo: Vec::new(),
            next_audio_pts: 0,
            width: params.width,
            height: params.height,
            header_written: false,
        };

        let mut audio_enabled = false;
        let mut audio_encoder_name = String::new();
        if params.enable_audio && api.has_swresample() {
            let is_opus = container_name == "webm";
            let audio_codec_id = if is_opus {
                AV_CODEC_ID_OPUS
            } else {
                AV_CODEC_ID_AAC
            };
            let a_codec = api.find_encoder_by_id(audio_codec_id);
            if !a_codec.is_null() {
                let mut a_ctx = unsafe { api.avcodec_alloc_context3(a_codec) };
                if !a_ctx.is_null() {
                    let mut out_layout = AvChannelLayout::default();
                    unsafe {
                        api.av_channel_layout_default(
                            &mut out_layout,
                            backend.audio_channels as c_int,
                        );
                        let _ = api.av_opt_set_int(
                            a_ctx,
                            c"ar".as_ptr(),
                            backend.audio_sample_rate as i64,
                            0,
                        );
                        let _ = api.av_opt_set_sample_fmt(
                            a_ctx,
                            c"sample_fmt".as_ptr(),
                            AV_SAMPLE_FMT_FLTP,
                            0,
                        );
                        let _ = api.av_opt_set_chlayout(
                            a_ctx,
                            c"ch_layout".as_ptr(),
                            &out_layout,
                            0,
                        );
                        let _ = api.av_opt_set_int(a_ctx, c"b".as_ptr(), 192_000, 0);
                        if (oformat_flags & AVFMT_GLOBALHEADER) != 0 {
                            let mut cf = 0i64;
                            let _ = api.av_opt_get_int(a_ctx, c"flags".as_ptr(), 0, &mut cf);
                            let _ = api.av_opt_set_int(
                                a_ctx,
                                c"flags".as_ptr(),
                                cf | AV_CODEC_FLAG_GLOBAL_HEADER,
                                0,
                            );
                        }
                    }

                    if unsafe { api.avcodec_open2(a_ctx, a_codec, std::ptr::null_mut()) } >= 0 {
                        let mut fs = 0i64;
                        let _ = unsafe { api.av_opt_get_int(a_ctx, c"frame_size".as_ptr(), 0, &mut fs) };
                        let frame_samples = if fs > 0 {
                            fs as usize
                        } else {
                            MF_DEFAULT_AUDIO_FRAME_SAMPLES as usize
                        };

                        let mut in_layout = AvChannelLayout::default();
                        let mut swr_ctx: *mut c_void = std::ptr::null_mut();
                        unsafe {
                            api.av_channel_layout_default(
                                &mut in_layout,
                                backend.audio_channels as c_int,
                            );
                        }
                        let swr_ok = unsafe {
                            api.swr_alloc_set_opts2(
                                &mut swr_ctx,
                                &out_layout,
                                AV_SAMPLE_FMT_FLTP,
                                backend.audio_sample_rate as c_int,
                                &in_layout,
                                AV_SAMPLE_FMT_FLT,
                                backend.audio_sample_rate as c_int,
                                0,
                                std::ptr::null_mut(),
                            ) >= 0
                                && !swr_ctx.is_null()
                                && api.swr_init(swr_ctx) >= 0
                        };
                        unsafe {
                            api.av_channel_layout_uninit(&mut in_layout);
                        }

                        let a_stream = if swr_ok {
                            unsafe { api.avformat_new_stream(fmt_ctx, a_codec) }
                        } else {
                            std::ptr::null_mut()
                        };
                        let a_par_ok = !a_stream.is_null()
                            && unsafe {
                                let st = &mut *(a_stream.cast::<AvStreamPrefix>());
                                st.time_base = backend.audio_tb;
                                api.avcodec_parameters_from_context(st.codecpar, a_ctx) >= 0
                            };

                        let a_frame = api.av_frame_alloc();
                        let a_pkt = api.av_packet_alloc();
                        let a_buf_ok = a_par_ok
                            && !a_frame.is_null()
                            && !a_pkt.is_null()
                            && unsafe {
                                let fr = &mut *(a_frame.cast::<AvFramePrefix>());
                                fr.nb_samples = frame_samples as c_int;
                                fr.format = AV_SAMPLE_FMT_FLTP;
                                fr.sample_rate = backend.audio_sample_rate as c_int;
                                let _ = api.av_channel_layout_copy(&mut fr.ch_layout, &out_layout);
                                api.av_frame_get_buffer(a_frame, 0) >= 0
                            };

                        if a_buf_ok {
                            backend.audio_ctx = a_ctx;
                            backend.audio_stream = a_stream;
                            backend.audio_frame = a_frame;
                            backend.audio_pkt = a_pkt;
                            backend.audio_swr = swr_ctx;
                            backend.audio_frame_size = frame_samples;
                            audio_enabled = true;
                            audio_encoder_name = if is_opus {
                                "ffmpeg_opus".to_string()
                            } else {
                                "ffmpeg_aac".to_string()
                            };
                        } else {
                            unsafe {
                                if !a_pkt.is_null() {
                                    let mut p = a_pkt;
                                    api.av_packet_free(&mut p);
                                }
                                if !a_frame.is_null() {
                                    let mut f = a_frame;
                                    api.av_frame_free(&mut f);
                                }
                                if !swr_ctx.is_null() {
                                    let mut s = swr_ctx;
                                    api.swr_free(&mut s);
                                }
                                api.avcodec_free_context(&mut a_ctx);
                            }
                        }
                    } else {
                        unsafe {
                            api.avcodec_free_context(&mut a_ctx);
                        }
                    }
                    unsafe {
                        api.av_channel_layout_uninit(&mut out_layout);
                    }
                }
            }
        }

        if (oformat_flags & AVFMT_NOFILE) == 0 {
            let pb_ptr = unsafe { &mut fmt_nn.as_mut().pb };
            if unsafe { api.avio_open(pb_ptr, c_out.as_ptr(), AVIO_FLAG_WRITE) } < 0 {
                return Err("avio_open_failed".to_string());
            }
        }

        let mut mux_opts: *mut c_void = std::ptr::null_mut();
        if container_name == "mp4" {
            // 优先写标准可拖拽 faststart MP4（封尾将完整 moov 前置，兼容全部播放器/剪辑软件/IM）
            unsafe {
                let _ = api.av_dict_set(&mut mux_opts, c"movflags".as_ptr(), c"+faststart".as_ptr(), 0);
            }
        }
        let hdr_ret = unsafe { api.avformat_write_header(fmt_ctx, &mut mux_opts) };
        unsafe {
            api.av_dict_free(&mut mux_opts);
        }
        if hdr_ret < 0 {
            return Err(format!("avformat_write_header_failed:{hdr_ret}"));
        }
        backend.header_written = true;

        let raw_vframe = api.av_frame_alloc();
        backend.video_frame = raw_vframe;
        backend.video_pkt = api.av_packet_alloc();
        let Some(mut vf_nn) = std::ptr::NonNull::new(raw_vframe.cast::<AvFramePrefix>()) else {
            return Err("av_frame_or_packet_alloc_failed".to_string());
        };
        if backend.video_pkt.is_null() {
            return Err("av_frame_or_packet_alloc_failed".to_string());
        }
        unsafe {
            let vf = vf_nn.as_mut();
            vf.format = pix_fmt as c_int;
            vf.width = params.width as c_int;
            vf.height = params.height as c_int;
            vf.colorspace = AV_COL_SPC_BT709;
            vf.color_primaries = AV_COL_PRI_BT709;
            vf.color_trc = AV_COL_TRC_BT709;
            vf.color_range = AV_COL_RANGE_MPEG;
            if api.av_frame_get_buffer(vf_nn.as_ptr().cast(), 0) < 0 {
                return Err("av_frame_get_buffer_video_failed".to_string());
            }
        }

        let hw_flag = resolve_actual_hardware_encoder_flag(codec_name, mf_pass, mf_hw_verified);
        let outcome = RecordInitOutcome {
            encoder_name: codec_name.to_string(),
            hardware_encoder: hw_flag,
            audio_enabled,
            audio_encoder_name,
            audio_frame_samples: backend.audio_frame_size as u32,
        };
        Ok((backend, outcome))
    }

    fn drain_packets(&mut self, is_audio: bool) -> Result<(), String> {
        let (ctx, stream, pkt, src_tb) = if is_audio {
            (self.audio_ctx, self.audio_stream, self.audio_pkt, self.audio_tb)
        } else {
            (self.video_ctx, self.video_stream, self.video_pkt, self.video_tb)
        };
        if ctx.is_null() || stream.is_null() || pkt.is_null() {
            return Ok(());
        }
        loop {
            let r = unsafe { self.api.avcodec_receive_packet(ctx, pkt) };
            if r == AVERROR_EAGAIN || r == AVERROR_EOF {
                return Ok(());
            }
            if r < 0 {
                return Err(format!("avcodec_receive_packet_failed:{r}"));
            }
            unsafe {
                let st = &*(stream.cast::<AvStreamPrefix>());
                self.api.av_packet_rescale_ts(pkt, src_tb, st.time_base);
                let p = &mut *(pkt.cast::<AvPacketPrefix>());
                p.stream_index = st.index;
                let w = self.api.av_interleaved_write_frame(self.fmt_ctx, pkt);
                self.api.av_packet_unref(pkt);
                if w < 0 {
                    return Err(format!("av_interleaved_write_frame_failed:{w}"));
                }
            }
        }
    }

    fn encode_audio_block_from_fifo(&mut self, nb_samples: usize, pts: i64) -> Result<(), String> {
        if self.audio_ctx.is_null()
            || self.audio_frame.is_null()
            || self.audio_swr.is_null()
            || nb_samples == 0
        {
            return Ok(());
        }
        if unsafe { self.api.av_frame_make_writable(self.audio_frame) } < 0 {
            return Err("av_frame_make_writable_audio_failed".to_string());
        }
        let ch = self.audio_channels as usize;
        let total = nb_samples * ch;
        let input_ptr = self.audio_fifo.as_ptr().cast::<u8>();
        let input_planes: [*const u8; 1] = [input_ptr];
        unsafe {
            let af = &mut *(self.audio_frame.cast::<AvFramePrefix>());
            af.nb_samples = nb_samples as c_int;
            let converted = self.api.swr_convert(
                self.audio_swr,
                af.data.as_ptr().cast(),
                nb_samples as c_int,
                input_planes.as_ptr(),
                nb_samples as c_int,
            );
            if converted < 0 {
                return Err(format!("swr_convert_failed:{converted}"));
            }
            af.pts = pts;
            af.nb_samples = converted;
            if self.api.avcodec_send_frame(self.audio_ctx, self.audio_frame) < 0 {
                return Err("avcodec_send_frame_audio_failed".to_string());
            }
        }
        self.audio_fifo.drain(..total.min(self.audio_fifo.len()));
        self.drain_packets(true)
    }

    fn cleanup(&mut self) -> bool {
        let mut close_ok = true;
        unsafe {
            if !self.audio_pkt.is_null() {
                self.api.av_packet_free(&mut self.audio_pkt);
            }
            if !self.audio_swr.is_null() {
                self.api.swr_free(&mut self.audio_swr);
            }
            if !self.audio_frame.is_null() {
                self.api.av_frame_free(&mut self.audio_frame);
            }
            if !self.audio_ctx.is_null() {
                self.api.avcodec_free_context(&mut self.audio_ctx);
            }
            if !self.video_pkt.is_null() {
                self.api.av_packet_free(&mut self.video_pkt);
            }
            if !self.video_frame.is_null() {
                self.api.av_frame_free(&mut self.video_frame);
            }
            if !self.video_ctx.is_null() {
                self.api.avcodec_free_context(&mut self.video_ctx);
            }
            if !self.fmt_ctx.is_null() {
                let fc = &mut *(self.fmt_ctx.cast::<AvFormatContextPrefix>());
                if !fc.pb.is_null() && self.api.avio_closep(&mut fc.pb) < 0 {
                    close_ok = false;
                }
                self.api.avformat_free_context(self.fmt_ctx);
                self.fmt_ctx = std::ptr::null_mut();
            }
        }
        self.video_stream = std::ptr::null_mut();
        self.audio_stream = std::ptr::null_mut();
        self.header_written = false;
        close_ok
    }
}

impl RecordEncoderBackend for FfmpegMuxEncoderBackend {
    fn encode_video_frame(
        &mut self,
        shm_pixels: &[u8],
        frame: &RecVideoFrameWire,
    ) -> Result<(), String> {
        let fmt = RecWirePixelFormat::from_i32(frame.pixel_format)
            .ok_or_else(|| "invalid_wire_pixel_format".to_string())?;
        let w = u32::try_from(frame.width).map_err(|_| "invalid_width".to_string())?;
        let h = u32::try_from(frame.height).map_err(|_| "invalid_height".to_string())?;
        let stride = usize::try_from(frame.stride).map_err(|_| "invalid_stride".to_string())?;
        if w != self.width || h != self.height {
            return Err("ffmpeg_frame_dimensions_mismatch".to_string());
        }
        let bpp = fmt.bytes_per_pixel();
        validate_shm_frame_bounds(shm_pixels, stride, w, h, bpp)?;

        if unsafe { self.api.av_frame_make_writable(self.video_frame) } < 0 {
            return Err("av_frame_make_writable_video_failed".to_string());
        }

        let wu = w as usize;
        let hu = h as usize;
        unsafe {
            let vf = &mut *(self.video_frame.cast::<AvFramePrefix>());
            let y_ptr = vf.data[0];
            let y_ls = usize::try_from(vf.linesize[0]).unwrap_or(0);
            if y_ptr.is_null() || y_ls < wu {
                return Err("ffmpeg_video_frame_y_plane_invalid".to_string());
            }
            let y_slice = std::slice::from_raw_parts_mut(y_ptr, y_ls * hu);

            if self.video_pix_fmt == AvPixelFormat::Nv12 {
                let uv_ptr = vf.data[1];
                let uv_ls = usize::try_from(vf.linesize[1]).unwrap_or(0);
                if uv_ptr.is_null() || uv_ls < wu {
                    return Err("ffmpeg_video_frame_uv_plane_invalid".to_string());
                }
                let uv_slice = std::slice::from_raw_parts_mut(uv_ptr, uv_ls * (hu / 2));
                if !convert_bgr_to_nv12_bt709(
                    shm_pixels,
                    w,
                    h,
                    stride,
                    bpp,
                    y_slice,
                    y_ls,
                    uv_slice,
                    uv_ls,
                ) {
                    return Err("bt709_csc_failed".to_string());
                }
            } else {
                let u_ptr = vf.data[1];
                let v_ptr = vf.data[2];
                let u_ls = usize::try_from(vf.linesize[1]).unwrap_or(0);
                let v_ls = usize::try_from(vf.linesize[2]).unwrap_or(0);
                let cw = wu / 2;
                let ch = hu / 2;
                if u_ptr.is_null() || v_ptr.is_null() || u_ls < cw || v_ls < cw {
                    return Err("ffmpeg_video_frame_yuv420_plane_invalid".to_string());
                }
                let u_slice = std::slice::from_raw_parts_mut(u_ptr, u_ls * ch);
                let v_slice = std::slice::from_raw_parts_mut(v_ptr, v_ls * ch);
                if !convert_bgr_to_yuv420p_bt709_direct(
                    shm_pixels,
                    w,
                    h,
                    stride,
                    bpp,
                    y_slice,
                    y_ls,
                    u_slice,
                    u_ls,
                    v_slice,
                    v_ls,
                ) {
                    return Err("bt709_yuv420p_csc_failed".to_string());
                }
            }
            vf.pts = frame.pts;
            vf.pict_type = if frame.is_key_frame != 0 {
                AV_PICTURE_TYPE_I
            } else {
                AV_PICTURE_TYPE_NONE
            };
            if self.api.avcodec_send_frame(self.video_ctx, self.video_frame) < 0 {
                return Err("avcodec_send_frame_video_failed".to_string());
            }
        }
        self.drain_packets(false)
    }

    fn encode_audio_chunk(
        &mut self,
        interleaved_f32_pcm: &[f32],
        chunk: &RecAudioChunkWire,
    ) -> Result<(), String> {
        if self.audio_ctx.is_null() {
            return Ok(());
        }
        let nb = usize::try_from(chunk.nb_samples).map_err(|_| "invalid_nb_samples".to_string())?;
        let ch = usize::try_from(chunk.channels).map_err(|_| "invalid_channels".to_string())?;
        if ch != (self.audio_channels as usize) || nb == 0 {
            return Err("ffmpeg_audio_chunk_shape_mismatch".to_string());
        }
        let need = nb * ch;
        if interleaved_f32_pcm.len() < need {
            return Err("ffmpeg_audio_chunk_truncated".to_string());
        }

        let sample_pts = normalize_audio_chunk_sample_pts(chunk, self.audio_sample_rate);
        if self.audio_fifo.is_empty() && sample_pts > self.next_audio_pts {
            self.next_audio_pts = sample_pts;
        }
        self.audio_fifo.extend_from_slice(&interleaved_f32_pcm[..need]);

        let block_samples = self.audio_frame_size.max(1);
        let block_floats = block_samples * ch;
        while self.audio_fifo.len() >= block_floats {
            let pts = self.next_audio_pts;
            self.next_audio_pts += block_samples as i64;
            self.encode_audio_block_from_fifo(block_samples, pts)?;
        }
        Ok(())
    }

    fn finalize(&mut self) -> Result<bool, String> {
        if !self.header_written {
            let close_ok = self.cleanup();
            return Ok(close_ok);
        }
        if !self.audio_ctx.is_null() && !self.audio_fifo.is_empty() {
            let ch = self.audio_channels.max(1) as usize;
            let rem_frames = self.audio_fifo.len() / ch;
            if rem_frames > 0 {
                let pts = self.next_audio_pts;
                self.next_audio_pts += rem_frames as i64;
                let _ = self.encode_audio_block_from_fifo(rem_frames, pts);
            }
        }
        if !self.video_ctx.is_null()
            && unsafe { self.api.avcodec_send_frame(self.video_ctx, std::ptr::null()) } >= 0
        {
            let _ = self.drain_packets(false);
        }
        if !self.audio_ctx.is_null()
            && unsafe { self.api.avcodec_send_frame(self.audio_ctx, std::ptr::null()) } >= 0
        {
            let _ = self.drain_packets(true);
        }
        let trailer_ok = unsafe { self.api.av_write_trailer(self.fmt_ctx) } >= 0;
        let close_ok = self.cleanup();
        if trailer_ok {
            Ok(close_ok)
        } else {
            Err("av_write_trailer_failed".to_string())
        }
    }

    fn abort(&mut self) {
        let _ = self.cleanup();
    }
}

impl Drop for FfmpegMuxEncoderBackend {
    fn drop(&mut self) {
        let _ = self.cleanup();
    }
}

// ── RecordEncodeHandler (Worker 侧 T3RE v1 协议主循环) ─────────────────────────

/// `--worker=record-encode` 模式处理器。
pub struct RecordEncodeHandler {
    factory: Arc<dyn RecordEncoderFactory>,
}

impl Default for RecordEncodeHandler {
    fn default() -> Self {
        Self::new(Arc::new(DualTrackRecordEncoderFactory))
    }
}

impl RecordEncodeHandler {
    pub fn new(factory: Arc<dyn RecordEncoderFactory>) -> Self {
        Self { factory }
    }

    /// 在已建立连接的任意 `Read + Write` 流上执行完整 `T3RE v1` 会话循环。
    pub fn serve_stream<S: Read + Write>(
        &self,
        stream: &mut S,
        ctx: &WorkerContext,
    ) -> Result<EncodedSessionSummary, WorkerError> {
        let mut shm_region: Option<SharedFrameRegion> = None;
        let mut encoder: Option<Box<dyn RecordEncoderBackend>> = None;
        let mut audio_bytes_scratch: Vec<u8> = Vec::new();
        let mut audio_f32_scratch: Vec<f32> = Vec::new();
        let mut _trace_scope: Option<TraceScope> = None;
        let mut summary = EncodedSessionSummary::default();

        loop {
            if ctx.is_canceled() {
                if let Some(enc) = encoder.as_mut() {
                    enc.abort();
                }
                return Err(WorkerError::Canceled);
            }

            let hdr = match RecCmdHeader::read_from(stream) {
                Ok(h) => h,
                Err(_) => break,
            };

            match hdr.command {
                RecCommand::Init => {
                    let init_wire = RecInitWire::read_from(stream)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    let shm_name = read_ipc_string(stream)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    let output_path_utf8 = read_ipc_string(stream)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    let trace_id = read_ipc_string(stream)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    let _probe_shm_name = read_ipc_string(stream)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    let blocked_csv = read_ipc_string(stream)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;

                    if !trace_id.is_empty() {
                        _trace_scope = Some(TraceScope::with_id(trace_id));
                    }

                    let slot_bytes = usize::try_from(init_wire.frame_slot_bytes)
                        .map_err(|_| WorkerError::Protocol("frame_slot_bytes overflow".into()))?;
                    let opened_shm = SharedFrameRegion::open_read_write(&shm_name, slot_bytes)
                        .map_err(WorkerError::Io)?;
                    shm_region = Some(opened_shm);

                    let Some(format) = RecordFormat::from_wire_i32(init_wire.format) else {
                        Self::send_init_failure(stream)?;
                        break;
                    };
                    if init_wire.width <= 0 || init_wire.height <= 0 || init_wire.fps <= 0 {
                        Self::send_init_failure(stream)?;
                        break;
                    }

                    let params = RecordInitParams {
                        format,
                        width: init_wire.width as u32,
                        height: init_wire.height as u32,
                        fps: init_wire.fps as u32,
                        bitrate_mbps: init_wire.bitrate_mbps.max(1) as u32,
                        enable_audio: init_wire.enable_audio != 0,
                        audio_sample_rate: init_wire.audio_sample_rate.max(8000) as u32,
                        audio_channels: init_wire.audio_channels.clamp(1, 2) as u32,
                        encoder_mode: RecordEncoderMode::from_wire_i32(init_wire.encoder_mode),
                        output_path_utf8,
                        blocked_codecs: split_csv_tokens(&blocked_csv),
                    };

                    let shm_mut = shm_region.as_mut().unwrap();
                    let create_res = self.factory.create_session(&params, &mut |codec| {
                        shm_mut.write_probe_codec(codec);
                    });

                    match create_res {
                        Ok((enc_box, outcome)) => {
                            shm_mut.clear_probe_codec();
                            encoder = Some(enc_box);
                            let reply = RecInitReplyWire {
                                ok: 1,
                                hardware_encoder: i32::from(outcome.hardware_encoder),
                                audio_enabled: i32::from(outcome.audio_enabled),
                                audio_frame_samples: outcome.audio_frame_samples as i32,
                            };
                            reply
                                .write_to(stream)
                                .map_err(|e| WorkerError::Io(e.to_string()))?;
                            write_ipc_string(stream, &outcome.encoder_name)
                                .map_err(|e| WorkerError::Io(e.to_string()))?;
                            write_ipc_string(stream, &outcome.audio_encoder_name)
                                .map_err(|e| WorkerError::Io(e.to_string()))?;
                            let _ = stream.flush();
                            t3k_info!(
                                "RecordEncodeHandler: 初始化成功 encoder={} hw={} audio={}",
                                outcome.encoder_name,
                                outcome.hardware_encoder,
                                outcome.audio_enabled
                            );
                        }
                        Err(reason) => {
                            t3k_warn!("RecordEncodeHandler: 初始化编码器失败: {}", reason);
                            Self::send_init_failure(stream)?;
                            break;
                        }
                    }
                }
                RecCommand::VideoFrame => {
                    let wf = RecVideoFrameWire::read_from(stream)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    let enc_ok = if let (Some(shm), Some(enc)) = (shm_region.as_ref(), encoder.as_mut())
                    {
                        let stride_ok = wf.stride > 0 && wf.height > 0;
                        let need_bytes = (wf.stride.max(0) as u64)
                            .saturating_mul(wf.height.max(0) as u64);
                        if stride_ok && need_bytes <= (shm.frame_slot_bytes() as u64) {
                            enc.encode_video_frame(shm.frame_slot(), &wf).is_ok()
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if enc_ok {
                        summary.video_frames_encoded += 1;
                        if wf.reuse_previous_frame != 0 {
                            summary.reused_static_frames += 1;
                        }
                    }
                    let ack = if enc_ok {
                        RecAckWire::ok(0)
                    } else {
                        RecAckWire::fail(0)
                    };
                    ack.write_to(stream)
                        .map_err(|e| WorkerError::Io(e.to_string()))?;
                    let _ = stream.flush();
                    if !enc_ok {
                        break;
                    }
                }
                RecCommand::AudioChunk => {
                    let ac = RecAudioChunkWire::read_from(stream)
                        .map_err(|e| WorkerError::Protocol(e.to_string()))?;
                    let byte_len = ac.byte_count as usize;
                    let expected_bytes = (ac.nb_samples.max(0) as usize)
                        .checked_mul(ac.channels.max(0) as usize)
                        .and_then(|s| s.checked_mul(4));
                    if ac.nb_samples <= 0
                        || ac.channels <= 0
                        || byte_len == 0
                        || !byte_len.is_multiple_of(4)
                        || expected_bytes != Some(byte_len)
                    {
                        RecAckWire::fail(0)
                            .write_to(stream)
                            .map_err(|e| WorkerError::Io(e.to_string()))?;
                        break;
                    }
                    audio_bytes_scratch.resize(byte_len, 0);
                    stream
                        .read_exact(&mut audio_bytes_scratch)
                        .map_err(|e| WorkerError::Io(e.to_string()))?;

                    audio_f32_scratch.clear();
                    audio_f32_scratch.reserve(byte_len / 4);
                    for &chunk4 in audio_bytes_scratch.as_chunks::<4>().0 {
                        audio_f32_scratch.push(f32::from_le_bytes(chunk4));
                    }

                    let enc_ok = encoder
                        .as_mut()
                        .is_some_and(|e| e.encode_audio_chunk(&audio_f32_scratch, &ac).is_ok());
                    if enc_ok {
                        summary.audio_chunks_encoded += 1;
                        summary.audio_samples_encoded += ac.nb_samples.max(0) as u64;
                    }
                    let ack = if enc_ok {
                        RecAckWire::ok(0)
                    } else {
                        RecAckWire::fail(0)
                    };
                    ack.write_to(stream)
                        .map_err(|e| WorkerError::Io(e.to_string()))?;
                    let _ = stream.flush();
                }
                RecCommand::Finalize => {
                    let (fin_ok, close_ok) = match encoder.as_mut() {
                        Some(enc) => match enc.finalize() {
                            Ok(c) => (true, c),
                            Err(_) => (false, false),
                        },
                        None => (false, false),
                    };
                    let ack = RecAckWire {
                        ok: i32::from(fin_ok),
                        extra: i32::from(close_ok),
                    };
                    ack.write_to(stream)
                        .map_err(|e| WorkerError::Io(e.to_string()))?;
                    let _ = stream.flush();
                    break;
                }
                RecCommand::Abort => {
                    if let Some(enc) = encoder.as_mut() {
                        enc.abort();
                    }
                    break;
                }
            }
        }

        Ok(summary)
    }

    fn send_init_failure<S: Write>(stream: &mut S) -> Result<(), WorkerError> {
        RecInitReplyWire::default()
            .write_to(stream)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        write_ipc_string(stream, "").map_err(|e| WorkerError::Io(e.to_string()))?;
        write_ipc_string(stream, "").map_err(|e| WorkerError::Io(e.to_string()))?;
        let _ = stream.flush();
        Ok(())
    }
}

impl WorkerHandler for RecordEncodeHandler {
    fn mode(&self) -> WorkerMode {
        WorkerMode::RecordEncode
    }

    fn name(&self) -> &'static str {
        "record_encode_t3re_v1"
    }

    fn run(&self, ctx: &WorkerContext) -> Result<i32, WorkerError> {
        let Some(pipe_name) = ctx.args.pipe_name.as_deref() else {
            return Err(WorkerError::MissingRequiredArg("--pipe"));
        };
        let mut pipe = IsolatedPipeStream::connect_client(pipe_name, Duration::from_secs(15))
            .map_err(WorkerError::Io)?;
        let _summary = self.serve_stream(&mut pipe, ctx)?;
        pipe.flush_buffers();
        Ok(0)
    }
}

// ── 宿主侧 T3RE v1 管道 + SHM 会话客户端 ──────────────────────────────────────

/// 宿主侧隔离录屏编码会话客户端（与 `RecordEncodeHandler` 经真实 Named Pipe + SHM 通信）。
pub struct RecordEncodeHostClient {
    pipe: IsolatedPipeStream,
    shm: SharedFrameRegion,
    staged: StagedShmVideoFrame,
}

impl RecordEncodeHostClient {
    pub fn new(pipe: IsolatedPipeStream, shm: SharedFrameRegion) -> Self {
        Self {
            pipe,
            shm,
            staged: StagedShmVideoFrame::new(),
        }
    }

    /// 发送 `Init` 握手并返回编码器初始化回报。
    pub fn init(
        &mut self,
        init_wire: &RecInitWire,
        shm_name: &str,
        output_path_utf8: &str,
        trace_id: &str,
        blocked_codecs_csv: &str,
    ) -> Result<(RecInitReplyWire, String, String), WorkerError> {
        RecCmdHeader::new(RecCommand::Init)
            .write_to(&mut self.pipe)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        init_wire
            .write_to(&mut self.pipe)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        write_ipc_string(&mut self.pipe, shm_name).map_err(|e| WorkerError::Io(e.to_string()))?;
        write_ipc_string(&mut self.pipe, output_path_utf8)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        write_ipc_string(&mut self.pipe, trace_id).map_err(|e| WorkerError::Io(e.to_string()))?;
        write_ipc_string(&mut self.pipe, "").map_err(|e| WorkerError::Io(e.to_string()))?;
        write_ipc_string(&mut self.pipe, blocked_codecs_csv)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        self.pipe.flush_buffers();

        let init_started = Instant::now();
        let reply = RecInitReplyWire::read_from(&mut self.pipe)
            .map_err(|e| WorkerError::Protocol(e.to_string()))?;
        let enc_name =
            read_ipc_string(&mut self.pipe).map_err(|e| WorkerError::Protocol(e.to_string()))?;
        let audio_name =
            read_ipc_string(&mut self.pipe).map_err(|e| WorkerError::Protocol(e.to_string()))?;
        if init_started.elapsed().as_millis() > REC_INIT_TIMEOUT_MS as u128 {
            t3k_warn!(
                "RecordEncodeHostClient::init 耗时 {}ms 超出 {}ms 预算",
                init_started.elapsed().as_millis(),
                REC_INIT_TIMEOUT_MS
            );
        }
        Ok((reply, enc_name, audio_name))
    }

    /// 将新帧写入 SHM 数据槽并经管道提交。
    #[allow(clippy::too_many_arguments)]
    pub fn send_video_frame(
        &mut self,
        src: &[u8],
        width: u32,
        height: u32,
        stride: usize,
        format: RecWirePixelFormat,
        pts: i64,
        is_key_frame: bool,
    ) -> Result<bool, WorkerError> {
        let slot = self
            .shm
            .frame_slot_mut()
            .ok_or_else(|| WorkerError::Io("shm not writable".into()))?;
        self.staged
            .stage_into_shm(slot, src, width, height, stride, format)
            .map_err(|e| WorkerError::Protocol(e.to_string()))?;
        let wf = self
            .staged
            .make_fresh_frame_wire(pts, is_key_frame)
            .ok_or_else(|| WorkerError::Protocol("no staged frame".into()))?;
        self.commit_video_wire(&wf)
    }

    /// 静止重复帧零拷贝提交：不重复拷贝 SHM 像素，直接提交新 PTS！
    pub fn send_repeated_video_frame(
        &mut self,
        pts: i64,
        is_key_frame: bool,
    ) -> Result<bool, WorkerError> {
        let wf = self
            .staged
            .make_repeat_frame_wire(pts, is_key_frame)
            .ok_or_else(|| WorkerError::Protocol("no previous staged frame to reuse".into()))?;
        self.commit_video_wire(&wf)
    }

    fn commit_video_wire(&mut self, wf: &RecVideoFrameWire) -> Result<bool, WorkerError> {
        RecCmdHeader::new(RecCommand::VideoFrame)
            .write_to(&mut self.pipe)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        wf.write_to(&mut self.pipe)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        self.pipe.flush_buffers();
        let ack = RecAckWire::read_from(&mut self.pipe)
            .map_err(|e| WorkerError::Protocol(e.to_string()))?;
        Ok(ack.ok != 0)
    }

    /// 提交一块交错 f32 PCM 音频帧。
    pub fn send_audio_chunk(
        &mut self,
        samples_f32: &[f32],
        nb_samples: u32,
        channels: u32,
        pts: i64,
    ) -> Result<bool, WorkerError> {
        let byte_count = (samples_f32.len() * 4) as u32;
        RecCmdHeader::new(RecCommand::AudioChunk)
            .write_to(&mut self.pipe)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        let hdr = RecAudioChunkWire {
            pts,
            nb_samples: nb_samples as i32,
            channels: channels as i32,
            byte_count,
            reserved: 0,
        };
        hdr.write_to(&mut self.pipe)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        let mut raw = Vec::with_capacity(byte_count as usize);
        for &s in samples_f32 {
            raw.extend_from_slice(&s.to_le_bytes());
        }
        self.pipe
            .write_all(&raw)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        self.pipe.flush_buffers();

        let ack = RecAckWire::read_from(&mut self.pipe)
            .map_err(|e| WorkerError::Protocol(e.to_string()))?;
        Ok(ack.ok != 0)
    }

    /// 发送 `Finalize` 指令等待封装落盘并读取 `(fin_ok, close_ok)`。
    pub fn finalize(&mut self) -> Result<(bool, bool), WorkerError> {
        RecCmdHeader::new(RecCommand::Finalize)
            .write_to(&mut self.pipe)
            .map_err(|e| WorkerError::Io(e.to_string()))?;
        self.pipe.flush_buffers();
        let ack = RecAckWire::read_from(&mut self.pipe)
            .map_err(|e| WorkerError::Protocol(e.to_string()))?;
        Ok((ack.ok != 0, ack.extra != 0))
    }

    /// 读取 SHM 尾部 `RecProbeStatusSlot(48B)` 当前记录的活动探测编码器（崩溃诊断核心）。
    pub fn read_probe_codec_from_shm_tail(&self) -> String {
        self.shm.read_probe_slot().read_active_codec()
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Mutex;

    use t3k_capture_record::{
        REC_AUDIO_PTS_UNIT_100NS, REC_AUDIO_PTS_UNIT_SAMPLES, RecAudioChunkSink,
        RecordEncodePipeWriter, compute_shm_layout_with_probe_slot, samples_to_hns,
    };
    use t3k_isolation::RuntimeNamespace;

    use super::*;
    use crate::cli::WorkerCliArgs;
    use crate::watchdog::IsolatedWorkerEndpoints;

    #[test]
    fn mux_container_and_audio_pts_normalization() {
        assert_eq!(
            resolve_mux_container_name(RecordFormat::Mp4H264, "out.mp4"),
            "mp4"
        );
        assert_eq!(
            resolve_mux_container_name(RecordFormat::Mp4H264, "capture.MKV"),
            "matroska"
        );
        assert_eq!(
            resolve_mux_container_name(RecordFormat::WebmVp9, "clip.webm"),
            "webm"
        );

        let chunk_samples = RecAudioChunkWire {
            pts: 1024,
            nb_samples: 1024,
            channels: 2,
            byte_count: 1024 * 2 * 4,
            reserved: REC_AUDIO_PTS_UNIT_SAMPLES,
        };
        assert_eq!(normalize_audio_chunk_sample_pts(&chunk_samples, 48_000), 1024);

        let chunk_hns = RecAudioChunkWire {
            pts: samples_to_hns(480, 48_000), // 100_000
            nb_samples: 480,
            channels: 2,
            byte_count: 480 * 2 * 4,
            reserved: REC_AUDIO_PTS_UNIT_100NS,
        };
        assert_eq!(normalize_audio_chunk_sample_pts(&chunk_hns, 48_000), 480);
    }

    #[test]
    fn ffmpeg_mux_gracefully_fails_when_dlls_are_absent() {
        let api = FfmpegDynamicApi::try_load_from_dir(Some(Path::new(
            "Z:\\__missing_ffmpeg_dir_for_test__",
        )));
        if !api.has_encode_mux_api() {
            let params = RecordInitParams {
                format: RecordFormat::Mp4H264,
                width: 640,
                height: 360,
                fps: 30,
                bitrate_mbps: 4,
                enable_audio: true,
                audio_sample_rate: 48_000,
                audio_channels: 2,
                encoder_mode: RecordEncoderMode::SoftwareOnly,
                output_path_utf8: "unused.mp4".to_string(),
                blocked_codecs: Vec::new(),
            };
            let res = FfmpegMuxEncoderBackend::try_open(
                Box::leak(Box::new(api)),
                &params,
                "libx264",
                4_000_000,
                &None,
            );
            assert!(res.is_err());
        }
    }

    #[test]
    fn record_encode_handler_accepts_100ns_and_sample_audio_chunks_and_rejects_malformed() {
        type RecordedAudioChunks = Arc<Mutex<Vec<(i64, i32, i32, u32, usize)>>>;

        struct RecordingAudioCaptureMock {
            chunks: RecordedAudioChunks,
        }
        impl RecordEncoderBackend for RecordingAudioCaptureMock {
            fn encode_video_frame(
                &mut self,
                _shm_pixels: &[u8],
                _frame: &RecVideoFrameWire,
            ) -> Result<(), String> {
                Ok(())
            }
            fn encode_audio_chunk(
                &mut self,
                pcm: &[f32],
                chunk: &RecAudioChunkWire,
            ) -> Result<(), String> {
                self.chunks.lock().unwrap().push((
                    chunk.pts,
                    chunk.nb_samples,
                    chunk.channels,
                    chunk.reserved,
                    pcm.len(),
                ));
                Ok(())
            }
            fn finalize(&mut self) -> Result<bool, String> {
                Ok(true)
            }
            fn abort(&mut self) {}
        }
        struct MockFactory {
            chunks: RecordedAudioChunks,
        }
        impl RecordEncoderFactory for MockFactory {
            fn create_session(
                &self,
                _params: &RecordInitParams,
                _on_probe_codec: &mut dyn FnMut(&str),
            ) -> Result<(Box<dyn RecordEncoderBackend>, RecordInitOutcome), String> {
                Ok((
                    Box::new(RecordingAudioCaptureMock {
                        chunks: Arc::clone(&self.chunks),
                    }),
                    RecordInitOutcome {
                        encoder_name: "mock_av".to_string(),
                        hardware_encoder: false,
                        audio_enabled: true,
                        audio_encoder_name: "mock_aac".to_string(),
                        audio_frame_samples: 480,
                    },
                ))
            }
        }

        let ns = RuntimeNamespace::from_lookup(|_| None);
        let endpoints =
            IsolatedWorkerEndpoints::for_current_session(&ns, "rec_audio_unit").unwrap();
        let (slot_bytes, _) = compute_shm_layout_with_probe_slot(32, 32).unwrap();

        let server_pipe =
            IsolatedPipeStream::create_server(&endpoints.pipe_name, &endpoints.sddl).unwrap();
        let host_shm =
            SharedFrameRegion::create(&endpoints.shm_name, &endpoints.sddl, slot_bytes).unwrap();

        let received = Arc::new(Mutex::new(Vec::new()));
        let worker_pipe_name = endpoints.pipe_name.clone();
        let factory = Arc::new(MockFactory {
            chunks: Arc::clone(&received),
        });
        let worker_thread = std::thread::spawn(move || {
            let cli = WorkerCliArgs {
                mode: WorkerMode::RecordEncode,
                pipe_name: Some(worker_pipe_name),
                parent_pid: None,
                job_file: None,
                cancel_event_name: None,
                idle_seconds: None,
                trace_id: None,
                namespace: None,
            };
            let ctx = crate::build_worker_context(cli);
            let handler = RecordEncodeHandler::new(factory);
            handler.run(&ctx)
        });

        server_pipe.accept().unwrap();
        let mut client = RecordEncodeHostClient::new(server_pipe, host_shm);
        let init = RecInitWire {
            format: RecordFormat::Mp4H264.to_wire_i32(),
            width: 32,
            height: 32,
            fps: 30,
            bitrate_mbps: 4,
            enable_audio: 1,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            frame_slot_bytes: slot_bytes as u64,
            encoder_mode: RecordEncoderMode::Auto.to_wire_i32(),
            reserved: 0,
        };
        let (reply, enc_name, audio_name) = client
            .init(&init, &endpoints.shm_name, "mock.mp4", "trace-aud", "")
            .unwrap();
        assert_eq!(reply.ok, 1);
        assert_eq!(reply.audio_enabled, 1);
        assert_eq!(enc_name, "mock_av");
        assert_eq!(audio_name, "mock_aac");

        // 1. 通过 RecordEncodePipeWriter 发送 100ns PTS 音频帧（模拟 host 纯协议发送端）
        let mut pipe_bytes = Vec::new();
        let mut writer = RecordEncodePipeWriter::new(&mut pipe_bytes);
        let pcm = vec![0.125f32; 480 * 2];
        writer
            .send_audio_chunk(&pcm, 480, 2, samples_to_hns(480, 48_000))
            .unwrap();
        client.pipe.write_all(&pipe_bytes).unwrap();
        client.pipe.flush_buffers();
        let ack1 = RecAckWire::read_from(&mut client.pipe).unwrap();
        assert_eq!(ack1.ok, 1);

        // 2. 通过 RecordEncodeHostClient 发送样本索引 PTS 音频帧
        assert!(client.send_audio_chunk(&pcm, 480, 2, 960).unwrap());

        let (fin_ok, close_ok) = client.finalize().unwrap();
        assert!(fin_ok && close_ok);
        drop(client);
        assert_eq!(worker_thread.join().unwrap().unwrap(), 0);

        let guard = received.lock().unwrap();
        assert_eq!(guard.len(), 2);
        assert_eq!(guard[0], (100_000, 480, 2, REC_AUDIO_PTS_UNIT_100NS, 960));
        assert_eq!(guard[1], (960, 480, 2, REC_AUDIO_PTS_UNIT_SAMPLES, 960));
    }

    #[test]
    fn record_session_and_pipe_channel_duplex_consumes_acks_with_serve_stream() {
        use std::sync::atomic::{AtomicU64, Ordering};
        use t3k_capture_record::{
            AudioCaptureOptions, AudioCaptureSource, AudioCaptureStatus, RecordEncodePipeChannel,
            RecordSessionConfig, RecordSessionCoordinator, SharedAudioChunkSink,
        };

        struct DuplexIo<R: Read, W: Write> {
            r: R,
            w: W,
        }
        impl<R: Read, W: Write> Read for DuplexIo<R, W> {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.r.read(buf)
            }
        }
        impl<R: Read, W: Write> Write for DuplexIo<R, W> {
            fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
                self.w.write(buf)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                self.w.flush()
            }
        }

        struct MockPcmSource {
            blocks_remaining: Arc<AtomicU64>,
        }
        impl AudioCaptureSource for MockPcmSource {
            fn start_capture(&mut self, _options: AudioCaptureOptions) -> bool {
                true
            }
            fn stop_capture(&mut self) {}
            fn set_paused(&self, _paused: bool) {}
            fn reset_and_resume_for_sync_start(&self) {}
            fn set_volumes(&self, _system_volume: f32, _microphone_volume: f32) {}
            fn set_system_muted(&self, _muted: bool) {}
            fn set_microphone_muted(&self, _muted: bool) {}
            fn read_frames(&self, frame_count: usize, output: &mut Vec<f32>) -> bool {
                let prev = self.blocks_remaining.load(Ordering::Acquire);
                if prev == 0 {
                    return false;
                }
                self.blocks_remaining.fetch_sub(1, Ordering::AcqRel);
                output.clear();
                output.resize(frame_count * 2, 0.35f32);
                true
            }
            fn status(&self) -> AudioCaptureStatus {
                AudioCaptureStatus {
                    system_audio_active: true,
                    system_peak: 0.35,
                    mixed_peak: 0.35,
                    ..AudioCaptureStatus::default()
                }
            }
        }

        struct CaptureBackend {
            received_chunks: Arc<Mutex<Vec<(i64, i32, f32)>>>,
        }
        impl RecordEncoderBackend for CaptureBackend {
            fn encode_video_frame(
                &mut self,
                _shm_pixels: &[u8],
                _frame: &RecVideoFrameWire,
            ) -> Result<(), String> {
                Ok(())
            }
            fn encode_audio_chunk(
                &mut self,
                pcm: &[f32],
                chunk: &RecAudioChunkWire,
            ) -> Result<(), String> {
                self.received_chunks
                    .lock()
                    .unwrap()
                    .push((chunk.pts, chunk.nb_samples, pcm[0]));
                Ok(())
            }
            fn finalize(&mut self) -> Result<bool, String> {
                Ok(true)
            }
            fn abort(&mut self) {}
        }
        struct CaptureFactory {
            received_chunks: Arc<Mutex<Vec<(i64, i32, f32)>>>,
        }
        impl RecordEncoderFactory for CaptureFactory {
            fn create_session(
                &self,
                _params: &RecordInitParams,
                _on_probe_codec: &mut dyn FnMut(&str),
            ) -> Result<(Box<dyn RecordEncoderBackend>, RecordInitOutcome), String> {
                Ok((
                    Box::new(CaptureBackend {
                        received_chunks: Arc::clone(&self.received_chunks),
                    }),
                    RecordInitOutcome {
                        encoder_name: "mock_duplex".to_string(),
                        hardware_encoder: false,
                        audio_enabled: true,
                        audio_encoder_name: "mock_aac".to_string(),
                        audio_frame_samples: 480,
                    },
                ))
            }
        }

        let ns = RuntimeNamespace::from_lookup(|_| None);
        let endpoints =
            IsolatedWorkerEndpoints::for_current_session(&ns, "rec_duplex_session").unwrap();
        let (slot_bytes, _) = compute_shm_layout_with_probe_slot(32, 32).unwrap();
        let _host_shm =
            SharedFrameRegion::create(&endpoints.shm_name, &endpoints.sddl, slot_bytes).unwrap();

        let (host_read, worker_write) = std::io::pipe().unwrap();
        let (worker_read, host_write) = std::io::pipe().unwrap();
        let mut worker_stream = DuplexIo {
            r: worker_read,
            w: worker_write,
        };

        let received_chunks = Arc::new(Mutex::new(Vec::new()));
        let factory = Arc::new(CaptureFactory {
            received_chunks: Arc::clone(&received_chunks),
        });
        let worker_thread = std::thread::spawn(move || {
            let cli = WorkerCliArgs {
                mode: WorkerMode::RecordEncode,
                pipe_name: None,
                parent_pid: None,
                job_file: None,
                cancel_event_name: None,
                idle_seconds: None,
                trace_id: None,
                namespace: None,
            };
            let ctx = crate::build_worker_context(cli);
            let handler = RecordEncodeHandler::new(factory);
            handler.serve_stream(&mut worker_stream, &ctx)
        });

        let mut channel = RecordEncodePipeChannel::new(host_read, host_write);
        let init = RecInitWire {
            format: RecordFormat::Mp4H264.to_wire_i32(),
            width: 32,
            height: 32,
            fps: 30,
            bitrate_mbps: 4,
            enable_audio: 1,
            audio_sample_rate: 48_000,
            audio_channels: 2,
            frame_slot_bytes: slot_bytes as u64,
            encoder_mode: RecordEncoderMode::Auto.to_wire_i32(),
            reserved: 0,
        };
        let (reply, enc_name, _) = channel
            .send_init(&init, &endpoints.shm_name, "duplex.mp4", "trace-duplex", "")
            .unwrap();
        assert_eq!(reply.ok, 1);
        assert_eq!(enc_name, "mock_duplex");

        let shared_ch = Arc::new(Mutex::new(channel));
        let blocks_left = Arc::new(AtomicU64::new(4));
        let mut coordinator = RecordSessionCoordinator::with_capture_source(Box::new(MockPcmSource {
            blocks_remaining: Arc::clone(&blocks_left),
        }));
        let cfg = RecordSessionConfig {
            session_id: "duplex_sess".to_string(),
            audio_options: AudioCaptureOptions {
                system_audio: true,
                microphone: false,
                ..AudioCaptureOptions::default()
            },
            sample_rate: 48_000,
            channels: 2,
            chunk_frame_samples: 480,
            start_paused: false,
        };
        let started = coordinator.start(
            cfg,
            Box::new(SharedAudioChunkSink(Arc::clone(&shared_ch))),
            None,
        );
        assert!(started);

        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while blocks_left.load(Ordering::Acquire) > 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(25));
        coordinator.stop();

        let (fin_ok, close_ok, written, acks) = {
            let mut g = shared_ch.lock().unwrap();
            let (f, c) = g.send_finalize().unwrap();
            (f, c, g.chunks_written(), g.acks_consumed())
        };
        assert!(fin_ok && close_ok);
        assert_eq!(written, 4);
        assert_eq!(acks, 5); // 4 个 AudioChunk ACK + 1 个 Finalize ACK

        let summary = worker_thread.join().unwrap().unwrap();
        assert_eq!(summary.audio_chunks_encoded, 4);
        assert_eq!(summary.audio_samples_encoded, 4 * 480);

        let guard = received_chunks.lock().unwrap();
        assert_eq!(guard.len(), 4);
        assert_eq!(guard[0], (0, 480, 0.35));
        assert_eq!(guard[1], (100_000, 480, 0.35));
        assert_eq!(guard[2], (200_000, 480, 0.35));
        assert_eq!(guard[3], (300_000, 480, 0.35));
    }

    #[test]
    fn record_init_exceeding_6000ms_triggers_soft_encoder_fallback() {
        use t3k_capture_record::resolve_encoder_init_with_timeout_budget;

        assert_eq!(TOTAL_HW_PROBE_BUDGET_MS, 4_500);
        assert_eq!(REC_INIT_TIMEOUT_MS, 6_000);

        let (chosen, timed_out) = resolve_encoder_init_with_timeout_budget(
            35,
            || {
                std::thread::sleep(Duration::from_millis(160));
                Ok::<_, String>("hevc_amf".to_string())
            },
            || "libx264".to_string(),
        );
        assert!(timed_out);
        assert_eq!(chosen, "libx264");
    }

    #[test]
    fn dual_track_factory_probe_budget_skips_hardware_candidates_to_software() {
        struct DummySoftBackend;
        impl RecordEncoderBackend for DummySoftBackend {
            fn encode_video_frame(
                &mut self,
                _shm_pixels: &[u8],
                _frame: &RecVideoFrameWire,
            ) -> Result<(), String> {
                Ok(())
            }
            fn encode_audio_chunk(
                &mut self,
                _interleaved_f32_pcm: &[f32],
                _chunk: &RecAudioChunkWire,
            ) -> Result<(), String> {
                Ok(())
            }
            fn finalize(&mut self) -> Result<bool, String> {
                Ok(true)
            }
            fn abort(&mut self) {}
        }

        let mut probed: Vec<String> = Vec::new();
        let plan = ["h264_mf_d3d11", "h264_nvenc", "hevc_qsv", "libx264"];

        let res = DualTrackRecordEncoderFactory::select_and_open_candidate_with_budget(
            RecordEncoderMode::Auto,
            &plan,
            25,  // hw_probe_budget_ms 较短以触发探测预算超限
            45,  // init_timeout_ms
            || {
                std::thread::sleep(Duration::from_millis(110));
                true
            },
            |cand, mf_probe_opt| {
                probed.push(cand.to_string());
                assert!(mf_probe_opt.is_none(), "探测超时后 mf_probe 必须放弃结果");
                if cand == "libx264" {
                    Some((
                        Box::new(DummySoftBackend) as Box<dyn RecordEncoderBackend>,
                        RecordInitOutcome {
                            encoder_name: "libx264".to_string(),
                            hardware_encoder: false,
                            audio_enabled: false,
                            audio_encoder_name: String::new(),
                            audio_frame_samples: MF_DEFAULT_AUDIO_FRAME_SAMPLES,
                        },
                    ))
                } else {
                    None
                }
            },
        );
        let (_backend, outcome) = res.expect("超预算后应成功降级至 libx264");
        assert_eq!(outcome.encoder_name, "libx264");
        assert!(!outcome.hardware_encoder);
        // 所有硬件候选均应被预算熔断跳过，仅实际打开软编 libx264
        assert_eq!(probed, vec!["libx264".to_string()]);
    }
}
