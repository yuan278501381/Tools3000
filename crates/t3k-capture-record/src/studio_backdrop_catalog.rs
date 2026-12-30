//! 演播室 49 款高定艺术壁纸与多光源渐变单一事实源 (SSOT)。
//!
//! 1:1 承袭 `main:src/capture/StudioBackdropCatalog.{h,cpp}`：
//! - 21 款原创高清壁纸（`resources/wallpapers/<filename>` 按需加载）+ 28 款 0KB 程序化
//!   Edge-First 四角光源高斯弥散渐变与极简纯色；
//! - 供 P3 `StudioPreviewWindow` 预览与 P4 `studio-export` 合成完全同源复用，杜绝货不对板。

use t3k_graphics::{ImageBuf, PixelFormat};

pub const BACKDROP_CAT_NONE: u32 = 0;
pub const BACKDROP_CAT_DARK: u32 = 1 << 0;
pub const BACKDROP_CAT_LIGHT: u32 = 1 << 1;
pub const BACKDROP_CAT_SCENE: u32 = 1 << 2;
pub const BACKDROP_CAT_MESH: u32 = 1 << 3;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StudioMeshLightOrb {
    pub nx: f32,
    pub ny: f32,
    pub radius: f32,
    /// `[r, g, b]` in `0.0..=255.0`
    pub rgb: [f32; 3],
    pub weight: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StudioMeshBackdropSpec {
    /// `[r, g, b]` in `0.0..=255.0`
    pub base_rgb: [f32; 3],
    pub orbs: [StudioMeshLightOrb; 4],
    pub vignette_strength: f32,
    /// 确定性 TPDF 光学磨砂微颗粒强度（消色带 + 磨砂肌理）
    pub grain_strength: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StudioBackdropPreset {
    pub key: &'static str,
    pub name_zh: &'static str,
    pub name_en: &'static str,
    pub wallpaper_filename: &'static str,
    pub category_mask: u32,
    pub is_light_theme: bool,
    pub mesh_spec: StudioMeshBackdropSpec,
}

#[inline]
const fn rgb(r: u8, g: u8, b: u8) -> [f32; 3] {
    [r as f32, g as f32, b as f32]
}

#[inline]
const fn orb(nx: f32, ny: f32, radius: f32, c: [f32; 3], weight: f32) -> StudioMeshLightOrb {
    StudioMeshLightOrb {
        nx,
        ny,
        radius,
        rgb: c,
        weight,
    }
}

#[inline]
const fn clamp_f(v: f32, lo: f32, hi: f32) -> f32 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

const fn make_solid_spec(r: u8, g: u8, b: u8, is_light: bool) -> StudioMeshBackdropSpec {
    let base = rgb(r, g, b);
    let delta = if is_light { 7.0 } else { 18.0 };
    let lift = [
        clamp_f(base[0] + delta, 0.0, 255.0),
        clamp_f(base[1] + delta, 0.0, 255.0),
        clamp_f(base[2] + delta, 0.0, 255.0),
    ];
    let shade = [
        clamp_f(base[0] - 10.0, 0.0, 255.0),
        clamp_f(base[1] - 10.0, 0.0, 255.0),
        clamp_f(base[2] - 10.0, 0.0, 255.0),
    ];
    StudioMeshBackdropSpec {
        base_rgb: base,
        orbs: [
            orb(0.06, 0.06, 0.85, lift, 0.32),
            orb(0.94, 0.94, 0.85, shade, 0.26),
            orb(0.94, 0.08, 0.65, lift, 0.14),
            orb(0.50, 0.50, 0.50, base, 0.0),
        ],
        vignette_strength: if is_light { 0.02 } else { 0.06 },
        grain_strength: if is_light { 1.1 } else { 1.6 },
    }
}

/// 全部 49 款演播室官方高定背景目录（21 款高清原创壁纸 + 28 款程序化流体渐变/纯色）。
pub const STUDIO_BACKDROP_PRESETS: &[StudioBackdropPreset] = &[
    // ── 第一部分：21 张原创高清艺术壁纸 ──
    StudioBackdropPreset {
        key: "blossom_silk",
        name_zh: "蔚蓝流金",
        name_en: "Sunlit Azure",
        wallpaper_filename: "blossom_silk.jpg",
        category_mask: BACKDROP_CAT_LIGHT,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(18, 68, 178),
            orbs: [
                orb(0.05, 0.08, 0.78, rgb(16, 198, 224), 0.88),
                orb(0.94, 0.10, 0.76, rgb(254, 176, 108), 0.86),
                orb(0.92, 0.92, 0.76, rgb(32, 186, 218), 0.84),
                orb(0.08, 0.92, 0.72, rgb(248, 132, 98), 0.80),
            ],
            vignette_strength: 0.04,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "crimson_velvet",
        name_zh: "琉璃花语",
        name_en: "Dichroic Bloom",
        wallpaper_filename: "crimson_velvet.jpg",
        category_mask: BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(14, 12, 34),
            orbs: [
                orb(0.05, 0.08, 0.72, rgb(226, 98, 138), 0.86),
                orb(0.95, 0.08, 0.70, rgb(182, 86, 178), 0.82),
                orb(0.94, 0.92, 0.74, rgb(238, 146, 108), 0.86),
                orb(0.08, 0.94, 0.64, rgb(118, 62, 148), 0.74),
            ],
            vignette_strength: 0.10,
            grain_strength: 1.8,
        },
    },
    StudioBackdropPreset {
        key: "obsidian_gold",
        name_zh: "流金棱镜",
        name_en: "Gold Caustics",
        wallpaper_filename: "obsidian_gold.jpg",
        category_mask: BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(8, 10, 18),
            orbs: [
                orb(0.92, 0.42, 0.72, rgb(236, 162, 64), 0.86),
                orb(0.58, 0.06, 0.68, rgb(146, 176, 232), 0.76),
                orb(0.10, 0.86, 0.68, rgb(198, 134, 52), 0.74),
                orb(0.06, 0.08, 0.64, rgb(18, 24, 42), 0.65),
            ],
            vignette_strength: 0.12,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "abyssal_indigo",
        name_zh: "深海液态镜",
        name_en: "Sapphire Glass",
        wallpaper_filename: "abyssal_indigo.jpg",
        category_mask: BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(10, 20, 46),
            orbs: [
                orb(0.05, 0.08, 0.76, rgb(30, 96, 212), 0.84),
                orb(0.95, 0.88, 0.74, rgb(28, 178, 218), 0.76),
                orb(0.92, 0.10, 0.62, rgb(74, 122, 244), 0.60),
                orb(0.08, 0.92, 0.60, rgb(14, 52, 128), 0.62),
            ],
            vignette_strength: 0.10,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "lavender_mist",
        name_zh: "全息霞光",
        name_en: "Hologram Mist",
        wallpaper_filename: "lavender_mist.jpg",
        category_mask: BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(168, 178, 250),
            orbs: [
                orb(0.94, 0.06, 0.78, rgb(236, 72, 232), 0.88),
                orb(0.05, 0.92, 0.78, rgb(45, 224, 228), 0.88),
                orb(0.06, 0.08, 0.66, rgb(124, 118, 246), 0.74),
                orb(0.94, 0.92, 0.70, rgb(118, 166, 255), 0.82),
            ],
            vignette_strength: 0.03,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "sunlit_cream",
        name_zh: "云海圣光",
        name_en: "Golden Clouds",
        wallpaper_filename: "sunlit_cream.jpg",
        category_mask: BACKDROP_CAT_LIGHT | BACKDROP_CAT_SCENE,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(236, 214, 198),
            orbs: [
                orb(0.06, 0.08, 0.78, rgb(142, 198, 226), 0.86),
                orb(0.94, 0.12, 0.76, rgb(186, 220, 236), 0.82),
                orb(0.92, 0.90, 0.78, rgb(252, 206, 158), 0.86),
                orb(0.08, 0.92, 0.74, rgb(238, 192, 168), 0.82),
            ],
            vignette_strength: 0.03,
            grain_strength: 1.4,
        },
    },
    StudioBackdropPreset {
        key: "desert_dunes",
        name_zh: "暮雪镜湖",
        name_en: "Twilight Peak",
        wallpaper_filename: "desert_dunes.jpg",
        category_mask: BACKDROP_CAT_SCENE,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(92, 86, 138),
            orbs: [
                orb(0.08, 0.08, 0.76, rgb(86, 98, 162), 0.84),
                orb(0.94, 0.42, 0.76, rgb(252, 192, 178), 0.86),
                orb(0.10, 0.92, 0.74, rgb(52, 56, 92), 0.84),
                orb(0.92, 0.90, 0.74, rgb(196, 136, 128), 0.80),
            ],
            vignette_strength: 0.06,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "mint_porcelain",
        name_zh: "幻彩贝母",
        name_en: "Pearl Nacre",
        wallpaper_filename: "mint_porcelain.jpg",
        category_mask: BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(238, 236, 244),
            orbs: [
                orb(0.06, 0.10, 0.78, rgb(248, 214, 228), 0.84),
                orb(0.94, 0.12, 0.76, rgb(202, 242, 236), 0.84),
                orb(0.08, 0.92, 0.74, rgb(212, 238, 242), 0.82),
                orb(0.92, 0.90, 0.74, rgb(242, 222, 246), 0.82),
            ],
            vignette_strength: 0.02,
            grain_strength: 1.4,
        },
    },
    StudioBackdropPreset {
        key: "coastal_horizon",
        name_zh: "赤霞暮岭",
        name_en: "Crimson Horizon",
        wallpaper_filename: "coastal_horizon.jpg",
        category_mask: BACKDROP_CAT_SCENE,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(198, 52, 34),
            orbs: [
                orb(0.08, 0.08, 0.78, rgb(186, 36, 32), 0.84),
                orb(0.92, 0.12, 0.76, rgb(246, 96, 44), 0.86),
                orb(0.50, 0.64, 0.70, rgb(254, 152, 54), 0.78),
                orb(0.50, 0.96, 0.74, rgb(22, 26, 38), 0.92),
            ],
            vignette_strength: 0.08,
            grain_strength: 1.8,
        },
    },
    StudioBackdropPreset {
        key: "carbon_aurora",
        name_zh: "翡翠暗光",
        name_en: "Emerald Nocturne",
        wallpaper_filename: "carbon_aurora.jpg",
        category_mask: BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(8, 14, 12),
            orbs: [
                orb(0.04, 0.06, 0.76, rgb(38, 204, 72), 0.86),
                orb(0.94, 0.10, 0.68, rgb(16, 172, 152), 0.74),
                orb(0.08, 0.92, 0.66, rgb(12, 92, 68), 0.62),
                orb(0.94, 0.94, 0.58, rgb(12, 22, 28), 0.55),
            ],
            vignette_strength: 0.12,
            grain_strength: 2.2,
        },
    },
    StudioBackdropPreset {
        key: "aurora_night",
        name_zh: "极夜星岚",
        name_en: "Aurora Night",
        wallpaper_filename: "aurora_night.jpg",
        category_mask: BACKDROP_CAT_SCENE | BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(12, 22, 44),
            orbs: [
                orb(0.12, 0.16, 0.72, rgb(44, 198, 152), 0.78),
                orb(0.90, 0.14, 0.70, rgb(52, 162, 192), 0.74),
                orb(0.08, 0.92, 0.74, rgb(16, 28, 54), 0.84),
                orb(0.92, 0.92, 0.74, rgb(20, 34, 62), 0.84),
            ],
            vignette_strength: 0.10,
            grain_strength: 1.8,
        },
    },
    StudioBackdropPreset {
        key: "alpine_sunrise",
        name_zh: "雪峰初阳",
        name_en: "Alpine Sunrise",
        wallpaper_filename: "alpine_sunrise.jpg",
        category_mask: BACKDROP_CAT_SCENE | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(214, 220, 236),
            orbs: [
                orb(0.90, 0.24, 0.72, rgb(254, 206, 182), 0.84),
                orb(0.10, 0.10, 0.76, rgb(156, 192, 236), 0.82),
                orb(0.10, 0.92, 0.70, rgb(186, 178, 202), 0.70),
                orb(0.90, 0.90, 0.70, rgb(148, 166, 198), 0.72),
            ],
            vignette_strength: 0.04,
            grain_strength: 1.5,
        },
    },
    StudioBackdropPreset {
        key: "dusk_mountains",
        name_zh: "暮色苍山",
        name_en: "Dusk Peaks",
        wallpaper_filename: "dusk_mountains.jpg",
        category_mask: BACKDROP_CAT_SCENE,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(54, 48, 78),
            orbs: [
                orb(0.84, 0.34, 0.72, rgb(242, 160, 118), 0.82),
                orb(0.10, 0.10, 0.74, rgb(56, 72, 118), 0.80),
                orb(0.10, 0.92, 0.72, rgb(28, 34, 52), 0.84),
                orb(0.92, 0.90, 0.68, rgb(36, 40, 62), 0.80),
            ],
            vignette_strength: 0.08,
            grain_strength: 1.8,
        },
    },
    StudioBackdropPreset {
        key: "misty_lake_dawn",
        name_zh: "拂晓湖山",
        name_en: "Misty Lake",
        wallpaper_filename: "misty_lake_dawn.jpg",
        category_mask: BACKDROP_CAT_SCENE,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(125, 168, 198),
            orbs: [
                orb(0.18, 0.16, 0.74, rgb(242, 224, 198), 0.78),
                orb(0.88, 0.14, 0.72, rgb(146, 186, 218), 0.76),
                orb(0.12, 0.90, 0.72, rgb(58, 92, 116), 0.82),
                orb(0.90, 0.90, 0.72, rgb(66, 98, 118), 0.80),
            ],
            vignette_strength: 0.07,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "nordic_fjord",
        name_zh: "北欧峡湾",
        name_en: "Nordic Fjord",
        wallpaper_filename: "nordic_fjord.jpg",
        category_mask: BACKDROP_CAT_SCENE,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(84, 108, 126),
            orbs: [
                orb(0.16, 0.10, 0.76, rgb(192, 210, 224), 0.80),
                orb(0.88, 0.14, 0.72, rgb(174, 196, 214), 0.76),
                orb(0.12, 0.92, 0.74, rgb(42, 66, 86), 0.84),
                orb(0.90, 0.92, 0.74, rgb(38, 60, 78), 0.84),
            ],
            vignette_strength: 0.08,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "studio_slate",
        name_zh: "暮夜星云",
        name_en: "Velvet Dusk",
        wallpaper_filename: "studio_slate.jpg",
        category_mask: BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(22, 24, 44),
            orbs: [
                orb(0.06, 0.10, 0.76, rgb(68, 78, 152), 0.82),
                orb(0.94, 0.88, 0.74, rgb(104, 58, 132), 0.78),
                orb(0.90, 0.10, 0.58, rgb(88, 106, 168), 0.48),
                orb(0.10, 0.90, 0.54, rgb(48, 38, 84), 0.44),
            ],
            vignette_strength: 0.10,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "silk_mist",
        name_zh: "松烟墨翠",
        name_en: "Pine & Emerald",
        wallpaper_filename: "silk_mist.jpg",
        category_mask: BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(14, 30, 26),
            orbs: [
                orb(0.06, 0.10, 0.74, rgb(36, 98, 80), 0.80),
                orb(0.94, 0.88, 0.72, rgb(28, 72, 68), 0.72),
                orb(0.90, 0.10, 0.58, rgb(74, 136, 102), 0.46),
                orb(0.10, 0.90, 0.56, rgb(18, 46, 42), 0.44),
            ],
            vignette_strength: 0.12,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "midnight_graphite",
        name_zh: "深海曜石",
        name_en: "Nordic Obsidian",
        wallpaper_filename: "midnight_graphite.jpg",
        category_mask: BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(14, 20, 30),
            orbs: [
                orb(0.06, 0.08, 0.72, rgb(42, 74, 112), 0.76),
                orb(0.94, 0.90, 0.72, rgb(56, 48, 86), 0.68),
                orb(0.92, 0.10, 0.58, rgb(64, 102, 138), 0.42),
                orb(0.08, 0.92, 0.56, rgb(20, 32, 48), 0.45),
            ],
            vignette_strength: 0.12,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "pure_minimal",
        name_zh: "晨雾云母",
        name_en: "Airy Cloud",
        wallpaper_filename: "pure_minimal.jpg",
        category_mask: BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(241, 245, 250),
            orbs: [
                orb(0.06, 0.08, 0.76, rgb(206, 228, 255), 0.88),
                orb(0.94, 0.12, 0.72, rgb(252, 222, 242), 0.84),
                orb(0.08, 0.92, 0.72, rgb(222, 232, 255), 0.78),
                orb(0.92, 0.90, 0.68, rgb(246, 234, 254), 0.72),
            ],
            vignette_strength: 0.02,
            grain_strength: 1.4,
        },
    },
    StudioBackdropPreset {
        key: "paper_chalk",
        name_zh: "暖杏羊绒",
        name_en: "Warm Cashmere",
        wallpaper_filename: "paper_chalk.jpg",
        category_mask: BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(249, 243, 236),
            orbs: [
                orb(0.06, 0.10, 0.78, rgb(254, 226, 200), 0.86),
                orb(0.94, 0.88, 0.74, rgb(248, 210, 214), 0.80),
                orb(0.92, 0.10, 0.64, rgb(255, 244, 224), 0.74),
                orb(0.08, 0.90, 0.62, rgb(242, 224, 210), 0.66),
            ],
            vignette_strength: 0.02,
            grain_strength: 1.4,
        },
    },
    StudioBackdropPreset {
        key: "airy_glacier",
        name_zh: "晴空薄荷",
        name_en: "Glacier Mint",
        wallpaper_filename: "airy_glacier.jpg",
        category_mask: BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(240, 250, 248),
            orbs: [
                orb(0.06, 0.12, 0.76, rgb(198, 248, 238), 0.86),
                orb(0.94, 0.10, 0.74, rgb(202, 232, 255), 0.84),
                orb(0.08, 0.92, 0.68, rgb(224, 246, 242), 0.72),
                orb(0.92, 0.90, 0.70, rgb(214, 238, 252), 0.76),
            ],
            vignette_strength: 0.02,
            grain_strength: 1.4,
        },
    },
    // ── 第二部分：28 款零体积流体丝绸极光 & 极简纯色 ──
    StudioBackdropPreset {
        key: "mesh_glacier_sky",
        name_zh: "霓虹紫青",
        name_en: "Neon Prism",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(108, 126, 248),
            orbs: [
                orb(0.94, 0.06, 0.82, rgb(244, 62, 232), 0.94),
                orb(0.06, 0.94, 0.84, rgb(24, 234, 236), 0.94),
                orb(0.08, 0.08, 0.68, rgb(76, 58, 178), 0.80),
                orb(0.92, 0.92, 0.76, rgb(86, 158, 255), 0.88),
            ],
            vignette_strength: 0.03,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "mesh_azure_wave",
        name_zh: "克莱因流光",
        name_en: "Klein Lagoon",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(12, 46, 138),
            orbs: [
                orb(0.05, 0.08, 0.82, rgb(14, 138, 252), 0.94),
                orb(0.95, 0.90, 0.82, rgb(24, 228, 206), 0.90),
                orb(0.92, 0.08, 0.72, rgb(96, 186, 255), 0.82),
                orb(0.08, 0.92, 0.70, rgb(36, 72, 212), 0.84),
            ],
            vignette_strength: 0.05,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "mesh_indigo_pulse",
        name_zh: "星云蓝紫",
        name_en: "Indigo Pulse",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(28, 20, 82),
            orbs: [
                orb(0.05, 0.06, 0.82, rgb(98, 72, 255), 0.94),
                orb(0.95, 0.08, 0.78, rgb(38, 208, 255), 0.88),
                orb(0.94, 0.94, 0.82, rgb(216, 70, 239), 0.90),
                orb(0.06, 0.94, 0.72, rgb(59, 130, 246), 0.82),
            ],
            vignette_strength: 0.06,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "mesh_aurora_mint",
        name_zh: "翡翠极光",
        name_en: "Aurora Cyber",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(8, 24, 32),
            orbs: [
                orb(0.05, 0.06, 0.84, rgb(52, 218, 128), 0.92),
                orb(0.94, 0.10, 0.78, rgb(18, 192, 212), 0.86),
                orb(0.08, 0.94, 0.72, rgb(16, 118, 92), 0.76),
                orb(0.94, 0.94, 0.76, rgb(24, 36, 86), 0.86),
            ],
            vignette_strength: 0.07,
            grain_strength: 2.2,
        },
    },
    StudioBackdropPreset {
        key: "mesh_breeze_aqua",
        name_zh: "马尔代夫",
        name_en: "Maldives Mint",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(212, 248, 246),
            orbs: [
                orb(0.05, 0.08, 0.82, rgb(72, 226, 206), 0.88),
                orb(0.95, 0.92, 0.82, rgb(96, 192, 254), 0.90),
                orb(0.94, 0.08, 0.72, rgb(254, 240, 198), 0.82),
                orb(0.06, 0.94, 0.72, rgb(156, 232, 254), 0.84),
            ],
            vignette_strength: 0.02,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "mesh_nordic_blue",
        name_zh: "莫奈睡莲",
        name_en: "Monet Waterlily",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(206, 220, 244),
            orbs: [
                orb(0.05, 0.08, 0.82, rgb(138, 162, 228), 0.86),
                orb(0.95, 0.10, 0.80, rgb(168, 228, 222), 0.88),
                orb(0.08, 0.94, 0.78, rgb(198, 182, 242), 0.86),
                orb(0.94, 0.92, 0.78, rgb(232, 242, 255), 0.86),
            ],
            vignette_strength: 0.02,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "mesh_cobalt_bloom",
        name_zh: "深空电光蓝",
        name_en: "Cobalt Bloom",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(16, 28, 78),
            orbs: [
                orb(0.05, 0.06, 0.82, rgb(37, 108, 255), 0.94),
                orb(0.95, 0.92, 0.82, rgb(146, 118, 255), 0.88),
                orb(0.94, 0.08, 0.74, rgb(56, 208, 255), 0.84),
                orb(0.06, 0.94, 0.72, rgb(28, 64, 198), 0.80),
            ],
            vignette_strength: 0.06,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "mesh_peach_blossom",
        name_zh: "京都晚樱",
        name_en: "Kyoto Sakura",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(254, 226, 232),
            orbs: [
                orb(0.05, 0.08, 0.82, rgb(252, 126, 158), 0.88),
                orb(0.95, 0.92, 0.82, rgb(254, 178, 108), 0.90),
                orb(0.94, 0.08, 0.74, rgb(196, 182, 254), 0.82),
                orb(0.06, 0.94, 0.74, rgb(255, 214, 196), 0.84),
            ],
            vignette_strength: 0.02,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "mesh_sunset_glow",
        name_zh: "加州落日",
        name_en: "Sunset Glow",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(92, 26, 54),
            orbs: [
                orb(0.05, 0.06, 0.84, rgb(255, 118, 36), 0.94),
                orb(0.95, 0.10, 0.80, rgb(244, 63, 148), 0.92),
                orb(0.94, 0.94, 0.82, rgb(98, 46, 224), 0.90),
                orb(0.06, 0.94, 0.76, rgb(251, 168, 56), 0.84),
            ],
            vignette_strength: 0.05,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "mesh_champagne_gold",
        name_zh: "香槟晨露",
        name_en: "Champagne Silk",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(248, 236, 218),
            orbs: [
                orb(0.05, 0.06, 0.82, rgb(252, 204, 102), 0.86),
                orb(0.95, 0.92, 0.82, rgb(248, 168, 132), 0.86),
                orb(0.94, 0.08, 0.74, rgb(255, 244, 214), 0.84),
                orb(0.06, 0.94, 0.74, rgb(238, 196, 158), 0.82),
            ],
            vignette_strength: 0.02,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "mesh_rose_quartz",
        name_zh: "玫瑰粉晶",
        name_en: "Rose Quartz",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(250, 228, 244),
            orbs: [
                orb(0.05, 0.08, 0.82, rgb(244, 118, 188), 0.88),
                orb(0.95, 0.92, 0.82, rgb(176, 138, 254), 0.90),
                orb(0.94, 0.08, 0.74, rgb(254, 186, 206), 0.84),
                orb(0.06, 0.94, 0.74, rgb(164, 214, 254), 0.82),
            ],
            vignette_strength: 0.02,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "mesh_amber_sand",
        name_zh: "托斯卡纳",
        name_en: "Tuscan Amber",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(58, 22, 14),
            orbs: [
                orb(0.05, 0.06, 0.82, rgb(242, 138, 24), 0.92),
                orb(0.95, 0.92, 0.80, rgb(218, 68, 42), 0.88),
                orb(0.94, 0.08, 0.74, rgb(254, 198, 68), 0.80),
                orb(0.06, 0.94, 0.72, rgb(98, 36, 52), 0.82),
            ],
            vignette_strength: 0.07,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "mesh_lilac_cloud",
        name_zh: "普罗旺斯",
        name_en: "Lilac Cloud",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(234, 228, 255),
            orbs: [
                orb(0.05, 0.06, 0.82, rgb(158, 136, 252), 0.90),
                orb(0.95, 0.08, 0.80, rgb(244, 162, 248), 0.88),
                orb(0.06, 0.94, 0.80, rgb(132, 198, 255), 0.88),
                orb(0.94, 0.94, 0.76, rgb(212, 188, 255), 0.84),
            ],
            vignette_strength: 0.02,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "mesh_velvet_berry",
        name_zh: "勃艮第星霞",
        name_en: "Velvet Berry",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(56, 10, 32),
            orbs: [
                orb(0.05, 0.06, 0.82, rgb(228, 32, 92), 0.92),
                orb(0.95, 0.92, 0.82, rgb(142, 52, 244), 0.90),
                orb(0.94, 0.08, 0.74, rgb(252, 118, 132), 0.80),
                orb(0.06, 0.94, 0.72, rgb(86, 26, 128), 0.84),
            ],
            vignette_strength: 0.07,
            grain_strength: 2.0,
        },
    },
    StudioBackdropPreset {
        key: "mesh_dark_obsidian",
        name_zh: "黑曜蓝宝",
        name_en: "Obsidian Sapphire",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(8, 12, 24),
            orbs: [
                orb(0.05, 0.06, 0.80, rgb(32, 98, 186), 0.88),
                orb(0.95, 0.92, 0.80, rgb(72, 62, 188), 0.86),
                orb(0.94, 0.08, 0.68, rgb(44, 148, 198), 0.74),
                orb(0.06, 0.94, 0.68, rgb(18, 34, 72), 0.76),
            ],
            vignette_strength: 0.09,
            grain_strength: 2.2,
        },
    },
    StudioBackdropPreset {
        key: "mesh_dark_violet",
        name_zh: "午夜紫晶",
        name_en: "Midnight Amethyst",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(12, 8, 28),
            orbs: [
                orb(0.05, 0.06, 0.80, rgb(118, 46, 218), 0.90),
                orb(0.95, 0.92, 0.80, rgb(188, 36, 108), 0.86),
                orb(0.94, 0.08, 0.70, rgb(66, 78, 196), 0.76),
                orb(0.06, 0.94, 0.70, rgb(42, 20, 92), 0.76),
            ],
            vignette_strength: 0.09,
            grain_strength: 2.2,
        },
    },
    StudioBackdropPreset {
        key: "mesh_dark_emerald",
        name_zh: "暗夜祖母绿",
        name_en: "Imperial Emerald",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(6, 20, 18),
            orbs: [
                orb(0.05, 0.06, 0.80, rgb(16, 158, 112), 0.90),
                orb(0.95, 0.92, 0.80, rgb(22, 142, 178), 0.86),
                orb(0.94, 0.08, 0.68, rgb(46, 178, 128), 0.74),
                orb(0.06, 0.94, 0.68, rgb(10, 48, 46), 0.76),
            ],
            vignette_strength: 0.09,
            grain_strength: 2.2,
        },
    },
    StudioBackdropPreset {
        key: "mesh_dark_titanium",
        name_zh: "深空钛银",
        name_en: "Space Titanium",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(14, 18, 26),
            orbs: [
                orb(0.05, 0.06, 0.82, rgb(88, 102, 126), 0.84),
                orb(0.95, 0.92, 0.80, rgb(108, 118, 138), 0.80),
                orb(0.94, 0.08, 0.68, rgb(54, 68, 92), 0.72),
                orb(0.06, 0.94, 0.68, rgb(28, 36, 50), 0.76),
            ],
            vignette_strength: 0.09,
            grain_strength: 2.4,
        },
    },
    StudioBackdropPreset {
        key: "mesh_dark_amber",
        name_zh: "黑金流沙",
        name_en: "Nocturne Gold",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(16, 12, 8),
            orbs: [
                orb(0.05, 0.06, 0.80, rgb(192, 112, 32), 0.88),
                orb(0.95, 0.92, 0.80, rgb(214, 146, 48), 0.84),
                orb(0.94, 0.08, 0.68, rgb(118, 68, 24), 0.74),
                orb(0.06, 0.94, 0.68, rgb(38, 26, 16), 0.76),
            ],
            vignette_strength: 0.10,
            grain_strength: 2.2,
        },
    },
    StudioBackdropPreset {
        key: "mesh_dark_crimson",
        name_zh: "暗夜红宝",
        name_en: "Ruby Nocturne",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(20, 8, 16),
            orbs: [
                orb(0.05, 0.06, 0.80, rgb(198, 28, 82), 0.90),
                orb(0.95, 0.92, 0.80, rgb(132, 42, 186), 0.84),
                orb(0.94, 0.08, 0.68, rgb(146, 36, 72), 0.74),
                orb(0.06, 0.94, 0.68, rgb(32, 16, 44), 0.76),
            ],
            vignette_strength: 0.10,
            grain_strength: 2.2,
        },
    },
    StudioBackdropPreset {
        key: "mesh_silver_mist",
        name_zh: "铂金云雾",
        name_en: "Platinum Silk",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: StudioMeshBackdropSpec {
            base_rgb: rgb(228, 236, 246),
            orbs: [
                orb(0.05, 0.06, 0.82, rgb(255, 255, 255), 0.90),
                orb(0.95, 0.92, 0.80, rgb(176, 194, 218), 0.86),
                orb(0.94, 0.08, 0.72, rgb(212, 228, 248), 0.82),
                orb(0.06, 0.94, 0.72, rgb(198, 212, 232), 0.80),
            ],
            vignette_strength: 0.02,
            grain_strength: 1.6,
        },
    },
    StudioBackdropPreset {
        key: "solid_snow_white",
        name_zh: "极简雪白",
        name_en: "Snow White",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: make_solid_spec(248, 250, 252, true),
    },
    StudioBackdropPreset {
        key: "solid_warm_linen",
        name_zh: "暖灰羊皮",
        name_en: "Warm Linen",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: make_solid_spec(244, 238, 230, true),
    },
    StudioBackdropPreset {
        key: "solid_cool_slate",
        name_zh: "冷雾石板",
        name_en: "Cool Slate",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_LIGHT,
        is_light_theme: true,
        mesh_spec: make_solid_spec(218, 226, 236, true),
    },
    StudioBackdropPreset {
        key: "solid_apple_blue",
        name_zh: "经典晴蓝",
        name_en: "Studio Blue",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH,
        is_light_theme: false,
        mesh_spec: make_solid_spec(37, 99, 235, false),
    },
    StudioBackdropPreset {
        key: "solid_sage_gray",
        name_zh: "莫兰迪青灰",
        name_en: "Sage Slate",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: make_solid_spec(68, 84, 104, false),
    },
    StudioBackdropPreset {
        key: "solid_graphite",
        name_zh: "深邃石墨",
        name_en: "Deep Graphite",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: make_solid_spec(28, 39, 56, false),
    },
    StudioBackdropPreset {
        key: "solid_carbon_black",
        name_zh: "纯粹碳黑",
        name_en: "Carbon Black",
        wallpaper_filename: "",
        category_mask: BACKDROP_CAT_MESH | BACKDROP_CAT_DARK,
        is_light_theme: false,
        mesh_spec: make_solid_spec(11, 15, 23, false),
    },
];

