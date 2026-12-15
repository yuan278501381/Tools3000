// ─────────────────────────────────────────────────────────────────────────────
// theme.rs — Tools3000 To Do 三层独立清单主题引擎（0 KB 程序化 GPU 画布 + 本地壁纸）
//
// 分层体系（对标并超越 Microsoft To Do 清单主题面板）：
//   1. 默认中性纸面 ("") — 沿用全局 Arke × Things 3 极净纸张风格；
//   2. 7 款浓郁纯色主题 ("solid:*") — 沉浸式彩色渐变画布 + 磨砂浮起任务白卡/曜石卡；
//   3. 7 款柔和淡彩纸面 ("tint:*") — 极低饱和度微染色宣纸，长期阅读零视觉疲劳；
//   4. 8 款零体积程序化 GPU 艺术风景画布 ("art:*") — 纯 PathBuilder / 光晕层次绘制，100%~300% DPI 绝对锐利；
//   5. 自定义本地图片壁纸 ("image:<path>") — 铺满裁剪 + 自适应暗角保护层，保障文字高对比度。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::PathBuf;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, img, point, px, rgba, Bounds, Hsla, IntoElement, ObjectFit, ParentElement as _,
    PathBuilder, SharedString, Styled as _, StyledImage as _, Window,
};

use crate::i18n;
use crate::theme_bridge::{calibrated_rgb as rgb, hex_alpha, GpuiPalette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListThemeKind {
    Default,
    Solid,
    Tint,
    Art,
    Image,
}

#[derive(Debug, Clone, Copy)]
pub struct ListThemePreset {
    pub id: &'static str,
    pub kind: ListThemeKind,
    pub primary_hex: u32,
    pub secondary_hex: u32,
    pub accent_hex: u32,
    pub light_tint_hex: u32,
    pub dark_tint_hex: u32,
}

impl ListThemePreset {
    /// 获取当前活跃语种下的主题预设显示名（全 22 款预设接入 16 语种词典）
    pub fn label(&self) -> SharedString {
        match self.id {
            "solid:cobalt" => i18n::tr_zh("钴蓝"),
            "solid:plum" => i18n::tr_zh("暮紫"),
            "solid:berry" => i18n::tr_zh("莓红"),
            "solid:coral" => i18n::tr_zh("绯橙"),
            "solid:emerald" => i18n::tr_zh("松绿"),
            "solid:teal" => i18n::tr_zh("青黛"),
            "solid:slate" => i18n::tr_zh("青灰"),
            "tint:ice" => i18n::tr_zh("晴空纸"),
            "tint:lavender" => i18n::tr_zh("丁香纸"),
            "tint:blush" => i18n::tr_zh("浅樱纸"),
            "tint:peach" => i18n::tr_zh("暖杏纸"),
            "tint:mint" => i18n::tr_zh("薄荷纸"),
            "tint:aqua" => i18n::tr_zh("清泉纸"),
            "tint:mist" => i18n::tr_zh("云雾纸"),
            "art:aurora" => i18n::tr_zh("北境极光"),
            "art:forest" => i18n::tr_zh("雨林深翠"),
            "art:ocean" => i18n::tr_zh("碧海浅滩"),
            "art:dusk" => i18n::tr_zh("暮色群山"),
            "art:sunset" => i18n::tr_zh("琥珀海湾"),
            "art:desert" => i18n::tr_zh("暖阳沙丘"),
            "art:nordic" => i18n::tr_zh("冰川晨雾"),
            "art:sakura" => i18n::tr_zh("霞光绯云"),
            other => SharedString::from(other),
        }
    }
}

pub const SOLID_THEME_PRESETS: &[ListThemePreset] = &[
    ListThemePreset {
        id: "solid:cobalt",
        kind: ListThemeKind::Solid,
        primary_hex: 0x566CD6,
        secondary_hex: 0x3D52B8,
        accent_hex: 0x4F6BED,
        light_tint_hex: 0xEEF2FF,
        dark_tint_hex: 0x181F36,
    },
    ListThemePreset {
        id: "solid:plum",
        kind: ListThemeKind::Solid,
        primary_hex: 0x9B5CB5,
        secondary_hex: 0x733B91,
        accent_hex: 0x8E54B5,
        light_tint_hex: 0xF5EEFA,
        dark_tint_hex: 0x261A31,
    },
    ListThemePreset {
        id: "solid:berry",
        kind: ListThemeKind::Solid,
        primary_hex: 0xCE557B,
        secondary_hex: 0xA8395E,
        accent_hex: 0xCE557B,
        light_tint_hex: 0xFDF0F4,
        dark_tint_hex: 0x311923,
    },
    ListThemePreset {
        id: "solid:coral",
        kind: ListThemeKind::Solid,
        primary_hex: 0xD45A4A,
        secondary_hex: 0xB13E32,
        accent_hex: 0xD45A4A,
        light_tint_hex: 0xFDF2F0,
        dark_tint_hex: 0x311B19,
    },
    ListThemePreset {
        id: "solid:emerald",
        kind: ListThemeKind::Solid,
        primary_hex: 0x368A5D,
        secondary_hex: 0x236B46,
        accent_hex: 0x2E8B57,
        light_tint_hex: 0xECF8F1,
        dark_tint_hex: 0x162920,
    },
    ListThemePreset {
        id: "solid:teal",
        kind: ListThemeKind::Solid,
        primary_hex: 0x278B7F,
        secondary_hex: 0x1A6B62,
        accent_hex: 0x23897D,
        light_tint_hex: 0xEBFAF7,
        dark_tint_hex: 0x152927,
    },
    ListThemePreset {
        id: "solid:slate",
        kind: ListThemeKind::Solid,
        primary_hex: 0x6A7A8B,
        secondary_hex: 0x4E5C6B,
        accent_hex: 0x64748B,
        light_tint_hex: 0xF1F5F9,
        dark_tint_hex: 0x1D232B,
    },
];

pub const TINT_THEME_PRESETS: &[ListThemePreset] = &[
    ListThemePreset {
        id: "tint:ice",
        kind: ListThemeKind::Tint,
        primary_hex: 0xE6F0FC,
        secondary_hex: 0x3B6FD4,
        accent_hex: 0x2563EB,
        light_tint_hex: 0xEDF4FD,
        dark_tint_hex: 0x151D2B,
    },
    ListThemePreset {
        id: "tint:lavender",
        kind: ListThemeKind::Tint,
        primary_hex: 0xF2EAFD,
        secondary_hex: 0x8051C8,
        accent_hex: 0x7C3AED,
        light_tint_hex: 0xF5F0FE,
        dark_tint_hex: 0x1E182B,
    },
    ListThemePreset {
        id: "tint:blush",
        kind: ListThemeKind::Tint,
        primary_hex: 0xFDEAF0,
        secondary_hex: 0xCA4E79,
        accent_hex: 0xDB2777,
        light_tint_hex: 0xFDF1F5,
        dark_tint_hex: 0x291720,
    },
    ListThemePreset {
        id: "tint:peach",
        kind: ListThemeKind::Tint,
        primary_hex: 0xFCEEE6,
        secondary_hex: 0xC66137,
        accent_hex: 0xD97706,
        light_tint_hex: 0xFDF3EC,
        dark_tint_hex: 0x291E18,
    },
    ListThemePreset {
        id: "tint:mint",
        kind: ListThemeKind::Tint,
        primary_hex: 0xE6F6EC,
        secondary_hex: 0x2C8755,
        accent_hex: 0x059669,
        light_tint_hex: 0xEEF9F2,
        dark_tint_hex: 0x15261D,
    },
    ListThemePreset {
        id: "tint:aqua",
        kind: ListThemeKind::Tint,
        primary_hex: 0xE5F7F5,
        secondary_hex: 0x1F847B,
        accent_hex: 0x0891B2,
        light_tint_hex: 0xEDF9F8,
        dark_tint_hex: 0x142525,
    },
    ListThemePreset {
        id: "tint:mist",
        kind: ListThemeKind::Tint,
        primary_hex: 0xEEF1F5,
        secondary_hex: 0x5B6978,
        accent_hex: 0x475569,
        light_tint_hex: 0xF3F5F8,
        dark_tint_hex: 0x1B1F24,
    },
];

pub const ART_THEME_PRESETS: &[ListThemePreset] = &[
    ListThemePreset {
        id: "art:aurora",
        kind: ListThemeKind::Art,
        primary_hex: 0x0F253E,
        secondary_hex: 0x1E6B7B,
        accent_hex: 0x38BDF8,
        light_tint_hex: 0x132F4C,
        dark_tint_hex: 0x0C1B2E,
    },
    ListThemePreset {
        id: "art:forest",
        kind: ListThemeKind::Art,
        primary_hex: 0x0D3B26,
        secondary_hex: 0x25744B,
        accent_hex: 0x34D399,
        light_tint_hex: 0x144B32,
        dark_tint_hex: 0x0B2D1E,
    },
    ListThemePreset {
        id: "art:ocean",
        kind: ListThemeKind::Art,
        primary_hex: 0x136F8A,
        secondary_hex: 0x57B5B8,
        accent_hex: 0x0EA5E9,
        light_tint_hex: 0xD9B99B,
        dark_tint_hex: 0x124B5E,
    },
    ListThemePreset {
        id: "art:dusk",
        kind: ListThemeKind::Art,
        primary_hex: 0x1C3144,
        secondary_hex: 0x4B6B82,
        accent_hex: 0x60A5FA,
        light_tint_hex: 0x2B475F,
        dark_tint_hex: 0x142433,
    },
    ListThemePreset {
        id: "art:sunset",
        kind: ListThemeKind::Art,
        primary_hex: 0x493568,
        secondary_hex: 0xD97B59,
        accent_hex: 0xF59E0B,
        light_tint_hex: 0xF4B27A,
        dark_tint_hex: 0x35244E,
    },
    ListThemePreset {
        id: "art:desert",
        kind: ListThemeKind::Art,
        primary_hex: 0x6F8FA8,
        secondary_hex: 0xD69F6A,
        accent_hex: 0xEA580C,
        light_tint_hex: 0xEBC294,
        dark_tint_hex: 0x533C29,
    },
    ListThemePreset {
        id: "art:nordic",
        kind: ListThemeKind::Art,
        primary_hex: 0x2F5266,
        secondary_hex: 0x7BA3B5,
        accent_hex: 0x38BDF8,
        light_tint_hex: 0xB8D4E0,
        dark_tint_hex: 0x1F3847,
    },
    ListThemePreset {
        id: "art:sakura",
        kind: ListThemeKind::Art,
        primary_hex: 0xC44B73,
        secondary_hex: 0xF08B9F,
        accent_hex: 0xF43F5E,
        light_tint_hex: 0xF9C6D0,
        dark_tint_hex: 0x4D1E31,
    },
];

pub fn find_theme_preset(theme_id: &str) -> Option<&'static ListThemePreset> {
    SOLID_THEME_PRESETS
        .iter()
        .chain(TINT_THEME_PRESETS.iter())
        .chain(ART_THEME_PRESETS.iter())
        .find(|p| p.id == theme_id)
}

