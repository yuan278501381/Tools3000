//! 截图主覆盖层鼠标/滚轮输入路由、选区拖拽/圆角手柄/图元编辑 (`input_handler.rs`)。
//!
//! 窗口元素探测与样式同步已拆分至 `input_probe.rs`，全量键盘快捷键与历史活画布已拆分至 `input_keyboard.rs`。

use t3k_capture_grab::selection::{
    hit_test_selection_area, pan_selection_endpoints_clamped, resolve_adjusted_selection_rect,
    resolve_constrained_drag_end, should_pan_selection_during_drag,
};
use t3k_capture_grab::{HitArea, OverlayLifecycleState, OverlayModeKind};
use t3k_capture_markup::expand_canvas::SelectionHandle;
use t3k_capture_markup::hit_test::{
    ElementDragOptions, HitTestContext, RotationSnapResult, append_freehand_sample_point,
    apply_element_drag_handle_with_options, apply_element_rotation_drag, element_selection_box,
    hit_test_corner_radius_handles, hit_test_element_with_context, hit_test_elements_with_context,
};
use t3k_capture_markup::{
    ActiveCapturePopup, AspectRatioPopupState, FREEHAND_DEFAULT_MIN_STEP_SQ,
    MAGNIFIER_MAX_RADIUS, MAGNIFIER_MAX_SCALE, MAGNIFIER_MIN_RADIUS, MAGNIFIER_MIN_SCALE,
    MAGNIFIER_WHEEL_STEP, MarkupColor, MarkupElement, MarkupTool, PointI, PopupRect,
    SizeMenuPopupState, TextMarkupMode, world_to_local_2d,
};
use t3k_graphics::first_run_guide::{
    FirstRunGuideHit, apply_first_run_guide_click, hit_test_first_run_guide,
};
use t3k_graphics::{CornerRadiusHelper, PointF, RectI};
use t3k_screen_selector::{ScreenRect, SelectorClientRole};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT, VK_SPACE,
};
#[cfg(test)]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    VK_BACK, VK_DELETE, VK_ESCAPE, VK_LEFT, VK_RETURN, VK_RIGHT,
};

use crate::capture::capture_overlay::{CaptureOverlayMultiMonitor, InlineTextEditState};
use crate::capture::live_window::hover_menu::HoverMenuDecision;
use crate::capture::live_window::hud_renderer::{SizeHudLayout, copy_text_to_clipboard};
pub use crate::capture::live_window::input_commands::{
    DoubleClickOutcome, RightClickOutcome, ToolbarExecResult, apply_toolbar_command_with_anchor,
    commit_size_inline_edit, handle_left_button_double_click, handle_middle_button_up,
    handle_right_button_up, open_hover_menu_target,
};
#[allow(unused_imports)]
pub use crate::capture::live_window::input_keyboard::{
    KeyOutcome, handle_char_input, handle_key_down, handle_key_down_ex, handle_key_up,
};
use crate::capture::live_window::input_keyboard::step_window_hierarchy_layer;
pub use crate::capture::live_window::input_probe::{
    apply_async_refined_hierarchy, apply_user_pref_edit, probe_window_elements_at_cursor,
    sync_preferences_from_element,
};
use crate::capture::live_window::live_preview::build_element_from_drag;
use crate::capture::live_window::popover_customizer::{
    customizer_pointer_down, customizer_pointer_move, customizer_pointer_up,
};
use crate::capture::live_window::popover_dropdown::handle_slider_popup_wheel;
use crate::capture::live_window::popover_widgets::dropdown_font_total_count;
use crate::capture::live_window::popovers::{
    DROPDOWN_FONT_FAMILIES, DROPDOWN_FONT_VISIBLE_ROWS, POPOVER_COLOR_PALETTE, PopupClickOutcome,
    SliderDragTarget, handle_active_popup_click_ex, handle_active_popup_hover,
    handle_active_popup_slider_drag, layout_active_popup_full,
};
use crate::capture::live_window::prefs_io::{ShiftTapState, save_all_capture_prefs_from_overlay};
use crate::capture::live_window::screen_grab::resolve_monitor_work_for_point;
use crate::capture::live_window::secondary_bar::hover_target_for_command;
use crate::capture::live_window::text_ime::{
    commit_inline_text_edit, hit_test_text_char_index, select_word_or_all_at_point,
    sync_text_element_bounds,
};
use crate::capture::live_window::toolbar_layout::{
    AltInlineDragState, CaptureToolbarLayoutResult, ToolbarCommand, hit_test_toolbar_button,
    normalize_toolbar_order, reorder_toolbar_order, save_toolbar_custom_config,
    toggle_toolbar_hidden,
};
use crate::capture::live_window::toolbar_render::is_point_on_any_toolbar_chrome;
use crate::native_win::now_epoch_ms;
use crate::overlay_i18n::OverlayI18n;

/// 交互暂态（仅在 UI 主线程访问）。
#[derive(Default)]
pub struct CaptureInteractionState {
    pub dragging_select: bool,
    pub resizing_handle: HitArea,
    pub resize_start_rect: RectI,
    pub dragging_toolbar: bool,
    pub toolbar_drag_start_cursor: (i32, i32),
    pub toolbar_drag_start_origin: PointF,
    pub alt_inline_drag: AltInlineDragState,
    pub pressed_toolbar_cmd: Option<(ToolbarCommand, t3k_graphics::RectF, bool)>,
    pub dragging_slider: Option<SliderDragTarget>,
    pub multi_point_vertices: Vec<PointI>,
    pub last_commit_element_id: Option<u64>,
    pub last_commit_ms: u64,
    pub drawing_markup: bool,
    pub dragging_element_id: Option<u64>,
    pub dragging_element_handle: Option<SelectionHandle>,
    pub dragging_element_snapshot: Option<MarkupElement>,
    /// 选中矩形/聚光灯图元内角圆角拖拽的角索引 (`0=LT, 1=RT, 2=RB, 3=LB`，D-12)。
    pub dragging_element_corner_idx: Option<u8>,
    /// 旋转拖拽实时磁吸结果（驱动角度提示微晶气泡，D-05）。
    pub rotating_snap_result: Option<RotationSnapResult>,
    /// 荧光笔智能划词 OCR 缓存行与实时吸附 `text_spans`（D-14）。
    pub highlight_ocr_lines: Vec<crate::capture::inplace_translate_flow::OcrLineBox>,
    pub highlight_ocr_selection_rect: Option<RectI>,
    pub highlight_ocr_fetched: bool,
    pub highlight_text_spans: Vec<RectI>,
    pub drag_origin: (i32, i32),
    pub current_pt: (i32, i32),
    pub pen_points: Vec<PointI>,
    pub last_probed_pt: (i32, i32),
    pub last_probed_hwnd: usize,
    pub last_probe_ms: u64,
    pub was_frame_edge_snapped: bool,
    pub last_size_hud: SizeHudLayout,
    pub last_size_hud_edge: Option<t3k_graphics::HudAnchorEdge>,
    pub last_qr_chip: crate::capture::live_window::hud_transient::QrChipLayout,
    pub last_record_mode_dock: crate::capture::live_window::hud_transient::RecordModeDockLayout,
    pub last_toolbar_layout: CaptureToolbarLayoutResult,
    /// Tap-Only Shift 格式切换状态机（[1.1]）。
    pub shift_tap: ShiftTapState,
    /// Figma 内角圆角手柄拖拽/悬停态（[2.9]）。
    pub dragging_corner_radius: Option<usize>,
    pub hovered_corner_radius: Option<usize>,
    pub corner_drag_start_pt: (f32, f32),
    pub corner_drag_start_radius: f32,
    /// 橡皮擦单笔合并 Undo 快照（[4.6]）。
    pub eraser_before_snapshot: Option<Vec<MarkupElement>>,
    pub eraser_modified: bool,
    /// 文本框内部鼠标划选区状态（[4.5]）。
    pub dragging_text_selection: bool,
    pub text_selection_anchor: usize,
    pub last_text_click_ms: u64,
    pub last_text_click_pt: (i32, i32),
    pub text_click_streak: u8,
    /// 后台 MTA 异步 UIA 精化在途代际与用户手动层级短距锁（[2.1] / [2.8]）。
    pub pending_async_refine_gen: u64,
    pub user_locked_hierarchy: bool,
    pub user_locked_anchor: Option<(i32, i32)>,
    /// 自定义工具栏 3 列拖拽排序按下追踪（[3.4]）。
    pub customizer_pointer_active: bool,
    /// 非模态任意工具下 Alt+左键整体平移贴图标志（[R-6]）。
    pub modeless_alt_dragging: bool,
    /// 当前拖拽是否由无物理左键按压的 `PostMessageW` 合成消息发起（防止物理指针处的杂散 `WM_MOUSEMOVE(wParam=0)` 误触发丢松手自愈截断选区）。
    pub synthetic_postmessage_drag: bool,
}

