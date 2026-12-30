// ─────────────────────────────────────────────────────────────────────────────
// state_helpers.rs — 从剪贴板运行时抽取的零 HWND / 零 UI 框架纯策略与增量 diff 规划器
// ─────────────────────────────────────────────────────────────────────────────

use std::time::{Duration, Instant};

use serde_json::json;

use crate::pin_order::apply_pending_focus_id;
use crate::protocol::{ClipboardItemDto, RectSpec};
use crate::selection::{SelectionState, prune_selection_state};

/// 分组条鼠标滚轮垂直滚动切组阈值（px）：普通机械滚轮单格（20~60px）一格即切，精密触控板平滑累加防连跳。
pub const GROUP_WHEEL_THRESHOLD_PX: f32 = 18.0;

#[derive(Debug, Default, Clone)]
pub struct GroupWheelAccumulator {
    accumulated_dy: f32,
    last_event_at: Option<Instant>,
}

impl GroupWheelAccumulator {
    /// 消费垂直滚轮增量（正值=向上滚 -> 上一分组 `-1`；负值=向下滚 -> 下一分组 `+1`）。
    pub fn consume_delta(&mut self, delta_y: f32, now: Instant) -> Option<i32> {
        if !delta_y.is_finite() || delta_y == 0.0 {
            return None;
        }
        if let Some(prev) = self.last_event_at
            && now.duration_since(prev) > Duration::from_millis(320)
        {
            self.accumulated_dy = 0.0;
        }
        self.last_event_at = Some(now);
        if (self.accumulated_dy > 0.0 && delta_y < 0.0)
            || (self.accumulated_dy < 0.0 && delta_y > 0.0)
        {
            self.accumulated_dy = 0.0;
        }
        self.accumulated_dy += delta_y;
        if self.accumulated_dy >= GROUP_WHEEL_THRESHOLD_PX {
            self.accumulated_dy = 0.0;
            Some(-1)
        } else if self.accumulated_dy <= -GROUP_WHEEL_THRESHOLD_PX {
            self.accumulated_dy = 0.0;
            Some(1)
        } else {
            None
        }
    }

    pub fn reset(&mut self) {
        self.accumulated_dy = 0.0;
        self.last_event_at = None;
    }
}

/// 纯函数：根据归组模式解析目标条目 ID 列表（1=当前激活行、2=批量勾选集合、3=右键行 #119）。
pub fn resolve_assign_group_item_ids(
    items: &[ClipboardItemDto],
    selected_ids: &[u64],
    active_index: usize,
    mode: i32,
    ctx_menu_row: i32,
) -> Vec<u64> {
    match mode {
        2 => selected_ids.to_vec(),
        3 => {
            if ctx_menu_row >= 0 {
                items
                    .get(ctx_menu_row as usize)
                    .map(|i| vec![i.id])
                    .unwrap_or_default()
            } else {
                Vec::new()
            }
        }
        _ => items
            .get(active_index)
            .map(|i| vec![i.id])
            .unwrap_or_default(),
    }
}

/// 防波堤包装：阻断单个 UI 回调中的任何未预期 panic 穿透事件循环终止界面线程。
pub fn run_ui_callback_guarded(f: impl FnOnce()) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
}

/// 纯函数：当列表非空但 `active_index` 因删条目/筛选越界时安全夹紧到有效末尾项（空列表返回 `None`），
/// 杜绝激活行越界导致按下 Enter 静默无反应。
#[inline]
pub fn resolve_clamped_active_index(active_index: usize, item_count: usize) -> Option<usize> {
    if item_count == 0 {
        None
    } else {
        Some(active_index.min(item_count - 1))
    }
}

/// 纯函数：仅当指定行存在且为图片条目时返回其 ID（#464 重新标注三入口共用校验）
#[inline]
pub fn resolve_image_item_id_for_row(items: &[ClipboardItemDto], idx: usize) -> Option<u64> {
    items.get(idx).filter(|i| i.kind == "image").map(|i| i.id)
}