/// 解析后的当前清单视觉皮肤参数（自动适配全局深浅色模式与文字 WCAG AA 对比度）
#[derive(Debug, Clone)]
pub struct ResolvedListTheme {
    pub kind: ListThemeKind,
    pub theme_id: String,
    pub image_path: Option<PathBuf>,
    pub accent_hex: u32,
    pub primary_hex: u32,
    pub secondary_hex: u32,
    pub accent_hex_css: String,
    /// 画布是否为浓郁/风景/图片模式（true 时页头用高对比白色字，任务行渲染为通透浮起玻璃卡片）
    pub immersive_canvas: bool,
    /// 任务行是否渲染为独立圆角浮起白卡/曜石卡（V11 方向 A：全主题默认开启卡片呼吸感）
    pub card_rows: bool,
    pub canvas_bg: Hsla,
    pub header_text: Hsla,
    pub header_subtext: Hsla,
    pub header_btn_bg: Hsla,
    pub header_btn_hover: Hsla,
    pub header_btn_border: Hsla,
    pub task_card_bg: Hsla,
    pub task_card_hover: Hsla,
    pub task_card_selected: Hsla,
    pub task_card_border: Hsla,
    pub check_accent: Hsla,
    pub dot_color: Hsla,
}

impl ResolvedListTheme {
    /// 方向 A：当视图未显式指定主题时，根据智能视图/自定义清单自动分配克制高级默认氛围画布；
    /// 显式 `"neutral"` 则回落到极简纯净中性白纸/曜石纸张。
    pub fn resolve_for_view(view_id: &str, theme_id: &str, pal: GpuiPalette) -> Self {
        let trimmed = theme_id.trim();
        if trimmed == "neutral" {
            return Self::default_neutral(pal);
        }
        if !trimmed.is_empty() {
            return Self::resolve(trimmed, pal);
        }
        let default_preset = match view_id {
            "important" => "solid:berry",
            "planned" => "solid:teal",
            "assigned" => "solid:emerald",
            "completed" => "tint:mist",
            _ => "solid:cobalt",
        };
        Self::resolve(default_preset, pal)
    }

