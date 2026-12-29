//! 截图工具栏命令分发、右键分层回退、中键自定义、双击确认与悬停菜单展开 (`input_commands.rs`)。
//!
//! 从 `input_handler.rs` 拆分高内聚命令与手势分发子模块，1:1 对照：
//! - `main:CaptureInputCommands.cpp`（全部工具栏按钮、侧边 4 颗圆钮、自定义取色、录屏切换）
//! - `main:CaptureInputMouse.cpp`（右键 9 级分层回退、中键隐藏/恢复、双击复制/SizeHUD/握把/编辑文本框）

use t3k_capture_grab::{AspectRatioPreset, HitArea, OverlayLifecycleState, OverlayModeKind};
use t3k_capture_markup::{
    ActiveCapturePopup, ArrowStyle, AspectRatioPopupState, DropdownMenuPopupState, MarkupTool,
    PointI, PopupRect, SliderPopupState, SliderPopupType, StylePopoverPopupState,
    StylePopoverType, SubmenuPopupState, ToolbarCustomizerPopupState, resolve_sweep_fade_points,
};
use t3k_graphics::{PointF, RectF};
use t3k_screen_selector::ScreenRect;

use crate::capture::capture_overlay::{CaptureOverlayMultiMonitor, InlineTextEditState};
use crate::capture::live_window::hover_menu::HoverMenuTarget;
use crate::capture::live_window::input_handler::{
    CaptureInteractionState, current_selection_rect, hit_test_markup_elements,
    sync_selected_element_from_preferences,
};
use crate::capture::live_window::live_preview::build_element_from_drag;
use crate::capture::live_window::popovers::apply_fixed_selection_size;
use crate::capture::live_window::screen_grab::resolve_monitor_work_for_point;
use crate::capture::live_window::toolbar_layout::{
    ToolbarCommand, hit_test_toolbar_button, save_toolbar_custom_config, toggle_toolbar_hidden,
};
use crate::capture::live_window::toolbar_render::is_point_on_any_toolbar_chrome;
use crate::native_win::now_epoch_ms;
use crate::overlay_i18n::OverlayI18n;

/// 右键松手分层回退结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RightClickOutcome {
    Redraw,
    InvokeCommand(usize),
    CloseWithCancel,
}

/// 左键双击结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoubleClickOutcome {
    Ignored,
    Redraw,
    InvokeCommand(usize),
}

/// 工具栏命令执行高级结果（除经典 `WM_ACCESSIBILITY_INVOKE_TOOLBAR` ID 外支持原生取色框）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolbarExecResult {
    Done,
    InvokeId(usize),
    OpenCustomColor(StylePopoverType),
}

/// 打开指定悬停菜单目标（用于 95ms 首次悬停展开或 0ms 跨按钮瞬切）。
pub fn open_hover_menu_target(
    ov: &mut CaptureOverlayMultiMonitor,
    target: HoverMenuTarget,
    anchor_rect: RectF,
    opened_by_hover: bool,
) {
    let now = now_epoch_ms();
    match target {
        HoverMenuTarget::StylePopover(kind) => {
            ov.set_active_popup_with_anchor(
                ActiveCapturePopup::StylePopover(StylePopoverPopupState {
                    kind,
                    rect: PopupRect::default(),
                }),
                anchor_rect,
            );
        }
        HoverMenuTarget::Dropdown(kind) => {
            ov.set_active_popup_with_anchor(
                ActiveCapturePopup::DropdownMenu(DropdownMenuPopupState {
                    kind,
                    rect: PopupRect::default(),
                    child_menu_rect: None,
                }),
                anchor_rect,
            );
        }
        HoverMenuTarget::Submenu(kind) => {
            ov.set_active_popup_with_anchor(
                ActiveCapturePopup::SubmenuPopup(SubmenuPopupState {
                    kind,
                    rect: PopupRect::default(),
                }),
                anchor_rect,
            );
        }
        HoverMenuTarget::Slider(kind) => {
            ov.set_active_popup_with_anchor(
                ActiveCapturePopup::SliderPopup(SliderPopupState {
                    kind,
                    rect: PopupRect::default(),
                    value: 0.0,
                }),
                anchor_rect,
            );
        }
    }
    if opened_by_hover {
        ov.hover_menu.mark_opened_by_hover(target, anchor_rect);
    } else {
        ov.hover_menu.mark_opened_by_click(target, anchor_rect, now);
    }
}

