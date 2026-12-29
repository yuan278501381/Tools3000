// ─────────────────────────────────────────────────────────────────────────────
// caption_pill.rs — 全天候暗曜石微晶药丸胶囊 HUD 渲染与文本智能适配引擎
//   1. 统一暗曜石底衬 + 双层柔和外投影 + 1 DIP 内缩微晶亮白描边绘制原语
//   2. 底部文件名/分辨率/页码分层着色（DirectWrite IDWriteTextLayout + SetDrawingEffect）
//   3. 超长文件名二分智能收缩（保留扩展名与分辨率/页码）+ 原生省略号兜底
//   4. 统一缩放倍率胶囊、顶部 Toast 胶囊与浮层顶部抓手视觉体系
// ─────────────────────────────────────────────────────────────────────────────

use crate::constants::{
    COLOR_HUD_DRAG_HANDLE_BACKING, COLOR_HUD_DRAG_HANDLE_CORE, COLOR_HUD_PILL_BG,
    COLOR_HUD_PILL_BG_HOVER, COLOR_HUD_PILL_BORDER, COLOR_HUD_PILL_BORDER_HOVER,
    COLOR_HUD_PILL_SHADOW_INNER, COLOR_HUD_PILL_SHADOW_OUTER, COLOR_HUD_PILL_TEXT_META,
    COLOR_HUD_PILL_TEXT_PRIMARY, COLOR_HUD_PILL_TEXT_SEP, HUD_PILL_HEIGHT_DIP, HUD_PILL_MIN_W_DIP,
    HUD_PILL_PAD_X_DIP, TOAST_PILL_HEIGHT_DIP, TOAST_PILL_MAX_W_DIP, TOAST_PILL_MIN_W_DIP,
    TOAST_PILL_PAD_X_DIP, TOAST_PILL_TOP_DIP, ZOOM_BADGE_HEIGHT_DIP, ZOOM_BADGE_MAX_W_DIP,
    ZOOM_BADGE_MIN_W_DIP, ZOOM_BADGE_PAD_X_DIP,
};
use crate::theme::ViewerVisualTheme;
use crate::types::{RectF, SharedImage};
use crate::ui_layout::{compute_hud_pill_rect, truncate_filename_preserving_ext, HitTarget};
use crate::viewport::ViewportCamera;
use std::path::PathBuf;
use windows::Foundation::Numerics::Vector2 as D2D_POINT_2F;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    ID2D1DeviceContext, ID2D1SolidColorBrush, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE,
    D2D1_ROUNDED_RECT,
};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextFormat, DWRITE_TEXT_RANGE,
};

const CAPTION_META_SEP: &str = "  ·  ";

#[inline]
fn color_f(c: [f32; 4]) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c[0],
        g: c[1],
        b: c[2],
        a: c[3],
    }
}

#[inline]
fn color_alpha(c: [f32; 4], alpha_mul: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: c[0],
        g: c[1],
        b: c[2],
        a: (c[3] * alpha_mul).clamp(0.0, 1.0),
    }
}

#[inline]
fn to_d2d_rect(r: RectF) -> D2D_RECT_F {
    D2D_RECT_F {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

#[inline]
fn p2(x: f32, y: f32) -> D2D_POINT_2F {
    D2D_POINT_2F { x, y }
}

/// 精确测量单行文本自然逻辑宽度（DIP），最大测量窗 16384 DIP 避免长文件名被预裁切
pub(crate) fn measure_text_width(
    dwrite: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    text: &str,
) -> f32 {
    unsafe {
        let wide: Vec<u16> = text.encode_utf16().collect();
        if wide.is_empty() {
            return 0.0;
        }
        if let Ok(layout) = dwrite.CreateTextLayout(&wide, fmt, 16_384.0, 48.0) {
            let mut metrics = Default::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                return metrics.widthIncludingTrailingWhitespace;
            }
        }
        text.chars().count() as f32 * 8.0
    }
}

pub(crate) type CaptionRuns = (String, Vec<(u32, u32)>, Vec<(u32, u32)>);

/// 组装底部文件名与次级元信息完整文本，并精确计算各段 UTF-16 code unit 区间供 DirectWrite 分层着色
pub(crate) fn build_caption_runs(
    primary: &str,
    meta_segments: &[String],
) -> CaptionRuns {
    let mut full = String::with_capacity(primary.len() + meta_segments.len() * 16);
    full.push_str(primary);
    let mut utf16_pos = primary.encode_utf16().count() as u32;
    let sep_utf16_len = CAPTION_META_SEP.encode_utf16().count() as u32;
    let mut sep_ranges = Vec::with_capacity(meta_segments.len());
    let mut meta_ranges = Vec::with_capacity(meta_segments.len());
    for seg in meta_segments {
        if seg.is_empty() {
            continue;
        }
        sep_ranges.push((utf16_pos, sep_utf16_len));
        full.push_str(CAPTION_META_SEP);
        utf16_pos += sep_utf16_len;

        let seg_len = seg.encode_utf16().count() as u32;
        meta_ranges.push((utf16_pos, seg_len));
        full.push_str(seg);
        utf16_pos += seg_len;
    }
    (full, sep_ranges, meta_ranges)
}

/// 双层柔和同心环境外投影（外扩羽化 + 贴边接触阴影，零每帧 GPU 离屏分配）
pub(crate) unsafe fn draw_rounded_card_shadow(
    d2d_ctx: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rc: RectF,
    radius: f32,
    alpha: f32,
) { unsafe {
    brush.SetColor(&color_alpha(COLOR_HUD_PILL_SHADOW_OUTER, alpha));
    d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rc.left - 1.5,
                top: rc.top + 0.5,
                right: rc.right + 1.5,
                bottom: rc.bottom + 2.5,
            },
            radiusX: radius + 1.5,
            radiusY: radius + 1.5,
        },
        brush,
    );
    brush.SetColor(&color_alpha(COLOR_HUD_PILL_SHADOW_INNER, alpha));
    d2d_ctx.FillRoundedRectangle(
        &D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rc.left - 0.5,
                top: rc.top + 0.5,
                right: rc.right + 0.5,
                bottom: rc.bottom + 1.5,
            },
            radiusX: radius + 0.5,
            radiusY: radius + 0.5,
        },
        brush,
    );
}}