/// 规范化历史旧配置键名（与 `main:StudioBackdropCatalog::normalizePresetKey` 100% 等价）。
pub fn normalize_studio_backdrop_key(raw_key: &str) -> String {
    let low = raw_key.trim().to_ascii_lowercase();
    match low.as_str() {
        "aurora_purple" => "studio_slate".to_string(),
        "sunrise_coral" => "paper_chalk".to_string(),
        "emerald_sea" => "silk_mist".to_string(),
        "obsidian_dark" => "midnight_graphite".to_string(),
        "minimal_light" => "pure_minimal".to_string(),
        _ => low,
    }
}

/// 按键查找官方 49 款背景预设（支持历史别名）。
pub fn find_studio_backdrop_preset(key: &str) -> Option<&'static StudioBackdropPreset> {
    if key.trim().is_empty() {
        return None;
    }
    let norm = normalize_studio_backdrop_key(key);
    STUDIO_BACKDROP_PRESETS.iter().find(|p| p.key == norm)
}

/// 解析最终生效预设（找不到时回退 `mesh_champagne_gold`）。
pub fn resolve_studio_backdrop_preset(key: &str) -> &'static StudioBackdropPreset {
    find_studio_backdrop_preset(key)
        .or_else(|| find_studio_backdrop_preset("mesh_champagne_gold"))
        .unwrap_or(&STUDIO_BACKDROP_PRESETS[0])
}

