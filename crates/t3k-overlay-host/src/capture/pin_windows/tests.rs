//! 贴图宿主与底层引擎接线防回退单元测试 (`pin_windows/tests.rs`)。

use super::*;
use crate::capture::inplace_translate_flow::{InPlaceTranslateMode, OcrLineBox};
use crate::ledger_restore::{LedgerPinRecord, LedgerRectDto, RestoredPinEntry};
use crate::native_win::lock_test_ui;
use t3k_capture_pin::PinMemoryGovernor;
use windows::Win32::UI::WindowsAndMessaging::{
    CS_DBLCLKS, GCL_STYLE, GWL_EXSTYLE, GetClassLongPtrW, GetWindowLongPtrW, WS_EX_TRANSPARENT,
};

fn make_solid_image(w: u32, h: u32, b: u8, g: u8, r: u8, a: u8) -> ImageBuf {
    ImageBuf::filled_bgra(w, h, t3k_graphics::PixelFormat::Bgra8Premul, [b, g, r, a])
        .expect("ImageBuf::filled_bgra")
}

#[test]
fn autofit_fine_zoom_fold_transform_f2_note_and_modeless_edit_flow() {
    let _ui_guard = lock_test_ui();
    close_all_pins();

    // 1) 4K 图像自动适配 <= 85% 工作区，且启用 CS_DBLCLKS 双击消息
    let huge_img = make_solid_image(3840, 2160, 20, 120, 220, 255);
    let huge_pin = create_pin_from_image(
        None,
        huge_img,
        RectI::from_xywh(120, 120, 3840, 2160),
        String::new(),
        String::new(),
        false,
    )
    .expect("create_pin_from_image 4K");
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&huge_pin).expect("pin exists");
        let work = query_work_area_for_rect(inst.rect);
        assert!(inst.rect.width() <= ((work.width() as f32) * 0.86).ceil() as i32);
        assert!(inst.rect.height() <= ((work.height() as f32) * 0.86).ceil() as i32);
        assert!(inst.hwnd_raw != 0);
        // 验证 CS_DBLCLKS 已激活，彻底修复双击 100% 失效
        let cls_style =
            unsafe { GetClassLongPtrW(HWND(inst.hwnd_raw as *mut std::ffi::c_void), GCL_STYLE) }
                as u32;
        assert_ne!(cls_style & CS_DBLCLKS.0, 0, "PinWindow class must have CS_DBLCLKS");
        // 新建贴图默认未分组且不把分组栏模式强改离 Off
        assert!(inst.group_id.is_empty());
    }
    let _ = close_pin_window(huge_pin);

    // 2) 创建标准尺寸贴图测试 Alt 1% 精细缩放与普通 10% 缩放 + HUD 自动过期清除
    let std_img = make_solid_image(480, 320, 20, 120, 220, 255);
    let pin_id = create_pin_from_image(
        None,
        std_img,
        RectI::from_xywh(160, 160, 480, 320),
        String::new(),
        String::new(),
        false,
    )
    .expect("create_pin_from_image std");
    let base_zoom = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.get(&pin_id).unwrap().zoom_scale
    };
    assert!((base_zoom - 1.0).abs() < 0.001);
    handle_pin_zoom_wheel_at(pin_id, 120, true, Some((240.0, 240.0)));
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get_mut(&pin_id).unwrap();
        assert!((inst.zoom_scale - 1.01).abs() < 0.015, "fine zoom={}", inst.zoom_scale);
        assert!(!inst.zoom_hud_text.is_empty());
        // 模拟定时器到期：HUD 必须被彻底清空
        inst.zoom_hud_until_ms = now_epoch_ms().saturating_sub(1);
    }
    assert!(expire_pin_hud_if_due(pin_id));
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(inst.zoom_hud_text.is_empty());
        assert_eq!(inst.zoom_hud_until_ms, 0);
    }

    // 3) 显著性折叠胶囊与零漂移展开 + >120ms 偷窥窗
    let unfolded_before = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.get(&pin_id).unwrap().rect
    };
    toggle_pin_fold(pin_id);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(inst.collapsed);
        assert!(inst.fold_crop_plan.is_some());
    }
    update_pin_fold_peek_hover(pin_id, true);
    std::thread::sleep(std::time::Duration::from_millis(135));
    update_pin_fold_peek_hover(pin_id, true);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        assert!(reg.instances.get(&pin_id).unwrap().fold_peek.visible);
    }
    update_pin_fold_peek_hover(pin_id, false);
    toggle_pin_fold(pin_id);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(!inst.collapsed);
        assert!(!inst.fold_peek.visible);
        assert_eq!(inst.rect, unfolded_before);
    }

    // 4) 旋转/翻转/灰度/反色
    rotate_pin_cw(pin_id);
    flip_pin_horizontal(pin_id);
    toggle_pin_grayscale(pin_id);
    toggle_pin_invert(pin_id);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert_eq!(inst.rotation_deg, 90);
        assert!(inst.flip_h);
        assert!(inst.grayscale);
        assert!(inst.inverted);
        assert!(inst.transformed_cache.is_some());
    }

    // 5) F2 备注弹窗打开时强制隐藏悬浮条，提交后显式展示字幕条
    handle_pin_click_action(pin_id);
    handle_pin_f2_shortcut(pin_id);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(inst.note_popup.open);
        assert!(!inst.floating_bar.visible);
    }
    handle_pin_note_commit(pin_id, "验收备注".to_string());
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(!inst.note_popup.open);
        assert!(inst.note_caption.visible);
        assert_eq!(inst.note_caption.caption, "验收备注");
    }

    // 6) 非模态二次标注：扩画布更新 (含滤镜归零与显式新矩形回写) + Esc/None 恢复
    let bigger = make_solid_image(420, 260, 10, 200, 30, 255);
    finish_modeless_pin_edit_with_rect(
        pin_id,
        Some(bigger),
        Some(RectI::from_xywh(140, 140, 420, 260)),
    );
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert_eq!(inst.base_width, 420);
        assert_eq!(inst.base_height, 260);
        assert_eq!(inst.rect, RectI::from_xywh(140, 140, 420, 260));
        assert!((inst.zoom_scale - 1.0).abs() < 0.001);
        assert_eq!(inst.rotation_deg, 0);
        assert!(!inst.flip_h);
        assert!(!inst.grayscale);
        assert!(!inst.inverted);
        assert!(inst.note_caption.visible);
    }
    finish_modeless_pin_edit(pin_id, None);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(!inst.all_hidden);
        assert!(inst.note_caption.visible);
    }

    close_all_pins();
    assert_eq!(live_pin_count(), 0);
}

