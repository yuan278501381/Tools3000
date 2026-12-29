//! 演播室左侧 6 栏导航条与参数检视抽屉（背景 / 运镜 / 光标 / 标注 / 音频 / 水印）。

use t3k_capture_record::{
    StudioAnnotationKind, StudioAspectRatio, StudioClickEffectStyle, StudioZoomMode,
    StudioZoomPreset, safe_clamp_f32,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F,
    D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, ID2D1RenderTarget, ID2D1SolidColorBrush,
};

use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

use super::render::{
    StudioIcon, StudioUiPalette, backdrop_preset_by_key, color_from_hex, draw_studio_icon,
    draw_studio_text, fill_pill, fill_stroke_pill, rect_xywh, rgba_u32,
};
use super::timeline::{draw_mini_slider, hit_rect};
use super::{HoverPart, InlineEditTarget, StudioPreviewSnapshot};

pub(crate) const RAIL_WIDTH_DIP: f32 = 54.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DrawerTab {
    Background = 0,
    Camera = 1,
    Cursor = 2,
    Annotations = 3,
    Audio = 4,
    Watermark = 5,
}

impl DrawerTab {
    pub const ALL: [DrawerTab; 6] = [
        Self::Background,
        Self::Camera,
        Self::Cursor,
        Self::Annotations,
        Self::Audio,
        Self::Watermark,
    ];

    pub fn icon(self) -> StudioIcon {
        match self {
            Self::Background => StudioIcon::Background,
            Self::Camera => StudioIcon::Camera,
            Self::Cursor => StudioIcon::Cursor,
            Self::Annotations => StudioIcon::Annotations,
            Self::Audio => StudioIcon::Audio,
            Self::Watermark => StudioIcon::Watermark,
        }
    }

