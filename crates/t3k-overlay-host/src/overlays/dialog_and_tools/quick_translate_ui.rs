//! 划词翻译浮窗 D2D 渲染器与原生 Win32 下拉菜单 (`quick_translate_ui.rs`)。
//!
//! 拆分职责以严格控制单文件行数 `<= 2200` 行，覆盖 `QT-03 / QT-05 / QT-08 / QT-09`：
//! - 10 语种本地化短名与完整菜单名（1:1 对齐 `main:QuickTranslatePopupWindow.cpp:74-85`）；
//! - 原生 `TrackPopupMenuEx` 源语种 / 目标语种（含智能自动 + OpenCC 3 项简繁预设 + 打开翻译设置）/ 动态引擎菜单；
//! - `Error` 态「重试」按钮与简繁/就地模式「替换原文」按钮渲染及命中注册；
//! - `ID2D1PathGeometry` 真实弧形旋转 Loading 动画、右侧圆角滚动条滑块、下拉箭头与悬停供应商详情提示。

#[path = "quick_translate_menus.rs"]
mod menus;

pub use menus::{
    ProviderMenuChoice, SelectionBadgeClickOutcome, SelectionTranslateBadge, SourceMenuChoice,
    TargetMenuChoice, show_provider_popup_menu, show_source_lang_popup_menu,
    show_target_lang_popup_menu,
};
#[allow(unused_imports)]
pub(super) use menus::{
    build_convert_chinese_script_payload, build_convert_chinese_script_payload_for_mode,
    is_single_lookup_word, parse_dictionary_response, selection_badge_wnd_proc,
    write_text_to_clipboard_utf16,
};

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, ThemePalette, VectorIconId,
};
use t3k_overlays::quick_translate::{
    ZH_CONVERT_TARGET_AUTO, ZH_CONVERT_TARGET_SIMP, ZH_CONVERT_TARGET_TRAD,
};
use t3k_overlays::{QuickTranslatePopup, QuickTranslatePopupState};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_SMALL,
    D2D1_SWEEP_DIRECTION_CLOCKWISE, ID2D1RenderTarget,
};
use windows_numerics::Vector2;

use super::quick_translate::{
    QuickTranslateHitBox, QuickTranslateHitTarget, QuickTranslateSceneModel,
};
use crate::native_win::{color_to_d2d, rect_f_to_d2d, render_vector_icon_d2d};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    FloatingTooltipSpec, IconPillButtonParams, draw_badge_pill_d2d, draw_dwrite_text, draw_ellipse,
    draw_floating_tooltip_bubble_d2d, draw_glass_capsule_d2d, draw_icon_pill_button_d2d, draw_line,
    draw_rounded_rect, draw_themed_window_card_d2d, fill_rounded_rect, measure_text_size_dip,
    measure_text_width_dip, overlay_dpi_scaled_font_px, overlay_text_format,
    resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

#[derive(Debug, Clone, Default)]
pub struct QuickTranslateProviderOption {
    pub id: String,
    pub label: String,
    pub detail: String,
}

#[derive(Debug, Clone, Default)]
pub struct QuickTranslateRenderExtras {
    pub zh_convert_mode: bool,
    pub can_replace_in_place: bool,
    pub from_clipboard: bool,
    pub pressed_target: Option<QuickTranslateHitTarget>,
    pub provider_detail: String,
    pub loading_stage_text: String,
    pub effective_target_lang: String,
}

pub fn default_quick_providers() -> Vec<QuickTranslateProviderOption> {
    vec![
        QuickTranslateProviderOption {
            id: "edge_free".to_string(),
            label: "Edge / Bing".to_string(),
            detail: "Microsoft Edge Translate (Free)".to_string(),
        },
        QuickTranslateProviderOption {
            id: "google_free".to_string(),
            label: "Google".to_string(),
            detail: "Google Translate (Free)".to_string(),
        },
        QuickTranslateProviderOption {
            id: "deepl".to_string(),
            label: "DeepL".to_string(),
            detail: "DeepL API".to_string(),
        },
        QuickTranslateProviderOption {
            id: "openai_compatible".to_string(),
            label: "OpenAI".to_string(),
            detail: "OpenAI Compatible LLM".to_string(),
        },
        QuickTranslateProviderOption {
            id: "claude".to_string(),
            label: "Claude".to_string(),
            detail: "Anthropic Claude".to_string(),
        },
        QuickTranslateProviderOption {
            id: "index_translate".to_string(),
            label: "IndexTranslate".to_string(),
            detail: "Index Translate".to_string(),
        },
    ]
}

pub(crate) fn is_zh_ui(i18n: &OverlayI18n) -> bool {
    matches!(
        i18n.current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    )
}

/// 按当前界面语言本地化源/目标语种胶囊短文案（QT-09）。
pub fn short_lang_label_localized(code: &str, detected: &str, i18n: &OverlayI18n) -> String {
    let zh = is_zh_ui(i18n);
    let trimmed = code.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
        let base = if zh { "自动" } else { "Auto" };
        if !detected.trim().is_empty() && !detected.eq_ignore_ascii_case("auto") {
            let det_lbl = QuickTranslatePopup::find_supported_language(detected)
                .map(|e| if zh { e.zh_short } else { e.en_short })
                .unwrap_or(detected);
            return format!("{base}({det_lbl})");
        }
        return base.to_string();
    }
    if QuickTranslatePopup::is_zh_convert_target_code(trimmed) {
        return match trimmed {
            ZH_CONVERT_TARGET_TRAD => if zh { "转繁体" } else { "To Trad" }.to_string(),
            ZH_CONVERT_TARGET_SIMP => if zh { "转简体" } else { "To Simp" }.to_string(),
            _ => if zh { "简繁互转" } else { "Simp/Trad" }.to_string(),
        };
    }
    if let Some(entry) = QuickTranslatePopup::find_supported_language(trimmed) {
        return if zh { entry.zh_short } else { entry.en_short }.to_string();
    }
    trimmed
        .split('-')
        .next()
        .unwrap_or(trimmed)
        .to_ascii_uppercase()
}