/// 全天候暗曜石微晶药丸胶囊底衬（Apple Photos / QuickLook / Lightroom 视觉基准）
/// - 双层柔和环境外投影（浅色/纯白大理石上利落立体，纯黑影院背景上无缝隐形）
/// - 高通透深炭曜石半透明填充 + 1 DIP 内缩极克制微晶亮白描边（杜绝发虚外溢）
pub(crate) unsafe fn draw_obsidian_pill(
    d2d_ctx: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rc: RectF,
    alpha: f32,
    hovered: bool,
) { unsafe {
    let radius = rc.height() * 0.5;
    draw_rounded_card_shadow(d2d_ctx, brush, rc, radius, alpha);

    let fill_rr = D2D1_ROUNDED_RECT {
        rect: to_d2d_rect(rc),
        radiusX: radius,
        radiusY: radius,
    };
    let bg = if hovered {
        COLOR_HUD_PILL_BG_HOVER
    } else {
        COLOR_HUD_PILL_BG
    };
    brush.SetColor(&color_alpha(bg, alpha));
    d2d_ctx.FillRoundedRectangle(&fill_rr, brush);

    let border = if hovered {
        COLOR_HUD_PILL_BORDER_HOVER
    } else {
        COLOR_HUD_PILL_BORDER
    };
    let border_r = (radius - 0.5).max(0.0);
    let border_rr = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: rc.left + 0.5,
            top: rc.top + 0.5,
            right: rc.right - 0.5,
            bottom: rc.bottom - 0.5,
        },
        radiusX: border_r,
        radiusY: border_r,
    };
    brush.SetColor(&color_alpha(border, alpha));
    d2d_ctx.DrawRoundedRectangle(&border_rr, brush, 1.0, None);
}}

/// 全天候暗曜石微晶药丸胶囊底衬（高对比度模式下自动切换 WCAG AAA 实底高对比边框）
pub(crate) unsafe fn draw_hud_pill_surface(
    d2d_ctx: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rc: RectF,
    alpha: f32,
    hovered: bool,
    visual: Option<&ViewerVisualTheme>,
) { unsafe {
    if let Some(vt) = visual
        && vt.high_contrast
    {
        let radius = rc.height() * 0.5;
        let fill_rr = D2D1_ROUNDED_RECT {
            rect: to_d2d_rect(rc),
            radiusX: radius,
            radiusY: radius,
        };
        brush.SetColor(&color_alpha(vt.panel_bg, alpha));
        d2d_ctx.FillRoundedRectangle(&fill_rr, brush);

        let border_r = (radius - 0.75).max(0.0);
        let border_rr = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: rc.left + 0.75,
                top: rc.top + 0.75,
                right: rc.right - 0.75,
                bottom: rc.bottom - 0.75,
            },
            radiusX: border_r,
            radiusY: border_r,
        };
        let border_color = if hovered { vt.accent } else { vt.panel_border };
        brush.SetColor(&color_alpha(border_color, alpha));
        d2d_ctx.DrawRoundedRectangle(&border_rr, brush, 1.5, None);
        return;
    }
    draw_obsidian_pill(d2d_ctx, brush, rc, alpha, hovered);
}}

/// 拆分工具栏悬停提示末尾的快捷键括号（如 `"逆时针旋转 (Ctrl+Shift+R)"` / `"上一帧 (,)"`），
/// 仅命中短快捷键令牌，自动放过自然语言说明括号与无括号提示。
pub(crate) fn split_tip_and_shortcut_badge(tip: &str) -> Option<(&str, &str)> {
    let trimmed = tip.trim();
    let (body, open_char) = if let Some(b) = trimmed.strip_suffix(')') {
        (b, '(')
    } else if let Some(b) = trimmed.strip_suffix('）') {
        (b, '（')
    } else {
        return None;
    };
    let open_idx = body.rfind(open_char)?;
    let prefix = body[..open_idx].trim();
    let kbd = body[open_idx + open_char.len_utf8()..].trim();
    let kbd_len = kbd.chars().count();
    if prefix.is_empty() || kbd_len == 0 || kbd_len > 22 {
        return None;
    }
    let valid_shortcut = kbd.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(
                c,
                '+' | '-' | '/' | ' ' | ',' | '.' | '←' | '→' | '↑' | '↓'
            )
    });
    if !valid_shortcut {
        return None;
    }
    Some((prefix, kbd))
}

/// 正中央缩放倍率 / 360° FOV 全天候暗曜石微晶药丸胶囊（自适应 TextScaleFactor 与 WCAG AAA 高对比度）
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn draw_zoom_badge_pill(
    d2d_ctx: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    brush: &ID2D1SolidColorBrush,
    fmt_zoom_badge: &IDWriteTextFormat,
    view_w: f32,
    view_h: f32,
    label: &str,
    alpha: f32,
    text_scale_factor: f32,
    visual: &ViewerVisualTheme,
) { unsafe {
    let scale = text_scale_factor.clamp(1.0, 2.25);
    let eff_h = (ZOOM_BADGE_HEIGHT_DIP * scale).round();
    let eff_pad_x = (ZOOM_BADGE_PAD_X_DIP * scale.sqrt()).round();
    let measured = measure_text_width(dwrite, fmt_zoom_badge, label);
    let max_w = (ZOOM_BADGE_MAX_W_DIP * scale)
        .min((view_w - 40.0).max(ZOOM_BADGE_MIN_W_DIP));
    let bounds = RectF::new(
        (view_w - max_w) * 0.5,
        (view_h - eff_h) * 0.5,
        (view_w + max_w) * 0.5,
        (view_h + eff_h) * 0.5,
    );
    let pill_rc = compute_hud_pill_rect(
        bounds,
        measured,
        eff_pad_x,
        ZOOM_BADGE_MIN_W_DIP,
        eff_h,
    );
    draw_hud_pill_surface(d2d_ctx, brush, pill_rc, alpha, false, Some(visual));

    let wide: Vec<u16> = label.encode_utf16().collect();
    let text_color = if visual.high_contrast {
        visual.text_primary
    } else {
        COLOR_HUD_PILL_TEXT_PRIMARY
    };
    brush.SetColor(&color_alpha(text_color, alpha));
    d2d_ctx.DrawText(
        &wide,
        fmt_zoom_badge,
        &to_d2d_rect(pill_rc),
        brush,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
        Default::default(),
    );
}}

