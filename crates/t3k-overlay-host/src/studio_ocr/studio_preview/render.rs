//! 演播室 D2D 完整渲染管线与无头视觉快照入口 (`StudioPreviewSnapshot`)。
//!
//! 职责：
//! - 导出 `StudioPreviewSnapshot` 与 `render_studio_preview_snapshot_to_d2d`，供 M4 `visual_snapshot_phase3.rs` 直接渲染真实演播室界面；
//! - 实现 5 档材质 + 深浅模式 + 动态强调色 + WCAG AAA 高对比度降级 (`>= 7.0:1`)；
//! - 保持 E2E 无边框顶栏精准热区（`maxRc` 覆盖 `W-58,23`、`exportBtnRc` 覆盖 `W-171,23`）与纯矢量窗口三键。

use t3k_capture_record::{
    ExportProgressState, StudioAnnotationItem, StudioAnnotationKind, StudioAspectRatio,
    StudioClickEvent, StudioCursorKind, StudioCursorSample, StudioExportOptions,
    StudioPreviewCanvasDimensions, StudioRenderConfig, StudioTimelineAnalyzer, StudioTimelineData,
    StudioVideoClip, StudioZoomSegment, resolve_export_dimensions, safe_clamp_f32,
};
use t3k_graphics::{ColorF, RectF, VectorIconId};
use t3k_system::SurfaceMaterialKind;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_PROPERTIES, D2D1_ELLIPSE, ID2D1Bitmap,
    ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows_numerics::{Matrix3x2, Vector2};

