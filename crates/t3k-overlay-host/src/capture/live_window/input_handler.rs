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
use t3k_capture_grab::{HitArea, OverlayLifecycleState};
use t3k_capture_markup::expand_canvas::SelectionHandle;
use t3k_capture_markup::hit_test::{apply_element_drag_handle, hit_test_elements};
use t3k_capture_markup::{
    ActiveCapturePopup, AspectRatioPopupState, MarkupElement, MarkupTool, PointI, PopupRect,
    SizeMenuPopupState, SliderPopupState, StylePopoverPopupState, TextReplaceBgMode,
};
use t3k_graphics::{PointF, RectI};
use t3k_screen_selector::ScreenRect;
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
use crate::capture::live_window::popovers::handle_active_popup_click;
use crate::capture::live_window::screen_grab::resolve_monitor_work_for_point;
use crate::capture::live_window::toolbar_layout::{
    AltInlineDragState, CaptureToolbarLayoutResult, ToolbarCommand, hit_test_toolbar_button,
    reorder_toolbar_order, save_toolbar_custom_config, toggle_toolbar_hidden,
};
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
fn hit_test_markup_elements(
    elements: &[MarkupElement],
    pt: PointI,
    tol: i32,
) -> Option<(u64, SelectionHandle)> {
    hit_test_elements(elements, pt, tol).map(|hit| (hit.element_id, hit.handle))
}

fn apply_element_handle_delta(
    orig: &MarkupElement,
    handle: SelectionHandle,
    dx: i32,
    dy: i32,
) -> MarkupElement {
    apply_element_drag_handle(orig, handle, dx, dy)
}

/// 路由左键按下事件。返回 `Some(cmd_id)` 表示命中主工具栏指令，需由宿主执行动作。
pub enum MouseDownOutcome {
    Handled,
    InvokeCommand(ToolbarCommand),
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

    // 1. 优先拦截展开中的 9 分支二级 Popover
    if ov.active_popup.is_open() {
        let anchor = if matches!(
            ov.active_popup,
            ActiveCapturePopup::SizeMenuPopup(_) | ActiveCapturePopup::AspectRatioPopup(_)
        ) {
            st.last_size_hud.outer_rect
        } else if st.last_toolbar_layout.secondary_rect.is_valid() {
            st.last_toolbar_layout.secondary_rect
        } else {
            st.last_toolbar_layout.primary_rect
        };
        if handle_active_popup_click(ov, pt, anchor, mon) {
            return MouseDownOutcome::Handled;
        }
    }

