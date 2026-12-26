//! 截图美化套壳导出引擎 (`BeautyShell`，100% 零 OpenCV)。
//!
//! 完整实现 4 种互斥形态：
//! - `Canvas`（画布衬底）：8 套渐变调色盘 + 智能/细线/固定留白 + 同心圆角 + 柔和投影 + 1px 微晶描边；
//! - `MacOsWindow`（macOS 窗口）：28px 轻薄顶栏（红黄绿三点 + 自动采样亮度适配亮暗）+ 圆角 + 透明悬浮投影；
//! - `MinimalFrame`（极简边影）：零彩色画布 + 1px 冷灰发丝防粘连描边 + 透明柔影；
//! - `TornEdge`（撕裂边缘）：确定性多频有机纸张撕裂轮廓 + 抗锯齿裁切 + 随齿透明投影。

use std::f32::consts::PI;

use serde::{Deserialize, Serialize};
use t3k_graphics::{ImageBuf, PixelFormat, box_blur_3pass, rgb_to_luma_u8};

use crate::constants::{
    BEAUTY_MAC_SHADOW_MARGIN_BOTTOM, BEAUTY_MAC_SHADOW_MARGIN_TOP, BEAUTY_MAC_SHADOW_MARGIN_X,
    BEAUTY_MAC_TITLE_BAR_HEIGHT, BEAUTY_PADDING_AUTO, BEAUTY_THIN_LINE_PADDING_MAX,
};

/// 撕裂边缘四边方向位掩码常量。
pub const BEAUTY_TORN_NONE: u8 = 0;
pub const BEAUTY_TORN_TOP: u8 = 1 << 0;
pub const BEAUTY_TORN_BOTTOM: u8 = 1 << 1;
pub const BEAUTY_TORN_LEFT: u8 = 1 << 2;
pub const BEAUTY_TORN_RIGHT: u8 = 1 << 3;
pub const BEAUTY_TORN_ALL: u8 =
    BEAUTY_TORN_TOP | BEAUTY_TORN_BOTTOM | BEAUTY_TORN_LEFT | BEAUTY_TORN_RIGHT;

#[inline]
pub const fn normalize_beauty_torn_edges_mask(mask: u8) -> u8 {
    let valid = mask & BEAUTY_TORN_ALL;
    if valid != BEAUTY_TORN_NONE {
        valid
    } else {
        BEAUTY_TORN_BOTTOM
    }
}

/// 8 套美化外壳渐变调色盘预设。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BeautyBackgroundType {
    StudioSlate = 0,
    #[default]
    PaperChalk = 1,
    SilkMist = 2,
    MidnightGraphite = 3,
    PureMinimal = 4,
    AiryGlacier = 5,
    DuskMountains = 6,
    MistyLakeDawn = 7,
}

impl BeautyBackgroundType {
    pub fn from_key(raw: &str) -> Self {
        match raw.trim() {
            "studio_slate" | "aurora_purple" => Self::StudioSlate,
            "paper_chalk" | "sunrise_coral" => Self::PaperChalk,
            "silk_mist" | "emerald_sea" => Self::SilkMist,
            "midnight_graphite" | "obsidian_dark" => Self::MidnightGraphite,
            "pure_minimal" | "minimal_light" => Self::PureMinimal,
            "airy_glacier" => Self::AiryGlacier,
            "dusk_mountains" => Self::DuskMountains,
            "misty_lake_dawn" => Self::MistyLakeDawn,
            _ => Self::PaperChalk,
        }
    }

    pub const fn to_key(self) -> &'static str {
        match self {
            Self::StudioSlate => "aurora_purple",
            Self::PaperChalk => "sunrise_coral",
            Self::SilkMist => "emerald_sea",
            Self::MidnightGraphite => "obsidian_dark",
            Self::PureMinimal => "minimal_light",
            Self::AiryGlacier => "airy_glacier",
            Self::DuskMountains => "dusk_mountains",
            Self::MistyLakeDawn => "misty_lake_dawn",
        }
    }
}

/// 美化外壳 4 种互斥形态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BeautyShellStyle {
    #[default]
    Canvas = 0,
    MacOsWindow = 1,
    MinimalFrame = 2,
    TornEdge = 3,
}

