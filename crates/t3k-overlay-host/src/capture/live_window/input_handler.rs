//! 截图主覆盖层输入路由、Win32/视觉元素智能吸附、选区拖拽/微调与图元编辑 (`input_handler.rs`)。
//!
//! 1:1 对照 `CaptureInput.cpp`、`CaptureInputMouse.cpp`、`CaptureInputKeyboard.cpp`、
//! `CaptureInputCommands.cpp` 与 `WindowElementDetector.cpp`：
//! - `WindowElementDetector` 真实 Win32 窗口/子控件 + 冻屏边缘视觉卡片 (`detect_visual_card_region_at_point`)
//!   + `#488` 滞回整窗吸附 + `WM_MOUSEWHEEL` 逐层深度穿透；
//! - 8 向手柄精确拉伸 (`resolve_adjusted_selection_rect`)、`Space` 平移、方向键/`WASD` 1px/10px 微调；
//! - 放大镜 `C` 键复制色值 + 薄荷绿反馈、`Shift` 切换 8 种色彩格式、`[`/`]` 调节选区圆角；
//! - 双行工具栏命中、`Alt` 栏内直拖重排/拖出隐藏、9 分支 Popover 互斥交互、图元选中/移动/缩放/`Delete`/`Ctrl+Z/Y`。

use std::ffi::c_void;

use t3k_capture_grab::element_detector::{
    DetectedCandidateKind, DetectedElementCandidate, ElementDetectGranularity,
    HIERARCHY_DEFAULT_MAX_LAYERS, detect_visual_card_region_at_point,
    is_self_capture_overlay_class, is_within_detection_spatial_deadzone,
    normalize_element_hierarchy_with_policy, resolve_hierarchy_selection_target,
};
use t3k_capture_grab::selection::{
    hit_test_selection_area, pan_selection_endpoints_clamped, resolve_adjusted_selection_rect,
    resolve_constrained_drag_end, should_pan_selection_during_drag,
};
use t3k_capture_grab::{HitArea, OverlayLifecycleState, OverlayModeKind};
use t3k_capture_markup::expand_canvas::SelectionHandle;
use t3k_capture_markup::hit_test::{apply_element_drag_handle, hit_test_element, hit_test_elements};
use t3k_capture_markup::{
    ActiveCapturePopup, AspectRatioPopupState, MarkupElement, MarkupTool, PointI, PopupRect,
    SizeMenuPopupState, TextReplaceBgMode,
};
use t3k_graphics::{PointF, RectI};
use t3k_screen_selector::{ScreenRect, SelectorClientRole};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_HOME, VK_LEFT,
    VK_MENU, VK_RETURN, VK_RIGHT, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumChildWindows, EnumWindows, GetClassNameW, GetClientRect, GetWindowLongW, GetWindowRect,
    GWL_STYLE, IsWindowVisible, SetCursorPos, WS_MINIMIZE,
};

use crate::capture::capture_overlay::{CaptureOverlayMultiMonitor, InlineTextEditState};
use crate::capture::inplace_translate_flow::{OcrLineBox, run_text_replace_apply};
use crate::capture::live_window::hud_renderer::{
    SizeHudLayout, copy_text_to_clipboard, format_loupe_color_entry, sample_frozen_pixel_bgra,
};
use crate::capture::live_window::hover_menu::HoverMenuDecision;
pub use crate::capture::live_window::input_commands::{
    DoubleClickOutcome, RightClickOutcome, ToolbarExecResult, apply_toolbar_command_with_anchor,
    commit_size_inline_edit, handle_left_button_double_click, handle_middle_button_up,
    handle_right_button_up, open_hover_menu_target,
};
use crate::capture::live_window::live_preview::build_element_from_drag;
use crate::capture::live_window::popovers::{
    DROPDOWN_FONT_FAMILIES, DROPDOWN_FONT_VISIBLE_ROWS, POPOVER_COLOR_PALETTE, PopupClickOutcome,
    SliderDragTarget, handle_active_popup_click_ex, handle_active_popup_hover,
    handle_active_popup_slider_drag, layout_active_popup_full,
};
use crate::capture::live_window::screen_grab::resolve_monitor_work_for_point;
use crate::capture::live_window::secondary_bar::hover_target_for_command;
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

fn set_selection_rect(ov: &mut CaptureOverlayMultiMonitor, r: RectI) {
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
    ov.qr_chip_results.clear();
    ov.qr_chip_active_idx = 0;
}

/// 枚举真实 Win32 顶层窗体与子控件，并结合冻屏边缘检测生成分层候选（自排除 `Tools3000_CaptureOverlay`）。
pub fn probe_window_elements_at_cursor(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
    scale: f32,
) {
    let active_rect = ov.hovered_snap_rect.unwrap_or_default();
    if is_within_detection_spatial_deadzone(
        pt,
        st.last_probed_pt,
        (pt.0 - ov.virtual_bounds.left, pt.1 - ov.virtual_bounds.top),
        active_rect,
        !ov.element_candidates.is_empty(),
        scale,
        ov.element_candidates
            .iter()
            .find(|c| c.kind == DetectedCandidateKind::WindowFrame)
            .map(|c| c.rect),
        st.was_frame_edge_snapped,
    ) {
        return;
    }
    let now_ms = now_epoch_ms();
    if st.last_probe_ms != 0 && now_ms.saturating_sub(st.last_probe_ms) < 45 {
        return;
    }
    st.last_probe_ms = now_ms;
    st.last_probed_pt = pt;

    struct TopEnumCtx {
        pt: POINT,
        hit_hwnd: HWND,
        frame_rect: RectI,
        client_rect: RectI,
    }

    unsafe extern "system" fn enum_top_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        let ctx = unsafe { &mut *(lparam.0 as *mut TopEnumCtx) };
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            return true.into();
        }
        let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
        if (style & WS_MINIMIZE.0) != 0 {
            return true.into();
        }
        let mut cloaked: u32 = 0;
        let _ = unsafe {
            DwmGetWindowAttribute(
                hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast::<c_void>(),
                std::mem::size_of::<u32>() as u32,
            )
        };
        if cloaked != 0 {
            return true.into();
        }

        let mut cls_buf = [0u16; 96];
        let len = unsafe { GetClassNameW(hwnd, &mut cls_buf) } as usize;
        let cls = String::from_utf16_lossy(&cls_buf[..len]);
        if is_self_capture_overlay_class(&cls) || cls.eq_ignore_ascii_case("Tools3000_ShortcutHintOverlay") {
            return true.into();
        }

        let mut rc = RECT::default();
        if unsafe { GetWindowRect(hwnd, &mut rc) }.is_err() {
            return true.into();
        }
        if rc.right - rc.left < 16 || rc.bottom - rc.top < 16 {
            return true.into();
        }
        if ctx.pt.x >= rc.left && ctx.pt.x < rc.right && ctx.pt.y >= rc.top && ctx.pt.y < rc.bottom {
            ctx.hit_hwnd = hwnd;
            ctx.frame_rect = RectI::new(rc.left, rc.top, rc.right, rc.bottom);
            let mut crc = RECT::default();
            if unsafe { GetClientRect(hwnd, &mut crc) }.is_ok() {
                let mut tl = POINT { x: crc.left, y: crc.top };
                let _ = unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(hwnd, &mut tl) };
                ctx.client_rect = RectI::new(
                    tl.x,
                    tl.y,
                    tl.x + (crc.right - crc.left),
                    tl.y + (crc.bottom - crc.top),
                );
            } else {
                ctx.client_rect = ctx.frame_rect;
            }
            return false.into();
        }
        true.into()
    }

    let mut top_ctx = TopEnumCtx {
        pt: POINT { x: pt.0, y: pt.1 },
        hit_hwnd: HWND::default(),
        frame_rect: RectI::default(),
        client_rect: RectI::default(),
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_top_proc),
            LPARAM((&mut top_ctx as *mut TopEnumCtx) as isize),
        );
    }

    let mut raw_cands: Vec<DetectedElementCandidate> = Vec::new();
    let v_origin = (ov.virtual_bounds.left, ov.virtual_bounds.top);
    let to_local_rc = |r: RectI| -> RectI {
        RectI::new(
            r.left - v_origin.0,
            r.top - v_origin.1,
            r.right - v_origin.0,
            r.bottom - v_origin.1,
        )
    };

    if !top_ctx.hit_hwnd.0.is_null() {
        let top_raw = top_ctx.hit_hwnd.0 as usize;
        if st.last_probed_hwnd != top_raw {
            st.last_probed_hwnd = top_raw;
            ov.snap_hierarchy_depth = 0;
        }
        // 枚举子控件
        struct ChildCtx {
            pt: POINT,
            rects: Vec<RectI>,
        }
        unsafe extern "system" fn enum_child_proc(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
            let ctx = unsafe { &mut *(lparam.0 as *mut ChildCtx) };
            if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
                return true.into();
            }
            let mut rc = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut rc) }.is_ok()
                && ctx.pt.x >= rc.left
                && ctx.pt.x < rc.right
                && ctx.pt.y >= rc.top
                && ctx.pt.y < rc.bottom
                && rc.right - rc.left >= 12
                && rc.bottom - rc.top >= 12
            {
                ctx.rects.push(RectI::new(rc.left, rc.top, rc.right, rc.bottom));
            }
            (ctx.rects.len() < 32).into()
        }
        let mut child_ctx = ChildCtx {
            pt: POINT { x: pt.0, y: pt.1 },
            rects: Vec::new(),
        };
        unsafe {
            let _ = EnumChildWindows(
                Some(top_ctx.hit_hwnd),
                Some(enum_child_proc),
                LPARAM((&mut child_ctx as *mut ChildCtx) as isize),
            );
        }
        for cr in child_ctx.rects {
            raw_cands.push(DetectedElementCandidate {
                rect: to_local_rc(cr),
                kind: DetectedCandidateKind::Win32Child,
                ..Default::default()
            });
        }
        if top_ctx.client_rect.is_valid() {
            raw_cands.push(DetectedElementCandidate {
                rect: to_local_rc(top_ctx.client_rect),
                kind: DetectedCandidateKind::WindowClient,
                ..Default::default()
            });
        }
        raw_cands.push(DetectedElementCandidate {
            rect: to_local_rc(top_ctx.frame_rect),
            kind: DetectedCandidateKind::WindowFrame,
            ..Default::default()
        });

        // 视觉卡片补充（冻屏存在且窗口 >= 280x200 时探测局部视觉卡片）
        if let Some(ref frozen) = ov.frozen_canvas
            && top_ctx.frame_rect.width() >= 280
            && top_ctx.frame_rect.height() >= 200
        {
            let local_pt = (pt.0 - v_origin.0, pt.1 - v_origin.1);
            let local_frame = to_local_rc(top_ctx.frame_rect);
            if let Some(card) = detect_visual_card_region_at_point(frozen.as_ref(), local_pt, local_frame) {
                raw_cands.push(DetectedElementCandidate {
                    rect: card,
                    kind: DetectedCandidateKind::VisionRegion,
                    ..Default::default()
                });
            }
        }
    }

    // 兜底当前监视器矩形
    let mon = resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds);
    raw_cands.push(DetectedElementCandidate {
        rect: to_local_rc(RectI::new(
            mon.bounds.left as i32,
            mon.bounds.top as i32,
            mon.bounds.right as i32,
            mon.bounds.bottom as i32,
        )),
        kind: DetectedCandidateKind::MonitorDisplay,
        ..Default::default()
    });

    let vw = ov.virtual_bounds.width();
    let vh = ov.virtual_bounds.height();
    let normalized = normalize_element_hierarchy_with_policy(
        raw_cands,
        vw,
        vh,
        HIERARCHY_DEFAULT_MAX_LAYERS,
    );
    let abs_cands: Vec<DetectedElementCandidate> = normalized
        .into_iter()
        .map(|mut c| {
            c.rect = RectI::new(
                c.rect.left + v_origin.0,
                c.rect.top + v_origin.1,
                c.rect.right + v_origin.0,
                c.rect.bottom + v_origin.1,
            );
            c
        })
        .collect();

    if abs_cands.is_empty() {
        ov.element_candidates.clear();
        ov.hovered_snap_rect = None;
        st.was_frame_edge_snapped = false;
        return;
    }

    let resolved = resolve_hierarchy_selection_target(
        &abs_cands,
        ElementDetectGranularity::Standard,
        scale,
        pt,
        Some(top_ctx.client_rect),
        st.was_frame_edge_snapped,
    );
    st.was_frame_edge_snapped = resolved.prefer_window_frame;
    let chosen_idx = if ov.snap_hierarchy_depth > 0 {
        ov.snap_hierarchy_depth.min(abs_cands.len() - 1)
    } else {
        resolved.index.min(abs_cands.len() - 1)
    };
    ov.hovered_snap_rect = Some(abs_cands[chosen_idx].rect);
    ov.element_candidates = abs_cands;
}

