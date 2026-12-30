//! 聚光灯、点击水波纹、鼠标流光轨迹与 Track 2 虚拟光标 D2D 渲染引擎 (`spotlight_zoom/spotlight_render.rs`)。
//!
//! 职责边界（1:1 对照 `main:src/ui/SpotlightOverlayRenderer.cpp`）：
//! - 全屏暗幕挖洞：`ID2D1DeviceContext` 下走 GPU `Clear(dim)` + `D2D1_PRIMITIVE_BLEND_COPY` 单椭圆挖空 +
//!   `draw_safe_circle_stroke` 大半径可见弧段裁剪（防 D2D `DrawEllipse` >2048px 剖分悬崖），降级回退径向渐变；
//! - 3D 珍珠水晶球体主高光与底部反射弧光 + FadeOut 扩张双水波环；
//! - 3 款聚光灯动效：`inward_gravity` / `tactical_sonar` / `aurora_ripple`；
//! - 9 款鼠标流光风格：`stardust_orbs` / `aurora_ribbon` / `sonar_pulses` / `quantum_lens` /
//!   `tesla_arc` / `zen_ink` / `blueprint_grid` / `morning_dew` / `classic_comet`（彩虹 / 主题双色）；
//! - 9 款点击水波纹风格：`sparkle_burst` / `supernova` / `emp_discharge` / `ink_droplet` /
//!   `hexagon_lock` / `bubble_pop` / `target_pulse` / `soft_glow` / `mac_zoom` / `ripple_ring`（左/右/中键独立色）；
//! - Track 2 同步虚拟光标：黑白双底 2-Pass `DrawIconEx` + `extract_premultiplied_cursor_pixels_from_black_white`
//!   缓存提取与矢量箭头兜底，热点 0.0px 对齐顶层绘制。

use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use t3k_graphics::{ColorF, PointF, RectF, ThemePalette};
use t3k_overlays::{
    CinemaZoomInputPolicy, ClickRipple, SpotlightAnimState, TrailParticle, TrailParticleKind,
    hsl_to_rgb, resolve_spotlight_color,
};
use windows::Win32::Foundation::POINT;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    D2D1_GRADIENT_STOP, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, D2D1_ELLIPSE,
    D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2, D2D1_PRIMITIVE_BLEND_COPY,
    D2D1_PRIMITIVE_BLEND_SOURCE_OVER, D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES, ID2D1Bitmap,
    ID2D1DeviceContext, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetObjectW, HGDIOBJ, SelectObject,
};
use windows::Win32::UI::HiDpi::GetDpiForSystem;
use windows::Win32::UI::WindowsAndMessaging::{
    CURSORINFO, DI_NORMAL, DrawIconEx, GetCursorInfo, GetIconInfo, GetSystemMetrics, HCURSOR,
    HICON, ICONINFO, SM_CXCURSOR, SM_CYCURSOR,
};
use windows::core::Interface;
use windows_numerics::Vector2;

use crate::native_win::color_to_d2d;
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    draw_badge_pill_d2d, draw_ellipse, draw_line, fill_ellipse,
};
use crate::render::d2d::{SharedGraphics, rect_f};

/// 默认背景暗幕不透明度。
pub const DEFAULT_SPOTLIGHT_DIM_OPACITY: f32 = 0.58;
/// 最小/最大聚光灯半径 (DIP)。
pub const MIN_SPOTLIGHT_RADIUS: f32 = 48.0;
pub const MAX_SPOTLIGHT_RADIUS: f32 = 520.0;
/// 最小/最大背景弱化度。
pub const MIN_DIM_OPACITY: f32 = 0.15;
pub const MAX_DIM_OPACITY: f32 = 0.90;

/// 点击水波纹伴生星芒/火花微粒。
#[derive(Debug, Clone, Copy, Default)]
pub struct ClickSparkle {
    pub vx: f32,
    pub vy: f32,
    pub size: f32,
}

/// 1:1 富样式点击水波纹（支持 9 款风格与左/右/中键独立配色）。
#[derive(Debug, Clone)]
pub struct RichClickRipple {
    pub x: i32,
    pub y: i32,
    pub start_ms: u64,
    pub max_radius: f32,
    pub duration_ms: f32,
    pub style: String,
    pub color: String,
    pub sparklets: Vec<ClickSparkle>,
}

/// 1:1 富样式鼠标轨迹粒子（支持 9 款风格与彩虹/主题双色）。
#[derive(Debug, Clone)]
pub struct RichTrailParticle {
    pub x: i32,
    pub y: i32,
    pub time_ms: u64,
    pub kind: TrailParticleKind,
    pub size: f32,
    pub duration_ms: f32,
    pub color: String,
    pub hue: f32,
    pub extra: f32,
}

/// 纯 D2D 聚光灯场景描述（保持对外既有字段 100% 稳定兼容 `visual_snapshot_phase4`）。
#[derive(Debug, Clone)]
pub struct SpotlightRenderScene {
    pub canvas_size: (f32, f32),
    pub center_local: (f32, f32),
    pub radius_px: f32,
    pub dim_opacity: f32,
    pub anim_alpha: f32,
    pub focus_progress: f32,
    pub anim_state: SpotlightAnimState,
    pub ring_only_mode: bool,
    pub cinema_zoom_level: f32,
    pub spotlight_color_spec: String,
    pub accent_id: String,
    pub ui_scale: f32,
    pub now_ms: u64,
    pub ripples: Vec<ClickRipple>,
    pub trail: Vec<TrailParticle>,
    pub show_hint_pill: bool,
    pub clear_transparent: bool,
}

impl Default for SpotlightRenderScene {
    fn default() -> Self {
        Self {
            canvas_size: (1920.0, 1080.0),
            center_local: (960.0, 540.0),
            radius_px: 150.0,
            dim_opacity: DEFAULT_SPOTLIGHT_DIM_OPACITY,
            anim_alpha: 1.0,
            focus_progress: 1.0,
            anim_state: SpotlightAnimState::Holding,
            ring_only_mode: false,
            cinema_zoom_level: 1.0,
            spotlight_color_spec: "auto".to_string(),
            accent_id: "blue".to_string(),
            ui_scale: 1.0,
            now_ms: 0,
            ripples: Vec::new(),
            trail: Vec::new(),
            show_hint_pill: false,
            clear_transparent: true,
        }
    }
}

/// 扩展场景描述（承载 3+9+9 动效风格、脉冲/准星与 Track 2 同步虚拟光标，向后兼容 `SpotlightRenderScene`）。
#[derive(Debug, Clone)]
pub struct SpotlightRenderSceneEx {
    pub base: SpotlightRenderScene,
    pub scale_pulse: f32,
    pub reticle_angle: f32,
    pub hold_start_ms: u64,
    pub spotlight_anim_style: String,
    pub mouse_trail_style: String,
    pub mouse_trail_color_mode: String,
    pub cinema_zoom_cursor_only: bool,
    pub bounds_origin: (i32, i32),
    pub rich_ripples: Vec<RichClickRipple>,
    pub rich_trail: Vec<RichTrailParticle>,
    pub render_virtual_cursor: bool,
    pub virtual_cursor_screen_pos: (i32, i32),
    pub virtual_cursor_handle: usize,
}

impl From<SpotlightRenderScene> for SpotlightRenderSceneEx {
    fn from(base: SpotlightRenderScene) -> Self {
        Self {
            base,
            scale_pulse: 1.0,
            reticle_angle: 0.0,
            hold_start_ms: 0,
            spotlight_anim_style: "inward_gravity".to_string(),
            mouse_trail_style: "sonar_pulses".to_string(),
            mouse_trail_color_mode: "rainbow".to_string(),
            cinema_zoom_cursor_only: false,
            bounds_origin: (0, 0),
            rich_ripples: Vec::new(),
            rich_trail: Vec::new(),
            render_virtual_cursor: false,
            virtual_cursor_screen_pos: (0, 0),
            virtual_cursor_handle: 0,
        }
    }
}

#[inline]
fn v2(x: f32, y: f32) -> Vector2 {
    Vector2 { x, y }
}