/// macOS 顶栏主题。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BeautyMacTheme {
    #[default]
    Auto = 0,
    Light = 1,
    Dark = 2,
}

/// 三色渐变调色盘定义（RGB）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeautyPaletteSpec {
    pub c1: [u8; 3],
    pub c2: [u8; 3],
    pub c3: [u8; 3],
    pub bloom_strength: f32,
}

/// 解析 8 套预设的三色渐变调色盘 (SSOT)。
pub const fn resolve_beauty_palette_rgb(bg_type: BeautyBackgroundType) -> BeautyPaletteSpec {
    match bg_type {
        BeautyBackgroundType::StudioSlate => BeautyPaletteSpec {
            c1: [99, 102, 241],
            c2: [139, 92, 246],
            c3: [236, 72, 153],
            bloom_strength: 22.0,
        },
        BeautyBackgroundType::PaperChalk => BeautyPaletteSpec {
            c1: [251, 113, 133],
            c2: [249, 115, 22],
            c3: [250, 204, 21],
            bloom_strength: 22.0,
        },
        BeautyBackgroundType::SilkMist => BeautyPaletteSpec {
            c1: [14, 165, 233],
            c2: [20, 184, 166],
            c3: [16, 185, 129],
            bloom_strength: 20.0,
        },
        BeautyBackgroundType::MidnightGraphite => BeautyPaletteSpec {
            c1: [51, 65, 85],
            c2: [30, 41, 59],
            c3: [9, 13, 22],
            bloom_strength: 16.0,
        },
        BeautyBackgroundType::AiryGlacier => BeautyPaletteSpec {
            c1: [236, 249, 254],
            c2: [224, 243, 250],
            c3: [236, 250, 245],
            bloom_strength: 14.0,
        },
        BeautyBackgroundType::DuskMountains => BeautyPaletteSpec {
            c1: [49, 52, 115],
            c2: [128, 68, 98],
            c3: [212, 118, 72],
            bloom_strength: 18.0,
        },
        BeautyBackgroundType::MistyLakeDawn => BeautyPaletteSpec {
            c1: [125, 188, 228],
            c2: [186, 210, 212],
            c3: [76, 98, 118],
            bloom_strength: 16.0,
        },
        BeautyBackgroundType::PureMinimal => BeautyPaletteSpec {
            c1: [248, 250, 252],
            c2: [226, 232, 240],
            c3: [203, 213, 225],
            bloom_strength: 12.0,
        },
    }
}

/// 计算画布衬底有效留白像素。
pub fn resolve_effective_beauty_padding(configured_pad: i32, src_w: u32, src_h: u32) -> u32 {
    if configured_pad == BEAUTY_PADDING_AUTO {
        let short_side = src_w.min(src_h).max(1) as f32;
        let raw = (short_side * 0.065).round() as i32;
        let clamped = raw.clamp(14, 52);
        ((clamped + 1) & !1) as u32
    } else {
        configured_pad.clamp(0, 128) as u32
    }
}

/// 计算细线与常规模式下的有效内圆角与外框同心圆角。
pub fn resolve_concentric_radii(
    configured_radius: f32,
    effective_pad: u32,
    src_w: u32,
    src_h: u32,
) -> (f32, f32) {
    let max_by_size = (src_w.min(src_h).max(1) as f32) * 0.5;
    let mut inner = configured_radius.clamp(0.0, max_by_size);
    let pad = effective_pad as i32;
    if (1..=BEAUTY_THIN_LINE_PADDING_MAX).contains(&pad) && inner > 0.5 {
        inner = inner.min(pad as f32 + 6.0);
    }
    let outer = if inner <= 0.5 || effective_pad == 0 {
        0.0
    } else if pad <= BEAUTY_THIN_LINE_PADDING_MAX {
        inner + effective_pad as f32
    } else {
        (inner + (effective_pad as f32 * 0.35).min(16.0)).max(10.0)
    };
    (inner, outer)
}