    pub fn resolve(theme_id: &str, pal: GpuiPalette) -> Self {
        let trimmed = theme_id.trim();
        if trimmed == "neutral" {
            return Self::default_neutral(pal);
        }
        if let Some(raw_path) = trimmed.strip_prefix("image:") {
            let p = PathBuf::from(raw_path.trim());
            if p.is_file() {
                return Self::immersive(
                    ListThemeKind::Image,
                    trimmed.to_string(),
                    Some(p),
                    0x1E293B,
                    0x0F172A,
                    0x3B82F6,
                    pal,
                );
            }
        }

        if let Some(preset) = find_theme_preset(trimmed) {
            return match preset.kind {
                ListThemeKind::Solid | ListThemeKind::Art => Self::immersive(
                    preset.kind,
                    preset.id.to_string(),
                    None,
                    preset.primary_hex,
                    preset.secondary_hex,
                    preset.accent_hex,
                    pal,
                ),
                ListThemeKind::Tint => {
                    let bg_hex = if pal.dark {
                        preset.dark_tint_hex
                    } else {
                        preset.light_tint_hex
                    };
                    let accent_css = format!("#{:06X}", preset.accent_hex);
                    Self {
                        kind: ListThemeKind::Tint,
                        theme_id: preset.id.to_string(),
                        image_path: None,
                        accent_hex: preset.accent_hex,
                        primary_hex: preset.primary_hex,
                        secondary_hex: preset.secondary_hex,
                        accent_hex_css: accent_css,
                        immersive_canvas: false,
                        card_rows: true,
                        canvas_bg: rgb(bg_hex).into(),
                        header_text: pal.text_primary,
                        header_subtext: pal.text_secondary,
                        header_btn_bg: hex_alpha(preset.accent_hex, if pal.dark { 0x22 } else { 0x12 }),
                        header_btn_hover: hex_alpha(preset.accent_hex, if pal.dark { 0x34 } else { 0x20 }),
                        header_btn_border: hex_alpha(preset.accent_hex, if pal.dark { 0x45 } else { 0x30 }),
                        task_card_bg: if pal.dark {
                            rgba(0x1E222EF2).into()
                        } else {
                            rgba(0xFFFFFFFA).into()
                        },
                        task_card_hover: if pal.dark {
                            rgba(0x252B3AFB).into()
                        } else {
                            rgb(0xFFFFFF).into()
                        },
                        task_card_selected: if pal.dark {
                            rgba(0x2B3347FF).into()
                        } else {
                            hex_alpha(preset.accent_hex, 0x16)
                        },
                        task_card_border: if pal.dark {
                            rgba(0xFFFFFF16).into()
                        } else {
                            rgba(0x0F172A12).into()
                        },
                        check_accent: rgb(preset.accent_hex).into(),
                        dot_color: rgb(preset.secondary_hex).into(),
                    }
                }
                ListThemeKind::Default | ListThemeKind::Image => Self::default_neutral(pal),
            };
        }

        Self::default_neutral(pal)
    }

