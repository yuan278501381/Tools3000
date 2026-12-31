//! `FloatingGlassBar` — 微晶玻璃拟态浮层统一渲染引擎、轻磨砂透光背板生成与 0 自拍缓存守卫。
//!
//! 100% 保留历史光学配方与多平台兼容红线：
//! 1. **WinServer 2019 `FLIP_SEQUENTIAL` 玻璃投影底部外扩 SSOT**：
//!    `GLASS_SHADOW_PAD_BOTTOM_DIP = 38.0`（覆盖外投影 `expand=20 + dy=15 + AA`）；
//! 2. **轻磨砂透光背板 SSOT**：1280px 降采样、`sigma = clamp(long_edge * 0.0017, 1.3, 2.2)`、
//!    `1.22x` 色彩提振 + Luminosity 安全亮度走廊（浅 `[216, 252]` / 深 `[16, 58]`），同时提供深度柔焦模式；
//! 3. **0 自拍守卫 + O(1) 缓存 + 隐藏即释显存 (`GlassBackdropCache`)**：同位复用、拖拽期不抓屏、
//!    明暗切换自动失效、窗口隐藏立即释放 `ID2D1Bitmap` 显存归零；
//! 4. **WARP / 快交互模式轻量光学直绘**（位于 `render` 子模块）：0 离屏 `ID2D1Layer`、
//!    单画刷 `SetColor` 复用、全程保留 `ID2D1BitmapBrush` 单 Pass 圆角毛玻璃折射杜绝闪烁灭灯。

pub mod render;
pub use render::{
    d2d_ellipse, draw_all_weather_white_rim, draw_button_pill, draw_glass_panel, draw_separator,
    draw_stop_action_pill,
};

use std::ffi::c_void;

use serde::{Deserialize, Serialize};
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_IGNORE, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_PROPERTIES, ID2D1Bitmap, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetDC, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::core::Interface;
use windows_numerics::Matrix3x2;

use crate::image_buf::{
    ImageBuf, PixelFormat, gaussian_blur_separable, resize_area, resize_bilinear,
};
use crate::ops::boost_saturation_and_corridor_bgra_fast;
use crate::palette::{FloatingOverlayStyle, SurfaceMaterial, should_use_frosted_backdrop};
use crate::types::{GraphicsError, PointF, RectF, RectI, SizeF};

/// 微晶玻璃左侧/右侧外投影扩散外扩（DIP）。
pub const GLASS_SHADOW_PAD_SIDE_DIP: f32 = 24.0;
/// 微晶玻璃顶部外投影扩散外扩（DIP）。
pub const GLASS_SHADOW_PAD_TOP_DIP: f32 = 24.0;
/// WinServer 2019 `FLIP_SEQUENTIAL` 与分层窗玻璃投影底部外扩 SSOT（`expand=20 + dy=15 + AA`）。
pub const GLASS_SHADOW_PAD_BOTTOM_DIP: f32 = 38.0;

/// 轻磨砂透光背板最大降采样长边像素 (SSOT)。
pub const BACKDROP_MAX_LONG_EDGE: u32 = 1280;
/// 轻磨砂透光背板高斯模糊系数 `sigma = clamp(long_edge * 0.0017, 1.3, 2.2)`。
pub const BACKDROP_SIGMA_RATIO: f32 = 0.0017;
pub const BACKDROP_SIGMA_MIN: f32 = 1.3;
pub const BACKDROP_SIGMA_MAX: f32 = 2.2;
/// 轻磨砂透光背板色彩饱和度提振倍率 (`1.22x`)。
pub const BACKDROP_VIBRANCY_BOOST: f32 = 1.22;

const DEEP_VIBRANCY_PHYSICAL_SIGMA: f32 = 22.0;

