//! 单一水印导出事实源 (`WatermarkRenderer`)：
//! 1. 全出口仅压印 1 次（内置 `ExportWatermarkArtifact` 防双水印护栏与统一固定时间戳，杜绝跨分钟 Hash 失配）；
//! 2. 支持 3 种模式：`ImageLogo`（透明图片 Logo 角标）、`CornerText`（微晶胶囊底衬 + DirectWrite 真字体角标）、
//!    `TiledTraceability`（全屏斜向等距平铺企业合规溯源水印，DirectWrite 真字体 + 逐像素极性自适应显影）；
//! 3. 统一配置读写 `/capture/watermarkEnabled`，自动兼容清理历史旧键 `/capture/watermark/enabled`，
//!    叠加企业组策略 `policy_forced` 强制锁定。

use serde::{Deserialize, Serialize};
use t3k_config::ConfigStore;
use t3k_graphics::{ImageBuf, PixelFormat, RectI, rgb_to_luma_u8};
use tiny_skia::{BlendMode, Color, FillRule, LineCap, LineJoin, Paint, Rect, Stroke, Transform};

use crate::constants::{CONFIG_LEGACY_WATERMARK_ENABLED, CONFIG_WATERMARK_ENABLED};
use crate::rasterizer::{
    build_rounded_rect_path, image_buf_to_pixmap, pixmap_to_image_buf, sample_region_luminance,
};
use crate::text_raster::{
    TextRasterStyle, draw_centered_text_onto_canvas, measure_text_layout, rasterize_text_alpha_tile,
};
use crate::types::{MarkupColor, TextAlign};

/// 水印渲染模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatermarkMode {
    ImageLogo = 0,
    CornerText = 1,
    #[default]
    TiledTraceability = 2,
}

/// 单点角标锚点。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatermarkAnchor {
    TopLeft = 0,
    TopRight = 1,
    BottomLeft = 2,
    #[default]
    BottomRight = 3,
    Center = 4,
    CustomFree = 5,
}

/// 水印动态环境变量上下文（支持单测与导出管线注入冻结时间戳，彻底杜绝跨分钟 Hash 失配）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatermarkContext {
    pub user: String,
    pub host: String,
    pub ip: String,
    pub date: String,
    pub time: String,
}

impl Default for WatermarkContext {
    fn default() -> Self {
        Self {
            user: std::env::var("USERNAME").unwrap_or_else(|_| "User".to_string()),
            host: std::env::var("COMPUTERNAME").unwrap_or_else(|_| "WORKSTATION".to_string()),
            ip: "127.0.0.1".to_string(),
            date: "2026-10-01".to_string(),
            time: "12:00".to_string(),
        }
    }
}

/// 水印完整配置参数。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatermarkConfig {
    pub enabled: bool,
    pub mode: WatermarkMode,
    pub image_path: String,
    pub text_template: String,
    pub anchor: WatermarkAnchor,
    pub custom_norm_x: f32,
    pub custom_norm_y: f32,
    pub scale: f32,
    pub opacity: f32,
    pub margin_ratio: f32,
    pub policy_forced: bool,
}

impl Default for WatermarkConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            mode: WatermarkMode::TiledTraceability,
            image_path: String::new(),
            text_template: "{user} - {host} - {date} {time}".to_string(),
            anchor: WatermarkAnchor::BottomRight,
            custom_norm_x: 0.88,
            custom_norm_y: 0.90,
            scale: 1.0,
            opacity: 0.14,
            margin_ratio: 0.026,
            policy_forced: false,
        }
    }
}

/// 单次导出周期防双水印守卫与单一产物封装。
#[derive(Debug, Clone)]
pub struct ExportWatermarkArtifact {
    pub image: ImageBuf,
    pub watermark_applied: bool,
    pub apply_count: u32,
    pub badge_bounds: Option<RectI>,
    pub resolved_text: String,
}

impl ExportWatermarkArtifact {
    pub fn unwatermarked(image: ImageBuf) -> Self {
        Self {
            image,
            watermark_applied: false,
            apply_count: 0,
            badge_bounds: None,
            resolved_text: String::new(),
        }
    }
}

/// 单一水印导出渲染引擎 (SSOT)。
pub struct WatermarkRenderer;

impl WatermarkRenderer {
    /// 解析动态模板占位符 `{user}`, `{host}`, `{ip}`, `{date}`, `{time}`, `{datetime}`。
    pub fn resolve_dynamic_text(template: &str, ctx: &WatermarkContext) -> String {
        let datetime = format!("{} {}", ctx.date, ctx.time);
        template
            .replace("{datetime}", &datetime)
            .replace("{user}", &ctx.user)
            .replace("{host}", &ctx.host)
            .replace("{ip}", &ctx.ip)
            .replace("{date}", &ctx.date)
            .replace("{time}", &ctx.time)
    }

