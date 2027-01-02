// ─────────────────────────────────────────────────────────────────────────────
// pin_order.rs — 剪贴板多条置顶自定义排序领域内核（SQLite WAL 事务直写 SSOT）
//
// 核心契约 (Issue #81):
//   1. 全局排序: pinned DESC, pin_order DESC, updated_ms DESC, id DESC；
//   2. 新置顶条目赋予 max_pin_order + 1（自动居首）；
//   3. 再次复制/粘贴命中已置顶条目时绝不篡改其 pin_order；
//   4. 首次手工调序即对全部活跃置顶项执行 normalize_pinned_orders() 归一化为严格递减正整数
//      (步长 PIN_ORDER_STEP = 1000)，此后无论粘贴复用哪条置顶项均纹丝不动。
// ─────────────────────────────────────────────────────────────────────────────

use crate::store::StoreInner;
use rusqlite::params;
use std::collections::HashSet;

pub const PIN_ORDER_STEP: i64 = 1000;
pub const PIN_MOVE_UP: i32 = -1;
pub const PIN_MOVE_DOWN: i32 = 1;
pub const PIN_MOVE_TOP: i32 = -2;
pub const PIN_MOVE_BOTTOM: i32 = 2;

impl StoreInner {
    /// 查询所有活跃置顶项按严格显示顺序排列的 `(id, pin_order)` 列表。
    fn fetch_ordered_pinned_ids(&self) -> Vec<(u64, i64)> {
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, pin_order FROM entries \
             WHERE deleted_at_ms = 0 AND pinned = 1 \
             ORDER BY pin_order DESC, updated_ms DESC, id DESC",
        ) else {
            return Vec::new();
        };
        stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?.max(0) as u64, r.get::<_, i64>(1)?)))
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// 计算新置顶条目的初始 pin_order（严格大于现有全部活跃置顶项，自动居首）。
    pub(crate) fn next_top_pin_order_db(&self) -> i64 {
        let max_order: i64 = self
            .conn
            .query_row(
                "SELECT COALESCE(MAX(pin_order), 0) FROM entries WHERE deleted_at_ms = 0 AND pinned = 1",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        max_order.max(0).saturating_add(1)
    }

    /// 移动指定置顶条目（-1 上移 / +1 下移 / -2 置顶 / +2 置底）。
    pub(crate) fn move_pinned_item(
        &mut self,
        id: u64,
        action: i32,
        visible_pinned_ids: &[u64],
    ) -> bool {
        if id == 0 {
            return false;
        }
        let all_pinned: Vec<u64> = self
            .fetch_ordered_pinned_ids()
            .into_iter()
            .map(|(pid, _)| pid)
            .collect();
        if !all_pinned.contains(&id) {
            return false;
        }

        let scope_ids: Vec<u64> = if visible_pinned_ids.is_empty() {
            all_pinned
        } else {
            let visible_set: HashSet<u64> = visible_pinned_ids
                .iter()
                .copied()
                .filter(|&vid| vid != 0)
                .collect();
            all_pinned
                .into_iter()
                .filter(|pid| visible_set.contains(pid))
                .collect()
        };

        if scope_ids.len() < 2 {
            return false;
        }
        let Some(pos) = scope_ids.iter().position(|&x| x == id) else {
            return false;
        };

        match action {
            PIN_MOVE_UP => {
                if pos == 0 {
                    return false;
                }
                self.reorder_pinned_item(id, scope_ids[pos - 1], false)
            }
            PIN_MOVE_DOWN => {
                if pos + 1 >= scope_ids.len() {
                    return false;
                }
                self.reorder_pinned_item(id, scope_ids[pos + 1], true)
            }
            PIN_MOVE_TOP => {
                if pos == 0 {
                    return false;
                }
                self.reorder_pinned_item(id, scope_ids[0], false)
            }
            PIN_MOVE_BOTTOM => {
                if pos + 1 >= scope_ids.len() {
                    return false;
                }
                self.reorder_pinned_item(id, scope_ids[scope_ids.len() - 1], true)
            }
            _ => false,
        }
    }

    /// 拖拽重排：将 `drag_id` 精确移动至 `target_id` 之前或之后，并把全部活跃置顶项归一化为步长 1000。
    pub(crate) fn reorder_pinned_item(
        &mut self,
        drag_id: u64,
        target_id: u64,
        insert_after: bool,
    ) -> bool {
        if drag_id == 0 || target_id == 0 || drag_id == target_id {
            return false;
        }
        let ordered_pairs = self.fetch_ordered_pinned_ids();
        let current_order: Vec<u64> = ordered_pairs.iter().map(|&(pid, _)| pid).collect();
        if current_order.len() < 2 {
            return false;
        }
        if !current_order.contains(&drag_id) || !current_order.contains(&target_id) {
            return false;
        }

        let mut next_order: Vec<u64> = current_order
            .iter()
            .copied()
            .filter(|&x| x != drag_id)
            .collect();
        let Some(target_pos) = next_order.iter().position(|&x| x == target_id) else {
            return false;
        };
        let insert_idx = if insert_after {
            target_pos + 1
        } else {
            target_pos
        };
        next_order.insert(insert_idx, drag_id);

        if next_order == current_order {
            return false;
        }

        let Ok(tx) = self.conn.transaction() else {
            return false;
        };
        let total = next_order.len();
        for (rank, item_id) in next_order.into_iter().enumerate() {
            let order = ((total - rank) as i64).saturating_mul(PIN_ORDER_STEP);
            if tx
                .execute(
                    "UPDATE entries SET pin_order = ?1 WHERE id = ?2 AND deleted_at_ms = 0 AND pinned = 1",
                    params![order, item_id as i64],
                )
                .is_err()
            {
                return false;
            }
        }
        if tx.commit().is_err() {
            return false;
        }
        self.pending_durable_sync = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{parse_json, ClipboardEntry};
    use crate::storage::snapshot_path;
    use crate::store::ClipboardStore;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(tag: &str) -> PathBuf {
        let id = SEQ.fetch_add(1, AtomicOrdering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "t3k_clip_pin_order_{}_{}_{}",
            tag,
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).expect("create temp dir");
        p
    }

    fn query_ids(store: &ClipboardStore, group_id: &str) -> Vec<u64> {
        let json = store.query_json("", "all", group_id, 50, 0);
        let parsed = parse_json(&json).expect("valid query json");
        parsed
            .get("items")
            .and_then(|v| v.as_array())
            .expect("items array")
            .iter()
            .filter_map(|item| item.get("id").and_then(|v| v.as_u64()))
            .collect()
    }

    fn query_pinned_ids(store: &ClipboardStore, group_id: &str) -> Vec<u64> {
        let json = store.query_json("", "pinned", group_id, 50, 0);
        let parsed = parse_json(&json).expect("valid query json");
        parsed
            .get("items")
            .and_then(|v| v.as_array())
            .expect("items array")
            .iter()
            .filter_map(|item| item.get("id").and_then(|v| v.as_u64()))
            .collect()
    }

    fn write_legacy_v3_snapshot(dir: &std::path::Path, entries: &[ClipboardEntry]) {
        const MAGIC: &[u8; 8] = b"T3KCLIP1";
        let mut payload = Vec::new();
        payload.extend_from_slice(MAGIC);
        payload.extend_from_slice(&3u32.to_le_bytes()); // V3 without pin_order
        let next_id = entries.iter().map(|e| e.id).max().unwrap_or(0) + 1;
        payload.extend_from_slice(&next_id.to_le_bytes());
        payload.extend_from_slice(&1u64.to_le_bytes()); // next_group_id
        payload.extend_from_slice(&0u32.to_le_bytes()); // group_count
        payload.extend_from_slice(&(entries.len() as u32).to_le_bytes());

        let write_str = |buf: &mut Vec<u8>, s: &str| {
            let bytes = s.as_bytes();
            buf.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
            buf.extend_from_slice(bytes);
        };
        for e in entries {
            payload.extend_from_slice(&e.id.to_le_bytes());
            payload.push(e.kind as u8);
            payload.push(if e.pinned { 1 } else { 0 });
            payload.extend_from_slice(&e.copy_count.to_le_bytes());
            payload.extend_from_slice(&e.image_width.to_le_bytes());
            payload.extend_from_slice(&e.image_height.to_le_bytes());
            payload.extend_from_slice(&e.byte_size.to_le_bytes());
            payload.extend_from_slice(&e.created_ms.to_le_bytes());
            payload.extend_from_slice(&e.updated_ms.to_le_bytes());
            write_str(&mut payload, &e.text);
            write_str(&mut payload, &e.image_rel_path);
            write_str(&mut payload, &e.content_hash);
            write_str(&mut payload, &e.source_app);
            write_str(&mut payload, &e.color_hex);
            write_str(&mut payload, &e.group_id);
            write_str(&mut payload, &e.html_rel_path);
            write_str(&mut payload, &e.rtf_rel_path);
            write_str(&mut payload, &e.note);
            payload.extend_from_slice(&e.deleted_at_ms.to_le_bytes());
        }

        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in &payload {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        payload.extend_from_slice(&h.to_le_bytes());
        fs::write(snapshot_path(dir), &payload).expect("write v3 snapshot");
    }

    #[test]
    fn pin_order_move_up_down_top_bottom_and_persist_roundtrip() {
        let dir = temp_dir("moves_and_persist");
        let (id1, id2, id3, id_unpinned);
        {
            let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
            id1 = store.add_item(0, "Pin Alpha", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
            id2 = store.add_item(0, "Pin Beta", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
            id3 = store.add_item(0, "Pin Gamma", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
            id_unpinned =
                store.add_item(0, "Normal Delta", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");

            assert_eq!(store.toggle_pin(id1), Some(true));
            assert_eq!(store.toggle_pin(id2), Some(true));
            assert_eq!(store.toggle_pin(id3), Some(true));
            assert_eq!(query_pinned_ids(&store, ""), vec![id3, id2, id1]);
            assert_eq!(query_ids(&store, ""), vec![id3, id2, id1, id_unpinned]);

            assert!(!store.move_pinned_item(id3, PIN_MOVE_UP, &[]));
            assert!(!store.move_pinned_item(id3, PIN_MOVE_TOP, &[]));
            assert!(!store.move_pinned_item(id1, PIN_MOVE_DOWN, &[]));
            assert!(!store.move_pinned_item(id1, PIN_MOVE_BOTTOM, &[]));
            assert!(!store.move_pinned_item(id_unpinned, PIN_MOVE_UP, &[]));

            assert!(store.move_pinned_item(id1, PIN_MOVE_TOP, &[]));
            assert_eq!(query_pinned_ids(&store, ""), vec![id1, id3, id2]);

            assert!(store.move_pinned_item(id1, PIN_MOVE_DOWN, &[]));
            assert_eq!(query_pinned_ids(&store, ""), vec![id3, id1, id2]);

            assert!(store.move_pinned_item(id2, PIN_MOVE_UP, &[]));
            assert_eq!(query_pinned_ids(&store, ""), vec![id3, id2, id1]);

            assert!(store.move_pinned_item(id3, PIN_MOVE_BOTTOM, &[]));
            assert_eq!(query_pinned_ids(&store, ""), vec![id2, id1, id3]);

            store.flush_durable();
        }

        {
            let reopened = ClipboardStore::open_with_dedup(dir.clone(), true);
            assert_eq!(query_pinned_ids(&reopened, ""), vec![id2, id1, id3]);
            assert_eq!(query_ids(&reopened, ""), vec![id2, id1, id3, id_unpinned]);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reuse_copy_or_paste_pinned_item_never_disturbs_custom_pin_order() {
        let dir = temp_dir("stable_on_reuse");
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        let id1 = store.add_item(0, "Pinned One", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
        let id2 = store.add_item(0, "Pinned Two", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
        let id3 = store.add_item(0, "Pinned Three", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
        store.toggle_pin(id1);
        store.toggle_pin(id2);
        store.toggle_pin(id3);

        assert!(store.move_pinned_item(id1, PIN_MOVE_TOP, &[]));
        assert!(store.move_pinned_item(id3, PIN_MOVE_BOTTOM, &[]));
        assert_eq!(query_pinned_ids(&store, ""), vec![id1, id2, id3]);

        let dup3 = store.add_item(0, "Pinned Three", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
        assert_eq!(dup3, id3);
        assert!(store.touch_item(id2, 0));
        assert!(store.touch_item(id3, 0));

        assert_eq!(query_pinned_ids(&store, ""), vec![id1, id2, id3]);

        let id4 = store.add_item(0, "Pinned Four", "", 0, 0, "", "Code.exe", 0, 100, 30, "", "");
        assert_eq!(store.toggle_pin(id4), Some(true));
        assert_eq!(query_pinned_ids(&store, ""), vec![id4, id1, id2, id3]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn drag_reorder_across_multiple_pinned_items_before_and_after() {
        let dir = temp_dir("drag_reorder");
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        let a = store.add_item(0, "A", "", 0, 0, "", "", 0, 100, 30, "", "");
        let b = store.add_item(0, "B", "", 0, 0, "", "", 0, 100, 30, "", "");
        let c = store.add_item(0, "C", "", 0, 0, "", "", 0, 100, 30, "", "");
        let d = store.add_item(0, "D", "", 0, 0, "", "", 0, 100, 30, "", "");
        store.toggle_pin(a);
        store.toggle_pin(b);
        store.toggle_pin(c);
        store.toggle_pin(d);
        assert_eq!(query_pinned_ids(&store, ""), vec![d, c, b, a]);

        assert!(store.reorder_pinned_item(a, d, false));
        assert_eq!(query_pinned_ids(&store, ""), vec![a, d, c, b]);

        assert!(store.reorder_pinned_item(a, c, true));
        assert_eq!(query_pinned_ids(&store, ""), vec![d, c, a, b]);

        assert!(!store.reorder_pinned_item(c, a, false));
        assert!(!store.reorder_pinned_item(c, c, false));
        assert_eq!(query_pinned_ids(&store, ""), vec![d, c, a, b]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn filtered_group_visible_pinned_ids_swaps_adjacent_visible_items() {
        let dir = temp_dir("group_visible_swap");
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        let g1_json = store.create_group("Work").expect("create g1");
        let g1 = parse_json(&g1_json)
            .unwrap()
            .get("id")
            .unwrap()
            .as_str()
            .unwrap()
            .to_string();
        let g2_json = store.create_group("Other").expect("create g2");
        let g2 = parse_json(&g2_json)
            .unwrap()
            .get("id")
            .unwrap()
            .as_str()
            .unwrap()
            .to_string();

        let p1 = store.add_item(0, "Work 1", "", 0, 0, "", "", 0, 100, 30, "", "");
        let p_mid = store.add_item(0, "Other Mid", "", 0, 0, "", "", 0, 100, 30, "", "");
        let p2 = store.add_item(0, "Work 2", "", 0, 0, "", "", 0, 100, 30, "", "");
        store.set_items_group(&[p1, p2], &g1);
        store.set_items_group(&[p_mid], &g2);
        store.toggle_pin(p1);
        store.toggle_pin(p_mid);
        store.toggle_pin(p2);

        assert_eq!(query_pinned_ids(&store, ""), vec![p2, p_mid, p1]);
        assert_eq!(query_pinned_ids(&store, &g1), vec![p2, p1]);

        assert!(store.move_pinned_item(p1, PIN_MOVE_UP, &[p2, p1]));
        assert_eq!(query_pinned_ids(&store, &g1), vec![p1, p2]);
        assert_eq!(query_pinned_ids(&store, ""), vec![p1, p2, p_mid]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_v3_snapshot_loads_cleanly_and_normalizes_on_first_reorder() {
        let dir = temp_dir("legacy_v3_compat");
        let mut e1 = ClipboardEntry {
            id: 1,
            kind: crate::model::ClipKind::Text,
            text: "Old Pin 1".to_string(),
            preview: String::new(),
            image_rel_path: String::new(),
            image_width: 0,
            image_height: 0,
            content_hash: crate::model::compute_text_content_hash(
                crate::model::ClipKind::Text,
                "Old Pin 1",
            ),
            source_app: String::new(),
            color_hex: String::new(),
            byte_size: 9,
            created_ms: 1000,
            updated_ms: 1000,
            pinned: true,
            pin_order: 0,
            copy_count: 1,
            group_id: String::new(),
            html_rel_path: String::new(),
            rtf_rel_path: String::new(),
            note: String::new(),
            deleted_at_ms: 0,
            source_group_key: String::new(),
            search_blob_lower: String::new(),
        };
        e1.rebuild_derived_fields();
        let mut e2 = e1.clone();
        e2.id = 2;
        e2.text = "Old Pin 2".to_string();
        e2.content_hash = crate::model::compute_text_content_hash(
            crate::model::ClipKind::Text,
            "Old Pin 2",
        );
        e2.updated_ms = 2000;
        e2.rebuild_derived_fields();
        let mut e3 = e1.clone();
        e3.id = 3;
        e3.text = "Old Pin 3".to_string();
        e3.content_hash = crate::model::compute_text_content_hash(
            crate::model::ClipKind::Text,
            "Old Pin 3",
        );
        e3.updated_ms = 3000;
        e3.rebuild_derived_fields();

        write_legacy_v3_snapshot(&dir, &[e1, e2, e3]);

        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        assert_eq!(query_pinned_ids(&store, ""), vec![3, 2, 1]);

        assert!(store.move_pinned_item(1, PIN_MOVE_UP, &[]));
        assert_eq!(query_pinned_ids(&store, ""), vec![3, 1, 2]);

        assert!(store.touch_item(2, 0));
        assert_eq!(query_pinned_ids(&store, ""), vec![3, 1, 2]);

        store.flush_durable();
        drop(store);
        let reopened = ClipboardStore::open_with_dedup(dir.clone(), true);
        assert_eq!(query_pinned_ids(&reopened, ""), vec![3, 1, 2]);

        let _ = fs::remove_dir_all(&dir);
    }
}
