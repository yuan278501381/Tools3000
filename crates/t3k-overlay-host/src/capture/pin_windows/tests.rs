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

    // 6) 非模态二次标注：保持正交滤镜与缩放倍率，支持扩画布新矩形回写 + Esc/None 无损恢复
    let bigger = make_solid_image(420, 260, 10, 200, 30, 255);
    finish_modeless_pin_edit_with_rect(
        pin_id,
        Some(bigger),
        Some(RectI::from_xywh(140, 140, 420, 260)),
    );
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        // 旋转 90° 在未经过 prepare_pin_reedit_payload 时保留正交变换，尺寸按旋转与倍率一致；滤镜 grayscale/inverted 正交保留！
        assert!(inst.grayscale);
        assert!(inst.inverted);
        assert!(inst.clean_base_image.is_some());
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

    // 验证批量恢复创建的延迟占位子窗在异步 D2D 渲染触发后可无缝升级为标准顶层 WS_POPUP | WS_EX_LAYERED 浮窗
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let p1 = reg.instances.get_mut(&9001).unwrap();
        sync_pin_note_caption_window(p1).expect("promote deferred note caption");
        sync_pin_translate_bar_window(p1).expect("promote deferred translate bar");
        let note_h = HWND(p1.note_caption.hwnd_raw as *mut std::ffi::c_void);
        let tr_h = HWND(p1.translate_bar.hwnd_raw as *mut std::ffi::c_void);
        let note_ex = unsafe { GetWindowLongPtrW(note_h, GWL_EXSTYLE) as u32 };
        let tr_ex = unsafe { GetWindowLongPtrW(tr_h, GWL_EXSTYLE) as u32 };
        assert_ne!(
            note_ex & windows::Win32::UI::WindowsAndMessaging::WS_EX_LAYERED.0,
            0,
            "升级后的备注字幕窗必须具备 WS_EX_LAYERED"
        );
        assert_ne!(
            tr_ex & windows::Win32::UI::WindowsAndMessaging::WS_EX_LAYERED.0,
            0,
            "升级后的翻译条窗必须具备 WS_EX_LAYERED"
        );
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
        assert!(inst.is_text_card);
        assert_eq!(inst.pinned_source_text, "第一行剪贴板内容\n第二行待参考内容");
        assert_eq!(inst.ocr_lines.len(), 2);
        assert_eq!(inst.ocr_lines[0].text, "第一行剪贴板内容");
        assert_eq!(inst.ocr_lines[1].text, "第二行待参考内容");
        assert!(inst.content_fingerprint != 0);
        assert!(inst.live_ocr_auto_triggered);
    }

    // 文本卡片不应进入原位改字，但允许切换划选原文模式
    edit_and_ocr::start_pin_text_replace(text_pin);
    edit_and_ocr::toggle_pin_ocr_mode(text_pin);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&text_pin).expect("text pin exists");
        assert!(!inst.text_replace_mode);
        assert!(inst.ocr_selection_mode);
        assert!(!inst.ocr_loading);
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
    let _collage_serial = crate::capture::collage_editor::test_collage_global_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    close_all_pins();
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            close_all_pins();
            crate::capture::collage_editor::close_collage_editor_unlocked();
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

#[test]
fn lossless_reedit_preserves_clean_base_vectors_filters_translation_and_zoomed_coords() {
    use t3k_capture_markup::{MarkupColor, MarkupElement, MarkupRasterizer, MarkupTool, PointI};

    let _ui_guard = lock_test_ui();
    close_all_pins();
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            close_all_pins();
        }
    }
    let _c = Cleanup;

    // 1) 构造 1000x800 贴图并挂载初始矢量图层，开启反色 + 灰度 + 原位译图，并缩放至 0.5x (500x400)
    let clean_base = make_solid_image(1000, 800, 220, 180, 140, 255);
    let mut el1 = MarkupElement::new(1, MarkupTool::Rectangle);
    el1.start_pt = PointI::new(40, 40);
    el1.end_pt = PointI::new(240, 180);
    el1.color = MarkupColor::RED;
    let composited1 = MarkupRasterizer::composite(&clean_base, &[el1.clone()]).unwrap();
    let translated_fake = make_solid_image(1000, 800, 20, 240, 20, 255);

    let pin_id = create_pin_from_image(
        None,
        composited1,
        RectI::from_xywh(200, 120, 1000, 800),
        String::new(),
        String::new(),
        false,
    )
    .unwrap();
    {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get_mut(&pin_id).unwrap();
        inst.clean_base_image = Some(clean_base.clone());
        inst.markup_elements = vec![el1.clone()];
        inst.translate_state.rendered_translated = Some(translated_fake);
        inst.translate_state.mode = InPlaceTranslateMode::Translated;
        inst.translate_bar.showing_translation = true;
    }
    toggle_pin_invert(pin_id);
    toggle_pin_grayscale(pin_id);
    set_pin_zoom(pin_id, 0.5);

    // 2) 进入二次编辑：必须拿到干净底图 (未反色/未压平/未烘焙译图) + 完整矢量 + 1:1 1000x800 编辑区！
    let payload = prepare_pin_reedit_payload(pin_id).expect("prepare_pin_reedit_payload");
    assert_eq!(payload.clean_base_image.width(), 1000);
    assert_eq!(payload.clean_base_image.height(), 800);
    assert_eq!(payload.markup_elements.len(), 1);
    assert_eq!(payload.base_canvas_rect.width(), 1000);
    assert_eq!(payload.base_canvas_rect.height(), 800);
    assert!((payload.original_zoom_scale - 0.5).abs() < 0.01);
    // 验证干净底图首像素仍是原始 (220,180,140) 而非反色或绿色译图
    let p0 = &payload.clean_base_image.row(0)[0..4];
    assert_eq!(&p0[0..3], &[220, 180, 140]);

    // 3) 模拟新增第 2 个矢量后无损回写：必须保留 clean_base_image + 2 个矢量 + 正交滤镜 + 原位译图 Tab 切换 + 原 0.5x 缩放不裁切！
    let mut el2 = MarkupElement::new(2, MarkupTool::Arrow);
    el2.start_pt = PointI::new(300, 300);
    el2.end_pt = PointI::new(600, 500);
    el2.color = MarkupColor::BLUE;
    assert!(apply_edited_markup(
        pin_id,
        payload.clean_base_image.clone(),
        None,
        vec![el1, el2],
        Some(payload.base_canvas_rect),
    ));

    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(!inst.all_hidden);
        assert_eq!(inst.base_width, 1000);
        assert_eq!(inst.base_height, 800);
        assert!((inst.zoom_scale - 0.5).abs() < 0.01);
        assert_eq!((inst.rect.width(), inst.rect.height()), (500, 400));
        assert!(inst.clean_base_image.is_some());
        assert_eq!(inst.markup_elements.len(), 2);
        // 正交滤镜保持开启且可无损关闭
        assert!(inst.inverted && inst.grayscale);
        // 同尺寸下译图状态保持可 Tab 切换
        assert!(inst.has_translation_result());
    }
    assert!(toggle_pin_translation_overlay(pin_id));
    toggle_pin_invert(pin_id);
    toggle_pin_grayscale(pin_id);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(!inst.inverted && !inst.grayscale);
        assert!(matches!(inst.translate_state.mode, InPlaceTranslateMode::Source));
    }
}

