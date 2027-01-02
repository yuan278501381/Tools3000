//! DirectComposition + 局部滞回 DXGI Flip SwapChain 硬件合成状态 (`dcomp_compositor.rs`)。
//!
//! 从 `engine_dcomp.rs` 拆分以维持模块高内聚与单文件行数红线：
//! - `normalize_gesture_compositor_overlay_ex_style` / `normalize_gesture_layered_fallback_ex_style`：
//!   1:1 对齐原版 `v1.7.25` 覆盖层扩展样式（`WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT`
//!   保障全屏透明覆层跨进程/跨线程 100% 点击穿透，绝不吞噬下方窗口命中测试）；
//! - `DCompCompositorState`：离屏新建 -> 绘制首帧 Present -> 同事务原子切换 `SetOffset + SetContent` ->
//!   `Commit()` 后延后释放旧表面，彻底消除 `ResizeBuffers` 闪白与闪烁。

use t3k_gesture::{
    GestureHudPosition, LocalTrailViewportPlan, ScreenRect, TrackPoint,
    compute_fullscreen_avoidance_span, compute_gesture_hud_center, plan_local_trail_viewport,
};
use t3k_graphics::{PointF, RectI, SharedGpuContext};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, POINT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, ID2D1Bitmap1, ID2D1DeviceContext, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionDevice, IDCompositionEffectGroup, IDCompositionSurface, IDCompositionTarget,
    IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, DXGI_SWAP_EFFECT,
    DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice3, IDXGISurface, IDXGISwapChain1, IDXGISwapChain2,
};
use windows::Win32::System::Threading::WaitForSingleObject;
use windows::Win32::UI::WindowsAndMessaging::{
    WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT,
};
use windows::core::Interface;
use windows_numerics::Matrix3x2;

use crate::overlay_i18n::OverlayI18n;
use crate::overlays::gesture_hotzone::trail_render::{
    GestureTrailVisualStyle, RESULT_CARD_FONT_SIZE_DIP, SCREEN_RECORD_BANNER_FONT_SIZE_DIP,
    StandaloneToastIcon, compute_screen_record_banner_center, draw_hud_card_v1725,
    draw_screen_record_banner_v1725, draw_standalone_toast_v1725, draw_trail_geometry_v1725,
    measure_banner_card_box_size, measure_result_card_box_size, measure_standalone_toast_box_size,
    resolve_standalone_toast_hud_position,
};
use crate::overlays::shared_ui::overlay_text_format;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight};

/// 手势轨迹覆盖层绝不设置 `WDA_EXCLUDEFROMCAPTURE`（始终保持 `WDA_NONE`），
/// 确保在 VMware / WinServer 2019 / WARP / RDP / ToDesk 远控与录屏场景下轨迹稳定可见。
pub(crate) const GESTURE_OVERLAY_EXCLUDE_FROM_CAPTURE: bool = false;

/// 钳位 GDI Layered 降级窗矩形，确保永不完整覆盖整个虚拟桌面从而误触发专注助手。
#[inline]
pub(crate) fn clamp_layered_fallback_rect_avoiding_fullscreen(
    rect: RectI,
    virt: ScreenRect,
) -> RectI {
    let left = rect.left.max(virt.left);
    let top = rect.top.max(virt.top);
    let max_w = compute_fullscreen_avoidance_span(virt.width().max(2));
    let max_h = compute_fullscreen_avoidance_span(virt.height().max(2));
    let mut right = rect.right.min(virt.right).max(left + 24);
    let mut bottom = rect.bottom.min(virt.bottom).max(top + 24);
    if (right - left) >= virt.width() && (bottom - top) >= virt.height() {
        right = (left + max_w).min(virt.right);
        bottom = (top + max_h).min(virt.bottom);
    }
    RectI::new(left, top, right.max(left + 1), bottom.max(top + 1))
}

/// DirectComposition 硬件合成手势覆盖层扩展样式（1:1 对齐原版 `normalizeGestureCompositorOverlayExStyle`）：
/// 同时保留 `WS_EX_NOREDIRECTIONBITMAP`（零 GDI 重定向表面省显存）与 `WS_EX_LAYERED | WS_EX_TRANSPARENT`
/// （Windows 内核跨线程/跨进程点击穿透必备，缺 `WS_EX_LAYERED` 会拦截下方窗口命中与右键补发），并强制剥离 `WS_EX_APPWINDOW`。
#[inline]
pub const fn normalize_gesture_compositor_overlay_ex_style(current: u32) -> u32 {
    let required = WS_EX_NOREDIRECTIONBITMAP.0
        | WS_EX_LAYERED.0
        | WS_EX_TRANSPARENT.0
        | WS_EX_TOPMOST.0
        | WS_EX_NOACTIVATE.0
        | WS_EX_TOOLWINDOW.0;
    (current | required) & !WS_EX_APPWINDOW.0
}