/// 附加 `wasFocused` 标记供 C++ 宿主区分无焦点 15ms 快车道与失焦恢复回稳路径
pub fn attach_was_focused_flag(action: &mut serde_json::Value, was_focused: bool) {
    if let Some(obj) = action.as_object_mut() {
        obj.insert("wasFocused".to_string(), json!(was_focused));
    }
}

/// Issue #184 单一事实源：开启默认纯文本粘贴时，图片条目绝不得退化为占位文字；
/// 文件条目默认保持粘贴文件，仅在显式纯文本覆写时才贴路径；文本/富文本遵守默认纯文本设置。
pub fn resolve_effective_plain_text(
    item_kind: &str,
    plain_override: Option<bool>,
    plain_text_by_default: bool,
) -> bool {
    if item_kind == "image" {
        return false;
    }
    if let Some(explicit_plain) = plain_override {
        return explicit_plain;
    }
    if item_kind == "files" {
        return false;
    }
    plain_text_by_default
}

/// 构造 `pasteItem` 宿主动作 JSON 载荷（双写 `plainText` 与 `plainTextOnly` 兼容新旧桥接端）
pub fn build_paste_item_action(
    id: u64,
    plain_text_only: bool,
    auto_paste: bool,
    hide_after: bool,
) -> serde_json::Value {
    json!({
        "action": "pasteItem",
        "id": id,
        "plainText": plain_text_only,
        "plainTextOnly": plain_text_only,
        "autoPaste": auto_paste,
        "hideAfter": hide_after,
    })
}

/// 根据用户配置的 `/general/fontFamily` 解析是否应跳过思源黑体而使用系统原生字体
pub fn is_system_font_preferred(font_family_pref: &str) -> bool {
    let normalized = font_family_pref.trim().to_ascii_lowercase();
    normalized == "system" || normalized == "yahei"
}

/// 根据宿主传入的矩形与最大化标志解析窗口初始落位（最大化态返回 `None` 交由系统管理）
pub fn initial_rect_from_payload(rect: &RectSpec, maximized: bool) -> Option<(i32, i32, u32, u32)> {
    if maximized {
        return None;
    }
    let w = rect.width();
    let h = rect.height();
    if w >= 300 && h >= 240 {
        Some((rect.left, rect.top, w as u32, h as u32))
    } else {
        None
    }
}

/// 判定顶栏「在非置顶分类隐藏已置顶项」切换胶囊是否应显示
#[inline]
pub fn should_show_hide_pinned_toggle(
    filter_kind: &str,
    hide_pinned_in_other_categories: bool,
    pinned_count: u64,
) -> bool {
    filter_kind != "pinned" && (hide_pinned_in_other_categories || pinned_count > 0)
}

/// 快照刷新增量更新计划（零重绘 / 局部行刷新 / 末尾分页追加 / 整表重置）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotUpdatePlan {
    ChangedRows(Vec<usize>),
    PrefixAppended {
        old_len: usize,
        added: usize,
        changed_prefix: Vec<usize>,
    },
    FullReset,
}

/// 增量快照 diff 与选择态同步的完整计算输出
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotDiffOutcome {
    pub selection: SelectionState,
    pub plan: SnapshotUpdatePlan,
    pub follow_row: Option<usize>,
}

/// 判断同 ID 剪贴板条目的可见展示字段是否发生变更
#[inline]
pub fn item_visual_fields_changed(a: &ClipboardItemDto, b: &ClipboardItemDto) -> bool {
    a.pinned != b.pinned
        || a.preview != b.preview
        || a.note != b.note
        || a.group_id != b.group_id
        || a.copy_count != b.copy_count
        || a.updated_at != b.updated_at
        || a.char_count != b.char_count
        || a.has_rich_text != b.has_rich_text
        || a.color_hex != b.color_hex
        || a.source_app != b.source_app
        || a.kind != b.kind
        || a.has_sidecar != b.has_sidecar
}