use crate::native_win::{
    TextDrawOptions, draw_themed_text_with_options_d2d, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{
    SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect,
};
use crate::studio_ocr::glass_tooltip::{draw_glass_tooltip_bubble, measure_glass_tooltip};
use crate::theme_sync::{MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub, to_graphics_material};

use std::collections::HashMap;

use super::backdrop_thumbs::StudioBackdropGpuBank;
use super::drawers::{
    BackdropCategory, DrawerHitLayout, DrawerTab, collect_backdrop_page_items,
    compute_drawer_layout, draw_drawers,
};
use super::export_ui::{ModalHitLayout, compute_modal_layout, draw_modals};
use super::luxury_primitives::{lerp_color, refined_accent};
pub(crate) use super::stage_render::backdrop_preset_by_key;
use super::stage_render::{draw_preparing_overlay, draw_stage};
use super::timeline::{
    TIMELINE_HEIGHT_DIP, TimelineHitLayout, compute_timeline_layout, draw_timeline,
    format_timecode, hit_rect,
};
use super::video_decoder::build_synthetic_preview_frame;
use super::waveform_cinema::render_luxury_coach_card_scene;
use super::{HoverPart, InlineEditTarget, StudioPreviewWindow};

pub(crate) const HEADER_HEIGHT_DIP: f32 = 44.0;

#[inline]
pub(crate) fn pt(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

#[inline]
pub(crate) fn rect_xywh(x: f32, y: f32, w: f32, h: f32) -> D2D_RECT_F {
    D2D_RECT_F {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StudioIcon {
    Background,
    Camera,
    Cursor,
    Annotations,
    Audio,
    AudioMuted,
    Watermark,
    Export,
    Check,
    Close,
    Minimize,
    Maximize,
    Restore,
    Play,
    Pause,
    StepBack,
    StepFwd,
    Split,
    Undo,
    Redo,
    CollapseLeft,
    ExpandRight,
    Rect,
    Ellipse,
    Arrow,
    Text,
    Blur,
    Step,
    Spotlight,
    Highlight,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct StudioUiPalette {
    pub is_dark: bool,
    pub window_bg: D2D1_COLOR_F,
    pub panel_bg: D2D1_COLOR_F,
    pub card_bg: D2D1_COLOR_F,
    pub control_bg: D2D1_COLOR_F,
    pub hover_bg: D2D1_COLOR_F,
    pub trough_bg: D2D1_COLOR_F,
    pub track_bg: D2D1_COLOR_F,
    pub stage_bg: D2D1_COLOR_F,
    pub badge_bg: D2D1_COLOR_F,
    pub border: D2D1_COLOR_F,
    pub hairline: D2D1_COLOR_F,
    pub text_primary: D2D1_COLOR_F,
    pub text_secondary: D2D1_COLOR_F,
    pub text_muted: D2D1_COLOR_F,
    pub accent: D2D1_COLOR_F,
    pub accent_hover: D2D1_COLOR_F,
    pub accent_soft: D2D1_COLOR_F,
    pub accent_text: D2D1_COLOR_F,
    pub on_accent: D2D1_COLOR_F,
    pub primary_btn_bg: D2D1_COLOR_F,
    pub primary_btn_hover: D2D1_COLOR_F,
    pub primary_btn_fg: D2D1_COLOR_F,
    pub emerald: D2D1_COLOR_F,
    pub coral: D2D1_COLOR_F,
    pub coral_soft: D2D1_COLOR_F,
    pub ok: D2D1_COLOR_F,
    pub waveform_fill: D2D1_COLOR_F,
    pub scrim: D2D1_COLOR_F,
    pub close_hover_bg: D2D1_COLOR_F,
}

pub(crate) fn rgba_u32(argb: u32) -> D2D1_COLOR_F {
    let a = ((argb >> 24) & 0xFF) as f32 / 255.0;
    let r = ((argb >> 16) & 0xFF) as f32 / 255.0;
    let g = ((argb >> 8) & 0xFF) as f32 / 255.0;
    let b = (argb & 0xFF) as f32 / 255.0;
    D2D1_COLOR_F {
        r,
        g,
        b,
        a: if a <= 0.0 { 1.0 } else { a },
    }
}

pub(crate) fn color_from_hex(hex: &str, fallback_argb: u32) -> D2D1_COLOR_F {
    let s = hex.trim().trim_start_matches('#');
    if s.len() == 6
        && let Ok(rgb) = u32::from_str_radix(s, 16)
    {
        return rgba_u32(0xFF00_0000 | rgb);
    }
    if s.len() == 8
        && let Ok(argb) = u32::from_str_radix(s, 16)
    {
        let a = ((argb >> 24) & 0xFF) as f32 / 255.0;
        let r = ((argb >> 16) & 0xFF) as f32 / 255.0;
        let g = ((argb >> 8) & 0xFF) as f32 / 255.0;
        let b = (argb & 0xFF) as f32 / 255.0;
        return D2D1_COLOR_F { r, g, b, a };
    }
    rgba_u32(fallback_argb)
}

pub(crate) fn hex_from_argb(argb: u32) -> String {
    format!("#{:06X}", argb & 0x00FF_FFFF)
}

pub(crate) fn resolve_studio_ui_palette() -> StudioUiPalette {
    let hub = OverlayThemeHub::global();
    let snap = hub.snapshot();
    let tp = hub.current_palette();
    let is_dark = snap.effective_dark;
    let hc = snap.capabilities.high_contrast;
    let accent = D2D1_COLOR_F {
        r: tp.accent.r,
        g: tp.accent.g,
        b: tp.accent.b,
        a: 1.0,
    };
    let accent_hover = D2D1_COLOR_F {
        r: safe_clamp_f32(tp.accent.r * 1.12, 0.0, 1.0),
        g: safe_clamp_f32(tp.accent.g * 1.12, 0.0, 1.0),
        b: safe_clamp_f32(tp.accent.b * 1.12, 0.0, 1.0),
        a: 1.0,
    };
    let lum = 0.2126 * accent.r + 0.7152 * accent.g + 0.0722 * accent.b;
    let on_accent = if lum > 0.56 {
        rgba_u32(0xFF0A0E14)
    } else {
        rgba_u32(0xFFFFFFFF)
    };

    if hc {
        return StudioUiPalette {
            is_dark,
            window_bg: if is_dark { rgba_u32(0xFF000000) } else { rgba_u32(0xFFFFFFFF) },
            panel_bg: if is_dark { rgba_u32(0xFF050505) } else { rgba_u32(0xFFF5F5F5) },
            card_bg: if is_dark { rgba_u32(0xFF0A0A0A) } else { rgba_u32(0xFFFFFFFF) },
            control_bg: if is_dark { rgba_u32(0xFF141414) } else { rgba_u32(0xFFEEEEEE) },
            hover_bg: if is_dark { rgba_u32(0xFF262626) } else { rgba_u32(0xFFDCDCDC) },
            trough_bg: if is_dark { rgba_u32(0xFF181818) } else { rgba_u32(0xFFEAEAEA) },
            track_bg: if is_dark { rgba_u32(0xFF101010) } else { rgba_u32(0xFFE5E5E5) },
            stage_bg: if is_dark { rgba_u32(0xFF000000) } else { rgba_u32(0xFFFAFAFA) },
            badge_bg: if is_dark { rgba_u32(0xFF1F1F1F) } else { rgba_u32(0xFFE4E4E7) },
            border: if is_dark { rgba_u32(0xFFFFFFFF) } else { rgba_u32(0xFF000000) },
            hairline: if is_dark { rgba_u32(0xFFFFFFFF) } else { rgba_u32(0xFF000000) },
            text_primary: if is_dark { rgba_u32(0xFFFFFFFF) } else { rgba_u32(0xFF000000) },
            text_secondary: if is_dark { rgba_u32(0xFFE4E4E7) } else { rgba_u32(0xFF18181B) },
            text_muted: if is_dark { rgba_u32(0xFFD4D4D8) } else { rgba_u32(0xFF27272A) },
            accent,
            accent_hover,
            accent_soft: D2D1_COLOR_F { r: accent.r, g: accent.g, b: accent.b, a: 0.28 },
            accent_text: if is_dark { rgba_u32(0xFFFFFFFF) } else { rgba_u32(0xFF000000) },
            on_accent,
            primary_btn_bg: if is_dark { rgba_u32(0xFFFFFFFF) } else { rgba_u32(0xFF000000) },
            primary_btn_hover: if is_dark { rgba_u32(0xFFE5E7EB) } else { rgba_u32(0xFF1F2937) },
            primary_btn_fg: if is_dark { rgba_u32(0xFF000000) } else { rgba_u32(0xFFFFFFFF) },
            emerald: rgba_u32(0xFF10B981),
            coral: rgba_u32(0xFFEF4444),
            coral_soft: rgba_u32(0x44EF4444),
            ok: rgba_u32(0xFF10B981),
            waveform_fill: accent,
            scrim: rgba_u32(0xB8000000),
            close_hover_bg: rgba_u32(0xFFE11D48),
        };
    }

    match (is_dark, snap.surface_material) {
        (true, SurfaceMaterialKind::Warm) => StudioUiPalette {
            is_dark: true,
            window_bg: rgba_u32(0xFF161311),
            panel_bg: rgba_u32(0xFF1D1916),
            card_bg: rgba_u32(0xFF241F1B),
            control_bg: rgba_u32(0xFF2C2621),
            hover_bg: rgba_u32(0xFF383029),
            trough_bg: D2D1_COLOR_F { r: 1.0, g: 0.98, b: 0.95, a: 0.06 },
            track_bg: rgba_u32(0xFF14110F),
            stage_bg: rgba_u32(0xFF110E0C),
            badge_bg: rgba_u32(0xDD2C2621),
            border: rgba_u32(0xFF473E36),
            hairline: rgba_u32(0xFF362F28),
            text_primary: rgba_u32(0xFFF6F1E9),
            text_secondary: rgba_u32(0xFFD6CEC3),
            text_muted: rgba_u32(0xFFA89F94),
            accent,
            accent_hover,
            accent_soft: D2D1_COLOR_F { r: accent.r, g: accent.g, b: accent.b, a: 0.22 },
            accent_text: rgba_u32(0xFFFDF8F2),
            on_accent,
            primary_btn_bg: rgba_u32(0xFFF6F1E9),
            primary_btn_hover: rgba_u32(0xFFFFFFFF),
            primary_btn_fg: rgba_u32(0xFF161311),
            emerald: D2D1_COLOR_F { r: 0.204, g: 0.827, b: 0.600, a: 1.0 },
            coral: D2D1_COLOR_F { r: 0.902, g: 0.220, b: 0.314, a: 0.98 },
            coral_soft: rgba_u32(0x36F43F5E),
            ok: rgba_u32(0xFF34D399),
            waveform_fill: rgba_u32(0xFF38BDF8),
            scrim: rgba_u32(0x9A080604),
            close_hover_bg: rgba_u32(0xFFE11D48),
        },
        (true, _) => {
            let (win_bg, pnl_bg, crd_bg) = match snap.surface_material {
                SurfaceMaterialKind::Mica | SurfaceMaterialKind::MicaAlt => {
                    (0xFF0E1118, 0xFF141720, 0xFF171B26)
                }
                SurfaceMaterialKind::Acrylic => (0xEB0D1017, 0xF2141720, 0xF6171B26),
                _ => (0xFF0E1118, 0xFF141720, 0xFF171B26),
            };
            let soft_acc = lerp_color(
                accent,
                D2D1_COLOR_F { r: 0.48, g: 0.57, b: 0.72, a: 1.0 },
                0.38,
            );
            StudioUiPalette {
                is_dark: true,
                window_bg: rgba_u32(win_bg),
                panel_bg: rgba_u32(pnl_bg),
                card_bg: rgba_u32(crd_bg),
                control_bg: rgba_u32(0xFF212735),
                hover_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.068 },
                trough_bg: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.052 },
                track_bg: rgba_u32(0xFF0F131C),
                stage_bg: rgba_u32(0xFF0D1017),
                badge_bg: rgba_u32(0xE8161B26),
                border: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.135 },
                hairline: D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.072 },
                text_primary: rgba_u32(0xFFF2F5FA),
                text_secondary: rgba_u32(0xFF9AA7BD),
                text_muted: rgba_u32(0xFF6B7990),
                accent: soft_acc,
                accent_hover: lerp_color(soft_acc, rgba_u32(0xFFFFFFFF), 0.12),
                accent_soft: D2D1_COLOR_F { r: soft_acc.r, g: soft_acc.g, b: soft_acc.b, a: 0.22 },
                accent_text: rgba_u32(0xFFE8F1FC),
                on_accent,
                primary_btn_bg: rgba_u32(0xFFF1F4F9),
                primary_btn_hover: rgba_u32(0xFFFFFFFF),
                primary_btn_fg: rgba_u32(0xFF11151E),
                emerald: D2D1_COLOR_F { r: 0.204, g: 0.827, b: 0.600, a: 1.0 },
                coral: D2D1_COLOR_F { r: 0.902, g: 0.220, b: 0.314, a: 0.98 },
                coral_soft: rgba_u32(0x36F43F5E),
                ok: rgba_u32(0xFF34D399),
                waveform_fill: D2D1_COLOR_F { r: soft_acc.r, g: soft_acc.g, b: soft_acc.b, a: 0.84 },
                scrim: rgba_u32(0x9A05070B),
                close_hover_bg: rgba_u32(0xFFE11D48),
            }
        }
        (false, SurfaceMaterialKind::Warm) => StudioUiPalette {
            is_dark: false,
            window_bg: rgba_u32(0xFFFBF6EE),
            panel_bg: rgba_u32(0xFFF5EDE0),
            card_bg: rgba_u32(0xFFFFFCF6),
            control_bg: rgba_u32(0xFFEDE4D4),
            hover_bg: rgba_u32(0xFFE3D7C3),
            trough_bg: D2D1_COLOR_F { r: 0.12, g: 0.10, b: 0.08, a: 0.055 },
            track_bg: rgba_u32(0xFFE9E0D0),
            stage_bg: rgba_u32(0xFFF2E9DA),
            badge_bg: rgba_u32(0xE8F5EDE0),
            border: rgba_u32(0xFFD5C8B4),
            hairline: rgba_u32(0xFFE3D7C4),
            text_primary: rgba_u32(0xFF1F1A14),
            text_secondary: rgba_u32(0xFF4B4236),
            text_muted: rgba_u32(0xFF6B5F50),
            accent,
            accent_hover,
            accent_soft: D2D1_COLOR_F { r: accent.r, g: accent.g, b: accent.b, a: 0.16 },
            accent_text: rgba_u32(0xFF0F172A),
            on_accent,
            primary_btn_bg: rgba_u32(0xFF1F1A14),
            primary_btn_hover: rgba_u32(0xFF332B22),
            primary_btn_fg: rgba_u32(0xFFFFFFFF),
            emerald: D2D1_COLOR_F { r: 0.063, g: 0.620, b: 0.412, a: 1.0 },
            coral: D2D1_COLOR_F { r: 0.902, g: 0.220, b: 0.314, a: 0.98 },
            coral_soft: rgba_u32(0x2EE11D48),
            ok: rgba_u32(0xFF059669),
            waveform_fill: accent,
            scrim: rgba_u32(0x661C1917),
            close_hover_bg: rgba_u32(0xFFE11D48),
        },
        (false, _) => {
            let mut pal = StudioUiPalette {
                is_dark: false,
                window_bg: rgba_u32(0xFFF6F7F9),
                panel_bg: rgba_u32(0xFFF3F5F8),
                card_bg: rgba_u32(0xFFF9FAFB),
                control_bg: rgba_u32(0xFFEEF1F5),
                hover_bg: D2D1_COLOR_F { r: 0.059, g: 0.090, b: 0.165, a: 0.058 },
                trough_bg: D2D1_COLOR_F { r: 0.059, g: 0.090, b: 0.165, a: 0.052 },
                track_bg: rgba_u32(0xFFEBF0F5),
                stage_bg: rgba_u32(0xFFE8ECF2),
                badge_bg: rgba_u32(0xF4FFFFFF),
                border: D2D1_COLOR_F { r: 0.060, g: 0.090, b: 0.160, a: 0.135 },
                hairline: D2D1_COLOR_F { r: 0.060, g: 0.090, b: 0.160, a: 0.078 },
                text_primary: rgba_u32(0xFF111827),
                text_secondary: rgba_u32(0xFF4F5D72),
                text_muted: rgba_u32(0xFF7A8799),
                accent,
                accent_hover,
                accent_soft: D2D1_COLOR_F { r: accent.r, g: accent.g, b: accent.b, a: 0.14 },
                accent_text: rgba_u32(0xFF0F172A),
                on_accent,
                primary_btn_bg: rgba_u32(0xFF181C26),
                primary_btn_hover: rgba_u32(0xFF252B39),
                primary_btn_fg: rgba_u32(0xFFFFFFFF),
                emerald: D2D1_COLOR_F { r: 0.063, g: 0.620, b: 0.412, a: 1.0 },
                coral: D2D1_COLOR_F { r: 0.902, g: 0.220, b: 0.314, a: 0.98 },
                coral_soft: rgba_u32(0x2CE11D48),
                ok: rgba_u32(0xFF059669),
                waveform_fill: accent,
                scrim: rgba_u32(0x660F172A),
                close_hover_bg: rgba_u32(0xFFE11D48),
            };
            let ra = refined_accent(&pal);
            pal.accent = ra;
            pal.accent_hover = lerp_color(ra, rgba_u32(0xFF000000), 0.10);
            pal.accent_soft = D2D1_COLOR_F { r: ra.r, g: ra.g, b: ra.b, a: 0.14 };
            pal.waveform_fill = ra;
            pal
        }
    }
}

/// 供 `visual_snapshot_phase3.rs` 直接调用的无头演播室界面快照模型。
#[derive(Debug, Clone)]
pub struct StudioPreviewSnapshot {
    #[allow(dead_code)]
    pub raw_video_path: String,
    pub source_width: u32,
    pub source_height: u32,
    #[allow(dead_code)]
    pub preview_canvas: StudioPreviewCanvasDimensions,
    pub preparing_session: bool,
    pub playing: bool,
    pub playhead_sec: f64,
    pub duration_sec: f64,
    pub playback_speed: f64,
    pub loop_playback: bool,
    pub preview_volume: f32,
    pub preview_muted: bool,
    pub has_audio: bool,
    pub audio_gain: f32,
    pub mic_gain: f32,
    pub timeline: StudioTimelineData,
    pub video_clips: Vec<StudioVideoClip>,
    pub render_config: StudioRenderConfig,
    pub export_opts: StudioExportOptions,
    pub export_dir: String,
    pub export_name: String,
    #[allow(dead_code)]
    pub export_progress: ExportProgressState,
    pub export_active: bool,
    pub export_percent: f32,
    pub export_stage_text: String,
    pub active_drawer: DrawerTab,
    pub drawer_collapsed: bool,
    pub backdrop_category: BackdropCategory,
    pub backdrop_page: usize,
    pub anim_time_sec: f32,
    pub raw_mode_preview: bool,
    pub keep_raw_on_close: bool,
    pub is_maximized: bool,
    pub active_annot_tool: StudioAnnotationKind,
    pub active_annot_color: u32,
    pub waveform_peaks: Vec<f32>,
    pub timeline_zoom: f32,
    pub timeline_scroll_px: f32,
    pub export_modal_open: bool,
    pub export_completed_card: bool,
    pub export_result_path: String,
    pub export_result_bytes: u64,
    pub export_save_prefs: bool,
    pub export_auto_close: bool,
    pub export_toast_text: String,
    pub close_confirm_open: bool,
    pub skip_studio_next_time: bool,
    pub snap_guide_kept_sec: Option<f64>,
    /// 缓存预烘焙当前播放头帧态（由 `StudioTimelineAnalyzer::bake_evaluated_frames` 同源生成）。
    pub evaluated_frame: Option<t3k_capture_record::StudioEvaluatedFrame>,
    /// 正在舞台拖拽运镜聚焦准星（显示全景光学取景框与 `Zoom Frame %.1fx` 徽章）。
    pub dragging_zoom_focus: bool,
    /// 可选离屏舞台测试帧 `(width, height, bgra)`。
    pub stage_preview_bgra: Option<(u32, u32, Vec<u8>)>,
}

impl Default for StudioPreviewSnapshot {
    fn default() -> Self {
        Self {
            raw_video_path: String::new(),
            source_width: 1920,
            source_height: 1080,
            preview_canvas: StudioPreviewCanvasDimensions {
                width: 1280,
                height: 780,
            },
            preparing_session: false,
            playing: false,
            playhead_sec: 0.0,
            duration_sec: 5.0,
            playback_speed: 1.0,
            loop_playback: false,
            preview_volume: 1.0,
            preview_muted: false,
            has_audio: false,
            audio_gain: 1.0,
            mic_gain: 1.0,
            timeline: StudioTimelineData::default(),
            video_clips: Vec::new(),
            render_config: StudioRenderConfig::default(),
            export_opts: StudioExportOptions::default(),
            export_dir: String::new(),
            export_name: "Tools3000_Studio".to_string(),
            export_progress: ExportProgressState::DoneOk,
            export_active: false,
            export_percent: 0.0,
            export_stage_text: String::new(),
            active_drawer: DrawerTab::Background,
            drawer_collapsed: false,
            backdrop_category: BackdropCategory::All,
            backdrop_page: 0,
            anim_time_sec: 0.0,
            raw_mode_preview: false,
            keep_raw_on_close: true,
            is_maximized: false,
            active_annot_tool: StudioAnnotationKind::Rectangle,
            active_annot_color: 0xFFEF4444,
            waveform_peaks: Vec::new(),
            timeline_zoom: 1.0,
            timeline_scroll_px: 0.0,
            export_modal_open: false,
            export_completed_card: false,
            export_result_path: String::new(),
            export_result_bytes: 0,
            export_save_prefs: true,
            export_auto_close: false,
            export_toast_text: String::new(),
            close_confirm_open: false,
            skip_studio_next_time: false,
            snap_guide_kept_sec: None,
            evaluated_frame: None,
            dragging_zoom_focus: false,
            stage_preview_bgra: None,
        }
    }
}

impl StudioPreviewSnapshot {
    /// 生成丰富视觉元素的演播室默认快照（含 3 轨时间轴、2048 桶抑扬顿挫人声山峦波形与清晰静音气口）。
    pub fn demo() -> Self {
        let peaks = build_realistic_speech_demo_peaks(2048);
        let synth = build_synthetic_preview_frame(640, 360, 2.5);
        Self {
            raw_video_path: "Tools3000_Recording_Demo.mp4".to_string(),
            source_width: 1920,
            source_height: 1080,
            preview_canvas: StudioPreviewCanvasDimensions {
                width: 1280,
                height: 780,
            },
            preparing_session: false,
            playing: false,
            playhead_sec: 4.8,
            duration_sec: 16.0,
            playback_speed: 1.0,
            loop_playback: true,
            preview_volume: 0.85,
            preview_muted: false,
            has_audio: true,
            video_clips: vec![
                StudioVideoClip {
                    src_start_ms: 0,
                    src_end_ms: 7200,
                    speed: 1.0,
                },
                StudioVideoClip {
                    src_start_ms: 7200,
                    src_end_ms: 16000,
                    speed: 1.25,
                },
            ],
            timeline: StudioTimelineData {
                source_width: 1920,
                source_height: 1080,
                fps: 60,
                duration_ms: 16000,
                zoom_segments: vec![
                    StudioZoomSegment {
                        start_ms: 1800,
                        end_ms: 5600,
                        focus_x: 1920.0 * 0.44,
                        focus_y: 1080.0 * 0.48,
                        target_zoom: 1.75,
                        enabled: true,
                        manual_inserted: true,
                    },
                    StudioZoomSegment {
                        start_ms: 9400,
                        end_ms: 13200,
                        focus_x: 1920.0 * 0.62,
                        focus_y: 1080.0 * 0.55,
                        target_zoom: 2.15,
                        enabled: true,
                        manual_inserted: true,
                    },
                ],
                cursor_samples: vec![
                    StudioCursorSample {
                        pts_ms: 0,
                        x: 620.0,
                        y: 420.0,
                        kind: StudioCursorKind::Arrow,
                        left_down: false,
                        right_down: false,
                    },
                    StudioCursorSample {
                        pts_ms: 4800,
                        x: 845.0,
                        y: 518.0,
                        kind: StudioCursorKind::Hand,
                        left_down: false,
                        right_down: false,
                    },
                    StudioCursorSample {
                        pts_ms: 10000,
                        x: 1190.0,
                        y: 594.0,
                        kind: StudioCursorKind::Arrow,
                        left_down: false,
                        right_down: false,
                    },
                ],
                click_events: vec![StudioClickEvent {
                    pts_ms: 4680,
                    x: 845.0,
                    y: 518.0,
                    is_right: false,
                }],
                annotations: vec![
                    StudioAnnotationItem {
                        kind: StudioAnnotationKind::Rectangle,
                        start_ms: 2400,
                        end_ms: 6800,
                        x0: 0.24,
                        y0: 0.28,
                        x1: 0.60,
                        y1: 0.54,
                        color_hex: "#38BDF8".to_string(),
                        text: "Highlight Card".to_string(),
                        stroke_width: 3.0,
                        enabled: true,
                        custom_step_text: false,
                    },
                    StudioAnnotationItem {
                        kind: StudioAnnotationKind::StepBadge,
                        start_ms: 8200,
                        end_ms: 14000,
                        x0: 0.68,
                        y0: 0.35,
                        x1: 0.76,
                        y1: 0.43,
                        color_hex: "#EF4444".to_string(),
                        text: "1".to_string(),
                        stroke_width: 3.0,
                        enabled: true,
                        custom_step_text: true,
                    },
                ],
                ..Default::default()
            },
            render_config: StudioRenderConfig {
                background_preset_key: "abyssal_indigo".to_string(),
                padding_ratio: 0.12,
                corner_radius: 18.0,
                shadow_intensity: 0.72,
                inset_border_width: 2.0,
                ..Default::default()
            },
            waveform_peaks: peaks,
            stage_preview_bgra: Some((synth.width, synth.height, synth.bgra)),
            ..Default::default()
        }
    }
}

// ── 完整命中布局（顶栏 E2E 热区 + 抽屉 + 舞台 + 时间轴 + 弹窗） ───────────────────

#[derive(Debug, Clone, Default)]
pub(crate) struct HeaderHitLayout {
    pub header_rect: D2D_RECT_F,
    pub raw_mode_btn: D2D_RECT_F,
    pub keep_btn: D2D_RECT_F,
    pub export_btn: D2D_RECT_F,
    pub min_btn: D2D_RECT_F,
    pub max_btn: D2D_RECT_F,
    pub close_btn: D2D_RECT_F,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct StudioHitLayout {
    pub total_w: f32,
    pub total_h: f32,
    pub header: HeaderHitLayout,
    pub drawer: DrawerHitLayout,
    pub stage_rect: D2D_RECT_F,
    pub canvas_rect: D2D_RECT_F,
    pub timeline: TimelineHitLayout,
    pub modal: ModalHitLayout,
}

pub(crate) fn compute_studio_hit_layout(
    w: f32,
    h: f32,
    snap: &StudioPreviewSnapshot,
) -> StudioHitLayout {
    compute_studio_hit_layout_with_scroll(w, h, snap, 0.0)
}

pub(crate) fn compute_studio_hit_layout_with_scroll(
    w: f32,
    h: f32,
    snap: &StudioPreviewSnapshot,
    drawer_scroll_y: f32,
) -> StudioHitLayout {
    let total_w = w.max(640.0);
    let total_h = h.max(480.0);
    let header_h = HEADER_HEIGHT_DIP;
    // 1:1 对齐 main:StudioPreviewWindowRender.cpp：左侧导轨 + 检查器通高至窗底，右侧上下切分舞台与 198px 时间轴，杜绝底栏挤压左抽屉
    let full_body_h = (total_h - header_h).max(240.0);
    let stage_h = (full_body_h - TIMELINE_HEIGHT_DIP).max(160.0);

    // 顶栏按钮几何（严格覆盖 E2E `maxRc=(W-58,23)` 与 `exportBtnRc=(W-171,23)`）
    let close_btn = rect_xywh(total_w - 38.0, 8.0, 28.0, 28.0);
    let max_btn = rect_xywh(total_w - 69.0, 8.0, 28.0, 28.0);
    let min_btn = rect_xywh(total_w - 100.0, 8.0, 28.0, 28.0);
    let hdr_sep_x = min_btn.left - 8.0; // W - 108.0
    let export_btn = rect_xywh(hdr_sep_x - 96.0, 7.5, 86.0, 29.0); // [W-204, 7.5, W-118, 36.5]
    let keep_btn = rect_xywh(export_btn.left - 84.0, 7.5, 76.0, 29.0);
    let raw_mode_btn = rect_xywh(keep_btn.left - 92.0, 7.5, 86.0, 29.0);

    let header = HeaderHitLayout {
        header_rect: rect_xywh(0.0, 0.0, total_w, header_h),
        raw_mode_btn,
        keep_btn,
        export_btn,
        min_btn,
        max_btn,
        close_btn,
    };

    let drawer = compute_drawer_layout(total_w, header_h, full_body_h, snap, drawer_scroll_y);

    let rtl = OverlayI18n::global().is_rtl();
    let drawer_w = drawer.drawer_rect.right - drawer.drawer_rect.left;
    let left_occ = if rtl { 0.0 } else { 54.0 + drawer_w };
    let right_occ = if rtl { 54.0 + drawer_w } else { 0.0 };
    let right_pane_w = (total_w - left_occ - right_occ).max(200.0);
    let stage_rect = rect_xywh(left_occ, header_h, right_pane_w, stage_h);

    let canvas_rect = compute_stage_canvas_rect(
        stage_rect,
        snap.source_width,
        snap.source_height,
        &snap.export_opts,
        snap.render_config.aspect_ratio,
    );

    let timeline = compute_timeline_layout(
        rect_xywh(left_occ, header_h + stage_h, right_pane_w, TIMELINE_HEIGHT_DIP),
        snap.duration_sec,
        snap.playhead_sec,
        snap.timeline_zoom,
        snap.timeline_scroll_px,
        &snap.timeline,
        &snap.video_clips,
    );

    let modal = compute_modal_layout(total_w, total_h, snap);

    StudioHitLayout {
        total_w,
        total_h,
        header,
        drawer,
        stage_rect,
        canvas_rect,
        timeline,
        modal,
    }
}

pub(crate) fn compute_stage_canvas_rect(
    stage_rect: D2D_RECT_F,
    src_w: u32,
    src_h: u32,
    export_opts: &StudioExportOptions,
    aspect: StudioAspectRatio,
) -> D2D_RECT_F {
    let (out_w, out_h) = resolve_export_dimensions(
        src_w.max(16),
        src_h.max(16),
        export_opts,
        aspect,
    );
    let pad = 18.0;
    let avail_w = (stage_rect.right - stage_rect.left - pad * 2.0).max(80.0);
    let avail_h = (stage_rect.bottom - stage_rect.top - pad * 2.0).max(60.0);
    let ratio = (out_w as f32 / out_h.max(1) as f32).max(0.1);
    let (cw, ch) = if avail_w / avail_h > ratio {
        (avail_h * ratio, avail_h)
    } else {
        (avail_w, avail_w / ratio)
    };
    let cx = stage_rect.left + (stage_rect.right - stage_rect.left - cw) * 0.5;
    let cy = stage_rect.top + (stage_rect.bottom - stage_rect.top - ch) * 0.5;
    rect_xywh(cx, cy, cw, ch)
}

pub(crate) fn hit_test_header(hdr: &HeaderHitLayout, x: f32, y: f32) -> Option<HoverPart> {
    if hit_rect(hdr.close_btn, x, y) {
        return Some(HoverPart::HeaderClose);
    }
    if hit_rect(hdr.max_btn, x, y) {
        return Some(HoverPart::HeaderMaximize);
    }
    if hit_rect(hdr.min_btn, x, y) {
        return Some(HoverPart::HeaderMinimize);
    }
    if hit_rect(hdr.export_btn, x, y) {
        return Some(HoverPart::HeaderExport);
    }
    if hit_rect(hdr.keep_btn, x, y) {
        return Some(HoverPart::HeaderKeepRaw);
    }
    if hit_rect(hdr.raw_mode_btn, x, y) {
        return Some(HoverPart::HeaderRawMode);
    }
    None
}

// ── 外部快照入口（供 M4 `visual_snapshot_phase3.rs` 调用） ──────────────────────

/// 将 `StudioPreviewSnapshot` 真实演播室工作台界面直接渲染到指定 D2D `ID2D1RenderTarget` 的 `rect` 区域内。
pub fn render_studio_preview_snapshot_to_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: D2D_RECT_F,
    snapshot: &StudioPreviewSnapshot,
) -> Result<(), String> {
    let w = (rect.right - rect.left).max(640.0);
    let h = (rect.bottom - rect.top).max(480.0);
    let pal = resolve_studio_ui_palette();
    let brush = unsafe {
        rt.CreateSolidColorBrush(&pal.window_bg, None)
            .map_err(|e| format!("CreateSolidColorBrush failed: {e}"))?
    };

    let stage_bmp = snapshot
        .stage_preview_bgra
        .as_ref()
        .and_then(|(bw, bh, buf)| create_bitmap_from_bgra8_direct(rt, *bw, *bh, buf));

    let mut thumb_bmps = Vec::new();
    if let Some(ref bmp) = stage_bmp {
        for i in 0..8 {
            thumb_bmps.push(((i as f64 + 0.5) * (snapshot.duration_sec / 8.0), bmp.clone()));
        }
    }

    let mut backdrop_bank = StudioBackdropGpuBank::default();
    let (visible_thumbs, _, _) =
        collect_backdrop_page_items(snapshot.backdrop_category, snapshot.backdrop_page);
    backdrop_bank.ensure_thumbs_uploaded(rt, &visible_thumbs);
    let stage_bg_bmp = backdrop_bank
        .get_or_upload_stage_bg(
            rt,
            &snapshot.render_config.background_preset_key,
            &snapshot.render_config.custom_background_path,
            snapshot.render_config.background_blur,
        )
        .cloned();

    let mut prev_transform = Matrix3x2::identity();
    unsafe {
        rt.GetTransform(&mut prev_transform);
        rt.PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        let translate = Matrix3x2::translation(rect.left, rect.top);
        rt.SetTransform(&(translate * prev_transform));
    }

    let layout = compute_studio_hit_layout(w, h, snapshot);
    render_studio_scene_to_d2d(
        gfx,
        rt,
        &brush,
        &pal,
        snapshot,
        &layout,
        stage_bmp.as_ref(),
        None,
        stage_bg_bmp.as_ref(),
        None,
        &thumb_bmps,
        &backdrop_bank.thumb_bmps,
        &HoverPart::None,
        None,
        None,
        None,
        None,
        InlineEditTarget::None,
        "",
        None,
        false,
        false,
        None,
    );

    unsafe {
        rt.SetTransform(&prev_transform);
        rt.PopAxisAlignedClip();
    }
    Ok(())
}

impl StudioPreviewWindow {
    pub(crate) fn to_snapshot(&self) -> StudioPreviewSnapshot {
        let kept_ms = (self.playhead_sec * 1000.0).round().max(0.0) as i64;
        let cur_ms = StudioTimelineAnalyzer::map_kept_to_source_ms(&self.video_clips, kept_ms);
        let mut snap = StudioPreviewSnapshot {
            raw_video_path: self.raw_video_path.clone(),
            source_width: self.source_width.max(16),
            source_height: self.source_height.max(16),
            preview_canvas: self.preview_canvas,
            preparing_session: self.preparing_session,
            playing: self.playing,
            playhead_sec: self.playhead_sec,
            duration_sec: self.kept_duration_sec(),
            playback_speed: self.playback_speed,
            loop_playback: self.loop_playback,
            preview_volume: self.preview_volume,
            preview_muted: self.preview_muted,
            has_audio: self.audio_player.has_audio() || !self.decoder.waveform_peaks.is_empty(),
            audio_gain: self.audio_gain,
            mic_gain: self.mic_gain,
            timeline: self.timeline.clone(),
            video_clips: self.video_clips.clone(),
            render_config: self.render_config.clone(),
            export_opts: self.export_opts,
            export_dir: self.export_dir.clone(),
            export_name: self.export_name.clone(),
            export_progress: self.export_progress,
            export_active: self.export_active,
            export_percent: self.export_percent,
            export_stage_text: self.export_stage_text.clone(),
            active_drawer: self.active_drawer,
            drawer_collapsed: self.drawer_collapsed,
            backdrop_category: self.backdrop_category,
            backdrop_page: self.backdrop_page,
            anim_time_sec: ((super::input::now_ms() % 600_000) as f32) * 0.001,
            raw_mode_preview: self.raw_mode_preview,
            keep_raw_on_close: self.keep_raw_on_close,
            is_maximized: self.is_maximized,
            active_annot_tool: self.active_annot_tool,
            active_annot_color: self.active_annot_color,
            waveform_peaks: self.decoder.waveform_peaks.clone(),
            timeline_zoom: self.timeline_zoom,
            timeline_scroll_px: self.timeline_scroll_px,
            export_modal_open: self.export_modal_open,
            export_completed_card: self.export_completed_card,
            export_result_path: self.export_result_path.clone(),
            export_result_bytes: self.export_result_bytes,
            export_save_prefs: self.export_save_prefs,
            export_auto_close: self.export_auto_close,
            export_toast_text: self.export_toast_text.clone(),
            close_confirm_open: self.close_confirm_open,
            skip_studio_next_time: self.skip_studio_next_time,
            snap_guide_kept_sec: self.active_snap_kept_sec,
            evaluated_frame: self.sample_baked_frame_at_ms(cur_ms),
            dragging_zoom_focus: matches!(self.drag_state, super::input::DragState::StageZoomFocus { .. }),
            stage_preview_bgra: None,
        };
        if !self.decoder.has_real_video
            && let Some(ref f) = self.decoder.cached_frame
        {
            snap.stage_preview_bgra = Some((f.width, f.height, f.bgra.clone()));
        }
        snap
    }
}

// ── 主场景 D2D 渲染（被实时窗口与无头快照共用） ───────────────────────────────────

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_studio_scene_to_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    snap: &StudioPreviewSnapshot,
    lo: &StudioHitLayout,
    stage_bmp: Option<&ID2D1Bitmap>,
    custom_bg_bmp: Option<&ID2D1Bitmap>,
    preset_bg_bmp: Option<&ID2D1Bitmap>,
    watermark_bmp: Option<&ID2D1Bitmap>,
    thumb_bmps: &[(f64, ID2D1Bitmap)],
    backdrop_thumbs: &HashMap<usize, ID2D1Bitmap>,
    hovered: &HoverPart,
    selected_clip_idx: Option<usize>,
    selected_zoom_idx: Option<usize>,
    selected_annot_idx: Option<usize>,
    hover_sec: Option<f64>,
    inline_target: InlineEditTarget,
    inline_buf: &str,
    inline_sel: Option<(usize, usize)>,
    can_undo: bool,
    can_redo: bool,
    coach_anim_sec: Option<f32>,
) {
    // 1. 整体窗体底色
    fill_pill(rt, brush, rect_xywh(0.0, 0.0, lo.total_w, lo.total_h), 0.0, pal.window_bg);

    // 2. 顶栏
    draw_header(gfx, rt, brush, pal, snap, &lo.header, hovered);

    // 3. 左侧导航 + 检视抽屉
    draw_drawers(
        gfx,
        rt,
        brush,
        pal,
        snap,
        &lo.drawer,
        hovered,
        selected_annot_idx,
        inline_target,
        inline_buf,
        inline_sel,
        backdrop_thumbs,
    );

    // 4. 中央演播室舞台
    draw_stage(
        gfx,
        rt,
        brush,
        pal,
        snap,
        lo.stage_rect,
        lo.canvas_rect,
        stage_bmp,
        custom_bg_bmp,
        preset_bg_bmp,
        watermark_bmp,
        selected_zoom_idx,
        selected_annot_idx,
    );

    // 5. 底部 3 轨时间轴
    draw_timeline(
        gfx,
        rt,
        brush,
        pal,
        snap,
        &lo.timeline,
        thumb_bmps,
        hovered,
        selected_clip_idx,
        selected_zoom_idx,
        selected_annot_idx,
        hover_sec,
        can_undo,
        can_redo,
    );

    // 6. 准备态双环旋转光学快门卡片
    if snap.preparing_session {
        draw_preparing_overlay(gfx, rt, brush, pal, lo.stage_rect, snap.anim_time_sec);
    }

    // 7. 模态弹窗
    draw_modals(
        gfx,
        rt,
        brush,
        pal,
        snap,
        &lo.modal,
        lo.total_w,
        lo.total_h,
        hovered,
        inline_target,
        inline_buf,
        inline_sel,
    );

    // 8. 7 幕 60FPS 动态微缩教学引导卡（优先覆盖对应工具键）或常规微晶玻璃 Tooltip
    if !snap.export_modal_open && !snap.close_confirm_open && !snap.preparing_session {
        let showed_coach = coach_anim_sec.is_some_and(|t| {
            render_luxury_coach_card_scene(
                gfx,
                rt,
                brush,
                pal,
                lo.total_w,
                lo.total_h,
                &lo.timeline,
                hovered,
                t,
            )
        });
        if !showed_coach {
            draw_studio_hover_tooltip(gfx, rt, snap, lo, hovered);
        }
    }
}

