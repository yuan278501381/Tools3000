// ─────────────────────────────────────────────────────────────────────────────
// selection.rs — 桌面级剪贴板多选状态机
//
// 职责与不变量:
//   1. 单击普通行：更新焦点并把锚点定在当前项，清空多选集合；
//   2. Shift+点击 / Shift+方向键：始终以固定锚点 (anchor_id) 为原点扩展或回缩区间，
//      绝不随终点漂移；
//   3. Ctrl/Cmd+点击：独立累加或反选当前项，不破坏已有勾选集合；
//   4. Ctrl+Shift+点击：保留已有勾选，并将锚点到目标的连续区间并入集合；
//   5. 保序契约：selected_ids 严格保留用户勾选顺序（用于合并粘贴与入粘贴队列）。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashSet;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectionState {
    pub selected_ids: Vec<u64>,
    pub anchor_id: Option<u64>,
    pub active_index: usize,
    /// Shift 连续扩缩期间保留先前非连续勾选的基准集合
    pub shift_base_ids: Option<Vec<u64>>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ClickModifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub toggle_mode: bool,
}

fn find_index(ordered_ids: &[u64], id: u64) -> Option<usize> {
    ordered_ids.iter().position(|&x| x == id)
}

fn range_ids(ordered_ids: &[u64], from_idx: usize, to_idx: usize) -> Vec<u64> {
    if ordered_ids.is_empty() {
        return Vec::new();
    }
    let last = ordered_ids.len() - 1;
    let a = from_idx.min(last);
    let b = to_idx.min(last);
    if a <= b {
        ordered_ids[a..=b].to_vec()
    } else {
        ordered_ids[b..=a].iter().rev().copied().collect()
    }
}

fn resolve_anchor_index(state: &SelectionState, ordered_ids: &[u64]) -> usize {
    if ordered_ids.is_empty() {
        return 0;
    }
    if let Some(aid) = state.anchor_id
        && let Some(idx) = find_index(ordered_ids, aid)
    {
        return idx;
    }
    state.active_index.min(ordered_ids.len() - 1)
}

pub fn apply_item_click_selection(
    state: &SelectionState,
    ordered_ids: &[u64],
    clicked_index: usize,
    mods: ClickModifiers,
) -> SelectionState {
    if ordered_ids.is_empty() || clicked_index >= ordered_ids.len() {
        return state.clone();
    }
    let clicked_id = ordered_ids[clicked_index];

    if mods.shift {
        let anchor_idx = resolve_anchor_index(state, ordered_ids);
        let anchor_id = ordered_ids[anchor_idx];
        let span = range_ids(ordered_ids, anchor_idx, clicked_index);
        let preserve_base = mods.ctrl || mods.toggle_mode;
        let base_ids = if preserve_base {
            state
                .shift_base_ids
                .clone()
                .unwrap_or_else(|| state.selected_ids.clone())
        } else {
            Vec::new()
        };
        let mut next = base_ids.clone();
        let mut seen: HashSet<u64> = next.iter().copied().collect();
        for id in span {
            if seen.insert(id) {
                next.push(id);
            }
        }
        return SelectionState {
            selected_ids: next,
            anchor_id: Some(anchor_id),
            active_index: clicked_index,
            shift_base_ids: if preserve_base { Some(base_ids) } else { None },
        };
    }

    if mods.ctrl || mods.toggle_mode {
        let mut next = state.selected_ids.clone();
        if let Some(pos) = next.iter().position(|&id| id == clicked_id) {
            next.remove(pos);
        } else {
            next.push(clicked_id);
        }
        return SelectionState {
            selected_ids: next,
            anchor_id: Some(clicked_id),
            active_index: clicked_index,
            shift_base_ids: None,
        };
    }

    SelectionState {
        selected_ids: Vec::new(),
        anchor_id: Some(clicked_id),
        active_index: clicked_index,
        shift_base_ids: None,
    }
}

pub fn apply_range_extend_by_keyboard(
    state: &SelectionState,
    ordered_ids: &[u64],
    delta: i32,
    preserve_existing_base: bool,
) -> SelectionState {
    if ordered_ids.is_empty() {
        return SelectionState::default();
    }
    let last = (ordered_ids.len() - 1) as i32;
    let cur = (state.active_index.min(ordered_ids.len() - 1)) as i32;
    let target = (cur + delta).clamp(0, last) as usize;
    let anchor_idx = resolve_anchor_index(state, ordered_ids);
    let anchor_id = ordered_ids[anchor_idx];
    let span = range_ids(ordered_ids, anchor_idx, target);
    let base_ids = if preserve_existing_base {
        state
            .shift_base_ids
            .clone()
            .unwrap_or_else(|| state.selected_ids.clone())
    } else {
        Vec::new()
    };
    let mut next = base_ids.clone();
    let mut seen: HashSet<u64> = next.iter().copied().collect();
    for id in span {
        if seen.insert(id) {
            next.push(id);
        }
    }
    SelectionState {
        selected_ids: next,
        anchor_id: Some(anchor_id),
        active_index: target,
        shift_base_ids: if preserve_existing_base {
            Some(base_ids)
        } else {
            None
        },
    }
}

pub fn apply_select_all(state: &SelectionState, ordered_ids: &[u64]) -> SelectionState {
    if ordered_ids.is_empty() {
        return SelectionState::default();
    }
    let active_index = state.active_index.min(ordered_ids.len() - 1);
    let anchor_id = state
        .anchor_id
        .filter(|id| ordered_ids.contains(id))
        .or(Some(ordered_ids[0]));
    SelectionState {
        selected_ids: ordered_ids.to_vec(),
        anchor_id,
        active_index,
        shift_base_ids: None,
    }
}

