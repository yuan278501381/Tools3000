//! WinServer 2019 `FLIP_SEQUENTIAL` 脏区并集 SSOT 与 Win10 / WARP 工具栏拖动静帧预烘焙缓存。
//!
//! 关键不变量（100% 对齐 `CaptureState.h` 与 `CaptureFrameDirtyBounds.h`）：
//! 1. `ActivePopupOverlayState::for_each_active_popup_rect` 与 `for_each_active_overlay_rect`
//!    作为唯一事实源，同时驱动鼠标点击穿透拦截与 `Present1` 局部脏区提交；
//! 2. 所有微晶玻璃浮层矩形统一经 `t3k_graphics::glass_bar::expand_rect_for_glass_shadow`
//!    外扩底部 `GLASS_SHADOW_PAD_BOTTOM_DIP (38.0 * scale)`，杜绝底影截断与残影；
//! 3. `ToolbarDragSceneCacheKey` + `can_use_toolbar_drag_scene_cache` + `ToolbarDragSceneCache`
//!    确保 Win10 / WARP 拖动工具栏零重绘抖动，且松手 (`on_drag_ended`) 立即释放显存归零。

use serde::{Deserialize, Serialize};
use t3k_graphics::glass_bar::{
    GLASS_SHADOW_PAD_BOTTOM_DIP, GLASS_SHADOW_PAD_SIDE_DIP, GLASS_SHADOW_PAD_TOP_DIP,
    expand_rect_for_glass_shadow,
};
use t3k_graphics::{PointF, RectF, RectI};

use crate::backend::FrozenFrameLease;
use crate::multi_monitor::CaptureFrameVisualBounds;

/// 覆盖层生命周期阶段。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayLifecycleState {
    #[default]
    Idle,
    Selecting,
    Selected,
    Marking,
}

/// 覆盖层模式枚举。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayModeKind {
    #[default]
    Screenshot = 0,
    LongImage = 1,
    RecordRegion = 2,
    Collage = 3,
}

/// 覆盖层所有活跃交互弹层与辅助浮层矩形 SSOT（同时驱动命中拦截与脏区采集）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivePopupOverlayState {
    // ── 交互阻挡型悬浮弹出层（进入 for_each_active_popup_rect） ────────────────
    pub toolbar_customizer_panel_rect: Option<RectF>,
    pub style_popover_rect: Option<RectF>,
    pub dropdown_menu_rect: Option<RectF>,
    pub dropdown_child_menu_rect: Option<RectF>,
    pub slider_popup_rect: Option<RectF>,
    pub open_submenu_rect: Option<RectF>,
    pub size_menu_rect: Option<RectF>,
    pub aspect_ratio_popup_rect: Option<RectF>,
    pub qr_result_popup_rect: Option<RectF>,

    // ── 辅助可视化浮层（仅进入 for_each_active_overlay_rect） ──────────────────
    pub customizer_drag_ghost_center: Option<PointF>,
    pub customizer_scale: f32,
    pub inline_drag_hide_badge_pt: Option<PointF>,
    pub toolbar_layout_scale: f32,
    pub first_run_guide_rect: Option<RectF>,
    pub history_recall_panel_rect: Option<RectF>,
    pub record_mode_dock_rect: Option<RectF>,
    pub qr_chip_rect: Option<RectF>,
    pub hierarchy_badge_rect: Option<RectF>,
    pub last_tooltip_rect: Option<RectF>,
    pub floating_toast_rect: Option<RectF>,
}

impl ActivePopupOverlayState {
    /// 单一事实源：遍历全部交互阻挡型悬浮弹出层矩形（驱动点击拦截与局部脏区提交）。
    pub fn for_each_active_popup_rect<F>(&self, mut emit: F)
    where
        F: FnMut(RectF),
    {
        let mut try_emit = |opt: Option<RectF>| {
            if let Some(rc) = opt
                && rc.right > rc.left + 0.1
                && rc.bottom > rc.top + 0.1
            {
                emit(rc);
            }
        };
        try_emit(self.toolbar_customizer_panel_rect);
        try_emit(self.style_popover_rect);
        try_emit(self.dropdown_menu_rect);
        try_emit(self.dropdown_child_menu_rect);
        try_emit(self.slider_popup_rect);
        try_emit(self.open_submenu_rect);
        try_emit(self.size_menu_rect);
        try_emit(self.aspect_ratio_popup_rect);
        try_emit(self.qr_result_popup_rect);
    }

