//! 手势轨迹与动作卡片纯 Direct2D 渲染核心 (`overlays/gesture_hotzone/trail_render.rs`)。
//!
//! 1:1 像素级复刻原正式版 `v1.7.25` (`src/gesture/GestureTrailOverlay.cpp`):
//! - **流畅饱满恒定细线**（默认线宽 `2.5` DIP、`coreW = max(lineWidth * dpi, 4.0)`，默认白护边 `1.5` DIP）：
//!   C1 连续二次 Bézier 中点平滑曲线 (`ID2D1PathGeometry`) + 圆头圆拐角 `ID2D1StrokeStyle` +
//!   柔和霓虹光晕 + 白色最外护边 + 起点圆润光晕核心 + 终点高亮能量晶体（无渐细发虚拖尾）；
//! - **大号清晰圆角动作提示卡片**：`24.0 * ui_scale` SemiBold 居中大字、`16dp` 圆角、最小 `136×58dp`、
//!   水平 `36dp` / 垂直 `16dp` 留白；划动期透亮奶白/高级炭黑配主题色细边；
//!   松手命中瞬间播放 **110ms 满额高光 + 80ms 二次衰减高光成功脉冲 (Success Flash Pulse)**
//!   （卡片背景向白提亮 25% + 38% 纯白微晶呼吸冲刷 + 白色微晶边框微胀 + 纯白大字）；
//! - **未识别不乱弹占位框**：严格执行 `should_show_gesture_result_toast` 门控；
//! - **8 秒连续乱画无语彩蛋**：红底白边 `128×58dp` (`18dp` 圆角) + 3 个水平居中纯白圆点；
//! - 供 DirectComposition 硬件合成管线、GDI 兼容降级管线与 `--snapshot-phase4` 离屏自检共用。

use std::cell::RefCell;

use t3k_gesture::{
    DEFAULT_TRAIL_OUTLINE_WIDTH_DIP, DEFAULT_TRAIL_WIDTH_DIP, GestureHudPosition, ScreenRect,
    TrackPoint, clamp_trail_outline_width, clamp_trail_width, compute_gesture_hud_center,
    compute_success_pulse_bg_rgb, compute_success_pulse_border_width,
    compute_success_pulse_flash_alpha, is_gesture_speechless_marker, parse_hex_rgb_f32,
    should_show_gesture_result_toast, trail_outline_widen_width,
};
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, PointF, RectF, ThemePalette, Vector2Ext,
    VectorIconId,
};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_OPEN, D2D_RECT_F,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_QUADRATIC_BEZIER_SEGMENT, D2D1_ROUNDED_RECT,
    ID2D1Brush, ID2D1PathGeometry, ID2D1RenderTarget, ID2D1StrokeStyle,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP, IDWriteFactory, IDWriteTextFormat,
};
use windows_numerics::Vector2;

use crate::native_win::render_vector_icon_d2d;
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{create_solid_brush, fill_ellipse, overlay_text_format};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

/// 默认手势轨迹核心线宽 (DIP) 与外轮廓白边宽度 (DIP) — 1:1 对齐 `v1.7.25`。
pub const DEFAULT_TRAIL_LINE_WIDTH_DIP: f32 = DEFAULT_TRAIL_WIDTH_DIP;
pub const DEFAULT_TRAIL_OUTLINE_DIP: f32 = DEFAULT_TRAIL_OUTLINE_WIDTH_DIP;
/// 兼容保留常量（供旧局部包围盒单测使用）。
pub const HUD_BOTTOM_RESERVE_DIP: f32 = 76.0;
/// 原版 `v1.7.25` 动作卡片基线字号 (DIP)。
pub const RESULT_CARD_FONT_SIZE_DIP: f32 = 24.0;
/// 原版 `v1.7.25` 全屏手势录制顶部引导横幅字号 (DIP)（`GestureTrailOverlay.cpp:2347`）。
pub const SCREEN_RECORD_BANNER_FONT_SIZE_DIP: f32 = 15.5;
/// 独立实时 OSD 停留时长默认/最小/最大毫秒数与淡出时长（`GestureTrailOverlay.cpp:691-692,1058,1132`）。
pub const DEFAULT_STANDALONE_TOAST_HOLD_MS: u32 = 750;
pub const MIN_STANDALONE_TOAST_HOLD_MS: u32 = 150;
pub const MAX_STANDALONE_TOAST_HOLD_MS: u32 = 3_000;
pub const STANDALONE_TOAST_FADE_OUT_MS: u32 = 160;
pub const RECORD_CAPTURED_TOAST_HOLD_MS: u32 = 480;

/// 独立实时 OSD 可选纯矢量图标（100% 矢量 Lucide 图标，0 原生 Emoji）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum StandaloneToastIcon {
    #[default]
    None,
    #[allow(dead_code)]
    Brightness,
    #[allow(dead_code)]
    Volume,
    #[allow(dead_code)]
    VolumeMuted,
    #[allow(dead_code)]
    RecordCaptured,
    #[allow(dead_code)]
    GestureBlocked,
    #[allow(dead_code)]
    Info,
}