#[inline]
pub fn is_vk_down(vk: u16) -> bool {
    unsafe { (GetKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

/// 从 `CaptureOverlayMultiMonitor` 解析当前有效选区物理像素矩形。
pub fn current_selection_rect(ov: &CaptureOverlayMultiMonitor) -> Option<RectI> {
    if let Some(sel) = ov.selector.selection
        && !sel.is_empty()
    {
        return Some(RectI::new(sel.x, sel.y, sel.x + sel.width, sel.y + sel.height));
    }
    let (x0, y0) = ov.scene.drag_start;
    let (x1, y1) = ov.scene.drag_end;
    let left = x0.min(x1);
    let top = y0.min(y1);
    let right = x0.max(x1);
    let bottom = y0.max(y1);
    if right - left >= 4 && bottom - top >= 4 {
        Some(RectI::new(left, top, right, bottom))
    } else {
        None
    }
}

pub(crate) fn set_selection_rect(ov: &mut CaptureOverlayMultiMonitor, r: RectI) {
    let clamped = t3k_capture_grab::clamp_rect_to_virtual_bounds(r, ov.virtual_bounds);
    let _ = ov.selector.set_selection_clamped(
        ScreenRect::new(
            clamped.left,
            clamped.top,
            clamped.width().max(1),
            clamped.height().max(1),
        ),
        4,
    );
    ov.scene.drag_start = (clamped.left, clamped.top);
    ov.scene.drag_end = (clamped.right, clamped.bottom);
    ov.scene.lifecycle = OverlayLifecycleState::Selected;
    ov.locked_toolbar_anchor = None;
    ov.qr_chip_results.clear();
    ov.qr_chip_active_idx = 0;
    if let Some(ref topo) = ov.monitor_topology {
        ov.scene.dpi_scale = topo
            .physical_dpi_scale_for_rect(clamped.to_rect_f())
            .clamp(1.0, 4.0);
    }
}

/// 统一刷新当前物理 DPI 缩放并写入 `ov.scene.dpi_scale`（根治 `[4.2]` 恒为 1.0）。
pub(crate) fn refresh_scene_physical_dpi(ov: &mut CaptureOverlayMultiMonitor, pt: (i32, i32)) {
    let phys = if let Some(ref topo) = ov.monitor_topology {
        topo.physical_dpi_scale_for_point(pt)
    } else {
        resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds).dpi_scale
    };
    ov.scene.dpi_scale = phys.clamp(1.0, 4.0);
}

/// 判定当前是否处于「连续流式自由绘制工具态」（画笔 / 非矩形荧光笔 / 自由涂抹打码或消除），
/// 该态下画布落笔优先开启新笔触，避免被旧自由路径误抢占（D-01 / D-02）。
#[inline]
pub(super) fn is_continuous_freehand_tool(
    active_tool: Option<MarkupTool>,
    prefs: &t3k_capture_markup::MarkupPreferences,
) -> bool {
    match active_tool {
        Some(MarkupTool::Pen) => true,
        Some(MarkupTool::Highlight) => prefs.current_text_markup_mode != TextMarkupMode::RectRegion,
        Some(MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint) => {
            prefs.effect_freehand_mode
        }
        _ => false,
    }
}

/// D-14：基于当前选区 OCR 文本行与字符包围盒，为荧光笔「划词/波浪/下划线」计算阅读流逐行紧贴 `text_spans`。
pub fn compute_highlight_ocr_text_spans(
    lines: &[crate::capture::inplace_translate_flow::OcrLineBox],
    start: PointI,
    end: PointI,
) -> Vec<RectI> {
    if lines.is_empty() {
        return Vec::new();
    }
    let rx0 = start.x.min(end.x);
    let ry0 = start.y.min(end.y);
    let rx1 = start.x.max(end.x);
    let ry1 = start.y.max(end.y);
    let (top_pt, bot_pt) = if start.y <= end.y {
        (start, end)
    } else {
        (end, start)
    };

    // 先按纵向范围筛选命中的文本行并按阅读顺序（top 升序）排序
    let mut hit_lines: Vec<&crate::capture::inplace_translate_flow::OcrLineBox> = lines
        .iter()
        .filter(|line| line.rect.bottom >= ry0 && line.rect.top <= ry1)
        .collect();
    if hit_lines.is_empty() {
        return Vec::new();
    }
    hit_lines.sort_by_key(|line| (line.rect.top, line.rect.left));

    let multi_line = hit_lines.len() >= 2;
    let last_idx = hit_lines.len() - 1;
    let mut matched: Vec<RectI> = Vec::with_capacity(hit_lines.len());
    for (idx, line) in hit_lines.iter().enumerate() {
        let lr = line.rect;
        let (seg_x0, seg_x1) = if !multi_line {
            (rx0, rx1)
        } else if idx == 0 {
            (top_pt.x, lr.right)
        } else if idx == last_idx {
            (lr.left, bot_pt.x)
        } else {
            (lr.left, lr.right)
        };
        if lr.right < seg_x0 || lr.left > seg_x1 {
            continue;
        }
        if !line.char_boxes.is_empty() {
            let mut min_l = i32::MAX;
            let mut max_r = i32::MIN;
            let mut min_t = i32::MAX;
            let mut max_b = i32::MIN;
            for cb in &line.char_boxes {
                let cx = (cb.left + cb.right) / 2;
                if cx >= seg_x0 && cx <= seg_x1 {
                    min_l = min_l.min(cb.left);
                    max_r = max_r.max(cb.right);
                    min_t = min_t.min(cb.top);
                    max_b = max_b.max(cb.bottom);
                }
            }
            if min_l < max_r && min_t < max_b {
                matched.push(RectI::new(min_l, min_t, max_r, max_b));
                continue;
            }
        }
        let cl = lr.left.max(seg_x0);
        let cr = lr.right.min(seg_x1);
        if cr - cl >= 4 {
            matched.push(RectI::new(cl, lr.top, cr, lr.bottom));
        }
    }
    matched
}

fn ensure_highlight_ocr_lines_for_selection(
    ov: &CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    sel: RectI,
) {
    if st.highlight_ocr_selection_rect == Some(sel) && st.highlight_ocr_fetched {
        return;
    }
    st.highlight_ocr_selection_rect = Some(sel);
    st.highlight_ocr_fetched = true;
    st.highlight_ocr_lines.clear();

    if let Some(ref tr) = ov.text_replace_session
        && !tr.line_boxes.is_empty()
    {
        st.highlight_ocr_lines = tr.line_boxes.clone();
        return;
    }
    if !crate::ipc_client::OverlayIpcClient::global().has_pipe_session() {
        return;
    }
    let fallback_owned;
    let frozen = if let Some(ref f) = ov.frozen_canvas {
        f.as_ref()
    } else if let Some(img) =
        crate::capture::live_window::gpu_freeze::materialize_active_gpu_to_image_buf()
    {
        fallback_owned = img;
        &fallback_owned
    } else {
        return;
    };
    let rel = RectI::new(
        sel.left - ov.virtual_bounds.left,
        sel.top - ov.virtual_bounds.top,
        sel.right - ov.virtual_bounds.left,
        sel.bottom - ov.virtual_bounds.top,
    );
    let Some(cropped) = crate::native_win::crop_image_buf(frozen, rel) else {
        return;
    };
    if let Ok(mut lines) = crate::capture::inplace_translate_flow::run_ocr_line_boxes(&cropped, "auto")
    {
        for line in &mut lines {
            line.rect = RectI::new(
                line.rect.left + sel.left,
                line.rect.top + sel.top,
                line.rect.right + sel.left,
                line.rect.bottom + sel.top,
            );
            for cb in &mut line.char_boxes {
                *cb = RectI::new(
                    cb.left + sel.left,
                    cb.top + sel.top,
                    cb.right + sel.left,
                    cb.bottom + sel.top,
                );
            }
        }
        st.highlight_ocr_lines = lines;
    }
}

fn resolve_element_corner_index(elem: &MarkupElement, pt: (i32, i32), hit_rad: i32) -> Option<u8> {
    if !elem.supports_corner_radius_handles() {
        return None;
    }
    let bx = element_selection_box(elem);
    let center = ((bx.left + bx.right) as f32 * 0.5, (bx.top + bx.bottom) as f32 * 0.5);
    let local_pt = if elem.supports_rotation() && elem.rotation_deg.abs() >= 0.05 {
        world_to_local_2d((pt.0 as f32, pt.1 as f32), center, elem.rotation_deg)
    } else {
        (pt.0 as f32, pt.1 as f32)
    };
    hit_test_corner_radius_handles(
        bx,
        elem.corner_radius,
        local_pt,
        elem.dpi_scale.clamp(1.0, 4.0),
        hit_rad as f32,
    )
}

/// 命中已提交矢量图元：严格使用 `hit_test_elements_with_context`（支持未选中放大镜靶心直拖、旋转柄、贝塞尔柄、圆角柄与文本抓手）。
pub(super) fn hit_test_markup_elements_for_selection(
    elements: &[MarkupElement],
    pt: PointI,
    tol: i32,
    selected_id: Option<u64>,
    editing_text_id: Option<u64>,
    canvas_height: i32,
) -> Option<(u64, SelectionHandle)> {
    hit_test_elements_with_context(elements, pt, tol, selected_id, editing_text_id, canvas_height)
        .map(|hit| (hit.element_id, hit.handle))
}

/// 兼容单测与 `input_commands.rs` 的图元命中函数。
pub(super) fn hit_test_markup_elements(
    elements: &[MarkupElement],
    pt: PointI,
    tol: i32,
) -> Option<(u64, SelectionHandle)> {
    hit_test_elements_with_context(elements, pt, tol, None, None, 0)
        .map(|hit| (hit.element_id, hit.handle))
}

/// `#464` 非模态二次标注：绘制或拖动图元越出选区边界时自动向外扩展透明外扩画布。
pub(super) fn expand_modeless_selection_for_element(
    ov: &mut CaptureOverlayMultiMonitor,
    elem: &MarkupElement,
) {
    if ov.is_long_canvas_session {
        return;
    }
    let Some(sel) = current_selection_rect(ov) else {
        return;
    };
    let ebox = t3k_capture_markup::element_selection_box(elem);
    let pad = (elem.thickness.ceil() as i32 + 10).max(12);
    let vb = ov.virtual_bounds;
    let target_l = (ebox.left - pad).max(vb.left);
    let target_t = (ebox.top - pad).max(vb.top);
    let target_r = (ebox.right + pad).min(vb.right);
    let target_b = (ebox.bottom + pad).min(vb.bottom);
    let next = RectI::new(
        sel.left.min(target_l),
        sel.top.min(target_t),
        sel.right.max(target_r),
        sel.bottom.max(target_b),
    );
    if next != sel && next.width() >= 16 && next.height() >= 16 {
        set_selection_rect(ov, next);
    }
}

fn apply_element_handle_delta(
    orig: &MarkupElement,
    handle: SelectionHandle,
    dx: i32,
    dy: i32,
    selection_bounds: Option<RectI>,
    shift_constrain: bool,
    corner_index: Option<u8>,
) -> MarkupElement {
    let mut updated = apply_element_drag_handle_with_options(
        orig,
        handle,
        dx,
        dy,
        ElementDragOptions {
            selection_bounds,
            shift_constrain,
            corner_index,
        },
    );
    // D-13：文本框左右/四角缩放时标记自定义宽度并立即通过 DirectWrite 重算自动换行高度
    if matches!(updated.tool, MarkupTool::Text)
        && !updated.is_curved_text
        && matches!(
            handle,
            SelectionHandle::Left
                | SelectionHandle::Right
                | SelectionHandle::LeftTop
                | SelectionHandle::RightTop
                | SelectionHandle::LeftBottom
                | SelectionHandle::RightBottom
        )
    {
        let right_anchor = updated.end_pt.x;
        let new_w = (updated.end_pt.x - updated.start_pt.x).abs().max(48) as f32;
        updated.has_custom_text_width = true;
        updated.text_max_width = new_w;
        sync_text_element_bounds(&mut updated, selection_bounds);
        if matches!(
            handle,
            SelectionHandle::Left | SelectionHandle::LeftTop | SelectionHandle::LeftBottom
        ) {
            let w = (updated.end_pt.x - updated.start_pt.x).max(48);
            updated.start_pt.x = right_anchor - w;
            updated.end_pt.x = right_anchor;
        }
    }
    updated
}

/// 路由左键按下/松开结果。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MouseDownOutcome {
    Handled,
    InvokeCommand(ToolbarCommand),
    InvokeCommandWithAnchor {
        cmd: ToolbarCommand,
        anchor: t3k_graphics::RectF,
        from_primary: bool,
    },
    InvokeId(usize),
    OpenCustomColor(t3k_capture_markup::StylePopoverType),
    CloseWithCommit,
    #[allow(dead_code)]
    CloseWithCancel,
}

fn resolve_popup_anchor(
    ov: &CaptureOverlayMultiMonitor,
    st: &CaptureInteractionState,
) -> t3k_graphics::RectF {
    if ov.popup_anchor_rect.is_valid() {
        ov.popup_anchor_rect
    } else if matches!(
        ov.active_popup,
        ActiveCapturePopup::SizeMenuPopup(_) | ActiveCapturePopup::AspectRatioPopup(_)
    ) {
        st.last_size_hud.outer_rect
    } else if st.last_toolbar_layout.secondary_rect.is_valid() {
        st.last_toolbar_layout.secondary_rect
    } else {
        st.last_toolbar_layout.primary_rect
    }
}

pub fn handle_left_button_down(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
) -> MouseDownOutcome {
    st.shift_tap.cancel();
    refresh_scene_physical_dpi(ov, pt);
    let p = PointF::new(pt.0 as f32, pt.1 as f32);
    let mon = resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds);
    let scale = mon.dpi_scale.clamp(1.0, 5.0);
    let ctrl = is_vk_down(VK_CONTROL.0);
    let alt = is_vk_down(VK_MENU.0);

    // 0. 首次截图引导胶囊点击命中（Selecting 态顶部微晶条，[3.11]）
    if ov.first_run_guide.active_in_session
        && ov.scene.lifecycle == OverlayLifecycleState::Selecting
        && ov.first_run_guide.panel_rect.contains_point(p)
    {
        let hit = hit_test_first_run_guide(&ov.first_run_guide, p.x, p.y);
        if hit != FirstRunGuideHit::None {
            let prefer_zh = matches!(
                OverlayI18n::global().current_language(),
                t3k_i18n::UiLanguage::ZhCN | t3k_i18n::UiLanguage::ZhTW
            );
            let click_res =
                apply_first_run_guide_click(hit, &mut ov.first_run_guide, prefer_zh);
            if click_res.granularity_changed {
                ov.runtime_prefs.detect_granularity = click_res.new_granularity.to_string();
            }
            if click_res.after_action_changed {
                ov.runtime_prefs.after_selection_action = click_res.new_after_action.to_string();
            }
            if click_res.dismissed {
                ov.runtime_prefs.first_run_guide_dismissed = true;
                ov.first_run_guide.active_in_session = false;
            }
            if !click_res.toast_message.is_empty() {
                ov.loupe_toast_text = click_res.toast_message;
                ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
            }
            ov.prefs_dirty = true;
            let _ = save_all_capture_prefs_from_overlay(ov);
        }
        return MouseDownOutcome::Handled;
    }

    // 0.1 SizeHUD 原地精确尺寸输入态
    if ov.size_inline_edit.active {
        if st.last_size_hud.inline_w_rect.contains_point(p) {
            ov.size_inline_edit.editing_height = false;
            ov.size_inline_edit.replace_on_first_digit = true;
            ov.size_inline_edit.last_input_ms = now_epoch_ms();
            return MouseDownOutcome::Handled;
        }
        if st.last_size_hud.inline_h_rect.contains_point(p) {
            ov.size_inline_edit.editing_height = true;
            ov.size_inline_edit.replace_on_first_digit = true;
            ov.size_inline_edit.last_input_ms = now_epoch_ms();
            return MouseDownOutcome::Handled;
        }
        if !st.last_size_hud.outer_rect.contains_point(p) {
            commit_size_inline_edit(ov);
        }
    }

    // 0.5 录屏顶部三段模式选择舱命中
    if ov.scene.mode == OverlayModeKind::RecordRegion
        && st.last_record_mode_dock.dock_rect.contains_point(p)
    {
        if st.last_record_mode_dock.btn_region_rect.contains_point(p) {
            ov.record_scope_idx = 0;
            return MouseDownOutcome::Handled;
        }
        if st.last_record_mode_dock.btn_window_rect.contains_point(p) {
            ov.record_scope_idx = 1;
            return MouseDownOutcome::Handled;
        }
        if st.last_record_mode_dock.btn_fullscreen_rect.contains_point(p) {
            ov.record_scope_idx = 2;
            let full_mon = ov
                .monitor_topology
                .as_ref()
                .and_then(|topo| topo.resolve_monitor_for_point(pt))
                .map(|m| m.monitor_rect)
                .unwrap_or_else(|| {
                    RectI::new(
                        mon.bounds.left as i32,
                        mon.bounds.top as i32,
                        mon.bounds.right as i32,
                        mon.bounds.bottom as i32,
                    )
                });
            set_selection_rect(ov, full_mon);
            return MouseDownOutcome::Handled;
        }
        return MouseDownOutcome::Handled;
    }

    // 0.6 选区边缘 QR 快捷悬浮胶囊命中
    if !ov.qr_chip_results.is_empty() && st.last_qr_chip.chip_rect.contains_point(p) {
        let len = ov.qr_chip_results.len();
        let active_str = ov.qr_chip_results[ov.qr_chip_active_idx % len].clone();
        if st.last_qr_chip.cycle_rect.contains_point(p) && len > 1 {
            ov.qr_chip_active_idx = (ov.qr_chip_active_idx + 1) % len;
            return MouseDownOutcome::Handled;
        }
        if st.last_qr_chip.open_rect.contains_point(p)
            && (active_str.starts_with("http://") || active_str.starts_with("https://"))
        {
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", "", &active_str])
                .spawn();
            ov.loupe_toast_text = OverlayI18n::global().tr("已打开链接", "Link Opened");
            ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
            return MouseDownOutcome::Handled;
        }
        if st.last_qr_chip.copy_rect.contains_point(p) && copy_text_to_clipboard(&active_str) {
            ov.loupe_toast_text = OverlayI18n::global().tr("已复制二维码内容", "QR Copied");
            ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
        }
        return MouseDownOutcome::Handled;
    }

    // 1. 9 分支二级 Popover 命中（3 列自定义面板优先支持拖拽重排 [3.4]）
    if ov.active_popup.is_open() {
        let anchor = resolve_popup_anchor(ov, st);
        if matches!(ov.active_popup, ActiveCapturePopup::ToolbarCustomizer(_))
            && !ov.customizer_more_mode
            && customizer_pointer_down(ov, pt, anchor, mon)
        {
            st.customizer_pointer_active = true;
            return MouseDownOutcome::Handled;
        }
        match handle_active_popup_click_ex(ov, pt, anchor, mon, ctrl) {
            PopupClickOutcome::Consumed => {
                ov.prefs_dirty = true;
                return MouseDownOutcome::Handled;
            }
            PopupClickOutcome::StartedSliderDrag(drag) => {
                st.dragging_slider = Some(drag);
                return MouseDownOutcome::Handled;
            }
            PopupClickOutcome::RequestCustomColor(kind) => {
                return MouseDownOutcome::OpenCustomColor(kind);
            }
            PopupClickOutcome::InvokeToolCommand(cmd) => {
                return MouseDownOutcome::InvokeCommandWithAnchor {
                    cmd,
                    anchor: st.last_toolbar_layout.primary_rect,
                    from_primary: true,
                };
            }
            PopupClickOutcome::CloseOverlayAfterCopy => {
                return MouseDownOutcome::CloseWithCommit;
            }
            PopupClickOutcome::NotOpen | PopupClickOutcome::DismissedAndPassthrough => {}
        }
    }

    // 2. SizeHUD 点击
    if st.last_size_hud.aspect_chip_rect.contains_point(p) {
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::AspectRatioPopup(AspectRatioPopupState {
                rect: PopupRect::default(),
                hovered_index: None,
            }),
            st.last_size_hud.aspect_chip_rect,
        );
        return MouseDownOutcome::Handled;
    }
    if st.last_size_hud.body_hit_rect.contains_point(p) {
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::SizeMenuPopup(SizeMenuPopupState {
                rect: PopupRect::default(),
                unit_dp: ov.size_unit_dp,
            }),
            st.last_size_hud.body_hit_rect,
        );
        return MouseDownOutcome::Handled;
    }

    // 3. 工具栏拖拽握把
    if st.last_toolbar_layout.grip_rect.contains_point(p) {
        st.dragging_toolbar = true;
        ov.scene.is_dragging_toolbar = true;
        st.toolbar_drag_start_cursor = pt;
        st.toolbar_drag_start_origin = PointF::new(
            st.last_toolbar_layout.primary_rect.left,
            st.last_toolbar_layout.primary_rect.top,
        );
        return MouseDownOutcome::Handled;
    }

    // 4. 工具栏按钮命中（支持按住 Alt 栏内直拖）
    if let Some((_idx, btn)) = hit_test_toolbar_button(&st.last_toolbar_layout, pt) {
        let is_side = matches!(
            btn.custom_id,
            "side_corner_radius" | "side_aspect_ratio" | "side_invert_sel" | "side_reset_sel"
        );
        if alt
            && !btn.is_secondary
            && !is_side
            && !matches!(btn.custom_id, "customizer" | "cancel" | "confirm")
        {
            st.alt_inline_drag = AltInlineDragState {
                active: true,
                tool_id: btn.custom_id.to_string(),
                start_pt: pt,
                cur_pt: pt,
                dragged_outside: false,
            };
            return MouseDownOutcome::Handled;
        }
        st.pressed_toolbar_cmd = Some((btn.command, btn.rect, !btn.is_secondary && !is_side));
        return MouseDownOutcome::Handled;
    }

    // 4.5 工具栏玻璃底板缝隙拦截
    if is_point_on_any_toolbar_chrome(&st.last_toolbar_layout, pt) {
        return MouseDownOutcome::Handled;
    }

    // 5. 选区已锁定态交互
    if let Some(sel) = current_selection_rect(ov) {
        let hit_rad = (8.0 * scale).round() as i32;
        let area = hit_test_selection_area(sel, pt, hit_rad);

        // 5.0 [R-6] 非模态编辑任意工具下：Alt+左键 整体平移贴图与全部矢量图元
        if ov.is_modeless_session() && alt && area == HitArea::Body {
            commit_inline_text_edit(ov);
            st.resizing_handle = HitArea::Body;
            st.resize_start_rect = sel;
            st.drag_origin = pt;
            st.modeless_alt_dragging = true;
            ov.is_adjusting_selection = true;
            ov.locked_toolbar_anchor = None;
            return MouseDownOutcome::Handled;
        }

        // 5.1 [4.5] / D-13 内联文本编辑态命中必须优先于 selected_element_id：
        //     点击内部精确定位光标/划选，拖拽顶边微晶抓手/外围环带 (`TextMoveBorder`) 或缩放/旋转柄不退出编辑态！
        let canvas_height = ov.virtual_bounds.height();
        if let Some(inline) = ov.inline_text_edit.clone()
            && let Some(editing_elem) = ov
                .document
                .elements()
                .iter()
                .find(|e| e.id == inline.element_id)
                .cloned()
        {
            let ehandle_opt = hit_test_element_with_context(
                &editing_elem,
                PointI::new(pt.0, pt.1),
                hit_rad,
                true,
                HitTestContext {
                    canvas_height,
                    is_editing_text: true,
                },
            );
            if let Some(ehandle) = ehandle_opt {
                if ehandle == SelectionHandle::Body {
                    let now = now_epoch_ms();
                    let near_prev = (pt.0 - st.last_text_click_pt.0).abs() <= 6
                        && (pt.1 - st.last_text_click_pt.1).abs() <= 6
                        && now.saturating_sub(st.last_text_click_ms) <= 420;
                    st.text_click_streak = if near_prev {
                        (st.text_click_streak + 1).min(3)
                    } else {
                        1
                    };
                    st.last_text_click_ms = now;
                    st.last_text_click_pt = pt;
                    let next_ie = select_word_or_all_at_point(
                        &editing_elem,
                        pt,
                        st.text_click_streak,
                    );
                    st.text_selection_anchor = next_ie.caret_pos;
                    st.dragging_text_selection = st.text_click_streak == 1;
                    ov.inline_text_edit = Some(next_ie);
                    return MouseDownOutcome::Handled;
                }
                // 拖顶边抓手 TextMoveBorder / 旋转柄 / 缩放柄，均保持内联编辑态不中断打字
                st.dragging_element_id = Some(inline.element_id);
                st.dragging_element_handle = Some(ehandle);
                st.dragging_element_corner_idx = None;
                st.rotating_snap_result = (ehandle == SelectionHandle::Rotate).then_some(
                    RotationSnapResult {
                        angle_deg: editing_elem.rotation_deg,
                        snapped_to_cardinal: false,
                        snapped_to_image_edge: false,
                    },
                );
                st.dragging_element_snapshot = Some(editing_elem);
                st.drag_origin = pt;
                return MouseDownOutcome::Handled;
            }
            // 点在正在编辑文本框外部 -> 优雅提交（空框静默删）后不再同次连建第二个空框
            commit_inline_text_edit(ov);
            return MouseDownOutcome::Handled;
        }

        // 5.2 选区 8 向手柄拉伸（只置 is_adjusting_selection，绝不置 scene.dragging，杜绝选定态误弹 Loupe！[1.4]）
        if area != HitArea::None && area != HitArea::Body {
            st.resizing_handle = area;
            st.resize_start_rect = sel;
            st.drag_origin = pt;
            ov.is_adjusting_selection = true;
            ov.locked_toolbar_anchor = None;
            return MouseDownOutcome::Handled;
        }

        // 5.3 [2.9] Figma 内角圆角手柄命中与拖拽（仅无标注工具、非录屏、非非模态）
        if ov.active_tool.is_none()
            && ov.scene.mode == OverlayModeKind::Screenshot
            && !ov.is_modeless_session()
            && CornerRadiusHelper::can_show_handles(
                sel.width() as f32,
                sel.height() as f32,
                scale,
                48.0,
            )
        {
            let start_logical_r = if ov.beauty_shell.enabled {
                ov.beauty_shell.corner_radius
            } else {
                ov.scene.corner_radius
            };
            let eff_r_px = start_logical_r * scale;
            if let Some(corner_idx) = CornerRadiusHelper::hit_test_handles_for_pixel_radius(
                sel.left as f32,
                sel.top as f32,
                sel.right as f32,
                sel.bottom as f32,
                eff_r_px,
                pt.0 as f32,
                pt.1 as f32,
                scale,
                13.0 * scale,
            ) {
                st.dragging_corner_radius = Some(corner_idx);
                st.hovered_corner_radius = Some(corner_idx);
                st.corner_drag_start_pt = (pt.0 as f32, pt.1 as f32);
                st.corner_drag_start_radius = start_logical_r;
                ov.is_adjusting_selection = true;
                return MouseDownOutcome::Handled;
            }
        }

        // 5.4 已选中图元控制柄命中（允许伸出选区边界：支持旋转棒棒糖/外角旋转带、贝塞尔、中点弯曲、圆角、放大镜双端）
        if !matches!(
            ov.active_tool,
            Some(MarkupTool::Eraser | MarkupTool::TextReplace)
        ) && let Some(sel_id) = ov.selected_element_id
            && let Some(sel_elem) = ov.document.elements().iter().find(|e| e.id == sel_id).cloned()
            && let Some(ehandle) = hit_test_element_with_context(
                &sel_elem,
                PointI::new(pt.0, pt.1),
                hit_rad,
                true,
                HitTestContext {
                    canvas_height,
                    is_editing_text: false,
                },
            )
            && (area == HitArea::Body || ehandle != SelectionHandle::Body)
        {
            st.dragging_element_id = Some(sel_id);
            st.dragging_element_handle = Some(ehandle);
            st.dragging_element_corner_idx = if ehandle == SelectionHandle::CornerRadius {
                resolve_element_corner_index(&sel_elem, pt, hit_rad)
            } else {
                None
            };
            st.rotating_snap_result = (ehandle == SelectionHandle::Rotate).then_some(
                RotationSnapResult {
                    angle_deg: sel_elem.rotation_deg,
                    snapped_to_cardinal: false,
                    snapped_to_image_edge: false,
                },
            );
            st.dragging_element_snapshot = Some(sel_elem);
            st.drag_origin = pt;
            return MouseDownOutcome::Handled;
        }

        if area == HitArea::Body {
            // 5.5 命中已有图元：连续自由画笔/荧光笔/涂抹态默认不劫持连画（仅放行 Alt 选择或未选中放大镜源点靶心直拖 FocusSource）
            let freehand_flow = is_continuous_freehand_tool(ov.active_tool, &ov.preferences);
            if !matches!(
                ov.active_tool,
                Some(MarkupTool::Eraser | MarkupTool::TextReplace)
            ) && st.multi_point_vertices.is_empty()
                && let Some((eid, ehandle)) = hit_test_markup_elements_for_selection(
                    ov.document.elements(),
                    PointI::new(pt.0, pt.1),
                    hit_rad,
                    ov.selected_element_id,
                    ov.inline_text_edit.as_ref().map(|ie| ie.element_id),
                    canvas_height,
                )
                && (!freehand_flow || alt || ehandle == SelectionHandle::FocusSource)
            {
                ov.selected_element_id = Some(eid);
                let snap = ov.document.elements().iter().find(|e| e.id == eid).cloned();
                if let Some(ref el) = snap {
                    sync_preferences_from_element(ov, el);
                }
                st.dragging_element_id = Some(eid);
                st.dragging_element_handle = Some(ehandle);
                st.dragging_element_corner_idx = snap
                    .as_ref()
                    .filter(|_| ehandle == SelectionHandle::CornerRadius)
                    .and_then(|el| resolve_element_corner_index(el, pt, hit_rad));
                st.rotating_snap_result = snap
                    .as_ref()
                    .filter(|_| ehandle == SelectionHandle::Rotate)
                    .map(|el| RotationSnapResult {
                        angle_deg: el.rotation_deg,
                        snapped_to_cardinal: false,
                        snapped_to_image_edge: false,
                    });
                st.dragging_element_snapshot = snap;
                st.drag_origin = pt;
                return MouseDownOutcome::Handled;
            }

            if let Some(tool) = ov.active_tool {
                if tool == MarkupTool::TextReplace {
                    if let Some(ref mut sess) = ov.text_replace_session {
                        if let Some(idx) = sess.line_boxes.iter().position(|b| {
                            b.rect.left <= pt.0
                                && pt.0 < b.rect.right
                                && b.rect.top <= pt.1
                                && pt.1 < b.rect.bottom
                        }) {
                            sess.active_index = Some(idx);
                            sess.draft_text = sess.line_boxes[idx].text.clone();
                            sess.editing_rect = Some(sess.line_boxes[idx].rect);
                        } else {
                            sess.active_index = None;
                            sess.editing_rect = None;
                            sess.draft_text.clear();
                        }
                    }
                    return MouseDownOutcome::Handled;
                }
                if tool == MarkupTool::Eraser {
                    // D-09：[4.6] 橡皮擦按下立刻清空残留选中态，防止劈断路径第一段仍挂蓝框
                    ov.selected_element_id = None;
                    ov.sync_toolbar_ui_preferences();
                    st.drawing_markup = true;
                    st.drag_origin = pt;
                    st.current_pt = pt;
                    st.eraser_before_snapshot = Some(ov.document.capture_snapshot());
                    st.eraser_modified = false;
                    let radius = (ov.preferences.eraser_radius.clamp(6, 64) as f32)
                        * ov.scene.dpi_scale.clamp(1.0, 4.0);
                    if ov.document.erase_at_point((pt.0 as f32, pt.1 as f32), radius, false) {
                        st.eraser_modified = true;
                    }
                    return MouseDownOutcome::Handled;
                }
                if matches!(tool, MarkupTool::Text | MarkupTool::CurvedText) {
                    let eff = if ov.preferences.current_curved_text_mode {
                        MarkupTool::CurvedText
                    } else {
                        tool
                    };
                    let dpi = ov.scene.dpi_scale.clamp(1.0, 4.0);
                    let mut txt_el = MarkupElement::new(0, eff);
                    txt_el.start_pt = PointI::new(pt.0, pt.1);
                    txt_el.end_pt = PointI::new(
                        pt.0 + (180.0 * dpi).round() as i32,
                        pt.1 + (36.0 * dpi).round() as i32,
                    );
                    txt_el.dpi_scale = dpi;
                    txt_el.color = ov.preferences.current_color;
                    txt_el.font_size =
                        (ov.preferences.family_text.stroke_width.clamp(10, 144)) as f32;
                    txt_el.font_family = ov.preferences.current_text_font_family.clone();
                    txt_el.font_bold = ov.preferences.current_text_bold;
                    txt_el.font_italic = ov.preferences.current_text_italic;
                    txt_el.font_underline = ov.preferences.current_text_underline;
                    txt_el.text_align = ov.preferences.current_text_align;
                    txt_el.text_outline = ov.preferences.current_text_outline;
                    txt_el.text_outline_color = ov.preferences.current_text_outline_color;
                    txt_el.outline_thickness = ov.preferences.current_outline_width as f32;
                    txt_el.text_box_fill = ov.preferences.current_text_box_fill;
                    txt_el.text_box_fill_color = ov.preferences.current_text_box_fill_color;
                    txt_el.text_box_border = ov.preferences.current_text_box_border;
                    txt_el.text_box_border_color = ov.preferences.current_text_box_border_color;
                    txt_el.text_box_border_width = ov.preferences.current_text_box_border_width;
                    txt_el.text_box_border_style = ov.preferences.current_text_box_border_style;
                    txt_el.text_box_corner_radius = ov.preferences.current_text_box_corner_radius;
                    txt_el.text_shadow = ov.preferences.current_text_shadow;
                    txt_el.is_curved_text =
                        eff == MarkupTool::CurvedText || ov.preferences.current_curved_text_mode;
                    txt_el.curved_text_show_path = ov.preferences.current_curved_text_show_path;
                    txt_el.curved_text_show_end_dots =
                        ov.preferences.current_curved_text_show_end_dots;
                    txt_el.curved_text_path_style = ov.preferences.current_curved_text_path_style;
                    if txt_el.is_curved_text {
                        let pts = t3k_capture_markup::build_default_curved_text_points(
                            (pt.0 as f32, pt.1 as f32),
                            (pt.0 as f32 + 180.0 * dpi, pt.1 as f32),
                            180.0 * dpi,
                        );
                        txt_el.pen_points = pts
                            .into_iter()
                            .map(|(x, y)| PointI::new(x.round() as i32, y.round() as i32))
                            .collect();
                    }
                    sync_text_element_bounds(&mut txt_el, Some(sel));
                    let eid = ov.push_annotation(txt_el);
                    st.last_commit_element_id = Some(eid);
                    st.last_commit_ms = now_epoch_ms();
                    ov.inline_text_edit = Some(InlineTextEditState {
                        element_id: eid,
                        caret_pos: 0,
                        sel_range: None,
                        blink_start_ms: now_epoch_ms(),
                    });
                    return MouseDownOutcome::Handled;
                }

                // 多点折线追加顶点：靠近起点 < 12*scale 自动闭合提交（[4.13]）
                if matches!(tool, MarkupTool::Line | MarkupTool::DashedLine)
                    && !st.multi_point_vertices.is_empty()
                {
                    let first = st.multi_point_vertices[0];
                    let dist_first = ((pt.0 - first.x) as f32).hypot((pt.1 - first.y) as f32);
                    if st.multi_point_vertices.len() >= 3 && dist_first <= 12.0 * scale {
                        st.multi_point_vertices.push(first);
                        crate::capture::live_window::input_commands::finalize_multi_point_line(
                            ov, st, true,
                        );
                    } else {
                        st.multi_point_vertices.push(PointI::new(pt.0, pt.1));
                    }
                    st.current_pt = pt;
                    return MouseDownOutcome::Handled;
                }

                ov.selected_element_id = None;
                ov.sync_toolbar_ui_preferences();
                st.drawing_markup = true;
                st.drag_origin = pt;
                st.current_pt = pt;
                st.pen_points.clear();
                st.pen_points.push(PointI::new(pt.0, pt.1));
                st.highlight_text_spans.clear();
                if tool == MarkupTool::Highlight
                    && ov.preferences.current_text_markup_mode != TextMarkupMode::RectRegion
                {
                    ensure_highlight_ocr_lines_for_selection(ov, st, sel);
                    if !st.highlight_ocr_lines.is_empty() {
                        st.highlight_text_spans = compute_highlight_ocr_text_spans(
                            &st.highlight_ocr_lines,
                            PointI::new(pt.0, pt.1),
                            PointI::new(pt.0, pt.1),
                        );
                    }
                }
                return MouseDownOutcome::Handled;
            }

            // 未激活标注工具时拖动选区主体整体平移：只设 is_adjusting_selection，绝不触发 Loupe！（[1.4]）
            st.resizing_handle = HitArea::Body;
            st.resize_start_rect = sel;
            st.drag_origin = pt;
            ov.is_adjusting_selection = true;
            ov.locked_toolbar_anchor = None;
            return MouseDownOutcome::Handled;
        }

        // 选区外部点击不清空现有选区
        commit_inline_text_edit(ov);
        ov.selected_element_id = None;
        return MouseDownOutcome::Handled;
    }

    // 6. 无选区态 -> 开启新选区初次拉框拖拽（仅此态置 scene.dragging = true）
    commit_inline_text_edit(ov);
    ov.selected_element_id = None;
    ov.locked_toolbar_anchor = None;
    ov.first_run_guide.active_in_session = false;
    ov.scene.drag_start = pt;
    ov.scene.drag_end = pt;
    ov.selector.selection = None;
    ov.scene.lifecycle = OverlayLifecycleState::Selecting;
    ov.scene.dragging = true;
    ov.is_adjusting_selection = false;
    st.dragging_select = true;
    st.drag_origin = pt;
    st.current_pt = pt;
    MouseDownOutcome::Handled
}

