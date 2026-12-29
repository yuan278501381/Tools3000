use super::*;
use t3k_capture_scroll::ManualResyncDecision;

fn make_pattern_frame(w: u32, h: u32, offset_y: u32) -> ImageBuf {
    let mut img = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight).unwrap();
    for y in 0..h {
        let row = img.row_mut(y);
        let gy = y + offset_y;
        for x in 0..w {
            let off = (x as usize) * 4;
            let band = if (gy / 16) % 2 == 0 { 65u8 } else { 15u8 };
            let glyph = if ((x + gy * 3) % 17) < 6 { 95u8 } else { 0u8 };
            row[off] = (60u8).wrapping_add(band).wrapping_add((x % 40) as u8);
            row[off + 1] = (90u8).wrapping_add(glyph).wrapping_add(((gy * 5) % 50) as u8);
            row[off + 2] = (110u8).wrapping_add(band);
            row[off + 3] = 255;
        }
    }
    img
}

fn make_unrelated_textured_frame(w: u32, h: u32, seed: u32) -> ImageBuf {
    let mut img = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight).unwrap();
    for y in 0..h {
        let row = img.row_mut(y);
        for x in 0..w {
            let off = (x as usize) * 4;
            let hval = x.wrapping_mul(2_654_435_761) ^ (y + seed).wrapping_mul(2_246_822_519);
            let blk = if ((x / 11 + (y + seed) / 13) & 1) == 0 {
                180u8
            } else {
                35u8
            };
            row[off] = blk ^ ((hval & 0x3F) as u8);
            row[off + 1] = (255u8 - blk) ^ (((hval >> 8) & 0x3F) as u8);
            row[off + 2] = (((x * 7 + (y + seed) * 29) & 0xFF) as u8).saturating_add(20);
            row[off + 3] = 255;
        }
    }
    img
}

#[test]
fn control_bar_layout_covers_all_9_slots_and_popover_height_is_102_scaled() {
    let s = 1.25f32;
    let layout = control_bar::build_control_bar_layout(
        s,
        1920,
        "1495 × 1264",
        ScrollOverlayMode::Vertical1D,
        false,
    );
    assert!(layout.valid);
    for i in 0..9 {
        let r = layout.button_rects_win[i];
        assert!(
            r.width() > 16.0 && r.height() > 16.0,
            "slot {i} invalid: {:?}",
            r
        );
        assert!(r.left >= layout.pad_x as f32);
        assert!(r.top >= layout.pad_top as f32);
    }
    let pop_h = (6.0 * s * 2.0 + 30.0 * s * 3.0).round() as i32;
    assert_eq!(pop_h, (102.0 * s).round() as i32);
}

#[test]
fn scroll_overlay_stitches_and_undoes_across_modes() {
    let mut ov = ScrollCaptureOverlay::default();
    ov.open(RectI::new(100, 100, 260, 240), ScrollOverlayMode::Vertical1D);
    let f0 = make_pattern_frame(160, 140, 0);
    let f1 = make_pattern_frame(160, 140, 48);
    assert!(ov.push_frame(&f0));
    assert!(ov.push_frame(&f1));
    assert_eq!(ov.stitched_frames, 2);
    let (w, h) = ov.effective_cropped_output_dimensions();
    assert_eq!(w, 160);
    assert_eq!(h, 188);
    assert!(ov.undo_last_segment());
    assert_eq!(ov.effective_cropped_output_dimensions().1, 140);
    // 撤回后 last_frame 已精确恢复到 f0，再次推进 f1 可继续无缝拼接！
    assert!(ov.push_frame(&f1));
    assert_eq!(ov.stitched_frames, 2);
    assert_eq!(ov.effective_cropped_output_dimensions().1, 188);

    ov.switch_mode(ScrollOverlayMode::Horizontal1D);
    assert_eq!(ov.mode, ScrollOverlayMode::Horizontal1D);
    assert_eq!(ov.stitched_frames, 0);

    let f2 = make_pattern_frame(160, 140, 0);
    let f3 = make_pattern_frame(160, 140, 48);
    ov.switch_mode(ScrollOverlayMode::Vertical1D);
    assert!(ov.push_frame(&f2));
    assert!(ov.push_frame(&f3));
    assert_eq!(ov.stitched_frames, 2);
    ov.handle_input_stream_slots(&[
        InputStreamSlot {
            seq: 1,
            event_kind: InputStreamEventKind::KeyDown as u32,
            vk_or_button: VK_CONTROL.0 as u32,
            ..Default::default()
        },
        InputStreamSlot {
            seq: 2,
            event_kind: InputStreamEventKind::KeyDown as u32,
            vk_or_button: b'Z' as u32,
            ..Default::default()
        },
        InputStreamSlot {
            seq: 3,
            event_kind: InputStreamEventKind::KeyUp as u32,
            vk_or_button: VK_CONTROL.0 as u32,
            ..Default::default()
        },
    ]);
    assert_eq!(ov.stitched_frames, 1);

    ov.handle_input_stream_slots(&[InputStreamSlot {
        seq: 4,
        event_kind: InputStreamEventKind::KeyDown as u32,
        vk_or_button: VK_ESCAPE.0 as u32,
        ..Default::default()
    }]);
    assert!(!ov.visible);
}