    fn default_neutral(pal: GpuiPalette) -> Self {
        Self {
            kind: ListThemeKind::Default,
            theme_id: "neutral".to_string(),
            image_path: None,
            accent_hex: 0x2563EB,
            primary_hex: 0x2563EB,
            secondary_hex: 0x2563EB,
            accent_hex_css: "#2563EB".to_string(),
            immersive_canvas: false,
            card_rows: true,
            canvas_bg: if pal.dark {
                rgb(0x151821).into()
            } else {
                rgb(0xF5F7FA).into()
            },
            header_text: pal.text_primary,
            header_subtext: pal.text_muted,
            header_btn_bg: if pal.dark {
                rgba(0xFFFFFF0D).into()
            } else {
                rgba(0x0F172A08).into()
            },
            header_btn_hover: pal.wash_strong,
            header_btn_border: pal.border_subtle,
            task_card_bg: if pal.dark {
                rgb(0x1D212D).into()
            } else {
                rgb(0xFFFFFF).into()
            },
            task_card_hover: if pal.dark {
                rgb(0x242938).into()
            } else {
                rgb(0xFCFDFF).into()
            },
            task_card_selected: if pal.dark {
                rgb(0x27314A).into()
            } else {
                rgb(0xEFF5FF).into()
            },
            task_card_border: if pal.dark {
                rgba(0xFFFFFF14).into()
            } else {
                rgba(0x0F172A12).into()
            },
            check_accent: pal.accent,
            dot_color: pal.accent,
        }
    }

    fn immersive(
        kind: ListThemeKind,
        theme_id: String,
        image_path: Option<PathBuf>,
        primary_hex: u32,
        secondary_hex: u32,
        accent_hex: u32,
        pal: GpuiPalette,
    ) -> Self {
        let accent_css = format!("#{:06X}", accent_hex);
        // 深色模式下主动降低纯色画布亮度，呈现曜石微光而非刺眼高饱和色块
        let (eff_primary, eff_secondary) = if pal.dark && kind == ListThemeKind::Solid {
            let darken = |hex: u32| -> u32 {
                let r = (((hex >> 16) & 0xFF) as f32 * 0.36) as u32;
                let g = (((hex >> 8) & 0xFF) as f32 * 0.36) as u32;
                let b = ((hex & 0xFF) as f32 * 0.42) as u32;
                (r << 16) | (g << 8) | b
            };
            (darken(primary_hex), darken(secondary_hex))
        } else {
            (primary_hex, secondary_hex)
        };
        let dark_card = rgba(0x1B1F2BF2).into();
        let light_card = rgba(0xFFFFFFF7).into();
        Self {
            kind,
            theme_id,
            image_path,
            accent_hex,
            primary_hex: eff_primary,
            secondary_hex: eff_secondary,
            accent_hex_css: accent_css,
            immersive_canvas: true,
            card_rows: true,
            canvas_bg: rgb(eff_primary).into(),
            header_text: rgb(0xFFFFFF).into(),
            header_subtext: rgba(0xFFFFFFD6).into(),
            header_btn_bg: rgba(0x00000026).into(),
            header_btn_hover: rgba(0x00000044).into(),
            header_btn_border: rgba(0xFFFFFF33).into(),
            task_card_bg: if pal.dark { dark_card } else { light_card },
            task_card_hover: if pal.dark {
                rgba(0x232938FA).into()
            } else {
                rgb(0xFFFFFF).into()
            },
            task_card_selected: if pal.dark {
                rgba(0x293246FF).into()
            } else {
                rgb(0xFFFFFF).into()
            },
            task_card_border: if pal.dark {
                rgba(0xFFFFFF1C).into()
            } else {
                rgba(0x0F172A14).into()
            },
            check_accent: rgb(accent_hex).into(),
            dot_color: rgb(primary_hex).into(),
        }
    }
}

/// 规范化矩形四角圆角半径，确保相邻角之和不超过对应边长
fn clamp_corner_radii(
    w: f32,
    h: f32,
    tl_radius: f32,
    tr_radius: f32,
    bl_radius: f32,
    br_radius: f32,
) -> (f32, f32, f32, f32) {
    let mut r_tl = tl_radius.max(0.0);
    let mut r_tr = tr_radius.max(0.0);
    let mut r_bl = bl_radius.max(0.0);
    let mut r_br = br_radius.max(0.0);
    if r_tl + r_tr > w && (r_tl + r_tr) > 0.0 {
        let s = w / (r_tl + r_tr);
        r_tl *= s;
        r_tr *= s;
    }
    if r_bl + r_br > w && (r_bl + r_br) > 0.0 {
        let s = w / (r_bl + r_br);
        r_bl *= s;
        r_br *= s;
    }
    if r_tl + r_bl > h && (r_tl + r_bl) > 0.0 {
        let s = h / (r_tl + r_bl);
        r_tl *= s;
        r_bl *= s;
    }
    if r_tr + r_br > h && (r_tr + r_br) > 0.0 {
        let s = h / (r_tr + r_br);
        r_tr *= s;
        r_br *= s;
    }
    (r_tl, r_tr, r_bl, r_br)
}

