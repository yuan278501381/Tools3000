use super::*;

#[test]
fn kept_time_bidirectional_mapping_and_magnetic_snap_work() {
    let clips = vec![
        StudioVideoClip { src_start_ms: 0, src_end_ms: 2000, speed: 1.0 },
        StudioVideoClip { src_start_ms: 4000, src_end_ms: 8000, speed: 2.0 },
    ];
    assert_eq!(StudioTimelineAnalyzer::total_kept_duration_ms(&clips), 4000);
    assert_eq!(StudioTimelineAnalyzer::map_source_to_kept_ms(&clips, 1000), Some(1000));
    assert_eq!(StudioTimelineAnalyzer::map_source_to_kept_ms(&clips, 3000), None);
    assert_eq!(StudioTimelineAnalyzer::map_source_to_kept_ms(&clips, 6000), Some(3000));
    assert!((StudioTimelineAnalyzer::active_clip_speed_at_kept_ms(&clips, 2500) - 2.0).abs() < 0.01);
    assert_eq!(StudioTimelineAnalyzer::snap_kept_time_ms(1985, &[0, 2000, 4000], 80), Some(2000));
    assert_eq!(StudioTimelineAnalyzer::snap_kept_time_ms(1500, &[0, 2000, 4000], 80), None);
}

#[test]
fn resequence_step_badges_and_export_size_estimator_react_to_all_params() {
    let mut anns = vec![
        StudioAnnotationItem { kind: StudioAnnotationKind::StepBadge, start_ms: 3000, end_ms: 4000, text: "9".into(), ..Default::default() },
        StudioAnnotationItem { kind: StudioAnnotationKind::StepBadge, start_ms: 1000, end_ms: 2000, text: "7".into(), ..Default::default() },
        StudioAnnotationItem { kind: StudioAnnotationKind::StepBadge, start_ms: 2000, end_ms: 3000, text: "A".into(), custom_step_text: true, ..Default::default() },
    ];
    StudioTimelineAnalyzer::resequence_auto_step_badges(&mut anns);
    assert_eq!(anns[1].text, "1");
    assert_eq!(anns[0].text, "2");
    assert_eq!(anns[2].text, "A");

    let opts_1080 = StudioExportOptions { format: StudioExportFormat::Mp4H264, fps: 30, quality: StudioExportQuality::Recommended, ..Default::default() };
    let opts_4k_60 = StudioExportOptions { format: StudioExportFormat::Mp4H264, fps: 60, quality: StudioExportQuality::High, ..Default::default() };
    let opts_wx = StudioExportOptions { format: StudioExportFormat::GifWeChat, fps: 18, quality: StudioExportQuality::High, ..Default::default() };
    let s1 = estimate_export_size_bytes(1920, 1080, 10.0, &opts_1080);
    let s2 = estimate_export_size_bytes(3840, 2160, 10.0, &opts_4k_60);
    let s_short = estimate_export_size_bytes(1920, 1080, 5.0, &opts_1080);
    let s_wx = estimate_export_size_bytes(800, 600, 60.0, &opts_wx);
    assert!(s2 > s1);
    assert!(s1 > s_short);
    assert!(s_wx <= 4_800_000);
}

#[test]
fn build_auto_zoom_segments_generates_typing_segments_with_anti_top_crop() {
    let tl = StudioTimelineData {
        source_width: 1920,
        source_height: 1080,
        duration_ms: 6000,
        focus_events: vec![
            StudioFocusEvent { pts_ms: 500, x: 960.0, y: 70.0 },    // Tier 1: 极顶部标签/标题区
            StudioFocusEvent { pts_ms: 4500, x: 240.0, y: 200.0 },  // Tier 2: 顶部地址栏/搜索栏
        ],
        ..Default::default()
    };
    let segs = StudioTimelineAnalyzer::build_auto_zoom_segments_with_options(&tl, 2.0, true, 0.6);
    assert_eq!(segs.len(), 2, "typing_auto_zoom must emit segments for focus_events");

    // 2.0x 缩放时 view_h = 540, half_h = 270
    let (t1, cy1) = StudioTimelineAnalyzer::resolve_anti_top_crop_center_y(70.0, 1080.0, 2.0);
    assert_eq!(t1, AntiTopCropTier::TopBarLock);
    let crop1 = resolve_safe_studio_crop_rect(1920, 1080, segs[0].focus_x, cy1, 2.0);
    assert!((crop1.crop_y - 0.0).abs() < 1e-3, "Tier 1 top bar must never be cropped at top");

    let (t2, cy2) = StudioTimelineAnalyzer::resolve_anti_top_crop_center_y(200.0, 1080.0, 2.0);
    assert_eq!(t2, AntiTopCropTier::UpperToolbarGuard);
    let crop2 = resolve_safe_studio_crop_rect(1920, 1080, segs[1].focus_x, cy2, 2.0);
    assert!(crop2.crop_y <= 200.0 - 540.0 * 0.16 + 1.0, "Tier 2 must preserve top headroom");

    // 若关闭 typing_auto_zoom 且无 click_events，则不产生运镜段
    let no_typing =
        StudioTimelineAnalyzer::build_auto_zoom_segments_with_options(&tl, 2.0, false, 0.6);
    assert!(no_typing.is_empty());
}