/// 格式化目标语种下拉胶囊标签（区分自动双向互译 `自动·简中` 与简繁自动方向 `简繁·繁体`/`简繁·简体`）。
pub fn format_target_lang_label_localized(
    target_pref: &str,
    effective_target: &str,
    i18n: &OverlayI18n,
) -> String {
    let zh = is_zh_ui(i18n);
    let pref = target_pref.trim();
    let eff = effective_target.trim();
    if pref == ZH_CONVERT_TARGET_AUTO {
        return match eff {
            ZH_CONVERT_TARGET_TRAD => if zh { "简繁·繁体" } else { "ZH · Trad" }.to_string(),
            ZH_CONVERT_TARGET_SIMP => if zh { "简繁·简体" } else { "ZH · Simp" }.to_string(),
            _ => if zh { "简繁互转" } else { "Simp / Trad" }.to_string(),
        };
    }
    if pref.is_empty() || pref.eq_ignore_ascii_case("auto") {
        if !eff.is_empty() && !eff.eq_ignore_ascii_case("auto") {
            let short = short_lang_label_localized(eff, "", i18n);
            return if zh {
                format!("自动·{short}")
            } else {
                format!("Auto · {short}")
            };
        }
        return if zh { "自动" } else { "Auto" }.to_string();
    }
    short_lang_label_localized(pref, "", i18n)
}

/// 基于 DirectWrite 实测文本高度动态计算划词翻译浮窗物理尺寸（对齐 `main:QuickTranslatePopupWindow.cpp:1028-1117`）。
pub(super) fn measure_quick_translate_desired_size_px(
    model: &QuickTranslateSceneModel,
    extras: &QuickTranslateRenderExtras,
    scale: f32,
    i18n: &OverlayI18n,
) -> (i32, i32) {
    let s = scale.clamp(0.85, 3.0);
    let card_w = (468.0 * s).round().max(360.0);
    let pad = 16.0 * s;
    let header_h = 44.0 * s;
    let footer_h = 46.0 * s;
    let section_gap = 10.0 * s;
    let body_w = (card_w - pad * 2.0).max(120.0);

    let measured_h = crate::native_win::with_overlay_gfx(|gfx| {
        let src_h = if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            overlay_dpi_scaled_font_px(12.5, s),
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Near,
            true,
            i18n,
        ) {
            let (_, th) =
                measure_text_size_dip(&gfx.dwrite_factory, &model.source_text, &fmt, body_w - 18.0 * s);
            if model.source_expanded {
                th.clamp(36.0 * s, 108.0 * s) + 14.0 * s
            } else {
                th.clamp(20.0 * s, 38.0 * s) + 14.0 * s
            }
        } else if model.source_expanded {
            72.0 * s
        } else {
            34.0 * s
        };

        let body_text = match model.state {
            QuickTranslatePopupState::Loading => {
                if !extras.loading_stage_text.trim().is_empty() {
                    extras.loading_stage_text.clone()
                } else {
                    i18n.tr_fmt(
                        "正在使用 {0} 翻译...",
                        "Translating via {0}...",
                        &[&model.engine_label],
                    )
                }
            }
            QuickTranslatePopupState::Error => {
                if model.error_message.is_empty() {
                    i18n.tr("翻译失败", "Translation failed")
                } else {
                    model.error_message.clone()
                }
            }
            QuickTranslatePopupState::Ready | QuickTranslatePopupState::Hidden => {
                if model.translated_text.is_empty() {
                    model.source_text.clone()
                } else {
                    model.translated_text.clone()
                }
            }
        };
        let body_font_dip = match model.state {
            QuickTranslatePopupState::Loading => 13.5,
            QuickTranslatePopupState::Error => 13.0,
            QuickTranslatePopupState::Ready | QuickTranslatePopupState::Hidden => 14.5,
        };
        let body_h = if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            overlay_dpi_scaled_font_px(body_font_dip, s),
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Near,
            true,
            i18n,
        ) {
            let (_, th) =
                measure_text_size_dip(&gfx.dwrite_factory, &body_text, &fmt, body_w - 8.0 * s);
            (th + 10.0 * s).max(34.0 * s)
        } else {
            42.0 * s
        };

        let dict_reserve = if let Some(ref d) = model.dictionary {
            if d.examples.is_empty() {
                76.0 * s
            } else {
                96.0 * s
            }
        } else {
            0.0
        };

        header_h + section_gap + src_h + section_gap + body_h + dict_reserve + footer_h + 12.0 * s
    });

    let desired_h = measured_h.unwrap_or_else(|| {
        let mut h = 232.0;
        if model.source_expanded {
            h += 62.0;
        }
        if model.dictionary.is_some() {
            h += 80.0;
        }
        if model.translated_text.chars().count() > 110 {
            h += 64.0;
        }
        h * s
    });
    (
        card_w as i32,
        desired_h.clamp(172.0 * s, 500.0 * s).round() as i32,
    )
}

fn draw_dropdown_chevron(rt: &ID2D1RenderTarget, rect: RectF, s: f32, is_rtl: bool, color: ColorF) {
    let cx = if is_rtl {
        rect.left + 7.0 * s
    } else {
        rect.right - 7.0 * s
    };
    let cy = rect.top + rect.height() * 0.5 + 0.5 * s;
    let hw = 3.0 * s;
    let sw = (1.25 * s).max(1.1);
    draw_line(rt, PointF::new(cx - hw, cy - hw * 0.45), PointF::new(cx, cy + hw * 0.55), sw, color);
    draw_line(rt, PointF::new(cx, cy + hw * 0.55), PointF::new(cx + hw, cy - hw * 0.45), sw, color);
}

/// QT-08: 使用真实 `ID2D1PathGeometry` 圆弧绘制平滑旋转加载动画（替代静止短直线）。
#[allow(clippy::too_many_arguments)]
fn draw_rotating_arc_spinner_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    radius: f32,
    phase: f32,
    track_col: ColorF,
    arc_col: ColorF,
    stroke_w: f32,
) {
    draw_ellipse(rt, PointF::new(cx, cy), radius, radius, stroke_w, track_col);
    let Ok(path) = (unsafe { gfx.d2d_factory.CreatePathGeometry() }) else {
        return;
    };
    let Ok(sink) = (unsafe { path.Open() }) else {
        return;
    };
    let sweep = 2.15f32; // ~123 deg arc
    let start = Vector2 {
        x: cx + phase.cos() * radius,
        y: cy + phase.sin() * radius,
    };
    let end = Vector2 {
        x: cx + (phase + sweep).cos() * radius,
        y: cy + (phase + sweep).sin() * radius,
    };
    unsafe {
        sink.BeginFigure(start, D2D1_FIGURE_BEGIN_HOLLOW);
        sink.AddArc(&D2D1_ARC_SEGMENT {
            point: end,
            size: D2D_SIZE_F {
                width: radius,
                height: radius,
            },
            rotationAngle: 0.0,
            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
            arcSize: D2D1_ARC_SIZE_SMALL,
        });
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        if sink.Close().is_ok()
            && let Ok(brush) = rt.CreateSolidColorBrush(&color_to_d2d(arc_col), None)
        {
            rt.DrawGeometry(&path, &brush, stroke_w, None);
        }
    }
}