/// 按 `FloatingGlassBar` 真实光学投影扩散范围外扩矩形，确保 `FLIP_SEQUENTIAL` 脏区绝不截断底影。
#[inline]
pub fn expand_rect_for_glass_shadow(rect: RectF, scale: f32) -> RectF {
    if !rect.is_valid() {
        return RectF::default();
    }
    let s = scale.max(1.0);
    RectF::new(
        rect.left - GLASS_SHADOW_PAD_SIDE_DIP * s,
        rect.top - GLASS_SHADOW_PAD_TOP_DIP * s,
        rect.right + GLASS_SHADOW_PAD_SIDE_DIP * s,
        rect.bottom + GLASS_SHADOW_PAD_BOTTOM_DIP * s,
    )
}

/// 计算轻磨砂透光背板高斯半径：`clamp(long_edge * 0.0017, 1.3, 2.2)`。
#[inline]
pub fn compute_light_frosted_sigma(long_edge: u32) -> f32 {
    ((long_edge as f32) * BACKDROP_SIGMA_RATIO).clamp(BACKDROP_SIGMA_MIN, BACKDROP_SIGMA_MAX)
}

/// 磨砂背板光学预设。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackdropPreset {
    /// 轻磨砂透光背板（1280px 降采样 + `sigma ∈ [1.3, 2.2]` + `1.22x` 色彩提振 + Luminosity 走廊）。
    #[default]
    LightFrosted,
    /// 深度柔焦 Vibrancy 背板（等效 ~22px 金字塔宽核模糊 + Luminosity 走廊，彻底消融文字硬边）。
    DeepVibrancy,
}

/// 单像素 Luminosity 安全亮度走廊重映射（浅 `[216, 252]` + `0.55x` 色度；深 `[16, 58]` + `0.62x` 色度）。
#[inline]
pub fn remap_pixel_to_luminosity_corridor(bgra: [u8; 4], is_dark: bool) -> [u8; 4] {
    let b = bgra[0] as f32;
    let g = bgra[1] as f32;
    let r = bgra[2] as f32;
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let mapped_luma = if is_dark {
        16.0 + (luma / 255.0) * 42.0
    } else {
        216.0 + (luma / 255.0) * 36.0
    };
    let chroma = if is_dark { 0.62 } else { 0.55 };
    let clamp_u8 = |v: f32| v.round().clamp(0.0, 255.0) as u8;
    [
        clamp_u8(mapped_luma + (b - luma) * chroma),
        clamp_u8(mapped_luma + (g - luma) * chroma),
        clamp_u8(mapped_luma + (r - luma) * chroma),
        255,
    ]
}

/// 纯 Rust 构建轻磨砂/深度柔焦透光背板（零 OpenCV、支持任意输入像素格式）。
pub fn build_frosted_backdrop(
    src: &ImageBuf,
    is_dark: bool,
    preset: BackdropPreset,
    max_long_edge: u32,
) -> Option<ImageBuf> {
    if src.width() < 2 || src.height() < 2 {
        return None;
    }
    let src_bgra = if src.format() == PixelFormat::Bgra8Straight {
        src.to_tight()
    } else {
        src.convert_to(PixelFormat::Bgra8Straight)
    };

    let safe_max = max_long_edge.max(64);
    let long_edge = src_bgra.width().max(src_bgra.height());
    let ratio = if long_edge > safe_max {
        (safe_max as f32) / (long_edge as f32)
    } else {
        1.0
    };
    let dst_w = ((src_bgra.width() as f32 * ratio).round() as u32).max(2);
    let dst_h = ((src_bgra.height() as f32 * ratio).round() as u32).max(2);

    let out = match preset {
        BackdropPreset::LightFrosted => {
            let down = if dst_w != src_bgra.width() || dst_h != src_bgra.height() {
                resize_area(&src_bgra, dst_w, dst_h)?
            } else {
                src_bgra
            };
            let sigma = compute_light_frosted_sigma(dst_w.max(dst_h));
            let mut blurred = gaussian_blur_separable(&down, sigma, sigma);
            // 单趟融合矩阵：饱和度提振 1.22x + Luminosity 走廊 + Alpha=255
            boost_saturation_and_corridor_bgra_fast(&mut blurred, BACKDROP_VIBRANCY_BOOST, is_dark);
            blurred
        }
        BackdropPreset::DeepVibrancy => {
            let dst_sigma = (DEEP_VIBRANCY_PHYSICAL_SIGMA * ratio).max(2.2);
            let pyramid_scale = if dst_sigma > 4.5 {
                (dst_sigma / 4.5).clamp(1.0, 4.0)
            } else {
                1.0
            };
            let blur_w = ((dst_w as f32 / pyramid_scale).round() as u32).max(2);
            let blur_h = ((dst_h as f32 / pyramid_scale).round() as u32).max(2);
            let sigma_x = (dst_sigma * (blur_w as f32 / dst_w as f32)).max(1.0);
            let sigma_y = (dst_sigma * (blur_h as f32 / dst_h as f32)).max(1.0);

            let working = if blur_w != src_bgra.width() || blur_h != src_bgra.height() {
                resize_area(&src_bgra, blur_w, blur_h)?
            } else {
                src_bgra
            };
            let mut blurred = gaussian_blur_separable(&working, sigma_x, sigma_y);
            boost_saturation_and_corridor_bgra_fast(&mut blurred, 1.0, is_dark);
            if blur_w != dst_w || blur_h != dst_h {
                resize_bilinear(&blurred, dst_w, dst_h)?
            } else {
                blurred
            }
        }
    };

    Some(out)
}