#[test]
fn sidecar_restore_writes_back_to_pin_and_respects_keep_layers_and_replace_base() {
    use std::sync::Arc;
    use t3k_capture_markup::{MarkupColor, MarkupElement, MarkupRasterizer, MarkupTool, PointI};
    use t3k_config::ConfigStore;

    let _ui_guard = lock_test_ui();
    close_all_pins();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            close_all_pins();
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let tmp = std::env::temp_dir().join(format!("t3k_pin_sidecar_rt_{}", now_epoch_ms()));
    let _cleanup = Cleanup(tmp.clone());

    let clean = make_solid_image(120, 80, 200, 210, 220, 255);
    let mut e1 = MarkupElement::new(1, MarkupTool::Rectangle);
    e1.start_pt = PointI::new(8, 8);
    e1.end_pt = PointI::new(48, 36);
    e1.color = MarkupColor::RED;
    let rend1 = MarkupRasterizer::composite(&clean, &[e1.clone()]).unwrap();

    let mut e2 = MarkupElement::new(2, MarkupTool::Ellipse);
    e2.start_pt = PointI::new(50, 20);
    e2.end_pt = PointI::new(100, 64);
    e2.color = MarkupColor::GREEN;
    let rend2 = MarkupRasterizer::composite(&clean, &[e1.clone(), e2.clone()]).unwrap();

    // 1) keepEditableLayers=false 隐私开关必须阻止落盘
    let cfg_off = Arc::new(ConfigStore::from_value(json!({
        "capture": { "keepEditableLayers": false }
    })));
    let store_off = MarkupSidecarStore::new(tmp.join("off"), cfg_off);
    assert!(save_pin_sidecar_with_store(&store_off, &rend1, &clean, &[e1.clone()]).is_none());

    // 2) keepEditableLayers=true + replace_base 策略：写入第 2 版时必须自动修剪第 1 版同底图侧车
    let cfg_rep = Arc::new(ConfigStore::from_value(json!({
        "capture": {
            "keepEditableLayers": true,
            "reannotateClipboardPolicy": "replace_base"
        }
    })));
    let store_rep = MarkupSidecarStore::new(tmp.join("rep"), cfg_rep);
    let s1 = save_pin_sidecar_with_store(&store_rep, &rend1, &clean, &[e1.clone()]).unwrap();
    assert!(s1.saved);
    let s2 = save_pin_sidecar_with_store(&store_rep, &rend2, &clean, &[e1.clone(), e2]).unwrap();
    assert!(s2.saved);
    assert!(store_rep.load_sidecar_by_hash(&s1.rendered_hash).unwrap().is_none());
    assert!(store_rep.load_sidecar_by_hash(&s2.rendered_hash).unwrap().is_some());

    // 3) restore_pin_sidecar_for_f3 必须真正把 clean_base 与 markup_elements 写回 PinHostInstance
    let pin_id = create_pin_from_image(
        None,
        rend2,
        RectI::from_xywh(120, 120, 120, 80),
        String::new(),
        String::new(),
        false,
    )
    .unwrap();
    let restored = restore_pin_sidecar_for_f3(&store_rep, pin_id).expect("sidecar restored");
    assert_eq!(restored.elements.len(), 2);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(inst.clean_base_image.is_some());
        assert_eq!(inst.markup_elements.len(), 2);
        assert_eq!(inst.sidecar_key, s2.base_hash);
    }
}

#[test]
fn crop_color_pick_ole_drag_click_toolbar_toggle_and_multiformat_save_work() {
    use t3k_capture_pin::hit_test_pin_resize;

    let _ui_guard = lock_test_ui();
    close_all_pins();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            close_all_pins();
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let tmp = std::env::temp_dir().join(format!("t3k_pin_feat_{}", now_epoch_ms()));
    std::fs::create_dir_all(&tmp).unwrap();
    let _cleanup = Cleanup(tmp.clone());

    // 1) 创建贴图测试局部裁剪 (K) + Ctrl+Z 撤销裁剪 + 吸色 (C / Shift+C)
    let img = make_solid_image(200, 160, 0x33, 0x99, 0xEE, 255); // B=0x33, G=0x99, R=0xEE -> #EE9933
    let pin_id = create_pin_from_image(
        None,
        img.clone(),
        RectI::from_xywh(150, 150, 200, 160),
        "评审原稿".to_string(),
        String::new(),
        false,
    )
    .unwrap();

    let hex = pick_pin_color_at_client_point(pin_id, (50, 50), false).expect("pick hex");
    assert_eq!(hex, "#EE9933");
    let rgb = pick_pin_color_at_client_point(pin_id, (50, 50), true).expect("pick rgb");
    assert_eq!(rgb, "rgb(238, 153, 51)");

    start_pin_crop_mode(pin_id);
    update_pin_crop_drag(pin_id, (20, 20), (120, 100));
    assert!(commit_pin_crop(pin_id));
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(!inst.crop_mode);
        assert_eq!((inst.base_width, inst.base_height), (100, 80));
        assert!(inst.pre_crop_undo.is_some());
    }
    undo_pin_markup(pin_id);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert_eq!((inst.base_width, inst.base_height), (200, 160));
    }

    // 2) 8 向边缘缩放执行验证
    let cur_rc = {
        pin_registry()
            .lock()
            .unwrap()
            .instances
            .get(&pin_id)
            .unwrap()
            .rect
    };
    let br = hit_test_pin_resize(cur_rc, PointI::new(cur_rc.right - 2, cur_rc.bottom - 2), 1.0, 1.0);
    assert!(br.is_active());
    apply_pin_resize_drag_scale(pin_id, br, 1.5, true);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!((inst.zoom_scale - 1.5).abs() < 0.01);
        assert_eq!(inst.rect.width(), 300);
    }

    // 3) Click 模式双向切换悬浮工具栏（第一次显示，再次点击收起）
    assert!(toggle_pin_click_toolbar(pin_id));
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        assert!(reg.instances.get(&pin_id).unwrap().floating_bar.visible);
    }
    assert!(!toggle_pin_click_toolbar(pin_id));
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        assert!(!reg.instances.get(&pin_id).unwrap().floating_bar.visible);
    }

    // 4) 原生 OLE 右键 / 左键文件拖出 dry-run 验证与 worker 载荷补齐
    assert!(start_pin_ole_file_drag(pin_id, true).expect("right OLE drag"));
    assert!(start_pin_ole_file_drag(pin_id, false).expect("left OLE drag"));
    let worker_res = start_pin_ole_drag_via_worker(pin_id, "png").expect("worker drag");
    assert_eq!(worker_res["ok"], true);
    assert!(worker_res["files"].as_array().is_some_and(|a| !a.is_empty()));

    // 5) 多格式编码 (PNG/JPG/WebP/BMP) 与命名模板验证
    let prefs = PinRuntimePreferences {
        filename_template: "Pin_{w}x{h}".to_string(),
        format: "bmp".to_string(),
        quality: 92,
        ..Default::default()
    };
    assert_eq!(build_pin_default_save_filename("", &prefs, 200, 160), "Pin_200x160.bmp");
    for (ext, magic) in [
        ("png", &b"\x89PNG"[..]),
        ("bmp", &b"BM"[..]),
        ("webp", &b"RIFF"[..]),
        ("jpg", &b"\xFF\xD8"[..]),
    ] {
        let out_p = tmp.join(format!("sample.{ext}"));
        save_pin_snapshot_to_exact_path(&img, None, &[], false, &out_p, &prefs).unwrap();
        let data = std::fs::read(&out_p).unwrap();
        assert!(data.starts_with(magic), "format {ext} header mismatch");
    }
}

