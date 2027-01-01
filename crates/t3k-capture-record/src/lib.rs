//! `t3k-capture-record` — Tools3000 纯 Rust 2024 GPU 硬编录屏、原生 Media Foundation D3D11、
//! 安全 SWS 动态绑定、48kHz 音频 DSP、轻量 GIF 编码与演播室时间轴/崩溃恢复引擎。
//!
//! 核心红线：
//! - 零 OpenCV、零静态链接 FFmpeg/ONNX、冷启动 0 预载 MF/D3D11/DXGI DLL；
//! - 固化 `#536` 双轨选卡、诚实硬编标志、双显卡 `BindFlags = 0`、`Finalize()` 后禁止 `Flush()`、
//!   前置 `MFT_ENUM_FLAG_HARDWARE` + 后置 `IMFSinkWriterEx::GetTransformForStream` 双重校验与持久化黑名单；
//! - 固化 `#556` `394x64` 极扁分辨率 `AlignedSwsBuffer` 类型级防写穿、防反转 `safe_clamp`、
//!   `StudioSessionStore` 毒丸崩溃 2 次隔离且 100% 保留原片 MP4 与 `StudioRenderRecoveryPolicy` 三级退避。

pub mod app_volume;
pub mod audio_dsp;
pub mod constants;
#[cfg(feature = "full")]
pub mod cursor_gif;
pub mod encoder_policy;
pub mod ffmpeg_ffi;
#[cfg(feature = "full")]
pub mod mf_d3d11;
pub mod module;
pub mod record_session;
pub mod recording_env_guard;
#[cfg(feature = "full")]
pub mod studio_audio_player;
#[cfg(feature = "full")]
pub mod studio_backdrop_catalog;
#[cfg(feature = "full")]
pub mod studio_recovery;
#[cfg(feature = "full")]
pub mod studio_session;
#[cfg(feature = "full")]
pub mod studio_timeline;
pub mod wasapi_capture;
pub mod worker_protocol;

