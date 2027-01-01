//! 窗口元素智能吸附探测、后台 MTA UIA/MSAA 精化与矢量图元样式双向同步 (`input_probe.rs`)。
//!
//! 从 `input_handler.rs` 物理拆分，维持高内聚与单文件行数健康阈值：
//! - `WindowElementDetector` 冻屏 Z-Order 快照 + 4x4 量化缓存 + 后台 MTA 四级 UIA/MSAA 异步精细探测；
//! - 统一虚拟画布局部坐标系死区（根治负坐标副屏 `[2.2]` 探测死区漂移）；
//! - 4 层防闪烁状态机（速度追踪、短距层级锁、150ms 嵌套边界抗抖、临界阻尼弹簧）；
//! - 选中图元 <-> `MarkupPreferences` 双向实时同步（支持单步 Undo / 450ms 合并 Undo / 静默预览）。

use t3k_capture_grab::detection_motion::{
    CursorDetectionAction, CursorDetectionContext, OscillationFilterDecision,
    OscillationFilterInput, RefinedCandidateDecision, decide_cursor_detection_transition,
    decide_refined_candidate_commit, is_coarse_window_only_candidates,
    should_preserve_user_locked_hierarchy,
};
use t3k_capture_grab::element_detector::{
    AsyncRefinedHierarchyResult, DetectedCandidateKind, DetectedElementCandidate,
    ElementDetectGranularity, is_within_detection_spatial_deadzone,
    resolve_hierarchy_selection_target,
};
use t3k_capture_markup::{
    LineCapStyle, MAGNIFIER_MAX_RADIUS, MAGNIFIER_MAX_SCALE, MAGNIFIER_MIN_RADIUS,
    MAGNIFIER_MIN_SCALE, MarkupElement, MarkupPreferences, MarkupTool,
};
use t3k_graphics::RectI;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::input_handler::{CaptureInteractionState, current_selection_rect};
use crate::capture::live_window::screen_grab::resolve_monitor_work_for_point;
use crate::capture::live_window::text_ime::sync_text_element_bounds;
use crate::native_win::now_epoch_ms;

#[inline]
fn to_local_rect(r: RectI, v_origin: (i32, i32)) -> RectI {
    RectI::new(
        r.left - v_origin.0,
        r.top - v_origin.1,
        r.right - v_origin.0,
        r.bottom - v_origin.1,
    )
}

#[inline]
fn to_screen_rect(r: RectI, v_origin: (i32, i32)) -> RectI {
    RectI::new(
        r.left + v_origin.0,
        r.top + v_origin.1,
        r.right + v_origin.0,
        r.bottom + v_origin.1,
    )
}