#[test]
fn pin_edit_shortcut_modeless_hwnd_visible_ime_wm_char_no_deadlock_and_clean_close() {
    use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
    use crate::surface_host::SurfacePresenterKind;
    use t3k_capture_markup::MarkupTool;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_PACKET;
    use windows::Win32::UI::WindowsAndMessaging::{
        IsWindow, IsWindowVisible, SendMessageW, WM_CHAR, WM_CLOSE, WM_KEYDOWN, WM_LBUTTONDOWN,
    };

    let _ui_guard = lock_test_ui();
    close_all_pins();
    crate::capture::live_window::hide_capture_overlay_live();

    struct CleanupAll;
    impl Drop for CleanupAll {
        fn drop(&mut self) {
            crate::capture::live_window::hide_capture_overlay_live();
            close_all_pins();
        }
    }
    let _cleanup = CleanupAll;

    let img = make_solid_image(240, 180, 30, 120, 210, 255);
    let pin_id = create_pin_from_image(
        None,
        img,
        RectI::from_xywh(220, 180, 240, 180),
        String::new(),
        String::new(),
        false,
    )
    .expect("create pin");

    // 1) 真实调用贴图按 E 入口：单次 prepare_pin_reedit_payload + 锁外 SetWindowRgn + ShowWindow 可见（0 死锁！）
    handle_pin_edit_shortcut(pin_id);

    let (cap_hwnd_raw, presenter_kind, modeless, vbounds, sel_rect) = {
        let g = CaptureOverlayMultiMonitor::global()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        (
            g.hwnd_raw,
            g.presenter_kind,
            g.is_modeless_session(),
            g.virtual_bounds,
            crate::capture::live_window::input_handler::current_selection_rect(&g),
        )
    };
    assert!(modeless, "贴图按 E 必须进入非模态二次标注会话");
    assert_eq!(
        presenter_kind,
        SurfacePresenterKind::LayeredFallback,
        "非模态会话 presenter_kind 必须与真实 LayeredPresenter 对齐"
    );
    assert_ne!(cap_hwnd_raw, 0, "必须创建真实 Tools3000_CaptureOverlay HWND");
    let cap_hwnd = HWND(cap_hwnd_raw as *mut std::ffi::c_void);
    assert!(
        unsafe { IsWindowVisible(cap_hwnd).as_bool() },
        "贴图按 E 后 Tools3000_CaptureOverlay 必须立即可见而非 visCap=0"
    );
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(inst.all_hidden, "进入非模态二次标注期间原贴图必须隐藏");
        assert!(inst.pending_reedit_ctx.is_some());
    }

    // 2) 在真实可见 HWND 上激活文字工具 -> 建框 -> 发送 VK_PACKET + WM_CHAR("Tools3000")，
    //    验证真实 ImmSetCompositionWindow 重入 WM_IME_NOTIFY (0x0282) 零死锁且 100% 上屏！
    let sel = sel_rect.expect("modeless selection rect");
    {
        let mut g = CaptureOverlayMultiMonitor::global()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        g.select_markup_tool(MarkupTool::Text);
    }
    let click_client_x = (sel.left + 40 - vbounds.left).clamp(0, i16::MAX as i32) as u16 as isize;
    let click_client_y = (sel.top + 40 - vbounds.top).clamp(0, i16::MAX as i32) as u16 as isize;
    let click_lp = LPARAM((click_client_y << 16) | click_client_x);
    unsafe {
        let _ = SendMessageW(cap_hwnd, WM_LBUTTONDOWN, Some(WPARAM(0x0001)), Some(click_lp));
        for ch in "Tools3000".chars() {
            let _ = SendMessageW(
                cap_hwnd,
                WM_KEYDOWN,
                Some(WPARAM(VK_PACKET.0 as usize)),
                Some(LPARAM(0)),
            );
            let _ = SendMessageW(cap_hwnd, WM_CHAR, Some(WPARAM(ch as usize)), Some(LPARAM(0)));
        }
    }
    {
        let g = CaptureOverlayMultiMonitor::global()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let inline = g.inline_text_edit.as_ref().expect("inline text active");
        let text_el = g
            .document
            .elements()
            .iter()
            .find(|e| e.id == inline.element_id)
            .expect("text element created");
        assert_eq!(
            text_el.text, "Tools3000",
            "真 Win32 HWND 经 VK_PACKET + WM_CHAR + ImmSetCompositionWindow 必须完整上屏 0 死锁"
        );
    }

    // 3) 真实发送 WM_CLOSE：必须立刻销毁覆盖层并恢复原贴图可见（绝不卡死 ResetBarrier 1500ms）
    unsafe {
        let _ = SendMessageW(cap_hwnd, WM_CLOSE, Some(WPARAM(0)), Some(LPARAM(0)));
    }
    assert!(
        !unsafe { IsWindow(Some(cap_hwnd)).as_bool() },
        "WM_CLOSE 后 Tools3000_CaptureOverlay 必须立即销毁"
    );
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(!inst.all_hidden, "取消非模态编辑后原贴图必须自动恢复可见");
        assert!(inst.pending_reedit_ctx.is_none());
    }
}

