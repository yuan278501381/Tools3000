//! `ClipboardManager` 协调层（以 `rlib` 零 FFI 直连 `tools3000_clipboard_rs::store::ClipboardStore`）与 `ClipboardModule`。

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::events::EventBus;
use t3k_system::fs_atomic::atomic_write_bytes;
use tools3000_clipboard_rs::blob_store::{resolve_blob_read_path, resolve_blob_write_path};
use tools3000_clipboard_rs::model::{ClipKind, fnv1a_128_hex, sanitize_blob_filename};
use tools3000_clipboard_rs::storage::blobs_dir;
use tools3000_clipboard_rs::store::ClipboardStore;

use crate::constants::{
    CLIPBOARD_DEBOUNCE_MS, CONFIG_SECTION_POINTER, DEFAULT_CLIPBOARD_MAX_DAYS,
    DEFAULT_CLIPBOARD_MAX_ITEMS, DEFAULT_EXCLUDED_APPS_CSV, DEFAULT_MAX_IMAGE_MB,
    DEFAULT_MAX_IMAGE_STORAGE_MB, DEFAULT_PASTE_QUEUE_TAB_DELAY_MS, DEFAULT_TRASH_MAX_ITEMS,
    DEFAULT_TRASH_RETENTION_DAYS, MAX_IMAGE_STORAGE_MB, MAX_TRASH_RETENTION_DAYS, MODULE_ID,
    normalize_clipboard_max_items,
};
use crate::events::{ClipboardHistoryChangedEvent, ClipboardImagesDeletedEvent};
use crate::paste_queue::{AutoFillStep, PasteQueueEngine, PasteQueueItem, PasteQueueSnapshot};
use crate::policy::{
    ClipboardDebounceGate, DebounceDecision, SafeFileSniffReport, SameBaseImagePolicy,
    is_excluded_process_name, normalize_density_by_category, normalize_hover_preview_mode,
    normalize_list_density, normalize_window_position_mode, sniff_clipboard_file_paths_safe,
};

/// 剪贴板模块完整配置结构。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ClipboardSettings {
    pub enabled: bool,
    pub hotkey: String,
    pub max_items: u32,
    pub max_days: u32,
    pub trash_retention_days: u32,
    pub max_image_mb: u32,
    pub max_image_storage_mb: u32,
    pub auto_paste: bool,
    pub plain_text_by_default: bool,
    pub capture_images: bool,
    pub capture_files: bool,
    pub dedup_enabled: bool,
    pub promote_on_paste: bool,
    pub hide_pinned_in_other_categories: bool,
    pub hide_on_blur: bool,
    pub hide_on_paste: bool,
    pub hide_on_pin: bool,
    pub keep_open_after_drag: bool,
    pub single_click_paste: bool,
    pub auto_focus_search_on_show: bool,
    pub list_density: String,
    pub remember_density_per_category: bool,
    pub density_scope_hint_dismissed: bool,
    pub list_density_by_category: HashMap<String, String>,
    pub show_preview_pane: bool,
    pub minimal_mode: bool,
    pub hover_preview_mode: String,
    pub window_position_mode: String,
    pub window_width_dip: i32,
    pub single_pane_width_dip: i32,
    pub split_pane_width_dip: i32,
    pub window_height_dip: i32,
    pub has_fixed_anchor: bool,
    pub fixed_x: i32,
    pub fixed_y: i32,
    pub fixed_monitor_device: String,
    pub has_last_anchor: bool,
    pub last_x: i32,
    pub last_y: i32,
    pub last_monitor_device: String,
    pub lock_window_bounds: bool,
    pub split_ratio: f32,
    pub excluded_apps: String,
    /// 同底图再标注图片入库策略：`append` 或 `replace_base`。
    pub same_base_image_policy: SameBaseImagePolicy,
    pub paste_queue_paste_hotkey: String,
    pub paste_queue_record_hotkey: String,
    pub paste_queue_auto_fill_hotkey: String,
    pub paste_queue_hijack_ctrl_v: bool,
    pub paste_queue_show_overlay: bool,
    pub paste_queue_tab_delay_ms: u32,
    #[serde(skip)]
    pub dlp_ttl_seconds: u64,
}

impl Default for ClipboardSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            hotkey: "Alt+V".to_string(),
            max_items: DEFAULT_CLIPBOARD_MAX_ITEMS,
            max_days: DEFAULT_CLIPBOARD_MAX_DAYS,
            trash_retention_days: DEFAULT_TRASH_RETENTION_DAYS,
            max_image_mb: DEFAULT_MAX_IMAGE_MB,
            max_image_storage_mb: DEFAULT_MAX_IMAGE_STORAGE_MB,
            auto_paste: true,
            plain_text_by_default: false,
            capture_images: true,
            capture_files: true,
            dedup_enabled: true,
            promote_on_paste: false,
            hide_pinned_in_other_categories: false,
            hide_on_blur: true,
            hide_on_paste: true,
            hide_on_pin: true,
            keep_open_after_drag: true,
            single_click_paste: false,
            auto_focus_search_on_show: false,
            list_density: "comfortable".to_string(),
            remember_density_per_category: false,
            density_scope_hint_dismissed: false,
            list_density_by_category: HashMap::new(),
            show_preview_pane: true,
            minimal_mode: false,
            hover_preview_mode: "single_only".to_string(),
            window_position_mode: "follow_mouse".to_string(),
            window_width_dip: 760,
            single_pane_width_dip: 420,
            split_pane_width_dip: 760,
            window_height_dip: 560,
            has_fixed_anchor: false,
            fixed_x: 0,
            fixed_y: 0,
            fixed_monitor_device: String::new(),
            has_last_anchor: false,
            last_x: 0,
            last_y: 0,
            last_monitor_device: String::new(),
            lock_window_bounds: false,
            split_ratio: 0.56,
            excluded_apps: DEFAULT_EXCLUDED_APPS_CSV.to_string(),
            same_base_image_policy: SameBaseImagePolicy::ReplaceBase,
            paste_queue_paste_hotkey: "Alt+Q".to_string(),
            paste_queue_record_hotkey: "Alt+Shift+Q".to_string(),
            paste_queue_auto_fill_hotkey: String::new(),
            paste_queue_hijack_ctrl_v: false,
            paste_queue_show_overlay: true,
            paste_queue_tab_delay_ms: DEFAULT_PASTE_QUEUE_TAB_DELAY_MS,
            dlp_ttl_seconds: 0,
        }
    }
}

/// 再标注图片入库请求（支持 `append` 与 `replace_base` 原地替换历史同底图条目）。
#[derive(Debug, Clone)]
pub struct ReannotatedImageIngestRequest<'a> {
    pub png_bytes: &'a [u8],
    pub width: u32,
    pub height: u32,
    pub source_app: &'a str,
    pub base_group_key: &'a str,
    pub source_clipboard_id: Option<u64>,
    pub fallback_same_base_ids: &'a [u64],
    pub policy: SameBaseImagePolicy,
}

/// 再标注图片入库结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReannotatedImageIngestResult {
    pub item_id: u64,
    pub replaced_existing: bool,
    pub removed_duplicate_count: usize,
}

/// 剪贴板协调中枢（直连 `tools3000_clipboard_rs::ClipboardStore` + `EventBus` + `PasteQueueEngine`）。
pub struct ClipboardManager {
    data_dir: PathBuf,
    store: Mutex<ClipboardStore>,
    settings: Mutex<ClipboardSettings>,
    event_bus: Arc<EventBus>,
    debounce_gate: ClipboardDebounceGate,
    paste_queue: PasteQueueEngine,
}

