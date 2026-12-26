// ─────────────────────────────────────────────────────────────────────────────
// pin_order.rs — 剪贴板多条置顶自定义排序 UI 控制器（右键/键盘/左侧拖拽把手 SSOT）
//
// 核心职责:
//   1. 右键菜单边界可见性/禁用态计算（可见置顶数 >= 2 时展示「移至最顶 / 上移一位 / 下移一位」）；
//   2. 键盘极速调序 Alt+↑ / Alt+↓ / Alt+Home（获焦/无焦点统一路由，焦点与视口自动跟随）；
//   3. 左侧独立拖拽排序把手状态机 + 2px 主题色插入指示线几何解算（100% 与卡片拖外粘贴物理隔离）；
//   4. 快照回传后的焦点锁定跟随与 16 语种文案同步。
// ─────────────────────────────────────────────────────────────────────────────

use crate::protocol::ClipboardItemDto;
use crate::selection::SelectionState;
use crate::ui_runtime::{
    clone_window, emit_host_action, restore_root_focus_if_interactive, run_ui_callback_guarded,
    with_state, ClipboardPopupWindow, I18nStrings,
};

use serde_json::json;
use slint::{ComponentHandle, SharedString};

pub const PIN_MOVE_UP: i32 = -1;
pub const PIN_MOVE_DOWN: i32 = 1;
pub const PIN_MOVE_TOP: i32 = -2;
pub const PIN_MOVE_BOTTOM: i32 = 2;

#[derive(Debug, Clone, Default)]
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
    let raw_row = ((content_y / row_h).floor() as isize).clamp(0, (pinned_count - 1) as isize) as usize;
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

/// 解析三档密度与当前 UI 缩放下的单行逻辑高度（与 tokens.slint 1:1 对齐）
pub fn density_row_height_logical(density: &str, ui_scale: f32) -> f32 {
    let base = match density {
        "compact" => 34.0,
        "standard" => 68.0,
        _ => 116.0,
    };
    (base * ui_scale).round()
}

/// 同步 16 语种置顶调序文案到 Slint 全局令牌
pub fn sync_pin_order_i18n(win: &ClipboardPopupWindow) {
    let Some(locale) = with_state(|st| st.locale.clone()) else {
        return;
    };
    let tr = win.global::<I18nStrings>();
    tr.set_action_pin_move_top(SharedString::from(locale.tr("actionPinMoveTop")));
    tr.set_action_pin_move_up(SharedString::from(locale.tr("actionPinMoveUp")));
    tr.set_action_pin_move_down(SharedString::from(locale.tr("actionPinMoveDown")));
    tr.set_tip_drag_reorder_pinned(SharedString::from(locale.tr("tipDragReorderPinned")));
}

/// 同步当前列表是否允许显示置顶排序把手到 Slint 根窗口
pub fn sync_can_reorder_pinned(win: &ClipboardPopupWindow) {
    let can = with_state(|st| {
        let inner = st.list_model.inner.borrow();
        let multi_active = st.multi_select_mode || !inner.selection.selected_ids.is_empty();
        can_reorder_pinned_list(&inner.items, st.trash.trash_mode, multi_active)
    })
    .unwrap_or(false);
    win.set_can_reorder_pinned(can);
}

/// 清理进行中的置顶拖拽 UI 状态（窗口隐藏或取消时调用）
pub fn reset_pin_drag_state(win: &ClipboardPopupWindow) {
    with_state(|st| st.pin_order.reset_drag());
    win.set_pin_drag_source_row(-1);
    win.set_pin_drop_indicator_slot(-1);
}