    // 2. SizeHUD 点击（尺寸本体 -> SizeMenuPopup；比例胶囊 -> AspectRatioPopup）
    if st.last_size_hud.aspect_chip_rect.contains_point(p) {
        ov.set_active_popup(ActiveCapturePopup::AspectRatioPopup(AspectRatioPopupState {
            rect: PopupRect::default(),
            hovered_index: None,
        }));
        return MouseDownOutcome::Handled;
    }
    if st.last_size_hud.body_hit_rect.contains_point(p) {
        ov.set_active_popup(ActiveCapturePopup::SizeMenuPopup(SizeMenuPopupState {
            rect: PopupRect::default(),
            unit_dp: ov.size_unit_dp,
        }));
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

    // 4. 工具栏按钮命中（支持按住 Alt 栏内直接拖拽重排/拖出隐藏）
    if let Some((_idx, btn)) = hit_test_toolbar_button(&st.last_toolbar_layout, pt) {
        if is_vk_down(VK_MENU.0) && !btn.is_secondary && !matches!(btn.custom_id, "customizer" | "cancel" | "confirm") {
            st.alt_inline_drag = AltInlineDragState {
                active: true,
                tool_id: btn.custom_id.to_string(),
                start_pt: pt,
                cur_pt: pt,
                dragged_outside: false,
            };
            return MouseDownOutcome::Handled;
        }
        return MouseDownOutcome::InvokeCommand(btn.command);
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
            return MouseDownOutcome::Handled;
        }

        if area == HitArea::Body {
            // 若点击已有矢量图元手柄或命中非擦除/改字态已有图元 -> 进入图元移动/缩放
            if !matches!(
                ov.active_tool,
                Some(MarkupTool::Eraser | MarkupTool::TextReplace)
            ) && let Some((eid, ehandle)) =
                hit_test_markup_elements(ov.document.elements(), PointI::new(pt.0, pt.1), hit_rad)
                && (ov.active_tool.is_none() || ov.selected_element_id == Some(eid))
            {
                ov.selected_element_id = Some(eid);
                st.dragging_element_id = Some(eid);
                st.dragging_element_handle = Some(ehandle);
                st.dragging_element_snapshot =
                    ov.document.elements().iter().find(|e| e.id == eid).cloned();
                st.drag_origin = pt;
                return MouseDownOutcome::Handled;
            }

            if let Some(tool) = ov.active_tool {
                if tool == MarkupTool::TextReplace {
                    ov.inline_text_edit = None;
                    if let Some(ref mut sess) = ov.text_replace_session {
                        if let Some(idx) = sess
                            .line_boxes
                            .iter()
                            .position(|b| {
                                b.rect.left <= pt.0
                                    && pt.0 < b.rect.right
                                    && b.rect.top <= pt.1
                                    && pt.1 < b.rect.bottom
                            })
                        {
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
                    let erase_tol = (ov.preferences.current_stroke_width.clamp(6, 36) / 2).max(6);
                    if let Some((eid, _)) =
                        hit_test_markup_elements(ov.document.elements(), PointI::new(pt.0, pt.1), erase_tol)
                    {
                        ov.document.remove_element(eid);
                    }
                    return MouseDownOutcome::Handled;
                }
                if matches!(tool, MarkupTool::Text | MarkupTool::CurvedText) {
                    let mut txt_el = MarkupElement::new(0, tool);
                    txt_el.start_pt = PointI::new(pt.0, pt.1);
                    txt_el.end_pt = PointI::new(pt.0 + 180, pt.1 + 36);
                    txt_el.color = ov.preferences.current_color;
                    txt_el.font_size = (ov.preferences.current_stroke_width.clamp(10, 144)) as f32;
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
                    txt_el.is_curved_text = tool == MarkupTool::CurvedText || ov.preferences.current_curved_text_mode;
                    txt_el.curved_text_show_path = ov.preferences.current_curved_text_show_path;
                    let eid = ov.push_annotation(txt_el);
                    ov.inline_text_edit = Some(InlineTextEditState {
                        element_id: eid,
                        caret_pos: 0,
                        sel_range: None,
                        blink_start_ms: now_epoch_ms(),
                    });
                    return MouseDownOutcome::Handled;
                }
                ov.inline_text_edit = None;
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
            return MouseDownOutcome::Handled;
        }
    }

    // 6. 开启新选区框选拖拽
    ov.inline_text_edit = None;
    ov.selected_element_id = None;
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

/// 路由鼠标移动事件。
pub fn handle_mouse_move(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
) {
    let prev_pt = st.current_pt;
    st.current_pt = pt;
    ov.cursor_pos = pt;
    ov.scene.current_cursor = pt;
    let mon = resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds);
    let scale = mon.dpi_scale.clamp(1.0, 5.0);

    if st.alt_inline_drag.active {
        st.alt_inline_drag.cur_pt = pt;
        let bar = st.last_toolbar_layout.primary_rect.expand(18.0, 18.0);
        st.alt_inline_drag.dragged_outside =
            !bar.contains_point(PointF::new(pt.0 as f32, pt.1 as f32));
        return;
    }

    if st.dragging_toolbar {
        let dx = (pt.0 - st.toolbar_drag_start_cursor.0) as f32;
        let dy = (pt.1 - st.toolbar_drag_start_cursor.1) as f32;
        ov.scene.has_custom_toolbar_pos = true;
        ov.scene.custom_toolbar_origin = PointF::new(
            st.toolbar_drag_start_origin.x + dx,
            st.toolbar_drag_start_origin.y + dy,
        );
        return;
    }

    if st.resizing_handle != HitArea::None {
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
        return;
    }

    if let (Some(eid), Some(snap)) = (st.dragging_element_id, &st.dragging_element_snapshot) {
        let dx = pt.0 - st.drag_origin.0;
        let dy = pt.1 - st.drag_origin.1;
        let handle = st.dragging_element_handle.unwrap_or(SelectionHandle::Body);
        let updated = apply_element_handle_delta(snap, handle, dx, dy);
        ov.document.update_element(eid, updated);
        return;
    }

    if st.drawing_markup {
        if ov.active_tool == Some(MarkupTool::Eraser) {
            let erase_tol = (ov.preferences.current_stroke_width.clamp(6, 36) / 2).max(6);
            if let Some((eid, _)) =
                hit_test_markup_elements(ov.document.elements(), PointI::new(pt.0, pt.1), erase_tol)
            {
                ov.document.remove_element(eid);
            }
            return;
        }
        st.pen_points.push(PointI::new(pt.0, pt.1));
        return;
    }

    if st.dragging_select {
        let space_down = is_vk_down(VK_SPACE.0);
        if should_pan_selection_during_drag(space_down, ov.scene.drag_start, ov.scene.drag_end, false) {
            let mut s = ov.scene.drag_start;
            let mut e = ov.scene.drag_end;
            pan_selection_endpoints_clamped(&mut s, &mut e, pt.0 - prev_pt.0, pt.1 - prev_pt.1, ov.virtual_bounds);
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
        return;
    }

    // 悬停态：若未选区 -> 智能元素探测；若已选区 -> 更新 8 向手柄悬停高亮及 TextReplace 悬停行
    if let Some(sel) = current_selection_rect(ov) {
        let rad = (8.0 * scale).round() as i32;
        ov.hovered_handle = hit_test_selection_area(sel, pt, rad);
        if ov.active_tool == Some(MarkupTool::TextReplace)
            && let Some(ref mut sess) = ov.text_replace_session
        {
            sess.hovered_index = sess.line_boxes.iter().position(|b| {
                b.rect.left <= pt.0 && pt.0 < b.rect.right && b.rect.top <= pt.1 && pt.1 < b.rect.bottom
            });
        }
    } else {
        ov.hovered_handle = HitArea::None;
        probe_window_elements_at_cursor(ov, st, pt, scale);
    }
}

/// 路由左键松开事件。
pub fn handle_left_button_up(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
) {
    if st.alt_inline_drag.active {
        let drag = std::mem::take(&mut st.alt_inline_drag);
        if drag.dragged_outside {
            ov.toolbar_hidden = toggle_toolbar_hidden(&ov.toolbar_hidden, &drag.tool_id);
            save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
            let i18n = OverlayI18n::global();
            ov.loupe_toast_text = i18n.tr("隐藏此按钮", "Hide this button");
            ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
        } else if let Some((target_idx, _)) = hit_test_toolbar_button(&st.last_toolbar_layout, pt) {
            ov.toolbar_order = reorder_toolbar_order(&ov.toolbar_order, &drag.tool_id, target_idx);
            save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
        }
        return;
    }

    if st.dragging_toolbar {
        st.dragging_toolbar = false;
        ov.scene.is_dragging_toolbar = false;
        ov.drag_cache.release_on_drag_end();
        return;
    }

    if st.resizing_handle != HitArea::None {
        st.resizing_handle = HitArea::None;
        ov.scene.dragging = false;
        return;
    }

    if st.dragging_element_id.is_some() {
        st.dragging_element_id = None;
        st.dragging_element_snapshot = None;
        return;
    }

    if st.drawing_markup {
        st.drawing_markup = false;
        let tool = ov.active_tool.unwrap_or(MarkupTool::Rectangle);
        if tool == MarkupTool::Eraser || tool == MarkupTool::TextReplace {
            st.pen_points.clear();
            return;
        }
        let p = &ov.preferences;
        let mut elem = MarkupElement::new(0, tool);
        elem.color = p.current_color;
        elem.thickness = p.current_stroke_width.max(1) as f32;
        elem.line_style = p.current_line_style;
        elem.fill = p.current_fill_mode;
        elem.shape_border_enabled = p.current_shape_border_enabled;
        elem.shape_fill_color = p.current_shape_fill_color;
        elem.corner_radius = p.current_element_corner_radius;
        elem.arrow_style = p.current_arrow_style;
        elem.arrow_shadow = p.current_arrow_shadow;
        elem.arrow_outline_width = p.current_arrow_outline_width as f32;
        elem.arrow_outline_color = p.current_arrow_outline_color;
        elem.number_shape = p.current_number_shape;
        elem.number_format = p.current_number_format;
        elem.hide_number_label = p.current_number_hide_label;
        elem.number_size_scale = p.current_number_size_scale;
        elem.mosaic_block_size = p.current_stroke_width.clamp(4, 40);
        elem.blur_radius = p.current_stroke_width.clamp(2, 40) as f32;
        elem.effect_freehand_mode = p.effect_freehand_mode;
        elem.effect_brush_width = p.effect_brush_width;
        elem.spotlight_dim_alpha = p.current_spotlight_dim_alpha;
        elem.spotlight_ellipse = p.current_spotlight_ellipse;
        elem.spotlight_border = p.current_spotlight_border;
        elem.magnifier_scale = p.dynamic_magnifier_scale;
        elem.magnifier_radius = p.dynamic_magnifier_radius;
        elem.magnifier_callout_mode = p.magnifier_callout_mode;
        elem.magnifier_callout_style = p.current_magnifier_callout_style;
        elem.magnifier_show_badge = p.magnifier_show_badge;
        elem.start_pt = PointI::new(st.drag_origin.0, st.drag_origin.1);
        elem.end_pt = PointI::new(pt.0, pt.1);
        if matches!(
            tool,
            MarkupTool::Pen | MarkupTool::Highlight | MarkupTool::CurvedArrow
        ) || (p.effect_freehand_mode && matches!(tool, MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint))
        {
            elem.pen_points = std::mem::take(&mut st.pen_points);
        } else {
            st.pen_points.clear();
        }
        if tool == MarkupTool::Number {
            elem.number_value = 0; // 由 MarkupDocument::push_element 自动顺序分配
            if (elem.end_pt.x - elem.start_pt.x).abs() > 14 || (elem.end_pt.y - elem.start_pt.y).abs() > 14 {
                elem.has_leader_arrow = true;
            }
        }
        ov.push_annotation(elem);
        return;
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
        } else if let Some(sr) = ov.hovered_snap_rect {
            set_selection_rect(ov, sr);
        }
    }
}

/// 路由滚轮事件（未选区时逐层穿透元素层级；已标绘时微调粗细/半径）。
pub fn handle_mouse_wheel(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    delta: i16,
) {
    let dir_up = delta > 0;
    if current_selection_rect(ov).is_none() && !ov.element_candidates.is_empty() {
        let max_idx = ov.element_candidates.len().saturating_sub(1);
        if dir_up {
            ov.snap_hierarchy_depth = (ov.snap_hierarchy_depth + 1).min(max_idx);
        } else {
            ov.snap_hierarchy_depth = ov.snap_hierarchy_depth.saturating_sub(1);
        }
        ov.hovered_snap_rect = Some(ov.element_candidates[ov.snap_hierarchy_depth].rect);
        return;
    }

    if ov.active_tool.is_some() {
        let step = if dir_up { 1 } else { -1 };
        ov.preferences.current_stroke_width = (ov.preferences.current_stroke_width + step).clamp(1, 48);
        ov.preferences.commit_active_to_slots();
        let _ = st;
    }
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

/// 路由 `WM_KEYDOWN` / `WM_SYSKEYDOWN`（1px/10px 微调、Esc 优先级收起、C 复制色值、Shift 换格式、Ctrl+Z/Y/Delete）。
pub fn handle_key_down(ov: &mut CaptureOverlayMultiMonitor, vk: u16) -> KeyOutcome {
    let ctrl = is_vk_down(VK_CONTROL.0);
    let shift = is_vk_down(VK_SHIFT.0);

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
            ov.set_active_popup(ActiveCapturePopup::None);
            return KeyOutcome::Redraw;
        }
        return KeyOutcome::CloseOverlay;
    }

    if vk == VK_RETURN.0 {
        return KeyOutcome::InvokeCommand(11);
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
    if ctrl && (vk == b'A' as u16) {
        set_selection_rect(ov, ov.virtual_bounds);
        return KeyOutcome::Redraw;
    }
    if vk == VK_DELETE.0 && ov.delete_selected_annotation() {
        return KeyOutcome::Redraw;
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

/// 路由 `WM_CHAR` 字符输入至内联文本编辑器或原位改字草稿框。
pub fn handle_char_input(ov: &mut CaptureOverlayMultiMonitor, ch_u32: u32) -> bool {
    let Some(ch) = char::from_u32(ch_u32) else {
        return false;
    };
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

/// 将 `ToolbarCommand` 映射到 `CaptureOverlayMultiMonitor` 状态或经典 `WM_ACCESSIBILITY_INVOKE_TOOLBAR` ID。
pub fn apply_toolbar_command(
    ov: &mut CaptureOverlayMultiMonitor,
    cmd: ToolbarCommand,
) -> Option<usize> {
    match cmd {
        ToolbarCommand::SelectTool(t) => {
            if t == MarkupTool::TextReplace {
                return Some(19);
            }
            ov.select_markup_tool(t);
            None
        }
        ToolbarCommand::SelectColor(col) => {
            ov.preferences.current_color = col;
            ov.preferences.commit_active_to_slots();
            ov.set_active_popup(ActiveCapturePopup::None);
            None
        }
        ToolbarCommand::ChooseCustomColor => {
            ov.set_active_popup(ActiveCapturePopup::StylePopover(StylePopoverPopupState {
                kind: t3k_capture_markup::StylePopoverType::ShapeFill,
                rect: PopupRect::default(),
            }));
            None
        }
        ToolbarCommand::ClearColorChannel => {
            ov.preferences.set_current_fill_mode(false);
            None
        }
        ToolbarCommand::ToggleShapeFill => {
            let next = !ov.preferences.current_fill_mode;
            ov.preferences.set_current_fill_mode(next);
            None
        }
        ToolbarCommand::ToggleShapeBorder => {
            let next = !ov.preferences.current_shape_border_enabled;
            let fc = ov.preferences.current_shape_fill_color;
            ov.preferences.set_current_shape_fill_style(
                ov.preferences.current_fill_mode,
                next,
                fc,
            );
            None
        }
        ToolbarCommand::OpenStylePopover(kind) => {
            if ov.toolbar.active_popover() == kind {
                ov.set_active_popup(ActiveCapturePopup::None);
            } else {
                ov.set_active_popup(ActiveCapturePopup::StylePopover(StylePopoverPopupState {
                    kind,
                    rect: PopupRect::default(),
                }));
            }
            None
        }
        ToolbarCommand::OpenSlider(kind) => {
            if ov.toolbar.active_slider() == kind {
                ov.set_active_popup(ActiveCapturePopup::None);
            } else {
                ov.set_active_popup(ActiveCapturePopup::SliderPopup(SliderPopupState {
                    kind,
                    rect: PopupRect::default(),
                    value: 0.0,
                }));
            }
            None
        }
        ToolbarCommand::OpenDropdown(kind) => {
            if ov.toolbar.active_dropdown() == kind {
                ov.set_active_popup(ActiveCapturePopup::None);
            } else {
                ov.set_active_popup(ActiveCapturePopup::DropdownMenu(
                    t3k_capture_markup::DropdownMenuPopupState {
                        kind,
                        rect: PopupRect::default(),
                        child_menu_rect: None,
                    },
                ));
            }
            None
        }
        ToolbarCommand::SelectMosaicType(t) => {
            ov.preferences.current_mosaic_type = t;
            ov.select_markup_tool(if t == 1 { MarkupTool::Blur } else { MarkupTool::Mosaic });
            None
        }
        ToolbarCommand::ToggleEffectFreehand(free) => {
            ov.preferences.effect_freehand_mode = free;
            None
        }
        ToolbarCommand::ToggleTextBold => {
            ov.preferences.current_text_bold = !ov.preferences.current_text_bold;
            None
        }
        ToolbarCommand::ToggleTextItalic => {
            ov.preferences.current_text_italic = !ov.preferences.current_text_italic;
            None
        }
        ToolbarCommand::ToggleTextUnderline => {
            ov.preferences.current_text_underline = !ov.preferences.current_text_underline;
            None
        }
        ToolbarCommand::ToggleCurvedText => {
            ov.preferences.current_curved_text_mode = !ov.preferences.current_curved_text_mode;
            None
        }
        ToolbarCommand::ToggleBeautyShell => Some(20),
        ToolbarCommand::ToggleBeautyShadow => {
            ov.beauty_shell.minimal_frame_show_shadow = !ov.beauty_shell.minimal_frame_show_shadow;
            None
        }
        ToolbarCommand::ToggleCaptureWatermark => Some(21),
        ToolbarCommand::ToggleAspectRatioPopup => {
            if matches!(ov.active_popup, ActiveCapturePopup::AspectRatioPopup(_)) {
                ov.set_active_popup(ActiveCapturePopup::None);
            } else {
                ov.set_active_popup(ActiveCapturePopup::AspectRatioPopup(AspectRatioPopupState {
                    rect: PopupRect::default(),
                    hovered_index: None,
                }));
            }
            None
        }
        ToolbarCommand::Undo => Some(14),
        ToolbarCommand::Redo => Some(15),
        ToolbarCommand::ClearAnnotations => Some(16),
        ToolbarCommand::ExtractText => Some(17),
        ToolbarCommand::Translate => Some(18),
        ToolbarCommand::CycleTranslateMode => Some(32),
        ToolbarCommand::ScanQrCode => Some(31),
        ToolbarCommand::PinWindow | ToolbarCommand::RecordStartConfirm => Some(12),
        ToolbarCommand::ScrollCapture => Some(13),
        ToolbarCommand::StartRecord => {
            let _ = ov.switch_to_recording_live_passthrough();
            None
        }
        ToolbarCommand::Copy => Some(25),
        ToolbarCommand::QuickSave => Some(24),
        ToolbarCommand::ToggleToolbarCustomizer => Some(22),
        ToolbarCommand::Cancel => Some(23),
        ToolbarCommand::Confirm => Some(11),
        ToolbarCommand::RecordCycleScope => {
            ov.record_scope_idx = (ov.record_scope_idx + 1) % 3;
            None
        }
        ToolbarCommand::RecordCycleFormat => {
            ov.record_format_idx = (ov.record_format_idx + 1) % 4;
            None
        }
        ToolbarCommand::RecordCycleFps => {
            ov.record_fps = match ov.record_fps {
                24 => 30,
                30 => 60,
                60 => 120,
                _ => 24,
            };
            None
        }
        ToolbarCommand::RecordCycleQuality => {
            ov.record_bitrate_mbps = match ov.record_bitrate_mbps {
                4 => 8,
                8 => 16,
                16 => 24,
                _ => 4,
            };
            None
        }
        ToolbarCommand::RecordToggleStudio => {
            ov.record_studio_mode = !ov.record_studio_mode;
            None
        }
        ToolbarCommand::RecordToggleMic => {
            ov.record_mic = !ov.record_mic;
            None
        }
        ToolbarCommand::RecordToggleSys => {
            ov.record_sys = !ov.record_sys;
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_capture_markup::{MarkupColor, SliderPopupType};

    #[test]
    fn keyboard_esc_closes_popup_first_and_nudge_or_hit_test_work() {
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: RectI::new(0, 0, 1920, 1080),
            ..Default::default()
        };
        set_selection_rect(&mut ov, RectI::new(100, 100, 500, 400));

        // 1) Esc 优先收起二级 Popover，第二次 Esc 才退出覆盖层
        ov.set_active_popup(ActiveCapturePopup::SliderPopup(SliderPopupState {
            kind: SliderPopupType::StrokeWidth,
            rect: PopupRect::default(),
            value: 4.0,
        }));
        assert_eq!(handle_key_down(&mut ov, VK_ESCAPE.0), KeyOutcome::Redraw);
        assert!(!ov.active_popup.is_open());
        assert_eq!(handle_key_down(&mut ov, VK_ESCAPE.0), KeyOutcome::CloseOverlay);

        // 2) 方向键微调移动选区
        assert_eq!(handle_key_down(&mut ov, VK_RIGHT.0), KeyOutcome::Redraw);
        let sel = current_selection_rect(&ov).expect("selection rect");
        assert!(sel.left >= 101);

        // 3) 图元添加 + `t3k_capture_markup::hit_test` 命中 + Delete 删除
        let mut el = MarkupElement::new(0, MarkupTool::Rectangle);
        el.start_pt = PointI::new(150, 150);
        el.end_pt = PointI::new(260, 240);
        el.color = MarkupColor::rgba(255, 60, 60, 255);
        let eid = ov.push_annotation(el);
        let hit = hit_test_markup_elements(ov.document.elements(), PointI::new(150, 150), 8);
        assert_eq!(hit.map(|h| h.0), Some(eid));

        ov.selected_element_id = Some(eid);
        assert_eq!(handle_key_down(&mut ov, VK_DELETE.0), KeyOutcome::Redraw);
        assert!(ov.document.is_empty());
        assert!(ov.document.can_undo());
    }

    #[test]
    fn inline_text_edit_isolates_keys_and_copies_preferences_styles() {
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: RectI::new(0, 0, 1920, 1080),
            ..Default::default()
        };
        set_selection_rect(&mut ov, RectI::new(100, 100, 700, 500));
        ov.select_markup_tool(MarkupTool::Text);
        ov.preferences.current_text_outline = true;
        ov.preferences.current_text_outline_color = MarkupColor::rgba(10, 20, 30, 255);
        ov.preferences.current_text_box_fill = true;
        ov.preferences.current_text_box_fill_color = MarkupColor::rgba(240, 240, 240, 220);
        ov.preferences.current_text_box_border = true;
        ov.preferences.current_text_box_border_color = MarkupColor::rgba(255, 0, 0, 255);
        ov.preferences.current_text_shadow = true;

        let mut st = CaptureInteractionState::default();
        let _ = handle_left_button_down(&mut ov, &mut st, (220, 220));
        assert!(ov.inline_text_edit.is_some());
        assert_eq!(ov.document.len(), 1);
        let el = &ov.document.elements()[0];
        assert!(el.text_outline);
        assert!(el.text_box_fill);
        assert!(el.text_box_border);
        assert!(el.text_shadow);
        assert_eq!(el.text_align, ov.preferences.current_text_align);

        // 内联编辑态下输入字符与 Enter 换行、w/a/s/d/Delete 绝不穿透关闭或微调选区
        let sel_before = current_selection_rect(&ov).unwrap();
        assert!(handle_char_input(&mut ov, 'a' as u32));
        assert!(handle_char_input(&mut ov, 'b' as u32));
        assert_eq!(handle_key_down(&mut ov, VK_RETURN.0), KeyOutcome::Redraw);
        assert!(handle_char_input(&mut ov, 'c' as u32));
        assert_eq!(handle_key_down(&mut ov, VK_LEFT.0), KeyOutcome::Redraw);
        assert_eq!(handle_key_down(&mut ov, VK_DELETE.0), KeyOutcome::Redraw);
        assert_eq!(handle_key_down(&mut ov, b'W' as u16), KeyOutcome::Redraw);
        assert_eq!(handle_key_down(&mut ov, b'C' as u16), KeyOutcome::Redraw);
        assert_eq!(handle_key_down(&mut ov, 0x31), KeyOutcome::Redraw);
        assert_eq!(ov.document.len(), 1);
        assert_eq!(ov.document.elements()[0].text, "ab\n");
        assert_eq!(current_selection_rect(&ov).unwrap(), sel_before);

        assert_eq!(handle_key_down(&mut ov, VK_ESCAPE.0), KeyOutcome::Redraw);
        assert!(ov.inline_text_edit.is_none());
    }

    #[test]
    fn eraser_deletes_hit_element_and_scan_qr_record_text_replace_work() {
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: RectI::new(0, 0, 1920, 1080),
            ..Default::default()
        };
        set_selection_rect(&mut ov, RectI::new(50, 50, 450, 350));

        // 1) ScanQrCode (31) 与 TextReplace (19) 不再撞车
        assert_eq!(apply_toolbar_command(&mut ov, ToolbarCommand::ScanQrCode), Some(31));
        assert_eq!(
            apply_toolbar_command(&mut ov, ToolbarCommand::SelectTool(MarkupTool::TextReplace)),
            Some(19)
        );

        // 2) RecordRegion 7 按钮真实更新状态
        let scope0 = ov.record_scope_idx;
        let fmt0 = ov.record_format_idx;
        let fps0 = ov.record_fps;
        let q0 = ov.record_bitrate_mbps;
        let st0 = ov.record_studio_mode;
        let mic0 = ov.record_mic;
        let sys0 = ov.record_sys;
        let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordCycleScope);
        let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordCycleFormat);
        let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordCycleFps);
        let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordCycleQuality);
        let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordToggleStudio);
        let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordToggleMic);
        let _ = apply_toolbar_command(&mut ov, ToolbarCommand::RecordToggleSys);
        assert_ne!(ov.record_scope_idx, scope0);
        assert_ne!(ov.record_format_idx, fmt0);
        assert_ne!(ov.record_fps, fps0);
        assert_ne!(ov.record_bitrate_mbps, q0);
        assert_ne!(ov.record_studio_mode, st0);
        assert_ne!(ov.record_mic, mic0);
        assert_ne!(ov.record_sys, sys0);