impl ClipboardManager {
    /// 打开指定数据目录（SQLite WAL + FTS5 持久化引擎，自动无损迁移旧版 `history.t3k` V1~V5）。
    pub fn open(data_dir: PathBuf, event_bus: Arc<EventBus>) -> Self {
        let settings = ClipboardSettings::default();
        let mut store = ClipboardStore::open_with_dedup(data_dir.clone(), settings.dedup_enabled);
        store.set_trash_policy(settings.trash_retention_days, DEFAULT_TRASH_MAX_ITEMS);
        store.set_image_storage_quota_mb(settings.max_image_storage_mb);
        Self {
            data_dir,
            store: Mutex::new(store),
            settings: Mutex::new(settings),
            event_bus,
            debounce_gate: ClipboardDebounceGate::new(CLIPBOARD_DEBOUNCE_MS),
            paste_queue: PasteQueueEngine::new(),
        }
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn blobs_dir(&self) -> PathBuf {
        blobs_dir(&self.data_dir)
    }

    pub fn event_bus(&self) -> &Arc<EventBus> {
        &self.event_bus
    }

    pub fn debounce_gate(&self) -> &ClipboardDebounceGate {
        &self.debounce_gate
    }

    pub fn paste_queue(&self) -> &PasteQueueEngine {
        &self.paste_queue
    }

    pub fn get_settings(&self) -> ClipboardSettings {
        self.settings
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    /// 从配置存储的 `/clipboard` JSON 对象增量回灌设置并同步至底层存储策略。
    pub fn hydrate_from_config_value(&self, config_val: &Value) -> ClipboardSettings {
        let mut next = self.get_settings();
        if config_val.is_object() {
            ClipboardModule::apply_settings_patch(&mut next, config_val);
        }
        self.update_settings(next)
    }

    pub fn update_settings(&self, mut next: ClipboardSettings) -> ClipboardSettings {
        next.max_items = normalize_clipboard_max_items(next.max_items);
        next.max_image_storage_mb = next.max_image_storage_mb.min(MAX_IMAGE_STORAGE_MB);
        next.trash_retention_days = next.trash_retention_days.min(MAX_TRASH_RETENTION_DAYS);
        next.list_density = normalize_list_density(&next.list_density);
        next.hover_preview_mode = normalize_hover_preview_mode(&next.hover_preview_mode);
        next.window_position_mode = normalize_window_position_mode(&next.window_position_mode);
        next.list_density_by_category =
            normalize_density_by_category(&next.list_density_by_category);
        next.split_ratio = if next.split_ratio.is_finite() {
            next.split_ratio.clamp(0.30, 0.75)
        } else {
            0.56
        };
        next.window_width_dip = next.window_width_dip.clamp(380, 2400);
        next.single_pane_width_dip = next.single_pane_width_dip.clamp(380, 1200);
        next.split_pane_width_dip = next.split_pane_width_dip.clamp(540, 2400);
        next.window_height_dip = next.window_height_dip.clamp(360, 1600);

        {
            let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
            store.set_dedup_enabled(next.dedup_enabled);
            store.set_trash_policy(next.trash_retention_days, DEFAULT_TRASH_MAX_ITEMS);
            let _ = store.prune_with_image_quota(
                next.max_items,
                next.max_days,
                next.max_image_storage_mb,
            );
        }
        {
            let mut cur = self.settings.lock().unwrap_or_else(|p| p.into_inner());
            *cur = next.clone();
        }
        if next.dlp_ttl_seconds > 0 {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let _ = self.purge_expired_by_ttl(next.dlp_ttl_seconds, now_ms);
        }
        next
    }

    /// 根据 DLP `ttlSeconds` 策略清理已过期的剪贴板条目（直接移出历史并清出回收站防敏感滞留）。
    pub fn purge_expired_by_ttl(&self, ttl_seconds: u64, now_ms: u64) -> usize {
        if ttl_seconds == 0 || now_ms == 0 {
            return 0;
        }
        let ttl_ms = ttl_seconds.saturating_mul(1000);
        let cutoff_ms = now_ms.saturating_sub(ttl_ms);
        let expired_ids: Vec<u64> = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .collect_expired_active_ids(cutoff_ms, 5000);
        if expired_ids.is_empty() {
            return 0;
        }

        let (removed, img_evt) = {
            let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
            let rel_json = store.collect_image_files_for_delete_json(&expired_ids, false, false);
            let evt = self.collect_deleted_images_snapshot(&rel_json);
            let del = store.delete_items_batch(&expired_ids, false);
            let _ = store.purge_trash_items(&expired_ids);
            (del as usize, evt)
        };
        if removed > 0 {
            self.publish_deleted_images_if_any(img_evt);
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "dlp_ttl_expired".to_string(),
                item_id: None,
            });
        }
        removed
    }

    /// 评估系统剪贴板更新通知是否通过 85ms 去抖与旁路守卫。
    pub fn evaluate_clipboard_update(&self, seq: u32, now_ms: u64) -> DebounceDecision {
        self.debounce_gate.evaluate_update(seq, now_ms)
    }

    /// 在 `OpenClipboard` 瞬时占锁 (`BusyRetryNeeded`) 后回滚序列号与去抖戳，放行 5 级退避重试。
    pub fn rollback_clipboard_update_for_retry(&self, seq: u32) {
        self.debounce_gate.rollback_busy_retry(seq);
    }

    pub fn begin_internal_clipboard_bypass(&self) {
        self.debounce_gate.begin_internal_bypass();
    }

    pub fn end_internal_clipboard_bypass(&self, final_seq: u32) {
        self.debounce_gate.end_internal_bypass(final_seq);
    }

