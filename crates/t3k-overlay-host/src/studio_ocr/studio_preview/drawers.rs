//! 演播室左侧 6 栏精密导轨与高定参数检视抽屉（背景 / 运镜 / 光标 / 标注 / 音频 / 水印）。
//!
//! 1:1 复刻并超越 `v1.7.25` 正式版 Apple Keynote / Figma 视觉语言：
//! - 左侧导轨无硬框套娃，激活态左侧 `2.5px` 圆头垂直指示短条 + 极轻薄微雾底；
//! - 输出比例 / 背景分类 / 运镜模式 / 运镜节奏 / 光标倍率 / 水印形态 / 锚点全部使用一体式内凹 Segmented Control；
//! - 49 款真实背景缩略图 4×7（28 槽）分页画廊（加载真实 `64×64` `ID2D1Bitmap` + 悬停标题栏雅名 + `< 1/2 >` 翻页）；
//! - 18 款标注可视化微缩图形预览卡片画廊（3×6 视觉网格 + 悬停标题栏雅名）。

use std::collections::HashMap;

use t3k_capture_record::{
    STUDIO_BACKDROP_PRESETS, StudioAnnotationKind, StudioAspectRatio, StudioBackdropPreset,
    StudioClickEffectStyle, StudioZoomMode, StudioZoomPreset, resolve_studio_backdrop_preset,
    safe_clamp_f32, studio_backdrop_matches_tab,
};
use windows::Win32::Graphics::Direct2D::Common::{D2D_RECT_F, D2D1_COLOR_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_LAYER_OPTIONS_NONE, D2D1_LAYER_PARAMETERS, ID2D1Bitmap, ID2D1RenderTarget,
    ID2D1SolidColorBrush,
};
use windows_numerics::Matrix3x2;

use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

use super::annot_cards::{STUDIO_ANNOT_GALLERY, annot_kind_display_name, draw_annot_preview_card};
use super::luxury_primitives::{
    draw_precision_chip, draw_precision_segmented_cell, draw_precision_segmented_trough,
    draw_precision_slider, draw_precision_toggle_row, with_alpha,
};
use super::render::{
    StudioIcon, StudioUiPalette, color_from_hex, draw_studio_icon, draw_studio_text, fill_pill,
    fill_stroke_pill, pt, rect_xywh, rgba_u32,
};
use super::timeline::hit_rect;
use super::{HoverPart, InlineEditTarget, StudioPreviewSnapshot};

pub(crate) const RAIL_WIDTH_DIP: f32 = 54.0;
pub(crate) const BACKDROP_GALLERY_PAGE_SIZE: usize = 28;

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
            Self::Custom => i18n.tr("图片", "Img"),
        }
    }
}

#[inline]
pub(crate) fn rgb_f32_to_d2d(rgb: [f32; 3], alpha: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: (rgb[0] / 255.0).clamp(0.0, 1.0),
        g: (rgb[1] / 255.0).clamp(0.0, 1.0),
        b: (rgb[2] / 255.0).clamp(0.0, 1.0),
        a: alpha.clamp(0.0, 1.0),
    }
}

/// 解析指定预设键在 49 款官方目录 `STUDIO_BACKDROP_PRESETS` 中的下标（兼容历史别名）。
pub(crate) fn backdrop_preset_index_by_key(key: &str) -> usize {
    let resolved = resolve_studio_backdrop_preset(key);
    STUDIO_BACKDROP_PRESETS
        .iter()
        .position(|p| p.key == resolved.key)
        .unwrap_or(0)
}

#[inline]
pub(crate) fn preset_matches_category(preset: &StudioBackdropPreset, cat: BackdropCategory) -> bool {
    match cat {
        BackdropCategory::Custom => false,
        other => studio_backdrop_matches_tab(preset, other as i32),
    }
}

/// 收集当前分类下可见的预设索引列表与分页信息 `(page_items, clamped_page, total_pages)`。
pub(crate) fn collect_backdrop_page_items(
    cat: BackdropCategory,
    requested_page: usize,
) -> (Vec<usize>, usize, usize) {
    if cat == BackdropCategory::Custom {
        return (Vec::new(), 0, 1);
    }
    let filtered: Vec<usize> = STUDIO_BACKDROP_PRESETS
        .iter()
        .enumerate()
        .filter_map(|(idx, p)| preset_matches_category(p, cat).then_some(idx))
        .collect();
    // 末位追加 1 枚「+选图」卡，按 28 槽分页（4×7 网格）
    let total_slots = filtered.len() + 1;
    let total_pages = total_slots.div_ceil(BACKDROP_GALLERY_PAGE_SIZE).max(1);
    let page = requested_page.min(total_pages - 1);
    let start = page * BACKDROP_GALLERY_PAGE_SIZE;
    let end = (start + BACKDROP_GALLERY_PAGE_SIZE).min(filtered.len());
    let slice = if start < filtered.len() {
        filtered[start..end].to_vec()
    } else {
        Vec::new()
    };
    (slice, page, total_pages)
}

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
    BackdropPagePrev,
    BackdropPageNext,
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
    pub segmented_troughs: Vec<D2D_RECT_F>,
    pub backdrop_page_index: usize,
    pub backdrop_total_pages: usize,
    pub backdrop_pager_rect: Option<D2D_RECT_F>,
    pub controls: Vec<DrawerControlHit>,
}