#[test]
fn ledger_restore_batch_restores_8_pins_with_transforms_under_50ms() {
    let _ui_guard = lock_test_ui();
    close_all_pins();

    let img = make_solid_image(160, 100, 40, 80, 160, 255);
    let entries: Vec<RestoredPinEntry> = (1..=8)
        .map(|idx| RestoredPinEntry {
            record: LedgerPinRecord {
                pin_id: 9000 + idx,
                rect: LedgerRectDto {
                    x: 80 + (idx as i32) * 30,
                    y: 80 + (idx as i32) * 20,
                    width: 160,
                    height: 100,
                },
                dpi: 96,
                opacity: 0.9,
                zoom_scale: 1.0,
                collapsed: false,
                locked: idx % 2 == 0,
                click_through: false,
                group_id: "group_test".to_string(),
                note_text: format!("pin-{idx}"),
                shm_mapping_name: String::new(),
                sidecar_key: String::new(),
                width: 160,
                height: 100,
                stride: 160 * 4,
                color_profile_crc: 0,
                rotation_deg: if idx == 1 { 90 } else { 0 },
                flip_h: idx == 1,
                flip_v: false,
                grayscale: idx == 2,
                inverted: idx == 3,
                translate_mode: "bilingual".to_string(),
                translate_target_lang: "en".to_string(),
                clipboard_item_id: 700 + idx,
                content_hash: format!("hash_{idx}"),
            },
            image: img.clone(),
            no_activate: true,
        })
        .collect();

    let _ = OverlayThemeHub::global().snapshot();
    crate::native_win::with_overlay_gfx(|_| {});
    apply_restored_pins_from_ledger(&[]);

    struct CleanupPins;
    impl Drop for CleanupPins {
        fn drop(&mut self) {
            close_all_pins();
        }
    }
    let _cleanup = CleanupPins;

    let t0 = std::time::Instant::now();
    apply_restored_pins_from_ledger(&entries);
    let elapsed_ms = t0.elapsed().as_millis();
    assert_eq!(live_pin_count(), 8);
    assert!(
        elapsed_ms < 50,
        "8-pin ledger restore took {elapsed_ms}ms (limit < 50ms)"
    );

    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let p1 = reg.instances.get(&9001).unwrap();
        assert_eq!(p1.rotation_deg, 90);
        assert!(p1.flip_h);
        assert!(matches!(p1.translate_state.mode, InPlaceTranslateMode::Bilingual));
        assert_eq!(p1.translate_bar.target_lang, "en");
        assert!(reg.instances.get(&9002).unwrap().grayscale);
        assert!(reg.instances.get(&9003).unwrap().inverted);
        assert_ne!(p1.note_caption.hwnd_raw, 0);
        assert_ne!(p1.translate_bar.hwnd_raw, 0);
        assert_eq!(p1.clipboard_item_id, 701);
        assert_eq!(p1.content_hash, "hash_1");
    }
}

