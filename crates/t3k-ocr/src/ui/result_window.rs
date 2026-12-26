//! Issue `#546` OCR 对照窗状态机、多屏安全最大化/还原几何、500% 光标中心缩放平移、
//! 加载会话代数令牌防幽灵重弹与高对比度 WCAG AAA 色板（SSOT）。

use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use t3k_graphics::{ColorF, wcag_contrast_ratio};

use crate::types::{FloatRect, PixelRect, Point2f};

/// 原位工作台视图模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrViewMode {
    #[default]
    InPlace,
    Split,
    Text,
}

impl OcrViewMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "split" => Self::Split,
            "text" => Self::Text,
            _ => Self::InPlace,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InPlace => "inplace",
            Self::Split => "split",
            Self::Text => "text",
        }
    }
}

/// 原位画布展示风格。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OcrInPlaceStyle {
    #[default]
    Overlay,
    CleanLayout,
}

/// 顶栏原生三连控按钮几何。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct WindowChromeButtonsLayout {
    pub minimize_rect: FloatRect,
    pub maximize_rect: FloatRect,
    pub close_rect: FloatRect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowChromeButton {
    None,
    Minimize,
    MaximizeRestore,
    Close,
}

impl WindowChromeButtonsLayout {
    pub fn hit_test(&self, x: f32, y: f32) -> WindowChromeButton {
        if self.close_rect.contains_point(x, y) {
            WindowChromeButton::Close
        } else if self.maximize_rect.contains_point(x, y) {
            WindowChromeButton::MaximizeRestore
        } else if self.minimize_rect.contains_point(x, y) {
            WindowChromeButton::Minimize
        } else {
            WindowChromeButton::None
        }
    }
}

/// 底部悬浮微晶缩放胶囊按钮标识。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcrZoomBarButton {
    None,
    ZoomOut,
    Reset,
    ZoomIn,
    Fit,
}

/// 底部悬浮微晶缩放胶囊布局几何。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OcrCanvasZoomBarLayout {
    pub visible: bool,
    pub bar_rect: FloatRect,
    pub zoom_out_rect: FloatRect,
    pub reset_rect: FloatRect,
    pub zoom_in_rect: FloatRect,
    pub divider_rect: FloatRect,
    pub fit_rect: FloatRect,
}

impl OcrCanvasZoomBarLayout {
    pub fn hit_test(&self, x: f32, y: f32) -> OcrZoomBarButton {
        if !self.visible || !self.bar_rect.contains_point(x, y) {
            return OcrZoomBarButton::None;
        }
        if self.zoom_out_rect.contains_point(x, y) {
            OcrZoomBarButton::ZoomOut
        } else if self.reset_rect.contains_point(x, y) {
            OcrZoomBarButton::Reset
        } else if self.zoom_in_rect.contains_point(x, y) {
            OcrZoomBarButton::ZoomIn
        } else if self.fit_rect.contains_point(x, y) {
            OcrZoomBarButton::Fit
        } else {
            OcrZoomBarButton::None
        }
    }
}

/// 原图平移合法边界。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OcrPanBounds {
    pub min_x: f32,
    pub max_x: f32,
    pub min_y: f32,
    pub max_y: f32,
}

impl OcrPanBounds {
    #[inline]
    pub fn can_pan(&self) -> bool {
        (self.max_x - self.min_x) > 1.0 || (self.max_y - self.min_y) > 1.0
    }
}

/// 原图在画布窗格中的完整渲染度量（绘制、选字命中与光标中心缩放共用）。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct OcrCanvasImageMetrics {
    pub valid: bool,
    pub base_scale: f32,
    pub effective_scale: f32,
    pub draw_width: f32,
    pub draw_height: f32,
    pub pan_bounds: OcrPanBounds,
    pub clamped_pan_x: f32,
    pub clamped_pan_y: f32,
    pub image_rect: FloatRect,
}

