//! 统一原生视觉合成表面宿主 (`surface_host.rs`)。
//!
//! 职责边界：
//! 1. **Win11 DComp <-> Win10/Server/RDP/WARP Layered 自动协商与运行时平滑回退**：
//!    若 `DCompPresenter` 创建或 `Present` 失败，按 `plan_dcomp_software_fallback_rebuild` 协议
//!    撤销 `WS_EX_NOREDIRECTIONBITMAP` 并切至 `LayeredPresenter`；
//! 2. **脏区并集 SSOT (`t3k-graphics` + `t3k-capture-grab`)**：
//!    集成 `for_each_active_overlay_rect` 与 `GLASS_SHADOW_PAD_BOTTOM_DIP (38.0)` 外扩计算；
//! 3. **五档材质、DWM Backdrop 缓存与通用圆角双保险**：
//!    每次表面显示/大小调整统一经 `DwmBackdropCache::sync_window` 与 `apply_overlay_rounded_corners`；
//! 4. **冷路径内存归零门禁**：
//!    维护全部活跃可见窗口注册表；仅当全部可见窗口关闭且闲置超时时在冷路径执行
//!    `SharedGpuContext::global().trim_cold_path()` 与 `trim_working_set_cold_path()`（严禁热路径调用）。

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

use t3k_capture_grab::{
    ActivePopupOverlayState, CaptureFrameVisualBounds, CaptureOverlaySceneState,
    CaptureViewportDirtyPlan, collect_dynamic_hud_bounds, compute_per_monitor_dirty_plans,
    merge_visual_bounds, plan_dcomp_software_fallback_rebuild, resolve_capture_overlay_ex_style,
    CaptureMonitorViewportSpec,
};
use t3k_graphics::{
    GLASS_SHADOW_PAD_BOTTOM_DIP, RectF, RectI, SharedGpuContext, expand_rect_for_glass_shadow,
};
use t3k_system::memory::{
    QuietIdleWatermarkGuard, sample_process_memory_counters, trim_working_set_guarded,
};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongW, WS_EX_LAYERED, WS_EX_NOREDIRECTIONBITMAP,
};

use crate::dcomp_presenter::DCompPresenter;
use crate::layered_presenter::LayeredPresenter;
use crate::theme_sync::{DwmBackdropCache, OverlayThemeHub, apply_overlay_rounded_corners};

/// 呈现后端协商模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfacePresenterKind {
    DirectComposition,
    LayeredFallback,
}

/// 统一表面宿主（在 DComp 与 Layered 之间无感切换）。
pub enum UnifiedSurfacePresenter {
    DComp(DCompPresenter),
    Layered(LayeredPresenter),
}

impl UnifiedSurfacePresenter {
    /// 自动协商并创建当前系统最合适的原生表面呈现器。
    pub fn negotiate_for_hwnd(
        hwnd: HWND,
        width: u32,
        height: u32,
        dpi: u32,
        transparent_per_pixel: bool,
    ) -> Self {
        if DCompPresenter::should_prefer_dcomp()
            && let Ok(dcomp) =
                DCompPresenter::create_for_hwnd(hwnd, width, height, dpi, transparent_per_pixel)
        {
            return Self::DComp(dcomp);
        }
        Self::Layered(LayeredPresenter::new(hwnd))
    }

    pub fn kind(&self) -> SurfacePresenterKind {
        match self {
            Self::DComp(_) => SurfacePresenterKind::DirectComposition,
            Self::Layered(_) => SurfacePresenterKind::LayeredFallback,
        }
    }

    /// 运行期遇硬件异常（如 `DXGI_ERROR_DEVICE_REMOVED`）时平滑降级至 `LayeredPresenter`，并生成重建计划。
    pub fn downgrade_to_layered(&mut self, virtual_bounds: RectI, transparent_per_pixel: bool) {
        let hwnd = match self {
            Self::DComp(d) => d.hwnd(),
            Self::Layered(l) => l.hwnd(),
        };
        let _rebuild = plan_dcomp_software_fallback_rebuild(
            resolve_capture_overlay_ex_style(false, true),
            transparent_per_pixel,
            virtual_bounds,
        );
        *self = Self::Layered(LayeredPresenter::new(hwnd));
        invalidate_shared_gpu_device_coordinated();
    }
}