        // 3) Eraser 沿路径删除命中图元且不压入空图元
        let mut r = MarkupElement::new(0, MarkupTool::Rectangle);
        r.start_pt = PointI::new(120, 120);
        r.end_pt = PointI::new(220, 200);
        ov.push_annotation(r);
        assert_eq!(ov.document.len(), 1);

        ov.select_markup_tool(MarkupTool::Eraser);
        let mut st = CaptureInteractionState::default();
        let _ = handle_left_button_down(&mut ov, &mut st, (120, 120));
        handle_left_button_up(&mut ov, &mut st, (130, 120));
        assert!(ov.document.is_empty());
        assert!(ov.document.can_undo());

        // 4) TextReplace 命中行盒 -> 输入草稿 -> Enter 提交替换
        ov.frozen_canvas = t3k_graphics::ImageBuf::new_zeroed(1920, 1080, t3k_graphics::PixelFormat::Bgra8Straight).map(std::sync::Arc::new);
        ov.select_markup_tool(MarkupTool::TextReplace);
        ov.text_replace_session = Some(crate::capture::inplace_translate_flow::TextReplaceSessionState {
            line_boxes: vec![OcrLineBox {
                rect: RectI::new(140, 140, 280, 172),
                text: "Hello".into(),
                char_boxes: vec![],
                detected_lang: "en".into(),
            }],
            ..Default::default()
        });
        let _ = handle_left_button_down(&mut ov, &mut st, (160, 155));
        assert_eq!(ov.text_replace_session.as_ref().unwrap().active_index, Some(0));
        assert_eq!(handle_key_down(&mut ov, VK_BACK.0), KeyOutcome::Redraw);
        assert!(handle_char_input(&mut ov, '!' as u32));
        assert_eq!(ov.text_replace_session.as_ref().unwrap().draft_text, "Hell!");
        assert_eq!(handle_key_down(&mut ov, VK_RETURN.0), KeyOutcome::Redraw);
        assert!(ov.text_replace_session.as_ref().unwrap().active_index.is_none());
        assert_eq!(ov.document.len(), 1);
        assert_eq!(ov.document.elements()[0].tool, MarkupTool::TextReplace);
    }

    #[test]
    fn drag_selection_ignores_hovered_snap_rect_and_updates_cursor_pos() {
        let mut ov = CaptureOverlayMultiMonitor {
            virtual_bounds: RectI::new(0, 0, 1920, 1080),
            ..Default::default()
        };
        ov.active = true;
        ov.hovered_snap_rect = Some(RectI::new(100, 100, 160, 140));
        let mut st = CaptureInteractionState::default();

        let _ = handle_left_button_down(&mut ov, &mut st, (200, 180));
        handle_mouse_move(&mut ov, &mut st, (400, 330));
        handle_mouse_move(&mut ov, &mut st, (600, 480));
        handle_left_button_up(&mut ov, &mut st, (600, 480));

        assert_eq!(ov.cursor_pos, (600, 480));
        assert_eq!(ov.scene.current_cursor, (600, 480));
        let sel = current_selection_rect(&ov).expect("dragged selection rect");
        assert_eq!(sel, RectI::new(200, 180, 600, 480));
        assert_eq!(sel.width(), 400);
        assert_eq!(sel.height(), 300);
    }
}
