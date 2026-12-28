#![allow(dead_code)]
//! 剪贴板卡片窗外无焦点悬停放大预览浮窗 (`overlays/clipboard_hover_preview.rs`)。
//!
//! 对齐 `main:src/ui/ClipboardHoverPreviewWindow.h/.cpp` (#160 / #567) 设计基准：
//! 1. 纯原生 Win32 分层穿透浮窗（`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`），绝不抢焦；
//! 2. 右优先智能停靠剪贴板窗外宽裕一侧（右侧放不下且左侧更宽裕时翻左），纵向对齐悬停卡片中心并严密钳制在工作区内（支持负坐标多屏）；
//! 3. 动态图片净空间求解：横向吃满宽裕侧剩余净宽，带鱼屏温和封顶工作区宽 72%，纵向吃满工作区高 86%，窄侧 `< 320 DIP` 优雅降级；
//! 4. 图片三分型高清渲染：小图 1:1 `SmallNative` / 常规大图 `StandardContain`（含缩放百分比角标）/ 超长竖图 (`H/W > 2.2`) `LongVerticalTopCrop` 顶部首屏裁切 + 底缘渐隐长图提示；
//! 5. 同步支持长文本（`> 120 UTF-8 字节` 或 `>= 2` 换行阈值）、多文件清单与 `Color` 色卡预览；
//! 6. 后台命名线程异步 WIC 解码（单调请求序号 `HOVER_PREVIEW_REQ_SEQ` 防陈旧覆盖），隐藏即作废在途解码并释放驻留位图（0 常驻内存）。

use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, ImageBuf, RectF, RectI, ThemePalette,
    VectorIconId,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GetCursorPos, IDC_ARROW, KillTimer, SetTimer, WM_CLOSE, WM_TIMER,
};

use crate::native_win::{
    draw_image_buf_d2d, ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    draw_badge_pill_d2d, draw_dwrite_text, draw_rounded_rect, draw_themed_window_card_d2d,
    fill_rounded_rect, measure_text_size_dip, overlay_effective_scale,
    overlay_effective_scale_for_point, overlay_scaled_font_px, overlay_text_format,
    resolve_wcag_accessible_fg, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_CLIPBOARD_HOVER_PREVIEW: &str = "Tools3000_ClipboardHoverPreviewWnd";

const TIMER_ID_HOVER_WATCHDOG: usize = 0x30A1;

static HOVER_PREVIEW_REQ_SEQ: AtomicU64 = AtomicU64::new(0);
static CLIPBOARD_HOVER_PREVIEW: OnceLock<Mutex<ClipboardHoverPreviewWindow>> = OnceLock::new();

pub fn global_clipboard_hover_preview() -> &'static Mutex<ClipboardHoverPreviewWindow> {
    CLIPBOARD_HOVER_PREVIEW.get_or_init(|| Mutex::new(ClipboardHoverPreviewWindow::default()))
}

/// 剪贴板悬停富媒体预览类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HoverPreviewKind {
    #[default]
    Text,
    Code,
    Image,
    FileList,
    Color,
}

/// 图片三分型高清布局类别（对齐 `main:HoverImageLayoutKind`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HoverImageLayoutKind {
    /// 小图原尺寸 1:1 居中，绝不暴力拉伸糊掉
    #[default]
    SmallNative,
    /// 常规大图高清等比 contain 缩放
    StandardContain,
    /// 超长竖图 (`H/W > 2.2`) Fit-Width Top-Crop 首屏裁切
    LongVerticalTopCrop,
}

/// 三分型图片布局求解结果（对齐 `main:HoverImageLayout`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HoverImageLayout {
    pub kind: HoverImageLayoutKind,
    pub dst_w: i32,
    pub dst_h: i32,
    pub src_crop_w: i32,
    pub src_crop_h: i32,
    pub zoom_percent: i32,
}

/// 动态图片可用最大净空间求解结果（对齐 `main:DynamicImageBoxBounds`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DynamicImageBoxBounds {
    pub max_box_w: i32,
    pub max_box_h: i32,
    pub used_narrow_fallback: bool,
}

/// 剪贴板悬停预览纯数学策略与布局求解器（0 HWND 依赖，100% 离线可测）。
pub struct ClipboardHoverPreviewPolicy;

impl ClipboardHoverPreviewPolicy {
    pub const LONG_VERTICAL_ASPECT_THRESHOLD: f64 = 2.2;
    pub const LONG_TEXT_MIN_UTF8_BYTES: usize = 120;
    pub const LONG_TEXT_MIN_LINE_BREAKS: usize = 2;
    pub const MIN_PREVIEW_W_DIP: f32 = 220.0;
    pub const TEXT_PREVIEW_W_DIP: f32 = 460.0;
    pub const TEXT_PREVIEW_MAX_H_DIP: f32 = 480.0;
    pub const FILES_PREVIEW_W_DIP: f32 = 440.0;
    pub const FILES_PREVIEW_MAX_H_DIP: f32 = 420.0;
    pub const COLOR_PREVIEW_W_DIP: f32 = 320.0;
    pub const COLOR_PREVIEW_H_DIP: f32 = 228.0;
    pub const NARROW_SIDE_FALLBACK_THRESHOLD_DIP: f32 = 320.0;
    pub const ULTRAWIDE_MAX_WIDTH_RATIO: f64 = 0.72;
    pub const MAX_VIEWPORT_HEIGHT_RATIO: f64 = 0.86;
    pub const DOCK_GAP_DIP: f32 = 10.0;
    pub const WORK_MARGIN_DIP: f32 = 8.0;

    /// 卡片内非图片区域的横向/纵向装饰开销（与 `render_clipboard_hover_preview_scene_d2d` 同步）。
    #[inline]
    pub fn image_chrome_size_px(ui_scale: f32) -> (i32, i32) {
        let s = if ui_scale > 0.25 { ui_scale } else { 1.0 };
        let pad = (14.0 * s).round() as i32;
        let img_pad = (8.0 * s).round() as i32;
        let header_h = (26.0 * s).round() as i32;
        let footer_h = (24.0 * s).round() as i32;
        let gaps = (18.0 * s).round() as i32;
        let chrome_w = (pad + img_pad) * 2;
        let chrome_h = (pad + img_pad) * 2 + header_h + footer_h + gaps;
        (chrome_w, chrome_h)
    }

    /// 按当前显示器工作区与剪贴板弹窗位置精确求解悬停图片可用最大净空间：
    /// - 横向精确吃满左右宽裕侧真实剩余净宽（绝不压住剪贴板主窗），带鱼屏温和封顶 `workW * 72%`；
    /// - 纵向吃满显示器工作区高度 86%；
    /// - 若剪贴板被拉得很宽导致两侧剩余净宽均 `< 320 DIP`，优雅降级为 `workW * 42%`。
    pub fn compute_dynamic_image_max_box(
        anchor_popup_rect: RectI,
        monitor_work_area: RectI,
        ui_scale: f32,
    ) -> DynamicImageBoxBounds {
        let s = if ui_scale > 0.25 { ui_scale } else { 1.0 };
        let work_w = monitor_work_area.width().max(320);
        let work_h = monitor_work_area.height().max(240);

        let gap_px = (Self::DOCK_GAP_DIP * s).round() as i32;
        let margin_px = (Self::WORK_MARGIN_DIP * s).round() as i32;
        let (chrome_w, chrome_h) = Self::image_chrome_size_px(s);

        let right_avail = (monitor_work_area.right - margin_px) - (anchor_popup_rect.right + gap_px);
        let left_avail = (anchor_popup_rect.left - gap_px) - (monitor_work_area.left + margin_px);
        let best_side_w = right_avail.max(left_avail);

        let narrow_threshold = (Self::NARROW_SIDE_FALLBACK_THRESHOLD_DIP * s).round() as i32;
        let min_content_w = (Self::MIN_PREVIEW_W_DIP * s).round() as i32;
        let ultrawide_win_cap = ((work_w as f64) * Self::ULTRAWIDE_MAX_WIDTH_RATIO).round() as i32;
        let max_work_content_w = (work_w - margin_px * 2 - chrome_w).max(min_content_w);

        let (max_box_w, used_narrow_fallback) = if best_side_w >= narrow_threshold {
            let chosen_win_w = best_side_w.min(ultrawide_win_cap);
            (
                (chosen_win_w - chrome_w).clamp(min_content_w, max_work_content_w),
                false,
            )
        } else {
            let fallback_content_w = ((work_w as f64) * 0.42).round() as i32 - chrome_w;
            (
                fallback_content_w.clamp(min_content_w, max_work_content_w),
                true,
            )
        };

        let desired_win_h = ((work_h as f64) * Self::MAX_VIEWPORT_HEIGHT_RATIO).round() as i32;
        let min_content_h = (180.0 * s).round() as i32;
        let max_work_content_h = (work_h - margin_px * 2 - chrome_h).max(min_content_h);
        let max_box_h = (desired_win_h - chrome_h).clamp(min_content_h, max_work_content_h);

        DynamicImageBoxBounds {
            max_box_w,
            max_box_h,
            used_narrow_fallback,
        }
    }

