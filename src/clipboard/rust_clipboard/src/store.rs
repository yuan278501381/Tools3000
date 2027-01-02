// ─────────────────────────────────────────────────────────────────────────────
// store.rs — 剪贴板百万级 SQLite WAL + 混合 FTS5 存储、去重、配额与分页查询引擎
// ─────────────────────────────────────────────────────────────────────────────

use crate::blob_store::{
    gc_unreferenced_blobs_by_set, measure_blob_disk_bytes, remove_blob_and_thumb_exact,
};
use crate::db::{
    adjust_blob_disk_bytes, alloc_next_id_tx, collect_all_referenced_blobs_lower,
    delete_entry_fts_tx, estimate_total_disk_bytes, get_meta_u64, insert_or_replace_entry_tx,
    is_blob_still_referenced, load_all_groups, monotonic_now_ms_db, open_and_initialize_db,
    row_to_full_entry, row_to_list_summary, set_meta_u64, ListEntrySummary, ENTRY_FULL_COLUMNS,
    ENTRY_LIST_COLUMNS,
};
use crate::fts::{
    parse_query_terms, plan_search_acceleration, verify_entry_matches_terms, SearchAcceleration,
};
use crate::model::{
    compute_text_content_hash, detect_color_hex, fnv1a_128_hex, normalize_note, now_epoch_ms,
    push_json_str, sanitize_blob_filename, sanitize_group_name, ClipKind, ClipboardEntry,
    ClipboardGroup, MAX_GROUPS, MAX_TEXT_BYTES,
};
use crate::storage::blobs_dir;
use rusqlite::{params, Connection, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// 非零有限容量模式下允许的最小/最大历史条数（`0` 表示无限制）。
pub const MIN_CLIPBOARD_MAX_ITEMS: u32 = 20;
pub const MAX_CLIPBOARD_MAX_ITEMS: u32 = 1_000_000;
/// 图片磁盘总配额默认上限（MB；`0` 表示无限制）。
pub const DEFAULT_IMAGE_STORAGE_QUOTA_MB: u32 = 1024;
pub const MAX_IMAGE_STORAGE_QUOTA_MB: u32 = 51_200;

static GLOBAL_DEDUP_ENABLED: AtomicBool = AtomicBool::new(true);
static GLOBAL_IMAGE_STORAGE_QUOTA_MB: AtomicU32 = AtomicU32::new(DEFAULT_IMAGE_STORAGE_QUOTA_MB);
static ACTIVE_STORE_WEAK: OnceLock<Mutex<Weak<Mutex<StoreInner>>>> = OnceLock::new();

fn active_store_slot() -> &'static Mutex<Weak<Mutex<StoreInner>>> {
    ACTIVE_STORE_WEAK.get_or_init(|| Mutex::new(Weak::new()))
}

pub fn set_global_dedup_enabled(enabled: bool) {
    GLOBAL_DEDUP_ENABLED.store(enabled, Ordering::Release);
    if let Ok(guard) = active_store_slot().lock()
        && let Some(arc) = guard.upgrade()
        && let Ok(mut inner) = arc.lock()
    {
        inner.dedup_enabled = enabled;
    }
}

pub fn set_global_trash_policy(retention_days: u32, max_items: usize) {
    let (d, m) = crate::trash::store_global_trash_policy(retention_days, max_items);
    if let Ok(guard) = active_store_slot().lock()
        && let Some(arc) = guard.upgrade()
        && let Ok(mut inner) = arc.lock()
    {
        inner.set_trash_policy(d, m);
    }
}

pub fn set_global_image_storage_quota_mb(quota_mb: u32) {
    let clamped = quota_mb.min(MAX_IMAGE_STORAGE_QUOTA_MB);
    GLOBAL_IMAGE_STORAGE_QUOTA_MB.store(clamped, Ordering::Release);
    if let Ok(guard) = active_store_slot().lock()
        && let Some(arc) = guard.upgrade()
        && let Ok(mut inner) = arc.lock()
    {
        inner.image_storage_quota_mb = clamped;
    }
}

pub fn touch_active_store_item(id: u64, now_ms: u64) -> bool {
    let upgraded = active_store_slot()
        .lock()
        .ok()
        .and_then(|weak| weak.upgrade());
    if let Some(arc) = upgraded
        && let Ok(mut inner) = arc.lock()
    {
        return inner.touch_item(id, now_ms);
    }
    false
}

pub(crate) struct StoreInner {
    pub(crate) data_dir: PathBuf,
    pub(crate) conn: Connection,
    pub(crate) pending_durable_sync: bool,
    pub(crate) initial_blob_gc_done: bool,
    pub(crate) dedup_enabled: bool,
    pub(crate) trash_retention_days: u32,
    pub(crate) trash_max_items: usize,
    pub(crate) image_storage_quota_mb: u32,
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
        let (trash_retention_days, trash_max_items) = crate::trash::global_trash_policy();
        let image_storage_quota_mb = GLOBAL_IMAGE_STORAGE_QUOTA_MB.load(Ordering::Acquire);
        let conn = open_and_initialize_db(
            &data_dir,
            dedup_enabled,
            trash_retention_days,
            trash_max_items,
        )
        .unwrap_or_else(|_| {
            // 极端目录只读兜底：降级内存连接避免主进程崩溃
            let mem = Connection::open_in_memory().expect("sqlite in-memory fallback");
            let _ = open_and_initialize_db(
                &std::env::temp_dir().join("tools3000_clip_fallback"),
                dedup_enabled,
                trash_retention_days,
                trash_max_items,
            );
            mem
        });
        let inner = StoreInner {
            data_dir,
            conn,
            pending_durable_sync: false,
            initial_blob_gc_done: false,
            dedup_enabled,
            trash_retention_days,
            trash_max_items,
            image_storage_quota_mb,
        };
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