// ── 0 自拍守卫 + O(1) 缓存策略与显存管理 ──────────────────────────────────────

/// 独立浮窗背板缓存决策查询参数（纯值结构体，供离线单测全覆盖验证）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackdropCacheQuery {
    pub target_screen_rect: RectI,
    pub window_visible: bool,
    pub current_visible_window_rect: Option<RectI>,
    pub is_dragging: bool,
    pub is_dark: bool,
    pub overlay_style: FloatingOverlayStyle,
    pub material: SurfaceMaterial,
    pub high_contrast: bool,
    pub transparency_enabled: bool,
}

/// 缓存守卫动作决策。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropCacheAction {
    /// 复用当前已缓存位图（O(1) 零抓屏、零模糊、零显存分配）。
    ReuseExisting,
    /// 安全抓屏并重建模糊背板（0 自拍保证）。
    CaptureAndRebuild,
    /// 立即清空并释放显存（不满足毛玻璃条件或可能发生自拍）。
    ResetAndDisable,
}

/// 纯策略：裁决独立浮窗局部模糊背板缓存动作（严格守护 0 自拍、拖拽期 0 抓屏与主题切换失效）。
pub fn evaluate_backdrop_cache_action(
    query: &BackdropCacheQuery,
    has_valid_cache: bool,
    cached_rect: RectI,
    cached_is_dark: bool,
    owner_target_matches: bool,
) -> BackdropCacheAction {
    if !query.target_screen_rect.is_valid() {
        return BackdropCacheAction::ResetAndDisable;
    }
    if !should_use_frosted_backdrop(
        query.overlay_style,
        query.material,
        query.high_contrast,
        query.transparency_enabled,
    ) {
        return BackdropCacheAction::ResetAndDisable;
    }

    let cache_usable = has_valid_cache && owner_target_matches && cached_is_dark == query.is_dark;
    if cache_usable
        && (cached_rect == query.target_screen_rect
            || cached_rect.contains_rect(query.target_screen_rect))
    {
        return BackdropCacheAction::ReuseExisting;
    }

    if query.is_dragging {
        return if cache_usable {
            BackdropCacheAction::ReuseExisting
        } else {
            BackdropCacheAction::ResetAndDisable
        };
    }

    let can_capture_safely = if !query.window_visible {
        true
    } else if let Some(vis_rect) = query.current_visible_window_rect {
        vis_rect.is_valid() && !query.target_screen_rect.intersects(vis_rect)
    } else {
        false
    };

    if !can_capture_safely {
        if cache_usable {
            let dx = (query.target_screen_rect.left - cached_rect.left).abs();
            let dy = (query.target_screen_rect.top - cached_rect.top).abs();
            let dw = (query.target_screen_rect.width() - cached_rect.width()).abs();
            let dh = (query.target_screen_rect.height() - cached_rect.height()).abs();
            if dx <= 16 && dy <= 16 && dw <= 32 && dh <= 16 {
                return BackdropCacheAction::ReuseExisting;
            }
        }
        return BackdropCacheAction::ResetAndDisable;
    }

    BackdropCacheAction::CaptureAndRebuild
}

