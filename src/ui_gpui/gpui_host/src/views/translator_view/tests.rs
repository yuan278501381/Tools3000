#[cfg(test)]
mod cases {
use super::super::*;

#[test]
fn single_english_word_detector_distinguishes_words_phrases_and_cjk() {
    assert_eq!(
        extract_single_english_word("  serendipity  "),
        Some("serendipity".to_string())
    );
    assert_eq!(
        extract_single_english_word("\"well-known.\""),
        Some("well-known".to_string())
    );
    assert_eq!(
        extract_single_english_word("don't"),
        Some("don't".to_string())
    );
    // 多词短语、单字母、数字、中文均不得触发英文单词词典卡
    assert_eq!(extract_single_english_word("hello world"), None);
    assert_eq!(extract_single_english_word("a"), None);
    assert_eq!(extract_single_english_word("v1.8.0"), None);
    assert_eq!(extract_single_english_word("翻译工作台"), None);
    assert_eq!(extract_single_english_word("hello_world"), None);
}

#[test]
fn clipboard_watch_state_prevents_self_copy_feedback_loop_and_duplicates() {
    let mut watch = ClipboardWatchState::default();
    // 关闭状态下不接受任何内容
    assert_eq!(watch.accept_polled_text("hello", ""), None);

    // 开启并以当前剪贴板为基线，首次轮询旧剪贴板不重复触发
    watch.set_enabled_with_seed(true, Some("old text"));
    assert_eq!(watch.accept_polled_text("old text", ""), None);

    // 新复制的外部文本放行一次，重复轮询自动去重
    assert_eq!(
        watch.accept_polled_text("  new external sentence  ", ""),
        Some("new external sentence".to_string())
    );
    assert_eq!(
        watch.accept_polled_text("new external sentence", "new external sentence"),
        None
    );

    // 本窗口自己复制的译文绝不回流触发二次翻译
    watch.mark_self_copied("译文结果");
    assert_eq!(watch.accept_polled_text("译文结果", "new external sentence"), None);
}

#[test]
fn history_vocab_filtering_and_response_parsers_handle_contract_payloads() {
    let dict_json = json!({
        "success": true,
        "isWord": true,
        "word": "ephemeral",
        "phoneticUs": "/ɪˈfem.ər.əl/",
        "phoneticUk": "/ɪˈfem.ər.əl/",
        "meanings": [{
            "pos": "adj.",
            "definitions": ["短暂的；转瞬即逝的"],
            "examples": ["Fame is ephemeral."]
        }],
        "forms": ["ephemerally"],
        "source": "ECDICT"
    });
    let dict = parse_lookup_word_response(&dict_json).expect("dict parsed");
    assert_eq!(dict.word, "ephemeral");
    assert_eq!(dict.primary_phonetic(), "/ɪˈfem.ər.əl/");
    assert!(dict.summary_translation().contains("adj."));

    let multi_json = json!({
        "success": true,
        "detectedSourceLang": "en",
        "effectiveTargetLang": "zh-Hans",
        "results": [
            {
                "providerId": "index_translate",
                "displayName": "Index-Translate",
                "success": true,
                "text": "短暂的",
                "elapsedMs": 118,
                "error": ""
            },
            {
                "providerId": "claude",
                "displayName": "Claude",
                "success": false,
                "text": "",
                "elapsedMs": 0,
                "error": "missing_api_key"
            }
        ]
    });
    let (ok, det, eff, results) = parse_multi_translate_response(&multi_json);
    assert!(ok);
    assert_eq!(det, "en");
    assert_eq!(eff, "zh-Hans");
    assert_eq!(results.len(), 2);
    assert!(results[0].success && results[0].elapsed_ms == 118);
    assert!(!results[1].success);

    let history = parse_history_response(&json!({
        "success": true,
        "items": [
            {
                "id": 1,
                "sourceText": "ephemeral",
                "translatedText": "短暂的",
                "sourceLang": "en",
                "targetLang": "zh-Hans",
                "providerId": "edge_free",
                "timestamp": "12:01"
            },
            {
                "id": 2,
                "sourceText": "resilient",
                "translatedText": "有韧性的",
                "sourceLang": "en",
                "targetLang": "zh-Hans",
                "providerId": "google_free",
                "timestamp": "12:05"
            }
        ]
    }));
    assert_eq!(filter_history_entries(&history, "ephem").len(), 1);
    assert_eq!(filter_history_entries(&history, "韧性").len(), 1);

    let vocab = parse_vocab_response(&json!({
        "success": true,
        "items": [{
            "id": 1,
            "word": "Ephemeral",
            "phonetic": "/ɪˈfem.ər.əl/",
            "translation": "短暂的",
            "note": "GRE",
            "timestamp": "12:02"
        }]
    }));
    assert!(is_word_saved_in_vocab(&vocab, "ephemeral"));
    assert!(!is_word_saved_in_vocab(&vocab, "resilient"));
    assert_eq!(filter_vocab_entries(&vocab, "gre").len(), 1);
}

#[test]
fn lang_dropdown_geometry_alignment_and_opaque_surface_contract() {
    // LTR：源语种靠左、目标语种靠右；RTL：逻辑镜像
    assert!(!compute_lang_dropdown_align_right(LangDropdownTarget::Source, false));
    assert!(compute_lang_dropdown_align_right(LangDropdownTarget::Target, false));
    assert!(compute_lang_dropdown_align_right(LangDropdownTarget::Source, true));
    assert!(!compute_lang_dropdown_align_right(LangDropdownTarget::Target, true));

    // 选项较少时高度紧凑贴合内容，选项多时严格整行对齐 9 行（289px <= 300px，零半行裁切）且常驻滚动条
    let (small_panel_h, small_body_h, small_rows, small_scroll) = compute_lang_dropdown_heights(3);
    assert_eq!(small_rows, 3);
    assert!(!small_scroll);
    assert!((small_panel_h - (3.0 * 29.0 + 2.0 * 2.0 + 10.0 + 2.0)).abs() < 0.01);
    assert!((small_body_h - (small_panel_h - 2.0)).abs() < 0.01);

    let (full_panel_h, full_body_h, full_rows, full_scroll) =
        compute_lang_dropdown_heights(SOURCE_LANG_OPTIONS.len());
    assert_eq!(full_rows, 9);
    assert!(full_scroll);
    assert!((full_panel_h - (9.0 * 29.0 + 8.0 * 2.0 + 10.0 + 2.0)).abs() < 0.01);
    assert!((full_body_h - (full_panel_h - 2.0)).abs() < 0.01);

    // 全深浅主题下 popover_bg 强制 100% 不透明，杜绝半透浮层背后透字重影
    for dark in [false, true] {
        let pal = GpuiPalette::from_tokens(dark, "cobalt");
        assert!(
            (pal.popover_bg.a - 1.0).abs() < 0.001,
            "dark={dark} 下 popover_bg 必须 100% 不透明，当前 alpha={}",
            pal.popover_bg.a
        );
    }
}

#[test]
fn reverse_translation_badge_formatting_and_dirty_event_sync_contract() {
    // 1. zh-Hans 与后端规范码 zh-CN 语义等价，正向翻译绝不误判为反向互译
    assert_eq!(canonical_lang_key("zh-CN"), "zh-Hans");
    assert_eq!(canonical_lang_key("zh_Hans"), "zh-Hans");
    assert_eq!(resolve_reverse_target_badge_lang("auto", "zh-Hans", "zh-CN"), None);
    assert_eq!(resolve_reverse_target_badge_lang("auto", "zh-Hans", ""), None);
    // 2. 自动检测源语 + 顶部选中简体中文 + 后端反向互译为英语 -> 清晰展示生效目标语且不篡改原偏好
    assert_eq!(resolve_reverse_target_badge_lang("auto", "zh-Hans", "en"), Some("en".to_string()));
    assert!(format_target_button_label("auto", "zh-Hans", "en").contains("->"));
    // 3. 手动指定非自动源语时不显示自动反向标记
    assert_eq!(resolve_reverse_target_badge_lang("en", "zh-Hans", "en"), None);
    // 4. 脏域事件准确捕获 translate 设置变更并过滤无关域
    assert!(is_translate_settings_dirty_event("translate:settingsChanged", &json!({})));
    assert!(is_translate_settings_dirty_event("translate.settingsChanged", &json!({})));
    assert!(is_translate_settings_dirty_event("config:changed", &json!({})));
    assert!(is_translate_settings_dirty_event("settings:domainsInvalidated", &json!({ "domains": ["ocr", "translate"] })));
    assert!(!is_translate_settings_dirty_event("settings:domainsInvalidated", &json!({ "domains": ["clipboard", "search"] })));
    assert!(!is_translate_settings_dirty_event("translate:historyChanged", &json!({})));

    // 5. 工作台目标语言绝不允许回落为 "auto"（避免下拉显示“自动检测”）
    assert_eq!(resolve_workbench_target_lang("auto", "zh-CN"), "zh-Hans");
    assert_eq!(resolve_workbench_target_lang("auto", "en-US"), "en");
    assert_eq!(resolve_workbench_target_lang("", "auto"), "zh-Hans");
    assert_eq!(resolve_workbench_target_lang("ja", "zh-CN"), "ja");
}
}
