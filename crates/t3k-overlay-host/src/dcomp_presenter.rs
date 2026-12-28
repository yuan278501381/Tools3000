//! DirectComposition 硬件合成呈现器 (`dcomp_presenter.rs`)。
//!
//! 严格对齐 `#501` 规范与 `t3k-capture-grab::multi_monitor` 契约：
//! 1. Win11 物理硬件加速路径：独立 `HWND(WS_EX_NOREDIRECTIONBITMAP)` + `IDXGIFactory2::CreateSwapChainForComposition`
//!    (`DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL` + `DXGI_FRAME_LATENCY_WAITABLE_OBJECT`) + `IDCompositionTarget`；
//! 2. 严格执行 `can_use_partial_present1` 门禁（仅当 `FlipSequential && has_presented_once && !full_viewport && !dirty_rects.is_empty()`
//!    时提交 `DXGI_PRESENT_PARAMETERS` 局部脏区 `Present1`，首帧与全屏重绘一律全帧 `Present(0, 0)`）；
//! 3. 所有 COM 图形 DLL 统一经 `t3k_graphics::SharedGpuContext::global()` 惰性获取，0 冷启动预载；
//! 4. 失败自动向上游 `surface_host` 返回 `Err`，触发销毁 `WS_EX_NOREDIRECTIONBITMAP` 并平滑回退至 `LayeredPresenter`。


use t3k_capture_grab::{
    AlphaModeKind, CaptureViewportDirtyPlan, CompositionSwapChainSpec, SwapEffectKind,
    build_dcomp_swap_chain_spec, can_use_partial_present1,
    should_wait_for_frame_latency_before_present,
};
use t3k_graphics::{RectI, SharedGpuContext};
use t3k_system::RuntimeCapabilitiesHub;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, RECT, WAIT_OBJECT_0};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_IGNORE, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    ID2D1Bitmap1, ID2D1DeviceContext,
};
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_PRESENT_PARAMETERS, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGISurface, IDXGISwapChain1, IDXGISwapChain2,
};
use windows::Win32::System::Threading::WaitForSingleObjectEx;
use windows::core::Interface;

/// DirectComposition 物理视口呈现表面。
/// 字段按「子资源 -> 父设备」顺序声明，保证 `Drop` 阶段先释放表面/可视化树再归还 D2D/DComp 设备引用。
pub struct DCompPresenter {
    hwnd: HWND,
    spec: CompositionSwapChainSpec,
    target_bitmap: ID2D1Bitmap1,
    d2d_context: ID2D1DeviceContext,
    visual: IDCompositionVisual,
    dcomp_target: IDCompositionTarget,
    swap_chain: IDXGISwapChain1,
    dcomp_dev: IDCompositionDevice,
    waitable_handle: HANDLE,
    has_presented_once: bool,
    dpi: u32,
}

impl DCompPresenter {
    /// 判断当前运行环境是否适合优先尝试 DirectComposition 硬件合成。
    pub fn should_prefer_dcomp() -> bool {
        let caps = RuntimeCapabilitiesHub::global().snapshot();
        caps.dwm_composition_enabled && !caps.is_software_adapter && !caps.is_remote_session
    }

    /// 为指定 `HWND`（必须带 `WS_EX_NOREDIRECTIONBITMAP`）创建 DirectComposition 合成链。
    pub fn create_for_hwnd(
        hwnd: HWND,
        width: u32,
        height: u32,
        dpi: u32,
        transparent_per_pixel: bool,
    ) -> Result<Self, String> {
        let spec = build_dcomp_swap_chain_spec(width, height, transparent_per_pixel);
        let gpu = SharedGpuContext::global();
        let bundle = gpu
            .acquire_d2d_device()
            .map_err(|e| format!("acquire_d2d_device failed: {e}"))?;
        if bundle.is_warp() {
            return Err("WARP software adapter detected, preferring LayeredPresenter".to_string());
        }
        let dcomp_dev: IDCompositionDevice = gpu
            .acquire_dcomposition_device()
            .map_err(|e| format!("acquire_dcomposition_device failed: {e}"))?;

        let dxgi_alpha = match spec.dxgi_alpha_mode {
            AlphaModeKind::Premultiplied => DXGI_ALPHA_MODE_PREMULTIPLIED,
            AlphaModeKind::Ignore => DXGI_ALPHA_MODE_IGNORE,
        };
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: spec.width,
            Height: spec.height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: spec.buffer_count,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: dxgi_alpha,
            Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32,
        };