/// 实时毛玻璃折射渲染上下文（零侵入传递至各浮岛共享折射）。
#[derive(Clone)]
pub struct GlassBackdropContext {
    pub blurred_bitmap: ID2D1Bitmap,
    pub canvas_origin: PointF,
    pub canvas_size: SizeF,
}

/// 独立浮窗局部模糊背板显存缓存（0 自拍 + O(1) 复用 + 隐藏即释显存）。
#[derive(Default)]
pub struct GlassBackdropCache {
    bitmap: Option<ID2D1Bitmap>,
    owner_target_raw: usize,
    captured_screen_rect: RectI,
    captured_is_dark: bool,
}

impl GlassBackdropCache {
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn has_gpu_bitmap(&self) -> bool {
        self.bitmap.is_some()
    }

    /// 窗口隐藏/销毁冷路径立即释放 `ID2D1Bitmap`，显存占用瞬间归零。
    pub fn release_gpu_memory(&mut self) {
        self.bitmap = None;
        self.owner_target_raw = 0;
        self.captured_screen_rect = RectI::default();
        self.captured_is_dark = false;
    }

    #[inline]
    pub fn on_window_hidden(&mut self) {
        self.release_gpu_memory();
    }

    pub fn ensure_for_screen_rect(
        &mut self,
        rt: &ID2D1RenderTarget,
        query: &BackdropCacheQuery,
        preset: BackdropPreset,
        max_long_edge: u32,
    ) -> bool {
        let rt_raw = rt.as_raw() as usize;
        let action = evaluate_backdrop_cache_action(
            query,
            self.bitmap.is_some(),
            self.captured_screen_rect,
            self.captured_is_dark,
            self.owner_target_raw == rt_raw,
        );

        match action {
            BackdropCacheAction::ReuseExisting => self.bitmap.is_some(),
            BackdropCacheAction::ResetAndDisable => {
                self.release_gpu_memory();
                false
            }
            BackdropCacheAction::CaptureAndRebuild => {
                let Some(captured) = capture_screen_rect_bgra(query.target_screen_rect) else {
                    self.release_gpu_memory();
                    return false;
                };
                // 优先走 Direct2D 1.1 GPU 硬件毛玻璃管线（< 1ms），WARP/兼容失败时自动无缝回退 SIMD CPU 路径
                if let Some(bmp) = crate::gpu_ops::build_frosted_backdrop_from_image_gpu(
                    rt,
                    &captured,
                    query.is_dark,
                    preset,
                    max_long_edge,
                ) {
                    self.bitmap = Some(bmp);
                    self.owner_target_raw = rt_raw;
                    self.captured_screen_rect = query.target_screen_rect;
                    self.captured_is_dark = query.is_dark;
                    return true;
                }
                let Some(blurred) =
                    build_frosted_backdrop(&captured, query.is_dark, preset, max_long_edge)
                else {
                    self.release_gpu_memory();
                    return false;
                };
                match upload_backdrop_bitmap(rt, &blurred) {
                    Ok(bmp) => {
                        self.bitmap = Some(bmp);
                        self.owner_target_raw = rt_raw;
                        self.captured_screen_rect = query.target_screen_rect;
                        self.captured_is_dark = query.is_dark;
                        true
                    }
                    Err(_) => {
                        self.release_gpu_memory();
                        false
                    }
                }
            }
        }
    }

