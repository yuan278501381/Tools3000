//! 电影级平滑交互放大引擎 (`spotlight_zoom/cinema_zoom.rs`)。
//!
//! 职责边界（1:1 对照 `CinemaZoomEngine.cpp` & `CinemaZoomInputPolicy.h`）：
//! - 纯按需惰性加载 `Magnification.dll`（委托 `t3k_overlays::MagnificationApi::load_lazy`，绝对 0 静态导入）；
//! - 退场（含 `Esc` / `WM_CLOSE` / `Drop`）100% 确定性恢复 `MagShowSystemCursor(TRUE)`、
//!   归零 `MagSetFullscreenTransform(1.0, 0, 0)`、输出 `[CinemaZoom] Session ended and reset to 1.0x cleanly`；
//! - 若环境不支持系统放大（如无头/RDP），输出 `[CinemaZoom] MagInitialize failed` 并无缝切换软件桌面采样放大路径；
//! - 桌面底图采样强制执行 `WDA_EXCLUDEFROMCAPTURE` + 抓图前隐藏自身覆盖窗，保证 0 递归自拍；
//! - 导出纯函数 `render_cinemazoom_scene_d2d` & `render_cinemazoom_badge_d2d` 供实机与 `--snapshot-phase4` 共享。

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use t3k_graphics::{
    FloatingOverlayStyle, GlassBackdropContext, ImageBuf, PixelFormat, RectF, RectI, ThemePalette,
    VectorIconId,
};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_overlays::{CinemaZoomInputPolicy, CinemaZoomInputTrack, MagnificationApi};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, D2D1_BITMAP_PROPERTIES, ID2D1Bitmap, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::System::Diagnostics::Debug::{
    EXCEPTION_CONTINUE_SEARCH, EXCEPTION_POINTERS, LPTOP_LEVEL_EXCEPTION_FILTER,
    SetUnhandledExceptionFilter,
};
use windows::Win32::UI::WindowsAndMessaging::{
    IsWindow, IsWindowVisible, SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow,
};
use windows::core::BOOL;

// 进程级无锁崩溃兜底句柄（绝不在异常处理期申请锁或堆内存，防止放大态异常退出锁死桌面与隐藏光标）
static CRASH_RESET_MAG_TRANSFORM_FN: AtomicUsize = AtomicUsize::new(0);
static CRASH_ZOOM_ENGAGED: AtomicBool = AtomicBool::new(false);
static CRASH_RESET_INPUT_TRANSFORM_FN: AtomicUsize = AtomicUsize::new(0);
static CRASH_INPUT_TRANSFORM_ENGAGED: AtomicBool = AtomicBool::new(false);
static CRASH_SHOW_SYSTEM_CURSOR_FN: AtomicUsize = AtomicUsize::new(0);
static CRASH_SYSTEM_CURSOR_HIDDEN: AtomicBool = AtomicBool::new(false);
static CRASH_PREV_FILTER_FN: AtomicUsize = AtomicUsize::new(0);
static CRASH_GUARD_INSTALLED: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn cinema_zoom_crash_reset_filter(ep: *const EXCEPTION_POINTERS) -> i32 {
    if CRASH_INPUT_TRANSFORM_ENGAGED.swap(false, Ordering::AcqRel) {
        let ptr = CRASH_RESET_INPUT_TRANSFORM_FN.load(Ordering::Acquire);
        if ptr != 0 {
            let fn_ptr: unsafe extern "system" fn(BOOL, *const RECT, *const RECT) -> BOOL =
                unsafe { std::mem::transmute(ptr) };
            let empty = RECT::default();
            let _ = unsafe { fn_ptr(BOOL(0), &empty, &empty) };
        }
    }
    if CRASH_SYSTEM_CURSOR_HIDDEN.swap(false, Ordering::AcqRel) {
        let ptr = CRASH_SHOW_SYSTEM_CURSOR_FN.load(Ordering::Acquire);
        if ptr != 0 {
            let fn_ptr: unsafe extern "system" fn(BOOL) -> BOOL =
                unsafe { std::mem::transmute(ptr) };
            let _ = unsafe { fn_ptr(BOOL(1)) };
        }
    }
    if CRASH_ZOOM_ENGAGED.swap(false, Ordering::AcqRel) {
        let ptr = CRASH_RESET_MAG_TRANSFORM_FN.load(Ordering::Acquire);
        if ptr != 0 {
            let fn_ptr: unsafe extern "system" fn(f32, i32, i32) -> BOOL =
                unsafe { std::mem::transmute(ptr) };
            let _ = unsafe { fn_ptr(1.0, 0, 0) };
        }
    }
    let prev_ptr = CRASH_PREV_FILTER_FN.load(Ordering::Acquire);
    if prev_ptr != 0 {
        let prev_fn: unsafe extern "system" fn(*const EXCEPTION_POINTERS) -> i32 =
            unsafe { std::mem::transmute(prev_ptr) };
        return unsafe { prev_fn(ep) };
    }
    EXCEPTION_CONTINUE_SEARCH
}