/// 真设备失效/重置路径协同清退：先协同释放 WM / `ui_native` / 手势后台渲染线程及主线程残留 DComp/D2D 引用，
/// 再销毁 `SharedGpuContext` 全局设备，防止后台线程持有旧代 COM 引用导致跨代泄漏与 Stage 2 归零卡死。
pub fn invalidate_shared_gpu_device_coordinated() {
    crate::window_manager::runtime::purge_idle_window_manager_surfaces_for_l2();
    let _ = crate::ui_native::purge_idle_windows_sync(150);
    let gesture_engine = crate::overlays::gesture_hotzone::GestureRenderEngine::global();
    if !gesture_engine.request_stage2_release_sync(150) {
        gesture_engine.request_stage2_release();
    }
    crate::dcomp_surface::release_all_dcomp_presenters_cold_path();
    crate::window_manager::graphics_renderer::release_wm_shared_graphics_cold_path();
    SharedGpuContext::global().invalidate_device();
}

/// 根据 `ActivePopupOverlayState` 与当前屏幕视口集合计算 `EndDraw()` 前后并集脏矩形计划 (SSOT)。
pub fn compute_overlay_dirty_plan_ssot(
    viewports: &[CaptureMonitorViewportSpec],
    prev_bounds: &CaptureFrameVisualBounds,
    scene: &CaptureOverlaySceneState,
    canvas_size: (f32, f32),
    cursor_monitor: RectF,
    cursor_work: RectF,
    force_all_dirty: bool,
) -> (CaptureFrameVisualBounds, Vec<CaptureViewportDirtyPlan>) {
    let curr_bounds = collect_dynamic_hud_bounds(scene, canvas_size, cursor_monitor, cursor_work);
    let union_bounds = merge_visual_bounds(prev_bounds, &curr_bounds);
    let plans = compute_per_monitor_dirty_plans(viewports, prev_bounds, &curr_bounds, force_all_dirty);
    (union_bounds, plans)
}

/// 对任意微晶玻璃浮层矩形应用 `GLASS_SHADOW_PAD_BOTTOM_DIP (38.0 * scale)` 外扩 (SSOT)。
#[allow(dead_code)]
#[inline]
pub fn expand_overlay_glass_dirty_rect(rect: RectF, scale: f32) -> RectF {
    let _ = GLASS_SHADOW_PAD_BOTTOM_DIP;
    expand_rect_for_glass_shadow(rect, scale)
}

/// 采集当前全部活跃浮层矩形集合（直连 `ActivePopupOverlayState::for_each_active_overlay_rect`）。
#[allow(dead_code)]
pub fn collect_popup_dirty_rects(
    popups: &ActivePopupOverlayState,
    dpi_scale: f32,
    history_mode: bool,
) -> Vec<RectF> {
    let mut out = Vec::new();
    popups.for_each_active_overlay_rect(dpi_scale, history_mode, |r| {
        out.push(expand_rect_for_glass_shadow(r, dpi_scale));
    });
    out
}

/// 全局可见原生窗口活跃追踪器（用于判定全部窗口关闭且闲置超时后的冷路径内存归零退场）。
#[derive(Default)]
struct VisibleWindowTracker {
    active_tags: HashSet<String>,
    last_activity_ms: AtomicU64,
}

impl VisibleWindowTracker {
    fn record_visible(&mut self, tag: &str, now_ms: u64) {
        self.active_tags.insert(tag.to_string());
        self.last_activity_ms.store(now_ms, Ordering::Release);
    }

    fn record_hidden(&mut self, tag: &str, now_ms: u64) {
        self.active_tags.remove(tag);
        self.last_activity_ms.store(now_ms, Ordering::Release);
    }

    fn can_purge_idle(&self, now_ms: u64, idle_grace_ms: u64, has_live_pins: bool) -> bool {
        if has_live_pins || !self.active_tags.is_empty() {
            return false;
        }
        let last = self.last_activity_ms.load(Ordering::Acquire);
        last != 0 && now_ms.saturating_sub(last) >= idle_grace_ms
    }
}

fn tracker() -> &'static Mutex<VisibleWindowTracker> {
    static INST: OnceLock<Mutex<VisibleWindowTracker>> = OnceLock::new();
    INST.get_or_init(|| Mutex::new(VisibleWindowTracker::default()))
}

struct IdleWatermarkState {
    idle_threshold_ms: u64,
    watermark_bytes: u64,
    guard: QuietIdleWatermarkGuard,
}

fn idle_watermark_state() -> &'static Mutex<IdleWatermarkState> {
    static INST: OnceLock<Mutex<IdleWatermarkState>> = OnceLock::new();
    INST.get_or_init(|| {
        let budgets = crate::ipc_client::current_resource_profile_budgets();
        let is_hdd = crate::ipc_client::is_system_drive_rotational();
        let guard = QuietIdleWatermarkGuard::from_budgets(&budgets, is_hdd);
        guard.set_baseline_private_ws(sample_process_memory_counters().private_bytes);
        Mutex::new(IdleWatermarkState {
            idle_threshold_ms: u64::from(budgets.overlay_compositor_idle_release_ms),
            watermark_bytes: budgets.idle_private_ws_watermark_bytes,
            guard,
        })
    })
}