/// 生成高度拟真的人声讲解声学包络（含清晰语段起伏与自然静音气口，供 demo/离线视觉回归使用）。
pub(crate) fn build_realistic_speech_demo_peaks(buckets: usize) -> Vec<f32> {
    let n = buckets.max(128);
    let mut out = vec![0.004f32; n];
    // 4 段真实语流 + 间歇静音气口
    let phrases: [(f32, f32, f32); 4] = [
        (0.03, 0.28, 0.78),
        (0.36, 0.56, 0.88),
        (0.68, 0.84, 0.72),
        (0.87, 0.97, 0.65),
    ];
    for (idx, slot) in out.iter_mut().enumerate() {
        let u = (idx as f32) / (n as f32);
        for &(s, e, amp) in &phrases {
            if u >= s && u <= e {
                let local = (u - s) / (e - s).max(0.01);
                let win = (local * std::f32::consts::PI).sin().powf(0.45);
                let syll = 0.42
                    + 0.36 * (u * 78.0).sin().abs()
                    + 0.22 * (u * 186.0 + 0.9).cos().abs();
                *slot = (0.04 + amp * win * syll).clamp(0.0, 0.96);
                break;
            }
        }
    }
    out
}

fn resolve_studio_hover_tooltip_target(
    snap: &StudioPreviewSnapshot,
    lo: &StudioHitLayout,
    hovered: &HoverPart,
    i18n: &OverlayI18n,
) -> Option<(D2D_RECT_F, String, bool)> {
    let hdr = &lo.header;
    let tl = &lo.timeline;
    match *hovered {
        HoverPart::HeaderRawMode => Some((
            hdr.raw_mode_btn,
            i18n.tr("切换原样直出 / 演播室美化预览", "Toggle Raw Output / Studio Effects"),
            false,
        )),
        HoverPart::HeaderKeepRaw => Some((
            hdr.keep_btn,
            i18n.tr("关闭窗口后保留原始录制素材", "Keep original raw video on close"),
            false,
        )),
        HoverPart::HeaderExport => Some((
            hdr.export_btn,
            i18n.tr("打开视频导出设置 (Ctrl+Enter)", "Export Video (Ctrl+Enter)"),
            false,
        )),
        HoverPart::HeaderMinimize => Some((hdr.min_btn, i18n.tr("最小化", "Minimize"), false)),
        HoverPart::HeaderMaximize => Some((
            hdr.max_btn,
            if snap.is_maximized {
                i18n.tr("还原窗口", "Restore Window")
            } else {
                i18n.tr("最大化窗口", "Maximize Window")
            },
            false,
        )),
        HoverPart::HeaderClose => Some((
            hdr.close_btn,
            i18n.tr("关闭演播室 (Esc)", "Close Studio (Esc)"),
            false,
        )),
        HoverPart::TimelineAddMark => Some((
            tl.btn_add_mark,
            i18n.tr("打开画面重点标注面板", "Open Screen Annotations"),
            true,
        )),
        HoverPart::TimelineAddZoom => Some((
            tl.btn_add_zoom,
            i18n.tr("在播放指针处插入镜头特写 (Z)", "Insert Zoom Keyframe (Z)"),
            true,
        )),
        HoverPart::TimelineSplit => Some((
            tl.btn_split,
            i18n.tr("在指针处拆分片段 (S)", "Split Clip at Playhead (S)"),
            true,
        )),
        HoverPart::TimelineDelete => Some((
            tl.btn_delete,
            i18n.tr("删除当前选中片段或标注 (Del)", "Delete Selected Item (Del)"),
            true,
        )),
        HoverPart::TimelineClipSpeed => Some((
            tl.btn_clip_speed,
            i18n.tr("循环切换选中片段播放倍率", "Cycle Selected Clip Speed"),
            true,
        )),
        HoverPart::TimelineUndo => Some((
            tl.btn_undo,
            i18n.tr("撤销上一步编辑 (Ctrl+Z)", "Undo Edit (Ctrl+Z)"),
            true,
        )),
        HoverPart::TimelineRedo => Some((
            tl.btn_redo,
            i18n.tr("重做编辑 (Ctrl+Y)", "Redo Edit (Ctrl+Y)"),
            true,
        )),
        HoverPart::TimelineJumpStart => Some((
            tl.btn_jump_start,
            i18n.tr("跳回视频开头 (Home)", "Jump to Start (Home)"),
            true,
        )),
        HoverPart::TimelineStepBack => Some((
            tl.btn_step_back,
            i18n.tr("后退一帧 (Left)", "Step Back Frame (Left)"),
            true,
        )),
        HoverPart::TimelinePlayPause => Some((
            tl.btn_play_pause,
            if snap.playing {
                i18n.tr("暂停预览 (Space)", "Pause Preview (Space)")
            } else {
                i18n.tr("播放预览 (Space)", "Play Preview (Space)")
            },
            true,
        )),
        HoverPart::TimelineStepFwd => Some((
            tl.btn_step_fwd,
            i18n.tr("前进一帧 (Right)", "Step Forward Frame (Right)"),
            true,
        )),
        HoverPart::TimelineSpeed => Some((
            tl.btn_speed,
            i18n.tr("切换预览倍速", "Cycle Preview Speed"),
            true,
        )),
        HoverPart::TimelineLoop => Some((
            tl.btn_loop,
            i18n.tr("切换循环播放", "Toggle Loop Playback"),
            true,
        )),
        HoverPart::TimelineZoomFit => Some((
            tl.btn_zoom_fit,
            i18n.tr("适配完整时间轴 (Ctrl+0)", "Fit Full Timeline (Ctrl+0)"),
            true,
        )),
        HoverPart::TimelineZoomOut => Some((
            tl.btn_zoom_out,
            i18n.tr("缩小时间轴 (Ctrl+-)", "Zoom Out Timeline (Ctrl+-)"),
            true,
        )),
        HoverPart::TimelineZoomIn => Some((
            tl.btn_zoom_in,
            i18n.tr("放大时间轴 (Ctrl++)", "Zoom In Timeline (Ctrl++)"),
            true,
        )),
        HoverPart::TimelineAvMute => Some((
            tl.btn_av_mute,
            i18n.tr("静音 / 取消静音预览音频 (M)", "Toggle Preview Mute (M)"),
            true,
        )),
        _ => None,
    }
}

