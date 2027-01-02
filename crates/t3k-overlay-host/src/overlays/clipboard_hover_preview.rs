#![allow(dead_code)]
//! 剪贴板卡片窗外无焦点悬停放大预览浮窗 (`overlays/clipboard_hover_preview.rs`)。
//!
//! 1:1 对齐 `main:src/ui/ClipboardHoverPreviewWindow.h/.cpp` (#160 / #567)：
//! 1. 纯原生 Win32 分层穿透浮窗（`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`），
//!    显式拦截 `WM_MOUSEACTIVATE => MA_NOACTIVATE` 与 `WM_NCHITTEST => HTTRANSPARENT`，绝不抢焦；
//! 2. 看门狗防幽灵滞留 (#567)：仅以宿主剪贴板窗 `IsWindowVisible(host_hwnd)` + 光标位于宿主矩形内 +
//!    `GW_HWNDPREV` 未被更高 Z 序非穿透窗遮挡作为保活条件（彻底移除 `self.rect` 保活豁免），异步解码回主线程落地前复核实时光标；
//! 3. 高效高质 WIC 流水线：超长竖图先用 `IWICBitmapClipper` 仅裁切顶部首屏，再经 `IWICBitmapScaler(WICBitmapInterpolationModeFant)`
//!    高质量缩放（64 MiB 内存封顶），解码失败静默隐藏不弹占位空窗；
//! 4. 长图底缘 `ID2D1LinearGradientBrush` 平滑渐隐 + 「长图预览」胶囊；暗色主题下透明 PNG 自动铺设低对比浅灰棋盘格底托；
//! 5. 文本模式经 DirectWrite `IDWriteTextLayout::GetMetrics`（联动 `TextScaleFactor` 与 24 行上限）实测高度并施加 `PushAxisAlignedClip`
//!    杜绝正文溢出盖住底栏；图片底栏补齐 `note` 备注与 `Space 查看原图` 提示；文件清单补齐编号、`[...parent]` 与 `... 另有 N 个文件`。

#[path = "clipboard_hover_preview_render.rs"]
mod render;

#[allow(unused_imports)]
pub(crate) use render::{build_preview_text_snippet, parse_hex_color_rgba};
pub use render::render_clipboard_hover_preview_scene_d2d;

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{ImageBuf, PixelFormat, RectI};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::DirectWrite::DWRITE_TEXT_METRICS;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICBitmapSource, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand, WICRect,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, GW_HWNDPREV, GWL_EXSTYLE, GetCursorPos, GetWindow, GetWindowLongPtrW,
    GetWindowRect, HTTRANSPARENT, IDC_ARROW, IsIconic, IsWindow, IsWindowVisible, KillTimer,
    MA_NOACTIVATE, SC_CONTEXTHELP, SC_KEYMENU, SetTimer, WM_CLOSE, WM_HELP, WM_MOUSEACTIVATE,
    WM_NCHITTEST, WM_SYSCOMMAND, WM_TIMER, WS_EX_TRANSPARENT,
};
use windows::core::{Interface, PCWSTR};

use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, make_backdrop_query,
    present_layered_glass_d2d_window, to_wide_null, with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    overlay_dpi_scaled_font_px, overlay_effective_scale, overlay_effective_scale_for_point,
    overlay_text_format,
};
use crate::render::d2d::{TextAlign, TextParaAlign, TextWeight};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_CLIPBOARD_HOVER_PREVIEW: &str = "Tools3000_ClipboardHoverPreviewWnd";

