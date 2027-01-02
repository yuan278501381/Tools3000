//! 截图主覆盖层 Win32 WndProc 消息循环、非模态复合 HRGN 穿透与拾色器/光标协同 (`wndproc.rs`)。
//!
//! 从 `live_window/mod.rs` 物理拆分，维持高内聚与单文件行数健康阈值：
//! - 完整路由 `CAPTURE_ELEMENT_REFINED_MSG` / `WM_APP_TRANSLATE_READY` / `WM_SYSCOMMAND` / `WM_HELP` /
//!   `WM_DPICHANGED` / `WM_DISPLAYCHANGE` / `WM_NCHITTEST` / `WM_SETFOCUS` / IME 全消息族 /
//!   `WM_KEYDOWN`/`WM_SYSKEYDOWN`/`WM_KEYUP`/`WM_SYSKEYUP`/`WM_CHAR` / 16ms `RENDER_TIMER_ID` /
//!   20ms×4 `FOCUS_RECLAIM_TIMER_ID` / 全量键鼠事件与侧键撤销重做；
//! - 修复 `[R-5]` 非模态覆盖层负坐标副屏局部坐标穿透与静止态 `SetWindowRgn` 复合并集；
//! - 接通 `open_system_color_picker_ex` 系统拾色器定位置顶 Hook 与自定义色持久化。

use std::cell::{Cell, RefCell};
use std::sync::atomic::Ordering;

use t3k_capture_grab::CAPTURE_ELEMENT_REFINED_MSG;
use t3k_capture_grab::focus_policy::query_and_heal_live_modifiers_win32;
use t3k_capture_markup::expand_canvas::{
    ModelessInteractionFlags, ModelessOverlayLayoutSnapshot, collect_modeless_interactive_rects,
    should_relax_modeless_hit_region,
};
use t3k_capture_markup::MarkupTool;
use t3k_graphics::{PointF, RectF, RectI};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    ClientToScreen, CombineRgn, CreateRectRgn, DeleteObject, HRGN, RGN_OR, SetWindowRgn,
};
use windows::Win32::UI::Input::Ime::{ISC_SHOWUIALLCANDIDATEWINDOW, ISC_SHOWUICOMPOSITIONWINDOW};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture, VK_CONTROL, VK_ESCAPE, VK_F4,
    VK_LBUTTON, VK_PACKET, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::binding_popup::{
    WM_APP_OPEN_BINDING_POPUP, flush_scheduled_binding_popup_open, is_binding_popup_open,
};
use crate::capture::live_window::collage_capture;
use crate::capture::live_window::cursor_policy::apply_capture_cursor;
use crate::capture::live_window::drag_sprite;
use crate::capture::live_window::hover_menu::{HOVER_MENU_TIMER_ID, HoverMenuDecision};
use crate::capture::live_window::input_handler::{
    CaptureInteractionState, DoubleClickOutcome, KeyOutcome, MouseDownOutcome, RightClickOutcome,
    ToolbarExecResult, apply_async_refined_hierarchy, apply_toolbar_command_with_anchor,
    apply_user_pref_edit, cancel_or_finalize_capture_loss, current_selection_rect,
    handle_key_down_ex, handle_key_up, handle_left_button_double_click, handle_left_button_down,
    handle_left_button_up, handle_middle_button_up, handle_mouse_move_with_buttons,
    handle_mouse_wheel_with_mods, handle_right_button_up, is_pointer_drag_active, is_vk_down,
    open_hover_menu_target,
};
use crate::capture::live_window::live_preview::is_modal_system_dialog_active;
use crate::capture::live_window::popover_customizer::is_customizer_dragging;
use crate::capture::live_window::popover_style::{
    apply_color_to_style_channel, style_popover_active_color,
};
use crate::capture::live_window::popovers::{
    SliderDragTarget, layout_active_popup_full, open_system_color_picker_ex,
};
use crate::capture::live_window::prefs_io::{
    CapturePrefsFlushSnapshot, flush_capture_prefs_snapshot_async,
    save_all_capture_prefs_from_overlay,
};
use crate::capture::live_window::screen_grab::{
    enumerate_monitor_topology, resolve_monitor_work_for_point,
};
use crate::capture::live_window::shortcut_hint::{
    toggle_shortcut_hint_expanded, update_shortcut_hint_cursor_fade,
};
use crate::capture::live_window::standalone_session::cancel_modeless_session_if_any;
use crate::capture::live_window::text_ime;
use crate::capture::live_window::toolbar_dispatch::handle_toolbar_invoke;
use crate::capture::live_window::toolbar_layout::{ToolbarCommand, hit_test_toolbar_button};
use crate::native_win::{full_virtual_screen_rect, now_epoch_ms};

use super::{
    CAPTURE_FLIP_DIRTY_TRACKER, CAPTURE_HWND, CAPTURE_OVERLAY_ACTIVE, CAPTURE_PRESENTER,
    FOCUS_RECLAIM_ATTEMPTS, FOCUS_RECLAIM_INTERVAL_MS, FOCUS_RECLAIM_MAX_ATTEMPTS,
    FOCUS_RECLAIM_TIMER_ID, IME_SYNC_STATE, INTERACTION_STATE, LAST_SPRING_TICK_MS,
    MOUSE_KEY_LBUTTON, NEEDS_RENDER, PACING_TAIL_TIMER_ACTIVE, PACING_TAIL_TIMER_ID,
    RENDER_TIMER_ACTIVE, RENDER_TIMER_ID,
    TOOLBAR_INVOKE_IN_FLIGHT, WM_ACCESSIBILITY_INVOKE_TOOLBAR, WM_APP_TRANSLATE_READY,
    can_dispatch_toolbar_invoke, cancel_active_composition_if_any,
    close_capture_overlay_with_reason, compute_inline_text_dirty_rect, current_allow_text_input,
    dispatch_capture_char_for_state, flush_pending_capture_render, is_capture_overlay_active,
    is_text_input_active, normalize_modifier_vk, render_capture_overlay_frame,
    render_capture_overlay_frame_with_dirty, request_capture_redraw, resolve_capture_shortcut_vk,
    sync_capture_ime_state, sync_render_timer, sync_shortcut_hint_for_current_state,
};

thread_local! {
    /// 追踪 480ms 文本光标闪烁相位：仅当亮/灭状态真正翻转时才触发局部重绘，避免静止打字空转 60FPS。
    static LAST_TEXT_CARET_BLINK_PHASE: Cell<Option<bool>> = const { Cell::new(None) };
    /// 记录已由 16ms 渲染定时器同步过 Tooltip 的悬停坐标，防止停在工具栏空白缝隙时空转。
    static LAST_TOOLTIP_SYNC_PT: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

/// 轻量鼠标移动视觉快照：用于判定 `Selected` 态空白区移动是否零视觉变化从而 100% 跳过整屏重绘（#110）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct MouseMoveVisualSnap {
    pub(super) has_selection: bool,
    pub(super) dragging_any: bool,
    pub(super) hovered_handle: t3k_capture_grab::HitArea,
    pub(super) hovered_corner: Option<usize>,
    pub(super) hovered_toolbar_cmd: Option<ToolbarCommand>,
    pub(super) hovered_toolbar_custom_id: Option<&'static str>,
    pub(super) hovered_grip: bool,
    pub(super) hovered_size_hud: bool,
    pub(super) hovered_qr_chip: bool,
    pub(super) hovered_record_dock: bool,
    pub(super) tooltip_visible: bool,
    pub(super) popup_open: bool,
    pub(super) first_run_hovered: t3k_graphics::first_run_guide::FirstRunGuideHit,
    pub(super) hovered_snap_rect: Option<RectI>,
    pub(super) text_replace_hovered: Option<usize>,
    pub(super) needs_cursor_overlay: bool,
}

