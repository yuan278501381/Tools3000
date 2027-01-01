//! 划词翻译浮窗单元测试集（从 `quick_translate.rs` 拆出以保持单文件 <= 2200 行）。

use super::super::global_selection_translate_badge;
use super::super::quick_translate_ui::selection_badge_wnd_proc;
use super::*;
use crate::render::d2d::SharedGraphics;
use std::path::PathBuf;
use t3k_graphics::{FloatingOverlayStyle, SurfaceMaterial, ThemePalette};
use t3k_i18n::UiLanguage;
use windows::Win32::UI::WindowsAndMessaging::{MA_NOACTIVATE, WM_MOUSEACTIVATE};

fn test_i18n(lang: UiLanguage) -> OverlayI18n {
    let cat = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map(|root| root.join("resources").join("locales").join("native"));
    OverlayI18n::with_dirs(cat, None, lang)
}

#[test]
fn quick_translate_state_swap_tts_vocab_and_offscreen_d2d_work() {
    let _ui = crate::native_win::lock_test_ui();
    let mut qt = QuickTranslatePopupWindow::default();
    qt.show_at_cursor("  render\r\n  ", (1880, 1020), RectI::new(0, 0, 1920, 1040));
    assert_eq!(qt.source_text, "render");
    assert_eq!(qt.state, QuickTranslatePopupState::Loading);
    assert!(qt.rect.right <= 1920 - QuickTranslatePopup::WORK_AREA_MARGIN_PX);

    qt.apply_translation("渲染；呈现");
    assert_eq!(qt.state, QuickTranslatePopupState::Ready);

    qt.apply_dictionary_entry(QuickDictionaryEntry {
        word: "render".to_string(),
        phonetic: "/ˈrɛndər/".to_string(),
        part_of_speech: "v.".to_string(),
        definitions: vec!["提供；呈现；渲染".to_string()],
        examples: vec!["Render a rounded glass panel.".to_string()],
    });

    // QT-08: 词典单词模式 TTS 必须优先朗读英文原文而非中文译文
    let (tts_txt, tts_lang) = qt.resolve_tts_target();
    assert_eq!(tts_txt, "render");
    assert_eq!(tts_lang, "en");

    assert!(qt.toggle_tts());
    assert!(qt.tts_speaking);
    assert!(!qt.toggle_tts());

    qt.toggle_vocab();
    assert!(qt.in_vocab);
    qt.toggle_chinese_script();
    assert!(qt.is_traditional_chinese);

    qt.swap_languages();
    // P1-QT-4: 自动模式互换保持 source_lang = "auto"，仅切目标语种不锁死源语种
    assert_eq!(qt.lang_pair.source_lang, "auto");
    assert_eq!(qt.lang_pair.target_lang, "en");

    // 显式源语种互换应交换 source<->target 并回填已有译文
    qt.lang_pair.source_lang = "en".to_string();
    qt.lang_pair.target_lang = "zh-CN".to_string();
    qt.effective_target_lang = "zh-CN".to_string();
    qt.source_text = "render".to_string();
    qt.translated_text = "渲染".to_string();
    qt.state = QuickTranslatePopupState::Ready;
    qt.swap_languages();
    assert_eq!(qt.lang_pair.source_lang, "zh-CN");
    assert_eq!(qt.lang_pair.target_lang, "en");
    assert_eq!(qt.source_text, "渲染");

    // 简繁模式互换严禁将 zh-convert:* 写入 source_lang
    qt.lang_pair.source_lang = "auto".to_string();
    qt.lang_pair.target_lang = ZH_CONVERT_TARGET_TRAD.to_string();
    qt.effective_target_lang = ZH_CONVERT_TARGET_TRAD.to_string();
    qt.source_text = "简体".to_string();
    qt.translated_text = "簡體".to_string();
    qt.state = QuickTranslatePopupState::Ready;
    qt.swap_languages();
    assert_eq!(qt.lang_pair.source_lang, "auto");
    assert_eq!(qt.lang_pair.target_lang, ZH_CONVERT_TARGET_SIMP);
    assert_eq!(qt.source_text, "簡體");
    qt.lang_pair.target_lang = "zh-CN".to_string();
    qt.effective_target_lang = "zh-CN".to_string();
    qt.zh_convert_mode = false;
    qt.can_replace_in_place = false;

    let gfx = SharedGraphics::new().expect("SharedGraphics");
    let i18n = test_i18n(UiLanguage::ZhCN);
    let pal = ThemePalette::resolve_for_state(true, false, SurfaceMaterial::Acrylic, "blue");
    let model = qt.to_scene_model(1.0);
    let mut boxes = Vec::new();
    let img = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 460, 360, |rt| {
        boxes = render_quick_translate_scene_d2d(
            &gfx,
            rt,
            RectF::from_xywh(0.0, 0.0, 460.0, 360.0),
            &model,
            &pal,
            FloatingOverlayStyle::Frosted,
            None,
            &i18n,
        );
    })
    .expect("offscreen quick translate");
    assert_eq!((img.width(), img.height()), (460, 360));
    assert!(boxes.iter().any(|b| b.target == QuickTranslateHitTarget::SpeakTts));
    assert!(boxes.iter().any(|b| b.target == QuickTranslateHitTarget::SwapLang));
    assert!(boxes.iter().any(|b| b.target == QuickTranslateHitTarget::Retry));
    assert!(boxes.iter().any(|b| b.target == QuickTranslateHitTarget::CopyTranslation));

    // P1-QT-1: Error 态底栏有 Retry，且严禁显示 CopyTranslation 按钮
    let mut err_model = model.clone();
    err_model.state = QuickTranslatePopupState::Error;
    err_model.error_message = "Timeout".to_string();
    let mut err_boxes = Vec::new();
    let _ = crate::visual_snapshot::render_d2d_offscreen_premul(&gfx, 460, 320, |rt| {
        err_boxes = render_quick_translate_scene_d2d(
            &gfx,
            rt,
            RectF::from_xywh(0.0, 0.0, 460.0, 320.0),
            &err_model,
            &pal,
            FloatingOverlayStyle::Frosted,
            None,
            &i18n,
        );
    })
    .expect("offscreen error quick translate");
    assert!(
        err_boxes
            .iter()
            .any(|b| b.target == QuickTranslateHitTarget::Retry),
        "Error state must register Retry hit target"
    );
    assert!(
        !err_boxes
            .iter()
            .any(|b| b.target == QuickTranslateHitTarget::CopyTranslation),
        "Error state must not show CopyTranslation button"
    );

    let mut badge = SelectionTranslateBadge::default();
    badge.show_near_selection((1915, 1035), RectI::new(0, 0, 1920, 1040), "hello");
    assert!(badge.visible);
    assert!(badge.rect.right <= 1920 - 6);
    let ma = unsafe {
        selection_badge_wnd_proc(HWND::default(), WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0))
    };
    assert_eq!(ma.0, MA_NOACTIVATE as isize);

    badge.hide();
    qt.force_hide();
    crate::native_win::destroy_native_window("selection_translate_badge", &mut badge.hwnd_raw);
    crate::native_win::destroy_native_window("quick_translate_popup", &mut qt.hwnd_raw);
}