fn draw_studio_hover_tooltip(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    snap: &StudioPreviewSnapshot,
    lo: &StudioHitLayout,
    hovered: &HoverPart,
) {
    let i18n = OverlayI18n::global();
    let Some((anchor, tip, prefer_above)) = resolve_studio_hover_tooltip_target(snap, lo, hovered, i18n)
    else {
        return;
    };
    if tip.is_empty() || anchor.right <= anchor.left || anchor.bottom <= anchor.top {
        return;
    }

    // StudioPreview 运行于 HwndRenderSurface DIP 逻辑坐标系（DPI 由硬件 RenderTarget 自动缩放），此处 scale 恒取 1.0
    let metrics = measure_glass_tooltip(gfx, &tip, 1.0, false);
    let edge_pad = 10.0;
    let max_w = (lo.total_w - edge_pad * 2.0).max(80.0);
    let tip_w = metrics.total_w.min(max_w);
    let tip_h = metrics.total_h;
    let anchor_cx = (anchor.left + anchor.right) * 0.5;
    let tip_l = (anchor_cx - tip_w * 0.5).clamp(edge_pad, (lo.total_w - edge_pad - tip_w).max(edge_pad));
    let gap = 6.0;
    let mut tip_t = if prefer_above {
        anchor.top - tip_h - gap
    } else {
        anchor.bottom + gap
    };
    if tip_t < edge_pad {
        tip_t = (anchor.bottom + gap).min((lo.total_h - edge_pad - tip_h).max(edge_pad));
    } else if tip_t + tip_h > lo.total_h - edge_pad {
        tip_t = (anchor.top - tip_h - gap).max(edge_pad);
    }
    let tip_rc = RectF::new(tip_l, tip_t, tip_l + tip_w, tip_t + tip_h);

    let hub = OverlayThemeHub::global();
    let theme_snap = hub.snapshot();
    let theme_pal = hub.current_palette();
    draw_glass_tooltip_bubble(
        gfx,
        rt,
        tip_rc,
        &tip,
        1.0,
        &theme_pal,
        hub.current_floating_style(),
        to_graphics_material(theme_snap.surface_material),
        theme_snap.capabilities.transparency_enabled,
        None,
        false,
    );
}