/// 命中已提交的矢量图元（直连 `t3k_capture_markup::hit_test::hit_test_elements` SSOT）。
/// 将选中图元的属性回填至 `ov.preferences` 与当前激活工具（便于工具栏即时映射样式）。
pub fn sync_preferences_from_element(ov: &mut CaptureOverlayMultiMonitor, elem: &MarkupElement) {
    if !matches!(elem.tool, MarkupTool::Eraser | MarkupTool::TextReplace) {
        ov.active_tool = Some(elem.tool);
        ov.preferences.select_tool(elem.tool);
        ov.scene.is_markup_tool_active = true;
    }
    ov.preferences.current_color = elem.color;
    match elem.tool {
        MarkupTool::Text | MarkupTool::CurvedText => {
            ov.preferences.current_stroke_width = elem.font_size.round().clamp(10.0, 144.0) as i32;
            ov.preferences.current_text_font_family = elem.font_family.clone();
            ov.preferences.current_text_bold = elem.font_bold;
            ov.preferences.current_text_italic = elem.font_italic;
            ov.preferences.current_text_underline = elem.font_underline;
            ov.preferences.current_text_align = elem.text_align;
            ov.preferences.current_text_outline = elem.text_outline;
            ov.preferences.current_text_outline_color = elem.text_outline_color;
            ov.preferences.current_outline_width = elem.outline_thickness.round().clamp(0.0, 12.0) as i32;
            ov.preferences.current_text_box_border = elem.text_box_border;
            ov.preferences.current_text_box_border_color = elem.text_box_border_color;
            ov.preferences.current_text_box_fill = elem.text_box_fill;
            ov.preferences.current_text_box_fill_color = elem.text_box_fill_color;
            ov.preferences.current_text_shadow = elem.text_shadow;
            ov.preferences.current_curved_text_mode = elem.is_curved_text;
        }
        MarkupTool::Blur => {
            ov.preferences.current_stroke_width = elem.blur_radius.round().clamp(2.0, 48.0) as i32;
            ov.preferences.effect_freehand_mode = elem.effect_freehand_mode;
            ov.preferences.effect_brush_width = elem.effect_brush_width;
        }
        MarkupTool::Mosaic | MarkupTool::Inpaint => {
            ov.preferences.current_stroke_width = elem.mosaic_block_size.clamp(2, 48);
            ov.preferences.effect_freehand_mode = elem.effect_freehand_mode;
            ov.preferences.effect_brush_width = elem.effect_brush_width;
        }
        MarkupTool::Spotlight => {
            ov.preferences.current_spotlight_dim_alpha = elem.spotlight_dim_alpha;
            ov.preferences.current_spotlight_ellipse = elem.spotlight_ellipse;
            ov.preferences.current_spotlight_border = elem.spotlight_border;
            ov.preferences.current_element_corner_radius = elem.corner_radius;
        }
        MarkupTool::Magnifier => {
            ov.preferences.dynamic_magnifier_scale = elem.magnifier_scale;
            ov.preferences.dynamic_magnifier_radius = elem.magnifier_radius;
            ov.preferences.magnifier_callout_mode = elem.magnifier_callout_mode;
            ov.preferences.current_magnifier_callout_style = elem.magnifier_callout_style;
            ov.preferences.magnifier_show_badge = elem.magnifier_show_badge;
            ov.preferences.current_magnifier_color = elem.color;
        }
        MarkupTool::Number => {
            ov.preferences.current_stroke_width = elem.thickness.round().clamp(1.0, 32.0) as i32;
            ov.preferences.current_number_size_scale = elem.number_size_scale;
            ov.preferences.current_number_shape = elem.number_shape;
            ov.preferences.current_number_format = elem.number_format;
            ov.preferences.current_number_hide_label = elem.hide_number_label;
            ov.preferences.current_fill_mode = elem.fill;
        }
        MarkupTool::Arrow | MarkupTool::CurvedArrow => {
            ov.preferences.current_stroke_width = elem.thickness.round().clamp(1.0, 48.0) as i32;
            ov.preferences.current_arrow_style = elem.arrow_style;
            ov.preferences.current_arrow_shadow = elem.arrow_shadow;
            ov.preferences.current_arrow_outline_width =
                elem.arrow_outline_width.round().clamp(0.0, 12.0) as i32;
            ov.preferences.current_arrow_outline_color = elem.arrow_outline_color;
            ov.preferences.current_line_style = elem.line_style;
            ov.preferences.current_smooth_curve = elem.smooth_curve;
        }
        _ => {
            ov.preferences.current_stroke_width = elem.thickness.round().clamp(1.0, 48.0) as i32;
            ov.preferences.current_line_style = elem.line_style;
            ov.preferences.current_fill_mode = elem.fill;
            ov.preferences.current_shape_border_enabled = elem.shape_border_enabled;
            ov.preferences.current_shape_fill_color = elem.shape_fill_color;
            ov.preferences.current_element_corner_radius = elem.corner_radius;
            ov.preferences.current_smooth_curve = elem.smooth_curve;
            ov.preferences.current_text_markup_mode = elem.text_markup_mode;
        }
    }
    ov.preferences.commit_active_to_slots();
}