#[test]
fn create_pin_from_clipboard_color_and_text_preserves_drop_anchor_and_note_meta() {
    let _ui_guard = lock_test_ui();
    close_all_pins();

    struct CleanupPins;
    impl Drop for CleanupPins {
        fn drop(&mut self) {
            close_all_pins();
        }
    }
    let _cleanup = CleanupPins;

    let color_pin = create_pin_from_shm_or_clipboard(&json!({
        "kind": "color",
        "colorHex": "#10B981",
        "text": "#10B981",
        "note": "品牌主色",
        "clipboardItemId": 4201,
        "contentHash": "sha256_color_4201",
        "dropX": 480,
        "dropY": 360
    }))
    .expect("create color pin");
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&color_pin).expect("color pin exists");
        assert_eq!(inst.clipboard_item_id, 4201);
        assert_eq!(inst.content_hash, "sha256_color_4201");
        assert_eq!(inst.note_caption.caption, "品牌主色");
        assert!(inst.rect.width() >= 200);
    }

    let text_pin = create_pin_from_shm_or_clipboard(&json!({
        "kind": "text",
        "text": "第一行剪贴板内容\n第二行待参考内容",
        "clipboardItemId": 4202,
        "contentHash": "sha256_text_4202"
    }))
    .expect("create text pin");
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&text_pin).expect("text pin exists");
        assert_eq!(inst.clipboard_item_id, 4202);
        assert_eq!(inst.content_hash, "sha256_text_4202");
    }
}

#[test]
fn click_through_syncs_ws_ex_transparent_and_cancel_all_unlocks_safely() {
    let _ui_guard = lock_test_ui();
    close_all_pins();
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            close_all_pins();
        }
    }
    let _c = Cleanup;

    let img = make_solid_image(120, 90, 30, 100, 180, 255);
    let p1 = create_pin_from_image(
        None,
        img.clone(),
        RectI::from_xywh(120, 120, 120, 90),
        String::new(),
        String::new(),
        false,
    )
    .unwrap();
    let p2 = create_pin_from_image(
        None,
        img,
        RectI::from_xywh(280, 120, 120, 90),
        String::new(),
        String::new(),
        false,
    )
    .unwrap();

    toggle_pin_click_through(p1);
    toggle_pin_click_through(p2);
    let hwnd1 = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&p1).unwrap();
        assert!(inst.click_through);
        inst.hwnd_raw
    };
    let ex_on = unsafe { GetWindowLongPtrW(HWND(hwnd1 as *mut std::ffi::c_void), GWL_EXSTYLE) }
        as u32;
    assert_ne!(ex_on & WS_EX_TRANSPARENT.0, 0, "must set WS_EX_TRANSPARENT");

    // 紧急解锁全部穿透贴图
    let restored = cancel_all_click_through();
    assert_eq!(restored, 2);
    let ex_off = unsafe { GetWindowLongPtrW(HWND(hwnd1 as *mut std::ffi::c_void), GWL_EXSTYLE) }
        as u32;
    assert_eq!(ex_off & WS_EX_TRANSPARENT.0, 0, "must clear WS_EX_TRANSPARENT");
}