impl StandaloneToastIcon {
    #[allow(dead_code)]
    pub fn from_key(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "brightness" | "sun" | "display" => Self::Brightness,
            "volume" | "speaker" | "audio" => Self::Volume,
            "muted" | "volume_muted" | "volumemuted" | "mute" => Self::VolumeMuted,
            "check" | "record_captured" | "captured" | "success" => Self::RecordCaptured,
            "blocked" | "disabled" | "ban" | "close" => Self::GestureBlocked,
            "info" | "note" => Self::Info,
            _ => Self::None,
        }
    }

    pub const fn to_vector_icon(self) -> Option<VectorIconId> {
        match self {
            Self::None => None,
            Self::Brightness => Some(VectorIconId::ToolSpotlight),
            Self::Volume => Some(VectorIconId::ActionSpeaker),
            Self::VolumeMuted => Some(VectorIconId::ActionSpeakerMuted),
            Self::RecordCaptured => Some(VectorIconId::ActionCheck),
            Self::GestureBlocked => Some(VectorIconId::ActionClose),
            Self::Info => Some(VectorIconId::ActionNote),
        }
    }
}

/// 钳制独立 OSD 停留时长至原版 `[150, 3000]` 毫秒区间。
#[inline]
pub fn clamp_standalone_toast_hold_ms(hold_ms: u32) -> u32 {
    if hold_ms == 0 {
        DEFAULT_STANDALONE_TOAST_HOLD_MS
    } else {
        hold_ms.clamp(MIN_STANDALONE_TOAST_HOLD_MS, MAX_STANDALONE_TOAST_HOLD_MS)
    }
}

/// 钳制独立 OSD 淡出时长（`0` 时采用原版 `160ms`）。
#[inline]
pub fn clamp_standalone_toast_fade_ms(fade_out_ms: u32) -> u32 {
    if fade_out_ms == 0 {
        STANDALONE_TOAST_FADE_OUT_MS
    } else {
        fade_out_ms.clamp(16, 5_000)
    }
}

/// 独立实时 OSD（调亮度、调音量、静音、窗口置顶、暂停手势等）锚定位置单一事实源：
/// 1:1 对齐 `v1.7.25` 屏幕正下方工作区 82% 黄金位，水平居中且永不遮挡屏幕中央视线焦点。
#[inline]
pub const fn resolve_standalone_toast_hud_position(
    _user_hud_pos: GestureHudPosition,
) -> GestureHudPosition {
    GestureHudPosition::Bottom
}

/// 计算全屏手势录制顶部引导横幅中心坐标（1:1 对齐 `GestureTrailOverlay.cpp:3162-3165`）。
#[inline]
pub fn compute_screen_record_banner_center(work_rect: ScreenRect, ui_scale: f32) -> TrackPoint {
    let scale = ui_scale.clamp(0.5, 4.0);
    let cx = work_rect.left + work_rect.width() / 2;
    let cy = work_rect.top + (44.0 * scale).round() as i32;
    TrackPoint::new(cx, cy)
}

/// 纯几何计算全屏录制顶部胶囊横幅尺寸与圆角 `(box_w, box_h, corner_radius)`。
#[inline]
pub fn compute_banner_card_metrics(
    text_w: f32,
    text_h: f32,
    ui_scale: f32,
    max_box_w: f32,
) -> (f32, f32, f32) {
    let scale = ui_scale.clamp(0.5, 4.0);
    let dot_area_w = 22.0 * scale;
    let pad_x = 24.0 * scale;
    let pad_y = 11.0 * scale;
    let box_w = (text_w.ceil() + pad_x * 2.0 + dot_area_w)
        .max(220.0 * scale)
        .min(max_box_w.max(220.0 * scale));
    let box_h = (text_h.ceil() + pad_y * 2.0).max(44.0 * scale);
    (box_w, box_h, box_h * 0.5)
}

/// 纯几何计算独立实时 OSD 卡片尺寸与圆角 `(box_w, box_h, corner_radius)`。
#[inline]
pub fn compute_standalone_toast_box_metrics(
    text_w: f32,
    text_h: f32,
    has_icon: bool,
    ui_scale: f32,
    max_box_w: f32,
) -> (f32, f32, f32) {
    let scale = ui_scale.clamp(0.5, 4.0);
    let icon_area_w = if has_icon { 32.0 * scale } else { 0.0 };
    let pad_x = 36.0 * scale;
    let pad_y = 16.0 * scale;
    let min_w = if has_icon { 164.0 * scale } else { 136.0 * scale };
    let box_w = (text_w.ceil() + pad_x * 2.0 + icon_area_w)
        .max(min_w)
        .min(max_box_w.max(min_w));
    let box_h = (text_h.ceil() + pad_y * 2.0).max(58.0 * scale);
    (box_w, box_h, 16.0 * scale)
}

/// 手势轨迹与提示卡片用户样式配置（实时与 P1 `/gesture` 配置保持 1:1 同步）。
#[derive(Debug, Clone, PartialEq)]
pub struct GestureTrailVisualStyle {
    pub show_trail: bool,
    pub show_action_hint: bool,
    pub fade_enabled: bool,
    pub hud_position: GestureHudPosition,
    pub trail_color_mode: String,
    pub trail_color_hex: String,
    pub line_width_dip: f32,
    pub outline_width_dip: f32,
}

impl Default for GestureTrailVisualStyle {
    fn default() -> Self {
        Self {
            show_trail: true,
            show_action_hint: true,
            fade_enabled: true,
            hud_position: GestureHudPosition::Bottom,
            trail_color_mode: "auto".to_string(),
            trail_color_hex: "#3B82F6".to_string(),
            line_width_dip: DEFAULT_TRAIL_WIDTH_DIP,
            outline_width_dip: DEFAULT_TRAIL_OUTLINE_WIDTH_DIP,
        }
    }
}