    /// 三分型图片布局求解器：
    /// - `img_w <= max_box_w && img_h <= max_box_h` -> `SmallNative` (1:1 不拉糊)
    /// - `(img_h / img_w > 2.2) && img_h > max_box_h` -> `LongVerticalTopCrop` (宽适配 + 顶部首屏裁切)
    /// - 其余 -> `StandardContain` (高清等比适应框内)
    pub fn solve_image_layout(
        img_w: i32,
        img_h: i32,
        max_box_w: i32,
        max_box_h: i32,
    ) -> HoverImageLayout {
        if img_w <= 0 || img_h <= 0 || max_box_w <= 0 || max_box_h <= 0 {
            return HoverImageLayout::default();
        }
        if img_w <= max_box_w && img_h <= max_box_h {
            return HoverImageLayout {
                kind: HoverImageLayoutKind::SmallNative,
                dst_w: img_w,
                dst_h: img_h,
                src_crop_w: img_w,
                src_crop_h: img_h,
                zoom_percent: 100,
            };
        }

        let aspect = (img_h as f64) / (img_w as f64);
        if aspect > Self::LONG_VERTICAL_ASPECT_THRESHOLD && img_h > max_box_h {
            let target_w = img_w.min(max_box_w);
            let scale = (target_w as f64) / (img_w as f64);
            let target_h = max_box_h;
            let crop_h = (((target_h as f64) / scale.max(0.01)).ceil() as i32).clamp(1, img_h);
            return HoverImageLayout {
                kind: HoverImageLayoutKind::LongVerticalTopCrop,
                dst_w: target_w.max(1),
                dst_h: target_h.max(1),
                src_crop_w: img_w,
                src_crop_h: crop_h,
                zoom_percent: ((scale * 100.0).round() as i32).clamp(1, 100),
            };
        }

        let scale_w = (max_box_w as f64) / (img_w as f64);
        let scale_h = (max_box_h as f64) / (img_h as f64);
        let scale = 1.0f64.min(scale_w.min(scale_h));
        HoverImageLayout {
            kind: HoverImageLayoutKind::StandardContain,
            dst_w: ((img_w as f64) * scale).round().max(1.0) as i32,
            dst_h: ((img_h as f64) * scale).round().max(1.0) as i32,
            src_crop_w: img_w,
            src_crop_h: img_h,
            zoom_percent: ((scale * 100.0).round() as i32).clamp(1, 100),
        }
    }

    /// 窗外智能停靠矩形求解器（1:1 对齐 `main`）：
    /// - **右优先**停靠剪贴板窗外右侧（`anchor_popup_rect.right + gap_px`）；
    /// - 右侧放不下且左侧可用空间更宽裕时自动翻左；
    /// - 纵向居中对齐悬停卡片中心 Y 并严密钳制在 `[work_area.top + margin, work_area.bottom - margin]`（兼容负坐标多屏）。
    pub fn compute_dock_rect(
        anchor_popup_rect: RectI,
        monitor_work_area: RectI,
        anchor_card_center_y: i32,
        preview_w: i32,
        preview_h: i32,
        gap_px: i32,
        margin_px: i32,
    ) -> RectI {
        let work_w = monitor_work_area.width().max(1);
        let work_h = monitor_work_area.height().max(1);
        let clamped_w = preview_w.max(1).min((work_w - margin_px * 2).max(1));
        let clamped_h = preview_h.max(1).min((work_h - margin_px * 2).max(1));

        let right_avail = (monitor_work_area.right - margin_px) - (anchor_popup_rect.right + gap_px);
        let left_avail = (anchor_popup_rect.left - gap_px) - (monitor_work_area.left + margin_px);

        let min_x = monitor_work_area.left + margin_px;
        let max_x = (monitor_work_area.right - margin_px - clamped_w).max(min_x);
        let mut x = if right_avail >= clamped_w || right_avail >= left_avail {
            let cand = anchor_popup_rect.right + gap_px;
            if cand + clamped_w > monitor_work_area.right - margin_px {
                monitor_work_area.right - margin_px - clamped_w
            } else {
                cand
            }
        } else {
            let cand = anchor_popup_rect.left - gap_px - clamped_w;
            if cand < min_x { min_x } else { cand }
        };
        x = x.clamp(min_x, max_x);

        let min_y = monitor_work_area.top + margin_px;
        let max_y = (monitor_work_area.bottom - margin_px - clamped_h).max(min_y);
        let y = (anchor_card_center_y - clamped_h / 2).clamp(min_y, max_y);

        RectI::from_xywh(x, y, clamped_w, clamped_h)
    }

    /// 判定某条剪贴板内容在默认悬停下是否值得弹出窗外放大预览（短词/纯色不喧宾夺主）。
    pub fn should_trigger_hover_preview_for_item(
        kind: HoverPreviewKind,
        text_utf8: &str,
        file_count: usize,
        image_width: u32,
        image_height: u32,
    ) -> bool {
        match kind {
            HoverPreviewKind::Image => {
                image_width > 0 || image_height > 0 || !text_utf8.trim().is_empty()
            }
            HoverPreviewKind::FileList => file_count >= 1,
            HoverPreviewKind::Text | HoverPreviewKind::Code => {
                if text_utf8.len() > Self::LONG_TEXT_MIN_UTF8_BYTES {
                    return true;
                }
                let mut breaks = 0usize;
                for b in text_utf8.bytes() {
                    if b == b'\n' {
                        breaks += 1;
                        if breaks >= Self::LONG_TEXT_MIN_LINE_BREAKS {
                            return true;
                        }
                    }
                }
                false
            }
            HoverPreviewKind::Color => false,
        }
    }
}

/// 剪贴板悬停预览数据载荷。
#[derive(Debug, Clone, Default)]
pub struct ClipboardHoverPreviewItem {
    pub id: u64,
    pub kind: HoverPreviewKind,
    pub title: String,
    pub content: String,
    pub color_hex: String,
    pub source_app: String,
    pub timestamp_label: String,
    pub language_hint: String,
    pub char_count: usize,
    pub line_count: usize,
    pub image_width: u32,
    pub image_height: u32,
    pub image_path: Option<String>,
    pub image_buf: Option<ImageBuf>,
    pub image_layout: Option<HoverImageLayout>,
    pub file_paths: Vec<String>,
}