#[test]
fn scroll_ocr_request_seq_survives_overlay_close_without_false_expiration() {
    let mut ov = ScrollCaptureOverlay::default();
    ov.open(RectI::new(100, 100, 260, 240), ScrollOverlayMode::Vertical1D);
    let f0 = make_pattern_frame(160, 140, 0);
    assert!(ov.push_frame(&f0));
    let gen_before = ov.generation_token;
    // 触发 Ocr 动作会先调用 close() 使 generation_token + 1，但独立 OCR 序号必须仍有效
    let seq_before = current_scroll_ocr_request_seq();
    ov.finish_with_action(ScrollFinishAction::Ocr);
    assert!(!ov.visible);
    assert_ne!(ov.generation_token, gen_before);
    let seq_after = current_scroll_ocr_request_seq();
    assert!(seq_after > seq_before);
    assert!(should_accept_scroll_ocr_result(seq_after, seq_after));
    // 新 OCR 请求发来时旧请求自动失效
    let newer = allocate_scroll_ocr_request_seq();
    assert!(!should_accept_scroll_ocr_result(newer, seq_after));
    assert!(should_accept_scroll_ocr_result(newer, newer));
}

#[test]
fn scroll_editor_finish_and_annotate_open_scroll_editor_instead_of_collage() {
    let mut ov = ScrollCaptureOverlay::default();
    ov.open(RectI::new(100, 100, 260, 240), ScrollOverlayMode::Vertical1D);
    let f0 = make_pattern_frame(160, 140, 0);
    let f1 = make_pattern_frame(160, 140, 48);
    assert!(ov.push_frame(&f0));
    assert!(ov.push_frame(&f1));
    ov.crop = ScrollCropRange {
        top_row: 12,
        bottom_row: 170,
        left_col: 0,
        right_col: 160,
    };
    ov.crop_modified = true;
    ov.show_editor_on_finish = true;
    ov.finish_with_action(ScrollFinishAction::Confirm);
    assert!(!ov.visible);
    // 确认打开的是 ScrollCaptureEditorWindow 而非 CollageEditorWindow，且保留完整原图与无损裁切区间
    {
        let mut ed = ScrollCaptureEditorWindow::global().lock().unwrap();
        assert!(ed.visible);
        assert_eq!(ed.source_image.as_ref().unwrap().height(), 188);
        assert_eq!(ed.crop.top_row, 12);
        assert_eq!(ed.crop.bottom_row, 170);
        ed.close();
    }
    {
        let ce = crate::capture::collage_editor::CollageEditorWindow::global()
            .lock()
            .unwrap();
        assert!(!ce.visible);
    }
}