/// 根据 `trailColorMode` (`"auto"` / `"custom"`) 与当前全局强调色解析轨迹 RGB (`0.0..=1.0`)。
pub fn resolve_trail_rgb(style: &GestureTrailVisualStyle, palette: &ThemePalette) -> (f32, f32, f32) {
    if style.trail_color_mode.eq_ignore_ascii_case("custom")
        && let Some(rgb) = parse_hex_rgb_f32(&style.trail_color_hex)
    {
        return rgb;
    }
    (palette.accent.r, palette.accent.g, palette.accent.b)
}

/// 手势轨迹场景渲染参数（供 `--snapshot-phase4` 与统一离屏/分层兼容场景复用）。
#[derive(Debug, Clone, Copy)]
pub struct GestureTrailRenderParams<'a> {
    pub points: &'a [TrackPoint],
    pub origin: (i32, i32),
    pub viewport_size: (f32, f32),
    pub dpi_scale: f32,
    pub hud_label: &'a str,
    pub gesture_code: &'a str,
    pub is_recognized: bool,
    pub is_fading: bool,
    pub cancelled: bool,
    pub fade_alpha: f32,
    pub pulse_intensity: f32,
    pub line_width_dip: f32,
    pub outline_width_dip: f32,
    pub hud_position: GestureHudPosition,
    pub custom_rgb: Option<(f32, f32, f32)>,
    pub show_trail: bool,
    pub show_action_hint: bool,
}

impl<'a> GestureTrailRenderParams<'a> {
    pub fn new(points: &'a [TrackPoint], origin: (i32, i32), viewport_size: (f32, f32)) -> Self {
        Self {
            points,
            origin,
            viewport_size,
            dpi_scale: 1.0,
            hud_label: "",
            gesture_code: "",
            is_recognized: true,
            is_fading: false,
            cancelled: false,
            fade_alpha: 1.0,
            pulse_intensity: 0.0,
            line_width_dip: DEFAULT_TRAIL_LINE_WIDTH_DIP,
            outline_width_dip: DEFAULT_TRAIL_OUTLINE_DIP,
            hud_position: GestureHudPosition::Bottom,
            custom_rgb: None,
            show_trail: true,
            show_action_hint: true,
        }
    }
}

/// 兼容工具函数：从手势码或 HUD 文本中解析方向矢量图标序列（供外部单测/预览复用）。
#[allow(dead_code)]
pub fn parse_gesture_direction_icons(gesture_code: &str, hud_label: &str) -> Vec<VectorIconId> {
    let mut icons = Vec::with_capacity(6);
    let source = if !gesture_code.trim().is_empty() {
        gesture_code.trim()
    } else {
        hud_label.trim()
    };
    if source.is_empty() {
        return icons;
    }
    for part in source.split(['-', '>', ' ', '/']) {
        let token = part.trim().to_ascii_uppercase();
        if token.is_empty() {
            continue;
        }
        let icon = match token.as_str() {
            "U" | "UP" => Some(VectorIconId::ActionArrowUp),
            "D" | "DOWN" => Some(VectorIconId::ActionArrowDown),
            "L" | "LEFT" => Some(VectorIconId::ActionArrowLeft),
            "R" | "RIGHT" => Some(VectorIconId::ActionArrowRight),
            _ => None,
        };
        if let Some(id) = icon {
            icons.push(id);
            if icons.len() >= 6 {
                break;
            }
        }
    }
    icons
}

/// 构建平滑 C1 连续二次 Bézier 中点样条几何 (`ID2D1PathGeometry`)。
pub fn build_smooth_quadratic_path(
    gfx: &SharedGraphics,
    local_pts: &[PointF],
) -> Option<ID2D1PathGeometry> {
    if local_pts.len() < 2 {
        return None;
    }
    unsafe {
        let path = gfx.d2d_factory.CreatePathGeometry().ok()?;
        let sink = path.Open().ok()?;
        sink.BeginFigure(local_pts[0].to_vector2(), D2D1_FIGURE_BEGIN_HOLLOW);
        if local_pts.len() == 2 {
            sink.AddLine(local_pts[1].to_vector2());
        } else {
            let mid0 = PointF::new(
                (local_pts[0].x + local_pts[1].x) * 0.5,
                (local_pts[0].y + local_pts[1].y) * 0.5,
            );
            sink.AddLine(mid0.to_vector2());
            for i in 1..(local_pts.len() - 1) {
                let pi = local_pts[i];
                let pi1 = local_pts[i + 1];
                let mid = PointF::new((pi.x + pi1.x) * 0.5, (pi.y + pi1.y) * 0.5);
                sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                    point1: pi.to_vector2(),
                    point2: mid.to_vector2(),
                });
            }
            sink.AddLine(local_pts[local_pts.len() - 1].to_vector2());
        }
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close().ok()?;
        Some(path)
    }
}

