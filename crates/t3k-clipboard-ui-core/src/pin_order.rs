// ─────────────────────────────────────────────────────────────────────────────
// pin_order.rs — 剪贴板多条置顶自定义排序纯状态机与 #543 行内操作条几何解算
//
// 核心职责:
//   1. 右键菜单边界可见性/禁用态计算（可见置顶数 >= 2 时展示「移至最顶 / 上移一位 / 下移一位」）；
//   2. 左侧独立拖拽排序把手状态机 + 2px 主题色插入指示线几何解算；
//   3. 快照回传后的焦点锁定跟随；
//   4. #543 行内操作条几何求解模型（安全操作前置 + 1px 竖线隔离危险删除 + 尾端 dx=0px 锚点）。
// ─────────────────────────────────────────────────────────────────────────────

use serde_json::json;

use crate::protocol::ClipboardItemDto;
use crate::selection::SelectionState;

pub const PIN_MOVE_UP: i32 = -1;
pub const PIN_MOVE_DOWN: i32 = 1;
pub const PIN_MOVE_TOP: i32 = -2;
pub const PIN_MOVE_BOTTOM: i32 = 2;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinOrderUiState {
    pub pending_focus_item_id: Option<u64>,
    pub drag_source_row: Option<usize>,
    pub drag_source_id: u64,
    pub drop_target_id: Option<u64>,
    pub drop_insert_after: bool,
    pub drop_indicator_slot: i32,
}

impl PinOrderUiState {
    pub fn reset_drag(&mut self) {
        self.drag_source_row = None;
        self.drag_source_id = 0;
        self.drop_target_id = None;
        self.drop_insert_after = false;
        self.drop_indicator_slot = -1;
    }

    pub fn reset_all(&mut self) {
        self.pending_focus_item_id = None;
        self.reset_drag();
    }
}

/// 提取当前可见列表中所有置顶条目的 ID（按当前渲染顺序，供所见即所得调序使用）
pub fn visible_pinned_ids(items: &[ClipboardItemDto]) -> Vec<u64> {
    items
        .iter()
        .filter(|item| item.pinned)
        .map(|item| item.id)
        .collect()
}

/// 统计当前可见列表顶部连续置顶条目数量
pub fn visible_pinned_count(items: &[ClipboardItemDto]) -> usize {
    items.iter().filter(|item| item.pinned).count()
}

/// 判断当前列表视图是否允许显示左侧置顶拖拽排序把手
pub fn can_reorder_pinned_list(
    items: &[ClipboardItemDto],
    trash_mode: bool,
    multi_select_active: bool,
) -> bool {
    !trash_mode && !multi_select_active && visible_pinned_count(items) >= 2
}

/// 右键菜单置顶调序四元标志：`(show_section, can_move_top, can_move_up, can_move_down)`
pub fn context_menu_pin_order_flags(
    items: &[ClipboardItemDto],
    row: usize,
    trash_mode: bool,
) -> (bool, bool, bool, bool) {
    if trash_mode {
        return (false, false, false, false);
    }
    let Some(item) = items.get(row) else {
        return (false, false, false, false);
    };
    if !item.pinned {
        return (false, false, false, false);
    }
    let pinned_ids = visible_pinned_ids(items);
    if pinned_ids.len() < 2 {
        return (false, false, false, false);
    }
    let Some(pos) = pinned_ids.iter().position(|&id| id == item.id) else {
        return (false, false, false, false);
    };
    let can_up = pos > 0;
    let can_down = pos + 1 < pinned_ids.len();
    (true, can_up, can_up, can_down)
}

/// 纯几何求解：将拖拽把手指针位置映射为目标置顶条目行号、插入方向与 2px 插入指示线槽位。
/// 返回 `Some((target_row, insert_after, indicator_slot))`；若落点等价于原位（无实际移动）返回 `None`。
pub fn compute_pin_drop_indicator(
    list_local_y: f32,
    viewport_y: f32,
    row_h: f32,
    pinned_count: usize,
    drag_row: usize,
) -> Option<(usize, bool, i32)> {
    if pinned_count < 2 || drag_row >= pinned_count || !row_h.is_finite() || row_h <= 0.0 {
        return None;
    }
    if !list_local_y.is_finite() || !viewport_y.is_finite() {
        return None;
    }
    let max_content_y = (pinned_count as f32) * row_h;
    let content_y = (list_local_y - viewport_y).clamp(0.0, max_content_y);
    let raw_row =
        ((content_y / row_h).floor() as isize).clamp(0, (pinned_count - 1) as isize) as usize;
    let in_row = content_y - (raw_row as f32) * row_h;
    let insert_after = in_row >= row_h * 0.5;
    let indicator_slot = if insert_after { raw_row + 1 } else { raw_row };
    if indicator_slot == drag_row || indicator_slot == drag_row + 1 {
        return None;
    }
    Some((raw_row, insert_after, indicator_slot as i32))
}