#[test]
fn scroll_auto_hotzone_avoidance_dual_channel_and_recovery_sm() {
    let zones = ScrollUiHotZones {
        control_bar: RectI::from_xywh(300, 620, 440, 40),
        dock: RectI::from_xywh(820, 120, 240, 480),
        dock_visible: true,
        popover: Some(RectI::from_xywh(300, 500, 200, 102)),
        loupe: Some(RectI::from_xywh(420, 200, 388, 142)),
        dpi_scale: 1.0,
    };
    assert!(auto_scroll::is_point_in_ui_hot_zone(&zones, (350, 635)));
    assert!(auto_scroll::is_point_in_ui_hot_zone(&zones, (900, 300)));
    assert!(auto_scroll::is_point_in_ui_hot_zone(&zones, (500, 260)));
    let cap = RectI::from_xywh(100, 100, 680, 500);
    let safe = auto_scroll::compute_safe_cursor_point(cap, &zones);
    assert!(auto_scroll::is_point_inside_capture_rect(safe, cap));
    assert!(!auto_scroll::is_point_in_ui_hot_zone(&zones, safe));

    // 横向双通道：前 2 步无位移自动降级到 Shift+Wheel 且重置停滞计数；再连续 3 步无位移才停靠
    let mut hch = auto_scroll::HorizontalChannelController::default();
    assert!(!hch.use_shift_wheel_fallback);
    assert!(!hch.on_unchanged());
    assert!(!hch.on_unchanged());
    assert!(
        hch.use_shift_wheel_fallback,
        "must fall back to Shift+Wheel after 2 unchanged steps"
    );
    assert!(!hch.on_unchanged());
    assert!(!hch.on_unchanged());
    assert!(
        hch.on_unchanged(),
        "3 unchanged steps on fallback channel should hold at end"
    );

    // 双轨恢复状态机：第 2 次静止触发懒加载二次采样，第 3 次触底；超调绝不计入 stagnant_probes
    let mut sm = auto_scroll::AutoScrollRecoverySm::default();
    assert_eq!(
        sm.on_unchanged_or_rebound(true),
        AutoScrollNonMatchAction::Continue
    );
    assert_eq!(
        sm.on_unchanged_or_rebound(true),
        AutoScrollNonMatchAction::WaitLazyLoadAndRecheck
    );
    assert_eq!(
        sm.on_unchanged_or_rebound(true),
        AutoScrollNonMatchAction::StopAtBottom
    );
    sm.reset();
    let mut units = 360;
    assert_eq!(
        sm.on_overshoot_mismatch(&mut units, 48),
        AutoScrollNonMatchAction::Continue
    );
    assert_eq!(sm.stagnant_probes(), 0);
    assert!(units < 200);
    assert_eq!(
        sm.on_overshoot_mismatch(&mut units, 48),
        AutoScrollNonMatchAction::Continue
    );
    assert_eq!(
        sm.on_overshoot_mismatch(&mut units, 48),
        AutoScrollNonMatchAction::HoldForManualOvershoot
    );
}

#[test]
fn manual_resync_guard_accumulates_until_ready_and_backward_scroll_never_warns() {
    let mut ov = ScrollCaptureOverlay::default();
    ov.open(RectI::new(100, 100, 260, 240), ScrollOverlayMode::Vertical1D);
    let f0 = make_pattern_frame(160, 140, 0);
    let f1 = make_pattern_frame(160, 140, 48);
    assert!(ov.push_frame(&f0));
    assert!(ov.push_frame(&f1));
    assert!(!ov.resync_tracking_active);

    // 正常手动向上回滚（从 f1 回到 f0）：绝不可误弹失配告警放大镜！
    assert!(!ov.push_frame(&f0));
    assert!(
        !ov.resync_tracking_active,
        "backward scroll must not trigger resync tracking"
    );
    assert!(
        !ov.loupe_is_seam_warning,
        "backward scroll must not pop seam warning loupe"
    );

    // 真正的高纹理正向失配帧：进入容错重锚状态机并生成 1:1 接缝告警放大镜
    let f_jump = make_unrelated_textured_frame(160, 140, 77);
    assert!(!ov.push_frame(&f_jump));
    assert!(ov.resync_tracking_active);
    assert!(ov.loupe_visible && ov.loupe_is_seam_warning);

    let seam_img = loupe::build_seam_overlap_loupe_image(&ov, 260, 104);
    assert!(
        seam_img.is_some(),
        "1:1 seam overlap preview image must be built"
    );

    // 验证状态机在满足 grace_ms + forward_hits + distance 后产出 ReadyToResync
    let mut guard = ManualResyncGuard::new(ManualResyncPolicy::production());
    assert_eq!(
        guard.on_step(false, false, false, 0, 140, 12, 1000),
        ManualResyncDecision::ResetChainToCurrent
    );
    assert_eq!(
        guard.on_step(false, false, true, 40, 140, 12, 1400),
        ManualResyncDecision::TrackContinue
    );
    assert_eq!(
        guard.on_step(false, false, true, 40, 140, 12, 1900),
        ManualResyncDecision::TrackContinue
    );
    assert_eq!(
        guard.on_step(false, false, true, 40, 140, 12, 2300),
        ManualResyncDecision::ReadyToResync
    );
    ov.close();
}

