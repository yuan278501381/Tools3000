// ─────────────────────────────────────────────────────────────────────────────
// trash.rs — 剪贴板软删除回收站（后悔药 / 时光逆转）SQLite 领域内核
//
// 核心契约:
//   1. 用户主动单删 / 批量删 / 清空历史 -> 软删除标记 deleted_at_ms > 0；
//      原样保留 pinned、group_id、note 及全部图片/富文本 Blob（回收站保留期间绝不 GC）；
//   2. 正常滚动超限淘汰 (prune) 与隐私过滤项绝不进回收站；
//   3. 默认保留 7 天（可配 0..=30，0=关闭退回物理删除），上限默认 100 条超出按最旧回收站淘汰并物理 GC；
//   4. 还原时若主列表已存在同 content_hash 活跃条目，智能去重合并非空备注/置顶/分组并浮顶，不生脏副本。
// ─────────────────────────────────────────────────────────────────────────────

use crate::db::{
    delete_entry_fts_tx, insert_or_replace_entry_tx, load_all_groups, monotonic_now_ms_db,
    monotonic_trash_now_ms_db, row_to_full_entry, ENTRY_FULL_COLUMNS,
};
use crate::fts::{parse_query_terms, verify_entry_matches_terms};
use crate::model::{now_epoch_ms, ClipboardEntry};
use crate::store::{collect_entry_blobs, StoreInner};
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

pub const DEFAULT_TRASH_RETENTION_DAYS: u32 = 7;
pub const MAX_TRASH_RETENTION_DAYS: u32 = 30;
pub const DEFAULT_TRASH_MAX_ITEMS: usize = 100;
pub const MAX_TRASH_MAX_ITEMS: usize = 1000;
pub const MS_PER_DAY: i64 = 86_400_000;

static GLOBAL_TRASH_RETENTION_DAYS: AtomicU32 = AtomicU32::new(DEFAULT_TRASH_RETENTION_DAYS);
static GLOBAL_TRASH_MAX_ITEMS: AtomicUsize = AtomicUsize::new(DEFAULT_TRASH_MAX_ITEMS);

#[inline]
pub fn clamp_trash_retention_days(days: u32) -> u32 {
    days.min(MAX_TRASH_RETENTION_DAYS)
}

#[inline]
pub fn clamp_trash_max_items(max_items: usize) -> usize {
    if max_items == 0 {
        DEFAULT_TRASH_MAX_ITEMS
    } else {
        max_items.clamp(1, MAX_TRASH_MAX_ITEMS)
    }
}

pub fn global_trash_policy() -> (u32, usize) {
    (
        GLOBAL_TRASH_RETENTION_DAYS.load(Ordering::Acquire),
        GLOBAL_TRASH_MAX_ITEMS.load(Ordering::Acquire),
    )
}

pub fn store_global_trash_policy(retention_days: u32, max_items: usize) -> (u32, usize) {
    let d = clamp_trash_retention_days(retention_days);
    let m = clamp_trash_max_items(max_items);
    GLOBAL_TRASH_RETENTION_DAYS.store(d, Ordering::Release);
    GLOBAL_TRASH_MAX_ITEMS.store(m, Ordering::Release);
    (d, m)
}

#[inline]
pub fn is_trash_entry_expired(deleted_at_ms: i64, now_ms: i64, retention_days: u32) -> bool {
    if deleted_at_ms <= 0 {
        return false;
    }
    if retention_days == 0 {
        return true;
    }
    let ttl_ms = (retention_days as i64).saturating_mul(MS_PER_DAY);
    now_ms.saturating_sub(deleted_at_ms) > ttl_ms
}

pub fn format_ids_action_json(removed: u32, trashed_ids: &[u64]) -> String {
    let mut out = String::with_capacity(40 + trashed_ids.len().saturating_mul(12));
    out.push_str("{\"removed\":");
    out.push_str(&removed.to_string());
    out.push_str(",\"trashedIds\":[");
    for (idx, id) in trashed_ids.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&id.to_string());
    }
    out.push_str("]}");
    out
}