/// GDI Layered 兼容降级覆盖层扩展样式（1:1 对齐原版 `normalizeGestureOverlayExStyle`）。
#[inline]
pub const fn normalize_gesture_layered_fallback_ex_style(current: u32) -> u32 {
    let required = WS_EX_LAYERED.0
        | WS_EX_TRANSPARENT.0
        | WS_EX_TOPMOST.0
        | WS_EX_NOACTIVATE.0
        | WS_EX_TOOLWINDOW.0;
    (current | required) & !WS_EX_APPWINDOW.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TrailSurfaceTier {
    None,
    FlipWaitable,
    FlipSequential,
    DcompSurface,
}

#[derive(Default)]
pub(super) struct DeferredTrailCleanup {
    pub(super) old_swap_chain: Option<IDXGISwapChain1>,
    pub(super) old_waitable: HANDLE,
    pub(super) old_dcomp_surface: Option<IDCompositionSurface>,
}

impl DeferredTrailCleanup {
    pub(super) fn release(&mut self) {
        if !self.old_waitable.is_invalid() && !self.old_waitable.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.old_waitable);
            }
            self.old_waitable = HANDLE::default();
        }
        self.old_swap_chain = None;
        self.old_dcomp_surface = None;
    }
}

impl Drop for DeferredTrailCleanup {
    fn drop(&mut self) {
        self.release();
    }
}

pub(super) struct DCompCompositorState {
    // 严格按「子资源 -> 父设备」顺序声明，确保 Drop 时先释放局部表面/视觉树，再归还 D2D/D3D11/DComp 设备引用
    trail_swap_chain: Option<IDXGISwapChain1>,
    trail_waitable: HANDLE,
    trail_dcomp_surface: Option<IDCompositionSurface>,
    trail_tier: TrailSurfaceTier,
    trail_vp_x: i32,
    trail_vp_y: i32,
    trail_vp_w: i32,
    trail_vp_h: i32,
    pub(super) trail_bound: bool,
    // 独立双缓冲 HUD 卡片表面
    toast_front: Option<IDCompositionSurface>,
    toast_back: Option<IDCompositionSurface>,
    toast_w: i32,
    toast_h: i32,
    last_toast_origin_x: i32,
    last_toast_origin_y: i32,
    pub(super) has_allocated_surfaces: bool,
    pub(super) trail_effect: Option<IDCompositionEffectGroup>,
    toast_effect: Option<IDCompositionEffectGroup>,
    pub(super) trail_visual: IDCompositionVisual,
    toast_visual: IDCompositionVisual,
    _root_visual: IDCompositionVisual,
    _target: IDCompositionTarget,
    d2d_context: ID2D1DeviceContext,
    dxgi_factory: windows::Win32::Graphics::Dxgi::IDXGIFactory2,
    d3d_device: windows::Win32::Graphics::Direct3D11::ID3D11Device,
    pub(super) dcomp_device: IDCompositionDevice,
    max_texture_dim: i32,
}

