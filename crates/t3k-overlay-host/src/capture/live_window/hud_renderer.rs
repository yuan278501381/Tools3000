//! 截图主场景、暗色蒙层开孔、8 向调节手柄、1:1 像素网格放大镜 HUD 与宽高尺寸徽章 (`hud_renderer.rs`)。
//!
//! 1:1 对照 `CaptureRenderer.cpp`、`CaptureRendererHud.cpp` 与 `CaptureRendererSizeHud.cpp`：
//! - 物理画布与选区矩形保持 1:1 物理像素坐标，而放大镜 HUD、尺寸徽章与调节手柄按当前锚点所在监视器的
//!   `effectiveUiScale` 动态缩放并安全钳制至目标监视器工作区；
//! - `27 × 13` 像素网格、`zoom = 8.0` 最近邻放大 + 细腻网格线 + 中心像素框 + 8 色彩格式
//!   (`HEX` / `RGB` / `RGBA` / `HEX_0x` / `HSL` / `HSV` / `CMYK` / `DEC`) + `C` 复制薄荷绿提示 +
//!   `CaptureHudRimTokens::for_loupe()` + `HudAvoidanceEngine::compute_selection_loupe_rect` 多屏自动翻转；
//! - `W × H` 宽高尺寸徽章支持 `px`/`dp`、可选 `(x, y)` 坐标、右侧比例微胶囊与 `SizeMenuPopup`/`AspectRatioPopup` 命中框输出。

use std::cell::RefCell;

use t3k_capture_grab::{AspectRatioPreset, HitArea};
use t3k_capture_markup::expand_canvas::build_default_checkerboard_preview;
use t3k_capture_markup::{
    BeautyShellOptions, MarkupElement, PointI, WatermarkConfig, WatermarkContext,
};
use t3k_graphics::{
    CaptureHudPalette, CaptureHudRimTokens, ColorF, CornerRadiusHelper, HudAvoidanceEngine,
    ImageBuf, MonitorWorkArea, PixelFormat, RectF, RectI, ThemePalette, draw_all_weather_white_rim,
};
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
    D2D1_BITMAP_PROPERTIES, D2D1_COMBINE_MODE_EXCLUDE, D2D1_ELLIPSE, D2D1_LAYER_OPTIONS_NONE,
    D2D1_LAYER_PARAMETERS, ID2D1Bitmap, ID2D1Geometry, ID2D1Layer, ID2D1RenderTarget,
    ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

use crate::capture::capture_overlay::InlineTextEditState;
use crate::capture::inplace_translate_flow::{
    InPlaceTranslateMode, TextReplaceSessionState, TranslateSessionState,
};
use crate::capture::live_window::hud_size::{
    SizeHudRenderContext, draw_size_hud_ex_d2d, measure_hud_text_width,
};
pub use crate::capture::live_window::hud_size::SizeHudLayout;
use crate::capture::live_window::hud_transient::strip_machine_status_prefix;
use crate::capture::live_window::popover_widgets::{
    draw_cached_dimmed_backdrop_with_hole_d2d, draw_cached_frozen_canvas_d2d,
    draw_cached_frozen_subrect_d2d,
};
use crate::capture::markup_d2d::{
    draw_active_inline_text_editor_d2d, draw_beauty_shell_gpu_preview_subrect_d2d,
    draw_markup_elements_d2d, draw_text_replace_overlay_d2d, draw_watermark_preview_d2d,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_image_buf_d2d, draw_themed_text_with_options_d2d,
    now_epoch_ms, rect_f_to_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

pub const LOUPE_GRID_X: i32 = 27;
pub const LOUPE_GRID_Y: i32 = 13;
pub const LOUPE_ZOOM: f32 = 8.0;
#[allow(dead_code)]
pub const LOUPE_BASE_W: f32 = 216.0;
#[allow(dead_code)]
pub const LOUPE_BASE_H: f32 = 186.0;
pub const LOUPE_FORMAT_COUNT: usize = 8;

/// 场景渲染输入快照（解耦锁定与 D2D 绘制）。
#[allow(dead_code)]
pub struct CaptureSceneRenderInput<'a> {
    pub bounds: RectI,
    pub sel: Option<RectI>,
    pub snap_rect: Option<RectI>,
    pub hovered_handle: HitArea,
    pub corner_radius: f32,
    pub beauty_shell: &'a BeautyShellOptions,
    pub watermark_enabled: bool,
    pub watermark_config: &'a WatermarkConfig,
    pub watermark_context: &'a WatermarkContext,
    pub frozen: Option<&'a ImageBuf>,
    pub elements: &'a [MarkupElement],
    pub selected_element_id: Option<u64>,
    pub inline_text_edit: Option<&'a InlineTextEditState>,
    pub translate_session: Option<&'a TranslateSessionState>,
    pub text_replace_session: Option<&'a TextReplaceSessionState>,
    pub cursor_pos: (i32, i32),
    pub is_rec: bool,
    pub modeless: bool,
    pub modeless_base_rect: Option<RectI>,
    pub dragging_sel: bool,
    pub is_markup_active: bool,
    pub aspect_ratio: AspectRatioPreset,
    pub size_unit_dp: bool,
    pub show_pos_in_hud: bool,
    pub show_unit_in_hud: bool,
    pub loupe_color_format: usize,
    pub loupe_toast_text: &'a str,
    pub loupe_toast_until_ms: u64,
    pub primary_toolbar_rect: RectF,
    pub secondary_toolbar_rect: RectF,
    pub cursor_monitor: MonitorWorkArea,
    pub sel_monitor: MonitorWorkArea,
}

/// 1:1 对齐 `main:CaptureRenderer.cpp:176-225` 与 `CaptureColorFormatter.h`：
/// 返回 `(tag, display_val, copy_val)` 三元组，完整保留全部标准 CSS 前缀并区分 CMYK 展示/复制文案。
pub fn format_loupe_color_entry_full(
    bgra: [u8; 4],
    format_idx: usize,
) -> (&'static str, String, String) {
    let b = bgra[0];
    let g = bgra[1];
    let r = bgra[2];
    let idx = format_idx % LOUPE_FORMAT_COUNT;
    match idx {
        0 => {
            let s = format!("#{:02X}{:02X}{:02X}", r, g, b);
            ("HEX", s.clone(), s)
        }
        1 => {
            let s = format!("rgb({}, {}, {})", r, g, b);
            ("RGB", s.clone(), s)
        }
        2 => {
            let s = format!("rgba({}, {}, {}, 1.0)", r, g, b);
            ("RGBA", s.clone(), s)
        }
        3 => {
            let s = format!("0x{:02X}{:02X}{:02X}", r, g, b);
            ("0xHEX", s.clone(), s)
        }
        4 => {
            let (h, s, l) = rgb_to_hsl(r, g, b);
            let txt = format!("hsl({}, {}%, {}%)", h, s, l);
            ("HSL", txt.clone(), txt)
        }
        5 => {
            let (h, s, v) = rgb_to_hsv(r, g, b);
            let txt = format!("hsv({}, {}%, {}%)", h, s, v);
            ("HSV", txt.clone(), txt)
        }
        6 => {
            let (c, m, y, k) = rgb_to_cmyk(r, g, b);
            (
                "CMYK",
                format!("{}%, {}%, {}%, {}%", c, m, y, k),
                format!("cmyk({}%, {}%, {}%, {}%)", c, m, y, k),
            )
        }
        _ => {
            let dec = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
            let s = dec.to_string();
            ("DEC", s.clone(), s)
        }
    }
}