/// 判断当前是否处于任意左键交互拖拽态（用于 `SetCapture` 及 `WM_MOUSEMOVE` 自愈守卫）。
#[inline]
pub fn is_pointer_drag_active(st: &CaptureInteractionState) -> bool {
    st.dragging_select
        || st.resizing_handle != HitArea::None
        || st.dragging_toolbar
        || st.alt_inline_drag.active
        || st.dragging_slider.is_some()
        || st.drawing_markup
        || st.dragging_element_id.is_some()
        || st.pressed_toolbar_cmd.is_some()
        || st.dragging_corner_radius.is_some()
        || st.dragging_text_selection
        || st.customizer_pointer_active
}

/// 处理 `WM_CAPTURECHANGED` / `WM_CANCELMODE`：安全收敛或复位全部拖拽态。
pub fn cancel_or_finalize_capture_loss(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
) -> bool {
    let was_active = is_pointer_drag_active(st)
        || ov.scene.dragging
        || ov.is_adjusting_selection
        || ov.scene.is_dragging_toolbar;
    if !was_active {
        return false;
    }
    if st.dragging_select || st.drawing_markup || st.dragging_element_id.is_some() {
        let cur = st.current_pt;
        let _ = handle_left_button_up(ov, st, cur);
    } else if st.resizing_handle != HitArea::None {
        st.resizing_handle = HitArea::None;
        st.modeless_alt_dragging = false;
        ov.is_adjusting_selection = false;
        ov.locked_toolbar_anchor = None;
    } else if st.dragging_toolbar {
        st.dragging_toolbar = false;
        ov.scene.is_dragging_toolbar = false;
        ov.drag_cache.release_on_drag_end();
    }
    st.dragging_select = false;
    st.resizing_handle = HitArea::None;
    st.dragging_toolbar = false;
    st.alt_inline_drag = AltInlineDragState::default();
    st.dragging_slider = None;
    st.pressed_toolbar_cmd = None;
    st.drawing_markup = false;
    st.dragging_element_id = None;
    st.dragging_element_handle = None;
    st.dragging_element_snapshot = None;
    st.dragging_element_corner_idx = None;
    st.rotating_snap_result = None;
    st.highlight_text_spans.clear();
    st.dragging_corner_radius = None;
    st.dragging_text_selection = false;
    st.customizer_pointer_active = false;
    st.modeless_alt_dragging = false;
    st.synthetic_postmessage_drag = false;
    st.eraser_before_snapshot = None;
    st.eraser_modified = false;
    ov.scene.dragging = false;
    ov.is_adjusting_selection = false;
    ov.scene.is_dragging_toolbar = false;
    true
}