pub(crate) fn compute_drawer_width(total_w: f32, collapsed: bool) -> f32 {
    if collapsed {
        0.0
    } else {
        safe_clamp_f32((total_w - RAIL_WIDTH_DIP) * 0.232, 288.0, 336.0)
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
        ..Default::default()
    };

    for (idx, tab) in DrawerTab::ALL.iter().enumerate() {
        let ty = header_h + 12.0 + (idx as f32) * 54.0;
        if ty + 48.0 < header_h + body_h - 46.0 {
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(rail_x + 4.0, ty, RAIL_WIDTH_DIP - 8.0, 48.0),
                action: DrawerAction::RailTab(*tab),
            });
        }
    }
    lo.controls.push(DrawerControlHit {
        rect: rect_xywh(
            rail_x + 9.0,
            header_h + body_h - 42.0,
            RAIL_WIDTH_DIP - 18.0,
            32.0,
        ),
        action: DrawerAction::ToggleCollapse,
    });

    if snap.drawer_collapsed || drawer_w < 120.0 {
        return lo;
    }

    let pad = 13.0;
    let x = drawer_x + pad;
    let cw = (drawer_w - pad * 2.0).max(120.0);
    let content_top = header_h + 44.0;
    let mut y = content_top;
    let rail_ctrl_count = lo.controls.len();

    fn add_slider(
        controls: &mut Vec<DrawerControlHit>,
        x: f32,
        cw: f32,
        y_cur: &mut f32,
        sid: SliderId,
    ) {
        controls.push(DrawerControlHit {
            rect: rect_xywh(x, *y_cur + 18.0, cw, 20.0),
            action: DrawerAction::Slider(sid),
        });
        *y_cur += 42.0;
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
            let trough_r = rect_xywh(x, y + 18.0, cw, 28.0);
            lo.segmented_troughs.push(trough_r);
            let cell_w = cw / 5.0;
            for (i, a) in aspects.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * cell_w, y + 18.0, cell_w, 28.0),
                    action: DrawerAction::Aspect(*a),
                });
            }
            y += 54.0;

            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleAutoFrame,
            });
            y += 32.0;

            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::Padding);
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y + 18.0, cw - 28.0, 20.0),
                action: DrawerAction::Slider(SliderId::BorderWidth),
            });
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x + cw - 22.0, y + 17.0, 22.0, 22.0),
                action: DrawerAction::CycleBorderColor,
            });
            y += 42.0;

            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::CornerRadius);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::Shadow);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::BgBlur);

            // 背景分类一体式凹槽
            let cat_trough = rect_xywh(x, y + 4.0, cw, 26.0);
            lo.segmented_troughs.push(cat_trough);
            let cat_w = cw / 6.0;
            for (i, cat) in BackdropCategory::ALL.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * cat_w, y + 4.0, cat_w, 26.0),
                    action: DrawerAction::BackdropCat(*cat),
                });
            }
            y += 36.0;

            // 4 列 × 7 行（28 槽分页）真实壁纸/弥散缩略图画廊
            let cols = 4usize;
            let gap = 7.0;
            let card_w = (cw - gap * (cols as f32 - 1.0)) / cols as f32;
            let card_h = (card_w * 0.64).clamp(32.0, 44.0);
            if snap.backdrop_category == BackdropCategory::Custom {
                lo.backdrop_page_index = 0;
                lo.backdrop_total_pages = 1;
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x, y, cw, 36.0),
                    action: DrawerAction::PickCustomBackdrop,
                });
                y += 44.0;
            } else {
                let (page_items, page_idx, total_pages) =
                    collect_backdrop_page_items(snap.backdrop_category, snap.backdrop_page);
                lo.backdrop_page_index = page_idx;
                lo.backdrop_total_pages = total_pages;

                let mut slot_idx = 0usize;
                for preset_idx in page_items {
                    let row = slot_idx / cols;
                    let col = slot_idx % cols;
                    lo.controls.push(DrawerControlHit {
                        rect: rect_xywh(
                            x + col as f32 * (card_w + gap),
                            y + row as f32 * (card_h + gap),
                            card_w,
                            card_h,
                        ),
                        action: DrawerAction::SelectBackdropPreset(preset_idx),
                    });
                    slot_idx += 1;
                }
                // 最后一页尾部追加「+选图」卡
                if page_idx + 1 == total_pages && slot_idx < BACKDROP_GALLERY_PAGE_SIZE {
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
                    slot_idx += 1;
                }
                let rows_used = slot_idx.div_ceil(cols).max(1);
                y += (rows_used as f32) * (card_h + gap) + 4.0;

                if total_pages > 1 {
                    let pager_r = rect_xywh(x, y, cw, 26.0);
                    lo.backdrop_pager_rect = Some(pager_r);
                    lo.controls.push(DrawerControlHit {
                        rect: rect_xywh(x, y, 56.0, 26.0),
                        action: DrawerAction::BackdropPagePrev,
                    });
                    lo.controls.push(DrawerControlHit {
                        rect: rect_xywh(x + cw - 56.0, y, 56.0, 26.0),
                        action: DrawerAction::BackdropPageNext,
                    });
                    y += 32.0;
                }
            }
        }
        DrawerTab::Camera => {
            let modes = [
                StudioZoomMode::None,
                StudioZoomMode::Zoom2D,
                StudioZoomMode::Motion3D,
            ];
            lo.segmented_troughs.push(rect_xywh(x, y + 18.0, cw, 28.0));
            let mw = cw / 3.0;
            for (i, m) in modes.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * mw, y + 18.0, mw, 28.0),
                    action: DrawerAction::ZoomMode(*m),
                });
            }
            y += 56.0;

            let presets = [
                StudioZoomPreset::Gentle,
                StudioZoomPreset::Balanced,
                StudioZoomPreset::Dynamic,
            ];
            lo.segmented_troughs.push(rect_xywh(x, y + 18.0, cw, 28.0));
            for (i, p) in presets.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * mw, y + 18.0, mw, 28.0),
                    action: DrawerAction::ZoomPreset(*p),
                });
            }
            y += 56.0;

            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::ZoomFactor);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::ZoomPacing);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::AutoZoomSensitivity);
            add_slider(&mut lo.controls, x, cw, &mut y, SliderId::FocusDim);

            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleLockCameraWhileZoomed,
            });
            y += 32.0;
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
            y += 36.0;

            let scales = [1.0f32, 1.35, 1.7];
            lo.segmented_troughs.push(rect_xywh(x, y + 18.0, cw, 28.0));
            let sw = cw / 3.0;
            for (i, s) in scales.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * sw, y + 18.0, sw, 28.0),
                    action: DrawerAction::CursorScale(*s),
                });
            }
            y += 56.0;

            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleCursorHalo,
            });
            y += 32.0;
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleClickRipple,
            });
            y += 38.0;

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
                    rect: rect_xywh(
                        x + col as f32 * (ew + 6.0),
                        y + 20.0 + row as f32 * 34.0,
                        ew,
                        28.0,
                    ),
                    action: DrawerAction::ClickEffect(*ef),
                });
            }
        }
        DrawerTab::Annotations => {
            // 18 款标注可视化微缩图形预览卡片画廊（3 列 × 6 行）
            let cols = 3usize;
            let gap = 7.0;
            let card_w = (cw - gap * (cols as f32 - 1.0)) / cols as f32;
            let card_h = 40.0;
            for (i, kind) in STUDIO_ANNOT_GALLERY.iter().enumerate() {
                let row = i / cols;
                let col = i % cols;
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(
                        x + col as f32 * (card_w + gap),
                        y + 4.0 + row as f32 * (card_h + gap),
                        card_w,
                        card_h,
                    ),
                    action: DrawerAction::SelectAnnotTool(*kind),
                });
            }
            let rows = STUDIO_ANNOT_GALLERY.len().div_ceil(cols);
            y += (rows as f32) * (card_h + gap) + 12.0;

            let dot_gap = (cw - 8.0 * 24.0) / 7.0;
            for (i, col_val) in ANNOT_COLOR_SWATCHES.iter().enumerate() {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * (24.0 + dot_gap), y + 20.0, 24.0, 24.0),
                    action: DrawerAction::SelectAnnotColor(*col_val),
                });
            }
            y += 56.0;

            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y + 18.0, cw, 32.0),
                action: DrawerAction::EditAnnotText,
            });
            y += 56.0;
        }
        DrawerTab::Audio => {
            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y, cw, 28.0),
                action: DrawerAction::ToggleAudioMute,
            });
            y += 38.0;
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
            y += 36.0;

            lo.segmented_troughs.push(rect_xywh(x, y + 18.0, cw, 28.0));
            let mw = cw / 3.0;
            for i in 0..3u8 {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * mw, y + 18.0, mw, 28.0),
                    action: DrawerAction::WatermarkMode(i),
                });
            }
            y += 54.0;

            lo.controls.push(DrawerControlHit {
                rect: rect_xywh(x, y + 18.0, cw, 30.0),
                action: DrawerAction::EditWatermarkText,
            });
            y += 54.0;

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

            lo.segmented_troughs.push(rect_xywh(x, y + 18.0, cw, 26.0));
            let aw = cw / 5.0;
            for i in 0..5u8 {
                lo.controls.push(DrawerControlHit {
                    rect: rect_xywh(x + i as f32 * aw, y + 18.0, aw, 26.0),
                    action: DrawerAction::WatermarkAnchor(i),
                });
            }
            y += 52.0;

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
        for tr in &mut lo.segmented_troughs {
            tr.top -= eff_scroll;
            tr.bottom -= eff_scroll;
        }
        if let Some(ref mut pr) = lo.backdrop_pager_rect {
            pr.top -= eff_scroll;
            pr.bottom -= eff_scroll;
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

// ── 抽屉 D2D 高定绘制 ──────────────────────────────────────────────────────────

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
    inline_sel: Option<(usize, usize)>,
    backdrop_thumbs: &HashMap<usize, ID2D1Bitmap>,
) {
    let i18n = OverlayI18n::global();

    // 1. 左侧精密导轨（无硬框套娃，激活态左侧 2.5px 圆头垂直指示短条 + 柔和微雾）
    fill_pill(rt, brush, lo.rail_rect, 0.0, pal.panel_bg);
    unsafe {
        brush.SetColor(&pal.hairline);
        rt.DrawLine(
            pt(lo.rail_rect.right - 0.5, lo.rail_rect.top),
            pt(lo.rail_rect.right - 0.5, lo.rail_rect.bottom),
            brush,
            0.9,
            None,
        );
    }

    for (idx, ctrl) in lo.controls.iter().enumerate() {
        let is_hov = *hovered == HoverPart::DrawerControl(idx);
        match ctrl.action {
            DrawerAction::RailTab(tab) => {
                let active = !snap.drawer_collapsed && snap.active_drawer == tab;
                if active {
                    fill_pill(
                        rt,
                        brush,
                        ctrl.rect,
                        8.0,
                        if pal.is_dark {
                            D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.085 }
                        } else {
                            D2D1_COLOR_F { r: 0.059, g: 0.090, b: 0.165, a: 0.075 }
                        },
                    );
                    // 1:1 v1.7.25 左侧 2.5px 圆头精密指示短条
                    let bar_h = 20.0;
                    let bar_y = (ctrl.rect.top + ctrl.rect.bottom - bar_h) * 0.5;
                    fill_pill(
                        rt,
                        brush,
                        rect_xywh(lo.rail_rect.left + 1.5, bar_y, 2.5, bar_h),
                        1.25,
                        pal.primary_btn_bg,
                    );
                } else if is_hov {
                    fill_pill(rt, brush, ctrl.rect, 8.0, pal.hover_bg);
                }
                let fg = if active || is_hov {
                    pal.text_primary
                } else {
                    pal.text_muted
                };
                draw_studio_icon(
                    gfx,
                    rt,
                    brush,
                    tab.icon(),
                    rect_xywh(
                        ctrl.rect.left,
                        ctrl.rect.top + 4.0,
                        ctrl.rect.right - ctrl.rect.left,
                        22.0,
                    ),
                    16.0,
                    fg,
                );
                draw_studio_text(
                    gfx,
                    rt,
                    &tab.label(),
                    rect_xywh(
                        ctrl.rect.left,
                        ctrl.rect.top + 26.0,
                        ctrl.rect.right - ctrl.rect.left,
                        20.0,
                    ),
                    11.8,
                    fg,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    if active {
                        TextWeight::SemiBold
                    } else {
                        TextWeight::Medium
                    },
                    false,
                );
            }
            DrawerAction::ToggleCollapse => {
                if is_hov {
                    fill_pill(rt, brush, ctrl.rect, 7.0, pal.hover_bg);
                }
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
                    if is_hov {
                        pal.text_primary
                    } else {
                        pal.text_secondary
                    },
                );
            }
            _ => {}
        }
    }

    if snap.drawer_collapsed || (lo.drawer_rect.right - lo.drawer_rect.left) < 120.0 {
        return;
    }

    // 2. 右侧检视抽屉底面 + 顶部标题栏（悬停背景/标注卡片时自动展示雅名，1:1 复刻 v1.7.25）
    fill_pill(rt, brush, lo.drawer_rect, 0.0, pal.card_bg);
    unsafe {
        brush.SetColor(&pal.hairline);
        rt.DrawLine(
            pt(lo.drawer_rect.right - 0.5, lo.drawer_rect.top),
            pt(lo.drawer_rect.right - 0.5, lo.drawer_rect.bottom),
            brush,
            0.9,
            None,
        );
        rt.DrawLine(
            pt(lo.drawer_rect.left, lo.drawer_rect.top + 38.0),
            pt(lo.drawer_rect.right, lo.drawer_rect.top + 38.0),
            brush,
            0.85,
            None,
        );
    }

    let hovered_ctrl = match *hovered {
        HoverPart::DrawerControl(i) => lo.controls.get(i).map(|c| &c.action),
        _ => None,
    };
    let rc = &snap.render_config;
    let cur_preset_id = backdrop_preset_index_by_key(&rc.background_preset_key);

    let title = match snap.active_drawer {
        DrawerTab::Background => {
            let show_idx = match hovered_ctrl {
                Some(DrawerAction::SelectBackdropPreset(id)) => Some(*id),
                _ if rc.custom_background_path.is_empty() => Some(cur_preset_id),
                _ => None,
            };
            if let Some(id) = show_idx
                && let Some(p) = STUDIO_BACKDROP_PRESETS.get(id)
            {
                let nm = i18n.tr(p.name_zh, p.name_en);
                format!("{} · {nm}", i18n.tr("背景", "Backdrop"))
            } else {
                i18n.tr("画布与背景", "Canvas & Backdrop")
            }
        }
        DrawerTab::Camera => i18n.tr("运镜与缩放", "Camera & Zoom"),
        DrawerTab::Cursor => i18n.tr("光标与点击动效", "Cursor & Click"),
        DrawerTab::Annotations => {
            let show_kind = match hovered_ctrl {
                Some(DrawerAction::SelectAnnotTool(k)) => *k,
                _ => snap.active_annot_tool,
            };
            format!(
                "{} · {}",
                i18n.tr("标注", "Mark"),
                annot_kind_display_name(show_kind)
            )
        }
        DrawerTab::Audio => i18n.tr("音频与字幕", "Audio & Captions"),
        DrawerTab::Watermark => i18n.tr("品牌与安全水印", "Watermark & DLP"),
    };
    draw_studio_text(
        gfx,
        rt,
        &title,
        rect_xywh(
            lo.drawer_rect.left + 13.0,
            lo.drawer_rect.top + 5.0,
            lo.drawer_rect.right - lo.drawer_rect.left - 26.0,
            28.0,
        ),
        13.2,
        pal.text_primary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Bold,
        false,
    );

    let clip_rc = D2D_RECT_F {
        left: lo.drawer_rect.left,
        top: lo.drawer_rect.top + 39.0,
        right: lo.drawer_rect.right,
        bottom: lo.drawer_rect.bottom,
    };
    unsafe { rt.PushAxisAlignedClip(&clip_rc, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };

    // 先绘制全部一体式内凹 Segmented Control 槽底
    for trough in &lo.segmented_troughs {
        draw_precision_segmented_trough(rt, brush, pal, *trough, 7.5);
    }

    let annot_stroke_col = rgba_u32(snap.active_annot_color);

    for (idx, ctrl) in lo.controls.iter().enumerate() {
        let is_hov = *hovered == HoverPart::DrawerControl(idx);
        let r = ctrl.rect;
        match ctrl.action {
            DrawerAction::RailTab(_) | DrawerAction::ToggleCollapse => {}
            DrawerAction::Aspect(a) => {
                if a == StudioAspectRatio::Original {
                    draw_section_label(
                        gfx,
                        rt,
                        pal,
                        rect_xywh(r.left, r.top - 17.0, 180.0, 15.0),
                        &i18n.tr("输出比例", "Aspect Ratio"),
                    );
                }
                let lbl = match a {
                    StudioAspectRatio::Original => i18n.tr("原比例", "Orig"),
                    StudioAspectRatio::Ratio16x9 => "16:9".to_string(),
                    StudioAspectRatio::Ratio9x16 => "9:16".to_string(),
                    StudioAspectRatio::Ratio4x3 => "4:3".to_string(),
                    StudioAspectRatio::Ratio1x1 => "1:1".to_string(),
                };
                draw_precision_segmented_cell(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &lbl,
                    rc.aspect_ratio == a,
                    is_hov,
                    11.8,
                );
            }
            DrawerAction::ToggleAutoFrame => {
                draw_precision_toggle_row(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &i18n.tr("自动构图留白", "Auto Frame"),
                    rc.auto_frame_enabled,
                    is_hov,
                );
            }
            DrawerAction::Slider(sid) => {
                let (lbl, val_txt, t) = slider_meta(sid, snap);
                draw_section_label(
                    gfx,
                    rt,
                    pal,
                    rect_xywh(r.left, r.top - 16.0, (r.right - r.left - 56.0).max(40.0), 15.0),
                    &lbl,
                );
                draw_studio_text(
                    gfx,
                    rt,
                    &val_txt,
                    rect_xywh(r.right - 56.0, r.top - 16.0, 56.0, 15.0),
                    11.8,
                    pal.text_secondary,
                    TextAlign::Trailing,
                    TextParaAlign::Center,
                    TextWeight::SemiBold,
                    true,
                );
                draw_precision_slider(rt, brush, pal, r, t, is_hov);
            }
            DrawerAction::CycleBorderColor => {
                let c = color_from_hex(&rc.inset_border_color_hex, 0xFFFFFFFF);
                fill_stroke_pill(
                    rt,
                    brush,
                    r,
                    11.0,
                    c,
                    if is_hov { pal.text_primary } else { pal.border },
                    if is_hov { 1.6 } else { 1.1 },
                );
            }
            DrawerAction::BackdropCat(cat) => {
                draw_precision_segmented_cell(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &cat.label(),
                    snap.backdrop_category == cat,
                    is_hov,
                    11.8,
                );
            }
            DrawerAction::SelectBackdropPreset(id) => {
                let preset = &STUDIO_BACKDROP_PRESETS[id.min(STUDIO_BACKDROP_PRESETS.len() - 1)];
                let sel = cur_preset_id == id && rc.custom_background_path.is_empty();
                draw_real_backdrop_thumb_card(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    preset,
                    backdrop_thumbs.get(&id),
                    sel,
                    is_hov,
                );
            }
            DrawerAction::BackdropPagePrev => {
                let can_prev = lo.backdrop_page_index > 0;
                if can_prev {
                    draw_precision_chip(gfx, rt, brush, pal, r, &i18n.tr("上一页", "Prev"), false, is_hov, 11.8);
                } else {
                    fill_stroke_pill(rt, brush, r, 6.5, pal.trough_bg, pal.hairline, 0.75);
                    draw_studio_text(
                        gfx,
                        rt,
                        &i18n.tr("上一页", "Prev"),
                        r,
                        11.8,
                        with_alpha(pal.text_muted, 0.42),
                        TextAlign::Center,
                        TextParaAlign::Center,
                        TextWeight::Medium,
                        false,
                    );
                }
            }
            DrawerAction::BackdropPageNext => {
                let can_next = lo.backdrop_page_index + 1 < lo.backdrop_total_pages;
                if can_next {
                    draw_precision_chip(gfx, rt, brush, pal, r, &i18n.tr("下一页", "Next"), false, is_hov, 11.8);
                } else {
                    fill_stroke_pill(rt, brush, r, 6.5, pal.trough_bg, pal.hairline, 0.75);
                    draw_studio_text(
                        gfx,
                        rt,
                        &i18n.tr("下一页", "Next"),
                        r,
                        11.8,
                        with_alpha(pal.text_muted, 0.42),
                        TextAlign::Center,
                        TextParaAlign::Center,
                        TextWeight::Medium,
                        false,
                    );
                }
            }
            DrawerAction::PickCustomBackdrop => {
                let has_custom = !rc.custom_background_path.is_empty();
                draw_precision_chip(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &i18n.tr("+选图", "+Img"),
                    has_custom,
                    is_hov,
                    11.8,
                );
            }
            DrawerAction::ZoomMode(m) => {
                if m == StudioZoomMode::None {
                    draw_section_label(
                        gfx,
                        rt,
                        pal,
                        rect_xywh(r.left, r.top - 17.0, 180.0, 15.0),
                        &i18n.tr("智能运镜模式", "Camera Mode"),
                    );
                }
                let lbl = match m {
                    StudioZoomMode::None => i18n.tr("关闭", "Off"),
                    StudioZoomMode::Zoom2D => i18n.tr("2D 推拉", "2D Zoom"),
                    StudioZoomMode::Motion3D => i18n.tr("3D 运镜", "3D Motion"),
                };
                draw_precision_segmented_cell(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &lbl,
                    rc.zoom_mode == m,
                    is_hov,
                    11.8,
                );
            }
            DrawerAction::ZoomPreset(p) => {
                if p == StudioZoomPreset::Gentle {
                    draw_section_label(
                        gfx,
                        rt,
                        pal,
                        rect_xywh(r.left, r.top - 17.0, 180.0, 15.0),
                        &i18n.tr("运镜节奏预设", "Motion Preset"),
                    );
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
                draw_precision_segmented_cell(gfx, rt, brush, pal, r, &lbl, cur_p == p, is_hov, 11.8);
            }
            DrawerAction::ToggleLockCameraWhileZoomed => {
                draw_precision_toggle_row(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &i18n.tr("放大时锁定视口", "Lock Camera on Zoom"),
                    rc.lock_camera_while_zoomed,
                    is_hov,
                );
            }
            DrawerAction::ToggleMotionBlur => {
                draw_precision_toggle_row(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &i18n.tr("推拉运动模糊", "Motion Blur"),
                    rc.motion_blur_enabled,
                    is_hov,
                );
            }
            DrawerAction::ToggleSmoothCursor => {
                draw_precision_toggle_row(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &i18n.tr("平滑矢量光标", "Smooth Vector Cursor"),
                    rc.smooth_cursor_enabled,
                    is_hov,
                );
            }
            DrawerAction::CursorScale(sc) => {
                if (sc - 1.0).abs() < 0.05 {
                    draw_section_label(
                        gfx,
                        rt,
                        pal,
                        rect_xywh(r.left, r.top - 17.0, 180.0, 15.0),
                        &i18n.tr("光标倍率", "Cursor Scale"),
                    );
                }
                let active = (rc.cursor_scale - sc).abs() < 0.12;
                draw_precision_segmented_cell(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &format!("{sc:.2}x").replace(".00x", ".0x"),
                    active,
                    is_hov,
                    11.8,
                );
            }
            DrawerAction::ToggleCursorHalo => {
                draw_precision_toggle_row(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &i18n.tr("光标聚光光环", "Cursor Halo"),
                    rc.cursor_highlight_halo,
                    is_hov,
                );
            }
            DrawerAction::ToggleClickRipple => {
                draw_precision_toggle_row(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &i18n.tr("点击波纹反馈", "Click Effect"),
                    rc.show_click_ripple,
                    is_hov,
                );
            }
            DrawerAction::ClickEffect(ef) => {
                if ef == StudioClickEffectStyle::CrystalPulse {
                    draw_section_label(
                        gfx,
                        rt,
                        pal,
                        rect_xywh(r.left, r.top - 17.0, 180.0, 15.0),
                        &i18n.tr("点击动效样式", "Click Style"),
                    );
                }
                let lbl = match ef {
                    StudioClickEffectStyle::CrystalPulse => i18n.tr("晶莹光环", "Crystal"),
                    StudioClickEffectStyle::SoftTouch => i18n.tr("柔光轻触", "Soft Touch"),
                    StudioClickEffectStyle::DualRipple => i18n.tr("双层波纹", "Dual Ripple"),
                    StudioClickEffectStyle::TactileOnly => i18n.tr("极简触感", "Tactile Only"),
                };
                draw_precision_chip(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &lbl,
                    rc.click_effect_style == ef,
                    is_hov,
                    11.8,
                );
            }
            DrawerAction::SelectAnnotTool(kind) => {
                draw_annot_preview_card(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    kind,
                    annot_stroke_col,
                    snap.active_annot_tool == kind,
                    is_hov,
                );
            }
            DrawerAction::SelectAnnotColor(argb) => {
                if argb == ANNOT_COLOR_SWATCHES[0] {
                    draw_section_label(
                        gfx,
                        rt,
                        pal,
                        rect_xywh(r.left, r.top - 17.0, 180.0, 15.0),
                        &i18n.tr("标注画笔色板", "Stroke Color"),
                    );
                }
                let sel = snap.active_annot_color == argb;
                if sel {
                    fill_stroke_pill(
                        rt,
                        brush,
                        rect_xywh(r.left - 2.0, r.top - 2.0, 28.0, 28.0),
                        14.0,
                        D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 },
                        pal.text_primary,
                        1.5,
                    );
                }
                fill_stroke_pill(
                    rt,
                    brush,
                    r,
                    12.0,
                    rgba_u32(argb),
                    if is_hov { pal.text_primary } else { pal.hairline },
                    1.0,
                );
            }
            DrawerAction::EditAnnotText => {
                draw_section_label(
                    gfx,
                    rt,
                    pal,
                    rect_xywh(r.left, r.top - 17.0, 240.0, 15.0),
                    &i18n.tr("选中标注文本（点击画布放置）", "Selected Text (Click Stage)"),
                );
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
                draw_text_field_box_with_sel(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &txt,
                    editing,
                    is_hov,
                    if editing { inline_sel } else { None },
                );
            }
            DrawerAction::ToggleAudioMute => {
                draw_precision_toggle_row(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &i18n.tr("预览音频静音", "Mute Preview Audio"),
                    snap.preview_muted,
                    is_hov,
                );
            }
            DrawerAction::ToggleAutoCaptions => {
                draw_precision_toggle_row(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &i18n.tr("智能语音字幕轨", "Auto Captions"),
                    rc.auto_captions_enabled,
                    is_hov,
                );
            }
            DrawerAction::ToggleWatermark => {
                draw_precision_toggle_row(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &i18n.tr("启用导出水印", "Enable Watermark"),
                    rc.watermark.enabled,
                    is_hov,
                );
            }
            DrawerAction::WatermarkMode(m) => {
                if m == 0 {
                    draw_section_label(
                        gfx,
                        rt,
                        pal,
                        rect_xywh(r.left, r.top - 17.0, 180.0, 15.0),
                        &i18n.tr("水印形态", "Watermark Mode"),
                    );
                }
                let lbl = match m {
                    0 => i18n.tr("图标", "Logo"),
                    1 => i18n.tr("角标", "Corner"),
                    _ => i18n.tr("平铺", "Tiled"),
                };
                draw_precision_segmented_cell(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &lbl,
                    rc.watermark.mode == m as i32,
                    is_hov,
                    11.8,
                );
            }
            DrawerAction::EditWatermarkText => {
                draw_section_label(
                    gfx,
                    rt,
                    pal,
                    rect_xywh(r.left, r.top - 17.0, 180.0, 15.0),
                    &i18n.tr("水印文本模板", "Template Text"),
                );
                let editing = inline_target == InlineEditTarget::WatermarkText;
                let txt = if editing {
                    format!("{inline_buf}|")
                } else if rc.watermark.text_template.is_empty() {
                    i18n.tr("输入水印文本或使用变量...", "Enter watermark text...")
                } else {
                    rc.watermark.text_template.clone()
                };
                draw_text_field_box_with_sel(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &txt,
                    editing,
                    is_hov,
                    if editing { inline_sel } else { None },
                );
            }
            DrawerAction::PickWatermarkLogo => {
                let lbl = if rc.watermark.image_path_utf8.is_empty() {
                    i18n.tr("选择水印 Logo 图片...", "Pick Logo Image...")
                } else {
                    i18n.tr("更换水印 Logo 图片", "Change Logo Image")
                };
                draw_precision_chip(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    &lbl,
                    !rc.watermark.image_path_utf8.is_empty(),
                    is_hov,
                    11.8,
                );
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
                draw_precision_chip(gfx, rt, brush, pal, r, lbl, false, is_hov, 11.8);
            }
            DrawerAction::WatermarkAnchor(a) => {
                if a == 0 {
                    draw_section_label(
                        gfx,
                        rt,
                        pal,
                        rect_xywh(r.left, r.top - 17.0, 180.0, 15.0),
                        &i18n.tr("锚点位置", "Anchor"),
                    );
                }
                let lbl = ["TL", "TR", "BL", "BR", "CTR"][a.min(4) as usize];
                draw_precision_segmented_cell(
                    gfx,
                    rt,
                    brush,
                    pal,
                    r,
                    lbl,
                    rc.watermark.anchor == a as i32,
                    is_hov,
                    11.8,
                );
            }
        }
    }

    // 分页页码指示文字 (`1 / 2`)
    if let Some(pr) = lo.backdrop_pager_rect {
        let page_txt = format!("{} / {}", lo.backdrop_page_index + 1, lo.backdrop_total_pages);
        draw_studio_text(
            gfx,
            rt,
            &page_txt,
            pr,
            11.8,
            pal.text_muted,
            TextAlign::Center,
            TextParaAlign::Center,
            TextWeight::SemiBold,
            true,
        );
    }

    unsafe { rt.PopAxisAlignedClip() };
}