    /// 单一事实源：遍历全部交互弹层 + 辅助视觉浮层（含拖拽浮影卡、引导胶囊、Tooltip 与 Toast）。
    pub fn for_each_active_overlay_rect<F>(&self, dpi_scale: f32, history_mode: bool, mut emit: F)
    where
        F: FnMut(RectF),
    {
        self.for_each_active_popup_rect(&mut emit);
        let mut try_emit = |opt: Option<RectF>| {
            if let Some(rc) = opt
                && rc.right > rc.left + 0.1
                && rc.bottom > rc.top + 0.1
            {
                emit(rc);
            }
        };

        let cz_scale = if self.customizer_scale > 0.1 {
            self.customizer_scale
        } else {
            dpi_scale.max(1.0)
        };
        if let Some(pt) = self.customizer_drag_ghost_center {
            let hw = 68.0 * cz_scale;
            let hh = 13.0 * cz_scale;
            try_emit(Some(RectF::new(
                pt.x - hw,
                pt.y - hh,
                pt.x + hw,
                pt.y + hh,
            )));
        }

        let s = if self.toolbar_layout_scale > 0.1 {
            self.toolbar_layout_scale
        } else {
            dpi_scale.max(1.0)
        };
        if let Some(pt) = self.inline_drag_hide_badge_pt {
            let hw = 46.0 * s;
            let bh = 26.0 * s;
            try_emit(Some(RectF::new(
                pt.x - hw,
                pt.y - bh - 10.0 * s,
                pt.x + hw,
                pt.y - 10.0 * s,
            )));
        }

        try_emit(self.first_run_guide_rect);
        if history_mode {
            try_emit(self.history_recall_panel_rect);
        }
        try_emit(self.record_mode_dock_rect);
        if self.qr_result_popup_rect.is_none() {
            try_emit(self.qr_chip_rect);
        }
        try_emit(self.hierarchy_badge_rect);
        try_emit(self.last_tooltip_rect);
        try_emit(self.floating_toast_rect);
    }

    /// 命中测试：判定点击坐标是否被任意展开的交互弹层遮挡（防穿透点击底层工具栏）。
    pub fn is_point_blocked_by_capture_popup(&self, pt: PointF) -> bool {
        let mut blocked = false;
        self.for_each_active_popup_rect(|rc| {
            if !blocked
                && pt.x >= rc.left
                && pt.x <= rc.right
                && pt.y >= rc.top
                && pt.y <= rc.bottom
            {
                blocked = true;
            }
        });
        blocked
    }
}

/// 美化外壳指纹字段快照（用于 `ToolbarDragSceneCacheKey`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct BeautyShellFingerprint {
    pub enabled: bool,
    pub style: i32,
    pub mac_theme: i32,
    pub bg_type: i32,
    pub padding: i32,
    pub corner_radius: f32,
    pub torn_edges_mask: u8,
    pub minimal_frame_border: bool,
    pub minimal_frame_show_shadow: bool,
}

/// 单帧截图覆盖层几何与交互状态快照（驱动脏区包络采集与静帧预烘焙键计算）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CaptureOverlaySceneState {
    pub lifecycle: OverlayLifecycleState,
    pub mode: OverlayModeKind,
    pub dpi_scale: f32,
    pub show_crosshair: bool,
    pub current_cursor: (i32, i32),
    pub drag_start: (i32, i32),
    pub drag_end: (i32, i32),
    pub dragging: bool,
    pub is_dragging_toolbar: bool,
    pub has_custom_toolbar_pos: bool,
    pub custom_toolbar_origin: PointF,
    pub corner_radius: f32,
    pub beauty_shell: BeautyShellFingerprint,
    pub primary_toolbar_rect: RectF,
    pub secondary_toolbar_rect: RectF,
    pub selection_side_rect: RectF,
    pub size_hud_rect: RectF,
    pub loupe_hud_rect: RectF,
    pub detected_window_rect: RectF,
    pub active_popups: ActivePopupOverlayState,
    pub is_long_image_mode: bool,
    pub collage_active: bool,
    pub modeless_pin_edit: bool,
    pub history_mode: bool,
    pub history_index: i32,
    pub is_markup_tool_active: bool,
    pub has_interactive_canvas_mutation: bool,
    pub is_editing_text: bool,
    pub eraser_radius: i32,
    pub effect_brush_width: i32,
    pub dynamic_magnifier_radius: i32,
}

