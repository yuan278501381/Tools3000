use super::*;

#[test]
fn tab_focus_cycles_forward_and_backward_across_all_controls() {
    let mut cur = HitItem::Row(0);
    for _ in 0..FOCUS_ORDER.len() {
        cur = cycle_focus(cur, false);
    }
    assert_eq!(cur, HitItem::Row(0));
    assert_eq!(cycle_focus(HitItem::Row(0), true), HitItem::BtnClose);
    assert_eq!(cycle_focus(HitItem::BtnClose, false), HitItem::Row(0));
}

#[test]
fn assoc_dialog_layout_fits_without_clipping_across_all_16_languages() {
    unsafe {
        let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)
            .expect("DirectWrite factory should initialize");
        for lang in ViewerLanguage::ALL {
            let formats = build_text_formats(&dw, lang)
                .unwrap_or_else(|e| panic!("build_text_formats failed for {}: {e}", lang.tag()));
            let layout = compute_layout(&dw, &formats, lang);
            let s = lang.strings();

            // 底栏三个主按钮不得重叠、不得越过左右安全边距
            assert!(
                layout.btn_apply_only.left >= 23.5,
                "Locale {} btn_apply_only overflowed left edge: {}",
                lang.tag(),
                layout.btn_apply_only.left
            );
            assert!(layout.btn_apply_only.right < layout.btn_apply_default.left);
            assert!(layout.btn_apply_default.right < layout.btn_close.left);
            assert!(layout.btn_close.right <= DLG_W_DIP - 23.5);

            // 左侧快捷按钮文本实测宽度不得超过按钮净宽
            let side_inner_w = (layout.btn_all.right - layout.btn_all.left) - 16.0;
            for (name, text) in [
                ("select_all", s.assoc_btn_select_all),
                ("common", s.assoc_btn_common),
                ("remove_all", s.assoc_btn_remove_all),
            ] {
                let tw = measure_text_width(&dw, &formats.btn, text);
                assert!(
                    tw <= side_inner_w + 1.0,
                    "Locale {} side button {name} ({text:?}) width {tw:.1} exceeds inner {side_inner_w:.1}",
                    lang.tag()
                );
            }

            // 底栏按钮文本实测宽度不得超出按钮净宽
            for (name, text, rect, fmt) in [
                ("apply_only", s.assoc_btn_apply_only, layout.btn_apply_only, &formats.btn),
                (
                    "apply_default",
                    s.assoc_btn_apply_default,
                    layout.btn_apply_default,
                    &formats.btn_bold,
                ),
                ("close", s.assoc_btn_close, layout.btn_close, &formats.btn),
            ] {
                let tw = measure_text_width(&dw, fmt, text);
                let inner_w = (rect.right - rect.left) - 16.0;
                assert!(
                    tw <= inner_w + 1.0,
                    "Locale {} footer button {name} ({text:?}) width {tw:.1} exceeds inner {inner_w:.1}",
                    lang.tag()
                );
            }

            // 8 组格式标题实测宽度不得超出 196 DIP 行标题上限
            for title in s.assoc_grp_titles {
                let tw = measure_text_width(&dw, &formats.row_title, title);
                assert!(
                    tw <= 196.0,
                    "Locale {} assoc_grp_titles ({title:?}) width {tw:.1} exceeds 196 DIP",
                    lang.tag()
                );
            }

            // 验证 RTL 语种本地化文本启用右向左阅读方向，而品牌名/扩展名/计数值保持 LTR
            if lang.is_rtl() {
                use windows::Win32::Graphics::DirectWrite::DWRITE_READING_DIRECTION_LEFT_TO_RIGHT;
                assert_eq!(formats.subtitle.GetReadingDirection(), DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
                assert_eq!(formats.badge.GetReadingDirection(), DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
                assert_eq!(formats.row_title.GetReadingDirection(), DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
                assert_eq!(formats.card_caption.GetReadingDirection(), DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
                assert_eq!(formats.status.GetReadingDirection(), DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
                assert_eq!(formats.btn.GetReadingDirection(), DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
                assert_eq!(formats.btn_bold.GetReadingDirection(), DWRITE_READING_DIRECTION_RIGHT_TO_LEFT);
                assert_eq!(formats.title.GetReadingDirection(), DWRITE_READING_DIRECTION_LEFT_TO_RIGHT);
                assert_eq!(formats.row_ext.GetReadingDirection(), DWRITE_READING_DIRECTION_LEFT_TO_RIGHT);
                assert_eq!(formats.count_badge.GetReadingDirection(), DWRITE_READING_DIRECTION_LEFT_TO_RIGHT);
            }
        }
    }
}

#[test]
fn dark_bright_accents_use_contrasting_ink_for_wcag_readability() {
    use crate::theme::{ViewerVisualTheme, resolve_accent_color, wcag_contrast_ratio};

    for accent_id in ["amber", "cyan", "mint", "blue", "violet", "coral"] {
        let visual = ViewerVisualTheme {
            is_dark: true,
            high_contrast: false,
            accent: resolve_accent_color(accent_id, true),
            ..ViewerVisualTheme::default()
        };
        let p = palette_for_visual(&visual);
        let on_ac = [p.on_accent.r, p.on_accent.g, p.on_accent.b, p.on_accent.a];
        let ratio = wcag_contrast_ratio(on_ac, visual.accent);
        assert!(
            ratio >= 4.5,
            "dark mode accent {accent_id} on_accent contrast ratio {ratio:.2} < 4.5"
        );
    }
}
