//! 贴图 / 长截图 / 拼图 / 演播室 / OCR / 无痕浮层统一微晶玻璃 Tooltip 与快捷键键帽原语。
//!
//! 1:1 对齐 `main:CaptureRendererToolbar.cpp`、`PinFloatingBarWindow.cpp` 与 `FloatingGlassBar.cpp`：
//! - 严格使用 DirectWrite `IDWriteFactory::CreateTextLayout` + `GetMetrics()` 精确度量，杜绝字符数粗算；
//! - 统一采用 `t3k_graphics::draw_glass_panel` 渲染微晶玻璃气泡（多层柔影、磨砂本体、顶棱高光、深浅自适应、高对比度 WCAG AAA）；
//! - 智能拆分末尾 `(快捷键)` 为独立微晶键帽胶囊（深色 `#373B46` / 浅色 `#FFFFFF`，圆角 `4.5 * s`），并精确过滤非快捷键说明括号（如 `(HTML + TSV)` / `(100%)` / `(幽灵模式)`）。

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, GlassPanelStyle, RectF, SurfaceMaterial,
    ThemePalette, draw_glass_panel,
};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;

use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::{MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub};

/// 已知非快捷键的技术缩写说明词（大小写不敏感匹配整词），避免把 `(HTML + TSV)` 等说明文本误拆为键帽。
const NON_SHORTCUT_TOKENS: &[&str] = &[
    "HTML", "CF_HTML", "TSV", "CSV", "PNG", "DIB", "JPG", "JPEG", "WEBP", "SVG", "PDF", "GIF",
    "MP4", "WEBM", "OCR", "UTF-8", "BOM", "TXT", "MD", "JSON", "XML", "HTTP", "HTTPS", "URL",
];

/// 已知常见单键名称白名单（大小写不敏感匹配，用于区分真实按键如 `Space`/`Esc` 与普通英文说明词如 `Ghost`）。
const KNOWN_SINGLE_KEYS: &[&str] = &[
    "ESC",
    "ESCAPE",
    "TAB",
    "ENTER",
    "RETURN",
    "SPACE",
    "DEL",
    "DELETE",
    "INS",
    "INSERT",
    "HOME",
    "END",
    "PGUP",
    "PGDN",
    "PAGEUP",
    "PAGEDOWN",
    "UP",
    "DOWN",
    "LEFT",
    "RIGHT",
    "BACKSPACE",
    "BS",
    "SHIFT",
    "CTRL",
    "ALT",
    "WIN",
    "CAPS",
];

/// 判断括号内候选文本是否为快捷键键帽（1:1 对齐 `main:looksLikeShortcutKeycap` 并强化非快捷键说明防护）。
pub(crate) fn looks_like_shortcut_keycap(raw: &str) -> bool {
    let cand = raw.trim();
    if cand.is_empty() || cand.len() > 22 {
        return false;
    }
    if cand.contains('%') || cand.contains('$') {
        return false;
    }

    let mut space_count = 0usize;
    let mut has_alpha = false;
    let mut has_digit = false;
    let mut has_modifier_or_special = false;
    let mut has_multi_lower_word = false;
    let mut cur_lower_run = 0usize;

    for (i, ch) in cand.chars().enumerate() {
        if !ch.is_ascii() {
            return false;
        }
        if ch == ' ' {
            space_count += 1;
            cur_lower_run = 0;
            continue;
        }
        if matches!(ch, '+' | '/' | '[' | ']' | '-') {
            has_modifier_or_special = true;
            cur_lower_run = 0;
            continue;
        }
        if ch.is_ascii_lowercase() {
            has_alpha = true;
            cur_lower_run += 1;
            if cur_lower_run >= 5 && i > 0 {
                has_multi_lower_word = true;
            }
        } else if ch.is_ascii_uppercase() {
            has_alpha = true;
            cur_lower_run = 0;
        } else if ch.is_ascii_digit() {
            has_digit = true;
            cur_lower_run = 0;
        } else {
            cur_lower_run = 0;
        }
    }

    if space_count >= 3 {
        return false;
    }

    // 排除技术格式/说明缩写（如 `HTML + TSV`、`PNG + DIB`、`CF_HTML + TSV`、`OCR`）
    for tok in cand.split(|c: char| matches!(c, ' ' | '+' | '/' | ',' | ';')) {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        if NON_SHORTCUT_TOKENS
            .iter()
            .any(|bad| t.eq_ignore_ascii_case(bad))
        {
            return false;
        }
    }

    if !has_modifier_or_special {
        // 无修饰/分隔符的单个词：仅接受单字母按键（如 `E`/`M`/`S`）、功能键（如 `F2`/`F11`）或已知单键白名单
        if KNOWN_SINGLE_KEYS
            .iter()
            .any(|k| cand.eq_ignore_ascii_case(k))
        {
            return true;
        }
        if cand.len() == 1 && (has_alpha || has_digit) {
            return true;
        }
        if let Some(rest) = cand.strip_prefix('F').or_else(|| cand.strip_prefix('f'))
            && !rest.is_empty()
            && rest.len() <= 2
            && rest.chars().all(|c| c.is_ascii_digit())
        {
            return true;
        }
        return false;
    }

    if has_multi_lower_word {
        // 允许像 `Shift+Click`、`Ctrl+Enter`、`Alt+Space` 这类组合，拦截长英文短语
        let all_parts_keylike = cand
            .split(|c: char| matches!(c, ' ' | '+' | '/'))
            .filter(|s| !s.is_empty())
            .all(|part| {
                part.len() <= 2
                    || KNOWN_SINGLE_KEYS
                        .iter()
                        .any(|k| part.eq_ignore_ascii_case(k))
                    || part.eq_ignore_ascii_case("Click")
                    || part.eq_ignore_ascii_case("Wheel")
                    || (part.starts_with(['F', 'f'])
                        && part.len() <= 3
                        && part[1..].chars().all(|c| c.is_ascii_digit()))
            });
        if !all_parts_keylike {
            return false;
        }
    }

    has_alpha || has_digit || has_modifier_or_special
}

