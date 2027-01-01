//! 截图美化套壳导出引擎 (`BeautyShell`，100% 零 OpenCV，1:1 对齐 `main:BeautyShell.cpp`)。
//!
//! 完整实现 4 种互斥形态：
//! - `Canvas`（画布衬底）：8 套渐变调色盘 + 左上环境漫射光 Bloom + 智能/细线/固定留白 +
//!   细留白禁黑影/常规双层高斯投影 + 同心圆角 + 1px 顶部受光微晶玻璃内高光；
//! - `MacOsWindow`（macOS 窗口）：28px 渐变顶栏（Auto 采样顶边 6px 色温融合 + 底部 1px 分隔线 +
//!   自适应红黄绿抗锯齿交通灯）+ 尊重任意用户圆角（含 0px/8px，绝不强行 `.max(10.0)`）+
//!   透明双层悬浮投影 + 1px 外暗环/内高光；
//! - `MinimalFrame`（极简边影）：零彩色画布 + 四边亮度自适应 1px 亚像素圆角冷灰发丝描边 +
//!   深色微亮内倒角 + 透明双层柔和投影；
//! - `TornEdge`（撕裂边缘）：确定性多频有机纸张撕裂轮廓 + 欧氏梯度法向 `inv_norm` 等宽抗锯齿 +
//!   未撕裂直边圆角保留 + 真实齿廓 Alpha 掩膜双层投影 + 1px 切口外暗边与纸纤维微光。

use std::f32::consts::PI;

use serde::{Deserialize, Serialize};
use t3k_graphics::{ImageBuf, PixelFormat, RectI, box_blur_3pass, rgb_to_luma_u8};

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

/// 撕裂边缘几何规格（SSOT：供导出 `BeautyShell` 与 D2D GPU 实时预览共享）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BeautyTornGeometrySpec {
    pub mask: u8,
    pub amplitude: f32,
    pub pitch: f32,
    pub margin_left: u32,
    pub margin_right: u32,
    pub margin_top: u32,
    pub margin_bottom: u32,
}

/// 计算撕裂边缘几何参数与动态投影留边（1:1 对齐 `main:BeautyShell.h::resolveTornEdgeSpec`）。
pub fn resolve_torn_edge_spec(src_w: u32, src_h: u32, raw_mask: u8) -> BeautyTornGeometrySpec {
    let mask = normalize_beauty_torn_edges_mask(raw_mask);
    let short_side = src_w.min(src_h).max(1) as f32;
    let amplitude = (short_side * 0.048).clamp(4.0, 6.6);
    let pitch = (amplitude * 2.0).clamp(9.0, 13.0);
    let max_m = ((short_side * 0.25).round() as u32).max(4);
    let margin_left = 14u32.min(max_m);
    let margin_right = 14u32.min(max_m);
    let margin_top = 10u32.min(max_m);
    let margin_bottom = 20u32.min(max_m.max(6));
    BeautyTornGeometrySpec {
        mask,
        amplitude,
        pitch,
        margin_left,
        margin_right,
        margin_top,
        margin_bottom,
    }
}

/// 计算 macOS 窗口透明投影动态边距（小图按比例收敛防边距喧宾夺主）。
pub fn resolve_macos_shadow_margins(card_w: u32, card_h: u32) -> (u32, u32, u32) {
    let short_side = card_w.min(card_h).max(1) as f32;
    let scale = (short_side / 160.0).clamp(0.45, 1.0);
    let mx = ((BEAUTY_MAC_SHADOW_MARGIN_X as f32 * scale).round() as u32).max(6);
    let mt = ((BEAUTY_MAC_SHADOW_MARGIN_TOP as f32 * scale).round() as u32).max(4);
    let mb = ((BEAUTY_MAC_SHADOW_MARGIN_BOTTOM as f32 * scale).round() as u32).max(10);
    (mx, mt, mb)
}