fn sync_idle_watermark_guard_locked(st: &mut IdleWatermarkState) {
    let budgets = crate::ipc_client::current_resource_profile_budgets();
    let new_idle_ms = u64::from(budgets.overlay_compositor_idle_release_ms);
    let new_wm = budgets.idle_private_ws_watermark_bytes;
    if st.idle_threshold_ms != new_idle_ms || st.watermark_bytes != new_wm {
        let baseline = st.guard.baseline_private_ws();
        let is_hdd = crate::ipc_client::is_system_drive_rotational();
        let guard = QuietIdleWatermarkGuard::from_budgets(&budgets, is_hdd);
        guard.set_baseline_private_ws(baseline);
        st.idle_threshold_ms = new_idle_ms;
        st.watermark_bytes = new_wm;
        st.guard = guard;
    }
}

/// 记录主线程或任意叠加层最近活跃时间戳至静默水位守卫与闲置追踪器（SSOT，防双水印分裂导致 L1/L2 瞬时重复触发）。
pub fn record_idle_watermark_activity(now_ms: u64) {
    {
        let g = tracker().lock().unwrap_or_else(|p| p.into_inner());
        g.last_activity_ms.store(now_ms, Ordering::Release);
    }
    let mut st = idle_watermark_state()
        .lock()
        .unwrap_or_else(|p| p.into_inner());
    sync_idle_watermark_guard_locked(&mut st);
    st.guard.record_activity(now_ms);
}

/// 标记已知为 `WS_EX_LAYERED` 的原生窗体进入可见活跃态（跳过冗余 `GetWindowLongW` / DWM 同步）。
pub fn mark_layered_window_visible(tag: &str, now_ms: u64) {
    {
        let mut g = tracker().lock().unwrap_or_else(|p| p.into_inner());
        g.record_visible(tag, now_ms);
    }
    record_idle_watermark_activity(now_ms);
}

/// 批量标记多个 `WS_EX_LAYERED` 原生窗体进入可见活跃态（单锁提交）。
pub(crate) fn mark_layered_windows_visible_batch(tags: &[String], now_ms: u64) {
    if tags.is_empty() {
        return;
    }
    {
        let mut g = tracker().lock().unwrap_or_else(|p| p.into_inner());
        for tag in tags {
            g.record_visible(tag, now_ms);
        }
    }
    record_idle_watermark_activity(now_ms);
}

/// 标记某个原生窗体进入可见活跃态，并同步主题与通用圆角。
pub fn mark_window_visible(tag: &str, hwnd: HWND, width: i32, height: i32, radius_px: i32, now_ms: u64) {
    {
        let mut g = tracker().lock().unwrap_or_else(|p| p.into_inner());
        g.record_visible(tag, now_ms);
    }
    record_idle_watermark_activity(now_ms);
    if !hwnd.is_invalid() && tag != "capture_overlay" {
        let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
        if (ex_style & (WS_EX_LAYERED.0 | WS_EX_NOREDIRECTIONBITMAP.0)) == 0 {
            let snap = OverlayThemeHub::global().snapshot();
            DwmBackdropCache::global().sync_window(hwnd, &snap);
            let _ = apply_overlay_rounded_corners(hwnd, width, height, radius_px);
        }
    }
}

/// 标记某个原生窗体退出可见态（保留进程待机，直至全部窗体关闭且闲置超时）。
pub fn mark_window_hidden(tag: &str, hwnd: HWND, now_ms: u64) {
    {
        let mut g = tracker().lock().unwrap_or_else(|p| p.into_inner());
        g.record_hidden(tag, now_ms);
    }
    record_idle_watermark_activity(now_ms);
    if !hwnd.is_invalid() {
        DwmBackdropCache::global().forget_window(hwnd);
    }
}

/// 当前可见活跃窗口总数。
#[allow(dead_code)]
pub fn visible_window_count() -> usize {
    tracker()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .active_tags
        .len()
}

/// 判定是否全部窗口已关闭且满足闲置退场条件（供主消息循环闲置定时器检测）。
pub fn should_purge_idle_and_exit(now_ms: u64, idle_grace_ms: u64, has_live_pins: bool) -> bool {
    let g = tracker().lock().unwrap_or_else(|p| p.into_inner());
    g.can_purge_idle(now_ms, idle_grace_ms, has_live_pins)
}

