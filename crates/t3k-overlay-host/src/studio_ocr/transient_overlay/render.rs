//! 原地无痕结果浮层几何布局与 Direct2D 渲染器 (`transient_overlay/render.rs`)。

use t3k_graphics::{ColorF, ImageBuf, RectF, RectI, ThemePalette};
use t3k_ocr::policy::geometry::TransientClosePolicy;
use t3k_ocr::types::{OcrQrResult, OcrResult, PixelRect};
use t3k_ocr::ui::transient_overlay::TransientOverlayMode;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_F, D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ARC_SEGMENT, D2D1_ARC_SIZE_LARGE, D2D1_ELLIPSE, D2D1_SWEEP_DIRECTION_CLOCKWISE,
    ID2D1RenderTarget,
};
use windows_numerics::Vector2;

use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_image_buf_d2d, draw_themed_text_with_options_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{
    SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect,
};
use crate::studio_ocr::glass_tooltip::{
    draw_glass_tooltip_bubble, measure_glass_tooltip, measure_themed_text_width_px,
};
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

pub(super) const BASE_SHADOW_PAD_DIP: f32 = 10.0;
pub(super) const BASE_BAR_HEIGHT_DIP: f32 = 34.0;
pub(super) const BASE_BAR_GAP_DIP: f32 = 8.0;