/// 将屏幕像素转换为 8 种专业色值格式化标签 (`HEX` / `RGB` / `RGBA` / `HEX_0x` / `HSL` / `HSV` / `CMYK` / `DEC`)。
/// 返回 `(tag, copy_val)` 兼容旧调用方（如按 `C` 复制色值直接输出标准 CSS 字符串）。
pub fn format_loupe_color_entry(bgra: [u8; 4], format_idx: usize) -> (&'static str, String) {
    let (tag, _disp, copy_val) = format_loupe_color_entry_full(bgra, format_idx);
    (tag, copy_val)
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (i32, i32, i32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-5 {
        return (0, 0, (l * 100.0).round() as i32);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - rf).abs() < 1e-5 {
        (gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }
    } else if (max - gf).abs() < 1e-5 {
        (bf - rf) / d + 2.0
    } else {
        (rf - gf) / d + 4.0
    };
    h /= 6.0;
    (
        (h * 360.0).round() as i32 % 360,
        (s * 100.0).round() as i32,
        (l * 100.0).round() as i32,
    )
}

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (i32, i32, i32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let d = max - min;
    let s = if max < 1e-5 { 0.0 } else { d / max };
    if d < 1e-5 {
        return (0, 0, (max * 100.0).round() as i32);
    }
    let mut h = if (max - rf).abs() < 1e-5 {
        (gf - bf) / d + if gf < bf { 6.0 } else { 0.0 }
    } else if (max - gf).abs() < 1e-5 {
        (bf - rf) / d + 2.0
    } else {
        (rf - gf) / d + 4.0
    };
    h /= 6.0;
    (
        (h * 360.0).round() as i32 % 360,
        (s * 100.0).round() as i32,
        (max * 100.0).round() as i32,
    )
}

fn rgb_to_cmyk(r: u8, g: u8, b: u8) -> (i32, i32, i32, i32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let k = 1.0 - rf.max(gf).max(bf);
    if k >= 0.9999 {
        return (0, 0, 0, 100);
    }
    let denom = 1.0 - k;
    let c = ((1.0 - rf - k) / denom * 100.0).round() as i32;
    let m = ((1.0 - gf - k) / denom * 100.0).round() as i32;
    let y = ((1.0 - bf - k) / denom * 100.0).round() as i32;
    (c.clamp(0, 100), m.clamp(0, 100), y.clamp(0, 100), (k * 100.0).round() as i32)
}

/// 从冻屏底图采样物理像素坐标处的 BGRA8 像素值（支持纯 GPU 零拷贝首帧 0.03ms 微型采样，严格 clamp 杜绝假色）。
pub fn sample_frozen_pixel_bgra(frozen: Option<&ImageBuf>, bounds: RectI, pt: (i32, i32)) -> [u8; 4] {
    let Some(img) = frozen else {
        if let Some(gpu_px) =
            crate::capture::live_window::gpu_freeze::sample_pixel_from_gpu(bounds, pt)
        {
            return gpu_px;
        }
        return [32, 36, 44, 255];
    };
    let w = img.width() as i32;
    let h = img.height() as i32;
    if w <= 0 || h <= 0 {
        return [32, 36, 44, 255];
    }
    let lx = (pt.0 - bounds.left).clamp(0, w - 1);
    let ly = (pt.1 - bounds.top).clamp(0, h - 1);
    let row = img.row(ly as u32);
    let off = (lx as usize) * 4;
    if off + 4 <= row.len() {
        [row[off], row[off + 1], row[off + 2], row[off + 3]]
    } else {
        [32, 36, 44, 255]
    }
}

/// 预计算当帧取色放大镜 (Loupe HUD) 的物理屏幕坐标外框（统一缩放钳制 `[1.0, 5.0]`，供 SizeHUD 渲染前避让与 `draw_loupe_hud` 共用）。
pub fn compute_loupe_rect(cursor_pos: (i32, i32), cursor_monitor: MonitorWorkArea) -> RectF {
    let scale = cursor_monitor.dpi_scale.clamp(1.0, 5.0);
    let loupe_w = (LOUPE_GRID_X as f32) * LOUPE_ZOOM * scale;
    let loupe_h = (LOUPE_GRID_Y as f32) * LOUPE_ZOOM * scale + 82.0 * scale;
    let host = cursor_monitor.bounds;
    let mut rect = HudAvoidanceEngine::compute_selection_loupe_rect(
        cursor_pos.0 as f32,
        cursor_pos.1 as f32,
        host,
        scale,
    );
    let clamp_margin = 8.0 * scale;
    if host.is_valid() {
        if host.width() > loupe_w + clamp_margin * 2.0 {
            let clamped_l = rect
                .left
                .clamp(host.left + clamp_margin, host.right - loupe_w - clamp_margin);
            rect.left = clamped_l;
            rect.right = clamped_l + loupe_w;
        }
        if host.height() > loupe_h + clamp_margin * 2.0 {
            let clamped_t = rect
                .top
                .clamp(host.top + clamp_margin, host.bottom - loupe_h - clamp_margin);
            rect.top = clamped_t;
            rect.bottom = clamped_t + loupe_h;
        }
    }
    rect
}

/// 会话级 Loupe HUD GPU 缓存（复用 `ID2D1Layer`、预烘焙像素网格位图与 11 支热画刷，消灭每帧 COM 分配）。
#[derive(Default)]
struct LoupeRenderCache {
    rt_key: usize,
    scale_bucket: i32,
    clip_layer: Option<ID2D1Layer>,
    grid_bitmap: Option<ID2D1Bitmap>,
    shadow_outer: Option<ID2D1SolidColorBrush>,
    shadow_inner: Option<ID2D1SolidColorBrush>,
    black: Option<ID2D1SolidColorBrush>,
    info_bg: Option<ID2D1SolidColorBrush>,
    seam: Option<ID2D1SolidColorBrush>,
    swatch_border: Option<ID2D1SolidColorBrush>,
    tag_bg: Option<ID2D1SolidColorBrush>,
    tag_border: Option<ID2D1SolidColorBrush>,
    keycap_bg: Option<ID2D1SolidColorBrush>,
    mint_bg: Option<ID2D1SolidColorBrush>,
    mint_border: Option<ID2D1SolidColorBrush>,
}

thread_local! {
    static LOUPE_RENDER_CACHE: RefCell<LoupeRenderCache> = RefCell::new(LoupeRenderCache::default());
}

/// 清理会话级 Loupe GPU 缓存（在覆盖层窗口销毁或设备重建时调用）。
pub fn clear_loupe_render_cache() {
    LOUPE_RENDER_CACHE.with(|cell| {
        *cell.borrow_mut() = LoupeRenderCache::default();
    });
}

fn ensure_loupe_cache_for_rt(cache: &mut LoupeRenderCache, rt: &ID2D1RenderTarget, scale: f32) {
    let rt_key = rt.as_raw() as usize;
    let scale_bucket = (scale * 100.0).round() as i32;
    if cache.rt_key != rt_key {
        *cache = LoupeRenderCache {
            rt_key,
            scale_bucket,
            clip_layer: unsafe { rt.CreateLayer(None) }.ok(),
            grid_bitmap: None,
            shadow_outer: unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.08)), None)
            }
            .ok(),
            shadow_inner: unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.14)), None)
            }
            .ok(),
            black: unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 1.0)), None)
            }
            .ok(),
            info_bg: unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::LOUPE_INFO_BG), None)
            }
            .ok(),
            seam: unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.16)), None)
            }
            .ok(),
            swatch_border: unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.42)), None)
            }
            .ok(),
            tag_bg: unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.14)), None)
            }
            .ok(),
            tag_border: unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.28)), None)
            }
            .ok(),
            keycap_bg: unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::LOUPE_KEYCAP_BG), None)
            }
            .ok(),
            mint_bg: unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::MINT_TOAST_BG), None)
            }
            .ok(),
            mint_border: unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::MINT_TOAST_BORDER), None)
            }
            .ok(),
        };
    }
    if cache.clip_layer.is_none() {
        cache.clip_layer = unsafe { rt.CreateLayer(None) }.ok();
    }
    if cache.grid_bitmap.is_none() || cache.scale_bucket != scale_bucket {
        cache.scale_bucket = scale_bucket;
        cache.grid_bitmap = build_baked_loupe_grid_bitmap(rt, scale);
    }
}