/// 快照刷新后将选中焦点锁定跟随至刚移动的置顶条目（返回新行号以驱动滚动入视口）
pub fn apply_pending_focus_id(
    items: &[ClipboardItemDto],
    selection: &mut SelectionState,
    pending_id: &mut Option<u64>,
) -> Option<usize> {
    let target_id = pending_id.take()?;
    let new_idx = items.iter().position(|it| it.id == target_id)?;
    selection.active_index = new_idx;
    selection.anchor_id = Some(target_id);
    Some(new_idx)
}

/// 解析三档密度与当前 UI 缩放下的单行逻辑高度
pub fn density_row_height_logical(density: &str, ui_scale: f32) -> f32 {
    let base = match density {
        "compact" => 34.0,
        "standard" => 68.0,
        _ => 116.0,
    };
    (base * ui_scale).round()
}

/// 构造 `movePinnedItem` 宿主动作 JSON 载荷
pub fn build_move_pinned_item_payload(
    item_id: u64,
    move_action: i32,
    visible_pinned_ids: Vec<u64>,
) -> serde_json::Value {
    json!({
        "action": "movePinnedItem",
        "id": item_id,
        "moveAction": move_action,
        "visiblePinnedIds": visible_pinned_ids,
    })
}

/// 构造 `reorderPinnedItem` 宿主动作 JSON 载荷
pub fn build_reorder_pinned_item_payload(
    drag_id: u64,
    target_id: u64,
    insert_after: bool,
) -> serde_json::Value {
    json!({
        "action": "reorderPinnedItem",
        "dragId": drag_id,
        "targetId": target_id,
        "insertAfter": insert_after,
    })
}

/// 解析单次置顶快捷移动命令名称对应的方向常量（Alt+↑ / Alt+↓ / Alt+Home）
pub fn pin_move_action_from_command(key: &str) -> Option<i32> {
    match key {
        "PinMoveUp" | "pinMoveUp" => Some(PIN_MOVE_UP),
        "PinMoveDown" | "pinMoveDown" => Some(PIN_MOVE_DOWN),
        "PinMoveTop" | "pinMoveTop" => Some(PIN_MOVE_TOP),
        "PinMoveBottom" | "pinMoveBottom" => Some(PIN_MOVE_BOTTOM),
        _ => None,
    }
}