/// 带左键实时按压标志的鼠标移动入口：漏 `WM_LBUTTONUP` 时自动自愈收口。
/// 若当前拖拽由 `PostMessageW` 合成消息发起（`synthetic_postmessage_drag == true`），
/// 物理指针处的杂散 `WM_MOUSEMOVE(wParam=0)` 将被安全忽略，绝不误截断合法拖拽选区或图元绘制。
pub fn handle_mouse_move_with_buttons(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
    lbutton_down: bool,
) -> (HoverMenuDecision, bool) {
    let any_drag_active = st.dragging_select
        || st.resizing_handle != HitArea::None
        || st.dragging_toolbar
        || st.dragging_slider.is_some()
        || st.drawing_markup
        || st.dragging_element_id.is_some()
        || st.dragging_corner_radius.is_some()
        || st.dragging_text_selection
        || st.customizer_pointer_active;
    if !lbutton_down && any_drag_active && st.synthetic_postmessage_drag {
        return (HoverMenuDecision::NoChange, false);
    }
    let stuck_drag = !lbutton_down && any_drag_active;
    if stuck_drag {
        st.current_pt = pt;
        ov.cursor_pos = pt;
        ov.scene.current_cursor = pt;
        if st.dragging_select && !is_vk_down(VK_SPACE.0) {
            ov.scene.drag_end = resolve_constrained_drag_end(
                ov.scene.drag_start,
                pt,
                ov.aspect_ratio,
                ov.virtual_bounds,
            );
        }
        let _ = handle_left_button_up(ov, st, pt);
        return (HoverMenuDecision::NoChange, true);
    }
    (handle_mouse_move(ov, st, pt), false)
}

