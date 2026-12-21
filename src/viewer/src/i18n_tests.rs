use super::*;
use std::collections::HashSet;

fn is_han_char(c: char) -> bool {
    matches!(
        c,
        '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '\u{20000}'..='\u{2A6DF}'
    )
}

fn is_emoji_char(c: char) -> bool {
    let cp = c as u32;
    matches!(
        cp,
        0x1F300..=0x1F9FF
            | 0x1FA00..=0x1FAFF
            | 0x2600..=0x27BF
            | 0xFE0F
            | 0x200D
    )
}

fn collect_all_fields(s: &'static ViewerStrings) -> Vec<(&'static str, &'static str)> {
    let mut out = vec![
        ("open_dialog_title", s.open_dialog_title),
        ("open_filter_images", s.open_filter_images),
        ("open_filter_all", s.open_filter_all),
        ("no_viewable_images", s.no_viewable_images),
        ("reg_ok_body", s.reg_ok_body),
        ("reg_fail_title", s.reg_fail_title),
        ("unreg_ok_body", s.unreg_ok_body),
        ("unreg_fail_title", s.unreg_fail_title),
        ("tip_zoom_in", s.tip_zoom_in),
        ("tip_zoom_out", s.tip_zoom_out),
        ("tip_actual_size", s.tip_actual_size),
        ("tip_fit_window", s.tip_fit_window),
        ("tip_play_slideshow", s.tip_play_slideshow),
        ("tip_pause_slideshow", s.tip_pause_slideshow),
        ("tip_resume_slideshow", s.tip_resume_slideshow),
        ("tip_exit_slideshow", s.tip_exit_slideshow),
        ("tip_prev_image", s.tip_prev_image),
        ("tip_next_image", s.tip_next_image),
        ("tip_rotate_ccw", s.tip_rotate_ccw),
        ("tip_rotate_cw", s.tip_rotate_cw),
        ("tip_flip_h", s.tip_flip_h),
        ("tip_flip_v", s.tip_flip_v),
        ("tip_close", s.tip_close),
        ("tip_anim_play", s.tip_anim_play),
        ("tip_anim_pause", s.tip_anim_pause),
        ("tip_anim_prev_frame", s.tip_anim_prev_frame),
        ("tip_anim_next_frame", s.tip_anim_next_frame),
        ("tip_anim_speed", s.tip_anim_speed),
        ("tip_save_png", s.tip_save_png),
        ("tip_scrub_frames", s.tip_scrub_frames),
        ("status_cannot_open", s.status_cannot_open),
        ("status_loading_title", s.status_loading_title),
        ("status_loading_default", s.status_loading_default),
        ("info_fallback_title", s.info_fallback_title),
        ("exif_file_size", s.exif_file_size),
        ("exif_format", s.exif_format),
        ("exif_dimensions", s.exif_dimensions),
        ("exif_artboard", s.exif_artboard),
        ("exif_alpha", s.exif_alpha),
        ("exif_alpha_yes", s.exif_alpha_yes),
        ("exif_alpha_no", s.exif_alpha_no),
        ("exif_frames", s.exif_frames),
        ("exif_duration", s.exif_duration),
        ("exif_orientation", s.exif_orientation),
        ("exif_camera", s.exif_camera),
        ("exif_lens", s.exif_lens),
        ("exif_date_taken", s.exif_date_taken),
        ("exif_exposure", s.exif_exposure),
        ("exif_focal_length", s.exif_focal_length),
        ("exif_display_scale", s.exif_display_scale),
        ("exif_1to1_suffix", s.exif_1to1_suffix),
        ("fmt_animated_gif", s.fmt_animated_gif),
        ("fmt_animated_webp", s.fmt_animated_webp),
        ("fmt_animated_apng", s.fmt_animated_apng),
        ("fmt_svg_vector", s.fmt_svg_vector),
        ("exif_frames_unit", s.exif_frames_unit),
        ("exif_best_frame_suffix", s.exif_best_frame_suffix),
        ("exif_orientation_auto_prefix", s.exif_orientation_auto_prefix),
        ("err_read_metadata_prefix", s.err_read_metadata_prefix),
        ("err_open_file_prefix", s.err_open_file_prefix),
        ("err_read_file_prefix", s.err_read_file_prefix),
        ("err_zero_dimensions", s.err_zero_dimensions),
        ("err_dimensions_too_large", s.err_dimensions_too_large),
        ("err_out_of_memory", s.err_out_of_memory),
        ("err_invalid_header", s.err_invalid_header),
        ("err_truncated_data", s.err_truncated_data),
        ("err_unsupported_format", s.err_unsupported_format),
        ("err_no_valid_frames", s.err_no_valid_frames),
        ("err_wic_failure_prefix", s.err_wic_failure_prefix),
        ("err_svg_parse_prefix", s.err_svg_parse_prefix),
        ("err_svg_too_large", s.err_svg_too_large),
        ("err_decode_failed_prefix", s.err_decode_failed_prefix),
        ("err_gpu_upload_failed_prefix", s.err_gpu_upload_failed_prefix),
        ("save_png_filter", s.save_png_filter),
        ("save_png_title", s.save_png_title),
        ("menu_actual_or_fit", s.menu_actual_or_fit),
        ("menu_fit_width", s.menu_fit_width),
        ("menu_default_zoom", s.menu_default_zoom),
        ("menu_zoom_100", s.menu_zoom_100),
        ("menu_zoom_auto_dpi", s.menu_zoom_auto_dpi),
        ("menu_zoom_fit", s.menu_zoom_fit),
        ("toast_default_zoom_prefix", s.toast_default_zoom_prefix),
        ("menu_play_slideshow", s.menu_play_slideshow),
        ("menu_stop_slideshow", s.menu_stop_slideshow),
        ("menu_fullscreen_overlay", s.menu_fullscreen_overlay),
        ("menu_rotate_cw", s.menu_rotate_cw),
        ("menu_rotate_ccw", s.menu_rotate_ccw),
        ("menu_flip_h", s.menu_flip_h),
        ("menu_flip_v", s.menu_flip_v),
        ("menu_open_file", s.menu_open_file),
        ("menu_copy_image", s.menu_copy_image),
        ("menu_copy_path", s.menu_copy_path),
        ("menu_save_frame_png", s.menu_save_frame_png),
        ("menu_save_image_png", s.menu_save_image_png),
        ("menu_set_wallpaper", s.menu_set_wallpaper),
        ("menu_cycle_backdrop", s.menu_cycle_backdrop),
        ("menu_image_info", s.menu_image_info),
        ("menu_reveal_explorer", s.menu_reveal_explorer),
        ("menu_open_with", s.menu_open_with),
        ("menu_register_assoc", s.menu_register_assoc),
        ("menu_delete_recycle", s.menu_delete_recycle),
        ("menu_close", s.menu_close),
        ("assoc_dlg_title", s.assoc_dlg_title),
        ("assoc_dlg_subtitle", s.assoc_dlg_subtitle),
        ("assoc_scope_badge", s.assoc_scope_badge),
        ("assoc_icon_caption", s.assoc_icon_caption),
        ("assoc_btn_select_all", s.assoc_btn_select_all),
        ("assoc_btn_common", s.assoc_btn_common),
        ("assoc_btn_apply_default", s.assoc_btn_apply_default),
        ("assoc_btn_apply_only", s.assoc_btn_apply_only),
        ("assoc_btn_remove_all", s.assoc_btn_remove_all),
        ("assoc_btn_close", s.assoc_btn_close),
        ("assoc_unreg_done", s.assoc_unreg_done),
        ("assoc_badge_default", s.assoc_badge_default),
        ("assoc_badge_locked", s.assoc_badge_locked),
        ("assoc_locked_summary_prefix", s.assoc_locked_summary_prefix),
        ("assoc_banner_applied", s.assoc_banner_applied),
        ("assoc_banner_applied_open_settings", s.assoc_banner_applied_open_settings),
        ("assoc_banner_unregistered", s.assoc_banner_unregistered),
        ("assoc_banner_failed_prefix", s.assoc_banner_failed_prefix),
        ("toast_single_image_no_slideshow", s.toast_single_image_no_slideshow),
        ("toast_anim_resumed", s.toast_anim_resumed),
        ("toast_anim_paused", s.toast_anim_paused),
        ("toast_anim_speed_prefix", s.toast_anim_speed_prefix),
        ("toast_saved_png_prefix", s.toast_saved_png_prefix),
        ("toast_save_png_failed_prefix", s.toast_save_png_failed_prefix),
        ("toast_copied_image", s.toast_copied_image),
        ("toast_copy_failed", s.toast_copy_failed),
        ("toast_copied_path", s.toast_copied_path),
        ("toast_wallpaper_ok", s.toast_wallpaper_ok),
        ("toast_wallpaper_fail", s.toast_wallpaper_fail),
        ("toast_backdrop_prefix", s.toast_backdrop_prefix),
        ("backdrop_glass", s.backdrop_glass),
        ("backdrop_dark", s.backdrop_dark),
        ("backdrop_light", s.backdrop_light),
        ("toast_fullscreen_on", s.toast_fullscreen_on),
        ("toast_workarea_on", s.toast_workarea_on),
        ("toast_registered_ok", s.toast_registered_ok),
        ("toast_register_failed_prefix", s.toast_register_failed_prefix),
        ("toast_moved_to_recycle", s.toast_moved_to_recycle),
        ("toast_recycle_cancelled", s.toast_recycle_cancelled),
        ("tip_overlay_drag_handle", s.tip_overlay_drag_handle),
        ("menu_pin_to_screen", s.menu_pin_to_screen),
        ("menu_switch_to_windowed", s.menu_switch_to_windowed),
        ("menu_switch_to_overlay", s.menu_switch_to_overlay),
        ("menu_default_window_mode", s.menu_default_window_mode),
        ("menu_window_mode_overlay", s.menu_window_mode_overlay),
        ("menu_window_mode_windowed", s.menu_window_mode_windowed),
        ("menu_open_viewer_settings", s.menu_open_viewer_settings),
        ("toast_pinned_to_screen", s.toast_pinned_to_screen),
        ("toast_tools3000_missing", s.toast_tools3000_missing),
        ("toast_default_window_mode_prefix", s.toast_default_window_mode_prefix),
        ("toast_opening_settings", s.toast_opening_settings),
        ("tip_panorama_enter", s.tip_panorama_enter),
        ("tip_panorama_exit", s.tip_panorama_exit),
        ("tip_panorama_compass", s.tip_panorama_compass),
        ("menu_panorama_360", s.menu_panorama_360),
        ("toast_panorama_entered", s.toast_panorama_entered),
        ("toast_panorama_exited", s.toast_panorama_exited),
        ("toast_panorama_reset", s.toast_panorama_reset),
        ("toast_panorama_unavailable", s.toast_panorama_unavailable),
        ("exif_panorama_label", s.exif_panorama_label),
        ("exif_panorama_value", s.exif_panorama_value),
        ("tip_ocr_image", s.tip_ocr_image),
        ("menu_ocr_image", s.menu_ocr_image),
        ("toast_ocr_sending", s.toast_ocr_sending),
        ("toast_ocr_failed", s.toast_ocr_failed),
        ("tip_print_image", s.tip_print_image),
        ("menu_print_image", s.menu_print_image),
        ("toast_print_preparing", s.toast_print_preparing),
        ("toast_print_wizard_opened", s.toast_print_wizard_opened),
        ("toast_print_sent", s.toast_print_sent),
        ("toast_print_busy", s.toast_print_busy),
        ("toast_print_failed_prefix", s.toast_print_failed_prefix),
    ];
    for grp in s.assoc_grp_titles {
        out.push(("assoc_grp_titles", grp));
    }
    out
}