/// 绘制真实 `64×64` `ID2D1Bitmap` 圆角背景缩略图卡片（带选定高亮双环 + 右下高清壁纸标识微点）。
#[allow(clippy::too_many_arguments)]
fn draw_real_backdrop_thumb_card(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    preset: &StudioBackdropPreset,
    thumb_bmp: Option<&ID2D1Bitmap>,
    selected: bool,
    hovered: bool,
) {
    let rad = 6.5;
    if let Some(bmp) = thumb_bmp {
        let pushed_rr = if let Ok(rr_g) = unsafe {
            gfx.d2d_factory
                .CreateRoundedRectangleGeometry(&rounded_rect(r, rad))
        } && let Ok(ly) = unsafe { rt.CreateLayer(None) }
        {
            let geom_iface: windows::Win32::Graphics::Direct2D::ID2D1Geometry = rr_g.into();
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: r,
                geometricMask: std::mem::ManuallyDrop::new(Some(geom_iface)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            unsafe { rt.PushLayer(&params, &ly) };
            let mut p_drop = params;
            unsafe {
                std::mem::ManuallyDrop::drop(&mut p_drop.geometricMask);
                std::mem::ManuallyDrop::drop(&mut p_drop.opacityBrush);
            }
            true
        } else {
            unsafe { rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
            false
        };
        unsafe {
            rt.DrawBitmap(
                bmp,
                Some(&r),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                None,
            );
        }
        if pushed_rr {
            unsafe { rt.PopLayer() };
        } else {
            unsafe { rt.PopAxisAlignedClip() };
        }
    } else {
        // 极端兜底（如单元测试无盘资源）使用主基色平滑填充
        fill_pill(rt, brush, r, rad, rgb_f32_to_d2d(preset.mesh_spec.base_rgb, 1.0));
    }

    // 悬停或选中精密边框
    if selected {
        let outer = D2D_RECT_F {
            left: r.left - 1.5,
            top: r.top - 1.5,
            right: r.right + 1.5,
            bottom: r.bottom + 1.5,
        };
        unsafe {
            brush.SetColor(&if pal.is_dark {
                D2D1_COLOR_F { r: 0.96, g: 0.98, b: 1.0, a: 0.96 }
            } else {
                pal.primary_btn_bg
            });
            rt.DrawRoundedRectangle(&rounded_rect(outer, rad + 1.2), brush, 1.8, None);
            brush.SetColor(&with_alpha(pal.card_bg, 0.85));
            rt.DrawRoundedRectangle(&rounded_rect(r, rad), brush, 1.0, None);
        }
    } else {
        let bd = if hovered {
            if pal.is_dark {
                D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.55 }
            } else {
                D2D1_COLOR_F { r: 0.06, g: 0.09, b: 0.16, a: 0.45 }
            }
        } else {
            pal.hairline
        };
        unsafe {
            brush.SetColor(&bd);
            rt.DrawRoundedRectangle(&rounded_rect(r, rad), brush, if hovered { 1.25 } else { 0.8 }, None);
        }
    }

    // 高清壁纸右下极小透光标记点
    if !preset.wallpaper_filename.is_empty() {
        let wp_dot = rect_xywh(r.right - 7.5, r.bottom - 7.5, 4.0, 4.0);
        fill_pill(
            rt,
            brush,
            wp_dot,
            2.0,
            if preset.is_light_theme {
                rgba_u32(0x990F172A)
            } else {
                rgba_u32(0xCCFFFFFF)
            },
        );
    }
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
        11.8,
        pal.text_muted,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );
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
    draw_text_field_box_with_sel(gfx, rt, brush, pal, r, text, focused, hovered, None);
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_text_field_box_with_sel(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    r: D2D_RECT_F,
    text: &str,
    focused: bool,
    hovered: bool,
    sel_range: Option<(usize, usize)>,
) {
    fill_stroke_pill(
        rt,
        brush,
        r,
        7.0,
        pal.trough_bg,
        if focused {
            pal.text_primary
        } else if hovered {
            pal.border
        } else {
            pal.hairline
        },
        if focused { 1.4 } else { 0.9 },
    );
    if focused
        && let Some((lo, hi)) = sel_range
        && hi > lo
    {
        let (x0, x1) = super::inline_edit::selection_pixel_span(text, r, lo, hi);
        if x1 > x0 + 1.0 {
            fill_pill(
                rt,
                brush,
                rect_xywh(x0, r.top + 4.0, x1 - x0, (r.bottom - r.top - 8.0).max(8.0)),
                3.0,
                pal.accent_soft,
            );
        }
    }
    draw_studio_text(
        gfx,
        rt,
        text,
        rect_xywh(
            r.left + 10.0,
            r.top,
            (r.right - r.left - 18.0).max(16.0),
            r.bottom - r.top,
        ),
        12.0,
        if focused {
            pal.text_primary
        } else {
            pal.text_secondary
        },
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Medium,
        false,
    );
}