/// 使用 `WindowElementDetector` 冻屏 Z-Order 快照 + 4x4 量化缓存 + 后台 MTA 异步 UIA/MSAA 探测，
/// 彻底消灭 UI 主线程同步扫描，并修复负坐标副屏死区统一坐标系（[2.1] / [2.2] / [2.8]）。
pub fn probe_window_elements_at_cursor(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
    scale: f32,
) {
    let v_origin = (ov.virtual_bounds.left, ov.virtual_bounds.top);
    let local_pt = (pt.0 - v_origin.0, pt.1 - v_origin.1);
    let now_f64 = now_epoch_ms() as f64;
    let _speed = ov.velocity_tracker.update(pt, now_f64);

    // 1. 第 3 层：用户手动滚轮/Tab 锁定的层级在 12 DIP + 6 DIP 框容差内保持稳定
    let active_local = ov
        .hovered_snap_rect
        .map(|r| to_local_rect(r, v_origin))
        .unwrap_or_default();
    if should_preserve_user_locked_hierarchy(
        st.user_locked_hierarchy,
        local_pt,
        active_local,
        pt,
        st.user_locked_anchor,
        scale,
    ) {
        return;
    }
    st.user_locked_hierarchy = false;
    st.user_locked_anchor = None;

    // 2. 修复 [2.2]：所有矩形与光标点统一使用画布局部坐标系，负坐标副屏死区 100% 精准生效！
    let frame_local = ov
        .element_candidates
        .iter()
        .find(|c| c.kind == DetectedCandidateKind::WindowFrame)
        .map(|c| to_local_rect(c.rect, v_origin));
    if is_within_detection_spatial_deadzone(
        pt,
        st.last_probed_pt,
        local_pt,
        active_local,
        !ov.element_candidates.is_empty(),
        scale,
        frame_local,
        st.was_frame_edge_snapped,
    ) {
        return;
    }

    let now_ms = now_epoch_ms();
    if st.last_probe_ms != 0 && now_ms.saturating_sub(st.last_probe_ms) < 20 {
        return;
    }
    st.last_probe_ms = now_ms;
    st.last_probed_pt = pt;

    // 3. 同步零阻塞查询 Z-Order 快照 + 懒缓存子 HWND + 4x4 量化点缓存
    let (sync_local_cands, top_hwnd_opt, cache_hit) = ov.detector.query_sync_cached(pt, scale);
    let top_token = top_hwnd_opt.unwrap_or(0);
    let same_top = top_token != 0 && st.last_probed_hwnd == top_token as usize;
    if !same_top {
        st.last_probed_hwnd = top_token as usize;
        ov.snap_hierarchy_depth = 0;
    }

    // 4. 若未命中 4x4 缓存且存在真实窗口句柄，派发后台 MTA 四级 UIA/MSAA 异步精细探测
    let allow_async = !cache_hit && top_token != 0 && ov.hwnd_raw != 0;
    let sync_only_coarse = is_coarse_window_only_candidates(&sync_local_cands);
    if allow_async {
        st.pending_async_refine_gen = ov.detector.request_async_refine(
            ov.hwnd_raw as u64,
            pt,
            top_token,
            sync_local_cands.clone(),
        );
    }

    let action = decide_cursor_detection_transition(&CursorDetectionContext {
        allow_async_refine: allow_async,
        has_valid_overlay_hwnd: ov.hwnd_raw != 0,
        has_top_window: top_token != 0,
        same_top_window: same_top,
        has_active_visual_rect: ov.hovered_snap_rect.is_some(),
        has_async_refined_active: st.pending_async_refine_gen != 0,
        sync_only_coarse_window: sync_only_coarse,
    });
    if matches!(action, CursorDetectionAction::KeepActiveAwaitAsync) {
        return;
    }

    commit_detected_local_candidates(
        ov,
        st,
        sync_local_cands,
        pt,
        scale,
        top_token,
        false,
    );
}

/// 在 UI 线程消费后台 MTA 线程回传的 `CAPTURE_ELEMENT_REFINED_MSG` 异步 UIA/MSAA 精细候选（[2.1]）。
pub fn apply_async_refined_hierarchy(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    res: AsyncRefinedHierarchyResult,
) -> bool {
    if !ov.active || current_selection_rect(ov).is_some() || st.dragging_select {
        return false;
    }
    if res.generation != st.pending_async_refine_gen {
        return false;
    }
    let _ = ov.detector.commit_async_refine_result(&res);
    let mon = resolve_monitor_work_for_point(ov.cursor_pos, &ov.monitor_works, ov.virtual_bounds);
    let scale = mon.dpi_scale.clamp(1.0, 5.0);
    commit_detected_local_candidates(
        ov,
        st,
        res.candidates,
        ov.cursor_pos,
        scale,
        res.top_hwnd_token,
        true,
    )
}