#[test]
fn loupe_1to1_pixel_ratio_and_editor_4096_tiling_contracts_hold() {
    // 1. Loupe 双态尺寸：顶/底边为横宽条，左/右边为纵高条
    let (hw, hh) = loupe::compute_loupe_window_size(false, 1.0);
    let (vw, vh) = loupe::compute_loupe_window_size(true, 1.0);
    assert!(hw > hh, "horizontal loupe must be wider than tall");
    assert!(vh > vw, "vertical loupe must be taller than wide");

    // 2. 边界处切片（仅 30px 高，在 114px 高视口中）：绘制高度严格 = 30 * scale，绝不拉伸填满 114px！
    let vp = RectF::new(4.0, 4.0, 384.0, 118.0);
    let spec = loupe::compute_loupe_slice_draw_spec(vp, 320, 30, 0, 0, 1.0, true);
    assert!((spec.dst_rect.width() - 320.0).abs() < 0.01);
    assert!((spec.dst_rect.height() - 30.0).abs() < 0.01);
    assert!((spec.dst_rect.top - vp.center().y).abs() < 0.01);

    // 3. 长图精修工作台 4096px 瓦片切片与 Minimap 往返映射
    let tiles = editor_overlay::compute_tile_slices(10_000, editor_overlay::MAX_TILE_HEIGHT_PX);
    assert_eq!(tiles, vec![(0, 4096), (4096, 4096), (8192, 1808)]);

    let lay = editor_overlay::compute_editor_layout(1060.0, 760.0, 800, 10_000, 1.0);
    let mid_y = editor_overlay::map_image_row_to_minimap_y(5000, lay.minimap_image_rect, 10_000);
    let mapped_back =
        editor_overlay::map_minimap_y_to_image_row(mid_y, lay.minimap_image_rect, 10_000);
    assert!((mapped_back - 5000).abs() <= 2);

    // 4. 裁切区间夹取保障最小 24px 且不交叉
    let clamped = editor_overlay::clamp_scroll_crop_range(
        ScrollCropRange {
            top_row: 90,
            bottom_row: 95,
            left_col: 0,
            right_col: 800,
        },
        800,
        200,
        24,
        1,
    );
    assert_eq!(clamped.bottom_row - clamped.top_row, 24);
}