impl DCompCompositorState {
    pub(super) fn try_create(hwnd: HWND) -> Result<Self, String> {
        let gpu = SharedGpuContext::global();
        let bundle = gpu
            .acquire_d2d_device()
            .map_err(|e| format!("acquire_d2d_device: {e}"))?;
        if bundle.is_warp() {
            return Err("WARP adapter detected; use layered fallback".to_string());
        }
        let dcomp_device = gpu
            .acquire_dcomposition_device()
            .map_err(|e| format!("acquire_dcomposition_device: {e}"))?;
        let d2d_context = unsafe {
            bundle
                .d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                .map_err(|e| format!("CreateDeviceContext: {e}"))?
        };
        unsafe {
            d2d_context.SetDpi(96.0, 96.0);
        }

        let target = unsafe {
            dcomp_device
                .CreateTargetForHwnd(hwnd, true)
                .map_err(|e| format!("CreateTargetForHwnd: {e}"))?
        };
        let root_visual = unsafe {
            dcomp_device
                .CreateVisual()
                .map_err(|e| format!("CreateVisual(root): {e}"))?
        };
        let trail_visual = unsafe {
            dcomp_device
                .CreateVisual()
                .map_err(|e| format!("CreateVisual(trail): {e}"))?
        };
        let toast_visual = unsafe {
            dcomp_device
                .CreateVisual()
                .map_err(|e| format!("CreateVisual(toast): {e}"))?
        };
        unsafe {
            root_visual
                .AddVisual(&trail_visual, false, None)
                .map_err(|e| format!("AddVisual(trail): {e}"))?;
            root_visual
                .AddVisual(&toast_visual, true, &trail_visual)
                .map_err(|e| format!("AddVisual(toast): {e}"))?;
            target
                .SetRoot(&root_visual)
                .map_err(|e| format!("SetRoot: {e}"))?;
        }

        let trail_effect = unsafe { dcomp_device.CreateEffectGroup().ok() };
        if let Some(ref eff) = trail_effect {
            unsafe {
                let _ = eff.SetOpacity2(1.0);
                let _ = trail_visual.SetEffect(eff);
            }
        }
        let toast_effect = unsafe { dcomp_device.CreateEffectGroup().ok() };
        if let Some(ref eff) = toast_effect {
            unsafe {
                let _ = eff.SetOpacity2(0.0);
                let _ = toast_visual.SetEffect(eff);
            }
        }
        unsafe {
            let _ = dcomp_device.Commit();
        }

        Ok(Self {
            dcomp_device,
            _target: target,
            _root_visual: root_visual,
            trail_visual,
            toast_visual,
            trail_effect,
            toast_effect,
            d2d_context,
            dxgi_factory: bundle.dxgi_factory,
            d3d_device: bundle.d3d_device,
            max_texture_dim: 16384,
            trail_swap_chain: None,
            trail_waitable: HANDLE::default(),
            trail_dcomp_surface: None,
            trail_tier: TrailSurfaceTier::None,
            trail_vp_x: 0,
            trail_vp_y: 0,
            trail_vp_w: 0,
            trail_vp_h: 0,
            trail_bound: false,
            toast_front: None,
            toast_back: None,
            toast_w: 0,
            toast_h: 0,
            last_toast_origin_x: i32::MIN,
            last_toast_origin_y: i32::MIN,
            has_allocated_surfaces: false,
        })
    }

    fn create_offscreen_swap_chain(
        &self,
        width: i32,
        height: i32,
    ) -> Option<(IDXGISwapChain1, HANDLE, TrailSurfaceTier)> {
        let safe_w = width.clamp(1, self.max_texture_dim) as u32;
        let safe_h = height.clamp(1, self.max_texture_dim) as u32;
        let try_create = |effect: DXGI_SWAP_EFFECT, flags: u32, mut tier: TrailSurfaceTier| {
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: safe_w,
                Height: safe_h,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                Stereo: false.into(),
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: effect,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: flags,
            };
            let sc = unsafe {
                self.dxgi_factory
                    .CreateSwapChainForComposition(&self.d3d_device, &desc, None)
                    .ok()?
            };
            let mut waitable = HANDLE::default();
            if tier == TrailSurfaceTier::FlipWaitable {
                if let Ok(sc2) = sc.cast::<IDXGISwapChain2>() {
                    unsafe {
                        let _ = sc2.SetMaximumFrameLatency(1);
                        waitable = sc2.GetFrameLatencyWaitableObject();
                    }
                }
                if waitable.is_invalid() || waitable.0.is_null() {
                    tier = TrailSurfaceTier::FlipSequential;
                }
            }
            Some((sc, waitable, tier))
        };