/// 50%~500% 缩放与工作区最大化/还原纯数学集合（SSOT）。
pub struct OcrResultViewMath;

impl OcrResultViewMath {
    pub const MIN_CANVAS_ZOOM: f32 = 0.5;
    pub const MAX_CANVAS_ZOOM: f32 = 5.0;
    pub const DEFAULT_CANVAS_ZOOM: f32 = 1.0;
    pub const ZOOM_BUTTON_STEP_FACTOR: f32 = 1.25;
    pub const ZOOM_WHEEL_STEP_FACTOR: f32 = 1.15;
    pub const DOUBLE_CLICK_ZOOM_TARGET: f32 = 2.0;
    pub const PAN_ENABLE_ZOOM_EPSILON: f32 = 1.01;
    pub const CANVAS_IMAGE_INSET_BASE: f32 = 8.0;
    pub const ZOOM_BAR_HEIGHT_BASE: f32 = 30.0;
    pub const ZOOM_BAR_BOTTOM_MARGIN_BASE: f32 = 10.0;
    pub const ZOOM_BAR_MIN_PANE_WIDTH_BASE: f32 = 186.0;
    pub const ZOOM_BAR_MIN_PANE_HEIGHT_BASE: f32 = 84.0;
    pub const MAX_HISTORY_SNAPSHOTS: usize = 20;

    #[inline]
    pub fn safe_scale(scale: f32) -> f32 {
        if scale.is_finite() && scale > 0.25 {
            scale.clamp(0.5, 5.0)
        } else {
            1.0
        }
    }

    #[inline]
    pub fn effective_shadow_inset(base_shadow: f32, scale: f32, is_maximized: bool) -> f32 {
        if is_maximized {
            0.0
        } else {
            base_shadow * Self::safe_scale(scale)
        }
    }

    #[inline]
    pub fn effective_corner_radius(base_radius: f32, scale: f32, is_maximized: bool) -> f32 {
        if is_maximized {
            0.0
        } else {
            base_radius * Self::safe_scale(scale)
        }
    }

    /// 计算顶栏右上角原生三连控矢量按钮布局（最小化 / 最大化-还原 / 关闭）。
    pub fn compute_window_chrome_buttons(
        client_right: f32,
        header_top: f32,
        header_height: f32,
        scale: f32,
    ) -> WindowChromeButtonsLayout {
        let s = Self::safe_scale(scale);
        let btn_w = 28.0 * s;
        let btn_h = 24.0 * s;
        let gap = 6.0 * s;
        let top = header_top + ((header_height - btn_h) * 0.5).max(0.0);
        let close_right = client_right - 10.0 * s;
        let close_rect = FloatRect::from_xywh(close_right - btn_w, top, btn_w, btn_h);
        let max_rect = FloatRect::from_xywh(close_rect.left - gap - btn_w, top, btn_w, btn_h);
        let min_rect = FloatRect::from_xywh(max_rect.left - gap - btn_w, top, btn_w, btn_h);
        WindowChromeButtonsLayout {
            minimize_rect: min_rect,
            maximize_rect: max_rect,
            close_rect,
        }
    }

    /// 多屏工作区安全最大化矩形（严禁遮挡任务栏，支持负坐标副屏）。
    pub fn compute_maximized_work_area_rect(
        monitor_work_area: PixelRect,
        min_w: i32,
        min_h: i32,
    ) -> PixelRect {
        if monitor_work_area.is_empty() {
            PixelRect::new(
                monitor_work_area.x,
                monitor_work_area.y,
                min_w.max(1),
                min_h.max(1),
            )
        } else {
            monitor_work_area
        }
    }