    /// 采集纯文本（含可选 HTML / RTF 富文本旁路文件与录制态自动入队）。
    pub fn ingest_text(
        &self,
        text: &str,
        source_app: &str,
        html_bytes: Option<&[u8]>,
        rtf_bytes: Option<&[u8]>,
    ) -> u64 {
        let s = self.get_settings();
        if !s.enabled || is_excluded_process_name(source_app, &s.excluded_apps) {
            return 0;
        }
        let html_file = self.write_optional_side_blob(html_bytes, "html");
        let rtf_file = self.write_optional_side_blob(rtf_bytes, "rtf");

        let id = {
            let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
            store.add_item(
                ClipKind::Text as u8,
                text,
                "",
                0,
                0,
                "",
                source_app,
                text.len() as u64,
                s.max_items,
                s.max_days,
                &html_file,
                &rtf_file,
            )
        };
        if id != 0 {
            if self.paste_queue.is_recording_fast() {
                self.paste_queue.append_item(PasteQueueItem {
                    history_id: id,
                    kind: "text".to_string(),
                    preview: text.to_string(),
                    ..Default::default()
                });
            }
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "ingest_text".to_string(),
                item_id: Some(id),
            });
        }
        id
    }

    /// 采集剪贴板文件列表：先经 `t3k-system::safe_path` 嗅探保护，严防云盘占位符水化。
    pub fn ingest_files(&self, paths: &[String], source_app: &str) -> (u64, Vec<SafeFileSniffReport>) {
        let s = self.get_settings();
        if !s.enabled || !s.capture_files || is_excluded_process_name(source_app, &s.excluded_apps) {
            return (0, Vec::new());
        }
        let reports = sniff_clipboard_file_paths_safe(paths);
        let joined = paths
            .iter()
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if joined.is_empty() {
            return (0, reports);
        }
        let id = {
            let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
            store.add_item(
                ClipKind::Files as u8,
                &joined,
                "",
                0,
                0,
                "",
                source_app,
                joined.len() as u64,
                s.max_items,
                s.max_days,
                "",
                "",
            )
        };
        if id != 0 {
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "ingest_files".to_string(),
                item_id: Some(id),
            });
        }
        (id, reports)
    }

    /// 采集 PNG 图片载荷，支持 `append` 与 `replace_base` 同底图策略。
    pub fn ingest_image_png(
        &self,
        png_bytes: &[u8],
        width: u32,
        height: u32,
        source_app: &str,
        source_group_key: &str,
        policy_override: Option<SameBaseImagePolicy>,
    ) -> u64 {
        let s = self.get_settings();
        if !s.enabled
            || !s.capture_images
            || png_bytes.is_empty()
            || is_excluded_process_name(source_app, &s.excluded_apps)
        {
            return 0;
        }
        let max_bytes = (s.max_image_mb as usize).saturating_mul(1024 * 1024);
        if max_bytes > 0 && png_bytes.len() > max_bytes {
            t3k_warn!(
                "[Clipboard] 图片载荷超限，跳过入库: bytes={}, limit={}",
                png_bytes.len(),
                max_bytes
            );
            return 0;
        }

        let hash = fnv1a_128_hex(png_bytes);
        let rel_name = format!("{hash}.png");
        let existing_path = resolve_blob_read_path(&self.blobs_dir(), &rel_name);
        if !existing_path.is_file() {
            let Ok(target_path) = resolve_blob_write_path(&self.blobs_dir(), &rel_name) else {
                return 0;
            };
            if atomic_write_bytes(&target_path, png_bytes, false).is_err() {
                return 0;
            }
        }

        let policy = policy_override.unwrap_or(s.same_base_image_policy);
        let replace_same_group = policy.should_replace_same_group();

        let id = {
            let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
            store.add_item_with_group(
                ClipKind::Image as u8,
                "",
                &rel_name,
                width,
                height,
                &hash,
                source_app,
                png_bytes.len() as u64,
                s.max_items,
                s.max_days,
                "",
                "",
                source_group_key,
                replace_same_group,
            )
        };
        if id != 0 {
            if self.paste_queue.is_recording_fast() {
                self.paste_queue.append_item(PasteQueueItem {
                    history_id: id,
                    kind: "image".to_string(),
                    preview: format!("Image {width}x{height}"),
                    image_width: width,
                    image_height: height,
                    ..Default::default()
                });
            }
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "ingest_image".to_string(),
                item_id: Some(id),
            });
        }
        id
    }

    /// 采集再标注成品 PNG 图片：
    /// - `SameBaseImagePolicy::Append`：正常新增一条历史记录；
    /// - `SameBaseImagePolicy::ReplaceBase`：优先按 `base_group_key` 原地更新同底图条目；
    ///   若源条目（`source_clipboard_id` 或 `fallback_same_base_ids`）原本没有 `sourceGroupKey`
    ///   （例如外部软件复制入库的干净原图首次重新标注），则原子迁移其备注/分组/置顶态至新版本并
    ///   彻底移除冗余旧壳（不污染回收站、不产生重复条目），同时打上 `base_group_key` 供后续原地同 ID 更新。
    pub fn ingest_reannotated_image_png(
        &self,
        req: ReannotatedImageIngestRequest<'_>,
    ) -> ReannotatedImageIngestResult {
        let s = self.get_settings();
        if !s.enabled
            || !s.capture_images
            || req.png_bytes.is_empty()
            || is_excluded_process_name(req.source_app, &s.excluded_apps)
        {
            return ReannotatedImageIngestResult::default();
        }
        let max_bytes = (s.max_image_mb as usize).saturating_mul(1024 * 1024);
        if max_bytes > 0 && req.png_bytes.len() > max_bytes {
            t3k_warn!(
                "[Clipboard] 再标注图片载荷超限，跳过入库: bytes={}, limit={}",
                req.png_bytes.len(),
                max_bytes
            );
            return ReannotatedImageIngestResult::default();
        }

        let hash = fnv1a_128_hex(req.png_bytes);
        let rel_name = format!("{hash}.png");
        let existing_path = resolve_blob_read_path(&self.blobs_dir(), &rel_name);
        if !existing_path.is_file() {
            let Ok(target_path) = resolve_blob_write_path(&self.blobs_dir(), &rel_name) else {
                return ReannotatedImageIngestResult::default();
            };
            if atomic_write_bytes(&target_path, req.png_bytes, false).is_err() {
                return ReannotatedImageIngestResult::default();
            }
        }

        let norm_group_key = req.base_group_key.trim().to_ascii_lowercase();
        let replace_same_group = req.policy.should_replace_same_group();

        let (item_id, replaced_existing, removed_duplicate_count) = {
            let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());

            // 收集待替换旧条目的元数据（仅在 ReplaceBase 模式下启用）
            let mut primary_old_meta: Option<(u64, String, String, bool)> = None;
            let mut legacy_cleanup_ids: Vec<u64> = Vec::new();
            let mut had_same_group_master = false;

            if replace_same_group {
                let mut seen_ids = std::collections::HashSet::new();
                let mut probe_candidate = |cid: u64, is_explicit_source: bool| {
                    if cid == 0 || !seen_ids.insert(cid) {
                        return;
                    }
                    let Some(raw) = store.get_item_json(cid) else {
                        return;
                    };
                    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                        return;
                    };
                    if val.get("kind").and_then(Value::as_str) != Some("image") {
                        return;
                    }
                    if val.get("deletedAt").and_then(Value::as_i64).unwrap_or(0) > 0 {
                        return;
                    }
                    let pinned = val.get("pinned").and_then(Value::as_bool).unwrap_or(false);
                    let existing_group = val
                        .get("sourceGroupKey")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    if !norm_group_key.is_empty() && existing_group == norm_group_key {
                        had_same_group_master = true;
                    }
                    // 仅允许替换未置顶条目，或用户显式点选发起再标注的 source_clipboard_id
                    if !pinned || is_explicit_source {
                        let note = val
                            .get("note")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let group_id = val
                            .get("groupId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if primary_old_meta.is_none() || is_explicit_source {
                            primary_old_meta = Some((cid, note, group_id, pinned));
                        }
                        if existing_group != norm_group_key || norm_group_key.is_empty() {
                            legacy_cleanup_ids.push(cid);
                        }
                    }
                };

                if let Some(src_id) = req.source_clipboard_id {
                    probe_candidate(src_id, true);
                }
                for &fid in req.fallback_same_base_ids {
                    probe_candidate(fid, false);
                }

                // 若未通过候选 ID 命中，检查底层 store 是否已有同 norm_group_key 活跃条目
                if !had_same_group_master && !norm_group_key.is_empty() {
                    let qraw = store.query_json_with_options("", "image", "", 5000, 0, false);
                    if let Ok(qval) = serde_json::from_str::<Value>(&qraw)
                        && let Some(arr) = qval.get("items").and_then(Value::as_array)
                    {
                        had_same_group_master = arr.iter().any(|it| {
                            it.get("sourceGroupKey")
                                .and_then(Value::as_str)
                                .is_some_and(|k| k.eq_ignore_ascii_case(&norm_group_key))
                        });
                    }
                }
            }

            let new_id = store.add_item_with_group(
                ClipKind::Image as u8,
                "",
                &rel_name,
                req.width,
                req.height,
                &hash,
                req.source_app,
                req.png_bytes.len() as u64,
                s.max_items,
                s.max_days,
                "",
                "",
                &norm_group_key,
                replace_same_group,
            );

            let mut removed_dups = 0usize;
            if new_id != 0 && replace_same_group {
                if let Some((old_id, old_note, old_group_id, old_pinned)) = primary_old_meta
                    && old_id != new_id
                {
                    let cur_item = store
                        .get_item_json(new_id)
                        .and_then(|r| serde_json::from_str::<Value>(&r).ok());
                    let cur_note_empty = cur_item
                        .as_ref()
                        .and_then(|v| v.get("note").and_then(Value::as_str))
                        .map(|s| s.trim().is_empty())
                        .unwrap_or(true);
                    if !old_note.is_empty() && cur_note_empty {
                        let _ = store.set_item_note(new_id, &old_note);
                    }
                    let cur_group_empty = cur_item
                        .as_ref()
                        .and_then(|v| v.get("groupId").and_then(Value::as_str))
                        .map(|s| s.trim().is_empty())
                        .unwrap_or(true);
                    if !old_group_id.is_empty() && cur_group_empty {
                        let _ = store.set_items_group(&[new_id], &old_group_id);
                    }
                    let cur_pinned = cur_item
                        .as_ref()
                        .and_then(|v| v.get("pinned").and_then(Value::as_bool))
                        .unwrap_or(false);
                    if old_pinned && !cur_pinned && req.source_clipboard_id == Some(old_id) {
                        let _ = store.toggle_pin(new_id);
                    }
                }

                // 彻底清理无 sourceGroupKey 的冗余同底图旧条（先删除再从回收站清除，0 残留重复条且不污染回收站）
                let to_purge: Vec<u64> = legacy_cleanup_ids
                    .into_iter()
                    .filter(|&cid| cid != new_id)
                    .collect();
                for old_id in to_purge {
                    if store.delete_item(old_id) {
                        let _ = store.purge_trash_items(&[old_id]);
                        removed_dups += 1;
                    }
                }
            }

            let replaced = replace_same_group && (had_same_group_master || removed_dups > 0);
            (new_id, replaced, removed_dups)
        };

        if item_id != 0 {
            if self.paste_queue.is_recording_fast() {
                self.paste_queue.append_item(PasteQueueItem {
                    history_id: item_id,
                    kind: "image".to_string(),
                    preview: format!("Image {}x{}", req.width, req.height),
                    image_width: req.width,
                    image_height: req.height,
                    ..Default::default()
                });
            }
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: if replaced_existing {
                    "reannotate_replace_base".to_string()
                } else {
                    "ingest_image".to_string()
                },
                item_id: Some(item_id),
            });
        }

        ReannotatedImageIngestResult {
            item_id,
            replaced_existing,
            removed_duplicate_count,
        }
    }

    fn write_optional_side_blob(&self, bytes: Option<&[u8]>, ext: &str) -> String {
        let Some(data) = bytes else {
            return String::new();
        };
        if data.is_empty() {
            return String::new();
        }
        let hash = fnv1a_128_hex(data);
        let rel = format!("{hash}.{ext}");
        let existing = resolve_blob_read_path(&self.blobs_dir(), &rel);
        if !existing.is_file() {
            let Ok(path) = resolve_blob_write_path(&self.blobs_dir(), &rel) else {
                return String::new();
            };
            if atomic_write_bytes(&path, data, false).is_err() {
                return String::new();
            }
        }
        rel
    }

    fn collect_deleted_images_snapshot(&self, rel_files_json: &str) -> ClipboardImagesDeletedEvent {
        let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(rel_files_json) else {
            return ClipboardImagesDeletedEvent {
                image_paths: Vec::new(),
                preloaded_png_bytes: Vec::new(),
            };
        };
        let blobs = self.blobs_dir();
        let mut image_paths = Vec::with_capacity(arr.len());
        let mut preloaded_png_bytes = Vec::new();
        for item in arr {
            let Some(raw) = item.as_str() else {
                continue;
            };
            let safe = sanitize_blob_filename(raw);
            if safe.is_empty() {
                continue;
            }
            let full = resolve_blob_read_path(&blobs, &safe);
            if let Ok(bytes) = fs::read(&full)
                && !bytes.is_empty()
            {
                preloaded_png_bytes.push(bytes);
            }
            image_paths.push(full);
        }
        ClipboardImagesDeletedEvent {
            image_paths,
            preloaded_png_bytes,
        }
    }

    fn publish_deleted_images_if_any(&self, event: ClipboardImagesDeletedEvent) {
        if !event.is_empty() {
            self.event_bus.publish(&event);
        }
    }

    pub fn query_items_json(
        &self,
        query: &str,
        kind: &str,
        group_id: &str,
        limit: usize,
        offset: usize,
        exclude_pinned: bool,
    ) -> Value {
        let ttl = self.get_settings().dlp_ttl_seconds;
        if ttl > 0 {
            let now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let _ = self.purge_expired_by_ttl(ttl, now_ms);
        }
        let raw = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .query_json_with_options(query, kind, group_id, limit, offset, exclude_pinned);
        serde_json::from_str(&raw).unwrap_or_else(|_| json!({ "items": [], "total": 0 }))
    }

    pub fn get_item_json(&self, id: u64) -> Option<Value> {
        let raw = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_item_json(id)?;
        serde_json::from_str(&raw).ok()
    }

    pub fn resolve_html_files_by_ids(&self, ids: &[u64]) -> std::collections::HashMap<u64, String> {
        self.store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .resolve_html_files_by_ids(ids)
    }

    pub fn toggle_pin(&self, id: u64) -> Option<bool> {
        let pinned = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .toggle_pin(id)?;
        self.event_bus.publish(&ClipboardHistoryChangedEvent {
            reason: "toggle_pin".to_string(),
            item_id: Some(id),
        });
        Some(pinned)
    }

    /// 精确设置置顶/星标状态（幂等）。
    pub fn set_pinned(&self, id: u64, want_pinned: bool) -> Option<bool> {
        let cur = self
            .get_item_json(id)?
            .get("pinned")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if cur == want_pinned {
            return Some(cur);
        }
        self.toggle_pin(id)
    }

    pub fn move_pinned_item(&self, id: u64, action: i32, visible_pinned_ids: &[u64]) -> bool {
        let ok = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .move_pinned_item(id, action, visible_pinned_ids);
        if ok {
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "move_pinned_item".to_string(),
                item_id: Some(id),
            });
        }
        ok
    }

    pub fn reorder_pinned_item(&self, drag_id: u64, target_id: u64, insert_after: bool) -> bool {
        let ok = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .reorder_pinned_item(drag_id, target_id, insert_after);
        if ok {
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "reorder_pinned_item".to_string(),
                item_id: Some(drag_id),
            });
        }
        ok
    }

    /// 将指定条目浮顶刷新时间戳（用于 `promoteOnPaste` 粘贴后浮顶契约）。
    pub fn touch_item(&self, id: u64, now_ms: u64) -> bool {
        let ok = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .touch_item(id, now_ms);
        if ok {
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "touch_item".to_string(),
                item_id: Some(id),
            });
        }
        ok
    }

    pub fn update_item_text(&self, id: u64, new_text: &str) -> bool {
        let ok = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .update_item_text(id, new_text);
        if ok {
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "update_item_text".to_string(),
                item_id: Some(id),
            });
        }
        ok
    }

    pub fn set_item_note(&self, id: u64, note: &str) -> bool {
        let ok = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .set_item_note(id, note);
        if ok {
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "set_item_note".to_string(),
                item_id: Some(id),
            });
        }
        ok
    }

    /// 按图片内容哈希批量同步备注（供屏幕贴图 -> 剪贴板 `ClipboardNoteSync` 双向回流）。
    pub fn set_note_by_content_hash(&self, content_hash: &str, note: &str) -> u32 {
        if content_hash.trim().is_empty() {
            return 0;
        }
        let updated = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .set_note_by_content_hash(content_hash, note);
        if updated > 0 {
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "set_note_by_content_hash".to_string(),
                item_id: None,
            });
        }
        updated
    }

    /// 删除单条记录，并通过 `EventBus` 发布 `ClipboardImagesDeletedEvent` 联动清理 Sidecar。
    pub fn delete_item(&self, id: u64) -> bool {
        let (deleted, pending_event) = {
            let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
            let files_json = store.collect_image_files_for_delete_json(&[id], false, false);
            let pending_event = self.collect_deleted_images_snapshot(&files_json);
            let ok = store.delete_item(id);
            (ok, pending_event)
        };
        if deleted {
            self.publish_deleted_images_if_any(pending_event);
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "delete_item".to_string(),
                item_id: Some(id),
            });
        }
        deleted
    }

    /// 批量删除记录，并发布 `ClipboardImagesDeletedEvent`。
    pub fn delete_items(&self, ids: &[u64], skip_pinned: bool) -> u32 {
        let (removed, pending_event) = {
            let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
            let files_json = store.collect_image_files_for_delete_json(ids, skip_pinned, false);
            let pending_event = self.collect_deleted_images_snapshot(&files_json);
            let count = store.delete_items_batch(ids, skip_pinned);
            (count, pending_event)
        };
        if removed > 0 {
            self.publish_deleted_images_if_any(pending_event);
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "delete_items".to_string(),
                item_id: None,
            });
        }
        removed
    }

    /// 清空历史记录（严格遵守 `keep_pinned` 置顶保护契约），并发布 `ClipboardImagesDeletedEvent` 联动清理 Sidecar。
    pub fn clear_history(&self, keep_pinned: bool) -> u32 {
        let (removed, pending_event) = {
            let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
            let files_json = store.collect_image_files_for_clear_json(keep_pinned);
            let pending_event = self.collect_deleted_images_snapshot(&files_json);
            let count = store.clear_history(keep_pinned);
            (count, pending_event)
        };
        if removed > 0 {
            self.publish_deleted_images_if_any(pending_event);
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "clear_history".to_string(),
                item_id: None,
            });
        }
        removed
    }

    pub fn query_trash_json(&self, query: &str, offset: usize, limit: usize) -> Value {
        let raw = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .query_trash_json(query, offset, limit);
        serde_json::from_str(&raw).unwrap_or_else(|_| json!({ "items": [], "total": 0 }))
    }

    pub fn restore_trash_items(&self, ids: &[u64]) -> u32 {
        let count = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .restore_trash_items(ids);
        if count > 0 {
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "restore_trash_items".to_string(),
                item_id: None,
            });
        }
        count
    }

    pub fn restore_all_trash(&self) -> u32 {
        let count = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .restore_all_trash();
        if count > 0 {
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "restore_all_trash".to_string(),
                item_id: None,
            });
        }
        count
    }

    pub fn purge_trash_items(&self, ids: &[u64]) -> u32 {
        let (removed, pending_event) = {
            let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
            let files_json = store.collect_image_files_for_delete_json(ids, false, true);
            let pending_event = self.collect_deleted_images_snapshot(&files_json);
            let count = store.purge_trash_items(ids);
            (count, pending_event)
        };
        if removed > 0 {
            self.publish_deleted_images_if_any(pending_event);
        }
        removed
    }

    pub fn empty_trash(&self) -> u32 {
        let trash_ids: Vec<u64> = self
            .query_trash_json("", 0, 5000)
            .get("items")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|it| it.get("id").and_then(Value::as_u64))
                    .collect()
            })
            .unwrap_or_default();
        let (removed, pending_event) = {
            let mut store = self.store.lock().unwrap_or_else(|p| p.into_inner());
            let files_json = store.collect_image_files_for_delete_json(&trash_ids, false, true);
            let pending_event = self.collect_deleted_images_snapshot(&files_json);
            let count = store.empty_trash();
            (count, pending_event)
        };
        if removed > 0 {
            self.publish_deleted_images_if_any(pending_event);
        }
        removed
    }

    pub fn list_groups_json(&self) -> Value {
        let raw = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .list_groups_json();
        serde_json::from_str(&raw).unwrap_or_else(|_| json!({ "groups": [] }))
    }

    pub fn create_group(&self, name: &str) -> Option<Value> {
        let raw = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .create_group(name)?;
        serde_json::from_str(&raw).ok()
    }

    pub fn rename_group(&self, group_id: &str, new_name: &str) -> bool {
        self.store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .rename_group(group_id, new_name)
    }

    pub fn delete_group(&self, group_id: &str) -> bool {
        self.store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .delete_group(group_id)
    }

    pub fn set_items_group(&self, ids: &[u64], group_id: &str) -> u32 {
        let updated = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .set_items_group(ids, group_id);
        if updated > 0 {
            self.event_bus.publish(&ClipboardHistoryChangedEvent {
                reason: "set_items_group".to_string(),
                item_id: None,
            });
        }
        updated
    }

    pub fn get_stats_json(&self) -> Value {
        let raw = self
            .store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .stats_json();
        serde_json::from_str(&raw).unwrap_or_else(|_| json!({}))
    }

    pub fn flush_durable(&self) {
        self.store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .flush_durable();
    }

    /// 优雅停机并释放 SQLite 句柄（先 WAL 截断落盘，再释放 OS 文件句柄以便退出清理或便携盘安全弹出）。
    pub fn close_for_shutdown(&self) {
        self.store
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .close_for_shutdown();
    }

    pub fn paste_queue_snapshot(&self) -> PasteQueueSnapshot {
        self.paste_queue.snapshot()
    }

    pub fn enqueue_history_ids(&self, ids: &[u64], append: bool) -> usize {
        let mut items = Vec::with_capacity(ids.len());
        for &id in ids {
            if let Some(entry) = self.get_item_json(id) {
                items.push(PasteQueueItem {
                    history_id: id,
                    kind: entry
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("text")
                        .to_string(),
                    preview: entry
                        .get("preview")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    color_hex: entry
                        .get("colorHex")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    image_width: entry
                        .get("imageWidth")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as u32,
                    image_height: entry
                        .get("imageHeight")
                        .and_then(Value::as_u64)
                        .unwrap_or(0) as u32,
                    ..Default::default()
                });
            }
        }
        self.paste_queue.enqueue_items(items, append)
    }

    pub fn drain_paste_queue_auto_fill_tab(&self) -> Vec<AutoFillStep> {
        let delay = self.get_settings().paste_queue_tab_delay_ms;
        self.paste_queue.drain_auto_fill_tab_plan(delay)
    }
}