/// 将 `动作文案 (快捷键)` 拆分为 `(标签文案, Option<键帽文案>)`。
pub(crate) fn split_tooltip_label_and_keycap(tip: &str) -> (&str, Option<&str>) {
    let trimmed = tip.trim();
    if trimmed.is_empty() {
        return ("", None);
    }
    if trimmed.ends_with(')')
        && let Some(open_pos) = trimmed.rfind('(')
    {
        let close_pos = trimmed.len() - 1;
        if close_pos > open_pos + 1 {
            let cand = trimmed[open_pos + 1..close_pos].trim();
            let label = trimmed[..open_pos].trim_end();
            if !label.is_empty() && looks_like_shortcut_keycap(cand) {
                return (label, Some(cand));
            }
        }
    }
    (trimmed, None)
}

#[inline]
pub(crate) fn resolve_effective_font_px(base_font_px: f32, respect_text_scale: bool) -> f32 {
    if respect_text_scale {
        OverlayThemeHub::global()
            .scaled_font_px(base_font_px)
            .max(MIN_ACCESSIBLE_FONT_PX)
    } else {
        base_font_px.max(MIN_ACCESSIBLE_FONT_PX)
    }
}

fn fallback_text_width_px(text: &str, font_px: f32) -> f32 {
    text.chars()
        .map(|c| {
            if c.is_ascii() {
                font_px * 0.58
            } else {
                font_px * 1.02
            }
        })
        .sum::<f32>()
        .ceil()
}

/// 使用与 `draw_themed_text_with_options_d2d` 完全同源的 DirectWrite 字体/字号精确测量文本像素宽度。
#[allow(clippy::too_many_arguments)]
pub(crate) fn measure_themed_text_width_px(
    gfx: &SharedGraphics,
    text: &str,
    base_font_px: f32,
    weight: TextWeight,
    font_family_override: Option<&str>,
    allow_rtl: bool,
    respect_text_scale: bool,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let scaled_px = resolve_effective_font_px(base_font_px, respect_text_scale);
    let i18n = OverlayI18n::global();
    let family = font_family_override
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| i18n.preferred_font_family());
    let locale = i18n.dwrite_locale();
    let rtl = allow_rtl && i18n.is_rtl();

    if let Ok(fmt) = gfx
        .create_text_format_styled_raw(
            family,
            locale,
            scaled_px,
            weight,
            TextAlign::Leading,
            TextParaAlign::Center,
            rtl,
            false,
            false,
        )
        .or_else(|_| {
            gfx.create_text_format_styled_raw(
                "Segoe UI",
                locale,
                scaled_px,
                weight,
                TextAlign::Leading,
                TextParaAlign::Center,
                rtl,
                false,
                false,
            )
        })
        && let Some(w) = gfx.measure_text_width(text, &fmt)
        && w.is_finite()
        && w > 0.0
    {
        return w.ceil();
    }
    fallback_text_width_px(text, scaled_px)
}