impl CaptureOverlaySceneState {
    pub fn selection_rect(&self) -> RectI {
        RectI::new(
            self.drag_start.0.min(self.drag_end.0),
            self.drag_start.1.min(self.drag_end.1),
            self.drag_start.0.max(self.drag_end.0),
            self.drag_start.1.max(self.drag_end.1),
        )
    }
}

/// 收集单帧动态视觉脏区包络（全部微晶玻璃弹层强制按 `GLASS_SHADOW_PAD_BOTTOM_DIP = 38.0 * scale` 外扩）。
pub fn collect_dynamic_hud_bounds(
    state: &CaptureOverlaySceneState,
    canvas_size: (f32, f32),
    cursor_monitor_rect: RectF,
    cursor_work_rect: RectF,
) -> CaptureFrameVisualBounds {
    let mut bounds = CaptureFrameVisualBounds::default();
    if state.is_long_image_mode || state.collage_active || state.modeless_pin_edit || state.history_mode {
        bounds.full_redraw_all_monitors = true;
        return bounds;
    }

    let scale = if state.dpi_scale > 0.0 {
        state.dpi_scale.clamp(1.0, 5.0)
    } else {
        1.0
    };
    let push_if_valid = |rects: &mut Vec<RectF>, r: RectF, inflate: f32| {
        if r.right > r.left + 0.1 && r.bottom > r.top + 0.1 {
            rects.push(r.expand(inflate, inflate));
        }
    };
    let push_glass = |rects: &mut Vec<RectF>, r: RectF| {
        if r.right > r.left + 0.1 && r.bottom > r.top + 0.1 {
            rects.push(expand_rect_for_glass_shadow(r, scale));
        }
    };

    let cur_fx = state.current_cursor.0 as f32;
    let cur_fy = state.current_cursor.1 as f32;
    let cur_mon = if cursor_monitor_rect.is_valid() {
        cursor_monitor_rect
    } else {
        RectF::from_size(canvas_size.0, canvas_size.1)
    };
    let _cur_work = if cursor_work_rect.is_valid() {
        cursor_work_rect
    } else {
        cur_mon
    };

    if state.lifecycle == OverlayLifecycleState::Selecting && !state.dragging {
        if state.show_crosshair {
            push_if_valid(
                &mut bounds.active_rects,
                RectF::new(cur_fx - 3.0, cur_mon.top, cur_fx + 3.0, cur_mon.bottom),
                0.0,
            );
            push_if_valid(
                &mut bounds.active_rects,
                RectF::new(cur_mon.left, cur_fy - 3.0, cur_mon.right, cur_fy + 3.0),
                0.0,
            );
            push_if_valid(
                &mut bounds.active_rects,
                RectF::new(
                    cur_fx - 180.0 * scale,
                    cur_fy - 42.0 * scale,
                    cur_fx + 180.0 * scale,
                    cur_fy + 42.0 * scale,
                ),
                0.0,
            );
        }
        push_if_valid(&mut bounds.active_rects, state.loupe_hud_rect, 14.0 * scale);
        push_if_valid(
            &mut bounds.active_rects,
            state.detected_window_rect,
            12.0 * scale,
        );
        push_glass(&mut bounds.active_rects, state.size_hud_rect);
        state
            .active_popups
            .for_each_active_overlay_rect(scale, state.history_mode, |r| {
                push_glass(&mut bounds.active_rects, r);
            });
        return bounds;
    }

    let sel = state.selection_rect();
    let sel_pad = if state.beauty_shell.enabled {
        ((state.beauty_shell.padding.max(96) as f32) + 64.0).max(160.0) * scale
    } else {
        24.0 * scale
    };
    push_if_valid(&mut bounds.active_rects, sel.to_rect_f(), sel_pad);
    push_glass(&mut bounds.active_rects, state.primary_toolbar_rect);
    push_glass(&mut bounds.active_rects, state.secondary_toolbar_rect);
    push_glass(&mut bounds.active_rects, state.selection_side_rect);
    push_glass(&mut bounds.active_rects, state.size_hud_rect);
    push_if_valid(&mut bounds.active_rects, state.loupe_hud_rect, 16.0 * scale);

    // 拖动工具栏期间提前并入新目标位置包络，防跨屏首帧遗漏标脏
    if state.is_dragging_toolbar
        && state.has_custom_toolbar_pos
        && state.primary_toolbar_rect.is_valid()
    {
        let bar_w = state.primary_toolbar_rect.width();
        let bar_h = state.primary_toolbar_rect.height();
        push_glass(
            &mut bounds.active_rects,
            RectF::from_xywh(
                state.custom_toolbar_origin.x,
                state.custom_toolbar_origin.y,
                bar_w,
                bar_h,
            ),
        );
    }

    state
        .active_popups
        .for_each_active_overlay_rect(scale, state.history_mode, |r| {
            push_glass(&mut bounds.active_rects, r);
        });

    if state.dragging {
        push_if_valid(&mut bounds.active_rects, cur_mon, 0.0);
    } else if state.is_markup_tool_active {
        let brush_r = (state.eraser_radius.max(state.effect_brush_width) as f32) * scale + 24.0 * scale;
        let mag_r = (state.dynamic_magnifier_radius as f32) * scale + 28.0 * scale;
        let pad = (96.0 * scale).max(brush_r.max(mag_r));
        push_if_valid(
            &mut bounds.active_rects,
            RectF::new(cur_fx - pad, cur_fy - pad, cur_fx + pad, cur_fy + pad),
            0.0,
        );
    }
    bounds
}