fn install_cinema_zoom_crash_guard_once(api: &MagnificationApi) {
    let (tf_ptr, in_ptr, cur_ptr) = api.raw_crash_reset_ptrs();
    CRASH_RESET_MAG_TRANSFORM_FN.store(tf_ptr, Ordering::Release);
    CRASH_RESET_INPUT_TRANSFORM_FN.store(in_ptr, Ordering::Release);
    CRASH_SHOW_SYSTEM_CURSOR_FN.store(cur_ptr, Ordering::Release);
    if CRASH_GUARD_INSTALLED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        let prev: LPTOP_LEVEL_EXCEPTION_FILTER =
            unsafe { SetUnhandledExceptionFilter(Some(cinema_zoom_crash_reset_filter)) };
        if let Some(f) = prev {
            CRASH_PREV_FILTER_FN.store(f as usize, Ordering::Release);
        }
    }
}

use crate::native_win::{
    apply_display_affinity, capture_virtual_screen_bgra, rect_f_to_d2d, render_vector_icon_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::shared_ui::{
    draw_badge_pill_d2d, draw_dwrite_text, draw_glass_capsule_d2d, draw_rounded_rect,
    overlay_dpi_scaled_font_px, overlay_text_format, rtl_rect,
};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

/// `/spotlight/doubleCtrlMode` 三态路由模式。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CinemaZoomMode {
    #[default]
    Spotlight,
    CinemaZoom,
    CinemaZoomRing,
}

impl CinemaZoomMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cinema_zoom" | "cinemazoom" => Self::CinemaZoom,
            "cinema_zoom_ring" | "cinemazoomring" | "ring" => Self::CinemaZoomRing,
            _ => Self::Spotlight,
        }
    }

    #[allow(dead_code)]
    pub const fn is_cinema_zoom(self) -> bool {
        matches!(self, Self::CinemaZoom | Self::CinemaZoomRing)
    }

    pub const fn is_ring_companion(self) -> bool {
        matches!(self, Self::CinemaZoomRing)
    }
}

/// 系统级 `Magnification.dll` 会话守卫（保障 `Drop` 时 100% 还原硬件系统光标与 1.0x 归零）。
pub struct MagnificationSession {
    initialized: bool,
    input_transform_active: bool,
    input_transform_denied: bool,
    system_cursor_hidden: bool,
    session_active: bool,
}

impl Default for MagnificationSession {
    fn default() -> Self {
        Self::new()
    }
}

impl MagnificationSession {
    pub const fn new() -> Self {
        Self {
            initialized: false,
            input_transform_active: false,
            input_transform_denied: false,
            system_cursor_hidden: false,
            session_active: false,
        }
    }

    pub const fn is_initialized(&self) -> bool {
        self.initialized
    }

    #[allow(dead_code)]
    pub const fn is_system_cursor_hidden(&self) -> bool {
        self.system_cursor_hidden
    }

    /// Track 2 同步虚拟光标是否激活（硬件放大已启用且系统光标已隐藏）。
    pub const fn needs_virtual_cursor(&self) -> bool {
        self.initialized && self.system_cursor_hidden
    }

    /// Track 1 原生输入变换是否激活。
    #[allow(dead_code)]
    pub const fn is_native_input_transform_active(&self) -> bool {
        self.initialized && self.input_transform_active
    }