/// 一次性预烘焙 `27 × 13` 像素网格线 + 中心紫晶导光带 + 双层中心框纹理（1 次 `DrawBitmap` 替代每帧 48 次矢量绘制）。
fn build_baked_loupe_grid_bitmap(rt: &ID2D1RenderTarget, scale: f32) -> Option<ID2D1Bitmap> {
    let w = ((LOUPE_GRID_X as f32) * LOUPE_ZOOM * scale).round().max(27.0) as u32;
    let h = ((LOUPE_GRID_Y as f32) * LOUPE_ZOOM * scale).round().max(13.0) as u32;
    let mut buf = vec![0u8; (w * h * 4) as usize];

    let blend_px = |buf: &mut [u8], x: i32, y: i32, col: ColorF| {
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 || col.a <= 0.001 {
            return;
        }
        let o = ((y as u32 * w + x as u32) * 4) as usize;
        let sa = col.a.clamp(0.0, 1.0);
        let sr = (col.r.clamp(0.0, 1.0) * sa * 255.0).round();
        let sg = (col.g.clamp(0.0, 1.0) * sa * 255.0).round();
        let sb = (col.b.clamp(0.0, 1.0) * sa * 255.0).round();
        let inv = 1.0 - sa;
        buf[o] = (sb + buf[o] as f32 * inv).round().clamp(0.0, 255.0) as u8;
        buf[o + 1] = (sg + buf[o + 1] as f32 * inv).round().clamp(0.0, 255.0) as u8;
        buf[o + 2] = (sr + buf[o + 2] as f32 * inv).round().clamp(0.0, 255.0) as u8;
        buf[o + 3] = ((sa * 255.0) + buf[o + 3] as f32 * inv)
            .round()
            .clamp(0.0, 255.0) as u8;
    };

    let cell_w = (w as f32) / (LOUPE_GRID_X as f32);
    let cell_h = (h as f32) / (LOUPE_GRID_Y as f32);

    // 1. 细腻半透明像素网格线 (0.76, 0.80, 0.86, 0.24)
    let grid_col = ColorF::rgba(0.76, 0.80, 0.86, 0.24);
    for gx in 0..=LOUPE_GRID_X {
        let px = ((gx as f32) * cell_w).round().min((w - 1) as f32) as i32;
        for py in 0..h as i32 {
            blend_px(&mut buf, px, py, grid_col);
        }
    }
    for gy in 0..=LOUPE_GRID_Y {
        let py = ((gy as f32) * cell_h).round().min((h - 1) as f32) as i32;
        for px in 0..w as i32 {
            blend_px(&mut buf, px, py, grid_col);
        }
    }

    // 2. 中心紫晶导光带（十字 4 段，避开中心单像素格）
    let cx0 = ((LOUPE_GRID_X / 2) as f32 * cell_w).round() as i32;
    let cx1 = (((LOUPE_GRID_X / 2) + 1) as f32 * cell_w).round() as i32;
    let cy0 = ((LOUPE_GRID_Y / 2) as f32 * cell_h).round() as i32;
    let cy1 = (((LOUPE_GRID_Y / 2) + 1) as f32 * cell_h).round() as i32;
    let band_col = CaptureHudPalette::LOUPE_CROSSHAIR_BAND;
    for py in cy0..cy1 {
        for px in 0..cx0 {
            blend_px(&mut buf, px, py, band_col);
        }
        for px in cx1..w as i32 {
            blend_px(&mut buf, px, py, band_col);
        }
    }
    for px in cx0..cx1 {
        for py in 0..cy0 {
            blend_px(&mut buf, px, py, band_col);
        }
        for py in cy1..h as i32 {
            blend_px(&mut buf, px, py, band_col);
        }
    }

    // 3. 双层中心像素框（外黑 2px + 内白 1px）
    let stroke_rect = |buf: &mut [u8], l: i32, t: i32, r: i32, b: i32, col: ColorF| {
        for x in l..=r {
            blend_px(buf, x, t, col);
            blend_px(buf, x, b, col);
        }
        for y in t..=b {
            blend_px(buf, l, y, col);
            blend_px(buf, r, y, col);
        }
    };
    stroke_rect(&mut buf, cx0 - 1, cy0 - 1, cx1 + 1, cy1 + 1, ColorF::rgba(0.0, 0.0, 0.0, 1.0));
    stroke_rect(&mut buf, cx0, cy0, cx1, cy1, ColorF::rgba(0.0, 0.0, 0.0, 1.0));
    stroke_rect(&mut buf, cx0, cy0, cx1, cy1, ColorF::WHITE);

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
            Some(buf.as_ptr().cast()),
            w * 4,
            &props,
        )
    }
    .ok()
}