pub fn apply_toggle_active_selection(
    state: &SelectionState,
    ordered_ids: &[u64],
) -> SelectionState {
    if ordered_ids.is_empty() {
        return SelectionState::default();
    }
    let idx = state.active_index.min(ordered_ids.len() - 1);
    apply_item_click_selection(
        state,
        ordered_ids,
        idx,
        ClickModifiers {
            ctrl: false,
            shift: false,
            toggle_mode: true,
        },
    )
}

pub fn prune_selection_state(state: &SelectionState, ordered_ids: &[u64]) -> SelectionState {
    if ordered_ids.is_empty() {
        return SelectionState::default();
    }
    let valid: HashSet<u64> = ordered_ids.iter().copied().collect();
    let selected_ids: Vec<u64> = state
        .selected_ids
        .iter()
        .copied()
        .filter(|id| valid.contains(id))
        .collect();
    let shift_base_ids = state.shift_base_ids.as_ref().map(|base| {
        base.iter()
            .copied()
            .filter(|id| valid.contains(id))
            .collect()
    });
    let active_index = state.active_index.min(ordered_ids.len() - 1);
    let anchor_id = state
        .anchor_id
        .filter(|id| valid.contains(id))
        .or(Some(ordered_ids[active_index]));
    SelectionState {
        selected_ids,
        anchor_id,
        active_index,
        shift_base_ids,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_click_expands_shrinks_and_reverses_around_fixed_anchor() {
        let ids = vec![10, 20, 30, 40, 50];
        let s0 = apply_item_click_selection(
            &SelectionState::default(),
            &ids,
            2,
            ClickModifiers::default(),
        );
        assert_eq!(s0.anchor_id, Some(30));
        assert!(s0.selected_ids.is_empty());

        let s1 = apply_item_click_selection(
            &s0,
            &ids,
            4,
            ClickModifiers {
                shift: true,
                ..Default::default()
            },
        );
        assert_eq!(s1.selected_ids, vec![30, 40, 50]);
        assert_eq!(s1.anchor_id, Some(30));

        let s2 = apply_item_click_selection(
            &s1,
            &ids,
            3,
            ClickModifiers {
                shift: true,
                ..Default::default()
            },
        );
        assert_eq!(s2.selected_ids, vec![30, 40]);

        let s3 = apply_item_click_selection(
            &s2,
            &ids,
            0,
            ClickModifiers {
                shift: true,
                ..Default::default()
            },
        );
        assert_eq!(s3.selected_ids, vec![30, 20, 10]);
        assert_eq!(s3.anchor_id, Some(30));
    }

    #[test]
    fn ctrl_and_ctrl_shift_preserve_insertion_order_and_union() {
        let ids = vec![1, 2, 3, 4, 5];
        let s1 = apply_item_click_selection(
            &SelectionState::default(),
            &ids,
            4,
            ClickModifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        let s2 = apply_item_click_selection(
            &s1,
            &ids,
            1,
            ClickModifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        assert_eq!(s2.selected_ids, vec![5, 2]);
        assert_eq!(s2.anchor_id, Some(2));

        let s3 = apply_item_click_selection(
            &s2,
            &ids,
            3,
            ClickModifiers {
                ctrl: true,
                shift: true,
                toggle_mode: false,
            },
        );
        assert_eq!(s3.selected_ids, vec![5, 2, 3, 4]);

        let s4 = apply_item_click_selection(
            &s3,
            &ids,
            4,
            ClickModifiers {
                ctrl: true,
                ..Default::default()
            },
        );
        assert_eq!(s4.selected_ids, vec![2, 3, 4]);
    }

    #[test]
    fn keyboard_range_select_all_toggle_and_prune() {
        let ids = vec![101, 102, 103, 104];
        let s0 = SelectionState {
            selected_ids: vec![],
            anchor_id: Some(102),
            active_index: 1,
            shift_base_ids: None,
        };
        let s1 = apply_range_extend_by_keyboard(&s0, &ids, 1, false);
        assert_eq!(s1.selected_ids, vec![102, 103]);
        assert_eq!(s1.active_index, 2);

        let m0 = apply_item_click_selection(
            &SelectionState::default(),
            &ids,
            0,
            ClickModifiers {
                toggle_mode: true,
                ..Default::default()
            },
        );
        let m1 = apply_item_click_selection(
            &m0,
            &ids,
            2,
            ClickModifiers {
                toggle_mode: true,
                ..Default::default()
            },
        );
        let m2 = apply_range_extend_by_keyboard(&m1, &ids, 1, true);
        assert_eq!(m2.selected_ids, vec![101, 103, 104]);
        let m3 = apply_range_extend_by_keyboard(&m2, &ids, -1, true);
        assert_eq!(m3.selected_ids, vec![101, 103]);

        let all = apply_select_all(&s1, &ids);
        assert_eq!(all.selected_ids, ids);

        let pruned = prune_selection_state(&all, &[101, 104]);
        assert_eq!(pruned.selected_ids, vec![101, 104]);
        assert_eq!(pruned.active_index, 1);

        let toggled = apply_toggle_active_selection(&pruned, &[101, 104]);
        assert_eq!(toggled.selected_ids, vec![101]);
    }
}
