// ─────────────────────────────────────────────────────────────────────────────
// store.rs — 剪贴板内存索引、去重、收藏分组、批量操作、内联编辑与富文本 GC 引擎
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{
    base64_decode, base64_encode, compute_text_content_hash, detect_color_hex,
    extract_safe_image_ext_from_filename, fnv1a_128_hex, has_path_traversal_or_invalid_blob_name,
    now_epoch_ms, parse_json, push_json_str, sanitize_blob_filename, sanitize_group_name,
    sanitize_image_ext, ClipKind, ClipboardEntry, ClipboardGroup, MAX_GROUPS, MAX_TEXT_BYTES,
};
use crate::storage::{
    blobs_dir, gc_unreferenced_blobs, load_snapshot, save_snapshot_with_sync,
};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

static GLOBAL_DEDUP_ENABLED: AtomicBool = AtomicBool::new(true);
static ACTIVE_STORE_WEAK: OnceLock<Mutex<Weak<Mutex<StoreInner>>>> = OnceLock::new();

fn active_store_slot() -> &'static Mutex<Weak<Mutex<StoreInner>>> {
    ACTIVE_STORE_WEAK.get_or_init(|| Mutex::new(Weak::new()))
}

pub fn set_global_dedup_enabled(enabled: bool) {
    GLOBAL_DEDUP_ENABLED.store(enabled, Ordering::Release);
    if let Ok(guard) = active_store_slot().lock()
        && let Some(arc) = guard.upgrade()
            && let Ok(mut inner) = arc.lock() {
                inner.dedup_enabled = enabled;
            }
}

pub fn set_global_trash_policy(retention_days: u32, max_items: usize) {
    let (d, m) = crate::trash::store_global_trash_policy(retention_days, max_items);
    if let Ok(guard) = active_store_slot().lock()
        && let Some(arc) = guard.upgrade()
            && let Ok(mut inner) = arc.lock() {
                inner.set_trash_policy(d, m);
            }
}

pub fn touch_active_store_item(id: u64, now_ms: u64) -> bool {
    let upgraded = active_store_slot()
        .lock()
        .ok()
        .and_then(|weak| weak.upgrade());
    if let Some(arc) = upgraded
        && let Ok(mut inner) = arc.lock() {
            return inner.touch_item(id, now_ms);
        }
    false
}

pub(crate) struct StoreInner {
    pub(crate) data_dir: PathBuf,
    pub(crate) next_id: u64,
    pub(crate) next_group_id: u64,
    pub(crate) groups: Vec<ClipboardGroup>,
    pub(crate) entries: Vec<ClipboardEntry>,
    pub(crate) pending_durable_sync: bool,
    pub(crate) initial_blob_gc_done: bool,
    pub(crate) dedup_enabled: bool,
    pub(crate) trash_retention_days: u32,
    pub(crate) trash_max_items: usize,
}

pub struct ClipboardStore {
    inner: Arc<Mutex<StoreInner>>,
}

impl ClipboardStore {
    pub fn open(data_dir: PathBuf) -> Self {
        let dedup_enabled = GLOBAL_DEDUP_ENABLED.load(Ordering::Acquire);
        let store = Self::open_with_dedup(data_dir, dedup_enabled);
        if let Ok(mut slot) = active_store_slot().lock() {
            *slot = Arc::downgrade(&store.inner);
        }
        store
    }

    pub fn open_with_dedup(data_dir: PathBuf, dedup_enabled: bool) -> Self {
        let _ = fs::create_dir_all(blobs_dir(&data_dir));
        let loaded = load_snapshot(&data_dir);
        let (trash_retention_days, trash_max_items) = crate::trash::global_trash_policy();
        let mut inner = StoreInner {
            data_dir,
            next_id: loaded.next_id,
            next_group_id: loaded.next_group_id,
            groups: loaded.groups,
            entries: loaded.entries,
            pending_durable_sync: false,
            initial_blob_gc_done: false,
            dedup_enabled,
            trash_retention_days,
            trash_max_items,
        };
        inner.migrate_and_dedup_on_open();
        Self {
            inner: Arc::new(Mutex::new(inner)),
        }
    }

