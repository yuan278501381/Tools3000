//! Per-Monitor ICC / HDR / ACM 色彩管线、`CaptureDisplayPaletteCache` 与纯 Rust HDR 色调映射。
//!
//! 整合三大历史核心模块：
//! 1. 完整收编 `src/color/display.rs`：ICC v2/v4 解析器、6 重 Fail-Closed 合法性守卫、
//!    Windows CCD (ACM/HDR) 探针与标准 sRGB 零开销直通快路径；
//! 2. 封装 `CaptureDisplayPalette`：4 槽每显示器 UI 调色板缓存（仅映射 UI RGB 角色，
//!    严格保持 Alpha 与截屏内容像素不被二次改色）；
//! 3. 子模块 `hdr_tonemap`：完整收编 `#516` FP16 scRGB / PQ10 -> 1:1 SDR 线性 + MaxRGB 高光滚降。

pub mod hdr_tonemap;
pub use hdr_tonemap::{
    DEFAULT_SDR_WHITE_NITS, HdrToneMap, SCRGB_REFERENCE_WHITE_NITS, f32_to_half_float,
    half_float_to_f32, pq10_decode_nits_lut,
};

use std::sync::OnceLock;

use crate::palette::ThemePalette;

// ── sRGB D50-adapted ICC 标准原色矩阵 (Bradford D65 -> D50) ───────────────────
const SRGB_TO_XYZ_D50: [[f64; 3]; 3] = [
    [0.4360747, 0.3850649, 0.1430804],
    [0.2225045, 0.7168786, 0.0606169],
    [0.0139322, 0.0971045, 0.7141733],
];

/// ICC TRC 传输曲线（兼容 ICC v2 `curv` 与 ICC v4 `para` funcType 0..4）。
#[derive(Debug, Clone)]
pub enum IccTrc {
    Srgb,
    Gamma(f64),
    Parametric {
        func_type: u16,
        g: f64,
        a: f64,
        b: f64,
        c: f64,
        d: f64,
        e: f64,
        f: f64,
    },
    Lut(Vec<f32>),
}