fn commit_detected_local_candidates(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    local_cands: Vec<DetectedElementCandidate>,
    screen_pt: (i32, i32),
    scale: f32,
    top_token: u64,
    is_async_refined: bool,
) -> bool {
    let v_origin = (ov.virtual_bounds.left, ov.virtual_bounds.top);
    let local_pt = (screen_pt.0 - v_origin.0, screen_pt.1 - v_origin.1);
    if local_cands.is_empty() {
        return false;
    }

    let gran = ElementDetectGranularity::parse(&ov.runtime_prefs.detect_granularity);
    let client_rc = local_cands
        .iter()
        .find(|c| c.kind == DetectedCandidateKind::WindowClient)
        .map(|c| c.rect);
    let resolved = resolve_hierarchy_selection_target(
        &local_cands,
        gran,
        scale,
        local_pt,
        client_rc,
        st.was_frame_edge_snapped,
    );
    st.was_frame_edge_snapped = resolved.prefer_window_frame;

    let chosen_idx = if ov.snap_hierarchy_depth > 0 && st.user_locked_hierarchy {
        ov.snap_hierarchy_depth.min(local_cands.len() - 1)
    } else {
        resolved.index.min(local_cands.len() - 1)
    };
    let chosen_local_rect = local_cands[chosen_idx].rect;

    // 第 4 层 150ms 多层级边界抗抖滤波
    let now_f64 = now_epoch_ms() as f64;
    let osc_dec = ov.oscillation_filter.evaluate(&OscillationFilterInput {
        top_hwnd_key: top_token,
        candidate_rect: chosen_local_rect,
        cursor_client_pt: local_pt,
        cursor_screen_pt: screen_pt,
        dpi_scale: scale,
        now_ms: now_f64,
        is_user_hierarchy_switch: false,
        is_window_frame_edge_snap: resolved.prefer_window_frame,
    });
    if osc_dec == OscillationFilterDecision::HoldCurrent {
        return false;
    }

    let cur_local = ov
        .hovered_snap_rect
        .map(|r| to_local_rect(r, v_origin))
        .unwrap_or_default();
    let refine_dec = decide_refined_candidate_commit(
        top_token != 0 && top_token as usize == st.last_probed_hwnd,
        cur_local,
        &local_cands,
        chosen_idx,
        resolved.prefer_window_frame,
    );

    let abs_cands: Vec<DetectedElementCandidate> = local_cands
        .into_iter()
        .map(|mut c| {
            c.rect = to_screen_rect(c.rect, v_origin);
            c
        })
        .collect();
    let chosen_screen_rect = abs_cands[chosen_idx].rect;

    ov.oscillation_filter.record_commit(
        top_token,
        chosen_local_rect,
        screen_pt,
        now_f64,
        false,
        resolved.prefer_window_frame,
    );
    ov.element_candidates = abs_cands;
    ov.hovered_snap_rect = Some(chosen_screen_rect);

    if is_async_refined && refine_dec == RefinedCandidateDecision::DeferExpansionDwell {
        ov.spring_animator
            .animate_expansion_to(chosen_screen_rect.to_rect_f());
    } else {
        ov.spring_animator.snap_to(chosen_screen_rect.to_rect_f());
    }
    true
}

/// 选中历史图元时仅切换对应工具栏面板并刷新零污染回显视图，绝不污染全局默认工具 Profile（彻底根治 D-08）。
pub fn sync_preferences_from_element(ov: &mut CaptureOverlayMultiMonitor, elem: &MarkupElement) {
    if !matches!(elem.tool, MarkupTool::Eraser | MarkupTool::TextReplace | MarkupTool::Watermark) {
        if ov.active_tool != Some(elem.tool) {
            // 仅安全切换默认 Profile 槽位（绝不向 tool_profiles 写回旧图元的属性）
            ov.preferences.select_tool(elem.tool);
            ov.active_tool = Some(elem.tool);
            ov.scene.is_markup_tool_active = true;
        }
    }
    ov.sync_toolbar_ui_preferences();
}

#[derive(Clone, Copy)]
enum SyncCommitMode {
    PushUndo,
    CoalescedUndo,
    Silent,
}

/// 统一用户主动编辑属性提交器（D-04 / D-06 / D-07 / D-08 / D-22）：
/// 1. 若当前有选中历史图元：在图元自身的零污染检视快照上应用变更并只更新被修改属性，绝不把旧图元未改动属性串改；
/// 2. 同步将用户主动修改提交到对应工具的独立 `ToolStyleProfile` 槽位（绝不串台其他工具）；
/// 3. 刷新二级栏回显并立即置脏 + 启动 150ms 防抖异步原子落盘。
pub fn apply_user_pref_edit<F>(
    ov: &mut CaptureOverlayMultiMonitor,
    coalesced: bool,
    mutate: F,
) where
    F: FnMut(&mut MarkupPreferences),
{
    apply_user_pref_edit_with_mode(
        ov,
        if coalesced {
            SyncCommitMode::CoalescedUndo
        } else {
            SyncCommitMode::PushUndo
        },
        mutate,
    );
}