/// 纯 D2D 渲染划词悬浮球 (`Tools3000_SelectionTranslateOrb`)。
#[allow(clippy::too_many_arguments)]
pub fn render_selection_badge_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectF,
    hovered: bool,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    _i18n: &OverlayI18n,
) {
    if !bounds.is_valid() {
        return;
    }
    let radius = (bounds.width().min(bounds.height()) * 0.34).max(7.0);
    draw_glass_capsule_d2d(rt, bounds, radius, palette, floating_style, backdrop, false);
    if hovered {
        fill_rounded_rect(
            rt,
            bounds.inset(1.0, 1.0),
            (radius - 1.0).max(4.0),
            palette.accent_soft_bg,
        );
        draw_rounded_rect(
            rt,
            bounds.inset(0.8, 0.8),
            (radius - 0.8).max(4.0),
            1.25,
            palette.accent_border,
        );
    }
    let icon_pad = (bounds.width().min(bounds.height()) * 0.22).max(4.0);
    let icon_rect = bounds.inset(icon_pad, icon_pad);
    let fg = if hovered {
        palette.accent_text
    } else {
        resolve_wcag_accessible_fg(palette.accent, palette.panel_bg, palette)
    };
    render_vector_icon_d2d(gfx, rt, VectorIconId::ActionTranslate, icon_rect, fg, None);
}