/// 渲染主场景（冻屏底图、暗色蒙层 4 矩形开孔、智能元素吸附、双层选区框与 8 向手柄、标注与翻译预览）。
pub fn draw_capture_backdrop_and_selection(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    palette: &ThemePalette,
) {
    let w = input.bounds.width().max(1) as f32;
    let h = input.bounds.height().max(1) as f32;
    let opaque_frozen_fast = !input.modeless && !input.is_rec && input.frozen.is_some();
    if !opaque_frozen_fast {
        unsafe {
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
    }

    if !input.modeless {
        let dim_a = if input.is_rec { 0.24 } else { 0.50 };
        let (hole_opt, hole_rad) = if let Some(s) = input.sel {
            let lx = (s.left - input.bounds.left) as f32;
            let ty = (s.top - input.bounds.top) as f32;
            let rx = (s.right - input.bounds.left) as f32;
            let by = (s.bottom - input.bounds.top) as f32;
            let sel_scale = input.sel_monitor.dpi_scale.clamp(1.0, 5.0);
            let hr = if !input.is_rec && input.corner_radius > 0.5 {
                (input.corner_radius * sel_scale)
                    .clamp(0.0, (rx - lx).min(by - ty) * 0.48)
            } else {
                0.0
            };
            (Some(RectF::new(lx, ty, rx, by)), hr)
        } else if let Some(sr) = input.snap_rect
            && !input.dragging_sel
        {
            (
                Some(RectF::new(
                    (sr.left - input.bounds.left) as f32,
                    (sr.top - input.bounds.top) as f32,
                    (sr.right - input.bounds.left) as f32,
                    (sr.bottom - input.bounds.top) as f32,
                )),
                0.0,
            )
        } else {
            (None, 0.0)
        };

        let drew_prebaked = input.frozen.is_some_and(|img| {
            draw_cached_dimmed_backdrop_with_hole_d2d(
                gfx, rt, img, w, h, hole_opt, hole_rad, dim_a, None,
            )
        });
        if !drew_prebaked {
            if let Some(img) = input.frozen {
                draw_cached_frozen_canvas_d2d(rt, img, RectF::new(0.0, 0.0, w, h));
            }
            if let Ok(dim_br) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, dim_a)), None)
            } {
                if let Some(hole) = hole_opt {
                    let mut drew_rounded_hole = false;
                    if hole_rad > 0.5
                        && let Ok(hole_geo) = unsafe {
                            gfx.d2d_factory
                                .CreateRoundedRectangleGeometry(&rounded_rect(rect_f_to_d2d(hole), hole_rad))
                        }
                        && let Ok(full_geo) = unsafe {
                            gfx.d2d_factory
                                .CreateRectangleGeometry(&rect_f(0.0, 0.0, w, h))
                        }
                        && let Ok(path) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
                        && let Ok(sink) = unsafe { path.Open() }
                    {
                        let ok = unsafe {
                            full_geo
                                .CombineWithGeometry(
                                    &hole_geo,
                                    D2D1_COMBINE_MODE_EXCLUDE,
                                    None,
                                    0.25,
                                    &sink,
                                )
                                .is_ok()
                                && sink.Close().is_ok()
                        };
                        if ok {
                            unsafe {
                                rt.FillGeometry(&path, &dim_br, None);
                            }
                            drew_rounded_hole = true;
                        }
                    }
                    if !drew_rounded_hole {
                        unsafe {
                            rt.FillRectangle(&rect_f(0.0, 0.0, w, hole.top.max(0.0)), &dim_br);
                            rt.FillRectangle(&rect_f(0.0, hole.bottom.min(h), w, h), &dim_br);
                            rt.FillRectangle(&rect_f(0.0, hole.top, hole.left.max(0.0), hole.bottom), &dim_br);
                            rt.FillRectangle(&rect_f(hole.right.min(w), hole.top, w, hole.bottom), &dim_br);
                        }
                    }
                } else {
                    unsafe {
                        rt.FillRectangle(&rect_f(0.0, 0.0, w, h), &dim_br);
                    }
                }
            }
        }
    }

    // 悬停元素吸附高亮框（微晶蓝柔光 + 内白框）
    if input.sel.is_none()
        && !input.dragging_sel
        && let Some(sr) = input.snap_rect
    {
        let r = rect_f(
            (sr.left - input.bounds.left) as f32,
            (sr.top - input.bounds.top) as f32,
            (sr.right - input.bounds.left) as f32,
            (sr.bottom - input.bounds.top) as f32,
        );
        let snap_col = if input.is_rec {
            CaptureHudPalette::RECORD_CORAL_PRIMARY
        } else {
            palette.accent
        };
        if let Ok(halo) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(snap_col.with_alpha(0.28)), None)
        } && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(snap_col), None) }
        {
            let rr = rounded_rect(r, 4.0);
            unsafe {
                rt.DrawRoundedRectangle(&rr, &halo, 5.0, None);
                rt.DrawRoundedRectangle(&rr, &br, 2.0, None);
            }
        }
    }

    // 已锁定选区：美壳预览、原位翻译回填、全矢量标注 (`markup_d2d`)、水印与双层选区框 + 8 手柄
    if let Some(s) = input.sel {
        let lx = (s.left - input.bounds.left) as f32;
        let ty = (s.top - input.bounds.top) as f32;
        let rx = (s.right - input.bounds.left) as f32;
        let by = (s.bottom - input.bounds.top) as f32;
        let sel_local_f = RectF::new(lx, ty, rx, by);

        let mut checker_preview: Option<ImageBuf> = None;
        if input.modeless && let Some(img) = input.frozen {
            let base_rc = input.modeless_base_rect.unwrap_or(s);
            let preview_opt = if s != base_rc {
                build_default_checkerboard_preview(
                    img,
                    PointI::new(base_rc.left, base_rc.top),
                    s,
                    palette.is_dark,
                )
            } else {
                None
            };
            if let Some(prev) = preview_opt {
                draw_image_buf_d2d(rt, &prev, sel_local_f, 1.0);
                checker_preview = Some(prev);
            } else {
                draw_image_buf_d2d(rt, img, sel_local_f, 1.0);
            }
        }

        if input.beauty_shell.enabled && !input.is_rec {
            // 零每帧 CPU crop_image_buf & 零纹理重传：直接复用已上传 GPU `CAPTURE_FROZEN_BITMAP`！
            let sel_scale = input.sel_monitor.dpi_scale.clamp(1.0, 5.0);
            let bg_and_roi = input.frozen.map(|fc| {
                let rel = RectI::new(
                    s.left - input.bounds.left,
                    s.top - input.bounds.top,
                    s.right - input.bounds.left,
                    s.bottom - input.bounds.top,
                );
                (fc, rel)
            });
            draw_beauty_shell_gpu_preview_subrect_d2d(
                gfx,
                rt,
                sel_local_f,
                input.beauty_shell,
                sel_scale,
                bg_and_roi,
                0.50,
                |target_rt| {
                    if let Some(fc) = input.frozen {
                        draw_cached_frozen_subrect_d2d(
                            target_rt,
                            fc,
                            sel_local_f,
                            sel_local_f,
                            true,
                        );
                    }
                },
            );
        }

        // 原位翻译图层覆盖（Translated / Bilingual 模式）
        if let Some(tr_state) = input.translate_session {
            let overlay_img = match tr_state.mode {
                InPlaceTranslateMode::Source => None,
                InPlaceTranslateMode::Translated => tr_state.rendered_translated.as_ref(),
                InPlaceTranslateMode::Bilingual => tr_state
                    .rendered_bilingual
                    .as_ref()
                    .or(tr_state.rendered_translated.as_ref()),
            };
            if let Some(img) = overlay_img {
                draw_image_buf_d2d(rt, img, sel_local_f, 1.0);
            }
        }

        // 委托 M3 `markup_d2d` 绘制全部矢量标注图元与选中控制点（对齐 frozen_bg 局部坐标，防止 Mosaic/Blur/Inpaint 越界错位）
        let (shift_x, shift_y, elem_origin, eff_frozen_bg) = if input.modeless {
            (
                -s.left,
                -s.top,
                ((s.left - input.bounds.left) as f32, (s.top - input.bounds.top) as f32),
                checker_preview.as_ref().or(input.frozen),
            )
        } else {
            (
                -input.bounds.left,
                -input.bounds.top,
                (0.0, 0.0),
                input.frozen,
            )
        };
        let editing_text_id = input.inline_text_edit.map(|ie| ie.element_id);
        let shifted_elements: Vec<MarkupElement> = input
            .elements
            .iter()
            .map(|e| {
                let mut copy = e.clone();
                copy.translate(shift_x, shift_y);
                copy
            })
            .collect();
        // 正在原地编辑的文本框由 draw_active_inline_text_editor_d2d 单源绘制，防止常规渲染双重叠画重影
        let visible_elements: Vec<MarkupElement> = shifted_elements
            .iter()
            .filter(|e| Some(e.id) != editing_text_id)
            .cloned()
            .collect();
        draw_markup_elements_d2d(
            gfx,
            rt,
            elem_origin,
            &visible_elements,
            input.selected_element_id,
            eff_frozen_bg,
        );

        // 实时内联文本编辑框预览
        if let Some(inline) = input.inline_text_edit
            && let Some(elem) = shifted_elements.iter().find(|e| e.id == inline.element_id)
        {
            let blink_on = ((now_epoch_ms().saturating_sub(inline.blink_start_ms) / 530) % 2) == 0;
            draw_active_inline_text_editor_d2d(
                gfx,
                rt,
                elem_origin,
                elem,
                inline.caret_pos,
                inline.sel_range,
                blink_on,
            );
        }

        // 文字无痕替换叠层预览
        if let Some(tr_rep) = input.text_replace_session {
            let origin_offset = (-(input.bounds.left as f32), -(input.bounds.top as f32));
            let blink_on = (now_epoch_ms() / 530).is_multiple_of(2);
            draw_text_replace_overlay_d2d(
                gfx,
                rt,
                origin_offset,
                tr_rep,
                tr_rep.draft_text.chars().count(),
                blink_on,
            );
        }

        if input.watermark_enabled && !input.is_rec {
            draw_watermark_preview_d2d(
                gfx,
                rt,
                sel_local_f,
                input.watermark_config,
                input.watermark_context,
            );
        }

        // 选区双层微晶边界线
        let sel_scale = input.sel_monitor.dpi_scale.clamp(1.0, 5.0);
        let rad = (input.corner_radius * sel_scale).clamp(0.0, (rx - lx).min(by - ty) * 0.48);
        let box_rc = rect_f(lx, ty, rx, by);
        if input.is_rec {
            if let Ok(br) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::RECORD_CORAL_PRIMARY), None)
            } {
                unsafe {
                    rt.DrawRoundedRectangle(&rounded_rect(box_rc, rad), &br, 2.2, None);
                }
            }
        } else {
            if let Ok(halo) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::SELECTION_SOFT_HALO), None)
            } {
                unsafe {
                    rt.DrawRoundedRectangle(
                        &rounded_rect(rect_f(lx - 1.5, ty - 1.5, rx + 1.5, by + 1.5), rad + 1.5),
                        &halo,
                        3.0,
                        None,
                    );
                }
            }
            if let Ok(outer) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::SELECTION_OUTER_FRAME), None)
            } {
                unsafe {
                    rt.DrawRoundedRectangle(
                        &rounded_rect(rect_f(lx - 0.5, ty - 0.5, rx + 0.5, by + 0.5), rad + 0.5),
                        &outer,
                        1.0,
                        None,
                    );
                }
            }
            if let Ok(inner) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::SELECTION_INNER_FRAME), None)
            } {
                unsafe {
                    rt.DrawRoundedRectangle(&rounded_rect(box_rc, rad), &inner, 1.25, None);
                }
            }
        }

        // 8 向圆形珍珠白手柄（1:1 对照 main:CaptureRenderer.cpp：圆角 > 2*scale 隐 4 角点）+ 内角 Figma 圆角手柄
        let cur_local = (
            (input.cursor_pos.0 - input.bounds.left) as f32,
            (input.cursor_pos.1 - input.bounds.top) as f32,
        );
        draw_8_selection_handles(
            rt,
            lx,
            ty,
            rx,
            by,
            sel_scale,
            rad,
            input.hovered_handle,
            cur_local,
            !input.is_markup_active && !input.dragging_sel,
        );
        if !input.is_rec && !input.is_markup_active && !input.dragging_sel {
            draw_corner_radius_handle_visual(
                gfx,
                rt,
                sel_local_f,
                rad,
                input.corner_radius,
                sel_scale,
                cur_local,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_8_selection_handles(
    rt: &ID2D1RenderTarget,
    lx: f32,
    ty: f32,
    rx: f32,
    by: f32,
    scale: f32,
    effective_radius: f32,
    hovered_handle: HitArea,
    cursor_local: (f32, f32),
    allow_hover: bool,
) {
    let mx = (lx + rx) * 0.5;
    let my = (ty + by) * 0.5;
    let handles = [
        (HitArea::LT, lx, ty, true),
        (HitArea::T, mx, ty, false),
        (HitArea::RT, rx, ty, true),
        (HitArea::R, rx, my, false),
        (HitArea::RB, rx, by, true),
        (HitArea::B, mx, by, false),
        (HitArea::LB, lx, by, true),
        (HitArea::L, lx, my, false),
    ];

    let Ok(shadow_br) =
        (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::HANDLE_SHADOW), None) })
    else {
        return;
    };
    let Ok(fill_br) =
        (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::HANDLE_FILL), None) })
    else {
        return;
    };
    let Ok(border_br) =
        (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::HANDLE_BORDER), None) })
    else {
        return;
    };
    let Ok(hover_br) = (unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::HANDLE_BORDER_HOVER), None)
    }) else {
        return;
    };

    let hide_corner_dots = effective_radius > 2.0 * scale;
    let base_dot_r = 3.5 * scale;
    let hover_dot_r = 4.3 * scale;
    let hover_hit_r = 9.0 * scale;

    for (area, hx, hy, is_corner) in handles {
        if hide_corner_dots && is_corner {
            continue;
        }
        let mut is_hovered = hovered_handle == area;
        if !is_hovered && allow_hover {
            let dx = cursor_local.0 - hx;
            let dy = cursor_local.1 - hy;
            if dx * dx + dy * dy <= hover_hit_r * hover_hit_r {
                is_hovered = true;
            }
        }
        let dot_r = if is_hovered { hover_dot_r } else { base_dot_r };
        let sh_el = D2D1_ELLIPSE {
            point: Vector2 {
                x: hx,
                y: hy + 0.6 * scale,
            },
            radiusX: dot_r + 0.65 * scale,
            radiusY: dot_r + 0.65 * scale,
        };
        let el = D2D1_ELLIPSE {
            point: Vector2 { x: hx, y: hy },
            radiusX: dot_r,
            radiusY: dot_r,
        };
        unsafe {
            rt.FillEllipse(&sh_el, &shadow_br);
            rt.FillEllipse(&el, &fill_br);
            rt.DrawEllipse(
                &el,
                if is_hovered { &hover_br } else { &border_br },
                (if is_hovered { 1.15 } else { 0.95 }) * scale,
                None,
            );
        }
    }
}