    /// 读取全局静态截图水印启用开关（兼容旧键 `/capture/watermark/enabled` 并叠加 `policy_forced`）。
    pub fn is_global_enabled(config: &ConfigStore, policy_forced: bool) -> bool {
        if policy_forced {
            return true;
        }
        if config.has(CONFIG_WATERMARK_ENABLED) {
            return config.get_or(CONFIG_WATERMARK_ENABLED, false);
        }
        if config.has(CONFIG_LEGACY_WATERMARK_ENABLED) {
            let legacy = config.get_or(CONFIG_LEGACY_WATERMARK_ENABLED, false);
            let _ = config.set_value(CONFIG_WATERMARK_ENABLED, serde_json::Value::Bool(legacy));
            let _ = config.remove(CONFIG_LEGACY_WATERMARK_ENABLED);
            return legacy;
        }
        false
    }

    /// 写入全局静态截图水印启用开关（同步清理历史错键；若受企业组策略强制锁定时拒绝关闭并返回 `false`）。
    pub fn set_global_enabled(config: &ConfigStore, enabled: bool, policy_forced: bool) -> bool {
        if policy_forced && !enabled {
            return false;
        }
        let _ = config.set_value(CONFIG_WATERMARK_ENABLED, serde_json::Value::Bool(enabled));
        let _ = config.remove(CONFIG_LEGACY_WATERMARK_ENABLED);
        true
    }

    /// 计算单点角标在画布内的像素包围盒（供点击命中与拖拽布局）。
    pub fn compute_single_badge_bounds(
        canvas_w: u32,
        canvas_h: u32,
        badge_w: u32,
        badge_h: u32,
        config: &WatermarkConfig,
    ) -> RectI {
        let cw = canvas_w as i32;
        let ch = canvas_h as i32;
        let bw = (badge_w as i32).min(cw).max(1);
        let bh = (badge_h as i32).min(ch).max(1);
        let margin = ((cw.min(ch) as f32) * config.margin_ratio.clamp(0.0, 0.25))
            .round()
            .max(8.0) as i32;

        let (x, y) = match config.anchor {
            WatermarkAnchor::TopLeft => (margin, margin),
            WatermarkAnchor::TopRight => (cw - bw - margin, margin),
            WatermarkAnchor::BottomLeft => (margin, ch - bh - margin),
            WatermarkAnchor::BottomRight => (cw - bw - margin, ch - bh - margin),
            WatermarkAnchor::Center => ((cw - bw) / 2, (ch - bh) / 2),
            WatermarkAnchor::CustomFree => {
                let cx = (config.custom_norm_x.clamp(0.02, 0.98) * cw as f32).round() as i32;
                let cy = (config.custom_norm_y.clamp(0.02, 0.98) * ch as f32).round() as i32;
                (cx - bw / 2, cy - bh / 2)
            }
        };
        let clamped_x = x.clamp(0, (cw - bw).max(0));
        let clamped_y = y.clamp(0, (ch - bh).max(0));
        RectI::from_xywh(clamped_x, clamped_y, bw, bh)
    }

    /// 导出管线唯一合法入口：对 `ExportWatermarkArtifact` 最多压印 1 次水印（幂等守卫，彻底杜绝双水印）。
    pub fn apply_once_for_export(
        artifact: &mut ExportWatermarkArtifact,
        config: &WatermarkConfig,
        ctx: &WatermarkContext,
        logo_bgra: Option<&ImageBuf>,
    ) -> bool {
        if artifact.watermark_applied {
            return false;
        }
        if !config.enabled && !config.policy_forced {
            return false;
        }
        let resolved = Self::resolve_dynamic_text(&config.text_template, ctx);
        let bounds = Self::apply_in_place(&mut artifact.image, config, &resolved, logo_bgra);
        artifact.watermark_applied = true;
        artifact.apply_count += 1;
        artifact.badge_bounds = bounds;
        artifact.resolved_text = resolved;
        true
    }