impl ClipboardHoverPreviewItem {
    /// 纯 JSON 元数据解析（零磁盘解码、零主线程阻塞；大图由后台线程异步 WIC 解码）。
    pub fn from_json(val: &serde_json::Value) -> Self {
        let raw_kind = val
            .get("kind")
            .or_else(|| val.get("contentType"))
            .or_else(|| val.get("type"))
            .and_then(|v| v.as_str())
            .unwrap_or("text")
            .to_ascii_lowercase();
        let mut file_paths: Vec<String> = val
            .get("filePaths")
            .or_else(|| val.get("files"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let content = val
            .get("content")
            .or_else(|| val.get("text"))
            .or_else(|| val.get("preview"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let color_hex_raw = val
            .get("colorHex")
            .or_else(|| val.get("color"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        let kind = if raw_kind.contains("image") || raw_kind.contains("png") {
            HoverPreviewKind::Image
        } else if raw_kind.contains("color") || raw_kind.contains("colour") {
            HoverPreviewKind::Color
        } else if raw_kind.contains("file") || !file_paths.is_empty() {
            HoverPreviewKind::FileList
        } else if raw_kind.contains("code") || raw_kind.contains("html") || raw_kind.contains("json")
        {
            HoverPreviewKind::Code
        } else {
            HoverPreviewKind::Text
        };
        if kind == HoverPreviewKind::FileList && file_paths.is_empty() && !content.is_empty() {
            file_paths = content
                .lines()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
        }
        let color_hex = if !color_hex_raw.is_empty() {
            color_hex_raw
        } else if kind == HoverPreviewKind::Color {
            content.trim().to_string()
        } else {
            String::new()
        };
        let char_count = val
            .get("charCount")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or_else(|| content.chars().count());
        let line_count = val
            .get("lineCount")
            .and_then(|v| v.as_u64())
            .map(|n| n as usize)
            .unwrap_or_else(|| {
                if content.is_empty() {
                    0
                } else {
                    content.lines().count().max(1)
                }
            });
        let image_path = val
            .get("imagePath")
            .or_else(|| val.get("imageFile"))
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let image_width = val
            .get("imageWidth")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32)
            .unwrap_or(0);
        let image_height = val
            .get("imageHeight")
            .and_then(|v| v.as_u64())
            .map(|n| n as u32)
            .unwrap_or(0);

        Self {
            id: val.get("id").and_then(|v| v.as_u64()).unwrap_or(0),
            kind,
            title: val
                .get("title")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            content,
            color_hex,
            source_app: val
                .get("sourceApp")
                .or_else(|| val.get("appName"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            timestamp_label: val
                .get("timestamp")
                .or_else(|| val.get("timeLabel"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            language_hint: val
                .get("language")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
            char_count,
            line_count,
            image_width,
            image_height,
            image_path,
            image_buf: None,
            image_layout: None,
            file_paths,
        }
    }
}

/// 纯渲染场景模型：剪贴板悬停富媒体预览卡。
#[derive(Debug, Clone, Default)]
pub struct ClipboardHoverPreviewSceneModel {
    pub item: ClipboardHoverPreviewItem,
    pub scale: f32,
}

/// 剪贴板悬停富媒体预览窗 (`Tools3000_ClipboardHoverPreviewWnd`)。
#[derive(Debug, Clone, Default)]
pub struct ClipboardHoverPreviewWindow {
    pub visible: bool,
    pub item: ClipboardHoverPreviewItem,
    pub rect: RectI,
    pub anchor_popup_rect: RectI,
    pub dpi_scale: f32,
    pub hwnd_raw: usize,
}

/// 在后台线程中对超大 4K/8K 图像执行双线性降采样（缩至目标显示物理尺寸，避免把 33MB+ 原始纹理直接上传至 D2D UI 线程）。
pub(crate) fn downscale_image_buf_bilinear(src: &ImageBuf, dst_w: u32, dst_h: u32) -> ImageBuf {
    let sw = src.width();
    let sh = src.height();
    let dw = dst_w.clamp(1, sw.max(1));
    let dh = dst_h.clamp(1, sh.max(1));
    if sw == 0 || sh == 0 || (dw >= sw && dh >= sh) {
        return src.clone();
    }
    let Some(mut out) = ImageBuf::new_zeroed(dw, dh, src.format()) else {
        return src.clone();
    };
    let s_stride = src.stride();
    let d_stride = out.stride();
    let s_bytes = src.as_bytes();
    let d_bytes = out.as_bytes_mut();
    let sx_ratio = (sw as f32) / (dw as f32);
    let sy_ratio = (sh as f32) / (dh as f32);

    for dy in 0..dh {
        let fy = ((dy as f32) + 0.5) * sy_ratio - 0.5;
        let y0 = (fy.floor().max(0.0) as u32).min(sh - 1);
        let y1 = (y0 + 1).min(sh - 1);
        let wy = (fy - (y0 as f32)).clamp(0.0, 1.0);
        let wy0 = 1.0 - wy;
        let row0 = (y0 as usize) * s_stride;
        let row1 = (y1 as usize) * s_stride;
        let dst_row = (dy as usize) * d_stride;

        for dx in 0..dw {
            let fx = ((dx as f32) + 0.5) * sx_ratio - 0.5;
            let x0 = (fx.floor().max(0.0) as u32).min(sw - 1);
            let x1 = (x0 + 1).min(sw - 1);
            let wx = (fx - (x0 as f32)).clamp(0.0, 1.0);
            let wx0 = 1.0 - wx;

            let p00 = row0 + (x0 as usize) * 4;
            let p10 = row0 + (x1 as usize) * 4;
            let p01 = row1 + (x0 as usize) * 4;
            let p11 = row1 + (x1 as usize) * 4;
            let d_off = dst_row + (dx as usize) * 4;

            for c in 0..4 {
                let top = (s_bytes[p00 + c] as f32) * wx0 + (s_bytes[p10 + c] as f32) * wx;
                let bot = (s_bytes[p01 + c] as f32) * wx0 + (s_bytes[p11 + c] as f32) * wx;
                d_bytes[d_off + c] = (top * wy0 + bot * wy).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

/// 裁切源图顶部 `crop_h` 行（专供超长竖图 `LongVerticalTopCrop` 后台预裁切，避免常驻整张超长像素）。
pub(crate) fn crop_image_buf_top(src: &ImageBuf, crop_h: u32) -> ImageBuf {
    let w = src.width();
    let h = src.height();
    let target_h = crop_h.clamp(1, h.max(1));
    if target_h >= h || w == 0 || h == 0 {
        return src.clone();
    }
    let stride = src.stride();
    let bytes_needed = stride.saturating_mul(target_h as usize);
    let src_bytes = src.as_bytes();
    if bytes_needed > src_bytes.len() {
        return src.clone();
    }
    let Some(mut out) = ImageBuf::new_zeroed(w, target_h, src.format()) else {
        return src.clone();
    };
    let dst_stride = out.stride();
    let dst_bytes = out.as_bytes_mut();
    let row_copy = stride.min(dst_stride);
    for row in 0..(target_h as usize) {
        let s_off = row * stride;
        let d_off = row * dst_stride;
        dst_bytes[d_off..d_off + row_copy].copy_from_slice(&src_bytes[s_off..s_off + row_copy]);
    }
    out
}

impl ClipboardHoverPreviewWindow {
    pub const BASE_WIDTH_DIP: f32 = ClipboardHoverPreviewPolicy::TEXT_PREVIEW_W_DIP;
    pub const BASE_MAX_HEIGHT_DIP: f32 = ClipboardHoverPreviewPolicy::TEXT_PREVIEW_MAX_H_DIP;
    pub const DOCK_GAP_DIP: f32 = ClipboardHoverPreviewPolicy::DOCK_GAP_DIP;

    /// 计算悬停预览浮窗尺寸与右优先停靠矩形（兼容既有调用签名并 1:1 落实动态大图与三分型策略）。
    pub fn compute_dock_rect(
        item: &ClipboardHoverPreviewItem,
        popup_rect: RectI,
        anchor_y_px: i32,
        work_area: RectI,
        scale: f32,
    ) -> RectI {
        let s = scale.clamp(0.75, 4.0);
        let gap_px = (ClipboardHoverPreviewPolicy::DOCK_GAP_DIP * s).round() as i32;
        let margin_px = (ClipboardHoverPreviewPolicy::WORK_MARGIN_DIP * s).round() as i32;
        let max_w_work = (work_area.width() - margin_px * 2).max(220);
        let max_h_work = (work_area.height() - margin_px * 2).max(140);

        let (preview_w, preview_h) = match item.kind {
            HoverPreviewKind::Image => {
                let bounds =
                    ClipboardHoverPreviewPolicy::compute_dynamic_image_max_box(popup_rect, work_area, s);
                let (chrome_w, chrome_h) = ClipboardHoverPreviewPolicy::image_chrome_size_px(s);
                let iw = item
                    .image_width
                    .max(item.image_buf.as_ref().map_or(0, |b| b.width())) as i32;
                let ih = item
                    .image_height
                    .max(item.image_buf.as_ref().map_or(0, |b| b.height())) as i32;
                if iw > 0 && ih > 0 {
                    let layout = ClipboardHoverPreviewPolicy::solve_image_layout(
                        iw,
                        ih,
                        bounds.max_box_w,
                        bounds.max_box_h,
                    );
                    let min_win_w = (ClipboardHoverPreviewPolicy::MIN_PREVIEW_W_DIP * s).round() as i32;
                    let w = (layout.dst_w + chrome_w).max(min_win_w).min(max_w_work);
                    let h = (layout.dst_h + chrome_h)
                        .max((160.0 * s).round() as i32)
                        .min(max_h_work);
                    (w, h)
                } else {
                    (
                        (360.0 * s).round().min(max_w_work as f32) as i32,
                        (260.0 * s).round().min(max_h_work as f32) as i32,
                    )
                }
            }
            HoverPreviewKind::Color => (
                (ClipboardHoverPreviewPolicy::COLOR_PREVIEW_W_DIP * s)
                    .round()
                    .min(max_w_work as f32) as i32,
                (ClipboardHoverPreviewPolicy::COLOR_PREVIEW_H_DIP * s)
                    .round()
                    .min(max_h_work as f32) as i32,
            ),
            HoverPreviewKind::FileList => {
                let w = (ClipboardHoverPreviewPolicy::FILES_PREVIEW_W_DIP * s)
                    .round()
                    .min(max_w_work as f32) as i32;
                let rows = item.file_paths.len().clamp(1, 14) as f32;
                let h = ((96.0 + rows * 22.0) * s)
                    .clamp(
                        152.0 * s,
                        ClipboardHoverPreviewPolicy::FILES_PREVIEW_MAX_H_DIP * s,
                    )
                    .round()
                    .min(max_h_work as f32) as i32;
                (w, h)
            }
            HoverPreviewKind::Text | HoverPreviewKind::Code => {
                let w = (ClipboardHoverPreviewPolicy::TEXT_PREVIEW_W_DIP * s)
                    .round()
                    .min(max_w_work as f32) as i32;
                let chars_per_line = 52usize;
                let wrapped_lines: usize = item
                    .content
                    .lines()
                    .take(30)
                    .map(|ln| (ln.chars().count().max(1)).div_ceil(chars_per_line))
                    .sum();
                let eff_lines = wrapped_lines.max(item.line_count).clamp(3, 25) as f32;
                let h = ((96.0 + eff_lines * 18.0) * s)
                    .clamp(
                        152.0 * s,
                        ClipboardHoverPreviewPolicy::TEXT_PREVIEW_MAX_H_DIP * s,
                    )
                    .round()
                    .min(max_h_work as f32) as i32;
                (w, h)
            }
        };

        ClipboardHoverPreviewPolicy::compute_dock_rect(
            popup_rect,
            work_area,
            anchor_y_px,
            preview_w,
            preview_h,
            gap_px,
            margin_px,
        )
    }

    pub fn show_preview(
        &mut self,
        mut item: ClipboardHoverPreviewItem,
        popup_rect: RectI,
        anchor_y_px: i32,
        work_area: RectI,
    ) {
        let s = overlay_effective_scale_for_point((
            popup_rect.left + popup_rect.width() / 2,
            anchor_y_px,
        ));
        if item.kind == HoverPreviewKind::Image && item.image_layout.is_none() {
            let iw = item
                .image_width
                .max(item.image_buf.as_ref().map_or(0, |b| b.width())) as i32;
            let ih = item
                .image_height
                .max(item.image_buf.as_ref().map_or(0, |b| b.height())) as i32;
            if iw > 0 && ih > 0 {
                let bounds =
                    ClipboardHoverPreviewPolicy::compute_dynamic_image_max_box(popup_rect, work_area, s);
                item.image_layout = Some(ClipboardHoverPreviewPolicy::solve_image_layout(
                    iw,
                    ih,
                    bounds.max_box_w,
                    bounds.max_box_h,
                ));
            }
        }
        self.dpi_scale = s;
        self.anchor_popup_rect = popup_rect;
        self.rect = Self::compute_dock_rect(&item, popup_rect, anchor_y_px, work_area, s);
        self.item = item;
        self.visible = true;
        let _ = self.render_preview();
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                let _ = SetTimer(Some(hwnd), TIMER_ID_HOVER_WATCHDOG, 180, None);
            }
        }
    }

    /// 接收来自后台异步 WIC 解码线程的成片载荷；仅当请求序号仍为最新时呈现（彻底防过期覆盖）。
    pub fn show_decoded_if_current(
        &mut self,
        req_seq: u64,
        item: ClipboardHoverPreviewItem,
        popup_rect: RectI,
        anchor_y_px: i32,
        work_area: RectI,
    ) {
        if HOVER_PREVIEW_REQ_SEQ.load(Ordering::Acquire) != req_seq {
            return;
        }
        self.show_preview(item, popup_rect, anchor_y_px, work_area);
    }

    /// 入口：按短文本/纯色门禁过滤，图片走命名后台线程异步 WIC 解码防阻塞 P3 主线程。
    pub fn show_from_json(
        &mut self,
        item_json: &serde_json::Value,
        popup_rect: RectI,
        anchor_y_px: i32,
        work_area: RectI,
    ) {
        let item = ClipboardHoverPreviewItem::from_json(item_json);
        let force_show = item_json
            .get("forceShow")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let text_probe = if item.kind == HoverPreviewKind::Image {
            item.image_path.as_deref().unwrap_or("")
        } else {
            item.content.as_str()
        };
        if !force_show
            && !ClipboardHoverPreviewPolicy::should_trigger_hover_preview_for_item(
                item.kind,
                text_probe,
                item.file_paths.len(),
                item.image_width,
                item.image_height,
            )
        {
            self.hide();
            return;
        }

        let req_seq = HOVER_PREVIEW_REQ_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
        if item.kind == HoverPreviewKind::Image
            && item.image_buf.is_none()
            && let Some(path) = item.image_path.clone()
        {
            let scale = overlay_effective_scale_for_point((
                popup_rect.left + popup_rect.width() / 2,
                anchor_y_px,
            ));
            let bounds = ClipboardHoverPreviewPolicy::compute_dynamic_image_max_box(
                popup_rect,
                work_area,
                scale,
            );
            let mut async_item = item;
            let _ = std::thread::Builder::new()
                .name("t3k-hover-wic-decode".to_string())
                .spawn(move || {
                    if HOVER_PREVIEW_REQ_SEQ.load(Ordering::Acquire) != req_seq {
                        return;
                    }
                    if let Some(decoded) = crate::capture::collage_editor::decode_image_file_wic(&path)
                    {
                        if HOVER_PREVIEW_REQ_SEQ.load(Ordering::Acquire) != req_seq {
                            return;
                        }
                        let iw = decoded.width();
                        let ih = decoded.height();
                        async_item.image_width = iw;
                        async_item.image_height = ih;
                        let layout = ClipboardHoverPreviewPolicy::solve_image_layout(
                            iw as i32,
                            ih as i32,
                            bounds.max_box_w,
                            bounds.max_box_h,
                        );
                        let cropped = if layout.kind == HoverImageLayoutKind::LongVerticalTopCrop
                            && (layout.src_crop_h as u32) < ih
                        {
                            crop_image_buf_top(&decoded, layout.src_crop_h as u32)
                        } else {
                            decoded
                        };
                        let prepared = if cropped.width() > (layout.dst_w.max(1) as u32)
                            || cropped.height() > (layout.dst_h.max(1) as u32)
                        {
                            downscale_image_buf_bilinear(
                                &cropped,
                                layout.dst_w.max(1) as u32,
                                layout.dst_h.max(1) as u32,
                            )
                        } else {
                            cropped
                        };
                        async_item.image_layout = Some(layout);
                        async_item.image_buf = Some(prepared);
                    }
                    if HOVER_PREVIEW_REQ_SEQ.load(Ordering::Acquire) == req_seq {
                        crate::ipc_dispatch::push_ui_command(
                            crate::ipc_dispatch::OverlayUiCommand::ClipboardHoverPreviewReady {
                                req_seq,
                                item: Box::new(async_item),
                                popup_rect,
                                anchor_y_px,
                                work_area,
                            },
                        );
                    }
                });
            return;
        }

        self.show_preview(item, popup_rect, anchor_y_px, work_area);
    }

    pub fn to_scene_model(&self, scale: f32) -> ClipboardHoverPreviewSceneModel {
        ClipboardHoverPreviewSceneModel {
            item: self.item.clone(),
            scale: scale.max(0.75),
        }
    }

    fn render_preview(&mut self) -> Result<(), String> {
        let rect = self.rect;
        // 悬停预览：无焦点、置顶、工具窗且鼠标穿透 (click_through = true)
        let hwnd = ensure_layered_popup_window(
            &mut self.hwnd_raw,
            CLASS_CLIPBOARD_HOVER_PREVIEW,
            "Tools3000 Clipboard Preview",
            Some(hover_preview_wnd_proc),
            IDC_ARROW,
            rect,
            true,
            true,
            false,
            0,
        )?;
        let snap = OverlayThemeHub::global().snapshot();
        let bq = make_backdrop_query(rect, &snap);
        let s = overlay_effective_scale(Some(hwnd));
        let model = self.to_scene_model(s);
        let corner = (14.0 * s).round() as i32;
        present_layered_glass_d2d_window(
            "clipboard_hover_preview",
            hwnd,
            rect,
            corner.max(10),
            250,
            true,
            Some(&bq),
            |gfx, rt, palette, style, bg_ctx| {
                let w = rect.width().max(1) as f32;
                let h = rect.height().max(1) as f32;
                render_clipboard_hover_preview_scene_d2d(
                    gfx, rt, w, h, &model, palette, style, bg_ctx,
                );
            },
        )
    }

    pub fn should_watchdog_auto_hide(&self, cursor_x: i32, cursor_y: i32) -> bool {
        if !self.visible {
            return false;
        }
        let in_box = |r: RectI, pad: i32| -> bool {
            r.width() > 0
                && r.height() > 0
                && cursor_x >= r.left - pad
                && cursor_x <= r.right + pad
                && cursor_y >= r.top - pad
                && cursor_y <= r.bottom + pad
        };
        !in_box(self.rect, 16) && !in_box(self.anchor_popup_rect, 24)
    }

    pub fn hide(&mut self) {
        // 作废全部在途异步 WIC 解码并释放已驻留位图（0 常驻内存）
        HOVER_PREVIEW_REQ_SEQ.fetch_add(1, Ordering::AcqRel);
        self.item.image_buf = None;
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ID_HOVER_WATCHDOG);
            }
        }
        if self.visible {
            self.visible = false;
            hide_native_window("clipboard_hover_preview", self.hwnd_raw);
        }
    }
}

/// 解析 `#RGB` / `#RRGGBB` / `#RRGGBBAA` 十六进制色值为 `(r, g, b, a)`。
pub(crate) fn parse_hex_color_rgba(raw: &str) -> Option<(u8, u8, u8, u8)> {
    let trimmed = raw.trim().trim_start_matches('#');
    match trimmed.len() {
        3 => {
            let r = u8::from_str_radix(&trimmed[0..1], 16).ok()?;
            let g = u8::from_str_radix(&trimmed[1..2], 16).ok()?;
            let b = u8::from_str_radix(&trimmed[2..3], 16).ok()?;
            Some((r * 17, g * 17, b * 17, 255))
        }
        6 => {
            let r = u8::from_str_radix(&trimmed[0..2], 16).ok()?;
            let g = u8::from_str_radix(&trimmed[2..4], 16).ok()?;
            let b = u8::from_str_radix(&trimmed[4..6], 16).ok()?;
            Some((r, g, b, 255))
        }
        8 => {
            let r = u8::from_str_radix(&trimmed[0..2], 16).ok()?;
            let g = u8::from_str_radix(&trimmed[2..4], 16).ok()?;
            let b = u8::from_str_radix(&trimmed[4..6], 16).ok()?;
            let a = u8::from_str_radix(&trimmed[6..8], 16).ok()?;
            Some((r, g, b, a))
        }
        _ => None,
    }
}

fn rgb_to_hsl_tuple(r: u8, g: u8, b: u8) -> (u16, u8, u8) {
    let rf = (r as f32) / 255.0;
    let gf = (g as f32) / 255.0;
    let bf = (b as f32) / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let l = (max + min) * 0.5;
    let s = if delta < 1e-6 {
        0.0
    } else {
        delta / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6)
    };
    let h = if delta < 1e-6 {
        0.0
    } else if (max - rf).abs() < 1e-6 {
        60.0 * (((gf - bf) / delta).rem_euclid(6.0))
    } else if (max - gf).abs() < 1e-6 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    (
        (h.round() as u16) % 360,
        (s * 100.0).round().clamp(0.0, 100.0) as u8,
        (l * 100.0).round().clamp(0.0, 100.0) as u8,
    )
}

/// 纯 D2D 渲染剪贴板悬停富媒体预览卡（供运行时与 M4 `--snapshot-phase4` 离线快拍共用）。
#[allow(clippy::too_many_arguments)]
pub fn render_clipboard_hover_preview_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect_w: f32,
    rect_h: f32,
    model: &ClipboardHoverPreviewSceneModel,
    palette: &ThemePalette,
    style: FloatingOverlayStyle,
    bg_ctx: Option<&GlassBackdropContext>,
) {
    let s = model.scale.max(0.75);
    let container = RectF::new(0.0, 0.0, rect_w, rect_h);
    let i18n = OverlayI18n::global();
    let rtl = i18n.is_rtl();
    let item = &model.item;

    let corner = 14.0 * s;
    draw_themed_window_card_d2d(rt, container, corner, palette, style, bg_ctx, true);

    let pad = 14.0 * s;
    let header_h = 26.0 * s;
    let kind_label = match item.kind {
        HoverPreviewKind::Text => i18n.tr("文本", "Text"),
        HoverPreviewKind::Code => {
            if item.language_hint.is_empty() {
                "Code".to_string()
            } else {
                item.language_hint.clone()
            }
        }
        HoverPreviewKind::Image => i18n.tr("预览图像", "Preview Image"),
        HoverPreviewKind::FileList => i18n.tr("文件", "Files"),
        HoverPreviewKind::Color => i18n.tr("颜色", "Color"),
    };

    // Header 徽章 + 来源应用/时间戳
    let badge_raw = RectF::new(pad, pad, pad + 88.0 * s, pad + header_h);
    let badge_rect = rtl_rect(container, badge_raw, rtl);
    draw_badge_pill_d2d(
        gfx,
        rt,
        badge_rect,
        header_h * 0.5,
        &kind_label,
        palette.accent_soft_bg,
        Some(palette.accent_border),
        palette.accent_text,
        overlay_scaled_font_px(11.8),
        i18n,
    );

    let meta_right = if !item.source_app.is_empty() && !item.timestamp_label.is_empty() {
        format!("{} · {}", item.source_app, item.timestamp_label)
    } else if !item.source_app.is_empty() {
        item.source_app.clone()
    } else {
        item.timestamp_label.clone()
    };
    if !meta_right.is_empty() {
        let meta_raw = RectF::new(badge_raw.right + 8.0 * s, pad, rect_w - pad, pad + header_h);
        let meta_rect = rtl_rect(container, meta_raw, rtl);
        let meta_fg =
            resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
        if let Ok(fmt) = overlay_text_format(
            &gfx.dwrite_factory,
            None,
            overlay_scaled_font_px(11.8),
            TextWeight::Medium,
            if rtl { TextAlign::Leading } else { TextAlign::Trailing },
            TextParaAlign::Center,
            false,
            i18n,
        ) {
            draw_dwrite_text(rt, &meta_right, &fmt, meta_rect, meta_fg);
        }
    }

    let footer_h = 24.0 * s;
    let body_top = pad + header_h + 10.0 * s;
    let body_bottom = (rect_h - pad - footer_h - 8.0 * s).max(body_top + 36.0 * s);
    let body_rect = RectF::new(pad, body_top, (rect_w - pad).max(pad + 60.0), body_bottom);
    fill_rounded_rect(rt, body_rect, 10.0 * s, palette.chip_bg);
    draw_rounded_rect(rt, body_rect, 10.0 * s, 1.0, palette.chip_border);

    let body_fg = resolve_wcag_accessible_fg(palette.primary_text, palette.panel_bg, palette);
    let mut text_align = if rtl { TextAlign::Trailing } else { TextAlign::Leading };
    let mut resolved_img_layout: Option<HoverImageLayout> = item.image_layout;

    match item.kind {
        HoverPreviewKind::Image => {
            let img_pad = 8.0 * s;
            let img_box = RectF::new(
                body_rect.left + img_pad,
                body_rect.top + img_pad,
                body_rect.right - img_pad,
                body_rect.bottom - img_pad,
            );
            if let Some(ref img) = item.image_buf {
                let orig_w = item.image_width.max(img.width()).max(1) as i32;
                let orig_h = item.image_height.max(img.height()).max(1) as i32;
                let layout = resolved_img_layout.unwrap_or_else(|| {
                    ClipboardHoverPreviewPolicy::solve_image_layout(
                        orig_w,
                        orig_h,
                        img_box.width().round().max(1.0) as i32,
                        img_box.height().round().max(1.0) as i32,
                    )
                });
                resolved_img_layout = Some(layout);

                let dw = (layout.dst_w as f32).min(img_box.width()).max(1.0);
                let dh = (layout.dst_h as f32).min(img_box.height()).max(1.0);
                let dx = img_box.left + (img_box.width() - dw) * 0.5;
                let dy = if layout.kind == HoverImageLayoutKind::LongVerticalTopCrop {
                    img_box.top
                } else {
                    img_box.top + (img_box.height() - dh) * 0.5
                };
                let dst_rect = RectF::new(dx, dy, dx + dw, dy + dh);

                if layout.kind == HoverImageLayoutKind::LongVerticalTopCrop
                    && img.height() > (layout.src_crop_h.max(1) as u32)
                {
                    let cropped = crop_image_buf_top(img, layout.src_crop_h as u32);
                    draw_image_buf_d2d(rt, &cropped, dst_rect, 1.0);
                } else {
                    draw_image_buf_d2d(rt, img, dst_rect, 1.0);
                }

                match layout.kind {
                    HoverImageLayoutKind::StandardContain if layout.zoom_percent < 100 => {
                        let z_label = format!("{}%", layout.zoom_percent);
                        let pill_w = 50.0 * s;
                        let pill_h = 22.0 * s;
                        let pill_rect = RectF::new(
                            (dst_rect.right - pill_w - 6.0 * s).max(img_box.left),
                            (dst_rect.bottom - pill_h - 6.0 * s).max(img_box.top),
                            dst_rect.right - 6.0 * s,
                            dst_rect.bottom - 6.0 * s,
                        );
                        draw_badge_pill_d2d(
                            gfx,
                            rt,
                            pill_rect,
                            pill_h * 0.5,
                            &z_label,
                            ColorF::rgba(0.08, 0.09, 0.11, 0.78),
                            Some(ColorF::rgba(1.0, 1.0, 1.0, 0.22)),
                            ColorF::rgba(0.98, 0.99, 1.0, 1.0),
                            overlay_scaled_font_px(11.8),
                            i18n,
                        );
                    }
                    HoverImageLayoutKind::LongVerticalTopCrop => {
                        let fade_h = (36.0 * s).min(dst_rect.height() * 0.35);
                        let band = RectF::new(
                            dst_rect.left,
                            dst_rect.bottom - fade_h,
                            dst_rect.right,
                            dst_rect.bottom,
                        );
                        fill_rounded_rect(
                            rt,
                            band,
                            6.0 * s,
                            ColorF::rgba(0.06, 0.07, 0.10, 0.76),
                        );
                        let hint = i18n.tr(
                            "长图顶部首屏预览",
                            "Top crop of long vertical image",
                        );
                        if let Ok(fmt) = overlay_text_format(
                            &gfx.dwrite_factory,
                            None,
                            overlay_scaled_font_px(11.8),
                            TextWeight::Medium,
                            TextAlign::Center,
                            TextParaAlign::Center,
                            false,
                            i18n,
                        ) {
                            draw_dwrite_text(
                                rt,
                                &hint,
                                &fmt,
                                band,
                                ColorF::rgba(0.96, 0.97, 0.99, 0.96),
                            );
                        }
                    }
                    _ => {}
                }
            } else {
                let icon_sz = 32.0 * s;
                let cx = img_box.left + img_box.width() * 0.5;
                let cy = img_box.top + img_box.height() * 0.5 - 10.0 * s;
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    VectorIconId::ActionSnapshot,
                    RectF::new(
                        cx - icon_sz * 0.5,
                        cy - icon_sz * 0.5,
                        cx + icon_sz * 0.5,
                        cy + icon_sz * 0.5,
                    ),
                    palette.accent,
                    None,
                );
                let label = item
                    .image_path
                    .as_deref()
                    .and_then(|p| p.rsplit(['\\', '/']).next())
                    .filter(|n| !n.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| i18n.tr("剪贴板图像", "Clipboard Image"));
                if let Ok(fmt) = overlay_text_format(
                    &gfx.dwrite_factory,
                    None,
                    overlay_scaled_font_px(12.0),
                    TextWeight::Medium,
                    TextAlign::Center,
                    TextParaAlign::Near,
                    false,
                    i18n,
                ) {
                    draw_dwrite_text(
                        rt,
                        &label,
                        &fmt,
                        RectF::new(img_box.left, cy + 20.0 * s, img_box.right, img_box.bottom),
                        body_fg,
                    );
                }
            }
        }
        HoverPreviewKind::Color => {
            let swatch_pad = 10.0 * s;
            let raw_hex = if !item.color_hex.is_empty() {
                item.color_hex.as_str()
            } else {
                item.content.trim()
            };
            let (r, g, b, a) = parse_hex_color_rgba(raw_hex).unwrap_or((59, 130, 246, 255));
            let swatch_color = ColorF::rgba(
                (r as f32) / 255.0,
                (g as f32) / 255.0,
                (b as f32) / 255.0,
                (a as f32) / 255.0,
            );
            let swatch_h = (body_rect.height() * 0.48).clamp(44.0 * s, 84.0 * s);
            let swatch_rect = RectF::new(
                body_rect.left + swatch_pad,
                body_rect.top + swatch_pad,
                body_rect.right - swatch_pad,
                body_rect.top + swatch_pad + swatch_h,
            );
            fill_rounded_rect(rt, swatch_rect, 8.0 * s, swatch_color);
            draw_rounded_rect(rt, swatch_rect, 8.0 * s, 1.0, palette.chip_border);

            let (h_deg, sat_pct, lit_pct) = rgb_to_hsl_tuple(r, g, b);
            let hex_fmt = if a == 255 {
                format!("#{r:02X}{g:02X}{b:02X}")
            } else {
                format!("#{r:02X}{g:02X}{b:02X}{a:02X}")
            };
            let color_lines = format!(
                "HEX  {hex_fmt}\nRGB  rgb({r}, {g}, {b})\nHSL  hsl({h_deg}, {sat_pct}%, {lit_pct}%)"
            );
            let text_box = RectF::new(
                body_rect.left + swatch_pad,
                swatch_rect.bottom + 8.0 * s,
                body_rect.right - swatch_pad,
                body_rect.bottom - 6.0 * s,
            );
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                Some("Cascadia Code"),
                overlay_scaled_font_px(12.0),
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                draw_dwrite_text(rt, &color_lines, &fmt, text_box, body_fg);
            }
        }
        HoverPreviewKind::FileList => {
            let row_h = 22.0 * s;
            let mut y = body_rect.top + 8.0 * s;
            let fmt_row = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                overlay_scaled_font_px(12.0),
                TextWeight::Medium,
                text_align,
                TextParaAlign::Center,
                false,
                i18n,
            )
            .ok();
            for path in item.file_paths.iter().take(14) {
                if y + row_h > body_rect.bottom - 4.0 * s {
                    break;
                }
                let icon_raw = RectF::new(
                    body_rect.left + 10.0 * s,
                    y + 3.0 * s,
                    body_rect.left + 26.0 * s,
                    y + 19.0 * s,
                );
                let icon_r = rtl_rect(container, icon_raw, rtl);
                render_vector_icon_d2d(
                    gfx,
                    rt,
                    VectorIconId::ActionOpenFolder,
                    icon_r,
                    palette.accent,
                    None,
                );
                let name = path.rsplit(['\\', '/']).next().unwrap_or(path);
                let label_raw = RectF::new(
                    icon_raw.right + 8.0 * s,
                    y,
                    body_rect.right - 10.0 * s,
                    y + row_h,
                );
                let label_r = rtl_rect(container, label_raw, rtl);
                if let Some(ref fmt) = fmt_row {
                    draw_dwrite_text(rt, name, fmt, label_r, body_fg);
                }
                y += row_h;
            }
        }
        HoverPreviewKind::Text | HoverPreviewKind::Code => {
            if item.kind == HoverPreviewKind::Code {
                text_align = TextAlign::Leading;
            }
            let inner = RectF::new(
                body_rect.left + 10.0 * s,
                body_rect.top + 8.0 * s,
                body_rect.right - 10.0 * s,
                body_rect.bottom - 8.0 * s,
            );
            let mut clipped: String = item.content.chars().take(1800).collect();
            if item.content.chars().count() > 1800 {
                clipped.push_str("...");
            }
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                if item.kind == HoverPreviewKind::Code {
                    Some("Cascadia Code")
                } else {
                    None
                },
                overlay_scaled_font_px(12.0),
                TextWeight::Medium,
                text_align,
                TextParaAlign::Near,
                true,
                i18n,
            ) {
                draw_dwrite_text(rt, &clipped, &fmt, inner, body_fg);
            }
        }
    }

    // Footer 元信息栏
    let footer_text = match item.kind {
        HoverPreviewKind::FileList => {
            let count_s = item.file_paths.len().to_string();
            i18n.tr_fmt("{0} 个文件", "{0} files", &[&count_s])
        }
        HoverPreviewKind::Image => {
            if item.image_width > 0 && item.image_height > 0 {
                match resolved_img_layout {
                    Some(l) if l.kind == HoverImageLayoutKind::LongVerticalTopCrop => {
                        format!(
                            "{}×{} px · {}% · {}",
                            item.image_width,
                            item.image_height,
                            l.zoom_percent,
                            i18n.tr("长图", "Long")
                        )
                    }
                    Some(l) if l.zoom_percent < 100 => {
                        format!(
                            "{}×{} px · {}%",
                            item.image_width, item.image_height, l.zoom_percent
                        )
                    }
                    _ => format!("{}×{} px · 1:1", item.image_width, item.image_height),
                }
            } else {
                i18n.tr("预览图像", "Preview Image")
            }
        }
        HoverPreviewKind::Color => {
            if !item.color_hex.is_empty() {
                item.color_hex.clone()
            } else {
                item.content.trim().to_string()
            }
        }
        HoverPreviewKind::Text | HoverPreviewKind::Code => {
            let cc = item.char_count.to_string();
            let lc = item.line_count.to_string();
            i18n.tr_fmt("{0} 字符 · {1} 行", "{0} chars · {1} lines", &[&cc, &lc])
        }
    };
    let footer_rect = RectF::new(pad, rect_h - pad - footer_h, rect_w - pad, rect_h - pad);
    let footer_fg = resolve_wcag_accessible_fg(palette.secondary_text, palette.panel_bg, palette);
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_scaled_font_px(11.8),
        TextWeight::Medium,
        if rtl { TextAlign::Trailing } else { TextAlign::Leading },
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        let _ = measure_text_size_dip(&gfx.dwrite_factory, &footer_text, &fmt, rect_w - pad * 2.0);
        draw_dwrite_text(rt, &footer_text, &fmt, footer_rect, footer_fg);
    }
}

unsafe extern "system" fn hover_preview_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TIMER && wparam.0 == TIMER_ID_HOVER_WATCHDOG {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok()
            && let Ok(mut g) = global_clipboard_hover_preview().lock()
            && g.should_watchdog_auto_hide(pt.x, pt.y)
        {
            g.hide();
        }
        return LRESULT(0);
    }
    if msg == WM_CLOSE {
        if let Ok(mut g) = global_clipboard_hover_preview().lock() {
            g.hide();
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlays::shared_ui::overlay_theme_parts;
    use crate::visual_snapshot::render_d2d_offscreen_premul;

    #[test]
    fn dock_rect_prefers_right_and_flips_left_when_right_is_tight() {
        let work = RectI::new(0, 0, 1920, 1040);

        // 1) 居中弹窗：左右空间都够 -> 必须右优先停靠
        let popup_mid = RectI::new(600, 160, 1020, 720);
        let right_dock =
            ClipboardHoverPreviewPolicy::compute_dock_rect(popup_mid, work, 400, 460, 320, 10, 8);
        assert_eq!(right_dock.left, popup_mid.right + 10);
        assert!(right_dock.right <= work.right - 8);

        // 2) 贴右侧弹窗：右侧放不下且左侧宽裕 -> 自动翻左
        let popup_right = RectI::new(1460, 160, 1880, 720);
        let left_dock =
            ClipboardHoverPreviewPolicy::compute_dock_rect(popup_right, work, 400, 460, 320, 10, 8);
        assert_eq!(left_dock.right, popup_right.left - 10);
        assert!(left_dock.left >= work.left + 8);

        // 3) 负坐标左副屏：停靠安全钳制在工作区内
        let work_neg = RectI::new(-1920, 0, 0, 1040);
        let popup_neg = RectI::new(-1890, 200, -1450, 760);
        let neg_dock =
            ClipboardHoverPreviewPolicy::compute_dock_rect(popup_neg, work_neg, 260, 460, 300, 10, 8);
        assert!(neg_dock.left >= popup_neg.right);
        assert!(neg_dock.right <= work_neg.right - 8);
        assert!(neg_dock.top >= work_neg.top + 8);
        assert!(neg_dock.bottom <= work_neg.bottom - 8);
    }

    #[test]
    fn dynamic_image_max_box_honors_ultrawide_72pct_and_86pct_height() {
        // 3440x1440 带鱼屏，弹窗贴左，右侧有 2900px 可用 -> 触发 72% 封顶 (3440 * 0.72 = 2477)
        let ultrawide = RectI::new(0, 0, 3440, 1440);
        let popup = RectI::new(40, 100, 480, 720);
        let bounds = ClipboardHoverPreviewPolicy::compute_dynamic_image_max_box(popup, ultrawide, 1.0);
        assert!(!bounds.used_narrow_fallback);
        let (chrome_w, chrome_h) = ClipboardHoverPreviewPolicy::image_chrome_size_px(1.0);
        assert_eq!(bounds.max_box_w + chrome_w, (3440.0 * 0.72f64).round() as i32);
        assert_eq!(bounds.max_box_h + chrome_h, (1440.0 * 0.86f64).round() as i32);

        // 极宽剪贴板窗导致两侧均 < 320 DIP -> 触发窄侧降级
        let wide_popup = RectI::new(100, 80, 1780, 900);
        let work_fhd = RectI::new(0, 0, 1920, 1040);
        let narrow =
            ClipboardHoverPreviewPolicy::compute_dynamic_image_max_box(wide_popup, work_fhd, 1.0);
        assert!(narrow.used_narrow_fallback);
        assert!(narrow.max_box_w >= 220);
    }

    #[test]
    fn image_layout_solver_handles_all_three_modes() {
        // 1) SmallNative: 小图 1:1 不拉糊
        let small = ClipboardHoverPreviewPolicy::solve_image_layout(320, 240, 900, 700);
        assert_eq!(small.kind, HoverImageLayoutKind::SmallNative);
        assert_eq!((small.dst_w, small.dst_h, small.zoom_percent), (320, 240, 100));

        // 2) StandardContain: 1920x1080 大图等比缩放
        let big = ClipboardHoverPreviewPolicy::solve_image_layout(1920, 1080, 960, 800);
        assert_eq!(big.kind, HoverImageLayoutKind::StandardContain);
        assert_eq!((big.dst_w, big.dst_h, big.zoom_percent), (960, 540, 50));

        // 3) LongVerticalTopCrop: 800x4000 (aspect = 5.0 > 2.2) 宽适配 + 顶部首屏裁切
        let long = ClipboardHoverPreviewPolicy::solve_image_layout(800, 4000, 600, 750);
        assert_eq!(long.kind, HoverImageLayoutKind::LongVerticalTopCrop);
        assert_eq!((long.dst_w, long.dst_h), (600, 750));
        assert_eq!(long.zoom_percent, 75);
        assert_eq!(long.src_crop_w, 800);
        assert_eq!(long.src_crop_h, 1000);
    }

    #[test]
    fn trigger_threshold_filters_short_text_and_plain_color() {
        assert!(!ClipboardHoverPreviewPolicy::should_trigger_hover_preview_for_item(
            HoverPreviewKind::Text,
            "hello world",
            0,
            0,
            0
        ));
        assert!(ClipboardHoverPreviewPolicy::should_trigger_hover_preview_for_item(
            HoverPreviewKind::Text,
            "line1\nline2\nline3",
            0,
            0,
            0
        ));
        assert!(ClipboardHoverPreviewPolicy::should_trigger_hover_preview_for_item(
            HoverPreviewKind::Text,
            &"a".repeat(121),
            0,
            0,
            0
        ));
        assert!(!ClipboardHoverPreviewPolicy::should_trigger_hover_preview_for_item(
            HoverPreviewKind::Color,
            "#3B82F6",
            0,
            0,
            0
        ));
        assert!(ClipboardHoverPreviewPolicy::should_trigger_hover_preview_for_item(
            HoverPreviewKind::Image,
            "",
            0,
            640,
            480
        ));
        assert!(ClipboardHoverPreviewPolicy::should_trigger_hover_preview_for_item(
            HoverPreviewKind::FileList,
            "",
            1,
            0,
            0
        ));
    }

    #[test]
    fn color_kind_and_long_vertical_image_render_d2d_offscreen() {
        let gfx = SharedGraphics::new().expect("SharedGraphics::new");
        let (_, palette, style) = overlay_theme_parts();

        let color_json = serde_json::json!({
            "id": 77,
            "kind": "color",
            "colorHex": "#3B82F6",
            "text": "#3B82F6",
            "sourceApp": "Figma.exe"
        });
        let color_item = ClipboardHoverPreviewItem::from_json(&color_json);
        assert_eq!(color_item.kind, HoverPreviewKind::Color);
        assert_eq!(color_item.color_hex, "#3B82F6");

        let color_model = ClipboardHoverPreviewSceneModel {
            item: color_item,
            scale: 1.0,
        };
        let rendered_color = render_d2d_offscreen_premul(&gfx, 320, 228, |rt| {
            render_clipboard_hover_preview_scene_d2d(
                &gfx,
                rt,
                320.0,
                228.0,
                &color_model,
                &palette,
                style,
                None,
            );
        })
        .expect("color hover preview offscreen");
        assert!(rendered_color.as_bytes().iter().any(|&b| b != 0));

        // 构造一张 100x360 超长竖图测试顶部裁切与长图提示渲染
        let tall_img =
            ImageBuf::filled_bgra(100, 360, t3k_graphics::PixelFormat::Bgra8Premul, [200, 120, 40, 255])
                .expect("tall_img");
        let cropped = crop_image_buf_top(&tall_img, 120);
        assert_eq!((cropped.width(), cropped.height()), (100, 120));
        let scaled = downscale_image_buf_bilinear(&cropped, 50, 60);
        assert_eq!((scaled.width(), scaled.height()), (50, 60));
        assert_eq!(&scaled.as_bytes()[0..4], &[200, 120, 40, 255]);

        let img_model = ClipboardHoverPreviewSceneModel {
            item: ClipboardHoverPreviewItem {
                id: 88,
                kind: HoverPreviewKind::Image,
                image_width: 100,
                image_height: 360,
                image_buf: Some(cropped),
                image_layout: Some(HoverImageLayout {
                    kind: HoverImageLayoutKind::LongVerticalTopCrop,
                    dst_w: 100,
                    dst_h: 120,
                    src_crop_w: 100,
                    src_crop_h: 120,
                    zoom_percent: 100,
                }),
                ..Default::default()
            },
            scale: 1.0,
        };
        let rendered_img = render_d2d_offscreen_premul(&gfx, 240, 240, |rt| {
            render_clipboard_hover_preview_scene_d2d(
                &gfx,
                rt,
                240.0,
                240.0,
                &img_model,
                &palette,
                style,
                None,
            );
        })
        .expect("long vertical hover preview offscreen");
        assert!(rendered_img.as_bytes().iter().any(|&b| b != 0));
    }

    #[test]
    fn clipboard_hover_preview_window_uses_wda_none() {
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowDisplayAffinity, WDA_NONE};

        let _ui_guard = crate::native_win::lock_test_ui();
        let mut win = ClipboardHoverPreviewWindow::default();
        let item = ClipboardHoverPreviewItem {
            id: 1,
            kind: HoverPreviewKind::Text,
            title: "WDA".to_string(),
            content: "WDA_NONE check".to_string(),
            ..Default::default()
        };
        win.show_preview(
            item,
            RectI::new(100, 100, 420, 380),
            160,
            RectI::new(0, 0, 1920, 1040),
        );
        let mut aff = 0xFFFFu32;
        unsafe {
            GetWindowDisplayAffinity(HWND(win.hwnd_raw as *mut c_void), &mut aff)
                .expect("GetWindowDisplayAffinity(hover_preview)");
        }
        assert_eq!(aff, WDA_NONE.0);
        win.hide();
        crate::native_win::destroy_native_window("clipboard_hover_preview", &mut win.hwnd_raw);
    }
}