/// 路由鼠标移动事件，返回悬停菜单状态机决策。
pub fn handle_mouse_move(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
) -> HoverMenuDecision {
    let prev_pt = st.current_pt;
    st.current_pt = pt;
    ov.cursor_pos = pt;
    ov.scene.current_cursor = pt;
    refresh_scene_physical_dpi(ov, pt);
    let mon = resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds);
    let scale = mon.dpi_scale.clamp(1.0, 5.0);

    // 0. 3 列自定义面板拖拽排序跟手移动（[3.4]）
    if st.customizer_pointer_active {
        let anchor = resolve_popup_anchor(ov, st);
        let _ = customizer_pointer_move(ov, pt, anchor, mon);
        return HoverMenuDecision::NoChange;
    }

    // 0.1 文本框内部鼠标划选区（[4.5]）
    if st.dragging_text_selection
        && let Some(inline) = ov.inline_text_edit.clone()
        && let Some(elem) = ov.document.elements().iter().find(|e| e.id == inline.element_id)
    {
        let idx = hit_test_text_char_index(elem, pt);
        if let Some(ref mut ie) = ov.inline_text_edit {
            ie.caret_pos = idx;
            ie.sel_range = (idx != st.text_selection_anchor)
                .then_some((st.text_selection_anchor, idx));
            ie.blink_start_ms = now_epoch_ms();
        }
        return HoverMenuDecision::NoChange;
    }

    // 0.2 Figma 内角圆角手柄拖拽（[2.9]）
    if let Some(corner_idx) = st.dragging_corner_radius
        && let Some(sel) = current_selection_rect(ov)
    {
        let logical_r = CornerRadiusHelper::calculate_dragged_radius(
            sel.left as f32,
            sel.top as f32,
            sel.right as f32,
            sel.bottom as f32,
            st.corner_drag_start_pt.0,
            st.corner_drag_start_pt.1,
            st.corner_drag_start_radius,
            pt.0 as f32,
            pt.1 as f32,
            48.0,
            Some(corner_idx),
            scale,
        )
        .clamp(0.0, 48.0)
        .round();
        let i18n = OverlayI18n::global();
        if ov.beauty_shell.enabled {
            ov.beauty_shell.corner_radius = logical_r;
            ov.loupe_toast_text = format!(
                "{}: {} px",
                i18n.tr("美化圆角", "Beauty Radius"),
                logical_r as i32
            );
        } else {
            ov.scene.corner_radius = logical_r;
            ov.loupe_toast_text = format!(
                "{}: {} px",
                i18n.tr("选区圆角", "Corner Radius"),
                logical_r as i32
            );
        }
        ov.loupe_toast_until_ms = now_epoch_ms() + 1100;
        ov.prefs_dirty = true;
        return HoverMenuDecision::NoChange;
    }

    // 0.3 滑块连续跟手拖拽
    if let Some(drag) = st.dragging_slider {
        handle_active_popup_slider_drag(ov, drag, pt.0 as f32);
        return HoverMenuDecision::NoChange;
    }

    if st.alt_inline_drag.active {
        st.alt_inline_drag.cur_pt = pt;
        // [3.14] 仅 Y 轴 +/-32*scale 越界才判定隐藏，不再因 X 轴越界误隐藏！
        st.alt_inline_drag.dragged_outside =
            st.alt_inline_drag
                .is_outside_hide_zone(st.last_toolbar_layout.primary_rect, scale);
        return HoverMenuDecision::NoChange;
    }

    if st.dragging_toolbar {
        let dx = (pt.0 - st.toolbar_drag_start_cursor.0) as f32;
        let dy = (pt.1 - st.toolbar_drag_start_cursor.1) as f32;
        ov.scene.has_custom_toolbar_pos = true;
        ov.scene.custom_toolbar_origin = PointF::new(
            st.toolbar_drag_start_origin.x + dx,
            st.toolbar_drag_start_origin.y + dy,
        );
        ov.locked_toolbar_anchor = None;
        return HoverMenuDecision::NoChange;
    }

    if st.resizing_handle != HitArea::None {
        let prev_sel = current_selection_rect(ov);
        let total_dx = pt.0 - st.drag_origin.0;
        let total_dy = pt.1 - st.drag_origin.1;
        let next = resolve_adjusted_selection_rect(
            st.resize_start_rect,
            st.resizing_handle,
            total_dx,
            total_dy,
            ov.aspect_ratio,
            ov.virtual_bounds,
            16.0,
        );
        set_selection_rect(ov, next);
        // [4.14] 非模态编辑拖动主体或 Alt+左键平移时，使用 translate_all_silent 绝不每帧压 Undo 栈！
        if ov.is_modeless_session()
            && st.resizing_handle == HitArea::Body
            && let Some(prev) = prev_sel
        {
            let step_dx = next.left - prev.left;
            let step_dy = next.top - prev.top;
            if step_dx != 0 || step_dy != 0 {
                if let Some(ref mut base_rc) = ov.modeless_base_rect {
                    base_rc.left += step_dx;
                    base_rc.top += step_dy;
                    base_rc.right += step_dx;
                    base_rc.bottom += step_dy;
                }
                ov.document.translate_all_silent(step_dx, step_dy);
            }
        }
        return HoverMenuDecision::NoChange;
    }

    if let (Some(eid), Some(snap)) = (st.dragging_element_id, &st.dragging_element_snapshot) {
        let handle = st.dragging_element_handle.unwrap_or(SelectionHandle::Body);
        let shift_down = is_vk_down(VK_SHIFT.0);
        let alt_down = is_vk_down(VK_MENU.0);
        let updated = if handle == SelectionHandle::Rotate {
            let (rotated, snap_res) = apply_element_rotation_drag(
                snap,
                PointI::new(st.drag_origin.0, st.drag_origin.1),
                PointI::new(pt.0, pt.1),
                shift_down,
                alt_down,
                &[],
            );
            st.rotating_snap_result = Some(snap_res);
            let i18n = OverlayI18n::global();
            let deg_txt = if (snap_res.angle_deg - snap_res.angle_deg.round()).abs() < 0.05 {
                format!("{}°", snap_res.angle_deg.round() as i32)
            } else {
                format!("{:.1}°", snap_res.angle_deg)
            };
            ov.loupe_toast_text = format!("{}: {deg_txt}", i18n.tr("旋转角度", "Rotation"));
            ov.loupe_toast_until_ms = now_epoch_ms() + 900;
            rotated
        } else {
            let dx = pt.0 - st.drag_origin.0;
            let dy = pt.1 - st.drag_origin.1;
            let res = apply_element_handle_delta(
                snap,
                handle,
                dx,
                dy,
                current_selection_rect(ov),
                shift_down,
                st.dragging_element_corner_idx,
            );
            if handle == SelectionHandle::CornerRadius {
                let i18n = OverlayI18n::global();
                ov.loupe_toast_text = format!(
                    "{}: {} px",
                    i18n.tr("圆角半径", "Corner Radius"),
                    res.corner_radius.round() as i32
                );
                ov.loupe_toast_until_ms = now_epoch_ms() + 900;
            }
            res
        };
        if ov.is_modeless_session() {
            expand_modeless_selection_for_element(ov, &updated);
        }
        ov.document.update_element_silent(eid, updated);
        return HoverMenuDecision::NoChange;
    }

    if st.drawing_markup {
        if ov.active_tool == Some(MarkupTool::Eraser) {
            let radius = (ov.preferences.eraser_radius.clamp(6, 64) as f32)
                * ov.scene.dpi_scale.clamp(1.0, 4.0);
            if ov.document.erase_at_point((pt.0 as f32, pt.1 as f32), radius, false) {
                st.eraser_modified = true;
            }
            return HoverMenuDecision::NoChange;
        }
        let shift_down = is_vk_down(VK_SHIFT.0);
        if is_continuous_freehand_tool(ov.active_tool, &ov.preferences) {
            let _ = append_freehand_sample_point(
                &mut st.pen_points,
                PointI::new(pt.0, pt.1),
                shift_down,
                FREEHAND_DEFAULT_MIN_STEP_SQ,
            );
        } else {
            st.pen_points.push(PointI::new(pt.0, pt.1));
        }
        if ov.active_tool == Some(MarkupTool::Highlight)
            && ov.preferences.current_text_markup_mode != TextMarkupMode::RectRegion
            && !st.highlight_ocr_lines.is_empty()
        {
            st.highlight_text_spans = compute_highlight_ocr_text_spans(
                &st.highlight_ocr_lines,
                PointI::new(st.drag_origin.0, st.drag_origin.1),
                PointI::new(pt.0, pt.1),
            );
        }
        return HoverMenuDecision::NoChange;
    }

    if st.dragging_select {
        let space_down = is_vk_down(VK_SPACE.0);
        if should_pan_selection_during_drag(space_down, ov.scene.drag_start, ov.scene.drag_end, false)
        {
            let mut s = ov.scene.drag_start;
            let mut e = ov.scene.drag_end;
            pan_selection_endpoints_clamped(
                &mut s,
                &mut e,
                pt.0 - prev_pt.0,
                pt.1 - prev_pt.1,
                ov.virtual_bounds,
            );
            ov.scene.drag_start = s;
            ov.scene.drag_end = e;
        } else {
            ov.scene.drag_end = resolve_constrained_drag_end(
                ov.scene.drag_start,
                pt,
                ov.aspect_ratio,
                ov.virtual_bounds,
            );
        }
        return HoverMenuDecision::NoChange;
    }

    // 首次引导胶囊悬停反馈
    if ov.first_run_guide.active_in_session && ov.scene.lifecycle == OverlayLifecycleState::Selecting
    {
        ov.first_run_guide.hovered =
            hit_test_first_run_guide(&ov.first_run_guide, pt.0 as f32, pt.1 as f32);
    }

    if ov.active_popup.is_open() {
        let anchor = resolve_popup_anchor(ov, st);
        let _ = handle_active_popup_hover(ov, pt, anchor, mon);
    }

    // 悬停菜单状态机
    let mut hover_decision = HoverMenuDecision::NoChange;
    if current_selection_rect(ov).is_some()
        && !matches!(
            ov.active_popup,
            ActiveCapturePopup::ToolbarCustomizer(_)
                | ActiveCapturePopup::QrResultPopup(_)
                | ActiveCapturePopup::SizeMenuPopup(_)
                | ActiveCapturePopup::AspectRatioPopup(_)
        )
    {
        let hovered_trigger = hit_test_toolbar_button(&st.last_toolbar_layout, pt)
            .and_then(|(_, btn)| hover_target_for_command(btn.command).map(|t| (t, btn.rect)));
        let (popup_main, popup_child) = if ov.active_popup.is_open() {
            let anchor = resolve_popup_anchor(ov, st);
            let (m, c, _) = layout_active_popup_full(ov, anchor, mon);
            (m.into(), c.map(Into::into))
        } else {
            (t3k_graphics::RectF::default(), None)
        };
        hover_decision = ov.hover_menu.on_pointer_move(
            PointF::new(pt.0 as f32, pt.1 as f32),
            hovered_trigger,
            popup_main,
            popup_child,
            ov.active_popup.is_open(),
            st.pressed_toolbar_cmd.is_some(),
            scale,
            now_epoch_ms(),
        );
        match hover_decision {
            HoverMenuDecision::OpenNow {
                target,
                anchor_rect,
                opened_by_hover,
            } => {
                open_hover_menu_target(ov, target, anchor_rect, opened_by_hover);
            }
            HoverMenuDecision::CloseNow => {
                ov.close_all_popups(true);
            }
            _ => {}
        }
    }

    // 悬停态：更新 8 向手柄、Figma 内角圆角手柄或窗口元素探测
    if let Some(sel) = current_selection_rect(ov) {
        let rad = (8.0 * scale).round() as i32;
        ov.hovered_handle = hit_test_selection_area(sel, pt, rad);
        if ov.active_tool.is_none()
            && ov.scene.mode == OverlayModeKind::Screenshot
            && !ov.is_modeless_session()
            && CornerRadiusHelper::can_show_handles(
                sel.width() as f32,
                sel.height() as f32,
                scale,
                48.0,
            )
        {
            let eff_r_px = if ov.beauty_shell.enabled {
                ov.beauty_shell.corner_radius * scale
            } else {
                ov.scene.corner_radius * scale
            };
            st.hovered_corner_radius = CornerRadiusHelper::hit_test_handles_for_pixel_radius(
                sel.left as f32,
                sel.top as f32,
                sel.right as f32,
                sel.bottom as f32,
                eff_r_px,
                pt.0 as f32,
                pt.1 as f32,
                scale,
                13.0 * scale,
            );
        } else {
            st.hovered_corner_radius = None;
        }
        if ov.active_tool == Some(MarkupTool::TextReplace)
            && let Some(ref mut sess) = ov.text_replace_session
        {
            sess.hovered_index = sess.line_boxes.iter().position(|b| {
                b.rect.left <= pt.0
                    && pt.0 < b.rect.right
                    && b.rect.top <= pt.1
                    && pt.1 < b.rect.bottom
            });
        }
    } else {
        ov.hovered_handle = HitArea::None;
        st.hovered_corner_radius = None;
        probe_window_elements_at_cursor(ov, st, pt, scale);
    }

    hover_decision
}