/// 滑块连续拖动期间静默应用属性编辑（不每像素压 Undo 栈，但实时预览并同步 Profile 标脏）。
#[allow(dead_code)]
pub fn apply_user_pref_edit_silent<F>(ov: &mut CaptureOverlayMultiMonitor, mutate: F)
where
    F: FnMut(&mut MarkupPreferences),
{
    apply_user_pref_edit_with_mode(ov, SyncCommitMode::Silent, mutate);
}

fn apply_user_pref_edit_with_mode<F>(
    ov: &mut CaptureOverlayMultiMonitor,
    mode: SyncCommitMode,
    mut mutate: F,
) where
    F: FnMut(&mut MarkupPreferences),
{
    let selected_elem = ov
        .selected_element_id
        .and_then(|eid| ov.document.elements().iter().find(|e| e.id == eid).cloned());
    let target_tool = selected_elem
        .as_ref()
        .map(|e| e.tool)
        .or(ov.active_tool)
        .unwrap_or(ov.preferences.current_tool);

    if ov.preferences.current_tool != target_tool {
        ov.preferences.select_tool(target_tool);
    }

    // 1. 先在选中图元自身的无污染检视快照上执行修改，仅改变用户主动调整的属性
    if let Some(mut elem) = selected_elem {
        let eid = elem.id;
        let mut elem_prefs = ov.preferences.snapshot_for_element_inspection(&elem);
        mutate(&mut elem_prefs);
        let sel = current_selection_rect(ov);
        write_prefs_into_element(&mut elem, &elem_prefs, sel);
        match mode {
            SyncCommitMode::PushUndo => {
                ov.document.update_element(eid, elem);
            }
            SyncCommitMode::CoalescedUndo => {
                ov.document
                    .update_element_coalesced(eid, elem, now_epoch_ms(), 450);
            }
            SyncCommitMode::Silent => {
                ov.document.update_element_silent(eid, elem);
            }
        }
    }

    // 2. 将用户主动修改提交到目标工具的独立持久化 Profile（严格隔离其余 15 个工具）
    mutate(&mut ov.preferences);
    ov.preferences.commit_user_edit_to_profile(target_tool);
    ov.sync_toolbar_ui_preferences();
    ov.mark_prefs_dirty(now_epoch_ms());
}

/// 将 `ov.preferences` 样式实时回写至当前选中的矢量图元（并写入 `ov.document` Undo 历史、提交工具 Profile 与标脏防抖落盘）。
#[allow(dead_code)]
pub fn sync_selected_element_from_preferences(ov: &mut CaptureOverlayMultiMonitor) {
    let target_tool = ov
        .selected_element_id
        .and_then(|eid| ov.document.elements().iter().find(|e| e.id == eid).map(|e| e.tool))
        .or(ov.active_tool)
        .unwrap_or(ov.preferences.current_tool);
    ov.preferences.commit_user_edit_to_profile(target_tool);
    sync_selected_element_inner(ov, SyncCommitMode::PushUndo);
    ov.sync_toolbar_ui_preferences();
    ov.mark_prefs_dirty(now_epoch_ms());
}

/// 滚轮连续微调时进入 450ms 合并 Undo 栈（[4.6] 彻底告别滚轮调已选图元无法 Ctrl+Z 撤销）。
#[allow(dead_code)]
pub fn sync_selected_element_from_preferences_coalesced(ov: &mut CaptureOverlayMultiMonitor) {
    let target_tool = ov
        .selected_element_id
        .and_then(|eid| ov.document.elements().iter().find(|e| e.id == eid).map(|e| e.tool))
        .or(ov.active_tool)
        .unwrap_or(ov.preferences.current_tool);
    ov.preferences.commit_user_edit_to_profile(target_tool);
    sync_selected_element_inner(ov, SyncCommitMode::CoalescedUndo);
    ov.sync_toolbar_ui_preferences();
    ov.mark_prefs_dirty(now_epoch_ms());
}