    /// 在目标 `ImageBuf` 上原位压印水印，单点角标模式返回其像素包围盒。
    pub fn apply_in_place(
        target: &mut ImageBuf,
        config: &WatermarkConfig,
        resolved_text: &str,
        logo_bgra: Option<&ImageBuf>,
    ) -> Option<RectI> {
        let w = target.width();
        let h = target.height();
        if w == 0 || h == 0 {
            return None;
        }
        let opacity = config.opacity.clamp(0.04, 1.0);
        let scale = config.scale.clamp(0.35, 2.80);

        match config.mode {
            WatermarkMode::ImageLogo => {
                let loaded;
                let logo = if let Some(img) = logo_bgra {
                    img
                } else if !config.image_path.trim().is_empty() {
                    let bytes = std::fs::read(config.image_path.trim()).ok()?;
                    loaded = crate::sidecar::decode_png_bytes_to_bgra(&bytes).ok()?;
                    &loaded
                } else {
                    return None;
                };
                let target_w = ((logo.width() as f32) * scale).round().clamp(16.0, w as f32) as u32;
                let target_h = ((logo.height() as f32) * scale).round().clamp(16.0, h as f32) as u32;
                let scaled = t3k_graphics::resize_bilinear(logo, target_w, target_h)?;
                let bounds = Self::compute_single_badge_bounds(w, h, target_w, target_h, config);
                blend_logo_onto(target, &scaled, bounds.left, bounds.top, opacity);
                Some(bounds)
            }
            WatermarkMode::CornerText => {
                if resolved_text.trim().is_empty() {
                    return None;
                }
                let font_sz = (14.0 * scale).clamp(11.8, 48.0);
                let measure_style = TextRasterStyle {
                    font_size: font_sz,
                    bold: true,
                    align: TextAlign::Center,
                    ..Default::default()
                };
                let m = measure_text_layout(resolved_text, &measure_style);
                let pad_x = (font_sz * 0.72).clamp(8.0, 20.0);
                let pad_y = (font_sz * 0.42).clamp(4.0, 12.0);
                let badge_w = (m.width + pad_x * 2.0).ceil().max(32.0) as u32;
                let badge_h = (m.height + pad_y * 2.0).ceil().max(22.0) as u32;
                let bounds = Self::compute_single_badge_bounds(w, h, badge_w, badge_h, config);
                let bg_luma = sample_region_luminance(target, bounds);

                // 1:1 对齐 main:WatermarkRenderer.cpp:620-660：自适应深色微晶胶囊底衬 + 1px 玻璃高光边框防隐身
                let pill_a = ((if bg_luma >= 0.54 { 0.62 } else { 0.68 }) * opacity * 255.0)
                    .round()
                    .clamp(12.0, 255.0) as u8;
                let border_a = (0.22 * opacity * 255.0).round().clamp(6.0, 255.0) as u8;
                let rad = ((bounds.height() as f32 * 0.28).min(font_sz * 0.72)).clamp(4.0, 12.0);
                if let Some(mut pm) = image_buf_to_pixmap(target)
                    && let Some(rc) = Rect::from_ltrb(
                        bounds.left as f32 + 0.5,
                        bounds.top as f32 + 0.5,
                        bounds.right as f32 - 0.5,
                        bounds.bottom as f32 - 0.5,
                    )
                    && let Some(pill) = build_rounded_rect_path(rc, rad)
                {
                    let mut bg_p = Paint::default();
                    bg_p.set_color(Color::from_rgba8(17, 24, 41, pill_a));
                    bg_p.anti_alias = true;
                    bg_p.blend_mode = BlendMode::SourceOver;
                    pm.fill_path(&pill, &bg_p, FillRule::Winding, Transform::identity(), None);

                    let mut bd_p = Paint::default();
                    bd_p.set_color(Color::from_rgba8(255, 255, 255, border_a));
                    bd_p.anti_alias = true;
                    let stroke = Stroke {
                        width: 1.0,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Default::default()
                    };
                    pm.stroke_path(&pill, &bd_p, &stroke, Transform::identity(), None);
                    *target = pixmap_to_image_buf(&pm);
                }

                let text_a = (0.96 * opacity * 255.0).round().clamp(16.0, 255.0) as u8;
                let draw_style = TextRasterStyle {
                    font_size: font_sz,
                    bold: true,
                    align: TextAlign::Center,
                    color: MarkupColor::rgba(250, 252, 255, text_a),
                    ..Default::default()
                };
                draw_centered_text_onto_canvas(
                    target,
                    (bounds.left + bounds.right) as f32 * 0.5,
                    (bounds.top + bounds.bottom) as f32 * 0.5,
                    bounds.width() as f32,
                    bounds.height() as f32,
                    resolved_text,
                    &draw_style,
                    0.0,
                );
                Some(bounds)
            }
            WatermarkMode::TiledTraceability => {
                if resolved_text.trim().is_empty() {
                    return None;
                }
                Self::apply_tiled_traceability(target, resolved_text, scale, opacity);
                None
            }
        }
    }