    pub fn set_dedup_enabled(&mut self, enabled: bool) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.dedup_enabled = enabled;
        }
    }

    pub fn dedup_enabled(&self) -> bool {
        self.inner
            .lock()
            .map(|inner| inner.dedup_enabled)
            .unwrap_or(true)
    }

    pub fn touch_item(&mut self, id: u64, now_ms: u64) -> bool {
        self.inner
            .lock()
            .map(|mut inner| inner.touch_item(id, now_ms))
            .unwrap_or(false)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_item(
        &mut self,
        raw_kind: u8,
        raw_text: &str,
        raw_image_file: &str,
        image_width: u32,
        image_height: u32,
        raw_hash: &str,
        source_app: &str,
        byte_size: u64,
        max_items: u32,
        max_days: u32,
        raw_html_file: &str,
        raw_rtf_file: &str,
    ) -> u64 {
        self.add_item_with_group(
            raw_kind,
            raw_text,
            raw_image_file,
            image_width,
            image_height,
            raw_hash,
            source_app,
            byte_size,
            max_items,
            max_days,
            raw_html_file,
            raw_rtf_file,
            "",
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_item_with_group(
        &mut self,
        raw_kind: u8,
        raw_text: &str,
        raw_image_file: &str,
        image_width: u32,
        image_height: u32,
        raw_hash: &str,
        source_app: &str,
        byte_size: u64,
        max_items: u32,
        max_days: u32,
        raw_html_file: &str,
        raw_rtf_file: &str,
        source_group_key: &str,
        replace_same_group: bool,
    ) -> u64 {
        self.inner
            .lock()
            .map(|mut inner| {
                inner.add_item_with_group(
                    raw_kind,
                    raw_text,
                    raw_image_file,
                    image_width,
                    image_height,
                    raw_hash,
                    source_app,
                    byte_size,
                    max_items,
                    max_days,
                    raw_html_file,
                    raw_rtf_file,
                    source_group_key,
                    replace_same_group,
                )
            })
            .unwrap_or(0)
    }

    pub fn collect_image_files_for_delete_json(
        &self,
        ids: &[u64],
        skip_pinned: bool,
        from_trash: bool,
    ) -> String {
        self.inner
            .lock()
            .map(|inner| inner.collect_image_files_for_delete_json(ids, skip_pinned, from_trash))
            .unwrap_or_else(|_| "[]".to_string())
    }

    pub fn collect_image_files_for_clear_json(&self, keep_pinned: bool) -> String {
        self.inner
            .lock()
            .map(|inner| inner.collect_image_files_for_clear_json(keep_pinned))
            .unwrap_or_else(|_| "[]".to_string())
    }

    pub fn query_json(
        &self,
        query: &str,
        filter_kind: &str,
        group_id: &str,
        limit: usize,
        offset: usize,
    ) -> String {
        self.query_json_with_options(query, filter_kind, group_id, limit, offset, false)
    }

    pub fn query_json_with_options(
        &self,
        query: &str,
        filter_kind: &str,
        group_id: &str,
        limit: usize,
        offset: usize,
        exclude_pinned: bool,
    ) -> String {
        self.inner
            .lock()
            .map(|inner| {
                inner.query_json_with_options(
                    query,
                    filter_kind,
                    group_id,
                    limit,
                    offset,
                    exclude_pinned,
                )
            })
            .unwrap_or_else(|_| {
                "{\"total\":0,\"matched\":0,\"pinnedCount\":0,\"hiddenPinnedCount\":0,\"trashCount\":0,\"items\":[]}"
                    .to_string()
            })
    }

    pub fn get_item_json(&self, id: u64) -> Option<String> {
        self.inner.lock().ok()?.get_item_json(id)
    }

    pub fn toggle_pin(&mut self, id: u64) -> Option<bool> {
        self.inner.lock().ok()?.toggle_pin(id)
    }

    pub fn move_pinned_item(&mut self, id: u64, action: i32, visible_pinned_ids: &[u64]) -> bool {
        self.inner
            .lock()
            .map(|mut inner| inner.move_pinned_item(id, action, visible_pinned_ids))
            .unwrap_or(false)
    }

    pub fn reorder_pinned_item(&mut self, drag_id: u64, target_id: u64, insert_after: bool) -> bool {
        self.inner
            .lock()
            .map(|mut inner| inner.reorder_pinned_item(drag_id, target_id, insert_after))
            .unwrap_or(false)
    }

    pub fn delete_item(&mut self, id: u64) -> bool {
        self.inner
            .lock()
            .map(|mut inner| inner.soft_or_hard_delete_item(id).0)
            .unwrap_or(false)
    }

    pub fn delete_item_returning_trashed_ids(&mut self, id: u64) -> (bool, Vec<u64>) {
        self.inner
            .lock()
            .map(|mut inner| inner.soft_or_hard_delete_item(id))
            .unwrap_or((false, Vec::new()))
    }

    pub fn delete_items_batch(&mut self, ids: &[u64], skip_pinned: bool) -> u32 {
        self.inner
            .lock()
            .map(|mut inner| inner.soft_or_hard_delete_items_batch(ids, skip_pinned).0)
            .unwrap_or(0)
    }

    pub fn delete_items_batch_with_ids_json(&mut self, ids: &[u64], skip_pinned: bool) -> String {
        self.inner
            .lock()
            .map(|mut inner| {
                let (removed, trashed) = inner.soft_or_hard_delete_items_batch(ids, skip_pinned);
                crate::trash::format_ids_action_json(removed, &trashed)
            })
            .unwrap_or_else(|_| "{\"removed\":0,\"trashedIds\":[]}".to_string())
    }

    pub fn update_item_text(&mut self, id: u64, raw_text: &str) -> bool {
        self.inner.lock().map(|mut inner| inner.update_item_text(id, raw_text)).unwrap_or(false)
    }

    pub fn set_item_note(&mut self, id: u64, raw_note: &str) -> bool {
        self.inner.lock().map(|mut inner| inner.set_item_note(id, raw_note)).unwrap_or(false)
    }

    pub fn set_note_by_content_hash(&mut self, content_hash: &str, raw_note: &str) -> u32 {
        self.inner.lock().map(|mut inner| inner.set_note_by_content_hash(content_hash, raw_note)).unwrap_or(0)
    }

    pub fn list_groups_json(&self) -> String {
        self.inner
            .lock()
            .map(|inner| inner.list_groups_json())
            .unwrap_or_else(|_| "{\"groups\":[]}".to_string())
    }

    pub fn create_group(&mut self, raw_name: &str) -> Option<String> {
        self.inner.lock().ok()?.create_group(raw_name)
    }

    pub fn rename_group(&mut self, group_id: &str, raw_new_name: &str) -> bool {
        self.inner
            .lock()
            .map(|mut inner| inner.rename_group(group_id, raw_new_name))
            .unwrap_or(false)
    }

    pub fn delete_group(&mut self, group_id: &str) -> bool {
        self.inner
            .lock()
            .map(|mut inner| inner.delete_group(group_id))
            .unwrap_or(false)
    }

    pub fn set_items_group(&mut self, ids: &[u64], group_id: &str) -> u32 {
        self.inner
            .lock()
            .map(|mut inner| inner.set_items_group(ids, group_id))
            .unwrap_or(0)
    }

    pub fn clear_history(&mut self, keep_pinned: bool) -> u32 {
        self.inner
            .lock()
            .map(|mut inner| inner.soft_or_hard_clear_history(keep_pinned).0)
            .unwrap_or(0)
    }

    pub fn clear_history_with_ids_json(&mut self, keep_pinned: bool) -> String {
        self.inner
            .lock()
            .map(|mut inner| {
                let (removed, trashed) = inner.soft_or_hard_clear_history(keep_pinned);
                crate::trash::format_ids_action_json(removed, &trashed)
            })
            .unwrap_or_else(|_| "{\"removed\":0,\"trashedIds\":[]}".to_string())
    }

    pub fn set_trash_policy(&mut self, retention_days: u32, max_items: usize) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.set_trash_policy(retention_days, max_items);
        }
    }

    pub fn query_trash_json(&mut self, query: &str, offset: usize, limit: usize) -> String {
        self.inner
            .lock()
            .map(|mut inner| inner.query_trash_json(query, offset, limit))
            .unwrap_or_else(|_| {
                let (d, m) = crate::trash::global_trash_policy();
                crate::trash::empty_trash_query_json(d, m)
            })
    }

    pub fn restore_trash_items(&mut self, ids: &[u64]) -> u32 {
        self.inner
            .lock()
            .map(|mut inner| inner.restore_trash_items(ids))
            .unwrap_or(0)
    }

    pub fn restore_all_trash(&mut self) -> u32 {
        self.inner
            .lock()
            .map(|mut inner| inner.restore_all_trash())
            .unwrap_or(0)
    }

    pub fn purge_trash_items(&mut self, ids: &[u64]) -> u32 {
        self.inner
            .lock()
            .map(|mut inner| inner.purge_trash_items(ids))
            .unwrap_or(0)
    }

    pub fn empty_trash(&mut self) -> u32 {
        self.inner
            .lock()
            .map(|mut inner| inner.empty_trash())
            .unwrap_or(0)
    }

    pub fn prune(&mut self, max_items: u32, max_days: u32) -> u32 {
        self.inner
            .lock()
            .map(|mut inner| inner.prune(max_items, max_days))
            .unwrap_or(0)
    }

    pub fn stats_json(&self) -> String {
        self.inner
            .lock()
            .map(|inner| inner.stats_json())
            .unwrap_or_else(|_| {
                "{\"totalCount\":0,\"pinnedCount\":0,\"trashCount\":0,\"trashRetentionDays\":7,\"groupCount\":0,\"textCount\":0,\"imageCount\":0,\"filesCount\":0,\"colorCount\":0,\"contentBytes\":0,\"diskBytes\":0,\"dataDir\":\"\"}".to_string()
            })
    }

    pub fn flush_durable(&mut self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.flush_durable();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn export_filtered_json(
        &self,
        include_text: bool,
        include_color: bool,
        include_image: bool,
        include_file: bool,
        max_image_bytes: usize,
        max_total_image_bytes: usize,
        max_items: usize,
    ) -> String {
        self.inner
            .lock()
            .map(|inner| {
                inner.export_filtered_json(
                    include_text,
                    include_color,
                    include_image,
                    include_file,
                    max_image_bytes,
                    max_total_image_bytes,
                    max_items,
                )
            })
            .unwrap_or_else(|_| {
                "{\"version\":1,\"groups\":[],\"counts\":{\"text\":0,\"color\":0,\"image\":0,\"file\":0,\"skippedImages\":0},\"entries\":[]}".to_string()
            })
    }

    pub fn import_filtered_json(
        &mut self,
        payload_json: &str,
        include_text: bool,
        include_color: bool,
        include_image: bool,
        include_file: bool,
    ) -> Result<usize, String> {
        let mut inner = self
            .inner
            .lock()
            .map_err(|_| "clipboard_store_lock_poisoned".to_string())?;
        inner.import_filtered_json(
            payload_json,
            include_text,
            include_color,
            include_image,
            include_file,
        )
    }

    #[cfg(test)]
    fn is_pending_durable_sync(&self) -> bool {
        self.inner
            .lock()
            .map(|inner| inner.pending_durable_sync)
            .unwrap_or(false)
    }
}

impl StoreInner {
    /// 启动加载历史快照时，按归一化文本指纹执行一次幂等去重合并：
    /// 保留置顶态与收藏分组、累加复制次数、保留最大 updated_ms，并清理被淘汰的孤儿富文本 blob。
    fn migrate_and_dedup_on_open(&mut self) {
        if self.entries.is_empty() {
            return;
        }

        // 先按最新更新倒序排列，确保每组重复记录的首条为最新内容主条目
        self.entries.sort_by(|a, b| {
            b.updated_ms
                .cmp(&a.updated_ms)
                .then_with(|| b.id.cmp(&a.id))
        });

        let original = std::mem::take(&mut self.entries);
        let mut deduped: Vec<ClipboardEntry> = Vec::with_capacity(original.len());
        let mut seen: HashMap<(u8, String), usize> = HashMap::with_capacity(original.len());
        let mut changed = false;
        let mut dropped_blob = false;

        for mut entry in original {
            if matches!(entry.kind, ClipKind::Text | ClipKind::Color | ClipKind::Files) {
                let normalized_hash = compute_text_content_hash(entry.kind, &entry.text);
                if entry.content_hash != normalized_hash {
                    entry.content_hash = normalized_hash;
                    changed = true;
                }
            }

            if entry.is_trashed() {
                deduped.push(entry);
                continue;
            }

            if self.dedup_enabled && !entry.content_hash.is_empty() {
                let key = (entry.kind as u8, entry.content_hash.clone());
                if let Some(&master_idx) = seen.get(&key) {
                    changed = true;
                    let master = &mut deduped[master_idx];
                    if entry.pinned {
                        master.pinned = true;
                        master.pin_order = master.pin_order.max(entry.pin_order);
                    }
                    if master.group_id.is_empty() && !entry.group_id.is_empty() {
                        master.group_id = entry.group_id;
                    }
                    master.copy_count = master
                        .copy_count
                        .max(1)
                        .saturating_add(entry.copy_count.max(1));
                    if entry.created_ms > 0
                        && (master.created_ms == 0 || entry.created_ms < master.created_ms)
                    {
                        master.created_ms = entry.created_ms;
                    }
                    if entry.updated_ms > master.updated_ms {
                        master.updated_ms = entry.updated_ms;
                    }
                    if master.source_app.is_empty() && !entry.source_app.is_empty() {
                        master.source_app = entry.source_app;
                    }
                    if master.color_hex.is_empty() && !entry.color_hex.is_empty() {
                        master.color_hex = entry.color_hex;
                    }
                    if master.html_rel_path.is_empty() {
                        master.html_rel_path = entry.html_rel_path;
                    } else if !entry.html_rel_path.is_empty()
                        && entry.html_rel_path != master.html_rel_path
                    {
                        dropped_blob = true;
                    }
                    if master.rtf_rel_path.is_empty() {
                        master.rtf_rel_path = entry.rtf_rel_path;
                    } else if !entry.rtf_rel_path.is_empty()
                        && entry.rtf_rel_path != master.rtf_rel_path
                    {
                        dropped_blob = true;
                    }
                    if master.image_rel_path.is_empty() {
                        master.image_rel_path = entry.image_rel_path;
                        if entry.image_width > 0 {
                            master.image_width = entry.image_width;
                        }
                        if entry.image_height > 0 {
                            master.image_height = entry.image_height;
                        }
                    } else if !entry.image_rel_path.is_empty()
                        && entry.image_rel_path != master.image_rel_path
                    {
                        dropped_blob = true;
                    }
                    if master.source_group_key.is_empty() && !entry.source_group_key.is_empty() {
                        master.source_group_key = entry.source_group_key;
                    }
                    master.rebuild_derived_fields();
                    continue;
                }
                seen.insert(key, deduped.len());
            }

            deduped.push(entry);
        }

        self.entries = deduped;
        let (purged_trash, trash_had_blob) = self.enforce_trash_limits(now_epoch_ms() as i64);
        if purged_trash > 0 {
            changed = true;
            if trash_had_blob {
                dropped_blob = true;
            }
        }
        sort_entries(&mut self.entries);

        if changed {
            let _ = self.persist();
            if dropped_blob {
                gc_unreferenced_blobs(&self.data_dir, &self.entries);
                self.initial_blob_gc_done = true;
            }
        }
    }

    fn touch_item(&mut self, id: u64, now_ms: u64) -> bool {
        let Some(pos) = self.entries.iter().position(|e| e.id == id && !e.is_trashed()) else {
            return false;
        };
        let target_ms = if now_ms > 0 {
            now_ms
        } else {
            monotonic_now_ms(&self.entries, now_epoch_ms())
        };
        self.entries[pos].updated_ms = target_ms;
        sort_entries(&mut self.entries);
        let _ = self.persist();
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn add_item_with_group(
        &mut self,
        raw_kind: u8,
        raw_text: &str,
        raw_image_file: &str,
        image_width: u32,
        image_height: u32,
        raw_hash: &str,
        source_app: &str,
        byte_size: u64,
        max_items: u32,
        max_days: u32,
        raw_html_file: &str,
        raw_rtf_file: &str,
        raw_source_group_key: &str,
        replace_same_group: bool,
    ) -> u64 {
        let mut kind = ClipKind::from_u8(raw_kind);
        let mut text = if raw_text.len() > MAX_TEXT_BYTES {
            truncate_utf8_bytes(raw_text, MAX_TEXT_BYTES)
        } else {
            raw_text.to_string()
        };
        let image_rel_path = sanitize_blob_filename(raw_image_file);
        let html_rel_path = sanitize_blob_filename(raw_html_file);
        let rtf_rel_path = sanitize_blob_filename(raw_rtf_file);
        let source_group_key = {
            let trimmed = raw_source_group_key.trim();
            if kind == ClipKind::Image && !trimmed.is_empty() && trimmed.len() <= 128 {
                trimmed.to_ascii_lowercase()
            } else {
                String::new()
            }
        };

        let mut color_hex = String::new();
        if kind == ClipKind::Text {
            if let Some(hex) = detect_color_hex(&text) {
                kind = ClipKind::Color;
                color_hex = hex;
            }
        } else if kind == ClipKind::Color {
            color_hex = detect_color_hex(&text).unwrap_or_else(|| text.trim().to_string());
        }

        if kind != ClipKind::Image && text.trim().is_empty() {
            return 0;
        }
        if kind == ClipKind::Image && image_rel_path.is_empty() {
            return 0;
        }

        // Text / Color / Files 强制按换行归一化后的纯内容计算指纹，彻底排除 HTML/RTF 路径差异导致的重复漏判
        let content_hash = if kind == ClipKind::Image {
            if !raw_hash.trim().is_empty() {
                raw_hash.trim().to_ascii_lowercase()
            } else {
                let mut key_bytes = Vec::with_capacity(image_rel_path.len() + 2);
                key_bytes.push(kind as u8);
                key_bytes.extend_from_slice(image_rel_path.as_bytes());
                fnv1a_128_hex(&key_bytes)
            }
        } else {
            compute_text_content_hash(kind, &text)
        };

        let effective_bytes = if byte_size > 0 {
            byte_size
        } else {
            text.len() as u64
        };
        let now = monotonic_now_ms(&self.entries, now_epoch_ms());

        // 去重浮顶（第 1 层：全历史归一化内容指纹；第 2 层：短时间窗 650ms 上游清洗二段写回就地合并）
        if self.dedup_enabled {
            let matched_idx = self
                .entries
                .iter()
                .position(|e| {
                    !e.is_trashed()
                        && e.kind == kind
                        && !e.content_hash.is_empty()
                        && e.content_hash == content_hash
                })
                .or_else(|| {
                    if kind != ClipKind::Text {
                        return None;
                    }
                    let (idx, latest) = self
                        .entries
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| !e.is_trashed() && !e.pinned && e.kind == ClipKind::Text)
                        .max_by_key(|(_, e)| (e.updated_ms, e.id))?;
                    crate::dedup::should_coalesce_rapid_text_rewrite(
                        &latest.text,
                        &latest.source_app,
                        latest.updated_ms,
                        latest.pinned,
                        &text,
                        source_app,
                        now,
                    )
                    .then_some(idx)
                });
            if let Some(idx) = matched_idx {
                let existing = &mut self.entries[idx];
                let mut replaced_blob = false;
                existing.updated_ms = now;
                existing.copy_count = existing.copy_count.saturating_add(1);
                if kind != ClipKind::Image {
                    existing.text = text;
                    existing.content_hash = content_hash;
                    existing.byte_size = effective_bytes;
                    if !color_hex.is_empty() {
                        existing.color_hex = color_hex;
                    }
                } else if !source_group_key.is_empty() && existing.source_group_key.is_empty() {
                    existing.source_group_key = source_group_key.clone();
                }
                if !source_app.is_empty() {
                    existing.source_app = source_app.to_string();
                }
                if !image_rel_path.is_empty() {
                    if !existing.image_rel_path.is_empty()
                        && existing.image_rel_path != image_rel_path
                    {
                        replaced_blob = true;
                    }
                    existing.image_rel_path = image_rel_path;
                }
                if !html_rel_path.is_empty() {
                    if !existing.html_rel_path.is_empty()
                        && existing.html_rel_path != html_rel_path
                    {
                        replaced_blob = true;
                    }
                    existing.html_rel_path = html_rel_path;
                }
                if !rtf_rel_path.is_empty() {
                    if !existing.rtf_rel_path.is_empty() && existing.rtf_rel_path != rtf_rel_path {
                        replaced_blob = true;
                    }
                    existing.rtf_rel_path = rtf_rel_path;
                }
                if image_width > 0 {
                    existing.image_width = image_width;
                }
                if image_height > 0 {
                    existing.image_height = image_height;
                }
                existing.rebuild_derived_fields();
                let id = existing.id;
                if kind == ClipKind::Image && replace_same_group && !source_group_key.is_empty() {
                    let before_len = self.entries.len();
                    self.entries.retain(|e| {
                        let drop_old = !e.is_trashed()
                            && e.kind == ClipKind::Image
                            && e.id != id
                            && !e.pinned
                            && e.source_group_key == source_group_key;
                        if drop_old && entry_has_blob(e) {
                            replaced_blob = true;
                        }
                        !drop_old
                    });
                    let _ = before_len;
                }
                sort_entries(&mut self.entries);
                let _ = self.persist();
                if replaced_blob {
                    gc_unreferenced_blobs(&self.data_dir, &self.entries);
                }
                return id;
            }
        }

        // 同底图原位覆盖策略（replace_base）：查找活跃同 source_group_key 最新图片条目并原地更新，
        // 完整保留备注/分组/置顶状态，并清除其他同组未置顶旧重复条目，GC 自动回收旧图与缩略图。
        if kind == ClipKind::Image && replace_same_group && !source_group_key.is_empty() {
            let master_idx = self
                .entries
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    !e.is_trashed()
                        && e.kind == ClipKind::Image
                        && !e.source_group_key.is_empty()
                        && e.source_group_key == source_group_key
                })
                .max_by_key(|(_, e)| (e.updated_ms, e.id))
                .map(|(idx, _)| idx);

            if let Some(idx) = master_idx {
                let mut replaced_blob = false;
                let master_id = {
                    let master = &mut self.entries[idx];
                    if !master.image_rel_path.is_empty() && master.image_rel_path != image_rel_path {
                        replaced_blob = true;
                    }
                    master.image_rel_path = image_rel_path;
                    master.image_width = image_width;
                    master.image_height = image_height;
                    master.byte_size = effective_bytes;
                    master.content_hash = content_hash;
                    master.updated_ms = now;
                    master.copy_count = master.copy_count.saturating_add(1);
                    master.text = if text.is_empty() {
                        format!("Image {}x{}", image_width, image_height)
                    } else {
                        text
                    };
                    if !source_app.is_empty() {
                        master.source_app = source_app.to_string();
                    }
                    master.source_group_key = source_group_key.clone();
                    master.rebuild_derived_fields();
                    master.id
                };

                self.entries.retain(|e| {
                    let drop_old = !e.is_trashed()
                        && e.kind == ClipKind::Image
                        && e.id != master_id
                        && !e.pinned
                        && e.source_group_key == source_group_key;
                    if drop_old && entry_has_blob(e) {
                        replaced_blob = true;
                    }
                    !drop_old
                });

                sort_entries(&mut self.entries);
                let _ = self.persist();
                if replaced_blob {
                    gc_unreferenced_blobs(&self.data_dir, &self.entries);
                }
                return master_id;
            }
        }

        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);

        if kind == ClipKind::Image && text.is_empty() {
            text = format!("Image {}x{}", image_width, image_height);
        }

        let mut entry = ClipboardEntry {
            id,
            kind,
            text,
            preview: String::new(),
            image_rel_path,
            image_width,
            image_height,
            content_hash,
            source_app: source_app.to_string(),
            color_hex,
            byte_size: effective_bytes,
            created_ms: now,
            updated_ms: now,
            pinned: false,
            pin_order: 0,
            copy_count: 1,
            group_id: String::new(),
            html_rel_path,
            rtf_rel_path,
            note: String::new(),
            deleted_at_ms: 0,
            source_group_key,
            search_blob_lower: String::new(),
        };
        entry.rebuild_derived_fields();
        self.entries.push(entry);
        sort_entries(&mut self.entries);

        self.apply_retention(max_items, max_days, now);
        let _ = self.persist();
        id
    }

    fn collect_image_files_for_delete_json(
        &self,
        ids: &[u64],
        skip_pinned: bool,
        from_trash: bool,
    ) -> String {
        let target: HashSet<u64> = ids.iter().copied().collect();
        let mut to_remove_ids: HashSet<u64> = HashSet::new();
        let mut candidates: Vec<String> = Vec::new();
        let mut seen_names: HashSet<String> = HashSet::new();

        for e in &self.entries {
            let matched = if from_trash {
                e.is_trashed() && (target.is_empty() || target.contains(&e.id))
            } else {
                !e.is_trashed() && target.contains(&e.id) && !(skip_pinned && e.pinned)
            };
            if matched {
                to_remove_ids.insert(e.id);
                if e.kind == ClipKind::Image && !e.image_rel_path.is_empty() {
                    let key = e.image_rel_path.to_ascii_lowercase();
                    if seen_names.insert(key) {
                        candidates.push(e.image_rel_path.clone());
                    }
                }
            }
        }

        if candidates.is_empty() {
            return "[]".to_string();
        }

        // 若同一图像文件仍被本次未被删除的其他活跃条目引用，绝不误删其关联 Sidecar
        let mut still_active: HashSet<String> = HashSet::new();
        for e in &self.entries {
            if !e.is_trashed()
                && !to_remove_ids.contains(&e.id)
                && e.kind == ClipKind::Image
                && !e.image_rel_path.is_empty()
            {
                still_active.insert(e.image_rel_path.to_ascii_lowercase());
            }
        }

        let mut out = String::from("[");
        let mut first = true;
        for rel in candidates {
            if still_active.contains(&rel.to_ascii_lowercase()) {
                continue;
            }
            if !first {
                out.push(',');
            }
            first = false;
            push_json_str(&rel, &mut out);
        }
        out.push(']');
        out
    }

    fn collect_image_files_for_clear_json(&self, keep_pinned: bool) -> String {
        let mut candidates: Vec<String> = Vec::new();
        let mut seen_names: HashSet<String> = HashSet::new();
        let mut kept_active: HashSet<String> = HashSet::new();

        for e in &self.entries {
            if e.is_trashed() || e.kind != ClipKind::Image || e.image_rel_path.is_empty() {
                continue;
            }
            if keep_pinned && e.pinned {
                kept_active.insert(e.image_rel_path.to_ascii_lowercase());
            } else if seen_names.insert(e.image_rel_path.to_ascii_lowercase()) {
                candidates.push(e.image_rel_path.clone());
            }
        }

        let mut out = String::from("[");
        let mut first = true;
        for rel in candidates {
            if kept_active.contains(&rel.to_ascii_lowercase()) {
                continue;
            }
            if !first {
                out.push(',');
            }
            first = false;
            push_json_str(&rel, &mut out);
        }
        out.push(']');
        out
    }

    fn query_json_with_options(
        &self,
        query: &str,
        filter_kind: &str,
        group_id: &str,
        limit: usize,
        offset: usize,
        exclude_pinned: bool,
    ) -> String {
        let terms: Vec<String> = query
            .split_whitespace()
            .map(|s| s.to_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let kind_filter = filter_kind.trim().to_ascii_lowercase();
        let group_filter = group_id.trim();
        let cap = if limit == 0 { 100 } else { limit.min(5000) };
        let should_exclude_pinned = exclude_pinned && kind_filter != "pinned";

        let mut active_total = 0usize;
        let mut total_matched = 0usize;
        let mut total_pinned = 0usize;
        let mut hidden_pinned = 0usize;
        let mut note_hits: Vec<&ClipboardEntry> = Vec::new();
        let mut body_hits: Vec<&ClipboardEntry> = Vec::new();
        for entry in &self.entries {
            if entry.is_trashed() { continue; }
            active_total += 1;
            if entry.pinned { total_pinned += 1; }
            if !matches_kind_filter(entry, &kind_filter) { continue; }
            if !group_filter.is_empty() && entry.group_id != group_filter { continue; }
            if !terms.is_empty() && !terms.iter().all(|term| entry.search_blob_lower.contains(term.as_str())) { continue; }
            if should_exclude_pinned && entry.pinned { hidden_pinned += 1; continue; }
            if !terms.is_empty() && !entry.note.is_empty() {
                let nl = entry.note.to_lowercase();
                if terms.iter().all(|t| nl.contains(t.as_str())) { note_hits.push(entry); total_matched += 1; continue; }
            }
            body_hits.push(entry);
            total_matched += 1;
        }
        let matched: Vec<&ClipboardEntry> = note_hits.into_iter().chain(body_hits).skip(offset).take(cap).collect();
        let trash_count = self.count_live_trash(now_epoch_ms() as i64);

        let mut out = String::with_capacity(matched.len().saturating_mul(288) + 160);
        out.push_str("{\"total\":");
        out.push_str(&active_total.to_string());
        out.push_str(",\"matched\":");
        out.push_str(&total_matched.to_string());
        out.push_str(",\"pinnedCount\":");
        out.push_str(&total_pinned.to_string());
        out.push_str(",\"hiddenPinnedCount\":");
        out.push_str(&hidden_pinned.to_string());
        out.push_str(",\"trashCount\":");
        out.push_str(&trash_count.to_string());
        out.push_str(",\"items\":[");
        for (idx, item) in matched.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            append_list_item_json(item, &mut out);
        }
        out.push_str("]}");
        out
    }

    pub fn get_item_json(&self, id: u64) -> Option<String> {
        self.entries
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.to_json(true))
    }

    pub fn toggle_pin(&mut self, id: u64) -> Option<bool> {
        let pos = self.entries.iter().position(|e| e.id == id && !e.is_trashed())?;
        let next_pinned = !self.entries[pos].pinned;
        if next_pinned {
            let next_order = crate::pin_order::next_top_pin_order(&self.entries);
            self.entries[pos].pinned = true;
            self.entries[pos].pin_order = next_order;
        } else {
            self.entries[pos].pinned = false;
            self.entries[pos].pin_order = 0;
        }
        sort_entries(&mut self.entries);
        let _ = self.persist();
        Some(next_pinned)
    }

    fn set_item_note(&mut self, id: u64, raw_note: &str) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id && !e.is_trashed()) else { return false; };
        let norm = crate::model::normalize_note(raw_note);
        if entry.note == norm { return true; }
        entry.note = norm;
        entry.rebuild_derived_fields();
        let _ = self.persist();
        true
    }

    fn set_note_by_content_hash(&mut self, content_hash: &str, raw_note: &str) -> u32 {
        let key = content_hash.trim();
        if key.is_empty() { return 0; }
        let norm = crate::model::normalize_note(raw_note);
        let mut updated = 0u32;
        for entry in &mut self.entries {
            if !entry.is_trashed() && entry.content_hash.eq_ignore_ascii_case(key) && entry.note != norm {
                entry.note = norm.clone();
                entry.rebuild_derived_fields();
                updated += 1;
            }
        }
        if updated > 0 { let _ = self.persist(); }
        updated
    }

    fn update_item_text(&mut self, id: u64, raw_text: &str) -> bool {
        let text = if raw_text.len() > MAX_TEXT_BYTES {
            truncate_utf8_bytes(raw_text, MAX_TEXT_BYTES)
        } else {
            raw_text.to_string()
        };
        if text.trim().is_empty() {
            return false;
        }

        let Some(target_idx) = self.entries.iter().position(|e| e.id == id && !e.is_trashed()) else {
            return false;
        };
        if self.entries[target_idx].kind == ClipKind::Image
            || self.entries[target_idx].kind == ClipKind::Files
        {
            return false;
        }

        let (new_kind, new_color_hex) = if let Some(hex) = detect_color_hex(&text) {
            (ClipKind::Color, hex)
        } else {
            (ClipKind::Text, String::new())
        };
        let new_hash = compute_text_content_hash(new_kind, &text);
        let now = monotonic_now_ms(&self.entries, now_epoch_ms());

        let mut had_rich_blob = false;
        {
            let entry = &mut self.entries[target_idx];
            entry.kind = new_kind;
            entry.color_hex = new_color_hex;
            if !entry.html_rel_path.is_empty() || !entry.rtf_rel_path.is_empty() {
                had_rich_blob = true;
                entry.html_rel_path.clear();
                entry.rtf_rel_path.clear();
            }
            entry.content_hash = new_hash.clone();
            entry.byte_size = text.len() as u64;
            entry.text = text;
            entry.updated_ms = now;
            entry.rebuild_derived_fields();
        }

        // 若开启去重且编辑后内容与已有条目冲突，安全合重：保留置顶态、分组、累计复制次数并清理孤儿 blob
        if self.dedup_enabled {
            let mut merged_pinned = false;
            let mut merged_pin_order = 0i64;
            let mut merged_group = String::new();
            let mut merged_copy_add = 0u32;
            let mut merged_min_created = u64::MAX;
            let mut conflict_ids: HashSet<u64> = HashSet::new();

            for other in &self.entries {
                if !other.is_trashed() && other.id != id && other.kind == new_kind && other.content_hash == new_hash {
                    conflict_ids.insert(other.id);
                    if other.pinned {
                        merged_pinned = true;
                        merged_pin_order = merged_pin_order.max(other.pin_order);
                    }
                    if merged_group.is_empty() && !other.group_id.is_empty() {
                        merged_group = other.group_id.clone();
                    }
                    merged_copy_add = merged_copy_add.saturating_add(other.copy_count.max(1));
                    if other.created_ms > 0 && other.created_ms < merged_min_created {
                        merged_min_created = other.created_ms;
                    }
                    if entry_has_blob(other) {
                        had_rich_blob = true;
                    }
                }
            }

            if !conflict_ids.is_empty() {
                self.entries.retain(|e| !conflict_ids.contains(&e.id));
                if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
                    if merged_pinned {
                        entry.pinned = true;
                        entry.pin_order = entry.pin_order.max(merged_pin_order);
                    }
                    if entry.group_id.is_empty() && !merged_group.is_empty() {
                        entry.group_id = merged_group;
                    }
                    entry.copy_count = entry.copy_count.saturating_add(merged_copy_add);
                    if merged_min_created < u64::MAX
                        && (entry.created_ms == 0 || merged_min_created < entry.created_ms)
                    {
                        entry.created_ms = merged_min_created;
                    }
                    entry.rebuild_derived_fields();
                }
            }
        }

        sort_entries(&mut self.entries);
        let _ = self.persist();
        if had_rich_blob {
            gc_unreferenced_blobs(&self.data_dir, &self.entries);
        }
        true
    }

    pub fn list_groups_json(&self) -> String {
        let mut out = String::with_capacity(self.groups.len().saturating_mul(96) + 32);
        out.push_str("{\"groups\":[");
        for (idx, g) in self.groups.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            let count = self.entries.iter().filter(|e| !e.is_trashed() && e.group_id == g.id).count();
            out.push_str(&g.to_json(count));
        }
        out.push_str("]}");
        out
    }

    pub fn create_group(&mut self, raw_name: &str) -> Option<String> {
        if self.groups.len() >= MAX_GROUPS {
            return None;
        }
        let name = sanitize_group_name(raw_name);
        if name.is_empty() {
            return None;
        }
        if self
            .groups
            .iter()
            .any(|g| g.name.eq_ignore_ascii_case(&name))
        {
            return None;
        }
        let gid = format!("grp_{}", self.next_group_id);
        self.next_group_id = self.next_group_id.saturating_add(1);
        let group = ClipboardGroup {
            id: gid,
            name,
            created_ms: now_epoch_ms(),
        };
        let json = group.to_json(0);
        self.groups.push(group);
        let _ = self.persist();
        Some(json)
    }

    pub fn rename_group(&mut self, group_id: &str, raw_new_name: &str) -> bool {
        let new_name = sanitize_group_name(raw_new_name);
        if group_id.is_empty() || new_name.is_empty() {
            return false;
        }
        if self
            .groups
            .iter()
            .any(|g| g.id != group_id && g.name.eq_ignore_ascii_case(&new_name))
        {
            return false;
        }
        let Some(target) = self.groups.iter_mut().find(|g| g.id == group_id) else {
            return false;
        };
        target.name = new_name;
        let _ = self.persist();
        true
    }

    pub fn delete_group(&mut self, group_id: &str) -> bool {
        if group_id.is_empty() {
            return false;
        }
        let before = self.groups.len();
        self.groups.retain(|g| g.id != group_id);
        if self.groups.len() == before {
            return false;
        }
        // 安全解绑条目所属分组，绝不删除任何剪贴板历史条目
        for e in &mut self.entries {
            if e.group_id == group_id {
                e.group_id.clear();
            }
        }
        let _ = self.persist();
        true
    }

    pub fn set_items_group(&mut self, ids: &[u64], group_id: &str) -> u32 {
        if ids.is_empty() {
            return 0;
        }
        let trimmed = group_id.trim();
        if !trimmed.is_empty() && !self.groups.iter().any(|g| g.id == trimmed) {
            return 0;
        }
        let target: HashSet<u64> = ids.iter().copied().collect();
        let mut updated = 0u32;
        for e in &mut self.entries {
            if !e.is_trashed() && target.contains(&e.id) && e.group_id != trimmed {
                e.group_id = trimmed.to_string();
                updated += 1;
            }
        }
        if updated > 0 {
            let _ = self.persist();
        }
        updated
    }

    pub fn prune(&mut self, max_items: u32, max_days: u32) -> u32 {
        let removed = self.apply_retention(max_items, max_days, now_epoch_ms());
        if removed > 0 {
            let _ = self.persist();
        }
        removed
    }

    pub fn stats_json(&self) -> String {
        let mut active_total = 0usize;
        let mut pinned_count = 0usize;
        let mut image_count = 0usize;
        let mut text_count = 0usize;
        let mut files_count = 0usize;
        let mut color_count = 0usize;
        let mut total_bytes = 0u64;

        for e in &self.entries {
            if e.is_trashed() {
                continue;
            }
            active_total += 1;
            if e.pinned {
                pinned_count += 1;
            }
            match e.kind {
                ClipKind::Text => text_count += 1,
                ClipKind::Image => image_count += 1,
                ClipKind::Files => files_count += 1,
                ClipKind::Color => color_count += 1,
            }
            total_bytes = total_bytes.saturating_add(e.byte_size);
        }
        let trash_count = self.count_live_trash(now_epoch_ms() as i64);

        let mut disk_bytes = fs::metadata(self.data_dir.join("history.t3k"))
            .map(|m| m.len())
            .unwrap_or(0);
        if let Ok(rd) = fs::read_dir(blobs_dir(&self.data_dir)) {
            for ent in rd.flatten() {
                if let Ok(m) = ent.metadata() {
                    disk_bytes = disk_bytes.saturating_add(m.len());
                }
            }
        }

        let mut out = String::with_capacity(320);
        out.push_str("{\"totalCount\":");
        out.push_str(&active_total.to_string());
        out.push_str(",\"pinnedCount\":");
        out.push_str(&pinned_count.to_string());
        out.push_str(",\"trashCount\":");
        out.push_str(&trash_count.to_string());
        out.push_str(",\"trashRetentionDays\":");
        out.push_str(&self.trash_retention_days.to_string());
        out.push_str(",\"groupCount\":");
        out.push_str(&self.groups.len().to_string());
        out.push_str(",\"textCount\":");
        out.push_str(&text_count.to_string());
        out.push_str(",\"imageCount\":");
        out.push_str(&image_count.to_string());
        out.push_str(",\"filesCount\":");
        out.push_str(&files_count.to_string());
        out.push_str(",\"colorCount\":");
        out.push_str(&color_count.to_string());
        out.push_str(",\"contentBytes\":");
        out.push_str(&total_bytes.to_string());
        out.push_str(",\"diskBytes\":");
        out.push_str(&disk_bytes.to_string());
        out.push_str(",\"dataDir\":");
        push_json_str(&self.data_dir.to_string_lossy(), &mut out);
        out.push('}');
        out
    }

    fn apply_retention(&mut self, max_items: u32, max_days: u32, now_ms: u64) -> u32 {
        let before = self.entries.len();
        let mut removed_had_blob = false;

        // 1. 按保留天数淘汰非置顶过期活跃条目（置顶、收藏分组与回收站内条目绝不被主历史 prune 误删；超期活跃条目直接物理淘汰绝不进回收站）
        if max_days > 0 {
            let cutoff_ms = now_ms.saturating_sub((max_days as u64).saturating_mul(86_400_000));
            self.entries.retain(|e| {
                if e.is_trashed() {
                    return true;
                }
                let keep = e.pinned || !e.group_id.is_empty() || e.updated_ms >= cutoff_ms;
                if !keep && entry_has_blob(e) {
                    removed_had_blob = true;
                }
                keep
            });
        }

        // 2. 按最大条数上限淘汰最旧的普通未置顶未归组活跃条目（直接物理淘汰绝不进回收站）
        const MIN_CLIPBOARD_MAX_ITEMS: usize = 20;
        const MAX_CLIPBOARD_MAX_ITEMS: usize = 5000;
        const DEFAULT_CLIPBOARD_MAX_ITEMS: usize = 5000;
        let cap = if max_items == 0 {
            DEFAULT_CLIPBOARD_MAX_ITEMS
        } else {
            (max_items as usize).clamp(MIN_CLIPBOARD_MAX_ITEMS, MAX_CLIPBOARD_MAX_ITEMS)
        };
        let mut transient_seen = 0usize;
        self.entries.retain(|e| {
            if e.is_trashed() || e.pinned || !e.group_id.is_empty() {
                true
            } else {
                transient_seen += 1;
                let keep = transient_seen <= cap;
                if !keep && entry_has_blob(e) {
                    removed_had_blob = true;
                }
                keep
            }
        });

        let removed = before.saturating_sub(self.entries.len()) as u32;
        if removed > 0 && (removed_had_blob || !self.initial_blob_gc_done) {
            gc_unreferenced_blobs(&self.data_dir, &self.entries);
            self.initial_blob_gc_done = true;
        }
        removed
    }

    /// 日常写入走 OS 页缓存原子写（保留 FNV-1a 校验与 .tmp/.bak 原子替换，消除每次复制触发硬件 FlushFileBuffers 阻塞 SSD 队列）
    pub(crate) fn persist(&mut self) -> Result<(), String> {
        let res = save_snapshot_with_sync(
            &self.data_dir,
            self.next_id,
            self.next_group_id,
            &self.groups,
            &self.entries,
            false,
        );
        if res.is_ok() {
            self.pending_durable_sync = true;
        }
        res
    }

    /// 进程优雅退出时执行一次物理落盘 FlushFileBuffers，兼顾日常 0 卡顿与退出持久化零丢失
    pub fn flush_durable(&mut self) {
        if !self.pending_durable_sync {
            return;
        }
        if save_snapshot_with_sync(
            &self.data_dir,
            self.next_id,
            self.next_group_id,
            &self.groups,
            &self.entries,
            true,
        )
        .is_ok()
        {
            self.pending_durable_sync = false;
        }
    }

    /// 按类型与体积护栏导出剪贴板快照 JSON（严格 MECE 分类：Text/Color/Image/Files 互不串扰）
    #[allow(clippy::too_many_arguments)]
    pub fn export_filtered_json(
        &self,
        include_text: bool,
        include_color: bool,
        include_image: bool,
        include_file: bool,
        max_image_bytes: usize,
        max_total_image_bytes: usize,
        max_items: usize,
    ) -> String {
        let blobs = blobs_dir(&self.data_dir);
        let item_cap = max_items.min(5000);

        let mut text_count = 0usize;
        let mut color_count = 0usize;
        let mut image_count = 0usize;
        let mut file_count = 0usize;
        let mut skipped_images = 0usize;
        let mut total_exported = 0usize;
        let mut accumulated_image_bytes = 0usize;

        let mut entries_json = String::with_capacity(item_cap.min(256).saturating_mul(256));
        let mut first_entry = true;

        for entry in &self.entries {
            if entry.is_trashed() {
                continue;
            }
            if total_exported >= item_cap {
                break;
            }
            match entry.kind {
                ClipKind::Text => {
                    if !include_text {
                        continue;
                    }
                    let html_b64 = read_optional_text_blob_base64(&blobs, &entry.html_rel_path);
                    let rtf_b64 = read_optional_text_blob_base64(&blobs, &entry.rtf_rel_path);
                    if !first_entry {
                        entries_json.push(',');
                    }
                    first_entry = false;
                    append_backup_entry_json(
                        &mut entries_json,
                        entry,
                        None,
                        None,
                        html_b64.as_deref(),
                        rtf_b64.as_deref(),
                    );
                    text_count += 1;
                    total_exported += 1;
                }
                ClipKind::Color => {
                    if !include_color {
                        continue;
                    }
                    if !first_entry {
                        entries_json.push(',');
                    }
                    first_entry = false;
                    append_backup_entry_json(&mut entries_json, entry, None, None, None, None);
                    color_count += 1;
                    total_exported += 1;
                }
                ClipKind::Files => {
                    if !include_file {
                        continue;
                    }
                    // 文件类条目严格仅导出路径列表文本元数据，绝不读取任何实体磁盘文件
                    if !first_entry {
                        entries_json.push(',');
                    }
                    first_entry = false;
                    append_backup_entry_json(&mut entries_json, entry, None, None, None, None);
                    file_count += 1;
                    total_exported += 1;
                }
                ClipKind::Image => {
                    if !include_image {
                        continue;
                    }
                    let safe_name = sanitize_blob_filename(&entry.image_rel_path);
                    if safe_name.is_empty() || max_image_bytes == 0 || max_total_image_bytes == 0 {
                        skipped_images += 1;
                        continue;
                    }
                    let blob_path = blobs.join(&safe_name);
                    let Ok(meta) = fs::metadata(&blob_path) else {
                        skipped_images += 1;
                        continue;
                    };
                    let fsz = meta.len() as usize;
                    if fsz == 0
                        || fsz > max_image_bytes
                        || accumulated_image_bytes.saturating_add(fsz) > max_total_image_bytes
                    {
                        skipped_images += 1;
                        continue;
                    }
                    let Ok(raw_bytes) = fs::read(&blob_path) else {
                        skipped_images += 1;
                        continue;
                    };
                    if raw_bytes.is_empty()
                        || raw_bytes.len() > max_image_bytes
                        || accumulated_image_bytes.saturating_add(raw_bytes.len())
                            > max_total_image_bytes
                    {
                        skipped_images += 1;
                        continue;
                    }
                    let ext = extract_safe_image_ext_from_filename(&safe_name);
                    let b64 = base64_encode(&raw_bytes);
                    accumulated_image_bytes = accumulated_image_bytes.saturating_add(raw_bytes.len());
                    if !first_entry {
                        entries_json.push(',');
                    }
                    first_entry = false;
                    append_backup_entry_json(
                        &mut entries_json,
                        entry,
                        Some(ext),
                        Some(&b64),
                        None,
                        None,
                    );
                    image_count += 1;
                    total_exported += 1;
                }
            }
        }

        let mut out = String::with_capacity(entries_json.len() + self.groups.len() * 80 + 192);
        out.push_str("{\"version\":1,\"groups\":[");
        for (idx, g) in self.groups.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"id\":");
            push_json_str(&g.id, &mut out);
            out.push_str(",\"name\":");
            push_json_str(&g.name, &mut out);
            out.push_str(",\"createdAt\":");
            out.push_str(&g.created_ms.to_string());
            out.push('}');
        }
        out.push_str("],\"counts\":{\"text\":");
        out.push_str(&text_count.to_string());
        out.push_str(",\"color\":");
        out.push_str(&color_count.to_string());
        out.push_str(",\"image\":");
        out.push_str(&image_count.to_string());
        out.push_str(",\"file\":");
        out.push_str(&file_count.to_string());
        out.push_str(",\"skippedImages\":");
        out.push_str(&skipped_images.to_string());
        out.push_str("},\"entries\":[");
        out.push_str(&entries_json);
        out.push_str("]}");
        out
    }

    /// 按类型过滤并以幂等去重方式合并导入剪贴板快照（自动重建分组映射、严格拦截路径穿越、完成后刷盘）
    pub fn import_filtered_json(
        &mut self,
        payload_json: &str,
        include_text: bool,
        include_color: bool,
        include_image: bool,
        include_file: bool,
    ) -> Result<usize, String> {
        const MAX_IMPORT_IMAGE_BYTES: usize = 16 * 1024 * 1024;
        const MAX_IMPORT_ENTRIES: usize = 5000;

        let root = parse_json(payload_json)?;
        if root.as_object().is_none() {
            return Err("invalid_clipboard_backup_root".to_string());
        }
        let Some(entries_val) = root.get("entries").and_then(|v| v.as_array()) else {
            return Err("missing_clipboard_entries".to_string());
        };

        let mut changed = false;
        let mut group_id_map: HashMap<String, String> = HashMap::new();

        // 1. 重建收藏分组并建立旧 ID -> 本机 ID 映射（按分组名不区分大小写幂等复用）
        if let Some(groups_arr) = root.get("groups").and_then(|v| v.as_array()) {
            for g in groups_arr {
                let Some(old_id) = g.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                let Some(raw_name) = g.get("name").and_then(|v| v.as_str()) else {
                    continue;
                };
                let old_id_clean = old_id.trim();
                let name = sanitize_group_name(raw_name);
                if old_id_clean.is_empty() || name.is_empty() {
                    continue;
                }
                if let Some(existing) = self
                    .groups
                    .iter()
                    .find(|cur| cur.name.eq_ignore_ascii_case(&name))
                {
                    group_id_map.insert(old_id_clean.to_string(), existing.id.clone());
                    continue;
                }
                if self.groups.len() >= MAX_GROUPS {
                    continue;
                }
                let new_gid = format!("grp_{}", self.next_group_id);
                self.next_group_id = self.next_group_id.saturating_add(1);
                let created_ms = g
                    .get("createdAt")
                    .and_then(|v| v.as_u64())
                    .unwrap_or_else(now_epoch_ms);
                self.groups.push(ClipboardGroup {
                    id: new_gid.clone(),
                    name,
                    created_ms,
                });
                group_id_map.insert(old_id_clean.to_string(), new_gid);
                changed = true;
            }
        }

        let blobs = blobs_dir(&self.data_dir);
        let _ = fs::create_dir_all(&blobs);

        let mut imported_count = 0usize;
        let now_fallback = now_epoch_ms();

        for item in entries_val.iter().take(MAX_IMPORT_ENTRIES) {
            let Some(kind_str) = item.get("kind").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(kind) = ClipKind::from_str_loose(kind_str) else {
                continue;
            };

            let allowed = match kind {
                ClipKind::Text => include_text,
                ClipKind::Color => include_color,
                ClipKind::Image => include_image,
                ClipKind::Files => include_file,
            };
            if !allowed {
                continue;
            }

            let raw_group_id = item
                .get("groupId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let resolved_group_id = if raw_group_id.is_empty() {
                String::new()
            } else if let Some(mapped) = group_id_map.get(raw_group_id) {
                mapped.clone()
            } else if self.groups.iter().any(|g| g.id == raw_group_id) {
                raw_group_id.to_string()
            } else {
                String::new()
            };

            let pinned = item.get("pinned").and_then(|v| v.as_bool()).unwrap_or(false);
            let pin_order = if pinned {
                item.get("pinOrder").and_then(|v| v.as_i64()).unwrap_or(0)
            } else {
                0
            };
            let copy_count = item
                .get("copyCount")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .clamp(1, u32::MAX as u64) as u32;
            let source_app = item
                .get("sourceApp")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let created_ms = item
                .get("createdAt")
                .and_then(|v| v.as_u64())
                .filter(|&v| v > 0)
                .unwrap_or(now_fallback);
            let updated_ms = item
                .get("updatedAt")
                .and_then(|v| v.as_u64())
                .filter(|&v| v > 0)
                .unwrap_or(created_ms);

            match kind {
                ClipKind::Image => {
                    // 严格路径穿越防御：拒绝任何包含路径分隔符/.. 或非白名单扩展名的恶意图片元数据
                    if let Some(raw_img_file) = item.get("imageFile").and_then(|v| v.as_str())
                        && has_path_traversal_or_invalid_blob_name(raw_img_file) {
                            continue;
                        }
                    let raw_ext = item
                        .get("imageExt")
                        .and_then(|v| v.as_str())
                        .unwrap_or("png");
                    let Some(safe_ext) = sanitize_image_ext(raw_ext) else {
                        continue;
                    };
                    let Some(img_b64) = item.get("imageBase64").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let Ok(img_bytes) = base64_decode(img_b64, MAX_IMPORT_IMAGE_BYTES) else {
                        continue;
                    };
                    if img_bytes.is_empty() {
                        continue;
                    }

                    let blob_hash = fnv1a_128_hex(&img_bytes);
                    let raw_hash = item
                        .get("contentHash")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    let content_hash = if !raw_hash.is_empty() && raw_hash.len() <= 128 {
                        raw_hash
                    } else {
                        blob_hash.clone()
                    };

                    let image_width = item
                        .get("imageWidth")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0)
                        .min(u32::MAX as u64) as u32;
                    let image_height = item
                        .get("imageHeight")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0)
                        .min(u32::MAX as u64) as u32;

                    if let Some(existing) = self.entries.iter_mut().find(|e| {
                        !e.is_trashed()
                            && e.kind == ClipKind::Image
                            && !e.content_hash.is_empty()
                            && e.content_hash == content_hash
                    }) {
                        if pinned && !existing.pinned {
                            existing.pinned = true;
                            existing.pin_order = existing.pin_order.max(pin_order);
                            changed = true;
                        }
                        if existing.group_id.is_empty() && !resolved_group_id.is_empty() {
                            existing.group_id = resolved_group_id;
                            changed = true;
                        }
                        if created_ms < existing.created_ms || existing.created_ms == 0 {
                            existing.created_ms = created_ms;
                            changed = true;
                        }
                        if updated_ms > existing.updated_ms {
                            existing.updated_ms = updated_ms;
                            changed = true;
                        }
                        // 若本机缺失图片文件，则原地补全
                        if !existing.image_rel_path.is_empty() {
                            let safe_existing = sanitize_blob_filename(&existing.image_rel_path);
                            if !safe_existing.is_empty() && !blobs.join(&safe_existing).is_file() {
                                let _ = write_safe_blob(&blobs, &safe_existing, &img_bytes);
                            }
                        }
                        continue;
                    }

                    let safe_file = format!("img_imp_{}.{}", &blob_hash[..16], safe_ext);
                    if write_safe_blob(&blobs, &safe_file, &img_bytes).is_err() {
                        continue;
                    }

                    let mut text = item
                        .get("text")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if text.is_empty() {
                        text = format!("Image {}x{}", image_width, image_height);
                    }
                    let id = self.next_id;
                    self.next_id = self.next_id.saturating_add(1);
                    let mut entry = ClipboardEntry {
                        id,
                        kind: ClipKind::Image,
                        text,
                        preview: String::new(),
                        image_rel_path: safe_file,
                        image_width,
                        image_height,
                        content_hash,
                        source_app,
                        color_hex: String::new(),
                        byte_size: img_bytes.len() as u64,
                        created_ms,
                        updated_ms,
                        pinned,
                        pin_order,
                        copy_count,
                        group_id: resolved_group_id,
                        html_rel_path: String::new(),
                        rtf_rel_path: String::new(),
                        note: crate::model::normalize_note(item.get("note").and_then(|v| v.as_str()).unwrap_or("")),
                        deleted_at_ms: 0,
                        source_group_key: String::new(),
                        search_blob_lower: String::new(),
                    };
                    entry.rebuild_derived_fields();
                    self.entries.push(entry);
                    imported_count += 1;
                    changed = true;
                }
                ClipKind::Text | ClipKind::Color | ClipKind::Files => {
                    let Some(raw_text) = item.get("text").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let text = if raw_text.len() > MAX_TEXT_BYTES {
                        truncate_utf8_bytes(raw_text, MAX_TEXT_BYTES)
                    } else {
                        raw_text.to_string()
                    };
                    if text.trim().is_empty() {
                        continue;
                    }
                    let color_hex = if kind == ClipKind::Color {
                        let raw_hex = item
                            .get("colorHex")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim();
                        if !raw_hex.is_empty() {
                            detect_color_hex(raw_hex).unwrap_or_else(|| raw_hex.to_string())
                        } else {
                            detect_color_hex(&text).unwrap_or_else(|| text.trim().to_string())
                        }
                    } else {
                        String::new()
                    };

                    let content_hash = compute_text_content_hash(kind, &text);
                    if let Some(existing) = self.entries.iter_mut().find(|e| {
                        !e.is_trashed()
                            && e.kind == kind
                            && !e.content_hash.is_empty()
                            && e.content_hash == content_hash
                    }) {
                        if pinned && !existing.pinned {
                            existing.pinned = true;
                            existing.pin_order = existing.pin_order.max(pin_order);
                            changed = true;
                        }
                        if existing.group_id.is_empty() && !resolved_group_id.is_empty() {
                            existing.group_id = resolved_group_id;
                            changed = true;
                        }
                        if created_ms < existing.created_ms || existing.created_ms == 0 {
                            existing.created_ms = created_ms;
                            changed = true;
                        }
                        if updated_ms > existing.updated_ms {
                            existing.updated_ms = updated_ms;
                            changed = true;
                        }
                        if existing.source_app.is_empty() && !source_app.is_empty() {
                            existing.source_app = source_app;
                            changed = true;
                        }
                        existing.rebuild_derived_fields();
                        continue;
                    }

                    let mut html_rel_path = String::new();
                    let mut rtf_rel_path = String::new();
                    if kind == ClipKind::Text {
                        if let Some(html_b64) = item.get("htmlBase64").and_then(|v| v.as_str())
                            && let Ok(bytes) = base64_decode(html_b64, MAX_TEXT_BYTES)
                                && !bytes.is_empty() {
                                    let h = fnv1a_128_hex(&bytes);
                                    let fname = format!("h_imp_{}.html", &h[..16]);
                                    if write_safe_blob(&blobs, &fname, &bytes).is_ok() {
                                        html_rel_path = fname;
                                    }
                                }
                        if let Some(rtf_b64) = item.get("rtfBase64").and_then(|v| v.as_str())
                            && let Ok(bytes) = base64_decode(rtf_b64, MAX_TEXT_BYTES)
                                && !bytes.is_empty() {
                                    let h = fnv1a_128_hex(&bytes);
                                    let fname = format!("r_imp_{}.rtf", &h[..16]);
                                    if write_safe_blob(&blobs, &fname, &bytes).is_ok() {
                                        rtf_rel_path = fname;
                                    }
                                }
                    }

                    let byte_size = text.len() as u64;
                    let id = self.next_id;
                    self.next_id = self.next_id.saturating_add(1);
                    let mut entry = ClipboardEntry {
                        id,
                        kind,
                        text,
                        preview: String::new(),
                        image_rel_path: String::new(),
                        image_width: 0,
                        image_height: 0,
                        content_hash,
                        source_app,
                        color_hex,
                        byte_size,
                        created_ms,
                        updated_ms,
                        pinned,
                        pin_order,
                        copy_count,
                        group_id: resolved_group_id,
                        html_rel_path, rtf_rel_path,
                        note: crate::model::normalize_note(item.get("note").and_then(|v| v.as_str()).unwrap_or("")),
                        deleted_at_ms: 0,
                        source_group_key: String::new(),
                        search_blob_lower: String::new(),
                    };
                    entry.rebuild_derived_fields();
                    self.entries.push(entry);
                    imported_count += 1;
                    changed = true;
                }
            }
        }

        if changed {
            sort_entries(&mut self.entries);
            self.persist()?;
            self.flush_durable();
        }
        Ok(imported_count)
    }
}