/// 计算极简边影透明投影动态边距。
pub fn resolve_minimal_frame_margins(src_w: u32, src_h: u32, show_shadow: bool) -> (u32, u32, u32) {
    if !show_shadow {
        return (2, 2, 2);
    }
    let short_side = src_w.min(src_h).max(1) as f32;
    let scale = (short_side / 140.0).clamp(0.5, 1.0);
    let mx = ((16.0 * scale).round() as u32).max(6);
    let mt = ((10.0 * scale).round() as u32).max(4);
    let mb = ((20.0 * scale).round() as u32).max(8);
    (mx, mt, mb)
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

/// 圆角矩形欧氏有符号距离函数（像素中心 `(px, py)`，内部 `< 0`，外部 `> 0`）。
#[inline]
fn rounded_rect_sdf(px: f32, py: f32, w: f32, h: f32, r: f32) -> f32 {
    let rr = r.clamp(0.0, w.min(h) * 0.5);
    let hx = w * 0.5 - rr;
    let hy = h * 0.5 - rr;
    let qx = (px - w * 0.5).abs() - hx;
    let qy = (py - h * 0.5).abs() - hy;
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - rr
}

/// 抗锯齿圆角矩形覆盖率（像素中心在 `(x + 0.5, y + 0.5)`，返回 `[0.0, 1.0]`）。
#[inline]
fn rounded_rect_coverage(x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    if r <= 0.25 {
        return 1.0;
    }
    let d = rounded_rect_sdf(x + 0.5, y + 0.5, w, h, r);
    (0.5 - d).clamp(0.0, 1.0)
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

#[inline]
fn sample_bgr_pixel_zero_copy(src: &ImageBuf, x: u32, y: u32) -> [f32; 3] {
    let row = src.row(y);
    let xi = x as usize;
    match src.format() {
        PixelFormat::Bgra8Straight => {
            let o = xi * 4;
            [row[o] as f32, row[o + 1] as f32, row[o + 2] as f32]
        }
        PixelFormat::Bgra8Premul => {
            let o = xi * 4;
            let a = row[o + 3] as f32;
            if a >= 254.5 {
                [row[o] as f32, row[o + 1] as f32, row[o + 2] as f32]
            } else if a <= 0.5 {
                [0.0, 0.0, 0.0]
            } else {
                let s = 255.0 / a;
                [
                    (row[o] as f32 * s).min(255.0),
                    (row[o + 1] as f32 * s).min(255.0),
                    (row[o + 2] as f32 * s).min(255.0),
                ]
            }
        }
        PixelFormat::Bgr8 => {
            let o = xi * 3;
            [row[o] as f32, row[o + 1] as f32, row[o + 2] as f32]
        }
        PixelFormat::Gray8 => {
            let v = row[xi] as f32;
            [v, v, v]
        }
    }
}

/// 零拷贝采样图像指定子矩形顶边 6px 均值 BGR 与暗底判定（消除美壳每帧 `crop_image_buf` 拷贝）。
pub fn sample_top_edge_bgr_and_dark_in_rect(src: &ImageBuf, roi: RectI) -> ([f32; 3], bool) {
    let fallback = [246.0f32, 244.0, 242.0];
    let bw = src.width() as i32;
    let bh = src.height() as i32;
    let l = roi.left.clamp(0, bw);
    let t = roi.top.clamp(0, bh);
    let r = roi.right.clamp(l, bw);
    let b = roi.bottom.clamp(t, bh);
    let (w, h) = ((r - l) as u32, (b - t) as u32);
    if w == 0 || h == 0 {
        return (fallback, false);
    }
    let sample_rows = h.min(6);
    let step_x = (w / 64).max(1);
    let mut sum = [0.0f64; 3];
    let mut count = 0usize;
    for dy in 0..sample_rows {
        let mut dx = 0u32;
        while dx < w {
            let p = sample_bgr_pixel_zero_copy(src, l as u32 + dx, t as u32 + dy);
            sum[0] += p[0] as f64;
            sum[1] += p[1] as f64;
            sum[2] += p[2] as f64;
            count += 1;
            dx += step_x;
        }
    }
    if count == 0 {
        return (fallback, false);
    }
    let inv = 1.0 / count as f64;
    let avg = [(sum[0] * inv) as f32, (sum[1] * inv) as f32, (sum[2] * inv) as f32];
    let luma = 0.114 * avg[0] + 0.587 * avg[1] + 0.299 * avg[2];
    (avg, luma < 132.0)
}

/// 采样顶边 6px 均值 BGR 与暗底判定（驱动 macOS 自动顶栏色温融合）。
pub fn sample_top_edge_bgr_and_dark(src: &ImageBuf) -> ([f32; 3], bool) {
    sample_top_edge_bgr_and_dark_in_rect(
        src,
        RectI::new(0, 0, src.width() as i32, src.height() as i32),
    )
}

/// 零拷贝采样图像指定子矩形四边外圈亮度（驱动极简边影浅/深自适应发丝边框）。
pub fn sample_perimeter_luma_in_rect(src: &ImageBuf, roi: RectI) -> f32 {
    let bw = src.width() as i32;
    let bh = src.height() as i32;
    let l = roi.left.clamp(0, bw);
    let t = roi.top.clamp(0, bh);
    let r = roi.right.clamp(l, bw);
    let b = roi.bottom.clamp(t, bh);
    let (w, h) = ((r - l) as u32, (b - t) as u32);
    if w == 0 || h == 0 {
        return 240.0;
    }
    let band_y = h.min(4);
    let band_x = w.min(4);
    let step_x = (w / 64).max(1);
    let step_y = (h / 64).max(1);
    let mut sum = 0.0f64;
    let mut count = 0usize;
    let mut accum = |p: [f32; 3]| {
        let r_u8 = p[2].round().clamp(0.0, 255.0) as u8;
        let g_u8 = p[1].round().clamp(0.0, 255.0) as u8;
        let b_u8 = p[0].round().clamp(0.0, 255.0) as u8;
        sum += rgb_to_luma_u8(r_u8, g_u8, b_u8) as f64;
        count += 1;
    };
    for dy in 0..band_y {
        let mut dx = 0u32;
        while dx < w {
            accum(sample_bgr_pixel_zero_copy(src, l as u32 + dx, t as u32 + dy));
            accum(sample_bgr_pixel_zero_copy(src, l as u32 + dx, (b as u32 - 1) - dy));
            dx += step_x;
        }
    }
    let mut dy = band_y;
    while dy < h.saturating_sub(band_y) {
        for dx in 0..band_x {
            accum(sample_bgr_pixel_zero_copy(src, l as u32 + dx, t as u32 + dy));
            accum(sample_bgr_pixel_zero_copy(src, (r as u32 - 1) - dx, t as u32 + dy));
        }
        dy += step_y;
    }
    if count == 0 {
        240.0
    } else {
        (sum / count as f64) as f32
    }
}

/// 采样图像四边外圈亮度（驱动极简边影浅/深自适应发丝边框）。
pub fn sample_perimeter_luma(src: &ImageBuf) -> f32 {
    sample_perimeter_luma_in_rect(
        src,
        RectI::new(0, 0, src.width() as i32, src.height() as i32),
    )
}

#[inline]
fn composite_over_bgra(dst: &mut [u8], src_bgr: [f32; 3], src_alpha: f32) {
    let a = src_alpha.clamp(0.0, 1.0);
    if a <= 1e-4 {
        return;
    }
    if a >= 0.9999 {
        dst[0] = src_bgr[0].round().clamp(0.0, 255.0) as u8;
        dst[1] = src_bgr[1].round().clamp(0.0, 255.0) as u8;
        dst[2] = src_bgr[2].round().clamp(0.0, 255.0) as u8;
        dst[3] = 255;
        return;
    }
    let da = dst[3] as f32 / 255.0;
    let out_a = a + da * (1.0 - a);
    if out_a <= 1e-5 {
        return;
    }
    let k_src = a / out_a;
    let k_dst = (da * (1.0 - a)) / out_a;
    for c in 0..3 {
        dst[c] = (src_bgr[c] * k_src + dst[c] as f32 * k_dst)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

/// 将单通道轮廓掩膜平移下坠并经 3-Pass Box Blur 扩散后，按 Source-Over 合成至透明 BGRA 画布。
fn blend_mask_drop_shadow(
    canvas: &mut ImageBuf,
    shape_mask: &ImageBuf,
    radius_px: f32,
    offset_y: i32,
    opacity: f32,
    shadow_bgr: [u8; 3],
) {
    if radius_px <= 0.5 || opacity <= 0.001 {
        return;
    }
    let cw = canvas.width();
    let ch = canvas.height();
    let Some(mut shifted) = ImageBuf::new_zeroed(cw, ch, PixelFormat::Gray8) else {
        return;
    };
    for y in 0..ch {
        let sy = y as i32 - offset_y;
        if sy < 0 || sy >= ch as i32 {
            continue;
        }
        shifted
            .row_mut(y)
            .copy_from_slice(&shape_mask.row(sy as u32)[..cw as usize]);
    }
    let sigma = (radius_px * 0.56).clamp(1.0, 32.0);
    let blurred = box_blur_3pass(&shifted, sigma);
    let clamped_op = opacity.clamp(0.0, 1.0);
    let sbgr_f = [shadow_bgr[0] as f32, shadow_bgr[1] as f32, shadow_bgr[2] as f32];
    for y in 0..ch {
        let mrow = blurred.row(y);
        let drow = canvas.row_mut(y);
        for (x, &mv) in mrow.iter().enumerate().take(cw as usize) {
            if mv == 0 {
                continue;
            }
            let sa = (mv as f32 / 255.0) * clamped_op;
            composite_over_bgra(&mut drow[x * 4..x * 4 + 4], sbgr_f, sa);
        }
    }
}

fn build_rounded_rect_mask(
    cw: u32,
    ch: u32,
    rect_x: i32,
    rect_y: i32,
    rect_w: u32,
    rect_h: u32,
    radius: f32,
) -> Option<ImageBuf> {
    let mut mask = ImageBuf::new_zeroed(cw, ch, PixelFormat::Gray8)?;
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
    Some(mask)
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
        let is_thin_line = (1..=BEAUTY_THIN_LINE_PADDING_MAX).contains(&(pad as i32));

        // 1. 低饱和三色渐变底板 + 左上环境漫射光 (Mesh Bloom)
        let pal = resolve_beauty_palette_rgb(opt.bg_type);
        let mut canvas = ImageBuf::new_zeroed(out_w, out_h, PixelFormat::Bgra8Straight)?;
        let inv_w = 1.0 / (out_w.max(1) as f32);
        let inv_h = 1.0 / (out_h.max(1) as f32);
        for y in 0..out_h {
            let fy = y as f32 * inv_h;
            let row = canvas.row_mut(y);
            for x in 0..out_w {
                let fx = x as f32 * inv_w;
                let t = (fx * 0.58 + fy * 0.42).clamp(0.0, 1.0);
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
                let dist_sq = (fx - 0.18).powi(2) + (fy - 0.15).powi(2);
                let bloom = (1.0 - dist_sq * 2.2).max(0.0) * pal.bloom_strength;
                let o = (x as usize) * 4;
                row[o] = (rgb[2] + bloom).round().clamp(0.0, 255.0) as u8;
                row[o + 1] = (rgb[1] + bloom).round().clamp(0.0, 255.0) as u8;
                row[o + 2] = (rgb[0] + bloom).round().clamp(0.0, 255.0) as u8;
                row[o + 3] = 255;
            }
        }

        // 2. 双层高斯弥散投影（细线留白 1..=8px 严格禁大扩散黑影防染脏彩色细线）
        if !is_thin_line && pad > 0 && opt.shadow_radius > 0.5 && opt.shadow_opacity > 0.01 {
            let pad_scale = (pad as f32 / 36.0).clamp(0.42, 1.0);
            if let Some(mask) =
                build_rounded_rect_mask(out_w, out_h, pad as i32, pad as i32, sw, sh, inner_r)
            {
                let base_op = opt.shadow_opacity.clamp(0.0, 0.85);
                // Layer 1: Ambient 空气感弥散影
                let r1 = opt.shadow_radius * pad_scale * 1.38;
                let oy1 = ((opt.shadow_offset_y as f32 * pad_scale * 1.10).round() as i32)
                    .clamp(-(pad as i32), pad as i32);
                blend_mask_drop_shadow(&mut canvas, &mask, r1, oy1, base_op * 0.56, [24, 15, 10]);
                // Layer 2: Key 贴底接触影
                let r2 = opt.shadow_radius * pad_scale * 0.40;
                let oy2 = ((opt.shadow_offset_y as f32 * pad_scale * 0.35).round() as i32)
                    .clamp(-(pad as i32), pad as i32);
                blend_mask_drop_shadow(&mut canvas, &mask, r2, oy2, base_op * 0.44, [24, 15, 10]);
            }
        }

        // 3. 亚像素 SDF 圆角合成 + 顶部受光 1px 微晶玻璃内高光（细线模式外沿叠加 0.11 极微接触暗边）
        let wf = sw as f32;
        let hf = sh as f32;
        let pad_i = pad as i32;
        let scan_min_y = if is_thin_line { (-pad_i).max(-1) } else { 0 };
        let scan_max_y = if is_thin_line {
            (sh as i32 + pad_i).min(sh as i32 + 1)
        } else {
            sh as i32
        };
        let scan_min_x = if is_thin_line { (-pad_i).max(-1) } else { 0 };
        let scan_max_x = if is_thin_line {
            (sw as i32 + pad_i).min(sw as i32 + 1)
        } else {
            sw as i32
        };

        for y in scan_min_y..scan_max_y {
            let py = y as f32 + 0.5;
            let src_y = y.clamp(0, sh as i32 - 1) as u32;
            let srow = src.row(src_y);
            let drow = canvas.row_mut((pad_i + y) as u32);
            for x in scan_min_x..scan_max_x {
                let px = x as f32 + 0.5;
                let dist = rounded_rect_sdf(px, py, wf, hf, inner_r);
                let doff = ((pad_i + x) as usize) * 4;
                if dist <= -1.6 && x >= 0 && x < sw as i32 && y >= 0 && y < sh as i32 {
                    let so = (x as usize) * 4;
                    drow[doff..doff + 4].copy_from_slice(&[srow[so], srow[so + 1], srow[so + 2], 255]);
                } else if dist < 1.2 {
                    if is_thin_line && dist > 0.0 && dist < 1.15 {
                        let rim_a = (1.0 - (dist - 0.45).abs() * 1.4).max(0.0) * 0.11;
                        let inv_r = 1.0 - rim_a;
                        for c in 0..3 {
                            drow[doff + c] = (drow[doff + c] as f32 * inv_r).round() as u8;
                        }
                    }
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        let so = (x.clamp(0, sw as i32 - 1) as usize) * 4;
                        let mut fg = [srow[so] as f32, srow[so + 1] as f32, srow[so + 2] as f32];
                        if pad > 0 && dist > -1.5 && dist < -0.1 {
                            let ring_f = (1.0 - (dist + 0.8).abs() * 1.4).max(0.0);
                            let top_light = (1.0 - (py / hf.max(1.0)) * if is_thin_line { 0.55 } else { 0.60 })
                                .clamp(if is_thin_line { 0.45 } else { 0.40 }, 1.0);
                            let spec_a = ring_f * if is_thin_line { 0.24 } else { 0.30 } * top_light;
                            for ch in &mut fg {
                                *ch = *ch * (1.0 - spec_a) + 255.0 * spec_a;
                            }
                        }
                        let inv_c = 1.0 - cov;
                        for c in 0..3 {
                            drow[doff + c] = (fg[c] * cov + drow[doff + c] as f32 * inv_c)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                        }
                        drow[doff + 3] = 255;
                    }
                }
            }
        }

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

        // 采样顶边 6px 均值 BGR，Auto 模式下融合 15% 边缘色温
        let (edge_bgr, sampled_dark) = sample_top_edge_bgr_and_dark(src);
        let dark_bar = match opt.mac_theme {
            BeautyMacTheme::Dark => true,
            BeautyMacTheme::Light => false,
            BeautyMacTheme::Auto => sampled_dark,
        };
        let mut top_bgr = if dark_bar {
            [55.0f32, 50.0, 47.0]
        } else {
            [248.0f32, 246.0, 245.0]
        };
        let mut bot_bgr = if dark_bar {
            [43.0f32, 39.0, 36.0]
        } else {
            [238.0f32, 235.0, 233.0]
        };
        if opt.mac_theme == BeautyMacTheme::Auto {
            for c in 0..3 {
                top_bgr[c] = top_bgr[c] * 0.85 + edge_bgr[c] * 0.15;
                bot_bgr[c] = bot_bgr[c] * 0.85 + edge_bgr[c] * 0.15;
            }
        }

        let mut card = ImageBuf::new_zeroed(card_w, card_h, PixelFormat::Bgra8Straight)?;
        let denom = (title_h.saturating_sub(1)).max(1) as f32;
        for y in 0..title_h {
            let t = y as f32 / denom;
            let px = [
                (top_bgr[0] * (1.0 - t) + bot_bgr[0] * t).round().clamp(0.0, 255.0) as u8,
                (top_bgr[1] * (1.0 - t) + bot_bgr[1] * t).round().clamp(0.0, 255.0) as u8,
                (top_bgr[2] * (1.0 - t) + bot_bgr[2] * t).round().clamp(0.0, 255.0) as u8,
                255,
            ];
            let row = card.row_mut(y);
            for chunk in row.as_chunks_mut::<4>().0 {
                chunk.copy_from_slice(&px);
            }
        }

        // 标题栏底部 1px 细腻融合分隔线
        if title_h >= 2 {
            let div_row = card.row_mut(title_h - 1);
            let div_col = if dark_bar { 255.0f32 } else { 0.0f32 };
            let div_a = if dark_bar { 0.08f32 } else { 0.09f32 };
            for x in 0..(card_w as usize) {
                let o = x * 4;
                for c in 0..3 {
                    div_row[o + c] = (div_row[o + c] as f32 * (1.0 - div_a) + div_col * div_a)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
            }
        }

        // 红 / 黄 / 绿 macOS 亚像素抗锯齿交通灯（带 1px 细描边环 + 窄图紧凑模式）
        if card_w >= 44 {
            let cy = title_h as f32 * 0.5;
            let compact = card_w < 76;
            let dot_r = if compact { 4.2f32 } else { 5.6f32 };
            let start_x = if compact { 11.0f32 } else { 16.0f32 };
            let gap_x = if compact { 13.0f32 } else { 19.0f32 };
            let dots: [([f32; 3], [f32; 3]); 3] = [
                ([86.0, 95.0, 255.0], [62.0, 68.0, 224.0]),
                ([46.0, 189.0, 255.0], [35.0, 161.0, 222.0]),
                ([63.0, 201.0, 39.0], [41.0, 171.0, 26.0]),
            ];
            for (i, (fill_bgr, stroke_bgr)) in dots.into_iter().enumerate() {
                let cx = start_x + gap_x * i as f32;
                if cx + dot_r + 2.0 > card_w as f32 {
                    continue;
                }
                let x0 = (cx - dot_r - 2.0).floor().max(0.0) as u32;
                let x1 = (cx + dot_r + 2.0).ceil().min((card_w - 1) as f32) as u32;
                let y0 = (cy - dot_r - 2.0).floor().max(0.0) as u32;
                let y1 = (cy + dot_r + 2.0).ceil().min((title_h - 1) as f32) as u32;
                for y in y0..=y1 {
                    let row = card.row_mut(y);
                    for x in x0..=x1 {
                        let dist = ((x as f32 + 0.5) - cx).hypot((y as f32 + 0.5) - cy);
                        let cov = (dot_r + 0.5 - dist).clamp(0.0, 1.0);
                        if cov <= 0.0 {
                            continue;
                        }
                        let bmix = ((dist - (dot_r - 1.15)) / 1.15).clamp(0.0, 1.0);
                        let o = (x as usize) * 4;
                        let inv_c = 1.0 - cov;
                        for c in 0..3 {
                            let dc = fill_bgr[c] * (1.0 - bmix) + stroke_bgr[c] * bmix;
                            row[o + c] = (dc * cov + row[o + c] as f32 * inv_c)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                        }
                    }
                }
            }
        }

        // 拷贝原图到顶栏下方
        for y in 0..sh {
            card.row_mut(title_h + y)
                .copy_from_slice(&src.row(y)[..(sw as usize) * 4]);
        }

        // 100% 尊重用户任意圆角（含 0px / 8px，彻底移除 `.max(10.0)` 锁死！）
        let wf = card_w as f32;
        let hf = card_h as f32;
        let rf = opt.corner_radius.clamp(0.0, wf.min(hf) * 0.5);
        let (mx, mt, mb) = resolve_macos_shadow_margins(card_w, card_h);
        let out_w = card_w + mx * 2;
        let out_h = card_h + mt + mb;
        let mut out = ImageBuf::new_zeroed(out_w, out_h, PixelFormat::Bgra8Straight)?;

        // 1. 透明通道双层柔和悬浮投影 (Ambient + Key)
        if opt.shadow_radius > 0.5 && opt.shadow_opacity > 0.01
            && let Some(mask) =
                build_rounded_rect_mask(out_w, out_h, mx as i32, mt as i32, card_w, card_h, rf)
        {
            let base_op = opt.shadow_opacity.clamp(0.0, 0.85);
            blend_mask_drop_shadow(
                &mut out,
                &mask,
                (mx as f32 * 0.85).min(18.0),
                (mb as i32 / 2).min(10),
                base_op * 0.62,
                [18, 12, 8],
            );
            blend_mask_drop_shadow(
                &mut out,
                &mask,
                (mx as f32 * 0.35).min(7.0),
                (mb as i32 / 5).min(3),
                base_op * 0.48,
                [18, 12, 8],
            );
        }

        // 2. 亚像素 SDF 窗口圆角合成 + 1px 外沿柔和暗环 + 1px 内沿微晶高光倒角
        let spec_peak = if dark_bar { 0.22f32 } else { 0.42f32 };
        let rim_col = [24.0f32, 20.0, 16.0];
        for y in 0..card_h {
            let srow = card.row(y);
            let drow = out.row_mut(mt + y);
            let py = y as f32 + 0.5;
            for x in 0..card_w {
                let px = x as f32 + 0.5;
                let dist = rounded_rect_sdf(px, py, wf, hf, rf);
                let doff = ((mx + x) as usize) * 4;
                let so = (x as usize) * 4;
                if dist <= -1.6 {
                    drow[doff..doff + 4].copy_from_slice(&[srow[so], srow[so + 1], srow[so + 2], 255]);
                } else if dist < 1.2 {
                    if dist > -0.35 && dist < 0.85 {
                        let rim_a = (1.0 - (dist - 0.25).abs() * 1.65).max(0.0) * 0.22;
                        composite_over_bgra(&mut drow[doff..doff + 4], rim_col, rim_a);
                    }
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        let mut fg = [srow[so] as f32, srow[so + 1] as f32, srow[so + 2] as f32];
                        if dist > -1.6 && dist < -0.1 {
                            let ring_f = (1.0 - (dist + 0.8).abs() * 1.35).max(0.0);
                            let top_light = (1.0 - (py / hf.max(1.0)) * 0.55).clamp(0.45, 1.0);
                            let spec_a = ring_f * spec_peak * top_light;
                            for ch in &mut fg {
                                *ch = *ch * (1.0 - spec_a) + 255.0 * spec_a;
                            }
                        }
                        composite_over_bgra(&mut drow[doff..doff + 4], fg, cov);
                    }
                }
            }
        }
        Some(out)
    }

    fn render_minimal_frame(src: &ImageBuf, opt: &BeautyShellOptions) -> Option<ImageBuf> {
        let sw = src.width();
        let sh = src.height();
        let (mx, mt, mb) = resolve_minimal_frame_margins(sw, sh, opt.minimal_frame_show_shadow);
        let out_w = sw + mx * 2;
        let out_h = sh + mt + mb;
        let mut out = ImageBuf::new_zeroed(out_w, out_h, PixelFormat::Bgra8Straight)?;

        let wf = sw as f32;
        let hf = sh as f32;
        let rf = opt.corner_radius.clamp(0.0, wf.min(hf) * 0.5);

        // 1. 柔和克制双层透明悬浮投影 (Ambient + Key)
        if opt.minimal_frame_show_shadow && opt.shadow_radius > 0.5 && opt.shadow_opacity > 0.01
            && let Some(mask) =
                build_rounded_rect_mask(out_w, out_h, mx as i32, mt as i32, sw, sh, rf)
        {
            let base_op = opt.shadow_opacity.clamp(0.0, 0.85);
            blend_mask_drop_shadow(
                &mut out,
                &mask,
                (mx as f32 * 0.78).min(13.0),
                (mb as i32 / 2).min(7),
                base_op * 0.36,
                [26, 17, 11],
            );
            blend_mask_drop_shadow(
                &mut out,
                &mask,
                (mx as f32 * 0.30).min(4.5),
                (mb as i32 / 6).min(2),
                base_op * 0.28,
                [26, 17, 11],
            );
        }

        // 2. 亚像素 SDF 圆角裁切 + 亮暗自适应 1px 圆角轮廓发丝描边（彻底告别直角外框穿帮！）
        let edge_luma = sample_perimeter_luma(src);
        let is_light = edge_luma >= 145.0;
        let outer_rim_bgr = [42.0f32, 23.0, 15.0];
        let outer_rim_peak = if is_light { 0.18f32 } else { 0.24f32 };
        let inner_spec_peak = if is_light { 0.0f32 } else { 0.22f32 };

        let mx_i = mx as i32;
        let mt_i = mt as i32;
        let scan_min_y = (-mt_i).max(-2);
        let scan_max_y = (sh as i32 + mb as i32).min(sh as i32 + 2);
        let scan_min_x = (-mx_i).max(-2);
        let scan_max_x = (sw as i32 + mx_i).min(sw as i32 + 2);

        for y in scan_min_y..scan_max_y {
            let py = y as f32 + 0.5;
            let src_y = y.clamp(0, sh as i32 - 1) as u32;
            let srow = src.row(src_y);
            let drow = out.row_mut((mt_i + y) as u32);
            for x in scan_min_x..scan_max_x {
                let px = x as f32 + 0.5;
                let dist = rounded_rect_sdf(px, py, wf, hf, rf);
                let doff = ((mx_i + x) as usize) * 4;
                if dist <= -1.6 && x >= 0 && x < sw as i32 && y >= 0 && y < sh as i32 {
                    let so = (x as usize) * 4;
                    drow[doff..doff + 4].copy_from_slice(&[srow[so], srow[so + 1], srow[so + 2], 255]);
                    continue;
                }
                if dist >= 1.35 {
                    continue;
                }
                if opt.minimal_frame_border && dist > -0.35 && dist < 1.25 {
                    let rim_f = (1.0 - (dist - 0.45).abs() * 1.25).max(0.0);
                    composite_over_bgra(&mut drow[doff..doff + 4], outer_rim_bgr, rim_f * outer_rim_peak);
                }
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let so = (x.clamp(0, sw as i32 - 1) as usize) * 4;
                    let mut fg = [srow[so] as f32, srow[so + 1] as f32, srow[so + 2] as f32];
                    if opt.minimal_frame_border && inner_spec_peak > 0.0 && dist > -1.55 && dist < -0.1
                    {
                        let ring_f = (1.0 - (dist + 0.8).abs() * 1.35).max(0.0);
                        let top_light = (1.0 - (py / hf.max(1.0)) * 0.50).clamp(0.50, 1.0);
                        let spec_a = ring_f * inner_spec_peak * top_light;
                        for ch in &mut fg {
                            *ch = *ch * (1.0 - spec_a) + 255.0 * spec_a;
                        }
                    }
                    composite_over_bgra(&mut drow[doff..doff + 4], fg, cov);
                }
            }
        }
        Some(out)
    }

    fn render_torn_edge(src: &ImageBuf, opt: &BeautyShellOptions) -> Option<ImageBuf> {
        let sw = src.width();
        let sh = src.height();
        let spec = resolve_torn_edge_spec(sw, sh, opt.torn_edges_mask);
        let out_w = sw + spec.margin_left + spec.margin_right;
        let out_h = sh + spec.margin_top + spec.margin_bottom;
        let mut out = ImageBuf::new_zeroed(out_w, out_h, PixelFormat::Bgra8Straight)?;

        let wf = sw as f32;
        let hf = sh as f32;
        let torn_t = (spec.mask & BEAUTY_TORN_TOP) != 0;
        let torn_b = (spec.mask & BEAUTY_TORN_BOTTOM) != 0;
        let torn_l = (spec.mask & BEAUTY_TORN_LEFT) != 0;
        let torn_r = (spec.mask & BEAUTY_TORN_RIGHT) != 0;

        // 1. 预计算四边撕裂深度与欧氏梯度法向缩放因子 inv_norm（保证斜齿等宽亚像素抗锯齿）
        let pad_x = sw as usize + 4;
        let pad_y = sh as usize + 4;
        let mut top_cut = vec![0.0f32; pad_x];
        let mut bot_cut = vec![0.0f32; pad_x];
        let mut top_inv = vec![1.0f32; pad_x];
        let mut bot_inv = vec![1.0f32; pad_x];
        let mut left_cut = vec![0.0f32; pad_y];
        let mut right_cut = vec![0.0f32; pad_y];
        let mut left_inv = vec![1.0f32; pad_y];
        let mut right_inv = vec![1.0f32; pad_y];

        let fill_edge = |cut: &mut [f32], inv: &mut [f32], len_f: f32, seed: u32| {
            for (i, c) in cut.iter_mut().enumerate() {
                let pos = (i as i32 - 2) as f32 + 0.5;
                *c = evaluate_beauty_torn_depth(pos, len_f, spec.amplitude, spec.pitch, seed);
            }
            let n = cut.len();
            for i in 0..n {
                let dl = cut[i.saturating_sub(1)];
                let dr = cut[(i + 1).min(n - 1)];
                inv[i] = 1.0 / 1.0f32.hypot((dr - dl) * 0.5);
            }
        };
        if torn_t {
            fill_edge(&mut top_cut, &mut top_inv, wf, 101);
        }
        if torn_b {
            fill_edge(&mut bot_cut, &mut bot_inv, wf, 202);
        }
        if torn_l {
            fill_edge(&mut left_cut, &mut left_inv, hf, 303);
        }
        if torn_r {
            fill_edge(&mut right_cut, &mut right_inv, hf, 404);
        }

        // 未撕裂相邻直边保留圆角
        let straight_r = opt.corner_radius.clamp(0.0, wf.min(hf) * 0.35);
        let round_lt = !torn_t && !torn_l && straight_r > 0.5;
        let round_rt = !torn_t && !torn_r && straight_r > 0.5;
        let round_lb = !torn_b && !torn_l && straight_r > 0.5;
        let round_rb = !torn_b && !torn_r && straight_r > 0.5;

        // 2. 构建真实撕裂齿廓欧氏距离场 + 真实 Alpha 掩膜 shape_mask
        let ml = spec.margin_left as i32;
        let mt = spec.margin_top as i32;
        let scan_min_y = (-mt).max(-2);
        let scan_max_y = (sh as i32 + spec.margin_bottom as i32).min(sh as i32 + 2);
        let scan_min_x = (-ml).max(-2);
        let scan_max_x = (sw as i32 + spec.margin_right as i32).min(sw as i32 + 2);
        let grid_w = (scan_max_x - scan_min_x).max(1) as usize;
        let grid_h = (scan_max_y - scan_min_y).max(1) as usize;

        let mut dist_grid = vec![10.0f32; grid_w * grid_h];
        let mut torn_flag = vec![0u8; grid_w * grid_h];
        let mut shape_mask = ImageBuf::new_zeroed(out_w, out_h, PixelFormat::Gray8)?;

        for y in scan_min_y..scan_max_y {
            let py = y as f32 + 0.5;
            let yi = (y + 2).clamp(0, pad_y as i32 - 1) as usize;
            let (lc, li, rc, ri) = (left_cut[yi], left_inv[yi], right_cut[yi], right_inv[yi]);
            let mrow = shape_mask.row_mut((mt + y) as u32);
            let rbase = ((y - scan_min_y) as usize) * grid_w;
            for x in scan_min_x..scan_max_x {
                let px = x as f32 + 0.5;
                let xi = (x + 2).clamp(0, pad_x as i32 - 1) as usize;

                let d_top = (top_cut[xi] - py) * top_inv[xi];
                let d_bot = (py - (hf - bot_cut[xi])) * bot_inv[xi];
                let d_left = (lc - px) * li;
                let d_right = (px - (wf - rc)) * ri;

                let mut d = d_top;
                let mut near_torn = torn_t;
                if d_bot > d {
                    d = d_bot;
                    near_torn = torn_b;
                }
                if d_left > d {
                    d = d_left;
                    near_torn = torn_l;
                }
                if d_right > d {
                    d = d_right;
                    near_torn = torn_r;
                }

                if round_lt && px < straight_r && py < straight_r {
                    let cd = (straight_r - px).hypot(straight_r - py) - straight_r;
                    if cd > d {
                        d = cd;
                        near_torn = false;
                    }
                }
                if round_rt && px > wf - straight_r && py < straight_r {
                    let cd = (px - (wf - straight_r)).hypot(straight_r - py) - straight_r;
                    if cd > d {
                        d = cd;
                        near_torn = false;
                    }
                }
                if round_lb && px < straight_r && py > hf - straight_r {
                    let cd = (straight_r - px).hypot(py - (hf - straight_r)) - straight_r;
                    if cd > d {
                        d = cd;
                        near_torn = false;
                    }
                }
                if round_rb && px > wf - straight_r && py > hf - straight_r {
                    let cd = (px - (wf - straight_r)).hypot(py - (hf - straight_r)) - straight_r;
                    if cd > d {
                        d = cd;
                        near_torn = false;
                    }
                }

                let cell = rbase + (x - scan_min_x) as usize;
                dist_grid[cell] = d;
                torn_flag[cell] = u8::from(near_torn);
                let cov = (0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    mrow[(ml + x) as usize] = (cov * 255.0).round() as u8;
                }
            }
        }

        // 3. 对真实撕裂齿廓 Alpha 掩膜投射双层柔和下坠阴影（彻底告别直角假黑影！）
        if opt.shadow_radius > 0.5 && opt.shadow_opacity > 0.01 {
            let base_op = opt.shadow_opacity.clamp(0.0, 0.85);
            blend_mask_drop_shadow(
                &mut out,
                &shape_mask,
                (spec.margin_left as f32 * 0.78).min(12.0),
                (spec.margin_bottom as i32 / 2).min(7),
                base_op * 0.46,
                [24, 16, 11],
            );
            blend_mask_drop_shadow(
                &mut out,
                &shape_mask,
                (spec.margin_left as f32 * 0.30).min(4.5),
                (spec.margin_bottom as i32 / 5).min(2),
                base_op * 0.34,
                [24, 16, 11],
            );
        }

        // 4. 亚像素撕裂裁切合成 + 1px 切口外暗边 + 纸张纤维截面微光
        let cut_rim_bgr = [42.0f32, 23.0, 15.0];
        for y in scan_min_y..scan_max_y {
            let src_y = y.clamp(0, sh as i32 - 1) as u32;
            let srow = src.row(src_y);
            let drow = out.row_mut((mt + y) as u32);
            let rbase = ((y - scan_min_y) as usize) * grid_w;
            for x in scan_min_x..scan_max_x {
                let cell = rbase + (x - scan_min_x) as usize;
                let dist = dist_grid[cell];
                let doff = ((ml + x) as usize) * 4;
                if dist <= -1.6 && x >= 0 && x < sw as i32 && y >= 0 && y < sh as i32 {
                    let so = (x as usize) * 4;
                    drow[doff..doff + 4].copy_from_slice(&[srow[so], srow[so + 1], srow[so + 2], 255]);
                    continue;
                }
                if dist >= 1.35 {
                    continue;
                }
                let is_torn = torn_flag[cell] != 0;
                if dist > -0.35 && dist < 1.25 {
                    let rim_peak = if is_torn { 0.20f32 } else { 0.16f32 };
                    let rim_f = (1.0 - (dist - 0.45).abs() * 1.25).max(0.0);
                    composite_over_bgra(&mut drow[doff..doff + 4], cut_rim_bgr, rim_f * rim_peak);
                }
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let so = (x.clamp(0, sw as i32 - 1) as usize) * 4;
                    let mut fg = [srow[so] as f32, srow[so + 1] as f32, srow[so + 2] as f32];
                    if is_torn && dist > -1.45 && dist < -0.05 {
                        let fiber_f = (1.0 - (dist + 0.72).abs() * 1.45).max(0.0);
                        let fiber_a = fiber_f * 0.34;
                        fg[0] = fg[0] * (1.0 - fiber_a) + 250.0 * fiber_a;
                        fg[1] = fg[1] * (1.0 - fiber_a) + 252.0 * fiber_a;
                        fg[2] = fg[2] * (1.0 - fiber_a) + 255.0 * fiber_a;
                    }
                    composite_over_bgra(&mut drow[doff..doff + 4], fg, cov);
                }
            }
        }
        Some(out)
    }
}