    pub fn label(self) -> String {
        let i18n = OverlayI18n::global();
        match self {
            Self::Background => i18n.tr("背景", "BG"),
            Self::Camera => i18n.tr("运镜", "Cam"),
            Self::Cursor => i18n.tr("光标", "Cursor"),
            Self::Annotations => i18n.tr("标注", "Mark"),
            Self::Audio => i18n.tr("音频", "Audio"),
            Self::Watermark => i18n.tr("水印", "Logo"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BackdropCategory {
    All = 0,
    Dark = 1,
    Light = 2,
    Scene = 3,
    Mesh = 4,
    Custom = 5,
}

impl BackdropCategory {
    pub const ALL: [BackdropCategory; 6] = [
        Self::All,
        Self::Dark,
        Self::Light,
        Self::Scene,
        Self::Mesh,
        Self::Custom,
    ];

    pub fn label(self) -> String {
        let i18n = OverlayI18n::global();
        match self {
            Self::All => i18n.tr("全部", "All"),
            Self::Dark => i18n.tr("深色", "Dark"),
            Self::Light => i18n.tr("浅色", "Light"),
            Self::Scene => i18n.tr("场景", "Scene"),
            Self::Mesh => i18n.tr("弥散", "Mesh"),
            Self::Custom => i18n.tr("图片", "Custom"),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct BackdropPreset {
    pub id: usize,
    pub key: &'static str,
    pub category: BackdropCategory,
    pub c0: u32,
    pub c1: u32,
    pub accent: u32,
}

pub(crate) const BACKDROP_CATALOG: [BackdropPreset; 28] = [
    BackdropPreset { id: 0, key: "abyssal_indigo", category: BackdropCategory::Dark, c0: 0xFF161C3E, c1: 0xFF302E76, accent: 0xFF3E5CA8 },
    BackdropPreset { id: 1, key: "obsidian_gold", category: BackdropCategory::Dark, c0: 0xFF1A1618, c1: 0xFF48362A, accent: 0xFFA8763E },
    BackdropPreset { id: 2, key: "aurora_night", category: BackdropCategory::Dark, c0: 0xFF1E1B4B, c1: 0xFF312E81, accent: 0xFF818CF8 },
    BackdropPreset { id: 3, key: "studio_slate", category: BackdropCategory::Dark, c0: 0xFF282E38, c1: 0xFF384456, accent: 0xFF4A5C72 },
    BackdropPreset { id: 4, key: "midnight_graphite", category: BackdropCategory::Dark, c0: 0xFF18181B, c1: 0xFF27272A, accent: 0xFFA1A1AA },
    BackdropPreset { id: 5, key: "crimson_velvet", category: BackdropCategory::Dark, c0: 0xFF2A0A18, c1: 0xFF4C0519, accent: 0xFFFB7185 },
    BackdropPreset { id: 6, key: "pure_minimal", category: BackdropCategory::Light, c0: 0xFFF3F5F6, c1: 0xFFF0ECEA, accent: 0xFFF8F4F2 },
    BackdropPreset { id: 7, key: "paper_chalk", category: BackdropCategory::Light, c0: 0xFFFFFBEB, c1: 0xFFFEF3C7, accent: 0xFFF59E0B },
    BackdropPreset { id: 8, key: "mint_porcelain", category: BackdropCategory::Light, c0: 0xFFE4F4EC, c1: 0xFFD4EEF8, accent: 0xFFF6EBDC },
    BackdropPreset { id: 9, key: "airy_glacier", category: BackdropCategory::Light, c0: 0xFFEFF6FF, c1: 0xFFDBEAFE, accent: 0xFF3B82F6 },
    BackdropPreset { id: 10, key: "blush_silk", category: BackdropCategory::Light, c0: 0xFFFDF2F8, c1: 0xFFFCE7F3, accent: 0xFFEC4899 },
    BackdropPreset { id: 11, key: "lavender_mist", category: BackdropCategory::Light, c0: 0xFFF5F3FF, c1: 0xFFEDE9FE, accent: 0xFF8B5CF6 },
    BackdropPreset { id: 12, key: "mesh_champagne_gold", category: BackdropCategory::Mesh, c0: 0xFFECCEB2, c1: 0xFFDAE490, accent: 0xFFF6E2D0 },
    BackdropPreset { id: 13, key: "mesh_violet_rose", category: BackdropCategory::Mesh, c0: 0xFF1F1638, c1: 0xFF7C3AED, accent: 0xFFF43F5E },
    BackdropPreset { id: 14, key: "mesh_emerald_sky", category: BackdropCategory::Mesh, c0: 0xFF064E3B, c1: 0xFF0284C7, accent: 0xFF34D399 },
    BackdropPreset { id: 15, key: "mesh_amber_coral", category: BackdropCategory::Mesh, c0: 0xFF431407, c1: 0xFF9A3412, accent: 0xFFFB923C },
    BackdropPreset { id: 16, key: "mesh_teal_slate", category: BackdropCategory::Mesh, c0: 0xFF1E293B, c1: 0xFF0F766E, accent: 0xFF38BDF8 },
    BackdropPreset { id: 17, key: "mesh_plum_gold", category: BackdropCategory::Mesh, c0: 0xFF311042, c1: 0xFFBE185D, accent: 0xFFFBBF24 },
    BackdropPreset { id: 18, key: "scene_cyber_navy", category: BackdropCategory::Scene, c0: 0xFF0A192F, c1: 0xFF172A45, accent: 0xFF64FFDA },
    BackdropPreset { id: 19, key: "scene_dusk_plum", category: BackdropCategory::Scene, c0: 0xFF1A1C2C, c1: 0xFF4A2545, accent: 0xFFFF9F1C },
    BackdropPreset { id: 20, key: "scene_arctic_fjord", category: BackdropCategory::Scene, c0: 0xFF0F2027, c1: 0xFF2C5364, accent: 0xFF7DD3FC },
    BackdropPreset { id: 21, key: "scene_graphite_pro", category: BackdropCategory::Scene, c0: 0xFF232526, c1: 0xFF414345, accent: 0xFFCBD5E1 },
    BackdropPreset { id: 22, key: "scene_midnight_blue", category: BackdropCategory::Scene, c0: 0xFF141E30, c1: 0xFF243B55, accent: 0xFF60A5FA },
    BackdropPreset { id: 23, key: "light_sky_breeze", category: BackdropCategory::Light, c0: 0xFFE0F2FE, c1: 0xFFBAE6FD, accent: 0xFF0284C7 },
    BackdropPreset { id: 24, key: "dark_carbon_indigo", category: BackdropCategory::Dark, c0: 0xFF090D16, c1: 0xFF111827, accent: 0xFF6366F1 },
    BackdropPreset { id: 25, key: "mesh_ocean_electric", category: BackdropCategory::Mesh, c0: 0xFF172554, c1: 0xFF3B82F6, accent: 0xFF22D3EE },
    BackdropPreset { id: 26, key: "scene_nordic_mist", category: BackdropCategory::Scene, c0: 0xFF0D1B2A, c1: 0xFF415A77, accent: 0xFFE0E1DD },
    BackdropPreset { id: 27, key: "light_orchid_tint", category: BackdropCategory::Light, c0: 0xFFFAF5FF, c1: 0xFFF3E8FF, accent: 0xFFA855F7 },
];

pub(crate) const ANNOT_COLOR_SWATCHES: [u32; 8] = [
    0xFFEF4444,
    0xFFF59E0B,
    0xFF10B981,
    0xFF0EA5E9,
    0xFF6366F1,
    0xFFEC4899,
    0xFFFFFFFF,
    0xFF111827,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SliderId {
    Padding,
    BorderWidth,
    CornerRadius,
    Shadow,
    BgBlur,
    ZoomFactor,
    ZoomPacing,
    AutoZoomSensitivity,
    FocusDim,
    AudioGain,
    MicGain,
    WatermarkScale,
    WatermarkOpacity,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DrawerAction {
    RailTab(DrawerTab),
    ToggleCollapse,
    Aspect(StudioAspectRatio),
    ToggleAutoFrame,
    Slider(SliderId),
    CycleBorderColor,
    BackdropCat(BackdropCategory),
    SelectBackdropPreset(usize),
    PickCustomBackdrop,
    ZoomMode(StudioZoomMode),
    ZoomPreset(StudioZoomPreset),
    ToggleLockCameraWhileZoomed,
    ToggleMotionBlur,
    ToggleSmoothCursor,
    CursorScale(f32),
    ToggleCursorHalo,
    ToggleClickRipple,
    ClickEffect(StudioClickEffectStyle),
    SelectAnnotTool(StudioAnnotationKind),
    SelectAnnotColor(u32),
    EditAnnotText,
    ToggleAudioMute,
    ToggleAutoCaptions,
    ToggleWatermark,
    WatermarkMode(u8),
    PickWatermarkLogo,
    WatermarkAnchor(u8),
    EditWatermarkText,
    InsertWatermarkToken(u8),
}

#[derive(Debug, Clone)]
pub(crate) struct DrawerControlHit {
    pub rect: D2D_RECT_F,
    pub action: DrawerAction,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct DrawerHitLayout {
    pub rail_rect: D2D_RECT_F,
    pub drawer_rect: D2D_RECT_F,
    pub content_max_scroll: f32,
    pub controls: Vec<DrawerControlHit>,
}

pub(crate) fn compute_drawer_width(total_w: f32, collapsed: bool) -> f32 {
    if collapsed {
        0.0
    } else {
        safe_clamp_f32((total_w - RAIL_WIDTH_DIP) * 0.232, 286.0, 336.0)
    }
}

pub(crate) fn compute_drawer_layout(
    total_w: f32,
    header_h: f32,
    body_h: f32,
    snap: &StudioPreviewSnapshot,
    scroll_y: f32,
) -> DrawerHitLayout {
    let rtl = OverlayI18n::global().is_rtl();
    let drawer_w = compute_drawer_width(total_w, snap.drawer_collapsed);
    let rail_x = if rtl { total_w - RAIL_WIDTH_DIP } else { 0.0 };
    let drawer_x = if rtl {
        total_w - RAIL_WIDTH_DIP - drawer_w
    } else {
        RAIL_WIDTH_DIP
    };

    let mut lo = DrawerHitLayout {
        rail_rect: rect_xywh(rail_x, header_h, RAIL_WIDTH_DIP, body_h),
        drawer_rect: rect_xywh(drawer_x, header_h, drawer_w, body_h),
        content_max_scroll: 0.0,
        controls: Vec::new(),
    };

    for (idx, tab) in DrawerTab::ALL.iter().enumerate() {
        let ty = header_h + 12.0 + (idx as f32) * 54.0;
        if ty + 48.0 < header_h + body_h - 46.0 {
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(rail_x + 5.0, ty, RAIL_WIDTH_DIP - 10.0, 48.0),
                action: DrawerAction::RailTab(*tab),
            });
        }
    }
    lo.controls.push(DrawerControlHit {
        rect: rect_xywh(rail_x + 8.0, header_h + body_h - 42.0, RAIL_WIDTH_DIP - 16.0, 32.0),
        action: DrawerAction::ToggleCollapse,
    });

    if snap.drawer_collapsed || drawer_w < 120.0 {
        return lo;
    }

    let pad = 12.0;
    let x = drawer_x + pad;
    let cw = (drawer_w - pad * 2.0).max(120.0);
    let content_top = header_h + 44.0;
    let mut y = content_top;
    let rail_ctrl_count = lo.controls.len();

    fn add_slider(controls: &mut Vec<DrawerControlHit>, x: f32, cw: f32, y_cur: &mut f32, sid: SliderId) {
        controls.push(DrawerControlHit {
            rect: rect_xywh(x, *y_cur + 20.0, cw, 20.0),
            action: DrawerAction::Slider(sid),
        });
        *y_cur += 44.0;
    }

    match snap.active_drawer {
        DrawerTab::Background => {
            let aspects = [
                StudioAspectRatio::Original,
                StudioAspectRatio::Ratio16x9,
                StudioAspectRatio::Ratio9x16,
                StudioAspectRatio::Ratio4x3,
                StudioAspectRatio::Ratio1x1,
            ];
            let chip_w = (cw - 16.0) / 5.0;
            for (i, a) in aspects.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * (chip_w + 4.0), y + 20.0, chip_w, 26.0),
                    action: DrawerAction::Aspect(*a),
                });
            }
            y += 54.0;

            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleAutoFrame,
            });
            y += 34.0;

            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::Padding);
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y + 20.0, cw - 28.0, 20.0),
                action: DrawerAction::Slider(SliderId::BorderWidth),
            });
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x + cw - 22.0, y + 18.0, 22.0, 22.0),
                action: DrawerAction::CycleBorderColor,
            });
            y += 44.0;

            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::CornerRadius);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::Shadow);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::BgBlur);

            let cat_w = (cw - 15.0) / 6.0;
            for (i, cat) in BackdropCategory::ALL.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * (cat_w + 3.0), y + 4.0, cat_w, 24.0),
                    action: DrawerAction::BackdropCat(*cat),
                });
            }
            y += 34.0;

            let cols = 4usize;
            let gap = 6.0;
            let card_w = (cw - gap * (cols as f32 - 1.0)) / cols as f32;
            let card_h = 28.0;
            let filtered: Vec<&BackdropPreset> = BACKDROP_CATALOG
                .iter()
                .filter(|p| {
                    snap.backdrop_category == BackdropCategory::All
                        || p.category == snap.backdrop_category
                })
                .collect();
            let max_rows = 8usize;
            let max_slots = max_rows * cols;
            if snap.backdrop_category == BackdropCategory::Custom {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x, y, cw, 34.0),
                    action: DrawerAction::PickCustomBackdrop,
                });
                y += 42.0;
            } else {
                let mut slot_idx = 0usize;
                for preset in filtered.iter().take(max_slots.saturating_sub(1)) {
                    let row = slot_idx / cols;
                    let col = slot_idx % cols;
                    lo.controls.push(DrawerControlHit {
                        rect: rect_xywh(
                            x + col as f32 * (card_w + gap),
                            y + row as f32 * (card_h + gap),
                            card_w,
                            card_h,
                        ),
                        action: DrawerAction::SelectBackdropPreset(preset.id),
                    });
                    slot_idx += 1;
                }
                let row = slot_idx / cols;
                let col = slot_idx % cols;
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(
                        x + col as f32 * (card_w + gap),
                        y + row as f32 * (card_h + gap),
                        card_w,
                        card_h,
                    ),
                    action: DrawerAction::PickCustomBackdrop,
                });
                y += ((row + 1) as f32) * (card_h + gap) + 8.0;
            }
        }
        DrawerTab::Camera => {
            let modes = [
                StudioZoomMode::None,
                StudioZoomMode::Zoom2D,
                StudioZoomMode::Motion3D,
            ];
            let mw = (cw - 8.0) / 3.0;
            for (i, m) in modes.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * (mw + 4.0), y + 20.0, mw, 28.0),
                    action: DrawerAction::ZoomMode(*m),
                });
            }
            y += 58.0;

            let presets = [
                StudioZoomPreset::Gentle,
                StudioZoomPreset::Balanced,
                StudioZoomPreset::Dynamic,
            ];
            for (i, p) in presets.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * (mw + 4.0), y + 20.0, mw, 28.0),
                    action: DrawerAction::ZoomPreset(*p),
                });
            }
            y += 58.0;

            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::ZoomFactor);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::ZoomPacing);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::AutoZoomSensitivity);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::FocusDim);

            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleLockCameraWhileZoomed,
            });
            y += 34.0;
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleMotionBlur,
            });
        }
        DrawerTab::Cursor => {
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleSmoothCursor,
            });
            y += 38.0;

            let scales = [1.0f32, 1.35, 1.7];
            let sw = (cw - 8.0) / 3.0;
            for (i, s) in scales.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * (sw + 4.0), y + 20.0, sw, 28.0),
                    action: DrawerAction::CursorScale(*s),
                });
            }
            y += 58.0;

            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleCursorHalo,
            });
            y += 34.0;
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleClickRipple,
            });
            y += 40.0;

            let effects = [
                StudioClickEffectStyle::CrystalPulse,
                StudioClickEffectStyle::SoftTouch,
                StudioClickEffectStyle::DualRipple,
                StudioClickEffectStyle::TactileOnly,
            ];
            let ew = (cw - 6.0) / 2.0;
            for (i, ef) in effects.iter().enumerate() {
                let row = i / 2;
                let col = i % 2;
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + col as f32 * (ew + 6.0), y + 22.0 + row as f32 * 34.0, ew, 28.0),
                    action: DrawerAction::ClickEffect(*ef),
                });
            }
        }
        DrawerTab::Annotations => {
            let tools = [
                StudioAnnotationKind::Rectangle,
                StudioAnnotationKind::CircleRing,
                StudioAnnotationKind::Arrow,
                StudioAnnotationKind::Text,
                StudioAnnotationKind::StepBadge,
                StudioAnnotationKind::BlurMask,
                StudioAnnotationKind::Spotlight,
                StudioAnnotationKind::Magnifier,
            ];
            let tw = (cw - 6.0) / 2.0;
            for (i, kind) in tools.iter().enumerate() {
                let row = i / 2;
                let col = i % 2;
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + col as f32 * (tw + 6.0), y + 4.0 + row as f32 * 36.0, tw, 30.0),
                    action: DrawerAction::SelectAnnotTool(*kind),
                });
            }
            y += 156.0;

            let dot_gap = (cw - 8.0 * 24.0) / 7.0;
            for (i, col_val) in ANNOT_COLOR_SWATCHES.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * (24.0 + dot_gap), y + 22.0, 24.0, 24.0),
                    action: DrawerAction::SelectAnnotColor(*col_val),
                });
            }
            y += 58.0;

            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y + 20.0, cw, 32.0),
                action: DrawerAction::EditAnnotText,
            });
        }
        DrawerTab::Audio => {
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleAudioMute,
            });
            y += 40.0;
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::AudioGain);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::MicGain);
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y + 6.0, cw, 28.0),
                action: DrawerAction::ToggleAutoCaptions,
            });
        }
        DrawerTab::Watermark => {
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleWatermark,
            });
            y += 38.0;

            let mw = (cw - 8.0) / 3.0;
            for i in 0..3u8 {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * (mw + 4.0), y + 20.0, mw, 26.0),
                    action: DrawerAction::WatermarkMode(i),
                });
            }
            y += 54.0;

            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y + 20.0, cw, 30.0),
                action: DrawerAction::EditWatermarkText,
            });
            y += 56.0;

            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::PickWatermarkLogo,
            });
            y += 36.0;

            let tw = (cw - 8.0) / 3.0;
            for i in 0..6u8 {
                let row = (i / 3) as f32;
                let col = (i % 3) as f32;
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + col * (tw + 4.0), y + row * 28.0, tw, 24.0),
                    action: DrawerAction::InsertWatermarkToken(i),
                });
            }
            y += 64.0;

            let aw = (cw - 16.0) / 5.0;
            for i in 0..5u8 {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * (aw + 4.0), y + 18.0, aw, 24.0),
                    action: DrawerAction::WatermarkAnchor(i),
                });
            }
            y += 50.0;

            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::WatermarkScale);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::WatermarkOpacity);
        }
    }

    let max_bottom = lo
        .controls
        .iter()
        .skip(rail_ctrl_count)
        .map(|c| c.rect.bottom)
        .fold(y, f32::max);
    let visible_bottom = header_h + body_h - 10.0;
    lo.content_max_scroll = (max_bottom - visible_bottom).max(0.0);
    let eff_scroll = safe_clamp_f32(scroll_y, 0.0, lo.content_max_scroll);
    if eff_scroll > 0.01 {
        for ctrl in lo.controls.iter_mut().skip(rail_ctrl_count) {
            ctrl.rect.top -= eff_scroll;
            ctrl.rect.bottom -= eff_scroll;
        }
    }

    lo
}