/// 精确测量原版 `v1.7.25` 动作卡片尺寸 `(box_w, box_h)`（含水平 `36dp`、垂直 `16dp` 留白与最小 `136×58dp` 下限）。
pub fn measure_result_card_box_size(
    dwrite_factory: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    text: &str,
    ui_scale: f32,
    max_box_w: f32,
) -> (f32, f32) {
    let scale = ui_scale.clamp(0.5, 4.0);
    let mut box_w = 140.0 * scale;
    let mut box_h = 58.0 * scale;
    let wide: Vec<u16> = text.encode_utf16().collect();
    if !wide.is_empty()
        && let Ok(layout) =
            unsafe { dwrite_factory.CreateTextLayout(&wide, fmt, 10_000.0, 1_000.0) }
    {
        unsafe {
            let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                let pad_x = 36.0 * scale;
                let pad_y = 16.0 * scale;
                box_w = (metrics.width.ceil() + pad_x * 2.0).max(136.0 * scale);
                box_h = (metrics.height.ceil() + pad_y * 2.0).max(58.0 * scale);
            }
        }
    }
    let safe_max_w = max_box_w.max(136.0 * scale);
    (box_w.min(safe_max_w), box_h)
}

/// 精确测量全屏录制顶部引导横幅尺寸 `(box_w, box_h)`（`15.5 * scale` SemiBold + 左侧纯矢量红点位）。
pub fn measure_banner_card_box_size(
    dwrite_factory: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    text: &str,
    ui_scale: f32,
    max_box_w: f32,
) -> (f32, f32) {
    let scale = ui_scale.clamp(0.5, 4.0);
    let mut text_w = 170.0 * scale;
    let mut text_h = 22.0 * scale;
    let wide: Vec<u16> = text.encode_utf16().collect();
    if !wide.is_empty()
        && let Ok(layout) =
            unsafe { dwrite_factory.CreateTextLayout(&wide, fmt, 10_000.0, 1_000.0) }
    {
        unsafe {
            let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                text_w = metrics.width;
                text_h = metrics.height;
            }
        }
    }
    let (bw, bh, _) = compute_banner_card_metrics(text_w, text_h, scale, max_box_w);
    (bw, bh)
}

/// 精确测量独立实时 OSD 卡片尺寸 `(box_w, box_h)`（支持可选纯矢量图标）。
pub fn measure_standalone_toast_box_size(
    dwrite_factory: &IDWriteFactory,
    fmt: &IDWriteTextFormat,
    text: &str,
    icon: StandaloneToastIcon,
    ui_scale: f32,
    max_box_w: f32,
) -> (f32, f32) {
    let scale = ui_scale.clamp(0.5, 4.0);
    let mut text_w = 68.0 * scale;
    let mut text_h = 26.0 * scale;
    let wide: Vec<u16> = text.encode_utf16().collect();
    if !wide.is_empty()
        && let Ok(layout) =
            unsafe { dwrite_factory.CreateTextLayout(&wide, fmt, 10_000.0, 1_000.0) }
    {
        unsafe {
            let _ = layout.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP);
            let mut metrics = DWRITE_TEXT_METRICS::default();
            if layout.GetMetrics(&mut metrics).is_ok() {
                text_w = metrics.width;
                text_h = metrics.height;
            }
        }
    }
    let (bw, bh, _) = compute_standalone_toast_box_metrics(
        text_w,
        text_h,
        icon.to_vector_icon().is_some(),
        scale,
        max_box_w,
    );
    (bw, bh)
}

/// 兼容外部旧单测的 HUD 胶囊局部视口矩形计算（按原版 82% 底部水平居中定位）。
#[allow(dead_code)]
pub fn compute_hud_capsule_rect(
    viewport_size: (f32, f32),
    dpi_scale: f32,
    text_w: f32,
    _icon_count: usize,
    has_trail_points: bool,
) -> RectF {
    let scale = dpi_scale.clamp(1.0, 4.0);
    let vw = viewport_size.0.max(48.0);
    let vh = viewport_size.1.max(36.0);
    let pad_x = 36.0 * scale;
    let cap_h = (58.0 * scale).min((vh - 12.0).max(36.0));
    let cap_w = (text_w + pad_x * 2.0)
        .max(136.0 * scale)
        .min((vw - 16.0 * scale).max(64.0));
    let left = ((vw - cap_w) * 0.5).max(4.0);
    let top = if has_trail_points {
        (vh * 0.82 - cap_h * 0.5).clamp(4.0, (vh - cap_h - 8.0 * scale).max(4.0))
    } else {
        ((vh - cap_h) * 0.5).max(4.0)
    };
    RectF::from_xywh(left, top, cap_w, cap_h)
}