/// 纯函数：比对新旧剪贴板快照，计算最优列表增量更新计划、修剪后多选状态及置顶调序后的焦点跟随行号。
pub fn plan_items_snapshot_update(
    old_items: &[ClipboardItemDto],
    new_items: &[ClipboardItemDto],
    prev_selection: &SelectionState,
    pending_focus_item_id: &mut Option<u64>,
) -> SnapshotDiffOutcome {
    let old_len = old_items.len();
    let new_len = new_items.len();
    let same_structure = old_len == new_len
        && old_items
            .iter()
            .zip(new_items.iter())
            .all(|(a, b)| a.id == b.id);
    let is_prefix_append = !same_structure
        && old_len > 0
        && new_len > old_len
        && old_items
            .iter()
            .zip(new_items.iter().take(old_len))
            .all(|(a, b)| a.id == b.id);

    let diff_prefix = |old_slice: &[ClipboardItemDto], new_slice: &[ClipboardItemDto]| {
        let mut diff = Vec::new();
        for (i, (a, b)) in old_slice.iter().zip(new_slice.iter()).enumerate() {
            if item_visual_fields_changed(a, b) {
                diff.push(i);
            }
        }
        diff
    };

    let base_plan = if same_structure {
        SnapshotUpdatePlan::ChangedRows(diff_prefix(old_items, new_items))
    } else if is_prefix_append {
        SnapshotUpdatePlan::PrefixAppended {
            old_len,
            added: new_len - old_len,
            changed_prefix: diff_prefix(old_items, &new_items[..old_len]),
        }
    } else {
        SnapshotUpdatePlan::FullReset
    };

    let ordered: Vec<u64> = new_items.iter().map(|i| i.id).collect();
    let mut next_selection = prune_selection_state(prev_selection, &ordered);
    let follow_row = apply_pending_focus_id(new_items, &mut next_selection, pending_focus_item_id);
    let sel_changed = next_selection != *prev_selection;

    let plan = match base_plan {
        SnapshotUpdatePlan::ChangedRows(diff) if !sel_changed => {
            SnapshotUpdatePlan::ChangedRows(diff)
        }
        SnapshotUpdatePlan::ChangedRows(_) => {
            SnapshotUpdatePlan::ChangedRows((0..new_len).collect())
        }
        SnapshotUpdatePlan::PrefixAppended {
            old_len: ol,
            added,
            changed_prefix,
        } if !sel_changed => SnapshotUpdatePlan::PrefixAppended {
            old_len: ol,
            added,
            changed_prefix,
        },
        SnapshotUpdatePlan::PrefixAppended {
            old_len: ol, added, ..
        } => SnapshotUpdatePlan::PrefixAppended {
            old_len: ol,
            added,
            changed_prefix: (0..ol).collect(),
        },
        SnapshotUpdatePlan::FullReset => SnapshotUpdatePlan::FullReset,
    };

    SnapshotDiffOutcome {
        selection: next_selection,
        plan,
        follow_row,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_item(id: u64, kind: &str, preview: &str) -> ClipboardItemDto {
        ClipboardItemDto {
            id,
            kind: kind.to_string(),
            preview: preview.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn assign_group_modes_resolve_single_batch_and_context_row_safely() {
        let items = vec![
            ClipboardItemDto {
                id: 101,
                ..Default::default()
            },
            ClipboardItemDto {
                id: 202,
                ..Default::default()
            },
            ClipboardItemDto {
                id: 303,
                ..Default::default()
            },
        ];
        let selected_ids = vec![303, 101];
        assert_eq!(
            resolve_assign_group_item_ids(&items, &selected_ids, 1, 1, 2),
            vec![202]
        );
        assert_eq!(
            resolve_assign_group_item_ids(&items, &selected_ids, 1, 2, 0),
            vec![303, 101]
        );
        assert_eq!(
            resolve_assign_group_item_ids(&items, &selected_ids, 1, 3, 2),
            vec![303]
        );
        assert_eq!(
            resolve_assign_group_item_ids(&items, &selected_ids, 1, 3, -1),
            Vec::<u64>::new()
        );
        assert_eq!(
            resolve_assign_group_item_ids(&items, &selected_ids, 1, 3, 99),
            Vec::<u64>::new()
        );
    }

    #[test]
    fn resolve_effective_plain_text_never_downgrades_image_items_to_placeholder_text() {
        assert!(!resolve_effective_plain_text("image", None, true));
        assert!(!resolve_effective_plain_text("image", Some(true), true));
        assert!(!resolve_effective_plain_text("image", Some(false), false));
        assert!(!resolve_effective_plain_text("files", None, true));
        assert!(resolve_effective_plain_text("files", Some(true), true));
        assert!(resolve_effective_plain_text("text", None, true));
        assert!(!resolve_effective_plain_text("text", None, false));
        assert!(resolve_effective_plain_text("text", Some(true), false));
    }

    #[test]
    fn run_ui_callback_guarded_contains_panic_without_terminating_thread() {
        let mut entered = false;
        run_ui_callback_guarded(|| {
            entered = true;
            panic!("simulated unexpected callback panic");
        });
        assert!(entered);
    }

    #[test]
    fn group_wheel_accumulator_steps_cleanly_for_mouse_wheel_and_touchpad() {
        let mut acc = GroupWheelAccumulator::default();
        let t0 = Instant::now();

        assert_eq!(acc.consume_delta(0.0, t0), None);
        assert_eq!(acc.consume_delta(f32::NAN, t0), None);
        assert_eq!(acc.consume_delta(f32::INFINITY, t0), None);

        assert_eq!(acc.consume_delta(60.0, t0), Some(-1));
        assert_eq!(acc.consume_delta(-60.0, t0), Some(1));

        assert_eq!(acc.consume_delta(-6.0, t0), None);
        assert_eq!(
            acc.consume_delta(-6.0, t0 + Duration::from_millis(20)),
            None
        );
        assert_eq!(
            acc.consume_delta(-7.0, t0 + Duration::from_millis(40)),
            Some(1)
        );
        assert_eq!(
            acc.consume_delta(-5.0, t0 + Duration::from_millis(60)),
            None
        );

        assert_eq!(
            acc.consume_delta(10.0, t0 + Duration::from_millis(80)),
            None
        );
        assert_eq!(
            acc.consume_delta(10.0, t0 + Duration::from_millis(100)),
            Some(-1)
        );

        assert_eq!(
            acc.consume_delta(12.0, t0 + Duration::from_millis(200)),
            None
        );
        assert_eq!(
            acc.consume_delta(10.0, t0 + Duration::from_millis(700)),
            None
        );
        assert_eq!(
            acc.consume_delta(10.0, t0 + Duration::from_millis(720)),
            Some(-1)
        );
    }

    #[test]
    fn attach_was_focused_flag_and_active_index_clamping_work_accurately() {
        let mut payload = build_paste_item_action(42, true, true, true);
        assert_eq!(payload["plainText"], json!(true));
        assert_eq!(payload["plainTextOnly"], json!(true));
        attach_was_focused_flag(&mut payload, true);
        assert_eq!(payload["wasFocused"], json!(true));
        attach_was_focused_flag(&mut payload, false);
        assert_eq!(payload["wasFocused"], json!(false));

        assert_eq!(resolve_clamped_active_index(0, 0), None);
        assert_eq!(resolve_clamped_active_index(3, 0), None);
        assert_eq!(resolve_clamped_active_index(0, 1), Some(0));
        assert_eq!(resolve_clamped_active_index(5, 1), Some(0));
        assert_eq!(resolve_clamped_active_index(2, 5), Some(2));
        assert_eq!(resolve_clamped_active_index(9, 5), Some(4));
    }

    #[test]
    fn resolve_image_item_id_for_row_accepts_only_image_entries_issue_464() {
        let items = vec![
            mk_item(11, "text", "a"),
            mk_item(22, "image", "b"),
            mk_item(33, "files", "c"),
            mk_item(44, "color", "#fff"),
        ];
        assert_eq!(resolve_image_item_id_for_row(&items, 0), None);
        assert_eq!(resolve_image_item_id_for_row(&items, 1), Some(22));
        assert_eq!(resolve_image_item_id_for_row(&items, 2), None);
        assert_eq!(resolve_image_item_id_for_row(&items, 3), None);
        assert_eq!(resolve_image_item_id_for_row(&items, 4), None);
    }

    #[test]
    fn snapshot_diff_planner_selects_changed_rows_prefix_append_or_full_reset() {
        let old = vec![
            mk_item(10, "text", "alpha"),
            mk_item(20, "text", "beta"),
        ];
        let prev_sel = SelectionState {
            selected_ids: vec![],
            anchor_id: Some(10),
            active_index: 0,
            shift_base_ids: None,
        };

        // 1. 同结构局部变更（仅第 1 行 note 更新）-> ChangedRows([1])
        let mut same_mod = old.clone();
        same_mod[1].note = "updated note".to_string();
        let mut pending = None;
        let r1 = plan_items_snapshot_update(&old, &same_mod, &prev_sel, &mut pending);
        assert_eq!(r1.plan, SnapshotUpdatePlan::ChangedRows(vec![1]));
        assert_eq!(r1.follow_row, None);

        // 2. 末尾分页追加且前缀无改动 -> PrefixAppended { old_len: 2, added: 1, changed_prefix: [] }
        let mut appended = old.clone();
        appended.push(mk_item(30, "text", "gamma"));
        let r2 = plan_items_snapshot_update(&old, &appended, &prev_sel, &mut pending);
        assert_eq!(
            r2.plan,
            SnapshotUpdatePlan::PrefixAppended {
                old_len: 2,
                added: 1,
                changed_prefix: vec![],
            }
        );

        // 3. 置顶重排改变 ID 顺序 + pending_focus_item_id 跟随 -> FullReset + follow_row=Some(0)
        let reordered = vec![mk_item(20, "text", "beta"), mk_item(10, "text", "alpha")];
        let mut pending_follow = Some(20u64);
        let r3 = plan_items_snapshot_update(&old, &reordered, &prev_sel, &mut pending_follow);
        assert_eq!(r3.plan, SnapshotUpdatePlan::FullReset);
        assert_eq!(r3.follow_row, Some(0));
        assert_eq!(r3.selection.active_index, 0);
        assert_eq!(r3.selection.anchor_id, Some(20));
        assert_eq!(pending_follow, None);
    }

    #[test]
    fn system_font_preference_and_initial_rect_helpers_work() {
        assert!(is_system_font_preferred("system"));
        assert!(is_system_font_preferred("YAHEI"));
        assert!(!is_system_font_preferred("auto"));
        assert!(!is_system_font_preferred("noto-sans-sc"));
        assert!(!is_system_font_preferred(""));

        let rect = RectSpec {
            left: 100,
            top: 200,
            right: 760,
            bottom: 800,
        };
        assert_eq!(
            initial_rect_from_payload(&rect, false),
            Some((100, 200, 660, 600))
        );
        assert_eq!(initial_rect_from_payload(&rect, true), None);
        assert_eq!(
            initial_rect_from_payload(
                &RectSpec {
                    left: 0,
                    top: 0,
                    right: 100,
                    bottom: 100
                },
                false
            ),
            None
        );

        assert!(should_show_hide_pinned_toggle("all", false, 2));
        assert!(should_show_hide_pinned_toggle("text", true, 0));
        assert!(!should_show_hide_pinned_toggle("all", false, 0));
        assert!(!should_show_hide_pinned_toggle("pinned", true, 5));
    }
}