/// 顶部瞬态提示 Toast 全天候暗曜石微晶药丸胶囊（自适应 TextScaleFactor 与 WCAG AAA 高对比度）
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn draw_toast_pill(
    d2d_ctx: &ID2D1DeviceContext,
    dwrite: &IDWriteFactory,
    brush: &ID2D1SolidColorBrush,
    fmt_ui_center: &IDWriteTextFormat,
    view_w: f32,
    text: &str,
    text_scale_factor: f32,
    visual: &ViewerVisualTheme,
) { unsafe {
    let scale = text_scale_factor.clamp(1.0, 2.25);
    let eff_h = (TOAST_PILL_HEIGHT_DIP * scale).round();
    let eff_pad_x = (TOAST_PILL_PAD_X_DIP * scale.sqrt()).round();
    let measured = measure_text_width(dwrite, fmt_ui_center, text);
    let max_w = (view_w - 40.0).clamp(TOAST_PILL_MIN_W_DIP, TOAST_PILL_MAX_W_DIP);
    let bounds = RectF::new(
        (view_w - max_w) * 0.5,
        TOAST_PILL_TOP_DIP,
        (view_w + max_w) * 0.5,
        TOAST_PILL_TOP_DIP + eff_h,
    );
    let pill_rc = compute_hud_pill_rect(
        bounds,
        measured,
        eff_pad_x,
        TOAST_PILL_MIN_W_DIP,
        eff_h,
    );
    draw_hud_pill_surface(d2d_ctx, brush, pill_rc, 1.0, false, Some(visual));

    let text_rc = D2D_RECT_F {
        left: pill_rc.left + eff_pad_x,
        top: pill_rc.top,
        right: pill_rc.right - eff_pad_x,
        bottom: pill_rc.bottom,
    };
    let text_color = if visual.high_contrast {
        visual.text_primary
    } else {
        COLOR_HUD_PILL_TEXT_PRIMARY
    };
    brush.SetColor(&color_f(text_color));
    let wide: Vec<u16> = text.encode_utf16().collect();
    d2d_ctx.DrawText(
        &wide,
        fmt_ui_center,
        &text_rc,
        brush,
        D2D1_DRAW_TEXT_OPTIONS_CLIP,
        Default::default(),
    );
}}

/// 浮层态顶部中央极简克制拖拽抓手：
/// - 静止未悬停时呈现带极轻暗曜石衬底的 44×4 DIP 柔白胶囊，在纯白与纯黑图片顶缘皆清晰优雅；
/// - 鼠标悬停时舒展为全天候暗曜石微晶药丸胶囊与 6 点矢量抓手，暗示可按住直接拖出为独立窗口。
pub(crate) unsafe fn draw_overlay_drag_handle_pill(
    d2d_ctx: &ID2D1DeviceContext,
    brush: &ID2D1SolidColorBrush,
    rc: RectF,
    is_hovered: bool,
    alpha: f32,
) { unsafe {
    if alpha <= 0.015 {
        return;
    }
    let cx = rc.center_x();
    let cy = rc.center_y();

    if is_hovered {
        let pill_rc = RectF::new(rc.left + 4.0, rc.top + 1.0, rc.right - 4.0, rc.bottom - 1.0);
        draw_obsidian_pill(d2d_ctx, brush, pill_rc, alpha, true);

        brush.SetColor(&color_alpha(COLOR_HUD_PILL_TEXT_PRIMARY, alpha));
        for row in [-2.6f32, 2.6f32] {
            for col in [-8.0f32, 0.0f32, 8.0f32] {
                d2d_ctx.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: p2(cx + col, cy + row),
                        radiusX: 1.35,
                        radiusY: 1.35,
                    },
                    brush,
                );
            }
        }
    } else {
        let backing = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - 23.0,
                top: rc.top + 4.0,
                right: cx + 23.0,
                bottom: rc.top + 10.0,
            },
            radiusX: 3.0,
            radiusY: 3.0,
        };
        brush.SetColor(&color_alpha(COLOR_HUD_DRAG_HANDLE_BACKING, alpha));
        d2d_ctx.FillRoundedRectangle(&backing, brush);

        let core = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: cx - 21.5,
                top: rc.top + 5.2,
                right: cx + 21.5,
                bottom: rc.top + 8.8,
            },
            radiusX: 1.8,
            radiusY: 1.8,
        };
        brush.SetColor(&color_alpha(COLOR_HUD_DRAG_HANDLE_CORE, alpha));
        d2d_ctx.FillRoundedRectangle(&core, brush);
    }
}}

pub(crate) struct BottomCaptionDrawContext<'a> {
    pub d2d_ctx: &'a ID2D1DeviceContext,
    pub dwrite: &'a IDWriteFactory,
    pub primary_brush: &'a ID2D1SolidColorBrush,
    pub meta_brush: &'a ID2D1SolidColorBrush,
    pub sep_brush: &'a ID2D1SolidColorBrush,
    pub fmt_tip: &'a IDWriteTextFormat,
    pub fmt_ltr: &'a IDWriteTextFormat,
    pub fmt_mono: &'a IDWriteTextFormat,
    pub caption_bounds: RectF,
    pub hovered_tip: Option<&'a str>,
    pub hovered: HitTarget,
    pub current_index: usize,
    pub sibling_paths: &'a [PathBuf],
    pub image: Option<&'a SharedImage>,
    pub camera: &'a ViewportCamera,
    pub alpha: f32,
    pub is_rtl: bool,
    pub text_scale_factor: f32,
    pub visual_theme: &'a ViewerVisualTheme,
}

