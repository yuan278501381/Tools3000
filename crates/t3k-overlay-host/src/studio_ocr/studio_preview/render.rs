//! 演播室 D2D 完整渲染管线与无头视觉快照入口 (`StudioPreviewSnapshot`)。
//!
//! 职责：
//! - 导出 `StudioPreviewSnapshot` 与 `render_studio_preview_snapshot_to_d2d`，供 M4 `visual_snapshot_phase3.rs` 直接渲染真实演播室界面；
//! - 实现 5 档材质 + 深浅模式 + 动态强调色 + WCAG AAA 高对比度降级 (`>= 7.0:1`)；
//! - 保持 E2E 无边框顶栏精准热区（`maxRc` 覆盖 `W-58,23`、`exportBtnRc` 覆盖 `W-171,23`）与纯矢量窗口三键。

use t3k_capture_record::{
    ExportProgressState, StudioAnnotationItem, StudioAnnotationKind, StudioAspectRatio,
    StudioClickEffectStyle, StudioClickEvent, StudioCursorKind, StudioCursorSample,
    StudioExportOptions, StudioPreviewCanvasDimensions, StudioRenderConfig, StudioTimelineData,
    StudioVideoClip, StudioZoomMode, StudioZoomSegment, resolve_export_dimensions,
    resolve_safe_studio_crop_rect, safe_clamp_f32,
};
use t3k_graphics::{ColorF, RectF, VectorIconId};
use t3k_system::SurfaceMaterialKind;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F,
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_END_CLOSED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
    D2D1_BITMAP_PROPERTIES, D2D1_ELLIPSE, ID2D1Bitmap, ID2D1RenderTarget, ID2D1SolidColorBrush,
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
use crate::theme_sync::{MIN_ACCESSIBLE_FONT_PX, OverlayThemeHub};

use super::drawers::{
    BACKDROP_CATALOG, BackdropCategory, BackdropPreset, DrawerHitLayout, DrawerTab,
    compute_drawer_layout, draw_drawers,
};
use super::export_ui::{ModalHitLayout, compute_modal_layout, draw_modals};
use super::timeline::{
    TIMELINE_HEIGHT_DIP, TimelineHitLayout, compute_timeline_layout, draw_timeline,
    hit_rect,
};
use super::video_decoder::build_synthetic_preview_frame;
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
    pub window_bg: D2D1_COLOR_F,
    pub panel_bg: D2D1_COLOR_F,
    pub card_bg: D2D1_COLOR_F,
    pub control_bg: D2D1_COLOR_F,
    pub hover_bg: D2D1_COLOR_F,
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
            window_bg: if is_dark { rgba_u32(0xFF000000) } else { rgba_u32(0xFFFFFFFF) },
            panel_bg: if is_dark { rgba_u32(0xFF050505) } else { rgba_u32(0xFFF5F5F5) },
            card_bg: if is_dark { rgba_u32(0xFF0A0A0A) } else { rgba_u32(0xFFFFFFFF) },
            control_bg: if is_dark { rgba_u32(0xFF141414) } else { rgba_u32(0xFFEEEEEE) },
            hover_bg: if is_dark { rgba_u32(0xFF262626) } else { rgba_u32(0xFFDCDCDC) },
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
            window_bg: rgba_u32(0xFF161311),
            panel_bg: rgba_u32(0xFF1D1916),
            card_bg: rgba_u32(0xFF241F1B),
            control_bg: rgba_u32(0xFF2C2621),
            hover_bg: rgba_u32(0xFF383029),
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
            coral: rgba_u32(0xFFF43F5E),
            coral_soft: rgba_u32(0x36F43F5E),
            ok: rgba_u32(0xFF34D399),
            waveform_fill: rgba_u32(0xFF38BDF8),
            scrim: rgba_u32(0x9A080604),
            close_hover_bg: rgba_u32(0xFFE11D48),
        },
        (true, _) => {
            let (win_bg, pnl_bg, crd_bg) = match snap.surface_material {
                SurfaceMaterialKind::Mica | SurfaceMaterialKind::MicaAlt => {
                    (0xFF11151E, 0xFF161B26, 0xFF1C2230)
                }
                SurfaceMaterialKind::Acrylic => (0xEB0E121A, 0xF0141924, 0xF51A202E),
                _ => (0xFF0E121A, 0xFF131823, 0xFF19202D),
            };
            StudioUiPalette {
                window_bg: rgba_u32(win_bg),
                panel_bg: rgba_u32(pnl_bg),
                card_bg: rgba_u32(crd_bg),
                control_bg: rgba_u32(0xFF222A3A),
                hover_bg: rgba_u32(0xFF2C364B),
                track_bg: rgba_u32(0xFF0B0E15),
                stage_bg: rgba_u32(0xFF090C12),
                badge_bg: rgba_u32(0xDE1B2230),
                border: rgba_u32(0xFF334155),
                hairline: rgba_u32(0xFF232C3D),
                text_primary: rgba_u32(0xFFF8FAFC),
                text_secondary: rgba_u32(0xFFCBD5E1),
                text_muted: rgba_u32(0xFF94A3B8),
                accent,
                accent_hover,
                accent_soft: D2D1_COLOR_F { r: accent.r, g: accent.g, b: accent.b, a: 0.24 },
                accent_text: rgba_u32(0xFFE0F2FE),
                on_accent,
                coral: rgba_u32(0xFFF43F5E),
                coral_soft: rgba_u32(0x36F43F5E),
                ok: rgba_u32(0xFF34D399),
                waveform_fill: D2D1_COLOR_F { r: accent.r, g: accent.g, b: accent.b, a: 0.86 },
                scrim: rgba_u32(0x9A05070B),
                close_hover_bg: rgba_u32(0xFFE11D48),
            }
        }
        (false, SurfaceMaterialKind::Warm) => StudioUiPalette {
            window_bg: rgba_u32(0xFFFBF6EE),
            panel_bg: rgba_u32(0xFFF5EDE0),
            card_bg: rgba_u32(0xFFFFFCF6),
            control_bg: rgba_u32(0xFFEDE4D4),
            hover_bg: rgba_u32(0xFFE3D7C3),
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
            coral: rgba_u32(0xFFE11D48),
            coral_soft: rgba_u32(0x2EE11D48),
            ok: rgba_u32(0xFF059669),
            waveform_fill: accent,
            scrim: rgba_u32(0x661C1917),
            close_hover_bg: rgba_u32(0xFFE11D48),
        },
        (false, _) => StudioUiPalette {
            window_bg: rgba_u32(0xFFF4F6FA),
            panel_bg: rgba_u32(0xFFECEFF6),
            card_bg: rgba_u32(0xFFFFFFFF),
            control_bg: rgba_u32(0xFFE3E8F2),
            hover_bg: rgba_u32(0xFFD5DCEB),
            track_bg: rgba_u32(0xFFE2E7F0),
            stage_bg: rgba_u32(0xFFE8ECF4),
            badge_bg: rgba_u32(0xECFFFFFF),
            border: rgba_u32(0xFFCBD5E1),
            hairline: rgba_u32(0xFFDCE2ED),
            text_primary: rgba_u32(0xFF0F172A),
            text_secondary: rgba_u32(0xFF334155),
            text_muted: rgba_u32(0xFF475569),
            accent,
            accent_hover,
            accent_soft: D2D1_COLOR_F { r: accent.r, g: accent.g, b: accent.b, a: 0.15 },
            accent_text: rgba_u32(0xFF0F172A),
            on_accent,
            coral: rgba_u32(0xFFE11D48),
            coral_soft: rgba_u32(0x2CE11D48),
            ok: rgba_u32(0xFF059669),
            waveform_fill: accent,
            scrim: rgba_u32(0x660F172A),
            close_hover_bg: rgba_u32(0xFFE11D48),
        },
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
            stage_preview_bgra: None,
        }
    }
}