#[test]
fn pin_focused_wm_killfocus_reentry_prepare_reedit_and_hide_zero_deadlock() {
    use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
    use t3k_capture_pin::PinToolbarTriggerMode;
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus};
    use windows::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, IsWindowVisible, MSG, PM_REMOVE, PeekMessageW, SW_SHOW, SendMessageW,
        SetForegroundWindow, ShowWindow, TranslateMessage, WM_CLOSE, WM_KILLFOCUS,
    };

    let _ui_guard = lock_test_ui();
    close_all_pins();
    crate::capture::live_window::hide_capture_overlay_live();

    struct CleanupAll;
    impl Drop for CleanupAll {
        fn drop(&mut self) {
            crate::capture::live_window::hide_capture_overlay_live();
            close_all_pins();
        }
    }
    let _cleanup = CleanupAll;

    let img = make_solid_image(240, 180, 42, 132, 222, 255);
    let pin_id = create_pin_from_image(
        None,
        img,
        RectI::from_xywh(240, 180, 240, 180),
        String::new(),
        String::new(),
        false,
    )
    .expect("create pin");

    let pin_hwnd = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get_mut(&pin_id).expect("pin exists");
        inst.toolbar_trigger_mode = PinToolbarTriggerMode::Click;
        inst.border_chrome.focused = true;
        HWND(inst.hwnd_raw as *mut std::ffi::c_void)
    };
    assert_ne!(pin_hwnd.0 as usize, 0);
    assert!(toggle_pin_click_toolbar(pin_id), "Click 模式必须可钉住悬浮栏");

    // 1) 同线程持 pin_registry 锁期间直接同步重入 WM_KILLFOCUS：
    //    必须走异步延后收尾而非阻塞调 dismiss_pin_click_toolbar(.lock()) 自死锁！
    {
        let _locked = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        unsafe {
            let _ = SendMessageW(pin_hwnd, WM_KILLFOCUS, Some(WPARAM(0)), Some(LPARAM(0)));
        }
    }
    // 释锁后泵出异步延后 WM_APP_PIN_KILLFOCUS_DEFERRED，验证 Click 悬浮栏与焦点态被安全收尾
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, Some(pin_hwnd), 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).expect("pin exists");
        assert!(
            !inst.click_toolbar_pinned,
            "延后 WM_KILLFOCUS 必须在释锁后安全收起 Click 悬浮栏"
        );
        assert!(!inst.border_chrome.focused);
    }

    // 2) 让真实贴图窗可见并获得键盘焦点后调用按 E（prepare_pin_reedit_payload -> ShowWindow(SW_HIDE) -> 真实 OS 同步 WM_KILLFOCUS）：
    //    必须 0 死锁隐藏贴图并弹出可见非模态编辑层！
    assert!(toggle_pin_click_toolbar(pin_id));
    unsafe {
        let _ = ShowWindow(pin_hwnd, SW_SHOW);
        let _ = SetForegroundWindow(pin_hwnd);
        let _ = SetFocus(Some(pin_hwnd));
    }
    assert!(unsafe { IsWindowVisible(pin_hwnd).as_bool() });
    let had_real_focus = unsafe { GetFocus() } == pin_hwnd;
    let _ = had_real_focus;
    handle_pin_edit_shortcut(pin_id);

    let (cap_hwnd_raw, modeless) = {
        let g = CaptureOverlayMultiMonitor::global()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        (g.hwnd_raw, g.is_modeless_session())
    };
    assert!(modeless, "前台聚焦贴图按 E 必须无死锁进入非模态编辑");
    assert_ne!(cap_hwnd_raw, 0);
    assert!(
        !unsafe { IsWindowVisible(pin_hwnd).as_bool() },
        "进入非模态编辑后原贴图 HWND 必须不可见"
    );

    // 取消非模态编辑恢复贴图状态（注意 cfg!(test) 下 present_layered_d2d_window 主动保持窗体静默隐藏，校验逻辑状态与 pending_reedit_ctx）
    unsafe {
        let _ = SendMessageW(
            HWND(cap_hwnd_raw as *mut std::ffi::c_void),
            WM_CLOSE,
            Some(WPARAM(0)),
            Some(LPARAM(0)),
        );
    }
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).expect("pin exists");
        assert!(!inst.all_hidden, "关闭非模态编辑后原贴图必须恢复非隐藏态");
        assert!(inst.pending_reedit_ctx.is_none());
    }

    // 3) 可见聚焦态下 hide_all_pins / set_global_group_filter 同类隐藏路径同样 0 死锁
    unsafe {
        let _ = ShowWindow(pin_hwnd, SW_SHOW);
        let _ = SetForegroundWindow(pin_hwnd);
        let _ = SetFocus(Some(pin_hwnd));
    }
    assert!(unsafe { IsWindowVisible(pin_hwnd).as_bool() });
    hide_all_pins();
    assert!(!unsafe { IsWindowVisible(pin_hwnd).as_bool() });
    toggle_all_pins_visibility();
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        assert!(!reg.instances.get(&pin_id).unwrap().all_hidden);
    }

    unsafe {
        let _ = ShowWindow(pin_hwnd, SW_SHOW);
        let _ = SetForegroundWindow(pin_hwnd);
        let _ = SetFocus(Some(pin_hwnd));
    }
    assert!(unsafe { IsWindowVisible(pin_hwnd).as_bool() });
    set_global_group_filter(3);
    assert!(!unsafe { IsWindowVisible(pin_hwnd).as_bool() });
    set_global_group_filter(-1);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        assert!(!reg.instances.get(&pin_id).unwrap().all_hidden);
    }
}