impl IccTrc {
    #[inline]
    pub fn eval_forward(&self, x: f64) -> f64 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Self::Srgb => srgb_to_linear_f64(x),
            Self::Gamma(g) => x.powf(*g),
            Self::Parametric {
                func_type,
                g,
                a,
                b,
                c,
                d,
                e,
                f,
            } => {
                let y = match *func_type {
                    0 => x.powf(*g),
                    1 => {
                        let threshold = if *a != 0.0 { -*b / *a } else { 0.0 };
                        if x >= threshold {
                            (*a * x + *b).max(0.0).powf(*g)
                        } else {
                            0.0
                        }
                    }
                    2 => {
                        let threshold = if *a != 0.0 { -*b / *a } else { 0.0 };
                        if x >= threshold {
                            (*a * x + *b).max(0.0).powf(*g) + *c
                        } else {
                            *c
                        }
                    }
                    3 => {
                        if x >= *d {
                            (*a * x + *b).max(0.0).powf(*g)
                        } else {
                            *c * x
                        }
                    }
                    4 => {
                        if x >= *d {
                            (*a * x + *b).max(0.0).powf(*g) + *e
                        } else {
                            *c * x + *f
                        }
                    }
                    _ => srgb_to_linear_f64(x),
                };
                y.clamp(0.0, 1.0)
            }
            Self::Lut(tbl) => {
                if tbl.is_empty() {
                    return x;
                }
                if tbl.len() == 1 {
                    return x.powf((tbl[0] as f64).clamp(1.0, 4.0));
                }
                let scaled = x * ((tbl.len() - 1) as f64);
                let idx = (scaled.floor() as usize).min(tbl.len() - 2);
                let frac = scaled - (idx as f64);
                let y0 = tbl[idx] as f64;
                let y1 = tbl[idx + 1] as f64;
                (y0 + (y1 - y0) * frac).clamp(0.0, 1.0)
            }
        }
    }

    #[inline]
    pub fn eval_inverse(&self, y: f64) -> f64 {
        let y = y.clamp(0.0, 1.0);
        if y <= 0.0 {
            return 0.0;
        }
        if y >= 1.0 {
            return 1.0;
        }
        match self {
            Self::Srgb => linear_to_srgb_f64(y),
            Self::Gamma(g) => y.powf(1.0 / *g).clamp(0.0, 1.0),
            Self::Parametric { .. } => {
                let mut lo = 0.0_f64;
                let mut hi = 1.0_f64;
                for _ in 0..14 {
                    let mid = 0.5 * (lo + hi);
                    if self.eval_forward(mid) < y {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                0.5 * (lo + hi)
            }
            Self::Lut(tbl) => {
                if tbl.len() < 2 {
                    return linear_to_srgb_f64(y);
                }
                let yf = y as f32;
                let mut lo = 0usize;
                let mut hi = tbl.len() - 1;
                while lo + 1 < hi {
                    let mid = (lo + hi) / 2;
                    if tbl[mid] < yf {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let y0 = tbl[lo] as f64;
                let y1 = tbl[hi] as f64;
                let denom = (y1 - y0).max(1e-7);
                let frac = ((y - y0) / denom).clamp(0.0, 1.0);
                ((lo as f64 + frac) / ((tbl.len() - 1) as f64)).clamp(0.0, 1.0)
            }
        }
    }

    fn is_close_to_srgb(&self) -> bool {
        [0.1, 0.25, 0.5, 0.75, 0.9]
            .iter()
            .all(|&x| (self.eval_forward(x) - srgb_to_linear_f64(x)).abs() < 0.025)
    }
}

/// 单个显示器的完整色彩变换状态。
#[derive(Debug, Clone)]
pub struct DisplayColorTransform {
    /// `true` 表示 1:1 零损耗直通（标准 sRGB / ACM / HDR / VM / 异常 ICC 安全回退）。
    pub is_identity: bool,
    pub srgb_to_monitor_linear: [[f64; 3]; 3],
    pub trc_r: IccTrc,
    pub trc_g: IccTrc,
    pub trc_b: IccTrc,
    pub reason: String,
}

impl DisplayColorTransform {
    pub fn identity(reason: impl Into<String>) -> Self {
        Self {
            is_identity: true,
            srgb_to_monitor_linear: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            trc_r: IccTrc::Srgb,
            trc_g: IccTrc::Srgb,
            trc_b: IccTrc::Srgb,
            reason: reason.into(),
        }
    }

    #[inline]
    pub fn map_srgb_u8(&self, r: u8, g: u8, b: u8) -> (u8, u8, u8) {
        if self.is_identity {
            return (r, g, b);
        }
        let lr = srgb_u8_to_linear(r);
        let lg = srgb_u8_to_linear(g);
        let lb = srgb_u8_to_linear(b);
        let m = &self.srgb_to_monitor_linear;
        let mr = (m[0][0] * lr + m[0][1] * lg + m[0][2] * lb).clamp(0.0, 1.0);
        let mg = (m[1][0] * lr + m[1][1] * lg + m[1][2] * lb).clamp(0.0, 1.0);
        let mb = (m[2][0] * lr + m[2][1] * lg + m[2][2] * lb).clamp(0.0, 1.0);
        (
            (self.trc_r.eval_inverse(mr) * 255.0).round().clamp(0.0, 255.0) as u8,
            (self.trc_g.eval_inverse(mg) * 255.0).round().clamp(0.0, 255.0) as u8,
            (self.trc_b.eval_inverse(mb) * 255.0).round().clamp(0.0, 255.0) as u8,
        )
    }

    #[inline]
    pub fn map_srgb_rgb24(&self, hex: u32) -> u32 {
        if self.is_identity {
            return hex & 0x00FF_FFFF;
        }
        let (r, g, b) = self.map_srgb_u8(
            ((hex >> 16) & 0xFF) as u8,
            ((hex >> 8) & 0xFF) as u8,
            (hex & 0xFF) as u8,
        );
        ((r as u32) << 16) | ((g as u32) << 8) | (b as u32)
    }

    #[inline]
    pub fn map_srgb_f32(&self, r: f32, g: f32, b: f32) -> (f32, f32, f32) {
        if self.is_identity {
            return (r, g, b);
        }
        let lr = srgb_to_linear_f64(r.clamp(0.0, 1.0) as f64);
        let lg = srgb_to_linear_f64(g.clamp(0.0, 1.0) as f64);
        let lb = srgb_to_linear_f64(b.clamp(0.0, 1.0) as f64);
        let m = &self.srgb_to_monitor_linear;
        let mr = (m[0][0] * lr + m[0][1] * lg + m[0][2] * lb).clamp(0.0, 1.0);
        let mg = (m[1][0] * lr + m[1][1] * lg + m[1][2] * lb).clamp(0.0, 1.0);
        let mb = (m[2][0] * lr + m[2][1] * lg + m[2][2] * lb).clamp(0.0, 1.0);
        (
            self.trc_r.eval_inverse(mr) as f32,
            self.trc_g.eval_inverse(mg) as f32,
            self.trc_b.eval_inverse(mb) as f32,
        )
    }

    /// 将整套 `ThemePalette` 的 UI 语义 RGB 槽位映射至目标显示器色域（严格保持 Alpha 与高对比度原色不变）。
    pub fn map_theme_palette(&self, mut palette: ThemePalette) -> ThemePalette {
        if self.is_identity || palette.is_high_contrast {
            return palette;
        }
        for slot in palette.ui_color_slots_mut() {
            let (nr, ng, nb) = self.map_srgb_f32(slot.r, slot.g, slot.b);
            slot.r = nr;
            slot.g = ng;
            slot.b = nb;
        }
        let (gr, gg, gb) = self.map_srgb_f32(
            palette.grip_dot_hover.r,
            palette.grip_dot_hover.g,
            palette.grip_dot_hover.b,
        );
        palette.grip_dot_hover.r = gr;
        palette.grip_dot_hover.g = gg;
        palette.grip_dot_hover.b = gb;
        palette.panel_outer_border = palette.panel_border;
        palette
    }
}

#[inline]
fn srgb_to_linear_f64(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb_f64(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    if x <= 0.0031308 {
        12.92 * x
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

#[inline]
fn srgb_u8_to_linear(v: u8) -> f64 {
    static LUT: OnceLock<[f64; 256]> = OnceLock::new();
    let table = LUT.get_or_init(|| {
        let mut arr = [0.0_f64; 256];
        for (i, slot) in arr.iter_mut().enumerate() {
            *slot = srgb_to_linear_f64((i as f64) / 255.0);
        }
        arr
    });
    table[v as usize]
}

// ── 纯 Rust ICC v2 / v4 解析器 + 6 重 Fail-Closed 合法性守卫 ─────────────────

#[inline]
fn read_u16_be(bytes: &[u8], off: usize) -> Option<u16> {
    let s = bytes.get(off..off + 2)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

#[inline]
fn read_u32_be(bytes: &[u8], off: usize) -> Option<u32> {
    let s = bytes.get(off..off + 4)?;
    Some(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
}

#[inline]
fn read_s15f16_be(bytes: &[u8], off: usize) -> Option<f64> {
    let s = bytes.get(off..off + 4)?;
    Some((i32::from_be_bytes([s[0], s[1], s[2], s[3]]) as f64) / 65536.0)
}

fn parse_xyz_tag(bytes: &[u8], off: usize, len: usize) -> Option<[f64; 3]> {
    if len < 20 || off.checked_add(len)? > bytes.len() || bytes.get(off..off + 4)? != b"XYZ " {
        return None;
    }
    let x = read_s15f16_be(bytes, off + 8)?;
    let y = read_s15f16_be(bytes, off + 12)?;
    let z = read_s15f16_be(bytes, off + 16)?;
    if !x.is_finite() || !y.is_finite() || !z.is_finite() {
        return None;
    }
    if !(-0.1..=2.0).contains(&x) || !(-0.1..=2.0).contains(&y) || !(-0.1..=2.0).contains(&z) {
        return None;
    }
    Some([x, y, z])
}

fn parse_trc_tag(bytes: &[u8], off: usize, len: usize) -> Option<IccTrc> {
    if len < 12 || off.checked_add(len)? > bytes.len() {
        return None;
    }
    match bytes.get(off..off + 4)? {
        b"curv" => {
            let count = read_u32_be(bytes, off + 8)? as usize;
            if count == 0 {
                return Some(IccTrc::Gamma(1.0));
            }
            if count == 1 {
                if len < 14 {
                    return None;
                }
                let gamma = (read_u16_be(bytes, off + 12)? as f64) / 256.0;
                return (1.0..=4.0).contains(&gamma).then_some(IccTrc::Gamma(gamma));
            }
            if count > 65536 || len < 12 + count * 2 {
                return None;
            }
            let mut tbl = Vec::with_capacity(count);
            let mut prev = -0.01_f32;
            for i in 0..count {
                let v = (read_u16_be(bytes, off + 12 + i * 2)? as f32) / 65535.0;
                if v + 0.02 < prev {
                    return None;
                }
                prev = prev.max(v);
                tbl.push(v);
            }
            if tbl.first().copied().unwrap_or(1.0) > 0.15
                || tbl.last().copied().unwrap_or(0.0) < 0.85
            {
                return None;
            }
            Some(IccTrc::Lut(tbl))
        }
        b"para" => {
            let func_type = read_u16_be(bytes, off + 8)?;
            let needed = match func_type {
                0 => 1usize,
                1 => 3,
                2 => 4,
                3 => 5,
                4 => 7,
                _ => return None,
            };
            if len < 12 + needed * 4 {
                return None;
            }
            let mut p = [0.0_f64; 7];
            for (i, slot) in p.iter_mut().take(needed).enumerate() {
                let val = read_s15f16_be(bytes, off + 12 + i * 4)?;
                if !val.is_finite() {
                    return None;
                }
                *slot = val;
            }
            if !(1.0..=4.0).contains(&p[0]) {
                return None;
            }
            if func_type == 0 {
                return Some(IccTrc::Gamma(p[0]));
            }
            let trc = IccTrc::Parametric {
                func_type,
                g: p[0],
                a: p[1],
                b: p[2],
                c: p[3],
                d: p[4],
                e: p[5],
                f: p[6],
            };
            if trc.eval_forward(0.0) > 0.05
                || trc.eval_forward(1.0) < 0.90
                || !(0.05..=0.65).contains(&trc.eval_forward(0.5))
            {
                return None;
            }
            Some(trc)
        }
        _ => None,
    }
}

fn invert_3x3(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let (a, b, c) = (m[0][0], m[0][1], m[0][2]);
    let (d, e, f) = (m[1][0], m[1][1], m[1][2]);
    let (g, h, i) = (m[2][0], m[2][1], m[2][2]);
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    if !det.is_finite() || det.abs() < 0.02 || det.abs() > 2.0 {
        return None;
    }
    let inv = 1.0 / det;
    Some([
        [
            (e * i - f * h) * inv,
            (c * h - b * i) * inv,
            (b * f - c * e) * inv,
        ],
        [
            (f * g - d * i) * inv,
            (a * i - c * g) * inv,
            (c * d - a * f) * inv,
        ],
        [
            (d * h - e * g) * inv,
            (b * g - a * h) * inv,
            (a * e - b * d) * inv,
        ],
    ])
}

fn mul_3x3(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0_f64; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    out
}

/// 纯函数解析并校验 ICC 显示器配置文件；任何异常均 Fail-Closed 返回 `None`。
pub fn parse_icc_display_transform(
    bytes: &[u8],
    source_name: &str,
) -> Option<DisplayColorTransform> {
    if bytes.len() < 132 || bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    if bytes.get(36..40)? != b"acsp"
        || bytes.get(12..16)? != b"mntr"
        || bytes.get(16..20)? != b"RGB "
        || bytes.get(20..24)? != b"XYZ "
    {
        return None;
    }
    let tag_count = read_u32_be(bytes, 128)? as usize;
    if tag_count == 0 || tag_count > 512 || 132 + tag_count * 12 > bytes.len() {
        return None;
    }
    let (mut r_xyz, mut g_xyz, mut b_xyz) = (None, None, None);
    let (mut r_trc, mut g_trc, mut b_trc) = (None, None, None);
    for i in 0..tag_count {
        let base = 132 + i * 12;
        let sig = bytes.get(base..base + 4)?;
        let off = read_u32_be(bytes, base + 4)? as usize;
        let len = read_u32_be(bytes, base + 8)? as usize;
        match sig {
            b"rXYZ" => r_xyz = parse_xyz_tag(bytes, off, len),
            b"gXYZ" => g_xyz = parse_xyz_tag(bytes, off, len),
            b"bXYZ" => b_xyz = parse_xyz_tag(bytes, off, len),
            b"rTRC" => r_trc = parse_trc_tag(bytes, off, len),
            b"gTRC" => g_trc = parse_trc_tag(bytes, off, len),
            b"bTRC" => b_trc = parse_trc_tag(bytes, off, len),
            _ => {}
        }
    }
    let (r_col, g_col, b_col) = (r_xyz?, g_xyz?, b_xyz?);
    let (trc_r, trc_g, trc_b) = (r_trc?, g_trc?, b_trc?);

    let mon_to_xyz = [
        [r_col[0], g_col[0], b_col[0]],
        [r_col[1], g_col[1], b_col[1]],
        [r_col[2], g_col[2], b_col[2]],
    ];
    let srgb_to_mon = mul_3x3(invert_3x3(mon_to_xyz)?, SRGB_TO_XYZ_D50);

    let wr = srgb_to_mon[0][0] + srgb_to_mon[0][1] + srgb_to_mon[0][2];
    let wg = srgb_to_mon[1][0] + srgb_to_mon[1][1] + srgb_to_mon[1][2];
    let wb = srgb_to_mon[2][0] + srgb_to_mon[2][1] + srgb_to_mon[2][2];
    let w_min = wr.min(wg).min(wb);
    let w_max = wr.max(wg).max(wb);
    if !(0.93..=1.07).contains(&w_min) || !(0.93..=1.07).contains(&w_max) || (w_max - w_min) > 0.06 {
        return None;
    }

    for (r, row) in srgb_to_mon.iter().enumerate() {
        for (c, &v) in row.iter().enumerate() {
            if !v.is_finite() {
                return None;
            }
            if r == c {
                if !(0.40..=1.60).contains(&v) {
                    return None;
                }
            } else if !(-0.50..=0.70).contains(&v) {
                return None;
            }
        }
    }

    let mut max_diff = 0.0_f64;
    for (r, row) in srgb_to_mon.iter().enumerate() {
        for (c, &v) in row.iter().enumerate() {
            let target = if r == c { 1.0 } else { 0.0 };
            max_diff = max_diff.max((v - target).abs());
        }
    }
    if max_diff < 0.015
        && trc_r.is_close_to_srgb()
        && trc_g.is_close_to_srgb()
        && trc_b.is_close_to_srgb()
    {
        return Some(DisplayColorTransform::identity(format!(
            "srgb-equivalent:{source_name}"
        )));
    }

    Some(DisplayColorTransform {
        is_identity: false,
        srgb_to_monitor_linear: srgb_to_mon,
        trc_r,
        trc_g,
        trc_b,
        reason: format!("icc-active:{source_name}"),
    })
}

// ── Win32 CCD (ACM / HDR) 与 Per-Monitor ICC 探针 ────────────────────────────

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct WinLuid {
    low_part: u32,
    high_part: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigDeviceInfoHeader {
    info_type: u32,
    size: u32,
    adapter_id: WinLuid,
    id: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DisplayConfigSourceDeviceName {
    header: DisplayConfigDeviceInfoHeader,
    view_gdi_device_name: [u16; 32],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigGetAdvancedColorInfo {
    header: DisplayConfigDeviceInfoHeader,
    value: u32,
    color_encoding: i32,
    bits_per_color_channel: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigGetAdvancedColorInfo2 {
    header: DisplayConfigDeviceInfoHeader,
    value: u32,
    color_encoding: i32,
    bits_per_color_channel: u32,
    active_color_mode: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigPathSourceInfo {
    adapter_id: WinLuid,
    id: u32,
    mode_info_idx: u32,
    status_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigPathTargetInfo {
    adapter_id: WinLuid,
    id: u32,
    mode_info_idx: u32,
    output_technology: u32,
    rotation: u32,
    scaling: u32,
    refresh_rate_num: u32,
    refresh_rate_den: u32,
    scan_line_ordering: u32,
    target_available: i32,
    status_flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DisplayConfigPathInfo {
    source_info: DisplayConfigPathSourceInfo,
    target_info: DisplayConfigPathTargetInfo,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DisplayConfigModeInfo {
    _raw: [u8; 64],
}

impl Default for DisplayConfigModeInfo {
    fn default() -> Self {
        Self { _raw: [0u8; 64] }
    }
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDisplayConfigBufferSizes(
        flags: u32,
        num_path_array_elements: *mut u32,
        num_mode_info_array_elements: *mut u32,
    ) -> i32;

    fn QueryDisplayConfig(
        flags: u32,
        num_path_array_elements: *mut u32,
        path_array: *mut DisplayConfigPathInfo,
        num_mode_info_array_elements: *mut u32,
        mode_info_array: *mut DisplayConfigModeInfo,
        current_topology_id: *mut core::ffi::c_void,
    ) -> i32;

    fn DisplayConfigGetDeviceInfo(request_packet: *mut DisplayConfigDeviceInfoHeader) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateDCW(
        pwsz_driver: *const u16,
        pwsz_device: *const u16,
        psz_port: *const u16,
        pdm: *const core::ffi::c_void,
    ) -> *mut core::ffi::c_void;

    fn DeleteDC(hdc: *mut core::ffi::c_void) -> i32;

    fn GetICMProfileW(
        hdc: *mut core::ffi::c_void,
        p_buf_size: *mut u32,
        psz_filename: *mut u16,
    ) -> i32;
}

const QDC_ONLY_ACTIVE_PATHS: u32 = 0x0000_0002;
const DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME: u32 = 1;
const DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO: u32 = 9;
const DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2: u32 = 15;
const DISPLAYCONFIG_ADVANCED_COLOR_MODE_SDR: i32 = 0;

/// 纯逻辑判断：Windows CCD 高级色彩信息是否表明系统已接管色彩管理（ACM 或 HDR）。
#[inline]
pub fn is_os_advanced_color_active(
    info2_result: Option<(u32, i32)>,
    info1_value: Option<u32>,
) -> bool {
    if let Some((val2, active_mode)) = info2_result {
        return (val2 & 0x2) != 0 || active_mode != DISPLAYCONFIG_ADVANCED_COLOR_MODE_SDR;
    }
    if let Some(val1) = info1_value {
        return (val1 & (0x2 | 0x4)) != 0;
    }
    false
}

fn probe_monitor_os_color_managed(device_name: &str) -> bool {
    if device_name.is_empty() {
        return false;
    }
    unsafe {
        let mut path_count: u32 = 0;
        let mut mode_count: u32 = 0;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count) != 0
            || path_count == 0
        {
            return false;
        }
        let mut paths = vec![DisplayConfigPathInfo::default(); path_count as usize];
        let mut modes = vec![DisplayConfigModeInfo::default(); mode_count.max(1) as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            core::ptr::null_mut(),
        ) != 0
        {
            return false;
        }
        for path in paths.iter().take(path_count as usize) {
            let mut src = DisplayConfigSourceDeviceName {
                header: DisplayConfigDeviceInfoHeader {
                    info_type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: std::mem::size_of::<DisplayConfigSourceDeviceName>() as u32,
                    adapter_id: path.source_info.adapter_id,
                    id: path.source_info.id,
                },
                view_gdi_device_name: [0u16; 32],
            };
            if DisplayConfigGetDeviceInfo(&mut src.header) != 0 {
                continue;
            }
            let end = src
                .view_gdi_device_name
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(src.view_gdi_device_name.len());
            if !String::from_utf16_lossy(&src.view_gdi_device_name[..end])
                .eq_ignore_ascii_case(device_name)
            {
                continue;
            }

            let mut info2 = DisplayConfigGetAdvancedColorInfo2 {
                header: DisplayConfigDeviceInfoHeader {
                    info_type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO_2,
                    size: std::mem::size_of::<DisplayConfigGetAdvancedColorInfo2>() as u32,
                    adapter_id: path.target_info.adapter_id,
                    id: path.target_info.id,
                },
                ..Default::default()
            };
            let info2_res = (DisplayConfigGetDeviceInfo(&mut info2.header) == 0)
                .then_some((info2.value, info2.active_color_mode));

            let mut info1 = DisplayConfigGetAdvancedColorInfo {
                header: DisplayConfigDeviceInfoHeader {
                    info_type: DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO,
                    size: std::mem::size_of::<DisplayConfigGetAdvancedColorInfo>() as u32,
                    adapter_id: path.target_info.adapter_id,
                    id: path.target_info.id,
                },
                ..Default::default()
            };
            let info1_res = (info2_res.is_none()
                && DisplayConfigGetDeviceInfo(&mut info1.header) == 0)
                .then_some(info1.value);

            if is_os_advanced_color_active(info2_res, info1_res) {
                return true;
            }
        }
    }
    false
}

fn query_monitor_icc_path(device_name: &str) -> Option<String> {
    if device_name.is_empty() {
        return None;
    }
    let device_w: Vec<u16> = device_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        let hdc = CreateDCW(
            device_w.as_ptr(),
            device_w.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
        );
        if hdc.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 512];
        let mut len = buf.len() as u32;
        let ok = GetICMProfileW(hdc, &mut len, buf.as_mut_ptr()) != 0;
        DeleteDC(hdc);
        if !ok {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let path = String::from_utf16_lossy(&buf[..end]).trim().to_string();
        (!path.is_empty()).then_some(path)
    }
}

/// 解析指定显示器（如 `\\.\DISPLAY1`）的 Per-Monitor ICC 色彩变换矩阵（ACM/HDR/标准 sRGB 零开销直通）。
pub fn resolve_transform_for_device(device_name: &str) -> DisplayColorTransform {
    if device_name.is_empty() {
        return DisplayColorTransform::identity("no-device");
    }
    if probe_monitor_os_color_managed(device_name) {
        return DisplayColorTransform::identity(format!("os-acm-or-hdr:{device_name}"));
    }
    let Some(icc_path) = query_monitor_icc_path(device_name) else {
        return DisplayColorTransform::identity(format!("no-icc:{device_name}"));
    };
    let lower = icc_path.to_ascii_lowercase();
    if lower.ends_with("srgb color space profile.icm")
        || lower.ends_with("srgb_v4_icc_preference.icc")
    {
        return DisplayColorTransform::identity(format!("default-srgb:{device_name}"));
    }
    use std::io::Read;
    let mut bytes = Vec::new();
    if std::fs::File::open(&icc_path)
        .and_then(|file| file.take(8 * 1024 * 1024 + 1).read_to_end(&mut bytes))
        .is_err()
    {
        return DisplayColorTransform::identity(format!("icc-read-failed:{device_name}"));
    }
    let file_name = std::path::Path::new(&icc_path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&icc_path);
    parse_icc_display_transform(&bytes, file_name).unwrap_or_else(|| {
        DisplayColorTransform::identity(format!("icc-guard-fallback:{file_name}"))
    })
}

// ── CaptureDisplayPaletteCache（4 槽每显示器 UI 调色板缓存）─────────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
struct PaletteCacheKey {
    device_name: String,
    config_revision: u64,
    is_dark: bool,
    high_contrast: bool,
}

struct PaletteCacheEntry {
    key: PaletteCacheKey,
    palette: ThemePalette,
}

/// 每显示器渲染器 UI 调色板缓存（对应 `CaptureDisplayPalette`，4 槽环形缓存 + 代际失效）。
#[derive(Default)]
pub struct CaptureDisplayPaletteCache {
    slots: [Option<PaletteCacheEntry>; 4],
    next_slot: usize,
    generation: u64,
}

impl CaptureDisplayPaletteCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn invalidate(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.slots = [None, None, None, None];
        self.next_slot = 0;
    }

    #[inline]
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    pub fn get_or_resolve_with<F>(
        &mut self,
        device_name: &str,
        config_revision: u64,
        source_palette: ThemePalette,
        resolve_transform: F,
    ) -> ThemePalette
    where
        F: FnOnce(&str) -> DisplayColorTransform,
    {
        let key = PaletteCacheKey {
            device_name: device_name.to_string(),
            config_revision,
            is_dark: source_palette.is_dark,
            high_contrast: source_palette.is_high_contrast,
        };
        for entry in self.slots.iter().flatten() {
            if entry.key == key {
                return entry.palette;
            }
        }
        let transform = resolve_transform(device_name);
        let mapped = transform.map_theme_palette(source_palette);
        let idx = self.next_slot % self.slots.len();
        self.next_slot = self.next_slot.wrapping_add(1);
        self.slots[idx] = Some(PaletteCacheEntry {
            key,
            palette: mapped,
        });
        mapped
    }

    pub fn get_or_resolve(
        &mut self,
        device_name: &str,
        config_revision: u64,
        source_palette: ThemePalette,
    ) -> ThemePalette {
        self.get_or_resolve_with(
            device_name,
            config_revision,
            source_palette,
            resolve_transform_for_device,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::SurfaceMaterial;

    fn build_synthetic_icc(
        r_xyz: [f64; 3],
        g_xyz: [f64; 3],
        b_xyz: [f64; 3],
        trc_payload: &[u8],
    ) -> Vec<u8> {
        let mut buf = vec![0u8; 132 + 6 * 12];
        buf[12..16].copy_from_slice(b"mntr");
        buf[16..20].copy_from_slice(b"RGB ");
        buf[20..24].copy_from_slice(b"XYZ ");
        buf[36..40].copy_from_slice(b"acsp");
        buf[128..132].copy_from_slice(&6u32.to_be_bytes());
        let mut tags: Vec<([u8; 4], Vec<u8>)> = Vec::new();
        for (sig, xyz) in [(*b"rXYZ", r_xyz), (*b"gXYZ", g_xyz), (*b"bXYZ", b_xyz)] {
            let mut d = Vec::with_capacity(20);
            d.extend_from_slice(b"XYZ ");
            d.extend_from_slice(&0u32.to_be_bytes());
            for v in xyz {
                d.extend_from_slice(&((v * 65536.0).round() as i32).to_be_bytes());
            }
            tags.push((sig, d));
        }
        for sig in [*b"rTRC", *b"gTRC", *b"bTRC"] {
            tags.push((sig, trc_payload.to_vec()));
        }
        for (i, (sig, payload)) in tags.into_iter().enumerate() {
            let off = buf.len() as u32;
            let len = payload.len() as u32;
            buf.extend_from_slice(&payload);
            while !buf.len().is_multiple_of(4) {
                buf.push(0);
            }
            let entry = 132 + i * 12;
            buf[entry..entry + 4].copy_from_slice(&sig);
            buf[entry + 4..entry + 8].copy_from_slice(&off.to_be_bytes());
            buf[entry + 8..entry + 12].copy_from_slice(&len.to_be_bytes());
        }
        let total = buf.len() as u32;
        buf[0..4].copy_from_slice(&total.to_be_bytes());
        buf
    }

    fn para_type0(gamma: f64) -> Vec<u8> {
        let mut v = Vec::with_capacity(16);
        v.extend_from_slice(b"para");
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&0u16.to_be_bytes());
        v.extend_from_slice(&0u16.to_be_bytes());
        v.extend_from_slice(&((gamma * 65536.0).round() as i32).to_be_bytes());
        v
    }

    fn para_type3_srgb() -> Vec<u8> {
        let mut v = Vec::with_capacity(32);
        v.extend_from_slice(b"para");
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(&3u16.to_be_bytes());
        v.extend_from_slice(&0u16.to_be_bytes());
        for p in [2.4_f64, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045] {
            v.extend_from_slice(&((p * 65536.0).round() as i32).to_be_bytes());
        }
        v
    }

    #[test]
    fn icc_srgb_fast_path_wide_gamut_and_palette_cache_preserve_alpha() {
        let srgb_icc = build_synthetic_icc(
            [0.4360747, 0.2225045, 0.0139322],
            [0.3850649, 0.7168786, 0.0971045],
            [0.1430804, 0.0606169, 0.7141733],
            &para_type3_srgb(),
        );
        let xf_srgb = parse_icc_display_transform(&srgb_icc, "sRGB.icm").unwrap();
        assert!(xf_srgb.is_identity);
        assert_eq!(xf_srgb.map_srgb_rgb24(0x059669), 0x059669);

        let icc = build_synthetic_icc(
            [0.6143, 0.2897, 0.0000],
            [0.2211, 0.6617, 0.0462],
            [0.1289, 0.0486, 0.7789],
            &para_type0(2.2),
        );
        let xf = parse_icc_display_transform(&icc, "Dell_XPS_OLED.icm").unwrap();
        assert!(!xf.is_identity);
        assert_eq!(xf.map_srgb_rgb24(0xFFFFFF), 0xFFFFFF);
        assert_eq!(xf.map_srgb_rgb24(0x000000), 0x000000);

        let base_pal =
            ThemePalette::resolve_for_state(false, false, SurfaceMaterial::Acrylic, "mint");
        let mut cache = CaptureDisplayPaletteCache::new();
        let mut resolve_calls = 0usize;
        let mapped1 = cache.get_or_resolve_with("\\\\.\\DISPLAY1", 1, base_pal, |_| {
            resolve_calls += 1;
            xf.clone()
        });
        let mapped2 = cache.get_or_resolve_with("\\\\.\\DISPLAY1", 1, base_pal, |_| {
            resolve_calls += 1;
            xf.clone()
        });
        assert_eq!(resolve_calls, 1, "cache hit must avoid recomputation");
        assert_eq!(mapped1, mapped2);
        assert_eq!(mapped1.panel_bg.a, base_pal.panel_bg.a);
        assert!(mapped1.accent.r > base_pal.accent.r + 0.15);

        cache.invalidate();
        assert_eq!(cache.generation(), 1);
    }

    #[test]
    fn os_advanced_color_flags_bypass_icc_clamping() {
        assert!(!is_os_advanced_color_active(Some((0x01, 0)), None));
        assert!(is_os_advanced_color_active(Some((0x03, 1)), None));
        assert!(is_os_advanced_color_active(Some((0x03, 2)), None));
        assert!(is_os_advanced_color_active(None, Some(0x04)));
        assert!(is_os_advanced_color_active(None, Some(0x02)));
        assert!(!is_os_advanced_color_active(None, Some(0x01)));
    }
}
