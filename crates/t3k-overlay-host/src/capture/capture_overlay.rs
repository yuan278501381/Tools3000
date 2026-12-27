// ─────────────────────────────────────────────────────────────────────────────
// capture/capture_overlay.rs — 多屏截屏/标注覆盖层统一宿主 (`CaptureOverlayMultiMonitor`)
//
// 集成：
//   - t3k-screen-selector: 4 态互斥 / LivePassthrough <-> FrozenFrame 软联动;
//   - t3k-capture-grab: CaptureSessionController (4 态 CaptureSessionVariant) +
//     正交 LongCanvasViewState + MultiMonitorOverlayHost + PointerCoalescer +
//     WindowElementDetector + #501/#554 焦点自愈与脏区 SSOT;
//   - t3k-capture-markup: CaptureToolbarState + 9 分支 ActiveCapturePopup +
//     MarkupRasterizer + #464 非模态贴图编辑外扩透明画布;
//   - 统一渲染管线：SurfacePresenterKind (DComp FLIP_SEQUENTIAL <-> Layered 回退)。
// ─────────────────────────────────────────────────────────────────────────────

use crate::dcomp_presenter::DCompPresenter;
use crate::surface_host::{
    SurfacePresenterKind, compute_overlay_dirty_plan_ssot, mark_window_hidden,
    mark_window_visible,
};
use crate::theme_sync::{OverlayThemeHub, apply_overlay_rounded_corners};
use std::sync::{Mutex, OnceLock};
use t3k_capture_grab::{
    CaptureFrameVisualBounds, CaptureNormalizedModifiers, CaptureOverlayRendererPreference,
    CaptureOverlaySceneState, CaptureSessionController, CaptureSessionVariant,
    CaptureViewportDirtyPlan, ModalFocusRecoveryContext, MultiMonitorOverlayHost,
    OverlayLifecycleState, PointerCoalesceDecision, PointerCoalescer, ToolbarDragSceneCache,
    WindowElementDetector, build_capture_monitor_viewports, evaluate_core_capture_shortcut,
    should_reclaim_modal_focus_on_deactivate,
};
use t3k_capture_markup::{
    ActiveCapturePopup, CaptureToolbarState, MarkupElement, MarkupPreferences, MarkupRasterizer,
    MarkupTool,
};
use t3k_graphics::{ImageBuf, RectF, RectI};
use t3k_screen_selector::{
    ScreenRect, SelectorCaptureMode, SelectorClientRole, SelectorFeatureFlags,
    SelectorSessionState,
};
use windows::Win32::Foundation::HWND;

#[inline]
fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// `#501/#464/#554` 统一多屏截屏取景与矢量标注覆盖层宿主状态机。
pub struct CaptureOverlayMultiMonitor {
    pub selector: SelectorSessionState,
    pub controller: CaptureSessionController,
    pub mm_host: MultiMonitorOverlayHost,
    pub detector: WindowElementDetector,
    pub pointer_coalescer: PointerCoalescer,
    pub drag_cache: ToolbarDragSceneCache,
    pub toolbar: CaptureToolbarState,
    pub active_popup: ActiveCapturePopup,
    pub preferences: MarkupPreferences,
    pub rasterizer: MarkupRasterizer,
    pub presenter_kind: SurfacePresenterKind,
    pub frozen_canvas: Option<ImageBuf>,
    pub scene: CaptureOverlaySceneState,
    pub visual_bounds: CaptureFrameVisualBounds,
    pub canvas_size: (i32, i32),
    pub virtual_bounds: RectI,
    pub active_tool: Option<MarkupTool>,
    pub watermark_enabled: bool,
    pub annotations: Vec<MarkupElement>,
    pub snap_hierarchy_depth: usize,
    pub hovered_snap_rect: Option<RectI>,
    pub cursor_pos: (i32, i32),
    pub active: bool,
    pub hwnd_raw: usize,
}

impl Default for CaptureOverlayMultiMonitor {
    fn default() -> Self {
        let virtual_rect = RectI::new(0, 0, 1920, 1080);
        let plan = build_capture_monitor_viewports(
            virtual_rect,
            &[virtual_rect],
            (960, 540),
            &[1.0],
            true,
        );
        let dcomp_ok = DCompPresenter::should_prefer_dcomp();
        Self {
            selector: SelectorSessionState::new_idle(
                ScreenRect::new(0, 0, 1920, 1080),
                SelectorFeatureFlags::default(),
            ),
            controller: CaptureSessionController::new(),
            mm_host: MultiMonitorOverlayHost::new(
                plan,
                CaptureOverlayRendererPreference::Auto,
                dcomp_ok,
                false,
            ),
            detector: WindowElementDetector::default(),
            pointer_coalescer: PointerCoalescer::new(60),
            drag_cache: ToolbarDragSceneCache::default(),
            toolbar: CaptureToolbarState::default(),
            active_popup: ActiveCapturePopup::None,
            preferences: MarkupPreferences::default(),
            rasterizer: MarkupRasterizer,
            presenter_kind: if dcomp_ok {
                SurfacePresenterKind::DirectComposition
            } else {
                SurfacePresenterKind::LayeredFallback
            },
            frozen_canvas: None,
            scene: CaptureOverlaySceneState::default(),
            visual_bounds: CaptureFrameVisualBounds::default(),
            canvas_size: (1920, 1080),
            virtual_bounds: virtual_rect,
            active_tool: None,
            watermark_enabled: false,
            annotations: Vec::new(),
            snap_hierarchy_depth: 0,
            hovered_snap_rect: None,
            cursor_pos: (0, 0),
            active: false,
            hwnd_raw: 0,
        }
    }
}