/// 构造精确四角独立圆角矩形 GPU 闭合路径（用于深色遮罩等整面覆盖层，杜绝直角戳破圆角）
fn build_rounded_rect_path(
    x0: f32,
    y0: f32,
    w: f32,
    h: f32,
    r_tl: f32,
    r_tr: f32,
    r_bl: f32,
    r_br: f32,
) -> PathBuilder {
    let mut pb = PathBuilder::fill();
    let append_arc = |pb: &mut PathBuilder, cx: f32, cy: f32, r: f32, start_ang: f32, end_ang: f32| {
        let segs = (r * 3.0).ceil().clamp(8.0, 40.0) as usize;
        for i in 1..=segs {
            let t = i as f32 / segs as f32;
            let ang = start_ang + (end_ang - start_ang) * t;
            pb.line_to(point(px(cx + r * ang.cos()), px(cy + r * ang.sin())));
        }
    };

    pb.move_to(point(px(x0 + r_tl), px(y0)));
    pb.line_to(point(px(x0 + w - r_tr), px(y0)));
    if r_tr > 0.1 {
        append_arc(
            &mut pb,
            x0 + w - r_tr,
            y0 + r_tr,
            r_tr,
            -std::f32::consts::FRAC_PI_2,
            0.0,
        );
    }
    pb.line_to(point(px(x0 + w), px(y0 + h - r_br)));
    if r_br > 0.1 {
        append_arc(
            &mut pb,
            x0 + w - r_br,
            y0 + h - r_br,
            r_br,
            0.0,
            std::f32::consts::FRAC_PI_2,
        );
    }
    pb.line_to(point(px(x0 + r_bl), px(y0 + h)));
    if r_bl > 0.1 {
        append_arc(
            &mut pb,
            x0 + r_bl,
            y0 + h - r_bl,
            r_bl,
            std::f32::consts::FRAC_PI_2,
            std::f32::consts::PI,
        );
    }
    pb.line_to(point(px(x0), px(y0 + r_tl)));
    if r_tl > 0.1 {
        append_arc(
            &mut pb,
            x0 + r_tl,
            y0 + r_tl,
            r_tl,
            std::f32::consts::PI,
            std::f32::consts::PI + std::f32::consts::FRAC_PI_2,
        );
    }
    pb.close();
    pb
}

/// 渲染指定清单主题的全幅背景层（绝对定位填满纸面容器；四角独立原生 GPU 超采样圆角裁剪，彻底消灭上圆下尖割裂）
pub fn render_list_theme_backdrop(
    theme: &ResolvedListTheme,
    dark_mode: bool,
    tl_radius: f32,
    tr_radius: f32,
    bl_radius: f32,
    br_radius: f32,
) -> impl IntoElement {
    let tid = theme.theme_id.clone();
    let kind = theme.kind;
    let p_hex = theme.primary_hex;
    let s_hex = theme.secondary_hex;
    let a_hex = theme.accent_hex;
    let img_path = theme.image_path.clone();
    let uses_procedural_canvas = matches!(kind, ListThemeKind::Solid | ListThemeKind::Art);

    div()
        .absolute()
        .inset_0()
        .rounded_tl(px(tl_radius))
        .rounded_tr(px(tr_radius))
        .rounded_bl(px(bl_radius))
        .rounded_br(px(br_radius))
        .overflow_hidden()
        .when(!uses_procedural_canvas, |d| d.bg(theme.canvas_bg))
        .children(match kind {
            ListThemeKind::Image => {
                let mut layers = Vec::new();
                if let Some(path) = img_path {
                    layers.push(
                        img(path)
                            .size_full()
                            .rounded_tl(px(tl_radius))
                            .rounded_tr(px(tr_radius))
                            .rounded_bl(px(bl_radius))
                            .rounded_br(px(br_radius))
                            .object_fit(ObjectFit::Cover)
                            .into_any_element(),
                    );
                }
                // 柔和自适应护眼遮罩，保证顶部标题与浮起卡片在任意明暗摄影图上都清晰锐利
                layers.push(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded_tl(px(tl_radius))
                        .rounded_tr(px(tr_radius))
                        .rounded_bl(px(bl_radius))
                        .rounded_br(px(br_radius))
                        .bg(if dark_mode {
                            rgba(0x090B1070)
                        } else {
                            rgba(0x0F172A38)
                        })
                        .into_any_element(),
                );
                layers
            }
            ListThemeKind::Solid => {
                vec![render_procedural_backdrop_canvas(
                    tid, p_hex, s_hex, a_hex, false, dark_mode, tl_radius, tr_radius, bl_radius,
                    br_radius,
                )
                .into_any_element()]
            }
            ListThemeKind::Art => {
                vec![render_procedural_backdrop_canvas(
                    tid, p_hex, s_hex, a_hex, true, dark_mode, tl_radius, tr_radius, bl_radius,
                    br_radius,
                )
                .into_any_element()]
            }
            ListThemeKind::Default | ListThemeKind::Tint => Vec::new(),
        })
}

/// 渲染 `...` 主题面板中的 38×30 迷你缩略块预览（真实呈现出纯色 / 柔和淡彩边框 / 迷你 GPU 艺术风景）
pub fn render_theme_swatch_preview(preset: &ListThemePreset, dark_mode: bool) -> impl IntoElement {
    match preset.kind {
        ListThemeKind::Solid => div()
            .size_full()
            .rounded(px(5.0))
            .overflow_hidden()
            .child(render_procedural_backdrop_canvas(
                preset.id.to_string(),
                preset.primary_hex,
                preset.secondary_hex,
                preset.accent_hex,
                false,
                dark_mode,
                5.0,
                5.0,
                5.0,
                5.0,
            ))
            .into_any_element(),
        ListThemeKind::Tint => div()
            .size_full()
            .bg(rgb(if dark_mode {
                preset.dark_tint_hex
            } else {
                preset.primary_hex
            }))
            .border_1()
            .border_color(hex_alpha(preset.secondary_hex, 0x90))
            .rounded(px(5.0))
            .into_any_element(),
        ListThemeKind::Art => div()
            .size_full()
            .rounded(px(5.0))
            .overflow_hidden()
            .child(render_procedural_backdrop_canvas(
                preset.id.to_string(),
                preset.primary_hex,
                preset.secondary_hex,
                preset.accent_hex,
                true,
                dark_mode,
                5.0,
                5.0,
                5.0,
                5.0,
            ))
            .into_any_element(),
        ListThemeKind::Default | ListThemeKind::Image => div().size_full().into_any_element(),
    }
}