#[test]
fn quick_translate_hide_invalidates_inflight_seq_and_pretranslated_skips_loading() {
    let _ui = crate::native_win::lock_test_ui();
    let mut qt = QuickTranslatePopupWindow::default();
    qt.show_at_cursor("hello", (400, 300), RectI::new(0, 0, 1920, 1040));
    let seq_loading = qt.request_seq;
    qt.hide();
    assert_eq!(qt.state, QuickTranslatePopupState::Hidden);
    assert!(
        qt.request_seq > seq_loading,
        "hide() must bump request_seq to prevent zombie re-popup"
    );

    // 模拟迟到 RPC 消息到达：必须被静默丢弃，窗口仍保持 Hidden
    enqueue_qt_async_msg(
        0,
        seq_loading,
        QuickTranslateAsyncMsg::TranslationOk {
            seq: seq_loading,
            translated: "迟到译文".to_string(),
            detected_lang: Some("en".to_string()),
            effective_target: None,
            provider_label: None,
            provider_detail: None,
        },
    );
    qt.drain_async_messages_on_ui_thread();
    assert_eq!(qt.state, QuickTranslatePopupState::Hidden);

    // QT-06: 预译结果直接进入 Ready，不退回 Loading
    qt.show_pretranslated_at_cursor("hello", "你好", (400, 300), RectI::new(0, 0, 1920, 1040));
    assert_eq!(qt.state, QuickTranslatePopupState::Ready);
    assert_eq!(qt.translated_text, "你好");

    // QT-08: 拖拽位置在高度变化后必须保持
    qt.user_dragged = true;
    qt.rect = RectI::from_xywh(120, 140, 460, 260);
    qt.apply_translation("一段很长的译文".repeat(25));
    assert_eq!(qt.rect.left, 120);
    assert_eq!(qt.rect.top, 140);

    qt.force_hide();
    crate::native_win::destroy_native_window("quick_translate_popup", &mut qt.hwnd_raw);
}

#[test]
fn parse_dictionary_response_handles_word_lookup_result_and_flat_fallback() {
    let real_schema = json!({
        "success": true,
        "isWord": true,
        "word": "resilient",
        "phoneticUs": "/rɪˈzɪliənt/",
        "phoneticUk": "/rɪˈzɪliənt/",
        "meanings": [{
            "partOfSpeech": "adj.",
            "definitions": ["able to recover quickly"],
            "examples": ["A resilient pipeline recovers fast."]
        }]
    });
    let entry = parse_dictionary_response(&real_schema, "resilient").expect("real schema");
    assert_eq!(entry.phonetic, "/rɪˈzɪliənt/");
    assert_eq!(entry.part_of_speech, "adj.");
    assert_eq!(entry.definitions, vec!["able to recover quickly"]);
    assert_eq!(entry.examples, vec!["A resilient pipeline recovers fast."]);

    let flat_schema = json!({
        "ok": true,
        "word": "test",
        "phonetic": "/tɛst/",
        "pos": "n.",
        "definitions": ["trial"],
        "examples": ["Run a test."]
    });
    let flat = parse_dictionary_response(&flat_schema, "test").expect("flat fallback");
    assert_eq!(flat.phonetic, "/tɛst/");
    assert_eq!(flat.part_of_speech, "n.");
    assert_eq!(flat.definitions, vec!["trial"]);
}