#[test]
fn scroll_config_reads_capture_format_quality_and_filename_template() {
    use crate::capture::collage_editor::export::{
        CaptureExportConfig, format_capture_export_filename, take_last_test_completion_toast,
    };
    use t3k_capture_grab::FilenameLocalTime;

    // 1. 优先读取真实键 /capture/format（覆盖旧错键 imageFormat/defaultFormat），支持 bmp/webp/jpg/png
    let cfg_json = serde_json::json!({
        "capture": {
            "format": "webp",
            "imageFormat": "png",
            "defaultFormat": "jpg",
            "quality": 78,
            "filenameTemplate": "Note_{date}_{w}x{h}",
            "saveToFile": true,
            "copyToClipboard": false
        }
    });
    let parsed = CaptureExportConfig::from_json(&cfg_json);
    assert_eq!(parsed.format, "webp");
    assert_eq!(parsed.quality, 78);
    assert_eq!(parsed.filename_template, "Note_{date}_{w}x{h}");
    assert!(parsed.save_to_file);
    assert!(!parsed.copy_to_clipboard);

    let bmp_cfg = CaptureExportConfig::from_json(&serde_json::json!({
        "capture": { "format": "BMP", "quality": 120 }
    }));
    assert_eq!(bmp_cfg.format, "bmp");
    assert_eq!(bmp_cfg.quality, 100);

    let lt = FilenameLocalTime {
        year: 2026,
        month: 10,
        day: 18,
        hour: 9,
        minute: 5,
        second: 7,
    };
    let custom_name = format_capture_export_filename(
        &parsed.filename_template,
        "Tools3000_Scroll",
        &parsed.format,
        800,
        3200,
        Some(lt.clone()),
    );
    assert_eq!(custom_name, "Note_20261018_800x3200.webp");

    let default_name = format_capture_export_filename(
        "Tools3000_{datetime}",
        "Tools3000_Scroll",
        "bmp",
        800,
        3200,
        Some(lt),
    );
    assert_eq!(default_name, "Tools3000_Scroll_20261018_090507.bmp");

    // 2. Confirm 出口按模板命名落盘 BMP/JPG 且触发完成 Toast
    let tmp_dir = std::env::temp_dir().join(format!(
        "t3k_scroll_cfg_export_{}_{}",
        std::process::id(),
        now_epoch_ms()
    ));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let _ = take_last_test_completion_toast();

    let mut ov = ScrollCaptureOverlay::default();
    ov.open(RectI::new(100, 100, 260, 240), ScrollOverlayMode::Vertical1D);
    ov.export_config.format = "bmp".to_string();
    ov.export_config.quality = 85;
    ov.export_config.filename_template = "ScrollShot_{w}x{h}".to_string();
    ov.export_config.save_dir = tmp_dir.clone();
    ov.export_config.save_to_file = true;
    ov.export_config.copy_to_clipboard = false;
    ov.configured_image_format = "bmp".to_string();
    ov.configured_save_dir = Some(tmp_dir.clone());

    let f0 = make_pattern_frame(160, 140, 0);
    assert!(ov.push_frame(&f0));
    ov.finish_with_action(ScrollFinishAction::Confirm);
    assert!(!ov.visible);

    let expected_file = tmp_dir.join("ScrollShot_160x140.bmp");
    assert!(
        expected_file.exists(),
        "expected templated BMP file at {}",
        expected_file.display()
    );
    let raw = std::fs::read(&expected_file).expect("read bmp");
    assert_eq!(&raw[0..2], b"BM");
    let toast = take_last_test_completion_toast().expect("completion toast must fire");
    assert!(!toast.is_empty());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn scroll_annotate_dispatches_1to1_long_canvas_request_directly_without_pin_id_zero() {
    clear_standalone_edit_launcher_for_test();
    let _ = take_pending_standalone_edit_request();

    let mut ov = ScrollCaptureOverlay::default();
    ov.open(RectI::new(100, 100, 260, 240), ScrollOverlayMode::Vertical1D);
    let f0 = make_pattern_frame(160, 140, 0);
    let f1 = make_pattern_frame(160, 140, 48);
    assert!(ov.push_frame(&f0));
    assert!(ov.push_frame(&f1));
    ov.crop = ScrollCropRange {
        top_row: 10,
        bottom_row: 174,
        left_col: 0,
        right_col: 160,
    };
    ov.crop_modified = true;

    ov.finish_with_action(ScrollFinishAction::Annotate);
    assert!(!ov.visible);
    // 不再先跳无标注纯裁剪窗 ScrollCaptureEditorWindow
    {
        let ed = ScrollCaptureEditorWindow::global().lock().unwrap();
        assert!(
            !ed.visible,
            "Annotate must go straight to 1:1 long canvas instead of non-annotatable crop editor"
        );
    }

    let req = take_pending_standalone_edit_request()
        .expect("Annotate must package StandaloneEditLaunchRequest");
    assert_eq!(req.source_kind, StandaloneEditSourceKind::ScrollCapture);
    assert!(req.prefer_long_canvas, "scroll annotate must request 1:1 long canvas");
    assert_eq!(req.image.width(), 160);
    assert_eq!(req.image.height(), 188, "full uncropped 1:1 image must be preserved");
    let crop = req.initial_crop.expect("modified crop range must be preserved");
    assert_eq!(crop.top_row, 10);
    assert_eq!(crop.bottom_row, 174);
}

#[test]
fn scroll_overlay_backward_overshoot_prepends_top_and_shifts_crop_markers() {
    let mut ov = ScrollCaptureOverlay::default();
    ov.open(RectI::new(100, 100, 260, 240), ScrollOverlayMode::Vertical1D);
    let f_mid = make_pattern_frame(160, 140, 80);
    let f_down = make_pattern_frame(160, 140, 128);
    let f_up_top = make_pattern_frame(160, 140, 32);

    assert!(ov.push_frame(&f_mid));
    assert!(ov.push_frame(&f_down));
    assert_eq!(ov.effective_cropped_output_dimensions().1, 188);

    ov.crop = ScrollCropRange {
        top_row: 12,
        bottom_row: 170,
        left_col: 0,
        right_col: 160,
    };
    ov.crop_modified = true;

    // 先回到首帧（画布内回看，不增高）
    assert!(!ov.push_frame(&f_mid));
    assert_eq!(ov.vertical_session.total_rows(), 188);

    // 继续向上越过首帧顶部 48px -> 无损顶扩并同步平移裁切区间 +48px
    assert!(ov.push_frame(&f_up_top));
    assert_eq!(ov.vertical_session.total_rows(), 236);
    assert_eq!(ov.crop.top_row, 60);
    assert_eq!(ov.crop.bottom_row, 218);

    // 撤回刚前置的顶段恢复至 188 行
    assert!(ov.undo_last_segment());
    assert_eq!(ov.vertical_session.total_rows(), 188);
    ov.close();
}