/// 零掉帧大半径圆环绘制器（1:1 对照 `main:drawSafeCircleStroke`）：
/// 半径 <= 1200px 直走原生 `DrawEllipse`，超出后切换 128 段视口裁剪直线逼近，规避 D2D CPU 剖分悬崖。
#[allow(clippy::too_many_arguments)]
fn draw_safe_circle_stroke(
    rt: &ID2D1RenderTarget,
    cx: f32,
    cy: f32,
    radius: f32,
    stroke_width: f32,
    color: ColorF,
    surf_w: f32,
    surf_h: f32,
    max_corner_dist: f32,
) {
    if radius <= 0.5 || stroke_width <= 0.0 || color.a <= 0.002 {
        return;
    }
    if radius - stroke_width > max_corner_dist {
        return;
    }
    const NATIVE_SAFE_RADIUS: f32 = 1200.0;
    if radius <= NATIVE_SAFE_RADIUS {
        draw_ellipse(rt, PointF::new(cx, cy), radius, radius, stroke_width, color);
        return;
    }
    const SEGMENTS: usize = 128;
    const TWO_PI: f32 = std::f32::consts::TAU;
    let pad = stroke_width + 4.0;
    let min_x = -pad;
    let min_y = -pad;
    let max_x = surf_w + pad;
    let max_y = surf_h + pad;

    let Ok(brush) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let mut prev_x = cx + radius;
    let mut prev_y = cy;
    for i in 1..=SEGMENTS {
        let angle = (TWO_PI * i as f32) / SEGMENTS as f32;
        let cur_x = cx + angle.cos() * radius;
        let cur_y = cy + angle.sin() * radius;
        let seg_min_x = prev_x.min(cur_x);
        let seg_max_x = prev_x.max(cur_x);
        let seg_min_y = prev_y.min(cur_y);
        let seg_max_y = prev_y.max(cur_y);
        if seg_max_x >= min_x && seg_min_x <= max_x && seg_max_y >= min_y && seg_min_y <= max_y {
            unsafe {
                rt.DrawLine(v2(prev_x, prev_y), v2(cur_x, cur_y), &brush, stroke_width, None);
            }
        }
        prev_x = cur_x;
        prev_y = cur_y;
    }
}

#[derive(Clone)]
struct CachedVirtualCursorSprite {
    cursor_handle: usize,
    system_dpi: u32,
    width: i32,
    height: i32,
    hotspot_x: f32,
    hotspot_y: f32,
    premul_bgra: Vec<u8>,
}

fn virtual_cursor_cache() -> &'static Mutex<Option<CachedVirtualCursorSprite>> {
    static CACHE: OnceLock<Mutex<Option<CachedVirtualCursorSprite>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(None))
}

fn query_system_dpi_safe() -> u32 {
    let dpi = unsafe { GetDpiForSystem() };
    if (72..=480).contains(&dpi) {
        dpi
    } else {
        96
    }
}

/// 读取并缓存当前系统 `HCURSOR` 的黑白双底 2-Pass 预乘 BGRA 像素（含 XOR 反色 I-Beam 自动白描边）。
fn acquire_virtual_cursor_sprite(hcursor: HCURSOR) -> Option<CachedVirtualCursorSprite> {
    if hcursor.is_invalid() || hcursor.0.is_null() {
        return None;
    }
    let handle_key = hcursor.0 as usize;
    let sys_dpi = query_system_dpi_safe();

    if let Ok(guard) = virtual_cursor_cache().lock()
        && let Some(ref cached) = *guard
        && cached.cursor_handle == handle_key
        && cached.system_dpi == sys_dpi
    {
        return Some(cached.clone());
    }

    let mut ii = ICONINFO::default();
    if unsafe { GetIconInfo(HICON(hcursor.0), &mut ii) }.is_err() {
        return None;
    }

    struct GdiObjGuard(HGDIOBJ);
    impl Drop for GdiObjGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                unsafe {
                    let _ = DeleteObject(self.0);
                }
            }
        }
    }
    let _mask_guard = GdiObjGuard(HGDIOBJ(ii.hbmMask.0));
    let _color_guard = GdiObjGuard(HGDIOBJ(ii.hbmColor.0));

    let mut icon_w = 0i32;
    let mut icon_h = 0i32;
    let mut bm = BITMAP::default();
    if !ii.hbmColor.is_invalid()
        && !ii.hbmColor.0.is_null()
        && unsafe {
            GetObjectW(
                HGDIOBJ(ii.hbmColor.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast()),
            )
        } > 0
    {
        icon_w = bm.bmWidth;
        icon_h = bm.bmHeight.abs();
    } else if !ii.hbmMask.is_invalid()
        && !ii.hbmMask.0.is_null()
        && unsafe {
            GetObjectW(
                HGDIOBJ(ii.hbmMask.0),
                std::mem::size_of::<BITMAP>() as i32,
                Some((&mut bm as *mut BITMAP).cast()),
            )
        } > 0
    {
        icon_w = bm.bmWidth;
        icon_h = (bm.bmHeight.abs() / 2).max(1);
    }
    if icon_w <= 0 || icon_h <= 0 {
        icon_w = unsafe { GetSystemMetrics(SM_CXCURSOR) }.max(16);
        icon_h = unsafe { GetSystemMetrics(SM_CYCURSOR) }.max(16);
    }
    icon_w = icon_w.clamp(8, 256);
    icon_h = icon_h.clamp(8, 256);

    let mem_dc = unsafe { CreateCompatibleDC(None) };
    if mem_dc.is_invalid() {
        return None;
    }
    struct DcGuard(windows::Win32::Graphics::Gdi::HDC);
    impl Drop for DcGuard {
        fn drop(&mut self) {
            if !self.0.is_invalid() {
                unsafe {
                    let _ = DeleteDC(self.0);
                }
            }
        }
    }
    let _dc_guard = DcGuard(mem_dc);

    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: icon_w,
            biHeight: -icon_h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut dib_bits: *mut c_void = std::ptr::null_mut();
    let Ok(dib) =
        (unsafe { CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut dib_bits, None, 0) })
    else {
        return None;
    };
    let _dib_guard = GdiObjGuard(HGDIOBJ(dib.0));
    if dib_bits.is_null() {
        return None;
    }

    let prev = unsafe { SelectObject(mem_dc, HGDIOBJ(dib.0)) };
    let byte_count = (icon_w as usize) * (icon_h as usize) * 4;
    let mut on_black = vec![0u8; byte_count];
    let mut on_white = vec![0u8; byte_count];

    unsafe {
        std::ptr::write_bytes(dib_bits.cast::<u8>(), 0x00, byte_count);
    }
    let ok_black =
        unsafe { DrawIconEx(mem_dc, 0, 0, HICON(hcursor.0), icon_w, icon_h, 0, None, DI_NORMAL) }
            .is_ok();
    let _ = unsafe { GdiFlush() };
    if ok_black {
        unsafe {
            std::ptr::copy_nonoverlapping(dib_bits.cast::<u8>(), on_black.as_mut_ptr(), byte_count);
        }
    }

    unsafe {
        std::ptr::write_bytes(dib_bits.cast::<u8>(), 0xFF, byte_count);
    }
    let ok_white =
        unsafe { DrawIconEx(mem_dc, 0, 0, HICON(hcursor.0), icon_w, icon_h, 0, None, DI_NORMAL) }
            .is_ok();
    let _ = unsafe { GdiFlush() };
    if ok_white {
        unsafe {
            std::ptr::copy_nonoverlapping(dib_bits.cast::<u8>(), on_white.as_mut_ptr(), byte_count);
        }
    }

    if !prev.is_invalid() {
        unsafe {
            let _ = SelectObject(mem_dc, prev);
        }
    }
    if !ok_black || !ok_white {
        return None;
    }

    let (extracted, premul_bgra) =
        CinemaZoomInputPolicy::extract_premultiplied_cursor_pixels_from_black_white(
            &on_black,
            &on_white,
            icon_w as usize,
            icon_h as usize,
        );
    if !extracted.has_visible_pixels || premul_bgra.len() != byte_count {
        return None;
    }

    let sprite = CachedVirtualCursorSprite {
        cursor_handle: handle_key,
        system_dpi: sys_dpi,
        width: icon_w,
        height: icon_h,
        hotspot_x: ii.xHotspot as f32,
        hotspot_y: ii.yHotspot as f32,
        premul_bgra,
    };
    if let Ok(mut guard) = virtual_cursor_cache().lock() {
        *guard = Some(sprite.clone());
    }
    Some(sprite)
}