    pub fn set_image_storage_quota_mb(&mut self, quota_mb: u32) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.image_storage_quota_mb = quota_mb.min(MAX_IMAGE_STORAGE_QUOTA_MB);
        }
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
                "{\"total\":0,\"matched\":0,\"pinnedCount\":0,\"hiddenPinnedCount\":0,\"trashCount\":0,\"offset\":0,\"limit\":0,\"items\":[]}"
                    .to_string()
            })
    }

    pub fn get_item_json(&self, id: u64) -> Option<String> {
        self.inner.lock().ok()?.get_item_json(id)
    }

    /// 批量一次查询指定条目集合对应的非空 `html_rel_path`，消除 `hydrate_snapshot_rich_text_html_files` 的 N+1 查库。
    pub fn resolve_html_files_by_ids(&self, ids: &[u64]) -> HashMap<u64, String> {
        self.inner
            .lock()
            .map(|inner| inner.resolve_html_files_by_ids(ids))
            .unwrap_or_default()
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
        self.inner
            .lock()
            .map(|mut inner| inner.update_item_text(id, raw_text))
            .unwrap_or(false)
    }

    pub fn set_item_note(&mut self, id: u64, raw_note: &str) -> bool {
        self.inner
            .lock()
            .map(|mut inner| inner.set_item_note(id, raw_note))
            .unwrap_or(false)
    }

    pub fn set_note_by_content_hash(&mut self, content_hash: &str, raw_note: &str) -> u32 {
        self.inner
            .lock()
            .map(|mut inner| inner.set_note_by_content_hash(content_hash, raw_note))
            .unwrap_or(0)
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

    /// 按条数、天数及图片总磁盘配额（MB；0=无限制）执行淘汰。
    pub fn prune_with_image_quota(
        &mut self,
        max_items: u32,
        max_days: u32,
        max_image_storage_mb: u32,
    ) -> u32 {
        self.inner
            .lock()
            .map(|mut inner| {
                inner.image_storage_quota_mb = max_image_storage_mb.min(MAX_IMAGE_STORAGE_QUOTA_MB);
                inner.prune(max_items, max_days)
            })
            .unwrap_or(0)
    }

    pub fn stats_json(&self) -> String {
        self.inner
            .lock()
            .map(|inner| inner.stats_json())
            .unwrap_or_else(|_| {
                "{\"totalCount\":0,\"pinnedCount\":0,\"trashCount\":0,\"trashRetentionDays\":7,\"groupCount\":0,\"textCount\":0,\"imageCount\":0,\"filesCount\":0,\"colorCount\":0,\"contentBytes\":0,\"diskBytes\":0,\"imageDiskBytes\":0,\"dataDir\":\"\"}".to_string()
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

    /// 获取符合 DLP TTL 过期截止时间的活跃条目 ID（使用索引筛选，零全量 JSON 序列化）。
    pub fn collect_expired_active_ids(&self, cutoff_ms: u64, max_batch: usize) -> Vec<u64> {
        self.inner
            .lock()
            .map(|inner| inner.collect_expired_active_ids(cutoff_ms, max_batch))
            .unwrap_or_default()
    }

    /// 优雅停机关闭 SQLite 文件句柄（先截断合并 WAL，再用纯内存空连接置换以立即释放 OS 文件锁，供退出/探测清理使用）。
    pub fn close_for_shutdown(&self) {
        if let Ok(mut inner) = self.inner.lock() {
            let _ = inner.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            inner.pending_durable_sync = false;
            if let Ok(mem) = Connection::open_in_memory() {
                inner.conn = mem;
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn is_pending_durable_sync(&self) -> bool {
        self.inner
            .lock()
            .map(|inner| inner.pending_durable_sync)
            .unwrap_or(false)
    }

    /// 供百万级压测/迁移单测使用：单事务批量灌入多条纯文本条目（免逐条事务开销）。
    #[cfg(test)]
    pub(crate) fn bulk_insert_text_for_bench(&mut self, items: &[(String, String, u64)]) -> usize {
        self.inner
            .lock()
            .map(|mut inner| inner.bulk_insert_text_for_bench(items))
            .unwrap_or(0)
    }
}

impl StoreInner {
    /// 精准清理候选已删/被替换 Blob 文件（O(1) 索引判重 + unlink）；首次回收顺带执行一次历史孤儿 GC。
    pub(crate) fn cleanup_candidate_blobs(&mut self, candidates: &[String]) {
        let blobs_root = blobs_dir(&self.data_dir);
        let mut freed_bytes = 0u64;
        let mut seen = HashSet::new();

        for raw in candidates {
            let safe = sanitize_blob_filename(raw);
            if safe.is_empty() || !seen.insert(safe.to_ascii_lowercase()) {
                continue;
            }
            if !is_blob_still_referenced(&self.conn, &safe) {
                freed_bytes =
                    freed_bytes.saturating_add(remove_blob_and_thumb_exact(&blobs_root, &safe));
            }
        }
        if freed_bytes > 0 {
            adjust_blob_disk_bytes(&self.conn, -(freed_bytes as i64));
        }
        if !self.initial_blob_gc_done {
            let referenced = collect_all_referenced_blobs_lower(&self.conn);
            let remaining = gc_unreferenced_blobs_by_set(&self.data_dir, &referenced);
            let _ = set_meta_u64(&self.conn, "blob_disk_bytes", remaining);
            self.initial_blob_gc_done = true;
        }
    }

    fn touch_item(&mut self, id: u64, now_ms: u64) -> bool {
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
            return false;
        }
        let target_ms = if now_ms > 0 {
            now_ms
        } else {
            monotonic_now_ms_db(&self.conn, now_epoch_ms())
        };
        if self
            .conn
            .execute(
                "UPDATE entries SET updated_ms = ?1 WHERE id = ?2 AND deleted_at_ms = 0",
                params![target_ms as i64, id as i64],
            )
            .is_ok()
        {
            self.pending_durable_sync = true;
            true
        } else {
            false
        }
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
        let now = monotonic_now_ms_db(&self.conn, now_epoch_ms());
        let blobs_root = blobs_dir(&self.data_dir);

        // 统计新入库条目带来的实际新增 Blob 字节数
        let mut added_blob_bytes = 0u64;
        for rel in [&image_rel_path, &html_rel_path, &rtf_rel_path] {
            if !rel.is_empty() && !is_blob_still_referenced(&self.conn, rel) {
                added_blob_bytes =
                    added_blob_bytes.saturating_add(measure_blob_disk_bytes(&blobs_root, rel));
            }
        }

        // 1. 去重浮顶（O(log N) 精确索引 + 650ms 上游清洗二段写回就地合并）
        if self.dedup_enabled {
            let dup_sql = format!(
                "SELECT {ENTRY_FULL_COLUMNS} FROM entries \
                 WHERE deleted_at_ms = 0 AND kind = ?1 AND content_hash = ?2 \
                 LIMIT 1"
            );
            let mut matched = self
                .conn
                .query_row(&dup_sql, params![kind as u8 as i64, content_hash], row_to_full_entry)
                .optional()
                .ok()
                .flatten();

            if matched.is_none() && kind == ClipKind::Text {
                let latest_sql = format!(
                    "SELECT {ENTRY_FULL_COLUMNS} FROM entries \
                     WHERE deleted_at_ms = 0 AND pinned = 0 AND kind = 0 \
                     ORDER BY updated_ms DESC, id DESC LIMIT 1"
                );
                if let Ok(Some(latest)) = self
                    .conn
                    .query_row(&latest_sql, [], row_to_full_entry)
                    .optional()
                    && crate::dedup::should_coalesce_rapid_text_rewrite(
                        &latest.text,
                        &latest.source_app,
                        latest.updated_ms,
                        latest.pinned,
                        &text,
                        source_app,
                        now,
                    )
                {
                    matched = Some(latest);
                }
            }

            if let Some(mut existing) = matched {
                let mut replaced_blobs = Vec::new();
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
                        replaced_blobs.push(existing.image_rel_path.clone());
                    }
                    existing.image_rel_path = image_rel_path;
                }
                if !html_rel_path.is_empty() {
                    if !existing.html_rel_path.is_empty() && existing.html_rel_path != html_rel_path
                    {
                        replaced_blobs.push(existing.html_rel_path.clone());
                    }
                    existing.html_rel_path = html_rel_path;
                }
                if !rtf_rel_path.is_empty() {
                    if !existing.rtf_rel_path.is_empty() && existing.rtf_rel_path != rtf_rel_path {
                        replaced_blobs.push(existing.rtf_rel_path.clone());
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

                let Ok(tx) = self.conn.transaction() else {
                    return 0;
                };
                if insert_or_replace_entry_tx(&tx, &existing).is_err() {
                    return 0;
                }
                if kind == ClipKind::Image && replace_same_group && !source_group_key.is_empty() {
                    let dropped =
                        delete_other_same_group_unpinned_tx(&tx, id, &source_group_key);
                    replaced_blobs.extend(dropped);
                }
                if tx.commit().is_err() {
                    return 0;
                }
                if added_blob_bytes > 0 {
                    adjust_blob_disk_bytes(&self.conn, added_blob_bytes as i64);
                }
                self.pending_durable_sync = true;
                if !replaced_blobs.is_empty() {
                    self.cleanup_candidate_blobs(&replaced_blobs);
                }
                return id;
            }
        }

        // 2. 同底图原位覆盖策略（replace_base，O(log N) 索引命中）
        if kind == ClipKind::Image && replace_same_group && !source_group_key.is_empty() {
            let group_sql = format!(
                "SELECT {ENTRY_FULL_COLUMNS} FROM entries \
                 WHERE deleted_at_ms = 0 AND kind = 1 AND source_group_key = ?1 \
                 ORDER BY updated_ms DESC, id DESC LIMIT 1"
            );
            if let Ok(Some(mut master)) = self
                .conn
                .query_row(&group_sql, params![source_group_key], row_to_full_entry)
                .optional()
            {
                let mut replaced_blobs = Vec::new();
                if !master.image_rel_path.is_empty() && master.image_rel_path != image_rel_path {
                    replaced_blobs.push(master.image_rel_path.clone());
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
                let master_id = master.id;

                let Ok(tx) = self.conn.transaction() else {
                    return 0;
                };
                if insert_or_replace_entry_tx(&tx, &master).is_err() {
                    return 0;
                }
                let dropped =
                    delete_other_same_group_unpinned_tx(&tx, master_id, &source_group_key);
                replaced_blobs.extend(dropped);
                if tx.commit().is_err() {
                    return 0;
                }
                if added_blob_bytes > 0 {
                    adjust_blob_disk_bytes(&self.conn, added_blob_bytes as i64);
                }
                self.pending_durable_sync = true;
                if !replaced_blobs.is_empty() {
                    self.cleanup_candidate_blobs(&replaced_blobs);
                }
                return master_id;
            }
        }

        // 3. 新条目入库（单行 O(log N) WAL 事务 + FTS5 同步）
        if kind == ClipKind::Image && text.is_empty() {
            text = format!("Image {}x{}", image_width, image_height);
        }
        let Ok(tx) = self.conn.transaction() else {
            return 0;
        };
        let Ok(id) = alloc_next_id_tx(&tx) else {
            return 0;
        };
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
        if insert_or_replace_entry_tx(&tx, &entry).is_err() || tx.commit().is_err() {
            return 0;
        }
        if added_blob_bytes > 0 {
            adjust_blob_disk_bytes(&self.conn, added_blob_bytes as i64);
        }
        self.pending_durable_sync = true;

        let _ = self.apply_retention(max_items, max_days, now);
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

        let sql = if from_trash {
            "SELECT id, pinned, image_rel_path FROM entries WHERE deleted_at_ms > 0 AND kind = 1 AND image_rel_path != ''"
        } else {
            "SELECT id, pinned, image_rel_path FROM entries WHERE deleted_at_ms = 0 AND kind = 1 AND image_rel_path != ''"
        };

        if let Ok(mut stmt) = self.conn.prepare(sql)
            && let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?.max(0) as u64,
                    r.get::<_, i64>(1)? != 0,
                    r.get::<_, String>(2)?,
                ))
            })
        {
            for (id, pinned, img) in rows.flatten() {
                let matched = if from_trash {
                    target.is_empty() || target.contains(&id)
                } else {
                    target.contains(&id) && !(skip_pinned && pinned)
                };
                if matched {
                    to_remove_ids.insert(id);
                    if seen_names.insert(img.to_ascii_lowercase()) {
                        candidates.push(img);
                    }
                }
            }
        }

        if candidates.is_empty() {
            return "[]".to_string();
        }

        let mut still_active: HashSet<String> = HashSet::new();
        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT id, image_rel_path FROM entries WHERE deleted_at_ms = 0 AND kind = 1 AND image_rel_path != ''",
        ) && let Ok(rows) = stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?.max(0) as u64, r.get::<_, String>(1)?))
        }) {
            for (id, img) in rows.flatten() {
                if !to_remove_ids.contains(&id) {
                    still_active.insert(img.to_ascii_lowercase());
                }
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

        if let Ok(mut stmt) = self.conn.prepare(
            "SELECT pinned, image_rel_path FROM entries WHERE deleted_at_ms = 0 AND kind = 1 AND image_rel_path != ''",
        ) && let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)? != 0, r.get::<_, String>(1)?)))
        {
            for (pinned, img) in rows.flatten() {
                if keep_pinned && pinned {
                    kept_active.insert(img.to_ascii_lowercase());
                } else if seen_names.insert(img.to_ascii_lowercase()) {
                    candidates.push(img);
                }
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
        let terms = parse_query_terms(query);
        let kind_filter = filter_kind.trim().to_ascii_lowercase();
        let group_filter = group_id.trim();
        let cap = if limit == 0 { 100 } else { limit.min(5000) };
        let should_exclude_pinned = exclude_pinned && kind_filter != "pinned";

        let active_total: usize = self
            .conn
            .query_row("SELECT COUNT(*) FROM entries WHERE deleted_at_ms = 0", [], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap_or(0)
            .max(0) as usize;
        let total_pinned: usize = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM entries WHERE deleted_at_ms = 0 AND pinned = 1",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap_or(0)
            .max(0) as usize;
        let trash_count = self.count_live_trash(now_epoch_ms() as i64);

        let kind_sql = match kind_filter.as_str() {
            "pinned" => " AND e.pinned = 1",
            "text" => " AND (e.kind = 0 OR e.kind = 3)",
            "image" => " AND e.kind = 1",
            "files" | "file" => " AND e.kind = 2",
            "color" => " AND e.kind = 3",
            _ => "",
        };

        // 快路径：无搜索词 -> 100% SQLite 覆盖索引有序分页（100 万条毫秒级返回）
        if terms.is_empty() {
            let group_clause = if group_filter.is_empty() {
                ""
            } else {
                " AND e.group_id = ?1"
            };
            let excl_clause = if should_exclude_pinned {
                " AND e.pinned = 0"
            } else {
                ""
            };

            let count_sql = format!(
                "SELECT COUNT(*) FROM entries e WHERE e.deleted_at_ms = 0{kind_sql}{group_clause}{excl_clause}"
            );
            let total_matched: usize = if group_filter.is_empty() {
                self.conn
                    .query_row(&count_sql, [], |r| r.get::<_, i64>(0))
                    .unwrap_or(0)
                    .max(0) as usize
            } else {
                self.conn
                    .query_row(&count_sql, params![group_filter], |r| r.get::<_, i64>(0))
                    .unwrap_or(0)
                    .max(0) as usize
            };

            let hidden_pinned: usize = if should_exclude_pinned {
                let hp_sql = format!(
                    "SELECT COUNT(*) FROM entries e WHERE e.deleted_at_ms = 0 AND e.pinned = 1{kind_sql}{group_clause}"
                );
                if group_filter.is_empty() {
                    self.conn
                        .query_row(&hp_sql, [], |r| r.get::<_, i64>(0))
                        .unwrap_or(0)
                        .max(0) as usize
                } else {
                    self.conn
                        .query_row(&hp_sql, params![group_filter], |r| r.get::<_, i64>(0))
                        .unwrap_or(0)
                        .max(0) as usize
                }
            } else {
                0
            };

            let items: Vec<ListEntrySummary> = if group_filter.is_empty() {
                let page_sql = format!(
                    "SELECT {ENTRY_LIST_COLUMNS} FROM entries e \
                     WHERE e.deleted_at_ms = 0{kind_sql}{excl_clause} \
                     ORDER BY e.pinned DESC, e.pin_order DESC, e.updated_ms DESC, e.id DESC \
                     LIMIT ?1 OFFSET ?2"
                );
                self.conn
                    .prepare(&page_sql)
                    .ok()
                    .and_then(|mut s| {
                        s.query_map(params![cap as i64, offset as i64], row_to_list_summary)
                            .ok()
                            .map(|rows| rows.flatten().collect())
                    })
                    .unwrap_or_default()
            } else {
                let page_sql = format!(
                    "SELECT {ENTRY_LIST_COLUMNS} FROM entries e \
                     WHERE e.deleted_at_ms = 0{kind_sql} AND e.group_id = ?1{excl_clause} \
                     ORDER BY e.pinned DESC, e.pin_order DESC, e.updated_ms DESC, e.id DESC \
                     LIMIT ?2 OFFSET ?3"
                );
                self.conn
                    .prepare(&page_sql)
                    .ok()
                    .and_then(|mut s| {
                        s.query_map(
                            params![group_filter, cap as i64, offset as i64],
                            row_to_list_summary,
                        )
                        .ok()
                        .map(|rows| rows.flatten().collect())
                    })
                    .unwrap_or_default()
            };

            return format_query_response_json(
                active_total,
                total_matched,
                total_pinned,
                hidden_pinned,
                trash_count,
                offset,
                cap,
                &items,
            );
        }

        // 搜索路径：混合 FTS5 (Trigram + CJK 2-gram) 倒排索引召回 + 精确子串验证 + 备注命中提权
        let accel = plan_search_acceleration(&terms);
        let candidates: Vec<ClipboardEntry> = match accel {
            SearchAcceleration::Indexed {
                trigram_match,
                cjk_bigram_match,
            } => self.fetch_fts_search_candidates(
                kind_sql,
                group_filter,
                trigram_match.as_deref(),
                cjk_bigram_match.as_deref(),
            ),
            SearchAcceleration::LinearScan | SearchAcceleration::NoQuery => {
                self.fetch_linear_search_candidates(kind_sql, group_filter)
            }
        };

        let mut hidden_pinned = 0usize;
        let mut note_hits: Vec<&ClipboardEntry> = Vec::new();
        let mut body_hits: Vec<&ClipboardEntry> = Vec::new();
        for entry in &candidates {
            let Some(is_note_hit) = verify_entry_matches_terms(
                &entry.note,
                &entry.text,
                &entry.source_app,
                &entry.color_hex,
                &terms,
            ) else {
                continue;
            };
            if should_exclude_pinned && entry.pinned {
                hidden_pinned += 1;
                continue;
            }
            if is_note_hit {
                note_hits.push(entry);
            } else {
                body_hits.push(entry);
            }
        }

        let total_matched = note_hits.len() + body_hits.len();
        let page_summaries: Vec<ListEntrySummary> = note_hits
            .into_iter()
            .chain(body_hits)
            .skip(offset)
            .take(cap)
            .map(entry_to_list_summary)
            .collect();

        format_query_response_json(
            active_total,
            total_matched,
            total_pinned,
            hidden_pinned,
            trash_count,
            offset,
            cap,
            &page_summaries,
        )
    }

    fn fetch_fts_search_candidates(
        &self,
        kind_sql: &str,
        group_filter: &str,
        trigram_match: Option<&str>,
        cjk_bigram_match: Option<&str>,
    ) -> Vec<ClipboardEntry> {
        let mut joins = String::new();
        let mut conds = String::from("WHERE e.deleted_at_ms = 0");
        conds.push_str(kind_sql);
        let mut bind_params: Vec<String> = Vec::new();

        if let Some(tm) = trigram_match {
            joins.push_str(" INNER JOIN entries_fts f ON f.rowid = e.id");
            bind_params.push(tm.to_string());
            conds.push_str(&format!(" AND entries_fts MATCH ?{}", bind_params.len()));
        }
        if let Some(cm) = cjk_bigram_match {
            joins.push_str(" INNER JOIN entries_fts_cjk fc ON fc.rowid = e.id");
            bind_params.push(cm.to_string());
            conds.push_str(&format!(" AND entries_fts_cjk MATCH ?{}", bind_params.len()));
        }
        if !group_filter.is_empty() {
            bind_params.push(group_filter.to_string());
            conds.push_str(&format!(" AND e.group_id = ?{}", bind_params.len()));
        }

        let sql = format!(
            "SELECT {ENTRY_FULL_COLUMNS} FROM entries e{joins} {conds} \
             ORDER BY e.pinned DESC, e.pin_order DESC, e.updated_ms DESC, e.id DESC"
        );
        let Ok(mut stmt) = self.conn.prepare(&sql) else {
            return self.fetch_linear_search_candidates(kind_sql, group_filter);
        };
        let params_refs: Vec<&dyn rusqlite::ToSql> = bind_params
            .iter()
            .map(|s| s as &dyn rusqlite::ToSql)
            .collect();
        match stmt.query_map(params_refs.as_slice(), row_to_full_entry) {
            Ok(rows) => rows.flatten().collect(),
            Err(_) => self.fetch_linear_search_candidates(kind_sql, group_filter),
        }
    }

    fn fetch_linear_search_candidates(
        &self,
        kind_sql: &str,
        group_filter: &str,
    ) -> Vec<ClipboardEntry> {
        let group_clause = if group_filter.is_empty() {
            ""
        } else {
            " AND e.group_id = ?1"
        };
        let sql = format!(
            "SELECT {ENTRY_FULL_COLUMNS} FROM entries e \
             WHERE e.deleted_at_ms = 0{kind_sql}{group_clause} \
             ORDER BY e.pinned DESC, e.pin_order DESC, e.updated_ms DESC, e.id DESC"
        );
        let Ok(mut stmt) = self.conn.prepare(&sql) else {
            return Vec::new();
        };
        let mapped = if group_filter.is_empty() {
            stmt.query_map([], row_to_full_entry)
        } else {
            stmt.query_map(params![group_filter], row_to_full_entry)
        };
        mapped.map(|rows| rows.flatten().collect()).unwrap_or_default()
    }

    pub fn get_item_json(&self, id: u64) -> Option<String> {
        let sql = format!("SELECT {ENTRY_FULL_COLUMNS} FROM entries WHERE id = ?1 LIMIT 1");
        self.conn
            .query_row(&sql, params![id as i64], row_to_full_entry)
            .optional()
            .ok()
            .flatten()
            .map(|e| e.to_json(true))
    }

    pub fn resolve_html_files_by_ids(&self, ids: &[u64]) -> HashMap<u64, String> {
        let mut out = HashMap::new();
        if ids.is_empty() {
            return out;
        }
        const CHUNK_SIZE: usize = 250;
        for chunk in ids.chunks(CHUNK_SIZE) {
            let placeholders = (1..=chunk.len())
                .map(|i| format!("?{i}"))
                .collect::<Vec<_>>()
                .join(",");
            let sql = format!(
                "SELECT id, html_rel_path FROM entries WHERE id IN ({placeholders}) AND html_rel_path != ''"
            );
            let Ok(mut stmt) = self.conn.prepare(&sql) else {
                continue;
            };
            let params_iter = rusqlite::params_from_iter(chunk.iter().map(|&id| id as i64));
            let Ok(rows) = stmt.query_map(params_iter, |r| {
                Ok((r.get::<_, i64>(0)?.max(0) as u64, r.get::<_, String>(1)?))
            }) else {
                continue;
            };
            for (id, html) in rows.flatten() {
                if !html.is_empty() {
                    out.insert(id, html);
                }
            }
        }
        out
    }

    pub fn toggle_pin(&mut self, id: u64) -> Option<bool> {
        let current_pinned: i64 = self
            .conn
            .query_row(
                "SELECT pinned FROM entries WHERE id = ?1 AND deleted_at_ms = 0",
                params![id as i64],
                |r| r.get(0),
            )
            .optional()
            .ok()??;
        let next_pinned = current_pinned == 0;
        let next_order = if next_pinned {
            self.next_top_pin_order_db()
        } else {
            0
        };
        self.conn
            .execute(
                "UPDATE entries SET pinned = ?1, pin_order = ?2 WHERE id = ?3 AND deleted_at_ms = 0",
                params![if next_pinned { 1i64 } else { 0i64 }, next_order, id as i64],
            )
            .ok()?;
        self.pending_durable_sync = true;
        Some(next_pinned)
    }

    fn set_item_note(&mut self, id: u64, raw_note: &str) -> bool {
        let sql = format!(
            "SELECT {ENTRY_FULL_COLUMNS} FROM entries WHERE id = ?1 AND deleted_at_ms = 0 LIMIT 1"
        );
        let Some(mut entry) = self
            .conn
            .query_row(&sql, params![id as i64], row_to_full_entry)
            .optional()
            .ok()
            .flatten()
        else {
            return false;
        };
        let norm = normalize_note(raw_note);
        if entry.note == norm {
            return true;
        }
        entry.note = norm;
        entry.rebuild_derived_fields();
        let Ok(tx) = self.conn.transaction() else {
            return false;
        };
        if insert_or_replace_entry_tx(&tx, &entry).is_err() || tx.commit().is_err() {
            return false;
        }
        self.pending_durable_sync = true;
        true
    }

    fn set_note_by_content_hash(&mut self, content_hash: &str, raw_note: &str) -> u32 {
        let key = content_hash.trim();
        if key.is_empty() {
            return 0;
        }
        let norm = normalize_note(raw_note);
        let sql = format!(
            "SELECT {ENTRY_FULL_COLUMNS} FROM entries \
             WHERE deleted_at_ms = 0 AND lower(content_hash) = lower(?1)"
        );
        let matched: Vec<ClipboardEntry> = self
            .conn
            .prepare(&sql)
            .ok()
            .and_then(|mut s| {
                s.query_map(params![key], row_to_full_entry)
                    .ok()
                    .map(|rows| rows.flatten().collect())
            })
            .unwrap_or_default();
        if matched.is_empty() {
            return 0;
        }

        let Ok(tx) = self.conn.transaction() else {
            return 0;
        };
        let mut updated = 0u32;
        for mut entry in matched {
            if entry.note != norm {
                entry.note = norm.clone();
                entry.rebuild_derived_fields();
                if insert_or_replace_entry_tx(&tx, &entry).is_ok() {
                    updated += 1;
                }
            }
        }
        if tx.commit().is_err() {
            return 0;
        }
        if updated > 0 {
            self.pending_durable_sync = true;
        }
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

        let sql = format!(
            "SELECT {ENTRY_FULL_COLUMNS} FROM entries WHERE id = ?1 AND deleted_at_ms = 0 LIMIT 1"
        );
        let Some(mut entry) = self
            .conn
            .query_row(&sql, params![id as i64], row_to_full_entry)
            .optional()
            .ok()
            .flatten()
        else {
            return false;
        };
        if entry.kind == ClipKind::Image || entry.kind == ClipKind::Files {
            return false;
        }

        let (new_kind, new_color_hex) = if let Some(hex) = detect_color_hex(&text) {
            (ClipKind::Color, hex)
        } else {
            (ClipKind::Text, String::new())
        };
        let new_hash = compute_text_content_hash(new_kind, &text);
        let now = monotonic_now_ms_db(&self.conn, now_epoch_ms());

        let mut stale_blobs = Vec::new();
        entry.kind = new_kind;
        entry.color_hex = new_color_hex;
        if !entry.html_rel_path.is_empty() {
            stale_blobs.push(std::mem::take(&mut entry.html_rel_path));
        }
        if !entry.rtf_rel_path.is_empty() {
            stale_blobs.push(std::mem::take(&mut entry.rtf_rel_path));
        }
        entry.content_hash = new_hash.clone();
        entry.byte_size = text.len() as u64;
        entry.text = text;
        entry.updated_ms = now;

        let Ok(tx) = self.conn.transaction() else {
            return false;
        };

        if self.dedup_enabled {
            let dup_sql = format!(
                "SELECT {ENTRY_FULL_COLUMNS} FROM entries \
                 WHERE deleted_at_ms = 0 AND id != ?1 AND kind = ?2 AND content_hash = ?3"
            );
            let conflicts: Vec<ClipboardEntry> = tx
                .prepare(&dup_sql)
                .ok()
                .and_then(|mut s| {
                    s.query_map(params![id as i64, new_kind as u8 as i64, new_hash], row_to_full_entry)
                        .ok()
                        .map(|rows| rows.flatten().collect())
                })
                .unwrap_or_default();

            for other in conflicts {
                if other.pinned {
                    entry.pinned = true;
                    entry.pin_order = entry.pin_order.max(other.pin_order);
                }
                if entry.group_id.is_empty() && !other.group_id.is_empty() {
                    entry.group_id = other.group_id.clone();
                }
                entry.copy_count = entry.copy_count.saturating_add(other.copy_count.max(1));
                if other.created_ms > 0
                    && (entry.created_ms == 0 || other.created_ms < entry.created_ms)
                {
                    entry.created_ms = other.created_ms;
                }
                stale_blobs.extend(collect_entry_blobs(&other));
                let _ = tx.execute("DELETE FROM entries WHERE id = ?1", params![other.id as i64]);
                let _ = delete_entry_fts_tx(&tx, other.id);
            }
        }

        entry.rebuild_derived_fields();
        if insert_or_replace_entry_tx(&tx, &entry).is_err() || tx.commit().is_err() {
            return false;
        }
        self.pending_durable_sync = true;
        if !stale_blobs.is_empty() {
            self.cleanup_candidate_blobs(&stale_blobs);
        }
        true
    }

    pub fn list_groups_json(&self) -> String {
        let groups = load_all_groups(&self.conn);
        let mut out = String::with_capacity(groups.len().saturating_mul(96) + 32);
        out.push_str("{\"groups\":[");
        for (idx, g) in groups.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            let count = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM entries WHERE deleted_at_ms = 0 AND group_id = ?1",
                    params![g.id],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or(0)
                .max(0) as usize;
            out.push_str(&g.to_json(count));
        }
        out.push_str("]}");
        out
    }

    pub fn create_group(&mut self, raw_name: &str) -> Option<String> {
        let groups = load_all_groups(&self.conn);
        if groups.len() >= MAX_GROUPS {
            return None;
        }
        let name = sanitize_group_name(raw_name);
        if name.is_empty() {
            return None;
        }
        if groups.iter().any(|g| g.name.eq_ignore_ascii_case(&name)) {
            return None;
        }
        let next_gid = get_meta_u64(&self.conn, "next_group_id", 1).max(1);
        let gid = format!("grp_{}", next_gid);
        let created_ms = now_epoch_ms();
        self.conn
            .execute(
                "INSERT INTO groups (id, name, created_ms) VALUES (?1, ?2, ?3)",
                params![gid, name, created_ms as i64],
            )
            .ok()?;
        let _ = set_meta_u64(&self.conn, "next_group_id", next_gid.saturating_add(1));
        self.pending_durable_sync = true;
        let group = ClipboardGroup {
            id: gid,
            name,
            created_ms,
        };
        Some(group.to_json(0))
    }

    pub fn rename_group(&mut self, group_id: &str, raw_new_name: &str) -> bool {
        let new_name = sanitize_group_name(raw_new_name);
        if group_id.is_empty() || new_name.is_empty() {
            return false;
        }
        let groups = load_all_groups(&self.conn);
        if groups
            .iter()
            .any(|g| g.id != group_id && g.name.eq_ignore_ascii_case(&new_name))
        {
            return false;
        }
        let affected = self
            .conn
            .execute(
                "UPDATE groups SET name = ?1 WHERE id = ?2",
                params![new_name, group_id],
            )
            .unwrap_or(0);
        if affected > 0 {
            self.pending_durable_sync = true;
            true
        } else {
            false
        }
    }

    pub fn delete_group(&mut self, group_id: &str) -> bool {
        if group_id.is_empty() {
            return false;
        }
        let Ok(tx) = self.conn.transaction() else {
            return false;
        };
        let affected = tx
            .execute("DELETE FROM groups WHERE id = ?1", params![group_id])
            .unwrap_or(0);
        if affected == 0 {
            return false;
        }
        let _ = tx.execute(
            "UPDATE entries SET group_id = '' WHERE group_id = ?1",
            params![group_id],
        );
        if tx.commit().is_err() {
            return false;
        }
        self.pending_durable_sync = true;
        true
    }

    pub fn set_items_group(&mut self, ids: &[u64], group_id: &str) -> u32 {
        if ids.is_empty() {
            return 0;
        }
        let trimmed = group_id.trim();
        if !trimmed.is_empty() {
            let exists: bool = self
                .conn
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM groups WHERE id = ?1)",
                    params![trimmed],
                    |r| r.get::<_, i64>(0),
                )
                .map(|v| v != 0)
                .unwrap_or(false);
            if !exists {
                return 0;
            }
        }
        let Ok(tx) = self.conn.transaction() else {
            return 0;
        };
        let mut updated = 0u32;
        for &id in ids {
            let n = tx
                .execute(
                    "UPDATE entries SET group_id = ?1 WHERE id = ?2 AND deleted_at_ms = 0 AND group_id != ?1",
                    params![trimmed, id as i64],
                )
                .unwrap_or(0);
            updated += n as u32;
        }
        if tx.commit().is_err() {
            return 0;
        }
        if updated > 0 {
            self.pending_durable_sync = true;
        }
        updated
    }

    pub fn prune(&mut self, max_items: u32, max_days: u32) -> u32 {
        self.apply_retention(max_items, max_days, now_epoch_ms())
    }

    pub fn collect_expired_active_ids(&self, cutoff_ms: u64, max_batch: usize) -> Vec<u64> {
        let cap = max_batch.clamp(1, 5000) as i64;
        let Ok(mut stmt) = self.conn.prepare(
            "SELECT id FROM entries \
             WHERE deleted_at_ms = 0 AND updated_ms > 0 AND updated_ms < ?1 \
             ORDER BY updated_ms ASC LIMIT ?2",
        ) else {
            return Vec::new();
        };
        stmt.query_map(params![cutoff_ms as i64, cap], |r| {
            Ok(r.get::<_, i64>(0)?.max(0) as u64)
        })
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    pub fn stats_json(&self) -> String {
        let (active_total, pinned_count, text_count, image_count, files_count, color_count, total_bytes, image_bytes): (
            u64, u64, u64, u64, u64, u64, u64, u64,
        ) = self
            .conn
            .query_row(
                "SELECT
                    COUNT(*),
                    COALESCE(SUM(CASE WHEN pinned != 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN kind = 0 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN kind = 1 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN kind = 2 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN kind = 3 THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(byte_size), 0),
                    COALESCE(SUM(CASE WHEN kind = 1 THEN byte_size ELSE 0 END), 0)
                 FROM entries WHERE deleted_at_ms = 0",
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?.max(0) as u64,
                        r.get::<_, i64>(1)?.max(0) as u64,
                        r.get::<_, i64>(2)?.max(0) as u64,
                        r.get::<_, i64>(3)?.max(0) as u64,
                        r.get::<_, i64>(4)?.max(0) as u64,
                        r.get::<_, i64>(5)?.max(0) as u64,
                        r.get::<_, i64>(6)?.max(0) as u64,
                        r.get::<_, i64>(7)?.max(0) as u64,
                    ))
                },
            )
            .unwrap_or((0, 0, 0, 0, 0, 0, 0, 0));

        let group_count: u64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM groups", [], |r| r.get::<_, i64>(0))
            .unwrap_or(0)
            .max(0) as u64;
        let trash_count = self.count_live_trash(now_epoch_ms() as i64);
        let disk_bytes = estimate_total_disk_bytes(&self.conn, &self.data_dir);

        let mut out = String::with_capacity(360);
        out.push_str("{\"totalCount\":");
        out.push_str(&active_total.to_string());
        out.push_str(",\"pinnedCount\":");
        out.push_str(&pinned_count.to_string());
        out.push_str(",\"trashCount\":");
        out.push_str(&trash_count.to_string());
        out.push_str(",\"trashRetentionDays\":");
        out.push_str(&self.trash_retention_days.to_string());
        out.push_str(",\"groupCount\":");
        out.push_str(&group_count.to_string());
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
        out.push_str(",\"imageDiskBytes\":");
        out.push_str(&image_bytes.to_string());
        out.push_str(",\"dataDir\":");
        push_json_str(&self.data_dir.to_string_lossy(), &mut out);
        out.push('}');
        out
    }

    /// 3 维增量淘汰（均走局部索引 O(k log N)，置顶/分组/回收站项绝对豁免）：
    ///   1. `max_days > 0`: 淘汰超期未置顶未归组记录；
    ///   2. `max_items > 0`: 淘汰超出 `clamp(20, 1_000_000)` 的最旧普通记录（`max_items == 0` 表示无限制）；
    ///   3. `image_storage_quota_mb > 0`: 图片总字节超出配额时按最旧 LRU 淘汰普通图片，防止无限历史撑爆磁盘。
    fn apply_retention(&mut self, max_items: u32, max_days: u32, now_ms: u64) -> u32 {
        let mut evicted_blobs = Vec::new();
        let mut total_removed = 0u32;

        // 1. 按保留天数淘汰
        if max_days > 0 {
            let cutoff_ms = now_ms.saturating_sub((max_days as u64).saturating_mul(86_400_000));
            let rows = self.fetch_fifo_rows(
                "SELECT id, image_rel_path, html_rel_path, rtf_rel_path FROM entries \
                 WHERE deleted_at_ms = 0 AND pinned = 0 AND group_id = '' AND updated_ms < ?1",
                params![cutoff_ms as i64],
            );
            if !rows.is_empty() {
                let (n, blobs) = self.delete_rows_with_fts(rows);
                total_removed += n;
                evicted_blobs.extend(blobs);
            }
        }

        // 2. 按最大条数上限淘汰（max_items == 0 表示无限制）
        if max_items > 0 {
            let cap = max_items.clamp(MIN_CLIPBOARD_MAX_ITEMS, MAX_CLIPBOARD_MAX_ITEMS) as i64;
            let transient_count: i64 = self
                .conn
                .query_row(
                    "SELECT COUNT(*) FROM entries WHERE deleted_at_ms = 0 AND pinned = 0 AND group_id = ''",
                    [],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            if transient_count > cap {
                let excess = transient_count - cap;
                let rows = self.fetch_fifo_rows(
                    "SELECT id, image_rel_path, html_rel_path, rtf_rel_path FROM entries \
                     WHERE deleted_at_ms = 0 AND pinned = 0 AND group_id = '' \
                     ORDER BY updated_ms ASC, id ASC LIMIT ?1",
                    params![excess],
                );
                if !rows.is_empty() {
                    let (n, blobs) = self.delete_rows_with_fts(rows);
                    total_removed += n;
                    evicted_blobs.extend(blobs);
                }
            }
        }

        // 3. 图片磁盘总容量配额 LRU 淘汰（image_storage_quota_mb == 0 表示不限制）
        if self.image_storage_quota_mb > 0 {
            let quota_bytes = (self.image_storage_quota_mb as u64).saturating_mul(1024 * 1024);
            let current_img_bytes: u64 = self
                .conn
                .query_row(
                    "SELECT COALESCE(SUM(byte_size), 0) FROM entries \
                     WHERE deleted_at_ms = 0 AND kind = 1 AND pinned = 0 AND group_id = ''",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or(0)
                .max(0) as u64;
            if current_img_bytes > quota_bytes {
                let mut excess_bytes = current_img_bytes - quota_bytes;
                let mut to_evict: Vec<(u64, String, String, String)> = Vec::new();
                if let Ok(mut stmt) = self.conn.prepare(
                    "SELECT id, byte_size, image_rel_path, html_rel_path, rtf_rel_path FROM entries \
                     WHERE deleted_at_ms = 0 AND kind = 1 AND pinned = 0 AND group_id = '' \
                     ORDER BY updated_ms ASC, id ASC",
                ) && let Ok(rows) = stmt.query_map([], |r| {
                    Ok((
                        r.get::<_, i64>(0)?.max(0) as u64,
                        r.get::<_, i64>(1)?.max(0) as u64,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                    ))
                }) {
                    for (id, sz, img, html, rtf) in rows.flatten() {
                        to_evict.push((id, img, html, rtf));
                        if sz >= excess_bytes {
                            break;
                        }
                        excess_bytes -= sz;
                    }
                }
                if !to_evict.is_empty() {
                    let (n, blobs) = self.delete_rows_with_fts(to_evict);
                    total_removed += n;
                    evicted_blobs.extend(blobs);
                }
            }
        }

        if total_removed > 0 {
            self.pending_durable_sync = true;
            self.cleanup_candidate_blobs(&evicted_blobs);
        }
        total_removed
    }

    fn fetch_fifo_rows<P: rusqlite::Params>(
        &self,
        sql: &str,
        params: P,
    ) -> Vec<(u64, String, String, String)> {
        let Ok(mut stmt) = self.conn.prepare(sql) else {
            return Vec::new();
        };
        stmt.query_map(params, |r| {
            Ok((
                r.get::<_, i64>(0)?.max(0) as u64,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
    }

    fn delete_rows_with_fts(
        &mut self,
        rows: Vec<(u64, String, String, String)>,
    ) -> (u32, Vec<String>) {
        if rows.is_empty() {
            return (0, Vec::new());
        }
        let Ok(tx) = self.conn.transaction() else {
            return (0, Vec::new());
        };
        let mut removed = 0u32;
        let mut blobs = Vec::new();
        for (id, img, html, rtf) in rows {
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

    /// 优雅退出时将 WAL 截断并刷入主库文件，兼顾日常 0 卡顿与退出持久化零残留。
    pub fn flush_durable(&mut self) {
        if !self.pending_durable_sync {
            return;
        }
        let _ = self.conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
        self.pending_durable_sync = false;
    }

    #[cfg(test)]
    fn bulk_insert_text_for_bench(&mut self, items: &[(String, String, u64)]) -> usize {
        let Ok(tx) = self.conn.transaction() else {
            return 0;
        };
        let mut inserted = 0usize;
        for (text, app, ts) in items {
            let Ok(id) = alloc_next_id_tx(&tx) else {
                break;
            };
            let hash = compute_text_content_hash(ClipKind::Text, text);
            let mut entry = ClipboardEntry {
                id,
                kind: ClipKind::Text,
                text: text.clone(),
                preview: String::new(),
                image_rel_path: String::new(),
                image_width: 0,
                image_height: 0,
                content_hash: hash,
                source_app: app.clone(),
                color_hex: String::new(),
                byte_size: text.len() as u64,
                created_ms: *ts,
                updated_ms: *ts,
                pinned: false,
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
            entry.rebuild_derived_fields();
            if insert_or_replace_entry_tx(&tx, &entry).is_ok() {
                inserted += 1;
            }
        }
        if tx.commit().is_ok() {
            self.pending_durable_sync = true;
            inserted
        } else {
            0
        }
    }
}

fn delete_other_same_group_unpinned_tx(
    tx: &rusqlite::Transaction<'_>,
    keep_id: u64,
    source_group_key: &str,
) -> Vec<String> {
    let mut dropped = Vec::new();
    let mut ids = Vec::new();
    if let Ok(mut stmt) = tx.prepare(
        "SELECT id, image_rel_path, html_rel_path, rtf_rel_path FROM entries \
         WHERE deleted_at_ms = 0 AND kind = 1 AND id != ?1 AND pinned = 0 AND source_group_key = ?2",
    ) && let Ok(rows) = stmt.query_map(params![keep_id as i64, source_group_key], |r| {
        Ok((
            r.get::<_, i64>(0)?.max(0) as u64,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
        ))
    }) {
        for (id, img, html, rtf) in rows.flatten() {
            ids.push(id);
            if !img.is_empty() {
                dropped.push(img);
            }
            if !html.is_empty() {
                dropped.push(html);
            }
            if !rtf.is_empty() {
                dropped.push(rtf);
            }
        }
    }
    for id in ids {
        let _ = tx.execute("DELETE FROM entries WHERE id = ?1", params![id as i64]);
        let _ = delete_entry_fts_tx(tx, id);
    }
    dropped
}

pub(crate) fn collect_entry_blobs(entry: &ClipboardEntry) -> Vec<String> {
    let mut out = Vec::new();
    if !entry.image_rel_path.is_empty() {
        out.push(entry.image_rel_path.clone());
    }
    if !entry.html_rel_path.is_empty() {
        out.push(entry.html_rel_path.clone());
    }
    if !entry.rtf_rel_path.is_empty() {
        out.push(entry.rtf_rel_path.clone());
    }
    out
}

/// 列表快照起拖保真内联上限（与旧版严格保持一致）
const LIST_INLINE_TEXT_MAX_BYTES: usize = 16 * 1024;
const LIST_INLINE_FILES_MAX_BYTES: usize = 64 * 1024;

fn entry_to_list_summary(entry: &ClipboardEntry) -> ListEntrySummary {
    let inline_text = match entry.kind {
        ClipKind::Files if entry.text.len() <= LIST_INLINE_FILES_MAX_BYTES => entry.text.clone(),
        ClipKind::Text | ClipKind::Color if entry.text.len() <= LIST_INLINE_TEXT_MAX_BYTES => {
            entry.text.clone()
        }
        _ => String::new(),
    };
    let (char_count, line_count) = crate::db::compute_text_char_and_line_counts(&entry.text);
    ListEntrySummary {
        id: entry.id,
        kind: entry.kind,
        inline_text,
        preview: entry.preview.clone(),
        image_rel_path: entry.image_rel_path.clone(),
        image_width: entry.image_width,
        image_height: entry.image_height,
        source_app: entry.source_app.clone(),
        color_hex: entry.color_hex.clone(),
        byte_size: entry.byte_size,
        created_ms: entry.created_ms,
        updated_ms: entry.updated_ms,
        pinned: entry.pinned,
        pin_order: entry.pin_order,
        copy_count: entry.copy_count,
        group_id: entry.group_id.clone(),
        has_rich_text: entry.has_rich_text(),
        note: entry.note.clone(),
        deleted_at_ms: entry.deleted_at_ms,
        source_group_key: entry.source_group_key.clone(),
        char_count,
        line_count,
    }
}

#[allow(clippy::too_many_arguments)]
fn format_query_response_json(
    active_total: usize,
    total_matched: usize,
    total_pinned: usize,
    hidden_pinned: usize,
    trash_count: usize,
    offset: usize,
    limit: usize,
    items: &[ListEntrySummary],
) -> String {
    let mut out = String::with_capacity(items.len().saturating_mul(288) + 192);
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
    out.push_str(",\"offset\":");
    out.push_str(&offset.to_string());
    out.push_str(",\"limit\":");
    out.push_str(&limit.to_string());
    out.push_str(",\"items\":[");
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        append_list_summary_json(item, &mut out);
    }
    out.push_str("]}");
    out
}

fn append_list_summary_json(item: &ListEntrySummary, out: &mut String) {
    out.push_str("{\"id\":");
    out.push_str(&item.id.to_string());
    out.push_str(",\"kind\":");
    push_json_str(item.kind.as_str(), out);
    out.push_str(",\"preview\":");
    push_json_str(&item.preview, out);
    out.push_str(",\"hasRichText\":");
    out.push_str(if item.has_rich_text { "true" } else { "false" });
    out.push_str(",\"groupId\":");
    push_json_str(&item.group_id, out);
    out.push_str(",\"note\":");
    push_json_str(&item.note, out);
    out.push_str(",\"charCount\":");
    out.push_str(&item.char_count.to_string());
    out.push_str(",\"lineCount\":");
    out.push_str(&item.line_count.to_string());
    out.push_str(",\"imageFile\":");
    push_json_str(&item.image_rel_path, out);
    out.push_str(",\"imageWidth\":");
    out.push_str(&item.image_width.to_string());
    out.push_str(",\"imageHeight\":");
    out.push_str(&item.image_height.to_string());
    out.push_str(",\"sourceApp\":");
    push_json_str(&item.source_app, out);
    out.push_str(",\"colorHex\":");
    push_json_str(&item.color_hex, out);
    out.push_str(",\"byteSize\":");
    out.push_str(&item.byte_size.to_string());
    out.push_str(",\"createdAt\":");
    out.push_str(&item.created_ms.to_string());
    out.push_str(",\"updatedAt\":");
    out.push_str(&item.updated_ms.to_string());
    out.push_str(",\"pinned\":");
    out.push_str(if item.pinned { "true" } else { "false" });
    out.push_str(",\"pinOrder\":");
    out.push_str(&item.pin_order.to_string());
    out.push_str(",\"copyCount\":");
    out.push_str(&item.copy_count.to_string());
    out.push_str(",\"deletedAtMs\":");
    out.push_str(&item.deleted_at_ms.to_string());
    if !item.source_group_key.is_empty() {
        out.push_str(",\"sourceGroupKey\":");
        push_json_str(&item.source_group_key, out);
    }
    if !item.inline_text.is_empty() {
        out.push_str(",\"text\":");
        push_json_str(&item.inline_text, out);
    }
    out.push('}');
}

pub(crate) fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> String {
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