pub type SettingsUpdatedHook = Arc<dyn Fn(&ClipboardSettings) + Send + Sync>;
pub type ShowWindowHook = Arc<dyn Fn() + Send + Sync>;
pub type OpenDataDirHook = Arc<dyn Fn(&Path) -> bool + Send + Sync>;
pub type CaptureFixedPlacementHook = Arc<dyn Fn() -> (bool, ClipboardSettings) + Send + Sync>;
pub type ItemNoteChangedHook = Arc<dyn Fn(u64, &str) + Send + Sync>;
pub type PasteQueueActionHook = Arc<dyn Fn(&Value) -> Value + Send + Sync>;
pub type PasteQueueStateChangedHook = Arc<dyn Fn(&Value) + Send + Sync>;

/// 宿主注入回调契约（遵循依赖倒置原则 DIP：`t3k-clipboard` 零反向依赖 `t3k-app`/UI/IPC）。
#[derive(Clone, Default)]
pub struct ClipboardHostHooks {
    pub on_settings_updated: Option<SettingsUpdatedHook>,
    pub on_show_window: Option<ShowWindowHook>,
    pub on_open_data_dir: Option<OpenDataDirHook>,
    pub on_capture_fixed_placement: Option<CaptureFixedPlacementHook>,
    pub on_item_note_changed: Option<ItemNoteChangedHook>,
    pub on_paste_queue_next: Option<PasteQueueActionHook>,
    pub on_paste_queue_auto_fill_tab: Option<PasteQueueActionHook>,
    pub on_paste_queue_state_changed: Option<PasteQueueStateChangedHook>,
}