    /// 还原窗口矩形（恢复保存的 `restore_rect` 并安全钳制到当前显示器工作区内，防拔屏越界）。
    pub fn compute_restored_window_rect(
        saved_restore: PixelRect,
        current_work_area: PixelRect,
        min_w: i32,
        min_h: i32,
        fallback_w: i32,
        fallback_h: i32,
    ) -> PixelRect {
        let work_w = current_work_area.width.max(1);
        let work_h = current_work_area.height.max(1);
        let eff_min_w = work_w.min(min_w.max(1));
        let eff_min_h = work_h.min(min_h.max(1));

        let has_saved = !saved_restore.is_empty();
        let w = (if has_saved {
            saved_restore.width
        } else {
            fallback_w
        })
        .clamp(eff_min_w, work_w);
        let h = (if has_saved {
            saved_restore.height
        } else {
            fallback_h
        })
        .clamp(eff_min_h, work_h);

        let min_x = current_work_area.left();
        let max_x = min_x.max(current_work_area.right() - w);
        let min_y = current_work_area.top();
        let max_y = min_y.max(current_work_area.bottom() - h);

        let x = if has_saved {
            saved_restore.x
        } else {
            current_work_area.left() + (work_w - w) / 2
        }
        .clamp(min_x, max_x);
        let y = if has_saved {
            saved_restore.y
        } else {
            current_work_area.top() + (work_h - h) / 2
        }
        .clamp(min_y, max_y);
        PixelRect::new(x, y, w, h)
    }

    /// 最大化态拖拽顶栏平滑还原：按鼠标水平比例锚定还原窗位置，杜绝跳屏。
    #[allow(clippy::too_many_arguments)]
    pub fn compute_drag_restore_window_rect(
        cursor_x: i32,
        cursor_y: i32,
        maximized_rect: PixelRect,
        saved_restore: PixelRect,
        current_work_area: PixelRect,
        min_w: i32,
        min_h: i32,
        fallback_w: i32,
        fallback_h: i32,
        header_height_px: f32,
    ) -> PixelRect {
        let base = Self::compute_restored_window_rect(
            saved_restore,
            current_work_area,
            min_w,
            min_h,
            fallback_w,
            fallback_h,
        );
        let max_w = maximized_rect.width.max(1) as f32;
        let ratio_x = (((cursor_x - maximized_rect.left()) as f32) / max_w).clamp(0.12, 0.88);
        let anchor_off_x = ((base.width as f32) * ratio_x).round() as i32;
        let safe_header = (header_height_px.round() as i32).max(16);
        let anchor_off_y = (cursor_y - maximized_rect.top()).clamp(8, (safe_header - 6).max(8));

        let new_left = cursor_x - anchor_off_x;
        let min_top = current_work_area.top();
        let max_top = min_top.max(current_work_area.bottom() - safe_header);
        let new_top = (cursor_y - anchor_off_y).clamp(min_top, max_top);
        PixelRect::new(new_left, new_top, base.width, base.height)
    }

    #[inline]
    pub fn clamp_zoom(zoom: f32) -> f32 {
        if !zoom.is_finite() {
            Self::DEFAULT_CANVAS_ZOOM
        } else {
            zoom.clamp(Self::MIN_CANVAS_ZOOM, Self::MAX_CANVAS_ZOOM)
        }
    }

    #[inline]
    pub fn step_zoom(current: f32, factor: f32) -> f32 {
        let cur = Self::clamp_zoom(current);
        if !factor.is_finite() || factor <= 0.0 {
            cur
        } else {
            Self::clamp_zoom(cur * factor)
        }
    }

    #[inline]
    pub fn step_zoom_in(current: f32) -> f32 {
        Self::step_zoom(current, Self::ZOOM_BUTTON_STEP_FACTOR)
    }

    #[inline]
    pub fn step_zoom_out(current: f32) -> f32 {
        Self::step_zoom(current, 1.0 / Self::ZOOM_BUTTON_STEP_FACTOR)
    }

