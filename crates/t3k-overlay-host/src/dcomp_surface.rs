//! 通用 DirectComposition A/B 分档原生浮层渲染底座 (`dcomp_surface.rs`)。
//!
//! 架构定位（纯通用层，零业务反向依赖，无限横向扩展，全域统一联动）：
//! - **A 档 `OverlaySurfaceTier::DynamicSwapChain`**（60~144Hz 高频动态浮层：屏幕标注主画板、聚光灯/点击波纹/鼠标流光）：
//!   复用 `DCompPresenter` (`WS_EX_NOREDIRECTIONBITMAP` + `IDXGISwapChain1(FLIP_SEQUENTIAL + WaitableObject)`)，
//!   彻底消灭 3.5K 全屏每帧 30MB CPU `UpdateLayeredWindow` 拷贝；
//! - **B 档 `OverlaySurfaceTier::StaticSurface`**（事件驱动轻量浮层：工具栏、按键回显 Keycast、录屏控制条/边框、
//!   快捷键提示卡、Toast/粘贴队列、热区指示、取窗高亮框、贴图工具条/菜单）：
//!   基于单张按需 `IDCompositionSurface` + `IDCompositionEffectGroup`（零双缓冲 SwapChain 显存浪费），
//!   支持纯 GPU 零重绘整体透明度淡出 (`set_dcomp_window_opacity_fast`) 与隐藏即刻释放显存归零；
//! - **100% 免疫 Win11 `ULW_ALPHA + WDA_EXCLUDEFROMCAPTURE` 黑框/隐身坑**：
//!   DComp 硬件表面天然支持实时热切换 `SetWindowDisplayAffinity`；
//! - **WARP / RDP / 老显卡 / 设备丢失自动无感降级**：
//!   若环境不支持 DComp 或运行期 `CreateSurface` / `Present` 失败，自动销毁 `WS_EX_NOREDIRECTIONBITMAP`
//!   并无缝回退至 `LayeredPresenter`，用户零感知。

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::sync::{Mutex, MutexGuard};

use t3k_capture_grab::CaptureViewportDirtyPlan;
use t3k_graphics::{
    BACKDROP_MAX_LONG_EDGE, BackdropCacheQuery, BackdropPreset, FloatingOverlayStyle,
    GlassBackdropCache, GlassBackdropContext, PointF, RectF, RectI, SharedGpuContext, SizeF,
    ThemePalette,
};
use t3k_logging::t3k_warn;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET,
    D2D1_BITMAP_PROPERTIES1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE,
    ID2D1Bitmap1, ID2D1DeviceContext, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectComposition::{
    IDCompositionDevice, IDCompositionEffectGroup, IDCompositionSurface, IDCompositionTarget,
    IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, GetWindowLongW,
    GetWindowRect, GetWindowThreadProcessId, HWND_NOTOPMOST, HWND_TOPMOST, IsWindow,
    IsWindowVisible, SET_WINDOW_POS_FLAGS, SW_HIDE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetWindowLongPtrW, SetWindowPos,
    ShowWindow, WINDOW_EX_STYLE, WNDPROC, WS_CHILD, WS_EX_APPWINDOW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Interface, PCWSTR};
use windows_numerics::Matrix3x2;

use crate::dcomp_presenter::DCompPresenter;
use crate::native_win::{
    apply_display_affinity, ensure_class_registered, now_epoch_ms,
    present_layered_glass_d2d_window_with_topmost, rect_f_to_d2d, to_wide_null, with_overlay_gfx,
};
use crate::overlay_shell_guard::{
    apply_taskbar_safe_overlay_attributes, ensure_overlay_helper_owner_window,
    should_attach_overlay_helper_owner,
};
use crate::render::d2d::SharedGraphics;
use crate::surface_host::mark_window_visible;
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

/// DirectComposition 浮层物理分档策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlaySurfaceTier {
    /// A 档：60~144Hz 高频动态浮层（屏幕标注主画板、聚光灯/点击波纹/鼠标流光），使用 DXGI Flip SwapChain。
    DynamicSwapChain,
    /// B 档：事件驱动轻量浮层（工具栏、Keycast、录屏控制条/边框、提示卡、Toast、热区、贴图工具条等），使用按需单张 `IDCompositionSurface`。
    StaticSurface,
}

/// 纯策略：判断当前进程环境是否优先启用 DirectComposition 硬件浮层。
#[inline]
pub fn should_use_dcomp_overlay_window() -> bool {
    !cfg!(test) && DCompPresenter::should_prefer_dcomp()
}

/// 纯函数：计算 DirectComposition 浮窗的 Win32 扩展样式位。
///
/// Windows 黄金规则：
/// - 穿透浮窗 (`click_through == true`) 必须同时带 `WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT`
///   （且绝不调用 `UpdateLayeredWindow`），确保跨线程/跨进程 100% 鼠标穿透；
/// - 可点击交互浮窗 (`click_through == false`) 必须带 `WS_EX_NOREDIRECTIONBITMAP` 且**严禁携带 `WS_EX_LAYERED`**，
///   否则未提交 `UpdateLayeredWindow` 的分层窗会丢失鼠标命中测试。
#[inline]
pub const fn compute_dcomp_overlay_ex_style(
    click_through: bool,
    no_activate: bool,
    topmost: bool,
    app_window: bool,
) -> u32 {
    let mut ex = WS_EX_NOREDIRECTIONBITMAP.0;
    if app_window {
        ex |= WS_EX_APPWINDOW.0;
    } else {
        ex |= WS_EX_TOOLWINDOW.0;
    }
    if topmost {
        ex |= WS_EX_TOPMOST.0;
    }
    if no_activate {
        ex |= WS_EX_NOACTIVATE.0;
    }
    if click_through {
        ex |= WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0;
    }
    ex
}