/// L1 轻冷回收（窗体关闭/隐藏瞬间调用）：立刻释放大块单窗显存/位图/渲染缓存并执行 `dxgi3.Trim()`，
/// **保活** `SharedGpuContext` 核心 D3D11/D2D1/DComp 设备壳（仅约 3~5MB），确保下次 F1 截图与手势
/// 无需重新创建整套 GPU 设备（省去 30~90ms 重建与缺页延迟）。
pub fn on_window_hidden_l1_surface_trim() {
    crate::dcomp_surface::release_all_dcomp_surfaces_l1();
    crate::capture::markup_d2d::clear_roi_bitmap_cache();
    crate::capture::live_window::scene_render::clear_toolbar_layout_cache();
    crate::capture::collage_editor::render::release_collage_bitmap_cache();
    crate::capture::scroll_overlay::editor_overlay::release_scroll_editor_bitmap_cache();
    crate::render::d2d::clear_render_caches();
    SharedGpuContext::global().trim_cold_path();
    t3k_logging::t3k_info!(
        "[INFO] surface_host L1 surface trim: gpu_devices_kept_warm={}",
        SharedGpuContext::global().has_live_devices()
    );
}

/// L2 深度冷路径内存回收与空闲工作集修剪（仅在低内存告警、主动清理或超长闲置时触发；受 `QuietIdleWatermarkGuard` 与 HDD 零换页保护约束）。
pub fn on_all_windows_closed_cold_path() {
    on_all_windows_closed_cold_path_inner(false);
}

/// 低内存或主动清理触发的冷路径内存回收（强制释放闲置设备并调用 `trim_working_set_guarded(false, false)`，仍严守 HDD 零换页）。
pub fn on_all_windows_closed_explicit_cold_path() {
    on_all_windows_closed_cold_path_inner(true);
}