/// 在无现成 `&SharedGraphics` 参数的布局阶段，安全借用全局 `SharedGraphics` 执行 DirectWrite 精确测量。
pub(crate) fn measure_themed_text_width_global(
    text: &str,
    base_font_px: f32,
    weight: TextWeight,
    font_family_override: Option<&str>,
    allow_rtl: bool,
    respect_text_scale: bool,
) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let scaled_px = resolve_effective_font_px(base_font_px, respect_text_scale);
    with_overlay_gfx(|gfx| {
        measure_themed_text_width_px(
            gfx,
            text,
            base_font_px,
            weight,
            font_family_override,
            allow_rtl,
            respect_text_scale,
        )
    })
    .unwrap_or_else(|| fallback_text_width_px(text, scaled_px))
}

/// 微晶玻璃 Tooltip 精确度量结果。
#[derive(Debug, Clone, Copy)]
pub(crate) struct GlassTooltipMetrics {
    pub total_w: f32,
    pub total_h: f32,
    pub label_w: f32,
    pub kbd_w: f32,
    pub pad_x: f32,
    pub kbd_gap: f32,
    pub base_font_px: f32,
}

/// 在已有 `SharedGraphics` 上精确度量微晶玻璃 Tooltip（含拆分键帽胶囊）。
pub(crate) fn measure_glass_tooltip(
    gfx: &SharedGraphics,
    tip: &str,
    scale: f32,
    respect_text_scale: bool,
) -> GlassTooltipMetrics {
    let s = scale.clamp(1.0, 4.0);
    let base_font_px = (12.0 * s).max(MIN_ACCESSIBLE_FONT_PX);
    let eff_font_px = resolve_effective_font_px(base_font_px, respect_text_scale);
    let (label, kbd) = split_tooltip_label_and_keycap(tip);

    let label_w = measure_themed_text_width_px(
        gfx,
        label,
        base_font_px,
        TextWeight::Medium,
        None,
        true,
        respect_text_scale,
    );
    let kbd_w = if let Some(k) = kbd {
        let kw = measure_themed_text_width_px(
            gfx,
            k,
            base_font_px,
            TextWeight::SemiBold,
            None,
            false,
            respect_text_scale,
        );
        (kw + 10.0 * s).max(20.0 * s).ceil()
    } else {
        0.0
    };

    let pad_x = (10.0 * s).round();
    let kbd_gap = if kbd.is_some() { (8.0 * s).round() } else { 0.0 };
    let total_w = (pad_x * 2.0 + label_w + kbd_gap + kbd_w + 2.0 * s)
        .ceil()
        .max((48.0 * s).ceil());
    let total_h = (26.0 * s).ceil().max((eff_font_px + 10.0 * s).ceil());

    GlassTooltipMetrics {
        total_w,
        total_h,
        label_w,
        kbd_w,
        pad_x,
        kbd_gap,
        base_font_px,
    }
}

/// 布局阶段（尚无 `&SharedGraphics`）精确度量微晶玻璃 Tooltip。
pub(crate) fn measure_glass_tooltip_global(
    tip: &str,
    scale: f32,
    respect_text_scale: bool,
) -> GlassTooltipMetrics {
    let s = scale.clamp(1.0, 4.0);
    let base_font_px = (12.0 * s).max(MIN_ACCESSIBLE_FONT_PX);
    let eff_font_px = resolve_effective_font_px(base_font_px, respect_text_scale);
    with_overlay_gfx(|gfx| measure_glass_tooltip(gfx, tip, s, respect_text_scale)).unwrap_or_else(
        || {
            let (label, kbd) = split_tooltip_label_and_keycap(tip);
            let label_w = fallback_text_width_px(label, eff_font_px);
            let kbd_w = kbd
                .map(|k| (fallback_text_width_px(k, eff_font_px) + 10.0 * s).max(20.0 * s).ceil())
                .unwrap_or(0.0);
            let pad_x = (10.0 * s).round();
            let kbd_gap = if kbd.is_some() { (8.0 * s).round() } else { 0.0 };
            GlassTooltipMetrics {
                total_w: (pad_x * 2.0 + label_w + kbd_gap + kbd_w + 2.0 * s)
                    .ceil()
                    .max((48.0 * s).ceil()),
                total_h: (26.0 * s).ceil().max((eff_font_px + 10.0 * s).ceil()),
                label_w,
                kbd_w,
                pad_x,
                kbd_gap,
                base_font_px,
            }
        },
    )
}