/// 将 `ov.preferences` 样式实时回写至当前选中的矢量图元（并写入 `ov.document` Undo 历史）。
pub fn sync_selected_element_from_preferences(ov: &mut CaptureOverlayMultiMonitor) {
    sync_selected_element_inner(ov, false);
}

/// 滚轮连续预览时静默更新选中图元（不压入 `undo_stack`）。
pub fn sync_selected_element_from_preferences_silent(ov: &mut CaptureOverlayMultiMonitor) {
    sync_selected_element_inner(ov, true);
}

fn sync_selected_element_inner(ov: &mut CaptureOverlayMultiMonitor, silent: bool) {
    let Some(eid) = ov.selected_element_id else {
        return;
    };
    let Some(mut elem) = ov.document.elements().iter().find(|e| e.id == eid).cloned() else {
        return;
    };
    elem.color = ov.preferences.current_color;
    match elem.tool {
        MarkupTool::Text | MarkupTool::CurvedText => {
            elem.font_size = ov.preferences.current_stroke_width.clamp(10, 144) as f32;
            elem.font_family = ov.preferences.current_text_font_family.clone();
            elem.font_bold = ov.preferences.current_text_bold;
            elem.font_italic = ov.preferences.current_text_italic;
            elem.font_underline = ov.preferences.current_text_underline;
            elem.text_align = ov.preferences.current_text_align;
            elem.text_outline = ov.preferences.current_text_outline;
            elem.text_outline_color = ov.preferences.current_text_outline_color;
            elem.outline_thickness = ov.preferences.current_outline_width.clamp(0, 12) as f32;
            elem.text_box_border = ov.preferences.current_text_box_border;
            elem.text_box_border_color = ov.preferences.current_text_box_border_color;
            elem.text_box_fill = ov.preferences.current_text_box_fill;
            elem.text_box_fill_color = ov.preferences.current_text_box_fill_color;
            elem.text_shadow = ov.preferences.current_text_shadow;
            elem.is_curved_text = ov.preferences.current_curved_text_mode;
        }
        MarkupTool::Blur => {
            elem.blur_radius = ov.preferences.current_stroke_width.clamp(2, 48) as f32;
            elem.effect_freehand_mode = ov.preferences.effect_freehand_mode;
            elem.effect_brush_width = ov.preferences.effect_brush_width;
        }
        MarkupTool::Mosaic | MarkupTool::Inpaint => {
            elem.mosaic_block_size = ov.preferences.current_stroke_width.clamp(2, 48);
            elem.effect_freehand_mode = ov.preferences.effect_freehand_mode;
            elem.effect_brush_width = ov.preferences.effect_brush_width;
        }
        MarkupTool::Spotlight => {
            elem.spotlight_dim_alpha = ov.preferences.current_spotlight_dim_alpha.clamp(0.15, 0.85);
            elem.spotlight_ellipse = ov.preferences.current_spotlight_ellipse;
            elem.spotlight_border = ov.preferences.current_spotlight_border;
            elem.corner_radius = ov.preferences.current_element_corner_radius.clamp(0.0, 48.0);
        }
        MarkupTool::Magnifier => {
            elem.magnifier_scale = ov.preferences.dynamic_magnifier_scale.clamp(1.5, 8.0);
            elem.magnifier_radius = ov.preferences.dynamic_magnifier_radius.clamp(24, 240);
            elem.magnifier_callout_mode = ov.preferences.magnifier_callout_mode;
            elem.magnifier_callout_style = ov.preferences.current_magnifier_callout_style;
            elem.magnifier_show_badge = ov.preferences.magnifier_show_badge;
            elem.color = ov.preferences.current_magnifier_color;
        }
        MarkupTool::Number => {
            elem.thickness = ov.preferences.current_stroke_width.clamp(1, 32) as f32;
            elem.number_size_scale = ov.preferences.current_number_size_scale.clamp(0.6, 2.5);
            elem.number_shape = ov.preferences.current_number_shape;
            elem.number_format = ov.preferences.current_number_format;
            elem.hide_number_label = ov.preferences.current_number_hide_label;
            elem.fill = ov.preferences.current_fill_mode;
        }
        MarkupTool::Arrow | MarkupTool::CurvedArrow => {
            elem.thickness = ov.preferences.current_stroke_width.clamp(1, 48) as f32;
            elem.arrow_style = ov.preferences.current_arrow_style;
            elem.arrow_shadow = ov.preferences.current_arrow_shadow;
            elem.arrow_outline_width = ov.preferences.current_arrow_outline_width.clamp(0, 12) as f32;
            elem.arrow_outline_color = ov.preferences.current_arrow_outline_color;
            elem.line_style = ov.preferences.current_line_style;
            elem.smooth_curve = ov.preferences.current_smooth_curve;
        }
        _ => {
            elem.thickness = ov.preferences.current_stroke_width.clamp(1, 48) as f32;
            elem.line_style = ov.preferences.current_line_style;
            elem.fill = ov.preferences.current_fill_mode;
            elem.shape_border_enabled = ov.preferences.current_shape_border_enabled;
            elem.shape_fill_color = ov.preferences.current_shape_fill_color;
            elem.corner_radius = ov.preferences.current_element_corner_radius.clamp(0.0, 48.0);
            elem.smooth_curve = ov.preferences.current_smooth_curve;
            elem.text_markup_mode = ov.preferences.current_text_markup_mode;
        }
    }
    if silent {
        ov.document.update_element_silent(eid, elem);
    } else {
        ov.document.update_element(eid, elem);
    }
}

pub(super) fn hit_test_markup_elements(
    elements: &[MarkupElement],
    pt: PointI,
    tol: i32,
) -> Option<(u64, SelectionHandle)> {
    hit_test_elements(elements, pt, tol).map(|hit| (hit.element_id, hit.handle))
}

/// `#464` 非模态贴图二次标注：当绘制或拖动标注图元越出当前选区边界时自动向外扩展透明外扩画布。
pub(super) fn expand_modeless_selection_for_element(
    ov: &mut CaptureOverlayMultiMonitor,
    elem: &MarkupElement,
) {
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
        ov.locked_toolbar_anchor = None;
    }
}

fn apply_element_handle_delta(
    orig: &MarkupElement,
    handle: SelectionHandle,
    dx: i32,
    dy: i32,
) -> MarkupElement {
    apply_element_drag_handle(orig, handle, dx, dy)
}

/// 路由左键按下事件。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MouseDownOutcome {
    Handled,
    InvokeCommand(ToolbarCommand),
    InvokeCommandWithAnchor {
        cmd: ToolbarCommand,
        anchor: t3k_graphics::RectF,
        from_primary: bool,
    },
    OpenCustomColor(t3k_capture_markup::StylePopoverType),
    CloseWithCommit,
    #[allow(dead_code)]
    CloseWithCancel,
}