#[test]
fn parses_all_16_supported_locales_matching_tools3000() {
    assert_eq!(ViewerLanguage::from_tag("zh-CN"), ViewerLanguage::ZhCN);
    assert_eq!(ViewerLanguage::from_tag("zh_SG"), ViewerLanguage::ZhCN);
    assert_eq!(ViewerLanguage::from_tag("zh-Hans"), ViewerLanguage::ZhCN);
    assert_eq!(ViewerLanguage::from_tag("zh-TW"), ViewerLanguage::ZhTW);
    assert_eq!(ViewerLanguage::from_tag("zh-HK"), ViewerLanguage::ZhTW);
    assert_eq!(ViewerLanguage::from_tag("zh-MO"), ViewerLanguage::ZhTW);
    assert_eq!(ViewerLanguage::from_tag("zh-Hant"), ViewerLanguage::ZhTW);
    assert_eq!(ViewerLanguage::from_tag("en-US"), ViewerLanguage::EnUS);
    assert_eq!(ViewerLanguage::from_tag("en-GB"), ViewerLanguage::EnUS);
    assert_eq!(ViewerLanguage::from_tag("ja-JP"), ViewerLanguage::JaJP);
    assert_eq!(ViewerLanguage::from_tag("ko-KR"), ViewerLanguage::KoKR);
    assert_eq!(ViewerLanguage::from_tag("ru-RU"), ViewerLanguage::RuRU);
    assert_eq!(ViewerLanguage::from_tag("pt-BR"), ViewerLanguage::PtBR);
    assert_eq!(ViewerLanguage::from_tag("pt-PT"), ViewerLanguage::PtBR);
    assert_eq!(ViewerLanguage::from_tag("es-ES"), ViewerLanguage::EsES);
    assert_eq!(ViewerLanguage::from_tag("es-419"), ViewerLanguage::EsES);
    assert_eq!(ViewerLanguage::from_tag("de-DE"), ViewerLanguage::DeDE);
    assert_eq!(ViewerLanguage::from_tag("de-AT"), ViewerLanguage::DeDE);
    assert_eq!(ViewerLanguage::from_tag("de_CH"), ViewerLanguage::DeDE);
    assert_eq!(ViewerLanguage::from_tag("fr-FR"), ViewerLanguage::FrFR);
    assert_eq!(ViewerLanguage::from_tag("fr-CA"), ViewerLanguage::FrFR);
    assert_eq!(ViewerLanguage::from_tag("pl-PL"), ViewerLanguage::PlPL);
    assert_eq!(ViewerLanguage::from_tag("tr-TR"), ViewerLanguage::TrTR);
    assert_eq!(ViewerLanguage::from_tag("vi-VN"), ViewerLanguage::ViVN);
    assert_eq!(ViewerLanguage::from_tag("it-IT"), ViewerLanguage::ItIT);
    assert_eq!(ViewerLanguage::from_tag("it-CH"), ViewerLanguage::ItIT);
    assert_eq!(ViewerLanguage::from_tag("id-ID"), ViewerLanguage::IdID);
    assert_eq!(ViewerLanguage::from_tag("ar-SA"), ViewerLanguage::ArSA);
    assert_eq!(ViewerLanguage::from_tag("ar-EG"), ViewerLanguage::ArSA);
    assert_eq!(ViewerLanguage::from_tag("ar-AE"), ViewerLanguage::ArSA);

    // 未知语种安全回退 EnUS
    assert_eq!(ViewerLanguage::from_tag("sv-SE"), ViewerLanguage::EnUS);
    assert_eq!(ViewerLanguage::from_tag("nl-NL"), ViewerLanguage::EnUS);
    assert_eq!(ViewerLanguage::from_tag("uk-UA"), ViewerLanguage::EnUS);
    assert_eq!(ViewerLanguage::from_tag(""), ViewerLanguage::EnUS);

    // 16 语种规范 tag 全部唯一且可无损往返
    let mut seen = HashSet::new();
    for lang in ViewerLanguage::ALL {
        assert!(seen.insert(lang.tag()), "Duplicate tag {}", lang.tag());
        assert_eq!(ViewerLanguage::from_tag(lang.tag()), lang);
    }
    assert_eq!(seen.len(), 16);
}