/// 将 `ToolbarCommand` 映射到状态变更或经典 `WM_ACCESSIBILITY_INVOKE_TOOLBAR` ID（兼容旧单测签名）。
pub fn apply_toolbar_command(
    ov: &mut CaptureOverlayMultiMonitor,
    cmd: ToolbarCommand,
) -> Option<usize> {
    match apply_toolbar_command_with_anchor(ov, cmd, RectF::default(), false) {
        ToolbarExecResult::InvokeId(id) => Some(id),
        _ => None,
    }
}

/// 带精确按钮锚点与主/副栏来源区分的完整命令派发（1:1 复刻 `main:CaptureInputCommands.cpp`）。
pub fn apply_toolbar_command_with_anchor(
    ov: &mut CaptureOverlayMultiMonitor,
    cmd: ToolbarCommand,
    anchor_rect: RectF,
    from_primary_bar: bool,
) -> ToolbarExecResult {
    let i18n = OverlayI18n::global();
    match cmd {
        ToolbarCommand::SelectTool(t) => {
            if t == MarkupTool::TextReplace {
                return ToolbarExecResult::InvokeId(19);
            }
            if from_primary_bar {
                // 1:1 对照 main:CaptureInput::toggleOrSetTool：主栏再次点击当前激活工具退回选区调整态
                ov.toggle_or_set_markup_tool(t);
            } else {
                ov.select_markup_tool(t);
            }
            ToolbarExecResult::Done
        }
        ToolbarCommand::SelectColor(col) => {
            if ov.active_tool == Some(MarkupTool::Magnifier) {
                ov.preferences.current_magnifier_color = col;
                ov.preferences.current_color = col;
            } else {
                ov.preferences.current_color = col;
            }
            ov.preferences.commit_active_to_slots();
            sync_selected_element_from_preferences(ov);
            ov.close_all_popups(false);
            ToolbarExecResult::Done
        }
        ToolbarCommand::ChooseCustomColor => {
            // 修复 @verifier #18 #4：不再错误弹出 ShapeFill，而是由宿主弹出原生系统调色框
            ToolbarExecResult::OpenCustomColor(StylePopoverType::None)
        }
        ToolbarCommand::ClearColorChannel => {
            ov.preferences.set_current_fill_mode(false);
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleShapeFill => {
            let next = !ov.preferences.current_fill_mode;
            ov.preferences.set_current_fill_mode(next);
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleShapeBorder => {
            let next = !ov.preferences.current_shape_border_enabled;
            let fc = ov.preferences.current_shape_fill_color;
            ov.preferences.set_current_shape_fill_style(
                ov.preferences.current_fill_mode,
                next,
                fc,
            );
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::OpenStylePopover(kind) => {
            if ov.toolbar.active_popover() == kind {
                ov.close_all_popups(true);
            } else {
                open_hover_menu_target(ov, HoverMenuTarget::StylePopover(kind), anchor_rect, false);
            }
            ToolbarExecResult::Done
        }
        ToolbarCommand::OpenSlider(kind) => {
            if ov.toolbar.active_slider() == kind {
                ov.close_all_popups(true);
            } else {
                open_hover_menu_target(ov, HoverMenuTarget::Slider(kind), anchor_rect, false);
            }
            ToolbarExecResult::Done
        }
        ToolbarCommand::OpenDropdown(kind) => {
            if ov.toolbar.active_dropdown() == kind {
                ov.close_all_popups(true);
            } else {
                open_hover_menu_target(ov, HoverMenuTarget::Dropdown(kind), anchor_rect, false);
            }
            ToolbarExecResult::Done
        }
        ToolbarCommand::OpenSubmenu(kind) => {
            if matches!(ov.active_popup, ActiveCapturePopup::SubmenuPopup(s) if s.kind == kind) {
                ov.close_all_popups(true);
            } else {
                open_hover_menu_target(ov, HoverMenuTarget::Submenu(kind), anchor_rect, false);
            }
            ToolbarExecResult::Done
        }
        ToolbarCommand::SelectStartCap(cap) => {
            ov.preferences.current_start_cap = cap;
            sync_selected_element_from_preferences(ov);
            ov.close_all_popups(false);
            ToolbarExecResult::Done
        }
        ToolbarCommand::SelectEndCap(cap) => {
            ov.preferences.current_end_cap = cap;
            sync_selected_element_from_preferences(ov);
            ov.close_all_popups(false);
            ToolbarExecResult::Done
        }
        ToolbarCommand::SelectMosaicType(t) => {
            ov.preferences.current_mosaic_type = t;
            ov.select_markup_tool(if t == 1 { MarkupTool::Blur } else { MarkupTool::Mosaic });
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleEffectFreehand(free) => {
            ov.preferences.effect_freehand_mode = free;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::SelectTextMarkupMode(mode) => {
            ov.preferences.current_text_markup_mode = mode;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::SetLineCurveMode(curve) => {
            ov.preferences.current_smooth_curve = curve;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleCurveMode => {
            match ov.active_tool {
                Some(MarkupTool::Arrow | MarkupTool::CurvedArrow) => {
                    let next_tool = if ov.active_tool == Some(MarkupTool::CurvedArrow) {
                        MarkupTool::Arrow
                    } else {
                        MarkupTool::CurvedArrow
                    };
                    ov.preferences.current_smooth_curve = next_tool == MarkupTool::CurvedArrow;
                    if let Some(eid) = ov.selected_element_id
                        && let Some(mut elem) =
                            ov.document.elements().iter().find(|e| e.id == eid).cloned()
                        && matches!(elem.tool, MarkupTool::Arrow | MarkupTool::CurvedArrow)
                    {
                        elem.tool = next_tool;
                        elem.smooth_curve = next_tool == MarkupTool::CurvedArrow;
                        if next_tool == MarkupTool::CurvedArrow && elem.pen_points.len() != 3 {
                            let [p0, ctrl, p2] = resolve_sweep_fade_points(&elem);
                            elem.pen_points = vec![
                                PointI::new(p0.0.round() as i32, p0.1.round() as i32),
                                PointI::new(ctrl.0.round() as i32, ctrl.1.round() as i32),
                                PointI::new(p2.0.round() as i32, p2.1.round() as i32),
                            ];
                        } else if next_tool == MarkupTool::Arrow
                            && elem.arrow_style != ArrowStyle::SweepFade
                            && elem.arrow_style != ArrowStyle::CubicRibbon
                        {
                            elem.pen_points.clear();
                        }
                        ov.document.update_element(eid, elem);
                    }
                    ov.select_markup_tool(next_tool);
                }
                _ => {
                    ov.preferences.current_smooth_curve = !ov.preferences.current_smooth_curve;
                    sync_selected_element_from_preferences(ov);
                }
            }
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleTextBold => {
            ov.preferences.current_text_bold = !ov.preferences.current_text_bold;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleTextItalic => {
            ov.preferences.current_text_italic = !ov.preferences.current_text_italic;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleTextUnderline => {
            ov.preferences.current_text_underline = !ov.preferences.current_text_underline;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleCurvedText => {
            ov.preferences.current_curved_text_mode = !ov.preferences.current_curved_text_mode;
            let next = if ov.preferences.current_curved_text_mode {
                MarkupTool::CurvedText
            } else {
                MarkupTool::Text
            };
            ov.select_markup_tool(next);
            ToolbarExecResult::Done
        }
        ToolbarCommand::SetCurvedTextMode(curved) => {
            ov.preferences.current_curved_text_mode = curved;
            let next = if curved {
                MarkupTool::CurvedText
            } else {
                MarkupTool::Text
            };
            ov.select_markup_tool(next);
            ToolbarExecResult::Done
        }
        ToolbarCommand::SetNumberShape(shape) => {
            ov.preferences.current_number_shape = shape;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::ResetNumberCounter => {
            ov.document
                .reset_number_counter_for(ov.preferences.current_number_format, 1);
            ov.loupe_toast_text = i18n.tr("序号已重置为 1", "Number counter reset to 1");
            ov.loupe_toast_until_ms = now_epoch_ms() + 1200;
            ToolbarExecResult::Done
        }
        ToolbarCommand::SetSpotlightEllipse(ell) => {
            ov.preferences.current_spotlight_ellipse = ell;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleSpotlightBorder => {
            ov.preferences.current_spotlight_border = !ov.preferences.current_spotlight_border;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::SetMagnifierCalloutMode(callout) => {
            ov.preferences.magnifier_callout_mode = callout;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::SetMagnifierShape(shape) => {
            ov.preferences.current_magnifier_shape = shape;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::CycleMagnifierScale => {
            let cur = ov.preferences.dynamic_magnifier_scale;
            let next = if cur < 1.8 {
                2.0
            } else if cur < 2.8 {
                3.0
            } else if cur < 3.8 {
                4.0
            } else {
                1.5
            };
            ov.preferences.dynamic_magnifier_scale = next;
            sync_selected_element_from_preferences(ov);
            ov.loupe_toast_text = format!("{}: {:.1}x", i18n.tr("放大倍率", "Magnifier"), next);
            ov.loupe_toast_until_ms = now_epoch_ms() + 1100;
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleMagnifierBadge => {
            ov.preferences.magnifier_show_badge = !ov.preferences.magnifier_show_badge;
            sync_selected_element_from_preferences(ov);
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleBeautyShell => {
            // 开启美化外壳时先退出活动标注工具，让美化 4 形态二级属性条立即清晰展示（1:1 对照 main）
            if !ov.beauty_shell.enabled {
                ov.deactivate_markup_tool();
            }
            ToolbarExecResult::InvokeId(20)
        }
        ToolbarCommand::ToggleBeautyShadow => {
            ov.beauty_shell.minimal_frame_show_shadow = !ov.beauty_shell.minimal_frame_show_shadow;
            ToolbarExecResult::Done
        }
        ToolbarCommand::ToggleCaptureWatermark => ToolbarExecResult::InvokeId(21),
        ToolbarCommand::ToggleAspectRatioPopup | ToolbarCommand::SideCycleAspectRatio => {
            if matches!(ov.active_popup, ActiveCapturePopup::AspectRatioPopup(_)) {
                ov.close_all_popups(true);
            } else {
                ov.set_active_popup_with_anchor(
                    ActiveCapturePopup::AspectRatioPopup(AspectRatioPopupState {
                        rect: PopupRect::default(),
                        hovered_index: None,
                    }),
                    anchor_rect,
                );
            }
            ToolbarExecResult::Done
        }
        ToolbarCommand::SideToggleCornerRadius => {
            if ov.toolbar.active_slider() == SliderPopupType::SelectionCornerRadius {
                ov.close_all_popups(true);
            } else {
                open_hover_menu_target(
                    ov,
                    HoverMenuTarget::Slider(SliderPopupType::SelectionCornerRadius),
                    anchor_rect,
                    false,
                );
            }
            ToolbarExecResult::Done
        }
        ToolbarCommand::SideInvertSelection => {
            if let Some(prev) = ov.saved_selection_before_invert.take() {
                let _ = ov.selector.set_selection_clamped(
                    ScreenRect::new(prev.left, prev.top, prev.width(), prev.height()),
                    4,
                );
                ov.scene.drag_start = (prev.left, prev.top);
                ov.scene.drag_end = (prev.right, prev.bottom);
            } else if let Some(cur) = current_selection_rect(ov) {
                ov.saved_selection_before_invert = Some(cur);
                // 1:1 对齐 main：侧边「全屏选中」锁定所在物理显示器，不框进多屏 L 型黑洞（[3.7]）
                let full_mon = ov
                    .monitor_topology
                    .as_ref()
                    .and_then(|topo| topo.resolve_monitor_for_rect(cur.to_rect_f()))
                    .map(|m| m.monitor_rect)
                    .unwrap_or(ov.virtual_bounds);
                let _ = ov.selector.set_selection_clamped(
                    ScreenRect::new(
                        full_mon.left,
                        full_mon.top,
                        full_mon.width(),
                        full_mon.height(),
                    ),
                    4,
                );
                ov.scene.drag_start = (full_mon.left, full_mon.top);
                ov.scene.drag_end = (full_mon.right, full_mon.bottom);
            }
            ov.locked_toolbar_anchor = None;
            ToolbarExecResult::Done
        }
        ToolbarCommand::SideResetSelection => {
            ov.scene.corner_radius = 0.0;
            ov.beauty_shell.corner_radius = 0.0;
            ov.aspect_ratio = AspectRatioPreset::Free;
            ov.saved_selection_before_invert = None;
            ov.locked_toolbar_anchor = None;
            ov.prefs_dirty = true;
            ov.loupe_toast_text = i18n.tr("已重置选区直角与自由比例", "Reset radius & free ratio");
            ov.loupe_toast_until_ms = now_epoch_ms() + 1200;
            ToolbarExecResult::Done
        }
        ToolbarCommand::Undo => ToolbarExecResult::InvokeId(14),
        ToolbarCommand::Redo => ToolbarExecResult::InvokeId(15),
        ToolbarCommand::ClearAnnotations => ToolbarExecResult::InvokeId(16),
        ToolbarCommand::ExtractText => ToolbarExecResult::InvokeId(17),
        ToolbarCommand::Translate => ToolbarExecResult::InvokeId(18),
        ToolbarCommand::CycleTranslateMode => ToolbarExecResult::InvokeId(32),
        ToolbarCommand::ScanQrCode => ToolbarExecResult::InvokeId(31),
        ToolbarCommand::PinWindow | ToolbarCommand::RecordStartConfirm => {
            ToolbarExecResult::InvokeId(12)
        }
        ToolbarCommand::ScrollCapture => ToolbarExecResult::InvokeId(13),
        ToolbarCommand::StartCollage => ToolbarExecResult::InvokeId(33),
        ToolbarCommand::StartRecord => ToolbarExecResult::InvokeId(34),
        ToolbarCommand::Copy => ToolbarExecResult::InvokeId(25),
        ToolbarCommand::QuickSave => ToolbarExecResult::InvokeId(24),
        ToolbarCommand::SaveAs => ToolbarExecResult::InvokeId(35),
        ToolbarCommand::ToggleToolbarCustomizer => {
            if matches!(ov.active_popup, ActiveCapturePopup::ToolbarCustomizer(_)) {
                ov.close_all_popups(false);
            } else {
                ov.customizer_more_mode = true;
                ov.set_active_popup_with_anchor(
                    ActiveCapturePopup::ToolbarCustomizer(ToolbarCustomizerPopupState {
                        rect: PopupRect::default(),
                        dragging_item_id: None,
                        scale: 1.0,
                    }),
                    anchor_rect,
                );
            }
            ToolbarExecResult::Done
        }
        ToolbarCommand::Cancel => ToolbarExecResult::InvokeId(23),
        ToolbarCommand::Confirm => ToolbarExecResult::InvokeId(11),
        // 录屏工具栏快捷轮转（兼容单测直接调用）
        ToolbarCommand::RecordCycleScope => {
            ov.record_scope_idx = (ov.record_scope_idx + 1) % 3;
            ToolbarExecResult::Done
        }
        ToolbarCommand::RecordCycleFormat => {
            ov.record_format_idx = (ov.record_format_idx + 1) % 4;
            ToolbarExecResult::Done
        }
        ToolbarCommand::RecordCycleFps => {
            ov.record_fps = match ov.record_fps {
                24 => 30,
                30 => 60,
                60 => 120,
                _ => 24,
            };
            ToolbarExecResult::Done
        }
        ToolbarCommand::RecordCycleQuality => {
            ov.record_bitrate_mbps = match ov.record_bitrate_mbps {
                4 => 8,
                8 => 16,
                16 => 24,
                _ => 4,
            };
            ToolbarExecResult::Done
        }
        ToolbarCommand::RecordToggleStudio => {
            ov.record_studio_mode = !ov.record_studio_mode;
            ToolbarExecResult::Done
        }
        ToolbarCommand::RecordCycleClickEffect => {
            if !ov.record_show_click_effects && ov.record_zoom_effect_mode == 0 {
                ov.record_show_click_effects = true;
            } else if ov.record_show_click_effects && ov.record_zoom_effect_mode == 0 {
                ov.record_zoom_effect_mode = 1;
            } else {
                ov.record_show_click_effects = false;
                ov.record_zoom_effect_mode = 0;
            }
            ToolbarExecResult::Done
        }
        ToolbarCommand::RecordToggleKeycast => {
            ov.record_include_keycast = !ov.record_include_keycast;
            ToolbarExecResult::Done
        }
        ToolbarCommand::RecordToggleMic => {
            ov.record_mic = !ov.record_mic;
            ToolbarExecResult::Done
        }
        ToolbarCommand::RecordSelectMicSource => {
            open_hover_menu_target(
                ov,
                HoverMenuTarget::Dropdown(t3k_capture_markup::DropdownType::RecordMicSource),
                anchor_rect,
                false,
            );
            ToolbarExecResult::Done
        }
        ToolbarCommand::RecordToggleSys => {
            ov.record_sys = !ov.record_sys;
            ToolbarExecResult::Done
        }
        ToolbarCommand::RecordToggleSettingsMenu => {
            open_hover_menu_target(
                ov,
                HoverMenuTarget::Dropdown(t3k_capture_markup::DropdownType::RecordMoreSettings),
                anchor_rect,
                false,
            );
            ToolbarExecResult::Done
        }
    }
}

/// 提交多点折线 / 曲线草稿。
pub fn finalize_multi_point_line(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    commit: bool,
) -> bool {
    let pts = std::mem::take(&mut st.multi_point_vertices);
    if !commit || pts.len() < 2 {
        return !pts.is_empty();
    }
    let first = pts[0];
    let last = *pts.last().unwrap();
    if let Some(elem) = build_element_from_drag(
        ov,
        MarkupTool::Line,
        (first.x, first.y),
        (last.x, last.y),
        &pts,
        false,
        false,
    ) {
        ov.push_annotation(elem);
    }
    true
}

/// 提交 `SizeInlineEdit` 原地输入的精确尺寸（支持 `px` 与 `dp` 自动换算）。
pub fn commit_size_inline_edit(ov: &mut CaptureOverlayMultiMonitor) -> bool {
    if !ov.size_inline_edit.active {
        return false;
    }
    let w_val = ov.size_inline_edit.width_buf.trim().parse::<i32>().ok();
    let h_val = ov.size_inline_edit.height_buf.trim().parse::<i32>().ok();
    ov.size_inline_edit.reset();
    if let (Some(w), Some(h)) = (w_val, h_val)
        && w >= 4
        && h >= 4
    {
        let scale = if ov.size_unit_dp {
            ov.scene.dpi_scale.clamp(1.0, 5.0)
        } else {
            1.0
        };
        let pw = (w as f32 * scale).round() as i32;
        let ph = (h as f32 * scale).round() as i32;
        apply_fixed_selection_size(ov, pw, ph);
        return true;
    }
    false
}

/// 1:1 对照 `main:CaptureInputMouse.cpp:3158-3260` 严格分层右键回退。
pub fn handle_right_button_up(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
) -> RightClickOutcome {
    let p = PointF::new(pt.0 as f32, pt.1 as f32);

    // 1. 右键主工具栏 / 握把 / 副栏 / 麦克风按钮（[3.7] / [4.15]）
    if ov.scene.mode == OverlayModeKind::RecordRegion
        && let Some((_, btn)) = hit_test_toolbar_button(&st.last_toolbar_layout, pt)
        && matches!(
            btn.command,
            ToolbarCommand::RecordToggleMic | ToolbarCommand::RecordSelectMicSource
        )
    {
        open_hover_menu_target(
            ov,
            HoverMenuTarget::Dropdown(t3k_capture_markup::DropdownType::RecordMicSource),
            btn.rect,
            false,
        );
        return RightClickOutcome::Redraw;
    }

    let on_primary_or_grip = (st.last_toolbar_layout.primary_rect.is_valid()
        && st.last_toolbar_layout.primary_rect.contains_point(p))
        || (st.last_toolbar_layout.grip_rect.is_valid()
            && st.last_toolbar_layout.grip_rect.contains_point(p))
        || (st.last_toolbar_layout.secondary_rect.is_valid()
            && st.last_toolbar_layout.secondary_rect.contains_point(p));
    if on_primary_or_grip && ov.scene.mode == OverlayModeKind::Screenshot {
        if let Some((_, btn)) = hit_test_toolbar_button(&st.last_toolbar_layout, pt)
            && btn.custom_id == "save"
        {
            return RightClickOutcome::InvokeCommand(24);
        }
        ov.customizer_more_mode = false;
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::ToolbarCustomizer(ToolbarCustomizerPopupState {
                rect: PopupRect::default(),
                dragging_item_id: None,
                scale: 1.0,
            }),
            st.last_toolbar_layout.primary_rect,
        );
        return RightClickOutcome::Redraw;
    }

    // 2. 有展开中的弹窗 -> 收起弹窗并恢复悬停预览
    if ov.active_popup.is_open() {
        ov.close_all_popups(true);
        return RightClickOutcome::Redraw;
    }

    // 3. 正在原地输入尺寸 -> 取消尺寸输入
    if ov.size_inline_edit.active {
        ov.size_inline_edit.reset();
        return RightClickOutcome::Redraw;
    }

    // 4. 正在绘制多点折线 -> 完成并提交折线
    if !st.multi_point_vertices.is_empty() {
        let ok = st.multi_point_vertices.len() >= 2;
        finalize_multi_point_line(ov, st, ok);
        return RightClickOutcome::Redraw;
    }

    // 5. 正在拖拽选区/图元/标绘 -> 取消当前拖拽
    if st.dragging_select || st.resizing_handle != HitArea::None || st.drawing_markup {
        st.dragging_select = false;
        st.resizing_handle = HitArea::None;
        st.drawing_markup = false;
        st.pen_points.clear();
        ov.scene.dragging = false;
        ov.is_adjusting_selection = false;
        return RightClickOutcome::Redraw;
    }

    // 6. 正在内联编辑文字 -> 统一提交并退出编辑（空框静默删除绝不污染 Undo）
    if ov.inline_text_edit.is_some() {
        crate::capture::live_window::text_ime::commit_inline_text_edit(ov);
        return RightClickOutcome::Redraw;
    }

    // 7. 有选中图元 -> 取消选中
    if ov.selected_element_id.is_some() {
        ov.selected_element_id = None;
        return RightClickOutcome::Redraw;
    }

    // 8. 有激活标注工具 -> 退出标注工具返回选区拖动态
    if ov.active_tool.is_some() {
        ov.deactivate_markup_tool();
        return RightClickOutcome::Redraw;
    }

    // 9. 已存在选区（非非模态编辑态） -> 重置选区回到重新框选态，硬清空文档防止 Ctrl+Z 复活废弃旧标注（[4.15]）
    if current_selection_rect(ov).is_some() && !ov.is_modeless_session() {
        ov.selector.selection = None;
        ov.scene.drag_start = (0, 0);
        ov.scene.drag_end = (0, 0);
        ov.scene.lifecycle = OverlayLifecycleState::Selecting;
        ov.is_adjusting_selection = false;
        ov.locked_toolbar_anchor = None;
        ov.saved_selection_before_invert = None;
        ov.document.reset_hard();
        return RightClickOutcome::Redraw;
    }

    // 10. 无选区 -> 退出截屏覆盖层
    RightClickOutcome::CloseWithCancel
}

/// 1:1 对照 `main` 中键主工具栏交互：中键握把恢复全部按钮，中键可定制按钮就地隐藏并弹 Toast。
pub fn handle_middle_button_up(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &CaptureInteractionState,
    pt: (i32, i32),
) -> bool {
    if ov.scene.mode != OverlayModeKind::Screenshot {
        return false;
    }
    let p = PointF::new(pt.0 as f32, pt.1 as f32);
    let i18n = OverlayI18n::global();

    if st.last_toolbar_layout.grip_rect.is_valid()
        && st.last_toolbar_layout.grip_rect.contains_point(p)
    {
        ov.toolbar_hidden.clear();
        save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
        ov.loupe_toast_text = i18n.tr("已恢复全部工具栏按钮", "All toolbar buttons restored");
        ov.loupe_toast_until_ms = now_epoch_ms() + 1500;
        return true;
    }

    if let Some((_, btn)) = hit_test_toolbar_button(&st.last_toolbar_layout, pt)
        && !btn.is_secondary
        && !matches!(
            btn.custom_id,
            "customizer" | "cancel" | "confirm" | "side_corner_radius" | "side_aspect_ratio"
                | "side_invert_sel" | "side_reset_sel"
        )
    {
        ov.toolbar_hidden = toggle_toolbar_hidden(&ov.toolbar_hidden, btn.custom_id);
        save_toolbar_custom_config(&ov.toolbar_order, &ov.toolbar_hidden);
        ov.loupe_toast_text = i18n.tr(
            "已隐藏该按钮 (点击「...」或中键握把可恢复)",
            "Button hidden (use '...' or middle-click grip to restore)",
        );
        ov.loupe_toast_until_ms = now_epoch_ms() + 1600;
        return true;
    }
    false
}

/// 1:1 对照 `main:CaptureInputMouse.cpp` `WM_LBUTTONDBLCLK` 完整双击行为。
pub fn handle_left_button_double_click(
    ov: &mut CaptureOverlayMultiMonitor,
    st: &mut CaptureInteractionState,
    pt: (i32, i32),
) -> DoubleClickOutcome {
    let p = PointF::new(pt.0 as f32, pt.1 as f32);

    // 1. 双击工具栏握把 -> 恢复工具栏自动跟随
    if st.last_toolbar_layout.grip_rect.is_valid()
        && st.last_toolbar_layout.grip_rect.contains_point(p)
    {
        ov.scene.has_custom_toolbar_pos = false;
        ov.locked_toolbar_anchor = None;
        let i18n = OverlayI18n::global();
        ov.loupe_toast_text = i18n.tr("工具栏已恢复自动跟随", "Toolbar auto-follow restored");
        ov.loupe_toast_until_ms = now_epoch_ms() + 1200;
        return DoubleClickOutcome::Redraw;
    }

    // 2. 双击工具栏或弹窗区域不触发双击复制
    if ov.active_popup.is_open()
        || is_point_on_any_toolbar_chrome(&st.last_toolbar_layout, pt)
    {
        return DoubleClickOutcome::Ignored;
    }

    // 3. 双击 SizeHUD 本体 -> 原地精确尺寸输入 (W x H)
    if st.last_size_hud.body_hit_rect.is_valid()
        && st.last_size_hud.body_hit_rect.contains_point(p)
        && let Some(sel) = current_selection_rect(ov)
    {
        ov.close_all_popups(false);
        ov.size_inline_edit
            .begin(sel.width(), sel.height(), now_epoch_ms());
        return DoubleClickOutcome::Redraw;
    }

    // 4. 多点折线绘制中双击 -> 完成并提交折线
    if !st.multi_point_vertices.is_empty() {
        let ok = st.multi_point_vertices.len() >= 2;
        finalize_multi_point_line(ov, st, ok);
        return DoubleClickOutcome::Redraw;
    }

    // 5. 内联文本编辑态下双击选词（绝不触发双击完成复制！）
    if let Some(inline) = ov.inline_text_edit.clone()
        && let Some(elem) = ov.document.elements().iter().find(|e| e.id == inline.element_id)
    {
        let next = crate::capture::live_window::text_ime::select_word_or_all_at_point(elem, pt, 2);
        ov.inline_text_edit = Some(next);
        return DoubleClickOutcome::Redraw;
    }

    // 5b. 双击已有文本框 -> 进入内联文本编辑态
    let mon = resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds);
    let hit_rad = (8.0 * mon.dpi_scale.clamp(1.0, 4.0)).round() as i32;
    if let Some((eid, _)) =
        hit_test_markup_elements(ov.document.elements(), PointI::new(pt.0, pt.1), hit_rad)
    {
        if let Some(elem) = ov.document.elements().iter().find(|e| e.id == eid)
            && matches!(elem.tool, MarkupTool::Text | MarkupTool::CurvedText)
        {
            let len = elem.text.chars().count();
            ov.selected_element_id = Some(eid);
            ov.inline_text_edit = Some(InlineTextEditState {
                element_id: eid,
                caret_pos: len,
                sel_range: None,
                blink_start_ms: now_epoch_ms(),
            });
            return DoubleClickOutcome::Redraw;
        }
        // 双击命中其他已有图元（序号/放大镜等）时不误触发双击复制（[4.6]）
        return DoubleClickOutcome::Ignored;
    }

    // 6. 双击选区内部：按配置与工具动力学守卫（序号/放大镜/文字/橡皮擦连点绝不误杀关闭截屏！[4.6]）
    if !ov.runtime_prefs.double_click_copy {
        return DoubleClickOutcome::Ignored;
    }
    if ov.active_tool.is_some() && !ov.runtime_prefs.double_click_copy_while_marking {
        return DoubleClickOutcome::Ignored;
    }
    if matches!(
        ov.active_tool,
        Some(
            MarkupTool::Number
                | MarkupTool::Magnifier
                | MarkupTool::Text
                | MarkupTool::CurvedText
                | MarkupTool::Eraser
                | MarkupTool::TextReplace
        )
    ) {
        return DoubleClickOutcome::Ignored;
    }
    if let Some(sel) = current_selection_rect(ov)
        && pt.0 >= sel.left
        && pt.0 <= sel.right
        && pt.1 >= sel.top
        && pt.1 <= sel.bottom
    {
        let now = now_epoch_ms();
        if let Some(last_id) = st.last_commit_element_id.take()
            && now.saturating_sub(st.last_commit_ms) <= 380
        {
            let should_rollback = ov
                .document
                .elements()
                .iter()
                .find(|e| e.id == last_id)
                .is_some_and(|e| {
                    let bb = e.bounding_box();
                    (bb.width() <= 14 && bb.height() <= 14)
                        || (matches!(e.tool, MarkupTool::Text | MarkupTool::CurvedText)
                            && e.text.trim().is_empty())
                });
            if should_rollback {
                let _ = ov.document.remove_element_silent(last_id);
                if ov.selected_element_id == Some(last_id) {
                    ov.selected_element_id = None;
                }
            }
        }
        crate::capture::live_window::text_ime::commit_inline_text_edit(ov);
        let cmd_id = if ov.scene.mode == OverlayModeKind::RecordRegion {
            12
        } else {
            11
        };
        return DoubleClickOutcome::InvokeCommand(cmd_id);
    }

    DoubleClickOutcome::Ignored
}