/// 纯 D2D 场景渲染：完整 1:1 呈现 `Tools3000_QuickTranslatePopup`（保持既有公开签名不变）。
#[allow(clippy::too_many_arguments)]
pub fn render_quick_translate_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectF,
    model: &QuickTranslateSceneModel,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) -> Vec<QuickTranslateHitBox> {
    render_quick_translate_scene_with_scroll_and_extras_d2d(
        gfx,
        rt,
        bounds,
        model,
        &QuickTranslateRenderExtras::default(),
        palette,
        floating_style,
        backdrop,
        i18n,
        0.0,
    )
    .0
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_quick_translate_scene_with_scroll_and_extras_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    bounds: RectF,
    model: &QuickTranslateSceneModel,
    extras: &QuickTranslateRenderExtras,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
    scroll_offset_dip: f32,
) -> (Vec<QuickTranslateHitBox>, f32) {
    let mut hits = Vec::new();
    let mut max_scroll_dip = 0.0f32;
    if !bounds.is_valid() {
        return (hits, max_scroll_dip);
    }
    let s = model.scale.clamp(0.85, 3.0);
    let pad = 16.0 * s;
    let header_h = 44.0 * s;
    let footer_h = 46.0 * s;
    let section_gap = 10.0 * s;
    let is_rtl = i18n.is_rtl();
    let radius = (12.0 * s).min(bounds.height() * 0.25);

    let badge_font_px = overlay_dpi_scaled_font_px(12.0, s);
    let small_font_px = overlay_dpi_scaled_font_px(11.8, s);
    let source_font_px = overlay_dpi_scaled_font_px(12.5, s);
    let loading_font_px = overlay_dpi_scaled_font_px(13.5, s);
    let error_font_px = overlay_dpi_scaled_font_px(13.0, s);
    let body_font_px = overlay_dpi_scaled_font_px(14.5, s);
    let btn_font_px = overlay_dpi_scaled_font_px(12.5, s);

    draw_themed_window_card_d2d(rt, bounds, radius, palette, floating_style, backdrop, false);

    // 1. 顶栏：[源语种 ▾] [互换] [目标语种 ▾] [引擎 ▾] · 来源标签 ... [钉选] [关闭]
    let pill_h = 26.0 * s;
    let header_top = bounds.top + (header_h - pill_h) * 0.5;
    let icon_sz = 26.0 * s;
    let gap = 5.0 * s;

    let src_lbl = short_lang_label_localized(&model.source_lang, &model.detected_source_lang, i18n);
    let dst_lbl = format_target_lang_label_localized(
        &model.target_lang,
        &extras.effective_target_lang,
        i18n,
    );
    let pill_measure_fmt = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        badge_font_px,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    )
    .ok();
    let measure_pill = |txt: &str| -> f32 {
        if let Some(ref fmt) = pill_measure_fmt {
            measure_text_width_dip(&gfx.dwrite_factory, txt, fmt)
        } else {
            (txt.chars().count() as f32) * 8.0 * s
        }
    };
    let src_w = (measure_pill(&src_lbl) + 28.0 * s).clamp(62.0 * s, 118.0 * s);
    let dst_w = (measure_pill(&dst_lbl) + 28.0 * s).clamp(62.0 * s, 118.0 * s);

    let mut x = bounds.left + pad;
    let src_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, src_w, pill_h), is_rtl);
    let src_pressed = extras.pressed_target == Some(QuickTranslateHitTarget::SourceLang);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: if src_pressed { src_rc.inset(0.6 * s, 0.6 * s) } else { src_rc },
            radius: 6.5 * s,
            label: Some(&src_lbl),
            hovered: model.hovered == Some(QuickTranslateHitTarget::SourceLang) || src_pressed,
            active: !model.source_lang.eq_ignore_ascii_case("auto"),
            font_size_dip: badge_font_px,
            trailing_inset_px: 16.0 * s,
            ..Default::default()
        },
        palette,
        i18n,
    );
    draw_dropdown_chevron(rt, src_rc, s, is_rtl, palette.secondary_text);
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SourceLang,
        rect: src_rc,
    });
    x += src_w + gap;

    let swap_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, icon_sz, pill_h), is_rtl);
    let swap_pressed = extras.pressed_target == Some(QuickTranslateHitTarget::SwapLang);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: if swap_pressed { swap_rc.inset(0.6 * s, 0.6 * s) } else { swap_rc },
            radius: 6.5 * s,
            icon: Some(VectorIconId::ActionSwap),
            hovered: model.hovered == Some(QuickTranslateHitTarget::SwapLang) || swap_pressed,
            icon_size_dip: 14.0 * s,
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SwapLang,
        rect: swap_rc,
    });
    x += icon_sz + gap;

    let dst_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, dst_w, pill_h), is_rtl);
    let dst_pressed = extras.pressed_target == Some(QuickTranslateHitTarget::TargetLang);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: if dst_pressed { dst_rc.inset(0.6 * s, 0.6 * s) } else { dst_rc },
            radius: 6.5 * s,
            label: Some(&dst_lbl),
            hovered: model.hovered == Some(QuickTranslateHitTarget::TargetLang) || dst_pressed,
            active: true,
            font_size_dip: badge_font_px,
            trailing_inset_px: 16.0 * s,
            ..Default::default()
        },
        palette,
        i18n,
    );
    draw_dropdown_chevron(rt, dst_rc, s, is_rtl, palette.accent_text);
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::TargetLang,
        rect: dst_rc,
    });
    x += dst_w + gap;

    let close_x = bounds.right - pad - icon_sz;
    let pin_x = close_x - 6.0 * s - icon_sz;

    let mid_avail = (pin_x - 6.0 * s - x).max(0.0);
    let mut eng_anchor_rc: Option<RectF> = None;
    if mid_avail >= 48.0 * s {
        let source_tag = if extras.from_clipboard {
            i18n.tr("剪贴板", "Clipboard")
        } else {
            i18n.tr("划词", "Selection")
        };
        let tag_display = format!("· {source_tag}");
        let tag_w = measure_pill(&tag_display) + 6.0 * s;
        let ideal_eng_w = (measure_pill(&model.engine_label) + 28.0 * s).clamp(58.0 * s, 114.0 * s);
        let show_tag_beside = mid_avail >= ideal_eng_w + tag_w + 6.0 * s;
        let eng_w = if show_tag_beside {
            ideal_eng_w
        } else if mid_avail >= 64.0 * s + tag_w + 4.0 * s {
            (mid_avail - tag_w - 4.0 * s).max(56.0 * s)
        } else {
            mid_avail.min(114.0 * s)
        };
        let eng_rc = rtl_rect(bounds, RectF::from_xywh(x, header_top, eng_w, pill_h), is_rtl);
        let eng_pressed = extras.pressed_target == Some(QuickTranslateHitTarget::EngineSelector);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: if eng_pressed { eng_rc.inset(0.6 * s, 0.6 * s) } else { eng_rc },
                radius: 6.5 * s,
                label: Some(&model.engine_label),
                hovered: model.hovered == Some(QuickTranslateHitTarget::EngineSelector) || eng_pressed,
                font_size_dip: small_font_px,
                trailing_inset_px: 16.0 * s,
                ..Default::default()
            },
            palette,
            i18n,
        );
        draw_dropdown_chevron(rt, eng_rc, s, is_rtl, palette.secondary_text);
        hits.push(QuickTranslateHitBox {
            target: QuickTranslateHitTarget::EngineSelector,
            rect: eng_rc,
        });
        eng_anchor_rc = Some(eng_rc);

        let tag_left = x + eng_w + 5.0 * s;
        let tag_avail = (pin_x - 6.0 * s - tag_left).max(0.0);
        if tag_avail >= 30.0 * s
            && let Ok(tag_fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                small_font_px,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                i18n,
            )
        {
            let tag_rc = rtl_rect(
                bounds,
                RectF::from_xywh(tag_left, header_top, tag_avail, pill_h),
                is_rtl,
            );
            let tag_col =
                resolve_wcag_accessible_fg(palette.muted_text, palette.panel_bg, palette);
            draw_dwrite_text(rt, &tag_display, &tag_fmt, tag_rc, tag_col);
        }
    }

    for (tx, target, icon, active) in [
        (pin_x, QuickTranslateHitTarget::Pin, VectorIconId::ActionPin, model.pinned),
        (close_x, QuickTranslateHitTarget::Close, VectorIconId::ActionClose, false),
    ] {
        let brc = rtl_rect(bounds, RectF::from_xywh(tx, header_top, icon_sz, pill_h), is_rtl);
        let pressed = extras.pressed_target == Some(target);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: if pressed { brc.inset(0.6 * s, 0.6 * s) } else { brc },
                radius: 6.5 * s,
                icon: Some(icon),
                hovered: model.hovered == Some(target) || pressed,
                active,
                icon_size_dip: 14.0 * s,
                ..Default::default()
            },
            palette,
            i18n,
        );
        hits.push(QuickTranslateHitBox { target, rect: brc });
    }

    let div_y = bounds.top + header_h;
    draw_line(
        rt,
        PointF::new(bounds.left + pad, div_y),
        PointF::new(bounds.right - pad, div_y),
        (1.0 * s).max(1.0),
        palette.divider,
    );

    // 2. 主体区（悬停引擎提示改用末尾独立浮层气泡，严禁插入流式布局导致内容抖动）
    let footer_top = bounds.bottom - footer_h;
    let body_left = bounds.left + pad;
    let body_w = (bounds.width() - pad * 2.0).max(80.0);
    let mut cur_y = div_y + section_gap;

    // 2a. 可折叠原文区（按 DWrite 实测动态高度）
    let src_fmt_opt = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        source_font_px,
        TextWeight::Medium,
        TextAlign::Leading,
        if model.source_expanded {
            TextParaAlign::Near
        } else {
            TextParaAlign::Center
        },
        true,
        i18n,
    )
    .ok();
    let src_card_h = if let Some(ref fmt) = src_fmt_opt {
        let (_, th) = measure_text_size_dip(
            &gfx.dwrite_factory,
            &model.source_text,
            fmt,
            (body_w - 18.0 * s).max(40.0),
        );
        if model.source_expanded {
            th.clamp(36.0 * s, 108.0 * s) + 14.0 * s
        } else {
            th.clamp(20.0 * s, 38.0 * s) + 14.0 * s
        }
    } else if model.source_expanded {
        68.0 * s
    } else {
        34.0 * s
    };
    let max_src_h = ((footer_top - cur_y) * 0.42).max(32.0 * s);
    let src_card_h = src_card_h.min(max_src_h);
    let src_card = RectF::from_xywh(body_left, cur_y, body_w, src_card_h);
    fill_rounded_rect(rt, src_card, 8.0 * s, palette.chip_bg);
    draw_rounded_rect(rt, src_card, 8.0 * s, (1.0 * s).max(1.0), palette.chip_border);
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SourceExpandToggle,
        rect: src_card,
    });

    if let Some(ref src_fmt) = src_fmt_opt {
        let src_col = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
        let hint_lbl = if model.source_expanded {
            model.source_text.clone()
        } else if model.source_text.chars().count() > 54 {
            let short: String = model.source_text.chars().take(52).collect();
            format!("{short}...")
        } else if model.source_text.is_empty() {
            i18n.tr("点击展开原文", "Click to expand source")
        } else {
            model.source_text.clone()
        };
        unsafe {
            rt.PushAxisAlignedClip(&rect_f_to_d2d(src_card), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        draw_dwrite_text(
            rt,
            &hint_lbl,
            src_fmt,
            src_card.inset(9.0 * s, 5.0 * s),
            src_col,
        );
        unsafe {
            rt.PopAxisAlignedClip();
        }
    }
    cur_y += src_card_h + section_gap;

    // 2b. 译文区 / Loading 引擎与容灾阶段文案 / Error
    let min_dict_h = if model.dictionary.is_some() { 64.0 * s } else { 0.0 };
    let max_trans_bottom = (footer_top
        - 8.0 * s
        - if min_dict_h > 0.0 {
            min_dict_h + 10.0 * s
        } else {
            0.0
        })
    .max(cur_y + 38.0 * s);
    let max_trans_h = (max_trans_bottom - cur_y).max(38.0 * s);

    let trans_bottom = match model.state {
        QuickTranslatePopupState::Loading => {
            let trans_rect = RectF::new(
                body_left,
                cur_y,
                body_left + body_w,
                (cur_y + 44.0 * s).min(max_trans_bottom),
            );
            let cx = if is_rtl {
                trans_rect.right - 14.0 * s
            } else {
                trans_rect.left + 12.0 * s
            };
            let cy = trans_rect.top + 15.0 * s;
            draw_rotating_arc_spinner_d2d(
                gfx,
                rt,
                cx,
                cy,
                6.8 * s,
                model.spinner_phase,
                palette.accent_soft_bg,
                palette.accent,
                2.0 * s,
            );

            let stage_txt = if !extras.loading_stage_text.trim().is_empty() {
                extras.loading_stage_text.clone()
            } else {
                i18n.tr_fmt(
                    "正在使用 {0} 翻译...",
                    "Translating via {0}...",
                    &[&model.engine_label],
                )
            };
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                loading_font_px,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                let text_rc = if is_rtl {
                    RectF::new(
                        trans_rect.left,
                        trans_rect.top + 4.0 * s,
                        trans_rect.right - 28.0 * s,
                        trans_rect.bottom,
                    )
                } else {
                    RectF::new(
                        trans_rect.left + 28.0 * s,
                        trans_rect.top + 4.0 * s,
                        trans_rect.right,
                        trans_rect.bottom,
                    )
                };
                let fg =
                    resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
                draw_dwrite_text(rt, &stage_txt, &fmt, text_rc, fg);
            }
            trans_rect.bottom
        }
        QuickTranslatePopupState::Error => {
            let err_txt = if model.error_message.is_empty() {
                i18n.tr("翻译失败", "Translation failed")
            } else {
                model.error_message.clone()
            };
            let text_used_h = if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                error_font_px,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                let (_, th) = measure_text_size_dip(&gfx.dwrite_factory, &err_txt, &fmt, body_w);
                let h = (th + 8.0 * s).clamp(32.0 * s, max_trans_h);
                let err_rc = RectF::new(body_left, cur_y, body_left + body_w, cur_y + h);
                draw_dwrite_text(rt, &err_txt, &fmt, err_rc, palette.danger_text);
                h
            } else {
                36.0 * s
            };
            cur_y + text_used_h
        }
        QuickTranslatePopupState::Ready | QuickTranslatePopupState::Hidden => {
            let out_txt = if model.translated_text.is_empty() {
                model.source_text.as_str()
            } else {
                model.translated_text.as_str()
            };
            let used_h = if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                body_font_px,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                let (_, th) =
                    measure_text_size_dip(&gfx.dwrite_factory, out_txt, &fmt, body_w - 8.0 * s);
                let full_h = th + 12.0 * s;
                let h = full_h.clamp(38.0 * s, max_trans_h);
                let overflow = (full_h - h).max(0.0);
                max_scroll_dip = overflow;
                let has_sb = overflow > 0.5;
                let text_w = if has_sb { body_w - 9.0 * s } else { body_w };
                let text_l = if has_sb && is_rtl {
                    body_left + 9.0 * s
                } else {
                    body_left
                };
                let clamped_scroll = scroll_offset_dip.clamp(0.0, overflow);
                let trans_rect = RectF::new(text_l, cur_y, text_l + text_w, cur_y + h);
                let draw_rect = RectF::new(
                    text_l,
                    cur_y - clamped_scroll,
                    text_l + text_w,
                    cur_y - clamped_scroll + full_h.max(h),
                );
                let body_fg =
                    resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
                unsafe {
                    rt.PushAxisAlignedClip(
                        &rect_f_to_d2d(trans_rect),
                        D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                    );
                }
                draw_dwrite_text(rt, out_txt, &fmt, draw_rect, body_fg);
                unsafe {
                    rt.PopAxisAlignedClip();
                }

                // QT-08: 长译文视口右侧绘制 4dip 圆角半透明滚动条滑块
                if has_sb {
                    let sb_w = 4.0 * s;
                    let sb_x = if is_rtl {
                        body_left + 1.0 * s
                    } else {
                        body_left + body_w - sb_w
                    };
                    fill_rounded_rect(
                        rt,
                        RectF::from_xywh(sb_x, cur_y, sb_w, h),
                        sb_w * 0.5,
                        palette.divider.with_alpha(0.35),
                    );
                    let ratio = (h / full_h.max(1.0)).clamp(0.14, 1.0);
                    let thumb_h = (h * ratio).max(20.0 * s);
                    let prog = (clamped_scroll / overflow.max(1.0)).clamp(0.0, 1.0);
                    fill_rounded_rect(
                        rt,
                        RectF::from_xywh(sb_x, cur_y + (h - thumb_h) * prog, sb_w, thumb_h),
                        sb_w * 0.5,
                        palette.secondary_text.with_alpha(0.58),
                    );
                }
                h
            } else {
                42.0 * s
            };
            cur_y + used_h
        }
    };

    // 2c. 词典卡片
    if let Some(ref dict) = model.dictionary {
        let dict_top = trans_bottom + 8.0 * s;
        let dict_h = (footer_top - 10.0 * s - dict_top).clamp(64.0 * s, 112.0 * s);
        let dict_rc = RectF::from_xywh(body_left, dict_top, body_w, dict_h);
        fill_rounded_rect(rt, dict_rc, 8.0 * s, palette.chip_bg);
        draw_rounded_rect(rt, dict_rc, 8.0 * s, (1.0 * s).max(1.0), palette.chip_border);

        let dict_title = i18n.tr("词典释义", "Dictionary");
        let badge_rc = rtl_rect(
            dict_rc,
            RectF::from_xywh(dict_rc.left + 8.0 * s, dict_rc.top + 6.0 * s, 72.0 * s, 20.0 * s),
            is_rtl,
        );
        draw_badge_pill_d2d(
            gfx,
            rt,
            badge_rc,
            5.0 * s,
            &dict_title,
            palette.accent_soft_bg,
            Some(palette.accent_border),
            palette.accent_text,
            small_font_px,
            i18n,
        );
        if let Ok(dfmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            badge_font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
            let head_line = format!("{} {}  {}", dict.word, dict.phonetic, dict.part_of_speech);
            let head_rc = rtl_rect(
                dict_rc,
                RectF::from_xywh(
                    dict_rc.left + 86.0 * s,
                    dict_rc.top + 6.0 * s,
                    (dict_rc.width() - 94.0 * s).max(40.0),
                    20.0 * s,
                ),
                is_rtl,
            );
            draw_dwrite_text(rt, head_line.trim(), &dfmt, head_rc, fg);
        }
        if let Ok(def_fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            badge_font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Near,
            true,
            i18n,
        ) {
            let mut def_txt = dict.definitions.join(" ; ");
            if dict_h >= 82.0 * s && !dict.examples.is_empty() {
                def_txt.push('\n');
                def_txt.push_str(&dict.examples[0]);
            }
            let def_rc = RectF::new(
                dict_rc.left + 8.0 * s,
                dict_rc.top + 28.0 * s,
                dict_rc.right - 8.0 * s,
                dict_rc.bottom - 4.0 * s,
            );
            let sec_fg =
                resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
            draw_dwrite_text(rt, &def_txt, &def_fmt, def_rc, sec_fg);
        }
    }

    // 3. 底栏分割线 + 左侧 [朗读][生词本][展开] + 中间提示 (Ctrl+C · Esc / 悬停动态文案) + 右侧 [重试/替换原文][主色复制]
    draw_line(
        rt,
        PointF::new(bounds.left + pad, footer_top),
        PointF::new(bounds.right - pad, footer_top),
        (1.0 * s).max(1.0),
        palette.divider,
    );
    let btn_h = 28.0 * s;
    let btn_y = footer_top + (footer_h - btn_h) * 0.5;
    let action_gap = 6.0 * s;

    let mut fx = bounds.left + pad;
    let speak_rc = rtl_rect(bounds, RectF::from_xywh(fx, btn_y, 28.0 * s, btn_h), is_rtl);
    let speak_pressed = extras.pressed_target == Some(QuickTranslateHitTarget::SpeakTts);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: if speak_pressed { speak_rc.inset(0.6 * s, 0.6 * s) } else { speak_rc },
            radius: 6.5 * s,
            icon: Some(if model.tts_speaking {
                VectorIconId::ActionSpeakerMuted
            } else {
                VectorIconId::ActionSpeaker
            }),
            hovered: model.hovered == Some(QuickTranslateHitTarget::SpeakTts) || speak_pressed,
            active: model.tts_speaking,
            icon_size_dip: 15.0 * s,
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::SpeakTts,
        rect: speak_rc,
    });
    fx += 28.0 * s + action_gap;

    let vocab_rc = rtl_rect(bounds, RectF::from_xywh(fx, btn_y, 28.0 * s, btn_h), is_rtl);
    let vocab_pressed = extras.pressed_target == Some(QuickTranslateHitTarget::ToggleVocab);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: if vocab_pressed { vocab_rc.inset(0.6 * s, 0.6 * s) } else { vocab_rc },
            radius: 6.5 * s,
            icon: Some(if model.in_vocab {
                VectorIconId::ActionStarFilled
            } else {
                VectorIconId::ActionStar
            }),
            hovered: model.hovered == Some(QuickTranslateHitTarget::ToggleVocab) || vocab_pressed,
            active: model.in_vocab,
            accent_override: model.in_vocab.then_some(ColorF::from_hex(0xF59E0B, 1.0)),
            icon_size_dip: 15.0 * s,
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::ToggleVocab,
        rect: vocab_rc,
    });
    fx += 28.0 * s + action_gap;

    let expand_rc = rtl_rect(bounds, RectF::from_xywh(fx, btn_y, 28.0 * s, btn_h), is_rtl);
    let expand_pressed = extras.pressed_target == Some(QuickTranslateHitTarget::OpenFullWindow);
    draw_icon_pill_button_d2d(
        gfx,
        rt,
        &IconPillButtonParams {
            rect: if expand_pressed { expand_rc.inset(0.6 * s, 0.6 * s) } else { expand_rc },
            radius: 6.5 * s,
            icon: Some(VectorIconId::ActionExternalLink),
            hovered: model.hovered == Some(QuickTranslateHitTarget::OpenFullWindow)
                || expand_pressed,
            icon_size_dip: 15.0 * s,
            ..Default::default()
        },
        palette,
        i18n,
    );
    hits.push(QuickTranslateHitBox {
        target: QuickTranslateHitTarget::OpenFullWindow,
        rect: expand_rc,
    });
    fx += 28.0 * s + 8.0 * s;

    let is_zh_mode = extras.zh_convert_mode
        || QuickTranslatePopup::is_zh_convert_target_code(&model.target_lang);
    let show_replace =
        model.state == QuickTranslatePopupState::Ready && (is_zh_mode || extras.can_replace_in_place);
    let mut right_cursor_ltr = bounds.right - pad;

    // 仅 Ready 态显示主强调色实底复制按钮（1:1 对齐 main:QuickTranslatePopupWindow.cpp:2213-2224）
    if model.state == QuickTranslatePopupState::Ready {
        let copy_lbl = if model.copied_feedback {
            i18n.tr("已复制", "Copied")
        } else if is_zh_mode {
            i18n.tr("复制结果", "Copy Result")
        } else {
            i18n.tr("复制译文", "Copy Result")
        };
        let copy_w = if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            btn_font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, &copy_lbl, &fmt);
            (tw + 34.0 * s).clamp(84.0 * s, 146.0 * s)
        } else {
            104.0 * s
        };
        let copy_left_ltr = right_cursor_ltr - copy_w;
        let copy_rc = rtl_rect(
            bounds,
            RectF::from_xywh(copy_left_ltr, btn_y, copy_w, btn_h),
            is_rtl,
        );
        let copy_hovered = model.hovered == Some(QuickTranslateHitTarget::CopyTranslation);
        let copy_pressed = extras.pressed_target == Some(QuickTranslateHitTarget::CopyTranslation);
        let draw_rc = if copy_pressed {
            copy_rc.inset(0.6 * s, 0.6 * s)
        } else {
            copy_rc
        };
        let accent_fill = if copy_pressed {
            ColorF::rgba(
                (palette.accent.r * 0.86).clamp(0.0, 1.0),
                (palette.accent.g * 0.86).clamp(0.0, 1.0),
                (palette.accent.b * 0.86).clamp(0.0, 1.0),
                1.0,
            )
        } else if copy_hovered {
            ColorF::rgba(
                (palette.accent.r * 1.12 + 0.04).min(1.0),
                (palette.accent.g * 1.12 + 0.04).min(1.0),
                (palette.accent.b * 1.12 + 0.04).min(1.0),
                1.0,
            )
        } else {
            palette.accent
        };
        fill_rounded_rect(rt, draw_rc, 6.5 * s, accent_fill);
        if palette.is_high_contrast {
            draw_rounded_rect(rt, draw_rc.inset(0.5, 0.5), 6.0 * s, 1.5, palette.panel_outer_border);
        }
        let on_accent = palette.on_accent;
        let icon_id = if model.copied_feedback {
            VectorIconId::ActionCheck
        } else {
            VectorIconId::ActionCopy
        };
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            btn_font_px,
            TextWeight::SemiBold,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let icon_px = 14.0 * s;
            let text_w = measure_text_width_dip(&gfx.dwrite_factory, &copy_lbl, &fmt)
                .min((draw_rc.width() - icon_px - 18.0 * s).max(16.0));
            let group_w = icon_px + 5.0 * s + text_w;
            let group_l = draw_rc.left + ((draw_rc.width() - group_w) * 0.5).max(6.0 * s);
            let icon_rc_in = rtl_rect(
                draw_rc,
                RectF::from_xywh(
                    group_l,
                    draw_rc.top + (draw_rc.height() - icon_px) * 0.5,
                    icon_px,
                    icon_px,
                ),
                is_rtl,
            );
            let text_rc_in = rtl_rect(
                draw_rc,
                RectF::from_xywh(
                    group_l + icon_px + 5.0 * s,
                    draw_rc.top,
                    (draw_rc.right - (group_l + icon_px + 5.0 * s) - 4.0 * s).max(16.0),
                    draw_rc.height(),
                ),
                is_rtl,
            );
            render_vector_icon_d2d(gfx, rt, icon_id, icon_rc_in, on_accent, None);
            draw_dwrite_text(rt, &copy_lbl, &fmt, text_rc_in, on_accent);
        }
        hits.push(QuickTranslateHitBox {
            target: QuickTranslateHitTarget::CopyTranslation,
            rect: copy_rc,
        });
        right_cursor_ltr = copy_left_ltr - 8.0 * s;
    }

    // Ready 与 Error 态底栏均提供「重试」（Ready + 简繁/可原位替换态切换为「替换原文」）
    if matches!(
        model.state,
        QuickTranslatePopupState::Ready | QuickTranslatePopupState::Error
    ) {
        let (btn_target, btn_icon, btn_lbl, min_w) = if show_replace {
            (
                QuickTranslateHitTarget::ReplaceText,
                VectorIconId::TextReplaceEdit,
                i18n.tr("替换原文", "Replace Text"),
                86.0 * s,
            )
        } else {
            (
                QuickTranslateHitTarget::Retry,
                VectorIconId::ActionRefresh,
                i18n.tr("重试", "Retry"),
                68.0 * s,
            )
        };
        let sec_w = if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            badge_font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            let tw = measure_text_width_dip(&gfx.dwrite_factory, &btn_lbl, &fmt);
            (tw + 32.0 * s).clamp(min_w, 128.0 * s)
        } else {
            min_w
        };
        let sec_left_ltr = right_cursor_ltr - sec_w;
        let sec_rc = rtl_rect(
            bounds,
            RectF::from_xywh(sec_left_ltr, btn_y, sec_w, btn_h),
            is_rtl,
        );
        let sec_pressed = extras.pressed_target == Some(btn_target);
        draw_icon_pill_button_d2d(
            gfx,
            rt,
            &IconPillButtonParams {
                rect: if sec_pressed { sec_rc.inset(0.6 * s, 0.6 * s) } else { sec_rc },
                radius: 6.5 * s,
                icon: Some(btn_icon),
                label: Some(&btn_lbl),
                hovered: model.hovered == Some(btn_target) || sec_pressed,
                active: sec_pressed || (model.state == QuickTranslatePopupState::Error),
                accent_override: (model.state == QuickTranslatePopupState::Error)
                    .then_some(palette.accent),
                font_size_dip: badge_font_px,
                icon_size_dip: 13.5 * s,
                ..Default::default()
            },
            palette,
            i18n,
        );
        hits.push(QuickTranslateHitBox {
            target: btn_target,
            rect: sec_rc,
        });
        right_cursor_ltr = sec_left_ltr - 8.0 * s;
    }

    // 底栏中段动态悬停提示 / 默认 `Ctrl+C · Esc`
    let hint_avail = right_cursor_ltr - fx;
    if hint_avail >= 36.0 * s
        && let Ok(hfmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            small_font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            i18n,
        )
    {
        let hint_txt = match model.hovered {
            Some(QuickTranslateHitTarget::SpeakTts) => {
                if model.tts_speaking {
                    i18n.tr("停止朗读", "Stop speaking")
                } else {
                    i18n.tr("朗读发音", "Read aloud")
                }
            }
            Some(QuickTranslateHitTarget::ToggleVocab) => {
                if model.in_vocab {
                    i18n.tr("移出生词本", "Remove from vocabulary")
                } else {
                    i18n.tr("收藏到生词本", "Save to vocabulary")
                }
            }
            Some(QuickTranslateHitTarget::OpenFullWindow) => {
                i18n.tr("展开至多引擎对照窗", "Open multi-engine window")
            }
            Some(QuickTranslateHitTarget::Pin) => {
                if model.pinned {
                    i18n.tr("取消固定", "Unpin")
                } else {
                    i18n.tr("固定浮窗", "Pin popup")
                }
            }
            Some(QuickTranslateHitTarget::SwapLang) => i18n.tr("互换语种", "Swap languages"),
            _ => "Ctrl+C · Esc".to_string(),
        };
        let hint_rc = rtl_rect(
            bounds,
            RectF::new(fx, footer_top, right_cursor_ltr, bounds.bottom),
            is_rtl,
        );
        let hint_col = resolve_wcag_accessible_fg(palette.muted_text, palette.panel_bg, palette);
        draw_dwrite_text(rt, &hint_txt, &hfmt, hint_rc, hint_col);
    }

    // 4. 顶层微晶玻璃悬浮 Tooltip（覆盖服务商多行明细与全部顶栏/底栏操作按钮，含键帽分离、阴影与 PushAxisAlignedClip 防溢出）
    if extras.pressed_target.is_none()
        && let Some(hovered_target) = model.hovered
    {
        let tip_bounds = RectF::new(
            bounds.left + pad * 0.5,
            bounds.top + 4.0 * s,
            bounds.right - pad * 0.5,
            bounds.bottom - 4.0 * s,
        );
        if hovered_target == QuickTranslateHitTarget::EngineSelector {
            if let Some(anchor_rc) = eng_anchor_rc {
                let detail = extras.provider_detail.trim();
                let (tip_txt, is_multiline, font_dip) = if !detail.is_empty() {
                    (
                        format!("{}: {}", i18n.tr("当前引擎", "Provider"), detail),
                        true,
                        12.5,
                    )
                } else {
                    (
                        i18n.tr("切换翻译引擎", "Switch translation provider"),
                        false,
                        11.8,
                    )
                };
                let _ = draw_floating_tooltip_bubble_d2d(
                    gfx,
                    rt,
                    &FloatingTooltipSpec {
                        label: &tip_txt,
                        shortcut: None,
                        anchor: RectF::new(anchor_rc.left, anchor_rc.top, anchor_rc.right, div_y),
                        bounds: tip_bounds,
                        scale: s,
                        font_base_dip: font_dip,
                        prefer_above: false,
                        multiline: is_multiline,
                        max_width_dip: ((bounds.width() - pad * 2.0) / s).max(140.0),
                        gap_dip: 4.0,
                    },
                    palette,
                    i18n,
                );
            }
        } else if hovered_target != QuickTranslateHitTarget::SourceExpandToggle
            && let Some(hb) = hits.iter().find(|h| h.target == hovered_target)
        {
            let tip_info: Option<(String, Option<&str>, bool)> = match hovered_target {
                QuickTranslateHitTarget::SourceLang => {
                    Some((i18n.tr("切换源语种", "Source language"), None, false))
                }
                QuickTranslateHitTarget::SwapLang => {
                    Some((i18n.tr("互换语种", "Swap languages"), None, false))
                }
                QuickTranslateHitTarget::TargetLang => {
                    Some((i18n.tr("切换目标语种", "Target language"), None, false))
                }
                QuickTranslateHitTarget::Pin => Some((
                    if model.pinned {
                        i18n.tr("取消固定", "Unpin")
                    } else {
                        i18n.tr("固定浮窗", "Pin popup")
                    },
                    None,
                    false,
                )),
                QuickTranslateHitTarget::Close => {
                    Some((i18n.tr("关闭", "Close"), Some("Esc"), false))
                }
                QuickTranslateHitTarget::SpeakTts => Some((
                    if model.tts_speaking {
                        i18n.tr("停止朗读", "Stop speaking")
                    } else {
                        i18n.tr("朗读发音", "Read aloud")
                    },
                    None,
                    true,
                )),
                QuickTranslateHitTarget::ToggleVocab => Some((
                    if model.in_vocab {
                        i18n.tr("移出生词本", "Remove from vocabulary")
                    } else {
                        i18n.tr("收藏到生词本", "Save to vocabulary")
                    },
                    None,
                    true,
                )),
                QuickTranslateHitTarget::OpenFullWindow => Some((
                    i18n.tr("展开至多引擎对照窗", "Open multi-engine window"),
                    None,
                    true,
                )),
                QuickTranslateHitTarget::Retry => {
                    Some((i18n.tr("重新翻译", "Retry translation"), None, true))
                }
                QuickTranslateHitTarget::ReplaceText => {
                    Some((i18n.tr("替换选中原文", "Replace selected text"), None, true))
                }
                QuickTranslateHitTarget::CopyTranslation => {
                    Some((i18n.tr("复制译文", "Copy translation"), Some("Ctrl+C"), true))
                }
                QuickTranslateHitTarget::SourceExpandToggle
                | QuickTranslateHitTarget::EngineSelector
                | QuickTranslateHitTarget::ZhConvert => None,
            };
            if let Some((lbl, shortcut, prefer_above)) = tip_info {
                let anchor = if prefer_above {
                    RectF::new(hb.rect.left, footer_top, hb.rect.right, hb.rect.bottom)
                } else {
                    RectF::new(hb.rect.left, hb.rect.top, hb.rect.right, div_y)
                };
                let _ = draw_floating_tooltip_bubble_d2d(
                    gfx,
                    rt,
                    &FloatingTooltipSpec::single_line(
                        &lbl,
                        shortcut,
                        anchor,
                        tip_bounds,
                        s,
                        prefer_above,
                    ),
                    palette,
                    i18n,
                );
            }
        }
    }

    (hits, max_scroll_dip)
}