#[inline]
pub(super) fn is_zh_ui(i18n: &OverlayI18n) -> bool {
    i18n.dwrite_locale().starts_with("zh")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TransientActionId {
    ToggleOrigTrans,
    PeekOriginal,
    TargetLang,
    Copy,
    CopyTranslatedImg,
    SaveTranslatedImg,
    TranslateNow,
    OpenWorkbench,
    PinToDesktop,
    Close,
}

#[derive(Debug, Clone)]
pub(crate) struct TransientBarButton {
    pub id: TransientActionId,
    pub rect: RectF,
    pub label: String,
    pub tooltip: String,
    pub active: bool,
}

/// 纯几何布局计算：根据原图尺寸、缩放倍数、显示器工作区与模式计算窗口矩形及 `bar_on_top` 翻转标志。
#[allow(clippy::too_many_arguments)]
pub(crate) fn compute_transient_window_layout(
    src_w: u32,
    src_h: u32,
    capture_rect: PixelRect,
    work: RectI,
    dpi_scale: f32,
    zoom: f32,
    mode: TransientOverlayMode,
    has_translation: bool,
) -> (RectI, bool) {
    let s = dpi_scale.clamp(1.0, 4.0);
    let pad = BASE_SHADOW_PAD_DIP * s;
    let bar_h = BASE_BAR_HEIGHT_DIP * s;
    let bar_gap = BASE_BAR_GAP_DIP * s;
    let min_bar_w = if has_translation {
        550.0
    } else if mode == TransientOverlayMode::Translate {
        380.0
    } else {
        310.0
    } * s;

    let max_img_w = (work.width() - (pad * 2.0 + 24.0) as i32).max(120);
    let max_img_h = (work.height() - (pad * 2.0 + bar_h + bar_gap + 24.0) as i32).max(80);
    let sw = src_w.max(1) as f32;
    let sh = src_h.max(1) as f32;
    let fit = (1.0f32).min((max_img_w as f32 / sw).min(max_img_h as f32 / sh));
    let draw_w = (sw * fit * zoom).clamp(48.0 * s, max_img_w as f32);
    let draw_h = (sh * fit * zoom).clamp(32.0 * s, max_img_h as f32);

    let win_w = (draw_w.max(min_bar_w) + pad * 2.0).ceil() as i32;
    let win_h = (draw_h + bar_h + bar_gap + pad * 2.0).ceil() as i32;

    let (img_scr_x, img_scr_y) = if capture_rect.width > 0 && capture_rect.height > 0 {
        (capture_rect.x, capture_rect.y)
    } else {
        (
            work.left + (work.width() - draw_w as i32) / 2,
            work.top + (work.height() - draw_h as i32) / 2,
        )
    };

    let bottom_overflow = (img_scr_y + (draw_h + bar_gap + bar_h + pad) as i32) - work.bottom;
    let top_room = img_scr_y - work.top;
    let bar_on_top = bottom_overflow > 0 && top_room >= (bar_h + bar_gap + pad) as i32;

    let img_offset_x = (win_w as f32 - draw_w) * 0.5;
    let raw_x = img_scr_x - img_offset_x.round() as i32;
    let raw_y = if bar_on_top {
        img_scr_y - (pad + bar_h + bar_gap).round() as i32
    } else {
        img_scr_y - pad.round() as i32
    };
    let win_x = raw_x.clamp(work.left, (work.right - win_w).max(work.left));
    let win_y = raw_y.clamp(work.top, (work.bottom - win_h).max(work.top));
    (RectI::from_xywh(win_x, win_y, win_w, win_h), bar_on_top)
}

/// 根据当前模式、翻译态、选区与快捷键计算完整微晶工具条按钮集合与图像/条矩形。
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_transient_scene_layout(
    width: f32,
    height: f32,
    src_w: u32,
    src_h: u32,
    dpi_scale: f32,
    bar_on_top: bool,
    mode: TransientOverlayMode,
    has_translation: bool,
    showing_translation: bool,
    peeking_original: bool,
    has_selection: bool,
    pin_shortcut_label: &str,
    i18n: &OverlayI18n,
) -> (RectF, RectF, Vec<TransientBarButton>) {
    let s = dpi_scale.clamp(1.0, 4.0);
    let pad = BASE_SHADOW_PAD_DIP * s;
    let bar_h = BASE_BAR_HEIGHT_DIP * s;
    let bar_gap = BASE_BAR_GAP_DIP * s;

    let avail_h = (height - pad * 2.0 - bar_h - bar_gap).max(16.0);
    let avail_w = (width - pad * 2.0).max(16.0);
    let sw = src_w.max(1) as f32;
    let sh = src_h.max(1) as f32;
    let ratio = (avail_w / sw).min(avail_h / sh);
    let img_w = sw * ratio;
    let img_h = sh * ratio;
    let img_x = (width - img_w) * 0.5;
    let img_y = if bar_on_top { pad + bar_h + bar_gap } else { pad };
    let image_rect = RectF::new(img_x, img_y, img_x + img_w, img_y + img_h);

    struct Spec {
        id: TransientActionId,
        label: String,
        tooltip: String,
        base_w: f32,
        active: bool,
    }
    let is_zh = is_zh_ui(i18n);
    let mut specs = Vec::<Spec>::new();

    if mode == TransientOverlayMode::Translate || has_translation {
        let toggle_lbl = if showing_translation && !peeking_original {
            i18n.tr("译文·Tab", "Trans·Tab")
        } else {
            i18n.tr("原文·Tab", "Orig·Tab")
        };
        specs.push(Spec {
            id: TransientActionId::ToggleOrigTrans,
            label: toggle_lbl,
            tooltip: i18n.tr("原图 / 译图 0ms 切换 (Tab)", "Toggle Original / Translated (Tab)"),
            base_w: if is_zh { 66.0 } else { 70.0 },
            active: showing_translation && !peeking_original,
        });
        if has_translation && showing_translation {
            specs.push(Spec {
                id: TransientActionId::PeekOriginal,
                label: i18n.tr("按住看原图", "Hold Orig"),
                tooltip: i18n.tr("按住按钮或 Space 透视原图", "Hold button or Space to peek original"),
                base_w: if is_zh { 74.0 } else { 68.0 },
                active: peeking_original,
            });
        }
        specs.push(Spec {
            id: TransientActionId::TargetLang,
            label: i18n.tr("语种", "Lang"),
            tooltip: i18n.tr("切换目标翻译语种", "Select target translation language"),
            base_w: if is_zh { 44.0 } else { 46.0 },
            active: false,
        });
        specs.push(Spec {
            id: TransientActionId::Copy,
            label: i18n.tr("复制译文", "Copy"),
            tooltip: TransientClosePolicy::format_button_tooltip_with_shortcut(
                &i18n.tr("复制译文", "Copy Translation"),
                "Ctrl+C",
            ),
            base_w: if is_zh { 62.0 } else { 50.0 },
            active: false,
        });
        if has_translation {
            specs.push(Spec {
                id: TransientActionId::CopyTranslatedImg,
                label: i18n.tr("复制译图", "Copy Image"),
                tooltip: i18n.tr("复制翻译后图片到剪贴板", "Copy translated image to clipboard"),
                base_w: if is_zh { 62.0 } else { 74.0 },
                active: false,
            });
            specs.push(Spec {
                id: TransientActionId::SaveTranslatedImg,
                label: i18n.tr("保存译图", "Save Image"),
                tooltip: i18n.tr("将翻译后图片保存为 PNG", "Save translated image as PNG"),
                base_w: if is_zh { 62.0 } else { 72.0 },
                active: false,
            });
        }
    } else {
        specs.push(Spec {
            id: TransientActionId::Copy,
            label: if has_selection {
                i18n.tr("复制选区", "Copy Sel")
            } else {
                i18n.tr("复制", "Copy")
            },
            tooltip: TransientClosePolicy::format_button_tooltip_with_shortcut(
                &i18n.tr("复制识别文字", "Copy Recognized Text"),
                "Ctrl+C",
            ),
            base_w: if is_zh { 60.0 } else { 58.0 },
            active: false,
        });
        specs.push(Spec {
            id: TransientActionId::TranslateNow,
            label: i18n.tr("翻译", "Trans"),
            tooltip: i18n.tr("原地翻译当前文字 (Tab)", "Translate text in-place (Tab)"),
            base_w: if is_zh { 48.0 } else { 54.0 },
            active: false,
        });
    }

    specs.push(Spec {
        id: TransientActionId::OpenWorkbench,
        label: i18n.tr("工作台", "Workbench"),
        tooltip: i18n.tr(
            "打开多引擎对照工作台 (W)",
            "Open multi-engine comparison workbench (W)",
        ),
        base_w: if is_zh { 56.0 } else { 76.0 },
        active: false,
    });

    let pin_base = i18n.tr("转为贴图", "Pin");
    let pin_label = TransientClosePolicy::format_pin_button_label(&pin_base, pin_shortcut_label);
    let pin_tip =
        TransientClosePolicy::format_button_tooltip_with_shortcut(&pin_base, pin_shortcut_label);
    let extra_w = if pin_label.chars().count() > pin_base.chars().count() {
        (pin_label.chars().count() - pin_base.chars().count()) as f32 * 6.5 + 4.0
    } else {
        0.0
    };
    specs.push(Spec {
        id: TransientActionId::PinToDesktop,
        label: pin_label,
        tooltip: pin_tip,
        base_w: (if is_zh { 64.0 } else { 44.0 }) + extra_w,
        active: false,
    });

    specs.push(Spec {
        id: TransientActionId::Close,
        label: String::new(),
        tooltip: TransientClosePolicy::format_button_tooltip_with_shortcut(
            &i18n.tr("关闭", "Close"),
            "Esc",
        ),
        base_w: 28.0,
        active: false,
    });

    let btn_gap = 5.0 * s;
    let bar_pad_x = 6.0 * s;
    let raw_btns_w: f32 = specs.iter().map(|sp| sp.base_w * s).sum();
    let gaps_w = if specs.len() > 1 {
        (specs.len() - 1) as f32 * btn_gap
    } else {
        0.0
    };
    let max_bar_w = (width - pad).max(120.0 * s);
    let fit_ratio = if bar_pad_x * 2.0 + gaps_w + raw_btns_w > max_bar_w && raw_btns_w > 1.0 {
        ((max_bar_w - bar_pad_x * 2.0 - gaps_w) / raw_btns_w).max(0.62)
    } else {
        1.0
    };
    let total_bar_w = bar_pad_x * 2.0 + gaps_w + raw_btns_w * fit_ratio;
    let bar_x = ((width - total_bar_w) * 0.5)
        .clamp(pad * 0.5, (width - total_bar_w - pad * 0.5).max(pad * 0.5));
    let bar_y = if bar_on_top {
        pad
    } else {
        image_rect.bottom + bar_gap
    };
    let bar_rect = RectF::new(bar_x, bar_y, bar_x + total_bar_w, bar_y + bar_h);

    let mut cx = bar_x + bar_pad_x;
    let btn_top = bar_y + 4.0 * s;
    let btn_bot = bar_y + bar_h - 4.0 * s;
    let mut buttons = Vec::with_capacity(specs.len());
    for sp in specs {
        let bw = sp.base_w * s * fit_ratio;
        buttons.push(TransientBarButton {
            id: sp.id,
            rect: RectF::new(cx, btn_top, cx + bw, btn_bot),
            label: sp.label,
            tooltip: sp.tooltip,
            active: sp.active,
        });
        cx += bw + btn_gap;
    }

    (image_rect, bar_rect, buttons)
}

/// 供离线快照渲染与实机窗口共享的 1:1 场景绘制参数。
pub(crate) struct TransientRenderScene<'a> {
    pub width: f32,
    pub dpi_scale: f32,
    pub bar_on_top: bool,
    pub image_rect: RectF,
    pub bar_rect: RectF,
    pub bar_buttons: &'a [TransientBarButton],
    pub active_image: Option<&'a ImageBuf>,
    pub src_w: u32,
    pub src_h: u32,
    pub ocr_lines: &'a [OcrResult],
    pub qr_codes: &'a [OcrQrResult],
    pub showing_translation: bool,
    pub peeking_original: bool,
    pub busy: bool,
    pub spin_angle: f32,
    pub stage_text: &'a str,
    pub notice_text: &'a str,
    pub hover_bar_index: Option<usize>,
    pub hover_line: Option<usize>,
    pub hover_qr: Option<usize>,
    pub selected_lines: &'a [usize],
    pub is_marquee_selecting: bool,
    pub marquee_start: (f32, f32),
    pub marquee_cur: (f32, f32),
}

