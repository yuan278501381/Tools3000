//! `t3k-capture-record` 全面防回退单元测试套件。
//!
//! 覆盖验收标准全部红线：
//! 1. `#536` 双轨选卡（x64 vs ARM64、`qsv` 仅 x64、`nvenc`/`amf` 含 ARM64、DXGI 厂商剪枝）；
//! 2. `#536` 诚实硬编标志（严禁 `h264_mf`/`hevc_mf` `mf_pass >= 1` 伪报 `hardware_encoder = true`）；
//! 3. `#536` 双显卡 `BindFlags = 0`、`Finalize()` 后禁止 `Flush()`、双重 MFT 校验与持久化黑名单；
//! 4. `#556` `394x64` 极扁安全 SWS 缓冲（64B 首址 + 64B 行对齐 + `>=128B` 清零安全垫）；
//! 5. `#556` 演播室时间轴极扁分辨率 (`rows < 48` / `w < 64`) 零 `clamp(min > max)` 崩溃；
//! 6. `#556` `StudioSessionStore` 毒丸崩溃 2 次熔断隔离至 `quarantine/` 且 100% 保留原始 MP4 + `4000ms` 稳态复位；
//! 7. `StudioRenderRecoveryPolicy` 三级退避（1次重建 -> 2次软件 D2D -> 3次熔断旁路弹窗保留原片）；
//! 8. `T3RE v1` + `48B RecProbeStatusSlot` 二进制往返与静止重复帧零拷贝复用；
//! 9. 48kHz DSP 限幅、双轨混音独立静音、CursorOverlay 补丁恢复与 GIF89a 256 色量化/编码；
//! 10. `CaptureRecordFeatureModule` `FaultDomain::OnDemandMediaWorker` 约束与 6 条 `recording.*` RPC 路由。

#![cfg(feature = "full")]

