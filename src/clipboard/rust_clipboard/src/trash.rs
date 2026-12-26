// ─────────────────────────────────────────────────────────────────────────────
// trash.rs — 剪贴板软删除回收站（后悔药 / 时光逆转）领域内核
//
// 核心契约:
//   1. 用户主动单删 / 批量删 / 清空历史 -> 软删除标记 deleted_at_ms > 0；
//      原样保留 pinned、group_id、note 及全部图片/富文本 Blob（回收站保留期间绝不 GC）；
//   2. 正常滚动超限淘汰 (prune) 与隐私过滤项绝不进回收站；
//   3. 默认保留 7 天（可配 0..=30，0=关闭退回物理删除），上限默认 100 条超出按最旧回收站淘汰并物理 GC；
//   4. 还原时若主列表已存在同 content_hash 活跃条目，智能去重合并非空备注/置顶/分组并浮顶，不生脏副本。
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{now_epoch_ms, ClipboardEntry};
use crate::storage::gc_unreferenced_blobs;
use crate::store::{
    entry_has_blob, monotonic_now_ms, sort_entries, StoreInner,
};
use std::collections::{HashMap, HashSet};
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

fn monotonic_trash_now_ms(entries: &[ClipboardEntry], now_ms: i64) -> i64 {
    let base = now_ms.max(1);
    let max_deleted = entries
        .iter()
        .map(|e| e.deleted_at_ms)
        .filter(|&ts| ts > 0)
        .max()
        .unwrap_or(0);
    if max_deleted >= base {
        max_deleted.saturating_add(1)
    } else {
        base
    }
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
    /// 统计当前尚未过期的回收站条目数（纯只读，供主列表与统计接口实时渲染角标）
    pub(crate) fn count_live_trash(&self, now_ms: i64) -> usize {
        if self.trash_retention_days == 0 {
            return 0;
        }
        self.entries
            .iter()
            .filter(|e| {
                e.is_trashed()
                    && !is_trash_entry_expired(e.deleted_at_ms, now_ms, self.trash_retention_days)
            })
            .count()
    }

    /// 更新回收站策略并立即清理超期/超限（或禁用态全部）回收站条目
    pub(crate) fn set_trash_policy(&mut self, retention_days: u32, max_items: usize) {
        self.trash_retention_days = clamp_trash_retention_days(retention_days);
        self.trash_max_items = clamp_trash_max_items(max_items);
        let now_ms = now_epoch_ms() as i64;
        let (purged, removed_had_blob) = self.enforce_trash_limits(now_ms);
        if purged > 0 {
            let _ = self.persist();
            if removed_had_blob || !self.initial_blob_gc_done {
                gc_unreferenced_blobs(&self.data_dir, &self.entries);
                self.initial_blob_gc_done = true;
            }
        }
    }

    /// 回收站过期 & 条数上限物理清理：
    ///   - retention_days == 0 时物理清理全部回收站条目；
    ///   - 否则先按 TTL 淘汰超时项，再按 deleted_at_ms 倒序仅保留最新 trash_max_items 条；
    /// 返回 `(物理清理条数, 是否包含待 GC 的 Blob)`。
    pub(crate) fn enforce_trash_limits(&mut self, now_ms: i64) -> (u32, bool) {
        let before = self.entries.len();
        let mut removed_had_blob = false;

        if self.trash_retention_days == 0 {
            self.entries.retain(|e| {
                if !e.is_trashed() {
                    return true;
                }
                if entry_has_blob(e) {
                    removed_had_blob = true;
                }
                false
            });
            return (before.saturating_sub(self.entries.len()) as u32, removed_had_blob);
        }

        let retention_days = self.trash_retention_days;
        // 1. 清理超出保留天数的过期回收站条目
        self.entries.retain(|e| {
            if !e.is_trashed() {
                return true;
            }
            if is_trash_entry_expired(e.deleted_at_ms, now_ms, retention_days) {
                if entry_has_blob(e) {
                    removed_had_blob = true;
                }
                false
            } else {
                true
            }
        });

        // 2. 回收站总数超出上限时，按最旧 deleted_at_ms 优先淘汰（同时间戳按原 updated_ms 最旧淘汰）
        let mut trashed_meta: Vec<(u64, i64, u64)> = self
            .entries
            .iter()
            .filter(|e| e.is_trashed())
            .map(|e| (e.id, e.deleted_at_ms, e.updated_ms))
            .collect();
        if trashed_meta.len() > self.trash_max_items {
            // 按最新删除、最新更新降序排列，尾部即为最旧待淘汰记录
            trashed_meta.sort_by(|a, b| {
                b.1.cmp(&a.1)
                    .then_with(|| b.2.cmp(&a.2))
                    .then_with(|| b.0.cmp(&a.0))
            });
            let evict_ids: HashSet<u64> = trashed_meta
                .into_iter()
                .skip(self.trash_max_items)
                .map(|(id, _, _)| id)
                .collect();
            self.entries.retain(|e| {
                if e.is_trashed() && evict_ids.contains(&e.id) {
                    if entry_has_blob(e) {
                        removed_had_blob = true;
                    }
                    false
                } else {
                    true
                }
            });
        }

        (
            before.saturating_sub(self.entries.len()) as u32,
            removed_had_blob,
        )
    }

    /// 单条删除：启用回收站时软删并保留原 Blob/置顶/分组/备注；关闭回收站时直接物理删除并 GC
    pub(crate) fn soft_or_hard_delete_item(&mut self, id: u64) -> (bool, Vec<u64>) {
        if self.trash_retention_days == 0 {
            let before = self.entries.len();
            let mut removed_had_blob = false;
            self.entries.retain(|e| {
                if e.id != id || e.is_trashed() {
                    return true;
                }
                if entry_has_blob(e) {
                    removed_had_blob = true;
                }
                false
            });
            if self.entries.len() == before {
                return (false, Vec::new());
            }
            let _ = self.persist();
            if removed_had_blob || !self.initial_blob_gc_done {
                gc_unreferenced_blobs(&self.data_dir, &self.entries);
                self.initial_blob_gc_done = true;
            }
            return (true, Vec::new());
        }

        let Some(pos) = self.entries.iter().position(|e| e.id == id && !e.is_trashed()) else {
            return (false, Vec::new());
        };
        let now_ms = monotonic_trash_now_ms(&self.entries, now_epoch_ms() as i64);
        self.entries[pos].deleted_at_ms = now_ms;
        let (purged, purged_had_blob) = self.enforce_trash_limits(now_ms);
        let _ = self.persist();
        // 仅在有超期/超限淘汰出回收站的旧记录或首次启动清理历史孤儿时触发 GC，
        // 传入全部 entries（含回收站），绝对保留刚移入回收站的图片与富文本 Blob！
        if (purged > 0 && purged_had_blob) || !self.initial_blob_gc_done {
            gc_unreferenced_blobs(&self.data_dir, &self.entries);
            self.initial_blob_gc_done = true;
        }
        let still_in_trash = self.entries.iter().any(|e| e.id == id && e.is_trashed());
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
        let target: HashSet<u64> = ids.iter().copied().collect();

        if self.trash_retention_days == 0 {
            let before = self.entries.len();
            let mut removed_had_blob = false;
            self.entries.retain(|e| {
                if e.is_trashed() || !target.contains(&e.id) {
                    return true;
                }
                let keep = skip_pinned && e.pinned;
                if !keep && entry_has_blob(e) {
                    removed_had_blob = true;
                }
                keep
            });
            let removed = before.saturating_sub(self.entries.len()) as u32;
            if removed > 0 {
                let _ = self.persist();
                if removed_had_blob || !self.initial_blob_gc_done {
                    gc_unreferenced_blobs(&self.data_dir, &self.entries);
                    self.initial_blob_gc_done = true;
                }
            }
            return (removed, Vec::new());
        }

        let base_ms = monotonic_trash_now_ms(&self.entries, now_epoch_ms() as i64);
        let mut touched_ids: Vec<u64> = Vec::new();
        for e in &mut self.entries {
            if e.is_trashed() || !target.contains(&e.id) {
                continue;
            }
            if skip_pinned && e.pinned {
                continue;
            }
            e.deleted_at_ms = base_ms;
            touched_ids.push(e.id);
        }
        let removed = touched_ids.len() as u32;
        if removed == 0 {
            return (0, Vec::new());
        }
        let (purged, purged_had_blob) = self.enforce_trash_limits(base_ms);
        let _ = self.persist();
        if (purged > 0 && purged_had_blob) || !self.initial_blob_gc_done {
            gc_unreferenced_blobs(&self.data_dir, &self.entries);
            self.initial_blob_gc_done = true;
        }
        let alive_set: HashSet<u64> = self
            .entries
            .iter()
            .filter(|e| e.is_trashed())
            .map(|e| e.id)
            .collect();
        let kept_ids: Vec<u64> = touched_ids
            .into_iter()
            .filter(|id| alive_set.contains(id))
            .collect();
        (removed, kept_ids)
    }

    /// 清空活跃历史：启用回收站时全部符合条件的活跃条目移入回收站并返回精确批次 IDs（支持 Ctrl+Z 整批还原）
    pub(crate) fn soft_or_hard_clear_history(&mut self, keep_pinned: bool) -> (u32, Vec<u64>) {
        if self.trash_retention_days == 0 {
            let before = self.entries.len();
            let mut removed_had_blob = false;
            self.entries.retain(|e| {
                if e.is_trashed() {
                    return true;
                }
                if keep_pinned && e.pinned {
                    return true;
                }
                if entry_has_blob(e) {
                    removed_had_blob = true;
                }
                false
            });
            let removed = before.saturating_sub(self.entries.len()) as u32;
            if removed > 0 {
                let _ = self.persist();
                if removed_had_blob || !self.initial_blob_gc_done {
                    gc_unreferenced_blobs(&self.data_dir, &self.entries);
                    self.initial_blob_gc_done = true;
                }
            }
            return (removed, Vec::new());
        }

        let base_ms = monotonic_trash_now_ms(&self.entries, now_epoch_ms() as i64);
        let mut touched_ids: Vec<u64> = Vec::new();
        for e in &mut self.entries {
            if e.is_trashed() {
                continue;
            }
            if keep_pinned && e.pinned {
                continue;
            }
            e.deleted_at_ms = base_ms;
            touched_ids.push(e.id);
        }
        let removed = touched_ids.len() as u32;
        if removed == 0 {
            return (0, Vec::new());
        }
        // 超出回收站上限时，enforce_trash_limits 会优先保留最新 updated_ms 的条目，并物理 GC 溢出旧记录
        let (purged, purged_had_blob) = self.enforce_trash_limits(base_ms);
        let _ = self.persist();
        if (purged > 0 && purged_had_blob) || !self.initial_blob_gc_done {
            gc_unreferenced_blobs(&self.data_dir, &self.entries);
            self.initial_blob_gc_done = true;
        }
        let alive_set: HashSet<u64> = self
            .entries
            .iter()
            .filter(|e| e.is_trashed())
            .map(|e| e.id)
            .collect();
        let kept_ids: Vec<u64> = touched_ids
            .into_iter()
            .filter(|id| alive_set.contains(id))
            .collect();
        (removed, kept_ids)
    }

    /// 查询回收站列表：先懒清理过期项，再按 deleted_at_ms DESC 返回（支持关键词检索与备注优先）
    pub(crate) fn query_trash_json(&mut self, query: &str, offset: usize, limit: usize) -> String {
        let now_ms = now_epoch_ms() as i64;
        let (purged, purged_had_blob) = self.enforce_trash_limits(now_ms);
        if purged > 0 {
            let _ = self.persist();
            if purged_had_blob {
                gc_unreferenced_blobs(&self.data_dir, &self.entries);
            }
        }

        let terms: Vec<String> = query
            .split_whitespace()
            .map(|s| s.to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let cap = if limit == 0 { 100 } else { limit.min(MAX_TRASH_MAX_ITEMS) };

        let mut all_trashed: Vec<&ClipboardEntry> =
            self.entries.iter().filter(|e| e.is_trashed()).collect();
        all_trashed.sort_by(|a, b| {
            b.deleted_at_ms
                .cmp(&a.deleted_at_ms)
                .then_with(|| b.updated_ms.cmp(&a.updated_ms))
                .then_with(|| b.id.cmp(&a.id))
        });

        let total_trash = all_trashed.len();
        let mut note_hits: Vec<&ClipboardEntry> = Vec::new();
        let mut body_hits: Vec<&ClipboardEntry> = Vec::new();
        for entry in all_trashed {
            if !terms.is_empty()
                && !terms
                    .iter()
                    .all(|term| entry.search_blob_lower.contains(term.as_str()))
            {
                continue;
            }
            if !terms.is_empty() && !entry.note.is_empty() {
                let nl = entry.note.to_lowercase();
                if terms.iter().all(|t| nl.contains(t.as_str())) {
                    note_hits.push(entry);
                    continue;
                }
            }
            body_hits.push(entry);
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
    ///   - 若主列表已存在同 (kind, content_hash) 的活跃条目，智能去重合并并置顶，不生脏副本。
    pub(crate) fn restore_trash_items(&mut self, ids: &[u64]) -> u32 {
        if ids.is_empty() {
            return 0;
        }
        let target: HashSet<u64> = ids.iter().copied().collect();
        let valid_groups: HashSet<String> = self.groups.iter().map(|g| g.id.clone()).collect();

        // 记录当前活跃条目的 (kind, content_hash) -> 条目 ID 映射（用于智能去重合并）
        let mut active_by_hash: HashMap<(u8, String), u64> = HashMap::new();
        for e in &self.entries {
            if !e.is_trashed() && !e.content_hash.is_empty() {
                active_by_hash
                    .entry((e.kind as u8, e.content_hash.clone()))
                    .or_insert(e.id);
            }
        }

        // 找出待还原回收站条目 ID，按原 updated_ms 升序处理，使最新项浮在最上面
        let mut candidate_ids: Vec<(u64, u64)> = self
            .entries
            .iter()
            .filter(|e| e.is_trashed() && target.contains(&e.id))
            .map(|e| (e.id, e.updated_ms))
            .collect();
        if candidate_ids.is_empty() {
            return 0;
        }
        candidate_ids.sort_by_key(|&(id, upd)| (upd, id));

        let mut restored_count = 0u32;
        let mut drop_duplicate_ids: HashSet<u64> = HashSet::new();
        let mut dropped_blob = false;

        for (cand_id, _) in candidate_ids {
            let Some(cand_pos) = self
                .entries
                .iter()
                .position(|e| e.id == cand_id && e.is_trashed())
            else {
                continue;
            };

            let next_ts = monotonic_now_ms(&self.entries, now_epoch_ms());
            let cand_kind = self.entries[cand_pos].kind as u8;
            let cand_hash = self.entries[cand_pos].content_hash.clone();

            let dup_active_id = if !cand_hash.is_empty() {
                active_by_hash.get(&(cand_kind, cand_hash.clone())).copied()
            } else {
                None
            };

            if let Some(active_id) = dup_active_id {
                if let Some(active_pos) = self
                    .entries
                    .iter()
                    .position(|e| e.id == active_id && !e.is_trashed())
                {
                    // 拷贝待合并属性，避免双可变借用
                    let cand = self.entries[cand_pos].clone();
                    let active = &mut self.entries[active_pos];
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
                        dropped_blob = true;
                    }
                    if active.rtf_rel_path.is_empty() && !cand.rtf_rel_path.is_empty() {
                        active.rtf_rel_path = cand.rtf_rel_path;
                    } else if !cand.rtf_rel_path.is_empty()
                        && cand.rtf_rel_path != active.rtf_rel_path
                    {
                        dropped_blob = true;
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
                        dropped_blob = true;
                    }
                    if active.source_group_key.is_empty() && !cand.source_group_key.is_empty() {
                        active.source_group_key = cand.source_group_key;
                    }
                    active.updated_ms = next_ts;
                    active.rebuild_derived_fields();

                    drop_duplicate_ids.insert(cand_id);
                    restored_count += 1;
                    continue;
                }
            }

            // 无重复冲突：直接原地复活并置顶
            let entry = &mut self.entries[cand_pos];
            entry.deleted_at_ms = 0;
            entry.updated_ms = next_ts;
            if !entry.group_id.is_empty() && !valid_groups.contains(&entry.group_id) {
                entry.group_id.clear();
            }
            entry.rebuild_derived_fields();
            if !cand_hash.is_empty() {
                active_by_hash.insert((cand_kind, cand_hash), cand_id);
            }
            restored_count += 1;
        }

        if !drop_duplicate_ids.is_empty() {
            self.entries.retain(|e| !drop_duplicate_ids.contains(&e.id));
        }

        if restored_count > 0 {
            sort_entries(&mut self.entries);
            let _ = self.persist();
            if dropped_blob {
                gc_unreferenced_blobs(&self.data_dir, &self.entries);
            }
        }
        restored_count
    }

    /// 一键还原回收站全部条目
    pub(crate) fn restore_all_trash(&mut self) -> u32 {
        let all_ids: Vec<u64> = self
            .entries
            .iter()
            .filter(|e| e.is_trashed())
            .map(|e| e.id)
            .collect();
        self.restore_trash_items(&all_ids)
    }

    /// 彻底删除指定的回收站条目（绝不误删活跃条目），并立即物理 GC 其孤儿 Blob
    pub(crate) fn purge_trash_items(&mut self, ids: &[u64]) -> u32 {
        if ids.is_empty() {
            return 0;
        }
        let target: HashSet<u64> = ids.iter().copied().collect();
        let before = self.entries.len();
        let mut removed_had_blob = false;
        self.entries.retain(|e| {
            if e.is_trashed() && target.contains(&e.id) {
                if entry_has_blob(e) {
                    removed_had_blob = true;
                }
                false
            } else {
                true
            }
        });
        let removed = before.saturating_sub(self.entries.len()) as u32;
        if removed > 0 {
            let _ = self.persist();
            if removed_had_blob || !self.initial_blob_gc_done {
                gc_unreferenced_blobs(&self.data_dir, &self.entries);
                self.initial_blob_gc_done = true;
            }
        }
        removed
    }

    /// 清空全部回收站条目并物理 GC 孤儿 Blob
    pub(crate) fn empty_trash(&mut self) -> u32 {
        let before = self.entries.len();
        let mut removed_had_blob = false;
        self.entries.retain(|e| {
            if e.is_trashed() {
                if entry_has_blob(e) {
                    removed_had_blob = true;
                }
                false
            } else {
                true
            }
        });
        let removed = before.saturating_sub(self.entries.len()) as u32;
        if removed > 0 {
            let _ = self.persist();
            if removed_had_blob || !self.initial_blob_gc_done {
                gc_unreferenced_blobs(&self.data_dir, &self.entries);
                self.initial_blob_gc_done = true;
            }
        }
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

            // 软删除图片条目
            assert!(store.delete_item(id_img));
            // 活跃列表与统计严格隔离回收站条目
            let active = store.query_json("", "all", "", 20, 0);
            assert!(active.contains("\"total\":1"), "active={}", active);
            assert!(active.contains("\"trashCount\":1"), "active={}", active);
            assert!(!active.contains("photo_safe.png"), "active={}", active);
            let stats = store.stats_json();
            assert!(stats.contains("\"totalCount\":1"), "stats={}", stats);
            assert!(stats.contains("\"pinnedCount\":0"), "stats={}", stats);
            assert!(stats.contains("\"trashCount\":1"), "stats={}", stats);
            assert!(store.list_groups_json().contains("\"count\":0"));
            // 导出快照绝不包含回收站条目
            let exported = store.export_filtered_json(true, true, true, true, 1024 * 1024, 10 * 1024 * 1024, 100);
            assert!(!exported.contains("hash_photo_safe"), "exported={}", exported);

            // 图片原文件及缩略图在回收站保留期间绝不被 GC 删掉
            assert!(img_png.exists(), "image blob must survive in trash");
            assert!(img_thumb.exists(), "thumb blob must survive in trash");
            store.flush_durable();
        }

        // 重启后回收站条目与元数据完整恢复，执行还原应 100% 无损恢复置顶/分组/备注/图片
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

            // 彻底删除后图片与缩略图立即物理清除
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

        // 软删后用户再次复制同样内容，主列表新增独立活跃条目，随后再加一条其他记录压在上面
        let id_new = store.add_item(0, "Shared Content", "", 0, 0, "", "Notepad.exe", 0, 50, 30, "", "");
        assert_ne!(id_new, id_old);
        let _id_other = store.add_item(0, "Other Entry", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");

        // 还原旧条目：不应产生重复副本，且智能合并备注与置顶态并浮顶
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
        // 构造一条已超 8 天的过期回收站快照直接落盘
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
        // 打开时自动按默认 7 天清理过期回收站条目并 GC 其图片
        let trash_after_open = store.query_trash_json("", 0, 20);
        assert!(trash_after_open.contains("\"total\":0"), "expired must be cleaned: {}", trash_after_open);
        assert!(!expired_png.exists(), "expired trash blob must be GCed");

        // 限制回收站上限为 2 条：依次软删 3 条，最旧那条 (evicted_png) 应自动淘汰并 GC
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

        // 正常 prune 超限淘汰绝不进入回收站，也不破坏已有回收站
        for i in 0..25 {
            store.add_item(0, &format!("rolling {}", i), "", 0, 0, "", "Code.exe", 0, 20, 30, "", "");
        }
        assert!(store.query_json("", "all", "", 50, 0).contains("\"total\":20"));
        assert!(store.query_trash_json("", 0, 20).contains("\"total\":2"));

        // 禁用回收站 (retention_days = 0) 立即清空已有回收站并退回物理删除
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

        // 模拟 Ctrl+Z 精准按批次还原
        assert_eq!(store.restore_trash_items(&ids), 2);
        assert!(store.query_json("", "all", "", 20, 0).contains("\"total\":3"));
        assert!(store.query_trash_json("", 0, 20).contains("\"total\":0"));

        // 再次清空 -> 全部还原 -> 清空回收站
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