fn capture_mouse_move_visual_snap(
    ov: &CaptureOverlayMultiMonitor,
    st: &CaptureInteractionState,
    pt: (i32, i32),
) -> MouseMoveVisualSnap {
    let has_sel = current_selection_rect(ov).is_some();
    let dragging_any = is_pointer_drag_active(st)
        || ov.scene.dragging
        || ov.is_adjusting_selection
        || !st.multi_point_vertices.is_empty();
    let hit_btn = hit_test_toolbar_button(&st.last_toolbar_layout, pt);
    let hovered_toolbar_cmd = hit_btn.as_ref().map(|(_, b)| b.command);
    let hovered_toolbar_custom_id = hit_btn.as_ref().map(|(_, b)| b.custom_id);
    let p_f = PointF::new(pt.0 as f32, pt.1 as f32);
    let hovered_grip = st.last_toolbar_layout.grip_rect.is_valid()
        && st.last_toolbar_layout.grip_rect.contains_point(p_f);
    let hovered_size_hud = st.last_size_hud.outer_rect.is_valid()
        && st.last_size_hud.outer_rect.contains_point(p_f);
    let hovered_qr_chip =
        st.last_qr_chip.chip_rect.is_valid() && st.last_qr_chip.chip_rect.contains_point(p_f);
    let hovered_record_dock = st.last_record_mode_dock.dock_rect.is_valid()
        && st.last_record_mode_dock.dock_rect.contains_point(p_f);
    let show_loupe = !ov.is_modeless_session()
        && (!has_sel || ov.scene.dragging)
        && ov.scene.lifecycle == t3k_capture_grab::OverlayLifecycleState::Selecting;
    let tool_cursor_preview = matches!(
        ov.active_tool,
        Some(MarkupTool::Magnifier | MarkupTool::Eraser | MarkupTool::Number)
    ) || (matches!(
        ov.active_tool,
        Some(MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint)
    ) && ov.preferences.effect_freehand_mode);
    MouseMoveVisualSnap {
        has_selection: has_sel,
        dragging_any,
        hovered_handle: ov.hovered_handle,
        hovered_corner: st.hovered_corner_radius,
        hovered_toolbar_cmd,
        hovered_toolbar_custom_id,
        hovered_grip,
        hovered_size_hud,
        hovered_qr_chip,
        hovered_record_dock,
        tooltip_visible: ov.scene.active_popups.last_tooltip_rect.is_some(),
        popup_open: ov.active_popup.is_open(),
        first_run_hovered: ov.first_run_guide.hovered,
        hovered_snap_rect: ov.hovered_snap_rect,
        text_replace_hovered: ov.text_replace_session.as_ref().and_then(|s| s.hovered_index),
        needs_cursor_overlay: show_loupe
            || ov.runtime_prefs.show_crosshair
            || tool_cursor_preview
            || ov.active_popup.is_open(),
    }
}

/// 纯判断：Selected 态空白区无任何悬停/拖拽/光标特效变化时，完全跳过本帧重绘（#110）。
#[inline]
pub(super) fn should_skip_idle_selected_mousemove_redraw(
    before: &MouseMoveVisualSnap,
    after: &MouseMoveVisualSnap,
    hover_dec: &HoverMenuDecision,
) -> bool {
    before.has_selection
        && after.has_selection
        && !before.dragging_any
        && !after.dragging_any
        && !before.needs_cursor_overlay
        && !after.needs_cursor_overlay
        && before == after
        && matches!(hover_dec, HoverMenuDecision::NoChange)
}

/// 内部辅助：构造非模态覆盖层在**窗口局部坐标系**中的交互矩形集合（彻底修复 `[R-5]` 负坐标副屏穿透 + 侧边 4 钮穿透！）。
pub(super) fn collect_modeless_local_interactive_rects(
    ov: &CaptureOverlayMultiMonitor,
    size_hud_rect: RectF,
    side_bar_rect: RectF,
) -> Vec<RectI> {
    let ox = ov.virtual_bounds.left;
    let oy = ov.virtual_bounds.top;
    let shift_i = |r: RectI| RectI::new(r.left - ox, r.top - oy, r.right - ox, r.bottom - oy);
    let shift_f = |r: RectF| {
        if r.is_valid() {
            RectF::new(
                r.left - ox as f32,
                r.top - oy as f32,
                r.right - ox as f32,
                r.bottom - oy as f32,
            )
        } else {
            RectF::default()
        }
    };
    let sel_local = current_selection_rect(ov).map(shift_i).unwrap_or_default();
    let mut rects = collect_modeless_interactive_rects(&ModelessOverlayLayoutSnapshot {
        surface_width: ov.virtual_bounds.width(),
        surface_height: ov.virtual_bounds.height(),
        dpi_scale: ov.scene.dpi_scale.max(1.0),
        selection_rect: sel_local,
        beauty_shell_enabled: ov.beauty_shell.enabled,
        beauty_shell_padding: ov.beauty_shell.padding,
        primary_toolbar_rect: shift_f(ov.scene.primary_toolbar_rect),
        secondary_toolbar_rect: ov
            .scene
            .secondary_toolbar_rect
            .is_valid()
            .then(|| shift_f(ov.scene.secondary_toolbar_rect)),
        selection_side_rect: side_bar_rect.is_valid().then(|| shift_f(side_bar_rect)),
        size_hud_rect: size_hud_rect.is_valid().then(|| shift_f(size_hud_rect)),
        ..Default::default()
    });
    ov.active_popup.for_each_active_popup_rect(|pr| {
        let rf = shift_f(pr.into());
        if rf.is_valid() {
            rects.push(RectI::new(
                rf.left.floor() as i32,
                rf.top.floor() as i32,
                rf.right.ceil() as i32,
                rf.bottom.ceil() as i32,
            ));
        }
    });
    rects
}

/// 非模态覆盖层 `SetWindowRgn` 计算计划（纯锁内计算与锁外 Win32 应用物理隔离，杜绝同步重入死锁）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ModelessRegionPlan {
    Skip,
    Relax,
    Rects(Vec<RectI>),
}

/// 纯锁内计算非模态覆盖层 HRGN 计划（0 Win32 调用，绝不触发重入）。
pub(super) fn plan_modeless_window_region(
    ov: &CaptureOverlayMultiMonitor,
    st: &CaptureInteractionState,
    size_hud_rect: RectF,
) -> ModelessRegionPlan {
    if !ov.is_modeless_session() {
        return ModelessRegionPlan::Skip;
    }
    let style_slider_drag = matches!(
        st.dragging_slider,
        Some(SliderDragTarget::StylePopover { .. })
    );
    let popup_slider_drag = matches!(
        st.dragging_slider,
        Some(SliderDragTarget::SliderPopup { .. } | SliderDragTarget::BeautyPaddingDropdown { .. })
    );
    let flags = ModelessInteractionFlags {
        dragging_selection: st.dragging_select || ov.scene.dragging,
        adjusting_selection: ov.is_adjusting_selection
            || st.resizing_handle != t3k_capture_grab::HitArea::None,
        marking: st.drawing_markup || !st.multi_point_vertices.is_empty(),
        manipulating_element: st.dragging_element_id.is_some(),
        adjusting_corner_radius: st.dragging_corner_radius.is_some(),
        dragging_toolbar: st.dragging_toolbar || st.alt_inline_drag.active,
        erasing_stroke: st.drawing_markup && ov.active_tool == Some(MarkupTool::Eraser),
        selecting_text: st.dragging_text_selection,
        dragging_modeless_pin: st.modeless_alt_dragging,
        toolbar_button_pressed: st.pressed_toolbar_cmd.is_some(),
        customizer_inline_drag: st.customizer_pointer_active || is_customizer_dragging(),
        style_popover_slider_drag: style_slider_drag,
        slider_popup_drag: popup_slider_drag,
    };
    if should_relax_modeless_hit_region(&flags) || is_modal_system_dialog_active() {
        return ModelessRegionPlan::Relax;
    }
    let local_rects = collect_modeless_local_interactive_rects(
        ov,
        size_hud_rect,
        st.last_toolbar_layout.side_bar_rect,
    );
    if local_rects.is_empty() {
        ModelessRegionPlan::Relax
    } else {
        ModelessRegionPlan::Rects(local_rects)
    }
}

thread_local! {
    static LAST_MODELESS_REGION_STATE: RefCell<Option<(isize, ModelessRegionPlan)>> =
        const { RefCell::new(None) };
}

/// 清空非模态 `SetWindowRgn` 脏比对缓存（会话关闭、重建 HWND 或新会话启动时调用）。
pub(super) fn reset_modeless_region_cache() {
    LAST_MODELESS_REGION_STATE.with(|c| *c.borrow_mut() = None);
}