/// 矢量箭头光标兜底绘制（尖端严格锁定 `(hot_local_x, hot_local_y)` = 0.0px 偏移）。
fn draw_fallback_vector_cursor(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    hot_x: f32,
    hot_y: f32,
    dpi_scale: f32,
    zoom: f32,
) {
    let safe_z = zoom.max(1.0);
    let s = dpi_scale.clamp(1.0, 3.0) / safe_z;
    let Ok(geo) = (unsafe { gfx.d2d_factory.CreatePathGeometry() }) else {
        return;
    };
    let Ok(sink) = (unsafe { geo.Open() }) else {
        return;
    };
    let pts = [
        v2(hot_x, hot_y),
        v2(hot_x, hot_y + 18.0 * s),
        v2(hot_x + 4.4 * s, hot_y + 13.8 * s),
        v2(hot_x + 7.6 * s, hot_y + 20.6 * s),
        v2(hot_x + 10.2 * s, hot_y + 19.3 * s),
        v2(hot_x + 7.0 * s, hot_y + 12.6 * s),
        v2(hot_x + 12.8 * s, hot_y + 12.6 * s),
    ];
    unsafe {
        sink.BeginFigure(pts[0], D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&pts[1..]);
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        if sink.Close().is_err() {
            return;
        }
        if let Ok(fill) = rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.98)), None) {
            rt.FillGeometry(&geo, &fill, None);
        }
        if let Ok(stroke) =
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.06, 0.07, 0.09, 0.96)), None)
        {
            rt.DrawGeometry(&geo, &stroke, (1.45 * s).max(0.6), None);
        }
    }
}

/// 顶层绘制 Track 2 电影放大同步虚拟光标（真实系统光标位图 + 高对比矢量箭头兜底）。
fn draw_virtual_cursor(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    scene: &SpotlightRenderSceneEx,
) {
    let zoom = scene.base.cinema_zoom_level.max(1.0);
    let point_dpi = scene.base.ui_scale.clamp(1.0, 3.0);

    let mut hcur = if scene.virtual_cursor_handle != 0 {
        HCURSOR(scene.virtual_cursor_handle as *mut c_void)
    } else {
        HCURSOR::default()
    };
    if hcur.is_invalid() || hcur.0.is_null() {
        let mut ci = CURSORINFO {
            cbSize: std::mem::size_of::<CURSORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetCursorInfo(&mut ci) }.is_ok() && !ci.hCursor.0.is_null() {
            hcur = ci.hCursor;
        }
    }

    if let Some(sprite) = acquire_virtual_cursor_sprite(hcur) {
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let sz = D2D_SIZE_U {
            width: sprite.width as u32,
            height: sprite.height as u32,
        };
        if let Ok(bmp) = unsafe {
            rt.CreateBitmap(
                sz,
                Some(sprite.premul_bgra.as_ptr().cast()),
                (sprite.width * 4) as u32,
                &props,
            )
        } {
            let sys_dpi_scale = (sprite.system_dpi as f32 / 96.0).max(1.0);
            let dpi_ratio = (point_dpi / sys_dpi_scale).clamp(0.5, 2.5);
            let draw_rc = CinemaZoomInputPolicy::compute_virtual_cursor_draw_rect(
                scene.virtual_cursor_screen_pos,
                scene.bounds_origin,
                sprite.hotspot_x * dpi_ratio,
                sprite.hotspot_y * dpi_ratio,
                sprite.width as f32 * dpi_ratio,
                sprite.height as f32 * dpi_ratio,
                zoom,
            );
            let dst = rect_f(draw_rc.left, draw_rc.top, draw_rc.right, draw_rc.bottom);
            unsafe {
                let bmp_ref: &ID2D1Bitmap = &bmp;
                rt.DrawBitmap(
                    bmp_ref,
                    Some(&dst),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    None,
                );
            }
            return;
        }
    }

    let hot_x = (scene.virtual_cursor_screen_pos.0 - scene.bounds_origin.0) as f32;
    let hot_y = (scene.virtual_cursor_screen_pos.1 - scene.bounds_origin.1) as f32;
    draw_fallback_vector_cursor(gfx, rt, hot_x, hot_y, point_dpi, zoom);
}

/// 纯 D2D 聚光灯场景渲染器（向后兼容旧 `SpotlightRenderScene` 入口）。
pub fn render_spotlight_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    scene: &SpotlightRenderScene,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
) {
    let ex = SpotlightRenderSceneEx::from(scene.clone());
    render_spotlight_scene_ex_d2d(gfx, rt, &ex, palette, i18n);
}