/// #543 行内操作条几何解算结果（安全操作前置 + 1px 竖线隔离危险删除 + 全按钮 0px 重叠 + 尾端 dx=0px 锚点）
#[derive(Debug, Clone)]
pub struct InlineBarGeometry {
    /// 从左到右按物理坐标排序后的可见按钮区间 `(id, left, right)`
    pub ordered_slots: Vec<(&'static str, f32, f32)>,
    pub bar_left: f32,
    pub bar_right: f32,
    pub pad_x: f32,
    pub gap: f32,
    pub sep_w: f32,
    pub trail_pad: f32,
    /// 尾端按钮外缘相对卡片内容尾端锚线的水平偏移（正常几何下恒等于 0.0px）
    pub trailing_anchor_dx: f32,
}

/// 求解卡片悬浮行内操作条的精确水平几何布局（覆盖舒适/标准/紧凑三档密度、任意缩放、LTR/RTL 镜像）
pub fn eval_inline_action_bar_geometry(
    card_w: f32,
    density: &str,
    ui_scale: f32,
    is_rtl: bool,
    can_reannotate: bool,
    can_pin_screen: bool,
) -> InlineBarGeometry {
    let btn_w = (22.0 * ui_scale).round();
    let pad_x = 2.0_f32;
    let gap = 2.0_f32;
    let sep_w = 7.0_f32;
    let trail_pad = match density {
        "compact" => (8.0 * ui_scale).round(),
        "standard" => (10.0 * ui_scale).round(),
        _ => (11.0 * ui_scale).round(),
    };
    let eff_reannotate = can_reannotate && density != "compact";
    let bar_inset = trail_pad - pad_x;
    let safe_group_w = btn_w
        + if can_pin_screen { gap + btn_w } else { 0.0 }
        + if eff_reannotate { gap + btn_w } else { 0.0 }
        + gap
        + btn_w;
    let normal_content_w = safe_group_w + sep_w + btn_w;
    let bar_w = normal_content_w + pad_x * 2.0;
    let bar_x = if is_rtl {
        bar_inset
    } else {
        card_w - bar_w - bar_inset
    };

    let copy_x = bar_x
        + if is_rtl {
            bar_w - pad_x - btn_w
        } else {
            pad_x
        };
    let pin_item_x = bar_x
        + if is_rtl {
            bar_w - pad_x - btn_w - gap - btn_w
        } else {
            pad_x + btn_w + gap
        };
    let reannotate_x = bar_x
        + if is_rtl {
            bar_w
                - pad_x
                - btn_w
                - gap
                - if can_pin_screen { btn_w + gap } else { 0.0 }
                - btn_w
        } else {
            pad_x + btn_w + gap + if can_pin_screen { btn_w + gap } else { 0.0 }
        };
    let act_pin_x = bar_x
        + if is_rtl {
            pad_x + btn_w + sep_w
        } else {
            pad_x + safe_group_w - btn_w
        };
    let del_x = bar_x
        + if is_rtl {
            pad_x
        } else {
            bar_w - pad_x - btn_w
        };

    let mut slots = vec![("copy", copy_x, copy_x + btn_w)];
    if can_pin_screen {
        slots.push(("pinItem", pin_item_x, pin_item_x + btn_w));
    }
    if eff_reannotate {
        slots.push(("reannotate", reannotate_x, reannotate_x + btn_w));
    }
    slots.push(("pin", act_pin_x, act_pin_x + btn_w));
    slots.push(("delete", del_x, del_x + btn_w));
    slots.sort_by(|a, b| a.1.total_cmp(&b.1));

    // LTR 尾端锚点 = card_w - trail_pad；RTL 尾端锚点 = trail_pad
    let trailing_anchor_dx = if is_rtl {
        slots.first().map(|s| s.1 - trail_pad).unwrap_or(0.0)
    } else {
        slots
            .last()
            .map(|s| s.2 - (card_w - trail_pad))
            .unwrap_or(0.0)
    };

    InlineBarGeometry {
        ordered_slots: slots,
        bar_left: bar_x,
        bar_right: bar_x + bar_w,
        pad_x,
        gap,
        sep_w,
        trail_pad,
        trailing_anchor_dx,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_item(id: u64, pinned: bool, pin_order: i64) -> ClipboardItemDto {
        ClipboardItemDto {
            id,
            kind: "text".to_string(),
            preview: format!("Item {}", id),
            pinned,
            pin_order,
            ..Default::default()
        }
    }

    #[test]
    fn context_menu_pin_order_flags_enforce_bounds_and_modes() {
        let single_pin = vec![mk_item(1, true, 1000), mk_item(2, false, 0)];
        assert_eq!(
            context_menu_pin_order_flags(&single_pin, 0, false),
            (false, false, false, false)
        );
        assert_eq!(
            context_menu_pin_order_flags(&single_pin, 1, false),
            (false, false, false, false)
        );
        assert!(!can_reorder_pinned_list(&single_pin, false, false));

        let multi_pin = vec![
            mk_item(10, true, 3000),
            mk_item(20, true, 2000),
            mk_item(30, true, 1000),
            mk_item(40, false, 0),
        ];
        assert!(can_reorder_pinned_list(&multi_pin, false, false));
        assert!(!can_reorder_pinned_list(&multi_pin, true, false));
        assert!(!can_reorder_pinned_list(&multi_pin, false, true));

        assert_eq!(
            context_menu_pin_order_flags(&multi_pin, 0, false),
            (true, false, false, true)
        );
        assert_eq!(
            context_menu_pin_order_flags(&multi_pin, 1, false),
            (true, true, true, true)
        );
        assert_eq!(
            context_menu_pin_order_flags(&multi_pin, 2, false),
            (true, true, true, false)
        );
        assert_eq!(
            context_menu_pin_order_flags(&multi_pin, 3, false),
            (false, false, false, false)
        );
        assert_eq!(
            context_menu_pin_order_flags(&multi_pin, 1, true),
            (false, false, false, false)
        );
    }

    #[test]
    fn compute_pin_drop_indicator_works_across_all_three_densities_and_filters_noops() {
        for density in ["comfortable", "standard", "compact"] {
            let rh = density_row_height_logical(density, 1.0);
            assert_eq!(
                compute_pin_drop_indicator(rh * 0.2, 0.0, rh, 3, 2),
                Some((0, false, 0)),
                "density={}",
                density
            );
            assert_eq!(
                compute_pin_drop_indicator(rh * 0.8, 0.0, rh, 3, 2),
                Some((0, true, 1)),
                "density={}",
                density
            );
            assert_eq!(
                compute_pin_drop_indicator(rh * 1.2, 0.0, rh, 3, 2),
                Some((1, false, 1)),
                "density={}",
                density
            );
            assert_eq!(compute_pin_drop_indicator(rh * 1.8, 0.0, rh, 3, 2), None);
            assert_eq!(compute_pin_drop_indicator(rh * 2.2, 0.0, rh, 3, 2), None);
            assert_eq!(compute_pin_drop_indicator(rh * 2.9, 0.0, rh, 3, 2), None);

            assert_eq!(
                compute_pin_drop_indicator(rh * 5.0, 0.0, rh, 3, 0),
                Some((2, true, 3)),
                "density={}",
                density
            );

            assert_eq!(
                compute_pin_drop_indicator(rh * 0.2, -rh, rh, 3, 2),
                Some((1, false, 1)),
                "scrolled density={}",
                density
            );
        }
    }

    #[test]
    fn pending_focus_follows_reordered_item_across_snapshot_update() {
        let reordered = vec![
            mk_item(30, true, 3000),
            mk_item(10, true, 2000),
            mk_item(20, true, 1000),
        ];
        let mut sel = SelectionState {
            selected_ids: vec![],
            anchor_id: Some(10),
            active_index: 2,
            shift_base_ids: None,
        };
        let mut pending = Some(30u64);
        let new_idx = apply_pending_focus_id(&reordered, &mut sel, &mut pending);
        assert_eq!(new_idx, Some(0));
        assert_eq!(sel.active_index, 0);
        assert_eq!(sel.anchor_id, Some(30));
        assert_eq!(pending, None);
    }

    #[test]
    fn inline_actions_place_safe_actions_first_isolate_delete_and_hold_zero_dx_trailing_anchor() {
        for ui_scale in [0.85_f32, 1.0, 1.12, 1.25, 1.5] {
            for is_rtl in [false, true] {
                for (can_reannotate, can_pin_screen) in
                    [(true, true), (false, true), (false, false)]
                {
                    for density in ["comfortable", "standard", "compact"] {
                        let g = eval_inline_action_bar_geometry(
                            412.0,
                            density,
                            ui_scale,
                            is_rtl,
                            can_reannotate,
                            can_pin_screen,
                        );

                        // #543 尾端 dx=0px 锚点硬约束：末端按钮外缘精准贴合卡片内容尾端基线
                        assert!(
                            g.trailing_anchor_dx.abs() <= 0.001,
                            "trailing anchor dx drift: {} (density={density}, scale={ui_scale}, rtl={is_rtl})",
                            g.trailing_anchor_dx
                        );

                        let eff_reannotate = can_reannotate && density != "compact";
                        let expected: Vec<&'static str> = if is_rtl {
                            let mut v = vec!["delete", "pin"];
                            if eff_reannotate {
                                v.push("reannotate");
                            }
                            if can_pin_screen {
                                v.push("pinItem");
                            }
                            v.push("copy");
                            v
                        } else {
                            let mut v = vec!["copy"];
                            if can_pin_screen {
                                v.push("pinItem");
                            }
                            if eff_reannotate {
                                v.push("reannotate");
                            }
                            v.push("pin");
                            v.push("delete");
                            v
                        };
                        let actual_ids: Vec<&'static str> =
                            g.ordered_slots.iter().map(|s| s.0).collect();
                        assert_eq!(
                            actual_ids, expected,
                            "slot order mismatch: density={density}, rtl={is_rtl}, reannotate={can_reannotate}, pin_screen={can_pin_screen}"
                        );
                        assert!(
                            (g.ordered_slots.first().unwrap().1 - (g.bar_left + g.pad_x)).abs()
                                <= 0.001
                        );
                        assert!(
                            (g.ordered_slots.last().unwrap().2 - (g.bar_right - g.pad_x)).abs()
                                <= 0.001
                        );
                        for pair in g.ordered_slots.windows(2) {
                            let spacing = pair[1].1 - pair[0].2;
                            let is_del_sep = (pair[0].0 == "pin" && pair[1].0 == "delete")
                                || (pair[0].0 == "delete" && pair[1].0 == "pin");
                            let expected_spacing = if is_del_sep { g.sep_w } else { g.gap };
                            assert!(
                                (spacing - expected_spacing).abs() <= 0.001,
                                "spacing/overlap violation between {} and {}: actual={spacing}, expected={expected_spacing}",
                                pair[0].0,
                                pair[1].0
                            );
                        }
                    }
                }
            }
        }
    }
}