#[test]
fn benchmark_1080p_pin_30_wheel_zoom_steps_zero_redundant_alloc_and_anchor_precision() {
    use crate::capture::pin_window_native::wheel_zoom_fast::{
        reset_pin_fast_zoom_counters_for_test, reset_pin_fast_zoom_pool_for_test,
        set_pin_layered_alpha_only, snapshot_pin_fast_zoom_metrics,
    };
    use t3k_graphics::{PixelFormat, resize_area};

    let _ui_guard = lock_test_ui();
    close_all_pins();
    reset_pin_fast_zoom_pool_for_test();

    struct CleanupAll;
    impl Drop for CleanupAll {
        fn drop(&mut self) {
            close_all_pins();
            reset_pin_fast_zoom_pool_for_test();
        }
    }
    let _cleanup = CleanupAll;

    // 1) 构造真实 1920x1080 Bgra8Straight 大贴图（故意非预乘以检验源图预乘缓存 100% 命中）
    let mut big = ImageBuf::new_zeroed(1920, 1080, PixelFormat::Bgra8Straight).unwrap();
    for y in 0..1080u32 {
        let row = big.row_mut(y);
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            px[0] = (x & 0xFF) as u8;
            px[1] = (y & 0xFF) as u8;
            px[2] = ((x + y as usize) & 0xFF) as u8;
            px[3] = 255;
        }
    }

    // 测量旧管线单帧 CPU resize_area 基线耗时（用于量化对比）
    let legacy_t0 = std::time::Instant::now();
    let _legacy_res = resize_area(&big, 1536, 864).expect("legacy resize_area");
    let legacy_single_ms = legacy_t0.elapsed().as_secs_f64() * 1000.0;

    let pin_id = create_pin_from_image(
        None,
        big,
        RectI::from_xywh(120, 80, 1920, 1080),
        "1080p 滚轮性能基线".to_string(),
        String::new(),
        false,
    )
    .expect("create 1080p pin");

    let (init_rect, pin_hwnd) = {
        let mut reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get_mut(&pin_id).expect("pin exists");
        inst.border_chrome.visible = true;
        inst.floating_bar.visible = true;
        inst.note_caption.visible = true;
        let _ = sync_pin_border_chrome(inst);
        let _ = sync_pin_floating_bar(inst);
        let _ = sync_pin_note_caption_window(inst);
        (inst.rect, HWND(inst.hwnd_raw as *mut std::ffi::c_void))
    };

    // 验证 O(1) 零失焦分层透明度切换在真实 Win32 PinWindow HWND 上成功生效
    assert!(
        set_pin_layered_alpha_only(pin_hwnd, 0),
        "UpdateLayeredWindow 仅改 SourceConstantAlpha=0 必须成功"
    );
    assert!(
        set_pin_layered_alpha_only(pin_hwnd, 255),
        "UpdateLayeredWindow 仅改 SourceConstantAlpha=255 必须成功"
    );

    // 锚点取贴图内 (35%, 40%) 处光标
    let cursor_x = init_rect.left as f64 + (init_rect.width() as f64) * 0.35;
    let cursor_y = init_rect.top as f64 + (init_rect.height() as f64) * 0.40;
    let init_rel_x = (cursor_x - init_rect.left as f64) / (init_rect.width() as f64);
    let init_rel_y = (cursor_y - init_rect.top as f64) / (init_rect.height() as f64);

    reset_pin_fast_zoom_counters_for_test();

    // 2) 连续 30 次滚轮缩放（前 10 格放大 + 后 20 格缩小）
    let mut step_times_ms = Vec::with_capacity(30);
    let mut allocs_after_grow = 0u64;
    for step in 0..30usize {
        let delta: i16 = if step < 10 { 120 } else { -120 };
        let t0 = std::time::Instant::now();
        handle_pin_zoom_wheel_at(pin_id, delta, false, Some((cursor_x, cursor_y)));
        step_times_ms.push(t0.elapsed().as_secs_f64() * 1000.0);

        if step == 9 {
            allocs_after_grow = snapshot_pin_fast_zoom_metrics().dib_alloc_count;
        }

        // 每步都校验光标锚点精度（浮点会话锁定，整型取整误差严格 <= 1.5px）
        let cur_rc = {
            pin_registry()
                .lock()
                .unwrap()
                .instances
                .get(&pin_id)
                .unwrap()
                .rect
        };
        let mapped_x = cur_rc.left as f64 + (cur_rc.width() as f64) * init_rel_x;
        let mapped_y = cur_rc.top as f64 + (cur_rc.height() as f64) * init_rel_y;
        assert!(
            (mapped_x - cursor_x).abs() <= 1.5 && (mapped_y - cursor_y).abs() <= 1.5,
            "step={step} 光标锚点发生漂移: mapped=({mapped_x:.2}, {mapped_y:.2}) vs cursor=({cursor_x:.2}, {cursor_y:.2})"
        );
    }

    let metrics = snapshot_pin_fast_zoom_metrics();
    let total_ms: f64 = step_times_ms.iter().sum();
    let avg_ms = total_ms / (step_times_ms.len() as f64);
    let steady_avg_ms: f64 =
        step_times_ms[1..].iter().sum::<f64>() / ((step_times_ms.len() - 1) as f64);
    println!(
        "[BENCH] 1080p pin 30 wheel steps: legacy_resize_area={legacy_single_ms:.2}ms/frame | fast_avg={avg_ms:.2}ms/step (steady={steady_avg_ms:.2}ms/step) | dib_allocs={} (shrink_phase_new_allocs={}) | premul_builds={} | frames={}",
        metrics.dib_alloc_count,
        metrics.dib_alloc_count.saturating_sub(allocs_after_grow),
        metrics.source_premul_builds,
        metrics.fast_frames_rendered,
    );

    // 核心零重复分配硬指标断言
    assert_eq!(
        metrics.fast_frames_rendered, 30,
        "连续 30 格滚轮必须全部命中交互快路径"
    );
    assert_eq!(
        metrics.source_premul_builds, 1,
        "连续 30 格同图滚轮只允许执行 1 次预乘源图构建，其余 29 次必须 100% 缓存命中"
    );
    assert!(
        metrics.dib_alloc_count <= 4,
        "1.5x 几何可增长 DIB 复用在 30 格大跨度缩放中分配次数过多: {}",
        metrics.dib_alloc_count
    );
    assert_eq!(
        metrics.dib_alloc_count, allocs_after_grow,
        "后 20 格缩小阶段必须 0 次新建/销毁 DIBSection！"
    );
    // 显著优于旧 CPU resize_area 路径
    assert!(
        steady_avg_ms < legacy_single_ms,
        "新快路径稳态单帧耗时 ({steady_avg_ms:.2}ms) 必须显著低于旧 CPU resize_area 单帧耗时 ({legacy_single_ms:.2}ms)"
    );

    // 3) 停滚防抖清晰精绘状态机校验：连滚后 refine_pending == true，触发精绘后恢复附属窗对齐并清零标志
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(inst.zoom_anim.refine_pending, "连续滚轮结束后必须挂起停滚清晰精绘");
        assert!(inst.zoom_anim.aux_hidden_for_zoom, "交互缩放期间附属子窗必须暂隐避免同步阻塞");
    }
    assert!(commit_pin_zoom_refine_if_due(pin_id), "停滚防抖定时器必须执行一次高清精绘");
    assert!(
        !commit_pin_zoom_refine_if_due(pin_id),
        "重复触发精绘必须幂等返回 false"
    );
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(!inst.zoom_anim.refine_pending);
        assert!(!inst.zoom_anim.aux_hidden_for_zoom);
        assert!(inst.border_chrome.visible);
        // 边框矩形必须已精确包覆精绘后的最新贴图矩形
        assert!(inst.border_chrome.rect.left < inst.rect.left);
        assert!(inst.border_chrome.rect.right > inst.rect.right);
        assert!(inst.border_chrome.rect.top < inst.rect.top);
        assert!(inst.border_chrome.rect.bottom > inst.rect.bottom);
    }

    // 4) 8 向边缘拖拽缩放一致性（拖动期走快路径零重复预乘，松手 commit=true 立刻高清精绘）
    let rect_before_resize = {
        pin_registry()
            .lock()
            .unwrap()
            .instances
            .get(&pin_id)
            .unwrap()
            .rect
    };
    let cur_sc = {
        pin_registry()
            .lock()
            .unwrap()
            .instances
            .get(&pin_id)
            .unwrap()
            .zoom_scale
    };
    let drag = t3k_capture_pin::hit_test_pin_resize(
        rect_before_resize,
        PointI::new(rect_before_resize.right - 2, rect_before_resize.bottom - 2),
        1.0,
        cur_sc,
    );
    assert!(drag.is_active());
    reset_pin_fast_zoom_counters_for_test();
    for i in 1..=10 {
        let sc = (cur_sc + (i as f32) * 0.03).min(2.0);
        apply_pin_resize_drag_scale(pin_id, drag, sc, false);
    }
    let resize_metrics = snapshot_pin_fast_zoom_metrics();
    assert_eq!(resize_metrics.fast_frames_rendered, 10);
    assert_eq!(
        resize_metrics.source_premul_builds, 0,
        "8 向缩放必须直接复用已有预乘源图缓存"
    );
    let target_sc = (cur_sc + 0.30).min(2.0);
    apply_pin_resize_drag_scale(pin_id, drag, target_sc, true);
    {
        let reg = pin_registry().lock().unwrap_or_else(|p| p.into_inner());
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(!inst.zoom_anim.refine_pending, "8 向缩放松手 commit=true 必须立即完成精绘");
        assert!((inst.zoom_scale - target_sc).abs() < 0.01);
        assert_eq!(inst.rect.left, rect_before_resize.left, "右下角缩放必须锚定左上角不漂移");
        assert_eq!(inst.rect.top, rect_before_resize.top, "右下角缩放必须锚定左上角不漂移");
    }

    // 5) 旋转变换后代际号必须递增且触发缓存刷新，杜绝旧图残影
    let gen_before = {
        pin_registry()
            .lock()
            .unwrap()
            .instances
            .get(&pin_id)
            .unwrap()
            .display_image_generation
    };
    rotate_pin_cw(pin_id);
    let gen_after = {
        pin_registry()
            .lock()
            .unwrap()
            .instances
            .get(&pin_id)
            .unwrap()
            .display_image_generation
    };
    assert!(gen_after > gen_before, "旋转变换必须递增 display_image_generation");
}