/// `t3k-clipboard` OCP 功能模块扩展接入（注册 `clipboard.*` 与 `history.*` 全套强类型 RPC）。
pub struct ClipboardModule {
    manager: Arc<ClipboardManager>,
    hooks: ClipboardHostHooks,
}

impl ClipboardModule {
    pub fn new(manager: Arc<ClipboardManager>) -> Self {
        Self {
            manager,
            hooks: ClipboardHostHooks::default(),
        }
    }

    pub fn with_host_hooks(mut self, hooks: ClipboardHostHooks) -> Self {
        self.hooks = hooks;
        self
    }

    pub fn open_in(data_dir: PathBuf, event_bus: Arc<EventBus>) -> Self {
        Self::new(Arc::new(ClipboardManager::open(data_dir, event_bus)))
    }

    pub fn manager(&self) -> &Arc<ClipboardManager> {
        &self.manager
    }

    pub fn apply_settings_patch(cur: &mut ClipboardSettings, payload: &Value) {
        if let Some(v) = payload.get("enabled").and_then(Value::as_bool) {
            cur.enabled = v;
        }
        if let Some(v) = payload.get("hotkey").and_then(Value::as_str) {
            cur.hotkey = v.to_string();
        }
        if let Some(v) = payload.get("maxItems").and_then(Value::as_u64) {
            cur.max_items = v as u32;
        }
        if let Some(v) = payload.get("maxDays").and_then(Value::as_u64) {
            cur.max_days = v as u32;
        }
        if let Some(v) = payload.get("trashRetentionDays").and_then(Value::as_u64) {
            cur.trash_retention_days = v as u32;
        }
        if let Some(v) = payload.get("maxImageMb").and_then(Value::as_u64) {
            cur.max_image_mb = v as u32;
        }
        if let Some(v) = payload.get("maxImageStorageMb").and_then(Value::as_u64) {
            cur.max_image_storage_mb = v as u32;
        }
        if let Some(v) = payload.get("autoPaste").and_then(Value::as_bool) {
            cur.auto_paste = v;
        }
        if let Some(v) = payload.get("plainTextByDefault").and_then(Value::as_bool) {
            cur.plain_text_by_default = v;
        }
        if let Some(v) = payload.get("captureImages").and_then(Value::as_bool) {
            cur.capture_images = v;
        }
        if let Some(v) = payload.get("captureFiles").and_then(Value::as_bool) {
            cur.capture_files = v;
        }
        if let Some(v) = payload.get("dedupEnabled").and_then(Value::as_bool) {
            cur.dedup_enabled = v;
        }
        if let Some(v) = payload.get("promoteOnPaste").and_then(Value::as_bool) {
            cur.promote_on_paste = v;
        }
        if let Some(v) = payload
            .get("hidePinnedInOtherCategories")
            .and_then(Value::as_bool)
        {
            cur.hide_pinned_in_other_categories = v;
        }
        if let Some(v) = payload.get("hideOnBlur").and_then(Value::as_bool) {
            cur.hide_on_blur = v;
        }
        if let Some(v) = payload.get("hideOnPaste").and_then(Value::as_bool) {
            cur.hide_on_paste = v;
        }
        if let Some(v) = payload.get("hideOnPin").and_then(Value::as_bool) {
            cur.hide_on_pin = v;
        }
        if let Some(v) = payload.get("keepOpenAfterDrag").and_then(Value::as_bool) {
            cur.keep_open_after_drag = v;
        }
        if let Some(v) = payload.get("singleClickPaste").and_then(Value::as_bool) {
            cur.single_click_paste = v;
        }
        if let Some(v) = payload
            .get("autoFocusSearchOnShow")
            .and_then(Value::as_bool)
        {
            cur.auto_focus_search_on_show = v;
        }
        if let Some(v) = payload.get("showPreviewPane").and_then(Value::as_bool) {
            cur.show_preview_pane = v;
        }
        if let Some(v) = payload.get("minimalMode").and_then(Value::as_bool) {
            cur.minimal_mode = v;
        }
        if let Some(v) = payload.get("lockWindowBounds").and_then(Value::as_bool) {
            cur.lock_window_bounds = v;
        }
        if let Some(v) = payload
            .get("densityScopeHintDismissed")
            .and_then(Value::as_bool)
        {
            cur.density_scope_hint_dismissed = v;
        }
        if let Some(v) = payload.get("maxImageMB").and_then(Value::as_u64) {
            cur.max_image_mb = v as u32;
        }
        let mut width_patched = false;
        let explicit_single_w = payload.get("singlePaneWidthDip").and_then(Value::as_i64);
        let explicit_split_w = payload.get("splitPaneWidthDip").and_then(Value::as_i64);
        if let Some(v) = payload.get("windowWidthDip").and_then(Value::as_i64) {
            cur.window_width_dip = v as i32;
            width_patched = true;
        }
        if let Some(v) = payload.get("windowHeightDip").and_then(Value::as_i64) {
            cur.window_height_dip = v as i32;
        }
        if let Some(v) = explicit_single_w {
            cur.single_pane_width_dip = v as i32;
        }
        if let Some(v) = explicit_split_w {
            cur.split_pane_width_dip = v as i32;
        }
        // #553 防回归：设置页调整 windowWidthDip 时若未显式指定分栏宽度，同步更新当前活跃栏位宽度，
        // 避免下次唤起窗口被陈旧 splitPaneWidthDip/singlePaneWidthDip 覆盖导致设宽失效。
        if width_patched {
            let is_single_layout = !cur.show_preview_pane || cur.minimal_mode;
            if is_single_layout && explicit_single_w.is_none() {
                cur.single_pane_width_dip = cur.window_width_dip;
            } else if !is_single_layout && explicit_split_w.is_none() {
                cur.split_pane_width_dip = cur.window_width_dip;
            }
        }
        if let Some(v) = payload.get("fixedX").and_then(Value::as_i64) {
            cur.fixed_x = v as i32;
        }
        if let Some(v) = payload.get("fixedY").and_then(Value::as_i64) {
            cur.fixed_y = v as i32;
        }
        if let Some(v) = payload.get("hasFixedAnchor").and_then(Value::as_bool) {
            cur.has_fixed_anchor = v;
        }
        if let Some(v) = payload.get("fixedMonitorDevice").and_then(Value::as_str) {
            cur.fixed_monitor_device = v.to_string();
        }
        if let Some(v) = payload.get("lastX").and_then(Value::as_i64) {
            cur.last_x = v as i32;
        }
        if let Some(v) = payload.get("lastY").and_then(Value::as_i64) {
            cur.last_y = v as i32;
        }
        if let Some(v) = payload.get("hasLastAnchor").and_then(Value::as_bool) {
            cur.has_last_anchor = v;
        }
        if let Some(v) = payload.get("lastMonitorDevice").and_then(Value::as_str) {
            cur.last_monitor_device = v.to_string();
        }
        if let Some(v) = payload.get("splitRatio").and_then(Value::as_f64)
            && v.is_finite()
        {
            cur.split_ratio = (v as f32).clamp(0.30, 0.75);
        }
        if let Some(v) = payload.get("listDensity").and_then(Value::as_str) {
            cur.list_density = normalize_list_density(v);
        }
        if let Some(v) = payload
            .get("rememberDensityPerCategory")
            .and_then(Value::as_bool)
        {
            cur.remember_density_per_category = v;
        }
        if let Some(obj) = payload
            .get("listDensityByCategory")
            .and_then(Value::as_object)
        {
            let mut next_map = HashMap::new();
            for (k, v) in obj {
                if let Some(s) = v.as_str() {
                    next_map.insert(k.clone(), s.to_string());
                }
            }
            cur.list_density_by_category = normalize_density_by_category(&next_map);
        }
        if payload
            .get("resetListDensityByCategory")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            cur.list_density_by_category.clear();
        }
        if let Some(v) = payload.get("hoverPreviewMode").and_then(Value::as_str) {
            cur.hover_preview_mode = normalize_hover_preview_mode(v);
        }
        if let Some(v) = payload.get("windowPositionMode").and_then(Value::as_str) {
            cur.window_position_mode = normalize_window_position_mode(v);
        }
        if let Some(v) = payload.get("excludedApps").and_then(Value::as_str) {
            cur.excluded_apps = v.to_string();
        }
        if let Some(v) = payload.get("sameBaseImagePolicy").and_then(Value::as_str) {
            cur.same_base_image_policy = SameBaseImagePolicy::parse_loose(v);
        }
        if let Some(v) = payload.get("pasteQueuePasteHotkey").and_then(Value::as_str) {
            cur.paste_queue_paste_hotkey = v.to_string();
        }
        if let Some(v) = payload
            .get("pasteQueueRecordHotkey")
            .and_then(Value::as_str)
        {
            cur.paste_queue_record_hotkey = v.to_string();
        }
        if let Some(v) = payload
            .get("pasteQueueAutoFillHotkey")
            .and_then(Value::as_str)
        {
            cur.paste_queue_auto_fill_hotkey = v.to_string();
        }
        if let Some(v) = payload.get("pasteQueueHijackCtrlV").and_then(Value::as_bool) {
            cur.paste_queue_hijack_ctrl_v = v;
        }
        if let Some(v) = payload.get("pasteQueueShowOverlay").and_then(Value::as_bool) {
            cur.paste_queue_show_overlay = v;
        }
        if let Some(v) = payload.get("pasteQueueTabDelayMs").and_then(Value::as_u64) {
            cur.paste_queue_tab_delay_ms = v as u32;
        }
        if let Some(v) = payload
            .pointer("/dlp/ttlSeconds")
            .or_else(|| payload.get("dlpTtlSeconds"))
            .or_else(|| payload.get("ttlSeconds"))
            .and_then(Value::as_u64)
        {
            cur.dlp_ttl_seconds = v;
        }
    }
}