/// 纯 D2D 聚光灯/点击波纹/流光轨迹/Track 2 虚拟光标完整场景渲染器。
pub fn render_spotlight_scene_ex_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    ex: &SpotlightRenderSceneEx,
    palette: &ThemePalette,
    i18n: &OverlayI18n,
) {
    let scene = &ex.base;
    let w = scene.canvas_size.0.max(1.0);
    let h = scene.canvas_size.1.max(1.0);
    let s = scene.ui_scale.clamp(0.75, 4.0);
    let cx = scene.center_local.0;
    let cy = scene.center_local.1;
    let alpha = scene.anim_alpha.clamp(0.0, 1.0);
    let accent = resolve_spotlight_color(
        &scene.spotlight_color_spec,
        &scene.accent_id,
        palette.is_dark,
        1.0,
    );

    if scene.clear_transparent {
        unsafe {
            rt.Clear(Some(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.0))));
        }
    }

    let is_cursor_only =
        ex.cinema_zoom_cursor_only || (!scene.ring_only_mode && scene.cinema_zoom_level > 1.01);

    // ─────────────────────────────────────────────────────────────────────────
    // 1. 聚光灯主体（全屏暗幕 PRIMITIVE_BLEND_COPY 挖洞 + 3D 珍珠球体 + 3 款动效 / 伴随光环）
    // ─────────────────────────────────────────────────────────────────────────
    if scene.anim_state != SpotlightAnimState::Idle && !is_cursor_only && alpha > 0.01 {
        if scene.ring_only_mode {
            let ring_zoom_scale =
                CinemaZoomInputPolicy::compute_zoom_compensated_ring_scale(scene.cinema_zoom_level);
            let u = s * ring_zoom_scale;
            let ring_r = 18.0 * u;
            let halo_r = 24.0 * u;
            draw_ellipse(
                rt,
                PointF::new(cx, cy),
                halo_r,
                halo_r,
                (5.0 * u).max(1.0),
                accent.with_alpha(0.28 * alpha),
            );
            draw_ellipse(
                rt,
                PointF::new(cx, cy),
                ring_r,
                ring_r,
                (2.2 * u).max(0.8),
                accent.with_alpha(0.88 * alpha),
            );
            draw_ellipse(
                rt,
                PointF::new(cx, cy),
                (ring_r - 1.5 * u).max(2.0),
                (ring_r - 1.5 * u).max(2.0),
                (1.0 * u).max(0.6),
                ColorF::rgba(1.0, 1.0, 1.0, 0.48 * alpha),
            );
        } else {
            let base_radius =
                (scene.radius_px * s).clamp(MIN_SPOTLIGHT_RADIUS * 0.5, MAX_SPOTLIGHT_RADIUS * s);
            let radius = base_radius * ex.scale_pulse.max(0.1);
            let dim_a = (scene.dim_opacity.clamp(MIN_DIM_OPACITY, MAX_DIM_OPACITY) * alpha)
                .clamp(0.0, 0.94);

            let max_dx = cx.max(w - cx);
            let max_dy = cy.max(h - cy);
            let max_corner_dist = (max_dx * max_dx + max_dy * max_dy).sqrt();

            // 1.1 GPU 硬件 Clear(dimColor) + D2D1_PRIMITIVE_BLEND_COPY 单椭圆挖空 + 光学柔边描边
            if radius < max_corner_dist + 2.0 {
                if let Ok(dc) = rt.cast::<ID2D1DeviceContext>() {
                    unsafe {
                        dc.Clear(Some(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, dim_a))));
                        if radius > 0.5
                            && let Ok(hole_brush) = dc.CreateSolidColorBrush(
                                &color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.0)),
                                None,
                            )
                        {
                            dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_COPY);
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: v2(cx, cy),
                                    radiusX: radius,
                                    radiusY: radius,
                                },
                                &hole_brush,
                            );
                            dc.SetPrimitiveBlend(D2D1_PRIMITIVE_BLEND_SOURCE_OVER);
                        }
                    }
                    if radius > 0.5 {
                        draw_safe_circle_stroke(
                            rt,
                            cx,
                            cy,
                            radius + 0.8 * s,
                            2.0 * s,
                            ColorF::rgba(0.0, 0.0, 0.0, dim_a * 0.32),
                            w,
                            h,
                            max_corner_dist,
                        );
                    }
                } else {
                    // 非 DeviceContext 降级回退径向渐变压暗
                    let outer_r = (radius * 1.24).max(radius + 18.0 * s);
                    let inner_stop = (radius * 0.72 / outer_r).clamp(0.10, 0.78);
                    let dim_stops = [
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.0)),
                        },
                        D2D1_GRADIENT_STOP {
                            position: inner_stop,
                            color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.0)),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, dim_a)),
                        },
                    ];
                    unsafe {
                        if let Ok(sc) = rt.CreateGradientStopCollection(
                            &dim_stops,
                            D2D1_GAMMA_2_2,
                            D2D1_EXTEND_MODE_CLAMP,
                        ) && let Ok(radial) = rt.CreateRadialGradientBrush(
                            &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                                center: v2(cx, cy),
                                gradientOriginOffset: v2(0.0, 0.0),
                                radiusX: outer_r,
                                radiusY: outer_r,
                            },
                            None,
                            &sc,
                        ) {
                            rt.FillRectangle(&rect_f(0.0, 0.0, w, h), &radial);
                        }
                    }
                }
            }

            // 1.2 3D 晶莹珍珠水晶球体 + 底部环境反射弧光
            let is_fade_out = scene.anim_state == SpotlightAnimState::FadeOut;
            let sphere_fade = if is_fade_out {
                (1.0 - scene.focus_progress).clamp(0.0, 1.0).powi(3)
            } else {
                1.0
            };
            let sphere_alpha = alpha * sphere_fade;
            let inner_disc_r = if is_fade_out {
                base_radius * (1.0 + scene.focus_progress * 0.45)
            } else {
                radius
            };
            if inner_disc_r > 4.0 && sphere_alpha > 0.015 {
                let r = accent.r;
                let g = accent.g;
                let b = accent.b;
                // 1:1 复刻 main:SpotlightOverlay.cpp::ensureSphereGradientBrushesLocked 五段球体折射渐变
                let sphere_stops = [
                    D2D1_GRADIENT_STOP {
                        position: 0.0,
                        color: color_to_d2d(ColorF::rgba(
                            (r * 1.35 + 0.15).min(1.0),
                            (g * 1.35 + 0.15).min(1.0),
                            (b * 1.35 + 0.15).min(1.0),
                            0.28 * sphere_alpha,
                        )),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.28,
                        color: color_to_d2d(ColorF::rgba(
                            (r * 1.15).min(1.0),
                            (g * 1.15).min(1.0),
                            (b * 1.15).min(1.0),
                            0.20 * sphere_alpha,
                        )),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.68,
                        color: color_to_d2d(ColorF::rgba(r, g, b, 0.14 * sphere_alpha)),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 0.92,
                        color: color_to_d2d(ColorF::rgba(
                            r * 0.65,
                            g * 0.65,
                            b * 0.65,
                            0.16 * sphere_alpha,
                        )),
                    },
                    D2D1_GRADIENT_STOP {
                        position: 1.0,
                        color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.0)),
                    },
                ];
                unsafe {
                    if let Ok(sc) = rt.CreateGradientStopCollection(
                        &sphere_stops,
                        D2D1_GAMMA_2_2,
                        D2D1_EXTEND_MODE_CLAMP,
                    ) && let Ok(brush) = rt.CreateRadialGradientBrush(
                        &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                            center: v2(cx, cy),
                            gradientOriginOffset: v2(-inner_disc_r * 0.32, -inner_disc_r * 0.32),
                            radiusX: inner_disc_r,
                            radiusY: inner_disc_r,
                        },
                        None,
                        &sc,
                    ) {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: v2(cx, cy),
                                radiusX: inner_disc_r,
                                radiusY: inner_disc_r,
                            },
                            &brush,
                        );
                    }
                }
                if !is_fade_out || sphere_alpha > 0.12 {
                    // 1:1 复刻 main 三段底部环境反射弧光渐变（无外圈硬边描线）
                    let bounce_stops = [
                        D2D1_GRADIENT_STOP {
                            position: 0.0,
                            color: color_to_d2d(ColorF::rgba(
                                (r * 1.15).min(1.0),
                                (g * 1.15).min(1.0),
                                (b * 1.15).min(1.0),
                                0.12 * sphere_alpha,
                            )),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 0.60,
                            color: color_to_d2d(ColorF::rgba(r, g, b, 0.06 * sphere_alpha)),
                        },
                        D2D1_GRADIENT_STOP {
                            position: 1.0,
                            color: color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.0)),
                        },
                    ];
                    let bx = cx + inner_disc_r * 0.20;
                    let by = cy + inner_disc_r * 0.28;
                    let br = inner_disc_r * 0.65;
                    unsafe {
                        if let Ok(sc) = rt.CreateGradientStopCollection(
                            &bounce_stops,
                            D2D1_GAMMA_2_2,
                            D2D1_EXTEND_MODE_CLAMP,
                        ) && let Ok(b_brush) = rt.CreateRadialGradientBrush(
                            &D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
                                center: v2(bx, by),
                                gradientOriginOffset: v2(0.0, 0.0),
                                radiusX: br,
                                radiusY: br,
                            },
                            None,
                            &sc,
                        ) {
                            rt.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: v2(cx, cy),
                                    radiusX: inner_disc_r,
                                    radiusY: inner_disc_r,
                                },
                                &b_brush,
                            );
                        }
                    }
                }
            }

            // 1.3 退场扩张双层水波环
            if is_fade_out {
                let rip_fade = (1.0 - scene.focus_progress).clamp(0.0, 1.0).powi(2);
                let rip1_r = radius + scene.focus_progress * 260.0 * s;
                let rip1_a = rip_fade * 0.45 * alpha;
                if rip1_a > 0.015 {
                    draw_safe_circle_stroke(
                        rt,
                        cx,
                        cy,
                        rip1_r,
                        2.2 * s,
                        accent.with_alpha(rip1_a),
                        w,
                        h,
                        max_corner_dist,
                    );
                }
                let rip2_r = radius + scene.focus_progress.powf(1.15) * 140.0 * s;
                let rip2_a = rip_fade * 0.30 * alpha;
                if rip2_a > 0.015 {
                    let bright = ColorF::rgba(
                        (accent.r * 1.15).min(1.0),
                        (accent.g * 1.15).min(1.0),
                        (accent.b * 1.15).min(1.0),
                        rip2_a,
                    );
                    draw_safe_circle_stroke(
                        rt,
                        cx,
                        cy,
                        rip2_r,
                        1.5 * s,
                        bright,
                        w,
                        h,
                        max_corner_dist,
                    );
                }
            }

            // 1.4 3 款聚光灯入场/驻留动效
            match ex.spotlight_anim_style.as_str() {
                "tactical_sonar" => {
                    if scene.anim_state == SpotlightAnimState::FadeIn {
                        for i in 1..=3 {
                            let prog = (scene.focus_progress * 1.6 + i as f32 * 0.28) % 1.0;
                            let rr = radius + prog * 85.0 * s;
                            let ra = (1.0 - prog) * 0.65 * alpha;
                            if ra > 0.02 {
                                draw_safe_circle_stroke(
                                    rt,
                                    cx,
                                    cy,
                                    rr,
                                    1.5 * s,
                                    accent.with_alpha(ra),
                                    w,
                                    h,
                                    max_corner_dist,
                                );
                            }
                        }
                    } else if scene.anim_state == SpotlightAnimState::Holding {
                        let hold_el = scene.now_ms.saturating_sub(ex.hold_start_ms) as f32;
                        let wave_cycle = (hold_el / 700.0) % 1.0;
                        let wave_r = radius + wave_cycle * 50.0 * s;
                        let wave_a = (1.0 - wave_cycle) * 0.35 * alpha;
                        if wave_a > 0.02 {
                            draw_safe_circle_stroke(
                                rt,
                                cx,
                                cy,
                                wave_r,
                                1.2 * s,
                                accent.with_alpha(wave_a),
                                w,
                                h,
                                max_corner_dist,
                            );
                        }
                    }
                    let reticle_offset = radius + 8.0 * s;
                    let arm_len = 10.0 * s;
                    let col = accent.with_alpha(0.95 * alpha);
                    for ang in [45.0_f32, 135.0, 225.0, 315.0] {
                        let rad = (ang + ex.reticle_angle).to_radians();
                        let rx_c = cx + rad.cos() * reticle_offset;
                        let ry_c = cy + rad.sin() * reticle_offset;
                        let tan_rad = rad + std::f32::consts::FRAC_PI_2;
                        let tx = tan_rad.cos() * arm_len * 0.5;
                        let ty = tan_rad.sin() * arm_len * 0.5;
                        let rx = rad.cos() * arm_len * 0.5;
                        let ry = rad.sin() * arm_len * 0.5;
                        draw_line(
                            rt,
                            PointF::new(rx_c - tx, ry_c - ty),
                            PointF::new(rx_c + tx, ry_c + ty),
                            2.0 * s,
                            col,
                        );
                        draw_line(
                            rt,
                            PointF::new(rx_c, ry_c),
                            PointF::new(rx_c + rx, ry_c + ry),
                            2.0 * s,
                            col,
                        );
                    }
                }
                "aurora_ripple" => {
                    if scene.anim_state == SpotlightAnimState::FadeIn {
                        for i in 1..=2 {
                            let rip_prog = (scene.focus_progress * 1.4 - (i - 1) as f32 * 0.28)
                                .clamp(0.0, 1.0);
                            if rip_prog > 0.0 {
                                let rr = radius + rip_prog * 45.0 * s;
                                let ra = (1.0 - rip_prog) * 0.55 * alpha;
                                draw_safe_circle_stroke(
                                    rt,
                                    cx,
                                    cy,
                                    rr,
                                    2.0 * s,
                                    accent.with_alpha(ra),
                                    w,
                                    h,
                                    max_corner_dist,
                                );
                            }
                        }
                    }
                    let breathe = if scene.anim_state == SpotlightAnimState::Holding {
                        let hold_el = scene.now_ms.saturating_sub(ex.hold_start_ms) as f32;
                        0.85 + 0.15 * (hold_el * 0.006).sin()
                    } else {
                        1.0
                    };
                    draw_safe_circle_stroke(
                        rt,
                        cx,
                        cy,
                        radius + 3.0 * s,
                        6.0 * s,
                        accent.with_alpha(0.32 * breathe * alpha),
                        w,
                        h,
                        max_corner_dist,
                    );
                }
                _ => {
                    // inward_gravity（默认）：双层向心引力超聚焦环
                    if scene.anim_state == SpotlightAnimState::FadeIn {
                        let inv1 = (1.0 - scene.focus_progress).clamp(0.0, 1.0);
                        let r1 = radius + inv1.powf(1.4) * 140.0 * s;
                        let a1 = (0.35 + 0.65 * scene.focus_progress) * alpha;
                        if a1 > 0.02 {
                            draw_safe_circle_stroke(
                                rt,
                                cx,
                                cy,
                                r1,
                                2.0 * s,
                                accent.with_alpha(a1 * 0.95),
                                w,
                                h,
                                max_corner_dist,
                            );
                        }
                        let inv2 = (1.0 - scene.focus_progress * 1.2).clamp(0.0, 1.0);
                        let r2 = radius + inv2.powf(1.1) * 220.0 * s;
                        let a2 = (0.20 + 0.50 * scene.focus_progress) * alpha;
                        if a2 > 0.02 {
                            draw_safe_circle_stroke(
                                rt,
                                cx,
                                cy,
                                r2,
                                1.2 * s,
                                accent.with_alpha(a2 * 0.60),
                                w,
                                h,
                                max_corner_dist,
                            );
                        }
                    }
                }
            }
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 2. 9 款鼠标流光轨迹渲染
    // ─────────────────────────────────────────────────────────────────────────
    render_mouse_trail(rt, ex, palette, s);

    // ─────────────────────────────────────────────────────────────────────────
    // 3. 9 款点击水波纹特效渲染（支持三键独立配色）
    // ─────────────────────────────────────────────────────────────────────────
    render_click_ripples(rt, ex, palette, accent, s);

    // ─────────────────────────────────────────────────────────────────────────
    // 4. 底部 16 语种微晶快捷键提示条（仅全屏经典聚光灯态展示）
    // ─────────────────────────────────────────────────────────────────────────
    if scene.show_hint_pill
        && scene.anim_state != SpotlightAnimState::Idle
        && !scene.ring_only_mode
        && !is_cursor_only
        && alpha > 0.15
    {
        let hint = i18n.tr(
            "滚轮调径 · Alt+滚轮调暗 · Esc 退出",
            "Scroll: Resize · Alt+Scroll: Dim · Esc: Exit",
        );
        let pill_w = (hint.chars().count() as f32 * 9.8 * s + 34.0 * s).clamp(240.0 * s, w - 32.0);
        let pill_h = 30.0 * s;
        let pill_x = ((w - pill_w) * 0.5).max(16.0);
        let pill_y = (h - 54.0 * s).max(16.0);
        draw_badge_pill_d2d(
            gfx,
            rt,
            RectF::from_xywh(pill_x, pill_y, pill_w, pill_h),
            10.0 * s,
            &hint,
            palette.panel_bg.with_alpha(0.88 * alpha),
            Some(palette.chip_border.with_alpha(0.75 * alpha)),
            palette.primary_text.with_alpha(0.96 * alpha),
            12.2 * s,
            i18n,
        );
    }

    // ─────────────────────────────────────────────────────────────────────────
    // 5. Track 2 电影放大同步虚拟光标（始终绘制在最顶层，热点 0.0px 对齐）
    // ─────────────────────────────────────────────────────────────────────────
    if ex.render_virtual_cursor {
        draw_virtual_cursor(gfx, rt, ex);
    }
}

