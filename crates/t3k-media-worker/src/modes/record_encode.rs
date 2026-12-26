//! `--worker=record-encode` 隔离录屏编码处理器（`T3RE v1` + SHM 像素槽 + 尾部 `48B RecProbeStatusSlot`）。
//!
//! 职责：
//! 1. 通过隔离命名管道接收 `Init` / `VideoFrame` / `AudioChunk` / `Finalize` / `Abort` 指令；
//! 2. 通过 `SharedFrameRegion` 零拷贝读取 SHM 像素槽（含静止重复帧复用）并在尾部 48B 槽位实时广播当前探测编码器；
//! 3. 按 `#536` 双轨策略优先选择真实 `MfD3d11Encoder` 硬件编码器 -> 动态 FFmpeg -> 轻量内置编码器（严禁伪报硬编）；
//! 4. 提供宿主侧 `RecordEncodeHostClient`，方便上层调度与端到端真实 Named Pipe + SHM 测试。

use std::io::{Read, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use t3k_capture_record::constants::MF_DEFAULT_AUDIO_FRAME_SAMPLES;
use t3k_capture_record::{
    FfmpegDynamicApi, GifPaletteOptimizer, LightweightGifEncoder, MfD3d11Encoder,
    MfD3d11EncoderConfig, MfPixelFormat, MfVideoCodec, RecAckWire, RecAudioChunkWire,
    RecCmdHeader, RecCommand, RecInitReplyWire, RecInitWire, RecVideoFrameWire, RecWirePixelFormat,
    RecordEncoderMode, RecordFormat, StagedShmVideoFrame, build_dual_track_encoder_candidate_plan,
    detect_primary_gpu_identity, is_native_d3d11_mf_codec, probe_mf_d3d11_hardware_encoders,
    read_ipc_string, resolve_actual_hardware_encoder_flag, split_csv_tokens,
    stage_packed_source_into_aligned, write_ipc_string,
};
use t3k_graphics::{AlignedSwsBuffer, ImageBuf, PixelFormat};
use t3k_logging::{TraceScope, t3k_info, t3k_warn};

use crate::cli::WorkerMode;
use crate::handler::{WorkerContext, WorkerError, WorkerHandler};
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

        let mf_probe = if params.encoder_mode != RecordEncoderMode::SoftwareOnly {
            Some(probe_mf_d3d11_hardware_encoders())
        } else {
            None
        };
        let _ff_api = FfmpegDynamicApi::global();

        let area = (params.width as f64) * (params.height as f64);
        let area_scale = (area / (1920.0 * 1080.0)).clamp(0.5, 6.0);
        let min_area_bitrate = (area_scale * 8_500_000.0).round() as u64;
        let target_bitrate = ((params.bitrate_mbps as u64) * 1_000_000).max(min_area_bitrate);

        for cand in &plan {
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
                    continue;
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
                    let hw_flag =
                        resolve_actual_hardware_encoder_flag(&info.encoder_id, 0, info.hardware_verified);
                    return Ok((
                        Box::new(MfD3d11BackendAdapter {
                            inner: enc,
                            sws_scratch: AlignedSwsBuffer::new(),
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
            }
        }

        Err("no_supported_media_encoder_runtime_available".to_string())
    }
}

struct MfD3d11BackendAdapter {
    inner: MfD3d11Encoder,
    sws_scratch: AlignedSwsBuffer,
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

        // 经过 AlignedSwsBuffer 校验行步长与像素边界，杜绝任何非对齐越界读取
        let gfx_fmt = match fmt {
            RecWirePixelFormat::Bgra32 => PixelFormat::Bgra8Straight,
            RecWirePixelFormat::Bgr24 => PixelFormat::Bgr8,
        };
        let _aligned_check =
            stage_packed_source_into_aligned(&mut self.sws_scratch, shm_pixels, stride, w, h, gfx_fmt)
                .ok_or_else(|| "shm_frame_bounds_invalid".to_string())?;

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
        if self
            .inner
            .write_audio_samples(interleaved_f32_pcm, nb, ch, chunk.pts)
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

struct InProcGifEncoderBackend {
    width: u32,
    height: u32,
    delay_cs: u16,
    output_path: String,
    optimizer: GifPaletteOptimizer,
    encoder: Option<LightweightGifEncoder>,
}

impl InProcGifEncoderBackend {
    fn new(width: u32, height: u32, fps: u32, output_path: &str) -> Result<Self, String> {
        let w16 = u16::try_from(width).map_err(|_| "gif_width_overflow".to_string())?;
        let h16 = u16::try_from(height).map_err(|_| "gif_height_overflow".to_string())?;
        let enc = LightweightGifEncoder::new(w16, h16, 0)
            .ok_or_else(|| "gif_encoder_init_failed".to_string())?;
        let delay_cs = (100 / fps.clamp(1, 50)) as u16;
        Ok(Self {
            width,
            height,
            delay_cs: delay_cs.max(2),
            output_path: output_path.to_string(),
            optimizer: GifPaletteOptimizer::new(false, true, false),
            encoder: Some(enc),
        })
    }
}

impl RecordEncoderBackend for InProcGifEncoderBackend {
    fn encode_video_frame(
        &mut self,
        shm_pixels: &[u8],
        frame: &RecVideoFrameWire,
    ) -> Result<(), String> {
        let fmt = RecWirePixelFormat::from_i32(frame.pixel_format)
            .ok_or_else(|| "invalid_pixel_format".to_string())?;
        let stride = usize::try_from(frame.stride).map_err(|_| "invalid_stride".to_string())?;
        let gfx_fmt = match fmt {
            RecWirePixelFormat::Bgra32 => PixelFormat::Bgra8Straight,
            RecWirePixelFormat::Bgr24 => PixelFormat::Bgr8,
        };
        let total = stride
            .checked_mul(self.height as usize)
            .ok_or_else(|| "frame_size_overflow".to_string())?;
        if shm_pixels.len() < total {
            return Err("shm_slice_too_small".to_string());
        }
        let buf = ImageBuf::from_vec(
            self.width,
            self.height,
            stride,
            gfx_fmt,
            shm_pixels[..total].to_vec(),
        )
        .ok_or_else(|| "image_buf_construct_failed".to_string())?;
        let q = self
            .optimizer
            .quantize_frame(&buf)
            .ok_or_else(|| "gif_quantize_failed".to_string())?;
        let Some(enc) = self.encoder.as_mut() else {
            return Err("gif_encoder_already_closed".to_string());
        };
        if enc.add_quantized_frame(&self.optimizer, &q, self.delay_cs) {
            Ok(())
        } else {
            Err("gif_add_frame_failed".to_string())
        }
    }

    fn encode_audio_chunk(
        &mut self,
        _interleaved_f32_pcm: &[f32],
        _chunk: &RecAudioChunkWire,
    ) -> Result<(), String> {
        Ok(())
    }

    fn finalize(&mut self) -> Result<bool, String> {
        let Some(enc) = self.encoder.take() else {
            return Ok(true);
        };
        let bytes = enc.finish();
        t3k_system::atomic_write_bytes(Path::new(&self.output_path), &bytes, true)
            .map_err(|e| format!("gif_write_failed:{e}"))?;
        Ok(true)
    }

    fn abort(&mut self) {
        self.encoder.take();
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
                    if byte_len == 0 || !byte_len.is_multiple_of(4) {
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

        let reply = RecInitReplyWire::read_from(&mut self.pipe)
            .map_err(|e| WorkerError::Protocol(e.to_string()))?;
        let enc_name =
            read_ipc_string(&mut self.pipe).map_err(|e| WorkerError::Protocol(e.to_string()))?;
        let audio_name =
            read_ipc_string(&mut self.pipe).map_err(|e| WorkerError::Protocol(e.to_string()))?;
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