    pub fn make_context(
        &self,
        canvas_origin: PointF,
        canvas_size: SizeF,
    ) -> Option<GlassBackdropContext> {
        Some(GlassBackdropContext {
            blurred_bitmap: self.bitmap.as_ref()?.clone(),
            canvas_origin,
            canvas_size,
        })
    }
}

/// 精准捕获指定物理屏幕矩形为 32bpp Top-Down BGRA（严格 RAII 释放全部 GDI 句柄，支持负坐标副屏）。
pub fn capture_screen_rect_bgra(screen_rect: RectI) -> Option<ImageBuf> {
    const MAX_CAPTURE_DIM: i32 = 16_384;
    let w = screen_rect.width();
    let h = screen_rect.height();
    if w <= 0 || h <= 0 || w > MAX_CAPTURE_DIM || h > MAX_CAPTURE_DIM {
        return None;
    }
    let mut out = ImageBuf::new_zeroed(w as u32, h as u32, PixelFormat::Bgra8Straight)?;

    unsafe {
        let screen_dc = GetDC(None);
        if screen_dc.is_invalid() {
            return None;
        }
        let mem_dc = CreateCompatibleDC(Some(screen_dc));
        if mem_dc.is_invalid() {
            ReleaseDC(None, screen_dc);
            return None;
        }

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut c_void = std::ptr::null_mut();
        let Ok(dib) = CreateDIBSection(Some(screen_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
        else {
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            return None;
        };
        if bits.is_null() {
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
            ReleaseDC(None, screen_dc);
            return None;
        }

        let old_obj = SelectObject(mem_dc, dib.into());
        let ok = BitBlt(
            mem_dc,
            0,
            0,
            w,
            h,
            Some(screen_dc),
            screen_rect.left,
            screen_rect.top,
            SRCCOPY,
        )
        .is_ok();

        if ok {
            let _ = GdiFlush();
            let total = (w as usize) * (h as usize) * 4;
            let src_slice = std::slice::from_raw_parts(bits.cast::<u8>(), total);
            out.as_bytes_mut().copy_from_slice(src_slice);
            for px in out.as_bytes_mut().as_chunks_mut::<4>().0 {
                px[3] = 255;
            }
        }

        SelectObject(mem_dc, old_obj);
        let _ = DeleteObject(dib.into());
        let _ = DeleteDC(mem_dc);
        ReleaseDC(None, screen_dc);

        ok.then_some(out)
    }
}

/// 将模糊 BGRA 图像上传为 96-DPI Direct2D 位图（`D2D1_ALPHA_MODE_IGNORE`）。
pub fn upload_backdrop_bitmap(
    rt: &ID2D1RenderTarget,
    blurred: &ImageBuf,
) -> Result<ID2D1Bitmap, GraphicsError> {
    if blurred.width() < 2 || blurred.height() < 2 {
        return Err(GraphicsError::InvalidArgument("backdrop dimensions < 2"));
    }
    let tight = if blurred.format() == PixelFormat::Bgra8Straight && blurred.is_tight() {
        blurred.clone()
    } else {
        blurred.convert_to(PixelFormat::Bgra8Straight)
    };
    let props = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_IGNORE,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    let size = D2D_SIZE_U {
        width: tight.width(),
        height: tight.height(),
    };
    unsafe {
        rt.CreateBitmap(
            size,
            Some(tight.as_bytes().as_ptr().cast()),
            tight.stride() as u32,
            &props,
        )
    }
    .map_err(|e| GraphicsError::from_win32("ID2D1RenderTarget::CreateBitmap", e))
}

// ── 渲染管线规划与仿射变换 SSOT ──────────────────────────────────────────────

/// 微晶玻璃面板渲染管线决策结果（纯策略单一事实源）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlassPanelRenderPlan {
    pub shadow_layer_count: usize,
    pub use_live_backdrop_brush: bool,
    pub use_body_gradient: bool,
    pub use_rim_gradient: bool,
}

#[inline]
pub const fn resolve_glass_panel_render_plan(
    full_surface_window_mode: bool,
    has_live_backdrop: bool,
    fast_interactive_mode: bool,
) -> GlassPanelRenderPlan {
    GlassPanelRenderPlan {
        shadow_layer_count: if full_surface_window_mode {
            0
        } else if fast_interactive_mode {
            2
        } else {
            7
        },
        use_live_backdrop_brush: has_live_backdrop,
        use_body_gradient: !fast_interactive_mode,
        use_rim_gradient: !fast_interactive_mode,
    }
}

#[inline]
pub fn compute_backdrop_brush_transform(
    canvas_origin: PointF,
    canvas_size: SizeF,
    bitmap_size: SizeF,
) -> Matrix3x2 {
    if bitmap_size.width <= 0.0
        || bitmap_size.height <= 0.0
        || canvas_size.width <= 0.0
        || canvas_size.height <= 0.0
    {
        return Matrix3x2::identity();
    }
    Matrix3x2 {
        m11: canvas_size.width / bitmap_size.width,
        m12: 0.0,
        m21: 0.0,
        m22: canvas_size.height / bitmap_size.height,
        m31: canvas_origin.x,
        m32: canvas_origin.y,
    }
}

/// 微晶玻璃面板绘制选项。
#[derive(Debug, Clone, Copy)]
pub struct GlassPanelStyle {
    pub is_dark: bool,
    pub shadow_scale: f32,
    pub fast_interactive_mode: bool,
    pub overlay_style: FloatingOverlayStyle,
    pub material: SurfaceMaterial,
}

impl GlassPanelStyle {
    pub fn from_capabilities(
        is_dark: bool,
        shadow_scale: f32,
        overlay_style: FloatingOverlayStyle,
        material: SurfaceMaterial,
        caps: &RuntimeCapabilitiesSnapshot,
    ) -> Self {
        Self {
            is_dark,
            shadow_scale,
            fast_interactive_mode: caps.is_software_adapter,
            overlay_style,
            material,
        }
    }
}

/// 多态微晶按键胶囊绘制状态。
#[derive(Debug, Clone, Copy, Default)]
pub struct ButtonPillState {
    pub is_hovered: bool,
    pub is_active: bool,
    pub is_danger: bool,
    pub is_confirm: bool,
    pub alpha: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glass_shadow_pad_bottom_ssot_and_light_frosted_sigma_bounds() {
        assert_eq!(GLASS_SHADOW_PAD_BOTTOM_DIP, 38.0);
        let expanded = expand_rect_for_glass_shadow(RectF::new(100.0, 200.0, 500.0, 240.0), 1.5);
        assert_eq!(expanded.left, 100.0 - 24.0 * 1.5);
        assert_eq!(expanded.top, 200.0 - 24.0 * 1.5);
        assert_eq!(expanded.right, 500.0 + 24.0 * 1.5);
        assert_eq!(expanded.bottom, 240.0 + 38.0 * 1.5);

        assert!((compute_light_frosted_sigma(100) - 1.3).abs() < 1e-5);
        assert!((compute_light_frosted_sigma(1000) - 1.7).abs() < 1e-5);
        assert!((compute_light_frosted_sigma(1280) - 2.176).abs() < 1e-4);
        assert!((compute_light_frosted_sigma(3840) - 2.2).abs() < 1e-5);
    }

    #[test]
    fn frosted_backdrop_keeps_luminosity_corridor_and_1280px_downsample() {
        let black =
            ImageBuf::filled_bgra(1920, 1080, PixelFormat::Bgra8Straight, [0, 0, 0, 255]).unwrap();
        let light_out = build_frosted_backdrop(
            &black,
            false,
            BackdropPreset::LightFrosted,
            BACKDROP_MAX_LONG_EDGE,
        )
        .unwrap();
        assert_eq!(light_out.width(), 1280);
        assert_eq!(light_out.height(), 720);
        let p = &light_out.row(100)[400..404];
        assert!(p[0] >= 215 && p[1] >= 215 && p[2] >= 215 && p[3] == 255);

        let white =
            ImageBuf::filled_bgra(640, 360, PixelFormat::Bgra8Straight, [255, 255, 255, 255])
                .unwrap();
        let dark_out = build_frosted_backdrop(
            &white,
            true,
            BackdropPreset::LightFrosted,
            BACKDROP_MAX_LONG_EDGE,
        )
        .unwrap();
        let dp = &dark_out.row(100)[400..404];
        assert!(dp[0] <= 60 && dp[1] <= 60 && dp[2] <= 60 && dp[3] == 255);
    }

    #[test]
    fn backdrop_cache_zero_selfie_guard_and_o1_reuse_contract() {
        let base_rect = RectI::new(100, 100, 500, 150);
        let base_query = BackdropCacheQuery {
            target_screen_rect: base_rect,
            window_visible: false,
            current_visible_window_rect: None,
            is_dragging: false,
            is_dark: false,
            overlay_style: FloatingOverlayStyle::Frosted,
            material: SurfaceMaterial::Acrylic,
            high_contrast: false,
            transparency_enabled: true,
        };

        assert_eq!(
            evaluate_backdrop_cache_action(&base_query, false, RectI::default(), false, true),
            BackdropCacheAction::CaptureAndRebuild
        );
        assert_eq!(
            evaluate_backdrop_cache_action(&base_query, true, base_rect, false, true),
            BackdropCacheAction::ReuseExisting
        );

        let selfie_query = BackdropCacheQuery {
            window_visible: true,
            current_visible_window_rect: Some(RectI::new(200, 110, 600, 160)),
            ..base_query
        };
        assert_eq!(
            evaluate_backdrop_cache_action(&selfie_query, false, RectI::default(), false, true),
            BackdropCacheAction::ResetAndDisable
        );

        let non_overlap_query = BackdropCacheQuery {
            window_visible: true,
            current_visible_window_rect: Some(RectI::new(1000, 800, 1400, 850)),
            ..base_query
        };
        assert_eq!(
            evaluate_backdrop_cache_action(&non_overlap_query, false, RectI::default(), false, true),
            BackdropCacheAction::CaptureAndRebuild
        );

        let switched_dark = BackdropCacheQuery {
            is_dark: true,
            ..base_query
        };
        assert_eq!(
            evaluate_backdrop_cache_action(&switched_dark, true, base_rect, false, true),
            BackdropCacheAction::CaptureAndRebuild
        );

        let dragging_query = BackdropCacheQuery {
            target_screen_rect: RectI::new(300, 300, 700, 350),
            is_dragging: true,
            ..base_query
        };
        assert_eq!(
            evaluate_backdrop_cache_action(&dragging_query, true, base_rect, false, true),
            BackdropCacheAction::ReuseExisting
        );
    }

    #[test]
    fn warp_fast_render_plan_keeps_live_backdrop_and_converges_shadow_layers() {
        let hw = resolve_glass_panel_render_plan(false, true, false);
        assert_eq!(hw.shadow_layer_count, 7);
        assert!(hw.use_live_backdrop_brush);
        assert!(hw.use_body_gradient);

        let warp = resolve_glass_panel_render_plan(false, true, true);
        assert_eq!(warp.shadow_layer_count, 2);
        assert!(warp.use_live_backdrop_brush);
        assert!(!warp.use_body_gradient);

        let xf = compute_backdrop_brush_transform(
            PointF::new(-1920.0, -100.0),
            SizeF::new(1920.0, 1080.0),
            SizeF::new(1280.0, 720.0),
        );
        assert!((xf.m11 - 1.5).abs() < 1e-5);
        assert!((xf.m22 - 1.5).abs() < 1e-5);
        assert_eq!(xf.m31, -1920.0);
        assert_eq!(xf.m32, -100.0);
    }
}