impl StudioPreviewSnapshot {
    /// 生成丰富视觉元素的演播室默认快照（含 3 轨时间轴、山峦波形、运镜胶囊、标注与展开抽屉）。
    pub fn demo() -> Self {
        let mut peaks = Vec::with_capacity(140);
        for i in 0..140 {
            let t = i as f32 * 0.22;
            let env = (0.45 + 0.42 * t.sin().abs() + 0.22 * (t * 2.7).cos().abs()).min(1.0);
            peaks.push(env);
        }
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
    let body_h = (total_h - header_h - TIMELINE_HEIGHT_DIP).max(180.0);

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

    let drawer = compute_drawer_layout(total_w, header_h, body_h, snap, drawer_scroll_y);

    let rtl = OverlayI18n::global().is_rtl();
    let drawer_w = drawer.drawer_rect.right - drawer.drawer_rect.left;
    let left_occ = if rtl { 0.0 } else { 54.0 + drawer_w };
    let right_occ = if rtl { 54.0 + drawer_w } else { 0.0 };
    let stage_rect = rect_xywh(
        left_occ,
        header_h,
        (total_w - left_occ - right_occ).max(200.0),
        body_h,
    );

    let canvas_rect = compute_stage_canvas_rect(
        stage_rect,
        snap.source_width,
        snap.source_height,
        &snap.export_opts,
        snap.render_config.aspect_ratio,
    );

    let timeline = compute_timeline_layout(
        rect_xywh(0.0, header_h + body_h, total_w, TIMELINE_HEIGHT_DIP),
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
        None,
        &thumb_bmps,
        &HoverPart::None,
        None,
        None,
        None,
        None,
        InlineEditTarget::None,
        "",
        false,
        false,
    );

    unsafe {
        rt.SetTransform(&prev_transform);
        rt.PopAxisAlignedClip();
    }
    Ok(())
}

impl StudioPreviewWindow {
    pub(crate) fn to_snapshot(&self) -> StudioPreviewSnapshot {
        let mut snap = StudioPreviewSnapshot {
            raw_video_path: self.raw_video_path.clone(),
            source_width: self.source_width.max(16),
            source_height: self.source_height.max(16),
            preview_canvas: self.preview_canvas,
            preparing_session: self.preparing_session,
            playing: self.playing,
            playhead_sec: self.playhead_sec,
            duration_sec: self.decoder.duration_sec.max(0.5),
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
    watermark_bmp: Option<&ID2D1Bitmap>,
    thumb_bmps: &[(f64, ID2D1Bitmap)],
    hovered: &HoverPart,
    selected_clip_idx: Option<usize>,
    selected_zoom_idx: Option<usize>,
    selected_annot_idx: Option<usize>,
    hover_sec: Option<f64>,
    inline_target: InlineEditTarget,
    inline_buf: &str,
    can_undo: bool,
    can_redo: bool,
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

    // 6. 准备态轻遮罩
    if snap.preparing_session {
        draw_preparing_overlay(gfx, rt, brush, pal, lo.stage_rect);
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
    );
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
    fill_pill(rt, brush, hdr.header_rect, 0.0, pal.panel_bg);
    unsafe {
        brush.SetColor(&pal.hairline);
        rt.DrawLine(
            pt(0.0, hdr.header_rect.bottom),
            pt(hdr.header_rect.right, hdr.header_rect.bottom),
            brush,
            1.0,
            None,
        );
    }

    let badge = rect_xywh(14.0, 9.0, 26.0, 26.0);
    fill_pill(rt, brush, badge, 7.0, pal.accent_soft);
    draw_studio_icon(gfx, rt, brush, StudioIcon::Camera, badge, 15.0, pal.accent);

    let title = i18n.tr("Tools3000 录屏演播室", "Tools3000 Studio");
    draw_studio_text(
        gfx,
        rt,
        &title,
        rect_xywh(48.0, 6.0, 178.0, 32.0),
        14.0,
        pal.text_primary,
        TextAlign::Leading,
        TextParaAlign::Center,
        TextWeight::Bold,
        false,
    );

    let (out_w, out_h) = resolve_export_dimensions(
        snap.source_width,
        snap.source_height,
        &snap.export_opts,
        snap.render_config.aspect_ratio,
    );
    let dim_txt = format!("{out_w}x{out_h}");
    let dim_r = rect_xywh(232.0, 10.0, 98.0, 24.0);
    if dim_r.right + 16.0 < hdr.raw_mode_btn.left {
        fill_stroke_pill(rt, brush, dim_r, 6.0, pal.control_bg, pal.border, 1.0);
        draw_studio_text(
            gfx,
            rt,
            &dim_txt,
            dim_r,
            11.8,
            pal.text_secondary,
            TextAlign::Center,
            TextParaAlign::Center,
            TextWeight::SemiBold,
            true,
        );
    }

    let raw_hov = *hovered == HoverPart::HeaderRawMode;
    fill_stroke_pill(
        rt,
        brush,
        hdr.raw_mode_btn,
        7.0,
        if snap.raw_mode_preview {
            pal.accent_soft
        } else if raw_hov {
            pal.hover_bg
        } else {
            pal.control_bg
        },
        if snap.raw_mode_preview { pal.accent } else { pal.border },
        1.0,
    );
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("原片预览", "Raw Mode"),
        hdr.raw_mode_btn,
        12.0,
        if snap.raw_mode_preview { pal.accent_text } else { pal.text_primary },
        TextAlign::Center,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );

    let keep_hov = *hovered == HoverPart::HeaderKeepRaw;
    fill_stroke_pill(
        rt,
        brush,
        hdr.keep_btn,
        7.0,
        if snap.keep_raw_on_close {
            pal.accent_soft
        } else if keep_hov {
            pal.hover_bg
        } else {
            pal.control_bg
        },
        if snap.keep_raw_on_close { pal.accent } else { pal.border },
        1.0,
    );
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("保留原片", "Keep Raw"),
        hdr.keep_btn,
        12.0,
        if snap.keep_raw_on_close { pal.accent_text } else { pal.text_primary },
        TextAlign::Center,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );

    let exp_hov = *hovered == HoverPart::HeaderExport;
    fill_stroke_pill(
        rt,
        brush,
        hdr.export_btn,
        8.0,
        if exp_hov { pal.accent_hover } else { pal.accent },
        pal.accent,
        1.0,
    );
    draw_studio_icon(
        gfx,
        rt,
        brush,
        StudioIcon::Export,
        rect_xywh(hdr.export_btn.left + 8.0, hdr.export_btn.top, 20.0, hdr.export_btn.bottom - hdr.export_btn.top),
        14.0,
        pal.on_accent,
    );
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("导出", "Export"),
        rect_xywh(hdr.export_btn.left + 26.0, hdr.export_btn.top, hdr.export_btn.right - hdr.export_btn.left - 32.0, hdr.export_btn.bottom - hdr.export_btn.top),
        12.5,
        pal.on_accent,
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

    let min_hov = *hovered == HoverPart::HeaderMinimize;
    fill_pill(rt, brush, hdr.min_btn, 6.0, if min_hov { pal.hover_bg } else { pal.panel_bg });
    draw_studio_icon(gfx, rt, brush, StudioIcon::Minimize, hdr.min_btn, 13.0, pal.text_primary);

    let max_hov = *hovered == HoverPart::HeaderMaximize;
    fill_pill(rt, brush, hdr.max_btn, 6.0, if max_hov { pal.hover_bg } else { pal.panel_bg });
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
        pal.text_primary,
    );