impl FeatureModule for ClipboardModule {
    fn descriptor(&self) -> ModuleDescriptor {
        let def = ClipboardSettings::default();
        ModuleDescriptor {
            id: MODULE_ID.to_string(),
            i18n_namespace: MODULE_ID.to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnHotkey,
            hotkeys: vec![
                HotkeySpec {
                    action_id: "clipboard.toggle".to_string(),
                    default_shortcut: def.hotkey.clone(),
                    allow_in_fullscreen_default: false,
                },
                HotkeySpec {
                    action_id: "clipboard.pasteQueueNext".to_string(),
                    default_shortcut: def.paste_queue_paste_hotkey.clone(),
                    allow_in_fullscreen_default: false,
                },
                HotkeySpec {
                    action_id: "clipboard.pasteQueueRecord".to_string(),
                    default_shortcut: def.paste_queue_record_hotkey.clone(),
                    allow_in_fullscreen_default: false,
                },
                HotkeySpec {
                    action_id: "clipboard.pasteQueueAutoFill".to_string(),
                    default_shortcut: def.paste_queue_auto_fill_hotkey.clone(),
                    allow_in_fullscreen_default: false,
                },
            ],
            config_sections: vec![ConfigSectionSpec {
                section_pointer: CONFIG_SECTION_POINTER.to_string(),
                schema_version: 1,
                defaults: serde_json::to_value(&def).unwrap_or_else(|_| json!({})),
            }],
            compat_dimensions: vec![
                CompatDimension::OsAndDesktopShell,
                CompatDimension::DisplayTopologyAndVirtualDesktop,
                CompatDimension::SafeStorageCloudAndNetworkPath,
                CompatDimension::HighRateInputAndFullscreenGuard,
                CompatDimension::I18n16LocalesAndRtl,
                CompatDimension::PortableAndAtomicPersistence,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        // ── clipboard.* ──
        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "clipboard.getSettings", move |_req| {
            Ok(serde_json::to_value(mgr.get_settings()).unwrap_or_else(|_| json!({})))
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_settings_upd = self.hooks.on_settings_updated.clone();
        router.register_fn(MODULE_ID, "clipboard.updateSettings", move |req| {
            if !req.payload.is_object() {
                return Err(RpcError::new("INVALID_PARAMS", "invalid payload"));
            }
            let mut next = mgr.get_settings();
            Self::apply_settings_patch(&mut next, &req.payload);
            let updated = mgr.update_settings(next);
            if let Some(cb) = &on_settings_upd {
                cb(&updated);
            }
            Ok(json!({ "success": true, "settings": updated }))
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "clipboard.clearHistory", move |req| {
            let keep_pinned = req
                .payload
                .get("keepPinned")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let removed = mgr.clear_history(keep_pinned);
            Ok(json!({ "success": true, "removed": removed, "keepPinned": keep_pinned }))
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "clipboard.getStats", move |_req| {
            Ok(mgr.get_stats_json())
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "clipboard.queryItems", move |req| {
            let query = req
                .payload
                .get("query")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let kind = req
                .payload
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("all");
            let group_id = req
                .payload
                .get("groupId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let limit = req
                .payload
                .get("limit")
                .and_then(Value::as_u64)
                .unwrap_or(80) as usize;
            let offset = req
                .payload
                .get("offset")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let exclude_pinned = req
                .payload
                .get("excludePinned")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Ok(mgr.query_items_json(query, kind, group_id, limit, offset, exclude_pinned))
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "clipboard.getItem", move |req| {
            let id = req.payload.get("id").and_then(Value::as_u64).unwrap_or(0);
            match mgr.get_item_json(id) {
                Some(item) => Ok(item),
                None => Err(RpcError::new("NOT_FOUND", "clipboard item not found")),
            }
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "clipboard.togglePin", move |req| {
            let id = req.payload.get("id").and_then(Value::as_u64).unwrap_or(0);
            match mgr.toggle_pin(id) {
                Some(pinned) => Ok(json!({ "success": true, "id": id, "pinned": pinned })),
                None => Err(RpcError::new("NOT_FOUND", "clipboard item not found")),
            }
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "clipboard.deleteItem", move |req| {
            let id = req.payload.get("id").and_then(Value::as_u64).unwrap_or(0);
            let ok = mgr.delete_item(id);
            Ok(json!({ "success": ok, "id": id }))
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_note = self.hooks.on_item_note_changed.clone();
        router.register_fn(MODULE_ID, "clipboard.setNote", move |req| {
            let id = req.payload.get("id").and_then(Value::as_u64).unwrap_or(0);
            let note = req
                .payload
                .get("note")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let ok = mgr.set_item_note(id, note);
            if ok && let Some(cb) = &on_note {
                cb(id, note);
            }
            Ok(json!({ "success": ok, "id": id }))
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_show = self.hooks.on_show_window.clone();
        router.register_fn(MODULE_ID, "clipboard.showWindow", move |_req| {
            if let Some(cb) = &on_show {
                cb();
            }
            Ok(json!({ "success": true, "enabled": mgr.get_settings().enabled }))
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_open_dir = self.hooks.on_open_data_dir.clone();
        router.register_fn(MODULE_ID, "clipboard.openDataDir", move |_req| {
            let dir = mgr.data_dir();
            let opened = on_open_dir.as_ref().map(|cb| cb(dir)).unwrap_or(true);
            Ok(json!({
                "success": opened,
                "dataDir": dir.to_string_lossy(),
            }))
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_cap_fixed = self.hooks.on_capture_fixed_placement.clone();
        router.register_fn(MODULE_ID, "clipboard.captureFixedPlacement", move |_req| {
            if let Some(cb) = &on_cap_fixed {
                let (captured, settings) = cb();
                return Ok(json!({
                    "success": true,
                    "captured": captured,
                    "windowPositionMode": settings.window_position_mode,
                    "hasFixedAnchor": settings.has_fixed_anchor,
                    "settings": settings,
                }));
            }
            let s = mgr.get_settings();
            Ok(json!({
                "success": true,
                "captured": false,
                "windowPositionMode": s.window_position_mode,
                "hasFixedAnchor": s.has_fixed_anchor,
                "settings": s,
            }))
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_reset_upd = self.hooks.on_settings_updated.clone();
        router.register_fn(MODULE_ID, "clipboard.resetPlacement", move |_req| {
            let mut s = mgr.get_settings();
            s.window_position_mode = "follow_mouse".to_string();
            s.has_fixed_anchor = false;
            s.has_last_anchor = false;
            s.fixed_x = 0;
            s.fixed_y = 0;
            s.fixed_monitor_device.clear();
            s.last_x = 0;
            s.last_y = 0;
            s.last_monitor_device.clear();
            s.lock_window_bounds = false;
            s.window_width_dip = 760;
            s.single_pane_width_dip = 420;
            s.split_pane_width_dip = 760;
            s.window_height_dip = 560;
            let updated = mgr.update_settings(s);
            if let Some(cb) = &on_reset_upd {
                cb(&updated);
            }
            Ok(json!({ "success": true, "settings": updated }))
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "clipboard.pasteQueue.getState", move |_req| {
            Ok(mgr.paste_queue().to_json())
        })?;

        let mgr = Arc::clone(&self.manager);
        router.register_fn(MODULE_ID, "clipboard.getPasteQueueState", move |_req| {
            Ok(mgr.paste_queue().to_json())
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_pq_change = self.hooks.on_paste_queue_state_changed.clone();
        router.register_fn(MODULE_ID, "clipboard.pasteQueue.enqueueSplitLines", move |req| {
            let text = req
                .payload
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let append = req
                .payload
                .get("append")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let added = mgr.paste_queue().enqueue_split_lines(text, append);
            let state = mgr.paste_queue().to_json();
            if let Some(cb) = &on_pq_change {
                cb(&state);
            }
            Ok(json!({ "success": true, "added": added, "state": state }))
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_pq_change = self.hooks.on_paste_queue_state_changed.clone();
        router.register_fn(MODULE_ID, "clipboard.pasteQueue.toggleRecording", move |_req| {
            let recording = mgr.paste_queue().toggle_recording();
            let state = mgr.paste_queue().to_json();
            if let Some(cb) = &on_pq_change {
                cb(&state);
            }
            Ok(json!({ "success": true, "recording": recording, "state": state }))
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_pq_change = self.hooks.on_paste_queue_state_changed.clone();
        router.register_fn(MODULE_ID, "clipboard.togglePasteQueueRecording", move |_req| {
            let _ = mgr.paste_queue().toggle_recording();
            let state = mgr.paste_queue().to_json();
            if let Some(cb) = &on_pq_change {
                cb(&state);
            }
            Ok(state)
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_pq_change = self.hooks.on_paste_queue_state_changed.clone();
        router.register_fn(MODULE_ID, "clipboard.pasteQueue.clear", move |_req| {
            mgr.paste_queue().clear();
            let state = mgr.paste_queue().to_json();
            if let Some(cb) = &on_pq_change {
                cb(&state);
            }
            Ok(json!({ "success": true, "state": state }))
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_pq_change = self.hooks.on_paste_queue_state_changed.clone();
        router.register_fn(MODULE_ID, "clipboard.clearPasteQueue", move |_req| {
            mgr.paste_queue().clear();
            let state = mgr.paste_queue().to_json();
            if let Some(cb) = &on_pq_change {
                cb(&state);
            }
            Ok(state)
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_pq_next = self.hooks.on_paste_queue_next.clone();
        router.register_fn(MODULE_ID, "clipboard.pasteQueueNext", move |req| {
            if let Some(cb) = &on_pq_next {
                return Ok(cb(&req.payload));
            }
            let _ = mgr.paste_queue().consume_next();
            Ok(mgr.paste_queue().to_json())
        })?;

        let mgr = Arc::clone(&self.manager);
        let on_pq_af = self.hooks.on_paste_queue_auto_fill_tab.clone();
        router.register_fn(MODULE_ID, "clipboard.pasteQueueAutoFillTab", move |req| {
            if let Some(cb) = &on_pq_af {
                return Ok(cb(&req.payload));
            }
            let _ = mgr.drain_paste_queue_auto_fill_tab();
            Ok(mgr.paste_queue().to_json())
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!(
            "[Clipboard] 剪贴板与粘贴队列模块已激活 (FaultDomain::CoreHost, rlib 零 FFI, data_dir={:?})",
            self.manager.data_dir()
        );
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.manager.paste_queue().clear();
        self.manager.flush_durable();
        t3k_info!("[Clipboard] 剪贴板模块已优雅落盘并停用");
        Ok(())
    }
}

#[cfg(test)]
mod manager_patch_tests {
    use super::*;

    #[test]
    fn apply_settings_patch_syncs_active_pane_width_on_window_width_change_553() {
        let mut s = ClipboardSettings {
            show_preview_pane: true,
            minimal_mode: false,
            split_pane_width_dip: 760,
            single_pane_width_dip: 460,
            ..Default::default()
        };

        ClipboardModule::apply_settings_patch(&mut s, &json!({ "windowWidthDip": 920 }));
        assert_eq!(s.window_width_dip, 920);
        assert_eq!(s.split_pane_width_dip, 920);
        assert_eq!(s.single_pane_width_dip, 460);

        // 切单栏模式后修改 windowWidthDip 联动同步 singlePaneWidthDip
        ClipboardModule::apply_settings_patch(
            &mut s,
            &json!({ "showPreviewPane": false, "windowWidthDip": 510 }),
        );
        assert_eq!(s.window_width_dip, 510);
        assert_eq!(s.single_pane_width_dip, 510);
        assert_eq!(s.split_pane_width_dip, 920);

        // 若调用方显式指定了 splitPaneWidthDip，则尊重显式值不覆盖
        ClipboardModule::apply_settings_patch(
            &mut s,
            &json!({ "showPreviewPane": true, "windowWidthDip": 840, "splitPaneWidthDip": 900 }),
        );
        assert_eq!(s.window_width_dip, 840);
        assert_eq!(s.split_pane_width_dip, 900);
    }
}