/// 分类 Tab 匹配（`0=全部, 1=沉稳, 2=轻盈, 3=风景, 4=渐变/纯色`）。
#[inline]
pub const fn studio_backdrop_matches_tab(preset: &StudioBackdropPreset, category_tab: i32) -> bool {
    match category_tab {
        0 => true,
        1 => (preset.category_mask & BACKDROP_CAT_DARK) != 0,
        2 => (preset.category_mask & BACKDROP_CAT_LIGHT) != 0,
        3 => (preset.category_mask & BACKDROP_CAT_SCENE) != 0,
        4 => (preset.category_mask & BACKDROP_CAT_MESH) != 0,
        _ => false,
    }
}

/// 确定性 TPDF 光学磨砂微颗粒噪声（零随机状态、消色带，返回 `-1.0..=1.0`）。
#[inline]
fn deterministic_tpdf_noise(x: u32, y: u32) -> f32 {
    let mut h1 = x
        .wrapping_mul(0x9E37_79B1)
        .wrapping_add(y.wrapping_mul(0x85EB_CA77))
        .wrapping_add(0xC2B2_AE3D);
    h1 ^= h1 >> 15;
    h1 = h1.wrapping_mul(0x2C1B_3C6D);
    h1 ^= h1 >> 12;
    let mut h2 = x
        .wrapping_mul(0x27D4_EB2F)
        .wrapping_add(y.wrapping_mul(0x1656_67B1))
        .wrapping_add(0x94D0_49BB);
    h2 ^= h2 >> 15;
    h2 = h2.wrapping_mul(0x1B87_3593);
    h2 ^= h2 >> 13;
    let u1 = (h1 & 0xFFFF) as f32 / 65535.0;
    let u2 = (h2 & 0xFFFF) as f32 / 65535.0;
    u1 - u2
}