/// 路由左键松开事件。
pub fn handle_left_button_up(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
) -> MouseDownOutcome {
    st.synthetic_postmessage_drag = false;
    let mon = resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds);
    let scale = mon.dpi_scale.clamp(1.0, 5.0);

    if st.customizer_pointer_active {
        st.customizer_pointer_active = false;
        if customizer_pointer_up(ov) {
            return MouseDownOutcome::Handled;
        }
        // 未超 5*scale 拖拽阈值：作为普通单击切显隐
        let anchor = resolve_popup_anchor(ov, st);
        let _ = handle_active_popup_click_ex(ov, pt, anchor, mon, is_vk_down(VK_CONTROL.0));
        return MouseDownOutcome::Handled;
    }

    if st.dragging_text_selection {
        st.dragging_text_selection = false;
        return MouseDownOutcome::Handled;
    }

    if st.dragging_corner_radius.take().is_some() {
        ov.is_adjusting_selection = false;
        let _ = save_all_capture_prefs_from_overlay(ov);
        return MouseDownOutcome::Handled;
    }

    if st.dragging_slider.take().is_some() {
        ov.prefs_dirty = true;
        let _ = save_all_capture_prefs_from_overlay(ov);
        return MouseDownOutcome::Handled;
    }

    if let Some((cmd, btn_rect, from_primary)) = st.pressed_toolbar_cmd.take() {
        let tol = btn_rect.expand(4.0, 4.0);
        if tol.contains_point(PointF::new(pt.0 as f32, pt.1 as f32)) {
            return MouseDownOutcome::InvokeCommandWithAnchor {
                cmd,
                anchor: btn_rect,
                from_primary,
            };
        }
        return MouseDownOutcome::Handled;
    }

    if st.alt_inline_drag.active {
        let drag = std::mem::take(&mut st.alt_inline_drag);
        if !drag.moved_past_threshold(scale) {
            return MouseDownOutcome::Handled;
        }
        if drag.dragged_outside {
            ov.toolbar_hidden = toggle_toolbar_hidden(&ov.toolbar_hidden, &drag.tool_id);
            save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            let i18n = OverlayI18n::global();
            ov.loupe_toast_text = i18n.tr("隐藏此按钮", "Hide this button");
            ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
        } else if let Some((_, target_btn)) = hit_test_toolbar_button(&st.last_toolbar_layout, pt)
            && !target_btn.is_secondary
        {
            let full_order = normalize_toolbar_order(&ov.toolbar_order);
            if let Some(anchor_full_idx) = full_order.iter().position(|id| id == target_btn.custom_id)
            {
                let cx = (target_btn.rect.left + target_btn.rect.right) * 0.5;
                let insert_after = (pt.0 as f32) > cx;
                let mut dst = anchor_full_idx + usize::from(insert_after);
                if let Some(src_idx) = full_order.iter().position(|id| id == &drag.tool_id)
                    && src_idx < dst
                {
                    dst = dst.saturating_sub(1);
                }
                ov.toolbar_order = reorder_toolbar_order(&full_order, &drag.tool_id, dst);
                save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            }
        }
        return MouseDownOutcome::Handled;
    }

    if st.dragging_toolbar {
        st.dragging_toolbar = false;
        ov.scene.is_dragging_toolbar = false;
        ov.drag_cache.release_on_drag_end();
        return MouseDownOutcome::Handled;
    }

    if st.resizing_handle != HitArea::None {
        st.resizing_handle = HitArea::None;
        st.modeless_alt_dragging = false;
        ov.is_adjusting_selection = false;
        ov.locked_toolbar_anchor = None;
        return MouseDownOutcome::Handled;
    }

    if let Some(eid) = st.dragging_element_id.take() {
        let dragged_handle = st.dragging_element_handle.take();
        st.dragging_element_corner_idx = None;
        st.rotating_snap_result = None;
        if let Some(before) = st.dragging_element_snapshot.take()
            && let Some(after) = ov.document.elements().iter().find(|e| e.id == eid).cloned()
        {
            if dragged_handle == Some(SelectionHandle::CornerRadius) {
                let new_r = after.corner_radius;
                let tool = after.tool;
                ov.preferences.profile_for_mut(tool).corner_radius = new_r;
                if ov.preferences.current_tool == tool {
                    ov.preferences.current_element_corner_radius = new_r;
                }
                ov.mark_prefs_dirty(now_epoch_ms());
            }
            ov.document.commit_element_update(eid, before, after);
        }
        ov.sync_toolbar_ui_preferences();
        return MouseDownOutcome::Handled;
    }

    if st.drawing_markup {
        st.drawing_markup = false;
        let tool = ov.active_tool.unwrap_or(MarkupTool::Rectangle);
        if tool == MarkupTool::Eraser {
            st.pen_points.clear();
            if let Some(before) = st.eraser_before_snapshot.take()
                && st.eraser_modified
            {
                let _ = ov.document.commit_replace_all(before);
            }
            st.eraser_modified = false;
            return MouseDownOutcome::Handled;
        }
        if tool == MarkupTool::TextReplace {
            st.pen_points.clear();
            return MouseDownOutcome::Handled;
        }

        let drag_dist = ((pt.0 - st.drag_origin.0) as f32).hypot((pt.1 - st.drag_origin.1) as f32);
        // 直线工具轻点 (< 6px) 转入多点折线连续落点
        if matches!(tool, MarkupTool::Line | MarkupTool::DashedLine) && drag_dist < 6.0 {
            st.pen_points.clear();
            st.multi_point_vertices.push(PointI::new(pt.0, pt.1));
            return MouseDownOutcome::Handled;
        }

        // [4.13] 非单击型工具 <3px 防误触丢弃，绝不产 1x1 噪点污染 Undo 栈
        let click_allowed = matches!(
            tool,
            MarkupTool::Number | MarkupTool::Magnifier | MarkupTool::Text | MarkupTool::CurvedText
        );
        if !click_allowed && drag_dist < 3.0 {
            st.pen_points.clear();
            return MouseDownOutcome::Handled;
        }

        let shift = is_vk_down(VK_SHIFT.0);
        let pen_pts = std::mem::take(&mut st.pen_points);
        let ocr_spans = std::mem::take(&mut st.highlight_text_spans);
        if let Some(mut elem) =
            build_element_from_drag(ov, tool, st.drag_origin, pt, &pen_pts, shift, false)
        {
            if tool == MarkupTool::Highlight && !ocr_spans.is_empty() {
                elem.text_spans = ocr_spans;
                elem.pen_points.clear();
            }
            if ov.is_modeless_session() {
                expand_modeless_selection_for_element(ov, &elem);
            }
            let eid = ov.push_annotation(elem);
            st.last_commit_element_id = Some(eid);
            st.last_commit_ms = now_epoch_ms();
        }
        return MouseDownOutcome::Handled;
    }

    if st.dragging_select {
        st.dragging_select = false;
        ov.scene.dragging = false;
        // [2.3 P0] 落定归一化后的 ov.scene.drag_start / drag_end（完整保留 Space 平移与宽高比锁定！绝不用 st.drag_origin 覆写！）
        let (s0, s1) = (ov.scene.drag_start, ov.scene.drag_end);
        let x0 = s0.0.min(s1.0);
        let y0 = s0.1.min(s1.1);
        let x1 = s0.0.max(s1.0);
        let y1 = s0.1.max(s1.1);
        let w = x1 - x0;
        let h = y1 - y0;
        let committed = if w >= 8 && h >= 8 {
            set_selection_rect(ov, RectI::new(x0, y0, x1, y1));
            true
        } else if let Some(sr) = ov.hovered_snap_rect {
            set_selection_rect(ov, sr);
            true
        } else {
            false
        };
        // [2.3 P0] 常规截图态松手即时动作派发 (/capture/afterSelectionAction)
        if committed
            && ov.scene.mode == OverlayModeKind::Screenshot
            && !ov.is_modeless_session()
            && !ov.history_recall_active
        {
            let act = ov.runtime_prefs.after_selection_action.as_str();
            if ov.selector.role == SelectorClientRole::Ocr {
                return MouseDownOutcome::InvokeId(17);
            }
            match act {
                "copy" => return MouseDownOutcome::InvokeId(25),
                "pin" => return MouseDownOutcome::InvokeId(12),
                "ocr" => return MouseDownOutcome::InvokeId(17),
                "translate" => return MouseDownOutcome::InvokeId(18),
                _ => {}
            }
        }
    }
    MouseDownOutcome::Handled
}