/// 底部正上方微文件名与按钮悬停提示共享全天候暗曜石微晶胶囊 (ss/statustext)
pub(crate) unsafe fn draw_bottom_caption_pill(ctx: &BottomCaptionDrawContext<'_>) { unsafe {
    let base_rc = ctx.caption_bounds;
    if base_rc.width() < 24.0 || base_rc.height() < 8.0 {
        return;
    }
    let scale = ctx.text_scale_factor.clamp(1.0, 2.25);
    let eff_pill_h = (HUD_PILL_HEIGHT_DIP * scale).round();
    let eff_pad_x = (HUD_PILL_PAD_X_DIP * scale.sqrt()).round();
    // 文本放大时保持底部锚定工具栏安全基线、向上自然生长，绝不压盖下方按钮或裁切字形
    let rc = if eff_pill_h > base_rc.height() {
        RectF::new(
            base_rc.left,
            (base_rc.bottom - eff_pill_h).max(4.0),
            base_rc.right,
            base_rc.bottom,
        )
    } else {
        base_rc
    };
    let max_text_w = (rc.width() - eff_pad_x * 2.0).max(16.0);
    let primary_text_color = if ctx.visual_theme.high_contrast {
        ctx.visual_theme.text_primary
    } else {
        COLOR_HUD_PILL_TEXT_PRIMARY
    };

    // 按钮悬停提示且末尾包含快捷键令牌（如 "逆时针旋转 (Ctrl+Shift+R)"）时，
    // 在主胶囊内渲染为「清晰操作名 + 独立高对比微晶键帽胶囊」（RTL 自动镜像至视觉左侧）。
    if let Some(tip) = ctx.hovered_tip
        && let Some((label, kbd)) = split_tip_and_shortcut_badge(tip)
    {
        let label_w = (measure_text_width(ctx.dwrite, ctx.fmt_tip, label) + 1.0).ceil();
        let kbd_w = (measure_text_width(ctx.dwrite, ctx.fmt_mono, kbd) + 1.0).ceil();
        let badge_pad_x = (6.5 * scale.sqrt()).round();
        let badge_gap = (7.5 * scale.sqrt()).round();
        let badge_w = (kbd_w + badge_pad_x * 2.0).max(20.0 * scale.sqrt());
        let combined_w = label_w + badge_gap + badge_w;
        if combined_w <= max_text_w {
            let pill_rc = compute_hud_pill_rect(
                rc,
                combined_w,
                eff_pad_x,
                HUD_PILL_MIN_W_DIP,
                eff_pill_h,
            );
            draw_hud_pill_surface(
                ctx.d2d_ctx,
                ctx.primary_brush,
                pill_rc,
                ctx.alpha,
                false,
                Some(ctx.visual_theme),
            );

            let content_left = pill_rc.center_x() - combined_w * 0.5;
            let badge_h = (eff_pill_h - (8.0 * scale.sqrt()).round())
                .clamp(18.0, (eff_pill_h - 4.0).max(18.0));
            let badge_top = pill_rc.center_y() - badge_h * 0.5;
            let badge_r = (5.5 * scale.sqrt()).min(badge_h * 0.5);

            let (label_rc, badge_rc) = if ctx.is_rtl {
                let b_left = content_left;
                let l_left = b_left + badge_w + badge_gap;
                (
                    D2D_RECT_F {
                        left: l_left,
                        top: pill_rc.top,
                        right: l_left + label_w,
                        bottom: pill_rc.bottom,
                    },
                    RectF::new(b_left, badge_top, b_left + badge_w, badge_top + badge_h),
                )
            } else {
                let l_left = content_left;
                let b_left = l_left + label_w + badge_gap;
                (
                    D2D_RECT_F {
                        left: l_left,
                        top: pill_rc.top,
                        right: l_left + label_w,
                        bottom: pill_rc.bottom,
                    },
                    RectF::new(b_left, badge_top, b_left + badge_w, badge_top + badge_h),
                )
            };

            // 绘制主操作提示文字
            let label_wide: Vec<u16> = label.encode_utf16().collect();
            ctx.primary_brush
                .SetColor(&color_alpha(primary_text_color, ctx.alpha));
            ctx.d2d_ctx.DrawText(
                &label_wide,
                ctx.fmt_tip,
                &label_rc,
                ctx.primary_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );

            // 绘制独立微晶键帽胶囊（底衬 + 内缩描边 + 等宽键字）
            let badge_fill = if ctx.visual_theme.high_contrast {
                ctx.visual_theme.panel_bg
            } else {
                [1.0, 1.0, 1.0, 0.14]
            };
            let badge_border = if ctx.visual_theme.high_contrast {
                ctx.visual_theme.panel_border
            } else {
                [1.0, 1.0, 1.0, 0.34]
            };
            ctx.primary_brush
                .SetColor(&color_alpha(badge_fill, ctx.alpha));
            ctx.d2d_ctx.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: to_d2d_rect(badge_rc),
                    radiusX: badge_r,
                    radiusY: badge_r,
                },
                ctx.primary_brush,
            );
            ctx.primary_brush
                .SetColor(&color_alpha(badge_border, ctx.alpha));
            ctx.d2d_ctx.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: badge_rc.left + 0.5,
                        top: badge_rc.top + 0.5,
                        right: badge_rc.right - 0.5,
                        bottom: badge_rc.bottom - 0.5,
                    },
                    radiusX: (badge_r - 0.5).max(0.0),
                    radiusY: (badge_r - 0.5).max(0.0),
                },
                ctx.primary_brush,
                if ctx.visual_theme.high_contrast { 1.25 } else { 1.0 },
                None,
            );
            let kbd_wide: Vec<u16> = kbd.encode_utf16().collect();
            ctx.primary_brush
                .SetColor(&color_alpha(primary_text_color, ctx.alpha));
            ctx.d2d_ctx.DrawText(
                &kbd_wide,
                ctx.fmt_mono,
                &to_d2d_rect(badge_rc),
                ctx.primary_brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                Default::default(),
            );
            return;
        }
    }

    let (full_text, sep_ranges, meta_ranges, is_localized_tip) = if let Some(tip) = ctx.hovered_tip {
        (tip.to_string(), Vec::new(), Vec::new(), true)
    } else if let HitTarget::FilmstripItem(h_idx) = ctx.hovered {
        if h_idx != ctx.current_index {
            let hover_name = ctx
                .sibling_paths
                .get(h_idx)
                .and_then(|p| p.file_name())
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let fitted = fit_single_filename_to_width(ctx.dwrite, ctx.fmt_ltr, &hover_name, max_text_w);
            (fitted, Vec::new(), Vec::new(), false)
        } else {
            let (primary, meta) = build_default_status_parts(
                ctx.sibling_paths,
                ctx.current_index,
                ctx.image,
                ctx.camera,
            );
            let (text, seps, metas) =
                fit_status_parts_to_width(ctx.dwrite, ctx.fmt_ltr, &primary, &meta, max_text_w);
            (text, seps, metas, false)
        }
    } else {
        let (primary, meta) = build_default_status_parts(
            ctx.sibling_paths,
            ctx.current_index,
            ctx.image,
            ctx.camera,
        );
        let (text, seps, metas) =
            fit_status_parts_to_width(ctx.dwrite, ctx.fmt_ltr, &primary, &meta, max_text_w);
        (text, seps, metas, false)
    };

    if full_text.is_empty() {
        return;
    }

    let status_fmt = if is_localized_tip {
        ctx.fmt_tip
    } else {
        ctx.fmt_ltr
    };

    let measured_w = measure_text_width(ctx.dwrite, status_fmt, &full_text);
    let pill_rc = compute_hud_pill_rect(
        rc,
        measured_w.min(max_text_w),
        eff_pad_x,
        HUD_PILL_MIN_W_DIP,
        eff_pill_h,
    );
    draw_hud_pill_surface(
        ctx.d2d_ctx,
        ctx.primary_brush,
        pill_rc,
        ctx.alpha,
        false,
        Some(ctx.visual_theme),
    );

    let text_box_w = (pill_rc.width() - eff_pad_x * 2.0).max(8.0);
    let text_origin = p2(pill_rc.left + eff_pad_x, pill_rc.top);
    let wide_no_nul: Vec<u16> = full_text.encode_utf16().collect();

    ctx.primary_brush
        .SetColor(&color_alpha(primary_text_color, ctx.alpha));

    if let Ok(text_layout) =
        ctx.dwrite
            .CreateTextLayout(&wide_no_nul, status_fmt, text_box_w, pill_rc.height())
    {
        if !sep_ranges.is_empty() || !meta_ranges.is_empty() {
            let sep_color = if ctx.visual_theme.high_contrast {
                ctx.visual_theme.text_secondary
            } else {
                COLOR_HUD_PILL_TEXT_SEP
            };
            let meta_color = if ctx.visual_theme.high_contrast {
                ctx.visual_theme.text_secondary
            } else {
                COLOR_HUD_PILL_TEXT_META
            };
            ctx.sep_brush.SetColor(&color_alpha(sep_color, ctx.alpha));
            ctx.meta_brush.SetColor(&color_alpha(meta_color, ctx.alpha));
            for (start, len) in sep_ranges {
                let _ = text_layout.SetDrawingEffect(
                    ctx.sep_brush,
                    DWRITE_TEXT_RANGE {
                        startPosition: start,
                        length: len,
                    },
                );
            }
            for (start, len) in meta_ranges {
                let _ = text_layout.SetDrawingEffect(
                    ctx.meta_brush,
                    DWRITE_TEXT_RANGE {
                        startPosition: start,
                        length: len,
                    },
                );
            }
        }
        ctx.d2d_ctx.DrawTextLayout(
            text_origin,
            &text_layout,
            ctx.primary_brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
        );
    } else {
        let text_rc = D2D_RECT_F {
            left: pill_rc.left + eff_pad_x,
            top: pill_rc.top,
            right: pill_rc.right - eff_pad_x,
            bottom: pill_rc.bottom,
        };
        ctx.d2d_ctx.DrawText(
            &wide_no_nul,
            status_fmt,
            &text_rc,
            ctx.primary_brush,
            D2D1_DRAW_TEXT_OPTIONS_CLIP,
            Default::default(),
        );
    }
}}