/// 锁外执行 Win32 `SetWindowRgn`（`SetWindowRgn` 会同步派发 `WM_WINDOWPOSCHANGING/WM_NCCALCSIZE`，必须在释锁后调用）。
/// 内置 `(hwnd, plan)` 脏比对缓存：连续帧区域计划未变（如画笔拖拽连续 Relax 或静止态）直接 0 syscall 秒退！
pub(super) fn apply_modeless_window_region(hwnd: HWND, plan: ModelessRegionPlan) {
    if hwnd.0.is_null() {
        return;
    }
    if plan == ModelessRegionPlan::Skip {
        return;
    }
    let hwnd_key = hwnd.0 as isize;
    let unchanged = LAST_MODELESS_REGION_STATE.with(|cell| {
        cell.borrow()
            .as_ref()
            .is_some_and(|(h, prev)| *h == hwnd_key && *prev == plan)
    });
    if unchanged {
        return;
    }
    match &plan {
        ModelessRegionPlan::Skip => return,
        ModelessRegionPlan::Relax => unsafe {
            let _ = SetWindowRgn(hwnd, None, false);
        },
        ModelessRegionPlan::Rects(local_rects) => unsafe {
            let mut combined: HRGN = HRGN::default();
            for r in local_rects {
                let piece = CreateRectRgn(r.left, r.top, r.right, r.bottom);
                if piece.is_invalid() {
                    continue;
                }
                if combined.is_invalid() {
                    combined = piece;
                } else {
                    let _ = CombineRgn(Some(combined), Some(combined), Some(piece), RGN_OR);
                    let _ = DeleteObject(piece.into());
                }
            }
            if !combined.is_invalid() {
                let ok = SetWindowRgn(hwnd, Some(combined), false);
                if ok == 0 {
                    let _ = DeleteObject(combined.into());
                }
            }
        },
    }
    LAST_MODELESS_REGION_STATE.with(|cell| {
        *cell.borrow_mut() = Some((hwnd_key, plan));
    });
}

/// 判定非模态二次标注点是否处于交互区（否则 `HTTRANSPARENT` 原生穿透至背后桌面窗，支持负坐标副屏与侧边 4 钮，[R-5]）。
pub fn is_modeless_point_interactive(
    ov: &CaptureOverlayMultiMonitor,
    size_hud_rect: RectF,
    pt: (i32, i32),
) -> bool {
    let side_bar = INTERACTION_STATE.with(|s| s.borrow().last_toolbar_layout.side_bar_rect);
    is_modeless_point_interactive_with_side(ov, size_hud_rect, side_bar, pt)
}

pub fn is_modeless_point_interactive_with_side(
    ov: &CaptureOverlayMultiMonitor,
    size_hud_rect: RectF,
    side_bar_rect: RectF,
    pt: (i32, i32),
) -> bool {
    let local_pt = (pt.0 - ov.virtual_bounds.left, pt.1 - ov.virtual_bounds.top);
    let rects = collect_modeless_local_interactive_rects(ov, size_hud_rect, side_bar_rect);
    rects
        .into_iter()
        .any(|r| local_pt.0 >= r.left && local_pt.0 <= r.right && local_pt.1 >= r.top && local_pt.1 <= r.bottom)
}

#[inline]
fn update_capture_cursor_for_point(pt: (i32, i32)) {
    INTERACTION_STATE.with(|s| {
        let st = s.borrow();
        if let Ok(g) = CaptureOverlayMultiMonitor::global().lock() {
            apply_capture_cursor(&g, &st, pt);
        }
    });
}

#[inline]
fn update_capture_cursor_now() {
    let mut cursor_pt = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut cursor_pt);
    }
    update_capture_cursor_for_point((cursor_pt.x, cursor_pt.y));
}

#[inline]
fn client_lparam_to_screen(hwnd: HWND, lparam: LPARAM) -> POINT {
    let mut pt = POINT {
        x: (lparam.0 & 0xFFFF) as i16 as i32,
        y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
    };
    unsafe {
        let _ = ClientToScreen(hwnd, &mut pt);
    }
    pt
}

fn dispatch_mouse_action_outcome(hwnd: HWND, outcome: MouseDownOutcome, pt: (i32, i32)) {
    match outcome {
        MouseDownOutcome::InvokeId(id) => {
            handle_toolbar_invoke(id);
        }
        MouseDownOutcome::InvokeCommand(cmd) => {
            dispatch_mouse_action_outcome(
                hwnd,
                MouseDownOutcome::InvokeCommandWithAnchor {
                    cmd,
                    anchor: RectF::default(),
                    from_primary: false,
                },
                pt,
            );
        }
        MouseDownOutcome::InvokeCommandWithAnchor {
            cmd,
            anchor,
            from_primary,
        } => {
            let exec = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .map(|mut g| apply_toolbar_command_with_anchor(&mut g, cmd, anchor, from_primary))
                .unwrap_or(ToolbarExecResult::Done);
            match exec {
                ToolbarExecResult::InvokeId(id) => {
                    handle_toolbar_invoke(id);
                }
                ToolbarExecResult::OpenCustomColor(kind) => {
                    open_custom_color_for_channel(hwnd, kind);
                }
                ToolbarExecResult::Done => {
                    sync_capture_ime_state(hwnd, current_allow_text_input(), false);
                    render_capture_overlay_frame();
                    sync_shortcut_hint_for_current_state();
                    sync_render_timer(hwnd);
                    update_capture_cursor_for_point(pt);
                }
            }
        }
        MouseDownOutcome::OpenCustomColor(kind) => {
            open_custom_color_for_channel(hwnd, kind);
        }
        MouseDownOutcome::CloseWithCommit => {
            close_capture_overlay_with_reason("commit");
        }
        MouseDownOutcome::CloseWithCancel => {
            handle_toolbar_invoke(23);
        }
        MouseDownOutcome::Handled => {
            sync_capture_ime_state(hwnd, current_allow_text_input(), false);
            render_capture_overlay_frame();
            sync_shortcut_hint_for_current_state();
            sync_render_timer(hwnd);
            update_capture_cursor_for_point(pt);
        }
    }
}

/// 打开系统拾色器（[3.10] 接入 `open_system_color_picker_ex` 定位置顶 Hook、Esc 拦截清洗与自定义色落盘）。
fn open_custom_color_for_channel(hwnd: HWND, kind: t3k_capture_markup::StylePopoverType) {
    let (init_col, anchor_center, tb_top, tb_bottom) = CaptureOverlayMultiMonitor::global()
        .lock()
        .ok()
        .map(|g| {
            let col = if kind == t3k_capture_markup::StylePopoverType::None {
                g.preferences.current_color
            } else {
                style_popover_active_color(&g, kind)
            };
            let bar = if g.scene.secondary_toolbar_rect.is_valid() {
                g.scene.secondary_toolbar_rect
            } else {
                g.scene.primary_toolbar_rect
            };
            let cx = ((bar.left + bar.right) * 0.5).round() as i32;
            let cy = ((bar.top + bar.bottom) * 0.5).round() as i32;
            (col, (cx, cy), bar.top.round() as i32, bar.bottom.round() as i32)
        })
        .unwrap_or((t3k_capture_markup::MarkupColor::RED, (640, 480), 440, 484));

    if let Some(chosen) = open_system_color_picker_ex(hwnd, init_col, anchor_center, tb_top, tb_bottom)
        && let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock()
    {
        g.preferences.has_custom_color = true;
        g.preferences.custom_color = chosen;
        if kind == t3k_capture_markup::StylePopoverType::None {
            apply_user_pref_edit(&mut g, false, |p| {
                if p.current_tool == MarkupTool::Magnifier {
                    p.current_magnifier_color = chosen;
                }
                p.current_color = chosen;
            });
        } else {
            apply_color_to_style_channel(&mut g, kind, chosen, true);
        }
        let _ = save_all_capture_prefs_from_overlay(&g);
        g.prefs_dirty = false;
        g.prefs_dirty_since_ms = 0;
    }
    render_capture_overlay_frame();
    update_capture_cursor_now();
}