    fn apply_tiled_traceability(target: &mut ImageBuf, text: &str, scale: f32, opacity: f32) {
        let w = target.width();
        let h = target.height();
        let font_sz = (13.5 * scale).clamp(11.0, 38.0);
        let style = TextRasterStyle {
            font_size: font_sz,
            bold: true,
            align: if text.contains('\n') {
                TextAlign::Left
            } else {
                TextAlign::Center
            },
            color: MarkupColor::WHITE,
            ..Default::default()
        };
        let Some((tile_w, tile_h, tile_alpha)) = rasterize_text_alpha_tile(text, &style, -24.0) else {
            return;
        };
        let m = measure_text_layout(text, &style);
        let step_x = (m.width * 1.45).max(140.0).round() as i32;
        let step_y = (m.height + font_sz * 3.8).max(86.0).round() as i32;

        // 将单瓦片斜向真字形铺满全局 Alpha 掩膜，再逐像素按底图亮度自适应黑/白极性混合
        let mut mask = vec![0u8; (w as usize) * (h as usize)];
        let wi = w as i32;
        let hi = h as i32;
        let twi = tile_w as i32;
        let thi = tile_h as i32;

        let mut row_idx = 0i32;
        let mut cy = -(hi / 4);
        while cy < hi + step_y {
            let x_shift = if (row_idx & 1) == 0 { 0 } else { step_x / 2 };
            let mut cx = -(wi / 4) + x_shift;
            while cx < wi + step_x {
                let x0 = cx - twi / 2;
                let y0 = cy - thi / 2;
                for ty in 0..thi {
                    let gy = y0 + ty;
                    if gy < 0 || gy >= hi {
                        continue;
                    }
                    let trow = (ty as usize) * (tile_w as usize);
                    let mrow = (gy as usize) * (w as usize);
                    for tx in 0..twi {
                        let gx = x0 + tx;
                        if gx < 0 || gx >= wi {
                            continue;
                        }
                        let a = tile_alpha[trow + tx as usize];
                        if a > mask[mrow + gx as usize] {
                            mask[mrow + gx as usize] = a;
                        }
                    }
                }
                cx += step_x;
            }
            cy += step_y;
            row_idx += 1;
        }

        let mut bgra = target.convert_to(PixelFormat::Bgra8Straight);
        for py in 0..h {
            let drow = bgra.row_mut(py);
            let mrow_off = (py as usize) * (w as usize);
            for px in 0..(w as usize) {
                let cov = mask[mrow_off + px];
                if cov == 0 {
                    continue;
                }
                let eff_a = (cov as f32 / 255.0) * opacity;
                let o = px * 4;
                let luma = rgb_to_luma_u8(drow[o + 2], drow[o + 1], drow[o]);
                let target_v: f32 = if luma >= 128 { 18.0 } else { 242.0 };
                for c in 0..3 {
                    let base = drow[o + c] as f32;
                    drow[o + c] = (base * (1.0 - eff_a) + target_v * eff_a)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
            }
        }
        *target = if target.format() == PixelFormat::Bgra8Straight {
            bgra
        } else {
            bgra.convert_to(target.format())
        };
    }
}

fn blend_logo_onto(dst: &mut ImageBuf, logo: &ImageBuf, left: i32, top: i32, opacity: f32) {
    let mut dst_bgra = dst.convert_to(PixelFormat::Bgra8Straight);
    let src_bgra = logo.convert_to(PixelFormat::Bgra8Straight);
    let dw = dst_bgra.width() as i32;
    let dh = dst_bgra.height() as i32;
    for ly in 0..(src_bgra.height() as i32) {
        let gy = top + ly;
        if gy < 0 || gy >= dh {
            continue;
        }
        let srow = src_bgra.row(ly as u32);
        let drow = dst_bgra.row_mut(gy as u32);
        for lx in 0..(src_bgra.width() as i32) {
            let gx = left + lx;
            if gx < 0 || gx >= dw {
                continue;
            }
            let so = (lx as usize) * 4;
            let a = (srow[so + 3] as f32 / 255.0) * opacity;
            if a <= 1e-4 {
                continue;
            }
            let doff = (gx as usize) * 4;
            let inv = 1.0 - a;
            for c in 0..3 {
                drow[doff + c] = (srow[so + c] as f32 * a + drow[doff + c] as f32 * inv)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }
    *dst = if dst.format() == PixelFormat::Bgra8Straight {
        dst_bgra
    } else {
        dst_bgra.convert_to(dst.format())
    };
}