    #[inline]
    pub fn step_wheel_zoom(current: f32, wheel_delta: i32) -> f32 {
        if wheel_delta == 0 {
            return Self::clamp_zoom(current);
        }
        let notches = ((wheel_delta as f32) / 120.0).clamp(-8.0, 8.0);
        Self::step_zoom(current, Self::ZOOM_WHEEL_STEP_FACTOR.powf(notches))
    }

    #[inline]
    pub fn zoom_percent(zoom: f32) -> i32 {
        (Self::clamp_zoom(zoom) * 100.0).round() as i32
    }

    #[inline]
    pub fn compute_double_click_zoom_target(current: f32) -> f32 {
        if (Self::clamp_zoom(current) - Self::DEFAULT_CANVAS_ZOOM).abs() < 0.05 {
            Self::DOUBLE_CLICK_ZOOM_TARGET
        } else {
            Self::DEFAULT_CANVAS_ZOOM
        }
    }

    pub fn compute_pan_bounds(
        canvas_pane: FloatRect,
        draw_width: f32,
        draw_height: f32,
        scale: f32,
        bottom_clearance: f32,
    ) -> OcrPanBounds {
        let mut b = OcrPanBounds::default();
        let pane_w = canvas_pane.width();
        let pane_h = canvas_pane.height();
        if pane_w <= 1.0 || pane_h <= 1.0 {
            return b;
        }
        let s = Self::safe_scale(scale);
        let inset = Self::CANVAS_IMAGE_INSET_BASE * s;
        let avail_w = (pane_w - inset * 2.0).max(1.0);
        let avail_h = (pane_h - inset * 2.0).max(1.0);
        if draw_width.is_finite() && draw_width > avail_w + 0.5 {
            let half = (draw_width - avail_w) * 0.5;
            b.min_x = -half;
            b.max_x = half;
        }
        if draw_height.is_finite() && draw_height > avail_h + 0.5 {
            let half = (draw_height - avail_h) * 0.5;
            let extra = if bottom_clearance.is_finite() && bottom_clearance > 0.0 {
                bottom_clearance.min(avail_h * 0.30)
            } else {
                0.0
            };
            b.max_y = half;
            b.min_y = -(half + extra);
        }
        b
    }