/// 1:1 D2D 渲染无痕结果浮层（原图/译图 + OCR 划字热区/蓝框选区 + 透视角标 + 微晶操作条 + Tooltip）。
pub(crate) fn draw_transient_overlay_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    palette: &ThemePalette,
    scene: &TransientRenderScene<'_>,
    i18n: &OverlayI18n,
) {
    let s = scene.dpi_scale.clamp(1.0, 4.0);
    let pad = BASE_SHADOW_PAD_DIP * s;
    let img_r = 6.0 * s;
    let text_opts = TextDrawOptions {
        respect_text_scale: false,
        ellipsis: true,
        wrap: false,
        ..Default::default()
    };

    let bg_col = if palette.is_high_contrast {
        palette.panel_bg
    } else if palette.is_dark {
        ColorF::rgba(15.0 / 255.0, 18.0 / 255.0, 25.0 / 255.0, 0.96)
    } else {
        ColorF::rgba(250.0 / 255.0, 251.0 / 255.0, 253.0 / 255.0, 0.97)
    };
    let border_col = if palette.is_high_contrast {
        palette.panel_outer_border
    } else {
        palette.accent.with_alpha(if palette.is_dark { 0.54 } else { 0.36 })
    };
    let shadow_col = ColorF::rgba(0.0, 0.0, 0.0, if palette.is_dark { 0.24 } else { 0.13 });
    let btn_idle = if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.08)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.06)
    };
    let btn_hover = if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.16)
    } else {
        ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.13)
    };
    let accent_sub = palette.accent.with_alpha(if palette.is_dark { 0.24 } else { 0.16 });
    let sel_col = palette.accent.with_alpha(if palette.is_dark { 0.36 } else { 0.25 });

    unsafe {
        if !palette.is_high_contrast
            && let Ok(sh_br) = rt.CreateSolidColorBrush(&color_to_d2d(shadow_col), None)
        {
            let sh = rect_f(
                scene.image_rect.left - 2.0 * s,
                scene.image_rect.top,
                scene.image_rect.right + 2.0 * s,
                scene.image_rect.bottom + 4.0 * s,
            );
            rt.FillRoundedRectangle(&rounded_rect(sh, img_r + 2.0 * s), &sh_br);
        }
        if let Some(img) = scene.active_image {
            draw_image_buf_d2d(rt, img, scene.image_rect, 1.0);
        } else if let Ok(bg_br) = rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) {
            rt.FillRectangle(
                &rect_f(
                    scene.image_rect.left,
                    scene.image_rect.top,
                    scene.image_rect.right,
                    scene.image_rect.bottom,
                ),
                &bg_br,
            );
        }

        if !scene.showing_translation && !scene.peeking_original && !scene.busy {
            let sx = scene.image_rect.width() / scene.src_w.max(1) as f32;
            let sy = scene.image_rect.height() / scene.src_h.max(1) as f32;
            let br_accent = rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None).ok();
            let br_sub = rt.CreateSolidColorBrush(&color_to_d2d(accent_sub), None).ok();
            let br_sel = rt.CreateSolidColorBrush(&color_to_d2d(sel_col), None).ok();

            for (i, line) in scene.ocr_lines.iter().enumerate() {
                if line.box_rect.width <= 0 || line.box_rect.height <= 0 {
                    continue;
                }
                let selected = scene.selected_lines.contains(&i);
                let hovered = scene.hover_line == Some(i);
                if !selected && !hovered {
                    continue;
                }
                let rc = rect_f(
                    scene.image_rect.left + line.box_rect.x as f32 * sx - 1.5 * s,
                    scene.image_rect.top + line.box_rect.y as f32 * sy - 1.0 * s,
                    scene.image_rect.left
                        + (line.box_rect.x + line.box_rect.width) as f32 * sx
                        + 1.5 * s,
                    scene.image_rect.top
                        + (line.box_rect.y + line.box_rect.height) as f32 * sy
                        + 1.0 * s,
                );
                let rr = rounded_rect(rc, 3.0 * s);
                if selected {
                    if let Some(ref b) = br_sel {
                        rt.FillRoundedRectangle(&rr, b);
                    }
                } else if let Some(ref b) = br_sub {
                    rt.FillRoundedRectangle(&rr, b);
                }
                if let Some(ref b) = br_accent {
                    rt.DrawRoundedRectangle(&rr, b, 1.2 * s, None);
                }
            }

            for (i, qr) in scene.qr_codes.iter().enumerate() {
                if qr.bounding_box.width <= 0 || qr.bounding_box.height <= 0 {
                    continue;
                }
                let hovered = scene.hover_qr == Some(i);
                let rc = rect_f(
                    scene.image_rect.left + qr.bounding_box.x as f32 * sx,
                    scene.image_rect.top + qr.bounding_box.y as f32 * sy,
                    scene.image_rect.left
                        + (qr.bounding_box.x + qr.bounding_box.width) as f32 * sx,
                    scene.image_rect.top
                        + (qr.bounding_box.y + qr.bounding_box.height) as f32 * sy,
                );
                let rr = rounded_rect(rc, 4.0 * s);
                if hovered && let Some(ref b) = br_sub {
                    rt.FillRoundedRectangle(&rr, b);
                }
                if let Some(ref b) = br_accent {
                    rt.DrawRoundedRectangle(&rr, b, if hovered { 2.0 * s } else { 1.3 * s }, None);
                }
            }

            if scene.is_marquee_selecting {
                let marq = rect_f(
                    scene.marquee_start.0.min(scene.marquee_cur.0),
                    scene.marquee_start.1.min(scene.marquee_cur.1),
                    scene.marquee_start.0.max(scene.marquee_cur.0),
                    scene.marquee_start.1.max(scene.marquee_cur.1),
                );
                let rr = rounded_rect(marq, 3.0 * s);
                if let Some(ref b) = br_sub {
                    rt.FillRoundedRectangle(&rr, b);
                }
                if let Some(ref b) = br_accent {
                    rt.DrawRoundedRectangle(&rr, b, 1.2 * s, None);
                }
            }
        }

        if let Ok(bd_br) = rt.CreateSolidColorBrush(&color_to_d2d(border_col), None) {
            rt.DrawRectangle(
                &rect_f(
                    scene.image_rect.left,
                    scene.image_rect.top,
                    scene.image_rect.right,
                    scene.image_rect.bottom,
                ),
                &bd_br,
                1.25 * s,
                None,
            );
        }

        if scene.peeking_original {
            let peek_lbl = i18n.tr("透视原图 · 松开回译图", "Original (Release to return)");
            let badge_h = 24.0 * s;
            let measured_w = measure_themed_text_width_px(
                gfx,
                &peek_lbl,
                11.8 * s,
                TextWeight::Medium,
                None,
                true,
                false,
            );
            let badge_w = (measured_w + 22.0 * s)
                .min((scene.image_rect.width() - 16.0 * s).max(60.0 * s));
            let brc = RectF::new(
                scene.image_rect.left + 8.0 * s,
                scene.image_rect.top + 8.0 * s,
                scene.image_rect.left + 8.0 * s + badge_w,
                scene.image_rect.top + 8.0 * s + badge_h,
            );
            let brr = rounded_rect(rect_f(brc.left, brc.top, brc.right, brc.bottom), badge_h * 0.5);
            if let Ok(bg_br) = rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) {
                rt.FillRoundedRectangle(&brr, &bg_br);
            }
            if let Ok(ac_br) = rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None) {
                rt.DrawRoundedRectangle(&brr, &ac_br, 1.0 * s, None);
            }
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &peek_lbl,
                RectF::new(brc.left + 9.0 * s, brc.top, brc.right - 9.0 * s, brc.bottom),
                palette.primary_text,
                11.8 * s,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
                &text_opts,
            );
        }

        if scene.busy || !scene.notice_text.is_empty() {
            let msg = if scene.busy {
                if scene.stage_text.is_empty() {
                    i18n.tr("处理中...", "Working...")
                } else {
                    scene.stage_text.to_string()
                }
            } else {
                scene.notice_text.to_string()
            };
            let measured_w = measure_themed_text_width_px(
                gfx,
                &msg,
                11.8 * s,
                TextWeight::Medium,
                None,
                true,
                false,
            );
            let pill_w = (measured_w + (if scene.busy { 44.0 } else { 28.0 }) * s)
                .clamp(140.0 * s, (scene.image_rect.width() - 12.0 * s).max(140.0 * s));
            let pill_h = 32.0 * s;
            let pcx = (scene.image_rect.left + scene.image_rect.right) * 0.5;
            let pcy = (scene.image_rect.top + scene.image_rect.bottom) * 0.5;
            let prc = RectF::new(
                pcx - pill_w * 0.5,
                pcy - pill_h * 0.5,
                pcx + pill_w * 0.5,
                pcy + pill_h * 0.5,
            );
            let prr = rounded_rect(rect_f(prc.left, prc.top, prc.right, prc.bottom), pill_h * 0.5);
            if let Ok(bg_br) = rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) {
                rt.FillRoundedRectangle(&prr, &bg_br);
            }
            if let Ok(bd_br) = rt.CreateSolidColorBrush(&color_to_d2d(border_col), None) {
                rt.DrawRoundedRectangle(&prr, &bd_br, 1.0 * s, None);
            }
            let mut text_left = prc.left + 12.0 * s;
            if scene.busy {
                let sx0 = prc.left + 18.0 * s;
                let sr = 6.5 * s;
                if let Ok(tr_br) = rt.CreateSolidColorBrush(&color_to_d2d(btn_idle), None) {
                    rt.DrawEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { x: sx0, y: pcy },
                            radiusX: sr,
                            radiusY: sr,
                        },
                        &tr_br,
                        1.8 * s,
                        None,
                    );
                }
                if let Ok(geo) = gfx.d2d_factory.CreatePathGeometry()
                    && let Ok(sink) = geo.Open()
                {
                    let a0 = scene.spin_angle;
                    let a1 = a0 + 4.3;
                    sink.BeginFigure(
                        Vector2 {
                            x: sx0 + sr * a0.cos(),
                            y: pcy + sr * a0.sin(),
                        },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    sink.AddArc(&D2D1_ARC_SEGMENT {
                        point: Vector2 {
                            x: sx0 + sr * a1.cos(),
                            y: pcy + sr * a1.sin(),
                        },
                        size: D2D_SIZE_F {
                            width: sr,
                            height: sr,
                        },
                        rotationAngle: 0.0,
                        sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                        arcSize: D2D1_ARC_SIZE_LARGE,
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    if sink.Close().is_ok()
                        && let Ok(ac_br) = rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None)
                    {
                        rt.DrawGeometry(&geo, &ac_br, 1.8 * s, None);
                    }
                }
                text_left = sx0 + 13.0 * s;
            }
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &msg,
                RectF::new(text_left, prc.top, prc.right - 10.0 * s, prc.bottom),
                palette.primary_text,
                11.8 * s,
                TextWeight::Medium,
                TextAlign::Center,
                TextParaAlign::Center,
                &text_opts,
            );
        }

        let bar_r = scene.bar_rect.height() * 0.5;
        let bar_d2d = rect_f(
            scene.bar_rect.left,
            scene.bar_rect.top,
            scene.bar_rect.right,
            scene.bar_rect.bottom,
        );
        if !palette.is_high_contrast
            && let Ok(sh_br) = rt.CreateSolidColorBrush(&color_to_d2d(shadow_col), None)
        {
            let bsh = rect_f(
                scene.bar_rect.left - 1.5 * s,
                scene.bar_rect.top + 1.5 * s,
                scene.bar_rect.right + 1.5 * s,
                scene.bar_rect.bottom + 4.0 * s,
            );
            rt.FillRoundedRectangle(&rounded_rect(bsh, bar_r), &sh_br);
        }
        if let Ok(bg_br) = rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) {
            rt.FillRoundedRectangle(&rounded_rect(bar_d2d, bar_r), &bg_br);
        }
        if let Ok(bd_br) = rt.CreateSolidColorBrush(&color_to_d2d(border_col), None) {
            rt.DrawRoundedRectangle(&rounded_rect(bar_d2d, bar_r), &bd_br, 1.0 * s, None);
        }

        let br_idle = rt.CreateSolidColorBrush(&color_to_d2d(btn_idle), None).ok();
        let br_hov = rt.CreateSolidColorBrush(&color_to_d2d(btn_hover), None).ok();
        let br_act_bg = rt.CreateSolidColorBrush(&color_to_d2d(accent_sub), None).ok();
        let br_act_bd = rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None).ok();
        let br_text = rt.CreateSolidColorBrush(&color_to_d2d(palette.primary_text), None).ok();
        let br_muted = rt.CreateSolidColorBrush(&color_to_d2d(palette.secondary_text), None).ok();

        for (i, btn) in scene.bar_buttons.iter().enumerate() {
            let hov = scene.hover_bar_index == Some(i);
            let r = btn.rect.height() * 0.5;
            let brr = rounded_rect(
                rect_f(btn.rect.left, btn.rect.top, btn.rect.right, btn.rect.bottom),
                r,
            );
            if btn.active {
                if let Some(ref b) = br_act_bg {
                    rt.FillRoundedRectangle(&brr, b);
                }
                if let Some(ref b) = br_act_bd {
                    rt.DrawRoundedRectangle(&brr, b, 1.0 * s, None);
                }
            } else if hov {
                if let Some(ref b) = br_hov {
                    rt.FillRoundedRectangle(&brr, b);
                }
            } else if let Some(ref b) = br_idle {
                rt.FillRoundedRectangle(&brr, b);
            }

            if btn.id == TransientActionId::Close {
                let xcx = (btn.rect.left + btn.rect.right) * 0.5;
                let xcy = (btn.rect.top + btn.rect.bottom) * 0.5;
                let half = 4.2 * s;
                let x_br = if hov { br_text.as_ref() } else { br_muted.as_ref() };
                if let Some(b) = x_br {
                    rt.DrawLine(
                        Vector2 { x: xcx - half, y: xcy - half },
                        Vector2 { x: xcx + half, y: xcy + half },
                        b,
                        1.5 * s,
                        None,
                    );
                    rt.DrawLine(
                        Vector2 { x: xcx + half, y: xcy - half },
                        Vector2 { x: xcx - half, y: xcy + half },
                        b,
                        1.5 * s,
                        None,
                    );
                }
            } else {
                let fg = if btn.active {
                    if palette.is_dark {
                        palette.primary_text
                    } else {
                        palette.accent_text
                    }
                } else if hov {
                    palette.primary_text
                } else {
                    palette.secondary_text
                };
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &btn.label,
                    btn.rect,
                    fg,
                    12.0 * s,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &text_opts,
                );
            }
        }

        if let Some(hov_idx) = scene.hover_bar_index
            && let Some(hov_btn) = scene.bar_buttons.get(hov_idx)
            && !hov_btn.tooltip.is_empty()
        {
            // 1:1 对齐 main:TransientResultOverlay.cpp：
            // 真实 DirectWrite 度量 + 微晶玻璃气泡 + 快捷键键帽胶囊分离 + 零遮挡防裁切定位
            let max_tip_w = (scene.width - pad).max(80.0 * s);
            let metrics = measure_glass_tooltip(gfx, &hov_btn.tooltip, s, false);
            let tip_w = metrics.total_w.min(max_tip_w);
            let tip_h = metrics.total_h;
            let btn_cx = (hov_btn.rect.left + hov_btn.rect.right) * 0.5;
            let tip_left = (btn_cx - tip_w * 0.5)
                .clamp(pad * 0.5, (scene.width - tip_w - pad * 0.5).max(pad * 0.5));
            let gap = 5.0 * s;
            let scene_h = scene.image_rect.bottom.max(scene.bar_rect.bottom) + pad;
            let mut tip_top = if scene.bar_on_top {
                scene.bar_rect.bottom + gap
            } else {
                scene.bar_rect.top - tip_h - gap
            };
            if tip_top < 2.0 * s {
                tip_top = (scene.bar_rect.bottom + gap)
                    .min((scene_h - tip_h - 2.0 * s).max(2.0 * s));
            } else if tip_top + tip_h > scene_h - 2.0 * s {
                tip_top = (scene.bar_rect.top - tip_h - gap).max(2.0 * s);
            }
            let tip_rc = RectF::new(tip_left, tip_top, tip_left + tip_w, tip_top + tip_h);
            let hub = OverlayThemeHub::global();
            let snap = hub.snapshot();
            draw_glass_tooltip_bubble(
                gfx,
                rt,
                tip_rc,
                &hov_btn.tooltip,
                s,
                palette,
                hub.current_floating_style(),
                to_graphics_material(snap.surface_material),
                snap.capabilities.transparency_enabled,
                None,
                false,
            );
        }
    }
}
