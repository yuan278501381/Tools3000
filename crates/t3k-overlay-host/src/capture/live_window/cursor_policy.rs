//! 截图 / 录屏选区全状态鼠标光标策略 (`cursor_policy.rs`)。
//!
//! 1:1 对齐 `main:CaptureInput.cpp::updateHoverCursor` 三级+层级优先级：
//! - Level 1: 进行中的交互拖拽（工具栏拖拽 / 文本编辑 / 选区拉伸 / 图元端点与整体拖拽 / 标绘中）；
//! - Level 2: UI 浮层与控制面板（工具栏握把 / 工具栏面板 / Popover 交互项 / SizeHUD 尺寸胶囊）；
//! - Level 3: 选区 8 向外框手柄与边框拖拽带；
//! - Level 4: 画布上已选中或悬停的矢量图元（含端点控点与文本 `IBeam`）；
//! - Level 5: 选区内部画布按当前标注工具分发（`Text -> IBeam`、`RecordRegion/无工具 -> SizeAll`、其余工具 `-> Cross`）；
//! - Level 6/7: 选区外部统一 `Arrow` 杜绝十字准星泄漏；选区前 `RecordRegion -> Arrow`、`Screenshot -> Cross`。

use t3k_capture_grab::{HitArea, OverlayModeKind};
use t3k_capture_markup::expand_canvas::SelectionHandle;
use t3k_capture_markup::hit_test::{hit_test_element, hit_test_elements};
use t3k_capture_markup::{ActiveCapturePopup, MarkupTool, PointI};
use t3k_graphics::{PointF, RectF};
use windows::Win32::UI::WindowsAndMessaging::{
    IDC_ARROW, IDC_CROSS, IDC_HAND, IDC_IBEAM, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE,
    IDC_SIZEWE, LoadCursorW, SetCursor,
};
use windows::core::PCWSTR;

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::input_handler::{CaptureInteractionState, current_selection_rect};
use crate::capture::live_window::popovers::layout_active_popup;
use crate::capture::live_window::screen_grab::resolve_monitor_work_for_point;
use crate::capture::live_window::toolbar_layout::hit_test_toolbar_button;

/// 全状态纯逻辑光标分类枚举（便于跨模块无 Win32 副作用单测验证）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureCursorKind {
    Arrow,
    Hand,
    IBeam,
    SizeAll,
    SizeNwSe,
    SizeNeSw,
    SizeWe,
    SizeNs,
    Cross,
}

impl CaptureCursorKind {
    /// 映射为 Win32 系统标准光标资源 ID。
    #[inline]
    pub const fn to_win32_cursor_id(self) -> PCWSTR {
        match self {
            Self::Arrow => IDC_ARROW,
            Self::Hand => IDC_HAND,
            Self::IBeam => IDC_IBEAM,
            Self::SizeAll => IDC_SIZEALL,
            Self::SizeNwSe => IDC_SIZENWSE,
            Self::SizeNeSw => IDC_SIZENESW,
            Self::SizeWe => IDC_SIZEWE,
            Self::SizeNs => IDC_SIZENS,
            Self::Cross => IDC_CROSS,
        }
    }
}

/// 选区控制柄 (`HitArea`) 到光标形态的映射。
#[inline]
pub const fn cursor_for_hit_area(area: HitArea) -> CaptureCursorKind {
    match area {
        HitArea::LT | HitArea::RB => CaptureCursorKind::SizeNwSe,
        HitArea::RT | HitArea::LB => CaptureCursorKind::SizeNeSw,
        HitArea::L | HitArea::R => CaptureCursorKind::SizeWe,
        HitArea::T | HitArea::B => CaptureCursorKind::SizeNs,
        HitArea::Body => CaptureCursorKind::SizeAll,
        HitArea::None => CaptureCursorKind::Arrow,
    }
}

/// 矢量图元控制柄 (`SelectionHandle`) 到光标形态的映射。
#[inline]
pub const fn cursor_for_selection_handle(handle: SelectionHandle) -> CaptureCursorKind {
    match handle {
        SelectionHandle::LeftTop | SelectionHandle::RightBottom => CaptureCursorKind::SizeNwSe,
        SelectionHandle::RightTop | SelectionHandle::LeftBottom => CaptureCursorKind::SizeNeSw,
        SelectionHandle::Left | SelectionHandle::Right => CaptureCursorKind::SizeWe,
        SelectionHandle::Top | SelectionHandle::Bottom => CaptureCursorKind::SizeNs,
        SelectionHandle::Body => CaptureCursorKind::SizeAll,
    }
}