    pub fn clamp_pan(
        pan_x: f32,
        pan_y: f32,
        canvas_pane: FloatRect,
        draw_width: f32,
        draw_height: f32,
        scale: f32,
        bottom_clearance: f32,
    ) -> Point2f {
        let b = Self::compute_pan_bounds(canvas_pane, draw_width, draw_height, scale, bottom_clearance);
        let sx = if pan_x.is_finite() { pan_x } else { 0.0 };
        let sy = if pan_y.is_finite() { pan_y } else { 0.0 };
        Point2f::new(sx.clamp(b.min_x, b.max_x), sy.clamp(b.min_y, b.max_y))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compute_canvas_image_metrics(
        canvas_pane: FloatRect,
        img_cols: i32,
        img_rows: i32,
        zoom: f32,
        pan_x: f32,
        pan_y: f32,
        scale: f32,
        bottom_clearance: f32,
    ) -> OcrCanvasImageMetrics {
        if img_cols <= 0 || img_rows <= 0 || !canvas_pane.is_valid() {
            return OcrCanvasImageMetrics::default();
        }
        let s = Self::safe_scale(scale);
        let inset = Self::CANVAS_IMAGE_INSET_BASE * s;
        let avail_w = (canvas_pane.width() - inset * 2.0).max(1.0);
        let avail_h = (canvas_pane.height() - inset * 2.0).max(1.0);
        let fit_scale = (avail_w / (img_cols as f32)).min(avail_h / (img_rows as f32));
        let base_scale = fit_scale.min(1.5 * s);
        let effective_scale = (base_scale * Self::clamp_zoom(zoom)).max(0.05);
        let draw_width = (img_cols as f32) * effective_scale;
        let draw_height = (img_rows as f32) * effective_scale;
        let pan_bounds =
            Self::compute_pan_bounds(canvas_pane, draw_width, draw_height, s, bottom_clearance);
        let clamped = Self::clamp_pan(
            pan_x,
            pan_y,
            canvas_pane,
            draw_width,
            draw_height,
            s,
            bottom_clearance,
        );
        let cx = (canvas_pane.left + canvas_pane.right) * 0.5 + clamped.x;
        let cy = (canvas_pane.top + canvas_pane.bottom) * 0.5 + clamped.y;
        OcrCanvasImageMetrics {
            valid: true,
            base_scale,
            effective_scale,
            draw_width,
            draw_height,
            pan_bounds,
            clamped_pan_x: clamped.x,
            clamped_pan_y: clamped.y,
            image_rect: FloatRect::new(
                cx - draw_width * 0.5,
                cy - draw_height * 0.5,
                cx + draw_width * 0.5,
                cy + draw_height * 0.5,
            ),
        }
    }

    /// 光标中心缩放平移偏移求解：缩放前后保持光标锚点 `(anchor_x, anchor_y)` 下的原图像素精准不动。
    #[allow(clippy::too_many_arguments)]
    pub fn compute_centered_zoom_pan(
        canvas_pane: FloatRect,
        img_cols: i32,
        img_rows: i32,
        old_zoom: f32,
        new_zoom: f32,
        old_pan_x: f32,
        old_pan_y: f32,
        anchor_x: f32,
        anchor_y: f32,
        scale: f32,
        bottom_clearance: f32,
    ) -> Point2f {
        let clamped_new = Self::clamp_zoom(new_zoom);
        let old_m = Self::compute_canvas_image_metrics(
            canvas_pane,
            img_cols,
            img_rows,
            old_zoom,
            old_pan_x,
            old_pan_y,
            scale,
            bottom_clearance,
        );
        let new_m = Self::compute_canvas_image_metrics(
            canvas_pane,
            img_cols,
            img_rows,
            clamped_new,
            0.0,
            0.0,
            scale,
            bottom_clearance,
        );
        if !old_m.valid || !new_m.valid || old_m.effective_scale <= 1e-5 {
            return Point2f::default();
        }
        let ratio = new_m.effective_scale / old_m.effective_scale;
        let pane_cx = (canvas_pane.left + canvas_pane.right) * 0.5;
        let pane_cy = (canvas_pane.top + canvas_pane.bottom) * 0.5;
        let ax = if anchor_x.is_finite() { anchor_x } else { pane_cx };
        let ay = if anchor_y.is_finite() { anchor_y } else { pane_cy };
        let raw_px = old_m.clamped_pan_x * ratio + (ax - pane_cx) * (1.0 - ratio);
        let raw_py = old_m.clamped_pan_y * ratio + (ay - pane_cy) * (1.0 - ratio);
        Self::clamp_pan(
            raw_px,
            raw_py,
            canvas_pane,
            new_m.draw_width,
            new_m.draw_height,
            scale,
            bottom_clearance,
        )
    }

    pub fn compute_canvas_zoom_bar_layout(
        canvas_pane: FloatRect,
        scale: f32,
        should_show: bool,
    ) -> OcrCanvasZoomBarLayout {
        if !should_show {
            return OcrCanvasZoomBarLayout::default();
        }
        let s = Self::safe_scale(scale);
        if canvas_pane.width() < Self::ZOOM_BAR_MIN_PANE_WIDTH_BASE * s
            || canvas_pane.height() < Self::ZOOM_BAR_MIN_PANE_HEIGHT_BASE * s
        {
            return OcrCanvasZoomBarLayout::default();
        }
        let pad_x = 4.0 * s;
        let pad_y = 3.0 * s;
        let btn_h = (Self::ZOOM_BAR_HEIGHT_BASE - 6.0) * s;
        let step_w = 26.0 * s;
        let pct_w = 54.0 * s;
        let fit_w = 28.0 * s;
        let gap = 2.0 * s;
        let div_gap = 4.0 * s;
        let div_w = 1.0 * s;
        let total_w = pad_x * 2.0 + step_w + gap + pct_w + gap + step_w + div_gap + div_w + div_gap + fit_w;
        let bar_h = Self::ZOOM_BAR_HEIGHT_BASE * s;
        let cx = (canvas_pane.left + canvas_pane.right) * 0.5;
        let bottom_y = canvas_pane.bottom - Self::ZOOM_BAR_BOTTOM_MARGIN_BASE * s;
        let top_y = bottom_y - bar_h;
        if top_y <= canvas_pane.top + 8.0 * s {
            return OcrCanvasZoomBarLayout::default();
        }

        let bar_rect = FloatRect::new(cx - total_w * 0.5, top_y, cx + total_w * 0.5, bottom_y);
        let btn_top = top_y + pad_y;
        let btn_bot = btn_top + btn_h;
        let mut x = bar_rect.left + pad_x;
        let zoom_out_rect = FloatRect::new(x, btn_top, x + step_w, btn_bot);
        x = zoom_out_rect.right + gap;
        let reset_rect = FloatRect::new(x, btn_top, x + pct_w, btn_bot);
        x = reset_rect.right + gap;
        let zoom_in_rect = FloatRect::new(x, btn_top, x + step_w, btn_bot);
        x = zoom_in_rect.right + div_gap;
        let divider_rect = FloatRect::new(x, btn_top + 4.0 * s, x + div_w, btn_bot - 4.0 * s);
        x = divider_rect.right + div_gap;
        let fit_rect = FloatRect::new(x, btn_top, x + fit_w, btn_bot);

        OcrCanvasZoomBarLayout {
            visible: true,
            bar_rect,
            zoom_out_rect,
            reset_rect,
            zoom_in_rect,
            divider_rect,
            fit_rect,
        }
    }
}

/// `#546` 加载会话代数令牌守卫：窗口关闭/隐藏/新任务启动立即递增代数，彻底阻断在途异步 OCR 完成后幽灵重弹！
#[derive(Debug, Default)]
pub struct LoadingSessionGuard {
    generation: AtomicU64,
}

impl LoadingSessionGuard {
    pub const fn new() -> Self {
        Self {
            generation: AtomicU64::new(0),
        }
    }