fn build_default_status_parts(
    sibling_paths: &[PathBuf],
    current_index: usize,
    image: Option<&SharedImage>,
    camera: &ViewportCamera,
) -> (String, Vec<String>) {
    let name = sibling_paths
        .get(current_index)
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Tools3000 Picasa Viewer".to_string());
    let total = sibling_paths.len().max(1);
    let idx = current_index + 1;

    let mut meta = Vec::with_capacity(3);
    if let Some(img) = image {
        meta.push(format!("{} × {}", img.width, img.height));
        if !camera.is_fit_mode {
            let zoom_pct = (camera.zoom * 100.0).round() as i32;
            meta.push(format!("{zoom_pct}%"));
        }
    }
    if total > 1 {
        meta.push(format!("{idx} / {total}"));
    }
    (name, meta)
}

fn fit_single_filename_to_width(
    dwrite: &IDWriteFactory,
    fmt_ltr: &IDWriteTextFormat,
    name: &str,
    max_text_w: f32,
) -> String {
    if name.is_empty() || measure_text_width(dwrite, fmt_ltr, name) <= max_text_w {
        return name.to_string();
    }
    let total_chars = name.chars().count();
    let mut lo = 2usize;
    let mut hi = total_chars;
    let mut best = truncate_filename_preserving_ext(name, lo);
    while lo <= hi {
        let mid = (lo + hi) / 2;
        let cand = truncate_filename_preserving_ext(name, mid);
        if measure_text_width(dwrite, fmt_ltr, &cand) <= max_text_w {
            best = cand;
            lo = mid + 1;
        } else if mid == 0 {
            break;
        } else {
            hi = mid - 1;
        }
    }
    best
}