#[test]
fn hist_077_autofit_config_region_capture_in_place_and_lod_cache() {
    use t3k_capture_pin::PinSpawnOrigin;

    let _ui_guard = lock_test_ui();
    close_all_pins();

    struct SandboxGuard {
        prev_data_root: Option<String>,
        temp_dir: std::path::PathBuf,
    }
    impl Drop for SandboxGuard {
        fn drop(&mut self) {
            close_all_pins();
            unsafe {
                match &self.prev_data_root {
                    Some(v) => std::env::set_var("TOOLS3000_DATA_ROOT", v),
                    None => std::env::remove_var("TOOLS3000_DATA_ROOT"),
                }
            }
            let _ = std::fs::remove_dir_all(&self.temp_dir);
        }
    }

    let temp_dir = std::env::temp_dir().join(format!("t3k_hist077_{}", now_epoch_ms()));
    std::fs::create_dir_all(&temp_dir).unwrap();
    let prev_data_root = std::env::var("TOOLS3000_DATA_ROOT").ok();
    unsafe {
        std::env::set_var("TOOLS3000_DATA_ROOT", &temp_dir);
    }
    let _guard = SandboxGuard {
        prev_data_root,
        temp_dir: temp_dir.clone(),
    };

    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    std::fs::create_dir_all(&app_dir).unwrap();

    // 1) F1 原地区域截图 (RegionCaptureInPlace / "sc_*") 即使开启自动适配也必须严守 1:1
    std::fs::write(
        app_dir.join("config.json"),
        serde_json::to_string(&serde_json::json!({
            "capture": { "pinAutoFitOversized": true }
        }))
        .unwrap(),
    )
    .unwrap();
    let big_f1 = make_solid_image(3000, 2000, 10, 20, 30, 255);
    let f1_rect = RectI::from_xywh(10, 20, 3000, 2000);
    let f1_pin = create_pin_from_image(
        None,
        big_f1,
        f1_rect,
        String::new(),
        "sc_123456".to_string(),
        false,
    )
    .expect("F1 region pin");
    {
        let reg = pin_registry().lock().unwrap();
        let inst = reg.instances.get(&f1_pin).unwrap();
        assert_eq!(inst.rect, f1_rect);
        assert!((inst.zoom_scale - 1.0).abs() < 1e-4);
    }
    let _ = close_pin_window(f1_pin);

    // 2) 关闭 /capture/pinAutoFitOversized 后，外部超大图同样保持 1:1 不自动缩小
    std::fs::write(
        app_dir.join("config.json"),
        serde_json::to_string(&serde_json::json!({
            "capture": { "pinAutoFitOversized": false }
        }))
        .unwrap(),
    )
    .unwrap();
    let ext_img = make_solid_image(3200, 2000, 40, 50, 60, 255);
    let ext_pin = create_pin_from_image_with_origin(
        None,
        ext_img,
        RectI::from_xywh(0, 0, 3200, 2000),
        String::new(),
        String::new(),
        PinSpawnOrigin::ImageFile,
        false,
    )
    .expect("autofit off pin");
    {
        let reg = pin_registry().lock().unwrap();
        let inst = reg.instances.get(&ext_pin).unwrap();
        assert_eq!((inst.rect.width(), inst.rect.height()), (3200, 2000));
        assert!((inst.zoom_scale - 1.0).abs() < 1e-4);
    }
    let _ = close_pin_window(ext_pin);

    // 3) >=16MP 巨图在 zoom_scale <= 0.45 时接入 should_downscale_to_lod 生成并复用 LOD 纹理
    let huge_16mp = make_solid_image(4096, 4096, 15, 25, 35, 255);
    let lod_pin = create_pin_from_image(
        None,
        huge_16mp,
        RectI::from_xywh(50, 50, 4096, 4096),
        String::new(),
        String::new(),
        false,
    )
    .expect("16MP pin");
    {
        let mut reg = pin_registry().lock().unwrap();
        let inst = reg.instances.get_mut(&lod_pin).unwrap();
        inst.zoom_scale = 0.25;
        inst.rect = RectI::from_xywh(50, 50, 1024, 1024);
        assert!(PinMemoryGovernor::should_downscale_to_lod(4096, 4096, inst.zoom_scale));
        inst.ensure_lod_image_if_needed();
        let (cw, ch, _) = inst.lod_cache.as_ref().expect("lod_cache populated");
        assert_eq!((*cw, *ch), (1024, 1024));
        inst.bump_image_generation();
        assert!(inst.lod_cache.is_none());
    }
}