pub use app_volume::{
    AppVolumeActionKind, AppVolumeController, AppVolumeFeedbackCallback, AppVolumeResult,
    DEFAULT_APP_VOLUME_STEP_PERCENT, SystemMasterVolumeResult, clamp_volume_percent,
    compute_adjusted_state, extract_executable_name_lower, format_feedback_text,
    format_friendly_app_name, is_generic_host_process_lower, is_shell_or_internal_skip_class,
    matches_target_app_process, normalize_executable_path, percent_to_scalar, scalar_to_percent,
};
pub use audio_dsp::{AudioMixerMeterSnapshot, DualTrackAudioMixer, VoiceEnhancer, soft_limit_sample};
#[cfg(feature = "full")]
pub use cursor_gif::{
    CaptureRegionRect, ClickRippleEvent, CursorOverlay, CursorOverlayPatch, GifPaletteOptimizer,
    LightweightGifEncoder, QuantizedGifFrame, calculate_click_zoom_scale, encode_frames_to_gif89a,
    fast_distance,
};
pub use encoder_policy::{
    BlockedCodecEntry, EncoderCapabilityItem, GpuProbeIdentity, GpuVendor, PreferredCodecEntry,
    RecordEncoderMode, RecordEncoderProbeCache, RecordFormat, RecordingCapabilitiesReport,
    RecordingEncoderCapabilityReport, RecordingGpuProbeReport, TargetArch, TimedBudgetOutcome,
    WindowCaptureBackendKind, assemble_honest_encoder_capability_report,
    build_dual_track_encoder_candidate_plan, build_dual_track_encoder_candidate_plan_for_arch,
    current_unix_epoch_seconds, detect_primary_gpu_identity, is_arch_incompatible_codec,
    is_capturable_window_filter_allowed, is_codec_format_downgraded,
    is_hardware_encoder_codec_name, is_native_d3d11_mf_codec, is_vendor_specific_mismatch,
    join_csv_tokens, probe_full_recording_capabilities, probe_primary_gpu_identity_uncached,
    probe_recording_encoder_capabilities, probe_recording_encoder_capabilities_with_budget,
    resolve_actual_hardware_encoder_flag, resolve_encoder_init_with_default_timeout,
    resolve_encoder_init_with_timeout_budget, run_with_timeout_budget,
    select_window_capture_backend, split_csv_tokens,
};
pub use ffmpeg_ffi::{
    AV_HWDEVICE_TYPE_D3D11VA, AvChannelLayout, AvPixelFormat, AvRational,
    FFMPEG_ENCODE_MUX_AVCODEC_MAJOR, FFMPEG_ENCODE_MUX_AVFORMAT_MAJOR,
    FFMPEG_ENCODE_MUX_AVUTIL_MAJOR, FFMPEG_ENCODE_MUX_REQUIRED_SYMBOLS,
    FFMPEG_ENCODE_MUX_SWRESAMPLE_MAJOR, FFMPEG_ENCODE_MUX_SWSCALE_MAJOR, FfmpegAvailability,
    FfmpegCodecProbeResult, FfmpegDynamicApi, FfmpegSymbolAudit, SWS_BICUBIC, SWS_BILINEAR,
    probe_dynamic_ffmpeg_codecs, verify_encode_mux_abi_generation,
};
#[cfg(feature = "full")]
pub use ffmpeg_ffi::{
    SafeSwsBufferAudit, SafeSwsScaler, audit_sws_prepared_view,
    safe_fallback_scale_packed_bgra_or_bgr, stage_packed_source_into_aligned,
};
#[cfg(feature = "full")]
pub use mf_d3d11::{
    MfD3d11Encoder, MfD3d11EncoderConfig, MfD3d11InitInfo, MfFinalizeContractOps,
    MfHardwareEncoderProbeResult, MfPixelFormat, MfTransformAuditInput, MfVideoCodec,
    build_video_processor_bgra_texture_desc, convert_bgr_to_nv12_bt709,
    execute_finalize_contract_no_flush_after_finalize, is_microsoft_software_video_mft_name,
    probe_mf_d3d11_hardware_encoders, validate_video_processor_bgra_desc,
    verify_sink_writer_transform_is_real_hardware,
};
pub use module::{
    CaptureRecordFeatureModule, RecordScopeMode, RecordState, RecordingOverlayStartHook,
    RecordingSettings, RecordingUpdateHooks, register_recording_update_hooks_for_config,
    register_start_overlay_hook_for_config,
};
pub use record_session::{
    AudioCaptureSource, NullAudioChunkSink, REC_AUDIO_PTS_UNIT_100NS,
    REC_AUDIO_PTS_UNIT_SAMPLES, RecAudioChunkSink, RecordEncodeDuplexChannel,
    RecordEncodePipeChannel, RecordEncodePipeWriter, RecordSessionConfig, RecordSessionCoordinator,
    RecordSessionMeterCallback, RecordSessionStatus, SharedAudioChunkSink, hns_to_samples,
    samples_to_hns,
};
pub use recording_env_guard::{
    APPBAR_STATE_AUTOHIDE, EnvShowWindowCmd, EnvWindowZOrder, NoopRecordingEnvOps,
    RecordingEnvOps, RecordingEnvironmentGuard,
};
#[cfg(feature = "full")]
pub use studio_audio_player::{
    PcmStreamBuffer, StudioAudioPlayer, SyncDecision, evaluate_sync_transition,
};
#[cfg(feature = "full")]
pub use studio_backdrop_catalog::{
    BACKDROP_CAT_DARK, BACKDROP_CAT_LIGHT, BACKDROP_CAT_MESH, BACKDROP_CAT_NONE,
    BACKDROP_CAT_SCENE, STUDIO_BACKDROP_PRESETS, StudioBackdropPreset, StudioMeshBackdropSpec,
    StudioMeshLightOrb, find_studio_backdrop_preset, normalize_studio_backdrop_key,
    render_studio_mesh_backdrop_bgra, resolve_studio_backdrop_preset, studio_backdrop_matches_tab,
};
pub use wasapi_capture::{
    AudioCaptureOptions, AudioCaptureStatus, AudioDeviceInfo, LinearAudioResampler,
    WASAPI_MIX_BLOCK_FRAMES, WASAPI_OUTPUT_CHANNELS, WASAPI_OUTPUT_SAMPLE_RATE, WasapiAudioCapture,
    WasapiSampleKind, classify_wave_format_fields, compute_pcm_rms, enumerate_audio_devices,
};
#[cfg(feature = "full")]
pub use studio_recovery::{
    StudioEndDrawDecision, StudioPreviewCanvasDimensions, StudioRenderRecoveryPolicy,
    StudioRenderTargetBackend, StudioRenderTargetFallbackPlan, compute_safe_preview_canvas_size,
    evaluate_end_draw_failure, evaluate_render_target_creation_failure, hresult_succeeded,
    is_device_lost_render_error, is_recoverable_render_error,
    should_abort_studio_on_render_failure, should_bypass_in_canvas_close_confirm,
    should_prefer_software_after_end_draw_failure,
};
#[cfg(feature = "full")]
pub use studio_session::{
    RecoveryStabilityTracker, StudioRecoveryGateDecision, StudioRecoveryGateResult,
    StudioRecoverySession, StudioSessionStore,
};
#[cfg(feature = "full")]
pub use studio_timeline::{
    AntiTopCropTier, CriticallyDampedSpring1D, OneEuroFilter1D, StudioAnnotationItem,
    StudioAnnotationKind, StudioAspectRatio, StudioCameraFrameState, StudioCaptionSegment,
    StudioClickEffectStyle, StudioClickEvent, StudioCursorKind, StudioCursorSample,
    StudioCutSegment, StudioEvaluatedFrame, StudioExportFormat, StudioExportOptions,
    StudioExportQuality, StudioExportResolution, StudioFocusEvent, StudioFrameShellLayout,
    StudioRenderConfig, StudioTimelineAnalyzer, StudioTimelineData, StudioVideoClip,
    StudioWatermarkConfig, StudioWaveformEnvelopeConfig, StudioWindowChangeEvent, StudioZoomMode,
    StudioZoomPreset, StudioZoomSegment, compose_studio_frame_safe, estimate_export_size_bytes,
    resolve_anti_top_crop_center_y, resolve_export_dimensions, resolve_output_canvas_size,
    resolve_safe_annotation_pixel_rect, resolve_safe_frame_shell_layout,
    resolve_safe_studio_crop_rect, safe_clamp_f32, safe_clamp_f64, safe_clamp_i32,
};
pub use worker_protocol::{
    ExportProgressPacket, ExportProgressState, MediaProbeRequest, MediaProbeResult,
    MediaProbeThumbnail, ProtocolError, RecAckWire, RecAudioChunkWire, RecCmdHeader, RecCommand,
    RecInitReplyWire, RecInitWire, RecProbeStatusSlot, RecVideoFrameWire, RecWirePixelFormat,
    StagedShmVideoFrame, compute_shm_layout_with_probe_slot, read_ipc_string, write_ipc_string,
};
#[cfg(feature = "full")]
pub use worker_protocol::StudioExportJobPayload;