    /// 首次实际触发时惰性初始化 `Magnification.dll`（失败时自动降级，绝不崩溃）。
    pub fn begin_session(&mut self) -> bool {
        self.session_active = true;
        if self.initialized {
            return true;
        }
        let Some(api) = MagnificationApi::load_lazy() else {
            t3k_warn!("[CinemaZoom] MagInitialize failed: Magnification.dll unavailable");
            t3k_logging::flush_global_logger();
            return false;
        };
        install_cinema_zoom_crash_guard_once(api);
        if !api.initialize() {
            t3k_warn!("[CinemaZoom] MagInitialize failed: MagInitialize() returned FALSE");
            t3k_logging::flush_global_logger();
            return false;
        }
        // 启用硬件双线性平滑滤波（1:1 对照 main:CinemaZoomEngine.cpp:458，消除放大像素锯齿）
        let _ = api.set_fullscreen_use_bitmap_smoothing(true);
        CRASH_ZOOM_ENGAGED.store(true, Ordering::Release);
        self.initialized = true;
        true
    }

    /// 将弹簧计算后的缩放与视口原点提交给系统 Magnification API。
    pub fn apply_transform(
        &mut self,
        zoom: f32,
        origin_x: i32,
        origin_y: i32,
        primary_w: i32,
        primary_h: i32,
    ) -> CinemaZoomInputTrack {
        if !self.initialized {
            return CinemaZoomInputTrack::None;
        }
        let Some(api) = MagnificationApi::load_lazy() else {
            return CinemaZoomInputTrack::None;
        };
        if !api.set_fullscreen_transform(zoom.max(1.0), origin_x, origin_y) {
            return CinemaZoomInputTrack::None;
        }

        let zoom_engaged = zoom > 1.01;
        if !zoom_engaged {
            self.disarm_input_and_cursor(api);
            return CinemaZoomInputTrack::None;
        }

        let mut native_ok = false;
        if api.has_input_transform() && !self.input_transform_denied {
            let rects = CinemaZoomInputPolicy::compute_input_transform_rects(
                origin_x, origin_y, zoom, primary_w, primary_h,
            );
            if rects.valid {
                if api.set_input_transform(true, rects.src_rect, rects.dest_rect) {
                    native_ok = true;
                    self.input_transform_active = true;
                    CRASH_INPUT_TRANSFORM_ENGAGED.store(true, Ordering::Release);
                    if self.system_cursor_hidden {
                        let _ = api.show_system_cursor(true);
                        self.system_cursor_hidden = false;
                        CRASH_SYSTEM_CURSOR_HIDDEN.store(false, Ordering::Release);
                    }
                } else {
                    self.input_transform_active = false;
                    self.input_transform_denied = true;
                    CRASH_INPUT_TRANSFORM_ENGAGED.store(false, Ordering::Release);
                }
            }
        }

        let decision = CinemaZoomInputPolicy::resolve_input_track_policy(
            zoom_engaged,
            api.has_input_transform(),
            self.input_transform_denied,
            native_ok,
            api.has_show_system_cursor(),
        );
        if decision.should_hide_system_cursor
            && !self.system_cursor_hidden
            && api.show_system_cursor(false)
        {
            self.system_cursor_hidden = true;
            CRASH_SYSTEM_CURSOR_HIDDEN.store(true, Ordering::Release);
        }
        decision.track
    }

    fn disarm_input_and_cursor(&mut self, api: &MagnificationApi) {
        if self.input_transform_active {
            let empty = RectI::default();
            let _ = api.set_input_transform(false, empty, empty);
            self.input_transform_active = false;
        }
        CRASH_INPUT_TRANSFORM_ENGAGED.store(false, Ordering::Release);
        if self.system_cursor_hidden {
            let _ = api.show_system_cursor(true);
            self.system_cursor_hidden = false;
        }
        CRASH_SYSTEM_CURSOR_HIDDEN.store(false, Ordering::Release);
    }