use std::io::Cursor;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::json;
use t3k_capture_record::constants::{
    HRESULT_D2DERR_RECREATE_TARGET, MF_D3D11_H264_ENCODER_ID, MF_D3D11_HEVC_ENCODER_ID,
    REC_PROBE_STATUS_SLOT_BYTES, STUDIO_RECOVERY_STABILITY_CONFIRM_DELAY_MS, VOICE_LIMITER_CEILING,
};
use t3k_capture_record::*;
use t3k_extension_sdk::{ActivationPolicy, FaultDomain, FeatureModule, ModuleRegistry, RpcRequest};
use t3k_graphics::{AlignedSwsBuffer, ImageBuf, PixelFormat, SWS_ROW_ALIGNMENT, SWS_TAIL_PADDING_BYTES};
use windows::Win32::Graphics::Direct3D11::D3D11_BIND_SHADER_RESOURCE;

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("t3k_rec_test_{tag}_{}_{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

// ── 1. #536 双轨选卡、诚实硬编标志、黑名单与能力报告 ──────────────────────────

#[test]
fn issue_536_dual_track_candidate_ordering_and_arch_pruning() {
    // NVIDIA x64: 剪枝 amf/qsv，保留 nvenc -> h264_d3d11_mf -> h264_mf -> 软编
    let nv_x64 = build_dual_track_encoder_candidate_plan_for_arch(
        RecordFormat::Mp4H264,
        1920,
        1080,
        RecordEncoderMode::Auto,
        GpuVendor::Nvidia,
        &[],
        TargetArch::X64,
    );
    assert_eq!(
        nv_x64,
        vec![
            "h264_nvenc",
            "h264_d3d11_mf",
            "h264_mf",
            "libx264",
            "libopenh264",
            "mpeg4"
        ]
    );

    // Intel x64 允许 qsv，但 Intel ARM64 必须剪枝 qsv，仍保留纯原生 D3D11 MF
    let intel_x64 = build_dual_track_encoder_candidate_plan_for_arch(
        RecordFormat::Mp4H264,
        1920,
        1080,
        RecordEncoderMode::Auto,
        GpuVendor::Intel,
        &[],
        TargetArch::X64,
    );
    assert!(intel_x64.iter().any(|c| c == "h264_qsv"));

    let intel_arm64 = build_dual_track_encoder_candidate_plan_for_arch(
        RecordFormat::Mp4H264,
        1920,
        1080,
        RecordEncoderMode::Auto,
        GpuVendor::Intel,
        &[],
        TargetArch::Arm64,
    );
    assert!(!intel_arm64.iter().any(|c| c.contains("_qsv")));
    assert_eq!(intel_arm64[0], MF_D3D11_H264_ENCODER_ID);

    // ARM64 上 nvenc 与 amf 允许保留（全架构含 ARM64）
    let amd_arm64 = build_dual_track_encoder_candidate_plan_for_arch(
        RecordFormat::Mp4H265,
        3840,
        2160,
        RecordEncoderMode::Auto,
        GpuVendor::Amd,
        &[],
        TargetArch::Arm64,
    );
    assert_eq!(amd_arm64[0], "hevc_amf");
    assert_eq!(amd_arm64[1], MF_D3D11_HEVC_ENCODER_ID);

    // 4K H.264 会自动追加 hevc_d3d11_mf / hevc_mf 提质候选
    let uhd_h264 = build_dual_track_encoder_candidate_plan_for_arch(
        RecordFormat::Mp4H264,
        3840,
        2160,
        RecordEncoderMode::Auto,
        GpuVendor::Nvidia,
        &[],
        TargetArch::X64,
    );
    assert!(uhd_h264.iter().any(|c| c == MF_D3D11_HEVC_ENCODER_ID));
    assert!(uhd_h264.iter().any(|c| c == "hevc_mf"));
}

#[test]
fn issue_536_honest_hardware_encoder_flag_never_fakes_mf_software_fallback() {
    // 独立硬编恒为 true
    assert!(resolve_actual_hardware_encoder_flag("h264_nvenc", 0, false));
    assert!(resolve_actual_hardware_encoder_flag("hevc_amf", 0, false));
    assert!(resolve_actual_hardware_encoder_flag("h264_qsv", 0, false));

    // 纯原生 D3D11 MF 仅在经过双重验证时为 true
    assert!(resolve_actual_hardware_encoder_flag(MF_D3D11_H264_ENCODER_ID, 0, true));
    assert!(!resolve_actual_hardware_encoder_flag(MF_D3D11_H264_ENCODER_ID, 0, false));

    // 红线：FFmpeg h264_mf / hevc_mf 在软件回退通道 (mf_pass >= 1) 严禁伪报 true！
    assert!(!resolve_actual_hardware_encoder_flag("h264_mf", 1, true));
    assert!(!resolve_actual_hardware_encoder_flag("hevc_mf", 2, true));
    assert!(!resolve_actual_hardware_encoder_flag("h264_mf", 0, false));
    assert!(resolve_actual_hardware_encoder_flag("h264_mf", 0, true));

    // 纯软件编码恒为 false
    assert!(!resolve_actual_hardware_encoder_flag("libx264", 0, true));
    assert!(!resolve_actual_hardware_encoder_flag("mpeg4", 0, true));
}

#[test]
fn issue_536_probe_slot_crash_blacklist_persists_and_skips_codec() {
    let dir = unique_temp_dir("enc_blacklist");
    let cache_path = dir.join("record_encoder_cache.json");
    let cache = RecordEncoderProbeCache::with_path(&cache_path);

    let mut shm = vec![0u8; 64 * 1024 + REC_PROBE_STATUS_SLOT_BYTES];
    assert!(RecProbeStatusSlot::write_into_shm_tail(&mut shm, "h264_nvenc"));
    let slot = RecProbeStatusSlot::read_from_shm_tail(&shm).expect("read tail slot");
    assert_eq!(slot.read_active_codec(), "h264_nvenc");

    let crashed = cache.record_crash_from_probe_slot("v10de_d2684_drv1_os26100", &slot, "worker_crash_av", 1_700_000_000);
    assert_eq!(crashed.as_deref(), Some("h264_nvenc"));

    // 重新从磁盘加载，验证永久熔断持久化生效（即便远超 7 天也永久避让崩溃编码器）
    let reloaded = RecordEncoderProbeCache::with_path(&cache_path);
    let blocked = reloaded.get_blocked_codecs("v10de_d2684_drv1_os26100", 1_900_000_000);
    assert_eq!(blocked, vec!["h264_nvenc".to_string()]);

    let plan = build_dual_track_encoder_candidate_plan_for_arch(
        RecordFormat::Mp4H264,
        1920,
        1080,
        RecordEncoderMode::Auto,
        GpuVendor::Nvidia,
        &blocked,
        TargetArch::X64,
    );
    assert!(!plan.iter().any(|c| c == "h264_nvenc"));
    assert_eq!(plan[0], MF_D3D11_H264_ENCODER_ID);

    // 清空缓存后重新放行
    assert!(reloaded.clear_all());
    assert!(reloaded.get_blocked_codecs("v10de_d2684_drv1_os26100", 1_700_000_010).is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn issue_536_honest_capability_report_rejects_ffmpeg_mf_wrapper_as_discrete_hw() {
    let gpu = GpuProbeIdentity {
        vendor: GpuVendor::Nvidia,
        vendor_id: 0x10DE,
        device_id: 0x2684,
        adapter_name: "NVIDIA GeForce RTX 4090".to_string(),
        driver_version: 100,
        env_key: "v10de_d2684_drv64_os26100".to_string(),
        present_vendors: vec![GpuVendor::Nvidia],
    };
    // 即使 FFmpeg 返回了 h264_mf，也不得被伪报为独立硬编；无原生硬件 MFT 时 hardware_available 必须为 false
    let report = assemble_honest_encoder_capability_report(
        &gpu,
        false,
        false,
        vec![],
        &["h264_mf".to_string(), "h264_qsv".to_string()],
        &["libx264".to_string()],
        vec![],
        String::new(),
        TargetArch::X64,
    );
    assert!(!report.hardware_available);
    assert!(report.ffmpeg_hardware_codecs.is_empty());
    assert_eq!(report.preferred_backend, "libx264");
}

// ── 2. #536 MF D3D11 三大暗坑断言 ────────────────────────────────────────────

#[test]
fn issue_536_mf_d3d11_bind_flags_zero_finalize_no_flush_and_double_mft_audit() {
    // 暗坑 1：CreateVideoProcessorInputView 源 BGRA 纹理 BindFlags 必须为 0，绝禁 SRV
    let ok_desc = build_video_processor_bgra_texture_desc(1920, 1080);
    assert_eq!(ok_desc.BindFlags, 0);
    assert!(validate_video_processor_bgra_desc(&ok_desc).is_ok());

    let mut bad_desc = ok_desc;
    bad_desc.BindFlags = D3D11_BIND_SHADER_RESOURCE.0 as u32;
    assert_eq!(
        validate_video_processor_bgra_desc(&bad_desc),
        Err("forbidden_shader_resource_bind_flag_for_video_processor_input_view")
    );

    // 暗坑 2：Finalize() 成功后严禁再调用 IMFByteStream::Flush()
    struct MockFinalizeOps {
        finalize_should_fail: bool,
        finalize_calls: usize,
        flush_calls: usize,
        close_calls: usize,
        sink_released: bool,
        stream_released: bool,
    }
    impl MfFinalizeContractOps for MockFinalizeOps {
        fn sink_writer_finalize(&mut self) -> Result<(), i32> {
            self.finalize_calls += 1;
            if self.finalize_should_fail {
                Err(-1)
            } else {
                Ok(())
            }
        }
        fn release_sink_writer(&mut self) {
            self.sink_released = true;
        }
        fn byte_stream_flush(&mut self) -> Result<(), i32> {
            self.flush_calls += 1;
            Ok(())
        }
        fn byte_stream_close(&mut self) -> Result<(), i32> {
            self.close_calls += 1;
            Ok(())
        }
        fn release_byte_stream(&mut self) {
            self.stream_released = true;
        }
    }

    let mut ok_ops = MockFinalizeOps {
        finalize_should_fail: false,
        finalize_calls: 0,
        flush_calls: 0,
        close_calls: 0,
        sink_released: false,
        stream_released: false,
    };
    let (ok, close_ok) = execute_finalize_contract_no_flush_after_finalize(&mut ok_ops);
    assert!(ok && close_ok);
    assert_eq!(ok_ops.finalize_calls, 1);
    assert_eq!(ok_ops.flush_calls, 0, "Finalize() 后严禁再调 IMFByteStream::Flush()");
    assert!(ok_ops.sink_released && ok_ops.stream_released);

    // 暗坑 3：后置 IMFSinkWriterEx::GetTransformForStream 审计拒绝微软软件 MFT 伪装
    assert!(is_microsoft_software_video_mft_name("Microsoft H264 Video Encoder MFT"));
    assert!(is_microsoft_software_video_mft_name("Microsoft H.264 Video Encoder"));
    assert!(!is_microsoft_software_video_mft_name("NVIDIA H.264 Encoder MFT"));

    let fake_sw = MfTransformAuditInput {
        friendly_name: "Microsoft H264 Video Encoder MFT".to_string(),
        hardware_url: String::new(),
        d3d11_aware: true,
        async_mft: true,
    };
    assert!(verify_sink_writer_transform_is_real_hardware(&fake_sw).is_err());

    let real_hw = MfTransformAuditInput {
        friendly_name: "NVIDIA H.264 Encoder MFT".to_string(),
        hardware_url: "ven_10de".to_string(),
        d3d11_aware: true,
        async_mft: true,
    };
    assert!(verify_sink_writer_transform_is_real_hardware(&real_hw).is_ok());
}

// ── 3. #556 394x64 极扁安全 SWS 缓冲与时间轴边界防护 ──────────────────────────

#[test]
fn issue_556_ultra_flat_394x64_aligned_sws_buffer_prevents_heap_corruption() {
    // 394x64 BGR24 紧凑行宽为 1182 字节（非 16/32/64 对齐），历史上会引发 libswscale AVX2 堆损坏 0xc0000374
    let width = 394u32;
    let height = 64u32;
    let tight_row = (width as usize) * 3;
    assert_eq!(tight_row, 1182);

    let mut raw_bgr = vec![0u8; tight_row * (height as usize)];
    for (idx, b) in raw_bgr.iter_mut().enumerate() {
        *b = ((idx * 31) & 0xFF) as u8;
    }

    let mut src_scratch = AlignedSwsBuffer::new();
    let mut dst_scratch = AlignedSwsBuffer::new();
    let (scaled_bgra, src_audit, dst_audit) = safe_fallback_scale_packed_bgra_or_bgr(
        &mut src_scratch,
        &mut dst_scratch,
        &raw_bgr,
        tight_row,
        width,
        height,
        PixelFormat::Bgr8,
        width,
        height,
        PixelFormat::Bgra8Straight,
    )
    .expect("safe 394x64 scale must succeed");

    assert_eq!(src_audit.tight_row_bytes, 1182);
    assert_eq!(src_audit.aligned_stride, 1216);
    assert!(src_audit.base_ptr_aligned_64);
    assert!(src_audit.stride_aligned_64);
    assert!(src_audit.tail_padding_bytes >= SWS_TAIL_PADDING_BYTES);
    assert!(src_audit.tail_padding_all_zero);
    assert_eq!(src_audit.aligned_stride % SWS_ROW_ALIGNMENT, 0);

    assert!(dst_audit.base_ptr_aligned_64);
    assert!(dst_audit.stride_aligned_64);
    assert!(dst_audit.tail_padding_all_zero);
    assert_eq!(scaled_bgra.len(), (width as usize) * (height as usize) * 4);
}

#[test]
fn issue_556_studio_timeline_ultra_flat_rows_lt_48_and_w_lt_64_never_panics() {
    for &(w, h) in &[(394u32, 64u32), (400, 32), (48, 24), (32, 16), (60, 44)] {
        let mut tl = StudioTimelineData {
            source_width: w,
            source_height: h,
            fps: 30,
            duration_ms: 2000,
            click_events: vec![StudioClickEvent {
                pts_ms: 500,
                x: (w as f32) * 0.8,
                y: (h as f32) * 0.9,
                is_right: false,
            }],
            annotations: vec![StudioAnnotationItem {
                start_ms: 0,
                end_ms: 2000,
                x0: 0.9,
                y0: 0.8,
                x1: 0.1,
                y1: 0.2,
                ..StudioAnnotationItem::default()
            }],
            ..StudioTimelineData::default()
        };
        let cfg = StudioRenderConfig::default();
        tl.zoom_segments = StudioTimelineAnalyzer::build_auto_zoom_segments(&tl, 2.2, 0.8);
        let frames = StudioTimelineAnalyzer::bake_evaluated_frames(&tl, &cfg, 30);
        assert!(!frames.is_empty());

        let raw = ImageBuf::filled_bgra(w, h, PixelFormat::Bgra8Straight, [20, 120, 220, 255])
            .expect("create ultra-flat frame");
        let composed = compose_studio_frame_safe(&raw, &frames[0], &cfg, w, h, &tl.annotations)
            .expect("compose ultra-flat frame without panic");
        assert!(composed.width() >= 2 && composed.height() >= 2);
    }

    // 显式验证安全 clamp 反转输入不会 panic
    assert_eq!(safe_clamp_f32(5.0, 10.0, 2.0), 5.0);
    assert_eq!(safe_clamp_i32(100, 30, 10), 30);
}

// ── 4. #556 StudioSessionStore 毒丸崩溃 2 次熔断隔离 + 100% 保留原片 MP4 ───────

#[test]
fn issue_556_studio_session_poison_circuit_breaker_and_4000ms_stability_reset() {
    let dir = unique_temp_dir("studio_poison");
    let raw_mp4 = dir.join("important_recording.mp4");
    std::fs::write(&raw_mp4, b"FAKE_MP4_BYTES_MUST_NEVER_BE_DELETED").expect("write raw mp4");

    let store = StudioSessionStore::new(dir.join("studio_recovery"));
    let now = 1_750_000_000i64;
    let session = StudioRecoverySession {
        raw_video_path_utf8: raw_mp4.to_string_lossy().into_owned(),
        saved_at_epoch_sec: now,
        recorded_duration_sec: 12.5,
        ..StudioRecoverySession::default()
    };
    assert!(store.save_immediate(&session));

    // 第 1 次恢复尝试：放行，但在渲染前已把 attempt 原子写为 1
    let g1 = store.begin_recovery_attempt(now + 10, true);
    assert_eq!(g1.decision, StudioRecoveryGateDecision::ProceedRecovery);
    assert_eq!(g1.previous_attempt_count, 0);
    assert_eq!(g1.session.as_ref().unwrap().recovery_attempt_count, 1);

    // 模拟未达 4000ms 硬崩溃 -> 第 2 次恢复尝试：放行并写盘 attempt = 2
    let g2 = store.begin_recovery_attempt(now + 20, true);
    assert_eq!(g2.decision, StudioRecoveryGateDecision::ProceedRecovery);
    assert_eq!(g2.previous_attempt_count, 1);
    assert_eq!(g2.session.as_ref().unwrap().recovery_attempt_count, 2);

    // 模拟再次未稳态崩溃 -> 第 3 次启动检测到 previous_attempt_count == 2，触发毒丸熔断！
    let g3 = store.begin_recovery_attempt(now + 30, true);
    assert_eq!(g3.decision, StudioRecoveryGateDecision::Quarantined);
    assert_eq!(g3.previous_attempt_count, 2);
    let q_path = g3.quarantined_session_path.expect("quarantined path must exist");
    assert!(q_path.is_file(), "毒丸会话 JSON 必须已原子移至 quarantine/");
    assert!(!StudioSessionStore::session_file_path_for(store.recovery_dir()).exists());
    // 绝对红线：原始 MP4 100% 完好留存！
    assert!(raw_mp4.is_file());
    assert_eq!(
        std::fs::read(&raw_mp4).unwrap(),
        b"FAKE_MP4_BYTES_MUST_NEVER_BE_DELETED"
    );

    // 额外验证：4000ms 稳态运行后复位清零 recovery_attempt_count
    assert!(store.save_immediate(&session));
    let r1 = store.begin_recovery_attempt(now + 40, true);
    assert_eq!(r1.session.unwrap().recovery_attempt_count, 1);

    let mut tracker = RecoveryStabilityTracker::default();
    tracker.arm(10_000);
    assert!(!store.poll_stability_and_confirm(&mut tracker, 13_999, now + 44));
    assert_eq!(
        store.load_recoverable_session(now + 44, false).unwrap().recovery_attempt_count,
        1
    );
    assert!(store.poll_stability_and_confirm(
        &mut tracker,
        10_000 + STUDIO_RECOVERY_STABILITY_CONFIRM_DELAY_MS,
        now + 45
    ));
    assert_eq!(
        store.load_recoverable_session(now + 45, false).unwrap().recovery_attempt_count,
        0
    );

    let _ = std::fs::remove_dir_all(&dir);
}

// ── 5. StudioRenderRecoveryPolicy 三级退避 ────────────────────────────────────

#[test]
fn studio_render_recovery_policy_three_tier_backoff_and_close_bypass() {
    let mut policy = StudioRenderRecoveryPolicy::default();
    assert_eq!(policy.active_backend(), StudioRenderTargetBackend::DefaultHardware);
    assert!(!policy.should_bypass_close_confirm(false));

    // 第 1 次 EndDraw 失败：原后端重建重试
    let d1 = policy.record_end_draw_result(HRESULT_D2DERR_RECREATE_TARGET);
    assert!(d1.device_lost && d1.should_discard_and_retry && !d1.should_switch_to_software && !d1.should_abort_session);
    assert_eq!(policy.active_backend(), StudioRenderTargetBackend::DefaultHardware);

    // 第 2 次连续失败：自动切软件 D2D 重建重试
    let d2 = policy.record_end_draw_result(HRESULT_D2DERR_RECREATE_TARGET);
    assert!(d2.should_discard_and_retry && d2.should_switch_to_software && !d2.should_abort_session);
    assert_eq!(policy.active_backend(), StudioRenderTargetBackend::SoftwareFallback);

    // 第 3 次连续失败：熔断安全退场，开启旁路确认弹窗并保留原片 MP4
    let d3 = policy.record_end_draw_result(HRESULT_D2DERR_RECREATE_TARGET);
    assert!(d3.should_abort_session && !d3.should_discard_and_retry);
    assert!(policy.is_aborted());
    assert!(policy.preserve_raw_media_on_abort());
    assert!(policy.should_bypass_close_confirm(false));

    // 竖屏预览安全尺寸防拉爆高度断言
    let dims = compute_safe_preview_canvas_size(240, 1440, 1280, 720, false);
    assert!(dims.height <= 3200 && dims.width.is_multiple_of(2) && dims.height.is_multiple_of(2));
}

// ── 6. T3RE v1 + 48B RecProbeStatusSlot + 静止帧零拷贝复用 ───────────────────

#[test]
fn t3re_v1_binary_roundtrip_and_zero_copy_static_frame_reuse() {
    let mut wire = Vec::new();
    RecCmdHeader::new(RecCommand::Init).write_to(&mut wire).unwrap();
    let init = RecInitWire {
        format: RecordFormat::Mp4H264.to_wire_i32(),
        width: 1920,
        height: 1080,
        fps: 60,
        bitrate_mbps: 12,
        enable_audio: 1,
        audio_sample_rate: 48_000,
        audio_channels: 2,
        frame_slot_bytes: 1920 * 1080 * 4,
        encoder_mode: RecordEncoderMode::Auto.to_wire_i32(),
        reserved: 0,
    };
    init.write_to(&mut wire).unwrap();
    write_ipc_string(&mut wire, "Local\\T3K_Shm_1").unwrap();
    RecAckWire::ok(1).write_to(&mut wire).unwrap();

    let mut cursor = Cursor::new(wire);
    let hdr = RecCmdHeader::read_from(&mut cursor).unwrap();
    assert_eq!(hdr.command, RecCommand::Init);
    let init_back = RecInitWire::read_from(&mut cursor).unwrap();
    assert_eq!(init_back, init);
    assert_eq!(read_ipc_string(&mut cursor).unwrap(), "Local\\T3K_Shm_1");
    assert_eq!(RecAckWire::read_from(&mut cursor).unwrap(), RecAckWire::ok(1));

    // 48B RecProbeStatusSlot 精确布局 + 静止重复帧零拷贝复用
    assert_eq!(std::mem::size_of::<RecProbeStatusSlot>(), 48);
    let (slot_bytes, total_bytes) = compute_shm_layout_with_probe_slot(64, 64).unwrap();
    assert_eq!(total_bytes, slot_bytes + 48);
    let mut shm = vec![0u8; total_bytes];
    assert!(RecProbeStatusSlot::write_into_shm_tail(&mut shm, "h264_d3d11_mf"));

    let mut stage = StagedShmVideoFrame::new();
    let frame = vec![0x7Au8; 64 * 64 * 4];
    stage
        .stage_into_shm(&mut shm[..slot_bytes], &frame, 64, 64, 64 * 4, RecWirePixelFormat::Bgra32)
        .unwrap();
    let fresh = stage.make_fresh_frame_wire(0, true).unwrap();
    let repeat1 = stage.make_repeat_frame_wire(1, false).unwrap();
    let repeat2 = stage.make_repeat_frame_wire(2, false).unwrap();
    assert_eq!(stage.copy_count(), 1);
    assert_eq!(stage.reuse_count(), 2);
    assert_eq!(fresh.reuse_previous_frame, 0);
    assert_eq!(repeat1.reuse_previous_frame, 1);
    assert_eq!(repeat2.pts, 2);

    // 写入帧绝不污染尾部 48B RecProbeStatusSlot
    assert_eq!(
        RecProbeStatusSlot::read_from_shm_tail(&shm).unwrap().read_active_codec(),
        "h264_d3d11_mf"
    );
}

// ── 7. 48kHz DSP 限幅、双轨混音、光标合成与 GIF 量化编码 ──────────────────────

#[test]
fn voice_enhancer_48khz_limiter_and_dual_track_mixer() {
    let mut enh = VoiceEnhancer::new(48_000);
    // 输入极端过载信号（+12dB 爆音）必须被软限幅牢牢压在 VOICE_LIMITER_CEILING 以内
    let mut stereo = vec![0.0f32; 2048];
    for i in 0..1024 {
        let s = 3.5 * ((i as f32) * 0.08).sin();
        stereo[i * 2] = s;
        stereo[i * 2 + 1] = -s;
    }
    let activity = enh.process_interleaved_stereo(&mut stereo);
    assert!(activity > 0.5);
    assert!(stereo.iter().all(|&v| v.is_finite() && v.abs() <= VOICE_LIMITER_CEILING + 1e-4));

    // 双轨独立静音测试：麦克风静音不影响系统声音，系统静音不影响麦克风
    let mut mixer = DualTrackAudioMixer::new(48_000, true);
    let sys = vec![0.25f32; 512];
    let mic = vec![0.35f32; 512];
    let mut out = vec![0.0f32; 512];

    mixer.set_microphone_muted(true);
    let m1 = mixer.mix_interleaved_stereo(Some(&sys), Some(&mic), &mut out);
    assert!((m1.system_peak - 0.25).abs() < 1e-4);
    assert_eq!(m1.microphone_peak, 0.0);

    mixer.set_microphone_muted(false);
    mixer.set_system_muted(true);
    let m2 = mixer.mix_interleaved_stereo(Some(&sys), Some(&mic), &mut out);
    assert_eq!(m2.system_peak, 0.0);
    assert!(m2.microphone_peak > 0.0);
}

#[test]
fn cursor_overlay_patch_restore_and_lightweight_gif89a_encoding() {
    let mut frame = ImageBuf::filled_bgra(80, 60, PixelFormat::Bgra8Straight, [30, 40, 50, 255]).unwrap();
    let original = frame.as_bytes().to_vec();

    let mut overlay = CursorOverlay::new();
    overlay.trigger_click(40, 30, 100, false);
    let patch = overlay
        .apply_to_frame(
            &mut frame,
            CaptureRegionRect {
                x: 0,
                y: 0,
                width: 80,
                height: 60,
            },
            40,
            30,
            180,
            true,
            true,
        )
        .expect("cursor overlay patch");
    assert_ne!(frame.as_bytes(), original.as_slice());

    // 还原补丁后与原帧逐字节一致
    patch.restore_into(&mut frame);
    assert_eq!(frame.as_bytes(), original.as_slice());

    // 构造同尺寸 80x60 渐变彩色帧验证 Median-Cut 256 色量化 + Sierra-2-4A 抖动 + GIF89a 输出
    let mut grad = ImageBuf::new_zeroed(80, 60, PixelFormat::Bgra8Straight).unwrap();
    for y in 0..60 {
        let row = grad.row_mut(y);
        for x in 0..80 {
            let off = (x as usize) * 4;
            row[off] = ((x * 3) & 0xFF) as u8;
            row[off + 1] = ((y * 4) & 0xFF) as u8;
            row[off + 2] = (((x + y) * 2) & 0xFF) as u8;
            row[off + 3] = 255;
        }
    }
    let gif_bytes = encode_frames_to_gif89a(&[frame.clone(), grad], 10, 0, true).expect("encode gif89a");
    assert!(gif_bytes.starts_with(b"GIF89a"));
    assert_eq!(*gif_bytes.last().unwrap(), 0x3B);

    // 尺寸不匹配帧序列必须安全返回 None 而不是越界崩溃
    let mismatched = ImageBuf::new_zeroed(32, 24, PixelFormat::Bgra8Straight).unwrap();
    assert!(encode_frames_to_gif89a(&[frame, mismatched], 10, 0, true).is_none());
}

// ── 8. FeatureModule 故障域与 6 条 recording.* RPC 路由 ──────────────────────

#[test]
fn feature_module_registers_six_recording_rpc_routes_in_worker_domain() {
    let mut registry = ModuleRegistry::new();
    let dir = unique_temp_dir("module_rpc");
    let module = CaptureRecordFeatureModule::with_encoder_cache_path(dir.join("enc_cache.json"));

    let desc = module.descriptor();
    assert_eq!(desc.fault_domain, FaultDomain::OnDemandMediaWorker);
    assert_eq!(desc.activation_policy, ActivationPolicy::OnDemandWorker);
    registry.register(Box::new(module)).expect("register capture_record module");

    let req = |method: &str, payload| RpcRequest {
        method: method.to_string(),
        trace_id: "trace-rec-1".to_string(),
        payload,
    };

    let s = registry.dispatch_rpc(&req("recording.getSettings", json!({})));
    assert!(s.ok);
    assert_eq!(s.data.as_ref().unwrap()["format"], json!("mp4_h264"));

    // 非法帧率应被拒绝
    let bad = registry.dispatch_rpc(&req("recording.updateSettings", json!({ "fps": 999 })));
    assert_eq!(bad.data.as_ref().unwrap()["success"], json!(false));

    // 合法更新应生效
    let ok_upd = registry.dispatch_rpc(&req(
        "recording.updateSettings",
        json!({ "format": "mp4_h265", "fps": 60, "encoderMode": "hardware" }),
    ));
    assert_eq!(ok_upd.data.as_ref().unwrap()["success"], json!(true));

    let ov = registry.dispatch_rpc(&req("recording.startOverlay", json!({ "mode": "window" })));
    assert_eq!(ov.data.as_ref().unwrap()["mode"], json!("window"));

    let caps = registry.dispatch_rpc(&req("recording.getCapabilities", json!({})));
    assert!(caps.ok && caps.data.as_ref().unwrap().get("encoderCapabilities").is_some());

    let enc_caps = registry.dispatch_rpc(&req("recording.getEncoderCapabilities", json!({})));
    assert!(enc_caps.ok && enc_caps.data.as_ref().unwrap().get("hardwareAvailable").is_some());

    let rst = registry.dispatch_rpc(&req("recording.resetEncoderCache", json!({})));
    assert_eq!(rst.data.as_ref().unwrap()["success"], json!(true));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn mf_d3d11_config_validation_and_bt709_nv12_conversion() {
    let mut cfg = MfD3d11EncoderConfig {
        codec: MfVideoCodec::H264,
        width: 1920,
        height: 1080,
        fps: 60,
        bitrate_bps: 10_000_000,
        enable_audio: true,
        audio_sample_rate: 48_000,
        audio_channels: 2,
        output_path_utf8: "out.mp4".to_string(),
    };
    assert!(MfD3d11Encoder::validate_config(&cfg).is_ok());

    // 奇数宽高拒绝
    cfg.width = 1921;
    assert_eq!(
        MfD3d11Encoder::validate_config(&cfg),
        Err("odd_video_dimensions_unsupported")
    );
    cfg.width = 1920;

    // 非法采样率拒绝
    cfg.audio_sample_rate = 22_050;
    assert_eq!(
        MfD3d11Encoder::validate_config(&cfg),
        Err("unsupported_audio_sample_rate")
    );

    // BT.709 Studio Range (Y: 16..235, UV: 16..240) 色彩空间转换校验（纯白 BGRA -> Y=235, U=128, V=128）
    let w = 4u32;
    let h = 4u32;
    let white_bgra = vec![255u8; (w * h * 4) as usize];
    let mut y_plane = vec![0u8; (w * h) as usize];
    let mut uv_plane = vec![0u8; (w * (h / 2)) as usize];
    assert!(convert_bgr_to_nv12_bt709(
        &white_bgra,
        w,
        h,
        (w * 4) as usize,
        4,
        &mut y_plane,
        w as usize,
        &mut uv_plane,
        w as usize,
    ));
    assert!(y_plane.iter().all(|&y| (234..=235).contains(&y)));
    assert!(uv_plane.iter().all(|&uv| (127..=129).contains(&uv)));
}

#[test]
fn studio_timeline_multi_cut_speed_mapping_and_wechat_gif_cap() {
    let tl = StudioTimelineData {
        source_width: 2560,
        source_height: 1440,
        fps: 30,
        duration_ms: 10_000,
        cut_segments: vec![
            // [2000..4000] 彻底剪除
            StudioCutSegment {
                start_ms: 2_000,
                end_ms: 4_000,
                speed_factor: 0.0,
                enabled: true,
            },
            // [6000..10000] 2x 倍速快放（成片耗时 2000ms）
            StudioCutSegment {
                start_ms: 6_000,
                end_ms: 10_000,
                speed_factor: 2.0,
                enabled: true,
            },
        ],
        ..StudioTimelineData::default()
    };
    let clips = StudioTimelineAnalyzer::build_effective_video_clips(&tl);
    assert_eq!(clips.len(), 3);
    // 2000 + 2000 + 2000 = 6000ms
    assert_eq!(StudioTimelineAnalyzer::total_kept_duration_ms(&clips), 6_000);
    // kept 2500ms 落在第 2 段 [4000..6000] 的 4500ms
    assert_eq!(StudioTimelineAnalyzer::map_kept_to_source_ms(&clips, 2_500), 4_500);
    // kept 5000ms 落在第 3 段 2x 倍速 [6000..10000] 的 8000ms
    assert_eq!(StudioTimelineAnalyzer::map_kept_to_source_ms(&clips, 5_000), 8_000);

    // 微信 GIF 自动钳制长边 <= 800 且偶数对齐
    let wechat_opts = StudioExportOptions {
        format: StudioExportFormat::GifWeChat,
        resolution: StudioExportResolution::Res1080p,
        ..StudioExportOptions::default()
    };
    let (ew, eh) = resolve_export_dimensions(2560, 1440, &wechat_opts, StudioAspectRatio::Original);
    assert!(ew <= 800 && eh <= 800 && ew.is_multiple_of(2) && eh.is_multiple_of(2));
}

#[test]
fn feature_module_syncs_updates_into_t3k_config_store() {
    let store = std::sync::Arc::new(t3k_config::ConfigStore::new());
    let dir = unique_temp_dir("cfg_sync");
    let module = CaptureRecordFeatureModule::with_encoder_cache_path(dir.join("enc.json"))
        .with_config_store(std::sync::Arc::clone(&store));

    let mut registry = ModuleRegistry::new();
    registry.register(Box::new(module)).unwrap();
    let resp = registry.dispatch_rpc(&RpcRequest {
        method: "recording.updateSettings".to_string(),
        trace_id: "trace-cfg-1".to_string(),
        payload: json!({ "fps": 60, "bitrate": 16 }),
    });
    assert!(resp.ok);
    assert_eq!(store.get_or::<u32>("/recording/fps", 0), 60);
    assert_eq!(store.get_or::<u32>("/recording/bitrate", 0), 16);

    let _ = std::fs::remove_dir_all(&dir);
}