pub fn handle_left_button_down(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
) -> MouseDownOutcome {
    let p = PointF::new(pt.0 as f32, pt.1 as f32);
    let mon = resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds);
    let ctrl = is_vk_down(VK_CONTROL.0);

    // 0. 若正处于 SizeHUD 原地尺寸行内输入态：点 W/H 输入框直接切焦点，点外部先提交尺寸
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

    // 0.5 录屏顶部三段模式选择舱命中（框选区域 / 选窗口 / 全屏）
    if ov.scene.mode == OverlayModeKind::RecordRegion && st.last_record_mode_dock.dock_rect.contains_point(p) {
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
            let mb = RectI::new(
                mon.bounds.left as i32,
                mon.bounds.top as i32,
                mon.bounds.right as i32,
                mon.bounds.bottom as i32,
            );
            set_selection_rect(ov, mb);
            ov.locked_toolbar_anchor = None;
            return MouseDownOutcome::Handled;
        }
        return MouseDownOutcome::Handled;
    }

    // 0.6 选区边缘 QR 快捷悬浮胶囊命中（多码切换 / 打开链接 / 复制内容）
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

    // 1. 优先拦截展开中的 9 分支二级 Popover（点外部另一工具按钮自动透传执行，不再吞第一次点击！）
    if ov.active_popup.is_open() {
        let anchor = if ov.popup_anchor_rect.is_valid() {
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
        };
        match handle_active_popup_click_ex(ov, pt, anchor, mon, ctrl) {
            PopupClickOutcome::Consumed => return MouseDownOutcome::Handled,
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
            PopupClickOutcome::NotOpen | PopupClickOutcome::DismissedAndPassthrough => {
                // 透传继续命中下方工具栏按钮或画布
            }
        }
    }

    // 2. SizeHUD 点击（尺寸本体 -> SizeMenuPopup；比例胶囊 -> AspectRatioPopup）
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

    // 4. 工具栏按钮命中（主栏 + 二级属性栏 + 选区侧边 4 颗圆钮；支持按住 Alt 栏内直拖）
    if let Some((_idx, btn)) = hit_test_toolbar_button(&st.last_toolbar_layout, pt) {
        let is_side = matches!(
            btn.custom_id,
            "side_corner_radius" | "side_aspect_ratio" | "side_invert_sel" | "side_reset_sel"
        );
        if is_vk_down(VK_MENU.0)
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
        // Press-then-Release：记录按压视觉下沉并在松手仍在按钮热区时触发，杜绝误触与穿透
        st.pressed_toolbar_cmd = Some((btn.command, btn.rect, !btn.is_secondary && !is_side));
        return MouseDownOutcome::Handled;
    }

    // 4.5 工具栏玻璃底板缝隙拦截（彻底修复 @verifier #18 #1：手滑点在按钮间隙绝不清空选区！）
    if is_point_on_any_toolbar_chrome(&st.last_toolbar_layout, pt) {
        return MouseDownOutcome::Handled;
    }

    // 5. 选区内已有图元命中（选中/拖动/手柄缩放）或选区控制柄拉伸
    if let Some(sel) = current_selection_rect(ov) {
        let hit_rad = (8.0 * mon.dpi_scale.clamp(1.0, 4.0)).round() as i32;
        let area = hit_test_selection_area(sel, pt, hit_rad);

        if area != HitArea::None && area != HitArea::Body {
            st.resizing_handle = area;
            st.resize_start_rect = sel;
            st.drag_origin = pt;
            ov.scene.dragging = true;
            ov.locked_toolbar_anchor = None;
            return MouseDownOutcome::Handled;
        }

        // 若已选中某激活图元，允许点击其伸出选区边界的端点/角点控制柄
        if !matches!(
            ov.active_tool,
            Some(MarkupTool::Eraser | MarkupTool::TextReplace)
        ) && let Some(sel_id) = ov.selected_element_id
            && let Some(sel_elem) = ov.document.elements().iter().find(|e| e.id == sel_id).cloned()
            && let Some(ehandle) =
                hit_test_element(&sel_elem, PointI::new(pt.0, pt.1), hit_rad, true)
            && (area == HitArea::Body || ehandle != SelectionHandle::Body)
        {
            ov.inline_text_edit = None;
            st.dragging_element_id = Some(sel_id);
            st.dragging_element_handle = Some(ehandle);
            st.dragging_element_snapshot = Some(sel_elem);
            st.drag_origin = pt;
            return MouseDownOutcome::Handled;
        }

        if area == HitArea::Body {
            // 若正处于内联文本编辑态且点击非该文本框空白区 -> 先优雅提交退出编辑，不连建第二个文本框！
            if let Some(inline) = ov.inline_text_edit.clone() {
                let hit_same = ov
                    .document
                    .elements()
                    .iter()
                    .find(|e| e.id == inline.element_id)
                    .is_some_and(|e| {
                        hit_test_element(e, PointI::new(pt.0, pt.1), hit_rad, true).is_some()
                    });
                if !hit_same {
                    ov.inline_text_edit = None;
                    let is_empty = ov
                        .document
                        .elements()
                        .iter()
                        .find(|e| e.id == inline.element_id)
                        .is_some_and(|e| e.text.trim().is_empty());
                    if is_empty {
                        ov.document.remove_element(inline.element_id);
                        if ov.selected_element_id == Some(inline.element_id) {
                            ov.selected_element_id = None;
                        }
                    }
                    return MouseDownOutcome::Handled;
                }
            }

            // 若点击已有矢量图元手柄或命中非擦除/改字态已有图元 -> 即使当前工具已激活也立即选中并进入移动/端点拖拽
            if !matches!(
                ov.active_tool,
                Some(MarkupTool::Eraser | MarkupTool::TextReplace)
            ) && st.multi_point_vertices.is_empty()
                && let Some((eid, ehandle)) = hit_test_markup_elements(
                    ov.document.elements(),
                    PointI::new(pt.0, pt.1),
                    hit_rad,
                )
            {
                ov.inline_text_edit = None;
                ov.selected_element_id = Some(eid);
                let snap = ov.document.elements().iter().find(|e| e.id == eid).cloned();
                if let Some(ref el) = snap {
                    sync_preferences_from_element(ov, el);
                }
                st.dragging_element_id = Some(eid);
                st.dragging_element_handle = Some(ehandle);
                st.dragging_element_snapshot = snap;
                st.drag_origin = pt;
                return MouseDownOutcome::Handled;
            }

            if let Some(tool) = ov.active_tool {
                if tool == MarkupTool::TextReplace {
                    ov.inline_text_edit = None;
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
                    ov.inline_text_edit = None;
                    st.drawing_markup = true;
                    st.drag_origin = pt;
                    st.current_pt = pt;
                    let erase_tol = ov.preferences.eraser_radius.clamp(6, 64);
                    if let Some((eid, _)) = hit_test_markup_elements(
                        ov.document.elements(),
                        PointI::new(pt.0, pt.1),
                        erase_tol,
                    ) {
                        ov.document.remove_element(eid);
                    }
                    return MouseDownOutcome::Handled;
                }
                if matches!(tool, MarkupTool::Text | MarkupTool::CurvedText) {
                    let eff = if ov.preferences.current_curved_text_mode {
                        MarkupTool::CurvedText
                    } else {
                        tool
                    };
                    let mut txt_el = MarkupElement::new(0, eff);
                    txt_el.start_pt = PointI::new(pt.0, pt.1);
                    txt_el.end_pt = PointI::new(pt.0 + 180, pt.1 + 36);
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

                // 直线/折线工具若已在多点折线态，继续追加顶点
                if matches!(tool, MarkupTool::Line | MarkupTool::DashedLine)
                    && !st.multi_point_vertices.is_empty()
                {
                    st.multi_point_vertices.push(PointI::new(pt.0, pt.1));
                    st.current_pt = pt;
                    return MouseDownOutcome::Handled;
                }

                ov.inline_text_edit = None;
                ov.selected_element_id = None;
                st.drawing_markup = true;
                st.drag_origin = pt;
                st.current_pt = pt;
                st.pen_points.clear();
                st.pen_points.push(PointI::new(pt.0, pt.1));
                return MouseDownOutcome::Handled;
            }

            // 未激活标注工具时拖动选区主体整体平移
            st.resizing_handle = HitArea::Body;
            st.resize_start_rect = sel;
            st.drag_origin = pt;
            ov.scene.dragging = true;
            ov.locked_toolbar_anchor = None;
            return MouseDownOutcome::Handled;
        }

        // 1:1 对照 main:CaptureInputMouse.cpp：已有选区时，在选区外部左键点击绝不清空现有选区！
        // （仅退出文本编辑与取消选中图元；如需重拉选区请按右键重置选区）
        ov.inline_text_edit = None;
        ov.selected_element_id = None;
        return MouseDownOutcome::Handled;
    }

    // 6. 无选区态 -> 开启新选区框选拖拽
    ov.inline_text_edit = None;
    ov.selected_element_id = None;
    ov.locked_toolbar_anchor = None;
    ov.scene.drag_start = pt;
    ov.scene.drag_end = pt;
    ov.selector.selection = None;
    ov.scene.lifecycle = OverlayLifecycleState::Selecting;
    ov.scene.dragging = true;
    st.dragging_select = true;
    st.drag_origin = pt;
    st.current_pt = pt;
    MouseDownOutcome::Handled
}

/// 判断当前是否处于任意左键交互拖拽态（用于 `WM_LBUTTONDOWN` 申请 `SetCapture` 及 `WM_MOUSEMOVE` 自愈守卫）。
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
}