/// 对指定行触发置顶移动（右键菜单与 Alt+↑/↓/Home 共用单一事实源）
pub fn trigger_move_pinned_for_row(row_idx: usize, move_action: i32) -> bool {
    let payload = with_state(|st| {
        if st.trash.trash_mode {
            return None;
        }
        let inner = st.list_model.inner.borrow();
        let (show, can_top, can_up, can_down) =
            context_menu_pin_order_flags(&inner.items, row_idx, false);
        if !show {
            return None;
        }
        let allowed = match move_action {
            PIN_MOVE_TOP => can_top,
            PIN_MOVE_UP => can_up,
            PIN_MOVE_DOWN => can_down,
            PIN_MOVE_BOTTOM => can_down,
            _ => false,
        };
        if !allowed {
            return None;
        }
        let item_id = inner.items.get(row_idx)?.id;
        let visible_ids = visible_pinned_ids(&inner.items);
        drop(inner);
        st.pin_order.pending_focus_item_id = Some(item_id);
        Some(json!({
            "action": "movePinnedItem",
            "id": item_id,
            "moveAction": move_action,
            "visiblePinnedIds": visible_ids
        }))
    })
    .flatten();

    if let Some(p) = payload {
        emit_host_action(p);
        true
    } else {
        false
    }
}

/// 键盘速调入口（Alt+↑ / Alt+↓ / Alt+Home），严格按编辑态与弹窗态隔离
pub fn handle_pin_move_shortcut(win: &ClipboardPopupWindow, key: &str) -> bool {
    let move_action = match key {
        "PinMoveUp" => PIN_MOVE_UP,
        "PinMoveDown" => PIN_MOVE_DOWN,
        "PinMoveTop" => PIN_MOVE_TOP,
        _ => return false,
    };
    if win.get_trash_mode()
        || win.get_detail_is_editing()
        || win.get_creating_group()
        || !win.get_renaming_group_id().is_empty()
        || !win.get_editing_note_item_id().is_empty()
        || win.get_group_picker_mode() != 0
        || win.get_ctx_menu_open()
    {
        return true;
    }
    let active_row = with_state(|st| st.list_model.inner.borrow().selection.active_index);
    if let Some(row) = active_row {
        let _ = trigger_move_pinned_for_row(row, move_action);
    }
    true
}

/// 处理右键菜单中的置顶排序动作，返回是否已消费该动作
pub fn handle_pin_order_ctx_action(row_idx: usize, act: &str) -> bool {
    let move_action = match act {
        "pinMoveTop" => PIN_MOVE_TOP,
        "pinMoveUp" => PIN_MOVE_UP,
        "pinMoveDown" => PIN_MOVE_DOWN,
        _ => return false,
    };
    let _ = trigger_move_pinned_for_row(row_idx, move_action);
    if let Some(w) = clone_window() {
        restore_root_focus_if_interactive(&w);
    }
    true
}

/// 将右键菜单所需的 4 个置顶排序属性同步到窗口
pub fn apply_context_menu_pin_order_flags(win: &ClipboardPopupWindow, row_idx: usize) {
    let (show, can_top, can_up, can_down) = with_state(|st| {
        let inner = st.list_model.inner.borrow();
        context_menu_pin_order_flags(&inner.items, row_idx, st.trash.trash_mode)
    })
    .unwrap_or((false, false, false, false));
    win.set_ctx_menu_show_pin_order(show);
    win.set_ctx_menu_can_pin_top(can_top);
    win.set_ctx_menu_can_pin_up(can_up);
    win.set_ctx_menu_can_pin_down(can_down);
}