/// 判断点是否严格处于矩形内部 `[left, right) x [top, bottom)`。
#[inline]
fn rect_contains_pt(rect: t3k_graphics::RectI, pt: (i32, i32)) -> bool {
    pt.0 >= rect.left && pt.0 < rect.right && pt.1 >= rect.top && pt.1 < rect.bottom
}

/// 解析指定屏幕坐标下当前应展示的鼠标光标类型。
pub fn resolve_capture_cursor_kind(
    ov: &CaptureOverlayMultiMonitor,
    st: &CaptureInteractionState,
    pt: (i32, i32),
) -> CaptureCursorKind {
    // Level 0: 多区拼图捕获态（1:1 对照 main:CaptureCollageInput::updateCollageHoverCursor）
    if ov.collage.active() {
        return if ov.collage.hit(pt) >= 0 {
            CaptureCursorKind::Hand
        } else {
            CaptureCursorKind::Cross
        };
    }
    let p = PointF::new(pt.0 as f32, pt.1 as f32);
    let mon = resolve_monitor_work_for_point(pt, &ov.monitor_works, ov.virtual_bounds);
    let hit_rad = (8.0 * mon.dpi_scale.clamp(1.0, 4.0)).round() as i32;

    if let Some(sel) = current_selection_rect(ov) {
        // ========== Level 1: 进行中的交互拖拽操作 (最高优先级) ==========
        if st.dragging_toolbar {
            return CaptureCursorKind::SizeAll;
        }
        if st.resizing_handle != HitArea::None {
            return cursor_for_hit_area(st.resizing_handle);
        }
        if st.dragging_select {
            return CaptureCursorKind::Cross;
        }
        if st.dragging_element_id.is_some() {
            return match st.dragging_element_handle {
                Some(h) => cursor_for_selection_handle(h),
                None => CaptureCursorKind::SizeAll,
            };
        }
        if st.drawing_markup {
            return if matches!(
                ov.active_tool,
                Some(MarkupTool::Text | MarkupTool::CurvedText)
            ) {
                CaptureCursorKind::IBeam
            } else {
                CaptureCursorKind::Cross
            };
        }

        // ========== Level 2: UI 浮层与控制面板 (活动 Popover 优先于工具栏 / SizeHUD) ==========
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
            let (popup_rect, hit_items) = layout_active_popup(ov, anchor, mon);
            let panel_rc = RectF::new(popup_rect.left, popup_rect.top, popup_rect.right, popup_rect.bottom);
            let over_item = hit_items.iter().any(|item| item.rect.contains_point(p));
            if panel_rc.contains_point(p) || over_item {
                let interactive_hand = matches!(
                    ov.active_popup,
                    ActiveCapturePopup::ToolbarCustomizer(_)
                        | ActiveCapturePopup::StylePopover(_)
                        | ActiveCapturePopup::AspectRatioPopup(_)
                        | ActiveCapturePopup::SizeMenuPopup(_)
                        | ActiveCapturePopup::QrResultPopup(_)
                );
                return if interactive_hand && over_item {
                    CaptureCursorKind::Hand
                } else {
                    CaptureCursorKind::Arrow
                };
            }
        }
        if st.last_toolbar_layout.grip_rect.is_valid()
            && st.last_toolbar_layout.grip_rect.contains_point(p)
        {
            return CaptureCursorKind::SizeAll;
        }
        if hit_test_toolbar_button(&st.last_toolbar_layout, pt).is_some()
            || crate::capture::live_window::toolbar_render::is_point_on_any_toolbar_chrome(
                &st.last_toolbar_layout,
                pt,
            )
        {
            return CaptureCursorKind::Arrow;
        }
        if st.last_size_hud.outer_rect.is_valid()
            && st.last_size_hud.outer_rect.contains_point(p)
        {
            return CaptureCursorKind::Hand;
        }

        // ========== Level 3: 选区 8 向外框手柄与边框拖拽带 ==========
        let in_selection = rect_contains_pt(sel, pt);
        let sel_area = t3k_capture_grab::selection::hit_test_selection_area(sel, pt, hit_rad);
        if sel_area != HitArea::None && sel_area != HitArea::Body {
            return cursor_for_hit_area(sel_area);
        }
        if sel_area == HitArea::Body
            && (ov.scene.mode == OverlayModeKind::RecordRegion || !in_selection)
        {
            return CaptureCursorKind::SizeAll;
        }

        // ========== Level 4: 画布上已选中的激活元素或悬停元素 ==========
        let eraser_active = matches!(
            ov.active_tool,
            Some(MarkupTool::Eraser | MarkupTool::TextReplace)
        );
        if !eraser_active {
            let local_pt = PointI::new(pt.0, pt.1);
            if let Some(sel_id) = ov.selected_element_id
                && let Some(sel_elem) = ov.document.elements().iter().find(|e| e.id == sel_id)
                && let Some(mut handle) = hit_test_element(sel_elem, local_pt, hit_rad, true)
            {
                if !in_selection && handle == SelectionHandle::Body {
                    // 选区外部仅放行伸出选区边缘的缩放/端点控点
                } else {
                    if matches!(sel_elem.tool, MarkupTool::Text | MarkupTool::CurvedText)
                        && handle == SelectionHandle::Body
                    {
                        return if ov.inline_text_edit.is_some() {
                            CaptureCursorKind::IBeam
                        } else {
                            CaptureCursorKind::SizeAll
                        };
                    }
                    // 对箭头/线段端点控点展示精确十字定位
                    if matches!(
                        sel_elem.tool,
                        MarkupTool::Arrow
                            | MarkupTool::CurvedArrow
                            | MarkupTool::Line
                            | MarkupTool::DashedLine
                    ) && handle != SelectionHandle::Body
                    {
                        handle = SelectionHandle::Body;
                    }
                    return cursor_for_selection_handle(handle);
                }
            }

            if in_selection
                && let Some(hit) = hit_test_elements(ov.document.elements(), local_pt, hit_rad)
            {
                let hovered_elem = ov.document.elements().iter().find(|e| e.id == hit.element_id);
                if hovered_elem.is_some_and(|e| matches!(e.tool, MarkupTool::Text | MarkupTool::CurvedText))
                    && hit.handle == SelectionHandle::Body
                {
                    return CaptureCursorKind::IBeam;
                }
                if hovered_elem.is_some_and(|e| {
                    matches!(
                        e.tool,
                        MarkupTool::Arrow
                            | MarkupTool::CurvedArrow
                            | MarkupTool::Line
                            | MarkupTool::DashedLine
                    )
                }) {
                    return CaptureCursorKind::SizeAll;
                }
                return cursor_for_selection_handle(hit.handle);
            }
        }

        // ========== Level 5: 选区内部画布按当前标注工具分发 ==========
        if in_selection {
            if ov.scene.mode == OverlayModeKind::RecordRegion || ov.active_tool.is_none() {
                return CaptureCursorKind::SizeAll;
            }
            if matches!(
                ov.active_tool,
                Some(MarkupTool::Text | MarkupTool::CurvedText)
            ) {
                return if ov.inline_text_edit.is_some() {
                    CaptureCursorKind::Arrow
                } else {
                    CaptureCursorKind::IBeam
                };
            }
            return CaptureCursorKind::Cross;
        }

        // ========== Level 6: 选区外部杜绝十字准星泄漏 ==========
        return CaptureCursorKind::Arrow;
    }

    // ========== Level 7: 未建立选区初始态 ==========
    if ov.scene.mode == OverlayModeKind::RecordRegion && !st.dragging_select {
        CaptureCursorKind::Arrow
    } else {
        CaptureCursorKind::Cross
    }
}