impl StoreInner {
    /// 统计当前尚未过期的回收站条目数（纯只读索引计数，供主列表与统计接口实时渲染角标）
    pub(crate) fn count_live_trash(&self, now_ms: i64) -> usize {
        if self.trash_retention_days == 0 {
            return 0;
        }
        let ttl_ms = (self.trash_retention_days as i64).saturating_mul(MS_PER_DAY);
        let min_keep_ts = now_ms.saturating_sub(ttl_ms);
        self.conn
            .query_row(
                "SELECT COUNT(*) FROM entries WHERE deleted_at_ms > 0 AND deleted_at_ms >= ?1",
                params![min_keep_ts],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            .max(0) as usize
    }

    /// 更新回收站策略并立即清理超期/超限（或禁用态全部）回收站条目
    pub(crate) fn set_trash_policy(&mut self, retention_days: u32, max_items: usize) {
        self.trash_retention_days = clamp_trash_retention_days(retention_days);
        self.trash_max_items = clamp_trash_max_items(max_items);
        let now_ms = now_epoch_ms() as i64;
        let (purged, candidate_blobs) = self.enforce_trash_limits(now_ms);
        if purged > 0 {
            self.pending_durable_sync = true;
            self.cleanup_candidate_blobs(&candidate_blobs);
        }
    }

    /// 回收站过期 & 条数上限物理清理：
    ///   - retention_days == 0 时物理清理全部回收站条目；
    ///   - 否则先按 TTL 淘汰超时项，再按 deleted_at_ms DESC, updated_ms DESC, id DESC 仅保留最新 trash_max_items 条；
    ///
    /// 返回 `(物理清理条数, 待精准检查并 unlink 的候选 Blob 文件名列表)`。
    pub(crate) fn enforce_trash_limits(&mut self, now_ms: i64) -> (u32, Vec<String>) {
        let mut to_delete: Vec<(u64, String, String, String)> = Vec::new();

        if self.trash_retention_days == 0 {
            if let Ok(mut stmt) = self.conn.prepare(
                "SELECT id, image_rel_path, html_rel_path, rtf_rel_path FROM entries WHERE deleted_at_ms > 0",
            ) && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?.max(0) as u64,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            }) {
                to_delete.extend(rows.flatten());
            }
        } else {
            let ttl_ms = (self.trash_retention_days as i64).saturating_mul(MS_PER_DAY);
            let min_keep_ts = now_ms.saturating_sub(ttl_ms);

            if let Ok(mut stmt) = self.conn.prepare(
                "SELECT id, image_rel_path, html_rel_path, rtf_rel_path FROM entries \
                 WHERE deleted_at_ms > 0 AND deleted_at_ms < ?1",
            ) && let Ok(rows) = stmt.query_map(params![min_keep_ts], |r| {
                Ok((
                    r.get::<_, i64>(0)?.max(0) as u64,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            }) {
                to_delete.extend(rows.flatten());
            }

            let expired_ids: HashSet<u64> = to_delete.iter().map(|(id, _, _, _)| *id).collect();
            let mut survivors: Vec<(u64, String, String, String)> = Vec::new();
            if let Ok(mut stmt) = self.conn.prepare(
                "SELECT id, image_rel_path, html_rel_path, rtf_rel_path FROM entries \
                 WHERE deleted_at_ms > 0 \
                 ORDER BY deleted_at_ms DESC, updated_ms DESC, id DESC",
            ) && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?.max(0) as u64,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                ))
            }) {
                for row in rows.flatten() {
                    if !expired_ids.contains(&row.0) {
                        survivors.push(row);
                    }
                }
            }
            if survivors.len() > self.trash_max_items {
                to_delete.extend(survivors.into_iter().skip(self.trash_max_items));
            }
        }

        if to_delete.is_empty() {
            return (0, Vec::new());
        }

        let mut blobs = Vec::new();
        let Ok(tx) = self.conn.transaction() else {
            return (0, Vec::new());
        };
        let mut removed = 0u32;
        for (id, img, html, rtf) in to_delete {
            if tx
                .execute("DELETE FROM entries WHERE id = ?1", params![id as i64])
                .unwrap_or(0)
                > 0
            {
                let _ = delete_entry_fts_tx(&tx, id);
                removed += 1;
                if !img.is_empty() {
                    blobs.push(img);
                }
                if !html.is_empty() {
                    blobs.push(html);
                }
                if !rtf.is_empty() {
                    blobs.push(rtf);
                }
            }
        }
        if tx.commit().is_err() {
            return (0, Vec::new());
        }
        (removed, blobs)
    }

    /// 单条删除：启用回收站时软删并保留原 Blob/置顶/分组/备注；关闭回收站时直接物理删除并精准清理 Blob
    pub(crate) fn soft_or_hard_delete_item(&mut self, id: u64) -> (bool, Vec<u64>) {
        if self.trash_retention_days == 0 {
            let row: Option<(String, String, String)> = self
                .conn
                .query_row(
                    "SELECT image_rel_path, html_rel_path, rtf_rel_path FROM entries \
                     WHERE id = ?1 AND deleted_at_ms = 0",
                    params![id as i64],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .ok()
                .flatten();
            let Some((img, html, rtf)) = row else {
                return (false, Vec::new());
            };
            let Ok(tx) = self.conn.transaction() else {
                return (false, Vec::new());
            };
            let _ = tx.execute("DELETE FROM entries WHERE id = ?1", params![id as i64]);
            let _ = delete_entry_fts_tx(&tx, id);
            if tx.commit().is_err() {
                return (false, Vec::new());
            }
            self.pending_durable_sync = true;
            let blobs: Vec<String> = [img, html, rtf]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect();
            self.cleanup_candidate_blobs(&blobs);
            return (true, Vec::new());
        }

        let exists: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM entries WHERE id = ?1 AND deleted_at_ms = 0)",
                params![id as i64],
                |r| r.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .unwrap_or(false);
        if !exists {
            return (false, Vec::new());
        }

        let now_ms = monotonic_trash_now_ms_db(&self.conn, now_epoch_ms() as i64);
        if self
            .conn
            .execute(
                "UPDATE entries SET deleted_at_ms = ?1 WHERE id = ?2 AND deleted_at_ms = 0",
                params![now_ms, id as i64],
            )
            .is_err()
        {
            return (false, Vec::new());
        }
        self.pending_durable_sync = true;

        let (purged, purged_blobs) = self.enforce_trash_limits(now_ms);
        if purged > 0 || !self.initial_blob_gc_done {
            self.cleanup_candidate_blobs(&purged_blobs);
        }

        let still_in_trash: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM entries WHERE id = ?1 AND deleted_at_ms > 0)",
                params![id as i64],
                |r| r.get::<_, i64>(0),
            )
            .map(|v| v != 0)
            .unwrap_or(false);
        let trashed_ids = if still_in_trash { vec![id] } else { Vec::new() };
        (true, trashed_ids)
    }

    /// 批量删除：启用回收站时软删并返回实际留存在回收站中的 ID 列表（供 Ctrl+Z 一键撤销）
    pub(crate) fn soft_or_hard_delete_items_batch(
        &mut self,
        ids: &[u64],
        skip_pinned: bool,
    ) -> (u32, Vec<u64>) {
        if ids.is_empty() {
            return (0, Vec::new());
        }
        let unique_ids: Vec<u64> = {
            let mut seen = HashSet::with_capacity(ids.len());
            ids.iter().copied().filter(|id| seen.insert(*id)).collect()
        };

        if self.trash_retention_days == 0 {
            let mut blobs = Vec::new();
            let Ok(tx) = self.conn.transaction() else {
                return (0, Vec::new());
            };
            let mut removed = 0u32;
            for id in unique_ids {
                let row: Option<(i64, String, String, String)> = tx
                    .query_row(
                        "SELECT pinned, image_rel_path, html_rel_path, rtf_rel_path FROM entries \
                         WHERE id = ?1 AND deleted_at_ms = 0",
                        params![id as i64],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()
                    .ok()
                    .flatten();
                if let Some((pinned, img, html, rtf)) = row {
                    if skip_pinned && pinned != 0 {
                        continue;
                    }
                    if tx
                        .execute("DELETE FROM entries WHERE id = ?1", params![id as i64])
                        .unwrap_or(0)
                        > 0
                    {
                        let _ = delete_entry_fts_tx(&tx, id);
                        removed += 1;
                        if !img.is_empty() {
                            blobs.push(img);
                        }
                        if !html.is_empty() {
                            blobs.push(html);
                        }
                        if !rtf.is_empty() {
                            blobs.push(rtf);
                        }
                    }
                }
            }
            if tx.commit().is_err() {
                return (0, Vec::new());
            }
            if removed > 0 {
                self.pending_durable_sync = true;
                self.cleanup_candidate_blobs(&blobs);
            }
            return (removed, Vec::new());
        }

        let base_ms = monotonic_trash_now_ms_db(&self.conn, now_epoch_ms() as i64);
        let Ok(tx) = self.conn.transaction() else {
            return (0, Vec::new());
        };
        let mut touched_ids = Vec::new();
        for id in unique_ids {
            let affected = if skip_pinned {
                tx.execute(
                    "UPDATE entries SET deleted_at_ms = ?1 WHERE id = ?2 AND deleted_at_ms = 0 AND pinned = 0",
                    params![base_ms, id as i64],
                )
            } else {
                tx.execute(
                    "UPDATE entries SET deleted_at_ms = ?1 WHERE id = ?2 AND deleted_at_ms = 0",
                    params![base_ms, id as i64],
                )
            }
            .unwrap_or(0);
            if affected > 0 {
                touched_ids.push(id);
            }
        }
        if tx.commit().is_err() {
            return (0, Vec::new());
        }
        let removed = touched_ids.len() as u32;
        if removed == 0 {
            return (0, Vec::new());
        }
        self.pending_durable_sync = true;

        let (purged, purged_blobs) = self.enforce_trash_limits(base_ms);
        if purged > 0 || !self.initial_blob_gc_done {
            self.cleanup_candidate_blobs(&purged_blobs);
        }

        let alive_set = self.collect_trashed_id_set();
        let kept_ids: Vec<u64> = touched_ids
            .into_iter()
            .filter(|id| alive_set.contains(id))
            .collect();
        (removed, kept_ids)
    }

    /// 清空活跃历史：启用回收站时符合条件的活跃条目移入回收站并返回留存批次 IDs（支持 Ctrl+Z 还原）
    pub(crate) fn soft_or_hard_clear_history(&mut self, keep_pinned: bool) -> (u32, Vec<u64>) {
        if self.trash_retention_days == 0 {
            let where_clause = if keep_pinned {
                "deleted_at_ms = 0 AND pinned = 0"
            } else {
                "deleted_at_ms = 0"
            };
            let mut blobs = Vec::new();
            let select_sql = format!(
                "SELECT id, image_rel_path, html_rel_path, rtf_rel_path FROM entries WHERE {where_clause}"
            );
            let mut del_ids = Vec::new();
            if let Ok(mut stmt) = self.conn.prepare(&select_sql)
                && let Ok(rows) = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?.max(0) as u64,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })
            {
                for (id, img, html, rtf) in rows.flatten() {
                    del_ids.push(id);
                    if !img.is_empty() {
                        blobs.push(img);
                    }
                    if !html.is_empty() {
                        blobs.push(html);
                    }
                    if !rtf.is_empty() {
                        blobs.push(rtf);
                    }
                }
            }
            if del_ids.is_empty() {
                return (0, Vec::new());
            }
            let Ok(tx) = self.conn.transaction() else {
                return (0, Vec::new());
            };
            let del_sql = format!("DELETE FROM entries WHERE {where_clause}");
            let removed = tx.execute(&del_sql, []).unwrap_or(0) as u32;
            for id in &del_ids {
                let _ = delete_entry_fts_tx(&tx, *id);
            }
            if tx.commit().is_err() {
                return (0, Vec::new());
            }
            self.pending_durable_sync = true;
            self.cleanup_candidate_blobs(&blobs);
            return (removed, Vec::new());
        }

        let base_ms = monotonic_trash_now_ms_db(&self.conn, now_epoch_ms() as i64);
        let where_clause = if keep_pinned {
            "deleted_at_ms = 0 AND pinned = 0"
        } else {
            "deleted_at_ms = 0"
        };
        let update_sql = format!("UPDATE entries SET deleted_at_ms = ?1 WHERE {where_clause}");
        let removed = self
            .conn
            .execute(&update_sql, params![base_ms])
            .unwrap_or(0) as u32;
        if removed == 0 {
            return (0, Vec::new());
        }
        self.pending_durable_sync = true;

        let (purged, purged_blobs) = self.enforce_trash_limits(base_ms);
        if purged > 0 || !self.initial_blob_gc_done {
            self.cleanup_candidate_blobs(&purged_blobs);
        }

        // 仅返回本批次在回收站中存活的 IDs（<= trash_max_items，绝不在 100 万条清空时分配百万数组）
        let mut kept_ids = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT id FROM entries WHERE deleted_at_ms = ?1 ORDER BY updated_ms DESC, id DESC",
        ) && let Ok(rows) = stmt.query_map(params![base_ms], |r| Ok(r.get::<_, i64>(0)?.max(0) as u64))
        {
            kept_ids.extend(rows.flatten());
        }
        (removed, kept_ids)
    }

    fn collect_trashed_id_set(&self) -> HashSet<u64> {
        let mut set = HashSet::new();
        if let Ok(mut stmt) = self
            .conn
            .prepare("SELECT id FROM entries WHERE deleted_at_ms > 0")
            && let Ok(rows) = stmt.query_map([], |r| Ok(r.get::<_, i64>(0)?.max(0) as u64))
        {
            set.extend(rows.flatten());
        }
        set
    }

    /// 查询回收站列表：先懒清理过期项，再按 deleted_at_ms DESC 返回（支持关键词检索与备注优先）
    pub(crate) fn query_trash_json(&mut self, query: &str, offset: usize, limit: usize) -> String {
        let now_ms = now_epoch_ms() as i64;
        let (purged, purged_blobs) = self.enforce_trash_limits(now_ms);
        if purged > 0 {
            self.pending_durable_sync = true;
            self.cleanup_candidate_blobs(&purged_blobs);
        }

        let terms = parse_query_terms(query);
        let cap = if limit == 0 {
            100
        } else {
            limit.min(MAX_TRASH_MAX_ITEMS)
        };

        let sql = format!(
            "SELECT {ENTRY_FULL_COLUMNS} FROM entries \
             WHERE deleted_at_ms > 0 \
             ORDER BY deleted_at_ms DESC, updated_ms DESC, id DESC"
        );
        let all_trashed: Vec<ClipboardEntry> = self
            .conn
            .prepare(&sql)
            .ok()
            .and_then(|mut s| {
                s.query_map([], row_to_full_entry)
                    .ok()
                    .map(|rows| rows.flatten().collect())
            })
            .unwrap_or_default();

        let total_trash = all_trashed.len();
        let mut note_hits: Vec<&ClipboardEntry> = Vec::new();
        let mut body_hits: Vec<&ClipboardEntry> = Vec::new();
        for entry in &all_trashed {
            if let Some(is_note_hit) = verify_entry_matches_terms(
                &entry.note,
                &entry.text,
                &entry.source_app,
                &entry.color_hex,
                &terms,
            ) {
                if is_note_hit {
                    note_hits.push(entry);
                } else {
                    body_hits.push(entry);
                }
            }
        }

        let total_matched = note_hits.len() + body_hits.len();
        let matched: Vec<&ClipboardEntry> = note_hits
            .into_iter()
            .chain(body_hits)
            .skip(offset)
            .take(cap)
            .collect();

        let mut out = String::with_capacity(matched.len().saturating_mul(300) + 160);
        out.push_str("{\"total\":");
        out.push_str(&total_trash.to_string());
        out.push_str(",\"matched\":");
        out.push_str(&total_matched.to_string());
        out.push_str(",\"trashCount\":");
        out.push_str(&total_trash.to_string());
        out.push_str(",\"retentionDays\":");
        out.push_str(&self.trash_retention_days.to_string());
        out.push_str(",\"maxItems\":");
        out.push_str(&self.trash_max_items.to_string());
        out.push_str(",\"items\":[");
        for (idx, item) in matched.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str(&item.to_json(false));
        }
        out.push_str("]}");
        out
    }

    /// 还原指定 IDs 的回收站条目：
    ///   - 保留原 pinned、有效 group_id、note 及全部 Blob；
    ///   - 若主列表已存在同 (kind, content_hash) 的活跃条目，智能去重合并并浮顶，不生脏副本。
    pub(crate) fn restore_trash_items(&mut self, ids: &[u64]) -> u32 {
        if ids.is_empty() {
            return 0;
        }
        let target: HashSet<u64> = ids.iter().copied().collect();
        let valid_groups: HashSet<String> = load_all_groups(&self.conn)
            .into_iter()
            .map(|g| g.id)
            .collect();

        let sql = format!(
            "SELECT {ENTRY_FULL_COLUMNS} FROM entries \
             WHERE deleted_at_ms > 0 \
             ORDER BY updated_ms ASC, id ASC"
        );
        let candidates: Vec<ClipboardEntry> = self
            .conn
            .prepare(&sql)
            .ok()
            .and_then(|mut s| {
                s.query_map([], row_to_full_entry)
                    .ok()
                    .map(|rows| rows.flatten().filter(|e| target.contains(&e.id)).collect())
            })
            .unwrap_or_default();

        if candidates.is_empty() {
            return 0;
        }

        let mut next_ts = monotonic_now_ms_db(&self.conn, now_epoch_ms());
        let mut restored_count = 0u32;
        let mut dropped_blobs = Vec::new();
        let find_dup_sql = format!(
            "SELECT {ENTRY_FULL_COLUMNS} FROM entries \
             WHERE deleted_at_ms = 0 AND kind = ?1 AND content_hash = ?2 \
             LIMIT 1"
        );

        let Ok(tx) = self.conn.transaction() else {
            return 0;
        };
        for mut cand in candidates {
            let dup_active_opt = if !cand.content_hash.is_empty() {
                tx.query_row(
                    &find_dup_sql,
                    params![cand.kind as u8 as i64, cand.content_hash],
                    row_to_full_entry,
                )
                .optional()
                .ok()
                .flatten()
            } else {
                None
            };

            if let Some(mut active) = dup_active_opt {
                if cand.pinned {
                    active.pinned = true;
                    active.pin_order = active.pin_order.max(cand.pin_order);
                }
                if active.group_id.is_empty()
                    && !cand.group_id.is_empty()
                    && valid_groups.contains(&cand.group_id)
                {
                    active.group_id = cand.group_id;
                }
                if active.note.is_empty() && !cand.note.is_empty() {
                    active.note = cand.note;
                }
                active.copy_count = active.copy_count.saturating_add(cand.copy_count.max(1));
                if cand.created_ms > 0
                    && (active.created_ms == 0 || cand.created_ms < active.created_ms)
                {
                    active.created_ms = cand.created_ms;
                }
                if active.source_app.is_empty() && !cand.source_app.is_empty() {
                    active.source_app = cand.source_app;
                }
                if active.html_rel_path.is_empty() && !cand.html_rel_path.is_empty() {
                    active.html_rel_path = cand.html_rel_path;
                } else if !cand.html_rel_path.is_empty()
                    && cand.html_rel_path != active.html_rel_path
                {
                    dropped_blobs.push(cand.html_rel_path);
                }
                if active.rtf_rel_path.is_empty() && !cand.rtf_rel_path.is_empty() {
                    active.rtf_rel_path = cand.rtf_rel_path;
                } else if !cand.rtf_rel_path.is_empty() && cand.rtf_rel_path != active.rtf_rel_path
                {
                    dropped_blobs.push(cand.rtf_rel_path);
                }
                if active.image_rel_path.is_empty() && !cand.image_rel_path.is_empty() {
                    active.image_rel_path = cand.image_rel_path;
                    if cand.image_width > 0 {
                        active.image_width = cand.image_width;
                    }
                    if cand.image_height > 0 {
                        active.image_height = cand.image_height;
                    }
                } else if !cand.image_rel_path.is_empty()
                    && cand.image_rel_path != active.image_rel_path
                {
                    dropped_blobs.push(cand.image_rel_path);
                }
                if active.source_group_key.is_empty() && !cand.source_group_key.is_empty() {
                    active.source_group_key = cand.source_group_key;
                }
                active.updated_ms = next_ts;
                next_ts = next_ts.saturating_add(1);
                active.rebuild_derived_fields();
                let _ = insert_or_replace_entry_tx(&tx, &active);
                let _ = tx.execute("DELETE FROM entries WHERE id = ?1", params![cand.id as i64]);
                let _ = delete_entry_fts_tx(&tx, cand.id);
                restored_count += 1;
                continue;
            }

            cand.deleted_at_ms = 0;
            cand.updated_ms = next_ts;
            next_ts = next_ts.saturating_add(1);
            if !cand.group_id.is_empty() && !valid_groups.contains(&cand.group_id) {
                cand.group_id.clear();
            }
            cand.rebuild_derived_fields();
            let _ = insert_or_replace_entry_tx(&tx, &cand);
            restored_count += 1;
        }
        if tx.commit().is_err() {
            return 0;
        }

        if restored_count > 0 {
            self.pending_durable_sync = true;
            if !dropped_blobs.is_empty() {
                self.cleanup_candidate_blobs(&dropped_blobs);
            }
        }
        restored_count
    }

    /// 一键还原回收站全部条目
    pub(crate) fn restore_all_trash(&mut self) -> u32 {
        let all_ids: Vec<u64> = self.collect_trashed_id_set().into_iter().collect();
        self.restore_trash_items(&all_ids)
    }

    /// 彻底删除指定的回收站条目（绝不误删活跃条目），并立即精准清理其孤儿 Blob
    pub(crate) fn purge_trash_items(&mut self, ids: &[u64]) -> u32 {
        if ids.is_empty() {
            return 0;
        }
        let mut blobs = Vec::new();
        let Ok(tx) = self.conn.transaction() else {
            return 0;
        };
        let mut removed = 0u32;
        for &id in ids {
            let row: Option<(String, String, String)> = tx
                .query_row(
                    "SELECT image_rel_path, html_rel_path, rtf_rel_path FROM entries \
                     WHERE id = ?1 AND deleted_at_ms > 0",
                    params![id as i64],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .ok()
                .flatten();
            if let Some((img, html, rtf)) = row
                && tx
                    .execute(
                        "DELETE FROM entries WHERE id = ?1 AND deleted_at_ms > 0",
                        params![id as i64],
                    )
                    .unwrap_or(0)
                    > 0
            {
                let _ = delete_entry_fts_tx(&tx, id);
                removed += 1;
                if !img.is_empty() {
                    blobs.push(img);
                }
                if !html.is_empty() {
                    blobs.push(html);
                }
                if !rtf.is_empty() {
                    blobs.push(rtf);
                }
            }
        }
        if tx.commit().is_err() {
            return 0;
        }
        if removed > 0 {
            self.pending_durable_sync = true;
            self.cleanup_candidate_blobs(&blobs);
        }
        removed
    }

    /// 清空全部回收站条目并物理清理孤儿 Blob
    pub(crate) fn empty_trash(&mut self) -> u32 {
        let mut blobs = Vec::new();
        let mut del_ids = Vec::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, image_rel_path, html_rel_path, rtf_rel_path FROM entries WHERE deleted_at_ms > 0",
        ) && let Ok(rows) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?.max(0) as u64,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        }) {
            for (id, img, html, rtf) in rows.flatten() {
                del_ids.push(id);
                if !img.is_empty() {
                    blobs.push(img);
                }
                if !html.is_empty() {
                    blobs.push(html);
                }
                if !rtf.is_empty() {
                    blobs.push(rtf);
                }
            }
        }
        if del_ids.is_empty() {
            return 0;
        }
        let Ok(tx) = self.conn.transaction() else {
            return 0;
        };
        let removed = tx
            .execute("DELETE FROM entries WHERE deleted_at_ms > 0", [])
            .unwrap_or(0) as u32;
        for id in &del_ids {
            let _ = delete_entry_fts_tx(&tx, *id);
        }
        if tx.commit().is_err() {
            return 0;
        }
        self.pending_durable_sync = true;
        let _ = collect_entry_blobs; // keep export clean
        self.cleanup_candidate_blobs(&blobs);
        removed
    }
}