/// 1:1 复刻 `main:CaptureRenderer::drawCornerRadiusHandleVisual`：
/// 复用 `CornerRadiusHelper` 统一内角圆角手柄公式 `max(22*s, r+8*s)` + Figma 近场渐显 + 悬停 `[ R 12 ]` 雪瓷药丸读数。
fn draw_corner_radius_handle_visual(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    sel: RectF,
    actual_radius_px: f32,
    display_radius_val: f32,
    s: f32,
    cur: (f32, f32),
) {
    let sel_w = sel.width();
    let sel_h = sel.height();
    if !CornerRadiusHelper::can_show_handles(sel_w, sel_h, s, 64.0) {
        return;
    }
    let handles = CornerRadiusHelper::corner_handles_for_pixel_radius(
        sel.left,
        sel.top,
        sel.right,
        sel.bottom,
        actual_radius_px,
        s,
        false,
    );
    let prox = CornerRadiusHelper::evaluate_proximity(
        &handles, cur.0, cur.1, s, false, None, 0.0, 0.0,
    );
    let Some(nearest_idx) = prox.active_corner_index else {
        return;
    };
    let vis = prox.visibility_alpha;
    if vis <= 0.02 {
        return;
    }
    let active_focus = prox.is_direct_hover;
    let h = handles[nearest_idx];
    let (hx, hy) = (h.x, h.y);
    let center = Vector2 { x: hx, y: hy };
    let ring_r = (if active_focus { 5.2 } else { 4.4 }) * s;

    if active_focus
        && let Ok(halo) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.24)), None)
        }
    {
        unsafe {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: center,
                    radiusX: ring_r + 3.2 * s,
                    radiusY: ring_r + 3.2 * s,
                },
                &halo,
            );
        }
    }
    if let Ok(sh) = unsafe {
        rt.CreateSolidColorBrush(
            &color_to_d2d(ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.22 * vis)),
            None,
        )
    } && let Ok(silver) = unsafe {
        rt.CreateSolidColorBrush(
            &color_to_d2d(ColorF::rgba(71.0 / 255.0, 85.0 / 255.0, 105.0 / 255.0, 0.32 * vis)),
            None,
        )
    } && let Ok(pearl) = unsafe {
        rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.99 * vis)), None)
    } && let Ok(iris) = unsafe {
        rt.CreateSolidColorBrush(
            &color_to_d2d(ColorF::rgba(
                30.0 / 255.0,
                41.0 / 255.0,
                59.0 / 255.0,
                (if active_focus { 0.94 } else { 0.80 }) * vis,
            )),
            None,
        )
    } {
        unsafe {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { x: hx, y: hy + 1.0 * s },
                    radiusX: ring_r + 1.1 * s,
                    radiusY: ring_r + 1.1 * s,
                },
                &sh,
            );
            rt.FillEllipse(
                &D2D1_ELLIPSE { point: center, radiusX: ring_r, radiusY: ring_r },
                &pearl,
            );
            rt.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: center,
                    radiusX: ring_r + 0.35 * s,
                    radiusY: ring_r + 0.35 * s,
                },
                &silver,
                0.7 * s,
                None,
            );
            let inner_r = (ring_r - 1.65 * s).max(1.6 * s);
            rt.DrawEllipse(
                &D2D1_ELLIPSE { point: center, radiusX: inner_r, radiusY: inner_r },
                &iris,
                1.35 * s,
                None,
            );
        }
    }

    if active_focus && sel_w >= 120.0 * s && sel_h >= 120.0 * s {
        let lbl = format!("R {}", display_radius_val.round() as i32);
        let font_px = (12.0 * s).max(11.8);
        let tw = measure_hud_text_width(gfx, &lbl, font_px, TextWeight::SemiBold, None);
        let pw = (tw + 14.0 * s).max(38.0 * s);
        let ph = 20.0 * s;
        let px = if nearest_idx == 1 || nearest_idx == 2 {
            hx - ring_r - 8.0 * s - pw
        } else {
            hx + ring_r + 8.0 * s
        };
        let py = hy - ph * 0.5;
        let pill = RectF::from_xywh(px, py, pw, ph);
        if let Ok(bg) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.94)), None)
        } && let Ok(bd) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.16)), None)
        } {
            let rr = rounded_rect(rect_f_to_d2d(pill), ph * 0.5);
            unsafe {
                rt.FillRoundedRectangle(&rr, &bg);
                rt.DrawRoundedRectangle(&rr, &bd, 0.85 * s, None);
            }
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &lbl,
            pill,
            ColorF::rgba(15.0 / 255.0, 23.0 / 255.0, 42.0 / 255.0, 0.96),
            font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            &TextDrawOptions {
                respect_text_scale: false,
                wrap: false,
                allow_rtl: false,
                ..Default::default()
            },
        );
    }
}