/// 解析并将对应 Win32 光标立即应用到当前窗口线程。
pub fn apply_capture_cursor(
    ov: &CaptureOverlayMultiMonitor,
    st: &CaptureInteractionState,
    pt: (i32, i32),
) -> CaptureCursorKind {
    let kind = resolve_capture_cursor_kind(ov, st, pt);
    unsafe {
        if let Ok(hcur) = LoadCursorW(None, kind.to_win32_cursor_id()) {
            let _ = SetCursor(Some(hcur));
        }
    }
    kind
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::capture_overlay::InlineTextEditState;
    use t3k_capture_markup::{
        ArrowStyle, MarkupElement, StylePopoverPopupState, StylePopoverType,
    };
    use t3k_graphics::{MonitorWorkArea, RectF, RectI};
    use t3k_screen_selector::{SelectorClientRole, SelectorSessionState};

    fn make_selected_overlay(mode: OverlayModeKind, sel: RectI) -> CaptureOverlayMultiMonitor {
        let mut ov = CaptureOverlayMultiMonitor::default();
        ov.scene.mode = mode;
        ov.monitor_works = vec![MonitorWorkArea::new(
            RectF::from_xywh(0.0, 0.0, 1920.0, 1080.0),
            1.0,
        )];
        ov.selector = SelectorSessionState::new_idle(
            t3k_screen_selector::ScreenRect::new(0, 0, 1920, 1080),
            Default::default(),
        );
        let role = if mode == OverlayModeKind::RecordRegion {
            SelectorClientRole::Recording
        } else {
            SelectorClientRole::Screenshot
        };
        let _ = ov.selector.begin_for_role(role);
        ov.selector.selection = Some(t3k_screen_selector::ScreenRect::new(
            sel.left,
            sel.top,
            sel.width(),
            sel.height(),
        ));
        ov
    }

    #[test]
    fn cursor_policy_covers_pre_selection_and_dragging_priorities() {
        let mut ov_rec = CaptureOverlayMultiMonitor::default();
        ov_rec.scene.mode = OverlayModeKind::RecordRegion;
        let mut st = CaptureInteractionState::default();
        assert_eq!(
            resolve_capture_cursor_kind(&ov_rec, &st, (300, 300)),
            CaptureCursorKind::Arrow
        );

        let mut ov_shot = CaptureOverlayMultiMonitor::default();
        ov_shot.scene.mode = OverlayModeKind::Screenshot;
        assert_eq!(
            resolve_capture_cursor_kind(&ov_shot, &st, (300, 300)),
            CaptureCursorKind::Cross
        );

        // 有选区后进入 Level 1 优先级校验
        let mut ov = make_selected_overlay(OverlayModeKind::Screenshot, RectI::new(100, 100, 600, 500));
        st.dragging_toolbar = true;
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (200, 200)),
            CaptureCursorKind::SizeAll
        );
        st.dragging_toolbar = false;

        st.resizing_handle = HitArea::RT;
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (200, 200)),
            CaptureCursorKind::SizeNeSw
        );
        st.resizing_handle = HitArea::None;

        st.drawing_markup = true;
        ov.active_tool = Some(MarkupTool::Text);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (200, 200)),
            CaptureCursorKind::IBeam
        );
        ov.active_tool = Some(MarkupTool::Arrow);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (200, 200)),
            CaptureCursorKind::Cross
        );
    }

    #[test]
    fn cursor_policy_covers_toolbar_popup_sizehud_and_selection_handles() {
        let mut ov = make_selected_overlay(OverlayModeKind::Screenshot, RectI::new(100, 100, 700, 600));
        let mut st = CaptureInteractionState::default();
        st.last_toolbar_layout.grip_rect = RectF::from_xywh(120.0, 620.0, 16.0, 32.0);
        st.last_toolbar_layout.primary_rect = RectF::from_xywh(120.0, 620.0, 420.0, 44.0);
        st.last_size_hud.outer_rect = RectF::from_xywh(100.0, 66.0, 140.0, 26.0);

        // 握把 -> SizeAll；工具栏空白 -> Arrow；SizeHUD -> Hand
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (128, 632)),
            CaptureCursorKind::SizeAll
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (200, 632)),
            CaptureCursorKind::Arrow
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (150, 76)),
            CaptureCursorKind::Hand
        );

        // 样式弹窗交互按钮 -> Hand，弹窗空白 -> Arrow
        ov.set_active_popup(ActiveCapturePopup::StylePopover(StylePopoverPopupState {
            kind: StylePopoverType::ShapeBorder,
            rect: Default::default(),
        }));
        let mon = MonitorWorkArea::new(RectF::from_xywh(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let (popup_rc, items) = layout_active_popup(&ov, st.last_toolbar_layout.primary_rect, mon);
        assert!(!items.is_empty());
        let first_item = items[0].rect.center();
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (first_item.x as i32, first_item.y as i32)),
            CaptureCursorKind::Hand
        );
        // 即使弹窗矩形与主工具栏握把/面板矩形重叠，active_popup 也必须优先于工具栏获得光标控制权
        let saved_primary = st.last_toolbar_layout.primary_rect;
        let saved_grip = st.last_toolbar_layout.grip_rect;
        st.last_toolbar_layout.secondary_rect = saved_primary;
        st.last_toolbar_layout.primary_rect = RectF::from_xywh(
            popup_rc.left,
            popup_rc.top,
            popup_rc.right - popup_rc.left,
            popup_rc.bottom - popup_rc.top,
        );
        st.last_toolbar_layout.grip_rect = items[0].rect;
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (first_item.x as i32, first_item.y as i32)),
            CaptureCursorKind::Hand
        );
        st.last_toolbar_layout.secondary_rect = RectF::default();
        st.last_toolbar_layout.primary_rect = saved_primary;
        st.last_toolbar_layout.grip_rect = saved_grip;
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (popup_rc.left as i32 + 2, popup_rc.top as i32 + 2)),
            CaptureCursorKind::Arrow
        );
        ov.set_active_popup(ActiveCapturePopup::None);

        // 选区 8 向控点 + 内部 vs 外部
        ov.active_tool = Some(MarkupTool::Text);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (100, 100)),
            CaptureCursorKind::SizeNwSe
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (700, 100)),
            CaptureCursorKind::SizeNeSw
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (400, 100)),
            CaptureCursorKind::SizeNs
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (100, 350)),
            CaptureCursorKind::SizeWe
        );
        // 选区内部：Text 工具 -> IBeam；Arrow 工具 -> Cross；无工具 -> SizeAll；选区外 -> Arrow
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (300, 300)),
            CaptureCursorKind::IBeam
        );
        ov.inline_text_edit = Some(InlineTextEditState {
            element_id: 1,
            caret_pos: 2,
            sel_range: None,
            blink_start_ms: 0,
        });
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (300, 300)),
            CaptureCursorKind::Arrow
        );
        ov.inline_text_edit = None;

        ov.active_tool = Some(MarkupTool::Arrow);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (300, 300)),
            CaptureCursorKind::Cross
        );
        ov.active_tool = None;
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (300, 300)),
            CaptureCursorKind::SizeAll
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (30, 30)),
            CaptureCursorKind::Arrow
        );
    }

    #[test]
    fn cursor_policy_detects_arrow_and_rect_elements_even_with_active_tool() {
        let mut ov = make_selected_overlay(OverlayModeKind::Screenshot, RectI::new(100, 100, 800, 700));
        ov.active_tool = Some(MarkupTool::Arrow);
        let mut arrow = MarkupElement::new(0, MarkupTool::Arrow);
        arrow.arrow_style = ArrowStyle::Standard;
        arrow.start_pt = PointI::new(220, 260);
        arrow.end_pt = PointI::new(420, 260);
        arrow.thickness = 4.0;
        let arrow_id = ov.push_annotation(arrow);

        let mut rect = MarkupElement::new(0, MarkupTool::Rectangle);
        rect.start_pt = PointI::new(220, 360);
        rect.end_pt = PointI::new(420, 480);
        rect.thickness = 3.0;
        let _rect_id = ov.push_annotation(rect);
        ov.selected_element_id = Some(arrow_id);

        let st = CaptureInteractionState::default();
        // 即使当前激活工具是 Arrow，鼠标悬停在旧箭头或矩形控点上也必须切换为拖拽/缩放光标
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (320, 260)),
            CaptureCursorKind::SizeAll
        );
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (220, 360)),
            CaptureCursorKind::SizeNwSe
        );
        // 空白处保持 Cross
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (650, 620)),
            CaptureCursorKind::Cross
        );

        // 橡皮擦下忽略已有图元，保持 Cross
        ov.active_tool = Some(MarkupTool::Eraser);
        assert_eq!(
            resolve_capture_cursor_kind(&ov, &st, (320, 260)),
            CaptureCursorKind::Cross
        );
    }
}