        try_create(
            DXGI_SWAP_EFFECT_FLIP_DISCARD,
            DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
            TrailSurfaceTier::FlipWaitable,
        )
        .or_else(|| {
            try_create(
                DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                0,
                TrailSurfaceTier::FlipSequential,
            )
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn render_trail_to_swap_chain(
        &self,
        gfx: &SharedGraphics,
        sc: &IDXGISwapChain1,
        waitable: HANDLE,
        origin_x: i32,
        origin_y: i32,
        points: &[TrackPoint],
        dpi_scale: f32,
        trail_rgb: (f32, f32, f32),
        is_light: bool,
        is_high_contrast: bool,
        style: &GestureTrailVisualStyle,
        is_recognized: bool,
        fade_alpha: f32,
    ) -> bool {
        if !waitable.is_invalid() && !waitable.0.is_null() {
            unsafe {
                let _ = WaitForSingleObject(waitable, 16);
            }
        }
        let Ok(back_buf) = (unsafe { sc.GetBuffer::<IDXGISurface>(0) }) else {
            return false;
        };
        let bp = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let Ok(target_bmp): Result<ID2D1Bitmap1, _> =
            (unsafe { self.d2d_context.CreateBitmapFromDxgiSurface(&back_buf, Some(&bp)) })
        else {
            return false;
        };
        let rt: ID2D1RenderTarget = match self.d2d_context.cast() {
            Ok(r) => r,
            Err(_) => return false,
        };
        unsafe {
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context.SetTransform(&Matrix3x2::identity());
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
        draw_trail_geometry_v1725(
            gfx,
            &rt,
            points,
            (origin_x, origin_y),
            dpi_scale,
            trail_rgb,
            is_light,
            is_high_contrast,
            style.line_width_dip,
            style.outline_width_dip,
            is_recognized,
            fade_alpha,
        );
        let end_ok = unsafe { self.d2d_context.EndDraw(None, None).is_ok() };
        unsafe {
            self.d2d_context.SetTarget(None);
        }
        drop(target_bmp);
        drop(back_buf);
        if !end_ok {
            return false;
        }
        unsafe { sc.Present(0, DXGI_PRESENT(0)).is_ok() }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_trail_to_dcomp_surface(
        &self,
        gfx: &SharedGraphics,
        surface: &IDCompositionSurface,
        origin_x: i32,
        origin_y: i32,
        points: &[TrackPoint],
        dpi_scale: f32,
        trail_rgb: (f32, f32, f32),
        is_light: bool,
        is_high_contrast: bool,
        style: &GestureTrailVisualStyle,
        is_recognized: bool,
        fade_alpha: f32,
    ) -> bool {
        let Ok(_dcomp_draw_guard) = crate::dcomp_surface::try_lock_dcomp_surface_draw() else {
            return false;
        };
        let mut offset = POINT::default();
        let dxgi_surf: IDXGISurface = match unsafe { surface.BeginDraw(None, &mut offset) } {
            Ok(s) => s,
            Err(_) => return false,
        };
        let bp = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let target_bmp = unsafe {
            self.d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surf, Some(&bp))
        };
        let Ok(target_bmp) = target_bmp else {
            drop(dxgi_surf);
            unsafe {
                let _ = surface.EndDraw();
            }
            return false;
        };
        let rt: ID2D1RenderTarget = match self.d2d_context.cast() {
            Ok(r) => r,
            Err(_) => {
                drop(target_bmp);
                drop(dxgi_surf);
                unsafe {
                    let _ = surface.EndDraw();
                }
                return false;
            }
        };
        unsafe {
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context
                .SetTransform(&Matrix3x2::translation(offset.x as f32, offset.y as f32));
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
        draw_trail_geometry_v1725(
            gfx,
            &rt,
            points,
            (origin_x, origin_y),
            dpi_scale,
            trail_rgb,
            is_light,
            is_high_contrast,
            style.line_width_dip,
            style.outline_width_dip,
            is_recognized,
            fade_alpha,
        );
        let end_ok = unsafe { self.d2d_context.EndDraw(None, None).is_ok() };
        unsafe {
            self.d2d_context.SetTarget(None);
        }
        drop(target_bmp);
        drop(dxgi_surf);
        unsafe {
            let _ = surface.EndDraw();
        }
        end_ok
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_trail_atomic(
        &mut self,
        gfx: &SharedGraphics,
        bounds: (i32, i32, i32, i32),
        virt: ScreenRect,
        live_stroke: bool,
        points: &[TrackPoint],
        dpi_scale: f32,
        trail_rgb: (f32, f32, f32),
        is_light: bool,
        is_high_contrast: bool,
        style: &GestureTrailVisualStyle,
        is_recognized: bool,
        dcomp_tree_dirty: &mut bool,
        deferred: &mut DeferredTrailCleanup,
    ) -> bool {
        let has_any = self.trail_swap_chain.is_some() || self.trail_dcomp_surface.is_some();
        let plan: LocalTrailViewportPlan = plan_local_trail_viewport(
            bounds.0,
            bounds.1,
            bounds.2,
            bounds.3,
            self.trail_vp_x,
            self.trail_vp_y,
            self.trail_vp_w,
            self.trail_vp_h,
            has_any,
            self.trail_bound,
            live_stroke,
            virt.left,
            virt.top,
            virt.width(),
            virt.height(),
            self.max_texture_dim,
        );

        // 分支 A：离屏新建 -> 绘制首帧 Present -> 同事务原子更新 SetOffset + SetContent -> Commit 后延后释放旧表
        if plan.requires_surface_replace {
            if let Some((new_sc, new_waitable, new_tier)) =
                self.create_offscreen_swap_chain(plan.width, plan.height)
            {
                if self.render_trail_to_swap_chain(
                    gfx,
                    &new_sc,
                    new_waitable,
                    plan.x,
                    plan.y,
                    points,
                    dpi_scale,
                    trail_rgb,
                    is_light,
                    is_high_contrast,
                    style,
                    is_recognized,
                    1.0,
                ) {
                    deferred.old_swap_chain = self.trail_swap_chain.take();
                    deferred.old_waitable = self.trail_waitable;
                    deferred.old_dcomp_surface = self.trail_dcomp_surface.take();

                    self.trail_swap_chain = Some(new_sc);
                    self.trail_waitable = new_waitable;
                    self.trail_tier = new_tier;
                    self.trail_vp_x = plan.x;
                    self.trail_vp_y = plan.y;
                    self.trail_vp_w = plan.width;
                    self.trail_vp_h = plan.height;
                    unsafe {
                        let _ = self.trail_visual.SetOffsetX2((plan.x - virt.left) as f32);
                        let _ = self.trail_visual.SetOffsetY2((plan.y - virt.top) as f32);
                        if let Some(ref sc) = self.trail_swap_chain {
                            let _ = self.trail_visual.SetContent(sc);
                        }
                    }
                    self.trail_bound = true;
                    self.has_allocated_surfaces = true;
                    *dcomp_tree_dirty = true;
                    return true;
                }
                if !new_waitable.is_invalid() && !new_waitable.0.is_null() {
                    unsafe {
                        let _ = CloseHandle(new_waitable);
                    }
                }
            }

            // Tier 3 降级：IDCompositionSurface
            let Ok(new_surf) = (unsafe {
                self.dcomp_device.CreateSurface(
                    plan.width.max(1) as u32,
                    plan.height.max(1) as u32,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )
            }) else {
                return false;
            };
            if !self.render_trail_to_dcomp_surface(
                gfx,
                &new_surf,
                plan.x,
                plan.y,
                points,
                dpi_scale,
                trail_rgb,
                is_light,
                is_high_contrast,
                style,
                is_recognized,
                1.0,
            ) {
                return false;
            }
            deferred.old_swap_chain = self.trail_swap_chain.take();
            deferred.old_waitable = self.trail_waitable;
            self.trail_waitable = HANDLE::default();
            deferred.old_dcomp_surface = self.trail_dcomp_surface.take();

            self.trail_dcomp_surface = Some(new_surf);
            self.trail_tier = TrailSurfaceTier::DcompSurface;
            self.trail_vp_x = plan.x;
            self.trail_vp_y = plan.y;
            self.trail_vp_w = plan.width;
            self.trail_vp_h = plan.height;
            unsafe {
                let _ = self.trail_visual.SetOffsetX2((plan.x - virt.left) as f32);
                let _ = self.trail_visual.SetOffsetY2((plan.y - virt.top) as f32);
                if let Some(ref sf) = self.trail_dcomp_surface {
                    let _ = self.trail_visual.SetContent(sf);
                }
            }
            self.trail_bound = true;
            self.has_allocated_surfaces = true;
            *dcomp_tree_dirty = true;
            return true;
        }

        // 分支 B：稳态零重建复用
        if let Some(ref sc) = self.trail_swap_chain {
            if !self.render_trail_to_swap_chain(
                gfx,
                sc,
                self.trail_waitable,
                plan.x,
                plan.y,
                points,
                dpi_scale,
                trail_rgb,
                is_light,
                is_high_contrast,
                style,
                is_recognized,
                1.0,
            ) {
                return false;
            }
            if plan.requires_offset_or_bind_commit {
                self.trail_vp_x = plan.x;
                self.trail_vp_y = plan.y;
                unsafe {
                    let _ = self.trail_visual.SetOffsetX2((plan.x - virt.left) as f32);
                    let _ = self.trail_visual.SetOffsetY2((plan.y - virt.top) as f32);
                    let _ = self.trail_visual.SetContent(sc);
                }
                self.trail_bound = true;
                *dcomp_tree_dirty = true;
            }
            return true;
        }

        if let Some(ref sf) = self.trail_dcomp_surface {
            if !self.render_trail_to_dcomp_surface(
                gfx,
                sf,
                plan.x,
                plan.y,
                points,
                dpi_scale,
                trail_rgb,
                is_light,
                is_high_contrast,
                style,
                is_recognized,
                1.0,
            ) {
                return false;
            }
            if plan.requires_offset_or_bind_commit {
                self.trail_vp_x = plan.x;
                self.trail_vp_y = plan.y;
                unsafe {
                    let _ = self.trail_visual.SetOffsetX2((plan.x - virt.left) as f32);
                    let _ = self.trail_visual.SetOffsetY2((plan.y - virt.top) as f32);
                    let _ = self.trail_visual.SetContent(sf);
                }
                self.trail_bound = true;
            }
            *dcomp_tree_dirty = true;
            return true;
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_toast_ex(
        &mut self,
        gfx: &SharedGraphics,
        text: &str,
        excessive: bool,
        is_recognized: bool,
        is_fading: bool,
        pulse_intensity: f32,
        fade_alpha: f32,
        hud_pos: GestureHudPosition,
        work_rect: ScreenRect,
        cursor_pt: TrackPoint,
        virt: ScreenRect,
        ui_scale: f32,
        trail_rgb: (f32, f32, f32),
        palette: &t3k_graphics::ThemePalette,
        i18n: &OverlayI18n,
        is_banner_mode: bool,
        standalone_mode: bool,
        standalone_icon: StandaloneToastIcon,
        dcomp_tree_dirty: &mut bool,
    ) -> bool {
        let scale = ui_scale.clamp(0.5, 4.0);
        let use_banner_fmt = is_banner_mode && !excessive;
        let max_work_w = (work_rect.width() - 32).max(240) as f32;
        let (mut req_w, mut req_h) = if use_banner_fmt {
            (
                (280.0 * scale).ceil() as i32,
                (76.0 * scale).ceil() as i32,
            )
        } else {
            (
                (220.0 * scale).ceil() as i32,
                (104.0 * scale).ceil() as i32,
            )
        };
        if !excessive && !text.trim().is_empty() {
            let font_px = if use_banner_fmt {
                (SCREEN_RECORD_BANNER_FONT_SIZE_DIP * scale).max(12.0)
            } else {
                (RESULT_CARD_FONT_SIZE_DIP * scale).max(12.0)
            };
            if let Ok(fmt) = overlay_text_format(
                &gfx.dwrite_factory,
                None,
                font_px,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                false,
                i18n,
            ) {
                let (bw, bh) = if use_banner_fmt {
                    measure_banner_card_box_size(
                        &gfx.dwrite_factory,
                        &fmt,
                        text.trim(),
                        scale,
                        max_work_w,
                    )
                } else if standalone_mode {
                    measure_standalone_toast_box_size(
                        &gfx.dwrite_factory,
                        &fmt,
                        text.trim(),
                        standalone_icon,
                        scale,
                        max_work_w,
                    )
                } else {
                    measure_result_card_box_size(
                        &gfx.dwrite_factory,
                        &fmt,
                        text.trim(),
                        scale,
                        max_work_w,
                    )
                };
                let rw = (((bw + 28.0 * scale).ceil() as i32 + 63) / 64) * 64;
                let rh = (((bh + 28.0 * scale).ceil() as i32 + 31) / 32) * 32;
                req_w = rw.clamp(req_w, max_work_w as i32);
                req_h = req_h.max(rh);
            }
        }

        if self.toast_front.is_none()
            || self.toast_back.is_none()
            || self.toast_w < req_w
            || self.toast_h < req_h
        {
            let alloc_w = self.toast_w.max(req_w).max(64);
            let alloc_h = self.toast_h.max(req_h).max(64);
            self.toast_front = None;
            self.toast_back = None;
            let Ok(s1) = (unsafe {
                self.dcomp_device.CreateSurface(
                    alloc_w as u32,
                    alloc_h as u32,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )
            }) else {
                return false;
            };
            let Ok(s2) = (unsafe {
                self.dcomp_device.CreateSurface(
                    alloc_w as u32,
                    alloc_h as u32,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )
            }) else {
                return false;
            };
            self.toast_front = Some(s1);
            self.toast_back = Some(s2);
            self.toast_w = alloc_w;
            self.toast_h = alloc_h;
            self.has_allocated_surfaces = true;
        }

        let surf_w = self.toast_w;
        let surf_h = self.toast_h;
        let center = if use_banner_fmt {
            compute_screen_record_banner_center(work_rect, scale)
        } else {
            let effective_pos = if standalone_mode {
                resolve_standalone_toast_hud_position(hud_pos)
            } else {
                hud_pos
            };
            compute_gesture_hud_center(effective_pos, work_rect, cursor_pt, req_w, req_h, scale)
        };
        let origin_x = center.x - surf_w / 2;
        let origin_y = center.y - surf_h / 2;

        let Some(ref back) = self.toast_back else {
            return false;
        };
        let Ok(_dcomp_draw_guard) = crate::dcomp_surface::try_lock_dcomp_surface_draw() else {
            return false;
        };
        let mut offset = POINT::default();
        let dxgi_surf: IDXGISurface = match unsafe { back.BeginDraw(None, &mut offset) } {
            Ok(s) => s,
            Err(_) => return false,
        };
        let bp = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let target_bmp = unsafe {
            self.d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surf, Some(&bp))
        };
        let Ok(target_bmp) = target_bmp else {
            drop(dxgi_surf);
            unsafe {
                let _ = back.EndDraw();
            }
            return false;
        };
        let rt: ID2D1RenderTarget = match self.d2d_context.cast() {
            Ok(r) => r,
            Err(_) => {
                drop(target_bmp);
                drop(dxgi_surf);
                unsafe {
                    let _ = back.EndDraw();
                }
                return false;
            }
        };
        unsafe {
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context.BeginDraw();
            self.d2d_context
                .SetTransform(&Matrix3x2::translation(offset.x as f32, offset.y as f32));
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
        let local_center = PointF::new(surf_w as f32 * 0.5, surf_h as f32 * 0.5);
        if use_banner_fmt {
            draw_screen_record_banner_v1725(
                gfx,
                &rt,
                local_center,
                surf_w as f32,
                text,
                scale,
                trail_rgb,
                palette,
                1.0, // 透明度交由 IDCompositionEffectGroup 硬件控制
                i18n,
            );
        } else if standalone_mode {
            draw_standalone_toast_v1725(
                gfx,
                &rt,
                local_center,
                surf_w as f32,
                text,
                standalone_icon,
                scale,
                trail_rgb,
                palette,
                1.0,
                i18n,
            );
        } else {
            draw_hud_card_v1725(
                gfx,
                &rt,
                local_center,
                surf_w as f32,
                text,
                scale,
                trail_rgb,
                palette,
                is_recognized,
                is_fading,
                excessive,
                1.0, // 透明度交由 IDCompositionEffectGroup 硬件控制
                pulse_intensity,
                i18n,
            );
        }
        let end_ok = unsafe { self.d2d_context.EndDraw(None, None).is_ok() };
        unsafe {
            self.d2d_context.SetTarget(None);
        }
        drop(target_bmp);
        drop(dxgi_surf);
        unsafe {
            let _ = back.EndDraw();
        }
        if !end_ok {
            return false;
        }

        unsafe {
            let _ = self.toast_visual.SetContent(back);
        }
        std::mem::swap(&mut self.toast_front, &mut self.toast_back);
        if self.last_toast_origin_x != origin_x || self.last_toast_origin_y != origin_y {
            self.last_toast_origin_x = origin_x;
            self.last_toast_origin_y = origin_y;
            unsafe {
                let _ = self.toast_visual.SetOffsetX2((origin_x - virt.left) as f32);
                let _ = self.toast_visual.SetOffsetY2((origin_y - virt.top) as f32);
            }
        }
        if let Some(ref eff) = self.toast_effect {
            unsafe {
                let _ = eff.SetOpacity2(fade_alpha.clamp(0.0, 1.0));
            }
        }
        *dcomp_tree_dirty = true;
        true
    }

    pub(super) fn hide_toast(&mut self, dcomp_tree_dirty: &mut bool) {
        if self.last_toast_origin_x != i32::MIN || self.last_toast_origin_y != i32::MIN {
            unsafe {
                let _ = self.toast_visual.SetContent(None);
                if let Some(ref eff) = self.toast_effect {
                    let _ = eff.SetOpacity2(0.0);
                }
            }
            self.last_toast_origin_x = i32::MIN;
            self.last_toast_origin_y = i32::MIN;
            *dcomp_tree_dirty = true;
        }
    }

    pub(super) fn set_visual_opacity(&self, alpha: f32) {
        let a = alpha.clamp(0.0, 1.0);
        unsafe {
            if let Some(ref eff) = self.trail_effect {
                let _ = eff.SetOpacity2(a);
            }
            if let Some(ref eff) = self.toast_effect {
                let _ = eff.SetOpacity2(a);
            }
            let _ = self.dcomp_device.Commit();
        }
    }

    pub(super) fn clear_visuals_and_commit(&mut self) {
        unsafe {
            let _ = self.trail_visual.SetContent(None);
            let _ = self.toast_visual.SetContent(None);
            if let Some(ref eff) = self.trail_effect {
                let _ = eff.SetOpacity2(1.0);
            }
            if let Some(ref eff) = self.toast_effect {
                let _ = eff.SetOpacity2(0.0);
            }
            let _ = self.dcomp_device.Commit();
        }
        self.trail_bound = false;
        self.last_toast_origin_x = i32::MIN;
        self.last_toast_origin_y = i32::MIN;
    }

    pub(super) fn release_surfaces_and_trim(&mut self) {
        unsafe {
            self.d2d_context.SetTarget(None);
        }
        self.clear_visuals_and_commit();
        if !self.trail_waitable.is_invalid() && !self.trail_waitable.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.trail_waitable);
            }
            self.trail_waitable = HANDLE::default();
        }
        self.trail_swap_chain = None;
        self.trail_dcomp_surface = None;
        self.trail_tier = TrailSurfaceTier::None;
        self.trail_vp_w = 0;
        self.trail_vp_h = 0;
        self.toast_front = None;
        self.toast_back = None;
        self.toast_w = 0;
        self.toast_h = 0;
        self.has_allocated_surfaces = false;
        if let Ok(dxgi3) = self.d3d_device.cast::<IDXGIDevice3>() {
            unsafe {
                dxgi3.Trim();
            }
        }
    }
}

impl Drop for DCompCompositorState {
    fn drop(&mut self) {
        self.release_surfaces_and_trim();
        unsafe {
            let _ = self.trail_visual.SetEffect(None);
            let _ = self.toast_visual.SetEffect(None);
            let _ = self._target.SetRoot(None);
            let _ = self.dcomp_device.Commit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dcomp_and_layered_ex_styles_preserve_layered_click_through_and_strip_appwindow() {
        let comp = normalize_gesture_compositor_overlay_ex_style(WS_EX_APPWINDOW.0);
        assert_ne!(comp & WS_EX_NOREDIRECTIONBITMAP.0, 0);
        assert_ne!(
            comp & WS_EX_LAYERED.0,
            0,
            "DComp 覆层必须保留 WS_EX_LAYERED 以确保跨进程点击穿透"
        );
        assert_ne!(comp & WS_EX_TRANSPARENT.0, 0);
        assert_ne!(comp & WS_EX_TOPMOST.0, 0);
        assert_ne!(comp & WS_EX_NOACTIVATE.0, 0);
        assert_ne!(comp & WS_EX_TOOLWINDOW.0, 0);
        assert_eq!(comp & WS_EX_APPWINDOW.0, 0);

        let lay = normalize_gesture_layered_fallback_ex_style(WS_EX_APPWINDOW.0);
        assert_eq!(lay & WS_EX_NOREDIRECTIONBITMAP.0, 0);
        assert_ne!(lay & WS_EX_LAYERED.0, 0);
        assert_ne!(lay & WS_EX_TRANSPARENT.0, 0);
        assert_ne!(lay & WS_EX_TOPMOST.0, 0);
        assert_eq!(lay & WS_EX_APPWINDOW.0, 0);
    }

    #[test]
    fn layered_fallback_never_excludes_from_capture_and_avoids_fullscreen_span() {
        const { assert!(!GESTURE_OVERLAY_EXCLUDE_FROM_CAPTURE) };

        let virt = ScreenRect::new(0, 0, 2560, 1440);
        let full = RectI::new(0, 0, 2560, 1440);
        let clamped = clamp_layered_fallback_rect_avoiding_fullscreen(full, virt);
        assert_eq!(clamped.width(), 2559);
        assert_eq!(clamped.height(), 1439);
    }

    #[test]
    fn dcomp_compositor_surface_draw_serializes_with_global_draw_lock() {
        // 确保与 dcomp_surface::try_lock_dcomp_surface_draw() 共用同一串行锁，防止手势线程与主线程并发 BeginDraw (0x88980801)
        let guard = crate::dcomp_surface::try_lock_dcomp_surface_draw().expect("acquire draw lock");
        let entered_on_other = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let entered_c = std::sync::Arc::clone(&entered_on_other);
        let jh = std::thread::spawn(move || {
            let _g = crate::dcomp_surface::try_lock_dcomp_surface_draw().expect("acquire draw lock");
            entered_c.store(true, std::sync::atomic::Ordering::Release);
        });
        std::thread::sleep(std::time::Duration::from_millis(15));
        assert!(
            !entered_on_other.load(std::sync::atomic::Ordering::Acquire),
            "持锁期间另一线程不得进入 IDCompositionSurface::BeginDraw 临界区"
        );
        drop(guard);
        jh.join().expect("thread join");
        assert!(entered_on_other.load(std::sync::atomic::Ordering::Acquire));
    }
}