/// 确定性有机纸张撕裂波形深度计算（C0 连续无毛刺，跨调用 100% 确定）。
pub fn evaluate_beauty_torn_depth(
    pos_px: f32,
    edge_len_px: f32,
    amplitude: f32,
    pitch: f32,
    edge_seed: u32,
) -> f32 {
    if amplitude <= 0.25 || pitch <= 1.0 || edge_len_px <= 2.0 {
        return 0.0;
    }
    let hash01 = |seg: i32, seed: u32| -> f32 {
        let mut h = (seg as u32).wrapping_mul(0x27d4_eb2d) ^ seed.wrapping_mul(0x1656_67b1);
        h ^= h >> 15;
        h = h.wrapping_mul(0x85eb_ca6b);
        h ^= h >> 13;
        h = h.wrapping_mul(0xc2b2_ae35);
        h ^= h >> 16;
        ((h & 0x00FF_FFFF) as f32) / (0x0100_0000u32 as f32)
    };

    let clamped = pos_px.clamp(0.0, edge_len_px);
    let scaled = clamped / pitch;
    let seg_idx = scaled.floor() as i32;
    let u = scaled - seg_idx as f32;

    let valley_l = (0.05 + 0.22 * hash01(seg_idx, edge_seed ^ 0x9E37_79B9)) * amplitude;
    let valley_r = (0.05 + 0.22 * hash01(seg_idx + 1, edge_seed ^ 0x9E37_79B9)) * amplitude;
    let peak_u = 0.36 + 0.28 * hash01(seg_idx, edge_seed ^ 0x517C_C1B7);
    let peak_depth = (0.74 + 0.24 * hash01(seg_idx, edge_seed ^ 0xA5A5_A5A5)) * amplitude;

    let (base_depth, side_progress) = if u <= peak_u {
        let sp = if peak_u > 1e-4 { u / peak_u } else { 1.0 };
        (valley_l + (peak_depth - valley_l) * sp, sp)
    } else {
        let denom = 1.0 - peak_u;
        let sp = if denom > 1e-4 { (u - peak_u) / denom } else { 1.0 };
        (peak_depth + (valley_r - peak_depth) * sp, sp)
    };
    let fiber = 0.065
        * amplitude
        * (side_progress * PI).sin()
        * (scaled * PI + (edge_seed & 0xF) as f32).sin();
    (base_depth + fiber).clamp(0.0, amplitude)
}

/// 美化外壳完整配置项。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BeautyShellOptions {
    pub enabled: bool,
    pub style: BeautyShellStyle,
    pub mac_theme: BeautyMacTheme,
    pub padding: i32,
    pub corner_radius: f32,
    pub shadow_radius: f32,
    pub shadow_opacity: f32,
    pub shadow_offset_y: i32,
    pub bg_type: BeautyBackgroundType,
    pub torn_edges_mask: u8,
    pub minimal_frame_show_shadow: bool,
    pub minimal_frame_border: bool,
}

impl Default for BeautyShellOptions {
    fn default() -> Self {
        Self {
            enabled: false,
            style: BeautyShellStyle::Canvas,
            mac_theme: BeautyMacTheme::Auto,
            padding: 48,
            corner_radius: 16.0,
            shadow_radius: 26.0,
            shadow_opacity: 0.42,
            shadow_offset_y: 10,
            bg_type: BeautyBackgroundType::PaperChalk,
            torn_edges_mask: BEAUTY_TORN_BOTTOM,
            minimal_frame_show_shadow: true,
            minimal_frame_border: true,
        }
    }
}

/// 抗锯齿圆角矩形有符号距离函数（像素中心在 `(x + 0.5, y + 0.5)`，返回内部覆盖率 `[0.0, 1.0]`）。
#[inline]
fn rounded_rect_coverage(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    if r <= 0.25 {
        return 1.0;
    }
    let rr = r.min(w * 0.5).min(h * 0.5);
    let cx = w * 0.5;
    let cy = h * 0.5;
    let qx = (x + 0.5 - cx).abs() - (cx - rr);
    let qy = (y + 0.5 - cy).abs() - (cy - rr);
    let outside = (qx.max(0.0).hypot(qy.max(0.0))) + qx.max(qy).min(0.0) - rr;
    (0.5 - outside).clamp(0.0, 1.0)
}