/// 路由滚轮事件（含熔断 Shift Tap、长画布滚卷缩放、SliderPopup 滚轮步进、合并 Undo 参数微调）。
pub fn handle_mouse_wheel_with_mods(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    delta: i16,
    pt: (i32, i32),
    ctrl: bool,
    shift: bool,
) {
    if delta == 0 {
        return;
    }
    st.shift_tap.cancel();
    let dir_up = delta > 0;
    let step = if dir_up { 1 } else { -1 };
    let i18n = OverlayI18n::global();

    // 0. 独立 1:1 长画布滚卷与缩放（无弹窗展开且无标注工具微调抢占时）
    if ov.is_modeless_session()
        && ov.is_long_canvas_session
        && !ov.active_popup.is_open()
        && ov.selected_element_id.is_none()
        && let Some(ref img) = ov.frozen_canvas
        && let Some(sel) = current_selection_rect(ov)
    {
        if ctrl {
            let next_zoom = (ov.long_canvas_zoom + (step as f32) * 0.1).clamp(0.5, 3.0);
            ov.long_canvas_zoom = (next_zoom * 10.0).round() / 10.0;
            ov.loupe_toast_text = format!(
                "{}: {}%",
                i18n.tr("画布缩放", "Zoom"),
                (ov.long_canvas_zoom * 100.0).round() as i32
            );
            ov.loupe_toast_until_ms = now_epoch_ms() + 900;
            return;
        }
        let max_scroll = ((img.height() as f32) - (sel.height() as f32 / ov.long_canvas_zoom)).max(0.0);
        if max_scroll > 0.5 {
            ov.long_canvas_scroll_y = (ov.long_canvas_scroll_y - (step as f32) * 84.0).clamp(0.0, max_scroll);
            return;
        }
    }

    // 1. 未建立选区时逐层穿透窗口/控件层级（接入弹簧动效 + 12 DIP 用户锁定滞回）
    if current_selection_rect(ov).is_none() && !ov.element_candidates.is_empty() {
        step_window_hierarchy_layer(ov, st, step);
        return;
    }

    // 2. 弹窗滚轮：字体长下拉用真实总项数滚动；SliderPopup 放行滚轮步进（[3.13] / [3.16]）
    match ov.active_popup {
        ActiveCapturePopup::DropdownMenu(dd)
            if dd.kind == t3k_capture_markup::DropdownType::TextFontFamily =>
        {
            let total = dropdown_font_total_count().max(DROPDOWN_FONT_FAMILIES.len());
            let max_off = total.saturating_sub(DROPDOWN_FONT_VISIBLE_ROWS);
            ov.dropdown_scroll_offset = if dir_up {
                ov.dropdown_scroll_offset.saturating_sub(1)
            } else {
                (ov.dropdown_scroll_offset + 1).min(max_off)
            };
            return;
        }
        ActiveCapturePopup::SliderPopup(sp) => {
            if handle_slider_popup_wheel(ov, sp.kind, step) {
                ov.prefs_dirty = true;
            }
            return;
        }
        ActiveCapturePopup::DropdownMenu(_) => {
            return;
        }
        _ => {}
    }

    // 3. 悬停在工具栏色板按钮上：Ctrl+滚轮调 HSV 亮度，Shift+滚轮调不透明度，普通滚轮循环预设色（1:1 对齐 v1.7.25）
    if let Some((_, btn)) = hit_test_toolbar_button(&st.last_toolbar_layout, pt)
        && (btn.is_palette_indicator
            || matches!(
                btn.command,
                ToolbarCommand::SelectColor(_) | ToolbarCommand::ChooseCustomColor
            ))
    {
        let ui_p = ov.effective_preferences_for_ui().into_owned();
        if ctrl {
            let (next_col, next_v) = adjust_color_hsv_brightness(ui_p.current_color, step);
            apply_user_pref_edit(ov, true, |p| {
                p.current_color = next_col;
                if p.current_tool == MarkupTool::Magnifier {
                    p.current_magnifier_color = next_col;
                }
            });
            ov.loupe_toast_text = format!(
                "{}: {}% (#{:02X}{:02X}{:02X})",
                i18n.tr("亮度", "Brightness"),
                (next_v * 100.0).round() as i32,
                next_col.r,
                next_col.g,
                next_col.b
            );
            ov.loupe_toast_until_ms = now_epoch_ms() + 950;
            return;
        }
        if shift {
            let mut cur = ui_p.current_color;
            let next_a = ((cur.a as i32) + step * 16).clamp(32, 255) as u8;
            cur.a = next_a;
            apply_user_pref_edit(ov, true, |p| {
                p.current_color = cur;
                if p.current_tool == MarkupTool::Magnifier {
                    p.current_magnifier_color = cur;
                }
            });
            ov.loupe_toast_text = format!(
                "{}: {}%",
                i18n.tr("不透明度", "Opacity"),
                ((next_a as f32 / 255.0) * 100.0).round() as i32
            );
            ov.loupe_toast_until_ms = now_epoch_ms() + 950;
            return;
        }
        let cur = ui_p.current_color;
        let idx = POPOVER_COLOR_PALETTE
            .iter()
            .position(|c| c.r == cur.r && c.g == cur.g && c.b == cur.b)
            .unwrap_or(0);
        let len = POPOVER_COLOR_PALETTE.len();
        let next_idx = if dir_up {
            (idx + len - 1) % len
        } else {
            (idx + 1) % len
        };
        let next_col = POPOVER_COLOR_PALETTE[next_idx];
        apply_user_pref_edit(ov, true, |p| {
            p.current_color = next_col;
            if p.current_tool == MarkupTool::Magnifier {
                p.current_magnifier_color = next_col;
            }
        });
        ov.loupe_toast_text = format!(
            "{}: #{:02X}{:02X}{:02X}",
            i18n.tr("颜色", "Color"),
            next_col.r,
            next_col.g,
            next_col.b
        );
        ov.loupe_toast_until_ms = now_epoch_ms() + 950;
        return;
    }

    // 4. 选中图元（优先）或当前激活工具的参数调节（全部经 apply_user_pref_edit 进 450ms 合并 Undo + 独立 Profile 落盘）
    let selected_tool = ov
        .selected_element_id
        .and_then(|eid| ov.document.elements().iter().find(|e| e.id == eid).map(|e| e.tool));
    let effective_tool = selected_tool.or(ov.active_tool);

    if let Some(tool) = effective_tool {
        let ui_p = ov.effective_preferences_for_ui().into_owned();
        let toast = match tool {
            MarkupTool::Arrow | MarkupTool::CurvedArrow => {
                if ctrl || shift {
                    let w = (ui_p.current_arrow_outline_width + step).clamp(0, 12);
                    apply_user_pref_edit(ov, true, |p| p.current_arrow_outline_width = w);
                    format!("{}: {w} px", i18n.tr("箭头描边粗细", "Arrow Outline"))
                } else {
                    let w = (ui_p.current_stroke_width + step).clamp(1, 32);
                    apply_user_pref_edit(ov, true, |p| p.set_current_stroke_width(w));
                    format!("{}: {w} px", i18n.tr("线条粗细", "Stroke Width"))
                }
            }
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse => {
                if shift || ctrl {
                    let r = (ui_p.current_element_corner_radius + step as f32 * 2.0)
                        .clamp(0.0, 48.0);
                    apply_user_pref_edit(ov, true, |p| p.current_element_corner_radius = r);
                    format!("{}: {} px", i18n.tr("圆角半径", "Corner Radius"), r.round() as i32)
                } else {
                    let w = (ui_p.current_stroke_width + step).clamp(1, 12);
                    apply_user_pref_edit(ov, true, |p| p.set_current_stroke_width(w));
                    format!("{}: {w} px", i18n.tr("边框粗细", "Border Width"))
                }
            }
            MarkupTool::Text | MarkupTool::CurvedText => {
                if ctrl {
                    let o = (ui_p.current_outline_width + step).clamp(0, 12);
                    apply_user_pref_edit(ov, true, |p| p.current_outline_width = o);
                    format!("{}: {o} px", i18n.tr("文字描边粗细", "Text Outline"))
                } else {
                    let sz = (ui_p.current_stroke_width + step * 2).clamp(10, 144);
                    apply_user_pref_edit(ov, true, |p| p.set_current_stroke_width(sz));
                    format!("{}: {sz} px", i18n.tr("字体大小", "Font Size"))
                }
            }
            MarkupTool::Number => {
                if ctrl && ov.selected_element_id.is_none() {
                    let fmt = ov.preferences.current_number_format;
                    let next = (ov.document.peek_next_number_for(fmt) + step).max(1);
                    ov.document.set_next_number_for(fmt, next);
                    format!("{}: {}", i18n.tr("当前序号", "Step"), fmt.format_value(next))
                } else {
                    let base = t3k_capture_markup::resolve_number_size_scale(
                        ui_p.current_stroke_width as f32,
                        ui_p.current_number_size_scale,
                    );
                    let s = t3k_capture_markup::step_number_size_scale(base, step);
                    apply_user_pref_edit(ov, true, |p| p.current_number_size_scale = s);
                    format!("{}: {:.2}x", i18n.tr("序号比例", "Badge Scale"), s)
                }
            }
            MarkupTool::Magnifier => {
                if ctrl || shift {
                    let r = (ui_p.dynamic_magnifier_radius + step * 6)
                        .clamp(MAGNIFIER_MIN_RADIUS, MAGNIFIER_MAX_RADIUS);
                    apply_user_pref_edit(ov, true, |p| p.dynamic_magnifier_radius = r);
                    format!("{}: {r} px", i18n.tr("放大镜半径", "Magnifier Radius"))
                } else {
                    // D-16：严格对齐 MAGNIFIER_WHEEL_STEP (0.25) 与 MAGNIFIER_MAX_SCALE (6.0) 单一事实源
                    let raw = ui_p.dynamic_magnifier_scale + step as f32 * MAGNIFIER_WHEEL_STEP;
                    let s = ((raw / MAGNIFIER_WHEEL_STEP).round() * MAGNIFIER_WHEEL_STEP)
                        .clamp(MAGNIFIER_MIN_SCALE, MAGNIFIER_MAX_SCALE);
                    apply_user_pref_edit(ov, true, |p| p.dynamic_magnifier_scale = s);
                    format!("{}: {:.2}x", i18n.tr("放大倍率", "Magnifier"), s)
                }
            }
            MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint => {
                if ui_p.effect_freehand_mode {
                    let bw = (ui_p.effect_brush_width + step * 4).clamp(8, 64);
                    apply_user_pref_edit(ov, true, |p| p.effect_brush_width = bw);
                    format!("{}: {bw} px", i18n.tr("涂抹笔刷", "Brush Width"))
                } else {
                    let max_w = if tool == MarkupTool::Inpaint { 32 } else { 40 };
                    let sz = (ui_p.current_stroke_width + step * 2).clamp(2, max_w);
                    apply_user_pref_edit(ov, true, |p| p.set_current_stroke_width(sz));
                    if tool == MarkupTool::Blur {
                        format!("{}: {sz}", i18n.tr("模糊强度", "Blur Strength"))
                    } else if tool == MarkupTool::Inpaint {
                        format!("{}: {sz}", i18n.tr("消除强度", "Inpaint Strength"))
                    } else {
                        format!("{}: {} px", i18n.tr("马赛克大小", "Mosaic Size"), sz * 2)
                    }
                }
            }
            MarkupTool::Eraser => {
                let r = (ui_p.eraser_radius + step * 2).clamp(6, 64);
                apply_user_pref_edit(ov, true, |p| p.set_current_stroke_width(r));
                format!("{}: {r} px", i18n.tr("橡皮擦半径", "Eraser Radius"))
            }
            MarkupTool::Spotlight => {
                if ctrl || shift {
                    let r = (ui_p.current_element_corner_radius + step as f32 * 2.0)
                        .clamp(0.0, 48.0);
                    apply_user_pref_edit(ov, true, |p| p.current_element_corner_radius = r);
                    format!("{}: {} px", i18n.tr("圆角半径", "Corner Radius"), r.round() as i32)
                } else {
                    let a = (ui_p.current_spotlight_dim_alpha + step as f32 * 0.05)
                        .clamp(0.15, 0.85);
                    apply_user_pref_edit(ov, true, |p| p.current_spotlight_dim_alpha = a);
                    format!(
                        "{}: {}%",
                        i18n.tr("聚光灯暗度", "Spotlight Dim"),
                        (a * 100.0).round() as i32
                    )
                }
            }
            _ => {
                let w = (ui_p.current_stroke_width + step).clamp(1, 32);
                apply_user_pref_edit(ov, true, |p| p.set_current_stroke_width(w));
                format!("{}: {w} px", i18n.tr("线条粗细", "Stroke Width"))
            }
        };
        ov.loupe_toast_text = toast;
        ov.loupe_toast_until_ms = now_epoch_ms() + 950;
        return;
    }

    // 5. 美化外壳开启时 `Ctrl + 滚轮` 调节外壳圆角；否则调节选区圆角半径
    if ctrl && current_selection_rect(ov).is_some() {
        if ov.beauty_shell.enabled {
            let r = (ov.beauty_shell.corner_radius + step as f32 * 2.0).clamp(0.0, 48.0);
            ov.beauty_shell.corner_radius = r;
            ov.loupe_toast_text = format!(
                "{}: {} px",
                i18n.tr("美化圆角", "Beauty Radius"),
                r.round() as i32
            );
        } else {
            let r = (ov.scene.corner_radius + step as f32 * 2.0).clamp(0.0, 48.0);
            ov.scene.corner_radius = r;
            ov.loupe_toast_text = format!(
                "{}: {} px",
                i18n.tr("选区圆角", "Corner Radius"),
                r.round() as i32
            );
        }
        ov.mark_prefs_dirty(now_epoch_ms());
        ov.loupe_toast_until_ms = now_epoch_ms() + 950;
    }
}