    /// 开启一次异步加载展示会话并返回单调递增非零令牌。
    pub fn begin_session(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::AcqRel) + 1
    }

    /// 用户关闭/隐藏加载窗或清理资源时立即作废所有在途旧令牌。
    pub fn invalidate(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }

    /// 查询令牌是否仍为当前活跃加载会话。
    pub fn is_active(&self, token: u64) -> bool {
        token != 0 && self.generation.load(Ordering::Acquire) == token
    }
}

/// OCR 结果窗主题色板（基于 `t3k_graphics::ColorF`；高对比度强制 1.0 不透明实底与 WCAG AAA `>= 7:1`）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OcrThemePalette {
    pub is_dark: bool,
    pub is_high_contrast: bool,
    pub bg: ColorF,
    pub inner_highlight: ColorF,
    pub border: ColorF,
    pub text: ColorF,
    pub muted: ColorF,
    pub btn: ColorF,
    pub btn_hover: ColorF,
    pub accent: ColorF,
    pub accent_subtle: ColorF,
    pub selection: ColorF,
}

/// 纯函数解析 OCR 结果窗主题色板（支持无环境依赖单测与高对比度 WCAG AAA 校验）。
pub fn resolve_ocr_theme_palette_for(
    is_dark: bool,
    high_contrast: bool,
    accent_rgb: [f32; 3],
) -> OcrThemePalette {
    if high_contrast {
        if is_dark {
            return OcrThemePalette {
                is_dark: true,
                is_high_contrast: true,
                bg: ColorF::rgba(0.0, 0.0, 0.0, 1.0),
                inner_highlight: ColorF::rgba(1.0, 1.0, 1.0, 1.0),
                border: ColorF::rgba(1.0, 1.0, 1.0, 1.0),
                text: ColorF::rgba(1.0, 1.0, 1.0, 1.0),
                muted: ColorF::rgba(0.90, 0.90, 0.90, 1.0),
                btn: ColorF::rgba(0.12, 0.12, 0.12, 1.0),
                btn_hover: ColorF::rgba(0.22, 0.22, 0.22, 1.0),
                accent: ColorF::rgba(1.0, 0.90, 0.0, 1.0),
                accent_subtle: ColorF::rgba(0.22, 0.20, 0.0, 1.0),
                selection: ColorF::rgba(0.0, 0.44, 0.92, 0.58),
            };
        }
        return OcrThemePalette {
            is_dark: false,
            is_high_contrast: true,
            bg: ColorF::rgba(1.0, 1.0, 1.0, 1.0),
            inner_highlight: ColorF::rgba(0.0, 0.0, 0.0, 1.0),
            border: ColorF::rgba(0.0, 0.0, 0.0, 1.0),
            text: ColorF::rgba(0.0, 0.0, 0.0, 1.0),
            muted: ColorF::rgba(0.12, 0.12, 0.12, 1.0),
            btn: ColorF::rgba(0.90, 0.90, 0.90, 1.0),
            btn_hover: ColorF::rgba(0.80, 0.80, 0.80, 1.0),
            accent: ColorF::rgba(0.0, 0.20, 0.60, 1.0),
            accent_subtle: ColorF::rgba(0.86, 0.91, 1.0, 1.0),
            selection: ColorF::rgba(0.0, 0.45, 0.95, 0.36),
        };
    }

    let [ar, ag, ab] = accent_rgb;
    let accent = ColorF::rgba(ar, ag, ab, 1.0);
    if is_dark {
        OcrThemePalette {
            is_dark: true,
            is_high_contrast: false,
            bg: ColorF::rgb_u8(15, 18, 25, 0.96),
            inner_highlight: ColorF::rgba(1.0, 1.0, 1.0, 0.09),
            border: ColorF::rgba(ar, ag, ab, 0.52),
            text: ColorF::rgb_u8(248, 250, 252, 1.0),
            muted: ColorF::rgb_u8(148, 163, 184, 0.92),
            btn: ColorF::rgba(1.0, 1.0, 1.0, 0.08),
            btn_hover: ColorF::rgba(1.0, 1.0, 1.0, 0.16),
            accent,
            accent_subtle: ColorF::rgba(ar, ag, ab, 0.22),
            selection: ColorF::rgba(ar, ag, ab, 0.38),
        }
    } else {
        OcrThemePalette {
            is_dark: false,
            is_high_contrast: false,
            bg: ColorF::rgb_u8(250, 251, 253, 0.97),
            inner_highlight: ColorF::rgba(1.0, 1.0, 1.0, 0.92),
            border: ColorF::rgba(ar * 0.65 + 0.06, ag * 0.65 + 0.09, ab * 0.65 + 0.16, 0.28),
            text: ColorF::rgb_u8(15, 23, 42, 1.0),
            muted: ColorF::rgb_u8(100, 116, 139, 0.95),
            btn: ColorF::rgb_u8(15, 23, 42, 0.055),
            btn_hover: ColorF::rgb_u8(15, 23, 42, 0.115),
            accent,
            accent_subtle: ColorF::rgba(ar, ag, ab, 0.14),
            selection: ColorF::rgba(ar, ag, ab, 0.24),
        }
    }
}