    let cls_hov = *hovered == HoverPart::HeaderClose;
    fill_pill(rt, brush, hdr.close_btn, 6.0, if cls_hov { pal.close_hover_bg } else { pal.panel_bg });
    draw_studio_icon(
        gfx,
        rt,
        brush,
        StudioIcon::Close,
        hdr.close_btn,
        13.0,
        if cls_hov { rgba_u32(0xFFFFFFFF) } else { pal.text_primary },
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_stage(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    snap: &StudioPreviewSnapshot,
    stage_rect: D2D_RECT_F,
    canvas_rect: D2D_RECT_F,
    stage_bmp: Option<&ID2D1Bitmap>,
    custom_bg_bmp: Option<&ID2D1Bitmap>,
    watermark_bmp: Option<&ID2D1Bitmap>,
    selected_zoom_idx: Option<usize>,
    selected_annot_idx: Option<usize>,
) {
    fill_pill(rt, brush, stage_rect, 0.0, pal.stage_bg);
    if canvas_rect.right <= canvas_rect.left || canvas_rect.bottom <= canvas_rect.top {
        return;
    }

    let rc = &snap.render_config;
    let cw = canvas_rect.right - canvas_rect.left;
    let ch = canvas_rect.bottom - canvas_rect.top;

    fill_stroke_pill(rt, brush, canvas_rect, 10.0, pal.track_bg, pal.hairline, 1.0);
    unsafe { rt.PushAxisAlignedClip(&canvas_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };

    if !snap.raw_mode_preview {
        if let Some(bg_bmp) = custom_bg_bmp {
            unsafe {
                rt.DrawBitmap(
                    bg_bmp,
                    Some(&canvas_rect),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
        } else {
            let preset = backdrop_preset_by_key(&rc.background_preset_key);
            fill_pill(rt, brush, canvas_rect, 0.0, rgba_u32(preset.c0));
            let glow_r = rect_xywh(
                canvas_rect.left + cw * 0.25,
                canvas_rect.top - ch * 0.15,
                cw * 0.85,
                ch * 0.85,
            );
            let mut c1 = rgba_u32(preset.c1);
            c1.a = 0.72;
            fill_pill(rt, brush, glow_r, cw * 0.3, c1);
            let orb_r = rect_xywh(
                canvas_rect.left - cw * 0.1,
                canvas_rect.top + ch * 0.45,
                cw * 0.55,
                ch * 0.6,
            );
            let mut c2 = rgba_u32(preset.accent);
            c2.a = 0.22;
            fill_pill(rt, brush, orb_r, cw * 0.25, c2);
        }
    }

    let pad_ratio = if snap.raw_mode_preview {
        0.0
    } else {
        safe_clamp_f32(rc.padding_ratio, 0.0, 0.30)
    };
    let pad_x = cw * pad_ratio * 0.5;
    let pad_y = ch * pad_ratio * 0.5;
    let shell_rect = rect_xywh(
        canvas_rect.left + pad_x,
        canvas_rect.top + pad_y,
        (cw - pad_x * 2.0).max(24.0),
        (ch - pad_y * 2.0).max(24.0),
    );
    let corner_r = if snap.raw_mode_preview {
        0.0
    } else {
        safe_clamp_f32(rc.corner_radius * (cw / 1000.0).max(0.45), 0.0, 40.0)
    };

    if !snap.raw_mode_preview && rc.shadow_intensity > 0.02 {
        let s_alpha = safe_clamp_f32(rc.shadow_intensity * 0.42, 0.0, 0.5);
        for layer in [14.0f32, 7.0] {
            let sr = rect_xywh(
                shell_rect.left - layer * 0.35,
                shell_rect.top + layer * 0.55,
                (shell_rect.right - shell_rect.left) + layer * 0.7,
                (shell_rect.bottom - shell_rect.top) + layer * 0.7,
            );
            fill_pill(
                rt,
                brush,
                sr,
                corner_r + layer * 0.3,
                D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: s_alpha * 0.5,
                },
            );
        }
    }

    let cur_ms = (snap.playhead_sec * 1000.0).round().max(0.0) as i64;
    let sw_u = snap.source_width.max(16);
    let sh_u = snap.source_height.max(16);
    let sw = sw_u as f32;
    let sh = sh_u as f32;
    let cam = evaluate_stage_camera_crop(snap, cur_ms, selected_zoom_idx);

    unsafe { rt.PushAxisAlignedClip(&shell_rect, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
    if let Some(bmp) = stage_bmp {
        let src_rect = if !snap.raw_mode_preview && cam.zoom > 1.01 {
            Some(D2D_RECT_F {
                left: cam.crop_x,
                top: cam.crop_y,
                right: cam.crop_x + cam.crop_w,
                bottom: cam.crop_y + cam.crop_h,
            })
        } else {
            None
        };
        unsafe {
            rt.DrawBitmap(
                bmp,
                Some(&shell_rect),
                1.0,
                D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                src_rect.as_ref().map(|r| r as *const D2D_RECT_F),
            );
        }
    } else {
        fill_pill(rt, brush, shell_rect, corner_r, pal.card_bg);
    }

    let sh_w = shell_rect.right - shell_rect.left;
    let sh_h = shell_rect.bottom - shell_rect.top;
    for (idx, ann) in snap.timeline.annotations.iter().enumerate() {
        if !ann.enabled || cur_ms < ann.start_ms || cur_ms > ann.end_ms {
            continue;
        }
        let is_sel = selected_annot_idx == Some(idx);
        let ax0 = shell_rect.left + ann.x0.min(ann.x1) * sh_w;
        let ay0 = shell_rect.top + ann.y0.min(ann.y1) * sh_h;
        let aw = ((ann.x1 - ann.x0).abs() * sh_w).max(20.0);
        let ah = ((ann.y1 - ann.y0).abs() * sh_h).max(20.0);
        let ar = rect_xywh(ax0, ay0, aw, ah);
        let col = color_from_hex(&ann.color_hex, 0xFFEF4444);
        match ann.kind {
            StudioAnnotationKind::Rectangle | StudioAnnotationKind::RoundedBox => unsafe {
                brush.SetColor(&col);
                rt.DrawRoundedRectangle(&rounded_rect(ar, 5.0), brush, ann.stroke_width.max(2.0), None);
            },
            StudioAnnotationKind::CircleRing | StudioAnnotationKind::SketchCircle => {
                let ell = D2D1_ELLIPSE {
                    point: pt(ax0 + aw * 0.5, ay0 + ah * 0.5),
                    radiusX: aw * 0.5,
                    radiusY: ah * 0.5,
                };
                unsafe {
                    brush.SetColor(&col);
                    rt.DrawEllipse(&ell, brush, ann.stroke_width.max(2.0), None);
                }
            }
            StudioAnnotationKind::Arrow
            | StudioAnnotationKind::BoldArrow
            | StudioAnnotationKind::GlowLine
            | StudioAnnotationKind::DashedLine => unsafe {
                brush.SetColor(&col);
                rt.DrawLine(
                    pt(shell_rect.left + ann.x0 * sh_w, shell_rect.top + ann.y0 * sh_h),
                    pt(shell_rect.left + ann.x1 * sh_w, shell_rect.top + ann.y1 * sh_h),
                    brush,
                    ann.stroke_width.max(2.5),
                    None,
                );
            },
            StudioAnnotationKind::Text
            | StudioAnnotationKind::TextPlain
            | StudioAnnotationKind::TextBubble
            | StudioAnnotationKind::TextDashed
            | StudioAnnotationKind::TextNeon => {
                fill_stroke_pill(rt, brush, ar, 6.0, pal.badge_bg, col, 1.5);
                draw_studio_text(
                    gfx,
                    rt,
                    &ann.text,
                    ar,
                    14.0,
                    col,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    TextWeight::Bold,
                    false,
                );
            }
            StudioAnnotationKind::StepBadge => {
                let side = safe_clamp_f32(aw.min(ah), 24.0, 40.0);
                let sr = rect_xywh(ax0, ay0, side, side);
                fill_pill(rt, brush, sr, side * 0.5, col);
                draw_studio_text(
                    gfx,
                    rt,
                    &ann.text,
                    sr,
                    13.0,
                    rgba_u32(0xFFFFFFFF),
                    TextAlign::Center,
                    TextParaAlign::Center,
                    TextWeight::Bold,
                    true,
                );
            }
            StudioAnnotationKind::BlurMask => {
                let mut blur_fill = pal.hover_bg;
                blur_fill.a = 0.85;
                fill_stroke_pill(rt, brush, ar, 4.0, blur_fill, pal.border, 1.0);
            }
            StudioAnnotationKind::Spotlight => {
                fill_stroke_pill(
                    rt,
                    brush,
                    ar,
                    8.0,
                    D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 0.08 },
                    col,
                    2.0,
                );
            }
            StudioAnnotationKind::HandPointer | StudioAnnotationKind::Magnifier => {
                let mut hc = col;
                hc.a = 0.36;
                fill_stroke_pill(rt, brush, ar, 6.0, hc, col, 1.5);
            }
        }
        if is_sel {
            unsafe {
                brush.SetColor(&pal.accent);
                rt.DrawRectangle(&rect_xywh(ax0 - 3.0, ay0 - 3.0, aw + 6.0, ah + 6.0), brush, 1.5, None);
            }
            // 1:1 复刻 main 起止/角点拖拽调节手柄
            let is_dir = matches!(
                ann.kind,
                StudioAnnotationKind::Arrow
                    | StudioAnnotationKind::BoldArrow
                    | StudioAnnotationKind::GlowLine
                    | StudioAnnotationKind::DashedLine
            );
            let (hx0, hy0, hx1, hy1) = if is_dir {
                (
                    shell_rect.left + ann.x0 * sh_w,
                    shell_rect.top + ann.y0 * sh_h,
                    shell_rect.left + ann.x1 * sh_w,
                    shell_rect.top + ann.y1 * sh_h,
                )
            } else {
                (ax0 - 3.0, ay0 - 3.0, ax0 + aw + 3.0, ay0 + ah + 3.0)
            };
            for (hx, hy) in [(hx0, hy0), (hx1, hy1)] {
                fill_stroke_pill(
                    rt,
                    brush,
                    rect_xywh(hx - 4.5, hy - 4.5, 9.0, 9.0),
                    4.5,
                    rgba_u32(0xFFFFFFFF),
                    pal.accent,
                    1.6,
                );
            }
        }
    }

    // 3.5 光标轨迹、光环与点击波纹叠加预览
    if !snap.raw_mode_preview {
        draw_stage_cursor_and_ripples(
            gfx,
            rt,
            brush,
            rc,
            &snap.timeline,
            shell_rect,
            &cam,
            sw,
            sh,
            cur_ms,
        );
    }

    if let Some(zi) = selected_zoom_idx
        && let Some(z) = snap.timeline.zoom_segments.get(zi)
    {
        let fx_src = safe_clamp_f32(z.focus_x, 0.0, sw);
        let fy_src = safe_clamp_f32(z.focus_y, 0.0, sh);
        let u = (fx_src - cam.crop_x) / cam.crop_w.max(1.0);
        let v = (fy_src - cam.crop_y) / cam.crop_h.max(1.0);
        let fx = shell_rect.left + safe_clamp_f32(u, 0.0, 1.0) * sh_w;
        let fy = shell_rect.top + safe_clamp_f32(v, 0.0, 1.0) * sh_h;
        let ret = rect_xywh(fx - 14.0, fy - 14.0, 28.0, 28.0);
        fill_stroke_pill(
            rt,
            brush,
            ret,
            14.0,
            D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.18 },
            pal.accent,
            2.0,
        );
        fill_pill(rt, brush, rect_xywh(fx - 3.0, fy - 3.0, 6.0, 6.0), 3.0, pal.accent);
    }

    if rc.watermark.enabled && !snap.raw_mode_preview {
        draw_watermark_overlay(gfx, rt, brush, shell_rect, watermark_bmp, &rc.watermark);
    }

    unsafe { rt.PopAxisAlignedClip() };

    if !snap.raw_mode_preview && rc.inset_border_width > 0.2 {
        let mut bd_c = color_from_hex(&rc.inset_border_color_hex, 0x66FFFFFF);
        if bd_c.a > 0.99 {
            bd_c.a = 0.45;
        }
        unsafe {
            brush.SetColor(&bd_c);
            rt.DrawRoundedRectangle(&rounded_rect(shell_rect, corner_r), brush, rc.inset_border_width, None);
        }
    }

    unsafe { rt.PopAxisAlignedClip() };
}

fn draw_watermark_overlay(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    shell_rect: D2D_RECT_F,
    watermark_bmp: Option<&ID2D1Bitmap>,
    wm: &t3k_capture_record::StudioWatermarkConfig,
) {
    let sh_w = shell_rect.right - shell_rect.left;
    let sh_h = shell_rect.bottom - shell_rect.top;
    let op = safe_clamp_f32(wm.opacity, 0.05, 1.0);
    let txt = if wm.text_template.trim().is_empty() {
        "Tools3000 Studio"
    } else {
        wm.text_template.as_str()
    };

    if wm.mode == 2 {
        let cols = 3usize;
        let rows = 3usize;
        for r in 0..rows {
            for c in 0..cols {
                let wx = shell_rect.left + ((c as f32 + 0.5) / cols as f32) * sh_w - 75.0;
                let wy = shell_rect.top + ((r as f32 + 0.5) / rows as f32) * sh_h - 14.0;
                draw_studio_text(
                    gfx,
                    rt,
                    txt,
                    rect_xywh(wx, wy, 150.0, 28.0),
                    13.0,
                    D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: op * 0.65 },
                    TextAlign::Center,
                    TextParaAlign::Center,
                    TextWeight::SemiBold,
                    false,
                );
            }
        }
        return;
    }

    let box_w = (sh_w * safe_clamp_f32(wm.scale * 0.2, 0.08, 0.45)).max(84.0);
    let box_h = 34.0;
    let (xr, yr) = match wm.anchor {
        0 => (0.06, 0.06),
        1 => (0.94, 0.06),
        2 => (0.06, 0.94),
        3 => (0.94, 0.94),
        _ => (
            safe_clamp_f32(wm.custom_norm_x, 0.04, 0.96),
            safe_clamp_f32(wm.custom_norm_y, 0.04, 0.96),
        ),
    };
    let wx = shell_rect.left + xr * (sh_w - box_w);
    let wy = shell_rect.top + yr * (sh_h - box_h);
    let r = rect_xywh(wx, wy, box_w, box_h);
    if let Some(bmp) = watermark_bmp
        && wm.mode == 0
    {
        unsafe {
            rt.DrawBitmap(bmp, Some(&r), op, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
        }
    } else {
        fill_pill(
            rt,
            brush,
            r,
            6.0,
            D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: op * 0.45 },
        );
        draw_studio_text(
            gfx,
            rt,
            txt,
            r,
            13.0,
            D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: op },
            TextAlign::Center,
            TextParaAlign::Center,
            TextWeight::SemiBold,
            false,
        );
    }
}

fn draw_preparing_overlay(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    pal: &StudioUiPalette,
    stage_rect: D2D_RECT_F) {
    let i18n = OverlayI18n::global();
    let card_w = 290.0f32.min(stage_rect.right - stage_rect.left - 32.0);
    let card_h = 74.0;
    let cx = stage_rect.left + (stage_rect.right - stage_rect.left - card_w) * 0.5;
    let cy = stage_rect.top + (stage_rect.bottom - stage_rect.top - card_h) * 0.5;
    let card = rect_xywh(cx, cy, card_w, card_h);
    fill_stroke_pill(rt, brush, card, 12.0, pal.badge_bg, pal.border, 1.0);
    draw_studio_text(
        gfx,
        rt,
        &i18n.tr("正在准备演播室预览工作区...", "Preparing Studio Workspace..."),
        rect_xywh(cx + 14.0, cy + 12.0, card_w - 28.0, 24.0),
        13.0,
        pal.text_primary,
        TextAlign::Center,
        TextParaAlign::Center,
        TextWeight::SemiBold,
        false,
    );
    fill_pill(rt, brush, rect_xywh(cx + 28.0, cy + 48.0, card_w - 56.0, 4.0), 2.0, pal.track_bg);
    fill_pill(rt, brush, rect_xywh(cx + 28.0, cy + 48.0, (card_w - 56.0) * 0.52, 4.0), 2.0, pal.accent);
}

// ── 辅助绘图、文本封装与全矢量图标统一入口 ─────────────────────────────────────

// ── 摄像机平滑插值、光标/波纹叠加、命名壁纸查询 ─────────────────────────────────

struct StageCameraView {
    zoom: f32,
    crop_x: f32,
    crop_y: f32,
    crop_w: f32,
    crop_h: f32,
}

fn smoothstep01(t: f32) -> f32 {
    let x = safe_clamp_f32(t, 0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

fn evaluate_stage_camera_crop(
    snap: &StudioPreviewSnapshot,
    cur_ms: i64,
    selected_zoom_idx: Option<usize>,
) -> StageCameraView {
    let sw_u = snap.source_width.max(16);
    let sh_u = snap.source_height.max(16);
    let sw = sw_u as f32;
    let sh = sh_u as f32;
    let rc = &snap.render_config;

    if snap.raw_mode_preview || rc.zoom_mode == StudioZoomMode::None {
        return StageCameraView {
            zoom: 1.0,
            crop_x: 0.0,
            crop_y: 0.0,
            crop_w: sw,
            crop_h: sh,
        };
    }

    let pacing = safe_clamp_f32(rc.zoom_pacing, 0.0, 1.0);
    let ramp_ms = (320.0 - 150.0 * pacing).max(80.0);

    let mut best_weight = 0.0f32;
    let mut best_seg: Option<&StudioZoomSegment> = None;
    for seg in &snap.timeline.zoom_segments {
        if !seg.enabled {
            continue;
        }
        let s = seg.start_ms as f32;
        let e = seg.end_ms.max(seg.start_ms + 1) as f32;
        let t = cur_ms as f32;
        let w = if t >= s && t <= e {
            let in_w = smoothstep01((t - s) / ramp_ms);
            let out_w = smoothstep01((e + ramp_ms - t) / ramp_ms);
            in_w.min(out_w).max(0.25)
        } else if t >= s - ramp_ms && t < s {
            smoothstep01((t - (s - ramp_ms)) / ramp_ms)
        } else if t > e && t <= e + ramp_ms {
            smoothstep01((e + ramp_ms - t) / ramp_ms)
        } else {
            0.0
        };
        if w > best_weight {
            best_weight = w;
            best_seg = Some(seg);
        }
    }

    // 暂停并选中某个运镜段时若当前时刻未落在区间内，直接预览该运镜焦点
    if best_seg.is_none()
        && !snap.playing
        && let Some(zi) = selected_zoom_idx
        && let Some(seg) = snap.timeline.zoom_segments.get(zi)
    {
        best_seg = Some(seg);
        best_weight = 1.0;
    }

    if let Some(seg) = best_seg
        && best_weight > 0.005
    {
        let target_z = safe_clamp_f32(seg.target_zoom, 1.0, 3.0);
        let z = 1.0 + (target_z - 1.0) * best_weight;
        let target_fx = safe_clamp_f32(seg.focus_x, 0.0, sw);
        let target_fy = safe_clamp_f32(seg.focus_y, 0.0, sh);
        let cx = sw * 0.5 + (target_fx - sw * 0.5) * best_weight;
        let cy = sh * 0.5 + (target_fy - sh * 0.5) * best_weight;
        let cam = resolve_safe_studio_crop_rect(sw_u, sh_u, cx, cy, z);
        return StageCameraView {
            zoom: cam.zoom,
            crop_x: cam.crop_x,
            crop_y: cam.crop_y,
            crop_w: cam.crop_w,
            crop_h: cam.crop_h,
        };
    }

    StageCameraView {
        zoom: 1.0,
        crop_x: 0.0,
        crop_y: 0.0,
        crop_w: sw,
        crop_h: sh,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_stage_cursor_and_ripples(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    brush: &ID2D1SolidColorBrush,
    rc: &StudioRenderConfig,
    timeline: &StudioTimelineData,
    shell_rect: D2D_RECT_F,
    cam: &StageCameraView,
    sw: f32,
    sh: f32,
    cur_ms: i64,
) {
    let sh_w = (shell_rect.right - shell_rect.left).max(1.0);
    let sh_h = (shell_rect.bottom - shell_rect.top).max(1.0);
    let scale = safe_clamp_f32(rc.cursor_scale, 0.5, 3.0);

    // 1. 点击波纹预览
    if rc.show_click_ripple {
        for clk in &timeline.click_events {
            let dt = cur_ms - clk.pts_ms;
            if !(0..=450).contains(&dt) {
                continue;
            }
            let p = (dt as f32) / 450.0;
            let u = (clk.x - cam.crop_x) / cam.crop_w.max(1.0);
            let v = (clk.y - cam.crop_y) / cam.crop_h.max(1.0);
            if !(-0.1..=1.1).contains(&u) || !(-0.1..=1.1).contains(&v) {
                continue;
            }
            let rx = shell_rect.left + u * sh_w;
            let ry = shell_rect.top + v * sh_h;
            let ring_r = (7.0 + 24.0 * (1.0 - (1.0 - p).powi(2))) * scale.sqrt();
            let mut col = if clk.is_right {
                rgba_u32(0xFFF59E0B)
            } else {
                rgba_u32(0xFF38BDF8)
            };
            col.a = (1.0 - p) * 0.85;
            let stroke_w = match rc.click_effect_style {
                StudioClickEffectStyle::SoftTouch => 1.6,
                StudioClickEffectStyle::TactileOnly => 1.2,
                _ => 2.4,
            };
            let ell = D2D1_ELLIPSE {
                point: pt(rx, ry),
                radiusX: ring_r,
                radiusY: ring_r,
            };
            unsafe {
                brush.SetColor(&col);
                rt.DrawEllipse(&ell, brush, stroke_w, None);
            }
            if rc.click_effect_style == StudioClickEffectStyle::DualRipple && p > 0.12 {
                let inner_r = ring_r * 0.58;
                let ell2 = D2D1_ELLIPSE {
                    point: pt(rx, ry),
                    radiusX: inner_r,
                    radiusY: inner_r,
                };
                col.a *= 0.65;
                unsafe {
                    brush.SetColor(&col);
                    rt.DrawEllipse(&ell2, brush, 1.5, None);
                }
            }
        }
    }

    // 2. 光标位置插值与矢量指针渲染
    if let Some((cx_src, cy_src, kind)) = sample_cursor_position(&timeline.cursor_samples, cur_ms, sw, sh)
        && kind != StudioCursorKind::Hidden
    {
        let u = (cx_src - cam.crop_x) / cam.crop_w.max(1.0);
        let v = (cy_src - cam.crop_y) / cam.crop_h.max(1.0);
        if (-0.05..=1.05).contains(&u) && (-0.05..=1.05).contains(&v) {
            let px = shell_rect.left + u * sh_w;
            let py = shell_rect.top + v * sh_h;
            if rc.cursor_highlight_halo {
                let halo_r = 16.0 * scale;
                let ell = D2D1_ELLIPSE {
                    point: pt(px, py),
                    radiusX: halo_r,
                    radiusY: halo_r,
                };
                unsafe {
                    brush.SetColor(&D2D1_COLOR_F { r: 0.25, g: 0.86, b: 1.0, a: 0.26 });
                    rt.FillEllipse(&ell, brush);
                }
            }
            let sz = 13.5 * scale;
            let p0 = pt(px, py);
            let p1 = pt(px, py + sz * 1.15);
            let p2 = pt(px + sz * 0.34, py + sz * 0.84);
            let p3 = pt(px + sz * 0.82, py + sz * 0.82);
            if let Ok(pg) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
                && let Ok(sink) = unsafe { pg.Open() }
            {
                unsafe {
                    sink.BeginFigure(p0, D2D1_FIGURE_BEGIN_FILLED);
                    sink.AddLines(&[p1, p2, p3]);
                    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                    if sink.Close().is_ok() {
                        brush.SetColor(&rgba_u32(0xFFFFFFFF));
                        rt.FillGeometry(&pg, brush, None);
                        brush.SetColor(&rgba_u32(0xFF0F172A));
                        rt.DrawGeometry(&pg, brush, 1.4, None);
                    }
                }
            }
        }
    }
}

fn sample_cursor_position(
    samples: &[StudioCursorSample],
    pts_ms: i64,
    sw: f32,
    sh: f32,
) -> Option<(f32, f32, StudioCursorKind)> {
    if samples.is_empty() {
        return None;
    }
    if pts_ms <= samples[0].pts_ms {
        let s = samples[0];
        return Some((safe_clamp_f32(s.x, 0.0, sw), safe_clamp_f32(s.y, 0.0, sh), s.kind));
    }
    for pair in samples.windows(2) {
        let a = pair[0];
        let b = pair[1];
        if pts_ms >= a.pts_ms && pts_ms <= b.pts_ms {
            let span = (b.pts_ms - a.pts_ms).max(1) as f32;
            let t = safe_clamp_f32((pts_ms - a.pts_ms) as f32 / span, 0.0, 1.0);
            let x = a.x + (b.x - a.x) * t;
            let y = a.y + (b.y - a.y) * t;
            return Some((safe_clamp_f32(x, 0.0, sw), safe_clamp_f32(y, 0.0, sh), a.kind));
        }
    }
    let last = *samples.last()?;
    Some((
        safe_clamp_f32(last.x, 0.0, sw),
        safe_clamp_f32(last.y, 0.0, sh),
        last.kind,
    ))
}

pub(crate) fn backdrop_preset_by_key(key: &str) -> &'static BackdropPreset {
    let low = key.trim().to_ascii_lowercase();
    if let Some(found) = BACKDROP_CATALOG.iter().find(|p| p.key == low) {
        return found;
    }
    if let Some(rest) = low.strip_prefix("preset_")
        && let Ok(idx) = rest.parse::<usize>()
        && let Some(p) = BACKDROP_CATALOG.get(idx)
    {
        return p;
    }
    &BACKDROP_CATALOG[12]
}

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