        let swap_chain = unsafe {
            bundle
                .dxgi_factory
                .CreateSwapChainForComposition(&bundle.d3d_device, &desc, None)
                .map_err(|e| format!("CreateSwapChainForComposition failed: {e}"))?
        };

        let mut waitable_handle = HANDLE::default();
        if let Ok(sc2) = swap_chain.cast::<IDXGISwapChain2>() {
            unsafe {
                let _ = sc2.SetMaximumFrameLatency(1);
                waitable_handle = sc2.GetFrameLatencyWaitableObject();
            }
        }

        let dcomp_target = unsafe {
            dcomp_dev
                .CreateTargetForHwnd(hwnd, true)
                .map_err(|e| format!("CreateTargetForHwnd failed: {e}"))?
        };
        let visual = unsafe {
            dcomp_dev
                .CreateVisual()
                .map_err(|e| format!("CreateVisual failed: {e}"))?
        };
        unsafe {
            visual
                .SetContent(&swap_chain)
                .map_err(|e| format!("Visual::SetContent failed: {e}"))?;
            dcomp_target
                .SetRoot(&visual)
                .map_err(|e| format!("Target::SetRoot failed: {e}"))?;
            dcomp_dev
                .Commit()
                .map_err(|e| format!("DComp::Commit failed: {e}"))?;
        }

        let d2d_context = unsafe {
            bundle
                .d2d_device
                .CreateDeviceContext(
                    windows::Win32::Graphics::Direct2D::D2D1_DEVICE_CONTEXT_OPTIONS_NONE,
                )
                .map_err(|e| format!("CreateDeviceContext failed: {e}"))?
        };

        let safe_dpi = dpi.max(96);
        let target_bitmap =
            Self::bind_backbuffer(&swap_chain, &d2d_context, spec.d2d_alpha_mode, safe_dpi)?;