/// 1:1 对齐 `v1.7.25` (`adjustPaletteColorByWheel`): 按 HSV 明度通道 `0.06` 步进调节颜色亮度（高明度继续上调时温和减饱和向纯白过渡），完整保留 Alpha。
fn adjust_color_hsv_brightness(mut col: MarkupColor, step: i32) -> (MarkupColor, f32) {
    let step_sign = step.signum();
    let rf = col.r as f32 / 255.0;
    let gf = col.g as f32 / 255.0;
    let bf = col.b as f32 / 255.0;
    let cmax = rf.max(gf).max(bf);
    let cmin = rf.min(gf).min(bf);
    let diff = cmax - cmin;
    let mut h = 0.0f32;
    if diff > 1e-5 {
        if (cmax - rf).abs() < 1e-6 {
            h = ((gf - bf) / diff).rem_euclid(6.0);
        } else if (cmax - gf).abs() < 1e-6 {
            h = (bf - rf) / diff + 2.0;
        } else {
            h = (rf - gf) / diff + 4.0;
        }
        h *= 60.0;
    }
    let mut s = if cmax > 1e-5 { diff / cmax } else { 0.0 };
    let mut v = cmax;
    if step_sign != 0 {
        let delta = (step_sign as f32) * 0.06;
        if step_sign > 0 && v >= 0.999 && s > 0.0 {
            s = (s - 0.06).clamp(0.0, 1.0);
        } else {
            v = (v + delta).clamp(0.0, 1.0);
        }
    }
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    col.r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    col.g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    col.b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (col, v)
}

/// 兼容旧签名滚轮入口。
pub fn handle_mouse_wheel(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    delta: i16,
) {
    let ctrl = is_vk_down(VK_CONTROL.0);
    let shift = is_vk_down(VK_SHIFT.0);
    handle_mouse_wheel_with_mods(ov, st, delta, ov.cursor_pos, ctrl, shift);
}

#[cfg(test)]
mod tests;