/// 合并两帧（如 `EndDraw()` 前与 `EndDraw()` 后二次采集）的动态视觉包络并集。
pub fn merge_visual_bounds(
    a: &CaptureFrameVisualBounds,
    b: &CaptureFrameVisualBounds,
) -> CaptureFrameVisualBounds {
    let mut merged = CaptureFrameVisualBounds {
        full_redraw_all_monitors: a.full_redraw_all_monitors || b.full_redraw_all_monitors,
        active_rects: Vec::with_capacity(a.active_rects.len() + b.active_rects.len()),
    };
    merged.active_rects.extend_from_slice(&a.active_rects);
    merged.active_rects.extend_from_slice(&b.active_rects);
    merged
}

// ── Win10 / WARP 工具栏拖动静帧预烘焙缓存 (SSOT) ─────────────────────────────

/// 是否启用微晶玻璃轻量投影路径（仅纯软件/WARP 后端收敛投影层数）。
#[inline]
pub const fn should_use_fast_glass_mode(
    _is_dragging_toolbar: bool,
    is_software_adapter: bool,
) -> bool {
    is_software_adapter
}

/// 拖拽工具栏静态场景缓存指纹键（任意字段变化立即失效重烘焙，杜绝过期画面）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToolbarDragSceneCacheKey {
    pub viewport_w: i32,
    pub viewport_h: i32,
    pub logical_offset_x: i32,
    pub logical_offset_y: i32,
    pub sel_left: i32,
    pub sel_top: i32,
    pub sel_right: i32,
    pub sel_bottom: i32,
    pub corner_radius_deci_px: i32,
    pub dpi_scale_milli: i32,
    pub beauty_enabled: bool,
    pub beauty_style: i32,
    pub beauty_mac_theme: i32,
    pub beauty_bg: i32,
    pub beauty_padding: i32,
    pub beauty_radius_deci_px: i32,
    pub beauty_torn_mask: u8,
    pub beauty_min_border: bool,
    pub beauty_min_shadow: bool,
    pub markup_element_count: usize,
    pub markup_revision: u64,
    pub active_element_id: u32,
    pub history_mode: bool,
    pub history_index: i32,
    pub overlay_mode: i32,
}