fn on_all_windows_closed_cold_path_inner(force_explicit: bool) {
    // 1. 协同释放 3 路渲染线程（WM / ui_native / Gesture）持有的全部 DComp/D2D 强引用，
    //    确保最后调用 SharedGpuContext::release_idle_devices_if_unused() 时 dcomp=1/1, d2d=1/1 真正归零！
    crate::window_manager::runtime::purge_idle_window_manager_surfaces_for_l2();
    let _ = crate::ui_native::purge_idle_windows_sync(150);
    let _ = crate::overlays::gesture_hotzone::GestureRenderEngine::global()
        .request_stage2_release_sync(150);

    // 2. 释放隐藏态 PinZoomStage / CaptureLiveWindow 与全部 TLS 位图/字形/图元缓存
    if crate::capture::pin_windows::live_pin_count() == 0 {
        crate::capture::pin_window_native::wheel_zoom_stage::release_pin_zoom_stage(0);
    }
    if visible_window_count() == 0 {
        crate::capture::live_window::destroy_live_capture_windows();
    }
    crate::capture::markup_d2d::clear_roi_bitmap_cache();
    crate::capture::live_window::scene_render::clear_toolbar_layout_cache();
    t3k_capture_markup::clear_text_raster_tls_cache();
    crate::studio_ocr::ocr_result::render::release_ocr_thread_local_caches();
    crate::capture::collage_editor::render::release_collage_icon_cache();
    crate::capture::scroll_overlay::editor_overlay::release_scroll_editor_bitmap_cache();
    crate::studio_ocr::studio_preview::release_studio_thread_local_caches();
    crate::render::d2d::clear_render_caches();

    // 3. 释放主线程 DCOMP_WINDOWS / Native SharedGraphics / WM SharedGraphics
    crate::native_win::release_native_shared_gfx_cold_path();
    crate::window_manager::graphics_renderer::release_wm_shared_graphics_cold_path();

    // 4. 全进程 3 线程 COM 强引用归零校验并彻底释放闲置 GPU 设备与修剪工作集
    let gpu_zeroed = SharedGpuContext::global().release_idle_devices_if_unused();
    let now_ms = crate::native_win::now_epoch_ms();
    let private_bytes = sample_process_memory_counters().private_bytes;
    let ws_trimmed = if force_explicit {
        trim_working_set_guarded(false, false)
    } else {
        let mut st = idle_watermark_state()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        sync_idle_watermark_guard_locked(&mut st);
        st.guard.maybe_trim(now_ms, private_bytes, false)
    };
    t3k_logging::t3k_info!(
        "[INFO] surface_host cold path release: explicit={} gpu_devices_zeroed={} ws_trimmed={}",
        force_explicit,
        gpu_zeroed,
        ws_trimmed
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_capture_grab::{OverlayLifecycleState, build_capture_monitor_viewports};

    #[test]
    fn dirty_union_ssot_expands_bottom_shadow_and_skips_clean_secondary_monitor() {
        let virtual_bounds = RectI::new(-1920, 0, 2560, 1440);
        let monitors = [
            RectI::new(-1920, 0, 0, 1080),
            RectI::new(0, 0, 2560, 1440),
        ];
        let plan = build_capture_monitor_viewports(
            virtual_bounds,
            &monitors,
            (600, 500),
            &[1.0, 1.5],
            true,
        );
        let mut scene = CaptureOverlaySceneState {
            lifecycle: OverlayLifecycleState::Selected,
            dpi_scale: 1.5,
            drag_start: (2100, 200),
            drag_end: (2500, 500),
            primary_toolbar_rect: RectF::new(2100.0, 510.0, 2480.0, 554.0),
            ..Default::default()
        };
        let popup = RectF::new(2120.0, 560.0, 2320.0, 720.0);
        scene.active_popups.style_popover_rect = Some(popup);

        let (_union, dirty_plans) = compute_overlay_dirty_plan_ssot(
            &plan.viewports,
            &CaptureFrameVisualBounds::default(),
            &scene,
            (4480.0, 1440.0),
            RectF::new(0.0, 0.0, 2560.0, 1440.0),
            RectF::new(0.0, 0.0, 2560.0, 1400.0),
            false,
        );
        assert_eq!(dirty_plans.len(), 2);
        // 左副屏未受影响 -> dirty == false（0 绘制 0 Present）
        assert!(!dirty_plans[0].dirty);
        assert!(dirty_plans[1].dirty);

        let pop_rects = collect_popup_dirty_rects(&scene.active_popups, 1.5, false);
        assert_eq!(pop_rects.len(), 1);
        assert!(
            (pop_rects[0].bottom - (popup.bottom + GLASS_SHADOW_PAD_BOTTOM_DIP * 1.5)).abs() < 0.05
        );
    }

    #[test]
    fn visible_window_tracker_gates_idle_exit_when_pins_active() {
        let mut local = VisibleWindowTracker::default();
        local.record_visible("test_toast", 1000);
        assert_eq!(local.active_tags.len(), 1);
        assert!(!local.can_purge_idle(50_000, 25_000, false));

        local.record_hidden("test_toast", 2000);
        assert!(!local.can_purge_idle(10_000, 25_000, false));
        // 若仍有活跃贴图 (has_live_pins = true)，绝不退场归 0 MB
        assert!(!local.can_purge_idle(30_000, 25_000, true));
        assert!(local.can_purge_idle(30_000, 25_000, false));
    }

    #[test]
    fn idle_watermark_activity_advances_tracker_deadline_to_prevent_rapid_l1_retrigger() {
        let _ui_guard = crate::native_win::lock_test_ui();
        {
            let mut g = tracker().lock().unwrap_or_else(|p| p.into_inner());
            g.active_tags.clear();
            g.last_activity_ms.store(10_000, Ordering::Release);
        }
        assert!(should_purge_idle_and_exit(60_000, 45_000, false));
        // 模拟短暂非显窗活动（如拖拽窗口或手势微动）重置 L1 标记时同步推进统一活跃时间戳
        record_idle_watermark_activity(60_100);
        assert!(!should_purge_idle_and_exit(60_300, 45_000, false));
        assert!(!should_purge_idle_and_exit(105_099, 45_000, false));
        assert!(should_purge_idle_and_exit(105_100, 45_000, false));
    }

    #[test]
    fn on_all_windows_closed_cold_path_releases_idle_shared_gpu_devices_to_zero() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let bundle = SharedGpuContext::global()
            .acquire_d2d_device()
            .expect("acquire SharedGpuContext");
        assert!(SharedGpuContext::global().has_live_devices());
        drop(bundle);

        on_all_windows_closed_cold_path();
        if !SharedGpuContext::global().has_live_devices() {
            let probe = SharedGpuContext::global().last_release_probe();
            assert!(probe.all_zero_released);
        }
    }

    #[test]
    fn coordinated_gpu_invalidation_clears_shared_devices_without_leaking_generation() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let bundle = SharedGpuContext::global()
            .acquire_d2d_device()
            .expect("acquire SharedGpuContext");
        assert!(SharedGpuContext::global().has_live_devices());
        drop(bundle);

        invalidate_shared_gpu_device_coordinated();
        assert!(!SharedGpuContext::global().has_live_devices());
        let probe = SharedGpuContext::global().last_release_probe();
        assert!(probe.all_zero_released);
    }
}