/// 对输入图像应用抗锯齿圆角裁切（返回直通 `Bgra8Straight`）。
pub fn apply_rounded_corners(src: &ImageBuf, radius: f32) -> ImageBuf {
    let mut out = src.convert_to(PixelFormat::Bgra8Straight);
    if radius <= 0.25 {
        return out;
    }
    let w = out.width();
    let h = out.height();
    let wf = w as f32;
    let hf = h as f32;
    for y in 0..h {
        let row = out.row_mut(y);
        for x in 0..w {
            let cov = rounded_rect_coverage(x as f32, y as f32, wf, hf, radius);
            if cov < 0.999 {
                let o = (x as usize) * 4;
                row[o + 3] = ((row[o + 3] as f32) * cov).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// 美化外壳主渲染器。
pub struct BeautyShell;

impl BeautyShell {
    /// 对输入截图应用美化套壳合成。
    pub fn apply(src: &ImageBuf, options: &BeautyShellOptions) -> Option<ImageBuf> {
        let bgra = src.convert_to(PixelFormat::Bgra8Straight);
        match options.style {
            BeautyShellStyle::Canvas => Self::render_canvas_shell(&bgra, options),
            BeautyShellStyle::MacOsWindow => Self::render_macos_window(&bgra, options),
            BeautyShellStyle::MinimalFrame => Self::render_minimal_frame(&bgra, options),
            BeautyShellStyle::TornEdge => Self::render_torn_edge(&bgra, options),
        }
    }

    fn render_canvas_shell(src: &ImageBuf, opt: &BeautyShellOptions) -> Option<ImageBuf> {
        let sw = src.width();
        let sh = src.height();
        let pad = resolve_effective_beauty_padding(opt.padding, sw, sh);
        let (inner_r, outer_r) = resolve_concentric_radii(opt.corner_radius, pad, sw, sh);
        let out_w = sw + pad * 2;
        let out_h = sh + pad * 2;

        // 1. 生成三色斜向渐变背景衬底
        let pal = resolve_beauty_palette_rgb(opt.bg_type);
        let mut canvas = ImageBuf::new_zeroed(out_w, out_h, PixelFormat::Bgra8Straight)?;
        let denom_w = (out_w.saturating_sub(1)).max(1) as f32;
        let denom_h = (out_h.saturating_sub(1)).max(1) as f32;
        for y in 0..out_h {
            let ty = y as f32 / denom_h;
            let row = canvas.row_mut(y);
            for x in 0..out_w {
                let tx = x as f32 / denom_w;
                let t = (tx * 0.62 + ty * 0.38).clamp(0.0, 1.0);
                let rgb = if t < 0.5 {
                    let k = t * 2.0;
                    [
                        pal.c1[0] as f32 * (1.0 - k) + pal.c2[0] as f32 * k,
                        pal.c1[1] as f32 * (1.0 - k) + pal.c2[1] as f32 * k,
                        pal.c1[2] as f32 * (1.0 - k) + pal.c2[2] as f32 * k,
                    ]
                } else {
                    let k = (t - 0.5) * 2.0;
                    [
                        pal.c2[0] as f32 * (1.0 - k) + pal.c3[0] as f32 * k,
                        pal.c2[1] as f32 * (1.0 - k) + pal.c3[1] as f32 * k,
                        pal.c2[2] as f32 * (1.0 - k) + pal.c3[2] as f32 * k,
                    ]
                };
                let o = (x as usize) * 4;
                row[o] = rgb[2].round().clamp(0.0, 255.0) as u8;
                row[o + 1] = rgb[1].round().clamp(0.0, 255.0) as u8;
                row[o + 2] = rgb[0].round().clamp(0.0, 255.0) as u8;
                row[o + 3] = 255;
            }
        }

        // 2. 生成柔和阴影蒙版并经 3-Pass Box Blur 扩散后叠加到底图
        if pad > 0 && opt.shadow_opacity > 0.01 && opt.shadow_radius > 0.5 {
            let shadow_scale = if (pad as i32) <= BEAUTY_THIN_LINE_PADDING_MAX {
                0.35
            } else {
                1.0
            };
            let sigma = (opt.shadow_radius * 0.42 * shadow_scale).clamp(1.5, 24.0);
            let off_y = (opt.shadow_offset_y as f32 * shadow_scale).round() as i32;
            let opacity = (opt.shadow_opacity * shadow_scale).clamp(0.0, 0.85);
            Self::composite_soft_shadow(
                &mut canvas,
                pad as i32,
                pad as i32 + off_y,
                sw,
                sh,
                inner_r,
                sigma,
                opacity,
            );
        }

        // 3. 将圆角裁切后的原图合成至中心
        let rounded_src = apply_rounded_corners(src, inner_r);
        alpha_blit(&mut canvas, &rounded_src, pad as i32, pad as i32);

        // 4. 外框同心圆角裁切
        if outer_r > 0.5 {
            canvas = apply_rounded_corners(&canvas, outer_r);
        }
        Some(canvas)
    }

    fn render_macos_window(src: &ImageBuf, opt: &BeautyShellOptions) -> Option<ImageBuf> {
        let sw = src.width();
        let sh = src.height();
        let title_h = BEAUTY_MAC_TITLE_BAR_HEIGHT as u32;
        let card_w = sw;
        let card_h = sh + title_h;

        // 判断顶栏亮暗主题
        let dark_bar = match opt.mac_theme {
            BeautyMacTheme::Dark => true,
            BeautyMacTheme::Light => false,
            BeautyMacTheme::Auto => {
                let row0 = src.row(0);
                let mut luma_sum = 0u64;
                for x in 0..(sw as usize) {
                    let o = x * 4;
                    luma_sum += rgb_to_luma_u8(row0[o + 2], row0[o + 1], row0[o]) as u64;
                }
                (luma_sum / (sw as u64).max(1)) < 128
            }
        };

        let bar_bg = if dark_bar {
            [48u8, 43, 39, 255]
        } else {
            [244u8, 241, 238, 255]
        };

        let mut card = ImageBuf::new_zeroed(card_w, card_h, PixelFormat::Bgra8Straight)?;
        for y in 0..title_h {
            let row = card.row_mut(y);
            for px in row.as_chunks_mut::<4>().0 {
                px.copy_from_slice(&bar_bg);
            }
        }
        // 绘制红/黄/绿三枚窗口控制圆点
        let dots = [
            (16.0f32, [92u8, 95, 255]),  // #FF5F5C
            (36.0f32, [46u8, 189, 255]), // #FFBD2E
            (56.0f32, [68u8, 201, 40]),  // #28C944
        ];
        let cy = (title_h as f32) * 0.5;
        let r = 6.0f32;
        for (cx, bgr) in dots {
            if cx + r >= card_w as f32 {
                break;
            }
            for y in 0..title_h {
                let row = card.row_mut(y);
                for x in ((cx - r - 1.0).max(0.0) as u32)..((cx + r + 2.0).min(card_w as f32) as u32) {
                    let d = ((x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) - r).clamp(-1.0, 1.0);
                    let cov = (0.5 - d).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        let o = (x as usize) * 4;
                        for c in 0..3 {
                            row[o + c] = (bgr[c] as f32 * cov + row[o + c] as f32 * (1.0 - cov))
                                .round()
                                .clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }
        }
        alpha_blit(&mut card, src, 0, title_h as i32);
        let rounded_card = apply_rounded_corners(&card, opt.corner_radius.max(10.0));

        let mx = BEAUTY_MAC_SHADOW_MARGIN_X as u32;
        let mt = BEAUTY_MAC_SHADOW_MARGIN_TOP as u32;
        let mb = BEAUTY_MAC_SHADOW_MARGIN_BOTTOM as u32;
        let mut out = ImageBuf::new_zeroed(card_w + mx * 2, card_h + mt + mb, PixelFormat::Bgra8Straight)?;
        Self::composite_soft_shadow(
            &mut out,
            mx as i32,
            mt as i32 + 6,
            card_w,
            card_h,
            opt.corner_radius.max(10.0),
            9.0,
            opt.shadow_opacity.clamp(0.15, 0.55),
        );
        alpha_blit(&mut out, &rounded_card, mx as i32, mt as i32);
        Some(out)
    }

    fn render_minimal_frame(src: &ImageBuf, opt: &BeautyShellOptions) -> Option<ImageBuf> {
        let sw = src.width();
        let sh = src.height();
        let (mx, mt, mb) = if opt.minimal_frame_show_shadow {
            (14u32, 10u32, 18u32)
        } else {
            (2u32, 2u32, 2u32)
        };
        let mut out = ImageBuf::new_zeroed(sw + mx * 2, sh + mt + mb, PixelFormat::Bgra8Straight)?;
        if opt.minimal_frame_show_shadow {
            Self::composite_soft_shadow(&mut out, mx as i32, mt as i32 + 4, sw, sh, opt.corner_radius, 6.5, 0.24);
        }
        let rounded = apply_rounded_corners(src, opt.corner_radius);
        alpha_blit(&mut out, &rounded, mx as i32, mt as i32);

        if opt.minimal_frame_border {
            // 叠加 1px 冷灰防粘连发丝描边 (#94A3B8 约 45% 不透明度)
            let border = [184u8, 163, 148, 128];
            let x0 = mx;
            let y0 = mt;
            let x1 = mx + sw - 1;
            let y1 = mt + sh - 1;
            for x in x0..=x1 {
                blend_pixel(&mut out, x, y0, border);
                blend_pixel(&mut out, x, y1, border);
            }
            for y in (y0 + 1)..y1 {
                blend_pixel(&mut out, x0, y, border);
                blend_pixel(&mut out, x1, y, border);
            }
        }
        Some(out)
    }

    fn render_torn_edge(src: &ImageBuf, opt: &BeautyShellOptions) -> Option<ImageBuf> {
        let sw = src.width();
        let sh = src.height();
        let mask = normalize_beauty_torn_edges_mask(opt.torn_edges_mask);
        let short_side = sw.min(sh).max(1) as f32;
        let amp = (short_side * 0.048).clamp(4.0, 6.6);
        let pitch = (amp * 2.0).clamp(9.0, 13.0);

        let mut cut = src.clone();
        for y in 0..sh {
            let row = cut.row_mut(y);
            let left_cut = if (mask & BEAUTY_TORN_LEFT) != 0 {
                evaluate_beauty_torn_depth(y as f32, sh as f32, amp, pitch, 0x31u32)
            } else {
                0.0
            };
            let right_cut = if (mask & BEAUTY_TORN_RIGHT) != 0 {
                evaluate_beauty_torn_depth(y as f32, sh as f32, amp, pitch, 0x47u32)
            } else {
                0.0
            };
            for x in 0..sw {
                let top_cut = if (mask & BEAUTY_TORN_TOP) != 0 {
                    evaluate_beauty_torn_depth(x as f32, sw as f32, amp, pitch, 0x11u32)
                } else {
                    0.0
                };
                let bottom_cut = if (mask & BEAUTY_TORN_BOTTOM) != 0 {
                    evaluate_beauty_torn_depth(x as f32, sw as f32, amp, pitch, 0x23u32)
                } else {
                    0.0
                };
                let xf = x as f32 + 0.5;
                let yf = y as f32 + 0.5;
                let dist = (xf - left_cut)
                    .min((sw as f32 - right_cut) - xf)
                    .min(yf - top_cut)
                    .min((sh as f32 - bottom_cut) - yf);
                let cov = (dist + 0.5).clamp(0.0, 1.0);
                if cov < 0.999 {
                    let o = (x as usize) * 4;
                    row[o + 3] = ((row[o + 3] as f32) * cov).round().clamp(0.0, 255.0) as u8;
                }
            }
        }

        let (mx, mt, mb) = (12u32, 8u32, 16u32);
        let mut out = ImageBuf::new_zeroed(sw + mx * 2, sh + mt + mb, PixelFormat::Bgra8Straight)?;
        Self::composite_soft_shadow(&mut out, mx as i32, mt as i32 + 4, sw, sh, 0.0, 5.0, 0.25);
        alpha_blit(&mut out, &cut, mx as i32, mt as i32);
        Some(out)
    }

    #[allow(clippy::too_many_arguments)]
    fn composite_soft_shadow(
        canvas: &mut ImageBuf,
        rect_x: i32,
        rect_y: i32,
        rect_w: u32,
        rect_h: u32,
        radius: f32,
        sigma: f32,
        opacity: f32,
    ) {
        let cw = canvas.width();
        let ch = canvas.height();
        let Some(mut mask) = ImageBuf::new_zeroed(cw, ch, PixelFormat::Gray8) else {
            return;
        };
        let rw = rect_w as f32;
        let rh = rect_h as f32;
        for ly in 0..rect_h {
            let gy = rect_y + ly as i32;
            if gy < 0 || gy >= ch as i32 {
                continue;
            }
            let row = mask.row_mut(gy as u32);
            for lx in 0..rect_w {
                let gx = rect_x + lx as i32;
                if gx < 0 || gx >= cw as i32 {
                    continue;
                }
                let cov = rounded_rect_coverage(lx as f32, ly as f32, rw, rh, radius);
                row[gx as usize] = (cov * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        let blurred = box_blur_3pass(&mask, sigma);
        for y in 0..ch {
            let mrow = blurred.row(y);
            let drow = canvas.row_mut(y);
            for (x, &mv) in mrow.iter().enumerate().take(cw as usize) {
                let sa = (mv as f32 / 255.0) * opacity;
                if sa <= 1e-4 {
                    continue;
                }
                let o = x * 4;
                let da = drow[o + 3] as f32 / 255.0;
                let out_a = sa + da * (1.0 - sa);
                if out_a <= 1e-5 {
                    continue;
                }
                let k_dst = (da * (1.0 - sa)) / out_a;
                // 柔和深曜石投影色 RGB(15, 23, 42)
                let k_src = sa / out_a;
                drow[o] = (42.0 * k_src + drow[o] as f32 * k_dst).round().clamp(0.0, 255.0) as u8;
                drow[o + 1] =
                    (23.0 * k_src + drow[o + 1] as f32 * k_dst).round().clamp(0.0, 255.0) as u8;
                drow[o + 2] =
                    (15.0 * k_src + drow[o + 2] as f32 * k_dst).round().clamp(0.0, 255.0) as u8;
                drow[o + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn alpha_blit(dst: &mut ImageBuf, src: &ImageBuf, left: i32, top: i32) {
    let dw = dst.width() as i32;
    let dh = dst.height() as i32;
    for sy in 0..(src.height() as i32) {
        let gy = top + sy;
        if gy < 0 || gy >= dh {
            continue;
        }
        let srow = src.row(sy as u32);
        let drow = dst.row_mut(gy as u32);
        for sx in 0..(src.width() as i32) {
            let gx = left + sx;
            if gx < 0 || gx >= dw {
                continue;
            }
            let so = (sx as usize) * 4;
            let sa = srow[so + 3] as f32 / 255.0;
            if sa <= 1e-5 {
                continue;
            }
            let doff = (gx as usize) * 4;
            if srow[so + 3] == 255 {
                drow[doff..doff + 4].copy_from_slice(&srow[so..so + 4]);
            } else {
                let da = drow[doff + 3] as f32 / 255.0;
                let out_a = sa + da * (1.0 - sa);
                if out_a <= 1e-5 {
                    continue;
                }
                let k_src = sa / out_a;
                let k_dst = (da * (1.0 - sa)) / out_a;
                for c in 0..3 {
                    drow[doff + c] = (srow[so + c] as f32 * k_src + drow[doff + c] as f32 * k_dst)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
                drow[doff + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

fn blend_pixel(dst: &mut ImageBuf, x: u32, y: u32, bgra: [u8; 4]) {
    if x >= dst.width() || y >= dst.height() {
        return;
    }
    let sa = bgra[3] as f32 / 255.0;
    let row = dst.row_mut(y);
    let o = (x as usize) * 4;
    let da = row[o + 3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 1e-5 {
        return;
    }
    let k_src = sa / out_a;
    let k_dst = (da * (1.0 - sa)) / out_a;
    for c in 0..3 {
        row[o + c] = (bgra[c] as f32 * k_src + row[o + c] as f32 * k_dst)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    row[o + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}