/// 1:1 复刻 `main:CaptureRendererHud.cpp::drawSelectionLoupe` 像素网格取色放大镜 HUD。
pub fn draw_loupe_hud(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
) -> RectF {
    let host_mon = input.cursor_monitor;
    let scale = host_mon.dpi_scale.clamp(1.0, 5.0);
    let loupe_screen = compute_loupe_rect(input.cursor_pos, host_mon);
    let loupe_local = RectF::new(
        loupe_screen.left - input.bounds.left as f32,
        loupe_screen.top - input.bounds.top as f32,
        loupe_screen.right - input.bounds.left as f32,
        loupe_screen.bottom - input.bounds.top as f32,
    );
    let loupe_w = loupe_local.width();
    let grid_h = (LOUPE_GRID_Y as f32) * LOUPE_ZOOM * scale;
    let outer_r = 12.0 * scale;

    LOUPE_RENDER_CACHE.with(|cache_cell| {
        let mut cache = cache_cell.borrow_mut();
        ensure_loupe_cache_for_rt(&mut cache, rt, scale);

        // 0. 双层轻盈自然微投影（复用会话级热画刷，0 每帧 Brush 创建）
        if let Some(sh_outer) = cache.shadow_outer.as_ref() {
            let s1 = rounded_rect(
                rect_f(
                    loupe_local.left - 1.2 * scale,
                    loupe_local.top + 3.0 * scale,
                    loupe_local.right + 1.2 * scale,
                    loupe_local.bottom + 6.0 * scale,
                ),
                outer_r + 1.2 * scale,
            );
            unsafe {
                rt.FillRoundedRectangle(&s1, sh_outer);
            }
        }
        if let Some(sh_inner) = cache.shadow_inner.as_ref() {
            let s2 = rounded_rect(
                rect_f(
                    loupe_local.left,
                    loupe_local.top + 1.5 * scale,
                    loupe_local.right,
                    loupe_local.bottom + 3.0 * scale,
                ),
                outer_r,
            );
            unsafe {
                rt.FillRoundedRectangle(&s2, sh_inner);
            }
        }

        // 圆角几何裁剪层：复用会话级 `clip_layer`，并在 `PopLayer` 后显式释放 `ManuallyDrop` 彻底杜绝 COM 泄漏
        let mut clip_params: Option<D2D1_LAYER_PARAMETERS> = None;
        if let Ok(geo) = unsafe {
            gfx.d2d_factory.CreateRoundedRectangleGeometry(&rounded_rect(
                rect_f_to_d2d(loupe_local),
                outer_r,
            ))
        } && let Ok(geo_base) = geo.cast::<ID2D1Geometry>()
            && let Some(layer) = cache.clip_layer.as_ref()
        {
            let params = D2D1_LAYER_PARAMETERS {
                contentBounds: rect_f_to_d2d(loupe_local),
                geometricMask: std::mem::ManuallyDrop::new(Some(geo_base)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                opacityBrush: std::mem::ManuallyDrop::new(None),
                layerOptions: D2D1_LAYER_OPTIONS_NONE,
            };
            unsafe {
                rt.PushLayer(&params, layer);
            }
            clip_params = Some(params);
        }

        // 1. 顶部 `27 × 13` 最近邻像素放大区域（纯黑底防边界透空）
        let grid_rect = RectF::new(
            loupe_local.left,
            loupe_local.top,
            loupe_local.right,
            loupe_local.top + grid_h,
        );
        if let Some(black_br) = cache.black.as_ref() {
            unsafe {
                rt.FillRectangle(&rect_f_to_d2d(grid_rect), black_br);
            }
        }
        if let Some(patch) = build_loupe_patch_bgra(input.frozen, input.bounds, input.cursor_pos) {
            draw_image_nearest_d2d(rt, &patch, grid_rect);
        }

        // 2. 预烘焙像素网格位图（1 次 GPU DrawBitmap 替代 42 次 DrawLine + 中心十字/双框）
        if let Some(grid_bmp) = cache.grid_bitmap.as_ref() {
            unsafe {
                rt.DrawBitmap(
                    grid_bmp,
                    Some(&rect_f_to_d2d(grid_rect)),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    None,
                );
            }
        }

        // 3. 底部曜石纯黑信息舱 + 上下半区 1px 微晶白缝 (`rgba(1,1,1,0.16)`)
        let info_rect = RectF::new(
            loupe_local.left,
            grid_rect.bottom,
            loupe_local.right,
            loupe_local.bottom,
        );
        if let Some(info_bg) = cache.info_bg.as_ref() {
            unsafe {
                rt.FillRectangle(&rect_f_to_d2d(info_rect), info_bg);
            }
        }
        if let Some(seam_br) = cache.seam.as_ref() {
            unsafe {
                rt.DrawLine(
                    Vector2 {
                        x: grid_rect.left,
                        y: grid_rect.bottom,
                    },
                    Vector2 {
                        x: grid_rect.right,
                        y: grid_rect.bottom,
                    },
                    seam_br,
                    1.0 * scale,
                    None,
                );
            }
        }

        let pad_x = 10.0 * scale;
        let inner_l = info_rect.left + pad_x;
        let inner_r = info_rect.right - pad_x;
        let sampled_px = sample_frozen_pixel_bgra(input.frozen, input.bounds, input.cursor_pos);
        let (fmt_tag, fmt_val, _copy_val) =
            format_loupe_color_entry_full(sampled_px, input.loupe_color_format);
        let i18n = OverlayI18n::global();
        let is_rtl = i18n.is_rtl();

        // Row 1: 16*s 采样色块 + 系统 UI 字体色值（防 216px 宽体截断）+ 42/34*s 格式微晶胶囊
        let row1_top = info_rect.top + 7.0 * scale;
        let row1_h = 23.0 * scale;
        let swatch_sz = 16.0 * scale;
        let tag_w = if fmt_tag.len() >= 4 { 42.0 } else { 34.0 } * scale;
        let tag_h = 18.0 * scale;
        let swatch_rc = if is_rtl {
            rect_f(
                inner_r - swatch_sz,
                row1_top + (row1_h - swatch_sz) * 0.5,
                inner_r,
                row1_top + (row1_h + swatch_sz) * 0.5,
            )
        } else {
            rect_f(
                inner_l,
                row1_top + (row1_h - swatch_sz) * 0.5,
                inner_l + swatch_sz,
                row1_top + (row1_h + swatch_sz) * 0.5,
            )
        };
        let swatch_col = ColorF::rgb_u8(sampled_px[2], sampled_px[1], sampled_px[0], 1.0);
        if let Ok(sw_br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(swatch_col), None) }
            && let Some(sw_bd) = cache.swatch_border.as_ref()
        {
            let rr = rounded_rect(swatch_rc, 4.5 * scale);
            unsafe {
                rt.FillRoundedRectangle(&rr, &sw_br);
                rt.DrawRoundedRectangle(&rr, sw_bd, 1.0 * scale, None);
            }
        }

        let tag_rc = if is_rtl {
            RectF::new(
                inner_l,
                row1_top + (row1_h - tag_h) * 0.5,
                inner_l + tag_w,
                row1_top + (row1_h + tag_h) * 0.5,
            )
        } else {
            RectF::new(
                inner_r - tag_w,
                row1_top + (row1_h - tag_h) * 0.5,
                inner_r,
                row1_top + (row1_h + tag_h) * 0.5,
            )
        };
        if let Some(tag_bg) = cache.tag_bg.as_ref()
            && let Some(tag_bd) = cache.tag_border.as_ref()
        {
            let rr = rounded_rect(rect_f_to_d2d(tag_rc), 4.5 * scale);
            unsafe {
                rt.FillRoundedRectangle(&rr, tag_bg);
                rt.DrawRoundedRectangle(&rr, tag_bd, 0.9 * scale, None);
            }
        }

        // 1:1 对齐 main：使用系统 UI 字体（杜绝 Consolas 宽体在 216px 内截断长 CSS 格式）
        let compact_font_px = (11.8 * scale).max(11.8);
        let badge_font_px = (12.0 * scale).max(11.8);
        let primary_font_px = (14.0 * scale).max(11.8);
        let value_opts = TextDrawOptions {
            font_family: None,
            allow_rtl: false,
            respect_text_scale: false,
            wrap: false,
            ellipsis: false,
            ..Default::default()
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            fmt_tag,
            tag_rc,
            CaptureHudPalette::LOUPE_PRIMARY_TEXT,
            compact_font_px,
            TextWeight::SemiBold,
            TextAlign::Center,
            TextParaAlign::Center,
            &value_opts,
        );
        let val_rc = if is_rtl {
            RectF::new(
                tag_rc.right + 4.0 * scale,
                row1_top,
                (swatch_rc.left - 7.0 * scale).max(tag_rc.right + 10.0),
                row1_top + row1_h,
            )
        } else {
            RectF::new(
                swatch_rc.right + 7.0 * scale,
                row1_top,
                (tag_rc.left - 4.0 * scale).max(swatch_rc.right + 10.0),
                row1_top + row1_h,
            )
        };
        let val_font_px = if fmt_val.len() > 18 {
            compact_font_px
        } else if fmt_val.len() > 13 {
            badge_font_px
        } else {
            primary_font_px
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &fmt_val,
            val_rc,
            CaptureHudPalette::LOUPE_PRIMARY_TEXT,
            val_font_px,
            TextWeight::SemiBold,
            if is_rtl {
                TextAlign::Trailing
            } else {
                TextAlign::Leading
            },
            TextParaAlign::Center,
            &value_opts,
        );

        // Row 2: 居中精准像素坐标 (px, py)
        let row2_top = row1_top + row1_h + 2.0 * scale;
        let row2_h = 19.0 * scale;
        let coord_str = format!("({}, {})", input.cursor_pos.0, input.cursor_pos.1);
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &coord_str,
            RectF::new(inner_l, row2_top, inner_r, row2_top + row2_h),
            CaptureHudPalette::LOUPE_SECONDARY_TEXT,
            badge_font_px,
            TextWeight::Medium,
            TextAlign::Center,
            TextParaAlign::Center,
            &value_opts,
        );

        // Row 3: 居中 `[Shift] 切换格式   [C] 复制色值` 或翡翠绿 Mint Toast（自动剥离机器状态前缀）
        let row3_top = row2_top + row2_h + 3.0 * scale;
        let row3_h = 22.0 * scale;
        let footer_rc = RectF::new(
            loupe_local.left + 7.0 * scale,
            row3_top,
            loupe_local.right - 7.0 * scale,
            row3_top + row3_h,
        );
        let now = now_epoch_ms();
        let ui_opts = TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: false,
            ..Default::default()
        };
        if now < input.loupe_toast_until_ms && !input.loupe_toast_text.is_empty() {
            let cleaned = strip_machine_status_prefix(input.loupe_toast_text);
            let fallback_ok = i18n.tr("已复制到剪贴板", "Copied to clipboard");
            let toast_display = if cleaned.is_empty() {
                fallback_ok.as_str()
            } else {
                cleaned
            };
            if let Some(bg) = cache.mint_bg.as_ref()
                && let Some(bd) = cache.mint_border.as_ref()
            {
                let rr = rounded_rect(rect_f_to_d2d(footer_rc), 5.0 * scale);
                unsafe {
                    rt.FillRoundedRectangle(&rr, bg);
                    rt.DrawRoundedRectangle(&rr, bd, 0.9 * scale, None);
                }
            }
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                toast_display,
                RectF::new(
                    footer_rc.left + 4.0 * scale,
                    footer_rc.top,
                    (footer_rc.right - 4.0 * scale).max(footer_rc.left + 8.0),
                    footer_rc.bottom,
                ),
                CaptureHudPalette::MINT_TOAST_TEXT,
                badge_font_px,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                &ui_opts,
            );
        } else {
            let d1 = i18n.tr("切换格式", "Fmt");
            let d2 = i18n.tr("复制色值", "Copy");
            let k1_meas =
                measure_hud_text_width(gfx, "Shift", badge_font_px, TextWeight::SemiBold, None);
            let k2_meas =
                measure_hud_text_width(gfx, "C", badge_font_px, TextWeight::SemiBold, None);
            let k1_w = (34.0 * scale).max(k1_meas + 6.0 * scale);
            let k2_w = (16.0 * scale).max(k2_meas + 4.0 * scale);
            let cap_h = 16.5 * scale;
            let cap_y = row3_top + (row3_h - cap_h) * 0.5;
            let d1_w = measure_hud_text_width(gfx, &d1, badge_font_px, TextWeight::Medium, None);
            let d2_w = measure_hud_text_width(gfx, &d2, badge_font_px, TextWeight::Medium, None);
            let gap_in = 4.5 * scale;
            let gap_group = 10.0 * scale;
            let total_w = k1_w + gap_in + d1_w + gap_group + k2_w + gap_in + d2_w;
            let mut cur_x = loupe_local.left + (loupe_w - total_w) * 0.5;
            let keycap_br = cache.keycap_bg.clone();

            let draw_pair = |x_cursor: &mut f32, k_txt: &str, kw: f32, desc: &str, dw: f32| {
                let cap_rc = RectF::from_xywh(*x_cursor, cap_y, kw, cap_h);
                if let Some(bg) = keycap_br.as_ref() {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &rounded_rect(rect_f_to_d2d(cap_rc), 3.8 * scale),
                            bg,
                        );
                    }
                }
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    k_txt,
                    cap_rc,
                    CaptureHudPalette::LOUPE_KEYCAP_TEXT,
                    badge_font_px,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions {
                        respect_text_scale: false,
                        wrap: false,
                        allow_rtl: false,
                        ..Default::default()
                    },
                );
                *x_cursor += kw + gap_in;
                let desc_rc = RectF::from_xywh(*x_cursor, row3_top, dw + 2.0 * scale, row3_h);
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    desc,
                    desc_rc,
                    CaptureHudPalette::LOUPE_PRIMARY_TEXT,
                    badge_font_px,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    &ui_opts,
                );
                *x_cursor += dw;
            };
            draw_pair(&mut cur_x, "Shift", k1_w, &d1, d1_w);
            cur_x += gap_group;
            draw_pair(&mut cur_x, "C", k2_w, &d2, d2_w);
        }

        if let Some(mut params) = clip_params {
            unsafe {
                rt.PopLayer();
                std::mem::ManuallyDrop::drop(&mut params.geometricMask);
                std::mem::ManuallyDrop::drop(&mut params.opacityBrush);
            }
        }
    });

    // 4. 全天候双层微晶外框 (`CaptureHudRimTokens::for_loupe`)
    draw_all_weather_white_rim(
        rt,
        loupe_local,
        outer_r,
        scale,
        &CaptureHudRimTokens::for_loupe(),
        1.0,
    );

    loupe_screen
}