#[test]
fn hist_079_transform_unfolds_collapsed_pin_and_clears_stale_ocr() {
    let _ui_guard = lock_test_ui();
    close_all_pins();
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            close_all_pins();
        }
    }
    let _cleanup = Cleanup;

    let img = make_solid_image(240, 160, 30, 80, 160, 255);
    let pin_id = create_pin_from_image(
        None,
        img,
        RectI::from_xywh(180, 140, 240, 160),
        String::new(),
        String::new(),
        false,
    )
    .expect("create pin");

    {
        let mut reg = pin_registry().lock().unwrap();
        let inst = reg.instances.get_mut(&pin_id).unwrap();
        inst.ocr_lines = vec![OcrLineBox {
            text: "Old OCR".to_string(),
            rect: RectI::from_xywh(10, 10, 80, 24),
            char_boxes: vec![RectI::from_xywh(10, 10, 12, 24)],
            detected_lang: String::new(),
        }];
        inst.ocr_selected_rects = vec![RectI::from_xywh(10, 10, 80, 24)];
        inst.ocr_selected_text = "Old OCR".to_string();
        inst.ocr_selection_mode = true;
        inst.live_ocr_auto_triggered = true;
    }

    // 1) 灰度滤镜不改变几何坐标，应保留有效 OCR
    toggle_pin_grayscale(pin_id);
    {
        let reg = pin_registry().lock().unwrap();
        let inst = reg.instances.get(&pin_id).unwrap();
        assert_eq!(inst.ocr_lines.len(), 1);
        assert!(inst.live_ocr_auto_triggered);
    }

    // 2) 折叠后旋转：必须自动展开 collapsed=false 并彻底清空过期 OCR 坐标系
    toggle_pin_fold(pin_id);
    assert!(pin_registry().lock().unwrap().instances.get(&pin_id).unwrap().collapsed);

    rotate_pin_cw(pin_id);
    {
        let reg = pin_registry().lock().unwrap();
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(!inst.collapsed, "rotate must auto-unfold collapsed pin");
        assert!(inst.ocr_lines.is_empty(), "rotate must clear stale ocr_lines");
        assert!(
            inst.ocr_selected_rects.is_empty(),
            "rotate must clear stale ocr_selected_rects"
        );
        assert!(inst.ocr_selected_text.is_empty());
        assert!(!inst.ocr_selection_mode);
        assert!(!inst.live_ocr_auto_triggered);
        assert_eq!((inst.base_width, inst.base_height), (160, 240));
    }

    // 3) 再次折叠后水平翻转同样必须自动展开并清理过期 OCR
    {
        let mut reg = pin_registry().lock().unwrap();
        let inst = reg.instances.get_mut(&pin_id).unwrap();
        inst.ocr_lines = vec![OcrLineBox {
            text: "Rotated OCR".to_string(),
            rect: RectI::from_xywh(5, 5, 50, 20),
            char_boxes: vec![],
            detected_lang: String::new(),
        }];
        inst.ocr_selected_rects = vec![RectI::from_xywh(5, 5, 50, 20)];
        inst.live_ocr_auto_triggered = true;
    }
    toggle_pin_fold(pin_id);
    flip_pin_horizontal(pin_id);
    {
        let reg = pin_registry().lock().unwrap();
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(!inst.collapsed, "flip must auto-unfold collapsed pin");
        assert!(inst.ocr_lines.is_empty());
        assert!(inst.ocr_selected_rects.is_empty());
        assert!(!inst.live_ocr_auto_triggered);
    }
}

#[test]
fn hist_082_annotated_pin_copy_strategy_prefers_rendered_image_over_plain_text() {
    use crate::capture::pin_window_native::context_menu_model::{
        MenuActionKind, MenuPoolMeta, build_root_rows_with_meta,
    };

    let _ui_guard = lock_test_ui();
    close_all_pins();
    struct Cleanup;
    impl Drop for Cleanup {
        fn drop(&mut self) {
            close_all_pins();
        }
    }
    let _cleanup = Cleanup;

    let img = make_solid_image(180, 90, 240, 240, 240, 255);
    let pin_id = create_pin_from_image(
        None,
        img,
        RectI::from_xywh(120, 120, 180, 90),
        String::new(),
        String::new(),
        false,
    )
    .expect("create pin");

    {
        let mut reg = pin_registry().lock().unwrap();
        let inst = reg.instances.get_mut(&pin_id).unwrap();
        inst.ocr_selected_rects = vec![RectI::from_xywh(12, 18, 96, 22)];
        inst.ocr_selected_text = "Hello OCR".to_string();
        assert_eq!(resolve_pin_copy_strategy(inst), PinCopyStrategy::SelectedOcrText);
    }

    // 施加 H 高亮批注后，Ctrl+C 策略必须切换为带标注渲染图而非纯文本，且右键菜单不再误显示“复制所选文字”
    annotate_pin_selected_text(pin_id, "highlight");
    {
        let reg = pin_registry().lock().unwrap();
        let inst = reg.instances.get(&pin_id).unwrap();
        assert_eq!(inst.markup_elements.len(), 1);
        assert_eq!(inst.ocr_selected_text, "Hello OCR");
        assert_eq!(resolve_pin_copy_strategy(inst), PinCopyStrategy::RenderedImage);
        let rows = build_root_rows_with_meta(inst, &MenuPoolMeta::from_counts([0; 7]));
        assert!(!rows.iter().any(|r| r.action == MenuActionKind::CopySelectedText));
    }

    // 再次按 H 移除批注后恢复纯文字复制策略
    annotate_pin_selected_text(pin_id, "highlight");
    {
        let reg = pin_registry().lock().unwrap();
        let inst = reg.instances.get(&pin_id).unwrap();
        assert!(inst.markup_elements.is_empty());
        assert_eq!(resolve_pin_copy_strategy(inst), PinCopyStrategy::SelectedOcrText);
    }
}