pub(crate) fn fit_status_parts_to_width(
    dwrite: &IDWriteFactory,
    fmt_ltr: &IDWriteTextFormat,
    primary: &str,
    meta_segments: &[String],
    max_text_w: f32,
) -> CaptionRuns {
    let (full, seps, metas) = build_caption_runs(primary, meta_segments);
    if measure_text_width(dwrite, fmt_ltr, &full) <= max_text_w {
        return (full, seps, metas);
    }
    if meta_segments.is_empty() {
        let fitted = fit_single_filename_to_width(dwrite, fmt_ltr, primary, max_text_w);
        return build_caption_runs(&fitted, meta_segments);
    }

    // 优先仅收缩超长文件名主体（保留扩展名），完整保留分辨率、缩放倍率与页码
    let (probe_min, _, _) = build_caption_runs("…", meta_segments);
    let suffix_min_w = measure_text_width(dwrite, fmt_ltr, &probe_min);
    if suffix_min_w + 32.0 < max_text_w {
        let total_chars = primary.chars().count();
        let mut lo = 4usize.min(total_chars);
        let mut hi = total_chars;
        let mut best_primary = truncate_filename_preserving_ext(primary, lo);
        while lo <= hi {
            let mid = (lo + hi) / 2;
            let cand_primary = truncate_filename_preserving_ext(primary, mid);
            let (cand_full, _, _) = build_caption_runs(&cand_primary, meta_segments);
            if measure_text_width(dwrite, fmt_ltr, &cand_full) <= max_text_w {
                best_primary = cand_primary;
                lo = mid + 1;
            } else if mid == 0 {
                break;
            } else {
                hi = mid - 1;
            }
        }
        return build_caption_runs(&best_primary, meta_segments);
    }

    // 极窄视口兜底：由 DirectWrite 原生 Character Ellipsis 在胶囊内边距处平滑截断
    (full, seps, metas)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::ViewerLanguage;
    use crate::panorama::PanoramaCamera;
    use crate::renderer::{RenderFrameParams, ViewerRenderer};
    use crate::types::{BackdropMode, DecodedImage, FitLayoutMode, ImageFormatKind, ImageFrame};
    use crate::ui_layout::{wcag_contrast_ratio, LayoutInput, ViewerUiLayout};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn make_solid_image(name: &str, w: u32, h: u32, r: u8, g: u8, b: u8) -> SharedImage {
        Arc::new(DecodedImage {
            path: PathBuf::from(name),
            format_kind: ImageFormatKind::Static("JPEG".to_string()),
            file_size_bytes: 512_000,
            width: w,
            height: h,
            has_alpha: false,
            source_dpi: None,
            frames: vec![ImageFrame {
                width: w,
                height: h,
                delay_ms: 0,
                bgra_premul: [b, g, r, 255].repeat((w * h) as usize),
            }],
            total_duration_ms: 0,
            panorama_kind: crate::panorama::PanoramaKind::None,
            exif_summary: Vec::new(),
        })
    }

    #[test]
    fn bottom_caption_obsidian_pill_guarantees_high_contrast_on_light_portrait_and_dark_landscape() {
        let sample_rgb = |fb: &ImageFrame, x: u32, y: u32| -> [f32; 3] {
            let off = ((y * fb.width + x) * 4) as usize;
            [
                fb.bgra_premul[off + 2] as f32 / 255.0,
                fb.bgra_premul[off + 1] as f32 / 255.0,
                fb.bgra_premul[off] as f32 / 255.0,
            ]
        };
        let luma = |rgb: [f32; 3]| -> f32 { 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2] };

        // ── 场景 1：浅色米白大理石竖屏图片铺满底部文件名区域（小窗满幅模式）
        let view_w = 960u32;
        let view_h = 720u32;
        let mut renderer = ViewerRenderer::new_offscreen(view_w, view_h, 96.0, ViewerLanguage::ZhCN)
            .expect("离屏渲染器初始化成功");

        let light_img = make_solid_image(
            "微信图片_2026-05-17_151018_536.jpg",
            1920,
            2560,
            236,
            229,
            217,
        );
        let mut cam = ViewportCamera::default();
        cam.reset_to_fit_with_mode(
            1920.0,
            2560.0,
            view_w as f32,
            view_h as f32,
            FitLayoutMode::Windowed,
        );
        let siblings: Vec<PathBuf> = (0..6)
            .map(|i| {
                if i == 4 {
                    light_img.path.clone()
                } else {
                    PathBuf::from(format!("sample_{i}.jpg"))
                }
            })
            .collect();
        let layout = ViewerUiLayout::compute(&LayoutInput {
            view_w: view_w as f32,
            view_h: view_h as f32,
            sibling_count: siblings.len(),
            current_index: 4,
            filmstrip_scroll_offset: 0.0,
            is_animated: false,
            anim_playing: false,
            is_slideshow: false,
            is_windowed: true,
            is_actual_zoom: false,
            is_flipped_h: false,
            is_flipped_v: false,
            is_panorama: false,
            panorama_detected: false,
            show_info: false,
            show_minimap: false,
            img_eff_w: 1920.0,
            img_eff_h: 2560.0,
            exif_line_count: 3,
        });

        let open_at = Instant::now();
        let pano_cam = PanoramaCamera::new();
        let params = RenderFrameParams {
            now: open_at + Duration::from_secs(2),
            open_started_at: open_at,
            lang: ViewerLanguage::ZhCN,
            view_w: view_w as f32,
            view_h: view_h as f32,
            dpi: 96.0,
            backdrop_open_progress: 1.0,
            open_anim_armed: true,
            open_progress: 1.0,
            close_progress: 0.0,
            close_snapshot: None,
            slide_progress: 1.0,
            slide_dir: 0.0,
            slide_is_crossfade: false,
            slide_fast_repeat: false,
            cinema_dim: 0.0,
            slideshow_portal: None,
            close_hover_anim: 0.0,
            play_hover_anim: 0.0,
            backdrop: BackdropMode::SoftLight,
            visual_theme: crate::theme::ViewerVisualTheme::default(),
            simulated_desktop_bg: None,
            camera: &cam,
            image: Some(&light_img),
            fallback_thumb_path: None,
            frame_index: 0,
            error: None,
            loading_name: None,
            show_loading_box: false,
            current_index: 4,
            sibling_paths: &siblings,
            is_slideshow: false,
            is_windowed: true,
            layout: &layout,
            hovered: HitTarget::None,
            anim_speed: 1.0,
            selection_box: None,
            toast_text: Some("已复制图片到剪贴板"),
            show_info: false,
            zoom_badge_alpha: 1.0,
            panorama_mode: false,
            panorama_camera: &pano_cam,
        };
        renderer
            .render(&params)
            .expect("浅色竖屏图片 + 全天候胶囊 HUD 离屏渲染必须成功");
        let fb_light = renderer.readback_offscreen_frame().expect("回读帧成功");

        let cap_cy = layout.caption_rect.center_y().round() as u32;
        let above_photo = sample_rgb(&fb_light, view_w / 2, (layout.caption_rect.top - 12.0) as u32);
        assert!(
            luma(above_photo) > 0.85,
            "胶囊正上方应确实是亮米白竖屏图片，实际 RGB={above_photo:?}"
        );

        let scan_x0 = view_w / 2 - 140;
        let scan_x1 = view_w / 2 + 140;
        let scan_y0 = (layout.caption_rect.top + 4.0) as u32;
        let scan_y1 = (layout.caption_rect.bottom - 4.0) as u32;
        let mut dark_pill_pixels = 0usize;
        let mut bright_glyph_pixels = 0usize;
        let mut darkest_bg = [1.0f32; 3];
        let mut brightest_fg = [0.0f32; 3];
        for y in scan_y0..scan_y1 {
            for x in scan_x0..scan_x1 {
                let rgb = sample_rgb(&fb_light, x, y);
                let lum = luma(rgb);
                if lum < 0.28 {
                    dark_pill_pixels += 1;
                    if lum < luma(darkest_bg) {
                        darkest_bg = rgb;
                    }
                }
                if lum > 0.80 {
                    bright_glyph_pixels += 1;
                    if lum > luma(brightest_fg) {
                        brightest_fg = rgb;
                    }
                }
            }
        }
        assert!(
            dark_pill_pixels > 2500,
            "浅色照片底部必须绘制暗曜石底衬胶囊，实际暗底衬像素仅 {dark_pill_pixels}"
        );
        assert!(
            bright_glyph_pixels > 80,
            "暗曜石胶囊内必须渲染高亮度锐利文字像素，实际仅 {bright_glyph_pixels}"
        );
        let measured_cr = wcag_contrast_ratio(brightest_fg, darkest_bg);
        assert!(
            measured_cr >= 9.0,
            "浅色大理石底图上实测帧缓冲文字/胶囊对比度必须 >= 9.0:1，实际 {measured_cr:.2}:1"
        );

        let zoom_bg_probe = sample_rgb(&fb_light, view_w / 2 - 28, view_h / 2 - 10);
        assert!(
            luma(zoom_bg_probe) < 0.30,
            "正中央缩放倍率胶囊在浅色照片上必须呈现暗曜石底衬，实际 RGB={zoom_bg_probe:?}"
        );
        let toast_bg_probe =
            sample_rgb(&fb_light, view_w / 2 - 55, (TOAST_PILL_TOP_DIP + 6.0) as u32);
        assert!(
            luma(toast_bg_probe) < 0.30,
            "顶部 Toast 胶囊在浅色背景上必须呈现暗曜石底衬，实际 RGB={toast_bg_probe:?}"
        );

        // ── 场景 2：深色纯黑横屏图片，验证胶囊柔和克制且文字清晰
        let dark_img = make_solid_image("social-preview-1280x640.png", 1280, 640, 12, 16, 22);
        let mut dark_cam = ViewportCamera::default();
        dark_cam.reset_to_fit_with_mode(
            1280.0,
            640.0,
            view_w as f32,
            view_h as f32,
            FitLayoutMode::Windowed,
        );
        let dark_params = RenderFrameParams {
            backdrop: BackdropMode::SolidDark,
            camera: &dark_cam,
            image: Some(&dark_img),
            toast_text: None,
            zoom_badge_alpha: 0.0,
            ..params
        };
        renderer
            .render(&dark_params)
            .expect("深色横屏图片离屏渲染必须成功");
        let fb_dark = renderer.readback_offscreen_frame().expect("回读帧成功");
        let mut dark_scene_glyphs = 0usize;
        for y in scan_y0..scan_y1 {
            for x in scan_x0..scan_x1 {
                if luma(sample_rgb(&fb_dark, x, y)) > 0.78 {
                    dark_scene_glyphs += 1;
                }
            }
        }
        assert!(
            dark_scene_glyphs > 80,
            "深色纯黑背景下底部文件名文字必须清晰锐利，实际亮像素仅 {dark_scene_glyphs}"
        );
        let outside_dark = sample_rgb(&fb_dark, view_w / 2 - 350, cap_cy);
        assert!(
            luma(outside_dark) < 0.08,
            "深色背景下胶囊外侧应保持纯净深黑，实际 RGB={outside_dark:?}"
        );
    }

    #[test]
    fn ultra_long_filename_fits_narrow_window_preserving_extension_and_metadata() {
        let renderer = ViewerRenderer::new_offscreen(540, 420, 96.0, ViewerLanguage::ZhCN)
            .expect("离屏渲染器初始化成功");
        let long_name =
            "微信图片_2026-05-17_151018_536_超长归档摄影作品高清原图导出备份副本_FINAL_v12.jpg";
        let meta = vec!["1920 × 2560".to_string(), "5 / 6".to_string()];
        let max_text_w = 340.0;

        let (dwrite, fmt_ltr) = renderer.caption_dwrite_handles();
        let (fitted, sep_ranges, meta_ranges) =
            fit_status_parts_to_width(dwrite, fmt_ltr, long_name, &meta, max_text_w);
        let measured = measure_text_width(dwrite, fmt_ltr, &fitted);
        assert!(
            measured <= max_text_w + 1.0,
            "窄窗智能截断后文本宽 {measured:.1} 不得超出安全文本宽 {max_text_w:.1}，文本={fitted:?}"
        );
        assert!(fitted.contains(".jpg"), "截断后应保留图片扩展名，文本={fitted:?}");
        assert!(fitted.contains("1920 × 2560"), "截断后应完整保留分辨率，文本={fitted:?}");
        assert!(fitted.contains("5 / 6"), "截断后应完整保留页码，文本={fitted:?}");
        assert_eq!(sep_ranges.len(), 2);
        assert_eq!(meta_ranges.len(), 2);
        let total_utf16 = fitted.encode_utf16().count() as u32;
        for (start, len) in sep_ranges.into_iter().chain(meta_ranges) {
            assert!(start + len <= total_utf16);
        }
    }

    #[test]
    fn hovered_toolbar_tip_splits_shortcut_badge_across_all_16_languages() {
        for lang in ViewerLanguage::ALL {
            let s = lang.strings();
            for tip in [
                s.tip_zoom_in,
                s.tip_zoom_out,
                s.tip_actual_size,
                s.tip_fit_window,
                s.tip_play_slideshow,
                s.tip_pause_slideshow,
                s.tip_prev_image,
                s.tip_next_image,
                s.tip_rotate_ccw,
                s.tip_rotate_cw,
                s.tip_flip_h,
                s.tip_flip_v,
                s.tip_close,
                s.tip_anim_prev_frame,
                s.tip_anim_next_frame,
                s.tip_print_image,
                s.tip_ocr_image,
            ] {
                let parsed = split_tip_and_shortcut_badge(tip);
                assert!(
                    parsed.is_some(),
                    "语种 {:?} 提示应拆出独立快捷键键帽: {tip:?}",
                    lang
                );
                let (label, kbd) = parsed.unwrap();
                assert!(!label.is_empty() && !kbd.is_empty());
            }
            // 纯说明性提示绝不可误拆为快捷键键帽
            assert_eq!(split_tip_and_shortcut_badge(s.tip_overlay_drag_handle), None);
            assert_eq!(split_tip_and_shortcut_badge(s.tip_scrub_frames), None);
        }
    }

    #[test]
    fn hovered_tip_keycap_pill_renders_cleanly_under_text_scale_and_high_contrast() {
        use crate::types::ToolbarAction;
        let view_w = 960u32;
        let view_h = 720u32;
        let mut renderer = ViewerRenderer::new_offscreen(view_w, view_h, 96.0, ViewerLanguage::ZhCN)
            .expect("离屏渲染器初始化成功");
        renderer.set_text_scale_factor(ViewerLanguage::ZhCN, 1.5);

        let img = make_solid_image("sample.png", 1600, 1200, 235, 235, 235);
        let mut cam = ViewportCamera::default();
        cam.reset_to_fit_with_mode(
            1600.0,
            1200.0,
            view_w as f32,
            view_h as f32,
            FitLayoutMode::Windowed,
        );
        let siblings = vec![img.path.clone()];
        let layout = ViewerUiLayout::compute(&LayoutInput {
            view_w: view_w as f32,
            view_h: view_h as f32,
            sibling_count: 1,
            current_index: 0,
            filmstrip_scroll_offset: 0.0,
            is_animated: false,
            anim_playing: false,
            is_slideshow: false,
            is_windowed: true,
            is_actual_zoom: false,
            is_flipped_h: false,
            is_flipped_v: false,
            is_panorama: false,
            panorama_detected: false,
            show_info: false,
            show_minimap: false,
            img_eff_w: 1600.0,
            img_eff_h: 1200.0,
            exif_line_count: 3,
        });
        let open_at = Instant::now();
        let pano_cam = PanoramaCamera::new();
        let mut hc_theme = crate::theme::ViewerVisualTheme::default();
        hc_theme.high_contrast = true;
        hc_theme.panel_bg = [0.0, 0.0, 0.0, 1.0];
        hc_theme.panel_border = [1.0, 1.0, 1.0, 1.0];
        hc_theme.text_primary = [1.0, 1.0, 1.0, 1.0];

        let params = RenderFrameParams {
            now: open_at + Duration::from_secs(2),
            open_started_at: open_at,
            lang: ViewerLanguage::ZhCN,
            view_w: view_w as f32,
            view_h: view_h as f32,
            dpi: 96.0,
            backdrop_open_progress: 1.0,
            open_anim_armed: true,
            open_progress: 1.0,
            close_progress: 0.0,
            close_snapshot: None,
            slide_progress: 1.0,
            slide_dir: 0.0,
            slide_is_crossfade: false,
            slide_fast_repeat: false,
            cinema_dim: 0.0,
            slideshow_portal: None,
            close_hover_anim: 0.0,
            play_hover_anim: 0.0,
            backdrop: BackdropMode::SoftLight,
            visual_theme: hc_theme,
            simulated_desktop_bg: None,
            camera: &cam,
            image: Some(&img),
            fallback_thumb_path: None,
            frame_index: 0,
            error: None,
            loading_name: None,
            show_loading_box: false,
            current_index: 0,
            sibling_paths: &siblings,
            is_slideshow: false,
            is_windowed: true,
            layout: &layout,
            hovered: HitTarget::ToolbarButton(ToolbarAction::RotateCcw),
            anim_speed: 1.0,
            selection_box: None,
            toast_text: Some("逆时针旋转 90°"),
            show_info: false,
            zoom_badge_alpha: 1.0,
            panorama_mode: false,
            panorama_camera: &pano_cam,
        };
        renderer
            .render(&params)
            .expect("高对比度 + 1.5x TextScale + 独立键帽悬停 Tooltip 渲染必须成功");
        let fb = renderer.readback_offscreen_frame().expect("回读成功");
        let y0 = (layout.caption_rect.bottom - 40.0).max(0.0) as u32;
        let y1 = layout.caption_rect.bottom as u32;
        let mut bright = 0usize;
        for y in y0..y1 {
            for x in (view_w / 2 - 160)..(view_w / 2 + 160) {
                let off = ((y * fb.width + x) * 4) as usize;
                let r = fb.bgra_premul[off + 2];
                let g = fb.bgra_premul[off + 1];
                let b = fb.bgra_premul[off];
                if r > 210 && g > 210 && b > 210 {
                    bright += 1;
                }
            }
        }
        assert!(bright > 120, "高对比度独立键帽 Tooltip 应渲染高亮度锐利文字与边框，实际={bright}");
    }
}