    /// 确定性收尾：100% 恢复 `MagShowSystemCursor(TRUE)`、重置 1.0x 变换并卸载 Magnification 上下文。
    pub fn end_session(&mut self) -> bool {
        let was_active = self.session_active || self.initialized || self.system_cursor_hidden;
        if let Some(api) = MagnificationApi::load_lazy() {
            if self.input_transform_active
                || CRASH_INPUT_TRANSFORM_ENGAGED.swap(false, Ordering::AcqRel)
            {
                let empty = RectI::default();
                let _ = api.set_input_transform(false, empty, empty);
                self.input_transform_active = false;
            }
            if self.system_cursor_hidden || CRASH_SYSTEM_CURSOR_HIDDEN.swap(false, Ordering::AcqRel)
            {
                let _ = api.show_system_cursor(true);
                self.system_cursor_hidden = false;
            }
            if self.initialized || CRASH_ZOOM_ENGAGED.swap(false, Ordering::AcqRel) {
                let _ = api.set_fullscreen_transform(1.0, 0, 0);
                if self.initialized {
                    let _ = api.uninitialize();
                }
                self.initialized = false;
            }
        } else {
            self.input_transform_active = false;
            self.system_cursor_hidden = false;
            self.initialized = false;
            CRASH_INPUT_TRANSFORM_ENGAGED.store(false, Ordering::Release);
            CRASH_SYSTEM_CURSOR_HIDDEN.store(false, Ordering::Release);
            CRASH_ZOOM_ENGAGED.store(false, Ordering::Release);
        }
        self.session_active = false;
        if was_active {
            t3k_info!("[CinemaZoom] Session ended and reset to 1.0x cleanly");
            t3k_logging::flush_global_logger();
        }
        was_active
    }
}

impl Drop for MagnificationSession {
    fn drop(&mut self) {
        if self.session_active || self.initialized || self.system_cursor_hidden {
            let _ = self.end_session();
        }
    }
}

/// 零自拍桌面采样：抓图前对浮层窗强制置 `WDA_EXCLUDEFROMCAPTURE` 并临时隐藏，抓完即刻恢复。
pub fn capture_desktop_excluding_overlays(
    bounds: RectI,
    exclude_hwnds: &[HWND],
) -> Option<ImageBuf> {
    let mut temporarily_hidden: Vec<HWND> = Vec::new();
    for &h in exclude_hwnds {
        if !h.is_invalid() && !h.0.is_null() && unsafe { IsWindow(Some(h)).as_bool() } {
            apply_display_affinity(h, true);
            if unsafe { IsWindowVisible(h).as_bool() } {
                unsafe {
                    let _ = ShowWindow(h, SW_HIDE);
                }
                temporarily_hidden.push(h);
            }
        }
    }

    let captured = capture_virtual_screen_bgra(bounds);

    for h in temporarily_hidden {
        unsafe {
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        }
    }
    captured
}

/// 计算以平滑光标为锚点的放大源裁切窗口（严格钳位至源图像边界，0 越界）。
pub fn compute_zoom_source_rect(
    src_w: f32,
    src_h: f32,
    cursor_local_x: f32,
    cursor_local_y: f32,
    zoom_factor: f32,
) -> RectF {
    let z = zoom_factor.clamp(1.0, 6.0);
    let view_w = (src_w / z).clamp(16.0, src_w.max(16.0));
    let view_h = (src_h / z).clamp(16.0, src_h.max(16.0));
    let max_x = (src_w - view_w).max(0.0);
    let max_y = (src_h - view_h).max(0.0);
    let x = (cursor_local_x - view_w * 0.5).clamp(0.0, max_x);
    let y = (cursor_local_y - view_h * 0.5).clamp(0.0, max_y);
    RectF::from_xywh(x, y, view_w, view_h)
}