/// 滑块拖动连续预览时静默更新选中图元（不压入 `undo_stack`，松手时单次提交）。
#[allow(dead_code)]
pub fn sync_selected_element_from_preferences_silent(ov: &mut CaptureOverlayMultiMonitor) {
    let target_tool = ov
        .selected_element_id
        .and_then(|eid| ov.document.elements().iter().find(|e| e.id == eid).map(|e| e.tool))
        .or(ov.active_tool)
        .unwrap_or(ov.preferences.current_tool);
    ov.preferences.commit_user_edit_to_profile(target_tool);
    sync_selected_element_inner(ov, SyncCommitMode::Silent);
    ov.sync_toolbar_ui_preferences();
    ov.mark_prefs_dirty(now_epoch_ms());
}

fn sync_selected_element_inner(ov: &mut CaptureOverlayMultiMonitor, mode: SyncCommitMode) {
    let Some(eid) = ov.selected_element_id else {
        return;
    };
    let Some(mut elem) = ov.document.elements().iter().find(|e| e.id == eid).cloned() else {
        return;
    };
    let sel = current_selection_rect(ov);
    write_prefs_into_element(&mut elem, &ov.preferences, sel);
    match mode {
        SyncCommitMode::PushUndo => {
            ov.document.update_element(eid, elem);
        }
        SyncCommitMode::CoalescedUndo => {
            ov.document
                .update_element_coalesced(eid, elem, now_epoch_ms(), 450);
        }
        SyncCommitMode::Silent => {
            ov.document.update_element_silent(eid, elem);
        }
    }
}