/// 验证高对比度色板满足 WCAG AAA (`>= 7.0`) 与 1.0 不透明实底。
pub fn verify_high_contrast_wcag_aaa(pal: &OcrThemePalette) -> bool {
    pal.bg.a >= 0.999
        && pal.text.a >= 0.999
        && wcag_contrast_ratio(pal.text, pal.bg) >= 7.0
        && wcag_contrast_ratio(pal.accent, pal.bg) >= 7.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_546_loading_session_tokens_block_ghost_popup_after_hide() {
        let guard = LoadingSessionGuard::new();
        let t1 = guard.begin_session();
        assert!(guard.is_active(t1));
        guard.invalidate();
        assert!(!guard.is_active(t1));

        let t2 = guard.begin_session();
        assert!(t2 > t1);
        assert!(guard.is_active(t2));
        let t3 = guard.begin_session();
        assert!(!guard.is_active(t2));
        assert!(guard.is_active(t3));
    }

    #[test]
    fn issue_546_500_percent_centered_zoom_pan_and_safe_maximize_restore() {
        let pane = FloatRect::new(0.0, 0.0, 600.0, 400.0);
        assert_eq!(OcrResultViewMath::clamp_zoom(10.0), 5.0);
        assert_eq!(OcrResultViewMath::clamp_zoom(0.1), 0.5);
        assert_eq!(OcrResultViewMath::zoom_percent(5.0), 500);

        // 在锚点 (180, 120) 从 1.0x 缩放到 3.0x，锚点对应的原图相对坐标应保持稳定
        let old_m =
            OcrResultViewMath::compute_canvas_image_metrics(pane, 800, 500, 1.0, 0.0, 0.0, 1.0, 0.0);
        let anchor_x = 180.0;
        let anchor_y = 120.0;
        let rel_x_before = (anchor_x - old_m.image_rect.left) / old_m.draw_width;
        let rel_y_before = (anchor_y - old_m.image_rect.top) / old_m.draw_height;

        let new_pan = OcrResultViewMath::compute_centered_zoom_pan(
            pane, 800, 500, 1.0, 3.0, 0.0, 0.0, anchor_x, anchor_y, 1.0, 0.0,
        );
        let new_m = OcrResultViewMath::compute_canvas_image_metrics(
            pane, 800, 500, 3.0, new_pan.x, new_pan.y, 1.0, 0.0,
        );
        let rel_x_after = (anchor_x - new_m.image_rect.left) / new_m.draw_width;
        let rel_y_after = (anchor_y - new_m.image_rect.top) / new_m.draw_height;
        assert!((rel_x_before - rel_x_after).abs() < 0.02);
        assert!((rel_y_before - rel_y_after).abs() < 0.02);

        // 负坐标副屏安全最大化与拔屏安全还原
        let neg_work = PixelRect::new(-1920, 0, 1920, 1040);
        assert_eq!(
            OcrResultViewMath::compute_maximized_work_area_rect(neg_work, 420, 300),
            neg_work
        );
        let offscreen_saved = PixelRect::new(3000, 1500, 800, 600);
        let restored = OcrResultViewMath::compute_restored_window_rect(
            offscreen_saved,
            PixelRect::new(0, 0, 1920, 1040),
            420,
            300,
            800,
            600,
        );
        assert!(restored.right() <= 1920 && restored.bottom() <= 1040);

        // 顶栏三连控与高对比度 WCAG AAA 色板校验
        let chrome = OcrResultViewMath::compute_window_chrome_buttons(800.0, 0.0, 40.0, 1.0);
        assert_eq!(
            chrome.hit_test(chrome.close_rect.left + 5.0, chrome.close_rect.top + 5.0),
            WindowChromeButton::Close
        );
        let hc_dark = resolve_ocr_theme_palette_for(true, true, [0.2, 0.5, 0.9]);
        let hc_light = resolve_ocr_theme_palette_for(false, true, [0.2, 0.5, 0.9]);
        assert!(verify_high_contrast_wcag_aaa(&hc_dark));
        assert!(verify_high_contrast_wcag_aaa(&hc_light));
    }
}