#[test]
fn text_replace_apply_ocr_annotate_undo_redo_and_merge_collage_flow() {
    let _ui_guard = lock_test_ui();
    close_all_pins();
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            close_all_pins();
            if let Ok(mut ed) = crate::capture::collage_editor::CollageEditorWindow::global().lock() {
                ed.close();
            }
        }
    }
    let _c = Cleanup;

    let img = make_solid_image(240, 120, 240, 240, 240, 255);
    let p1 = create_pin_from_image(
        None,
        img.clone(),
        RectI::from_xywh(100, 100, 240, 120),
        String::new(),
        String::new(),
        false,
    )
    .unwrap();

    // 1) 单张贴图合并拼图必须报错拦截
    assert!(merge_all_pins_to_collage().is_err());

    // 2) OCR 选字 H/W/U 批注 + Ctrl+Z 撤销 + Ctrl+Y 重做本地闭环
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get_mut(&p1).unwrap();
        let line = OcrLineBox {
            rect: RectI::new(20, 30, 180, 60),
            text: "Hello World".to_string(),
            char_boxes: vec![RectI::new(20, 30, 180, 60)],
            detected_lang: "en".to_string(),
        };
        inst.ocr_lines = vec![line.clone()];
        inst.text_replace_state.line_boxes = vec![line];
        inst.ocr_selection_mode = true;
        inst.ocr_selected_rects = vec![RectI::new(20, 30, 180, 60)];
        inst.ocr_selected_text = "Hello World".to_string();
    }
    annotate_pin_selected_text(p1, "highlight");
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&p1).unwrap();
        assert_eq!(inst.markup_elements.len(), 1);
        assert_eq!(inst.undo_stack.len(), 1);
    }
    undo_pin_markup(p1);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&p1).unwrap();
        assert_eq!(inst.markup_elements.len(), 0);
        assert_eq!(inst.redo_stack.len(), 1);
    }
    redo_pin_markup(p1);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        assert_eq!(reg.instances.get(&p1).unwrap().markup_elements.len(), 1);
    }

    // 3) 真实接线 apply_pin_text_replace_on_line 改字并入撤销栈
    apply_pin_text_replace_on_line(p1, 0, "Tools3000").expect("apply_pin_text_replace_on_line");
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&p1).unwrap();
        assert!(!inst.text_replace_mode);
        assert!(inst.undo_stack.len() >= 2);
    }

    // 4) 第二张贴图加入后合并拼图成功打开 CollageEditorWindow，且网格整理不重叠
    let p2 = create_pin_from_image(
        None,
        img,
        RectI::from_xywh(100, 100, 240, 120),
        String::new(),
        String::new(),
        false,
    )
    .unwrap();
    let merged = merge_all_pins_to_collage().expect("merge >= 2 pins to collage");
    assert_eq!(merged, 2);

    arrange_all_pins();
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let r1 = reg.instances.get(&p1).unwrap().rect;
        let r2 = reg.instances.get(&p2).unwrap().rect;
        assert!(!r1.intersects(r2), "grid arranged pins must not overlap: {r1:?} vs {r2:?}");
    }
}

#[test]
fn engines_gif_decoder_spawn_calculator_and_memory_governor_are_wired() {
    let _ui_guard = lock_test_ui();
    close_all_pins();
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            close_all_pins();
            let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
            reg.memory_governor = PinMemoryGovernor::default();
        }
    }
    let _c = Cleanup;

    // 1) PinGifDecoder 动图贴图解码与帧调度推进验证（零外部依赖构造合法 1x1 三帧 GIF89a）
    let mut gif_bytes: Vec<u8> = vec![
        b'G', b'I', b'F', b'8', b'9', b'a', // Header
        0x01, 0x00, 0x01, 0x00, 0x91, 0x00, 0x00, // 1x1, 4-color GCT
        255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255, // RGB palette
        0x21, 0xFF, 0x0B, b'N', b'E', b'T', b'S', b'C', b'A', b'P', b'E', b'2', b'.', b'0', 0x03,
        0x01, 0x00, 0x00, 0x00, // NETSCAPE2.0 无限循环
    ];
    for idx in 0..3u8 {
        let low = 0x44u8 | ((idx & 0x07) << 3);
        gif_bytes.extend_from_slice(&[
            0x21, 0xF9, 0x04, 0x04, 0x04, 0x00, 0x00, 0x00, // GCE: Keep, delay=40ms
            0x2C, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, // 1x1 Image Descriptor
            0x02, 0x02, low, 0x01, 0x00, // LZW: Clear(4), idx, EOI(5)
        ]);
    }
    gif_bytes.push(0x3B); // Trailer
    let gif_pin = create_pin_from_gif_bytes(&gif_bytes, None, String::new(), false)
        .expect("create_pin_from_gif_bytes");
    assert_eq!(tick_gif_animations(50), 1);
    assert!(toggle_pin_gif_playback(gif_pin));
    assert_eq!(tick_gif_animations(50), 0);

    // 2) PinMemoryGovernor 热冷无损压缩接入验证
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.memory_governor = PinMemoryGovernor::with_budget(20_000);
    }
    let big1 = make_solid_image(128, 128, 10, 20, 30, 255); // 64KB
    let p1 = create_pin_from_image(
        None,
        big1.clone(),
        RectI::from_xywh(100, 100, 128, 128),
        String::new(),
        String::new(),
        false,
    )
    .unwrap();
    let _p2 = create_pin_from_image(
        None,
        big1,
        RectI::from_xywh(260, 100, 128, 128),
        String::new(),
        String::new(),
        false,
    )
    .unwrap();
    let (compressed, freed) = enforce_pin_memory_budget();
    let any_cold = {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        reg.instances.values().any(|i| i.is_image_cold())
    };
    assert!(compressed > 0 || any_cold || freed > 0);
    let _ = close_pin_window(p1);
}