/// 纯策略：判定当前覆盖层状态是否允许启用工具栏拖动静帧预烘焙快路径。
#[inline]
pub const fn can_use_toolbar_drag_scene_cache(
    is_dragging_toolbar: bool,
    is_selected_or_marking_state: bool,
    is_long_image_mode: bool,
    collage_active: bool,
    modeless_pin_edit: bool,
    has_interactive_canvas_mutation: bool,
    is_editing_text: bool,
) -> bool {
    is_dragging_toolbar
        && is_selected_or_marking_state
        && !is_long_image_mode
        && !collage_active
        && !modeless_pin_edit
        && !has_interactive_canvas_mutation
        && !is_editing_text
}

pub fn can_use_toolbar_drag_scene_cache_for_state(state: &CaptureOverlaySceneState) -> bool {
    can_use_toolbar_drag_scene_cache(
        state.is_dragging_toolbar,
        matches!(
            state.lifecycle,
            OverlayLifecycleState::Selected | OverlayLifecycleState::Marking
        ),
        state.is_long_image_mode,
        state.collage_active,
        state.modeless_pin_edit,
        state.has_interactive_canvas_mutation || state.dragging,
        state.is_editing_text,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_toolbar_drag_scene_cache_key(
    state: &CaptureOverlaySceneState,
    viewport_w: i32,
    viewport_h: i32,
    logical_offset_x: i32,
    logical_offset_y: i32,
    markup_element_count: usize,
    markup_revision: u64,
    active_element_id: u32,
) -> ToolbarDragSceneCacheKey {
    let sel = state.selection_rect();
    let dpi = if state.dpi_scale > 0.0 {
        state.dpi_scale
    } else {
        1.0
    };
    ToolbarDragSceneCacheKey {
        viewport_w,
        viewport_h,
        logical_offset_x,
        logical_offset_y,
        sel_left: sel.left,
        sel_top: sel.top,
        sel_right: sel.right,
        sel_bottom: sel.bottom,
        corner_radius_deci_px: (state.corner_radius * 10.0).round() as i32,
        dpi_scale_milli: (dpi * 1000.0).round() as i32,
        beauty_enabled: state.beauty_shell.enabled,
        beauty_style: state.beauty_shell.style,
        beauty_mac_theme: state.beauty_shell.mac_theme,
        beauty_bg: state.beauty_shell.bg_type,
        beauty_padding: state.beauty_shell.padding,
        beauty_radius_deci_px: (state.beauty_shell.corner_radius * 10.0).round() as i32,
        beauty_torn_mask: state.beauty_shell.torn_edges_mask,
        beauty_min_border: state.beauty_shell.minimal_frame_border,
        beauty_min_shadow: state.beauty_shell.minimal_frame_show_shadow,
        markup_element_count,
        markup_revision,
        active_element_id,
        history_mode: state.history_mode,
        history_index: state.history_index,
        overlay_mode: state.mode as i32,
    }
}

#[inline]
pub fn is_toolbar_drag_scene_cache_valid(
    has_cached_bitmap: bool,
    cached_key: &ToolbarDragSceneCacheKey,
    current_key: &ToolbarDragSceneCacheKey,
    markup_cache_dirty: bool,
) -> bool {
    has_cached_bitmap && !markup_cache_dirty && cached_key == current_key
}

/// 拖动工具栏静帧预烘焙显存槽位（松手调用 `release_on_drag_end()` 立即释放显存归零）。
#[derive(Debug, Default)]
pub struct ToolbarDragSceneCache {
    key: Option<ToolbarDragSceneCacheKey>,
    baked_frame: Option<FrozenFrameLease>,
}

impl ToolbarDragSceneCache {
    pub fn is_baked(&self) -> bool {
        self.key.is_some() && self.baked_frame.is_some()
    }

    pub fn try_reuse(
        &self,
        current_key: &ToolbarDragSceneCacheKey,
        markup_cache_dirty: bool,
    ) -> Option<FrozenFrameLease> {
        let cached_key = self.key.as_ref()?;
        if !is_toolbar_drag_scene_cache_valid(
            self.baked_frame.is_some(),
            cached_key,
            current_key,
            markup_cache_dirty,
        ) {
            return None;
        }
        self.baked_frame
            .as_ref()
            .map(FrozenFrameLease::share_readonly)
    }

    pub fn store_baked(&mut self, key: ToolbarDragSceneCacheKey, frame: FrozenFrameLease) {
        self.key = Some(key);
        self.baked_frame = Some(frame);
    }

    /// 松手即释放烘焙显存/帧租约，杜绝空闲驻留显存。
    pub fn release_on_drag_end(&mut self) {
        self.key = None;
        self.baked_frame = None;
    }
}

/// 导出玻璃外投影外扩常量（校验 38.0 DIP 底影契约）。
pub const fn glass_shadow_padding_dips() -> (f32, f32, f32) {
    (
        GLASS_SHADOW_PAD_SIDE_DIP,
        GLASS_SHADOW_PAD_TOP_DIP,
        GLASS_SHADOW_PAD_BOTTOM_DIP,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_graphics::{ImageBuf, PixelFormat};

    #[test]
    fn winserver_2019_active_overlay_ssot_and_38px_bottom_shadow_expansion() {
        let mut state = CaptureOverlaySceneState {
            lifecycle: OverlayLifecycleState::Selected,
            dpi_scale: 1.5,
            drag_start: (100, 100),
            drag_end: (500, 400),
            primary_toolbar_rect: RectF::new(100.0, 410.0, 480.0, 454.0),
            ..Default::default()
        };
        let popup = RectF::new(120.0, 460.0, 320.0, 620.0);
        state.active_popups.toolbar_customizer_panel_rect = Some(popup);
        state.active_popups.last_tooltip_rect = Some(RectF::new(340.0, 460.0, 440.0, 490.0));

        // 命中拦截与脏区提交使用同一份 SSOT
        assert!(state
            .active_popups
            .is_point_blocked_by_capture_popup(PointF::new(200.0, 500.0)));
        assert!(!state
            .active_popups
            .is_point_blocked_by_capture_popup(PointF::new(360.0, 470.0))); // tooltip 不阻挡点击

        let bounds = collect_dynamic_hud_bounds(
            &state,
            (1920.0, 1080.0),
            RectF::new(0.0, 0.0, 1920.0, 1080.0),
            RectF::new(0.0, 0.0, 1920.0, 1040.0),
        );
        // 校验弹窗底部已按 GLASS_SHADOW_PAD_BOTTOM_DIP (38.0 * 1.5 = 57.0) 外扩
        let expected_bottom = popup.bottom + GLASS_SHADOW_PAD_BOTTOM_DIP * 1.5;
        assert!(bounds
            .active_rects
            .iter()
            .any(|r| (r.bottom - expected_bottom).abs() < 0.05));
    }

    #[test]
    fn warp_toolbar_drag_scene_cache_key_validation_and_release_on_mouseup() {
        let state = CaptureOverlaySceneState {
            lifecycle: OverlayLifecycleState::Selected,
            dpi_scale: 1.25,
            drag_start: (50, 50),
            drag_end: (450, 350),
            is_dragging_toolbar: true,
            ..Default::default()
        };
        assert!(can_use_toolbar_drag_scene_cache_for_state(&state));

        let k1 = build_toolbar_drag_scene_cache_key(&state, 1920, 1080, 0, 0, 2, 10, 0);
        let k2_changed_rev = build_toolbar_drag_scene_cache_key(&state, 1920, 1080, 0, 0, 2, 11, 0);
        assert_ne!(k1, k2_changed_rev);

        let mut cache = ToolbarDragSceneCache::default();
        let img = ImageBuf::new_zeroed(32, 32, PixelFormat::Bgra8Straight).unwrap();
        cache.store_baked(k1, FrozenFrameLease::from_owned(img, (0, 0), false, 1));
        assert!(cache.try_reuse(&k1, false).is_some());
        assert!(cache.try_reuse(&k1, true).is_none()); // markup 脏即失效
        assert!(cache.try_reuse(&k2_changed_rev, false).is_none()); // 指纹变动即失效

        // 松手立即释放显存归零
        cache.release_on_drag_end();
        assert!(!cache.is_baked());
    }
}