fn draw_precision_primary_button(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rc: D2D_RECT_F,
    radius: f32,
    hovered: bool,
    pal: &StudioUiPalette,
) {
    let shadow_rc = D2D_RECT_F {
        left: rc.left,
        top: rc.top + 1.1,
        right: rc.right,
        bottom: rc.bottom + 1.5,
    };
    fill_pill(
        rt,
        brush,
        shadow_rc,
        radius,
        D2D1_COLOR_F {
            r: 0.02,
            g: 0.03,
            b: 0.07,
            a: if pal.is_dark { 0.36 } else { 0.16 },
        },
    );
    fill_pill(
        rt,
        brush,
        rc,
        radius,
        if hovered {
            pal.primary_btn_hover
        } else {
            pal.primary_btn_bg
        },
    );
    unsafe {
        brush.SetColor(&D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: if pal.is_dark { 0.65 } else { 0.16 },
        });
        rt.DrawLine(
            pt(rc.left + radius, rc.top + 0.7),
            pt(rc.right - radius, rc.top + 0.7),
            brush,
            0.85,
            None,
        );
    }
}

fn draw_header(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    snap: &StudioPreviewSnapshot,
    hdr: &HeaderHitLayout,
    hovered: &HoverPart,
) {
    let i18n = OverlayI18n::global();
    let modal_blocked = snap.export_modal_open || snap.close_confirm_open || snap.export_active;
    fill_pill(rt, brush, hdr.header_rect, 0.0, pal.panel_bg);
    unsafe {
        brush.SetColor(&pal.hairline);
        rt.DrawLine(
            pt(0.0, hdr.header_rect.bottom - 0.5),
            pt(hdr.header_rect.right, hdr.header_rect.bottom - 0.5),
            brush,
            1.0,
            None,
        );
    }

    // 1:1 复刻 main:StudioPreviewWindowRender.cpp 墨曜/石墨镜头微标 + 珊瑚录制点
    let logo_badge = rect_xywh(14.0, 11.0, 22.0, 22.0);
    fill_stroke_pill(
        rt,
        brush,
        logo_badge,
        6.0,
        if pal.is_dark {
            pal.control_bg
        } else {
            pal.primary_btn_bg
        },
        if pal.is_dark {
            pal.border
        } else {
            D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }
        },
        0.85,
    );
    let lcx = (logo_badge.left + logo_badge.right) * 0.5;
    let lcy = (logo_badge.top + logo_badge.bottom) * 0.5;
    unsafe {
        brush.SetColor(&D2D1_COLOR_F {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.95,
        });
        rt.DrawEllipse(
            &D2D1_ELLIPSE {
                point: pt(lcx, lcy),
                radiusX: 5.6,
                radiusY: 5.6,
            },
            brush,
            1.4,
            None,
        );
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt(lcx, lcy),
                radiusX: 2.0,
                radiusY: 2.0,
            },
            brush,
        );
        brush.SetColor(&pal.coral);
        rt.FillEllipse(
            &D2D1_ELLIPSE {
                point: pt(logo_badge.right - 4.4, logo_badge.top + 4.4),
                radiusX: 1.75,
                radiusY: 1.75,
            },
            brush,
        );
    }

    let title = i18n.tr("Tools3000 录屏演播室", "Tools3000 Studio");
    let title_right: f32 = if matches!(
        i18n.current_language(),
        t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
    ) {
        228.0
    } else {
        192.0
    };
    draw_studio_text(
        gfx,
        rt,
        &title,
        rect_xywh(44.0, 0.0, (title_right - 44.0).max(120.0), hdr.header_rect.bottom),
        14.0,
        pal.text_primary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Bold,
        false,
    );

    // 超克制无框等宽规格胶囊（分辨率 · 时长）
    let (out_w, out_h) = resolve_export_dimensions(
        snap.source_width,
        snap.source_height,
        &snap.export_opts,
        snap.render_config.aspect_ratio,
    );
    let meta_txt = format!("{out_w}×{out_h} · {}", format_timecode(snap.duration_sec));
    let meta_w = ((meta_txt.chars().count() as f32) * 7.5 + 18.0).clamp(96.0, 220.0);
    let dim_r = rect_xywh(title_right + 4.0, 11.0, meta_w, 22.0);
    if dim_r.right + 10.0 < hdr.raw_mode_btn.left {
        fill_pill(rt, brush, dim_r, 6.0, pal.trough_bg);
        draw_studio_text(
            gfx,
            rt,
            &meta_txt,
            dim_r,
            11.8,
            pal.text_secondary,
            TextAlign::Center,
            TextParaAlign::Center,
            TextWeight::Medium,
            true,
        );
    }

    // 快捷次级 Ghost 按钮：[原样模式]（透明无塑料壳，激活态柔和翡翠微点）
    let raw_hov = *hovered == HoverPart::HeaderRawMode && !modal_blocked;
    if snap.raw_mode_preview {
        let mut fill = pal.emerald;
        fill.a = if pal.is_dark {
            if raw_hov { 0.22 } else { 0.15 }
        } else if raw_hov {
            0.15
        } else {
            0.10
        };
        let mut bd = pal.emerald;
        bd.a = if pal.is_dark { 0.42 } else { 0.34 };
        fill_stroke_pill(rt, brush, hdr.raw_mode_btn, 7.0, fill, bd, 0.85);
    } else if raw_hov {
        fill_pill(rt, brush, hdr.raw_mode_btn, 7.0, pal.hover_bg);
    }
    let dot_cy = (hdr.raw_mode_btn.top + hdr.raw_mode_btn.bottom) * 0.5;
    unsafe {
        brush.SetColor(if snap.raw_mode_preview {
            &pal.emerald
        } else {
            &pal.text_secondary
        });
        if snap.raw_mode_preview {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt(hdr.raw_mode_btn.left + 12.0, dot_cy),
                    radiusX: 3.2,
                    radiusY: 3.2,
                },
                brush,
            );
        } else {
            rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: pt(hdr.raw_mode_btn.left + 12.0, dot_cy),
                    radiusX: 3.0,
                    radiusY: 3.0,
                },
                brush,
                1.25,
                None,
            );
        }
    }
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("原样模式", "Raw Mode"),
        D2D_RECT_F {
            left: hdr.raw_mode_btn.left + 20.0,
            top: hdr.raw_mode_btn.top,
            right: hdr.raw_mode_btn.right - 4.0,
            bottom: hdr.raw_mode_btn.bottom,
        },
        12.0,
        if snap.raw_mode_preview {
            pal.emerald
        } else if raw_hov {
            pal.text_primary
        } else {
            pal.text_secondary
        },
        TextAlign::Center,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );

    // 次级极细发丝 Ghost 按钮：[保留原片]
    let keep_hov = *hovered == HoverPart::HeaderKeepRaw && !modal_blocked;
    if keep_hov {
        fill_pill(rt, brush, hdr.keep_btn, 7.0, pal.hover_bg);
    }
    unsafe {
        brush.SetColor(if keep_hov { &pal.border } else { &pal.hairline });
        rt.DrawRoundedRectangle(&rounded_rect(hdr.keep_btn, 7.0), brush, 0.9, None);
    }
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("保留原片", "Keep Raw"),
        hdr.keep_btn,
        12.0,
        if keep_hov {
            pal.text_primary
        } else {
            pal.text_secondary
        },
        TextAlign::Center,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );

    // 全窗唯一视觉主按钮：高定墨曜/钛白 [导出]（弹窗打开或导出进行中自动抑制悬停高亮）
    let exp_hov = *hovered == HoverPart::HeaderExport && !modal_blocked;
    draw_precision_primary_button(rt, brush, hdr.export_btn, 7.0, exp_hov, pal);
    draw_studio_icon(
        gfx,
        rt,
        brush,
        StudioIcon::Export,
        rect_xywh(
            hdr.export_btn.left + 8.0,
            hdr.export_btn.top,
            20.0,
            hdr.export_btn.bottom - hdr.export_btn.top,
        ),
        14.0,
        pal.primary_btn_fg,
    );
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("导出", "Export"),
        rect_xywh(
            hdr.export_btn.left + 26.0,
            hdr.export_btn.top,
            hdr.export_btn.right - hdr.export_btn.left - 32.0,
            hdr.export_btn.bottom - hdr.export_btn.top,
        ),
        12.5,
        pal.primary_btn_fg,
        TextAlign::Center,
        TextParaAlign::Center,
        TextWeight::Bold,
        false,
    );

    let sep_x = hdr.min_btn.left - 8.0;
    unsafe {
        brush.SetColor(&pal.hairline);
        rt.DrawLine(pt(sep_x, 12.0), pt(sep_x, 32.0), brush, 1.0, None);
    }

    let min_hov = *hovered == HoverPart::HeaderMinimize && !modal_blocked;
    if min_hov {
        fill_pill(rt, brush, hdr.min_btn, 6.0, pal.hover_bg);
    }
    draw_studio_icon(
        gfx,
        rt,
        brush,
        StudioIcon::Minimize,
        hdr.min_btn,
        13.0,
        if min_hov { pal.text_primary } else { pal.text_secondary },
    );

    let max_hov = *hovered == HoverPart::HeaderMaximize && !modal_blocked;
    if max_hov {
        fill_pill(rt, brush, hdr.max_btn, 6.0, pal.hover_bg);
    }
    draw_studio_icon(
        gfx,
        rt,
        brush,
        if snap.is_maximized {
            StudioIcon::Restore
        } else {
            StudioIcon::Maximize
        },
        hdr.max_btn,
        13.0,
        if max_hov { pal.text_primary } else { pal.text_secondary },
    );

    let cls_hov = *hovered == HoverPart::HeaderClose;
    if cls_hov {
        fill_pill(rt, brush, hdr.close_btn, 6.0, pal.close_hover_bg);
    }
    draw_studio_icon(
        gfx,
        rt,
        brush,
        StudioIcon::Close,
        hdr.close_btn,
        13.0,
        if cls_hov {
            rgba_u32(0xFFFFFFFF)
        } else {
            pal.text_secondary
        },
    );
}