fn build_loupe_patch_bgra(
    frozen: Option<&ImageBuf>,
    bounds: RectI,
    cursor: (i32, i32),
) -> Option<ImageBuf> {
    let Some(src) = frozen else {
        return crate::capture::live_window::gpu_freeze::sample_loupe_patch_from_gpu(
            bounds,
            cursor,
            LOUPE_GRID_X,
            LOUPE_GRID_Y,
        );
    };
    let mut patch = ImageBuf::new_zeroed(LOUPE_GRID_X as u32, LOUPE_GRID_Y as u32, PixelFormat::Bgra8Straight)?;
    let half_x = LOUPE_GRID_X / 2;
    let half_y = LOUPE_GRID_Y / 2;
    let sw = src.width() as i32;
    let sh = src.height() as i32;
    let cx = cursor.0 - bounds.left;
    let cy = cursor.1 - bounds.top;

    for dy in 0..LOUPE_GRID_Y {
        let sy = cy - half_y + dy;
        let drow = patch.row_mut(dy as u32);
        for dx in 0..LOUPE_GRID_X {
            let sx = cx - half_x + dx;
            let o = (dx as usize) * 4;
            if sx >= 0 && sy >= 0 && sx < sw && sy < sh {
                let srow = src.row(sy as u32);
                let so = (sx as usize) * 4;
                drow[o..o + 4].copy_from_slice(&[srow[so], srow[so + 1], srow[so + 2], 255]);
            } else {
                drow[o..o + 4].copy_from_slice(&[28, 30, 36, 255]);
            }
        }
    }
    Some(patch)
}