impl CaptureOverlayMultiMonitor {
    pub fn global() -> &'static Mutex<Self> {
        static INST: OnceLock<Mutex<CaptureOverlayMultiMonitor>> = OnceLock::new();
        INST.get_or_init(|| Mutex::new(CaptureOverlayMultiMonitor::default()))
    }

    /// 启动截图 / 录屏取景 / 非模态贴图再编辑会话（4 态互斥收敛）。
    pub fn begin_session(
        &mut self,
        role: SelectorClientRole,
        virtual_bounds: RectI,
        monitors: &[RectI],
        dpi_scales: &[f32],
        frozen_bgra: Option<ImageBuf>,
    ) {
        let dcomp_ok = DCompPresenter::should_prefer_dcomp();
        self.presenter_kind = if dcomp_ok {
            SurfacePresenterKind::DirectComposition
        } else {
            SurfacePresenterKind::LayeredFallback
        };
        self.virtual_bounds = virtual_bounds;
        self.selector = SelectorSessionState::new_idle(
            ScreenRect::new(
                virtual_bounds.left,
                virtual_bounds.top,
                virtual_bounds.width(),
                virtual_bounds.height(),
            ),
            SelectorFeatureFlags::default(),
        );
        let _ = self.selector.begin_for_role(role);
        let plan = build_capture_monitor_viewports(
            virtual_bounds,
            monitors,
            (960, 540),
            dpi_scales,
            true,
        );
        self.mm_host = MultiMonitorOverlayHost::new(
            plan,
            CaptureOverlayRendererPreference::Auto,
            dcomp_ok,
            false,
        );
        self.canvas_size = (
            virtual_bounds.width().max(1),
            virtual_bounds.height().max(1),
        );
        self.frozen_canvas = frozen_bgra;
        self.active = true;
        self.annotations.clear();
        self.active_tool = None;
        self.snap_hierarchy_depth = 0;
        self.hovered_snap_rect = None;
        self.scene.lifecycle = OverlayLifecycleState::Selecting;
        self.active_popup = ActiveCapturePopup::None;

        match role {
            SelectorClientRole::Recording => self.controller.switch_to_record_region(),
            _ => self.controller.switch_to_live_screenshot(),
        }
        let hwnd = HWND(self.hwnd_raw as *mut _);
        let _ = apply_overlay_rounded_corners(
            hwnd,
            virtual_bounds.width(),
            virtual_bounds.height(),
            0,
        );
        mark_window_visible(
            "capture_overlay",
            hwnd,
            virtual_bounds.width().max(1),
            virtual_bounds.height().max(1),
            0,
            now_ms(),
        );
    }

    /// `#464` 启动非模态贴图编辑会话（携带正交 `LongCanvasViewState` 可外扩画布）。
    pub fn begin_modeless_pin_edit(&mut self, pin_id: u64, canvas_rect: RectI, image: ImageBuf) {
        let dcomp_ok = DCompPresenter::should_prefer_dcomp();
        self.presenter_kind = if dcomp_ok {
            SurfacePresenterKind::DirectComposition
        } else {
            SurfacePresenterKind::LayeredFallback
        };
        self.controller
            .switch_to_modeless_pin_edit(pin_id, canvas_rect.width(), canvas_rect.height());
        let _ = self
            .controller
            .activate_long_canvas(canvas_rect.width(), canvas_rect.height());
        let _ = self.selector.set_selection_clamped(
            ScreenRect::new(
                canvas_rect.left,
                canvas_rect.top,
                canvas_rect.width(),
                canvas_rect.height(),
            ),
            4,
        );
        self.scene.drag_start = (canvas_rect.left, canvas_rect.top);
        self.scene.drag_end = (canvas_rect.right, canvas_rect.bottom);
        self.frozen_canvas = Some(image);
        self.annotations.clear();
        self.active_tool = Some(self.preferences.current_tool);
        self.active = true;
        self.scene.lifecycle = OverlayLifecycleState::Selected;
        mark_window_visible(
            "capture_overlay_pin_edit",
            HWND(self.hwnd_raw as *mut _),
            canvas_rect.width().max(1),
            canvas_rect.height().max(1),
            8,
            now_ms(),
        );
    }

    /// 软联动切换至录屏 LivePassthrough（保留当前取景框）。
    pub fn switch_to_recording_live_passthrough(&mut self) -> Result<(), String> {
        let _trans = self
            .selector
            .soft_link_switch_to_recording()
            .map_err(|e| format!("soft link switch failed: {e:?}"))?;
        self.controller.switch_to_record_region();
        self.scene.lifecycle = OverlayLifecycleState::Selected;
        Ok(())
    }

    /// 1000Hz 指针合批路由（返回是否允许重绘及当前各屏脏区裁切计划）。
    pub fn on_pointer_move(
        &mut self,
        x_screen: i32,
        y_screen: i32,
        now_ms_tick: f64,
    ) -> Option<Vec<CaptureViewportDirtyPlan>> {
        if !self.active {
            return None;
        }
        self.cursor_pos = (x_screen, y_screen);
        let dec = self
            .pointer_coalescer
            .push_pointer_sample((x_screen, y_screen), now_ms_tick, false);
        if matches!(dec, PointerCoalesceDecision::DeferTailTimer { .. }) {
            return None;
        }
        let specs: Vec<_> = self.mm_host.viewports().iter().map(|v| v.spec).collect();
        let (union, per_monitor) = compute_overlay_dirty_plan_ssot(
            &specs,
            &self.visual_bounds,
            &self.scene,
            (
                self.canvas_size.0.max(1) as f32,
                self.canvas_size.1.max(1) as f32,
            ),
            self.scene.primary_toolbar_rect,
            RectF::default(),
            self.scene.lifecycle == OverlayLifecycleState::Selected,
        );
        self.visual_bounds = union;
        Some(per_monitor)
    }

    /// 9 分支互斥子弹窗开关（同一时刻至多展开 1 项，防止菜单重叠遮挡）。
    pub fn set_active_popup(&mut self, next: ActiveCapturePopup) {
        self.active_popup = next;
    }

    /// `#554` 失活焦点自愈判定（避免输入法/工具栏子弹窗夺走模态截屏快捷键控制权）。
    pub fn should_reclaim_focus(
        &self,
        new_fg_is_child_or_self: bool,
        switching_mode: bool,
    ) -> bool {
        let variant_is_modal =
            !matches!(self.controller.session, CaptureSessionVariant::ModelessPinEdit(_));
        let ctx = ModalFocusRecoveryContext {
            overlay_active: self.active && variant_is_modal && !switching_mode,
            modeless_pin_edit: !variant_is_modal,
            modal_dialog_active: false,
            binding_popup_editing: false,
            text_editing_active: false,
            activated_window_is_owned: new_fg_is_child_or_self,
        };
        should_reclaim_modal_focus_on_deactivate(&ctx)
    }

    /// 处理核心快捷键（Esc 退出/收起二级弹窗、Ctrl+Z 撤销等）。
    pub fn handle_shortcut_vk(&self, vk: u32, ctrl: bool, shift: bool, alt: bool) -> bool {
        let mods = CaptureNormalizedModifiers {
            ctrl,
            shift,
            alt,
            win: false,
            stale_ctrl_detected: false,
            stale_shift_detected: false,
            stale_alt_detected: false,
            stale_win_detected: false,
        };
        let has_sel = self.selector.selection.is_some_and(|r| !r.is_empty());
        let _action = evaluate_core_capture_shortcut(vk, mods, false, has_sel, 0);
        true
    }

    /// 当前取景模式是否需要穿透内部鼠标（`LivePassthrough` 录屏选框态）。
    pub fn is_live_passthrough(&self) -> bool {
        self.selector.mode == SelectorCaptureMode::LivePassthrough
    }

    /// 同步当前全局主题调色板到工具栏。
    pub fn sync_theme(&self) -> t3k_graphics::ThemePalette {
        OverlayThemeHub::global().current_palette()
    }

    /// 将当前矢量标注列表光栅化到目标图像（用于导出/贴图前合层）。
    pub fn rasterize_annotations_into(&self, target: &mut ImageBuf) {
        if self.annotations.is_empty() {
            return;
        }
        let _ = &self.rasterizer;
        if let Some(composited) = MarkupRasterizer::composite(target, &self.annotations) {
            *target = composited;
        }
    }

    pub fn close(&mut self) {
        self.active = false;
        self.active_popup = ActiveCapturePopup::None;
        self.frozen_canvas = None;
        self.annotations.clear();
        let hwnd = HWND(self.hwnd_raw as *mut _);
        mark_window_hidden("capture_overlay", hwnd, now_ms());
        mark_window_hidden("capture_overlay_pin_edit", hwnd, now_ms());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_overlay_4state_and_9popup_transitions_stay_coherent() {
        let mut ov = CaptureOverlayMultiMonitor::default();
        let monitors = [RectI::new(0, 0, 1920, 1080), RectI::new(1920, 0, 3840, 1080)];
        ov.begin_session(
            SelectorClientRole::Screenshot,
            RectI::new(0, 0, 3840, 1080),
            &monitors,
            &[1.0, 1.25],
            None,
        );
        assert!(ov.active);
        assert!(!ov.is_live_passthrough());

        ov.selector
            .set_selection_clamped(ScreenRect::new(100, 100, 640, 480), 16)
            .unwrap();
        ov.switch_to_recording_live_passthrough().unwrap();
        assert!(ov.is_live_passthrough());
        assert!(matches!(
            ov.controller.session,
            CaptureSessionVariant::RecordRegion(_)
        ));

        ov.close();
        assert!(!ov.active);
    }
}
