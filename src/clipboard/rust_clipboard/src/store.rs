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

        // 去重浮顶（第 1 层：全历史归一化内容指纹；第 2 层：短时间窗 650ms 上游清洗二段写回就地合并）
        if self.dedup_enabled {
            let matched_idx = self
                .entries
                .iter()
                .position(|e| {
                    e.kind == kind && !e.content_hash.is_empty() && e.content_hash == content_hash
                })
                .or_else(|| {
                    if kind != ClipKind::Text {
                        return None;
                    }
                    let (idx, latest) = self
                        .entries
                        .iter()
                        .enumerate()
                        .filter(|(_, e)| !e.pinned && e.kind == ClipKind::Text)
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
            note: String::new(),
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
        let mut note_hits: Vec<&ClipboardEntry> = Vec::new();
        let mut body_hits: Vec<&ClipboardEntry> = Vec::new();
        for entry in &self.entries {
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

    fn set_item_note(&mut self, id: u64, raw_note: &str) -> bool {
        let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) else { return false; };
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
            if entry.content_hash.eq_ignore_ascii_case(key) && entry.note != norm {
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
                    if let Some(raw_img_file) = item.get("imageFile").and_then(|v| v.as_str()) {
                        if has_path_traversal_or_invalid_blob_name(raw_img_file) {
                            continue;
                        }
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
                        e.kind == ClipKind::Image
                            && !e.content_hash.is_empty()
                            && e.content_hash == content_hash
                    }) {
                        if pinned && !existing.pinned {
                            existing.pinned = true;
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
                        copy_count,
                        group_id: resolved_group_id,
                        html_rel_path: String::new(),
                        rtf_rel_path: String::new(),
                        note: crate::model::normalize_note(item.get("note").and_then(|v| v.as_str()).unwrap_or("")),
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
                        e.kind == kind
                            && !e.content_hash.is_empty()
                            && e.content_hash == content_hash
                    }) {
                        if pinned && !existing.pinned {
                            existing.pinned = true;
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
                        if let Some(html_b64) = item.get("htmlBase64").and_then(|v| v.as_str()) {
                            if let Ok(bytes) = base64_decode(html_b64, MAX_TEXT_BYTES) {
                                if !bytes.is_empty() {
                                    let h = fnv1a_128_hex(&bytes);
                                    let fname = format!("h_imp_{}.html", &h[..16]);
                                    if write_safe_blob(&blobs, &fname, &bytes).is_ok() {
                                        html_rel_path = fname;
                                    }
                                }
                            }
                        }
                        if let Some(rtf_b64) = item.get("rtfBase64").and_then(|v| v.as_str()) {
                            if let Ok(bytes) = base64_decode(rtf_b64, MAX_TEXT_BYTES) {
                                if !bytes.is_empty() {
                                    let h = fnv1a_128_hex(&bytes);
                                    let fname = format!("r_imp_{}.rtf", &h[..16]);
                                    if write_safe_blob(&blobs, &fname, &bytes).is_ok() {
                                        rtf_rel_path = fname;
                                    }
                                }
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
                        copy_count,
                        group_id: resolved_group_id,
                        html_rel_path, rtf_rel_path,
                        note: crate::model::normalize_note(item.get("note").and_then(|v| v.as_str()).unwrap_or("")),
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
            note: String::new(),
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
            note: String::new(),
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

    #[test]
    fn filtered_backup_export_enforces_mece_types_image_size_guards_and_no_file_read() {
        let dir = make_temp_dir("backup_filter_export");
        let blobs = blobs_dir(&dir);
        fs::create_dir_all(&blobs).unwrap();

        let small_png = b"\x89PNG\r\n\x1a\nSMALL_IMAGE_PAYLOAD_1234";
        let big_png = vec![0xABu8; 4096];
        fs::write(blobs.join("small_img.png"), small_png).unwrap();
        fs::write(blobs.join("big_img.png"), &big_png).unwrap();
        fs::write(blobs.join("rich_a.html"), b"<b>Hello Rich</b>").unwrap();

        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        let g_json = store.create_group("设计素材").unwrap();
        assert!(g_json.contains("\"id\":\"grp_1\""));

        let id_txt = store.add_item(0, "Tools3000 统一备份", "", 0, 0, "", "Code.exe", 0, 50, 30, "rich_a.html", "");
        let id_col = store.add_item(0, "#2563EB", "", 0, 0, "", "Figma.exe", 0, 50, 30, "", "");
        let id_img_small = store.add_item(1, "", "small_img.png", 320, 180, "hash_small", "Snip.exe", small_png.len() as u64, 50, 30, "", "");
        let _id_img_big = store.add_item(1, "", "big_img.png", 1920, 1080, "hash_big", "Snip.exe", big_png.len() as u64, 50, 30, "", "");
        // 文件类型指向一个并不存在的巨大路径，验证仅导出路径元数据绝不读取实体文件
        let _id_file = store.add_item(2, "Z:\\nonexistent\\huge_4gb_video.mkv", "", 0, 0, "", "explorer.exe", 0, 50, 30, "", "");

        assert_eq!(store.toggle_pin(id_col), Some(true));
        assert_eq!(store.set_items_group(&[id_txt, id_img_small], "grp_1"), 2);

        // 1. 仅勾选 text + color：0 图片、0 文件泄漏
        let text_color_json = store.export_filtered_json(true, true, false, false, 2048, 8192, 500);
        let parsed = parse_json(&text_color_json).expect("valid json");
        let counts = parsed.get("counts").unwrap();
        assert_eq!(counts.get("text").and_then(|v| v.as_u64()), Some(1));
        assert_eq!(counts.get("color").and_then(|v| v.as_u64()), Some(1));
        assert_eq!(counts.get("image").and_then(|v| v.as_u64()), Some(0));
        assert_eq!(counts.get("file").and_then(|v| v.as_u64()), Some(0));
        assert!(!text_color_json.contains("imageBase64"));
        assert!(!text_color_json.contains("huge_4gb_video.mkv"));
        assert!(text_color_json.contains("htmlBase64"));

        // 2. 仅勾选 text（不勾 color）：严禁夹带 Color 条目
        let text_only_json = store.export_filtered_json(true, false, false, false, 2048, 8192, 500);
        let p_text = parse_json(&text_only_json).expect("valid json");
        assert_eq!(p_text.get("counts").unwrap().get("text").and_then(|v| v.as_u64()), Some(1));
        assert_eq!(p_text.get("counts").unwrap().get("color").and_then(|v| v.as_u64()), Some(0));
        assert!(!text_only_json.contains("#2563EB"));

        // 3. 全选但单图上限 1024B：小图导出、大图安全跳过计入 skippedImages=1，文件仅导出路径
        let all_json = store.export_filtered_json(true, true, true, true, 1024, 8192, 500);
        let p_all = parse_json(&all_json).expect("valid json");
        let c_all = p_all.get("counts").unwrap();
        assert_eq!(c_all.get("text").and_then(|v| v.as_u64()), Some(1));
        assert_eq!(c_all.get("color").and_then(|v| v.as_u64()), Some(1));
        assert_eq!(c_all.get("image").and_then(|v| v.as_u64()), Some(1));
        assert_eq!(c_all.get("file").and_then(|v| v.as_u64()), Some(1));
        assert_eq!(c_all.get("skippedImages").and_then(|v| v.as_u64()), Some(1));
        assert!(all_json.contains("huge_4gb_video.mkv"));

        // 4. 往返导入到全新空库：验证图片字节、富文本 HTML、分组映射与置顶态 100% 还原 + 幂等去重
        let dir_dest = make_temp_dir("backup_filter_import_dest");
        {
            let mut dest = ClipboardStore::open_with_dedup(dir_dest.clone(), true);
            let imported = dest
                .import_filtered_json(&all_json, true, true, true, true)
                .expect("import ok");
            assert_eq!(imported, 4);

            // 再次重复导入同一包：幂等去重，新增 0 条
            let dup_imported = dest
                .import_filtered_json(&all_json, true, true, true, true)
                .expect("idempotent reimport ok");
            assert_eq!(dup_imported, 0);

            let stats = dest.stats_json();
            assert!(stats.contains("\"totalCount\":4"), "stats={}", stats);
            assert!(stats.contains("\"pinnedCount\":1"), "stats={}", stats);
            assert!(stats.contains("\"groupCount\":1"), "stats={}", stats);
            assert!(stats.contains("\"imageCount\":1"), "stats={}", stats);
            assert!(stats.contains("\"filesCount\":1"), "stats={}", stats);
            assert!(stats.contains("\"colorCount\":1"), "stats={}", stats);

            let groups_json = dest.list_groups_json();
            assert!(groups_json.contains("设计素材"), "groups={}", groups_json);
            assert!(groups_json.contains("\"count\":2"), "groups={}", groups_json);

            // 验证导入的图片落盘字节与原图逐字节一致
            let img_query = dest.query_json("", "image", "", 10, 0);
            let img_parsed = parse_json(&img_query).unwrap();
            let img_file = img_parsed
                .get("items")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
                .and_then(|o| o.get("imageFile"))
                .and_then(|v| v.as_str())
                .unwrap();
            let restored_bytes = fs::read(blobs_dir(&dir_dest).join(img_file)).unwrap();
            assert_eq!(restored_bytes.as_slice(), small_png);
        }

        // 重启目标库确认持久化落盘无损
        {
            let reopened = ClipboardStore::open_with_dedup(dir_dest.clone(), true);
            assert!(reopened.stats_json().contains("\"totalCount\":4"));
        }

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dir_dest);
    }

    #[test]
    fn filtered_backup_import_blocks_path_traversal_and_malicious_extensions() {
        let dir = make_temp_dir("backup_traversal_block");
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        let payload = format!(
            "{{\"version\":1,\"groups\":[],\"entries\":[\
                {{\"kind\":\"image\",\"imageFile\":\"../../evil.png\",\"imageExt\":\"png\",\"imageBase64\":\"{}\"}},\
                {{\"kind\":\"image\",\"imageExt\":\"../exe\",\"imageBase64\":\"{}\"}},\
                {{\"kind\":\"image\",\"imageExt\":\"bat\",\"imageBase64\":\"{}\"}},\
                {{\"kind\":\"text\",\"text\":\"Safe Entry\"}}\
            ]}}",
            base64_encode(b"bad1"),
            base64_encode(b"bad2"),
            base64_encode(b"bad3"),
        );

        let imported = store
            .import_filtered_json(&payload, true, true, true, true)
            .expect("safe entries still succeed while malicious ones blocked");
        assert_eq!(imported, 1);
        assert!(store.stats_json().contains("\"imageCount\":0"));
        assert!(store.stats_json().contains("\"textCount\":1"));
        assert!(!dir.join("evil.png").exists());
        assert!(!dir.parent().unwrap().join("evil.png").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn filtered_backup_enforces_total_image_budget_and_selective_import_scope() {
        let dir_src = make_temp_dir("backup_budget_src");
        let dir_dst = make_temp_dir("backup_budget_dst");
        let blobs = blobs_dir(&dir_src);
        fs::create_dir_all(&blobs).unwrap();

        let img1 = vec![0x11u8; 600];
        let img2 = vec![0x22u8; 600];
        fs::write(blobs.join("img1.png"), &img1).unwrap();
        fs::write(blobs.join("img2.png"), &img2).unwrap();

        let mut src = ClipboardStore::open_with_dedup(dir_src.clone(), true);
        src.add_item(0, "Plain text note", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        src.add_item(0, "#EF4444", "", 0, 0, "", "Figma.exe", 0, 50, 30, "", "");
        src.add_item(1, "", "img1.png", 100, 100, "h_img_1", "Snip.exe", 600, 50, 30, "", "");
        src.add_item(1, "", "img2.png", 100, 100, "h_img_2", "Snip.exe", 600, 50, 30, "", "");
        src.add_item(2, "D:\\work\\spec.pdf", "", 0, 0, "", "explorer.exe", 0, 50, 30, "", "");

        // 单图上限 1000B 但总图片预算仅 1000B：第 1 张通过，第 2 张超累计预算被跳过
        let exported = src.export_filtered_json(true, true, true, true, 1000, 1000, 500);
        let parsed = parse_json(&exported).unwrap();
        let counts = parsed.get("counts").unwrap();
        assert_eq!(counts.get("image").and_then(|v| v.as_u64()), Some(1));
        assert_eq!(counts.get("skippedImages").and_then(|v| v.as_u64()), Some(1));

        // 目标库选择性导入：仅勾选 text + color，严禁导入 image 或 files
        let mut dst = ClipboardStore::open_with_dedup(dir_dst.clone(), true);
        let imported = dst
            .import_filtered_json(&exported, true, true, false, false)
            .expect("selective import ok");
        assert_eq!(imported, 2);
        let stats = dst.stats_json();
        assert!(stats.contains("\"textCount\":1"), "stats={}", stats);
        assert!(stats.contains("\"colorCount\":1"), "stats={}", stats);
        assert!(stats.contains("\"imageCount\":0"), "stats={}", stats);
        assert!(stats.contains("\"filesCount\":0"), "stats={}", stats);

        let _ = fs::remove_dir_all(&dir_src);
        let _ = fs::remove_dir_all(&dir_dst);
    }
}