#[test]
fn maps_windows_langid_accurately_for_all_16_languages() {
    assert_eq!(ViewerLanguage::from_windows_langid(0x0401), ViewerLanguage::ArSA);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0C01), ViewerLanguage::ArSA);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0804), ViewerLanguage::ZhCN);
    assert_eq!(ViewerLanguage::from_windows_langid(0x1004), ViewerLanguage::ZhCN);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0404), ViewerLanguage::ZhTW);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0C04), ViewerLanguage::ZhTW);
    assert_eq!(ViewerLanguage::from_windows_langid(0x1404), ViewerLanguage::ZhTW);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0407), ViewerLanguage::DeDE);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0C07), ViewerLanguage::DeDE);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0409), ViewerLanguage::EnUS);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0809), ViewerLanguage::EnUS);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0C0A), ViewerLanguage::EsES);
    assert_eq!(ViewerLanguage::from_windows_langid(0x080A), ViewerLanguage::EsES);
    assert_eq!(ViewerLanguage::from_windows_langid(0x040C), ViewerLanguage::FrFR);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0C0C), ViewerLanguage::FrFR);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0410), ViewerLanguage::ItIT);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0411), ViewerLanguage::JaJP);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0412), ViewerLanguage::KoKR);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0415), ViewerLanguage::PlPL);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0416), ViewerLanguage::PtBR);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0816), ViewerLanguage::PtBR);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0419), ViewerLanguage::RuRU);
    assert_eq!(ViewerLanguage::from_windows_langid(0x041F), ViewerLanguage::TrTR);
    assert_eq!(ViewerLanguage::from_windows_langid(0x0421), ViewerLanguage::IdID);
    assert_eq!(ViewerLanguage::from_windows_langid(0x042A), ViewerLanguage::ViVN);
    // 未收录语种（如瑞典语 0x041D）回退 EnUS
    assert_eq!(ViewerLanguage::from_windows_langid(0x041D), ViewerLanguage::EnUS);
}