/// 纯函数：计算动态切换点击穿透/不抢焦时的新 `GWL_EXSTYLE`（同时兼容 DComp 与 Layered 降级窗）。
#[inline]
pub const fn compute_click_through_ex_style_transition(
    current_ex: u32,
    click_through: bool,
    no_activate: Option<bool>,
) -> u32 {
    let is_dcomp = (current_ex & WS_EX_NOREDIRECTIONBITMAP.0) != 0;
    let mut next = if is_dcomp {
        if click_through {
            current_ex | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0
        } else {
            current_ex & !(WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0)
        }
    } else if click_through {
        current_ex | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0
    } else {
        (current_ex | WS_EX_LAYERED.0) & !WS_EX_TRANSPARENT.0
    };
    if let Some(na) = no_activate {
        if na {
            next |= WS_EX_NOACTIVATE.0;
        } else {
            next &= !WS_EX_NOACTIVATE.0;
        }
    }
    next
}

/// 运行期统一动态切换浮窗点击穿透与不抢焦样式（完美兼容 `WS_EX_NOREDIRECTIONBITMAP` DComp 窗与 `WS_EX_LAYERED` 回退窗）。
pub fn sync_popup_click_through_ex_style(
    hwnd: HWND,
    click_through: bool,
    no_activate: Option<bool>,
) {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return;
    }
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        let cur = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        let next = compute_click_through_ex_style_transition(cur, click_through, no_activate);
        if next != cur {
            let _ = SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next as isize);
            let _ = SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

/// 判断给定 `HWND` 当前是否工作在 DirectComposition (`WS_EX_NOREDIRECTIONBITMAP`) 模式。
#[inline]
pub fn is_hwnd_dcomp_noredir(hwnd: HWND) -> bool {
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return false;
    }
    let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    (ex & WS_EX_NOREDIRECTIONBITMAP.0) != 0
}

// ── B 档：单表面按需 IDCompositionSurface 呈现器 ─────────────────────────────

struct DCompStaticPresenter {
    // 严格按「子资源 -> 父设备」顺序声明，保证 Drop 时按逆序清零 COM 引用计数
    surface: Option<IDCompositionSurface>,
    surface_size: (u32, u32),
    backdrop_cache: GlassBackdropCache,
    effect_group: Option<IDCompositionEffectGroup>,
    visual: IDCompositionVisual,
    _target: IDCompositionTarget,
    d2d_context: ID2D1DeviceContext,
    dcomp_dev: IDCompositionDevice,
    last_alpha: u8,
}

impl DCompStaticPresenter {
    fn try_create(hwnd: HWND) -> Result<Self, String> {
        let gpu = SharedGpuContext::global();
        let bundle = gpu
            .acquire_d2d_device()
            .map_err(|e| format!("acquire_d2d_device: {e}"))?;
        if bundle.is_warp() {
            return Err("WARP software adapter detected".to_string());
        }
        let dcomp_dev = gpu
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
            dcomp_dev
                .CreateTargetForHwnd(hwnd, true)
                .map_err(|e| format!("CreateTargetForHwnd: {e}"))?
        };
        let visual = unsafe {
            dcomp_dev
                .CreateVisual()
                .map_err(|e| format!("CreateVisual: {e}"))?
        };
        let effect_group = unsafe { dcomp_dev.CreateEffectGroup().ok() };
        if let Some(ref eff) = effect_group {
            unsafe {
                let _ = eff.SetOpacity2(1.0);
                let _ = visual.SetEffect(eff);
            }
        }
        unsafe {
            target
                .SetRoot(&visual)
                .map_err(|e| format!("SetRoot: {e}"))?;
            let _ = dcomp_dev.Commit();
        }
        Ok(Self {
            surface: None,
            surface_size: (0, 0),
            backdrop_cache: GlassBackdropCache::new(),
            effect_group,
            visual,
            _target: target,
            d2d_context,
            dcomp_dev,
            last_alpha: 255,
        })
    }

    fn ensure_surface(&mut self, w: u32, h: u32) -> Result<IDCompositionSurface, String> {
        if let Some(ref s) = self.surface
            && self.surface_size == (w, h)
        {
            return Ok(s.clone());
        }
        let surf = unsafe {
            self.dcomp_dev
                .CreateSurface(
                    w,
                    h,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )
                .map_err(|e| format!("CreateSurface({w}x{h}): {e}"))?
        };
        unsafe {
            self.visual
                .SetContent(&surf)
                .map_err(|e| format!("SetContent: {e}"))?;
        }
        self.surface = Some(surf.clone());
        self.surface_size = (w, h);
        Ok(surf)
    }

    fn present<F>(
        &mut self,
        w: u32,
        h: u32,
        alpha: u8,
        backdrop_query: Option<&BackdropCacheQuery>,
        draw_fn: F,
    ) -> Result<(), String>
    where
        F: FnOnce(&ID2D1RenderTarget, Option<GlassBackdropContext>),
    {
        let surf = self.ensure_surface(w, h)?;
        let rt: ID2D1RenderTarget = self
            .d2d_context
            .cast()
            .map_err(|e| format!("cast ID2D1RenderTarget: {e}"))?;

        let backdrop_ctx = if let Some(q) = backdrop_query {
            if self.backdrop_cache.ensure_for_screen_rect(
                &rt,
                q,
                BackdropPreset::LightFrosted,
                BACKDROP_MAX_LONG_EDGE,
            ) {
                self.backdrop_cache.make_context(
                    PointF::new(0.0, 0.0),
                    SizeF::new(w as f32, h as f32),
                )
            } else {
                None
            }
        } else {
            self.backdrop_cache.release_gpu_memory();
            None
        };

        let dcomp_draw_guard = try_lock_dcomp_surface_draw().map_err(str::to_string)?;
        let mut offset = POINT::default();
        let dxgi_surf: IDXGISurface = unsafe { surf.BeginDraw(None, &mut offset) }
            .map_err(|e| format!("IDCompositionSurface::BeginDraw: {e}"))?;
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
        let target_bmp: ID2D1Bitmap1 = match unsafe {
            self.d2d_context
                .CreateBitmapFromDxgiSurface(&dxgi_surf, Some(&bp))
        } {
            Ok(b) => b,
            Err(e) => {
                drop(dxgi_surf);
                unsafe {
                    let _ = surf.EndDraw();
                }
                return Err(format!("CreateBitmapFromDxgiSurface: {e}"));
            }
        };

        let clip_rc = rect_f_to_d2d(RectF::from_xywh(0.0, 0.0, w as f32, h as f32));
        unsafe {
            self.d2d_context.SetTarget(&target_bmp);
            self.d2d_context
                .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            self.d2d_context.BeginDraw();
            self.d2d_context
                .SetTransform(&Matrix3x2::translation(offset.x as f32, offset.y as f32));
            self.d2d_context
                .PushAxisAlignedClip(&clip_rc, D2D1_ANTIALIAS_MODE_ALIASED);
            self.d2d_context.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
        draw_fn(&rt, backdrop_ctx);
        let end_res = unsafe {
            self.d2d_context.PopAxisAlignedClip();
            self.d2d_context.SetTransform(&Matrix3x2::identity());
            let r = self.d2d_context.EndDraw(None, None);
            self.d2d_context.SetTarget(None);
            r
        };
        drop(target_bmp);
        drop(dxgi_surf);
        let surf_end = unsafe { surf.EndDraw() };
        drop(dcomp_draw_guard);
        end_res.map_err(|e| format!("D2D EndDraw: {e}"))?;
        surf_end.map_err(|e| format!("IDCompositionSurface::EndDraw: {e}"))?;

        if let Some(ref eff) = self.effect_group
            && self.last_alpha != alpha
        {
            unsafe {
                let _ = eff.SetOpacity2(alpha as f32 / 255.0);
            }
            self.last_alpha = alpha;
        }
        unsafe {
            self.dcomp_dev
                .Commit()
                .map_err(|e| format!("DComp Commit: {e}"))?;
        }
        Ok(())
    }

    fn set_opacity_fast(&mut self, alpha: u8) -> bool {
        let Some(ref eff) = self.effect_group else {
            return false;
        };
        if self.surface.is_none() {
            return false;
        }
        if self.last_alpha == alpha {
            return true;
        }
        unsafe {
            if eff.SetOpacity2(alpha as f32 / 255.0).is_err() {
                return false;
            }
            if self.dcomp_dev.Commit().is_err() {
                return false;
            }
        }
        self.last_alpha = alpha;
        true
    }

    /// L1 隐藏释放：立刻解绑并释放 `IDCompositionSurface` 与毛玻璃背板显存归零，保活极轻 Target/Visual 壳。
    fn release_surface_l1(&mut self) {
        self.backdrop_cache.on_window_hidden();
        if self.surface.is_some() {
            unsafe {
                let _ = self.visual.SetContent(None);
                let _ = self.dcomp_dev.Commit();
            }
            self.surface = None;
            self.surface_size = (0, 0);
        }
    }
}

