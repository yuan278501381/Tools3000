// ─────────────────────────────────────────────────────────────────────────────
// store.rs — 剪贴板内存索引、去重、收藏分组、批量操作、内联编辑与富文本 GC 引擎
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{
    compute_text_content_hash, detect_color_hex, fnv1a_128_hex, now_epoch_ms, push_json_str,
    sanitize_blob_filename, sanitize_group_name, ClipKind, ClipboardEntry, ClipboardGroup,
    MAX_GROUPS, MAX_TEXT_BYTES,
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
    if let Ok(guard) = active_store_slot().lock() {
        if let Some(arc) = guard.upgrade() {
            if let Ok(mut inner) = arc.lock() {
                inner.dedup_enabled = enabled;
            }
        }
    }
}

pub fn touch_active_store_item(id: u64, now_ms: u64) -> bool {
    let upgraded = active_store_slot()
        .lock()
        .ok()
        .and_then(|weak| weak.upgrade());
    if let Some(arc) = upgraded {
        if let Ok(mut inner) = arc.lock() {
            return inner.touch_item(id, now_ms);
        }
    }
    false
}

struct StoreInner {
    data_dir: PathBuf,
    next_id: u64,
    next_group_id: u64,
    groups: Vec<ClipboardGroup>,
    entries: Vec<ClipboardEntry>,
    pending_durable_sync: bool,
    initial_blob_gc_done: bool,
    dedup_enabled: bool,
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
        let mut inner = StoreInner {
            data_dir,
            next_id: loaded.next_id,
            next_group_id: loaded.next_group_id,
            groups: loaded.groups,
            entries: loaded.entries,
            pending_durable_sync: false,
            initial_blob_gc_done: false,
            dedup_enabled,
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
        self.inner
            .lock()
            .map(|mut inner| {
                inner.add_item(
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
                )
            })
            .unwrap_or(0)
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
                "{\"total\":0,\"matched\":0,\"pinnedCount\":0,\"hiddenPinnedCount\":0,\"items\":[]}"
                    .to_string()
            })
    }

    pub fn get_item_json(&self, id: u64) -> Option<String> {
        self.inner.lock().ok()?.get_item_json(id)
    }

    pub fn toggle_pin(&mut self, id: u64) -> Option<bool> {
        self.inner.lock().ok()?.toggle_pin(id)
    }

    pub fn delete_item(&mut self, id: u64) -> bool {
        self.inner
            .lock()
            .map(|mut inner| inner.delete_item(id))
            .unwrap_or(false)
    }

    pub fn delete_items_batch(&mut self, ids: &[u64], skip_pinned: bool) -> u32 {
        self.inner
            .lock()
            .map(|mut inner| inner.delete_items_batch(ids, skip_pinned))
            .unwrap_or(0)
    }

    pub fn update_item_text(&mut self, id: u64, raw_text: &str) -> bool {
        self.inner
            .lock()
            .map(|mut inner| inner.update_item_text(id, raw_text))
            .unwrap_or(false)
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
            .map(|mut inner| inner.clear_history(keep_pinned))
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
                "{\"totalCount\":0,\"pinnedCount\":0,\"groupCount\":0,\"textCount\":0,\"imageCount\":0,\"filesCount\":0,\"colorCount\":0,\"contentBytes\":0,\"diskBytes\":0,\"dataDir\":\"\"}".to_string()
            })
    }

    pub fn flush_durable(&mut self) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.flush_durable();
        }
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

            if self.dedup_enabled && !entry.content_hash.is_empty() {
                let key = (entry.kind as u8, entry.content_hash.clone());
                if let Some(&master_idx) = seen.get(&key) {
                    changed = true;
                    let master = &mut deduped[master_idx];
                    if entry.pinned {
                        master.pinned = true;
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
                    master.rebuild_derived_fields();
                    continue;
                }
                seen.insert(key, deduped.len());
            }

            deduped.push(entry);
        }

        self.entries = deduped;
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
        let Some(pos) = self.entries.iter().position(|e| e.id == id) else {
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
    fn add_item(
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
        let mut kind = ClipKind::from_u8(raw_kind);
        let mut text = if raw_text.len() > MAX_TEXT_BYTES {
            truncate_utf8_bytes(raw_text, MAX_TEXT_BYTES)
        } else {
            raw_text.to_string()
        };
        let image_rel_path = sanitize_blob_filename(raw_image_file);
        let html_rel_path = sanitize_blob_filename(raw_html_file);
        let rtf_rel_path = sanitize_blob_filename(raw_rtf_file);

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

        // 去重浮顶：命中同类型 + 同归一化内容指纹时更新时间戳、计数、最新文本与富文本，保留置顶与分组归属
        if self.dedup_enabled {
            if let Some(existing) = self.entries.iter_mut().find(|e| {
                e.kind == kind && !e.content_hash.is_empty() && e.content_hash == content_hash
            }) {
                let mut replaced_blob = false;
                existing.updated_ms = now;
                existing.copy_count = existing.copy_count.saturating_add(1);
                if kind != ClipKind::Image {
                    existing.text = text;
                    existing.byte_size = effective_bytes;
                    if !color_hex.is_empty() {
                        existing.color_hex = color_hex;
                    }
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
                sort_entries(&mut self.entries);
                let _ = self.persist();
                if replaced_blob {
                    gc_unreferenced_blobs(&self.data_dir, &self.entries);
                }
                return id;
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
            copy_count: 1,
            group_id: String::new(),
            html_rel_path,
            rtf_rel_path,
            search_blob_lower: String::new(),
        };
        entry.rebuild_derived_fields();
        self.entries.push(entry);
        sort_entries(&mut self.entries);

        self.apply_retention(max_items, max_days, now);
        let _ = self.persist();
        id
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

        let mut total_matched = 0usize;
        let mut total_pinned = 0usize;
        let mut hidden_pinned = 0usize;
        let mut matched: Vec<&ClipboardEntry> = Vec::with_capacity(cap);

        for entry in &self.entries {
            if entry.pinned {
                total_pinned += 1;
            }
            if !matches_kind_filter(entry, &kind_filter) {
                continue;
            }
            if !group_filter.is_empty() && entry.group_id != group_filter {
                continue;
            }
            if !terms.is_empty()
                && !terms
                    .iter()
                    .all(|term| entry.search_blob_lower.contains(term.as_str()))
            {
                continue;
            }
            if should_exclude_pinned && entry.pinned {
                hidden_pinned += 1;
                continue;
            }
            if total_matched >= offset && matched.len() < cap {
                matched.push(entry);
            }
            total_matched += 1;
        }

        let mut out = String::with_capacity(matched.len().saturating_mul(288) + 128);
        out.push_str("{\"total\":");
        out.push_str(&self.entries.len().to_string());
        out.push_str(",\"matched\":");
        out.push_str(&total_matched.to_string());
        out.push_str(",\"pinnedCount\":");
        out.push_str(&total_pinned.to_string());
        out.push_str(",\"hiddenPinnedCount\":");
        out.push_str(&hidden_pinned.to_string());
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

    pub fn get_item_json(&self, id: u64) -> Option<String> {
        self.entries
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.to_json(true))
    }

    pub fn toggle_pin(&mut self, id: u64) -> Option<bool> {
        let entry = self.entries.iter_mut().find(|e| e.id == id)?;
        entry.pinned = !entry.pinned;
        let now_pinned = entry.pinned;
        sort_entries(&mut self.entries);
        let _ = self.persist();
        Some(now_pinned)
    }

    pub fn delete_item(&mut self, id: u64) -> bool {
        let before = self.entries.len();
        let mut removed_had_blob = false;
        self.entries.retain(|e| {
            if e.id != id {
                return true;
            }
            if entry_has_blob(e) {
                removed_had_blob = true;
            }
            false
        });
        if self.entries.len() == before {
            return false;
        }
        let _ = self.persist();
        if removed_had_blob || !self.initial_blob_gc_done {
            gc_unreferenced_blobs(&self.data_dir, &self.entries);
            self.initial_blob_gc_done = true;
        }
        true
    }

    pub fn delete_items_batch(&mut self, ids: &[u64], skip_pinned: bool) -> u32 {
        if ids.is_empty() {
            return 0;
        }
        let target: HashSet<u64> = ids.iter().copied().collect();
        let before = self.entries.len();
        let mut removed_had_blob = false;
        self.entries.retain(|e| {
            if !target.contains(&e.id) {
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
        removed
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

        let Some(target_idx) = self.entries.iter().position(|e| e.id == id) else {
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
            let mut merged_group = String::new();
            let mut merged_copy_add = 0u32;
            let mut merged_min_created = u64::MAX;
            let mut conflict_ids: HashSet<u64> = HashSet::new();

            for other in &self.entries {
                if other.id != id && other.kind == new_kind && other.content_hash == new_hash {
                    conflict_ids.insert(other.id);
                    if other.pinned {
                        merged_pinned = true;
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
            let count = self.entries.iter().filter(|e| e.group_id == g.id).count();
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
            if target.contains(&e.id) && e.group_id != trimmed {
                e.group_id = trimmed.to_string();
                updated += 1;
            }
        }
        if updated > 0 {
            let _ = self.persist();
        }
        updated
    }

    pub fn clear_history(&mut self, keep_pinned: bool) -> u32 {
        let before = self.entries.len();
        let mut removed_had_blob = false;
        if keep_pinned {
            self.entries.retain(|e| {
                if e.pinned {
                    true
                } else {
                    if entry_has_blob(e) {
                        removed_had_blob = true;
                    }
                    false
                }
            });
        } else {
            removed_had_blob = self.entries.iter().any(entry_has_blob);
            self.entries.clear();
        }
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

    pub fn prune(&mut self, max_items: u32, max_days: u32) -> u32 {
        let removed = self.apply_retention(max_items, max_days, now_epoch_ms());
        if removed > 0 {
            let _ = self.persist();
        }
        removed
    }

    pub fn stats_json(&self) -> String {
        let mut pinned_count = 0usize;
        let mut image_count = 0usize;
        let mut text_count = 0usize;
        let mut files_count = 0usize;
        let mut color_count = 0usize;
        let mut total_bytes = 0u64;

        for e in &self.entries {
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

        let mut out = String::with_capacity(288);
        out.push_str("{\"totalCount\":");
        out.push_str(&self.entries.len().to_string());
        out.push_str(",\"pinnedCount\":");
        out.push_str(&pinned_count.to_string());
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

        // 1. 按保留天数淘汰非置顶过期条目（置顶与已归属收藏分组的条目永久安全保留）
        if max_days > 0 {
            let cutoff_ms = now_ms.saturating_sub((max_days as u64).saturating_mul(86_400_000));
            self.entries.retain(|e| {
                let keep = e.pinned || !e.group_id.is_empty() || e.updated_ms >= cutoff_ms;
                if !keep && entry_has_blob(e) {
                    removed_had_blob = true;
                }
                keep
            });
        }

        // 2. 按最大条数上限淘汰最旧的普通未置顶未归组条目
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
            if e.pinned || !e.group_id.is_empty() {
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
    fn persist(&mut self) -> Result<(), String> {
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
}

#[inline]
fn entry_has_blob(entry: &ClipboardEntry) -> bool {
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
fn monotonic_now_ms(entries: &[ClipboardEntry], now: u64) -> u64 {
    let max_existing = entries.iter().map(|e| e.updated_ms).max().unwrap_or(0);
    if max_existing >= now {
        max_existing.saturating_add(1)
    } else {
        now
    }
}

/// 置顶优先，同优先级按最近更新时间戳倒序排列
fn sort_entries(entries: &mut [ClipboardEntry]) {
    entries.sort_by(|a, b| {
        b.pinned
            .cmp(&a.pinned)
            .then_with(|| b.updated_ms.cmp(&a.updated_ms))
            .then_with(|| b.id.cmp(&a.id))
    });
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
mod tests {
    use super::*;
    use std::env;

    fn make_temp_dir(tag: &str) -> PathBuf {
        let p = env::temp_dir().join(format!("t3k_clip_test_{}_{}", tag, now_epoch_ms()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn persists_across_restart_deduplicates_and_protects_pinned_items() {
        let dir = make_temp_dir("persist");

        {
            let mut store = ClipboardStore::open(dir.clone());
            let id1 = store.add_item(0, "Hello Tools3000 世界级架构", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
            assert!(id1 > 0);
            let id2 = store.add_item(0, "#10b981", "", 0, 0, "", "Figma.exe", 0, 50, 30, "", "");
            assert_ne!(id1, id2);
            let id3 = store.add_item(1, "", "img_abc123.png", 1920, 1080, "hash_img_1", "Tools3000.exe", 42000, 50, 30, "", "");
            assert!(id3 > id2);

            let id1_dup = store.add_item(0, "Hello Tools3000 世界级架构", "", 0, 0, "", "WindowsTerminal.exe", 0, 50, 30, "", "");
            assert_eq!(id1_dup, id1);

            assert_eq!(store.toggle_pin(id2), Some(true));
        }

        {
            let mut reopened = ClipboardStore::open(dir.clone());
            let all = reopened.query_json("", "all", "", 20, 0);
            assert!(all.contains("\"total\":3"), "actual={}", all);
            assert!(all.contains("\"kind\":\"color\""), "actual={}", all);
            assert!(all.contains("\"colorHex\":\"#10B981\""), "actual={}", all);
            assert!(all.contains("\"copyCount\":2"), "actual={}", all);
            assert!(all.contains("\"imageFile\":\"img_abc123.png\""), "actual={}", all);

            let search = reopened.query_json("世界级 terminal", "all", "", 20, 0);
            assert!(search.contains("\"matched\":1"), "actual={}", search);

            let removed = reopened.clear_history(true);
            assert_eq!(removed, 2);
            let after = reopened.query_json("", "all", "", 20, 0);
            assert!(after.contains("\"total\":1"));
            assert!(after.contains("#10B981"));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_max_items_retention_and_gcs_orphan_blobs() {
        let dir = make_temp_dir("retention");
        let orphan_blob = blobs_dir(&dir).join("orphan_old.png");
        fs::create_dir_all(blobs_dir(&dir)).unwrap();
        fs::write(&orphan_blob, b"fake_png_bytes").unwrap();
        assert!(orphan_blob.exists());

        let mut store = ClipboardStore::open(dir.clone());
        let pinned_id = store.add_item(0, "Permanent Pinned Snippet", "", 0, 0, "", "Code.exe", 0, 20, 30, "", "");
        assert_eq!(store.toggle_pin(pinned_id), Some(true));

        let img_blob = blobs_dir(&dir).join("keep_img.png");
        fs::write(&img_blob, b"png_data").unwrap();
        let img_id = store.add_item(1, "", "keep_img.png", 100, 100, "img_hash_keep", "Snip.exe", 8, 20, 30, "", "");
        assert_eq!(store.toggle_pin(img_id), Some(true));

        for i in 0..35 {
            store.add_item(0, &format!("Transient entry #{}", i), "", 0, 0, "", "Notepad.exe", 0, 20, 30, "", "");
        }

        let stats = store.stats_json();
        assert!(stats.contains("\"totalCount\":22"), "stats={}", stats);
        assert!(stats.contains("\"pinnedCount\":2"), "stats={}", stats);
        assert!(!orphan_blob.exists());
        assert!(img_blob.exists());

        let snap = dir.join("history.t3k");
        let mut raw = fs::read(&snap).unwrap();
        raw[10] ^= 0xFF;
        fs::write(&snap, &raw).unwrap();
        let recovered = ClipboardStore::open(dir.clone());
        assert!(recovered.query_json("", "all", "", 10, 0).contains("\"total\":0"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn supports_groups_batch_delete_inline_edit_and_rich_text_blob_gc() {
        let dir = make_temp_dir("rich_group_features");
        fs::create_dir_all(blobs_dir(&dir)).unwrap();
        let html_blob = blobs_dir(&dir).join("h_rich1.html");
        fs::write(&html_blob, b"<b>Bold Title</b>").unwrap();

        let id1: u64;
        let id2: u64;
        let id3: u64;
        {
            let mut store = ClipboardStore::open(dir.clone());
            id1 = store.add_item(0, "Bold Title", "", 0, 0, "", "Chrome.exe", 10, 50, 30, "h_rich1.html", "");
            id2 = store.add_item(0, "Second snippet", "", 0, 0, "", "Code.exe", 14, 50, 30, "", "");
            id3 = store.add_item(0, "Third snippet", "", 0, 0, "", "Code.exe", 13, 50, 30, "", "");

            // 列表项仅带 hasRichText 布尔标志，不携带大富文本内容；详情项带 htmlFile
            let list = store.query_json("", "all", "", 10, 0);
            assert!(list.contains("\"hasRichText\":true"), "list={}", list);
            assert!(!list.contains("\"htmlFile\""), "list should omit htmlFile: {}", list);
            let detail = store.get_item_json(id1).unwrap();
            assert!(detail.contains("\"htmlFile\":\"h_rich1.html\""), "detail={}", detail);

            // 创建分组 -> 归组 -> 筛选 -> 重命名
            let g_json = store.create_group("常用代码").unwrap();
            assert!(g_json.contains("\"id\":\"grp_1\""), "g={}", g_json);
            assert_eq!(store.set_items_group(&[id1, id2], "grp_1"), 2);
            let filtered = store.query_json("", "all", "grp_1", 10, 0);
            assert!(filtered.contains("\"matched\":2"), "filtered={}", filtered);
            assert!(store.rename_group("grp_1", "工作常用"));
            assert!(store.list_groups_json().contains("工作常用"));
        }

        // 重启恢复验证完整持久化
        {
            let mut reopened = ClipboardStore::open(dir.clone());
            assert!(reopened.list_groups_json().contains("\"count\":2"));

            // 纯文本内联编辑：更新文本并自动清理旧 HTML 富文本孤儿 blob
            assert!(reopened.update_item_text(id1, "#FF6600"));
            let edited = reopened.get_item_json(id1).unwrap();
            assert!(edited.contains("\"kind\":\"color\""), "edited={}", edited);
            assert!(edited.contains("\"colorHex\":\"#FF6600\""), "edited={}", edited);
            assert!(edited.contains("\"hasRichText\":false"), "edited={}", edited);
            assert!(!html_blob.exists(), "stale rich html blob should be GCed on plain-text edit");

            // 删除分组不删除条目
            assert!(reopened.delete_group("grp_1"));
            assert!(reopened.query_json("", "all", "", 10, 0).contains("\"total\":3"));

            // 批量删除支持 skip_pinned=true 与 false
            assert_eq!(reopened.toggle_pin(id2), Some(true));
            assert_eq!(reopened.delete_items_batch(&[id2, id3], true), 1);
            assert!(reopened.query_json("", "all", "", 10, 0).contains("\"total\":2"));
            assert_eq!(reopened.delete_items_batch(&[id1, id2], false), 2);
            assert!(reopened.query_json("", "all", "", 10, 0).contains("\"total\":0"));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn excludes_pinned_items_in_non_pinned_categories_while_keeping_pinned_tab_intact() {
        let dir = make_temp_dir("exclude_pinned");
        let mut store = ClipboardStore::open(dir.clone());
        let id_pinned_text = store.add_item(0, "Pinned Alpha", "", 0, 0, "", "Code.exe", 12, 50, 30, "", "");
        let id_normal_text = store.add_item(0, "Normal Beta", "", 0, 0, "", "Notepad.exe", 11, 50, 30, "", "");
        let id_pinned_color = store.add_item(0, "#2563EB", "", 0, 0, "", "Figma.exe", 7, 50, 30, "", "");
        assert_eq!(store.toggle_pin(id_pinned_text), Some(true));
        assert_eq!(store.toggle_pin(id_pinned_color), Some(true));

        // 1. exclude_pinned=false 时，all 返回全部 3 条，pinnedCount=2, hiddenPinnedCount=0
        let all_with_pinned = store.query_json_with_options("", "all", "", 10, 0, false);
        assert!(all_with_pinned.contains("\"matched\":3"), "actual={}", all_with_pinned);
        assert!(all_with_pinned.contains("\"pinnedCount\":2"), "actual={}", all_with_pinned);
        assert!(all_with_pinned.contains("\"hiddenPinnedCount\":0"), "actual={}", all_with_pinned);

        // 2. exclude_pinned=true 时，all 与 text 仅返回非置顶项，hiddenPinnedCount=2
        let all_without_pinned = store.query_json_with_options("", "all", "", 10, 0, true);
        assert!(all_without_pinned.contains("\"total\":3"), "actual={}", all_without_pinned);
        assert!(all_without_pinned.contains("\"matched\":1"), "actual={}", all_without_pinned);
        assert!(all_without_pinned.contains("\"pinnedCount\":2"), "actual={}", all_without_pinned);
        assert!(all_without_pinned.contains("\"hiddenPinnedCount\":2"), "actual={}", all_without_pinned);
        assert!(all_without_pinned.contains("Normal Beta"), "actual={}", all_without_pinned);
        assert!(!all_without_pinned.contains("Pinned Alpha"), "actual={}", all_without_pinned);
        assert!(all_without_pinned.contains(&format!("\"id\":{}", id_normal_text)));

        let text_without_pinned = store.query_json_with_options("", "text", "", 10, 0, true);
        assert!(text_without_pinned.contains("\"matched\":1"), "actual={}", text_without_pinned);
        assert!(text_without_pinned.contains("\"hiddenPinnedCount\":2"), "actual={}", text_without_pinned);

        // 3. pinned 分类下即便传 exclude_pinned=true，依然完整保留全部置顶条目
        let pinned_tab = store.query_json_with_options("", "pinned", "", 10, 0, true);
        assert!(pinned_tab.contains("\"matched\":2"), "actual={}", pinned_tab);
        assert!(pinned_tab.contains("\"hiddenPinnedCount\":0"), "actual={}", pinned_tab);
        assert!(pinned_tab.contains("Pinned Alpha"), "actual={}", pinned_tab);
        assert!(pinned_tab.contains("#2563EB"), "actual={}", pinned_tab);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn persists_via_page_cache_and_flushes_durably_on_shutdown() {
        let dir = make_temp_dir("durable_flush");
        {
            let mut store = ClipboardStore::open(dir.clone());
            assert!(!store.is_pending_durable_sync());
            let id = store.add_item(0, "Fast Page Cache Entry", "", 0, 0, "", "Weixin.exe", 21, 50, 30, "", "");
            assert!(id > 0);
            assert!(store.is_pending_durable_sync());
            // 页缓存原子写后立即可被重启重读
            let mid_reopen = ClipboardStore::open(dir.clone());
            assert!(mid_reopen.query_json("", "all", "", 10, 0).contains("Fast Page Cache Entry"));
            // 退出前执行一次物理落盘同步并清脏标志
            store.flush_durable();
            assert!(!store.is_pending_durable_sync());
        }
        let reopened = ClipboardStore::open(dir.clone());
        assert!(reopened.query_json("", "all", "", 10, 0).contains("Fast Page Cache Entry"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gc_preserves_live_thumbnails_and_removes_orphan_thumbnails() {
        let dir = make_temp_dir("thumb_gc");
        let blobs = blobs_dir(&dir);
        fs::create_dir_all(&blobs).unwrap();

        let live_png = blobs.join("live123456.png");
        let live_thumb = blobs.join("live123456_thumb.jpg");
        let orphan_thumb = blobs.join("stale99999_thumb.jpg");
        fs::write(&live_png, b"png").unwrap();
        fs::write(&live_thumb, b"jpg").unwrap();
        fs::write(&orphan_thumb, b"orphan_jpg").unwrap();

        let mut store = ClipboardStore::open(dir.clone());
        let img_id = store.add_item(1, "", "live123456.png", 1920, 1080, "hash_live_img", "Snip.exe", 1234, 50, 30, "", "");
        let txt_id = store.add_item(0, "trigger initial gc", "", 0, 0, "", "Code.exe", 18, 50, 30, "", "");
        assert!(store.delete_item(txt_id));

        // 活跃图片及其派生 _thumb.jpg 必须保留，孤儿 _thumb.jpg 应被清理
        assert!(live_png.exists());
        assert!(live_thumb.exists());
        assert!(!orphan_thumb.exists());

        // 删除图片条目后，原图 PNG 与派生 _thumb.jpg 一并清理零残留
        assert!(store.delete_item(img_id));
        assert!(!live_png.exists());
        assert!(!live_thumb.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    fn extract_item_ids_in_order(query_json: &str) -> Vec<u64> {
        let mut ids = Vec::new();
        let needle = "\"id\":";
        let mut rest = query_json;
        while let Some(idx) = rest.find(needle) {
            let after = &rest[idx + needle.len()..];
            let end = after
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(after.len());
            if let Ok(id) = after[..end].parse::<u64>() {
                ids.push(id);
            }
            rest = &after[end..];
        }
        ids
    }

    #[test]
    fn deduplicates_same_text_with_different_html_source_url_and_gcs_stale_blob() {
        let dir = make_temp_dir("dedup_html_source_url");
        let blobs = blobs_dir(&dir);
        fs::create_dir_all(&blobs).unwrap();

        let html_v1 = blobs.join("h_page_a_0001.html");
        let html_v2 = blobs.join("h_page_b_0002.html");
        fs::write(&html_v1, b"SourceURL:https://a.example\n<b>Tools3000</b>").unwrap();
        fs::write(&html_v2, b"SourceURL:https://b.example\n<b>Tools3000</b>").unwrap();

        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        let id1 = store.add_item(0, "Tools3000", "", 0, 0, "", "chrome.exe", 9, 50, 30, "h_page_a_0001.html", "");
        let id2 = store.add_item(0, "Another item", "", 0, 0, "", "Code.exe", 12, 50, 30, "", "");
        assert_ne!(id1, id2);

        // 从不同网页复制相同纯文本（不同 HTML SourceURL 对应不同 html_rel_path）应命中去重并浮顶至第 1 位
        let id1_dup = store.add_item(0, "Tools3000", "", 0, 0, "", "msedge.exe", 9, 50, 30, "h_page_b_0002.html", "");
        assert_eq!(id1_dup, id1);

        let list = store.query_json("", "all", "", 10, 0);
        assert!(list.contains("\"total\":2"), "list={}", list);
        assert_eq!(extract_item_ids_in_order(&list), vec![id1, id2]);

        let detail = store.get_item_json(id1).unwrap();
        assert!(detail.contains("\"copyCount\":2"), "detail={}", detail);
        assert!(detail.contains("\"htmlFile\":\"h_page_b_0002.html\""), "detail={}", detail);
        assert!(detail.contains("\"sourceApp\":\"msedge.exe\""), "detail={}", detail);

        // 旧的孤儿富文本 HTML blob 必须已被 GC，新的保留
        assert!(!html_v1.exists(), "stale html_v1 should be GCed on dedup replacement");
        assert!(html_v2.exists(), "latest html_v2 must be kept");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deduplicates_crlf_and_lf_newlines_and_promotes_to_top_of_unpinned() {
        let dir = make_temp_dir("dedup_crlf_lf");
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);

        let pinned_id = store.add_item(0, "Pinned Top", "", 0, 0, "", "Code.exe", 10, 50, 30, "", "");
        assert_eq!(store.toggle_pin(pinned_id), Some(true));

        let id_crlf = store.add_item(0, "line1\r\nline2\r\nline3", "", 0, 0, "", "Notepad.exe", 0, 50, 30, "", "");
        let id_mid = store.add_item(0, "middle entry", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");

        // 相同文本仅换行符不同（\n 替换 \r\n）应去重并浮顶至未固定区第 1 位（紧跟置顶区之后）
        let id_lf = store.add_item(0, "line1\nline2\nline3", "", 0, 0, "", "WindowsTerminal.exe", 0, 50, 30, "", "");
        assert_eq!(id_lf, id_crlf);

        // 孤立 \r 也应归一化到同一指纹
        let id_cr = store.add_item(0, "line1\rline2\rline3", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        assert_eq!(id_cr, id_crlf);

        let list = store.query_json("", "all", "", 10, 0);
        assert!(list.contains("\"total\":3"), "list={}", list);
        assert_eq!(extract_item_ids_in_order(&list), vec![pinned_id, id_crlf, id_mid]);

        let detail = store.get_item_json(id_crlf).unwrap();
        assert!(detail.contains("\"copyCount\":3"), "detail={}", detail);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn migrates_legacy_duplicate_entries_idempotently_on_open() {
        use crate::storage::save_snapshot;

        let dir = make_temp_dir("legacy_migration");
        let blobs = blobs_dir(&dir);
        fs::create_dir_all(&blobs).unwrap();
        let old_html = blobs.join("h_legacy_old.html");
        let new_html = blobs.join("h_legacy_new.html");
        fs::write(&old_html, b"<span>old</span>").unwrap();
        fs::write(&new_html, b"<span>new</span>").unwrap();

        let group = ClipboardGroup {
            id: "grp_1".to_string(),
            name: "Work".to_string(),
            created_ms: 1000,
        };
        // 模拟老版本因 html_rel_path 不同与 \r\n/\n 不同产生的 2 条重复历史
        let mut e_old = ClipboardEntry {
            id: 1,
            kind: ClipKind::Text,
            text: "Alpha\r\nBeta".to_string(),
            preview: String::new(),
            image_rel_path: String::new(),
            image_width: 0,
            image_height: 0,
            content_hash: "legacy_hash_with_html_1".to_string(),
            source_app: "chrome.exe".to_string(),
            color_hex: String::new(),
            byte_size: 11,
            created_ms: 10_000,
            updated_ms: 12_000,
            pinned: true,
            copy_count: 2,
            group_id: "grp_1".to_string(),
            html_rel_path: "h_legacy_old.html".to_string(),
            rtf_rel_path: String::new(),
            search_blob_lower: String::new(),
        };
        e_old.rebuild_derived_fields();

        let mut e_new = ClipboardEntry {
            id: 2,
            kind: ClipKind::Text,
            text: "Alpha\nBeta".to_string(),
            preview: String::new(),
            image_rel_path: String::new(),
            image_width: 0,
            image_height: 0,
            content_hash: "legacy_hash_with_html_2".to_string(),
            source_app: "msedge.exe".to_string(),
            color_hex: String::new(),
            byte_size: 10,
            created_ms: 20_000,
            updated_ms: 30_000,
            pinned: false,
            copy_count: 3,
            group_id: String::new(),
            html_rel_path: "h_legacy_new.html".to_string(),
            rtf_rel_path: String::new(),
            search_blob_lower: String::new(),
        };
        e_new.rebuild_derived_fields();

        save_snapshot(&dir, 3, 2, &[group], &[e_old, e_new]).unwrap();

        {
            let store = ClipboardStore::open_with_dedup(dir.clone(), true);
            let list = store.query_json("", "all", "", 10, 0);
            assert!(list.contains("\"total\":1"), "list={}", list);
            assert!(list.contains("\"pinned\":true"), "must preserve pinned: {}", list);
            assert!(list.contains("\"groupId\":\"grp_1\""), "must preserve group_id: {}", list);
            assert!(list.contains("\"copyCount\":5"), "must sum copy_count 2+3=5: {}", list);
            assert!(list.contains("\"updatedAt\":30000"), "must preserve max updated_ms: {}", list);
            assert!(!old_html.exists(), "old orphan rich html should be GCed");
            assert!(new_html.exists(), "latest rich html should be preserved");
        }

        // 再次打开必须幂等（不再改动 copy_count 且无多余脏写标记）
        {
            let reopened = ClipboardStore::open_with_dedup(dir.clone(), true);
            assert!(!reopened.is_pending_durable_sync());
            let list = reopened.query_json("", "all", "", 10, 0);
            assert!(list.contains("\"total\":1"), "list={}", list);
            assert!(list.contains("\"copyCount\":5"), "idempotent reopen copyCount: {}", list);
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn merges_conflict_on_update_item_text_and_respects_dedup_disabled() {
        let dir = make_temp_dir("edit_conflict_and_dedup_toggle");
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        let _ = store.create_group("Fav");
        let id1 = store.add_item(0, "Target Content", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        assert_eq!(store.toggle_pin(id1), Some(true));
        assert_eq!(store.set_items_group(&[id1], "grp_1"), 1);
        let id2 = store.add_item(0, "Draft Content", "", 0, 0, "", "Notepad.exe", 0, 50, 30, "", "");

        // 编辑 id2 使其与 id1 文本冲突（换行不同也应归一化识别冲突），安全合重并保留 pinned / group / copy_count
        assert!(store.update_item_text(id2, "Target Content"));
        let list = store.query_json("", "all", "", 10, 0);
        assert!(list.contains("\"total\":1"), "list={}", list);
        let detail = store.get_item_json(id2).unwrap();
        assert!(detail.contains("\"pinned\":true"), "detail={}", detail);
        assert!(detail.contains("\"groupId\":\"grp_1\""), "detail={}", detail);
        assert!(detail.contains("\"copyCount\":2"), "detail={}", detail);

        // 关闭去重开关后，允许保留完全相同的重复条目
        store.set_dedup_enabled(false);
        let id3 = store.add_item(0, "Repeat Allowed", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        let id4 = store.add_item(0, "Repeat Allowed", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        assert_ne!(id3, id4);
        assert!(store.query_json("", "all", "", 10, 0).contains("\"total\":3"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn touch_item_refreshes_updated_ms_and_promotes_to_top() {
        let dir = make_temp_dir("touch_promote");
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);

        let id1 = store.add_item(0, "First item", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        let id2 = store.add_item(0, "Second item", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        let id3 = store.add_item(0, "Third item", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");

        let before = store.query_json("", "all", "", 10, 0);
        assert_eq!(extract_item_ids_in_order(&before), vec![id3, id2, id1]);

        // touch id1（now_ms = 0 自动单调浮顶至未固定区第 1 位）
        assert!(store.touch_item(id1, 0));
        let after = store.query_json("", "all", "", 10, 0);
        assert_eq!(extract_item_ids_in_order(&after), vec![id1, id3, id2]);

        // 显式指定更大的 now_ms 浮顶 id2，并验证持久化生效
        let explicit_ts = now_epoch_ms().saturating_add(60_000);
        assert!(store.touch_item(id2, explicit_ts));
        let after_explicit = store.query_json("", "all", "", 10, 0);
        assert_eq!(extract_item_ids_in_order(&after_explicit), vec![id2, id1, id3]);
        assert!(store.get_item_json(id2).unwrap().contains(&format!("\"updatedAt\":{}", explicit_ts)));
        assert!(!store.touch_item(999_999, 0));

        let reopened = ClipboardStore::open_with_dedup(dir.clone(), true);
        let reopened_list = reopened.query_json("", "all", "", 10, 0);
        assert_eq!(extract_item_ids_in_order(&reopened_list), vec![id2, id1, id3]);

        let _ = fs::remove_dir_all(&dir);
    }
}