fn draw_image_nearest_d2d(rt: &ID2D1RenderTarget, img: &ImageBuf, dst: RectF) {
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let size = D2D_SIZE_U {
        width: img.width(),
        height: img.height(),
    };
    let Ok(bmp): Result<ID2D1Bitmap, _> = (unsafe {
        rt.CreateBitmap(
            size,
            Some(img.as_bytes().as_ptr().cast()),
            img.stride() as u32,
            &props,
        )
    }) else {
        return;
    };
    unsafe {
        rt.DrawBitmap(
            &bmp,
            Some(&rect_f_to_d2d(dst)),
            1.0,
            D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
            None,
        );
    }
}

/// 绘制选区实时宽高尺寸徽章（兼容 `visual_snapshot.rs` 签名，底层委托 1:1 `hud_size::draw_size_hud_ex_d2d`）。
pub fn draw_size_hud(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    palette: &ThemePalette,
) -> SizeHudLayout {
    draw_size_hud_with_inline_edit(gfx, rt, input, palette, None)
}

/// 绘制选区实时宽高尺寸徽章（委托 1:1 `hud_size::draw_size_hud_ex_d2d`）。
pub fn draw_size_hud_with_inline_edit(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    palette: &ThemePalette,
    inline_edit: Option<&crate::capture::capture_overlay::SizeInlineEditState>,
) -> SizeHudLayout {
    let hub = OverlayThemeHub::global();
    let snap = hub.snapshot();
    let caps = RuntimeCapabilitiesHub::global().snapshot();
    let extra = SizeHudRenderContext {
        floating_style: hub.current_floating_style(),
        material: to_graphics_material(snap.surface_material),
        backdrop: None,
        caps: &caps,
        is_size_menu_open: false,
        is_aspect_popup_open: false,
        inline_edit,
        side_bar_rect: RectF::default(),
        active_popup_rect: RectF::default(),
        loupe_hud_rect: RectF::default(),
        shortcut_hint_rect: RectF::default(),
        last_edge: None,
    };
    let (layout, _) = draw_size_hud_ex_d2d(gfx, rt, input, palette, &extra);
    layout
}

/// 将任意 UTF-8 文本作为标准 `CF_UNICODETEXT` 写入 Windows 系统剪贴板（供放大镜 `C` 取色与二维码复制共用）。
pub fn copy_text_to_clipboard(text: &str) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

    if text.is_empty() {
        return false;
    }
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE, byte_len) else {
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        let _ = GlobalUnlock(hmem);
        if OpenClipboard(None).is_err() {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        if !ok {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
        }
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loupe_color_formatter_covers_all_8_css_display_and_copy_formats() {
        let px = [246, 130, 59, 255]; // BGRA -> #3B82F6 (r=59, g=130, b=246)
        assert_eq!(
            format_loupe_color_entry_full(px, 0),
            ("HEX", "#3B82F6".to_string(), "#3B82F6".to_string())
        );
        assert_eq!(
            format_loupe_color_entry_full(px, 1),
            ("RGB", "rgb(59, 130, 246)".to_string(), "rgb(59, 130, 246)".to_string())
        );
        assert_eq!(
            format_loupe_color_entry_full(px, 2),
            (
                "RGBA",
                "rgba(59, 130, 246, 1.0)".to_string(),
                "rgba(59, 130, 246, 1.0)".to_string()
            )
        );
        assert_eq!(
            format_loupe_color_entry_full(px, 3),
            ("0xHEX", "0x3B82F6".to_string(), "0x3B82F6".to_string())
        );
        let (hsl_tag, hsl_disp, hsl_copy) = format_loupe_color_entry_full(px, 4);
        assert_eq!(hsl_tag, "HSL");
        assert!(hsl_disp.starts_with("hsl(") && !hsl_disp.contains('°'));
        assert_eq!(hsl_disp, hsl_copy);

        let (hsv_tag, hsv_disp, hsv_copy) = format_loupe_color_entry_full(px, 5);
        assert_eq!(hsv_tag, "HSV");
        assert!(hsv_disp.starts_with("hsv(") && !hsv_disp.contains('°'));
        assert_eq!(hsv_disp, hsv_copy);

        let (cmyk_tag, cmyk_disp, cmyk_copy) = format_loupe_color_entry_full(px, 6);
        assert_eq!(cmyk_tag, "CMYK");
        assert!(!cmyk_disp.starts_with("cmyk(") && cmyk_disp.contains("%, "));
        assert!(cmyk_copy.starts_with("cmyk(") && cmyk_copy.ends_with(')'));

        assert_eq!(
            format_loupe_color_entry_full(px, 7),
            ("DEC", "3900150".to_string(), "3900150".to_string())
        );
        // 兼容旧入口：返回标准 CSS 复制字符串
        assert_eq!(
            format_loupe_color_entry(px, 1),
            ("RGB", "rgb(59, 130, 246)".to_string())
        );
        assert_eq!(format_loupe_color_entry(px, 6).1, cmyk_copy);
    }

    #[test]
    fn sample_frozen_pixel_clamps_right_and_bottom_edge_without_fake_gray() {
        let mut img = ImageBuf::new_zeroed(4, 4, PixelFormat::Bgra8Straight).unwrap();
        // 最右下角 (3, 3) 设为纯红 BGRA = [0, 0, 255, 255]
        let row3 = img.row_mut(3);
        row3[12..16].copy_from_slice(&[0, 0, 255, 255]);
        let bounds = RectI::new(100, 200, 104, 204);
        // 屏幕最右/最底越界 1px (104, 204) 应 clamp 到 (3, 3) 而非返回假色 [32, 36, 44, 255]
        assert_eq!(
            sample_frozen_pixel_bgra(Some(&img), bounds, (104, 204)),
            [0, 0, 255, 255]
        );
        // 越界左上 (-1, -1) 也应 clamp 至 (0, 0)
        assert_eq!(
            sample_frozen_pixel_bgra(Some(&img), bounds, (99, 199)),
            [0, 0, 0, 0]
        );
    }

    #[test]
    fn compute_loupe_rect_clamps_sub_100_scale_to_1_and_avoids_edges() {
        // 85% 界面缩放必须统一钳制至 1.0，杜绝像素格变扁留黑边
        let mon_sub = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 0.85);
        let r_sub = compute_loupe_rect((500, 400), mon_sub);
        assert!((r_sub.width() - 216.0).abs() < 0.01);
        assert!((r_sub.height() - 186.0).abs() < 0.01);

        // 负坐标左副屏右下角边缘自动翻转且绝不越界
        let mon_neg = MonitorWorkArea::new(RectF::new(-1920.0, 0.0, 0.0, 1080.0), 1.5);
        let r_edge = compute_loupe_rect((-10, 1070), mon_neg);
        assert!(r_edge.left >= -1920.0 + 8.0 * 1.5 - 0.1);
        assert!(r_edge.right <= -8.0 * 1.5 + 0.1);
        assert!(r_edge.top >= 8.0 * 1.5 - 0.1);
        assert!(r_edge.bottom <= 1080.0 - 8.0 * 1.5 + 0.1);
    }
}