impl Drop for DCompStaticPresenter {
    fn drop(&mut self) {
        self.backdrop_cache.on_window_hidden();
        unsafe {
            self.d2d_context.SetTarget(None);
            let _ = self.visual.SetEffect(None);
            let _ = self.visual.SetContent(None);
            let _ = self._target.SetRoot(None);
            let _ = self.dcomp_dev.Commit();
        }
    }
}

// ── A 档：高频动态 DXGI Flip SwapChain 呈现器 ────────────────────────────────

/// A 档高频动态 SwapChain 隐藏后的滞后回收宽限期（毫秒）：
/// 避免鼠标波纹/声呐流光每 0.36s 停手就销毁重建整套 DXGI SwapChain + IDCompositionTarget 导致 CPU/GPU 飙升，
/// 同时保证静止满 3 秒或收到低内存/L1 全局清理信号后 100% 释放显存归零。
pub const DYNAMIC_SWAPCHAIN_IDLE_RELEASE_MS: u64 = 3_000;

/// 纯策略：判定处于隐藏宽限期的 A 档动态 SwapChain 是否已满足释放条件。
#[inline]
pub const fn should_release_deferred_dynamic_surface(
    hidden_since_ms: Option<u64>,
    now_ms: u64,
    grace_ms: u64,
) -> bool {
    match hidden_since_ms {
        Some(since) => now_ms.saturating_sub(since) >= grace_ms,
        None => false,
    }
}

struct DCompDynamicSlot {
    presenter: Option<DCompPresenter>,
    backdrop_cache: GlassBackdropCache,
    hidden_since_ms: Option<u64>,
}

impl DCompDynamicSlot {
    fn new() -> Self {
        Self {
            presenter: None,
            backdrop_cache: GlassBackdropCache::new(),
            hidden_since_ms: None,
        }
    }