/// 辅助格式化回收站空响应 JSON（供锁异常或未初始化时安全兜底）
pub fn empty_trash_query_json(retention_days: u32, max_items: usize) -> String {
    let mut out = String::with_capacity(96);
    out.push_str("{\"total\":0,\"matched\":0,\"trashCount\":0,\"retentionDays\":");
    out.push_str(&retention_days.to_string());
    out.push_str(",\"maxItems\":");
    out.push_str(&max_items.to_string());
    out.push_str(",\"items\":[]}");
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{parse_json, ClipKind};
    use crate::storage::{blobs_dir, save_snapshot};
    use crate::store::ClipboardStore;
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_trash_temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let p = std::env::temp_dir().join(format!(
            "t3k_clip_trash_{}_{}_{}",
            tag,
            std::process::id(),
            nanos
        ));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(blobs_dir(&p)).unwrap();
        p
    }

    #[test]
    fn soft_delete_preserves_blobs_metadata_and_restores_losslessly_across_restart() {
        let dir = make_trash_temp_dir("lossless_restore");
        let blobs = blobs_dir(&dir);
        let img_png = blobs.join("photo_safe.png");
        let img_thumb = blobs.join("photo_safe_thumb.jpg");
        fs::write(&img_png, b"\x89PNG_TRASH_IMAGE").unwrap();
        fs::write(&img_thumb, b"JPG_THUMB").unwrap();

        let id_img: u64;
        let id_txt: u64;
        {
            let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
            store.set_trash_policy(7, 100);
            let _ = store.create_group("灵感收藏");
            id_img = store.add_item(
                ClipKind::Image as u8,
                "",
                "photo_safe.png",
                1920,
                1080,
                "hash_photo_safe",
                "Snip.exe",
                2048,
                50,
                30,
                "",
                "",
            );
            id_txt = store.add_item(
                ClipKind::Text as u8,
                "重要项目接口密钥模板",
                "",
                0,
                0,
                "",
                "Code.exe",
                0,
                50,
                30,
                "",
                "",
            );
            assert_eq!(store.toggle_pin(id_img), Some(true));
            assert_eq!(store.set_items_group(&[id_img], "grp_1"), 1);
            assert!(store.set_item_note(id_img, "首页封面终稿"));

            assert!(store.delete_item(id_img));
            let active = store.query_json("", "all", "", 20, 0);
            assert!(active.contains("\"total\":1"), "active={}", active);
            assert!(active.contains("\"trashCount\":1"), "active={}", active);
            assert!(!active.contains("photo_safe.png"), "active={}", active);
            let stats = store.stats_json();
            assert!(stats.contains("\"totalCount\":1"), "stats={}", stats);
            assert!(stats.contains("\"pinnedCount\":0"), "stats={}", stats);
            assert!(stats.contains("\"trashCount\":1"), "stats={}", stats);
            assert!(store.list_groups_json().contains("\"count\":0"));
            let exported = store.export_filtered_json(
                true,
                true,
                true,
                true,
                1024 * 1024,
                10 * 1024 * 1024,
                100,
            );
            assert!(!exported.contains("hash_photo_safe"), "exported={}", exported);

            assert!(img_png.exists(), "image blob must survive in trash");
            assert!(img_thumb.exists(), "thumb blob must survive in trash");
            store.flush_durable();
        }

        {
            let mut reopened = ClipboardStore::open_with_dedup(dir.clone(), true);
            reopened.set_trash_policy(7, 100);
            let trash = reopened.query_trash_json("终稿", 0, 20);
            assert!(trash.contains("\"total\":1"), "trash={}", trash);
            assert!(trash.contains("\"matched\":1"), "trash={}", trash);
            assert!(trash.contains("\"deletedAtMs\":"), "trash={}", trash);

            assert_eq!(reopened.restore_trash_items(&[id_img]), 1);
            let after_restore = reopened.query_json("", "all", "", 20, 0);
            assert!(after_restore.contains("\"total\":2"), "after={}", after_restore);
            assert!(after_restore.contains("\"trashCount\":0"), "after={}", after_restore);
            let detail = reopened.get_item_json(id_img).unwrap();
            assert!(detail.contains("\"pinned\":true"), "detail={}", detail);
            assert!(detail.contains("\"groupId\":\"grp_1\""), "detail={}", detail);
            assert!(detail.contains("\"note\":\"首页封面终稿\""), "detail={}", detail);
            assert!(detail.contains("\"deletedAtMs\":0"), "detail={}", detail);
            assert!(img_png.exists());
            assert!(img_thumb.exists());

            assert!(reopened.delete_item(id_img));
            assert_eq!(reopened.purge_trash_items(&[id_txt]), 0, "must never purge active item");
            assert_eq!(reopened.purge_trash_items(&[id_img]), 1);
            assert!(!img_png.exists(), "purged image blob must be GCed");
            assert!(!img_thumb.exists(), "purged thumb blob must be GCed");
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn restore_deduplicates_against_active_entry_merges_note_and_promotes_to_top() {
        let dir = make_trash_temp_dir("restore_dedup");
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        store.set_trash_policy(7, 100);

        let id_old = store.add_item(0, "Shared Content", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        assert!(store.set_item_note(id_old, "珍贵备注"));
        assert_eq!(store.toggle_pin(id_old), Some(true));
        assert!(store.delete_item(id_old));

        let id_new = store.add_item(0, "Shared Content", "", 0, 0, "", "Notepad.exe", 0, 50, 30, "", "");
        assert_ne!(id_new, id_old);
        let _id_other = store.add_item(0, "Other Entry", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");

        assert_eq!(store.restore_trash_items(&[id_old]), 1);
        let active = store.query_json("", "all", "", 20, 0);
        assert!(active.contains("\"total\":2"), "must deduplicate on restore: {}", active);
        assert!(active.contains("\"trashCount\":0"), "trash must be empty: {}", active);
        let detail = store.get_item_json(id_new).unwrap();
        assert!(detail.contains("\"note\":\"珍贵备注\""), "must merge note: {}", detail);
        assert!(detail.contains("\"pinned\":true"), "must merge pinned: {}", detail);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_trash_ttl_max_items_and_keeps_prune_out_of_trash() {
        let dir = make_trash_temp_dir("ttl_and_limits");
        let blobs = blobs_dir(&dir);
        let expired_png = blobs.join("expired_old.png");
        fs::write(&expired_png, b"exp").unwrap();

        let now = now_epoch_ms() as i64;
        let mut exp_entry = ClipboardEntry {
            id: 1,
            kind: ClipKind::Image,
            text: "Image 10x10".to_string(),
            preview: String::new(),
            image_rel_path: "expired_old.png".to_string(),
            image_width: 10,
            image_height: 10,
            content_hash: "h_exp".to_string(),
            source_app: "Snip.exe".to_string(),
            color_hex: String::new(),
            byte_size: 3,
            created_ms: (now - 10 * MS_PER_DAY) as u64,
            updated_ms: (now - 10 * MS_PER_DAY) as u64,
            pinned: false,
            pin_order: 0,
            copy_count: 1,
            group_id: String::new(),
            html_rel_path: String::new(),
            rtf_rel_path: String::new(),
            note: String::new(),
            deleted_at_ms: now - 8 * MS_PER_DAY,
            source_group_key: String::new(),
            search_blob_lower: String::new(),
        };
        exp_entry.rebuild_derived_fields();
        save_snapshot(&dir, 2, 1, &[], &[exp_entry]).unwrap();

        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        let trash_after_open = store.query_trash_json("", 0, 20);
        assert!(trash_after_open.contains("\"total\":0"), "expired must be cleaned: {}", trash_after_open);
        assert!(!expired_png.exists(), "expired trash blob must be GCed");

        let evicted_png = blobs.join("evicted_cap.png");
        let kept_png = blobs.join("kept_cap.png");
        fs::write(&evicted_png, b"evi").unwrap();
        fs::write(&kept_png, b"kep").unwrap();
        store.set_trash_policy(7, 2);
        let id1 = store.add_item(1, "", "evicted_cap.png", 10, 10, "h1", "Snip.exe", 3, 50, 30, "", "");
        let id2 = store.add_item(0, "trash two", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        let id3 = store.add_item(1, "", "kept_cap.png", 10, 10, "h3", "Snip.exe", 3, 50, 30, "", "");
        assert!(store.delete_item(id1));
        assert!(store.delete_item(id2));
        assert!(store.delete_item(id3));
        assert!(!evicted_png.exists(), "oldest overflow trash blob must be GCed");
        assert!(kept_png.exists(), "latest trash blob must remain");
        assert!(store.query_trash_json("", 0, 20).contains("\"total\":2"));

        for i in 0..25 {
            store.add_item(0, &format!("rolling {}", i), "", 0, 0, "", "Code.exe", 0, 20, 30, "", "");
        }
        assert!(store.query_json("", "all", "", 50, 0).contains("\"total\":20"));
        assert!(store.query_trash_json("", 0, 20).contains("\"total\":2"));

        store.set_trash_policy(0, 100);
        assert!(!kept_png.exists(), "disabling trash must empty existing trash and GC");
        assert!(store.query_trash_json("", 0, 20).contains("\"total\":0"));

        let id_phys = store.add_item(0, "hard delete me", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        let (ok, ids) = store.delete_item_returning_trashed_ids(id_phys);
        assert!(ok);
        assert!(ids.is_empty(), "disabled trash must return empty trashedIds");
        assert!(store.query_trash_json("", 0, 20).contains("\"total\":0"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clear_history_with_ids_and_restore_all_support_ctrl_z_undo() {
        let dir = make_trash_temp_dir("clear_undo");
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        store.set_trash_policy(7, 100);

        let p = store.add_item(0, "Pinned Keep", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        assert_eq!(store.toggle_pin(p), Some(true));
        let a = store.add_item(0, "Temp A", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        let b = store.add_item(0, "Temp B", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");

        let json_str = store.clear_history_with_ids_json(true);
        let parsed = parse_json(&json_str).expect("valid json");
        assert_eq!(parsed.get("removed").and_then(|v| v.as_u64()), Some(2));
        let ids: Vec<u64> = parsed
            .get("trashedIds")
            .and_then(|v| v.as_array())
            .unwrap()
            .iter()
            .filter_map(|v| v.as_u64())
            .collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&a) && ids.contains(&b));
        assert!(store.query_json("", "all", "", 20, 0).contains("\"total\":1"));

        assert_eq!(store.restore_trash_items(&ids), 2);
        assert!(store.query_json("", "all", "", 20, 0).contains("\"total\":3"));
        assert!(store.query_trash_json("", 0, 20).contains("\"total\":0"));

        let _ = store.clear_history(true);
        assert_eq!(store.restore_all_trash(), 2);
        assert!(store.query_json("", "all", "", 20, 0).contains("\"total\":3"));

        let _ = store.clear_history(true);
        assert_eq!(store.empty_trash(), 2);
        assert!(store.query_trash_json("", 0, 20).contains("\"total\":0"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn loads_legacy_v2_snapshot_without_deleted_at_ms_cleanly() {
        let dir = make_trash_temp_dir("legacy_v2");
        let mut payload = Vec::new();
        payload.extend_from_slice(b"T3KCLIP1");
        payload.extend_from_slice(&2u32.to_le_bytes()); // v2
        payload.extend_from_slice(&10u64.to_le_bytes()); // next_id
        payload.extend_from_slice(&1u64.to_le_bytes()); // next_group_id
        payload.extend_from_slice(&0u32.to_le_bytes()); // 0 groups
        payload.extend_from_slice(&1u32.to_le_bytes()); // 1 entry
        payload.extend_from_slice(&5u64.to_le_bytes()); // id
        payload.push(0u8); // Text
        payload.push(1u8); // pinned
        payload.extend_from_slice(&2u32.to_le_bytes()); // copy_count
        payload.extend_from_slice(&0u32.to_le_bytes()); // w
        payload.extend_from_slice(&0u32.to_le_bytes()); // h
        payload.extend_from_slice(&11u64.to_le_bytes()); // byte_size
        payload.extend_from_slice(&1000u64.to_le_bytes()); // created
        payload.extend_from_slice(&2000u64.to_le_bytes()); // updated
        for s in ["Legacy Note", "", "legacy_h", "Code.exe", "", "", "", "", "老版本备注"] {
            payload.extend_from_slice(&(s.len() as u32).to_le_bytes());
            payload.extend_from_slice(s.as_bytes());
        }
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in &payload {
            h ^= b as u64;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        payload.extend_from_slice(&h.to_le_bytes());
        fs::write(dir.join("history.t3k"), &payload).unwrap();

        let store = ClipboardStore::open_with_dedup(dir.clone(), true);
        let active = store.query_json("", "all", "", 10, 0);
        assert!(active.contains("\"total\":1"), "active={}", active);
        assert!(active.contains("\"trashCount\":0"), "active={}", active);
        assert!(active.contains("老版本备注"), "active={}", active);
        assert!(active.contains("\"deletedAtMs\":0"), "active={}", active);

        let _ = fs::remove_dir_all(&dir);
    }
}