fn write_prefs_into_element(
    elem: &mut MarkupElement,
    prefs: &MarkupPreferences,
    sel: Option<RectI>,
) {
    elem.color = prefs.current_color;
    match elem.tool {
        MarkupTool::Text | MarkupTool::CurvedText => {
            elem.font_size = prefs.current_stroke_width.clamp(10, 144) as f32;
            elem.font_family = prefs.current_text_font_family.clone();
            elem.font_bold = prefs.current_text_bold;
            elem.font_italic = prefs.current_text_italic;
            elem.font_underline = prefs.current_text_underline;
            elem.text_align = prefs.current_text_align;
            elem.text_outline = prefs.current_text_outline;
            elem.text_outline_color = prefs.current_text_outline_color;
            elem.outline_thickness = prefs.current_outline_width.clamp(0, 12) as f32;
            elem.text_box_border = prefs.current_text_box_border;
            elem.text_box_border_color = prefs.current_text_box_border_color;
            elem.text_box_border_width = prefs.current_text_box_border_width;
            elem.text_box_border_style = prefs.current_text_box_border_style;
            elem.text_box_corner_radius = prefs.current_text_box_corner_radius;
            elem.text_box_fill = prefs.current_text_box_fill;
            elem.text_box_fill_color = prefs.current_text_box_fill_color;
            elem.text_shadow = prefs.current_text_shadow;
            elem.is_curved_text = prefs.current_curved_text_mode;
            elem.curved_text_show_path = prefs.current_curved_text_show_path;
            elem.curved_text_show_end_dots = prefs.current_curved_text_show_end_dots;
            elem.curved_text_path_style = prefs.current_curved_text_path_style;
            sync_text_element_bounds(elem, sel);
        }
        MarkupTool::Blur => {
            elem.blur_radius = prefs.current_stroke_width.clamp(2, 40) as f32;
            elem.effect_freehand_mode = prefs.effect_freehand_mode;
            elem.effect_brush_width = prefs.effect_brush_width.clamp(8, 64);
        }
        MarkupTool::Mosaic => {
            elem.mosaic_block_size = (prefs.current_stroke_width * 2).clamp(4, 80);
            elem.effect_freehand_mode = prefs.effect_freehand_mode;
            elem.effect_brush_width = prefs.effect_brush_width.clamp(8, 64);
        }
        MarkupTool::Inpaint => {
            elem.inpaint_strength = prefs.current_stroke_width.clamp(2, 32);
            elem.effect_freehand_mode = prefs.effect_freehand_mode;
            elem.effect_brush_width = prefs.effect_brush_width.clamp(8, 64);
        }
        MarkupTool::Spotlight => {
            elem.spotlight_dim_alpha = prefs.current_spotlight_dim_alpha.clamp(0.15, 0.85);
            elem.spotlight_ellipse = prefs.current_spotlight_ellipse;
            elem.spotlight_border = prefs.current_spotlight_border;
            elem.corner_radius = prefs.current_element_corner_radius.clamp(0.0, 60.0);
        }
        MarkupTool::Magnifier => {
            elem.thickness = prefs.current_stroke_width.clamp(1, 12) as f32;
            elem.magnifier_scale = prefs
                .dynamic_magnifier_scale
                .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
            elem.magnifier_radius = prefs
                .dynamic_magnifier_radius
                .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
            elem.magnifier_callout_mode = prefs.magnifier_callout_mode;
            elem.magnifier_callout_style = prefs.current_magnifier_callout_style;
            elem.magnifier_show_badge = prefs.magnifier_show_badge;
            elem.number_shape = prefs.current_magnifier_shape;
            elem.color = prefs.current_magnifier_color;
        }
        MarkupTool::Number => {
            elem.thickness = prefs.current_stroke_width.clamp(1, 32) as f32;
            elem.number_size_scale = if prefs.current_number_size_scale > 0.0 {
                prefs.current_number_size_scale.clamp(0.20, 3.00)
            } else {
                0.0
            };
            elem.number_shape = prefs.current_number_shape;
            elem.number_format = prefs.current_number_format;
            elem.hide_number_label = prefs.current_number_hide_label;
            elem.fill = prefs.current_fill_mode;
        }
        MarkupTool::Arrow | MarkupTool::CurvedArrow => {
            elem.thickness = prefs.current_stroke_width.clamp(1, 32) as f32;
            elem.arrow_style = prefs.current_arrow_style;
            elem.arrow_shadow = prefs.current_arrow_shadow;
            elem.arrow_outline_width = prefs.current_arrow_outline_width.clamp(0, 12) as f32;
            elem.arrow_outline_color = prefs.current_arrow_outline_color;
            elem.start_cap = prefs.current_start_cap;
            elem.end_cap = prefs.current_end_cap;
            elem.has_custom_caps = elem.start_cap != LineCapStyle::None
                || elem.end_cap != LineCapStyle::None;
            elem.line_style = prefs.current_line_style;
            elem.smooth_curve = prefs.current_smooth_curve;
        }
        MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse => {
            let bw = if prefs.current_shape_border_width > 0 {
                prefs.current_shape_border_width.clamp(1, 12) as f32
            } else {
                prefs.current_stroke_width.clamp(1, 12) as f32
            };
            elem.thickness = bw;
            elem.shape_border_width = bw;
            elem.shape_border_color = prefs.current_shape_border_color;
            elem.line_style = prefs.current_line_style;
            elem.fill = prefs.current_fill_mode;
            elem.shape_border_enabled = prefs.current_shape_border_enabled;
            elem.shape_fill_color = prefs.current_shape_fill_color;
            if matches!(elem.tool, MarkupTool::Rectangle | MarkupTool::RoundedRectangle) {
                elem.corner_radius = prefs.current_element_corner_radius.clamp(0.0, 60.0);
            }
        }
        _ => {
            let w = prefs.current_stroke_width.clamp(1, 32) as f32;
            elem.thickness = w;
            elem.line_style = prefs.current_line_style;
            elem.smooth_curve = prefs.current_smooth_curve;
            elem.start_cap = prefs.current_start_cap;
            elem.end_cap = prefs.current_end_cap;
            elem.has_custom_caps = prefs.current_line_arrow_enabled
                || elem.start_cap != LineCapStyle::None
                || elem.end_cap != LineCapStyle::None;
            elem.text_markup_mode = prefs.current_text_markup_mode;
        }
    }
}