    fn present<F>(
        &mut self,
        hwnd: HWND,
        w: u32,
        h: u32,
        backdrop_query: Option<&BackdropCacheQuery>,
        draw_fn: F,
    ) -> Result<(), String>
    where
        F: FnOnce(&ID2D1RenderTarget, Option<GlassBackdropContext>),
    {
        self.hidden_since_ms = None;
        if let Some(ref mut p) = self.presenter {
            if p.size() != (w, h) {
                p.resize(w, h, 96)?;
            }
        } else {
            self.presenter = Some(DCompPresenter::create_for_hwnd(hwnd, w, h, 96, true)?);
        }
        let p = self.presenter.as_mut().unwrap();
        let plan = CaptureViewportDirtyPlan {
            dirty: true,
            full_viewport: true,
            present_dirty_rects: vec![RectI::new(0, 0, w as i32, h as i32)],
        };
        let backdrop_cache = &mut self.backdrop_cache;
        let mut draw_opt = Some(draw_fn);
        p.render_and_present(&plan, |dc: &ID2D1DeviceContext| {
            if let Ok(rt) = dc.cast::<ID2D1RenderTarget>() {
                let bg_ctx = if let Some(q) = backdrop_query {
                    if backdrop_cache.ensure_for_screen_rect(
                        &rt,
                        q,
                        BackdropPreset::LightFrosted,
                        BACKDROP_MAX_LONG_EDGE,
                    ) {
                        backdrop_cache.make_context(
                            PointF::new(0.0, 0.0),
                            SizeF::new(w as f32, h as f32),
                        )
                    } else {
                        None
                    }
                } else {
                    backdrop_cache.release_gpu_memory();
                    None
                };
                unsafe {
                    rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                }
                if let Some(f) = draw_opt.take() {
                    f(&rt, bg_ctx);
                }
            }
        })?;
        p.commit_dcomp_tree();
        Ok(())
    }

    /// 单窗常规隐藏：立即释放磨砂底图缓存并进入 3s 滞后宽限期，避免高频点击波纹/流光反复重建 SwapChain。
    fn mark_hidden_deferred_release(&mut self, now_ms: u64) {
        self.backdrop_cache.on_window_hidden();
        if self.presenter.is_some() && self.hidden_since_ms.is_none() {
            self.hidden_since_ms = Some(now_ms);
        }
    }

    /// 到达 3s 宽限期或收到系统 L1/低内存/退出信号时立即释放整套 SwapChain，保障显存 100% 归零。
    fn release_surface_l1_immediate(&mut self) {
        self.backdrop_cache.on_window_hidden();
        self.hidden_since_ms = None;
        self.presenter = None;
    }

    /// 定时清理已满宽限期的隐藏态动态 SwapChain。
    fn purge_if_expired(&mut self, now_ms: u64, grace_ms: u64) {
        if self.presenter.is_some()
            && should_release_deferred_dynamic_surface(self.hidden_since_ms, now_ms, grace_ms)
        {
            self.release_surface_l1_immediate();
        }
    }
}

enum DCompWindowEntry {
    Static(DCompStaticPresenter),
    Dynamic(DCompDynamicSlot),
}

thread_local! {
    static DCOMP_WINDOWS: RefCell<HashMap<isize, DCompWindowEntry>> = RefCell::new(HashMap::new());
    /// 记录运行期因设备异常主动退化为 `WS_EX_LAYERED` 的窗口类，避免短时间内反复重建。
    static DCOMP_FALLBACK_CLASSES: RefCell<HashSet<String>> = RefCell::new(HashSet::new());
}

static DCOMP_SURFACE_DRAW_MUTEX: Mutex<()> = Mutex::new(());

thread_local! {
    static DCOMP_DRAW_ACTIVE_ON_THREAD: Cell<bool> = const { Cell::new(false) };
}

pub(crate) struct DcompSurfaceDrawGuard {
    _guard: MutexGuard<'static, ()>,
}

impl Drop for DcompSurfaceDrawGuard {
    fn drop(&mut self) {
        DCOMP_DRAW_ACTIVE_ON_THREAD.with(|flag| flag.set(false));
    }
}

/// 进程级 `IDCompositionSurface::BeginDraw..EndDraw` 串行互斥锁（附带同线程重入自死锁防御）：
/// Windows DirectComposition 禁止同一 `IDCompositionDevice` 在多条线程同时存在活跃 `BeginDraw`
/// （并发调用会触发 `DCOMPOSITION_ERROR_SURFACE_BEING_RENDERED (0x88980801)`）。
#[inline]
pub(crate) fn try_lock_dcomp_surface_draw() -> Result<DcompSurfaceDrawGuard, &'static str> {
    if DCOMP_DRAW_ACTIVE_ON_THREAD.with(|flag| flag.get()) {
        return Err("re-entrant IDCompositionSurface::BeginDraw detected on same thread");
    }
    let guard = DCOMP_SURFACE_DRAW_MUTEX
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    DCOMP_DRAW_ACTIVE_ON_THREAD.with(|flag| flag.set(true));
    Ok(DcompSurfaceDrawGuard { _guard: guard })
}

/// 判断 DComp `present` 错误是否属于真正的 GPU 设备丢失/重置，仅在此类错误时才允许销毁并重建全局共享 GPU 设备；
/// `0x88980801` (`DCOMPOSITION_ERROR_SURFACE_BEING_RENDERED`) 等单槽表面瞬态异常严禁 `invalidate_device()`，
/// 防止跨线程/跨窗口产生混代 COM 强引用泄漏导致闲置无法归零。
pub(crate) fn should_invalidate_gpu_device_on_present_error(err: &str) -> bool {
    let low = err.to_ascii_lowercase();
    if low.contains("0x88980801") || low.contains("being_rendered") || low.contains("surface_being_rendered") {
        return false;
    }
    low.contains("device_removed")
        || low.contains("device_reset")
        || low.contains("recreate_target")
        || low.contains("0x887a0005")
        || low.contains("0x887a0007")
        || low.contains("0x8899000c")
}

/// 隐藏单窗 L1 显存归零（由 `native_win::hide_native_window` 自动联动调用）：
/// B 档静态表面立即归零；A 档高频动态 SwapChain 进入 3 秒滞后回收，兼顾 0 卡顿与空闲归零。
pub fn release_dcomp_surface_for_hwnd(hwnd_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    let now = now_epoch_ms();
    DCOMP_WINDOWS.with(|cell| {
        if let Some(entry) = cell.borrow_mut().get_mut(&(hwnd_raw as isize)) {
            match entry {
                DCompWindowEntry::Static(s) => s.release_surface_l1(),
                DCompWindowEntry::Dynamic(d) => d.mark_hidden_deferred_release(now),
            }
        }
    });
}