        Ok(Self {
            hwnd,
            spec,
            target_bitmap,
            d2d_context,
            visual,
            dcomp_target,
            swap_chain,
            dcomp_dev,
            waitable_handle,
            has_presented_once: false,
            dpi: safe_dpi,
        })
    }

    fn bind_backbuffer(
        swap_chain: &IDXGISwapChain1,
        d2d_context: &ID2D1DeviceContext,
        alpha_mode: AlphaModeKind,
        dpi: u32,
    ) -> Result<ID2D1Bitmap1, String> {
        let surface: IDXGISurface = unsafe {
            swap_chain
                .GetBuffer(0)
                .map_err(|e| format!("SwapChain::GetBuffer(0) failed: {e}"))?
        };
        let d2d_alpha = match alpha_mode {
            AlphaModeKind::Premultiplied => D2D1_ALPHA_MODE_PREMULTIPLIED,
            AlphaModeKind::Ignore => D2D1_ALPHA_MODE_IGNORE,
        };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: d2d_alpha,
            },
            dpiX: dpi as f32,
            dpiY: dpi as f32,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let bmp = unsafe {
            d2d_context
                .CreateBitmapFromDxgiSurface(&surface, Some(&props))
                .map_err(|e| format!("CreateBitmapFromDxgiSurface failed: {e}"))?
        };
        unsafe {
            d2d_context.SetTarget(&bmp);
            d2d_context.SetDpi(dpi as f32, dpi as f32);
        }
        Ok(bmp)
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    #[allow(dead_code)]
    pub fn size(&self) -> (u32, u32) {
        (self.spec.width, self.spec.height)
    }

    #[allow(dead_code)]
    pub fn has_presented_once(&self) -> bool {
        self.has_presented_once
    }

    pub fn resize(&mut self, width: u32, height: u32, dpi: u32) -> Result<(), String> {
        let w = width.max(1);
        let h = height.max(1);
        let safe_dpi = dpi.max(96);
        if w == self.spec.width && h == self.spec.height {
            if safe_dpi != self.dpi {
                self.dpi = safe_dpi;
                unsafe {
                    self.d2d_context.SetDpi(safe_dpi as f32, safe_dpi as f32);
                }
            }
            return Ok(());
        }

        unsafe {
            self.d2d_context.SetTarget(None);
        }
        // 必须先释放对旧 BackBuffer 的全部引用再 ResizeBuffers
        drop(std::mem::replace(
            &mut self.target_bitmap,
            Self::create_dummy_bitmap(&self.d2d_context)?,
        ));
        unsafe {
            self.d2d_context.SetTarget(None);
            self.swap_chain
                .ResizeBuffers(
                    self.spec.buffer_count,
                    w,
                    h,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
                )
                .map_err(|e| format!("SwapChain::ResizeBuffers failed: {e}"))?;
        }
        self.spec.width = w;
        self.spec.height = h;
        self.dpi = safe_dpi;
        self.has_presented_once = false;
        self.target_bitmap =
            Self::bind_backbuffer(&self.swap_chain, &self.d2d_context, self.spec.d2d_alpha_mode, safe_dpi)?;
        Ok(())
    }

    fn create_dummy_bitmap(dc: &ID2D1DeviceContext) -> Result<ID2D1Bitmap1, String> {
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        let px = [0u8; 4];
        unsafe {
            dc.CreateBitmap(
                windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                    width: 1,
                    height: 1,
                },
                Some(px.as_ptr().cast()),
                4,
                &props,
            )
            .map_err(|e| format!("create_dummy_bitmap failed: {e}"))
        }
    }

    /// 执行单帧 Direct2D 绘制并遵循 `#501` `can_use_partial_present1` 硬门禁提交交换链。
    pub fn render_and_present<F>(
        &mut self,
        dirty_plan: &CaptureViewportDirtyPlan,
        draw_fn: F,
    ) -> Result<bool, String>
    where
        F: FnOnce(&ID2D1DeviceContext),
    {
        if !dirty_plan.dirty {
            return Ok(false);
        }

        if should_wait_for_frame_latency_before_present(
            !self.waitable_handle.is_invalid() && !self.waitable_handle.0.is_null(),
            dirty_plan.dirty,
            true,
        ) {
            let _ = unsafe { WaitForSingleObjectEx(self.waitable_handle, 16, true) } == WAIT_OBJECT_0;
        }

        unsafe {
            self.d2d_context.SetTarget(&self.target_bitmap);
            self.d2d_context.BeginDraw();
            draw_fn(&self.d2d_context);
            self.d2d_context
                .EndDraw(None, None)
                .map_err(|e| format!("D2D1DeviceContext::EndDraw failed: {e}"))?;
        }

        let use_partial = can_use_partial_present1(
            SwapEffectKind::FlipSequential,
            self.has_presented_once,
            dirty_plan,
        );

        let hr = if use_partial {
            let mut rects: Vec<RECT> = dirty_plan
                .present_dirty_rects
                .iter()
                .map(|r: &RectI| RECT {
                    left: r.left.max(0),
                    top: r.top.max(0),
                    right: r.right.min(self.spec.width as i32),
                    bottom: r.bottom.min(self.spec.height as i32),
                })
                .filter(|rc| rc.right > rc.left && rc.bottom > rc.top)
                .collect();
            if rects.is_empty() {
                unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) }
            } else {
                let params = DXGI_PRESENT_PARAMETERS {
                    DirtyRectsCount: rects.len() as u32,
                    pDirtyRects: rects.as_mut_ptr(),
                    pScrollRect: std::ptr::null_mut(),
                    pScrollOffset: std::ptr::null_mut(),
                };
                unsafe { self.swap_chain.Present1(0, DXGI_PRESENT(0), &params) }
            }
        } else {
            unsafe { self.swap_chain.Present(0, DXGI_PRESENT(0)) }
        };

        if hr.is_err() {
            return Err(format!("DXGI SwapChain Present failed: {hr:?}"));
        }

        self.has_presented_once = true;
        Ok(use_partial)
    }

    pub fn commit_dcomp_tree(&self) {
        unsafe {
            let _ = self.dcomp_dev.Commit();
        }
    }
}

impl Drop for DCompPresenter {
    fn drop(&mut self) {
        unsafe {
            self.d2d_context.SetTarget(None);
            let _ = self.visual.SetContent(None);
            let _ = self.dcomp_target.SetRoot(None);
        }
        self.commit_dcomp_tree();
        if !self.waitable_handle.is_invalid() && !self.waitable_handle.0.is_null() {
            unsafe {
                let _ = CloseHandle(self.waitable_handle);
            }
            self.waitable_handle.0 = std::ptr::null_mut();
        }
    }
}