/// 绘制统一微晶玻璃 Tooltip 气泡与快捷键键帽胶囊（1:1 对齐 `main`）。
///
/// 注意：为防止触发 `draw_glass_panel` 的 `full_surface_mode` 整屏清屏，
/// 会自动确保绘制矩形左上角至少偏移 `> 0.5`，安全叠加在任意现有画布或含阴影留白的独立分层窗上。
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_glass_tooltip_bubble(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    tip_rect: RectF,
    tip: &str,
    scale: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    material: SurfaceMaterial,
    transparency_enabled: bool,
    backdrop: Option<&GlassBackdropContext>,
    respect_text_scale: bool,
) {
    let (label, kbd) = split_tooltip_label_and_keycap(tip);
    if label.is_empty() || tip_rect.width() <= 4.0 || tip_rect.height() <= 4.0 {
        return;
    }

    let s = scale.clamp(1.0, 4.0);
    let metrics = measure_glass_tooltip(gfx, tip, s, respect_text_scale);
    let rtl = OverlayI18n::global().is_rtl();

    // 若调用方传入贴边 (0, 0) 矩形，微移 0.6px 避免 `draw_glass_panel` 进入全窗清屏模式擦掉已绘制面板
    let safe_rect = if tip_rect.left <= 0.5 && tip_rect.top <= 0.5 {
        RectF::new(
            tip_rect.left.max(0.6),
            tip_rect.top.max(0.6),
            tip_rect.right,
            tip_rect.bottom,
        )
    } else {
        tip_rect
    };

    let gp_style = GlassPanelStyle {
        overlay_style: floating_style,
        material,
        is_dark: palette.is_dark,
        shadow_scale: s,
        fast_interactive_mode: false,
    };
    draw_glass_panel(
        rt,
        safe_rect,
        8.0 * s,
        &gp_style,
        palette,
        backdrop,
        transparency_enabled,
    );

    let text_opts = TextDrawOptions {
        wrap: false,
        ellipsis: true,
        allow_rtl: true,
        respect_text_scale,
        ..Default::default()
    };

    let inner_l = safe_rect.left + metrics.pad_x;
    let inner_r = (safe_rect.right - metrics.pad_x).max(inner_l + 8.0);
    let inner_w = inner_r - inner_l;

    if let Some(kbd_str) = kbd
        && inner_w > metrics.kbd_w + metrics.kbd_gap + 12.0 * s
    {
        let kh = (18.0 * s).min(safe_rect.height() - 4.0 * s).max(14.0 * s);
        let ky = safe_rect.top + (safe_rect.height() - kh) * 0.5;

        let content_w = (metrics.label_w + metrics.kbd_gap + metrics.kbd_w).min(inner_w);
        let content_l = inner_l + (inner_w - content_w) * 0.5;
        let label_avail = (content_w - metrics.kbd_gap - metrics.kbd_w).max(8.0);

        let (label_rc, kbd_rc) = if rtl {
            let k_rc = RectF::new(content_l, ky, content_l + metrics.kbd_w, ky + kh);
            let l_rc = RectF::new(
                k_rc.right + metrics.kbd_gap,
                safe_rect.top,
                (k_rc.right + metrics.kbd_gap + label_avail + 2.0 * s).min(inner_r),
                safe_rect.bottom,
            );
            (l_rc, k_rc)
        } else {
            let l_rc = RectF::new(
                content_l,
                safe_rect.top,
                (content_l + label_avail + 2.0 * s).min(inner_r - metrics.kbd_w - metrics.kbd_gap),
                safe_rect.bottom,
            );
            let kx = (content_l + label_avail + metrics.kbd_gap).min(inner_r - metrics.kbd_w);
            let k_rc = RectF::new(kx, ky, kx + metrics.kbd_w, ky + kh);
            (l_rc, k_rc)
        };

        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            label,
            label_rc,
            palette.primary_text,
            metrics.base_font_px,
            TextWeight::Medium,
            if rtl {
                TextAlign::Trailing
            } else {
                TextAlign::Leading
            },
            TextParaAlign::Center,
            &text_opts,
        );

        // 1:1 对齐 main 快捷键键帽胶囊：深色 #373B46 / 浅色 #FFFFFF，圆角 4.5 * s，线宽 0.9 * s
        let (kbd_bg, kbd_border) = if palette.is_high_contrast {
            (palette.chip_bg, palette.panel_outer_border)
        } else if palette.is_dark {
            (
                ColorF::rgb_u8(55, 59, 70, 0.96),
                ColorF::rgba(1.0, 1.0, 1.0, 0.18),
            )
        } else {
            (
                ColorF::rgb_u8(255, 255, 255, 0.96),
                ColorF::rgb_u8(15, 23, 42, 0.12),
            )
        };
        let kbd_rr = rounded_rect(
            rect_f(kbd_rc.left, kbd_rc.top, kbd_rc.right, kbd_rc.bottom),
            4.5 * s,
        );
        unsafe {
            if let Ok(bg_br) = rt.CreateSolidColorBrush(&color_to_d2d(kbd_bg), None) {
                rt.FillRoundedRectangle(&kbd_rr, &bg_br);
            }
            if let Ok(bd_br) = rt.CreateSolidColorBrush(&color_to_d2d(kbd_border), None) {
                rt.DrawRoundedRectangle(&kbd_rr, &bd_br, (0.9 * s).max(0.9), None);
            }
        }
        let kbd_opts = TextDrawOptions {
            wrap: false,
            ellipsis: false,
            allow_rtl: false,
            respect_text_scale,
            ..Default::default()
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            kbd_str,
            kbd_rc,
            palette.primary_text,
            metrics.base_font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            &kbd_opts,
        );
    } else {
        let single_rc = RectF::new(inner_l, safe_rect.top, inner_r, safe_rect.bottom);
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            label,
            single_rc,
            palette.primary_text,
            metrics.base_font_px,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &text_opts,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_real_shortcuts_and_preserves_descriptive_parens() {
        assert_eq!(
            split_tooltip_label_and_keycap("复制贴图 (Ctrl+C)"),
            ("复制贴图", Some("Ctrl+C"))
        );
        assert_eq!(
            split_tooltip_label_and_keycap("二次标注 (E)"),
            ("二次标注", Some("E"))
        );
        assert_eq!(
            split_tooltip_label_and_keycap("贴图备注 (F2)"),
            ("贴图备注", Some("F2"))
        );
        assert_eq!(
            split_tooltip_label_and_keycap("鼠标穿透 (T / F4)"),
            ("鼠标穿透", Some("T / F4"))
        );
        assert_eq!(
            split_tooltip_label_and_keycap("关闭 (Esc / Ctrl+W)"),
            ("关闭", Some("Esc / Ctrl+W"))
        );
        assert_eq!(
            split_tooltip_label_and_keycap("缩小 (Ctrl+-)"),
            ("缩小", Some("Ctrl+-"))
        );
        assert_eq!(
            split_tooltip_label_and_keycap("放大 (Ctrl++)"),
            ("放大", Some("Ctrl++"))
        );
        assert_eq!(
            split_tooltip_label_and_keycap("原图 / 译图 0ms 切换 (Tab)"),
            ("原图 / 译图 0ms 切换", Some("Tab"))
        );
        assert_eq!(
            split_tooltip_label_and_keycap("暂停动图 (Space)"),
            ("暂停动图", Some("Space"))
        );
        assert_eq!(
            split_tooltip_label_and_keycap("上一个匹配 (Shift+F3)"),
            ("上一个匹配", Some("Shift+F3"))
        );

        // 非快捷键说明括号绝不误拆为键帽
        assert_eq!(
            split_tooltip_label_and_keycap("复制表格 (HTML + TSV)"),
            ("复制表格 (HTML + TSV)", None)
        );
        assert_eq!(
            split_tooltip_label_and_keycap("复制译图到剪贴板 (PNG + DIB)"),
            ("复制译图到剪贴板 (PNG + DIB)", None)
        );
        assert_eq!(
            split_tooltip_label_and_keycap("重置缩放 (100%)"),
            ("重置缩放 (100%)", None)
        );
        assert_eq!(
            split_tooltip_label_and_keycap("鼠标穿透 (幽灵模式)"),
            ("鼠标穿透 (幽灵模式)", None)
        );
        assert_eq!(
            split_tooltip_label_and_keycap("Click-Through (Ghost)"),
            ("Click-Through (Ghost)", None)
        );
        assert_eq!(
            split_tooltip_label_and_keycap("Extract Text (OCR)"),
            ("Extract Text (OCR)", None)
        );
    }

    #[test]
    fn tooltip_metrics_scale_monotonically_with_dpi() {
        let m100 = measure_glass_tooltip_global("复制贴图 (Ctrl+C)", 1.0, false);
        let m150 = measure_glass_tooltip_global("复制贴图 (Ctrl+C)", 1.5, false);
        let m200 = measure_glass_tooltip_global("复制贴图 (Ctrl+C)", 2.0, false);
        assert!(m100.kbd_w > 0.0 && m100.kbd_gap > 0.0);
        assert!(m150.base_font_px > m100.base_font_px);
        assert!(m200.base_font_px > m150.base_font_px);
        assert!(m150.total_w > m100.total_w && m200.total_w > m150.total_w);
        assert!(m150.total_h > m100.total_h && m200.total_h > m150.total_h);
    }
}