fn render_mouse_trail(
    rt: &ID2D1RenderTarget,
    ex: &SpotlightRenderSceneEx,
    palette: &ThemePalette,
    s: f32,
) {
    let scene = &ex.base;
    if !ex.rich_trail.is_empty() {
        let style = ex.mouse_trail_style.as_str();
        let is_rainbow = ex.mouse_trail_color_mode == "rainbow";
        let trail = &ex.rich_trail;
        let resolve_c = |spec: &str, hue: f32, sat: f32, lit: f32, op: f32| -> ColorF {
            if is_rainbow {
                hsl_to_rgb(hue, sat, lit, op)
            } else {
                resolve_spotlight_color(spec, &scene.accent_id, palette.is_dark, op)
            }
        };

        match style {
            "stardust_orbs" => {
                for p in trail {
                    let el = scene.now_ms.saturating_sub(p.time_ms) as f32;
                    let prog = (el / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
                    let op = (1.0 - prog) * (1.0 - prog) * 0.90;
                    if op <= 0.01 {
                        continue;
                    }
                    let r = p.size * (1.0 - prog * 0.45);
                    let px = p.x as f32;
                    let py = p.y as f32;
                    if p.kind == TrailParticleKind::OrbMain {
                        fill_ellipse(
                            rt,
                            PointF::new(px, py),
                            r + 2.0,
                            r + 2.0,
                            resolve_c(&p.color, p.hue, 0.85, 0.65, op * 0.35),
                        );
                    }
                    fill_ellipse(
                        rt,
                        PointF::new(px, py),
                        r,
                        r,
                        resolve_c(&p.color, p.hue, 0.85, 0.60, op),
                    );
                }
            }
            "aurora_ribbon" => {
                for (i, p) in trail.iter().enumerate() {
                    if let Some(next_p) = trail.get(i + 1) {
                        let el = scene.now_ms.saturating_sub(p.time_ms) as f32;
                        let prog = (el / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
                        let op = (1.0 - prog) * 0.75;
                        let px = p.x as f32;
                        let py = p.y as f32;
                        let nx = next_p.x as f32;
                        let ny = next_p.y as f32;
                        let dist = ((nx - px).powi(2) + (ny - py).powi(2)).sqrt();
                        if op > 0.01 && dist < 180.0 * s && dist > 1.0 {
                            let stroke = (2.2 * s * (1.0 - prog * 0.6)).max(0.8 * s);
                            draw_line(
                                rt,
                                PointF::new(px, py),
                                PointF::new(nx, ny),
                                stroke,
                                resolve_c(&p.color, p.hue, 0.85, 0.62, op),
                            );
                        }
                    }
                }
            }
            "sonar_pulses" => {
                for p in trail {
                    let el = scene.now_ms.saturating_sub(p.time_ms) as f32;
                    let prog = (el / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
                    let ease = 1.0 - (1.0 - prog).powf(2.5);
                    let r = 3.0 * s + p.size * ease;
                    let op = (1.0 - ease) * 0.80;
                    if op > 0.01 {
                        draw_ellipse(
                            rt,
                            PointF::new(p.x as f32, p.y as f32),
                            r,
                            r,
                            (1.5 * s * (1.0 - ease * 0.6)).max(0.6 * s),
                            resolve_c(&p.color, p.hue, 0.85, 0.60, op),
                        );
                    }
                }
            }
            "quantum_lens" => {
                for p in trail {
                    let el = scene.now_ms.saturating_sub(p.time_ms) as f32;
                    let prog = (el / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
                    let op = (1.0 - prog) * 0.85;
                    if op <= 0.01 {
                        continue;
                    }
                    let px = p.x as f32;
                    let py = p.y as f32;
                    fill_ellipse(
                        rt,
                        PointF::new(px, py),
                        2.2 * s,
                        2.2 * s,
                        resolve_c(&p.color, p.hue, 0.90, 0.65, op),
                    );
                    let ang = p.extra.to_radians() + prog * std::f32::consts::TAU;
                    let dist = p.size * (1.0 - prog * 0.3);
                    fill_ellipse(
                        rt,
                        PointF::new(px + ang.cos() * dist, py + ang.sin() * dist),
                        1.6 * s,
                        1.6 * s,
                        resolve_c(&p.color, p.hue + 60.0, 0.95, 0.70, op * 0.9),
                    );
                }
            }
            "tesla_arc" => {
                for (i, p) in trail.iter().enumerate() {
                    let el = scene.now_ms.saturating_sub(p.time_ms) as f32;
                    let prog = (el / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
                    let op = (1.0 - prog) * 0.95;
                    if op <= 0.01 {
                        continue;
                    }
                    let px = p.x as f32;
                    let py = p.y as f32;
                    let c = resolve_c(&p.color, p.hue, 0.95, 0.65, op);
                    let glow = resolve_c(&p.color, p.hue, 0.95, 0.70, op * 0.45);
                    let core = if is_rainbow {
                        hsl_to_rgb(p.hue, 0.70, 0.92, op)
                    } else {
                        ColorF::rgba(1.0, 1.0, 1.0, op * 0.95)
                    };
                    fill_ellipse(rt, PointF::new(px, py), 4.2 * s, 4.2 * s, glow);
                    fill_ellipse(rt, PointF::new(px, py), p.size, p.size, core);
                    if let Some(next_p) = trail.get(i + 1) {
                        let nx = next_p.x as f32;
                        let ny = next_p.y as f32;
                        let dist = ((nx - px).powi(2) + (ny - py).powi(2)).sqrt();
                        if dist < 180.0 * s && dist > 1.0 {
                            let mx = (px + nx) * 0.5 + p.extra;
                            let my = (py + ny) * 0.5 - p.extra;
                            draw_line(rt, PointF::new(px, py), PointF::new(mx, my), 3.2 * s, glow);
                            draw_line(rt, PointF::new(mx, my), PointF::new(nx, ny), 3.2 * s, glow);
                            draw_line(rt, PointF::new(px, py), PointF::new(mx, my), 1.5 * s, c);
                            draw_line(rt, PointF::new(mx, my), PointF::new(nx, ny), 1.5 * s, c);
                        }
                    }
                }
            }
            "zen_ink" => {
                for p in trail {
                    let el = scene.now_ms.saturating_sub(p.time_ms) as f32;
                    let prog = (el / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
                    let ease = 1.0 - (1.0 - prog).powi(2);
                    let op = (1.0 - ease) * 0.40;
                    if op > 0.01 {
                        let r = p.size * (1.0 + ease * 0.5);
                        fill_ellipse(
                            rt,
                            PointF::new(p.x as f32, p.y as f32),
                            r,
                            r,
                            resolve_c(&p.color, p.hue, 0.40, 0.35, op),
                        );
                    }
                }
            }
            "blueprint_grid" => {
                for p in trail {
                    let el = scene.now_ms.saturating_sub(p.time_ms) as f32;
                    let prog = (el / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
                    let op = (1.0 - prog) * 0.85;
                    if op <= 0.01 {
                        continue;
                    }
                    let px = p.x as f32;
                    let py = p.y as f32;
                    let c = resolve_c(&p.color, p.hue, 0.80, 0.60, op);
                    let len = 6.0 * s;
                    let bh = 1.5 * s;
                    draw_line(rt, PointF::new(px - len, py), PointF::new(px + len, py), 1.0 * s, c);
                    draw_line(rt, PointF::new(px, py - len), PointF::new(px, py + len), 1.0 * s, c);
                    if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(c), None) } {
                        unsafe {
                            rt.DrawRectangle(&rect_f(px - bh, py - bh, px + bh, py + bh), &br, 1.0 * s, None);
                        }
                    }
                }
            }
            "morning_dew" => {
                for p in trail {
                    let el = scene.now_ms.saturating_sub(p.time_ms) as f32;
                    let prog = (el / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
                    let op = (1.0 - prog) * 0.65;
                    if op <= 0.01 {
                        continue;
                    }
                    let px = p.x as f32;
                    let py = p.y as f32 - prog * 14.0 * s;
                    let r = p.size * (1.0 - prog * 0.3);
                    draw_ellipse(
                        rt,
                        PointF::new(px, py),
                        r,
                        r,
                        1.2 * s,
                        resolve_c(&p.color, p.hue, 0.80, 0.70, op),
                    );
                    fill_ellipse(
                        rt,
                        PointF::new(px - r * 0.35, py - r * 0.35),
                        1.0 * s,
                        1.0 * s,
                        ColorF::rgba(1.0, 1.0, 1.0, op * 0.8),
                    );
                }
            }
            _ => {
                // classic_comet
                for (i, p) in trail.iter().enumerate() {
                    let el = scene.now_ms.saturating_sub(p.time_ms) as f32;
                    let prog = (el / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
                    let op = (1.0 - prog) * (1.0 - prog) * 0.85;
                    if op <= 0.01 {
                        continue;
                    }
                    let r = p.size * (1.0 - prog * 0.65);
                    let px = p.x as f32;
                    let py = p.y as f32;
                    let c = resolve_c(&p.color, p.hue, 0.85, 0.60, op);
                    fill_ellipse(rt, PointF::new(px, py), r, r, c);
                    if let Some(next_p) = trail.get(i + 1) {
                        let nx = next_p.x as f32;
                        let ny = next_p.y as f32;
                        let dist = ((nx - px).powi(2) + (ny - py).powi(2)).sqrt();
                        if dist < 180.0 * s && dist > 1.0 {
                            draw_line(rt, PointF::new(px, py), PointF::new(nx, ny), r * 1.5, c);
                        }
                    }
                }
            }
        }
        return;
    }

    // 兼容旧版快照/测试 `scene.trail` 回退绘制
    for (idx, p) in scene.trail.iter().enumerate() {
        let el = scene.now_ms.saturating_sub(p.time_ms) as f32;
        let prog = (el / p.duration_ms.max(1.0)).clamp(0.0, 1.0);
        let op = (1.0 - prog) * (1.0 - prog) * 0.82;
        if op <= 0.01 {
            continue;
        }
        let col = hsl_to_rgb(((idx as f32) * 26.0) % 360.0, 0.86, 0.62, op);
        let px = p.x as f32;
        let py = p.y as f32;
        match p.kind {
            TrailParticleKind::SonarRing => {
                let r = 4.0 * s + p.size * prog;
                draw_ellipse(rt, PointF::new(px, py), r, r, 1.5 * s, col);
            }
            _ => {
                let r = (p.size * (1.0 - prog * 0.5)).max(1.5);
                fill_ellipse(rt, PointF::new(px, py), r, r, col);
            }
        }
    }
}

fn render_click_ripples(
    rt: &ID2D1RenderTarget,
    ex: &SpotlightRenderSceneEx,
    palette: &ThemePalette,
    accent: ColorF,
    s: f32,
) {
    let scene = &ex.base;
    if !ex.rich_ripples.is_empty() {
        for rip in &ex.rich_ripples {
            let el = scene.now_ms.saturating_sub(rip.start_ms) as f32;
            let prog = (el / rip.duration_ms.max(1.0)).clamp(0.0, 1.0);
            let ease = 1.0 - (1.0 - prog).powi(3);
            let cx = rip.x as f32;
            let cy = rip.y as f32;
            let base_c = resolve_spotlight_color(&rip.color, &scene.accent_id, palette.is_dark, 1.0);

            match rip.style.as_str() {
                "sparkle_burst" => {
                    let sa = (1.0 - prog) * 0.95;
                    for sp in &rip.sparklets {
                        let sx = cx + sp.vx * ease * (rip.max_radius / 22.0);
                        let sy = cy + sp.vy * ease * (rip.max_radius / 22.0);
                        let sr = (sp.size * (1.0 - prog * 0.5)).max(0.6 * s);
                        fill_ellipse(rt, PointF::new(sx, sy), sr, sr, base_c.with_alpha(sa));
                    }
                    if prog < 0.35 {
                        let ca = (1.0 - prog / 0.35) * 0.90;
                        fill_ellipse(
                            rt,
                            PointF::new(cx, cy),
                            3.0 * s,
                            3.0 * s,
                            ColorF::rgba(1.0, 1.0, 1.0, ca),
                        );
                    }
                }
                "supernova" => {
                    let sa = (1.0 - prog) * 0.95;
                    for sp in &rip.sparklets {
                        let sx = cx + sp.vx * ease * (rip.max_radius / 30.0);
                        let sy = cy + sp.vy * ease * (rip.max_radius / 30.0);
                        fill_ellipse(
                            rt,
                            PointF::new(sx, sy),
                            0.8 * sp.size,
                            0.8 * sp.size,
                            base_c.with_alpha(sa),
                        );
                    }
                    let shock_r = 4.0 * s + rip.max_radius * ease;
                    draw_ellipse(
                        rt,
                        PointF::new(cx, cy),
                        shock_r,
                        shock_r,
                        1.5 * s,
                        base_c.with_alpha((1.0 - ease) * 0.85),
                    );
                }
                "emp_discharge" => {
                    let op = (1.0 - prog) * 0.95;
                    let col = base_c.with_alpha(op);
                    for (idx, sp) in rip.sparklets.iter().enumerate() {
                        let ex = cx + sp.vx * ease * (rip.max_radius / 26.0);
                        let ey = cy + sp.vy * ease * (rip.max_radius / 26.0);
                        // 确定性高频微抖（无全局 RNG 开销）
                        let seed = ((scene.now_ms / 16).wrapping_add(idx as u64 * 37)) as i32;
                        let jx = ((seed % 7) - 3) as f32 * s;
                        let jy = (((seed.wrapping_mul(3)) % 7) - 3) as f32 * s;
                        let mx = (cx + ex) * 0.5 + jx;
                        let my = (cy + ey) * 0.5 + jy;
                        draw_line(rt, PointF::new(cx, cy), PointF::new(mx, my), 1.2 * s, col);
                        draw_line(rt, PointF::new(mx, my), PointF::new(ex, ey), 1.2 * s, col);
                    }
                }
                "ink_droplet" => {
                    let r = 6.0 * s + rip.max_radius * ease;
                    fill_ellipse(
                        rt,
                        PointF::new(cx, cy),
                        r,
                        r,
                        base_c.with_alpha((1.0 - ease) * 0.45),
                    );
                }
                "hexagon_lock" => {
                    let hex_r = (rip.max_radius * (1.0 - ease * 0.55)).max(14.0 * s);
                    let col = base_c.with_alpha((1.0 - prog) * 0.90);
                    let rot = prog * 0.785;
                    let mut pts = [PointF::new(0.0, 0.0); 6];
                    for (k, pt) in pts.iter_mut().enumerate() {
                        let a = rot + k as f32 * (std::f32::consts::PI / 3.0);
                        *pt = PointF::new(cx + a.cos() * hex_r, cy + a.sin() * hex_r);
                    }
                    for k in 0..6 {
                        draw_line(rt, pts[k], pts[(k + 1) % 6], 1.4 * s, col);
                    }
                    fill_ellipse(rt, PointF::new(cx, cy), 1.8 * s, 1.8 * s, col);
                }
                "bubble_pop" => {
                    if prog < 0.45 {
                        let b_ease = prog / 0.45;
                        let r = (6.0 + 16.0 * b_ease) * (rip.max_radius / 32.0);
                        draw_ellipse(
                            rt,
                            PointF::new(cx, cy),
                            r,
                            r,
                            1.2 * s,
                            base_c.with_alpha((1.0 - b_ease * 0.3) * 0.85),
                        );
                    } else {
                        let pop_ease = (prog - 0.45) / 0.55;
                        let sa = (1.0 - pop_ease) * 0.80;
                        for sp in &rip.sparklets {
                            let sx = cx + sp.vx * pop_ease * 1.2 * (rip.max_radius / 32.0);
                            let sy = cy + sp.vy * pop_ease * 1.2 * (rip.max_radius / 32.0);
                            fill_ellipse(
                                rt,
                                PointF::new(sx, sy),
                                0.7 * sp.size,
                                0.7 * sp.size,
                                base_c.with_alpha(sa),
                            );
                        }
                    }
                }
                "target_pulse" => {
                    let shrink_r = (rip.max_radius * (1.0 - prog.powf(0.7))).max(2.5 * s);
                    let col = base_c.with_alpha((1.0 - prog) * 0.90);
                    let len = 14.0 * (rip.max_radius / 36.0) * (1.0 - prog * 0.35);
                    draw_line(rt, PointF::new(cx - len, cy), PointF::new(cx + len, cy), 1.2 * s, col);
                    draw_line(rt, PointF::new(cx, cy - len), PointF::new(cx, cy + len), 1.2 * s, col);
                    draw_ellipse(rt, PointF::new(cx, cy), shrink_r, shrink_r, 1.5 * s, col);
                }
                "soft_glow" => {
                    let r = 8.0 * s + rip.max_radius * ease;
                    fill_ellipse(
                        rt,
                        PointF::new(cx, cy),
                        r,
                        r,
                        base_c.with_alpha((1.0 - ease) * 0.45),
                    );
                }
                "mac_zoom" => {
                    let r = 10.0 * s + rip.max_radius * ease;
                    let sw = (2.6 * s * (1.0 - prog * 0.4)).max(1.0 * s);
                    draw_ellipse(
                        rt,
                        PointF::new(cx, cy),
                        r,
                        r,
                        sw,
                        base_c.with_alpha((1.0 - ease) * 0.85),
                    );
                    let core_a = (1.0 - prog) * 0.55;
                    if core_a > 0.01 {
                        let cr = (8.0 * s * (1.0 - prog * 0.6)).max(1.0 * s);
                        fill_ellipse(rt, PointF::new(cx, cy), cr, cr, base_c.with_alpha(core_a));
                    }
                }
                _ => {
                    // ripple_ring
                    let start_r = 6.0 * s;
                    let cur_r = start_r + (rip.max_radius - start_r) * ease;
                    let op = (1.0 - ease) * (1.0 - prog * 0.2);
                    let sw = (3.6 * s * (1.0 - ease * 0.8)).max(0.6 * s);
                    if prog < 0.35 {
                        let sa = (1.0 - prog / 0.35) * 0.95;
                        let sr = 3.5 * s * (1.0 - prog / 0.35);
                        fill_ellipse(
                            rt,
                            PointF::new(cx, cy),
                            sr,
                            sr,
                            ColorF::rgba(1.0, 1.0, 1.0, sa),
                        );
                    }
                    draw_ellipse(rt, PointF::new(cx, cy), cur_r, cur_r, sw, base_c.with_alpha(0.95 * op));
                    draw_ellipse(
                        rt,
                        PointF::new(cx, cy),
                        cur_r + 2.5 * s,
                        cur_r + 2.5 * s,
                        sw * 1.8,
                        base_c.with_alpha(0.25 * op),
                    );
                    if prog > 0.12 {
                        let sp = (prog - 0.12) / 0.88;
                        let se = 1.0 - (1.0 - sp).powf(2.5);
                        let sr = 4.0 * s + (rip.max_radius * 0.68) * se;
                        draw_ellipse(
                            rt,
                            PointF::new(cx, cy),
                            sr,
                            sr,
                            (sw * 0.6).max(0.5 * s),
                            base_c.with_alpha((1.0 - se) * 0.55),
                        );
                    }
                }
            }
        }
        return;
    }

    // 兼容旧版快照/测试 `scene.ripples` 回退绘制
    for rip in &scene.ripples {
        let el = scene.now_ms.saturating_sub(rip.start_ms) as f32;
        let prog = (el / rip.duration_ms.max(1.0)).clamp(0.0, 1.0);
        let ease = 1.0 - (1.0 - prog).powi(3);
        let r = 6.0 * s + rip.max_radius * ease;
        let op = (1.0 - ease) * 0.90;
        if op > 0.01 {
            draw_ellipse(
                rt,
                PointF::new(rip.x as f32, rip.y as f32),
                r,
                r,
                (3.0 * s * (1.0 - ease * 0.6)).max(1.0),
                accent.with_alpha(op),
            );
        }
    }
}

/// 辅助计算单次鼠标点击对应的 1:1 富样式波纹参数（按风格生成星芒微粒）。
pub fn build_rich_click_ripple(
    pt: POINT,
    now_ms: u64,
    dpi_scale: f32,
    style: &str,
    color: &str,
) -> RichClickRipple {
    let s = dpi_scale.clamp(1.0, 3.0);
    let mut sparklets = Vec::new();
    let (max_radius, duration_ms) = match style {
        "sparkle_burst" => {
            for i in 0..6 {
                let angle = i as f32 * (std::f32::consts::PI / 3.0) + 0.2;
                let speed = 22.0 + ((i * 7) % 15) as f32;
                sparklets.push(ClickSparkle {
                    vx: angle.cos() * speed,
                    vy: angle.sin() * speed,
                    size: (2.5 + (i % 3) as f32 * 0.8) * s,
                });
            }
            (32.0 * s, 380.0)
        }
        "supernova" => {
            for i in 0..8 {
                let angle = i as f32 * (std::f32::consts::PI / 4.0) + 0.1;
                let speed = 30.0 + ((i * 5) % 12) as f32;
                sparklets.push(ClickSparkle {
                    vx: angle.cos() * speed,
                    vy: angle.sin() * speed,
                    size: 3.0 * s,
                });
            }
            (55.0 * s, 460.0)
        }
        "emp_discharge" => {
            for i in 0..4 {
                let angle = i as f32 * std::f32::consts::FRAC_PI_2
                    + ((i * 17) % 25) as f32 * 0.01745;
                let speed = 26.0;
                sparklets.push(ClickSparkle {
                    vx: angle.cos() * speed,
                    vy: angle.sin() * speed,
                    size: 1.5 * s,
                });
            }
            (42.0 * s, 300.0)
        }
        "ink_droplet" => (45.0 * s, 520.0),
        "hexagon_lock" => (36.0 * s, 360.0),
        "bubble_pop" => {
            for i in 0..4 {
                let angle = i as f32 * std::f32::consts::FRAC_PI_2 + 0.39;
                let speed = 18.0;
                sparklets.push(ClickSparkle {
                    vx: angle.cos() * speed,
                    vy: angle.sin() * speed,
                    size: 2.0 * s,
                });
            }
            (32.0 * s, 340.0)
        }
        "target_pulse" => (36.0 * s, 340.0),
        "soft_glow" => (28.0 * s, 280.0),
        "mac_zoom" => (40.0 * s, 420.0),
        _ => (52.0 * s, 450.0),
    };
    RichClickRipple {
        x: pt.x,
        y: pt.y,
        start_ms: now_ms,
        max_radius,
        duration_ms,
        style: style.to_string(),
        color: color.to_string(),
        sparklets,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_win::{lock_test_ui, with_overlay_gfx};
    use crate::overlays::spotlight_zoom::SpotlightZoomHostOverlay;
    use crate::theme_sync::OverlayThemeHub;
    use t3k_graphics::RectI;
    use windows::Win32::Foundation::RECT;

    #[test]
    fn spotlight_first_frame_renders_visible_dark_vignette_and_clear_hole_on_dc_target() {
        let _ui_guard = lock_test_ui();
        let mut host = SpotlightZoomHostOverlay::default();
        assert!(host.spotlight.trigger((400, 250), 10_000, false, false));
        host.cursor_pt = (400, 250);
        host.smooth_cursor = (400.0, 250.0);
        host.radius_px = 140.0;
        host.dim_opacity = 0.65;

        let rect = RectI::new(0, 0, 800, 500);
        let scene = host.build_spotlight_scene_ex_for_rect(10_000, rect);
        let palette = OverlayThemeHub::global().current_palette();
        let i18n = OverlayI18n::with_dirs(None, None, t3k_i18n::UiLanguage::ZhCN);

        let (corner_a, hole_a, far_a) = with_overlay_gfx(|gfx| unsafe {
            let dc_rt = gfx.create_dc_target().expect("create_dc_target");
            let mem_dc = CreateCompatibleDC(None);
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: 800,
                    biHeight: -500,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut c_void = std::ptr::null_mut();
            let dib = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .expect("CreateDIBSection");
            let old = SelectObject(mem_dc, dib.into());
            let brc = RECT {
                left: 0,
                top: 0,
                right: 800,
                bottom: 500,
            };
            dc_rt.BindDC(mem_dc, &brc).expect("BindDC");
            let rt: ID2D1RenderTarget = dc_rt.cast().expect("cast rt");
            rt.BeginDraw();
            render_spotlight_scene_ex_d2d(gfx, &rt, &scene, &palette, &i18n);
            rt.EndDraw(None, None).expect("EndDraw");
            let slice = std::slice::from_raw_parts(bits as *const u8, 800 * 500 * 4);
            let alpha_at = |x: usize, y: usize| slice[(y * 800 + x) * 4 + 3];
            let res = (alpha_at(20, 20), alpha_at(400, 250), alpha_at(770, 470));
            let _ = SelectObject(mem_dc, old);
            let _ = DeleteObject(dib.into());
            let _ = DeleteDC(mem_dc);
            res
        })
        .expect("SharedGraphics must initialize");

        assert!(
            corner_a >= 80 && far_a >= 80,
            "首帧洞外暗幕必须清晰可见（禁止退回 alpha=8 近透明），实际 corner_a={corner_a}, far_a={far_a}"
        );
        assert!(
            hole_a + 50 < corner_a,
            "洞心必须明显通透于洞外暗幕，实际 hole_a={hole_a}, corner_a={corner_a}"
        );
    }
}