#[test]
fn convert_chinese_script_payload_and_cycle_requests_work() {
    let to_simp = build_convert_chinese_script_payload("繁體中文", false);
    assert_eq!(to_simp["toTraditional"], json!(false));
    assert_eq!(to_simp["target"], json!("zh-CN"));

    let to_trad = build_convert_chinese_script_payload("简体中文", true);
    assert_eq!(to_trad["toTraditional"], json!(true));
    assert_eq!(to_trad["target"], json!("zh-TW"));

    // P0-QT-2: ZH_CONVERT_TARGET_AUTO 严格发送 direction="auto" 且不得携带 toTraditional
    let auto_payload =
        build_convert_chinese_script_payload_for_mode("简体中文", ZH_CONVERT_TARGET_AUTO);
    assert_eq!(auto_payload["direction"], json!("auto"));
    assert!(auto_payload.get("toTraditional").is_none());

    let mut qt = QuickTranslatePopupWindow {
        source_text: "hello".to_string(),
        ..Default::default()
    };
    let seq0 = qt.request_seq;
    qt.cycle_target_language();
    assert!(qt.request_seq > seq0);
    let seq1 = qt.request_seq;
    qt.cycle_engine();
    assert!(qt.request_seq > seq1);
}

#[test]
fn selection_badge_click_with_empty_text_triggers_orb_clicked_fallback() {
    let mut badge = SelectionTranslateBadge {
        visible: true,
        anchor_pt: (640, 420),
        selected_text: "   ".to_string(),
        ..Default::default()
    };
    let outcome = badge.handle_click();
    assert!(!badge.visible);
    assert_eq!(
        outcome,
        SelectionBadgeClickOutcome::NotifyOrbClicked { x: 640, y: 420 }
    );
    let payload = SelectionTranslateBadge::build_selection_orb_clicked_payload(640, 420);
    assert_eq!(payload, json!({ "x": 640, "y": 420 }));

    let mut badge_text = SelectionTranslateBadge {
        visible: true,
        anchor_pt: (300, 200),
        selected_text: "  pipeline  ".to_string(),
        ..Default::default()
    };
    assert_eq!(
        badge_text.handle_click(),
        SelectionBadgeClickOutcome::OpenDirectPopup {
            pt: (300, 200),
            text: "pipeline".to_string(),
        }
    );
}

#[test]
fn quick_translate_wheel_scroll_and_badge_hover_leave_work() {
    let _ui = crate::native_win::lock_test_ui();
    {
        {
            let mut b = global_selection_translate_badge().lock().unwrap();
            b.hovered = false;
            b.visible = false;
        }
        unsafe {
            let _ =
                selection_badge_wnd_proc(HWND::default(), WM_MOUSEMOVE, WPARAM(0), LPARAM(0));
        }
        assert!(global_selection_translate_badge().lock().unwrap().hovered);
        unsafe {
            let _ =
                selection_badge_wnd_proc(HWND::default(), WM_MOUSELEAVE, WPARAM(0), LPARAM(0));
        }
        assert!(!global_selection_translate_badge().lock().unwrap().hovered);
        let mut b = global_selection_translate_badge().lock().unwrap();
        b.hide();
        crate::native_win::destroy_native_window("selection_translate_badge", &mut b.hwnd_raw);
    }

    {
        let mut qt = global_quick_translate_popup().lock().unwrap();
        qt.show_at_cursor("long", (400, 300), RectI::new(0, 0, 1920, 1040));
        let long_tr = "Line\n".repeat(48);
        qt.apply_translation(long_tr);
        assert_eq!(qt.scroll_offset_dip, 0.0);
        drop(qt);

        let wheel_down = (-120i16 as u16 as usize) << 16;
        unsafe {
            let _ = quick_translate_wnd_proc(
                HWND::default(),
                WM_MOUSEWHEEL,
                WPARAM(wheel_down),
                LPARAM(0),
            );
        }
        let scrolled = global_quick_translate_popup()
            .lock()
            .unwrap()
            .scroll_offset_dip;
        assert!(
            scrolled > 0.0,
            "expected scroll_offset_dip > 0 after wheel down"
        );

        let wheel_up = (240i16 as u16 as usize) << 16;
        unsafe {
            let _ = quick_translate_wnd_proc(
                HWND::default(),
                WM_MOUSEWHEEL,
                WPARAM(wheel_up),
                LPARAM(0),
            );
        }
        let mut qt = global_quick_translate_popup().lock().unwrap();
        assert_eq!(qt.scroll_offset_dip, 0.0);
        qt.force_hide();
        crate::native_win::destroy_native_window("quick_translate_popup", &mut qt.hwnd_raw);
    }
}