const TIMER_ID_HOVER_WATCHDOG: usize = 0x30A1;
const MAX_ZORDER_OCCLUSION_SCAN: usize = 256;
const MAX_WIC_DECODE_BYTES: usize = 64 * 1024 * 1024;
const MAX_TEXT_PREVIEW_LINES: usize = 24;
const MAX_FILE_PREVIEW_ROWS: usize = 14;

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
    pub const TEXT_PREVIEW_MAX_H_DIP: f32 = 520.0;
    pub const FILES_PREVIEW_W_DIP: f32 = 460.0;
    pub const FILES_PREVIEW_MAX_H_DIP: f32 = 440.0;
    pub const COLOR_PREVIEW_W_DIP: f32 = 320.0;
    pub const COLOR_PREVIEW_H_DIP: f32 = 228.0;
    pub const NARROW_SIDE_FALLBACK_THRESHOLD_DIP: f32 = 320.0;
    pub const ULTRAWIDE_MAX_WIDTH_RATIO: f64 = 0.72;
    pub const MAX_VIEWPORT_HEIGHT_RATIO: f64 = 0.86;
    pub const DOCK_GAP_DIP: f32 = 10.0;
    pub const WORK_MARGIN_DIP: f32 = 8.0;
    pub const SHADOW_PAD_DIP: f32 = 12.0;
    pub const IMAGE_PAD_DIP: f32 = 10.0;
    pub const IMAGE_FOOTER_H_DIP: f32 = 28.0;

    /// 卡片外阴影 + 非图片区域的横向/纵向装饰开销（1:1 对齐 `main:renderImagePayloadOnMainThread`）。
    #[inline]
    pub fn image_chrome_size_px(ui_scale: f32) -> (i32, i32) {
        let s = if ui_scale > 0.25 { ui_scale } else { 1.0 };
        let shadow_pad = (Self::SHADOW_PAD_DIP * s).round() as i32;
        let pad = (Self::IMAGE_PAD_DIP * s).round() as i32;
        let footer_h = (Self::IMAGE_FOOTER_H_DIP * s).round() as i32;
        let chrome_w = (shadow_pad + pad) * 2;
        let chrome_h = (shadow_pad + pad) * 2 + footer_h;
        (chrome_w, chrome_h)
    }

    /// 看门狗保活纯逻辑裁决（对齐 `main:ClipboardHoverPreviewPolicy::shouldKeepHoverPreviewAlive`）。
    #[inline]
    pub const fn should_keep_hover_preview_alive(
        anchor_visible: bool,
        suppressed: bool,
        cursor_unoccluded_on_anchor: bool,
    ) -> bool {
        anchor_visible && !suppressed && cursor_unoccluded_on_anchor
    }

    /// 按当前显示器工作区与剪贴板弹窗位置精确求解悬停图片可用最大净空间。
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

    /// 三分型图片布局求解器。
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

    /// 窗外智能停靠矩形求解器（右优先，右侧不足时自动翻左，支持负坐标多屏）。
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

    /// 判定某条剪贴板内容在默认悬停下是否值得弹出窗外放大预览。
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

    /// 格式化单条文件预览行：`1. filename` + `[parent]`（超 42 字符保留尾部 39 字符 `[...tail]`，
    /// 1:1 对齐 `main:ClipboardHoverPreviewWindow.cpp:148-155`）。
    pub fn format_file_preview_row(index_1based: usize, full_path: &str) -> (String, String) {
        let trimmed = full_path.trim().trim_end_matches(['\\', '/']);
        let name = trimmed
            .rsplit(['\\', '/'])
            .next()
            .filter(|s| !s.is_empty())
            .unwrap_or(trimmed);
        let parent_hint = trimmed
            .rsplit_once(['\\', '/'])
            .map(|(dir, _)| {
                let dir_trimmed = dir.trim();
                if dir_trimmed.is_empty() {
                    String::new()
                } else {
                    let char_count = dir_trimmed.chars().count();
                    if char_count > 42 {
                        let tail: String = dir_trimmed
                            .chars()
                            .skip(char_count.saturating_sub(39))
                            .collect();
                        format!("[...{tail}]")
                    } else {
                        format!("[{dir_trimmed}]")
                    }
                }
            })
            .unwrap_or_default();
        (format!("{index_1based}. {name}"), parent_hint)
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
    pub note: String,
    pub file_size_bytes: u64,
    pub has_alpha: bool,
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
        let get_str = |keys: &[&str]| -> String {
            keys.iter()
                .find_map(|k| val.get(*k).and_then(|v| v.as_str()))
                .unwrap_or("")
                .to_string()
        };
        let get_u64 = |keys: &[&str]| -> u64 {
            keys.iter()
                .find_map(|k| val.get(*k).and_then(|v| v.as_u64()))
                .unwrap_or(0)
        };
        let raw_kind = get_str(&["kind", "contentType", "type"]).to_ascii_lowercase();
        let mut file_paths: Vec<String> = val
            .get("filePaths")
            .or_else(|| val.get("files"))
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default();
        let content = get_str(&["content", "text", "preview"]);
        let color_hex_raw = get_str(&["colorHex", "color"]).trim().to_string();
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
            file_paths = content.lines().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect();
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
            .unwrap_or_else(|| if content.is_empty() { 0 } else { content.lines().count().max(1) });
        let img_path_raw = get_str(&["imagePath", "imageFile"]);
        let image_path = (!img_path_raw.is_empty()).then_some(img_path_raw);

        Self {
            id: get_u64(&["id"]),
            kind,
            title: get_str(&["title"]),
            content,
            color_hex,
            source_app: get_str(&["sourceApp", "appName"]),
            timestamp_label: get_str(&["timestamp", "timeLabel"]),
            language_hint: get_str(&["language"]),
            note: get_str(&["note", "remark"]).trim().to_string(),
            file_size_bytes: get_u64(&["byteSize", "fileSize", "sizeBytes", "bytes"]),
            has_alpha: false,
            char_count,
            line_count,
            image_width: get_u64(&["imageWidth"]) as u32,
            image_height: get_u64(&["imageHeight"]) as u32,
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
    pub host_hwnd: usize,
    pub suppressed: bool,
    pub dpi_scale: f32,
    pub hwnd_raw: usize,
}

/// 采样检测 32bpp PBGRA 图像是否包含真实透明像素（决定暗色主题下是否绘制对比底托）。
pub(crate) fn detect_image_has_transparency(img: &ImageBuf) -> bool {
    let w = img.width() as usize;
    let h = img.height() as usize;
    if w == 0 || h == 0 {
        return false;
    }
    let bytes = img.as_bytes();
    let stride = img.stride();
    let step_y = (h / 32).max(1);
    let step_x = (w / 32).max(1);
    let mut y = 0usize;
    while y < h {
        let row_off = y * stride;
        let mut x = 0usize;
        while x < w {
            let off = row_off + x * 4 + 3;
            if off < bytes.len() && bytes[off] < 248 {
                return true;
            }
            x += step_x;
        }
        y += step_y;
    }
    false
}

/// 后台 WIC 高质量解码：超长图先用 `IWICBitmapClipper` 仅裁切首屏区域，再用 `WICBitmapInterpolationModeFant`
/// 高质量缩放并封顶 64 MiB，绝不把 20000px 长截图整张解码进内存（对齐 `main:ClipboardHoverPreviewWindow.cpp:200-255`）。
pub(crate) fn decode_hover_image_wic_clipped_fant(
    path: &str,
    max_box_w: i32,
    max_box_h: i32,
) -> Option<(ImageBuf, u32, u32, HoverImageLayout, bool)> {
    let trimmed = path.trim();
    if trimmed.is_empty() || max_box_w <= 0 || max_box_h <= 0 {
        return None;
    }
    let com_hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let need_uninit = com_hr.is_ok();
    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let _com_guard = ComGuard(need_uninit);

    let factory: IWICImagingFactory =
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }.ok()?;
    let path_w = to_wide_null(trimmed);
    let decoder = unsafe {
        factory.CreateDecoderFromFilename(
            PCWSTR(path_w.as_ptr()),
            None,
            windows::Win32::Foundation::GENERIC_READ,
            WICDecodeMetadataCacheOnDemand,
        )
    }
    .ok()?;
    let frame = unsafe { decoder.GetFrame(0) }.ok()?;
    let mut raw_w = 0u32;
    let mut raw_h = 0u32;
    unsafe { frame.GetSize(&mut raw_w, &mut raw_h) }.ok()?;
    if raw_w == 0 || raw_h == 0 {
        return None;
    }

    let layout = ClipboardHoverPreviewPolicy::solve_image_layout(
        raw_w as i32,
        raw_h as i32,
        max_box_w,
        max_box_h,
    );
    if layout.dst_w <= 0 || layout.dst_h <= 0 {
        return None;
    }

    let mut source: IWICBitmapSource = frame.cast().ok()?;
    if layout.kind == HoverImageLayoutKind::LongVerticalTopCrop
        && (layout.src_crop_h as u32) < raw_h
        && let Ok(clipper) = unsafe { factory.CreateBitmapClipper() }
    {
        let clip_rc = WICRect {
            X: 0,
            Y: 0,
            Width: layout.src_crop_w.max(1),
            Height: layout.src_crop_h.max(1),
        };
        if unsafe { clipper.Initialize(&source, &clip_rc) }.is_ok()
            && let Ok(src_clip) = clipper.cast::<IWICBitmapSource>()
        {
            source = src_clip;
        }
    }

    if layout.dst_w != layout.src_crop_w || layout.dst_h != layout.src_crop_h {
        let scaler = unsafe { factory.CreateBitmapScaler() }.ok()?;
        unsafe {
            scaler.Initialize(
                &source,
                layout.dst_w as u32,
                layout.dst_h as u32,
                WICBitmapInterpolationModeFant,
            )
        }
        .ok()?;
        source = scaler.cast().ok()?;
    }

    let converter = unsafe { factory.CreateFormatConverter() }.ok()?;
    unsafe {
        converter.Initialize(
            &source,
            &GUID_WICPixelFormat32bppPBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .ok()?;

    let dst_w = layout.dst_w as u32;
    let dst_h = layout.dst_h as u32;
    let stride = dst_w.checked_mul(4)?;
    let total_bytes = (stride as usize).checked_mul(dst_h as usize)?;
    if total_bytes == 0 || total_bytes > MAX_WIC_DECODE_BYTES {
        return None;
    }

    let mut img = ImageBuf::new_zeroed(dst_w, dst_h, PixelFormat::Bgra8Premul)?;
    unsafe {
        converter.CopyPixels(std::ptr::null(), stride, img.as_bytes_mut())
    }
    .ok()?;
    let has_alpha = detect_image_has_transparency(&img);
    Some((img, raw_w, raw_h, layout, has_alpha))
}

/// 在后台线程中对图像执行双线性降采样（保留供离线单测与内存位图降级复用）。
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

/// 裁切源图顶部 `crop_h` 行（专供超长竖图 `LongVerticalTopCrop` 内存预裁切）。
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

/// 检测屏幕点 `pt` 是否落在目标宿主顶层窗上且未被更高 Z 序非穿透窗口遮挡（1:1 对齐 `main:950-1007`）。
pub fn is_point_unoccluded_on_top_level_window(
    target_hwnd: HWND,
    pt: POINT,
    skip_preview_hwnd: usize,
) -> bool {
    if target_hwnd.0.is_null()
        || !unsafe { IsWindow(Some(target_hwnd)).as_bool() }
        || !unsafe { IsWindowVisible(target_hwnd).as_bool() }
    {
        return false;
    }
    let mut self_rc = RECT::default();
    if unsafe { GetWindowRect(target_hwnd, &mut self_rc) }.is_err() {
        return false;
    }
    if pt.x < self_rc.left || pt.x >= self_rc.right || pt.y < self_rc.top || pt.y >= self_rc.bottom {
        return false;
    }

    let mut scanned = 0usize;
    let mut above = unsafe { GetWindow(target_hwnd, GW_HWNDPREV) }.ok();
    while let Some(h) = above {
        if h.0.is_null() || scanned >= MAX_ZORDER_OCCLUSION_SCAN {
            break;
        }
        scanned += 1;
        if h.0 as usize != skip_preview_hwnd
            && unsafe { IsWindowVisible(h).as_bool() }
            && !unsafe { IsIconic(h).as_bool() }
        {
            let ex = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32;
            if (ex & WS_EX_TRANSPARENT.0) == 0 {
                let mut cloaked = 0u32;
                let is_cloaked = unsafe {
                    DwmGetWindowAttribute(
                        h,
                        DWMWA_CLOAKED,
                        (&mut cloaked as *mut u32).cast(),
                        size_of::<u32>() as u32,
                    )
                }
                .is_ok()
                    && cloaked != 0;
                if !is_cloaked {
                    let mut rc = RECT::default();
                    if unsafe { GetWindowRect(h, &mut rc) }.is_ok()
                        && rc.right > rc.left
                        && rc.bottom > rc.top
                        && pt.x >= rc.left
                        && pt.x < rc.right
                        && pt.y >= rc.top
                        && pt.y < rc.bottom
                    {
                        return false;
                    }
                }
            }
        }
        above = unsafe { GetWindow(h, GW_HWNDPREV) }.ok();
    }
    true
}

fn measure_wrapped_text_height_px(
    text: &str,
    is_code: bool,
    max_width_px: f32,
    dpi_scale: f32,
) -> Option<f32> {
    let font_px = overlay_dpi_scaled_font_px(if is_code { 12.5 } else { 13.0 }, dpi_scale);
    let line_h = font_px * 1.42;
    let max_h = line_h * (MAX_TEXT_PREVIEW_LINES as f32);
    let i18n = OverlayI18n::global();
    let sample = build_preview_text_snippet(text);

    with_overlay_gfx(|gfx| {
        let fmt = overlay_text_format(
            &gfx.dwrite_factory,
            if is_code { Some("Cascadia Code") } else { None },
            font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Near,
            true,
            i18n,
        )
        .ok()?;
        let wide: Vec<u16> = sample.encode_utf16().collect();
        let layout = unsafe {
            gfx.dwrite_factory
                .CreateTextLayout(&wide, &fmt, max_width_px.max(60.0), max_h)
        }
        .ok()?;
        let mut metrics = DWRITE_TEXT_METRICS::default();
        unsafe { layout.GetMetrics(&mut metrics) }.ok()?;
        let capped_lines = (metrics.lineCount as usize).clamp(1, MAX_TEXT_PREVIEW_LINES) as f32;
        Some(metrics.height.min(capped_lines * line_h).min(max_h))
    })
    .flatten()
}

fn parse_rect_value(val: Option<&serde_json::Value>) -> Option<RectI> {
    let v = val?;
    let i = |k| v.get(k).and_then(serde_json::Value::as_i64).map(|n| n as i32);
    if let (Some(l), Some(t), Some(r), Some(b)) = (i("left"), i("top"), i("right"), i("bottom"))
        && r > l && b > t
    {
        return Some(RectI::new(l, t, r, b));
    }
    if let (Some(x), Some(y), Some(w), Some(h)) = (i("x"), i("y"), i("width"), i("height"))
        && w > 0 && h > 0
    {
        return Some(RectI::from_xywh(x, y, w, h));
    }
    None
}

impl ClipboardHoverPreviewWindow {
    pub const BASE_WIDTH_DIP: f32 = ClipboardHoverPreviewPolicy::TEXT_PREVIEW_W_DIP;
    pub const BASE_MAX_HEIGHT_DIP: f32 = ClipboardHoverPreviewPolicy::TEXT_PREVIEW_MAX_H_DIP;
    pub const DOCK_GAP_DIP: f32 = ClipboardHoverPreviewPolicy::DOCK_GAP_DIP;

    /// 显式绑定宿主剪贴板窗口句柄与外框矩形（供 `ipc_dispatch.rs` 接线透传 `hostHwnd`/`hostRect`）。
    pub fn set_host_anchor(&mut self, host_hwnd: usize, host_rect: RectI) {
        self.host_hwnd = host_hwnd;
        if host_rect.is_valid() {
            self.anchor_popup_rect = host_rect;
        }
    }

    /// P1-CH-1: 剪贴板拖拽卡片或关闭弹窗期抑制悬停预览；进入抑制态时立即隐藏并作废在途 WIC 解码。
    pub fn set_suppressed(&mut self, suppressed: bool) {
        self.suppressed = suppressed;
        if suppressed {
            self.hide();
        }
    }

    /// 供 `ipc_dispatch.rs` 接入的完整 payload 入口：自动提取 `hostHwnd`/`hostRect`/`popupRect`/`workArea`/`anchorYPx`/`item`。
    pub fn show_from_payload(&mut self, payload: &serde_json::Value, fallback_work: RectI) {
        if self.suppressed {
            self.hide();
            return;
        }
        let host_hwnd = payload
            .get("hostHwnd")
            .or_else(|| payload.get("anchorHwnd"))
            .or_else(|| payload.get("popupHwnd"))
            .or_else(|| payload.get("hwnd"))
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0) as usize;
        if host_hwnd != 0 {
            self.host_hwnd = host_hwnd;
        }

        let item_val = payload.get("item").unwrap_or(payload);
        let popup_rect = parse_rect_value(payload.get("hostRect"))
            .or_else(|| parse_rect_value(payload.get("popupRect")))
            .unwrap_or_else(|| {
                RectI::from_xywh(fallback_work.left + 80, fallback_work.top + 80, 420, 560)
            });
        let work_area = parse_rect_value(payload.get("workArea")).unwrap_or(fallback_work);
        let anchor_y_px = payload
            .get("anchorYPx")
            .and_then(serde_json::Value::as_i64)
            .map(|v| v as i32)
            .unwrap_or_else(|| {
                let dip = payload
                    .get("anchorYDip")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(96.0);
                let scale = payload
                    .get("dpiScale")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(1.0)
                    .clamp(0.75, 4.0);
                popup_rect.top + (dip * scale).round() as i32
            });
        self.show_from_json(item_val, popup_rect, anchor_y_px, work_area);
    }

    /// 计算悬停预览浮窗尺寸与右优先停靠矩形（结合 `TextScaleFactor` 与 DirectWrite 真实文本测高）。
    pub fn compute_dock_rect(
        item: &ClipboardHoverPreviewItem,
        popup_rect: RectI,
        anchor_y_px: i32,
        work_area: RectI,
        scale: f32,
    ) -> RectI {
        let s = scale.clamp(0.75, 4.0);
        let ts = OverlayThemeHub::global()
            .capabilities()
            .text_scale_factor
            .clamp(1.0, 2.25);
        let gap_px = (ClipboardHoverPreviewPolicy::DOCK_GAP_DIP * s).round() as i32;
        let margin_px = (ClipboardHoverPreviewPolicy::WORK_MARGIN_DIP * s).round() as i32;
        let shadow_pad_2 = ((ClipboardHoverPreviewPolicy::SHADOW_PAD_DIP * s).round() as i32) * 2;
        let max_w_work = (work_area.width() - margin_px * 2).max(220);
        let max_h_work = (work_area.height() - margin_px * 2).max(140);

        let (preview_w, preview_h) = match item.kind {
            HoverPreviewKind::Image => {
                let bounds = ClipboardHoverPreviewPolicy::compute_dynamic_image_max_box(
                    popup_rect, work_area, s,
                );
                let (chrome_w, chrome_h) = ClipboardHoverPreviewPolicy::image_chrome_size_px(s);
                let iw = item
                    .image_width
                    .max(item.image_buf.as_ref().map_or(0, |b| b.width()))
                    as i32;
                let ih = item
                    .image_height
                    .max(item.image_buf.as_ref().map_or(0, |b| b.height()))
                    as i32;
                if iw > 0 && ih > 0 {
                    let layout = ClipboardHoverPreviewPolicy::solve_image_layout(
                        iw,
                        ih,
                        bounds.max_box_w,
                        bounds.max_box_h,
                    );
                    let min_win_w =
                        (ClipboardHoverPreviewPolicy::MIN_PREVIEW_W_DIP * s).round() as i32
                            + shadow_pad_2;
                    let w = (layout.dst_w + chrome_w).max(min_win_w).min(max_w_work);
                    let h = (layout.dst_h + chrome_h)
                        .max((136.0 * s).round() as i32 + shadow_pad_2)
                        .min(max_h_work);
                    (w, h)
                } else {
                    (
                        ((360.0 * s).round() as i32 + shadow_pad_2).min(max_w_work),
                        ((240.0 * s).round() as i32 + shadow_pad_2).min(max_h_work),
                    )
                }
            }
            HoverPreviewKind::Color => (
                ((ClipboardHoverPreviewPolicy::COLOR_PREVIEW_W_DIP * s).round() as i32
                    + shadow_pad_2)
                    .min(max_w_work),
                ((ClipboardHoverPreviewPolicy::COLOR_PREVIEW_H_DIP * s * ts.sqrt()).round() as i32
                    + shadow_pad_2)
                    .min(max_h_work),
            ),
            HoverPreviewKind::FileList => {
                let card_w = (ClipboardHoverPreviewPolicy::FILES_PREVIEW_W_DIP * s)
                    .round()
                    .min((work_area.width() as f32) * 0.60) as i32;
                let visible_rows = item.file_paths.len().clamp(1, MAX_FILE_PREVIEW_ROWS);
                let extra_more_row = usize::from(item.file_paths.len() > MAX_FILE_PREVIEW_ROWS);
                let row_h = 22.0 * s * ts.sqrt();
                let card_h = ((62.0 * s) + ((visible_rows + extra_more_row) as f32) * row_h)
                    .clamp(
                        96.0 * s,
                        ClipboardHoverPreviewPolicy::FILES_PREVIEW_MAX_H_DIP * s * ts.sqrt(),
                    )
                    .round() as i32;
                (
                    (card_w + shadow_pad_2).min(max_w_work),
                    (card_h + shadow_pad_2).min(max_h_work),
                )
            }
            HoverPreviewKind::Text | HoverPreviewKind::Code => {
                let card_w = (ClipboardHoverPreviewPolicy::TEXT_PREVIEW_W_DIP * s)
                    .round()
                    .min((work_area.width() as f32) * 0.60) as i32;
                let inner_w = (card_w as f32 - 28.0 * s).max(120.0);
                let measured_text_h = measure_wrapped_text_height_px(
                    &item.content,
                    item.kind == HoverPreviewKind::Code,
                    inner_w,
                    s,
                )
                .unwrap_or_else(|| {
                    let chars_per_line = (inner_w / (7.5 * s * ts)).floor().max(24.0) as usize;
                    let wrapped_lines: usize = item
                        .content
                        .lines()
                        .take(MAX_TEXT_PREVIEW_LINES + 4)
                        .map(|ln| (ln.chars().count().max(1)).div_ceil(chars_per_line))
                        .sum();
                    let eff_lines = wrapped_lines
                        .max(item.line_count)
                        .clamp(2, MAX_TEXT_PREVIEW_LINES) as f32;
                    eff_lines * 18.5 * s * ts
                });
                let chrome_h = 56.0 * s;
                let max_card_h =
                    (ClipboardHoverPreviewPolicy::TEXT_PREVIEW_MAX_H_DIP * s * ts.sqrt())
                        .min((work_area.height() as f32) * 0.78);
                let card_h = (chrome_h + measured_text_h + 10.0 * s)
                    .clamp(96.0 * s, max_card_h.max(96.0 * s))
                    .round() as i32;
                (
                    (card_w + shadow_pad_2).min(max_w_work),
                    (card_h + shadow_pad_2).min(max_h_work),
                )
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
        if self.suppressed {
            self.hide();
            return;
        }
        // CH-02: 图片解码失败（无像素缓冲但有文件路径）时静默不弹预览框
        if item.kind == HoverPreviewKind::Image
            && item.image_buf.is_none()
            && item.image_path.is_some()
        {
            self.hide();
            return;
        }
        let s = overlay_effective_scale_for_point((
            popup_rect.left + popup_rect.width() / 2,
            anchor_y_px,
        ));
        if item.kind == HoverPreviewKind::Image {
            if let Some(ref buf) = item.image_buf
                && !item.has_alpha
            {
                item.has_alpha = detect_image_has_transparency(buf);
            }
            if item.image_layout.is_none() {
                let iw = item
                    .image_width
                    .max(item.image_buf.as_ref().map_or(0, |b| b.width()))
                    as i32;
                let ih = item
                    .image_height
                    .max(item.image_buf.as_ref().map_or(0, |b| b.height()))
                    as i32;
                if iw > 0 && ih > 0 {
                    let bounds = ClipboardHoverPreviewPolicy::compute_dynamic_image_max_box(
                        popup_rect, work_area, s,
                    );
                    item.image_layout = Some(ClipboardHoverPreviewPolicy::solve_image_layout(
                        iw,
                        ih,
                        bounds.max_box_w,
                        bounds.max_box_h,
                    ));
                }
            }
        }
        self.dpi_scale = s;
        self.anchor_popup_rect = popup_rect;
        self.rect = Self::compute_dock_rect(&item, popup_rect, anchor_y_px, work_area, s);
        self.item = item;
        self.visible = true;
        if let Err(err) = self.render_preview() {
            t3k_logging::t3k_warn!("ClipboardHoverPreview render_preview failed: {err}");
            self.visible = false;
            return;
        }
        if self.hwnd_raw != 0 {
            let hwnd = HWND(self.hwnd_raw as *mut c_void);
            unsafe {
                let _ = SetTimer(Some(hwnd), TIMER_ID_HOVER_WATCHDOG, 140, None);
            }
        }
    }

    /// 接收来自后台异步 WIC 解码线程的成片载荷；仅当请求序号仍为最新且实时光标仍在宿主窗内时呈现（防幽灵闪现）。
    pub fn show_decoded_if_current(
        &mut self,
        req_seq: u64,
        item: ClipboardHoverPreviewItem,
        popup_rect: RectI,
        anchor_y_px: i32,
        work_area: RectI,
    ) {
        if self.suppressed {
            self.hide();
            return;
        }
        if HOVER_PREVIEW_REQ_SEQ.load(Ordering::Acquire) != req_seq {
            return;
        }
        if item.kind == HoverPreviewKind::Image && item.image_buf.is_none() {
            self.hide();
            return;
        }
        if !cfg!(test) {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                if self.host_hwnd != 0 {
                    let host = HWND(self.host_hwnd as *mut c_void);
                    if !is_point_unoccluded_on_top_level_window(host, pt, self.hwnd_raw) {
                        self.hide();
                        return;
                    }
                } else if popup_rect.is_valid() {
                    let pad = 6;
                    let inside = pt.x >= popup_rect.left - pad
                        && pt.x <= popup_rect.right + pad
                        && pt.y >= popup_rect.top - pad
                        && pt.y <= popup_rect.bottom + pad;
                    if !inside {
                        self.hide();
                        return;
                    }
                }
            }
        }
        self.show_preview(item, popup_rect, anchor_y_px, work_area);
    }

    /// 入口：按短文本/纯色门禁过滤，图片走命名后台线程异步 WIC Clip + Fant 解码防阻塞 P3 主线程。
    pub fn show_from_json(
        &mut self,
        item_json: &serde_json::Value,
        popup_rect: RectI,
        anchor_y_px: i32,
        work_area: RectI,
    ) {
        if self.suppressed {
            self.hide();
            return;
        }
        if let Some(h) = item_json
            .get("hostHwnd")
            .or_else(|| item_json.get("anchorHwnd"))
            .and_then(serde_json::Value::as_u64)
            && h != 0
        {
            self.host_hwnd = h as usize;
        }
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
                    // CH-02: 优先走 IWICBitmapClipper + WICBitmapInterpolationModeFant，防止长图爆内存
                    if let Some((prepared, orig_w, orig_h, layout, has_alpha)) =
                        decode_hover_image_wic_clipped_fant(&path, bounds.max_box_w, bounds.max_box_h)
                    {
                        if HOVER_PREVIEW_REQ_SEQ.load(Ordering::Acquire) != req_seq {
                            return;
                        }
                        if async_item.file_size_bytes == 0
                            && let Ok(meta) = std::fs::metadata(&path)
                        {
                            async_item.file_size_bytes = meta.len();
                        }
                        async_item.image_width = orig_w;
                        async_item.image_height = orig_h;
                        async_item.has_alpha = has_alpha;
                        async_item.image_layout = Some(layout);
                        async_item.image_buf = Some(prepared);
                    }
                    // 若解码失败：image_buf 为 None，回主线程后 show_decoded_if_current 会静默 hide()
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

    /// CH-01 看门狗防幽灵滞留 (#567)：严禁豁免自身穿透 `self.rect`！
    /// 仅当宿主窗可见且未被更高 Z 序非穿透窗口遮挡且光标仍在宿主矩形内时才保活。
    pub fn should_watchdog_auto_hide(&self, cursor_x: i32, cursor_y: i32) -> bool {
        if !self.visible {
            return false;
        }
        if self.suppressed {
            return true;
        }
        if self.host_hwnd != 0 {
            let host = HWND(self.host_hwnd as *mut c_void);
            let anchor_visible = unsafe {
                IsWindow(Some(host)).as_bool() && IsWindowVisible(host).as_bool()
            };
            let unoccluded = anchor_visible
                && is_point_unoccluded_on_top_level_window(
                    host,
                    POINT {
                        x: cursor_x,
                        y: cursor_y,
                    },
                    self.hwnd_raw,
                );
            return !ClipboardHoverPreviewPolicy::should_keep_hover_preview_alive(
                anchor_visible,
                self.suppressed,
                unoccluded,
            );
        }
        let r = self.anchor_popup_rect;
        if r.width() <= 0 || r.height() <= 0 {
            return true;
        }
        let pad = 6;
        let inside_host = cursor_x >= r.left - pad
            && cursor_x <= r.right + pad
            && cursor_y >= r.top - pad
            && cursor_y <= r.bottom + pad;
        !inside_host
    }

    pub fn hide(&mut self) {
        // 作废全部在途异步 WIC 解码并释放已驻留位图与 GPU 纹理缓存（0 常驻内存）
        HOVER_PREVIEW_REQ_SEQ.fetch_add(1, Ordering::AcqRel);
        self.item.image_buf = None;
        render::release_hover_preview_bitmap_cache();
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

unsafe extern "system" fn hover_preview_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        // CH-01: 强制声明无焦点激活与 100% 鼠标穿透，绝不截获点击或焦点
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(1),
        WM_TIMER if wparam.0 == TIMER_ID_HOVER_WATCHDOG => {
            let mut pt = POINT::default();
            if unsafe { GetCursorPos(&mut pt) }.is_ok()
                && let Ok(mut g) = global_clipboard_hover_preview().lock()
                && g.should_watchdog_auto_hide(pt.x, pt.y)
            {
                g.hide();
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            if let Ok(mut g) = global_clipboard_hover_preview().lock() {
                g.hide();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlays::shared_ui::overlay_theme_parts;
    use crate::render::d2d::SharedGraphics;
    use crate::visual_snapshot::render_d2d_offscreen_premul;

    #[test]
    fn dock_rect_prefers_right_and_flips_left_when_right_is_tight() {
        let work = RectI::new(0, 0, 1920, 1040);

        let popup_mid = RectI::new(600, 160, 1020, 720);
        let right_dock =
            ClipboardHoverPreviewPolicy::compute_dock_rect(popup_mid, work, 400, 460, 320, 10, 8);
        assert_eq!(right_dock.left, popup_mid.right + 10);
        assert!(right_dock.right <= work.right - 8);

        let popup_right = RectI::new(1460, 160, 1880, 720);
        let left_dock =
            ClipboardHoverPreviewPolicy::compute_dock_rect(popup_right, work, 400, 460, 320, 10, 8);
        assert_eq!(left_dock.right, popup_right.left - 10);
        assert!(left_dock.left >= work.left + 8);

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
        let ultrawide = RectI::new(0, 0, 3440, 1440);
        let popup = RectI::new(40, 100, 480, 720);
        let bounds =
            ClipboardHoverPreviewPolicy::compute_dynamic_image_max_box(popup, ultrawide, 1.0);
        assert!(!bounds.used_narrow_fallback);
        let (chrome_w, chrome_h) = ClipboardHoverPreviewPolicy::image_chrome_size_px(1.0);
        assert_eq!(bounds.max_box_w + chrome_w, (3440.0 * 0.72f64).round() as i32);
        assert_eq!(bounds.max_box_h + chrome_h, (1440.0 * 0.86f64).round() as i32);

        let wide_popup = RectI::new(100, 80, 1780, 900);
        let work_fhd = RectI::new(0, 0, 1920, 1040);
        let narrow =
            ClipboardHoverPreviewPolicy::compute_dynamic_image_max_box(wide_popup, work_fhd, 1.0);
        assert!(narrow.used_narrow_fallback);
        assert!(narrow.max_box_w >= 220);
    }

    #[test]
    fn image_layout_solver_handles_all_three_modes() {
        let small = ClipboardHoverPreviewPolicy::solve_image_layout(320, 240, 900, 700);
        assert_eq!(small.kind, HoverImageLayoutKind::SmallNative);
        assert_eq!((small.dst_w, small.dst_h, small.zoom_percent), (320, 240, 100));

        let big = ClipboardHoverPreviewPolicy::solve_image_layout(1920, 1080, 960, 800);
        assert_eq!(big.kind, HoverImageLayoutKind::StandardContain);
        assert_eq!((big.dst_w, big.dst_h, big.zoom_percent), (960, 540, 50));

        let long = ClipboardHoverPreviewPolicy::solve_image_layout(800, 4000, 600, 750);
        assert_eq!(long.kind, HoverImageLayoutKind::LongVerticalTopCrop);
        assert_eq!((long.dst_w, long.dst_h), (600, 750));
        assert_eq!(long.zoom_percent, 75);
        assert_eq!(long.src_crop_w, 800);
        assert_eq!(long.src_crop_h, 1000);
    }

    #[test]
    fn watchdog_does_not_keep_alive_on_self_rect_and_passthrough_msgs_are_enforced() {
        // CH-01 防回退 (#567)：光标仅落在穿透预览窗 self.rect 内、但已离开宿主剪贴板窗时必须自动隐藏
        let win = ClipboardHoverPreviewWindow {
            visible: true,
            rect: RectI::new(100, 100, 468, 300),
            anchor_popup_rect: RectI::new(480, 100, 900, 600),
            ..Default::default()
        };
        assert!(win.should_watchdog_auto_hide(200, 200));
        assert!(!win.should_watchdog_auto_hide(600, 300));
        assert!(win.should_watchdog_auto_hide(20, 20));

        // 穿透与无焦点消息契约
        let ma = unsafe { hover_preview_wnd_proc(HWND::default(), WM_MOUSEACTIVATE, WPARAM(0), LPARAM(0)) };
        assert_eq!(ma.0, MA_NOACTIVATE as isize);
        let ht = unsafe { hover_preview_wnd_proc(HWND::default(), WM_NCHITTEST, WPARAM(0), LPARAM(0)) };
        assert_eq!(ht.0, HTTRANSPARENT as isize);
    }

    #[test]
    fn file_row_format_alpha_detection_and_failed_image_silent_hide_work() {
        // P1-CH-2 文件行格式化：短路径保留完整父目录，超 42 字符仅截断为尾部 39 字符
        let (name, parent) =
            ClipboardHoverPreviewPolicy::format_file_preview_row(1, r"D:\Work\Specs\design.png");
        assert_eq!(name, "1. design.png");
        assert_eq!(parent, r"[D:\Work\Specs]");

        let deep_path = r"C:\Users\Developer\Projects\Enterprise\Tools3000\Assets\Design\hero.png";
        let (deep_name, deep_parent) =
            ClipboardHoverPreviewPolicy::format_file_preview_row(2, deep_path);
        assert_eq!(deep_name, "2. hero.png");
        assert!(deep_parent.starts_with("[..."));
        assert!(deep_parent.ends_with("Design]"));
        assert_eq!(deep_parent.chars().count(), 44); // "[" + "..." + 39 + "]"

        // P1-CH-2 超 24 行文本另起 "\n..."
        let thirty_lines = (1..=30)
            .map(|i| format!("line-{i}"))
            .collect::<Vec<_>>()
            .join("\n");
        let snippet = build_preview_text_snippet(&thirty_lines);
        assert!(snippet.ends_with("\n..."));

        // P1-CH-1 set_suppressed(true) 必须立即隐藏且阻断后续展示
        let mut sup_win = ClipboardHoverPreviewWindow {
            visible: true,
            ..Default::default()
        };
        sup_win.set_suppressed(true);
        assert!(!sup_win.visible);
        assert!(sup_win.suppressed);

        // CH-02 透明 PNG 检测
        let trans_img =
            ImageBuf::filled_bgra(16, 16, PixelFormat::Bgra8Premul, [0, 0, 0, 128]).expect("img");
        assert!(detect_image_has_transparency(&trans_img));
        let opaque_img =
            ImageBuf::filled_bgra(16, 16, PixelFormat::Bgra8Premul, [20, 40, 60, 255]).expect("img");
        assert!(!detect_image_has_transparency(&opaque_img));

        // CH-02 图片解码失败必须静默隐藏，绝不弹占位空窗
        let mut win = ClipboardHoverPreviewWindow::default();
        win.show_preview(
            ClipboardHoverPreviewItem {
                id: 1,
                kind: HoverPreviewKind::Image,
                image_path: Some(r"C:\nonexistent\corrupt.png".to_string()),
                image_buf: None,
                ..Default::default()
            },
            RectI::new(100, 100, 500, 600),
            200,
            RectI::new(0, 0, 1920, 1040),
        );
        assert!(!win.visible);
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

        let tall_img = ImageBuf::filled_bgra(100, 360, PixelFormat::Bgra8Premul, [200, 120, 40, 255])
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
                note: "界面验收截图".to_string(),
                file_size_bytes: 245_760,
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
        let rendered_img = render_d2d_offscreen_premul(&gfx, 360, 260, |rt| {
            render_clipboard_hover_preview_scene_d2d(
                &gfx,
                rt,
                360.0,
                260.0,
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
    fn hover_preview_item_from_json_reads_byte_size_field() {
        let item = ClipboardHoverPreviewItem::from_json(&serde_json::json!({
            "id": 99,
            "kind": "image",
            "byteSize": 5_872_025,
            "imageWidth": 3011,
            "imageHeight": 1483,
            "imagePath": "C:\\tmp\\demo.png"
        }));
        assert_eq!(item.file_size_bytes, 5_872_025);
        assert_eq!(item.image_width, 3011);
        assert_eq!(item.image_height, 1483);
    }
}