/// 绑定左侧拖拽排序把手的全部 Slint 回调
pub fn wire_pin_order_callbacks(win: &ClipboardPopupWindow) {
    win.on_pin_drag_start(|row_idx, local_y, viewport_y, row_h| {
        run_ui_callback_guarded(|| {
            if row_idx < 0 {
                return;
            }
            let idx = row_idx as usize;
            let started = with_state(|st| {
                let inner = st.list_model.inner.borrow();
                let multi_active = st.multi_select_mode || !inner.selection.selected_ids.is_empty();
                if !can_reorder_pinned_list(&inner.items, st.trash.trash_mode, multi_active) {
                    return None;
                }
                let item = inner.items.get(idx)?;
                if !item.pinned {
                    return None;
                }
                let item_id = item.id;
                let pinned_cnt = visible_pinned_count(&inner.items);
                drop(inner);
                st.pin_order.drag_source_row = Some(idx);
                st.pin_order.drag_source_id = item_id;
                let ind = compute_pin_drop_indicator(local_y, viewport_y, row_h, pinned_cnt, idx);
                if let Some((t_row, after, slot)) = ind {
                    let target_id = st.list_model.inner.borrow().items.get(t_row).map(|i| i.id);
                    st.pin_order.drop_target_id = target_id;
                    st.pin_order.drop_insert_after = after;
                    st.pin_order.drop_indicator_slot = slot;
                    Some((row_idx, slot))
                } else {
                    st.pin_order.drop_target_id = None;
                    st.pin_order.drop_insert_after = false;
                    st.pin_order.drop_indicator_slot = -1;
                    Some((row_idx, -1))
                }
            })
            .flatten();

            if let (Some((src_row, slot)), Some(w)) = (started, clone_window()) {
                w.set_ctx_menu_open(false);
                w.set_pin_drag_source_row(src_row);
                w.set_pin_drop_indicator_slot(slot);
            }
        });
    });

    win.on_pin_drag_move(|_row_idx, local_y, viewport_y, row_h| {
        run_ui_callback_guarded(|| {
            let next_slot = with_state(|st| {
                let drag_row = st.pin_order.drag_source_row?;
                let inner = st.list_model.inner.borrow();
                let pinned_cnt = visible_pinned_count(&inner.items);
                let ind = compute_pin_drop_indicator(local_y, viewport_y, row_h, pinned_cnt, drag_row);
                let (target_id, after, slot) = match ind {
                    Some((t_row, after, slot)) => (
                        inner.items.get(t_row).filter(|i| i.pinned).map(|i| i.id),
                        after,
                        slot,
                    ),
                    None => (None, false, -1),
                };
                drop(inner);
                st.pin_order.drop_target_id = target_id;
                st.pin_order.drop_insert_after = after;
                st.pin_order.drop_indicator_slot = slot;
                Some(slot)
            })
            .flatten();

            if let (Some(slot), Some(w)) = (next_slot, clone_window()) {
                if w.get_pin_drop_indicator_slot() != slot {
                    w.set_pin_drop_indicator_slot(slot);
                }
            }
        });
    });

    win.on_pin_drag_end(|_row_idx, local_y, viewport_y, row_h| {
        run_ui_callback_guarded(|| {
            let commit_payload = with_state(|st| {
                let drag_row = st.pin_order.drag_source_row?;
                let drag_id = st.pin_order.drag_source_id;
                let inner = st.list_model.inner.borrow();
                let pinned_cnt = visible_pinned_count(&inner.items);
                let ind = compute_pin_drop_indicator(local_y, viewport_y, row_h, pinned_cnt, drag_row);
                let computed = ind.and_then(|(t_row, after, _)| {
                    inner
                        .items
                        .get(t_row)
                        .filter(|i| i.pinned && i.id != drag_id)
                        .map(|i| (i.id, after))
                });
                drop(inner);
                let fallback = st
                    .pin_order
                    .drop_target_id
                    .filter(|&tid| tid != 0 && tid != drag_id)
                    .map(|tid| (tid, st.pin_order.drop_insert_after));
                let final_target = computed.or(fallback);
                st.pin_order.reset_drag();
                let (target_id, insert_after) = final_target?;
                st.pin_order.pending_focus_item_id = Some(drag_id);
                Some(json!({
                    "action": "reorderPinnedItem",
                    "dragId": drag_id,
                    "targetId": target_id,
                    "insertAfter": insert_after
                }))
            })
            .flatten();

            if let Some(w) = clone_window() {
                w.set_pin_drag_source_row(-1);
                w.set_pin_drop_indicator_slot(-1);
                restore_root_focus_if_interactive(&w);
            }
            if let Some(payload) = commit_payload {
                emit_host_action(payload);
            }
        });
    });

    win.on_pin_drag_cancel(|| {
        run_ui_callback_guarded(|| {
            if let Some(w) = clone_window() {
                reset_pin_drag_state(&w);
            }
        });
    });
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
        // 仅 1 条置顶时隐藏排序菜单项
        assert_eq!(context_menu_pin_order_flags(&single_pin, 0, false), (false, false, false, false));
        assert_eq!(context_menu_pin_order_flags(&single_pin, 1, false), (false, false, false, false));
        assert!(!can_reorder_pinned_list(&single_pin, false, false));

        let multi_pin = vec![
            mk_item(10, true, 3000),
            mk_item(20, true, 2000),
            mk_item(30, true, 1000),
            mk_item(40, false, 0),
        ];
        assert!(can_reorder_pinned_list(&multi_pin, false, false));
        assert!(!can_reorder_pinned_list(&multi_pin, true, false)); // 回收站关闭把手
        assert!(!can_reorder_pinned_list(&multi_pin, false, true)); // 多选模式关闭把手

        // 第 1 位：显示区块，禁用置顶/上移，允许下移
        assert_eq!(context_menu_pin_order_flags(&multi_pin, 0, false), (true, false, false, true));
        // 中间位：三项全开
        assert_eq!(context_menu_pin_order_flags(&multi_pin, 1, false), (true, true, true, true));
        // 置顶末位：允许置顶/上移，禁用下移
        assert_eq!(context_menu_pin_order_flags(&multi_pin, 2, false), (true, true, true, false));
        // 未置顶行：不显示排序菜单
        assert_eq!(context_menu_pin_order_flags(&multi_pin, 3, false), (false, false, false, false));
        // 回收站模式：不显示排序菜单
        assert_eq!(context_menu_pin_order_flags(&multi_pin, 1, true), (false, false, false, false));
    }

    #[test]
    fn compute_pin_drop_indicator_works_across_all_three_densities_and_filters_noops() {
        // 覆盖 舒适(116px) / 标准(68px) / 紧凑(34px) 三档密度
        for density in ["comfortable", "standard", "compact"] {
            let rh = density_row_height_logical(density, 1.0);
            // 3 条置顶 (0, 1, 2)，拖动第 2 条 (drag_row = 2)
            // 拖至第 0 条上半部 -> 插入到 0 之前，指示线在 slot 0
            assert_eq!(
                compute_pin_drop_indicator(rh * 0.2, 0.0, rh, 3, 2),
                Some((0, false, 0)),
                "density={}",
                density
            );
            // 拖至第 0 条下半部 -> 插入到 0 之后，指示线在 slot 1
            assert_eq!(
                compute_pin_drop_indicator(rh * 0.8, 0.0, rh, 3, 2),
                Some((0, true, 1)),
                "density={}",
                density
            );
            // 拖至第 1 条上半部 -> 插入到 1 之前，指示线在 slot 1
            assert_eq!(
                compute_pin_drop_indicator(rh * 1.2, 0.0, rh, 3, 2),
                Some((1, false, 1)),
                "density={}",
                density
            );
            // 拖至第 1 条下半部或第 2 条本身 -> 等价原地，返回 None 避免误触
            assert_eq!(compute_pin_drop_indicator(rh * 1.8, 0.0, rh, 3, 2), None);
            assert_eq!(compute_pin_drop_indicator(rh * 2.2, 0.0, rh, 3, 2), None);
            assert_eq!(compute_pin_drop_indicator(rh * 2.9, 0.0, rh, 3, 2), None);

            // 拖动第 0 条到置顶区下方（越界非置顶区），自动钳制至最后一条置顶之后 (row 2, after=true, slot=3)
            assert_eq!(
                compute_pin_drop_indicator(rh * 5.0, 0.0, rh, 3, 0),
                Some((2, true, 3)),
                "density={}",
                density
            );

            // 带滚动偏移 viewport_y = -rh 时依然精确命中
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
    fn slint_list_pane_left_handle_is_physically_isolated_from_right_inline_actions() {
        // 防回退契约测试：三档密度均在起始侧为置顶把手预留 handle-slot-w，且把手与右侧行内按钮物理隔离
        let list_src = include_str!("../ui/list_pane.slint");
        assert!(list_src.contains("pin-reorder-handle := Rectangle"));
        assert!(list_src.contains("pin-handle-ta := TouchArea"));
        assert!(list_src.contains("pin-drop-indicator-slot"));
        let handle_pad_occurrences = list_src.matches("card-box.handle-slot-w : 0px").count();
        assert_eq!(
            handle_pad_occurrences, 6,
            "all 3 densities (comfortable/standard/compact) must reserve handle-slot-w for both LTR and RTL"
        );
        // 把手必须在 card-ta 之后（置于其上层），彻底阻断拖把手时穿透触发 card-drag-start 拖外粘贴
        let card_ta_pos = list_src.find("card-ta := TouchArea").expect("card-ta");
        let handle_pos = list_src.find("pin-reorder-handle := Rectangle").expect("pin-reorder-handle");
        let inline_bar_pos = list_src.find("inline-actions-bar := Rectangle").expect("inline-actions-bar");
        assert!(card_ta_pos < handle_pos && handle_pos < inline_bar_pos);

        // 防回退守卫：冷启首次建窗时 sync_all_state_to_window 必须同步 can_reorder_pinned，
        // 避免预加载快照早于建窗到达导致首次呼出看不到左侧拖拽把手
        let runtime_src = include_str!("ui_runtime.rs");
        let sync_fn_start = runtime_src
            .find("fn sync_all_state_to_window(")
            .expect("sync_all_state_to_window");
        let sync_fn_rest = &runtime_src[sync_fn_start..];
        let sync_fn_end = sync_fn_rest[1..]
            .find("\nfn ")
            .map(|rel| rel + 1)
            .unwrap_or_else(|| sync_fn_rest.len().min(4096));
        let sync_fn_body = &sync_fn_rest[..sync_fn_end];
        assert!(
            sync_fn_body.contains("crate::pin_order::sync_can_reorder_pinned(win)"),
            "sync_all_state_to_window must sync can_reorder_pinned for cold-start popups"
        );
    }

    /// 与 list_pane.slint 同构的静态蓝图钉与行内操作条几何求解模型（防回退验证 <= 1px 空间不变性 + 全按钮 0px 零重叠）
    #[derive(Debug)]
    struct InlineBarGeometry {
        static_pin_center: (f32, f32),
        act_pin_center: (f32, f32),
        del_to_pin_dist: f32,
        /// 从左到右按物理坐标排序后的可见按钮区间 (id, left, right)
        ordered_slots: Vec<(&'static str, f32, f32)>,
        bar_left: f32,
        bar_right: f32,
        pad_x: f32,
        gap: f32,
        sep_w: f32,
    }

    fn eval_inline_pin_anchor_geometry(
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
        let (trail_pad, bar_h, static_cy, bar_y) = match density {
            "compact" => {
                let card_h = (34.0 * ui_scale).round() - 4.0;
                let bh = (22.0 * ui_scale).round();
                ((8.0 * ui_scale).round(), bh, card_h * 0.5, (card_h - bh) * 0.5)
            }
            "standard" => {
                let bh = (24.0 * ui_scale).round();
                let r1_top = (4.0 * ui_scale).round();
                let r1_h = (32.0 * ui_scale).round();
                ((10.0 * ui_scale).round(), bh, r1_top + r1_h * 0.5, r1_top + (r1_h - bh) * 0.5)
            }
            _ => {
                let bh = (24.0 * ui_scale).round();
                let r1_top = (7.0 * ui_scale).round();
                let r1_h = (22.0 * ui_scale).round();
                ((11.0 * ui_scale).round(), bh, r1_top + r1_h * 0.5, r1_top + (r1_h - bh) * 0.5)
            }
        };
        let eff_reannotate = can_reannotate && density != "compact";
        let bar_inset = trail_pad - pad_x;
        let normal_content_w = btn_w
            + sep_w
            + btn_w
            + if eff_reannotate { gap + btn_w } else { 0.0 }
            + if can_pin_screen { gap + btn_w } else { 0.0 }
            + gap
            + btn_w;
        let bar_w = normal_content_w + pad_x * 2.0;
        let bar_x = if is_rtl { bar_inset } else { card_w - bar_w - bar_inset };

        let static_cx = if is_rtl {
            trail_pad + btn_w * 0.5
        } else {
            card_w - trail_pad - btn_w * 0.5
        };

        let del_x = bar_x + if is_rtl { bar_w - pad_x - btn_w } else { pad_x };
        let copy_x = bar_x
            + if is_rtl {
                pad_x
                    + btn_w
                    + gap
                    + if can_pin_screen { btn_w + gap } else { 0.0 }
                    + if eff_reannotate { btn_w + gap } else { 0.0 }
            } else {
                pad_x + btn_w + sep_w
            };
        let reannotate_x = bar_x
            + if is_rtl {
                pad_x + btn_w + gap + if can_pin_screen { btn_w + gap } else { 0.0 }
            } else {
                pad_x + btn_w + sep_w + btn_w + gap
            };
        let pin_item_x = bar_x
            + if is_rtl {
                pad_x + btn_w + gap
            } else {
                pad_x + btn_w + sep_w + btn_w + gap + if eff_reannotate { btn_w + gap } else { 0.0 }
            };
        let act_pin_x = bar_x + if is_rtl { pad_x } else { bar_w - pad_x - btn_w };

        let mut slots = vec![("delete", del_x, del_x + btn_w), ("copy", copy_x, copy_x + btn_w)];
        if eff_reannotate {
            slots.push(("reannotate", reannotate_x, reannotate_x + btn_w));
        }
        if can_pin_screen {
            slots.push(("pinItem", pin_item_x, pin_item_x + btn_w));
        }
        slots.push(("pin", act_pin_x, act_pin_x + btn_w));
        slots.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap());

        let act_pin_cx = act_pin_x + btn_w * 0.5;
        let act_pin_cy = bar_y + bar_h * 0.5;
        let act_del_cx = del_x + btn_w * 0.5;

        InlineBarGeometry {
            static_pin_center: (static_cx, static_cy),
            act_pin_center: (act_pin_cx, act_pin_cy),
            del_to_pin_dist: (act_pin_cx - act_del_cx).abs(),
            ordered_slots: slots,
            bar_left: bar_x,
            bar_right: bar_x + bar_w,
            pad_x,
            gap,
            sep_w,
        }
    }

    #[test]
    fn inline_pin_anchor_aligns_within_1px_and_separates_delete_across_scales_and_rtl() {
        for ui_scale in [0.85_f32, 1.0, 1.12, 1.25, 1.5] {
            for is_rtl in [false, true] {
                for (can_reannotate, can_pin_screen) in
                    [(true, true), (false, true), (false, false)]
                {
                    for density in ["comfortable", "standard", "compact"] {
                        let g = eval_inline_pin_anchor_geometry(
                            412.0,
                            density,
                            ui_scale,
                            is_rtl,
                            can_reannotate,
                            can_pin_screen,
                        );
                        let (sx, sy) = g.static_pin_center;
                        let (ax, ay) = g.act_pin_center;
                        assert!(
                            (sx - ax).abs() <= 0.001 && (sy - ay).abs() <= 0.001,
                            "pin anchor drift detected: density={density}, scale={ui_scale}, rtl={is_rtl}, reannotate={can_reannotate}, static=({sx},{sy}), act_pin=({ax},{ay})"
                        );

                        // 校验首尾紧贴内边距、LTR/RTL 顺序精确镜像且所有相邻按钮 0px 重叠
                        let eff_reannotate = can_reannotate && density != "compact";
                        let expected: Vec<&'static str> = if is_rtl {
                            let mut v = vec!["pin"];
                            if can_pin_screen {
                                v.push("pinItem");
                            }
                            if eff_reannotate {
                                v.push("reannotate");
                            }
                            v.push("copy");
                            v.push("delete");
                            v
                        } else {
                            let mut v = vec!["delete", "copy"];
                            if eff_reannotate {
                                v.push("reannotate");
                            }
                            if can_pin_screen {
                                v.push("pinItem");
                            }
                            v.push("pin");
                            v
                        };
                        let actual_ids: Vec<&'static str> =
                            g.ordered_slots.iter().map(|s| s.0).collect();
                        assert_eq!(
                            actual_ids, expected,
                            "slot order mismatch: density={density}, rtl={is_rtl}, reannotate={can_reannotate}, pin_screen={can_pin_screen}"
                        );
                        assert!((g.ordered_slots.first().unwrap().1 - (g.bar_left + g.pad_x)).abs() <= 0.001);
                        assert!((g.ordered_slots.last().unwrap().2 - (g.bar_right - g.pad_x)).abs() <= 0.001);
                        for pair in g.ordered_slots.windows(2) {
                            let spacing = pair[1].1 - pair[0].2;
                            let is_del_sep = (pair[0].0 == "delete" && pair[1].0 == "copy")
                                || (pair[0].0 == "copy" && pair[1].0 == "delete");
                            let expected_spacing = if is_del_sep { g.sep_w } else { g.gap };
                            assert!(
                                (spacing - expected_spacing).abs() <= 0.001,
                                "spacing/overlap violation between {} and {}: actual={spacing}, expected={expected_spacing}",
                                pair[0].0,
                                pair[1].0
                            );
                        }

                        let min_expected_dist = if eff_reannotate && can_pin_screen {
                            88.0 * ui_scale
                        } else if can_pin_screen {
                            65.0 * ui_scale
                        } else {
                            45.0 * ui_scale
                        };
                        assert!(
                            g.del_to_pin_dist >= min_expected_dist,
                            "delete button too close to pin anchor: dist={} < {}",
                            g.del_to_pin_dist,
                            min_expected_dist
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn slint_list_pane_enforces_pin_spatial_invariance_unambiguous_grip_and_handle_breathing_gap() {
        let list_src = include_str!("../ui/list_pane.slint");

        // 1. 6 点拖拽图标 grip-vertical 全文件仅允许用于左侧 pin-reorder-handle，绝不在未置顶卡片右侧出现歧义图标
        assert_eq!(
            list_src.matches("LucideIcons.grip-vertical").count(),
            1,
            "LucideIcons.grip-vertical must ONLY appear on the left pin-reorder-handle"
        );

        // 2. 左侧置顶拖拽把手预留独立视觉宽与额外呼吸间距（handle-slot-w = handle-visual-w + handle-gap-w）
        assert!(list_src.contains("property <length> handle-visual-w:"));
        assert!(list_src.contains("property <length> handle-gap-w:"));
        assert!(list_src.contains("property <length> handle-slot-w: self.handle-visual-w + self.handle-gap-w;"));

        // 3. 行内快捷操作条严格按 [删除] | 1px分隔线 | [仅复制] [重新标注?] [贴图?] [置顶/取消置顶] 顺序声明且对置顶项保留删除能力
        let bar_start = list_src
            .find("inline-actions-bar := Rectangle")
            .expect("inline-actions-bar");
        let bar_src = &list_src[bar_start..];
        let del_pos = bar_src.find("act-del-ta := TouchArea").expect("act-del-ta");
        let copy_pos = bar_src.find("act-copy-ta := TouchArea").expect("act-copy-ta");
        let reannotate_pos = bar_src.find("act-reannotate-ta := TouchArea").expect("act-reannotate-ta");
        let pin_img_pos = bar_src.find("act-pin-img-ta := TouchArea").expect("act-pin-img-ta");
        let pin_pos = bar_src.find("act-pin-ta := TouchArea").expect("act-pin-ta");
        assert!(
            del_pos < copy_pos && copy_pos < reannotate_pos && reannotate_pos < pin_img_pos && pin_img_pos < pin_pos,
            "inline actions bar must declare Delete | Copy | Reannotate | PinToScreen | Pin(anchor) order"
        );
        assert!(
            bar_src.contains("width: 1px;") && bar_src.contains("inline-actions-bar.sep-w"),
            "inline actions bar must include a 1px vertical separator isolating Delete"
        );
        // 确认置顶条目依旧允许行内删除（不受 !root.item.pinned 禁用）
        assert!(
            bar_src.contains("act-del-ta := TouchArea {\n                    enabled: card-box.show-inline-actions && !root.trash-mode;")
                || bar_src.contains("act-del-ta := TouchArea {\r\n                    enabled: card-box.show-inline-actions && !root.trash-mode;"),
            "inline Delete must remain enabled for pinned items"
        );
    }
}