/// 定时清扫已超过 3 秒隐藏宽限期的 A 档动态 SwapChain，确保静止空闲后显存 100% 归零。
pub fn purge_expired_dynamic_dcomp_surfaces(now_ms: u64) {
    DCOMP_WINDOWS.with(|cell| {
        for (&raw, entry) in cell.borrow_mut().iter_mut() {
            if let DCompWindowEntry::Dynamic(d) = entry {
                let h = HWND(raw as *mut c_void);
                if !unsafe { IsWindowVisible(h).as_bool() } {
                    d.purge_if_expired(now_ms, DYNAMIC_SWAPCHAIN_IDLE_RELEASE_MS);
                }
            }
        }
    });
}

/// 销毁单窗彻底清除 DComp 条目（由 `native_win::destroy_native_window` 自动联动调用）。
pub fn destroy_dcomp_presenter_for_hwnd(hwnd_raw: usize) {
    if hwnd_raw == 0 {
        return;
    }
    DCOMP_WINDOWS.with(|cell| {
        cell.borrow_mut().remove(&(hwnd_raw as isize));
    });
}

/// L1 闲置批量表面归零：释放全部已挂起浮窗的大表面显存并保活轻量 Target 壳与 `SharedGpuContext`。
pub fn release_all_dcomp_surfaces_l1() {
    DCOMP_WINDOWS.with(|cell| {
        for (&raw, entry) in cell.borrow_mut().iter_mut() {
            let h = HWND(raw as *mut c_void);
            if !unsafe { IsWindowVisible(h).as_bool() } {
                match entry {
                    DCompWindowEntry::Static(s) => s.release_surface_l1(),
                    DCompWindowEntry::Dynamic(d) => d.release_surface_l1_immediate(),
                }
            }
        }
    });
}

/// L2 深度冷路径回收：彻底清空全部 DComp Target/Visual/Surface/SwapChain，保障 `SharedGpuContext` 引用计数归 0。
pub fn release_all_dcomp_presenters_cold_path() {
    DCOMP_WINDOWS.with(|cell| {
        cell.borrow_mut().clear();
    });
}

/// B 档纯 GPU 零重绘整体透明度快路径（供 Keycast / Toast 等淡出阶段直接调 `EffectGroup::SetOpacity2`）。
#[allow(dead_code)]
pub fn set_dcomp_window_opacity_fast(hwnd_raw: usize, alpha: u8) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    DCOMP_WINDOWS.with(|cell| {
        if let Some(DCompWindowEntry::Static(s)) = cell.borrow_mut().get_mut(&(hwnd_raw as isize)) {
            s.set_opacity_fast(alpha)
        } else {
            false
        }
    })
}