#[test]
fn hist_083_pin_image_file_creates_pin_from_disk_png_without_clipboard_fallback() {
    let _ui_guard = lock_test_ui();
    close_all_pins();
    let dir = std::env::temp_dir().join(format!("t3k_hist083_{}", now_epoch_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            close_all_pins();
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(dir.clone());

    let png_path = dir.join("cli_pin_sample.png");
    let src = make_solid_image(72, 48, 25, 110, 210, 255);
    let png_bytes = t3k_capture_markup::encode_image_png_bytes(&src, png::Compression::Fast)
        .expect("encode png");
    std::fs::write(&png_path, png_bytes).unwrap();

    let created_id = create_pin_from_shm_or_clipboard(&serde_json::json!({
        "path": png_path.display().to_string()
    }))
    .expect("pinImageFile payload should create pin");

    let reg = pin_registry().lock().unwrap();
    let inst = reg.instances.get(&created_id).expect("pin created");
    assert_eq!((inst.base_width, inst.base_height), (72, 48));

    // 无效图片路径必须直接返回 Err，绝不静默回退读取剪贴板
    drop(reg);
    let bad = create_pin_from_shm_or_clipboard(&serde_json::json!({
        "path": dir.join("missing.png").display().to_string()
    }));
    assert!(bad.is_err());
}

#[test]
fn hist_084_pin_session_store_save_and_restore_roundtrip_and_next_id_bump() {
    let _ui_guard = lock_test_ui();
    close_all_pins();
    let dir = std::env::temp_dir().join(format!("t3k_hist084_{}", now_epoch_ms()));
    std::fs::create_dir_all(&dir).unwrap();
    let prev_data_root = std::env::var("TOOLS3000_DATA_ROOT").ok();
    unsafe {
        std::env::set_var("TOOLS3000_DATA_ROOT", &dir);
    }
    struct Cleanup {
        prev_data_root: Option<String>,
        dir: std::path::PathBuf,
    }
    impl Drop for Cleanup {
        fn drop(&mut self) {
            close_all_pins();
            unsafe {
                match &self.prev_data_root {
                    Some(v) => std::env::set_var("TOOLS3000_DATA_ROOT", v),
                    None => std::env::remove_var("TOOLS3000_DATA_ROOT"),
                }
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
    let _cleanup = Cleanup {
        prev_data_root,
        dir: dir.clone(),
    };

    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    std::fs::create_dir_all(&app_dir).unwrap();
    std::fs::write(
        app_dir.join("config.json"),
        serde_json::to_string(&serde_json::json!({
            "capture": { "restorePinsOnStartup": true }
        }))
        .unwrap(),
    )
    .unwrap();

    let p1 = create_pin_from_image(
        Some(501),
        make_solid_image(120, 80, 10, 20, 30, 255),
        RectI::from_xywh(100, 110, 120, 80),
        "persist-1".to_string(),
        "sc_501".to_string(),
        false,
    )
    .unwrap();
    rotate_pin_cw(p1);
    let p2 = create_pin_from_image(
        Some(502),
        make_solid_image(120, 60, 40, 50, 60, 255),
        RectI::from_xywh(300, 120, 120, 60),
        "persist-2".to_string(),
        String::new(),
        false,
    )
    .unwrap();
    // 旋转 270 度后再折叠保存，验证重启恢复后的展开尺寸必须基于旋转后 60x120 而非未旋转 120x60
    rotate_pin_ccw(p2);
    toggle_pin_fold(p2);

    let session_dir = dir.join("pin_session");
    assert_eq!(save_live_pins_to_session_store(&session_dir).unwrap(), 2);
    close_all_pins();
    assert_eq!(live_pin_count(), 0);

    let work = RectI::new(0, 0, 1920, 1040);
    let rep = crate::ledger_restore::restore_pins_from_session_store_dir(&session_dir, &[work], work)
        .expect("restore from session store");
    assert_eq!(rep.restored_pins, 2);
    assert_eq!(live_pin_count(), 2);
    {
        let reg = pin_registry().lock().unwrap();
        let r1 = reg.instances.get(&501).expect("pin 501 restored");
        assert_eq!(r1.note_caption.caption, "persist-1");
        assert_eq!(r1.rotation_deg, 90);
        let r2 = reg.instances.get(&502).expect("pin 502 restored");
        assert!(r2.collapsed);
        assert_eq!(r2.rotation_deg, 270);
        assert_eq!((r2.base_width, r2.base_height), (60, 120));
        let unfolded = r2.unfolded_rect.expect("unfolded_rect computed");
        assert_eq!((unfolded.width(), unfolded.height()), (60, 120));
    }
    toggle_pin_fold(502);
    {
        let reg = pin_registry().lock().unwrap();
        let r2 = reg.instances.get(&502).expect("pin 502 unfolded");
        assert!(!r2.collapsed);
        assert_eq!((r2.rect.width(), r2.rect.height()), (60, 120));
    }

    // 恢复后新建贴图不得撞号覆盖 501/502
    let p_new = create_pin_from_image(
        None,
        make_solid_image(64, 64, 1, 2, 3, 255),
        RectI::from_xywh(20, 20, 64, 64),
        String::new(),
        String::new(),
        false,
    )
    .unwrap();
    assert!(p_new > 502);

    // 关闭 /capture/restorePinsOnStartup 后禁止恢复
    close_all_pins();
    std::fs::write(
        app_dir.join("config.json"),
        serde_json::to_string(&serde_json::json!({
            "capture": { "restorePinsOnStartup": false }
        }))
        .unwrap(),
    )
    .unwrap();
    let rep_off =
        crate::ledger_restore::restore_pins_from_session_store_dir(&session_dir, &[work], work)
            .expect("restore disabled");
    assert_eq!(rep_off.restored_pins, 0);
    assert_eq!(live_pin_count(), 0);
}

#[test]
fn pin_host_defaults_respects_show_shadow_border_and_appearance_config() {
    let cfg = serde_json::json!({
        "capture": {
            "pinShowShadow": false,
            "pinShowBorder": false,
            "pinBorderStyle": "vivid_glow",
            "pinBorderColor": "#10b981",
            "pinCornerRadius": 14.0
        },
        "ocr": {
            "scriptMode": "zh_en"
        }
    });
    let defs = super::PinHostDefaults::from_config_value(&cfg);
    assert!(!defs.show_shadow);
    assert!(!defs.show_border);
    assert_eq!(defs.border_color_hex, "#10b981");
    assert!((defs.corner_radius - 14.0).abs() < 1e-4);
    assert_eq!(defs.ocr_script_mode, "zh_en");

    let inst = super::build_pin_host_instance_with_defaults(
        999,
        RectI::from_xywh(10, 10, 100, 80),
        96,
        1.0,
        1.0,
        false,
        false,
        false,
        String::new(),
        String::new(),
        String::new(),
        make_solid_image(32, 32, 10, 20, 30, 255),
        t3k_graphics::FloatingOverlayStyle::default(),
        &defs,
    );
    assert!(!inst.border_chrome.show_shadow);
    assert!(!inst.border_chrome.show_border);
    assert!(!inst.border_chrome.visible);
    assert_eq!(inst.border_chrome.border_color_hex, "#10b981");
    assert!((inst.card_corner_radius - 14.0).abs() < 1e-4);
    assert_eq!(inst.translate_bar.ocr_script_mode, "zh_en");
}