/// 同源渲染 Edge-First 四角光源高斯弥散渐变 + 确定性 TPDF 微颗粒背景图（BGRA8 直线像素）。
/// 预览端缩略图/画布与 P4 导出端共享同一算法，保证所见即所得 0 色差。
pub fn render_studio_mesh_backdrop_bgra(
    spec: &StudioMeshBackdropSpec,
    width: u32,
    height: u32,
) -> Option<ImageBuf> {
    if width == 0 || height == 0 {
        return None;
    }
    let mut buf = ImageBuf::new_zeroed(width, height, PixelFormat::Bgra8Straight)?;
    let inv_w = 1.0 / (width.max(1) as f32);
    let inv_h = 1.0 / (height.max(1) as f32);
    let base = spec.base_rgb;

    for y in 0..height {
        let ny0 = (y as f32 + 0.5) * inv_h;
        let row = buf.row_mut(y);
        for x in 0..width {
            let nx0 = (x as f32 + 0.5) * inv_w;
            // 轻微二维光滑旋流域扭曲（Domain-Warped Fluid Silk）
            let warp_x = 0.032 * (ny0 * 4.4 + nx0 * 1.9).sin();
            let warp_y = 0.032 * (nx0 * 4.2 - ny0 * 1.7).cos();
            let nx = nx0 + warp_x;
            let ny = ny0 + warp_y;

            let mut acc_r = base[0];
            let mut acc_g = base[1];
            let mut acc_b = base[2];
            let mut total_w = 1.0_f32;

            for o in &spec.orbs {
                if o.weight <= 0.001 || o.radius <= 0.001 {
                    continue;
                }
                let dx = nx - o.nx;
                let dy = ny - o.ny;
                let dist_sq = (dx * dx + dy * dy) / (o.radius * o.radius);
                let falloff = (-dist_sq * 2.15).exp();
                let w = o.weight * falloff;
                acc_r += o.rgb[0] * w;
                acc_g += o.rgb[1] * w;
                acc_b += o.rgb[2] * w;
                total_w += w;
            }

            let mut r = acc_r / total_w;
            let mut g = acc_g / total_w;
            let mut b = acc_b / total_w;

            // 轻微四角柔暗角
            if spec.vignette_strength > 0.0001 {
                let cx = nx0 - 0.5;
                let cy = ny0 - 0.5;
                let v_factor = (1.0 - spec.vignette_strength * (cx * cx + cy * cy) * 2.8).clamp(0.72, 1.0);
                r *= v_factor;
                g *= v_factor;
                b *= v_factor;
            }

            // 确定性 TPDF 微颗粒消色带
            if spec.grain_strength > 0.01 {
                let n = deterministic_tpdf_noise(x, y) * spec.grain_strength;
                r += n;
                g += n;
                b += n;
            }

            let p = (x as usize) * 4;
            row[p] = b.round().clamp(0.0, 255.0) as u8;
            row[p + 1] = g.round().clamp(0.0, 255.0) as u8;
            row[p + 2] = r.round().clamp(0.0, 255.0) as u8;
            row[p + 3] = 255;
        }
    }
    Some(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn backdrop_catalog_has_exact_49_unique_presets_and_21_wallpapers() {
        assert_eq!(STUDIO_BACKDROP_PRESETS.len(), 49);
        let keys: HashSet<&str> = STUDIO_BACKDROP_PRESETS.iter().map(|p| p.key).collect();
        assert_eq!(keys.len(), 49);
        let wallpapers = STUDIO_BACKDROP_PRESETS
            .iter()
            .filter(|p| !p.wallpaper_filename.is_empty())
            .count();
        assert_eq!(wallpapers, 21);

        // 历史别名映射
        assert_eq!(normalize_studio_backdrop_key("aurora_purple"), "studio_slate");
        assert_eq!(normalize_studio_backdrop_key("minimal_light"), "pure_minimal");
        assert_eq!(
            resolve_studio_backdrop_preset("aurora_purple").key,
            "studio_slate"
        );
        assert_eq!(
            resolve_studio_backdrop_preset("nonexistent_key").key,
            "mesh_champagne_gold"
        );
    }

    #[test]
    fn mesh_backdrop_renderer_produces_non_uniform_opaque_bgra() {
        let preset = resolve_studio_backdrop_preset("mesh_glacier_sky");
        let img = render_studio_mesh_backdrop_bgra(&preset.mesh_spec, 64, 36).expect("render");
        assert_eq!(img.width(), 64);
        assert_eq!(img.height(), 36);
        let top_left = &img.row(0)[0..4];
        let bot_right = &img.row(35)[63 * 4..64 * 4];
        assert_eq!(top_left[3], 255);
        assert_eq!(bot_right[3], 255);
        assert_ne!(top_left, bot_right);
    }
}