#[test]
fn rtl_flag_and_fallback_fonts_match_manifest() {
    for lang in ViewerLanguage::ALL {
        assert_eq!(lang.is_rtl(), lang == ViewerLanguage::ArSA);
        let expected_font = match lang {
            ViewerLanguage::ZhCN => "Microsoft YaHei UI",
            ViewerLanguage::ZhTW => "Microsoft JhengHei UI",
            ViewerLanguage::JaJP => "Yu Gothic UI",
            ViewerLanguage::KoKR => "Malgun Gothic",
            _ => "Segoe UI",
        };
        assert_eq!(lang.preferred_cjk_fallback_font(), expected_font);
    }
}

#[test]
fn all_16_locales_are_non_empty_zero_emoji_and_preserve_shortcuts() {
    for lang in ViewerLanguage::ALL {
        let s = lang.strings();
        for (field, text) in collect_all_fields(s) {
            assert!(
                !text.trim().is_empty(),
                "Locale {} field {} must not be empty",
                lang.tag(),
                field
            );
            assert!(
                !text.chars().any(is_emoji_char),
                "Locale {} field {} contains forbidden emoji: {:?}",
                lang.tag(),
                field,
                text
            );
        }

        // 校验带快捷键的菜单项均保留 `\t` 快捷键分隔符
        let shortcut_menus = [
            ("menu_actual_or_fit", s.menu_actual_or_fit, "1"),
            ("menu_fit_width", s.menu_fit_width, "W"),
            ("menu_panorama_360", s.menu_panorama_360, "3"),
            ("menu_play_slideshow", s.menu_play_slideshow, "F5"),
            ("menu_stop_slideshow", s.menu_stop_slideshow, "F5"),
            ("menu_fullscreen_overlay", s.menu_fullscreen_overlay, "F11"),
            ("menu_rotate_cw", s.menu_rotate_cw, "Ctrl+R"),
            ("menu_rotate_ccw", s.menu_rotate_ccw, "Ctrl+Shift+R"),
            ("menu_flip_h", s.menu_flip_h, "H"),
            ("menu_flip_v", s.menu_flip_v, "V"),
            ("menu_open_file", s.menu_open_file, "O"),
            ("menu_copy_image", s.menu_copy_image, "Ctrl+C"),
            ("menu_copy_path", s.menu_copy_path, "Ctrl+Shift+C"),
            ("menu_ocr_image", s.menu_ocr_image, "Ctrl+Shift+O"),
            ("menu_save_frame_png", s.menu_save_frame_png, "Ctrl+S"),
            ("menu_save_image_png", s.menu_save_image_png, "Ctrl+S"),
            ("menu_print_image", s.menu_print_image, "Ctrl+P"),
            ("menu_cycle_backdrop", s.menu_cycle_backdrop, "B"),
            ("menu_image_info", s.menu_image_info, "I"),
            ("menu_reveal_explorer", s.menu_reveal_explorer, "F"),
            ("menu_register_assoc", s.menu_register_assoc, "Ctrl+M"),
            ("menu_delete_recycle", s.menu_delete_recycle, "Del"),
            ("menu_close", s.menu_close, "Esc"),
        ];
        for (field, text, expected_key) in shortcut_menus {
            let expected_suffix = format!("\t{expected_key}");
            assert!(
                text.ends_with(&expected_suffix),
                "Locale {} {} must end with {:?}, got {:?}",
                lang.tag(),
                field,
                expected_suffix,
                text
            );
        }

        assert!(s.save_png_filter.contains("(*.png)"));
        assert!(s.open_dialog_title.contains("Tools3000 Picasa Viewer"));
        assert!(s.assoc_dlg_title.contains("Tools3000 Picasa Viewer"));
    }
}