/// 1:1 复刻原正式版 `GestureTrailOverlay::drawTrailGeometryDirect`。
///
/// 彻底摒弃渐细发虚拖尾，还原原版通体饱满锐利、白边包络、柔光微晕与起终点能量核的经典手感！
#[allow(clippy::too_many_arguments)]
pub fn draw_trail_geometry_v1725(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    points: &[TrackPoint],
    origin: (i32, i32),
    dpi_scale: f32,
    trail_rgb: (f32, f32, f32),
    is_light_theme: bool,
    is_high_contrast: bool,
    line_width_dip: f32,
    outline_width_dip: f32,
    is_recognized: bool,
    fade_alpha: f32,
) {
    let fade = fade_alpha.clamp(0.0, 1.0);
    if points.is_empty() || fade <= 0.005 {
        return;
    }
    let scale = dpi_scale.clamp(0.5, 4.0);
    let line_w_cfg = clamp_trail_width(line_width_dip);
    let outline_w_cfg = clamp_trail_outline_width(outline_width_dip);

    let (line_color, glow_color) = if !is_recognized && points.len() >= 4 {
        if is_light_theme {
            (
                ColorF::rgba(0.28, 0.31, 0.38, 0.96 * fade),
                ColorF::rgba(0.40, 0.44, 0.52, 0.28 * fade),
            )
        } else {
            (
                ColorF::rgba(0.60, 0.65, 0.75, 0.85 * fade),
                ColorF::rgba(0.40, 0.45, 0.55, 0.28 * fade),
            )
        }
    } else {
        (
            ColorF::rgba(trail_rgb.0, trail_rgb.1, trail_rgb.2, 0.96 * fade),
            ColorF::rgba(trail_rgb.0, trail_rgb.1, trail_rgb.2, 0.28 * fade),
        )
    };
    let outline_color = ColorF::rgba(1.0, 1.0, 1.0, 0.96 * fade);
    let head_core_color = ColorF::rgba(1.0, 1.0, 1.0, fade);

    thread_local! {
        static TRAIL_LOCAL_PTS_SCRATCH: RefCell<Vec<PointF>> =
            RefCell::new(Vec::with_capacity(128));
    }

    let core_w = (line_w_cfg * scale).max(4.0);
    let outline_w = outline_w_cfg * scale;
    let white_w = trail_outline_widen_width(core_w, outline_w);
    let cap_r = (line_w_cfg * scale * 0.55).max(3.0);

    TRAIL_LOCAL_PTS_SCRATCH.with(|cell| {
        let mut local_pts = cell.borrow_mut();
        local_pts.clear();
        local_pts.extend(
            points
                .iter()
                .map(|p| PointF::new((p.x - origin.0) as f32, (p.y - origin.1) as f32)),
        );

        if local_pts.len() >= 2 {
            let round_style: Option<ID2D1StrokeStyle> = gfx.get_or_create_round_stroke_style();
            if let Some(path) = build_smooth_quadratic_path(gfx, &local_pts) {
                unsafe {
                    if white_w > 0.0 {
                        if let Some(outline_br) = create_solid_brush(rt, outline_color) {
                            let b: ID2D1Brush = outline_br.into();
                            rt.DrawGeometry(&path, &b, white_w, round_style.as_ref());
                        }
                        if !is_high_contrast
                            && let Some(glow_br) =
                                create_solid_brush(rt, glow_color.scale_alpha(0.22 * fade))
                        {
                            let b: ID2D1Brush = glow_br.into();
                            rt.DrawGeometry(&path, &b, core_w * 1.35, round_style.as_ref());
                        }
                    } else if !is_high_contrast
                        && let Some(glow_br) =
                            create_solid_brush(rt, glow_color.scale_alpha(0.28 * fade))
                    {
                        let b: ID2D1Brush = glow_br.into();
                        rt.DrawGeometry(&path, &b, core_w * 2.4, round_style.as_ref());
                    }
                    if let Some(line_br) = create_solid_brush(rt, line_color) {
                        let b: ID2D1Brush = line_br.into();
                        rt.DrawGeometry(&path, &b, core_w, round_style.as_ref());
                    }
                }
            }

            // 起点圆头笔刷与柔光晕
            let start_pt = local_pts[0];
            if !is_high_contrast {
                fill_ellipse(
                    rt,
                    start_pt,
                    cap_r * 2.2,
                    cap_r * 2.2,
                    glow_color.scale_alpha(0.25 * fade),
                );
            }
            if outline_w > 0.0 {
                fill_ellipse(
                    rt,
                    start_pt,
                    cap_r + outline_w,
                    cap_r + outline_w,
                    outline_color,
                );
            }
            fill_ellipse(rt, start_pt, cap_r, cap_r, line_color);

            // 终点头部能量晶体
            let end_pt = local_pts[local_pts.len() - 1];
            let active_head = if is_recognized || local_pts.len() < 4 {
                head_core_color
            } else {
                line_color
            };
            if outline_w > 0.0 {
                fill_ellipse(
                    rt,
                    end_pt,
                    cap_r + outline_w,
                    cap_r + outline_w,
                    outline_color,
                );
            }
            fill_ellipse(rt, end_pt, cap_r, cap_r, active_head);
        } else {
            // 单点起始能量点
            let p0 = local_pts[0];
            if !is_high_contrast {
                fill_ellipse(
                    rt,
                    p0,
                    cap_r * 2.2,
                    cap_r * 2.2,
                    glow_color.scale_alpha(0.28 * fade),
                );
            }
            if outline_w > 0.0 {
                fill_ellipse(rt, p0, cap_r + outline_w, cap_r + outline_w, outline_color);
            }
            fill_ellipse(rt, p0, cap_r, cap_r, line_color);
        }
        if local_pts.capacity() > 4096 {
            local_pts.shrink_to(256);
        }
    });
}