// ── 辅助绘图、文本封装与全矢量图标统一入口 ─────────────────────────────────────

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_studio_text(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    text: &str,
    r: D2D_RECT_F,
    font_px: f32,
    color: D2D1_COLOR_F,
    align: TextAlign,
    para: TextParaAlign,
    weight: TextWeight,
    mono: bool,
) {
    let rect = RectF::new(r.left, r.top, r.right, r.bottom);
    let col = ColorF {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    };
    let safe_px = font_px.max(MIN_ACCESSIBLE_FONT_PX);
    let opts = TextDrawOptions {
        font_family: if mono { Some("Consolas") } else { None },
        wrap: false,
        ellipsis: true,
        ..Default::default()
    };
    draw_themed_text_with_options_d2d(gfx, rt, text, rect, col, safe_px, weight, align, para, &opts);
}

pub(crate) fn create_bitmap_from_bgra8_direct(
    rt: &ID2D1RenderTarget,
    w: u32,
    h: u32,
    bgra: &[u8],
) -> Option<ID2D1Bitmap> {
    if w == 0 || h == 0 {
        return None;
    }
    let expected = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if bgra.len() != expected {
        return None;
    }
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    unsafe {
        rt.CreateBitmap(
            D2D_SIZE_U { width: w, height: h },
            Some(bgra.as_ptr().cast()),
            w * 4,
            &props,
        )
        .ok()
    }
}