/// 纯 D2D 渲染 CinemaZoom 实时桌面放大视口（软件采样降级与快照演示共走同一双线性插值管线）。
#[allow(clippy::too_many_arguments)]
pub fn render_cinemazoom_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    desktop_bg: Option<&ImageBuf>,
    dst_rect: RectF,
    cursor_local: (f32, f32),
    zoom_factor: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    let z = zoom_factor.clamp(1.0, 6.0);
    if let Some(img) = desktop_bg
        && img.width() > 0
        && img.height() > 0
        && z > 1.01
    {
        let premul: ImageBuf;
        let (bytes, stride) = match img.format() {
            PixelFormat::Bgra8Premul => (img.as_bytes(), img.stride()),
            _ => {
                premul = img.convert_to(PixelFormat::Bgra8Premul);
                (premul.as_bytes(), premul.stride())
            }
        };
        let props = D2D1_BITMAP_PROPERTIES {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
        };
        let sz = D2D_SIZE_U {
            width: img.width(),
            height: img.height(),
        };
        if let Ok(bmp) =
            unsafe { rt.CreateBitmap(sz, Some(bytes.as_ptr().cast()), stride as u32, &props) }
        {
            let src_rc = compute_zoom_source_rect(
                img.width() as f32,
                img.height() as f32,
                cursor_local.0,
                cursor_local.1,
                z,
            );
            let dst_d2d = rect_f_to_d2d(dst_rect);
            let src_d2d = rect_f_to_d2d(src_rc);
            unsafe {
                let bmp_ref: &ID2D1Bitmap = &bmp;
                rt.DrawBitmap(
                    bmp_ref,
                    Some(&dst_d2d),
                    1.0,
                    D2D1_BITMAP_INTERPOLATION_MODE_LINEAR,
                    Some(&src_d2d),
                );
            }
        }
    }

    // 镜框柔光边框
    draw_rounded_rect(rt, dst_rect.inset(1.0, 1.0), 12.0, 2.0, palette.accent.with_alpha(0.75));

    // 右上角微晶倍率徽章
    let badge_w = 196.0;
    let badge_h = 36.0;
    let badge_rc = RectF::from_xywh(
        (dst_rect.right - badge_w - 16.0).max(dst_rect.left + 12.0),
        dst_rect.top + 14.0,
        badge_w,
        badge_h,
    );
    render_cinemazoom_badge_d2d(
        gfx,
        rt,
        badge_rc,
        z,
        palette,
        floating_style,
        backdrop,
        i18n,
    );
}

/// 纯 D2D 渲染 CinemaZoom 微晶玻璃倍率徽章（供实时窗口与 `--snapshot-phase4` 共享）。
#[allow(clippy::too_many_arguments)]
pub fn render_cinemazoom_badge_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    rect: RectF,
    zoom_factor: f32,
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    backdrop: Option<&GlassBackdropContext>,
    i18n: &OverlayI18n,
) {
    if !rect.is_valid() {
        return;
    }
    let s = (rect.height() / 36.0).clamp(0.85, 3.0);
    let is_rtl = i18n.is_rtl();
    draw_glass_capsule_d2d(
        rt,
        rect,
        11.0 * s,
        palette,
        floating_style,
        backdrop,
        true,
    );

    let icon_sz = 16.0 * s;
    let icon_rc = rtl_rect(
        rect,
        RectF::from_xywh(
            rect.left + 10.0 * s,
            rect.top + (rect.height() - icon_sz) * 0.5,
            icon_sz,
            icon_sz,
        ),
        is_rtl,
    );
    render_vector_icon_d2d(
        gfx,
        rt,
        VectorIconId::ToolMagnifier,
        icon_rc,
        palette.accent_text,
        Some((1.8 * s).max(1.5)),
    );

    let title = i18n.tr("平滑放大", "Cinema Zoom");
    let z_str = format!("{:.1}", zoom_factor.max(1.0));
    let zoom_lbl = i18n.tr_fmt("缩放 {0}x", "Zoom {0}x", &[&z_str]);

    let pill_w = 72.0 * s;
    let title_rc = rtl_rect(
        rect,
        RectF::new(
            rect.left + 32.0 * s,
            rect.top,
            rect.right - pill_w - 14.0 * s,
            rect.bottom,
        ),
        is_rtl,
    );
    if let Ok(fmt) = overlay_text_format(
        &gfx.dwrite_factory,
        None,
        overlay_dpi_scaled_font_px(12.2, s),
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        false,
        i18n,
    ) {
        draw_dwrite_text(rt, &title, &fmt, title_rc, palette.primary_text);
    }

    let badge_rc = rtl_rect(
        rect,
        RectF::from_xywh(
            rect.right - pill_w - 8.0 * s,
            rect.top + 6.0 * s,
            pill_w,
            rect.height() - 12.0 * s,
        ),
        is_rtl,
    );
    draw_badge_pill_d2d(
        gfx,
        rt,
        badge_rc,
        7.0 * s,
        &zoom_lbl,
        palette.accent_soft_bg,
        Some(palette.accent_border),
        palette.accent_text,
        overlay_dpi_scaled_font_px(11.8, s),
        i18n,
    );
}