/// 1:1 复刻原正式版 `GestureTrailOverlay::drawToastContentDirect`：
/// 大号圆角动作卡片 (`24px SemiBold` + `16dp` 圆角 + 松手主题色高光脉冲 + 8 秒红底三白点彩蛋)。
#[allow(clippy::too_many_arguments)]
pub fn draw_hud_card_v1725(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    center: PointF,
    max_width: f32,
    text: &str,
    ui_scale: f32,
    trail_rgb: (f32, f32, f32),
    palette: &ThemePalette,
    is_recognized: bool,
    is_fading: bool,
    excessive: bool,
    fade_alpha: f32,
    pulse_intensity: f32,
    i18n: &OverlayI18n,
) {
    let fade = fade_alpha.clamp(0.0, 1.0);
    if fade <= 0.005 {
        return;
    }
    let scale = ui_scale.clamp(0.5, 4.0);
    let is_light = !palette.is_dark;

    if excessive {
        let bg_color = if is_light {
            ColorF::rgba(0.90, 0.16, 0.24, 0.95 * fade)
        } else {
            ColorF::rgba(0.84, 0.14, 0.22, 0.94 * fade)
        };
        let border_color = if is_light {
            ColorF::rgba(0.74, 0.08, 0.15, 0.88 * fade)
        } else {
            ColorF::rgba(1.0, 0.42, 0.48, 0.86 * fade)
        };
        let dot_color = ColorF::rgba(1.0, 1.0, 1.0, fade);

        let box_w = 128.0 * scale;
        let box_h = 58.0 * scale;
        let rrect = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: center.x - box_w * 0.5,
                top: center.y - box_h * 0.5,
                right: center.x + box_w * 0.5,
                bottom: center.y + box_h * 0.5,
            },
            radiusX: 18.0 * scale,
            radiusY: 18.0 * scale,
        };
        unsafe {
            if let Some(bg_br) = create_solid_brush(rt, bg_color) {
                rt.FillRoundedRectangle(&rrect, &bg_br);
            }
            if let Some(bd_br) = create_solid_brush(rt, border_color) {
                rt.DrawRoundedRectangle(&rrect, &bd_br, 1.5 * scale, None);
            }
            if let Some(dot_br) = create_solid_brush(rt, dot_color) {
                let r = 6.5 * scale;
                let sp = 22.0 * scale;
                for dx in [-sp, 0.0, sp] {
                    rt.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 {
                                x: center.x + dx,
                                y: center.y,
                            },
                            radiusX: r,
                            radiusY: r,
                        },
                        &dot_br,
                    );
                }
            }
        }
        return;
    }

    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }

    let font_px = (RESULT_CARD_FONT_SIZE_DIP * scale).max(12.0);
    let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        font_px,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        return;
    };

    let (box_w, box_h) = measure_result_card_box_size(
        &gfx.dwrite_factory,
        &fmt,
        trimmed,
        scale,
        (max_width - 12.0 * scale).max(136.0 * scale),
    );
    let corner_r = 16.0 * scale;
    let rrect = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: center.x - box_w * 0.5,
            top: center.y - box_h * 0.5,
            right: center.x + box_w * 0.5,
            bottom: center.y + box_h * 0.5,
        },
        radiusX: corner_r,
        radiusY: corner_r,
    };

    let pulse = pulse_intensity.clamp(0.0, 1.0);
    let (bg_color, border_color, text_color) = if palette.is_high_contrast {
        (
            palette.panel_bg.with_alpha(fade),
            palette.panel_outer_border.with_alpha(fade),
            palette.primary_text.with_alpha(fade),
        )
    } else if is_fading && is_recognized {
        let p_rgb = compute_success_pulse_bg_rgb(trail_rgb, pulse);
        (
            ColorF::rgba(p_rgb.0, p_rgb.1, p_rgb.2, (0.95 + 0.03 * pulse) * fade),
            ColorF::rgba(1.0, 1.0, 1.0, (0.38 + 0.50 * pulse) * fade),
            ColorF::rgba(1.0, 1.0, 1.0, fade),
        )
    } else if is_light {
        (
            ColorF::rgba(0.97, 0.98, 0.99, 0.94 * fade),
            if is_recognized {
                ColorF::rgba(trail_rgb.0, trail_rgb.1, trail_rgb.2, 0.55 * fade)
            } else {
                ColorF::rgba(0.10, 0.12, 0.18, 0.18 * fade)
            },
            ColorF::rgba(0.09, 0.11, 0.16, 0.98 * fade),
        )
    } else {
        (
            ColorF::rgba(0.12, 0.14, 0.18, 0.88 * fade),
            if is_recognized {
                ColorF::rgba(trail_rgb.0, trail_rgb.1, trail_rgb.2, 0.62 * fade)
            } else {
                ColorF::rgba(1.0, 1.0, 1.0, 0.28 * fade)
            },
            ColorF::rgba(1.0, 1.0, 1.0, fade),
        )
    };

    let flash_alpha = if !palette.is_high_contrast && is_fading && is_recognized {
        compute_success_pulse_flash_alpha(pulse, fade)
    } else {
        0.0
    };
    let border_w = if is_fading && is_recognized {
        compute_success_pulse_border_width(1.2, pulse, scale)
    } else {
        1.2 * scale
    };

    unsafe {
        if let Some(bg_br) = create_solid_brush(rt, bg_color) {
            rt.FillRoundedRectangle(&rrect, &bg_br);
        }
        if flash_alpha > 0.005
            && let Some(fl_br) =
                create_solid_brush(rt, ColorF::rgba(1.0, 1.0, 1.0, flash_alpha))
        {
            rt.FillRoundedRectangle(&rrect, &fl_br);
        }
        if let Some(bd_br) = create_solid_brush(rt, border_color) {
            rt.DrawRoundedRectangle(&rrect, &bd_br, border_w, None);
        }
        if let Some(tx_br) = create_solid_brush(rt, text_color) {
            let pad = 14.0 * scale;
            let text_rc = D2D_RECT_F {
                left: rrect.rect.left + pad,
                top: rrect.rect.top,
                right: rrect.rect.right - pad,
                bottom: rrect.rect.bottom,
            };
            let wide: Vec<u16> = trimmed.encode_utf16().collect();
            let brush: ID2D1Brush = tx_br.into();
            rt.DrawText(
                &wide,
                &fmt,
                &text_rc,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

/// 1:1 复刻原正式版 `GestureTrailOverlay.cpp:2660-2805` 全屏手势录制顶部常驻胶囊引导横幅：
/// 胶囊全圆角 + 主题色边框 (`1.5 * scale`) + 纯矢量录制红点（光晕 `7.5dp` + 核心 `4.2dp`，RTL 自动镜像，0 Emoji）。
#[allow(clippy::too_many_arguments)]
pub fn draw_screen_record_banner_v1725(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    center: PointF,
    max_width: f32,
    text: &str,
    ui_scale: f32,
    trail_rgb: (f32, f32, f32),
    palette: &ThemePalette,
    fade_alpha: f32,
    i18n: &OverlayI18n,
) {
    let fade = fade_alpha.clamp(0.0, 1.0);
    let trimmed = text.trim();
    if trimmed.is_empty() || fade <= 0.005 {
        return;
    }
    let scale = ui_scale.clamp(0.5, 4.0);
    let is_light = !palette.is_dark;
    let font_px = (SCREEN_RECORD_BANNER_FONT_SIZE_DIP * scale).max(12.0);
    let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        font_px,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        return;
    };

    let (box_w, box_h) = measure_banner_card_box_size(
        &gfx.dwrite_factory,
        &fmt,
        trimmed,
        scale,
        (max_width - 12.0 * scale).max(220.0 * scale),
    );
    let corner_r = box_h * 0.5;
    let left = center.x - box_w * 0.5;
    let top = center.y - box_h * 0.5;
    let right = center.x + box_w * 0.5;
    let bottom = center.y + box_h * 0.5;
    let rrect = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left,
            top,
            right,
            bottom,
        },
        radiusX: corner_r,
        radiusY: corner_r,
    };

    let (bg_color, border_color, text_color) = if palette.is_high_contrast {
        (
            palette.panel_bg.with_alpha(fade),
            palette.panel_outer_border.with_alpha(fade),
            palette.primary_text.with_alpha(fade),
        )
    } else if is_light {
        (
            ColorF::rgba(0.98, 0.99, 1.0, 0.95 * fade),
            ColorF::rgba(trail_rgb.0, trail_rgb.1, trail_rgb.2, 0.72 * fade),
            ColorF::rgba(0.08, 0.10, 0.15, 0.98 * fade),
        )
    } else {
        (
            ColorF::rgba(0.09, 0.11, 0.15, 0.92 * fade),
            ColorF::rgba(trail_rgb.0, trail_rgb.1, trail_rgb.2, 0.78 * fade),
            ColorF::rgba(0.97, 0.98, 1.0, 0.98 * fade),
        )
    };

    let is_rtl = i18n.is_rtl();
    let dot_cx = if is_rtl {
        right - 22.0 * scale
    } else {
        left + 22.0 * scale
    };
    let halo_r = 7.5 * scale;
    let core_r = 4.2 * scale;

    unsafe {
        if let Some(bg_br) = create_solid_brush(rt, bg_color) {
            rt.FillRoundedRectangle(&rrect, &bg_br);
        }
        if let Some(bd_br) = create_solid_brush(rt, border_color) {
            rt.DrawRoundedRectangle(&rrect, &bd_br, 1.5 * scale, None);
        }
        if !palette.is_high_contrast {
            fill_ellipse(
                rt,
                PointF::new(dot_cx, center.y),
                halo_r,
                halo_r,
                ColorF::rgba(0.94, 0.27, 0.27, 0.26 * fade),
            );
        }
        fill_ellipse(
            rt,
            PointF::new(dot_cx, center.y),
            core_r,
            core_r,
            ColorF::rgba(0.94, 0.27, 0.27, 0.98 * fade),
        );

        if let Some(tx_br) = create_solid_brush(rt, text_color) {
            let (pad_l, pad_r) = if is_rtl {
                (18.0 * scale, 34.0 * scale)
            } else {
                (34.0 * scale, 18.0 * scale)
            };
            let text_rc = D2D_RECT_F {
                left: left + pad_l,
                top,
                right: right - pad_r,
                bottom,
            };
            let wide: Vec<u16> = trimmed.encode_utf16().collect();
            let brush: ID2D1Brush = tx_br.into();
            rt.DrawText(
                &wide,
                &fmt,
                &text_rc,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

/// 1:1 复刻独立底部实时 OSD（用于亮度/应用音量/录制捕获提示，支持文本 + 纯矢量图标 + 淡出）。
#[allow(clippy::too_many_arguments)]
pub fn draw_standalone_toast_v1725(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    center: PointF,
    max_width: f32,
    text: &str,
    icon: StandaloneToastIcon,
    ui_scale: f32,
    trail_rgb: (f32, f32, f32),
    palette: &ThemePalette,
    fade_alpha: f32,
    i18n: &OverlayI18n,
) {
    let Some(vec_icon) = icon.to_vector_icon() else {
        draw_hud_card_v1725(
            gfx,
            rt,
            center,
            max_width,
            text,
            ui_scale,
            trail_rgb,
            palette,
            true,
            true,
            false,
            fade_alpha,
            0.0,
            i18n,
        );
        return;
    };

    let fade = fade_alpha.clamp(0.0, 1.0);
    let trimmed = text.trim();
    if trimmed.is_empty() || fade <= 0.005 {
        return;
    }
    let scale = ui_scale.clamp(0.5, 4.0);
    let font_px = (RESULT_CARD_FONT_SIZE_DIP * scale).max(12.0);
    let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        font_px,
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        false,
        i18n,
    ) else {
        return;
    };

    let (box_w, box_h) = measure_standalone_toast_box_size(
        &gfx.dwrite_factory,
        &fmt,
        trimmed,
        icon,
        scale,
        (max_width - 12.0 * scale).max(164.0 * scale),
    );
    let left = center.x - box_w * 0.5;
    let top = center.y - box_h * 0.5;
    let right = center.x + box_w * 0.5;
    let bottom = center.y + box_h * 0.5;
    let rrect = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left,
            top,
            right,
            bottom,
        },
        radiusX: 16.0 * scale,
        radiusY: 16.0 * scale,
    };

    let (bg_color, border_color, text_color) = if palette.is_high_contrast {
        (
            palette.panel_bg.with_alpha(fade),
            palette.panel_outer_border.with_alpha(fade),
            palette.primary_text.with_alpha(fade),
        )
    } else {
        (
            ColorF::rgba(trail_rgb.0, trail_rgb.1, trail_rgb.2, 0.95 * fade),
            ColorF::rgba(1.0, 1.0, 1.0, 0.38 * fade),
            ColorF::rgba(1.0, 1.0, 1.0, fade),
        )
    };

    unsafe {
        if let Some(bg_br) = create_solid_brush(rt, bg_color) {
            rt.FillRoundedRectangle(&rrect, &bg_br);
        }
        if let Some(bd_br) = create_solid_brush(rt, border_color) {
            rt.DrawRoundedRectangle(&rrect, &bd_br, 1.2 * scale, None);
        }
    }

    let is_rtl = i18n.is_rtl();
    let icon_sz = 22.0 * scale;
    let icon_pad = 20.0 * scale;
    let icon_x = if is_rtl {
        right - icon_pad - icon_sz
    } else {
        left + icon_pad
    };
    let icon_y = center.y - icon_sz * 0.5;
    render_vector_icon_d2d(
        gfx,
        rt,
        vec_icon,
        RectF::from_xywh(icon_x, icon_y, icon_sz, icon_sz),
        text_color,
        Some(2.0 * scale),
    );

    unsafe {
        if let Some(tx_br) = create_solid_brush(rt, text_color) {
            let (pad_l, pad_r) = if is_rtl {
                (16.0 * scale, icon_pad + icon_sz + 8.0 * scale)
            } else {
                (icon_pad + icon_sz + 8.0 * scale, 16.0 * scale)
            };
            let text_rc = D2D_RECT_F {
                left: left + pad_l,
                top,
                right: right - pad_r,
                bottom,
            };
            let wide: Vec<u16> = trimmed.encode_utf16().collect();
            let brush: ID2D1Brush = tx_br.into();
            rt.DrawText(
                &wide,
                &fmt,
                &text_rc,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                windows::Win32::Graphics::DirectWrite::DWRITE_MEASURING_MODE_NATURAL,
            );
        }
    }
}

/// 统一 D2D 手势轨迹与大号圆角提示卡片场景渲染入口（供 `--snapshot-phase4` 与兼容层复用）。
pub fn render_gesture_trail_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    params: &GestureTrailRenderParams<'_>,
    palette: &ThemePalette,
    _floating_style: FloatingOverlayStyle,
    _backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    let scale = params.dpi_scale.clamp(0.5, 4.0);
    let fade = params.fade_alpha.clamp(0.0, 1.0);
    if fade <= 0.005 {
        return;
    }
    let trail_rgb = params
        .custom_rgb
        .unwrap_or((palette.accent.r, palette.accent.g, palette.accent.b));

    if params.show_trail && !params.points.is_empty() {
        draw_trail_geometry_v1725(
            gfx,
            rt,
            params.points,
            params.origin,
            scale,
            trail_rgb,
            !palette.is_dark,
            palette.is_high_contrast,
            params.line_width_dip,
            params.outline_width_dip,
            params.is_recognized && !params.cancelled,
            fade,
        );
    }

    let excessive = is_gesture_speechless_marker(params.hud_label);
    let show_toast = params.show_action_hint
        && should_show_gesture_result_toast(
            params.is_recognized && !params.cancelled,
            !params.hud_label.trim().is_empty(),
            excessive,
        );
    if !show_toast {
        return;
    }

    let work_rect = ScreenRect::new(
        0,
        0,
        params.viewport_size.0.max(48.0).round() as i32,
        params.viewport_size.1.max(36.0).round() as i32,
    );
    let cursor_local = params
        .points
        .last()
        .map(|p| TrackPoint::new(p.x - params.origin.0, p.y - params.origin.1))
        .unwrap_or_else(|| TrackPoint::new(work_rect.width() / 2, work_rect.height() / 2));
    let est_w = (240.0 * scale).ceil() as i32;
    let est_h = (72.0 * scale).ceil() as i32;
    let center = compute_gesture_hud_center(
        params.hud_position,
        work_rect,
        cursor_local,
        est_w,
        est_h,
        scale,
    );

    draw_hud_card_v1725(
        gfx,
        rt,
        PointF::new(center.x as f32, center.y as f32),
        params.viewport_size.0.max(160.0),
        params.hud_label,
        scale,
        trail_rgb,
        palette,
        params.is_recognized && !params.cancelled,
        params.is_fading,
        excessive,
        fade,
        params.pulse_intensity,
        i18n,
    );
}