/// 处理 `WM_CAPTURECHANGED` / `WM_CANCELMODE`：安全收敛或复位全部拖拽态，杜绝放大镜永久残留与工具栏失踪。
pub fn cancel_or_finalize_capture_loss(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
) -> bool {
    let was_active = is_pointer_drag_active(st) || ov.scene.dragging || ov.scene.is_dragging_toolbar;
    if !was_active {
        return false;
    }
    if st.dragging_select || st.drawing_markup || st.dragging_element_id.is_some() {
        let cur = st.current_pt;
        let _ = handle_left_button_up(ov, st, cur);
    } else if st.resizing_handle != HitArea::None {
        st.resizing_handle = HitArea::None;
        ov.scene.dragging = false;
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
    ov.scene.dragging = false;
    ov.scene.is_dragging_toolbar = false;
    true
}

/// 带左键实时按压标志的鼠标移动入口：若左键已松开却遗漏 `WM_LBUTTONUP`，自动自愈收口退出拖拽态并显露工具栏。
pub fn handle_mouse_move_with_buttons(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
    lbutton_down: bool,
) -> (HoverMenuDecision, bool) {
    let stuck_drag = !lbutton_down
        && (st.dragging_select
            || st.resizing_handle != HitArea::None
            || st.dragging_toolbar
            || st.dragging_slider.is_some()
            || st.drawing_markup
            || st.dragging_element_id.is_some());
    if stuck_drag {
        st.current_pt = pt;
        ov.cursor_pos = pt;
        ov.scene.current_cursor = pt;
        let _ = handle_left_button_up(ov, st, pt);
        return (HoverMenuDecision::NoChange, true);
    }
    (handle_mouse_move(ov, st, pt), false)
}

/// 路由鼠标移动事件，返回悬停菜单状态机的最新决策（由消息循环设置/取消 `WM_TIMER` 或瞬切菜单）。
pub fn handle_mouse_move(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
) -> HoverMenuDecision {
    let prev_pt = st.current_pt;
    st.current_pt = pt;
    ov.cursor_pos = pt;
    ov.scene.current_cursor = pt;
    let mon = resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds);
    let scale = mon.dpi_scale.clamp(1.0, 5.0);

    // 0. 滑块连续跟手拖拽
    if let Some(drag) = st.dragging_slider {
        handle_active_popup_slider_drag(ov, drag, pt.0 as f32);
        return HoverMenuDecision::NoChange;
    }

    if st.alt_inline_drag.active {
        st.alt_inline_drag.cur_pt = pt;
        let bar = st.last_toolbar_layout.primary_rect.expand(18.0, 18.0);
        st.alt_inline_drag.dragged_outside =
            !bar.contains_point(PointF::new(pt.0 as f32, pt.1 as f32));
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
        // #464 非模态贴图编辑拖动主体时，必须同步平移原贴图底图坐标与全部标注图元，避免底图滞留撕裂！
        if ov.scene.modeless_pin_edit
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
                ov.document.translate_all(step_dx, step_dy);
            }
        }
        ov.locked_toolbar_anchor = None;
        return HoverMenuDecision::NoChange;
    }

    if let (Some(eid), Some(snap)) = (st.dragging_element_id, &st.dragging_element_snapshot) {
        let dx = pt.0 - st.drag_origin.0;
        let dy = pt.1 - st.drag_origin.1;
        let handle = st.dragging_element_handle.unwrap_or(SelectionHandle::Body);
        let updated = apply_element_handle_delta(snap, handle, dx, dy);
        if ov.scene.modeless_pin_edit {
            expand_modeless_selection_for_element(ov, &updated);
        }
        ov.document.update_element_silent(eid, updated);
        return HoverMenuDecision::NoChange;
    }

    if st.drawing_markup {
        if ov.active_tool == Some(MarkupTool::Eraser) {
            let erase_tol = ov.preferences.eraser_radius.clamp(6, 64);
            if let Some((eid, _)) =
                hit_test_markup_elements(ov.document.elements(), PointI::new(pt.0, pt.1), erase_tol)
            {
                ov.document.remove_element(eid);
            }
            return HoverMenuDecision::NoChange;
        }
        st.pen_points.push(PointI::new(pt.0, pt.1));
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

    // 悬停更新下拉级联子菜单与美化外壳实时预览
    if ov.active_popup.is_open() {
        let anchor = if ov.popup_anchor_rect.is_valid() {
            ov.popup_anchor_rect
        } else {
            st.last_toolbar_layout.secondary_rect
        };
        let _ = handle_active_popup_hover(ov, pt, anchor, mon);
    }

    // 悬停菜单状态机（95ms 自动展开 / 0ms 跨菜单瞬切 / 安全桥接走廊 / 180ms 优雅收起）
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
            let anchor = if ov.popup_anchor_rect.is_valid() {
                ov.popup_anchor_rect
            } else {
                st.last_toolbar_layout.secondary_rect
            };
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

    // 悬停态：若未选区 -> 智能元素探测；若已选区 -> 更新 8 向手柄悬停高亮及 TextReplace 悬停行
    if let Some(sel) = current_selection_rect(ov) {
        let rad = (8.0 * scale).round() as i32;
        ov.hovered_handle = hit_test_selection_area(sel, pt, rad);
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
        probe_window_elements_at_cursor(ov, st, pt, scale);
    }

    hover_decision
}

