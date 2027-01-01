//! Per-Monitor ICC / HDR / ACM 色彩管线、`CaptureDisplayPaletteCache` 与纯 Rust HDR 色调映射。
//!
//! 整合三大核心能力：
//! 1. Per-Monitor ICC v2/v4 解析与 Windows CCD (ACM/HDR) 探针统一委派至 `t3k_color` (SSOT)；
//! 2. 封装 `CaptureDisplayPaletteCache`：4 槽每显示器 UI 调色板缓存（仅映射 UI RGB 角色，
//!    严格保持 Alpha 与截屏内容像素不被二次改色）；
//! 3. 子模块 `hdr_tonemap`：完整收编 `#516` FP16 scRGB / PQ10 -> 1:1 SDR 线性 + MaxRGB 高光滚降。

pub mod hdr_tonemap;
pub use hdr_tonemap::{
    DEFAULT_SDR_WHITE_NITS, HdrToneMap, SCRGB_REFERENCE_WHITE_NITS, f32_to_half_float,
    half_float_to_f32, pq10_decode_nits_lut,
};
pub use t3k_color::{
    DisplayColorTransform, IccTrc, is_os_advanced_color_active, parse_icc_display_transform,
    resolve_transform_for_device,
};

use crate::palette::ThemePalette;

/// 将整套 `ThemePalette` 的 UI 语义 RGB 槽位映射至目标显示器色域（严格保持 Alpha 与高对比度原色不变）。
pub fn map_theme_palette(transform: &DisplayColorTransform, mut palette: ThemePalette) -> ThemePalette {
    if transform.is_identity || palette.is_high_contrast {
        return palette;
    }
    for slot in palette.ui_color_slots_mut() {
        let (nr, ng, nb) = transform.map_srgb_f32(slot.r, slot.g, slot.b);
        slot.r = nr;
        slot.g = ng;
        slot.b = nb;
    }
    let (gr, gg, gb) = transform.map_srgb_f32(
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

/// 为 `t3k_color::DisplayColorTransform` 提供的 `ThemePalette` 映射扩展特性（孤儿规则合规）。
pub trait DisplayColorTransformExt {
    fn map_theme_palette(&self, palette: ThemePalette) -> ThemePalette;
}

impl DisplayColorTransformExt for DisplayColorTransform {
    #[inline]
    fn map_theme_palette(&self, palette: ThemePalette) -> ThemePalette {
        map_theme_palette(self, palette)
    }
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
        let mapped = map_theme_palette(&transform, source_palette);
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