pub(crate) fn fill_pill(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    radius: f32,
    color: D2D1_COLOR_F,
) {
    unsafe {
        brush.SetColor(&color);
        if radius <= 0.1 {
            rt.FillRectangle(&r, brush);
        } else {
            rt.FillRoundedRectangle(&rounded_rect(r, radius), brush);
        }
    }
}

pub(crate) fn fill_stroke_pill(
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    r: D2D_RECT_F,
    radius: f32,
    fill: D2D1_COLOR_F,
    stroke: D2D1_COLOR_F,
    stroke_w: f32,
) {
    unsafe {
        brush.SetColor(&fill);
        if radius <= 0.1 {
            rt.FillRectangle(&r, brush);
        } else {
            rt.FillRoundedRectangle(&rounded_rect(r, radius), brush);
        }
        if stroke_w > 0.05 && stroke.a > 0.01 {
            brush.SetColor(&stroke);
            if radius <= 0.1 {
                rt.DrawRectangle(&r, brush, stroke_w, None);
            } else {
                rt.DrawRoundedRectangle(&rounded_rect(r, radius), brush, stroke_w, None);
            }
        }
    }
}

pub(crate) fn draw_studio_icon(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    icon: StudioIcon,
    bounds: D2D_RECT_F,
    size: f32,
    color: D2D1_COLOR_F,
) {
    let cx = (bounds.left + bounds.right) * 0.5;
    let cy = (bounds.top + bounds.bottom) * 0.5;
    let half = size * 0.5;
    let target = RectF::new(cx - half, cy - half, cx + half, cy + half);
    let c = ColorF {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a,
    };

    let mapped = match icon {
        StudioIcon::Background => Some(VectorIconId::PropPalette),
        StudioIcon::Camera => Some(VectorIconId::ActionRecordVideo),
        StudioIcon::Cursor => Some(VectorIconId::ActionClickThrough),
        StudioIcon::Annotations => Some(VectorIconId::ActionAnnotator),
        StudioIcon::Audio => Some(VectorIconId::ActionSpeaker),
        StudioIcon::AudioMuted => Some(VectorIconId::ActionSpeakerMuted),
        StudioIcon::Watermark => Some(VectorIconId::ToolWatermark),
        StudioIcon::Export => Some(VectorIconId::ActionSave),
        StudioIcon::Check => Some(VectorIconId::ActionCheck),
        StudioIcon::Close => Some(VectorIconId::ActionClose),
        StudioIcon::Undo => Some(VectorIconId::ActionUndo),
        StudioIcon::Redo => Some(VectorIconId::ActionRedo),
        StudioIcon::CollapseLeft => Some(VectorIconId::ActionCollapse),
        StudioIcon::ExpandRight => Some(VectorIconId::ActionExpand),
        StudioIcon::Rect => Some(VectorIconId::ToolRectangle),
        StudioIcon::Ellipse => Some(VectorIconId::ToolEllipse),
        StudioIcon::Arrow => Some(VectorIconId::ToolArrow),
        StudioIcon::Text => Some(VectorIconId::ToolText),
        StudioIcon::Blur => Some(VectorIconId::ToolBlur),
        StudioIcon::Step => Some(VectorIconId::ToolNumber),
        StudioIcon::Spotlight => Some(VectorIconId::ToolSpotlight),
        StudioIcon::Highlight => Some(VectorIconId::ToolHighlight),
        _ => None,
    };

    if let Some(vid) = mapped {
        render_vector_icon_d2d(gfx, rt, vid, target, c, Some(1.65));
        return;
    }

    unsafe { brush.SetColor(&color) };
    match icon {
        StudioIcon::Minimize => unsafe {
            let s = size * 0.38;
            rt.DrawLine(pt(cx - s, cy + 1.0), pt(cx + s, cy + 1.0), brush, 1.6, None);
        },
        StudioIcon::Maximize => unsafe {
            let s = size * 0.38;
            rt.DrawRoundedRectangle(
                &rounded_rect(rect_xywh(cx - s, cy - s, s * 2.0, s * 2.0), 1.5),
                brush,
                1.5,
                None,
            );
        },
        StudioIcon::Restore => unsafe {
            let s = size * 0.32;
            rt.DrawRectangle(&rect_xywh(cx - s + 2.0, cy - s - 1.0, s * 1.8, s * 1.8), brush, 1.4, None);
            rt.DrawRectangle(&rect_xywh(cx - s - 1.0, cy - s + 2.0, s * 1.8, s * 1.8), brush, 1.4, None);
        },
        StudioIcon::Play => unsafe {
            let p0 = pt(cx - half * 0.45, cy - half * 0.62);
            let p1 = pt(cx + half * 0.68, cy);
            let p2 = pt(cx - half * 0.45, cy + half * 0.62);
            if let Ok(pg) = gfx.d2d_factory.CreatePathGeometry()
                && let Ok(sink) = pg.Open()
            {
                sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_FILLED);
                sink.AddLines(&[p1, p2]);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                if sink.Close().is_ok() {
                    rt.FillGeometry(&pg, brush, None);
                }
            }
        },
        StudioIcon::Pause => unsafe {
            let bar_w = (size * 0.22).max(2.5);
            let bar_h = size * 0.68;
            rt.FillRoundedRectangle(
                &rounded_rect(rect_xywh(cx - bar_w * 1.45, cy - bar_h * 0.5, bar_w, bar_h), 1.0),
                brush,
            );
            rt.FillRoundedRectangle(
                &rounded_rect(rect_xywh(cx + bar_w * 0.45, cy - bar_h * 0.5, bar_w, bar_h), 1.0),
                brush,
            );
        },
        StudioIcon::StepBack => unsafe {
            let s = half * 0.48;
            rt.DrawLine(pt(cx + s * 0.5, cy - s), pt(cx - s * 0.6, cy), brush, 1.7, None);
            rt.DrawLine(pt(cx - s * 0.6, cy), pt(cx + s * 0.5, cy + s), brush, 1.7, None);
        },
        StudioIcon::StepFwd => unsafe {
            let s = half * 0.48;
            rt.DrawLine(pt(cx - s * 0.5, cy - s), pt(cx + s * 0.6, cy), brush, 1.7, None);
            rt.DrawLine(pt(cx + s * 0.6, cy), pt(cx - s * 0.5, cy + s), brush, 1.7, None);
        },
        StudioIcon::Split => unsafe {
            let s = half * 0.65;
            rt.DrawLine(pt(cx, cy - s), pt(cx, cy + s), brush, 1.7, None);
            rt.DrawLine(pt(cx - s * 0.65, cy - s * 0.45), pt(cx + s * 0.65, cy + s * 0.45), brush, 1.4, None);
            rt.DrawLine(pt(cx - s * 0.65, cy + s * 0.45), pt(cx + s * 0.65, cy - s * 0.45), brush, 1.4, None);
        },
        _ => {}
    }
}