/// 路由左键松开事件（返回 Press-then-Release 工具栏按压松手后应执行的命令）。
pub fn handle_left_button_up(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
) -> MouseDownOutcome {
    if st.dragging_slider.take().is_some() {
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
        if drag.dragged_outside {
            ov.toolbar_hidden = toggle_toolbar_hidden(&ov.toolbar_hidden, &drag.tool_id);
            save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            let i18n = OverlayI18n::global();
            ov.loupe_toast_text = i18n.tr("隐藏此按钮", "Hide this button");
            ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
        } else if let Some((_, target_btn)) = hit_test_toolbar_button(&st.last_toolbar_layout, pt)
            && !target_btn.is_secondary
        {
            // 修复 @verifier #18 #3：将可见按钮 custom_id 映射回完整 toolbar_order 的精确索引，杜绝隐藏项导致的索引错位！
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
        ov.scene.dragging = false;
        ov.locked_toolbar_anchor = None;
        return MouseDownOutcome::Handled;
    }

    if let Some(eid) = st.dragging_element_id.take() {
        if let Some(before) = st.dragging_element_snapshot.take()
            && let Some(after) = ov.document.elements().iter().find(|e| e.id == eid).cloned()
        {
            ov.document.commit_element_update(eid, before, after);
        }
        st.dragging_element_handle = None;
        return MouseDownOutcome::Handled;
    }

    if st.drawing_markup {
        st.drawing_markup = false;
        let tool = ov.active_tool.unwrap_or(MarkupTool::Rectangle);
        if tool == MarkupTool::Eraser || tool == MarkupTool::TextReplace {
            st.pen_points.clear();
            return MouseDownOutcome::Handled;
        }

        // 直线工具轻点（拖动距离 < 6px）自动转入多点折线 / 平滑曲线连续落点模式
        let drag_dist = ((pt.0 - st.drag_origin.0) as f32).hypot((pt.1 - st.drag_origin.1) as f32);
        if matches!(tool, MarkupTool::Line | MarkupTool::DashedLine) && drag_dist < 6.0 {
            st.pen_points.clear();
            st.multi_point_vertices.push(PointI::new(pt.0, pt.1));
            return MouseDownOutcome::Handled;
        }

        let shift = is_vk_down(VK_SHIFT.0);
        let pen_pts = std::mem::take(&mut st.pen_points);
        if let Some(elem) = build_element_from_drag(
            ov,
            tool,
            st.drag_origin,
            pt,
            &pen_pts,
            shift,
            false,
        ) {
            if ov.scene.modeless_pin_edit {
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
        let x0 = st.drag_origin.0.min(pt.0);
        let y0 = st.drag_origin.1.min(pt.1);
        let w = (st.drag_origin.0 - pt.0).abs();
        let h = (st.drag_origin.1 - pt.1).abs();
        if w >= 8 && h >= 8 {
            set_selection_rect(ov, RectI::new(x0, y0, x0 + w, y0 + h));
            ov.locked_toolbar_anchor = None;
        } else if let Some(sr) = ov.hovered_snap_rect {
            set_selection_rect(ov, sr);
            ov.locked_toolbar_anchor = None;
        }
    }
    MouseDownOutcome::Handled
}

/// 路由滚轮事件（未选区层级穿透 / 长下拉滚动 / 色板循环 / 选中图元或激活工具参数微调 / Ctrl+滚轮圆角）。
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
    let dir_up = delta > 0;
    let step = if dir_up { 1 } else { -1 };
    let i18n = OverlayI18n::global();

    // 1. 未建立选区时逐层穿透窗口/控件层级
    if current_selection_rect(ov).is_none() && !ov.element_candidates.is_empty() {
        let max_idx = ov.element_candidates.len().saturating_sub(1);
        if dir_up {
            ov.snap_hierarchy_depth = (ov.snap_hierarchy_depth + 1).min(max_idx);
        } else {
            ov.snap_hierarchy_depth = ov.snap_hierarchy_depth.saturating_sub(1);
        }
        ov.hovered_snap_rect = Some(ov.element_candidates[ov.snap_hierarchy_depth].rect);
        let total = ov.element_candidates.len();
        ov.hierarchy_badge_text = format!(
            "{} {}/{}",
            i18n.tr("窗口层级", "Window Layer"),
            ov.snap_hierarchy_depth + 1,
            total
        );
        ov.hierarchy_badge_until_ms = now_epoch_ms() + 1800;
        return;
    }

    // 2. 弹窗滚轮拦截：字体长下拉列表支持滚动，其余 SliderPopup / DropdownMenu 拦截滚轮防穿透改画布
    match ov.active_popup {
        ActiveCapturePopup::DropdownMenu(dd)
            if dd.kind == t3k_capture_markup::DropdownType::TextFontFamily =>
        {
            let max_off = DROPDOWN_FONT_FAMILIES
                .len()
                .saturating_sub(DROPDOWN_FONT_VISIBLE_ROWS);
            ov.dropdown_scroll_offset = if dir_up {
                ov.dropdown_scroll_offset.saturating_sub(1)
            } else {
                (ov.dropdown_scroll_offset + 1).min(max_off)
            };
            return;
        }
        ActiveCapturePopup::SliderPopup(_) | ActiveCapturePopup::DropdownMenu(_) => {
            return;
        }
        _ => {}
    }

    // 3. 悬停在工具栏色板按钮上时循环切换预设色
    if let Some((_, btn)) = hit_test_toolbar_button(&st.last_toolbar_layout, pt)
        && (btn.is_palette_indicator
            || matches!(
                btn.command,
                ToolbarCommand::SelectColor(_) | ToolbarCommand::ChooseCustomColor
            ))
    {
        let cur = ov.preferences.current_color;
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
        ov.preferences.current_color = next_col;
        ov.preferences.commit_active_to_slots();
        sync_selected_element_from_preferences(ov);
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

    // 4. 选中图元（优先）或当前激活工具的参数调节
    let selected_tool = ov
        .selected_element_id
        .and_then(|eid| ov.document.elements().iter().find(|e| e.id == eid).map(|e| e.tool));
    let effective_tool = selected_tool.or(ov.active_tool);

    if let Some(tool) = effective_tool {
        let toast = match tool {
            MarkupTool::Arrow | MarkupTool::CurvedArrow => {
                if ctrl || shift {
                    let w = (ov.preferences.current_arrow_outline_width + step).clamp(0, 12);
                    ov.preferences.current_arrow_outline_width = w;
                    format!("{}: {w} px", i18n.tr("箭头描边粗细", "Arrow Outline"))
                } else {
                    let w = (ov.preferences.current_stroke_width + step).clamp(1, 32);
                    ov.preferences.current_stroke_width = w;
                    format!("{}: {w} px", i18n.tr("线条粗细", "Stroke Width"))
                }
            }
            MarkupTool::Rectangle | MarkupTool::RoundedRectangle | MarkupTool::Ellipse => {
                if ctrl {
                    let r = (ov.preferences.current_element_corner_radius + step as f32 * 2.0)
                        .clamp(0.0, 48.0);
                    ov.preferences.current_element_corner_radius = r;
                    format!("{}: {} px", i18n.tr("圆角半径", "Corner Radius"), r.round() as i32)
                } else {
                    let w = (ov.preferences.current_stroke_width + step).clamp(1, 32);
                    ov.preferences.current_stroke_width = w;
                    ov.preferences.current_shape_border_width = w;
                    format!("{}: {w} px", i18n.tr("边框粗细", "Border Width"))
                }
            }
            MarkupTool::Text | MarkupTool::CurvedText => {
                if ctrl {
                    let o = (ov.preferences.current_outline_width + step).clamp(0, 12);
                    ov.preferences.current_outline_width = o;
                    format!("{}: {o} px", i18n.tr("文字描边粗细", "Text Outline"))
                } else {
                    let sz = (ov.preferences.current_stroke_width + step * 2).clamp(10, 144);
                    ov.preferences.current_stroke_width = sz;
                    format!("{}: {sz} px", i18n.tr("字体大小", "Font Size"))
                }
            }
            MarkupTool::Number => {
                if ctrl && ov.selected_element_id.is_none() {
                    let next = (ov.document.peek_next_number() + step).max(1);
                    ov.document.set_next_number(next);
                    format!("{}: {next}", i18n.tr("当前序号", "Step"))
                } else {
                    let s = ((ov.preferences.current_number_size_scale + step as f32 * 0.1) * 10.0)
                        .round()
                        / 10.0;
                    let s = s.clamp(0.6, 2.5);
                    ov.preferences.current_number_size_scale = s;
                    format!("{}: {:.1}x", i18n.tr("序号比例", "Badge Scale"), s)
                }
            }
            MarkupTool::Magnifier => {
                if ctrl || shift {
                    let r = (ov.preferences.dynamic_magnifier_radius + step * 6).clamp(24, 240);
                    ov.preferences.dynamic_magnifier_radius = r;
                    format!("{}: {r} px", i18n.tr("放大镜半径", "Magnifier Radius"))
                } else {
                    let s = ((ov.preferences.dynamic_magnifier_scale + step as f32 * 0.5) * 10.0)
                        .round()
                        / 10.0;
                    let s = s.clamp(1.5, 8.0);
                    ov.preferences.dynamic_magnifier_scale = s;
                    format!("{}: {:.1}x", i18n.tr("放大倍率", "Magnifier"), s)
                }
            }
            MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint => {
                if ov.preferences.effect_freehand_mode
                    && (shift || tool == MarkupTool::Inpaint)
                {
                    let bw = (ov.preferences.effect_brush_width + step * 4).clamp(8, 96);
                    ov.preferences.effect_brush_width = bw;
                    format!("{}: {bw} px", i18n.tr("涂抹笔刷", "Brush Width"))
                } else {
                    let sz = (ov.preferences.current_stroke_width + step * 2).clamp(2, 48);
                    ov.preferences.current_stroke_width = sz;
                    if tool == MarkupTool::Blur {
                        format!("{}: {sz}", i18n.tr("模糊强度", "Blur Strength"))
                    } else {
                        format!("{}: {sz} px", i18n.tr("马赛克大小", "Mosaic Size"))
                    }
                }
            }
            MarkupTool::Eraser => {
                let r = (ov.preferences.eraser_radius + step * 2).clamp(6, 64);
                ov.preferences.eraser_radius = r;
                ov.preferences.current_stroke_width = r;
                format!("{}: {r} px", i18n.tr("橡皮擦半径", "Eraser Radius"))
            }
            MarkupTool::Spotlight => {
                if ctrl {
                    let r = (ov.preferences.current_element_corner_radius + step as f32 * 2.0)
                        .clamp(0.0, 48.0);
                    ov.preferences.current_element_corner_radius = r;
                    format!("{}: {} px", i18n.tr("圆角半径", "Corner Radius"), r.round() as i32)
                } else {
                    let a = (ov.preferences.current_spotlight_dim_alpha + step as f32 * 0.05)
                        .clamp(0.15, 0.85);
                    ov.preferences.current_spotlight_dim_alpha = a;
                    format!("{}: {}%", i18n.tr("聚光灯暗度", "Spotlight Dim"), (a * 100.0).round() as i32)
                }
            }
            _ => {
                let w = (ov.preferences.current_stroke_width + step).clamp(1, 48);
                ov.preferences.current_stroke_width = w;
                format!("{}: {w} px", i18n.tr("线条粗细", "Stroke Width"))
            }
        };
        ov.preferences.commit_active_to_slots();
        sync_selected_element_from_preferences_silent(ov);
        ov.loupe_toast_text = toast;
        ov.loupe_toast_until_ms = now_epoch_ms() + 950;
        return;
    }

    // 5. 美化外壳开启时 `Ctrl + 滚轮` 调节外壳圆角；否则调节选区圆角半径
    if ctrl && current_selection_rect(ov).is_some() {
        if ov.beauty_shell.enabled {
            let r = (ov.beauty_shell.corner_radius + step as f32 * 2.0).clamp(0.0, 48.0);
            ov.beauty_shell.corner_radius = r;
            ov.loupe_toast_text =
                format!("{}: {} px", i18n.tr("美化圆角", "Beauty Radius"), r.round() as i32);
        } else {
            let r = (ov.scene.corner_radius + step as f32 * 2.0).clamp(0.0, 48.0);
            ov.scene.corner_radius = r;
            ov.loupe_toast_text =
                format!("{}: {} px", i18n.tr("选区圆角", "Corner Radius"), r.round() as i32);
        }
        ov.loupe_toast_until_ms = now_epoch_ms() + 950;
    }
}

/// 兼容旧签名滚轮入口（默认读取当前指针坐标与修饰键状态）。
pub fn handle_mouse_wheel(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    delta: i16,
) {
    let ctrl = is_vk_down(VK_CONTROL.0);
    let shift = is_vk_down(VK_SHIFT.0);
    handle_mouse_wheel_with_mods(ov, st, delta, ov.cursor_pos, ctrl, shift);
}

/// 键盘处理结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyOutcome {
    Ignored,
    Redraw,
    InvokeCommand(usize),
    CloseOverlay,
    ToggleHintExpand,
}

/// 路由 `WM_KEYDOWN` / `WM_SYSKEYDOWN`（含 `SizeInlineEdit`、内联文本、`Esc` 优先级、完整字母/数字快捷键）。
pub fn handle_key_down(ov: &mut CaptureOverlayMultiMonitor, vk: u16) -> KeyOutcome {
    let ctrl = is_vk_down(VK_CONTROL.0);
    let shift = is_vk_down(VK_SHIFT.0);

    // 0. SizeHUD 原地精确尺寸输入独占键盘
    if ov.size_inline_edit.active {
        match vk {
            x if x == VK_ESCAPE.0 => {
                ov.size_inline_edit.reset();
                return KeyOutcome::Redraw;
            }
            x if x == VK_RETURN.0 => {
                commit_size_inline_edit(ov);
                return KeyOutcome::Redraw;
            }
            x if x == VK_TAB.0 => {
                ov.size_inline_edit.editing_height = !ov.size_inline_edit.editing_height;
                ov.size_inline_edit.replace_on_first_digit = true;
                return KeyOutcome::Redraw;
            }
            x if x == VK_LEFT.0 => {
                ov.size_inline_edit.editing_height = false;
                ov.size_inline_edit.replace_on_first_digit = false;
                return KeyOutcome::Redraw;
            }
            x if x == VK_RIGHT.0 => {
                ov.size_inline_edit.editing_height = true;
                ov.size_inline_edit.replace_on_first_digit = false;
                return KeyOutcome::Redraw;
            }
            x if x == VK_BACK.0 => {
                let buf = if ov.size_inline_edit.editing_height {
                    &mut ov.size_inline_edit.height_buf
                } else {
                    &mut ov.size_inline_edit.width_buf
                };
                ov.size_inline_edit.replace_on_first_digit = false;
                if buf.pop().is_none() && ov.size_inline_edit.editing_height {
                    ov.size_inline_edit.editing_height = false;
                }
                return KeyOutcome::Redraw;
            }
            _ => return KeyOutcome::Redraw,
        }
    }

    // 1. 内联文本编辑态绝对独占键盘，严禁穿透触发全局/截图快捷键或删除整图元
    if let Some(inline) = ov.inline_text_edit.clone() {
        if vk == VK_ESCAPE.0 {
            ov.inline_text_edit = None;
            return KeyOutcome::Redraw;
        }
        if vk == VK_RETURN.0 {
            if ctrl {
                ov.inline_text_edit = None;
                return KeyOutcome::Redraw;
            }
            if let Some(mut elem) = ov
                .document
                .elements()
                .iter()
                .find(|e| e.id == inline.element_id)
                .cloned()
            {
                let mut chars: Vec<char> = elem.text.chars().collect();
                let pos = inline.caret_pos.min(chars.len());
                chars.insert(pos, '\n');
                elem.text = chars.into_iter().collect();
                ov.document.update_element(inline.element_id, elem);
                if let Some(ref mut st) = ov.inline_text_edit {
                    st.caret_pos = pos + 1;
                }
            }
            return KeyOutcome::Redraw;
        }
        if vk == VK_BACK.0 {
            if let Some(mut elem) = ov
                .document
                .elements()
                .iter()
                .find(|e| e.id == inline.element_id)
                .cloned()
            {
                let mut chars: Vec<char> = elem.text.chars().collect();
                let pos = inline.caret_pos.min(chars.len());
                if pos > 0 {
                    chars.remove(pos - 1);
                    elem.text = chars.into_iter().collect();
                    ov.document.update_element(inline.element_id, elem);
                    if let Some(ref mut st) = ov.inline_text_edit {
                        st.caret_pos = pos - 1;
                    }
                }
            }
            return KeyOutcome::Redraw;
        }
        if vk == VK_DELETE.0 {
            if let Some(mut elem) = ov
                .document
                .elements()
                .iter()
                .find(|e| e.id == inline.element_id)
                .cloned()
            {
                let mut chars: Vec<char> = elem.text.chars().collect();
                let pos = inline.caret_pos.min(chars.len());
                if pos < chars.len() {
                    chars.remove(pos);
                    elem.text = chars.into_iter().collect();
                    ov.document.update_element(inline.element_id, elem);
                }
            }
            return KeyOutcome::Redraw;
        }
        if vk == VK_LEFT.0 || vk == VK_RIGHT.0 || vk == VK_HOME.0 || vk == VK_END.0 {
            let total_chars = ov
                .document
                .elements()
                .iter()
                .find(|e| e.id == inline.element_id)
                .map(|e| e.text.chars().count())
                .unwrap_or(0);
            if let Some(ref mut st) = ov.inline_text_edit {
                let pos = st.caret_pos.min(total_chars);
                st.caret_pos = match vk {
                    x if x == VK_LEFT.0 => pos.saturating_sub(1),
                    x if x == VK_RIGHT.0 => (pos + 1).min(total_chars),
                    x if x == VK_HOME.0 => 0,
                    _ => total_chars,
                };
            }
            return KeyOutcome::Redraw;
        }
        if ctrl && (vk == b'Z' as u16 || vk == b'Y' as u16) {
            if vk == b'Z' as u16 && !shift {
                ov.undo_annotation();
            } else {
                ov.redo_annotation();
            }
            return KeyOutcome::Redraw;
        }
        return KeyOutcome::Redraw;
    }

    // 1.5 原位改字草稿编辑态独占键盘
    if ov.active_tool == Some(MarkupTool::TextReplace)
        && let Some(active_idx) = ov.text_replace_session.as_ref().and_then(|s| s.active_index)
    {
        if vk == VK_ESCAPE.0 {
            if let Some(ref mut sess) = ov.text_replace_session {
                sess.active_index = None;
                sess.editing_rect = None;
                sess.draft_text.clear();
            }
            return KeyOutcome::Redraw;
        }
        if vk == VK_BACK.0 {
            if let Some(ref mut sess) = ov.text_replace_session {
                sess.draft_text.pop();
            }
            return KeyOutcome::Redraw;
        }
        if vk == VK_RETURN.0 {
            let (box_item, draft) = match ov.text_replace_session.as_ref() {
                Some(s) if active_idx < s.line_boxes.len() => {
                    (s.line_boxes[active_idx].clone(), s.draft_text.clone())
                }
                _ => return KeyOutcome::Redraw,
            };
            let origin = ov
                .modeless_base_rect
                .map(|r| (r.left, r.top))
                .unwrap_or((ov.virtual_bounds.left, ov.virtual_bounds.top));
            let box_local = OcrLineBox {
                rect: RectI::new(
                    box_item.rect.left - origin.0,
                    box_item.rect.top - origin.1,
                    box_item.rect.right - origin.0,
                    box_item.rect.bottom - origin.1,
                ),
                text: box_item.text.clone(),
                char_boxes: box_item
                    .char_boxes
                    .iter()
                    .map(|c| {
                        RectI::new(
                            c.left - origin.0,
                            c.top - origin.1,
                            c.right - origin.0,
                            c.bottom - origin.1,
                        )
                    })
                    .collect(),
                detected_lang: box_item.detected_lang.clone(),
            };
            if let Some(canvas) = ov.frozen_canvas.clone() {
                match run_text_replace_apply(canvas.as_ref(), &box_local, &draft, TextReplaceBgMode::Auto) {
                    Ok((mut elem, updated_canvas)) => {
                        elem.translate(origin.0, origin.1);
                        ov.frozen_canvas = Some(std::sync::Arc::new(updated_canvas));
                        ov.push_annotation(elem);
                        if let Some(ref mut sess) = ov.text_replace_session {
                            if active_idx < sess.line_boxes.len() {
                                sess.line_boxes[active_idx].text = draft;
                            }
                            sess.active_index = None;
                            sess.editing_rect = None;
                            sess.draft_text.clear();
                            sess.last_error = None;
                        }
                    }
                    Err(err) => {
                        if let Some(ref mut sess) = ov.text_replace_session {
                            sess.last_error = Some(err);
                        }
                    }
                }
            }
            return KeyOutcome::Redraw;
        }
        return KeyOutcome::Redraw;
    }

    if vk == VK_ESCAPE.0 {
        if ov.active_popup.is_open() {
            ov.close_all_popups(true);
            return KeyOutcome::Redraw;
        }
        if ov.selected_element_id.is_some() || ov.active_tool.is_some() {
            ov.deactivate_markup_tool();
            return KeyOutcome::Redraw;
        }
        return KeyOutcome::CloseOverlay;
    }

    if vk == VK_RETURN.0 {
        let cmd_id = match (ov.selector.role, ov.scene.mode) {
            (SelectorClientRole::Ocr, _) => 17,
            (SelectorClientRole::Recording, _) | (_, OverlayModeKind::RecordRegion) => 12,
            (_, OverlayModeKind::LongImage) => 13,
            _ => 11,
        };
        return KeyOutcome::InvokeCommand(cmd_id);
    }

    if ctrl && (vk == b'Z' as u16) {
        if shift {
            ov.redo_annotation();
        } else {
            ov.undo_annotation();
        }
        return KeyOutcome::Redraw;
    }
    if ctrl && (vk == b'Y' as u16) {
        ov.redo_annotation();
        return KeyOutcome::Redraw;
    }
    if ctrl && (vk == b'C' as u16) && current_selection_rect(ov).is_some() {
        return KeyOutcome::InvokeCommand(25);
    }
    if ctrl && (vk == b'S' as u16) && current_selection_rect(ov).is_some() {
        return KeyOutcome::InvokeCommand(if shift { 24 } else { 27 });
    }
    if ctrl && (vk == b'A' as u16) {
        set_selection_rect(ov, ov.virtual_bounds);
        ov.locked_toolbar_anchor = None;
        return KeyOutcome::Redraw;
    }
    if vk == VK_DELETE.0 && ov.delete_selected_annotation() {
        return KeyOutcome::Redraw;
    }

    // 选区已建立时的核心单字母快捷键（1:1 对照 main:CaptureShortcutPolicy）
    if !ctrl && current_selection_rect(ov).is_some() && ov.scene.mode == OverlayModeKind::Screenshot {
        match vk {
            x if x == b'O' as u16 => return KeyOutcome::InvokeCommand(17),
            x if x == b'T' as u16 => return KeyOutcome::InvokeCommand(18),
            x if x == b'Q' as u16 => return KeyOutcome::InvokeCommand(31),
            x if x == b'P' as u16 => return KeyOutcome::InvokeCommand(12),
            x if x == b'L' as u16 => return KeyOutcome::InvokeCommand(13),
            x if x == b'B' as u16 => return KeyOutcome::InvokeCommand(20),
            _ => {}
        }
    }

    // `C` 复制放大镜像素色值并触发薄荷绿反馈
    if !ctrl && vk == b'C' as u16 {
        let px = sample_frozen_pixel_bgra(ov.frozen_canvas.as_deref(), ov.virtual_bounds, ov.cursor_pos);
        let (tag, val) = format_loupe_color_entry(px, ov.loupe_color_format);
        if copy_text_to_clipboard(&val) {
            let copied_prefix = OverlayI18n::global().tr("已复制", "Color Copied");
            ov.loupe_toast_text = format!("{copied_prefix} {tag}: {val}");
            ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
        }
        return KeyOutcome::Redraw;
    }

    // `Shift` 单按切换放大镜色值格式
    if vk == VK_SHIFT.0 && ov.active_tool.is_none() {
        ov.loupe_color_format = (ov.loupe_color_format + 1) % 8;
        return KeyOutcome::Redraw;
    }

    // `Tab` 穿透候选窗口层级
    if vk == VK_TAB.0 && current_selection_rect(ov).is_none() && !ov.element_candidates.is_empty() {
        ov.snap_hierarchy_depth = (ov.snap_hierarchy_depth + 1) % ov.element_candidates.len();
        ov.hovered_snap_rect = Some(ov.element_candidates[ov.snap_hierarchy_depth].rect);
        let total = ov.element_candidates.len();
        ov.hierarchy_badge_text = format!(
            "{} {}/{}",
            OverlayI18n::global().tr("窗口层级", "Window Layer"),
            ov.snap_hierarchy_depth + 1,
            total
        );
        ov.hierarchy_badge_until_ms = now_epoch_ms() + 1800;
        return KeyOutcome::Redraw;
    }

    // `?` (OEM_2) 展开/收起快捷键速查矩阵
    if vk == 0xBF {
        return KeyOutcome::ToggleHintExpand;
    }

    // `[` / `]` 调节选区圆角
    if vk == 0xDB || vk == 0xDD {
        let delta = if vk == 0xDD { 2.0 } else { -2.0 };
        ov.scene.corner_radius = (ov.scene.corner_radius + delta).clamp(0.0, 48.0);
        return KeyOutcome::Redraw;
    }

    // 方向键 / WASD 1px (Shift 10px) 微调选区或光标
    let step = if shift { 10 } else { 1 };
    let (dx, dy) = match vk {
        x if x == VK_LEFT.0 || (!ctrl && x == b'A' as u16) => (-step, 0),
        x if x == VK_RIGHT.0 || (!ctrl && x == b'D' as u16) => (step, 0),
        x if x == VK_UP.0 || (!ctrl && x == b'W' as u16) => (0, -step),
        x if x == VK_DOWN.0 || (!ctrl && x == b'S' as u16) => (0, step),
        _ => (0, 0),
    };
    if dx != 0 || dy != 0 {
        if let Some(sel) = current_selection_rect(ov) {
            let mut s = (sel.left, sel.top);
            let mut e = (sel.right, sel.bottom);
            pan_selection_endpoints_clamped(&mut s, &mut e, dx, dy, ov.virtual_bounds);
            set_selection_rect(ov, RectI::new(s.0, s.1, e.0, e.1));
        } else {
            let next_pt = t3k_capture_grab::clamp_point_to_bounds(
                (ov.cursor_pos.0 + dx, ov.cursor_pos.1 + dy),
                ov.virtual_bounds,
            );
            ov.cursor_pos = next_pt;
            unsafe {
                let _ = SetCursorPos(next_pt.0, next_pt.1);
            }
        }
        return KeyOutcome::Redraw;
    }

    if (0x31..=0x39).contains(&vk) && !ctrl {
        return KeyOutcome::InvokeCommand((vk - 0x30) as usize);
    }

    KeyOutcome::Ignored
}

/// 路由 `WM_CHAR` 字符输入至 SizeHUD 原地尺寸编辑框、内联文本编辑器或原位改字草稿框。
pub fn handle_char_input(ov: &mut CaptureOverlayMultiMonitor, ch_u32: u32) -> bool {
    let Some(ch) = char::from_u32(ch_u32) else {
        return false;
    };
    if ov.size_inline_edit.active {
        if ch.is_ascii_digit() {
            let edit = &mut ov.size_inline_edit;
            let buf = if edit.editing_height {
                &mut edit.height_buf
            } else {
                &mut edit.width_buf
            };
            if edit.replace_on_first_digit {
                buf.clear();
                edit.replace_on_first_digit = false;
            }
            if buf.len() < 5 {
                buf.push(ch);
            }
            edit.last_input_ms = now_epoch_ms();
            return true;
        }
        if matches!(ch, 'x' | 'X' | '*' | '×' | ' ' | ',') && !ov.size_inline_edit.editing_height {
            ov.size_inline_edit.editing_height = true;
            ov.size_inline_edit.replace_on_first_digit = true;
            ov.size_inline_edit.last_input_ms = now_epoch_ms();
            return true;
        }
        return false;
    }
    if ch.is_control() && ch != '\r' && ch != '\n' {
        return false;
    }
    let appended = if ch == '\r' { '\n' } else { ch };

    if ov.active_tool == Some(MarkupTool::TextReplace)
        && let Some(ref mut sess) = ov.text_replace_session
        && sess.active_index.is_some()
    {
        if appended != '\n' {
            sess.draft_text.push(appended);
        }
        return true;
    }

    let Some(ref mut inline) = ov.inline_text_edit else {
        return false;
    };
    if let Some(mut elem) = ov
        .document
        .elements()
        .iter()
        .find(|e| e.id == inline.element_id)
        .cloned()
    {
        let mut chars: Vec<char> = elem.text.chars().collect();
        let pos = inline.caret_pos.min(chars.len());
        chars.insert(pos, appended);
        elem.text = chars.into_iter().collect();
        inline.caret_pos = pos + 1;
        ov.document.update_element(inline.element_id, elem);
        return true;
    }
    false
}

#[cfg(test)]
mod tests;