#[test]
fn non_cjk_locales_contain_zero_han_character_pollution() {
    let non_cjk = [
        ViewerLanguage::EnUS,
        ViewerLanguage::KoKR,
        ViewerLanguage::RuRU,
        ViewerLanguage::PtBR,
        ViewerLanguage::EsES,
        ViewerLanguage::DeDE,
        ViewerLanguage::FrFR,
        ViewerLanguage::PlPL,
        ViewerLanguage::TrTR,
        ViewerLanguage::ViVN,
        ViewerLanguage::ItIT,
        ViewerLanguage::IdID,
        ViewerLanguage::ArSA,
    ];
    assert_eq!(non_cjk.len(), 13);

    for lang in non_cjk {
        let s = lang.strings();
        for (field, text) in collect_all_fields(s) {
            assert!(
                !text.chars().any(is_han_char),
                "Locale {} field {} contains unexpected Han character: {:?}",
                lang.tag(),
                field,
                text
            );
        }
        // 验证所有结构化解码错误与 EXIF 在非 CJK 语种下绝对 0 汉字泄露
        let err_samples = [
            DecodeError::ReadMetadata("ENOENT".to_string()),
            DecodeError::OpenFile("EACCES".to_string()),
            DecodeError::ReadFile {
                format: "PNG",
                detail: "EOF".to_string(),
            },
            DecodeError::ZeroDimensions { format: "PNG" },
            DecodeError::DimensionsTooLarge {
                width: 99999,
                height: 99999,
            },
            DecodeError::OutOfMemory,
            DecodeError::InvalidHeader { format: "BMP" },
            DecodeError::TruncatedData { format: "TGA" },
            DecodeError::UnsupportedFormat {
                format: "TIFF",
                detail: "CMYK".to_string(),
            },
            DecodeError::NoValidFrames { format: "GIF" },
            DecodeError::WicFailure("0x88982F50".to_string()),
            DecodeError::SvgParseFailure("invalid xml".to_string()),
            DecodeError::SvgTooLarge,
            DecodeError::DecodeFailed {
                format: "WebP",
                detail: "corrupt".to_string(),
            },
            DecodeError::GpuUploadFailed("E_OUTOFMEMORY".to_string()),
        ];
        for e in &err_samples {
            let txt = s.format_decode_error(e);
            assert!(
                !txt.chars().any(is_han_char),
                "Locale {} DecodeError leaked Han: {:?}",
                lang.tag(),
                txt
            );
        }
        let exif_samples = [
            ExifField::Format(ImageFormatKind::AnimatedGif),
            ExifField::Format(ImageFormatKind::AnimatedWebP),
            ExifField::Format(ImageFormatKind::AnimatedApng),
            ExifField::Format(ImageFormatKind::SvgVector),
            ExifField::Alpha(true),
            ExifField::Alpha(false),
            ExifField::OrientationAuto(6),
            ExifField::FrameCount {
                count: 12,
                best_selected: true,
                duration_sec: None,
            },
            ExifField::FrameCount {
                count: 24,
                best_selected: false,
                duration_sec: Some(1.6),
            },
            ExifField::Panorama360,
        ];
        for f in &exif_samples {
            let (k, v) = s.format_exif_field(f);
            assert!(
                !k.chars().any(is_han_char) && !v.chars().any(is_han_char),
                "Locale {} EXIF leaked Han: ({k:?}, {v:?})",
                lang.tag()
            );
        }
    }
}

#[test]
fn exif_localization_never_pollutes_chinese_with_english_hardcodes() {
    let zh = ViewerLanguage::ZhCN.strings();
    let (_, v_gif) = zh.format_exif_field(&ExifField::Format(ImageFormatKind::AnimatedGif));
    let (_, v_webp) = zh.format_exif_field(&ExifField::Format(ImageFormatKind::AnimatedWebP));
    let (_, v_ori) = zh.format_exif_field(&ExifField::OrientationAuto(6));
    assert_eq!(v_gif, "GIF 动图");
    assert_eq!(v_webp, "WebP 动图");
    assert!(v_ori.contains("已自动纠偏") && !v_ori.contains("Auto"));
}