pub(crate) fn hit_test_drawer(lo: &DrawerHitLayout, x: f32, y: f32) -> Option<HoverPart> {
    let content_top = lo.drawer_rect.top + 38.0;
    for (idx, ctrl) in lo.controls.iter().enumerate() {
        let is_rail = matches!(
            ctrl.action,
            DrawerAction::RailTab(_) | DrawerAction::ToggleCollapse
        );
        if !is_rail && (y < content_top || y > lo.drawer_rect.bottom) {
            continue;
        }
        if hit_rect(ctrl.rect, x, y) {
            return Some(HoverPart::DrawerControl(idx));
        }
    }
    None
}

// ── 抽屉 D2D 绘制 ─────────────────────────────────────────────────────────────

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_drawers(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    snap: &StudioPreviewSnapshot,
    lo: &DrawerHitLayout,
    hovered: &HoverPart,
    selected_annot_idx: Option<usize>,
    inline_target: InlineEditTarget,
    inline_buf: &str,
) {
    let i18n = OverlayI18n::global();

    fill_pill(rt, brush, lo.rail_rect, 0.0, pal.panel_bg);
    for (idx, ctrl) in lo.controls.iter().enumerate() {
        let is_hov = *hovered == HoverPart::DrawerControl(idx);
        match ctrl.action {
            DrawerAction::RailTab(tab) => {
                let active = !snap.drawer_collapsed && snap.active_drawer == tab;
                let bg = if active {
                    pal.accent_soft
                } else if is_hov {
                    pal.hover_bg
                } else {
                    D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }
                };
                let bd = if active { pal.accent } else { D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 } };
                fill_stroke_pill(rt, brush, ctrl.rect, 8.0, bg, bd, if active { 1.2 } else { 0.0 });
                let fg = if active { pal.accent_text } else { pal.text_secondary };
                draw_studio_icon(
                    gfx,
                    rt,
                    brush,
                    tab.icon(),
                    rect_xywh(ctrl.rect.left, ctrl.rect.top + 4.0, ctrl.rect.right - ctrl.rect.left, 22.0),
                    16.0,
                    fg,
                );
                draw_studio_text(
                    gfx,
                    rt,
                    &tab.label(),
                    rect_xywh(ctrl.rect.left, ctrl.rect.top + 26.0, ctrl.rect.right - ctrl.rect.left, 20.0),
                    11.8,
                    fg,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    if active { TextWeight::SemiBold } else { TextWeight::Medium },
                    false,
                );
            }
            DrawerAction::ToggleCollapse => {
                fill_stroke_pill(
                    rt,
                    brush,
                    ctrl.rect,
                    8.0,
                    if is_hov { pal.hover_bg } else { pal.control_bg },
                    pal.border,
                    1.0,
                );
                draw_studio_icon(
                    gfx,
                    rt,
                    brush,
                    if snap.drawer_collapsed {
                        StudioIcon::ExpandRight
                    } else {
                        StudioIcon::CollapseLeft
                    },
                    ctrl.rect,
                    15.0,
                    pal.text_primary,
                );
            }
            _ => {}
        }
    }

    if snap.drawer_collapsed || (lo.drawer_rect.right - lo.drawer_rect.left) < 120.0 {
        return;
    }

    fill_stroke_pill(rt, brush, lo.drawer_rect, 0.0, pal.card_bg, pal.hairline, 1.0);
    let title = match snap.active_drawer {
        DrawerTab::Background => i18n.tr("画布与背景", "Canvas & Background"),
        DrawerTab::Camera => i18n.tr("运镜与缩放", "Camera & Zoom"),
        DrawerTab::Cursor => i18n.tr("光标与点击动效", "Cursor & Click"),
        DrawerTab::Annotations => i18n.tr("画面标注工具", "Stage Annotations"),
        DrawerTab::Audio => i18n.tr("音频与字幕", "Audio & Captions"),
        DrawerTab::Watermark => i18n.tr("品牌与安全水印", "Watermark & DLP"),
    };
    draw_studio_text(
        gfx,
        rt,
        &title,
        rect_xywh(
            lo.drawer_rect.left + 12.0,
            lo.drawer_rect.top + 8.0,
            lo.drawer_rect.right - lo.drawer_rect.left - 24.0,
            28.0,
        ),
        13.5,
        pal.text_primary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Bold,
        false,
    );

    let clip_rc = D2D_RECT_F {
        left: lo.drawer_rect.left,
        top: lo.drawer_rect.top + 38.0,
        right: lo.drawer_rect.right,
        bottom: lo.drawer_rect.bottom,
    };
    unsafe { rt.PushAxisAlignedClip(&clip_rc, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    let rc = &snap.render_config;
    let cur_preset_id = backdrop_preset_by_key(&rc.background_preset_key).id;

    for (idx, ctrl) in lo.controls.iter().enumerate() {
        let is_hov = *hovered == HoverPart::DrawerControl(idx);
        let r = ctrl.rect;
        match ctrl.action {
            DrawerAction::RailTab(_) | DrawerAction::ToggleCollapse => {}
            DrawerAction::Aspect(a) => {
                if a == StudioAspectRatio::Original {
                    draw_section_label(gfx, rt, pal, rect_xywh(r.left, r.top - 18.0, 180.0, 16.0), &i18n.tr("输出比例", "Aspect Ratio"));
                }
                let lbl = match a {
                    StudioAspectRatio::Original => i18n.tr("原比例", "Orig"),
                    StudioAspectRatio::Ratio16x9 => "16:9".to_string(),
                    StudioAspectRatio::Ratio9x16 => "9:16".to_string(),
                    StudioAspectRatio::Ratio4x3 => "4:3".to_string(),
                    StudioAspectRatio::Ratio1x1 => "1:1".to_string(),
                };
                draw_chip(gfx, rt, brush, pal, r, &lbl, rc.aspect_ratio == a, is_hov);
            }
            DrawerAction::ToggleAutoFrame => {
                draw_toggle_row(gfx, rt, brush, pal, r, &i18n.tr("自动构图留白", "Auto Frame"), rc.auto_frame_enabled, is_hov);
            }
            DrawerAction::Slider(sid) => {
                let (lbl, val_txt, t) = slider_meta(sid, snap);
                draw_section_label(gfx, rt, pal, rect_xywh(r.left, r.top - 18.0, (r.right - r.left - 56.0).max(40.0), 16.0), &lbl);
                draw_studio_text(
                    gfx,
                    rt,
                    &val_txt,
                    rect_xywh(r.right - 56.0, r.top - 18.0, 56.0, 16.0),
                    12.0,
                    pal.text_secondary,
                    TextAlign::Trailing,
                    TextParaAlign::Center,
                    TextWeight::SemiBold,
                    true,
                );
                draw_mini_slider(rt, brush, pal, r, t, is_hov);
            }
            DrawerAction::CycleBorderColor => {
                let c = color_from_hex(&rc.inset_border_color_hex, 0xFFFFFFFF);
                fill_stroke_pill(rt, brush, r, 11.0, c, if is_hov { pal.accent } else { pal.border }, 1.5);
            }
            DrawerAction::BackdropCat(cat) => {
                draw_chip(gfx, rt, brush, pal, r, &cat.label(), snap.backdrop_category == cat, is_hov);
            }
            DrawerAction::SelectBackdropPreset(id) => {
                let preset = &BACKDROP_CATALOG[id.min(BACKDROP_CATALOG.len() - 1)];
                let sel = cur_preset_id == id && rc.custom_background_path.is_empty();
                fill_stroke_pill(
                    rt,
                    brush,
                    r,
                    6.0,
                    rgba_u32(preset.c0),
                    if sel { pal.accent } else if is_hov { pal.text_secondary } else { pal.border },
                    if sel { 2.0 } else { 1.0 },
                );
                let inner = rect_xywh(r.left + (r.right - r.left) * 0.48, r.top + 3.0, (r.right - r.left) * 0.46, r.bottom - r.top - 6.0);
                fill_pill(rt, brush, inner, 4.0, rgba_u32(preset.c1));
                let dot = rect_xywh(r.left + 5.0, r.top + 5.0, 7.0, 7.0);
                fill_pill(rt, brush, dot, 3.5, rgba_u32(preset.accent));
            }
            DrawerAction::PickCustomBackdrop => {
                let has_custom = !rc.custom_background_path.is_empty();
                draw_chip(gfx, rt, brush, pal, r, &i18n.tr("+选图", "+Img"), has_custom, is_hov);
            }
            DrawerAction::ZoomMode(m) => {
                if m == StudioZoomMode::None {
                    draw_section_label(gfx, rt, pal, rect_xywh(r.left, r.top - 18.0, 180.0, 16.0), &i18n.tr("智能运镜模式", "Camera Mode"));
                }
                let lbl = match m {
                    StudioZoomMode::None => i18n.tr("关闭", "Off"),
                    StudioZoomMode::Zoom2D => i18n.tr("2D 推拉", "2D Zoom"),
                    StudioZoomMode::Motion3D => i18n.tr("3D 运镜", "3D Motion"),
                };
                draw_chip(gfx, rt, brush, pal, r, &lbl, rc.zoom_mode == m, is_hov);
            }
            DrawerAction::ZoomPreset(p) => {
                if p == StudioZoomPreset::Gentle {
                    draw_section_label(gfx, rt, pal, rect_xywh(r.left, r.top - 18.0, 180.0, 16.0), &i18n.tr("运镜节奏预设", "Motion Preset"));
                }
                let lbl = match p {
                    StudioZoomPreset::Gentle => i18n.tr("舒缓", "Gentle"),
                    StudioZoomPreset::Balanced => i18n.tr("均衡", "Balanced"),
                    StudioZoomPreset::Dynamic => i18n.tr("动感", "Dynamic"),
                };
                let cur_p = if rc.zoom_pacing < 0.42 {
                    StudioZoomPreset::Gentle
                } else if rc.zoom_pacing < 0.7 {
                    StudioZoomPreset::Balanced
                } else {
                    StudioZoomPreset::Dynamic
                };
                draw_chip(gfx, rt, brush, pal, r, &lbl, cur_p == p, is_hov);
            }
            DrawerAction::ToggleLockCameraWhileZoomed => {
                draw_toggle_row(gfx, rt, brush, pal, r, &i18n.tr("放大时锁定视口", "Lock Camera on Zoom"), rc.lock_camera_while_zoomed, is_hov);
            }
            DrawerAction::ToggleMotionBlur => {
                draw_toggle_row(gfx, rt, brush, pal, r, &i18n.tr("推拉运动模糊", "Motion Blur"), rc.motion_blur_enabled, is_hov);
            }
            DrawerAction::ToggleSmoothCursor => {
                draw_toggle_row(gfx, rt, brush, pal, r, &i18n.tr("平滑矢量光标", "Smooth Vector Cursor"), rc.smooth_cursor_enabled, is_hov);
            }
            DrawerAction::CursorScale(sc) => {
                if (sc - 1.0).abs() < 0.05 {
                    draw_section_label(gfx, rt, pal, rect_xywh(r.left, r.top - 18.0, 180.0, 16.0), &i18n.tr("光标倍率", "Cursor Scale"));
                }
                let active = (rc.cursor_scale - sc).abs() < 0.12;
                draw_chip(gfx, rt, brush, pal, r, &format!("{sc:.2}x").replace(".00x", ".0x"), active, is_hov);
            }
            DrawerAction::ToggleCursorHalo => {
                draw_toggle_row(gfx, rt, brush, pal, r, &i18n.tr("光标聚光光环", "Cursor Halo"), rc.cursor_highlight_halo, is_hov);
            }
            DrawerAction::ToggleClickRipple => {
                draw_toggle_row(gfx, rt, brush, pal, r, &i18n.tr("点击波纹反馈", "Click Effect"), rc.show_click_ripple, is_hov);
            }
            DrawerAction::ClickEffect(ef) => {
                if ef == StudioClickEffectStyle::CrystalPulse {
                    draw_section_label(gfx, rt, pal, rect_xywh(r.left, r.top - 18.0, 180.0, 16.0), &i18n.tr("点击动效样式", "Click Style"));
                }
                let lbl = match ef {
                    StudioClickEffectStyle::CrystalPulse => i18n.tr("晶莹光环", "Crystal"),
                    StudioClickEffectStyle::SoftTouch => i18n.tr("柔光轻触", "Soft Touch"),
                    StudioClickEffectStyle::DualRipple => i18n.tr("双层波纹", "Dual Ripple"),
                    StudioClickEffectStyle::TactileOnly => i18n.tr("极简触感", "Tactile Only"),
                };
                draw_chip(gfx, rt, brush, pal, r, &lbl, rc.click_effect_style == ef, is_hov);
            }
            DrawerAction::SelectAnnotTool(kind) => {
                let active = snap.active_annot_tool == kind;
                let (icon, lbl) = annot_tool_meta(kind);
                fill_stroke_pill(
                    rt,
                    brush,
                    r,
                    7.0,
                    if active { pal.accent_soft } else if is_hov { pal.hover_bg } else { pal.control_bg },
                    if active { pal.accent } else { pal.border },
                    if active { 1.3 } else { 1.0 },
                );
                let fg = if active { pal.accent_text } else { pal.text_primary };
                draw_studio_icon(gfx, rt, brush, icon, rect_xywh(r.left + 6.0, r.top, 22.0, r.bottom - r.top), 14.0, fg);
                draw_studio_text(
                    gfx,
                    rt,
                    &lbl,
                    rect_xywh(r.left + 30.0, r.top, (r.right - r.left - 34.0).max(8.0), r.bottom - r.top),
                    12.0,
                    fg,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    TextWeight::SemiBold,
                    false,
                );
            }
            DrawerAction::SelectAnnotColor(argb) => {
                if argb == ANNOT_COLOR_SWATCHES[0] {
                    draw_section_label(gfx, rt, pal, rect_xywh(r.left, r.top - 18.0, 180.0, 16.0), &i18n.tr("标注画笔色板", "Stroke Color"));
                }
                let sel = snap.active_annot_color == argb;
                fill_stroke_pill(
                    rt,
                    brush,
                    r,
                    12.0,
                    rgba_u32(argb),
                    if sel { pal.accent } else if is_hov { pal.text_primary } else { pal.border },
                    if sel { 2.2 } else { 1.0 },
                );
            }
            DrawerAction::EditAnnotText => {
                draw_section_label(gfx, rt, pal, rect_xywh(r.left, r.top - 18.0, 220.0, 16.0), &i18n.tr("选中标注文本内容（点击画布添加）", "Selected Text (Click Stage to Add)"));
                let editing = matches!(inline_target, InlineEditTarget::AnnotationText(_));
                let txt = if editing {
                    format!("{inline_buf}|")
                } else if let Some(ai) = selected_annot_idx
                    && let Some(item) = snap.timeline.annotations.get(ai)
                {
                    if item.text.is_empty() {
                        i18n.tr("当前标注无文本", "No text on selection")
                    } else {
                        item.text.clone()
                    }
                } else {
                    i18n.tr("点击画布放置标注", "Click stage to place annotation")
                };
                draw_text_field_box(gfx, rt, brush, pal, r, &txt, editing, is_hov);
            }
            DrawerAction::ToggleAudioMute => {
                draw_toggle_row(gfx, rt, brush, pal, r, &i18n.tr("预览音频静音", "Mute Preview Audio"), snap.preview_muted, is_hov);
            }
            DrawerAction::ToggleAutoCaptions => {
                draw_toggle_row(gfx, rt, brush, pal, r, &i18n.tr("智能语音字幕轨", "Auto Captions"), rc.auto_captions_enabled, is_hov);
            }
            DrawerAction::ToggleWatermark => {
                draw_toggle_row(gfx, rt, brush, pal, r, &i18n.tr("启用导出水印", "Enable Watermark"), rc.watermark.enabled, is_hov);
            }
            DrawerAction::WatermarkMode(m) => {
                if m == 0 {
                    draw_section_label(gfx, rt, pal, rect_xywh(r.left, r.top - 18.0, 180.0, 16.0), &i18n.tr("水印形态", "Watermark Mode"));
                }
                let lbl = match m {
                    0 => i18n.tr("图标", "Logo"),
                    1 => i18n.tr("角标", "Corner"),
                    _ => i18n.tr("平铺", "Tiled"),
                };
                draw_chip(gfx, rt, brush, pal, r, &lbl, rc.watermark.mode == m as i32, is_hov);
            }
            DrawerAction::EditWatermarkText => {
                draw_section_label(gfx, rt, pal, rect_xywh(r.left, r.top - 18.0, 180.0, 16.0), &i18n.tr("水印文本模板", "Template Text"));
                let editing = inline_target == InlineEditTarget::WatermarkText;
                let txt = if editing {
                    format!("{inline_buf}|")
                } else if rc.watermark.text_template.is_empty() {
                    i18n.tr("输入水印文本或使用变量...", "Enter watermark text...")
                } else {
                    rc.watermark.text_template.clone()
                };
                draw_text_field_box(gfx, rt, brush, pal, r, &txt, editing, is_hov);
            }
            DrawerAction::PickWatermarkLogo => {
                let lbl = if rc.watermark.image_path_utf8.is_empty() {
                    i18n.tr("选择水印 Logo 图片...", "Pick Logo Image...")
                } else {
                    i18n.tr("更换水印 Logo 图片", "Change Logo Image")
                };
                draw_chip(gfx, rt, brush, pal, r, &lbl, !rc.watermark.image_path_utf8.is_empty(), is_hov);
            }
            DrawerAction::InsertWatermarkToken(ti) => {
                let lbl = match ti {
                    0 => "+User",
                    1 => "+Host",
                    2 => "+Date",
                    3 => "CONFID",
                    4 => "+Line",
                    _ => "2-Line",
                };
                draw_chip(gfx, rt, brush, pal, r, lbl, false, is_hov);
            }
            DrawerAction::WatermarkAnchor(a) => {
                if a == 0 {
                    draw_section_label(gfx, rt, pal, rect_xywh(r.left, r.top - 18.0, 180.0, 16.0), &i18n.tr("锚点位置", "Anchor"));
                }
                let lbl = ["TL", "TR", "BL", "BR", "CTR"][a.min(4) as usize];
                draw_chip(gfx, rt, brush, pal, r, lbl, rc.watermark.anchor == a as i32, is_hov);
            }
        }
    }

    unsafe { rt.PopAxisAlignedClip() };
}

fn slider_meta(sid: SliderId, snap: &StudioPreviewSnapshot) -> (String, String, f32) {
    let i18n = OverlayI18n::global();
    let rc = &snap.render_config;
    match sid {
        SliderId::Padding => (
            i18n.tr("画布内边距", "Padding"),
            format!("{:.0}%", rc.padding_ratio * 100.0),
            safe_clamp_f32(rc.padding_ratio / 0.28, 0.0, 1.0),
        ),
        SliderId::BorderWidth => (
            i18n.tr("玻璃内描边", "Glass Border"),
            format!("{:.1}px", rc.inset_border_width),
            safe_clamp_f32(rc.inset_border_width / 12.0, 0.0, 1.0),
        ),
        SliderId::CornerRadius => (
            i18n.tr("画面圆角", "Radius"),
            format!("{:.0}px", rc.corner_radius),
            safe_clamp_f32(rc.corner_radius / 48.0, 0.0, 1.0),
        ),
        SliderId::Shadow => (
            i18n.tr("投影强度", "Shadow"),
            format!("{:.0}%", rc.shadow_intensity * 100.0),
            safe_clamp_f32(rc.shadow_intensity, 0.0, 1.0),
        ),
        SliderId::BgBlur => (
            i18n.tr("背景模糊", "BG Blur"),
            format!("{:.0}px", rc.background_blur),
            safe_clamp_f32(rc.background_blur / 40.0, 0.0, 1.0),
        ),
        SliderId::ZoomFactor => (
            i18n.tr("聚焦放大倍率", "Zoom Factor"),
            format!("{:.2}x", rc.default_zoom_factor),
            safe_clamp_f32((rc.default_zoom_factor - 1.25) / 1.75, 0.0, 1.0),
        ),
        SliderId::ZoomPacing => (
            i18n.tr("缓动平滑度", "Easing Pacing"),
            format!("{:.0}%", rc.zoom_pacing * 100.0),
            safe_clamp_f32(rc.zoom_pacing, 0.0, 1.0),
        ),
        SliderId::AutoZoomSensitivity => (
            i18n.tr("点击聚集灵敏度", "Auto Sensitivity"),
            format!("{:.0}%", rc.auto_zoom_sensitivity * 100.0),
            safe_clamp_f32(rc.auto_zoom_sensitivity, 0.0, 1.0),
        ),
        SliderId::FocusDim => (
            i18n.tr("非焦点压暗", "Focus Spotlight Dim"),
            format!("{:.0}%", rc.focus_spotlight_dim * 100.0),
            safe_clamp_f32(rc.focus_spotlight_dim / 0.75, 0.0, 1.0),
        ),
        SliderId::AudioGain => (
            i18n.tr("系统音轨增益", "System Gain"),
            format!("{:.0}%", snap.audio_gain * 100.0),
            safe_clamp_f32(snap.audio_gain / 2.0, 0.0, 1.0),
        ),
        SliderId::MicGain => (
            i18n.tr("麦克风增益", "Mic Gain"),
            format!("{:.0}%", snap.mic_gain * 100.0),
            safe_clamp_f32(snap.mic_gain / 2.0, 0.0, 1.0),
        ),
        SliderId::WatermarkScale => (
            i18n.tr("水印缩放", "Scale"),
            format!("{:.0}%", rc.watermark.scale * 100.0),
            safe_clamp_f32((rc.watermark.scale - 0.5) / 1.5, 0.0, 1.0),
        ),
        SliderId::WatermarkOpacity => (
            i18n.tr("水印透明度", "Opacity"),
            format!("{:.0}%", rc.watermark.opacity * 100.0),
            safe_clamp_f32(rc.watermark.opacity, 0.0, 1.0),
        ),
    }
}

fn annot_tool_meta(kind: StudioAnnotationKind) -> (StudioIcon, String) {
    let i18n = OverlayI18n::global();
    match kind {
        StudioAnnotationKind::Rectangle | StudioAnnotationKind::RoundedBox => (StudioIcon::Rect, i18n.tr("方框", "Box")),
        StudioAnnotationKind::CircleRing | StudioAnnotationKind::SketchCircle => (StudioIcon::Ellipse, i18n.tr("椭圆", "Oval")),
        StudioAnnotationKind::Arrow | StudioAnnotationKind::BoldArrow => (StudioIcon::Arrow, i18n.tr("箭头", "Arrow")),
        StudioAnnotationKind::Text | StudioAnnotationKind::TextPlain | StudioAnnotationKind::TextBubble => (StudioIcon::Text, i18n.tr("文字", "Text")),
        StudioAnnotationKind::StepBadge => (StudioIcon::Step, i18n.tr("序号", "Step")),
        StudioAnnotationKind::BlurMask => (StudioIcon::Blur, i18n.tr("马赛克", "Blur")),
        StudioAnnotationKind::Spotlight => (StudioIcon::Spotlight, i18n.tr("聚光灯", "Spot")),
        _ => (StudioIcon::Highlight, i18n.tr("聚光框", "Highlight")),
    }
}

fn draw_section_label(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    label: &str,
) {
    draw_studio_text(
        gfx,
        rt,
        label,
        r,
        12.0,
        pal.text_secondary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_chip(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    label: &str,
    active: bool,
    hovered: bool,
) {
    let bg = if active {
        pal.accent_soft
    } else if hovered {
        pal.hover_bg
    } else {
        pal.control_bg
    };
    let bd = if active { pal.accent } else { pal.border };
    fill_stroke_pill(rt, brush, r, 6.0, bg, bd, if active { 1.3 } else { 1.0 });
    draw_studio_text(
        gfx,
        rt,
        label,
        r,
        12.0,
        if active { pal.accent_text } else { pal.text_primary },
        TextAlign::Center,
        TextParaAlign::Center,
        if active { TextWeight::Bold } else { TextWeight::Medium },
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_toggle_row(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    label: &str,
    on: bool,
    hovered: bool,
) {
    fill_stroke_pill(
        rt,
        brush,
        r,
        7.0,
        if hovered { pal.hover_bg } else { pal.control_bg },
        pal.border,
        1.0,
    );
    draw_studio_text(
        gfx,
        rt,
        label,
        rect_xywh(r.left + 10.0, r.top, (r.right - r.left - 54.0).max(20.0), r.bottom - r.top),
        12.2,
        pal.text_primary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Medium,
        false,
    );
    let sw_w = 36.0;
    let sw_h = 18.0;
    let sx = r.right - sw_w - 8.0;
    let sy = (r.top + r.bottom - sw_h) * 0.5;
    fill_pill(
        rt,
        brush,
        rect_xywh(sx, sy, sw_w, sw_h),
        9.0,
        if on { pal.accent } else { pal.border },
    );
    let kx = if on { sx + sw_w - 15.0 } else { sx + 3.0 };
    fill_pill(rt, brush, rect_xywh(kx, sy + 2.5, 13.0, 13.0), 6.5, pal.on_accent);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_text_field_box(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    text: &str,
    focused: bool,
    hovered: bool,
) {
    fill_stroke_pill(
        rt,
        brush,
        r,
        7.0,
        pal.track_bg,
        if focused {
            pal.accent
        } else if hovered {
            pal.text_secondary
        } else {
            pal.border
        },
        if focused { 1.6 } else { 1.0 },
    );
    draw_studio_text(
        gfx,
        rt,
        text,
        rect_xywh(r.left + 10.0, r.top, (r.right - r.left - 18.0).max(16.0), r.bottom - r.top),
        12.2,
        if focused { pal.text_primary } else { pal.text_secondary },
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Medium,
        false,
    );
}