pub(super) unsafe extern "system" fn capture_overlay_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if is_capture_overlay_active() {
        let pt_opt = matches!(
            msg,
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_LBUTTONUP | WM_RBUTTONUP
        )
        .then(|| {
            let p = client_lparam_to_screen(hwnd, lparam);
            (p.x, p.y)
        });
        if let Some(collage_out) =
            collage_capture::try_handle_collage_window_msg(hwnd, msg, wparam, lparam, pt_opt)
        {
            collage_capture::execute_collage_outcome(hwnd, collage_out);
            if let Some(pt) = pt_opt {
                update_capture_cursor_for_point(pt);
            }
            return LRESULT(0);
        }
    }
    match msg {
        m if m == CAPTURE_ELEMENT_REFINED_MSG => {
            if is_capture_overlay_active() {
                let updated = INTERACTION_STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    CaptureOverlayMultiMonitor::global()
                        .lock()
                        .ok()
                        .is_some_and(|mut g| {
                            if let Some(res) = g.detector.consume_refined_result() {
                                apply_async_refined_hierarchy(&mut g, &mut st, res)
                            } else {
                                false
                            }
                        })
                });
                if updated {
                    render_capture_overlay_frame();
                }
            }
            LRESULT(0)
        }
        WM_APP_TRANSLATE_READY => {
            render_capture_overlay_frame();
            LRESULT(0)
        }
        WM_APP_OPEN_BINDING_POPUP => {
            flush_scheduled_binding_popup_open();
            LRESULT(0)
        }
        // [2.12] 键盘管线防抢焦：拦截 SC_KEYMENU / SC_CONTEXTHELP 与 WM_HELP
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(1),
        WM_DPICHANGED | WM_DISPLAYCHANGE => {
            // [2.13] 动态显示拓扑刷新
            if is_capture_overlay_active() {
                let full_bounds = full_virtual_screen_rect();
                let topo = enumerate_monitor_topology(full_bounds);
                if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                    g.monitor_works = topo.monitor_works.clone();
                    g.scene.dpi_scale = topo
                        .physical_dpi_scale_for_point(g.cursor_pos)
                        .clamp(1.0, 4.0);
                    g.monitor_topology = Some(topo);
                    g.locked_toolbar_anchor = None;
                }
                crate::capture::live_window::scene_render::clear_toolbar_layout_cache();
                CAPTURE_FLIP_DIRTY_TRACKER.with(|t| t.borrow_mut().reset());
                render_capture_overlay_frame();
                sync_shortcut_hint_for_current_state();
            }
            LRESULT(0)
        }
        WM_NCHITTEST => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let size_hud_rect = INTERACTION_STATE.with(|s| s.borrow().last_size_hud.outer_rect);
            let side_rc = INTERACTION_STATE.with(|s| s.borrow().last_toolbar_layout.side_bar_rect);
            if let Ok(g) = CaptureOverlayMultiMonitor::global().lock() {
                if g.is_modeless_session() {
                    if !is_modeless_point_interactive_with_side(&g, size_hud_rect, side_rc, (x, y))
                    {
                        return LRESULT(HTTRANSPARENT as isize);
                    }
                } else if g.is_live_passthrough()
                    && let Some(sel) = current_selection_rect(&g)
                {
                    let pt_f = PointF::new(x as f32, y as f32);
                    let in_chrome = g.scene.primary_toolbar_rect.contains_point(pt_f)
                        || g.scene.secondary_toolbar_rect.contains_point(pt_f)
                        || side_rc.contains_point(pt_f)
                        || g.active_popup.is_point_blocked(pt_f.x, pt_f.y)
                        || size_hud_rect.contains_point(pt_f);
                    let inset = 10;
                    if sel.width() > inset * 2
                        && sel.height() > inset * 2
                        && x > sel.left + inset
                        && x < sel.right - inset
                        && y > sel.top + inset
                        && y < sel.bottom - inset
                        && !in_chrome
                    {
                        return LRESULT(HTTRANSPARENT as isize);
                    }
                }
            }
            LRESULT(HTCLIENT as isize)
        }
        WM_ACCESSIBILITY_INVOKE_TOOLBAR => {
            let entered = TOOLBAR_INVOKE_IN_FLIGHT.with(|flag| {
                if flag.get() {
                    false
                } else {
                    flag.set(true);
                    true
                }
            });
            if !entered {
                return LRESULT(0);
            }
            struct ToolbarInvokeReentrancyReset;
            impl Drop for ToolbarInvokeReentrancyReset {
                fn drop(&mut self) {
                    TOOLBAR_INVOKE_IN_FLIGHT.with(|flag| flag.set(false));
                }
            }
            let _reentrancy_guard = ToolbarInvokeReentrancyReset;

            const WM_MOUSE_FIRST: u32 = 0x0200;
            const WM_MOUSE_LAST: u32 = 0x020E;
            const MAX_DRAINED_MOUSE_MSGS: usize = 256;
            let mut pending = MSG::default();
            for _ in 0..MAX_DRAINED_MOUSE_MSGS {
                if !can_dispatch_toolbar_invoke(hwnd) {
                    return LRESULT(0);
                }
                if !unsafe {
                    PeekMessageW(
                        &mut pending,
                        Some(hwnd),
                        WM_MOUSE_FIRST,
                        WM_MOUSE_LAST,
                        PM_REMOVE,
                    )
                }
                .as_bool()
                {
                    break;
                }
                if !can_dispatch_toolbar_invoke(hwnd) {
                    return LRESULT(0);
                }
                unsafe {
                    let _ = TranslateMessage(&pending);
                    DispatchMessageW(&pending);
                }
            }
            if !can_dispatch_toolbar_invoke(hwnd) {
                return LRESULT(0);
            }
            handle_toolbar_invoke(wparam.0);
            LRESULT(0)
        }
        WM_SETFOCUS => {
            if is_capture_overlay_active() {
                sync_capture_ime_state(hwnd, current_allow_text_input(), true);
            }
            LRESULT(0)
        }
        WM_IME_SETCONTEXT => {
            let mut next_lparam = lparam.0;
            if !current_allow_text_input() {
                next_lparam &= !((ISC_SHOWUICOMPOSITIONWINDOW | ISC_SHOWUIALLCANDIDATEWINDOW) as isize);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, LPARAM(next_lparam)) }
        }
        WM_IME_STARTCOMPOSITION => {
            if !current_allow_text_input() {
                cancel_active_composition_if_any(hwnd);
                return LRESULT(0);
            }
            let ime_pt = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .and_then(|g| text_ime::compute_ime_composition_client_point(&g));
            if let Some(pt) = ime_pt {
                text_ime::apply_ime_composition_window(hwnd, pt);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_IME_COMPOSITION => {
            if !current_allow_text_input() {
                cancel_active_composition_if_any(hwnd);
                return LRESULT(0);
            }
            let result_text = text_ime::read_ime_composition_result_string(hwnd, lparam.0);
            let (consumed, dirty_rect, ime_pt) = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .map(|mut g| {
                    let prev_box = text_ime::active_inline_text_box_screen(&g);
                    let ok = result_text
                        .as_deref()
                        .is_some_and(|txt| text_ime::apply_ime_composition_result_text(&mut g, txt));
                    let next_ime_pt = text_ime::compute_ime_composition_client_point(&g);
                    let dirty = if ok {
                        let curr_box = text_ime::active_inline_text_box_screen(&g);
                        compute_inline_text_dirty_rect(
                            prev_box,
                            curr_box,
                            g.scene.dpi_scale,
                            g.virtual_bounds,
                        )
                    } else {
                        None
                    };
                    (ok, dirty, next_ime_pt)
                })
                .unwrap_or((false, None, None));
            if let Some(pt) = ime_pt {
                text_ime::apply_ime_composition_window(hwnd, pt);
            }
            if consumed {
                render_capture_overlay_frame_with_dirty(dirty_rect);
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_IME_ENDCOMPOSITION => {
            if !current_allow_text_input() {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_IME_CHAR => {
            if !current_allow_text_input() || text_ime::should_suppress_ime_char() {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let mods = query_and_heal_live_modifiers_win32(msg, lparam.0);
            let is_auto_repeat = ((lparam.0 as usize) & (1usize << 30)) != 0;
            let allow_text = current_allow_text_input();
            sync_capture_ime_state(hwnd, allow_text, false);
            let raw_vk = wparam.0 as u16;
            // SendInput(KEYEVENTF_UNICODE) 走 VK_PACKET (0xE7) -> TranslateMessage -> WM_CHAR，
            // 绝不可在此拦截、改写或吞掉，直接透传交由后续 WM_CHAR 消费。
            if raw_vk == VK_PACKET.0 {
                return LRESULT(0);
            }
            let vk = resolve_capture_shortcut_vk(hwnd, raw_vk, lparam.0, allow_text);

            // Alt+F4 安全退出截屏，其余 WM_SYSKEYDOWN 彻底吞掉杜绝系统菜单抢焦/蜂鸣（[2.12]）
            if msg == WM_SYSKEYDOWN && mods.alt && vk == VK_F4.0 {
                handle_toolbar_invoke(23);
                return LRESULT(0);
            }

            let (outcome, still_text_input, text_dirty_rect, ime_pt) = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| {
                        let prev_box = allow_text
                            .then(|| text_ime::active_inline_text_box_screen(&g))
                            .flatten();
                        let out = handle_key_down_ex(
                            &mut g,
                            &mut st,
                            vk,
                            mods.ctrl,
                            mods.shift,
                            mods.alt,
                            mods.win,
                            is_auto_repeat,
                        );
                        let still_txt = is_text_input_active(&g);
                        let next_ime_pt = if allow_text && still_txt && matches!(out, KeyOutcome::Redraw)
                        {
                            text_ime::compute_ime_composition_client_point(&g)
                        } else {
                            None
                        };
                        let dirty = if allow_text && still_txt {
                            let curr_box = text_ime::active_inline_text_box_screen(&g);
                            compute_inline_text_dirty_rect(
                                prev_box,
                                curr_box,
                                g.scene.dpi_scale,
                                g.virtual_bounds,
                            )
                        } else {
                            None
                        };
                        (out, still_txt, dirty, next_ime_pt)
                    })
                    .unwrap_or((KeyOutcome::Ignored, false, None, None))
            });
            if let Some(pt) = ime_pt {
                text_ime::apply_ime_composition_window(hwnd, pt);
            }
            sync_capture_ime_state(hwnd, still_text_input, false);
            match outcome {
                KeyOutcome::CloseOverlay => {
                    let is_modeless = CaptureOverlayMultiMonitor::global()
                        .lock()
                        .ok()
                        .is_some_and(|g| g.is_modeless_session());
                    if is_modeless {
                        cancel_modeless_session_if_any();
                    } else {
                        close_capture_overlay_with_reason("esc");
                    }
                }
                KeyOutcome::CloseOverlayAfterColorCopy => {
                    close_capture_overlay_with_reason("commit");
                }
                KeyOutcome::InvokeCommand(cmd_id) => handle_toolbar_invoke(cmd_id),
                KeyOutcome::ToggleHintExpand => {
                    toggle_shortcut_hint_expanded();
                    sync_shortcut_hint_for_current_state();
                    update_capture_cursor_now();
                }
                KeyOutcome::Redraw => {
                    // #110 内联文本编辑态且上下文未切换：走局部脏区重绘，绝不调用 sync_shortcut_hint_for_current_state()！
                    if allow_text && still_text_input {
                        render_capture_overlay_frame_with_dirty(text_dirty_rect);
                    } else {
                        render_capture_overlay_frame();
                        sync_shortcut_hint_for_current_state();
                        update_capture_cursor_now();
                    }
                    sync_render_timer(hwnd);
                }
                KeyOutcome::Ignored => {}
            }
            LRESULT(0)
        }
        WM_KEYUP | WM_SYSKEYUP => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let mods = query_and_heal_live_modifiers_win32(msg, lparam.0);
            let vk = normalize_modifier_vk(wparam.0 as u16);
            let outcome = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| handle_key_up(&mut g, &mut st, vk, mods.ctrl, mods.alt))
                    .unwrap_or(KeyOutcome::Ignored)
            });
            if matches!(outcome, KeyOutcome::Redraw) {
                render_capture_overlay_frame();
            } else if vk == VK_CONTROL.0 {
                render_capture_overlay_frame();
                update_capture_cursor_now();
            }
            LRESULT(0)
        }
        WM_CHAR => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            if wparam.0 == VK_ESCAPE.0 as usize {
                return LRESULT(0);
            }
            let (handled, dirty_rect, ime_pt) = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .map(|mut g| {
                    let prev_box = text_ime::active_inline_text_box_screen(&g);
                    let ok = dispatch_capture_char_for_state(&mut g, wparam.0 as u32);
                    if ok {
                        let next_ime_pt = text_ime::compute_ime_composition_client_point(&g);
                        let curr_box = text_ime::active_inline_text_box_screen(&g);
                        let dirty = compute_inline_text_dirty_rect(
                            prev_box,
                            curr_box,
                            g.scene.dpi_scale,
                            g.virtual_bounds,
                        );
                        (true, dirty, next_ime_pt)
                    } else {
                        (false, None, None)
                    }
                })
                .unwrap_or((false, None, None));
            // 严格在释锁后调用 Win32 ImmSetCompositionWindow，彻底根治同步派发 WM_IME_NOTIFY 重入死锁！
            if let Some(pt) = ime_pt {
                text_ime::apply_ime_composition_window(hwnd, pt);
            }
            if handled {
                render_capture_overlay_frame_with_dirty(dirty_rect);
            }
            LRESULT(0)
        }
        WM_SETCURSOR => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            if (lparam.0 & 0xFFFF) as u32 == HTCLIENT {
                update_capture_cursor_now();
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_ACTIVATE => {
            let state = (wparam.0 & 0xFFFF) as u32;
            if state == WA_INACTIVE
                && is_capture_overlay_active()
                && !is_modal_system_dialog_active()
                && !is_binding_popup_open()
            {
                let other_hwnd = HWND(lparam.0 as *mut _);
                let owned = !other_hwnd.0.is_null()
                    && (other_hwnd == hwnd
                        || unsafe { GetWindow(other_hwnd, GW_OWNER) }.ok() == Some(hwnd));
                let should_reclaim = CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .is_some_and(|g| g.should_reclaim_focus(owned, false));
                if should_reclaim {
                    let _ = crate::native_win::claim_modal_overlay_foreground(hwnd);
                    // [2.12] 20ms × 4 失焦补偿定时器
                    FOCUS_RECLAIM_ATTEMPTS.store(FOCUS_RECLAIM_MAX_ATTEMPTS, Ordering::Release);
                    unsafe {
                        let _ = SetTimer(
                            Some(hwnd),
                            FOCUS_RECLAIM_TIMER_ID,
                            FOCUS_RECLAIM_INTERVAL_MS,
                            None,
                        );
                    }
                }
            } else if state != WA_INACTIVE {
                FOCUS_RECLAIM_ATTEMPTS.store(0, Ordering::Release);
                unsafe {
                    let _ = KillTimer(Some(hwnd), FOCUS_RECLAIM_TIMER_ID);
                }
            }
            LRESULT(0)
        }
        WM_TIMER => {
            if wparam.0 == FOCUS_RECLAIM_TIMER_ID {
                let left = FOCUS_RECLAIM_ATTEMPTS.load(Ordering::Acquire);
                let fg_is_self = unsafe { GetForegroundWindow() } == hwnd;
                if left == 0
                    || fg_is_self
                    || !is_capture_overlay_active()
                    || is_modal_system_dialog_active()
                    || is_binding_popup_open()
                {
                    FOCUS_RECLAIM_ATTEMPTS.store(0, Ordering::Release);
                    unsafe {
                        let _ = KillTimer(Some(hwnd), FOCUS_RECLAIM_TIMER_ID);
                    }
                } else {
                    FOCUS_RECLAIM_ATTEMPTS.store(left - 1, Ordering::Release);
                    let _ = crate::native_win::claim_modal_overlay_foreground(hwnd);
                }
                return LRESULT(0);
            }
            if wparam.0 == crate::capture::live_window::gpu_freeze::GPU_MATERIALIZE_TIMER_ID {
                unsafe {
                    let _ = KillTimer(
                        Some(hwnd),
                        crate::capture::live_window::gpu_freeze::GPU_MATERIALIZE_TIMER_ID,
                    );
                }
                if is_capture_overlay_active()
                    && let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock()
                {
                    let _ = crate::capture::live_window::gpu_freeze::ensure_capture_frozen_cpu_materialized(&mut g);
                }
                return LRESULT(0);
            }
            if wparam.0 == PACING_TAIL_TIMER_ID {
                PACING_TAIL_TIMER_ACTIVE.store(false, Ordering::Release);
                unsafe {
                    let _ = KillTimer(Some(hwnd), PACING_TAIL_TIMER_ID);
                }
                if is_capture_overlay_active() && NEEDS_RENDER.load(Ordering::Acquire) {
                    flush_pending_capture_render();
                }
                return LRESULT(0);
            }
            if wparam.0 == RENDER_TIMER_ID {
                if !is_capture_overlay_active() {
                    sync_render_timer(hwnd);
                    return LRESULT(0);
                }
                let now = now_epoch_ms();
                let dt_sec = LAST_SPRING_TICK_MS.with(|c| {
                    let prev = c.replace(now);
                    if prev == 0 || now <= prev {
                        0.016f32
                    } else {
                        ((now - prev) as f32 / 1000.0).clamp(0.001, 0.05)
                    }
                });
                let mut need_redraw = NEEDS_RENDER.load(Ordering::Acquire);
                let mut text_caret_dirty: Option<RectI> = None;
                let mut debounced_prefs_snap: Option<CapturePrefsFlushSnapshot> = None;
                if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                    // D-08：属性更改 150ms 防抖异步原子落盘（防异常退出丢配置且不阻塞渲染主循环）
                    if g.prefs_dirty && now.saturating_sub(g.prefs_dirty_since_ms) >= 150 {
                        g.prefs_dirty = false;
                        g.prefs_dirty_since_ms = 0;
                        debounced_prefs_snap = Some(CapturePrefsFlushSnapshot::capture_from(&g));
                    }
                    if !g.loupe_toast_text.is_empty()
                        && g.loupe_toast_until_ms > 0
                        && now >= g.loupe_toast_until_ms
                    {
                        g.loupe_toast_text.clear();
                        g.loupe_toast_until_ms = 0;
                        need_redraw = true;
                    }
                    if !g.hierarchy_badge_text.is_empty() && g.hierarchy_badge_until_ms > 0 {
                        if now >= g.hierarchy_badge_until_ms + 320 {
                            g.hierarchy_badge_text.clear();
                            g.hierarchy_badge_until_ms = 0;
                            need_redraw = true;
                        } else if now >= g.hierarchy_badge_until_ms {
                            need_redraw = true;
                        }
                    }
                    if g.spring_animator.active {
                        let _ = g.spring_animator.step(dt_sec);
                        need_redraw = true;
                    }
                    if is_text_input_active(&g) && !need_redraw {
                        let blink_origin = g
                            .inline_text_edit
                            .as_ref()
                            .map_or(0, |ie| ie.blink_start_ms);
                        let phase = ((now.saturating_sub(blink_origin) / 480) % 2) == 0;
                        let changed = LAST_TEXT_CARET_BLINK_PHASE
                            .with(|c| c.replace(Some(phase)) != Some(phase));
                        if changed {
                            let bx = text_ime::active_inline_text_box_screen(&g);
                            text_caret_dirty = compute_inline_text_dirty_rect(
                                bx,
                                bx,
                                g.scene.dpi_scale,
                                g.virtual_bounds,
                            );
                            need_redraw = true;
                        }
                    } else if !is_text_input_active(&g) {
                        LAST_TEXT_CARET_BLINK_PHASE.with(|c| c.set(None));
                    }
                    // 若光标位于工具栏但尚未渲染微晶 Tooltip，确保本拍触发一次保底重绘（同坐标仅一次，避免空白缝隙空转）
                    if !need_redraw
                        && !g.active_popup.is_open()
                        && !g.scene.dragging
                        && !g.is_adjusting_selection
                        && g.scene.active_popups.last_tooltip_rect.is_none()
                    {
                        let cf = PointF::new(g.cursor_pos.0 as f32, g.cursor_pos.1 as f32);
                        let on_bar = (g.scene.primary_toolbar_rect.is_valid()
                            && g.scene.primary_toolbar_rect.contains_point(cf))
                            || (g.scene.secondary_toolbar_rect.is_valid()
                                && g.scene.secondary_toolbar_rect.contains_point(cf));
                        if on_bar
                            && LAST_TOOLTIP_SYNC_PT.with(|c| c.replace(Some(g.cursor_pos)))
                                != Some(g.cursor_pos)
                        {
                            need_redraw = true;
                        }
                    } else if g.scene.active_popups.last_tooltip_rect.is_some() {
                        LAST_TOOLTIP_SYNC_PT.with(|c| c.set(None));
                    }
                }
                if let Some(snap) = debounced_prefs_snap {
                    flush_capture_prefs_snapshot_async(snap);
                }
                if NEEDS_RENDER.load(Ordering::Acquire) {
                    flush_pending_capture_render();
                } else if need_redraw {
                    render_capture_overlay_frame_with_dirty(text_caret_dirty);
                } else {
                    sync_render_timer(hwnd);
                }
                return LRESULT(0);
            }
            if wparam.0 == HOVER_MENU_TIMER_ID && is_capture_overlay_active() {
                let mut cur = POINT::default();
                unsafe {
                    let _ = GetCursorPos(&mut cur);
                }
                let decision = INTERACTION_STATE.with(|s| {
                    let st = s.borrow();
                    CaptureOverlayMultiMonitor::global()
                        .lock()
                        .ok()
                        .map(|mut g| {
                            let mon = resolve_monitor_work_for_point(
                                (cur.x, cur.y),
                                &g.monitor_works,
                                g.virtual_bounds,
                            );
                            let (m, c) = if g.active_popup.is_open() {
                                let anc = if g.popup_anchor_rect.is_valid() {
                                    g.popup_anchor_rect
                                } else {
                                    st.last_toolbar_layout.secondary_rect
                                };
                                let (mr, cr, _) = layout_active_popup_full(&g, anc, mon);
                                (mr.into(), cr.map(Into::into))
                            } else {
                                (RectF::default(), None)
                            };
                            let popup_open = g.active_popup.is_open();
                            let dec = g.hover_menu.on_timer_tick(
                                PointF::new(cur.x as f32, cur.y as f32),
                                m,
                                c,
                                popup_open,
                                mon.dpi_scale,
                                now_epoch_ms(),
                            );
                            match dec {
                                HoverMenuDecision::OpenNow {
                                    target,
                                    anchor_rect,
                                    opened_by_hover,
                                } => {
                                    open_hover_menu_target(
                                        &mut g,
                                        target,
                                        anchor_rect,
                                        opened_by_hover,
                                    );
                                }
                                HoverMenuDecision::CloseNow => {
                                    g.close_all_popups(true);
                                }
                                _ => {}
                            }
                            dec
                        })
                        .unwrap_or(HoverMenuDecision::CancelTimer)
                });
                match decision {
                    HoverMenuDecision::ArmTimerMs(ms) => unsafe {
                        let _ = SetTimer(Some(hwnd), HOVER_MENU_TIMER_ID, ms.max(15), None);
                    },
                    HoverMenuDecision::CancelTimer
                    | HoverMenuDecision::OpenNow { .. }
                    | HoverMenuDecision::CloseNow => unsafe {
                        let _ = KillTimer(Some(hwnd), HOVER_MENU_TIMER_ID);
                    },
                    HoverMenuDecision::NoChange => {}
                }
                if matches!(
                    decision,
                    HoverMenuDecision::OpenNow { .. } | HoverMenuDecision::CloseNow
                ) {
                    render_capture_overlay_frame();
                    update_capture_cursor_now();
                }
                return LRESULT(0);
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let pt = client_lparam_to_screen(hwnd, lparam);
            let phys_lbtn_down = (unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000) != 0;
            let (outcome, need_capture) = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                let out = CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| handle_left_button_down(&mut g, &mut st, (pt.x, pt.y)))
                    .unwrap_or(MouseDownOutcome::Handled);
                let drag_started = is_pointer_drag_active(&st);
                st.synthetic_postmessage_drag = drag_started && !phys_lbtn_down;
                (out, drag_started && phys_lbtn_down)
            });
            if need_capture && unsafe { GetCapture() } != hwnd {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            if INTERACTION_STATE.with(|s| is_pointer_drag_active(&s.borrow())) {
                drag_sprite::set_capture_high_res_timer_boost(true);
            }
            dispatch_mouse_action_outcome(hwnd, outcome, (pt.x, pt.y));
            LRESULT(0)
        }
        WM_LBUTTONDBLCLK => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let pt = client_lparam_to_screen(hwnd, lparam);
            let outcome = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| handle_left_button_double_click(&mut g, &mut st, (pt.x, pt.y)))
                    .unwrap_or(DoubleClickOutcome::Ignored)
            });
            match outcome {
                DoubleClickOutcome::InvokeCommand(cmd_id) => handle_toolbar_invoke(cmd_id),
                DoubleClickOutcome::Redraw => {
                    sync_capture_ime_state(hwnd, current_allow_text_input(), false);
                    render_capture_overlay_frame();
                    sync_shortcut_hint_for_current_state();
                    sync_render_timer(hwnd);
                    update_capture_cursor_for_point((pt.x, pt.y));
                }
                DoubleClickOutcome::Ignored => {}
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            // 1:1 对齐 `main:CaptureOverlay.cpp:2438-2441`：自由画笔/荧光笔/橡皮擦/自由涂抹绘制态禁止合批（防折线），
            // 其余拖拽交互合并最多 32 条同按压态连续 WM_MOUSEMOVE 杜绝 1000Hz 鼠标积压
            let mut latest_wparam = wparam;
            let mut latest_lparam = lparam;
            let allow_coalesce = {
                let drawing_markup = INTERACTION_STATE.with(|s| s.borrow().drawing_markup);
                if !drawing_markup {
                    true
                } else {
                    CaptureOverlayMultiMonitor::global()
                        .try_lock()
                        .ok()
                        .map(|g| {
                            let ef = g.preferences.effect_freehand_mode;
                            drag_sprite::should_coalesce_capture_mousemove(
                                true,
                                g.active_tool,
                                ef,
                                ef,
                                ef,
                            )
                        })
                        .unwrap_or(false)
                }
            };
            if allow_coalesce {
                let initial_buttons = wparam.0 & 0x001F;
                let mut peek = MSG::default();
                for _ in 0..32 {
                    if !unsafe {
                        PeekMessageW(&mut peek, Some(hwnd), WM_MOUSEMOVE, WM_MOUSEMOVE, PM_NOREMOVE)
                    }
                    .as_bool()
                    {
                        break;
                    }
                    if (peek.wParam.0 & 0x001F) != initial_buttons {
                        break;
                    }
                    if !unsafe {
                        PeekMessageW(&mut peek, Some(hwnd), WM_MOUSEMOVE, WM_MOUSEMOVE, PM_REMOVE)
                    }
                    .as_bool()
                    {
                        break;
                    }
                    latest_wparam = peek.wParam;
                    latest_lparam = peek.lParam;
                }
            }

            let pt = client_lparam_to_screen(hwnd, latest_lparam);
            let raw_lbutton_down = (latest_wparam.0 & MOUSE_KEY_LBUTTON) != 0;
            // #580 边界守卫：队列中已有合法 WM_LBUTTONUP 待消费时，绝不提前按杂散 MouseMove 截断拖拽
            let mut queued_up = MSG::default();
            let has_pending_lbutton_up = !raw_lbutton_down
                && unsafe {
                    PeekMessageW(
                        &mut queued_up,
                        Some(hwnd),
                        WM_LBUTTONUP,
                        WM_LBUTTONUP,
                        PM_NOREMOVE,
                    )
                }
                .as_bool();
            let effective_lbutton_down = raw_lbutton_down || has_pending_lbutton_up;

            update_shortcut_hint_cursor_fade((pt.x, pt.y));
            let (hover_dec, self_healed, drag_active, skip_idle_redraw, drag_dirty_rect) = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                let (d, healed, skip, dirty) = CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| {
                        let prev_pt = st.current_pt;
                        let before_snap = capture_mouse_move_visual_snap(&g, &st, prev_pt);
                        let dpi = g.scene.dpi_scale.clamp(1.0, 5.0);
                        let tb_scale = st.last_toolbar_layout.ui_scale.clamp(1.0, 5.0);
                        let prev_elem_bounds = st.dragging_element_id.and_then(|eid| {
                            g.document
                                .elements()
                                .iter()
                                .find(|e| e.id == eid)
                                .and_then(|e| drag_sprite::compute_element_screen_bounds(e, dpi))
                        });
                        let prev_tb_union = st.dragging_toolbar.then(|| {
                            drag_sprite::compute_toolbar_union_screen_rect(
                                g.scene.primary_toolbar_rect,
                                g.scene.secondary_toolbar_rect,
                                st.last_toolbar_layout.side_bar_rect,
                                tb_scale,
                            )
                        }).flatten();
                        let prev_fade = drag_sprite::should_ghost_fade_toolbar(
                            &drag_sprite::ToolbarFadeCollisionInput {
                                is_active_interaction: g.is_adjusting_selection
                                    || st.drawing_markup
                                    || st.dragging_element_id.is_some()
                                    || st.dragging_corner_radius.is_some(),
                                is_drawing_markup: st.drawing_markup,
                                drag_origin_screen: st.drag_origin,
                                cursor_screen: prev_pt,
                                dragged_element_bounds_screen: prev_elem_bounds,
                                primary_toolbar_rect: g.scene.primary_toolbar_rect,
                                secondary_toolbar_rect: g.scene.secondary_toolbar_rect,
                                side_bar_rect: st.last_toolbar_layout.side_bar_rect,
                                ui_scale: tb_scale,
                            },
                        );

                        let res = handle_mouse_move_with_buttons(
                            &mut g,
                            &mut st,
                            (pt.x, pt.y),
                            effective_lbutton_down,
                        );
                        let after_snap = capture_mouse_move_visual_snap(&g, &st, (pt.x, pt.y));
                        let skip = !res.1
                            && should_skip_idle_selected_mousemove_redraw(
                                &before_snap,
                                &after_snap,
                                &res.0,
                            );

                        // 激活真实局部脏区 Present1（拖箭头/拖图元/拖工具栏仅提交变动并集区域，0 整屏重绘！）
                        let mut computed_dirty: Option<RectI> = None;
                        if !skip && !res.1 && !g.beauty_shell.enabled {
                            if let Some(eid) = st.dragging_element_id {
                                let curr_elem_bounds = g
                                    .document
                                    .elements()
                                    .iter()
                                    .find(|e| e.id == eid)
                                    .and_then(|e| drag_sprite::compute_element_screen_bounds(e, dpi));
                                let curr_fade = drag_sprite::should_ghost_fade_toolbar(
                                    &drag_sprite::ToolbarFadeCollisionInput {
                                        is_active_interaction: true,
                                        is_drawing_markup: false,
                                        drag_origin_screen: st.drag_origin,
                                        cursor_screen: (pt.x, pt.y),
                                        dragged_element_bounds_screen: curr_elem_bounds,
                                        primary_toolbar_rect: g.scene.primary_toolbar_rect,
                                        secondary_toolbar_rect: g.scene.secondary_toolbar_rect,
                                        side_bar_rect: st.last_toolbar_layout.side_bar_rect,
                                        ui_scale: tb_scale,
                                    },
                                );
                                let fade_extra = if curr_fade != prev_fade {
                                    drag_sprite::compute_toolbar_union_screen_rect(
                                        g.scene.primary_toolbar_rect,
                                        g.scene.secondary_toolbar_rect,
                                        st.last_toolbar_layout.side_bar_rect,
                                        tb_scale,
                                    )
                                } else {
                                    None
                                };
                                computed_dirty = drag_sprite::compute_drag_dirty_rect(
                                    prev_elem_bounds,
                                    curr_elem_bounds,
                                    fade_extra,
                                    dpi,
                                    g.virtual_bounds,
                                );
                            } else if st.dragging_toolbar {
                                let dx = (pt.x - prev_pt.0) as f32;
                                let dy = (pt.y - prev_pt.1) as f32;
                                let next_tb_union = prev_tb_union.map(|r| {
                                    RectF::new(r.left + dx, r.top + dy, r.right + dx, r.bottom + dy)
                                });
                                computed_dirty = drag_sprite::compute_drag_dirty_rect(
                                    prev_tb_union,
                                    next_tb_union,
                                    None,
                                    tb_scale,
                                    g.virtual_bounds,
                                );
                            }
                        }
                        (res.0, res.1, skip, computed_dirty)
                    })
                    .unwrap_or((HoverMenuDecision::NoChange, false, false, None));
                (d, healed, is_pointer_drag_active(&st), skip, dirty)
            });
            // [3.15] WM_MOUSEMOVE 主动同步刷新光标，杜绝 SetCapture 拖拽期光标卡滞旧形态
            update_capture_cursor_for_point((pt.x, pt.y));
            if self_healed {
                drag_sprite::set_capture_high_res_timer_boost(false);
                drag_sprite::clear_element_drag_sprite_cache();
                if unsafe { GetCapture() } == hwnd {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                }
                render_capture_overlay_frame();
                sync_shortcut_hint_for_current_state();
                return LRESULT(0);
            }
            match hover_dec {
                HoverMenuDecision::ArmTimerMs(ms) => unsafe {
                    let _ = SetTimer(Some(hwnd), HOVER_MENU_TIMER_ID, ms.max(15), None);
                },
                HoverMenuDecision::CancelTimer
                | HoverMenuDecision::OpenNow { .. }
                | HoverMenuDecision::CloseNow => unsafe {
                    let _ = KillTimer(Some(hwnd), HOVER_MENU_TIMER_ID);
                },
                HoverMenuDecision::NoChange => {}
            }
            // #110 Selected 态空白区无状态/悬停变化：跳过本帧重绘（0 GPU 提交）
            if skip_idle_redraw {
                return LRESULT(0);
            }
            let mut next_msg = MSG::default();
            let skip_for_pending = drag_active
                && unsafe {
                    PeekMessageW(
                        &mut next_msg,
                        Some(hwnd),
                        WM_LBUTTONUP,
                        WM_LBUTTONUP,
                        PM_NOREMOVE,
                    )
                    .as_bool()
                };
            if !skip_for_pending {
                request_capture_redraw(hwnd, drag_dirty_rect);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            drag_sprite::set_capture_high_res_timer_boost(false);
            drag_sprite::clear_element_drag_sprite_cache();
            let pt = client_lparam_to_screen(hwnd, lparam);
            let outcome = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| handle_left_button_up(&mut g, &mut st, (pt.x, pt.y)))
                    .unwrap_or(MouseDownOutcome::Handled)
            });
            if unsafe { GetCapture() } == hwnd {
                unsafe {
                    let _ = ReleaseCapture();
                }
            }
            dispatch_mouse_action_outcome(hwnd, outcome, (pt.x, pt.y));
            LRESULT(0)
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            if is_capture_overlay_active()
                && (msg == WM_CANCELMODE || HWND(lparam.0 as *mut _) != hwnd)
            {
                drag_sprite::set_capture_high_res_timer_boost(false);
                drag_sprite::clear_element_drag_sprite_cache();
                let changed = INTERACTION_STATE.with(|s| {
                    let mut st = s.borrow_mut();
                    CaptureOverlayMultiMonitor::global()
                        .lock()
                        .ok()
                        .is_some_and(|mut g| cancel_or_finalize_capture_loss(&mut g, &mut st))
                });
                if changed {
                    render_capture_overlay_frame();
                    sync_shortcut_hint_for_current_state();
                    update_capture_cursor_now();
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONDOWN | WM_MBUTTONDOWN => {
            INTERACTION_STATE.with(|s| s.borrow_mut().shift_tap.cancel());
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let pt = client_lparam_to_screen(hwnd, lparam);
            let outcome = INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                st.shift_tap.cancel();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .map(|mut g| handle_right_button_up(&mut g, &mut st, (pt.x, pt.y)))
                    .unwrap_or(RightClickOutcome::CloseWithCancel)
            });
            match outcome {
                RightClickOutcome::Redraw => {
                    sync_capture_ime_state(hwnd, current_allow_text_input(), false);
                    render_capture_overlay_frame();
                    sync_shortcut_hint_for_current_state();
                    sync_render_timer(hwnd);
                    update_capture_cursor_for_point((pt.x, pt.y));
                }
                RightClickOutcome::InvokeCommand(cmd_id) => handle_toolbar_invoke(cmd_id),
                RightClickOutcome::CloseWithCancel => {
                    let is_modeless = CaptureOverlayMultiMonitor::global()
                        .lock()
                        .ok()
                        .is_some_and(|g| g.is_modeless_session());
                    if is_modeless {
                        cancel_modeless_session_if_any();
                    } else {
                        close_capture_overlay_with_reason("cancel");
                    }
                }
            }
            LRESULT(0)
        }
        WM_MBUTTONUP => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let pt = client_lparam_to_screen(hwnd, lparam);
            let changed = INTERACTION_STATE.with(|s| {
                let st = s.borrow();
                CaptureOverlayMultiMonitor::global()
                    .lock()
                    .ok()
                    .is_some_and(|mut g| handle_middle_button_up(&mut g, &st, (pt.x, pt.y)))
            });
            if changed {
                render_capture_overlay_frame();
                update_capture_cursor_for_point((pt.x, pt.y));
            }
            LRESULT(0)
        }
        WM_XBUTTONDOWN => {
            if is_capture_overlay_active() {
                INTERACTION_STATE.with(|s| s.borrow_mut().shift_tap.cancel());
                let xbtn = ((wparam.0 >> 16) & 0xFFFF) as u16;
                if xbtn == 0x0001 {
                    handle_toolbar_invoke(14); // 侧键后退 -> 撤销
                } else if xbtn == 0x0002 {
                    handle_toolbar_invoke(15); // 侧键前进 -> 重做
                }
            }
            LRESULT(1)
        }
        WM_XBUTTONUP => LRESULT(1),
        WM_MOUSEWHEEL => {
            if !is_capture_overlay_active() {
                return LRESULT(0);
            }
            let delta = ((wparam.0 >> 16) as u16) as i16;
            let wx = (lparam.0 & 0xFFFF) as i16 as i32;
            let wy = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            let ctrl = (wparam.0 & 0x0008) != 0 || is_vk_down(VK_CONTROL.0);
            let shift = (wparam.0 & 0x0004) != 0 || is_vk_down(VK_SHIFT.0);
            INTERACTION_STATE.with(|s| {
                let mut st = s.borrow_mut();
                if let Ok(mut g) = CaptureOverlayMultiMonitor::global().lock() {
                    handle_mouse_wheel_with_mods(&mut g, &mut st, delta, (wx, wy), ctrl, shift);
                }
            });
            render_capture_overlay_frame();
            update_capture_cursor_now();
            LRESULT(0)
        }
        WM_CLOSE => {
            let is_modeless = CaptureOverlayMultiMonitor::global()
                .lock()
                .ok()
                .is_some_and(|g| g.is_modeless_session());
            if is_modeless {
                cancel_modeless_session_if_any();
            } else {
                close_capture_overlay_with_reason("cancel");
            }
            CAPTURE_PRESENTER.with(|c| *c.borrow_mut() = None);
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
            let _ = unsafe { windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps) };
            unsafe {
                let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
            }
            if is_capture_overlay_active() {
                render_capture_overlay_frame();
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            CAPTURE_HWND.store(0, Ordering::Release);
            CAPTURE_OVERLAY_ACTIVE.store(false, Ordering::Release);
            IME_SYNC_STATE.store(-1, Ordering::Release);
            RENDER_TIMER_ACTIVE.store(false, Ordering::Release);
            LAST_TOOLTIP_SYNC_PT.with(|c| c.set(None));
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

/// 探测指定前台窗口是否处于全屏独占态（用于 `/capture/autoBypassFullscreen` 免打扰守卫，[2.12]）。
pub(super) fn is_foreground_fullscreen_app(fg: HWND, self_hwnd: HWND) -> bool {
    if fg.0.is_null() || fg == self_hwnd {
        return false;
    }
    unsafe {
        if !IsWindow(Some(fg)).as_bool() || !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool()
        {
            return false;
        }
        let mut cls_buf = [0u16; 96];
        let len = GetClassNameW(fg, &mut cls_buf) as usize;
        let cls = String::from_utf16_lossy(&cls_buf[..len]);
        if matches!(
            cls.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Tools3000_CaptureOverlay"
        ) {
            return false;
        }
        let style = GetWindowLongPtrW(fg, GWL_STYLE) as u32;
        let borderless = (style & WS_POPUP.0) != 0 || (style & WS_CAPTION.0) != WS_CAPTION.0;
        if !borderless {
            return false;
        }
        let mut wrc = windows::Win32::Foundation::RECT::default();
        let mon = windows::Win32::Graphics::Gdi::MonitorFromWindow(
            fg,
            windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
        );
        let mut mi = windows::Win32::Graphics::Gdi::MONITORINFO {
            cbSize: std::mem::size_of::<windows::Win32::Graphics::Gdi::MONITORINFO>() as u32,
            ..Default::default()
        };
        GetWindowRect(fg, &mut wrc).is_ok()
            && !mon.is_invalid()
            && windows::Win32::Graphics::Gdi::GetMonitorInfoW(mon, &mut mi).as_bool()
            && wrc.left <= mi.rcMonitor.left + 1
            && wrc.top <= mi.rcMonitor.top + 1
            && wrc.right >= mi.rcMonitor.right - 1
            && wrc.bottom >= mi.rcMonitor.bottom - 1
    }
}

/// 记录当前可安全还焦的原前台窗口句柄（过滤本进程窗口、不可见/最小化窗口，[2.12]）。
pub(super) fn capture_safe_previous_foreground(self_hwnd_raw: usize) -> usize {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() || fg.0 as usize == self_hwnd_raw {
        return 0;
    }
    unsafe {
        if !IsWindow(Some(fg)).as_bool()
            || !IsWindowVisible(fg).as_bool()
            || IsIconic(fg).as_bool()
        {
            return 0;
        }
        let mut fg_pid = 0u32;
        let _ = GetWindowThreadProcessId(fg, Some(&mut fg_pid));
        if fg_pid == std::process::id() {
            return 0;
        }
    }
    fg.0 as usize
}

/// 退出截图后安全还焦至启动前的原前台窗口（[2.12]）。
pub(super) fn restore_previous_foreground(prev_raw: usize) {
    if prev_raw == 0 {
        return;
    }
    let hwnd = HWND(prev_raw as *mut _);
    unsafe {
        if IsWindow(Some(hwnd)).as_bool()
            && IsWindowVisible(hwnd).as_bool()
            && !IsIconic(hwnd).as_bool()
        {
            let _ = SetForegroundWindow(hwnd);
        }
    }
}