fn lerp_rgb(c0: u32, c1: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let r0 = ((c0 >> 16) & 0xFF) as f32;
    let g0 = ((c0 >> 8) & 0xFF) as f32;
    let b0 = (c0 & 0xFF) as f32;
    let r1 = ((c1 >> 16) & 0xFF) as f32;
    let g1 = ((c1 >> 8) & 0xFF) as f32;
    let b1 = (c1 & 0xFF) as f32;
    let r = (r0 + (r1 - r0) * t).round() as u32;
    let g = (g0 + (g1 - g0) * t).round() as u32;
    let b = (b0 + (b1 - b0) * t).round() as u32;
    (r << 16) | (g << 8) | b
}

/// 零体积纯 GPUI GPU 渐变与矢量山水/极光/海浪/日落程序化画布（四角独立 0.25px 超采样圆角几何裁切）
#[allow(clippy::too_many_arguments)]
fn render_procedural_backdrop_canvas(
    theme_id: String,
    primary_hex: u32,
    secondary_hex: u32,
    accent_hex: u32,
    is_art: bool,
    dark_mode: bool,
    tl_radius: f32,
    tr_radius: f32,
    bl_radius: f32,
    br_radius: f32,
) -> impl IntoElement {
    canvas(
        move |_, _, _| {},
        move |bounds: Bounds<gpui_kit::Pixels>, _, window, _| {
            let x0: f32 = bounds.origin.x.into();
            let y0: f32 = bounds.origin.y.into();
            let w: f32 = bounds.size.width.into();
            let h: f32 = bounds.size.height.into();
            if w <= 1.0 || h <= 1.0 {
                return;
            }
            let (r_tl, r_tr, r_bl, r_br) =
                clamp_corner_radii(w, h, tl_radius, tr_radius, bl_radius, br_radius);
            let corner_inset = |d_edge: f32, r: f32| -> f32 {
                if r <= 0.1 || d_edge >= r {
                    0.0
                } else {
                    let rem = (r - d_edge).max(0.0);
                    (r - (r * r - rem * rem).max(0.0).sqrt()).max(0.0)
                }
            };

            // 1. 丝滑垂直大气渐变基底：顶/底圆角区采用 0.25px 超采样弧线扫描多边形，主体 48 段细腻微梯度渐变
            let top_c = if dark_mode && !is_art {
                lerp_rgb(primary_hex, 0x0E1117, 0.36)
            } else {
                primary_hex
            };
            let bot_c = if dark_mode && !is_art {
                lerp_rgb(secondary_hex, 0x0A0D12, 0.48)
            } else {
                secondary_hex
            };

            let cap_top = r_tl.max(r_tr);
            let cap_bot = r_bl.max(r_br);
            let body_top = y0 + cap_top;
            let body_bot = (y0 + h - cap_bot).max(body_top);

            if cap_top > 0.25 {
                let steps = (cap_top * 4.0).ceil().clamp(12.0, 64.0) as usize;
                for i in 0..steps {
                    let dy0 = cap_top * (i as f32 / steps as f32);
                    let dy1 = cap_top * ((i + 1) as f32 / steps as f32);
                    // 仅向下一条带施加 0.25px 抗缝隙搭接，严控不溢出顶圆角边界外
                    let y_draw_1 = (y0 + dy1 + if i + 1 < steps { 0.25 } else { 0.35 })
                        .min(y0 + h);
                    let col = lerp_rgb(top_c, bot_c, ((dy0 + dy1) * 0.5 / h).clamp(0.0, 1.0));
                    let lx0 = x0 + corner_inset(dy0, r_tl);
                    let lx1 = x0 + corner_inset(dy1, r_tl);
                    let rx0 = x0 + w - corner_inset(dy0, r_tr);
                    let rx1 = x0 + w - corner_inset(dy1, r_tr);
                    let mut pb = PathBuilder::fill();
                    pb.move_to(point(px(lx0), px(y0 + dy0)));
                    pb.line_to(point(px(rx0), px(y0 + dy0)));
                    pb.line_to(point(px(rx1), px(y_draw_1)));
                    pb.line_to(point(px(lx1), px(y_draw_1)));
                    pb.close();
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, rgb(col));
                    }
                }
            }

            let body_h = (body_bot - body_top).max(0.0);
            if body_h > 0.1 {
                let bands = 48usize;
                for i in 0..bands {
                    let by0 = body_top + body_h * (i as f32 / bands as f32);
                    let raw_by1 = body_top + body_h * ((i + 1) as f32 / bands as f32);
                    let by1 = if i + 1 < bands {
                        (raw_by1 + 0.5).min(body_bot)
                    } else if cap_bot > 0.25 {
                        (body_bot + 0.25).min(y0 + h)
                    } else {
                        y0 + h
                    };
                    let t_mid = (((by0 + by1) * 0.5 - y0) / h).clamp(0.0, 1.0);
                    let col = lerp_rgb(top_c, bot_c, t_mid);
                    let mut pb = PathBuilder::fill();
                    pb.move_to(point(px(x0), px(by0)));
                    pb.line_to(point(px(x0 + w), px(by0)));
                    pb.line_to(point(px(x0 + w), px(by1)));
                    pb.line_to(point(px(x0), px(by1)));
                    pb.close();
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, rgb(col));
                    }
                }
            }

            if cap_bot > 0.25 {
                let steps = (cap_bot * 4.0).ceil().clamp(12.0, 64.0) as usize;
                for i in 0..steps {
                    // db0/db1 为距底边距离，从 cap_bot 递减至 0
                    let db0 = cap_bot * (1.0 - i as f32 / steps as f32);
                    let db1 = cap_bot * (1.0 - (i + 1) as f32 / steps as f32);
                    let y_top = (y0 + h - db0 - if i > 0 { 0.25 } else { 0.0 }).max(body_top);
                    let y_bot = y0 + h - db1;
                    let t_mid = (((y_top + y_bot) * 0.5 - y0) / h).clamp(0.0, 1.0);
                    let col = lerp_rgb(top_c, bot_c, t_mid);
                    let lx0 = x0 + corner_inset(db0, r_bl);
                    let lx1 = x0 + corner_inset(db1, r_bl);
                    let rx0 = x0 + w - corner_inset(db0, r_br);
                    let rx1 = x0 + w - corner_inset(db1, r_br);
                    let mut pb = PathBuilder::fill();
                    pb.move_to(point(px(lx0), px(y_top)));
                    pb.line_to(point(px(rx0), px(y_top)));
                    pb.line_to(point(px(rx1), px(y_bot)));
                    pb.line_to(point(px(lx1), px(y_bot)));
                    pb.close();
                    if let Ok(path) = pb.build() {
                        window.paint_path(path, rgb(col));
                    }
                }
            }

            // 2. 纯色主题 (Solid)：干干净净 100% 细腻微渐变，彻底告别硬边几何大椭圆贴片！
            if !is_art {
                return;
            }

            // 3. 艺术主题多环同心羽化软光晕（10 层高斯衰减叠绘，彻底消除生硬刀切圆弧边界）
            let paint_soft_glow = |window: &mut Window, cx_r: f32, cy_r: f32, rx_r: f32, ry_r: f32, color: Hsla| {
                let rings = 10usize;
                let segs = 48usize;
                let cx = x0 + w * cx_r;
                let cy = y0 + h * cy_r;
                let base_a = color.a;
                let ring_a = (base_a / rings as f32) * 1.45;
                for r in 0..rings {
                    let scale = 1.0 - (r as f32 / rings as f32) * 0.72;
                    let rx = w * rx_r * scale;
                    let ry = h * ry_r * scale;
                    let mut pb = PathBuilder::fill();
                    for s in 0..=segs {
                        let ang = (s as f32 / segs as f32) * std::f32::consts::TAU;
                        let pt = point(px(cx + rx * ang.cos()), px(cy + ry * ang.sin()));
                        if s == 0 {
                            pb.move_to(pt);
                        } else {
                            pb.line_to(pt);
                        }
                    }
                    pb.close();
                    if let Ok(path) = pb.build() {
                        let mut c = color;
                        c.a = ring_a.min(0.42);
                        window.paint_path(path, c);
                    }
                }
            };

            let paint_wave_layer = |window: &mut Window, base_y_ratio: f32, amp_ratio: f32, freq: f32, phase: f32, color: Hsla| {
                let steps = 48usize;
                let mut pb = PathBuilder::fill();
                for i in 0..=steps {
                    let u = i as f32 / steps as f32;
                    let px_x = x0 + w * u;
                    let wave = (u * std::f32::consts::TAU * freq + phase).sin() * h * amp_ratio
                        + (u * std::f32::consts::TAU * freq * 0.5 - phase * 0.7).cos()
                            * h
                            * (amp_ratio * 0.45);
                    let px_y = (y0 + h * base_y_ratio + wave).clamp(y0 + cap_top, y0 + h - cap_bot);
                    let pt = point(px(px_x), px(px_y));
                    if i == 0 {
                        pb.move_to(pt);
                    } else {
                        pb.line_to(pt);
                    }
                }
                // 底部收边严格贴合右下/左下圆角弧线，杜绝艺术波浪戳破画布底圆角
                pb.line_to(point(px(x0 + w), px(y0 + h - r_br)));
                if r_br > 0.1 {
                    let arc_segs = (r_br * 3.0).ceil().clamp(8.0, 32.0) as usize;
                    for i in 1..=arc_segs {
                        let ang = (i as f32 / arc_segs as f32) * std::f32::consts::FRAC_PI_2;
                        pb.line_to(point(
                            px(x0 + w - r_br + r_br * ang.cos()),
                            px(y0 + h - r_br + r_br * ang.sin()),
                        ));
                    }
                }
                pb.line_to(point(px(x0 + r_bl), px(y0 + h)));
                if r_bl > 0.1 {
                    let arc_segs = (r_bl * 3.0).ceil().clamp(8.0, 32.0) as usize;
                    for i in 1..=arc_segs {
                        let ang = std::f32::consts::FRAC_PI_2
                            + (i as f32 / arc_segs as f32) * std::f32::consts::FRAC_PI_2;
                        pb.line_to(point(
                            px(x0 + r_bl + r_bl * ang.cos()),
                            px(y0 + h - r_bl + r_bl * ang.sin()),
                        ));
                    }
                }
                pb.line_to(point(px(x0), px(y0 + h - r_bl)));
                pb.close();
                if let Ok(path) = pb.build() {
                    window.paint_path(path, color);
                }
            };

            // 4. 8 款精选艺术画布程序化地貌/羽化光晕渲染
            match theme_id.as_str() {
                "art:aurora" => {
                    paint_soft_glow(window, 0.28, 0.22, 0.48, 0.24, hex_alpha(0x34D399, 0x38));
                    paint_soft_glow(window, 0.72, 0.18, 0.45, 0.22, hex_alpha(0x818CF8, 0x36));
                    paint_wave_layer(window, 0.70, 0.07, 0.9, 0.4, hex_alpha(0x0C1E33, 0xB8));
                    paint_wave_layer(window, 0.82, 0.05, 1.3, 1.8, hex_alpha(0x071322, 0xDF));
                }
                "art:forest" => {
                    paint_soft_glow(window, 0.78, 0.14, 0.42, 0.28, hex_alpha(0x6EE7B7, 0x26));
                    paint_wave_layer(window, 0.56, 0.09, 1.1, 0.2, hex_alpha(0x165B3A, 0x8C));
                    paint_wave_layer(window, 0.72, 0.07, 1.4, 2.0, hex_alpha(0x0E3D27, 0xC4));
                    paint_wave_layer(window, 0.86, 0.04, 1.8, 3.3, hex_alpha(0x072617, 0xE6));
                }
                "art:ocean" => {
                    paint_soft_glow(window, 0.50, 0.12, 0.55, 0.26, hex_alpha(0x99F6E4, 0x32));
                    paint_wave_layer(window, 0.58, 0.05, 1.5, 0.6, hex_alpha(0xE0F2FE, 0x48));
                    paint_wave_layer(window, 0.68, 0.04, 1.2, 2.2, hex_alpha(0xE6CCA7, 0xC8));
                    paint_wave_layer(window, 0.80, 0.03, 0.9, 0.9, hex_alpha(0xD4B087, 0xEB));
                }
                "art:sunset" => {
                    paint_soft_glow(window, 0.68, 0.34, 0.26, 0.22, hex_alpha(0xFDE68A, 0x56));
                    paint_soft_glow(window, 0.68, 0.34, 0.52, 0.34, hex_alpha(0xFB923C, 0x32));
                    paint_wave_layer(window, 0.66, 0.05, 0.9, 1.0, hex_alpha(0x7C3A57, 0xA8));
                    paint_wave_layer(window, 0.80, 0.04, 1.2, 2.6, hex_alpha(0x2D1E3E, 0xDC));
                }
                "art:desert" => {
                    paint_soft_glow(window, 0.24, 0.22, 0.22, 0.18, hex_alpha(0xFEF3C7, 0x58));
                    paint_wave_layer(window, 0.56, 0.08, 0.7, 0.3, hex_alpha(0xD9A26B, 0xCE));
                    paint_wave_layer(window, 0.72, 0.07, 0.8, 2.4, hex_alpha(0xB87743, 0xDE));
                    paint_wave_layer(window, 0.86, 0.05, 1.0, 4.1, hex_alpha(0x875029, 0xEC));
                }
                "art:nordic" => {
                    paint_soft_glow(window, 0.35, 0.16, 0.55, 0.28, hex_alpha(0xE0F2FE, 0x3C));
                    paint_wave_layer(window, 0.60, 0.10, 1.1, 0.8, hex_alpha(0x3B647A, 0xAC));
                    paint_wave_layer(window, 0.76, 0.06, 1.5, 2.5, hex_alpha(0x1E3A4C, 0xD8));
                }
                "art:sakura" => {
                    paint_soft_glow(window, 0.26, 0.24, 0.44, 0.30, hex_alpha(0xFDE2E8, 0x46));
                    paint_soft_glow(window, 0.78, 0.62, 0.48, 0.36, hex_alpha(0xFDA4AF, 0x38));
                    paint_wave_layer(window, 0.74, 0.06, 1.0, 1.4, hex_alpha(0x9D2B54, 0x62));
                }
                _ => {
                    paint_soft_glow(window, 0.50, 0.18, 0.54, 0.28, hex_alpha(accent_hex, 0x2E));
                    paint_wave_layer(window, 0.62, 0.08, 1.0, 0.5, hex_alpha(0x162636, 0xA8));
                    paint_wave_layer(window, 0.78, 0.05, 1.4, 2.1, hex_alpha(0x0D1824, 0xDE));
                }
            }

            if dark_mode {
                let dim = build_rounded_rect_path(x0, y0, w, h, r_tl, r_tr, r_bl, r_br);
                if let Ok(path) = dim.build() {
                    window.paint_path(path, rgba(0x07090F36));
                }
            }
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_theme_presets_resolve_cleanly_in_light_and_dark() {
        let light = GpuiPalette::from_tokens(false, "blue");
        let dark = GpuiPalette::from_tokens(true, "blue");
        assert_eq!(SOLID_THEME_PRESETS.len(), 7);
        assert_eq!(TINT_THEME_PRESETS.len(), 7);
        assert_eq!(ART_THEME_PRESETS.len(), 8);
        for p in SOLID_THEME_PRESETS
            .iter()
            .chain(TINT_THEME_PRESETS.iter())
            .chain(ART_THEME_PRESETS.iter())
        {
            let rl = ResolvedListTheme::resolve(p.id, light);
            let rd = ResolvedListTheme::resolve(p.id, dark);
            assert!(!p.label().is_empty());
            assert_eq!(rl.kind, p.kind);
            assert_eq!(rd.kind, p.kind);
            if matches!(p.kind, ListThemeKind::Solid | ListThemeKind::Art) {
                assert!(rl.immersive_canvas);
                assert!(rd.immersive_canvas);
            } else {
                assert!(!rl.immersive_canvas);
            }
        }
    }

    #[test]
    fn clamp_corner_radii_prevents_overlap_on_all_four_edges() {
        let (tl, tr, bl, br) = clamp_corner_radii(800.0, 600.0, 8.0, 0.0, 8.0, 0.0);
        assert!((tl - 8.0).abs() < 1e-4);
        assert!((tr - 0.0).abs() < 1e-4);
        assert!((bl - 8.0).abs() < 1e-4);
        assert!((br - 0.0).abs() < 1e-4);

        let (stl, str_, sbl, sbr) = clamp_corner_radii(10.0, 12.0, 8.0, 8.0, 8.0, 8.0);
        assert!(stl + str_ <= 10.001);
        assert!(sbl + sbr <= 10.001);
        assert!(stl + sbl <= 12.001);
        assert!(str_ + sbr <= 12.001);
    }
}