#[test]
fn export_srt_file_maps_cut_segments_and_audio_energy_segments() {
    let dir = std::env::temp_dir().join(format!("t3k_srt_unit_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let srt_path = dir.join("captions.srt");

    let captions = vec![
        StudioCaptionSegment { start_ms: 500, end_ms: 1800, text: "第一句字幕".to_string() },
        StudioCaptionSegment { start_ms: 2200, end_ms: 3600, text: "被剪除片段".to_string() },
        StudioCaptionSegment { start_ms: 4000, end_ms: 6000, text: "二倍速后续".to_string() },
    ];
    let cuts = vec![
        StudioCutSegment { start_ms: 2000, end_ms: 4000, speed_factor: 0.0, enabled: true },
        StudioCutSegment { start_ms: 4000, end_ms: 6000, speed_factor: 2.0, enabled: true },
    ];
    assert!(StudioTimelineAnalyzer::export_srt_file(&srt_path, &captions, &cuts));
    let raw = std::fs::read(&srt_path).unwrap();
    assert!(raw.starts_with(&[0xEF, 0xBB, 0xBF]), "SRT must contain UTF-8 BOM");
    let text = String::from_utf8_lossy(&raw[3..]);
    assert!(text.contains("第一句字幕"));
    assert!(!text.contains("被剪除片段"), "deleted cut captions must be stripped");
    assert!(text.contains("00:00:02,000 --> 00:00:03,000"), "2x speed cut must remap SRT timestamps");

    // 离线语音活动检测仅输出纯时间窗 (start_ms, end_ms)，严禁伪造 [Voice #N] 字幕文本
    let silent = vec![0.0f32; 48_000];
    assert!(
        StudioTimelineAnalyzer::detect_voice_activity_windows_from_audio(
            &silent, 48_000, 1, 1000
        )
        .is_empty()
    );
    let mut active = vec![0.0f32; 48_000 * 2];
    for s in &mut active[12_000..36_000] {
        *s = 0.25;
    }
    let windows = StudioTimelineAnalyzer::detect_voice_activity_windows_from_audio(
        &active, 48_000, 1, 2000,
    );
    assert_eq!(windows.len(), 1);
    assert!(windows[0].0 >= 200 && windows[0].1 <= 850);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sculpted_waveform_profile_classifies_silence_fan_music_and_speech() {
    // 1. 纯静音
    let silent = vec![0.002f32; 512];
    let p_silent = StudioTimelineAnalyzer::analyze_waveform_profile(&silent);
    assert!(!p_silent.has_audio);
    assert_eq!(
        StudioTimelineAnalyzer::sample_sculpted_waveform_column(&silent, 10_000, 0, 1000, &p_silent),
        (0.0, 0.0)
    );

    // 2. 恒定微弱风扇底噪
    let fan: Vec<f32> = (0..512).map(|i| 0.055 + ((i % 5) as f32) * 0.001).collect();
    let p_fan = StudioTimelineAnalyzer::analyze_waveform_profile(&fan);
    assert!(p_fan.has_audio);
    assert!((p_fan.gamma - 1.15).abs() < 1e-4);
    let (fan_body, fan_peak) =
        StudioTimelineAnalyzer::sample_sculpted_waveform_column(&fan, 10_000, 1000, 1200, &p_fan);
    assert!(fan_body < 0.15 && fan_peak < 0.35, "fan noise must stay subdued, got ({fan_body}, {fan_peak})");

    // 3. 重度压限背景音乐
    let music: Vec<f32> = (0..512)
        .map(|i| 0.42 + 0.35 * ((i as f32) * 0.3).sin().abs())
        .collect();
    let p_music = StudioTimelineAnalyzer::analyze_waveform_profile(&music);
    assert!(p_music.has_audio);
    assert!((p_music.gamma - 1.35).abs() < 1e-4);
    assert!(p_music.active_pedestal > p_music.noise_floor + 0.02);

    // 4. 抑扬顿挫人声讲解（含明显静音气口）
    let mut speech = vec![0.003f32; 1024];
    for (i, slot) in speech.iter_mut().enumerate().take(360).skip(120) {
        let phase = (i as f32) * 0.17;
        *slot = 0.08 + 0.58 * phase.sin().abs();
    }
    let p_speech = StudioTimelineAnalyzer::analyze_waveform_profile(&speech);
    assert!(p_speech.has_audio);
    assert!((p_speech.gamma - 0.92).abs() < 1e-4);
    let (sil_b, sil_p) = StudioTimelineAnalyzer::sample_sculpted_waveform_column(
        &speech, 10_000, 5000, 6000, &p_speech,
    );
    assert_eq!((sil_b, sil_p), (0.0, 0.0), "quiet gap in speech must return pure zero");
    let (vox_b, vox_p) = StudioTimelineAnalyzer::sample_sculpted_waveform_column(
        &speech, 10_000, 1500, 2500, &p_speech,
    );
    assert!(vox_b > 0.25 && vox_p >= vox_b && vox_p <= 1.0);
}

#[test]
fn bake_evaluated_frames_enforces_lock_camera_motion3d_click_squish_and_spotlight_parity() {
    // 1. Center Motion3D tilt guarantee (3.4 / -1.6) + tactile click squish & spotlight bounds
    let tl = StudioTimelineData {
        source_width: 1920,
        source_height: 1080,
        fps: 60,
        duration_ms: 2_000,
        cursor_samples: (0..=200)
            .map(|i| StudioCursorSample {
                pts_ms: i * 10,
                x: 960.0,
                y: 540.0,
                kind: StudioCursorKind::Arrow,
                left_down: i == 50,
                right_down: false,
            })
            .collect(),
        click_events: vec![StudioClickEvent {
            pts_ms: 500,
            x: 960.0,
            y: 540.0,
            is_right: false,
        }],
        zoom_segments: vec![StudioZoomSegment {
            start_ms: 100,
            end_ms: 1900,
            focus_x: 960.0,
            focus_y: 540.0,
            target_zoom: 1.8,
            enabled: true,
            manual_inserted: true,
        }],
        ..StudioTimelineData::default()
    };
    let cfg = StudioRenderConfig {
        zoom_mode: StudioZoomMode::Motion3D,
        lock_camera_while_zoomed: true,
        focus_spotlight_dim: 0.22,
        ..StudioRenderConfig::default()
    };
    let baked = StudioTimelineAnalyzer::bake_evaluated_frames(&tl, &cfg, 60);
    assert!(!baked.is_empty());

    // t=560ms (~23% into 260ms click curve): click_scale dips near 0.79 and click_tilt_deg near -3.4
    let click_frame = baked.iter().min_by_key(|f| f.pts_ms.abs_diff(560)).unwrap();
    assert!(
        click_frame.click_scale < 0.88 && click_frame.click_scale >= 0.75,
        "expected tactile squish around 0.79 at +60ms, got {}",
        click_frame.click_scale
    );
    assert!(
        click_frame.click_tilt_deg < -2.0,
        "expected negative click tilt near -3.4 deg, got {}",
        click_frame.click_tilt_deg
    );

    // t=1100ms (zoom settled at center): Motion3D guarantees subtle center tilt (~3.4 / -1.6)
    let settled = baked.iter().min_by_key(|f| f.pts_ms.abs_diff(1100)).unwrap();
    assert!(settled.camera.zoom > 1.65);
    assert!(
        settled.camera.tilt_yaw_deg > 1.5 && settled.camera.tilt_pitch_deg < -0.5,
        "expected center 3D tilt (yaw~3.4, pitch~-1.6), got ({}, {})",
        settled.camera.tilt_yaw_deg,
        settled.camera.tilt_pitch_deg
    );
    assert!(settled.spotlight_alpha > 0.18 && settled.spotlight_alpha <= 0.25);
    assert!(settled.spotlight_half_w >= 40.0 && settled.spotlight_half_h >= 40.0);

    // 2. Tripod lock deadzone (56% / 84%) keeps focus stationary inside 56% comfort zone
    // while unlocked (38% deadzone) tracks beyond 182px drift
    let tl_lock = StudioTimelineData {
        source_width: 1920,
        source_height: 1080,
        fps: 60,
        duration_ms: 1_500,
        cursor_samples: (0..=150)
            .map(|i| StudioCursorSample {
                pts_ms: i * 10,
                // Drift +260px: inside 56% locked comfort zone (268.8px), outside 38% unlocked deadzone (182.4px)
                x: if i < 30 { 960.0 } else { 1220.0 },
                y: 540.0,
                kind: StudioCursorKind::Arrow,
                left_down: false,
                right_down: false,
            })
            .collect(),
        zoom_segments: vec![StudioZoomSegment {
            start_ms: 0,
            end_ms: 1500,
            focus_x: 960.0,
            focus_y: 540.0,
            target_zoom: 2.0,
            enabled: true,
            manual_inserted: false,
        }],
        ..StudioTimelineData::default()
    };
    let locked_frames = StudioTimelineAnalyzer::bake_evaluated_frames(
        &tl_lock,
        &StudioRenderConfig {
            default_zoom_factor: 2.0,
            lock_camera_while_zoomed: true,
            ..StudioRenderConfig::default()
        },
        60,
    );
    let unlocked_frames = StudioTimelineAnalyzer::bake_evaluated_frames(
        &tl_lock,
        &StudioRenderConfig {
            default_zoom_factor: 2.0,
            lock_camera_while_zoomed: false,
            ..StudioRenderConfig::default()
        },
        60,
    );
    let locked_end = locked_frames.last().unwrap().camera.center_x;
    let unlocked_end = unlocked_frames.last().unwrap().camera.center_x;
    assert!(
        (locked_end - 960.0).abs() < 20.0,
        "locked camera inside 56% comfort zone should stay near 960, got {locked_end}"
    );
    assert!(
        unlocked_end > locked_end + 25.0,
        "unlocked camera should track toward 1220 faster than locked ({unlocked_end} vs {locked_end})"
    );
}

#[test]
fn bake_evaluated_frames_handles_zero_one_frame_tilt_threshold_and_click_impulse() {
    // 1. 0 帧边界（duration_ms=0, target_fps=0, 空事件）不崩溃且产出 1 帧有限状态
    let empty_tl = StudioTimelineData {
        source_width: 0,
        source_height: 0,
        fps: 0,
        duration_ms: 0,
        ..StudioTimelineData::default()
    };
    let zero_frames =
        StudioTimelineAnalyzer::bake_evaluated_frames(&empty_tl, &StudioRenderConfig::default(), 0);
    assert_eq!(zero_frames.len(), 1);
    assert!(zero_frames[0].camera.zoom.is_finite() && zero_frames[0].camera.zoom == 1.0);
    assert_eq!(zero_frames[0].click_scale, 1.0);

    // 2. 1 帧边界（duration_ms=16, target_fps=60）产出 1 帧有效输出
    let one_frame_tl = StudioTimelineData {
        source_width: 1920,
        source_height: 1080,
        fps: 60,
        duration_ms: 16,
        click_events: vec![StudioClickEvent {
            pts_ms: 0,
            x: 960.0,
            y: 540.0,
            is_right: false,
        }],
        ..StudioTimelineData::default()
    };
    let one_frames = StudioTimelineAnalyzer::bake_evaluated_frames(
        &one_frame_tl,
        &StudioRenderConfig::default(),
        60,
    );
    assert_eq!(one_frames.len(), 1);
    assert_eq!(one_frames[0].pts_ms, 0);
    assert!((one_frames[0].click_scale - 1.0).abs() < 1e-4);

    // 3. Motion3D |norm_dx| < 0.14 中心倾角 (3.4 / -1.6) vs |norm_dx| >= 0.14 侧向倾角
    let make_motion3d_tl = |fx: f32| StudioTimelineData {
        source_width: 1920,
        source_height: 1080,
        fps: 60,
        duration_ms: 1_800,
        zoom_segments: vec![StudioZoomSegment {
            start_ms: 0,
            end_ms: 1800,
            focus_x: fx,
            focus_y: 540.0,
            target_zoom: 2.0,
            enabled: true,
            manual_inserted: true,
        }],
        click_events: vec![StudioClickEvent {
            pts_ms: 500,
            x: fx,
            y: 540.0,
            is_right: false,
        }],
        ..StudioTimelineData::default()
    };
    let m3d_cfg = StudioRenderConfig {
        zoom_mode: StudioZoomMode::Motion3D,
        ..StudioRenderConfig::default()
    };
    // |dx| = |1020 - 960| / (1920 * 0.45) = 60 / 864 = 0.069 < 0.14 -> 3.4° / -1.6°
    let near_center = StudioTimelineAnalyzer::bake_evaluated_frames(&make_motion3d_tl(1020.0), &m3d_cfg, 60);
    let nc_end = near_center.last().unwrap();
    assert!(
        (nc_end.camera.tilt_yaw_deg - 3.4).abs() < 0.4,
        "expected ~3.4 deg yaw for |dx|<0.14, got {}",
        nc_end.camera.tilt_yaw_deg
    );
    assert!(
        (nc_end.camera.tilt_pitch_deg - (-1.6)).abs() < 0.3,
        "expected ~-1.6 deg pitch for |dx|<0.14, got {}",
        nc_end.camera.tilt_pitch_deg
    );

    // |dx| = |1400 - 960| / 864 = 0.509 >= 0.14 -> 负向偏航 (-0.509 * 6.0 ~ -3.05°)
    let off_center = StudioTimelineAnalyzer::bake_evaluated_frames(&make_motion3d_tl(1400.0), &m3d_cfg, 60);
    let oc_end = off_center.last().unwrap();
    assert!(
        oc_end.camera.tilt_yaw_deg < -1.5,
        "expected negative yaw for right-side focus |dx|>=0.14, got {}",
        oc_end.camera.tilt_yaw_deg
    );

    // 4. click_scale 冲击曲线：t=500ms 为 1.0，t=560ms 压低至 ~0.79，t=900ms (>260ms) 归 1.0
    let f_at = near_center.iter().min_by_key(|f| f.pts_ms.abs_diff(500)).unwrap();
    let f_dip = near_center.iter().min_by_key(|f| f.pts_ms.abs_diff(560)).unwrap();
    let f_settled = near_center.iter().min_by_key(|f| f.pts_ms.abs_diff(900)).unwrap();
    assert!((f_at.click_scale - 1.0).abs() < 0.05);
    assert!(f_dip.click_scale < 0.85 && f_dip.click_scale >= 0.78);
    assert_eq!(f_settled.click_scale, 1.0);

    // 5. lock_camera_while_zoomed 84% 死区外（view_half_w=480, 84%=403.2px, 甩至 +470px）温和保底补位
    let tl_guard = StudioTimelineData {
        source_width: 1920,
        source_height: 1080,
        fps: 60,
        duration_ms: 1_500,
        cursor_samples: (0..=150)
            .map(|i| StudioCursorSample {
                pts_ms: i * 10,
                x: if i < 20 { 960.0 } else { 1430.0 },
                y: 540.0,
                kind: StudioCursorKind::Arrow,
                left_down: false,
                right_down: false,
            })
            .collect(),
        zoom_segments: vec![StudioZoomSegment {
            start_ms: 0,
            end_ms: 1500,
            focus_x: 960.0,
            focus_y: 540.0,
            target_zoom: 2.0,
            enabled: true,
            manual_inserted: false,
        }],
        ..StudioTimelineData::default()
    };
    let guard_frames = StudioTimelineAnalyzer::bake_evaluated_frames(
        &tl_guard,
        &StudioRenderConfig {
            default_zoom_factor: 2.0,
            lock_camera_while_zoomed: true,
            ..StudioRenderConfig::default()
        },
        60,
    );
    let guard_cx = guard_frames.last().unwrap().camera.center_x;
    assert!(
        guard_cx > 970.0 && guard_cx < 1030.0,
        "expected gentle 0.45 guard pan beyond 84% deadzone (~990), got {guard_cx}"
    );
}