/// 创建或复用支持 DirectComposition (`WS_EX_NOREDIRECTIONBITMAP`) 与自动 Layered 降级的通用原生浮窗。
#[allow(clippy::too_many_arguments)]
pub fn ensure_dcomp_popup_window(
    existing: &mut usize,
    class_name: &str,
    title: &str,
    wnd_proc: WNDPROC,
    cursor_id: PCWSTR,
    rect: RectI,
    click_through: bool,
    no_activate: bool,
    exclude_from_capture: bool,
    param_lparam: isize,
) -> Result<HWND, String> {
    let class_fell_back = DCOMP_FALLBACK_CLASSES.with(|s| s.borrow().contains(class_name));
    if !should_use_dcomp_overlay_window() || class_fell_back {
        return crate::native_win::ensure_layered_popup_window(
            existing,
            class_name,
            title,
            wnd_proc,
            cursor_id,
            rect,
            click_through,
            no_activate,
            exclude_from_capture,
            param_lparam,
        );
    }

    let hinst = ensure_class_registered(class_name, wnd_proc, cursor_id)?;
    let ex = WINDOW_EX_STYLE(compute_dcomp_overlay_ex_style(
        click_through,
        no_activate,
        true,
        false,
    ));
    let cur_tid = unsafe { GetCurrentThreadId() };
    let hwnd = if *existing != 0 {
        let h = HWND(*existing as *mut c_void);
        let owner_tid = unsafe { GetWindowThreadProcessId(h, None) };
        if unsafe { IsWindow(Some(h)).as_bool() } && owner_tid == cur_tid {
            let cur_style = unsafe { GetWindowLongW(h, GWL_STYLE) } as u32;
            let cur_ex = unsafe { GetWindowLongW(h, GWL_EXSTYLE) } as u32;
            if (cur_style & WS_CHILD.0) != 0 || (cur_ex & WS_EX_NOREDIRECTIONBITMAP.0) == 0 {
                destroy_dcomp_presenter_for_hwnd(*existing);
                unsafe {
                    let _ = DestroyWindow(h);
                }
                *existing = 0;
                HWND::default()
            } else {
                h
            }
        } else {
            destroy_dcomp_presenter_for_hwnd(*existing);
            *existing = 0;
            HWND::default()
        }
    } else {
        HWND::default()
    };

    let w = rect.width().max(1);
    let h = rect.height().max(1);
    let hwnd = if hwnd.0.is_null() {
        let cls_w = to_wide_null(class_name);
        let title_w = to_wide_null(title);
        let owner_hwnd = if should_attach_overlay_helper_owner(false, no_activate) {
            ensure_overlay_helper_owner_window()
        } else {
            None
        };
        let created = unsafe {
            CreateWindowExW(
                ex,
                PCWSTR(cls_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP,
                rect.left,
                rect.top,
                w,
                h,
                owner_hwnd,
                None,
                Some(hinst),
                Some(param_lparam as *const c_void),
            )
        }
        .map_err(|e| format!("CreateWindowExW(DComp:{class_name}) failed: {e}"))?;
        apply_taskbar_safe_overlay_attributes(created, click_through);
        *existing = created.0 as usize;
        created
    } else {
        sync_popup_click_through_ex_style(hwnd, click_through, Some(no_activate));
        let mut cur_rc = RECT::default();
        let geom_same = unsafe { GetWindowRect(hwnd, &mut cur_rc).is_ok() }
            && cur_rc.left == rect.left
            && cur_rc.top == rect.top
            && (cur_rc.right - cur_rc.left) == w
            && (cur_rc.bottom - cur_rc.top) == h;
        let is_top =
            (unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0) != 0;
        if !geom_same || (!cfg!(test) && !is_top) {
            let flags = if cfg!(test) {
                SWP_NOACTIVATE | SWP_NOZORDER
            } else {
                SWP_NOACTIVATE | SWP_NOOWNERZORDER
            };
            let insert_after = if cfg!(test) { None } else { Some(HWND_TOPMOST) };
            unsafe {
                let _ = SetWindowPos(hwnd, insert_after, rect.left, rect.top, w, h, flags);
            }
        }
        hwnd
    };

    apply_display_affinity(hwnd, exclude_from_capture);
    Ok(hwnd)
}

/// 通用 DirectComposition A/B 档或自动 Layered 回退玻璃渲染上屏入口。
#[allow(clippy::too_many_arguments)]
pub fn present_dcomp_or_layered_glass_window<F>(
    tier: OverlaySurfaceTier,
    tag: &str,
    hwnd: HWND,
    rect: RectI,
    radius_px: i32,
    alpha: u8,
    no_activate: bool,
    topmost: Option<bool>,
    backdrop_query: Option<&BackdropCacheQuery>,
    draw_fn: F,
) -> Result<(), String>
where
    F: FnOnce(
        &SharedGraphics,
        &ID2D1RenderTarget,
        &ThemePalette,
        FloatingOverlayStyle,
        Option<&GlassBackdropContext>,
    ),
{
    if hwnd.is_invalid() || hwnd.0.is_null() {
        return Ok(());
    }
    if !is_hwnd_dcomp_noredir(hwnd) {
        return present_layered_glass_d2d_window_with_topmost(
            tag,
            hwnd,
            rect,
            radius_px,
            alpha,
            no_activate,
            topmost,
            backdrop_query,
            draw_fn,
        );
    }

    let hub = OverlayThemeHub::global();
    let snap = hub.snapshot();
    let palette = hub.current_palette();
    let floating_style = hub.current_floating_style();
    let is_vis = unsafe { IsWindowVisible(hwnd).as_bool() };
    let effective_bq = backdrop_query.map(|q| BackdropCacheQuery {
        target_screen_rect: q.target_screen_rect,
        window_visible: is_vis,
        current_visible_window_rect: if is_vis {
            Some(q.target_screen_rect)
        } else {
            None
        },
        is_dragging: q.is_dragging,
        is_dark: snap.effective_dark,
        overlay_style: floating_style,
        material: to_graphics_material(snap.surface_material),
        high_contrast: snap.capabilities.high_contrast,
        transparency_enabled: snap.capabilities.transparency_enabled,
    });

    let w = rect.width().max(1) as u32;
    let h = rect.height().max(1) as u32;
    let key = hwnd.0 as isize;
    let mut draw_opt = Some(draw_fn);

    let dcomp_res = with_overlay_gfx(|gfx| {
        DCOMP_WINDOWS.with(|cell| {
            let mut map = cell.borrow_mut();
            let entry = match map.get_mut(&key) {
                Some(e) => e,
                None => {
                    let created = match tier {
                        OverlaySurfaceTier::StaticSurface => {
                            DCompWindowEntry::Static(DCompStaticPresenter::try_create(hwnd)?)
                        }
                        OverlaySurfaceTier::DynamicSwapChain => {
                            DCompWindowEntry::Dynamic(DCompDynamicSlot::new())
                        }
                    };
                    map.insert(key, created);
                    map.get_mut(&key).unwrap()
                }
            };
            match entry {
                DCompWindowEntry::Static(s) => s.present(w, h, alpha, effective_bq.as_ref(), |rt, bg| {
                    if let Some(f) = draw_opt.take() {
                        f(gfx, rt, &palette, floating_style, bg.as_ref());
                    }
                }),
                DCompWindowEntry::Dynamic(d) => {
                    d.present(hwnd, w, h, effective_bq.as_ref(), |rt, bg| {
                        if let Some(f) = draw_opt.take() {
                            f(gfx, rt, &palette, floating_style, bg.as_ref());
                        }
                    })
                }
            }
        })
    })
    .unwrap_or_else(|| Err("SharedGraphics unavailable".to_string()));

    if let Err(err) = dcomp_res {
        destroy_dcomp_presenter_for_hwnd(hwnd.0 as usize);
        if should_invalidate_gpu_device_on_present_error(&err) {
            t3k_warn!(
                "[WARN] dcomp_surface({tag}) present hit GPU device fault ({err}); coordinating cross-thread GPU release and rebuild"
            );
            crate::surface_host::invalidate_shared_gpu_device_coordinated();
        } else {
            t3k_warn!(
                "[WARN] dcomp_surface({tag}) present failed ({err}); cleared single window slot while keeping shared GPU device intact"
            );
        }
        return Err(err);
    }

    unsafe {
        if cfg!(test) {
            let _ = ShowWindow(hwnd, SW_HIDE);
        } else {
            // 已可见且几何与置顶状态均满足时跳过高频冗余 SetWindowPos，彻底消灭 60ms 呼吸周期 Z-Order 闪烁
            let mut cur_rc = RECT::default();
            let geom_same = GetWindowRect(hwnd, &mut cur_rc).is_ok()
                && cur_rc.left == rect.left
                && cur_rc.top == rect.top
                && (cur_rc.right - cur_rc.left) == w as i32
                && (cur_rc.bottom - cur_rc.top) == h as i32;
            let is_top = (GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0) != 0;
            let z_satisfied = match topmost {
                Some(true) => is_top,
                Some(false) => is_vis || !is_top,
                None => true,
            };
            if !(is_vis && geom_same && z_satisfied) {
                let (insert_after, z_flag) = match topmost {
                    Some(true) => (Some(HWND_TOPMOST), SET_WINDOW_POS_FLAGS(0)),
                    Some(false) => {
                        if is_vis {
                            (None, SWP_NOZORDER)
                        } else {
                            (Some(HWND_NOTOPMOST), SET_WINDOW_POS_FLAGS(0))
                        }
                    }
                    None => (None, SWP_NOZORDER),
                };
                let show_flags = if no_activate || is_vis {
                    SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOOWNERZORDER | z_flag
                } else {
                    SWP_SHOWWINDOW | SWP_NOOWNERZORDER | z_flag
                };
                let _ = SetWindowPos(
                    hwnd,
                    insert_after,
                    rect.left,
                    rect.top,
                    w as i32,
                    h as i32,
                    show_flags,
                );
            }
        }
    }
    mark_window_visible(tag, hwnd, w as i32, h as i32, radius_px, now_epoch_ms());
    Ok(())
}

/// 便捷入口：不需 `GlassBackdropContext` 的 DirectComposition A/B 档或自动 Layered 回退上屏。
#[allow(clippy::too_many_arguments)]
pub fn present_dcomp_or_layered_d2d_window<F>(
    tier: OverlaySurfaceTier,
    tag: &str,
    hwnd: HWND,
    rect: RectI,
    radius_px: i32,
    alpha: u8,
    no_activate: bool,
    backdrop_query: Option<&BackdropCacheQuery>,
    draw_fn: F,
) -> Result<(), String>
where
    F: FnOnce(&SharedGraphics, &ID2D1RenderTarget, &ThemePalette, FloatingOverlayStyle),
{
    present_dcomp_or_layered_glass_window(
        tier,
        tag,
        hwnd,
        rect,
        radius_px,
        alpha,
        no_activate,
        Some(true),
        backdrop_query,
        |gfx, rt, palette, style, _bg| draw_fn(gfx, rt, palette, style),
    )
}

/// 当运行期 DComp 呈现失败时，将指定窗口类标记为降级类，下次建窗自动平滑切回 `WS_EX_LAYERED`。
#[allow(dead_code)]
pub fn mark_dcomp_class_fallback(class_name: &str) {
    DCOMP_FALLBACK_CLASSES.with(|s| {
        s.borrow_mut().insert(class_name.to_string());
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dcomp_overlay_ex_style_enforces_click_through_vs_interactive_contract() {
        // 穿透态：必须同时带 NOREDIRECTIONBITMAP + LAYERED + TRANSPARENT 保障跨进程鼠标穿透
        let ct = compute_dcomp_overlay_ex_style(true, true, true, false);
        assert_ne!(ct & WS_EX_NOREDIRECTIONBITMAP.0, 0);
        assert_ne!(ct & WS_EX_LAYERED.0, 0);
        assert_ne!(ct & WS_EX_TRANSPARENT.0, 0);
        assert_ne!(ct & WS_EX_NOACTIVATE.0, 0);
        assert_ne!(ct & WS_EX_TOOLWINDOW.0, 0);

        // 可点击交互态：必须带 NOREDIRECTIONBITMAP 且严禁携带 WS_EX_LAYERED
        let interactive = compute_dcomp_overlay_ex_style(false, true, true, false);
        assert_ne!(interactive & WS_EX_NOREDIRECTIONBITMAP.0, 0);
        assert_eq!(interactive & WS_EX_LAYERED.0, 0);
        assert_eq!(interactive & WS_EX_TRANSPARENT.0, 0);
        assert_ne!(interactive & WS_EX_NOACTIVATE.0, 0);
    }

    #[test]
    fn dynamic_click_through_transition_preserves_dcomp_and_layered_invariants() {
        // DComp 窗从绘制交互态切至穿透态再切回交互态
        let dcomp_draw = compute_dcomp_overlay_ex_style(false, false, true, false);
        let dcomp_pass = compute_click_through_ex_style_transition(dcomp_draw, true, Some(true));
        assert_ne!(dcomp_pass & WS_EX_NOREDIRECTIONBITMAP.0, 0);
        assert_ne!(dcomp_pass & WS_EX_LAYERED.0, 0);
        assert_ne!(dcomp_pass & WS_EX_TRANSPARENT.0, 0);
        assert_ne!(dcomp_pass & WS_EX_NOACTIVATE.0, 0);

        let dcomp_back = compute_click_through_ex_style_transition(dcomp_pass, false, Some(false));
        assert_ne!(dcomp_back & WS_EX_NOREDIRECTIONBITMAP.0, 0);
        assert_eq!(dcomp_back & WS_EX_LAYERED.0, 0);
        assert_eq!(dcomp_back & WS_EX_TRANSPARENT.0, 0);
        assert_eq!(dcomp_back & WS_EX_NOACTIVATE.0, 0);

        // Layered 降级窗来回切换始终保留 WS_EX_LAYERED
        let lay_draw = WS_EX_LAYERED.0 | WS_EX_TOPMOST.0 | WS_EX_TOOLWINDOW.0;
        let lay_pass = compute_click_through_ex_style_transition(lay_draw, true, Some(true));
        assert_eq!(lay_pass & WS_EX_NOREDIRECTIONBITMAP.0, 0);
        assert_ne!(lay_pass & WS_EX_LAYERED.0, 0);
        assert_ne!(lay_pass & WS_EX_TRANSPARENT.0, 0);
        let lay_back = compute_click_through_ex_style_transition(lay_pass, false, Some(false));
        assert_ne!(lay_back & WS_EX_LAYERED.0, 0);
        assert_eq!(lay_back & WS_EX_TRANSPARENT.0, 0);
    }

    #[test]
    fn present_error_policy_never_invalidates_shared_gpu_on_surface_being_rendered() {
        assert!(!should_invalidate_gpu_device_on_present_error(
            "IDCompositionSurface::BeginDraw: DCOMPOSITION_ERROR_SURFACE_BEING_RENDERED (0x88980801)"
        ));
        assert!(!should_invalidate_gpu_device_on_present_error(
            "CreateSurface(320x120): E_OUTOFMEMORY"
        ));
        assert!(should_invalidate_gpu_device_on_present_error(
            "D2D EndDraw: D2DERR_RECREATE_TARGET (0x8899000C)"
        ));
        assert!(should_invalidate_gpu_device_on_present_error(
            "DXGI SwapChain Present failed: DXGI_ERROR_DEVICE_REMOVED (0x887A0005)"
        ));
    }

    #[test]
    fn concurrent_dcomp_surface_begin_draw_serialized_and_releases_to_zero() {
        let ctx = std::sync::Arc::new(SharedGpuContext::new_isolated(Some(false)));
        let Ok(probe_bundle) = ctx.acquire_d2d_device() else {
            ctx.release_for_shutdown();
            return;
        };
        let Ok(probe_dcomp) = ctx.acquire_dcomposition_device() else {
            drop(probe_bundle);
            assert!(ctx.release_idle_devices_if_unused());
            ctx.release_for_shutdown();
            return;
        };
        drop(probe_dcomp);
        drop(probe_bundle);

        let mut handles = Vec::new();
        for tid_idx in 0..2 {
            let ctx_c = std::sync::Arc::clone(&ctx);
            handles.push(std::thread::spawn(move || {
                let bundle_c = ctx_c.acquire_d2d_device().expect("acquire_d2d_device");
                let dcomp_c = ctx_c
                    .acquire_dcomposition_device()
                    .expect("acquire_dcomposition_device");
                let surf = unsafe {
                    dcomp_c
                        .CreateSurface(
                            64,
                            64,
                            DXGI_FORMAT_B8G8R8A8_UNORM,
                            DXGI_ALPHA_MODE_PREMULTIPLIED,
                        )
                        .expect("CreateSurface")
                };
                let d2d_ctx = unsafe {
                    bundle_c
                        .d2d_device
                        .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)
                        .expect("CreateDeviceContext")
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
                for iter in 0..24 {
                    let _guard = try_lock_dcomp_surface_draw().expect("acquire dcomp draw lock");
                    let mut offset = POINT::default();
                    let dxgi_surf: IDXGISurface = unsafe { surf.BeginDraw(None, &mut offset) }
                        .unwrap_or_else(|e| {
                            panic!("thread {tid_idx} iter {iter} BeginDraw failed: {e}")
                        });
                    let bmp = unsafe { d2d_ctx.CreateBitmapFromDxgiSurface(&dxgi_surf, Some(&bp)) }
                        .expect("CreateBitmapFromDxgiSurface");
                    unsafe {
                        d2d_ctx.SetTarget(&bmp);
                        d2d_ctx.BeginDraw();
                        d2d_ctx.Clear(Some(&D2D1_COLOR_F {
                            r: 0.0,
                            g: 0.0,
                            b: 0.0,
                            a: 0.0,
                        }));
                        d2d_ctx.EndDraw(None, None).expect("d2d EndDraw");
                        d2d_ctx.SetTarget(None);
                    }
                    drop(bmp);
                    drop(dxgi_surf);
                    unsafe {
                        surf.EndDraw().expect("surf EndDraw");
                        dcomp_c.Commit().expect("dcomp Commit");
                    }
                }
            }));
        }
        for h in handles {
            h.join().expect("concurrent BeginDraw thread panicked");
        }

        assert!(
            ctx.release_idle_devices_if_unused(),
            "并发 DComp Surface 渲染全部释放后 SharedGpuContext 必须归零"
        );
        let probe = ctx.last_release_probe();
        assert!(!ctx.has_live_devices());
        assert!(probe.all_zero_released);
        ctx.release_for_shutdown();
    }

    #[test]
    fn dcomp_surface_draw_lock_rejects_same_thread_reentrancy() {
        let g1 = try_lock_dcomp_surface_draw().expect("first draw lock acquisition");
        assert!(
            try_lock_dcomp_surface_draw().is_err(),
            "同一线程 draw_fn 内若发生重入锁定必须立即报错返回，严禁自死锁"
        );
        drop(g1);
        let g2 = try_lock_dcomp_surface_draw().expect("lock must be acquirable after drop");
        drop(g2);
    }

    #[test]
    fn deferred_dynamic_swapchain_release_enforces_grace_window() {
        assert!(!should_release_deferred_dynamic_surface(
            None,
            10_000,
            DYNAMIC_SWAPCHAIN_IDLE_RELEASE_MS
        ));
        assert!(!should_release_deferred_dynamic_surface(
            Some(10_000),
            12_999,
            DYNAMIC_SWAPCHAIN_IDLE_RELEASE_MS
        ));
        assert!(should_release_deferred_dynamic_surface(
            Some(10_000),
            13_000,
            DYNAMIC_SWAPCHAIN_IDLE_RELEASE_MS
        ));
        assert!(should_release_deferred_dynamic_surface(
            Some(10_000),
            20_000,
            DYNAMIC_SWAPCHAIN_IDLE_RELEASE_MS
        ));
    }
}