fn read_optional_text_blob_base64(blobs_dir: &std::path::Path, rel_name: &str) -> Option<String> {
    let safe = sanitize_blob_filename(rel_name);
    if safe.is_empty() {
        return None;
    }
    let path = blobs_dir.join(&safe);
    let meta = fs::metadata(&path).ok()?;
    if meta.len() == 0 || meta.len() as usize > MAX_TEXT_BYTES {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_TEXT_BYTES {
        return None;
    }
    Some(base64_encode(&bytes))
}

fn write_safe_blob(blobs_dir: &std::path::Path, safe_file_name: &str, bytes: &[u8]) -> Result<(), String> {
    if has_path_traversal_or_invalid_blob_name(safe_file_name) || safe_file_name.is_empty() {
        return Err("invalid_blob_filename".to_string());
    }
    let dest = blobs_dir.join(safe_file_name);
    if dest.parent() != Some(blobs_dir) {
        return Err("blob_path_escape".to_string());
    }
    fs::write(&dest, bytes).map_err(|e| format!("write_blob_failed: {}", e))
}

fn append_backup_entry_json(
    out: &mut String,
    entry: &ClipboardEntry,
    image_ext: Option<&str>,
    image_b64: Option<&str>,
    html_b64: Option<&str>,
    rtf_b64: Option<&str>,
) {
    out.push_str("{\"kind\":");
    push_json_str(entry.kind.as_str(), out);
    out.push_str(",\"text\":");
    push_json_str(&entry.text, out);
    out.push_str(",\"colorHex\":");
    push_json_str(&entry.color_hex, out);
    out.push_str(",\"sourceApp\":");
    push_json_str(&entry.source_app, out);
    out.push_str(",\"contentHash\":");
    push_json_str(&entry.content_hash, out);
    out.push_str(",\"byteSize\":");
    out.push_str(&entry.byte_size.to_string());
    out.push_str(",\"createdAt\":");
    out.push_str(&entry.created_ms.to_string());
    out.push_str(",\"updatedAt\":");
    out.push_str(&entry.updated_ms.to_string());
    out.push_str(",\"pinned\":");
    out.push_str(if entry.pinned { "true" } else { "false" });
    out.push_str(",\"pinOrder\":");
    out.push_str(&entry.pin_order.to_string());
    out.push_str(",\"copyCount\":");
    out.push_str(&entry.copy_count.to_string());
    out.push_str(",\"groupId\":");
    push_json_str(&entry.group_id, out);
    if let (Some(ext), Some(b64)) = (image_ext, image_b64) {
        out.push_str(",\"imageWidth\":");
        out.push_str(&entry.image_width.to_string());
        out.push_str(",\"imageHeight\":");
        out.push_str(&entry.image_height.to_string());
        out.push_str(",\"imageExt\":");
        push_json_str(ext, out);
        out.push_str(",\"imageBase64\":");
        push_json_str(b64, out);
    }
    if let Some(hb) = html_b64 {
        out.push_str(",\"htmlBase64\":");
        push_json_str(hb, out);
    }
    if let Some(rb) = rtf_b64 {
        out.push_str(",\"rtfBase64\":");
        push_json_str(rb, out);
    }
    out.push('}');
}

/// 列表快照起拖保真内联上限：常规文本/长 URL/多文件路径直接随列表下发，杜绝起拖命中 320 字截断预览
/// （保持 `query_json` 省略 `htmlFile` 契约，富文本哈希文件名由宿主桥接与起拖快查按需注入）
const LIST_INLINE_TEXT_MAX_BYTES: usize = 16 * 1024;
const LIST_INLINE_FILES_MAX_BYTES: usize = 64 * 1024;

fn append_list_item_json(item: &ClipboardEntry, out: &mut String) {
    let base = item.to_json(false);
    let inline_text = match item.kind {
        ClipKind::Files => !item.text.is_empty() && item.text.len() <= LIST_INLINE_FILES_MAX_BYTES,
        ClipKind::Text | ClipKind::Color => {
            !item.text.is_empty() && item.text.len() <= LIST_INLINE_TEXT_MAX_BYTES
        }
        ClipKind::Image => false,
    };
    if !inline_text || !base.ends_with('}') {
        out.push_str(&base);
        return;
    }
    out.push_str(&base[..base.len() - 1]);
    out.push_str(",\"text\":");
    push_json_str(&item.text, out);
    out.push('}');
}

#[inline]
pub(crate) fn entry_has_blob(entry: &ClipboardEntry) -> bool {
    !entry.image_rel_path.is_empty()
        || !entry.html_rel_path.is_empty()
        || !entry.rtf_rel_path.is_empty()
}

fn matches_kind_filter(entry: &ClipboardEntry, filter: &str) -> bool {
    match filter {
        "" | "all" => true,
        "pinned" => entry.pinned,
        "text" => entry.kind == ClipKind::Text || entry.kind == ClipKind::Color,
        "image" => entry.kind == ClipKind::Image,
        "files" => entry.kind == ClipKind::Files,
        "color" => entry.kind == ClipKind::Color,
        _ => true,
    }
}

/// 保证同一毫秒内重复复制或触达浮顶时时间戳严格单调递增，确保新操作稳定排在未固定区第 1 位
pub(crate) fn monotonic_now_ms(entries: &[ClipboardEntry], now: u64) -> u64 {
    let max_existing = entries.iter().map(|e| e.updated_ms).max().unwrap_or(0);
    if max_existing >= now {
        max_existing.saturating_add(1)
    } else {
        now
    }
}

/// 置顶优先（pin_order 降序），非置顶按最近更新时间戳倒序排列（单一事实源）
pub(crate) fn sort_entries(entries: &mut [ClipboardEntry]) {
    entries.sort_by(crate::pin_order::compare_entries);
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
