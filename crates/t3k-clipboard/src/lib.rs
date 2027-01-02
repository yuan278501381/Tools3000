//! `t3k-clipboard` — Tools3000 纯 Rust 2024 剪贴板管理与粘贴队列协调层。
//!
//! 涵盖能力：
//! - 直接以 `rlib` 零 FFI 依赖 `tools3000_clipboard_rs`（完整 `history.t3k` V1~V5 持久化、去重、分组与回收站）；
//! - 全进程互斥 `ScopedClipboardSession`（先 `CloseClipboard` 再释放进程锁，彻底杜绝同进程并发 UAF `0xC0000005`）；
//! - `ClipboardManager` 协调层（85ms 去抖、格式嗅探、对接 `t3k-system::safe_path` 防云盘占位符水化、
//!   `append`/`replace_base` 同底图策略、严守 `keepPinned` 与经 `EventBus` 发布 `ClipboardImagesDeletedEvent`）；
//! - `PasteQueueEngine` 完整粘贴队列引擎（录制/顺序粘贴/跳过/回退/循环/自动 Tab 填充/拆行入队）；
//! - `clipboard.*` 与 `history.*` 强类型 RPC 路由及 `t3k-extension-sdk::FeatureModule` 接入。

pub mod constants;
pub mod events;
pub mod manager;
pub mod paste_queue;
pub mod policy;
pub mod session;

pub use tools3000_clipboard_rs::blob_store::{
    blob_shard_bucket, resolve_blob_read_path, resolve_blob_write_path,
};
pub use events::{ClipboardHistoryChangedEvent, ClipboardImagesDeletedEvent};
pub use manager::{
    ClipboardHostHooks, ClipboardManager, ClipboardModule, ClipboardSettings,
    ReannotatedImageIngestRequest, ReannotatedImageIngestResult,
};
pub use paste_queue::{
    AutoFillStep, PasteQueueEngine, PasteQueueItem, PasteQueueSnapshot, make_single_line_preview,
    snapshot_to_json, split_non_empty_lines,
};
pub use policy::{
    ClipboardCaptureDecision, ClipboardDebounceGate, ClipboardFormatSummary,
    ClipboardToggleAction, ClipboardToggleState, DebounceDecision, SafeFileSniffReport,
    SameBaseImagePolicy, decide_clipboard_capture_policy, decide_clipboard_toggle_action,
    is_excluded_process_name, is_file_attrs_blocked_by_cloud_guard, is_spreadsheet_format_name,
    is_spreadsheet_process_name, is_valid_cf_html_payload, normalize_density_by_category,
    normalize_density_category, normalize_hover_preview_mode, normalize_list_density,
    normalize_process_key, normalize_window_position_mode, should_hide_on_toggle,
    should_prefer_text_over_delayed_dib, sniff_clipboard_file_paths_safe,
};
#[cfg(windows)]
pub use session::Win32ClipboardOsOps;
pub use session::{
    ClipboardOsOps, ProcessClipboardGuard, ProcessClipboardLock, ScopedClipboardSession,
};

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use serde_json::{Value, json};
    use t3k_extension_sdk::{FaultDomain, ModuleRegistry, RpcRequest};
    use t3k_system::events::EventBus;

    use super::*;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("t3k_clip_test_{tag}_{ts}_{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[derive(Clone)]
    struct TracingOsOps {
        log: Arc<Mutex<Vec<&'static str>>>,
        concurrent_open: Arc<AtomicUsize>,
        max_concurrent_open: Arc<AtomicUsize>,
    }

    impl TracingOsOps {
        fn new() -> Self {
            Self {
                log: Arc::new(Mutex::new(Vec::new())),
                concurrent_open: Arc::new(AtomicUsize::new(0)),
                max_concurrent_open: Arc::new(AtomicUsize::new(0)),
            }
        }
    }

    impl ClipboardOsOps for TracingOsOps {
        fn open_clipboard(&self, _owner_hwnd: usize) -> Result<(), u32> {
            let cur = self.concurrent_open.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_concurrent_open.fetch_max(cur, Ordering::SeqCst);
            self.log.lock().unwrap().push("open_clipboard");
            Ok(())
        }

        fn close_clipboard(&self) {
            self.log.lock().unwrap().push("close_clipboard");
            self.concurrent_open.fetch_sub(1, Ordering::SeqCst);
        }

        fn on_lock_acquired(&self) {
            self.log.lock().unwrap().push("lock_acquired");
        }

        fn on_lock_releasing(&self) {
            self.log.lock().unwrap().push("lock_releasing");
        }
    }

    #[test]
    fn scoped_clipboard_session_closes_os_before_releasing_process_lock_and_serializes_threads() {
        let lock = Arc::new(ProcessClipboardLock::new());
        let ops = TracingOsOps::new();

        {
            let mut session = ScopedClipboardSession::with_lock_and_ops(&lock, ops.clone());
            assert!(session.open(0, 1, 0, Some(Duration::ZERO)));
            assert!(session.is_open());

            // 持有期间同进程 0ms 非阻塞试探必须立即被互斥拒绝，绝不重入 OpenClipboard(nullptr)
            let mut competing = ScopedClipboardSession::with_lock_and_ops(&lock, ops.clone());
            assert!(!competing.open(0, 1, 0, Some(Duration::ZERO)));
        }

        // 严格顺序断言：lock_acquired -> open_clipboard -> close_clipboard -> lock_releasing
        let events = ops.log.lock().unwrap().clone();
        assert_eq!(
            events,
            vec![
                "lock_acquired",
                "open_clipboard",
                "close_clipboard",
                "lock_releasing"
            ]
        );

        // 多线程高并发争抢验证：最大同时打开剪贴板数恒 <= 1
        let ops_mt = TracingOsOps::new();
        let mut handles = Vec::new();
        for _ in 0..8 {
            let l = Arc::clone(&lock);
            let o = ops_mt.clone();
            handles.push(std::thread::spawn(move || {
                for _ in 0..25 {
                    let mut s = ScopedClipboardSession::with_lock_and_ops(&l, o.clone());
                    assert!(s.open(0, 3, 2, None));
                    std::thread::yield_now();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
        assert_eq!(ops_mt.max_concurrent_open.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn paste_queue_engine_full_lifecycle_recording_skip_back_loop_autotab_and_split() {
        let pq = PasteQueueEngine::new();
        assert!(!pq.is_active_fast());

        // 1. 拆行入队过滤空白行
        let added = pq.enqueue_split_lines("  alice@example.com \r\n\n  bob@example.com  \n   \ncarol@example.com", false);
        assert_eq!(added, 3);
        assert!(pq.is_active_fast());
        assert!(pq.has_pending_fast());

        // 2. 顺序消费 + 跳过 + 回退
        let (first, completed) = pq.consume_next();
        assert!(!completed);
        assert_eq!(first.unwrap().inline_text, "alice@example.com");

        let (skipped, completed2) = pq.skip_next();
        assert!(skipped && !completed2);
        assert_eq!(pq.snapshot().current_item().unwrap().inline_text, "carol@example.com");

        assert!(pq.step_back());
        assert_eq!(pq.snapshot().current_item().unwrap().inline_text, "bob@example.com");

        // 3. 循环模式：贴完最后一条回到第 0 条不解散队列
        pq.set_loop_mode(true);
        let (b, c1) = pq.consume_next();
        assert_eq!(b.unwrap().inline_text, "bob@example.com");
        assert!(!c1);
        let (c, c2) = pq.consume_next();
        assert_eq!(c.unwrap().inline_text, "carol@example.com");
        assert!(!c2);
        assert_eq!(pq.snapshot().current_index, 0);

        // 4. 自动 Tab 连填计划（关闭循环后顺序清空并在前 N-1 项附带 Tab）
        pq.set_loop_mode(false);
        let steps = pq.drain_auto_fill_tab_plan(80);
        assert_eq!(steps.len(), 3);
        assert!(steps[0].send_tab_after);
        assert!(steps[1].send_tab_after);
        assert!(!steps[2].send_tab_after);
        assert_eq!(steps[0].tab_delay_ms, 80);
        assert!(!pq.is_active_fast());

        // 4b. 自动连填运行期间即使队列最后一项已出队，active 仍保持 true 供界面保留「停止连填」入口
        pq.set_auto_filling(true);
        assert!(pq.is_active_fast());
        assert!(pq.snapshot().active);
        assert!(pq.snapshot().auto_filling);
        pq.set_auto_filling(false);
        assert!(!pq.is_active_fast());

        // 5. 录制态 650ms 内同 history_id 合并就地刷新
        assert!(pq.toggle_recording());
        assert!(pq.is_recording_fast());
        assert!(pq.append_item_at(
            PasteQueueItem {
                history_id: 42,
                preview: "v1".to_string(),
                ..Default::default()
            },
            1000
        ));
        assert!(pq.append_item_at(
            PasteQueueItem {
                history_id: 42,
                preview: "v2-cleaned".to_string(),
                ..Default::default()
            },
            1200
        ));
        assert_eq!(pq.snapshot().items.len(), 1);
        assert_eq!(pq.snapshot().items[0].preview, "v2-cleaned");
    }

    #[test]
    fn clipboard_manager_same_base_policy_keep_pinned_event_bus_and_cloud_guard() {
        let dir = unique_temp_dir("mgr");
        let bus = Arc::new(EventBus::new());
        let deleted_events: Arc<Mutex<Vec<ClipboardImagesDeletedEvent>>> =
            Arc::new(Mutex::new(Vec::new()));
        let rec = Arc::clone(&deleted_events);
        let _sub = bus.subscribe_scoped::<ClipboardImagesDeletedEvent, _>(move |ev| {
            rec.lock().unwrap().push(ev.clone());
        });

        let mgr = ClipboardManager::open(dir.clone(), Arc::clone(&bus));

        // 1. 同底图策略：append 保留两张；replace_base 原位覆盖未置顶旧条
        let png_v1 = b"\x89PNG\r\n\x1a\nBASE_V1_BYTES".to_vec();
        let png_v2 = b"\x89PNG\r\n\x1a\nBASE_V2_ANNOTATED".to_vec();
        let png_v3 = b"\x89PNG\r\n\x1a\nBASE_V3_ANNOTATED".to_vec();

        let id1 = mgr.ingest_image_png(
            &png_v1,
            100,
            80,
            "tools3000.exe",
            "base_sha_abc",
            Some(SameBaseImagePolicy::Append),
        );
        let id2 = mgr.ingest_image_png(
            &png_v2,
            100,
            80,
            "tools3000.exe",
            "base_sha_abc",
            Some(SameBaseImagePolicy::Append),
        );
        assert_ne!(id1, 0);
        assert_ne!(id2, 0);
        assert_ne!(id1, id2);
        assert_eq!(mgr.query_items_json("", "image", "", 20, 0, false)["total"], 2);

        // 置顶 id1，确保 replace_base 不会误覆盖置顶条目，仅替换未置顶同组旧条 id2
        assert_eq!(mgr.toggle_pin(id1), Some(true));
        let id3 = mgr.ingest_image_png(
            &png_v3,
            100,
            80,
            "tools3000.exe",
            "base_sha_abc",
            Some(SameBaseImagePolicy::ReplaceBase),
        );
        assert_ne!(id3, 0);
        // 应保留置顶的 id1 + 新入库的 id3，共 2 张
        let img_list = mgr.query_items_json("", "image", "", 20, 0, false);
        assert_eq!(img_list["total"], 2);

        // 2. 清空历史严守 keepPinned=true，仅删未置顶 id3 并通过 EventBus 发布 ClipboardImagesDeletedEvent
        let removed = mgr.clear_history(true);
        assert_eq!(removed, 1);
        assert!(mgr.get_item_json(id1).is_some());
        let events = deleted_events.lock().unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].image_paths.len(), 1);
        assert_eq!(events[0].preloaded_png_bytes.len(), 1);
        drop(events);

        // 3. 云占位符属性守卫与去抖闸门验证
        assert!(is_file_attrs_blocked_by_cloud_guard(0x0040_0000)); // FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        assert!(!is_file_attrs_blocked_by_cloud_guard(0x0000_0020)); // FILE_ATTRIBUTE_ARCHIVE
        assert_eq!(mgr.evaluate_clipboard_update(10, 1000), DebounceDecision::Accept);
        assert_eq!(
            mgr.evaluate_clipboard_update(10, 1020),
            DebounceDecision::DuplicateSequence
        );
        assert!(matches!(
            mgr.evaluate_clipboard_update(11, 1030),
            DebounceDecision::Debounced { .. }
        ));
        mgr.begin_internal_clipboard_bypass();
        assert_eq!(
            mgr.evaluate_clipboard_update(12, 2000),
            DebounceDecision::SuppressedInternal
        );
        mgr.end_internal_clipboard_bypass(13);
        assert_eq!(
            mgr.evaluate_clipboard_update(13, 2100),
            DebounceDecision::SuppressedInternal
        );

        // 4. 持久化 history.db 重开可读验证
        mgr.flush_durable();
        assert!(dir.join("history.db").exists());
        drop(mgr);
        let mgr_reopened = ClipboardManager::open(dir.clone(), Arc::clone(&bus));
        assert!(mgr_reopened.get_item_json(id1).is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn feature_module_registers_clipboard_and_history_rpcs() {
        let dir = unique_temp_dir("rpc");
        let bus = Arc::new(EventBus::new());
        let module = ClipboardModule::open_in(dir.clone(), bus);
        let mgr = Arc::clone(module.manager());
        let item_id = mgr.ingest_text("hello tools3000", "notepad.exe", None, None);
        assert_ne!(item_id, 0);

        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module))
            .expect("clipboard module registration ok");

        let core_ids: Vec<&str> = reg
            .descriptors_in_domain(FaultDomain::CoreHost)
            .into_iter()
            .map(|d| d.id.as_str())
            .collect();
        assert_eq!(core_ids, vec!["clipboard"]);

        let q_resp = reg.dispatch_rpc(&RpcRequest {
            method: "clipboard.queryItems".to_string(),
            trace_id: "cb-1".to_string(),
            payload: json!({ "limit": 10 }),
        });
        assert!(q_resp.ok);
        let items = q_resp.data.unwrap()["items"].as_array().cloned().unwrap();
        assert_eq!(items.len(), 1);

        // P0-12: ClipboardModule 不再注册截图域 history.*，避免与截图历史串台
        let hist_unreg = reg.dispatch_rpc(&RpcRequest {
            method: "history.getAll".to_string(),
            trace_id: "cb-1b".to_string(),
            payload: json!({}),
        });
        assert!(!hist_unreg.ok);

        let pin = reg.dispatch_rpc(&RpcRequest {
            method: "clipboard.togglePin".to_string(),
            trace_id: "cb-2".to_string(),
            payload: json!({ "id": item_id }),
        });
        assert!(pin.ok);
        assert_eq!(pin.data.unwrap()["pinned"], Value::Bool(true));

        let clear_keep = reg.dispatch_rpc(&RpcRequest {
            method: "clipboard.clearHistory".to_string(),
            trace_id: "cb-3".to_string(),
            payload: json!({ "keepPinned": true }),
        });
        assert!(clear_keep.ok);
        assert_eq!(clear_keep.data.unwrap()["removed"], 0);

        let pq_resp = reg.dispatch_rpc(&RpcRequest {
            method: "clipboard.pasteQueue.enqueueSplitLines".to_string(),
            trace_id: "cb-4".to_string(),
            payload: json!({ "text": "row1\nrow2" }),
        });
        assert!(pq_resp.ok);
        assert_eq!(pq_resp.data.unwrap()["added"], 2);

        // P0-24: DLP ttlSeconds 过期自动清理验证
        let hydrated = mgr.hydrate_from_config_value(&json!({ "dlp": { "ttlSeconds": 60 } }));
        assert_eq!(hydrated.dlp_ttl_seconds, 60);
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let purged = mgr.purge_expired_by_ttl(60, now_ms + 120_000);
        assert_eq!(purged, 1);
        let after_purge = mgr.query_items_json("", "all", "", 10, 0, false);
        assert_eq!(after_purge["items"].as_array().unwrap().len(), 0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn trash_soft_delete_restore_and_single_delete_event_bus_payload() {
        let dir = unique_temp_dir("trash");
        let bus = Arc::new(EventBus::new());
        let deleted_events: Arc<Mutex<Vec<ClipboardImagesDeletedEvent>>> =
            Arc::new(Mutex::new(Vec::new()));
        let rec = Arc::clone(&deleted_events);
        let _sub = bus.subscribe_scoped::<ClipboardImagesDeletedEvent, _>(move |ev| {
            rec.lock().unwrap().push(ev.clone());
        });

        let mgr = ClipboardManager::open(dir.clone(), Arc::clone(&bus));
        let png = b"\x89PNG\r\n\x1a\nSIDE_CAR_TEST_PNG".to_vec();
        let img_id = mgr.ingest_image_png(
            &png,
            64,
            64,
            "tools3000.exe",
            "grp_trash",
            Some(SameBaseImagePolicy::Append),
        );
        assert_ne!(img_id, 0);

        // 删除单条图片记录：不仅移入回收站，同时发布 ClipboardImagesDeletedEvent 附带原 PNG 字节供 Sidecar 联动清理
        assert!(mgr.delete_item(img_id));
        {
            let evs = deleted_events.lock().unwrap();
            assert_eq!(evs.len(), 1);
            assert_eq!(evs[0].preloaded_png_bytes[0], png);
        }

        // 从回收站无损恢复后图片条目重新可读
        let trash = mgr.query_trash_json("", 0, 10);
        assert_eq!(trash["total"], 1);
        assert_eq!(mgr.restore_trash_items(&[img_id]), 1);
        assert!(mgr.get_item_json(img_id).is_some());

        // 清空历史 keepPinned=false 应连同置顶条一并移出活跃列表，再清空回收站则物理彻底移除
        assert_eq!(mgr.toggle_pin(img_id), Some(true));
        assert_eq!(mgr.clear_history(false), 1);
        assert_eq!(mgr.query_items_json("", "all", "", 10, 0, false)["total"], 0);
        assert_eq!(mgr.empty_trash(), 1);
        assert!(mgr.get_item_json(img_id).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn safe_path_cloud_attributes_and_rich_format_sniffing() {
        // 校验全部云盘占位符 Win32 属性位（OFFLINE / RECALL_ON_OPEN / RECALL_ON_DATA_ACCESS）零 I/O 拦截
        assert!(is_file_attrs_blocked_by_cloud_guard(0x0000_1000)); // FILE_ATTRIBUTE_OFFLINE
        assert!(is_file_attrs_blocked_by_cloud_guard(0x0004_0000)); // FILE_ATTRIBUTE_RECALL_ON_OPEN
        assert!(is_file_attrs_blocked_by_cloud_guard(0x0040_0000)); // FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS
        assert!(!is_file_attrs_blocked_by_cloud_guard(0x0000_0080)); // FILE_ATTRIBUTE_NORMAL

        // 本地临时文件安全嗅探
        let dir = unique_temp_dir("sniff");
        let sample_file = dir.join("doc.txt");
        std::fs::write(&sample_file, b"ok").unwrap();
        let reports = sniff_clipboard_file_paths_safe(&[
            sample_file.to_string_lossy().into_owned(),
            dir.join("missing.txt").to_string_lossy().into_owned(),
        ]);
        assert_eq!(reports.len(), 2);
        assert!(reports[0].safe_to_read_content);
        assert!(!reports[0].blocked_cloud_placeholder);
        assert!(!reports[1].safe_to_read_content);

        // 富文本（HTML + RTF）与普通文本格式入库验证
        let bus = Arc::new(EventBus::new());
        let mgr = ClipboardManager::open(dir.clone(), bus);
        let rich_id = mgr.ingest_text(
            "<b>Hello</b>",
            "chrome.exe",
            Some(b"<b>Hello</b>"),
            Some(b"{\\rtf1 Hello}"),
        );
        assert_ne!(rich_id, 0);
        let item = mgr.get_item_json(rich_id).unwrap();
        assert_eq!(item["text"], "<b>Hello</b>");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reannotated_image_replace_base_replaces_legacy_and_same_group_without_duplicates() {
        let dir = unique_temp_dir("reannotate_replace");
        let bus = Arc::new(EventBus::new());
        let mgr = ClipboardManager::open(dir.clone(), Arc::clone(&bus));

        // 1. 模拟外部复制进来的普通图片（无 sourceGroupKey），附带备注
        let png_orig = b"\x89PNG\r\n\x1a\nORIGINAL_CLEAN_IMAGE_V0".to_vec();
        let orig_id = mgr.ingest_image_png(&png_orig, 200, 120, "chrome.exe", "", None);
        assert!(orig_id > 0);
        assert!(mgr.set_item_note(orig_id, "重要标注底图"));

        // 2. replace_base 首次再标注：按 source_clipboard_id 替换无 groupKey 旧条，不产生重复、保留备注、不污染回收站
        let png_v1 = b"\x89PNG\r\n\x1a\nREANNOTATED_IMAGE_V1".to_vec();
        let res1 = mgr.ingest_reannotated_image_png(ReannotatedImageIngestRequest {
            png_bytes: &png_v1,
            width: 220,
            height: 140,
            source_app: "Tools3000.exe",
            base_group_key: "base_pixel_sha256_abc123",
            source_clipboard_id: Some(orig_id),
            fallback_same_base_ids: &[],
            policy: SameBaseImagePolicy::ReplaceBase,
        });
        assert!(res1.item_id > 0);
        assert!(res1.replaced_existing);
        assert_eq!(mgr.query_items_json("", "image", "", 20, 0, false)["total"], 1);
        assert_eq!(mgr.query_trash_json("", 0, 20)["total"], 0);
        let item_v1 = mgr.get_item_json(res1.item_id).expect("v1 item exists");
        assert_eq!(item_v1["note"], "重要标注底图");
        assert_eq!(item_v1["imageWidth"], 220);
        assert_eq!(item_v1["sourceGroupKey"], "base_pixel_sha256_abc123");

        // 3. replace_base 二次再标注：直接按 base_group_key 原地复用同一 ID 更新图片与尺寸
        let png_v2 = b"\x89PNG\r\n\x1a\nREANNOTATED_IMAGE_V2_EXPANDED".to_vec();
        let res2 = mgr.ingest_reannotated_image_png(ReannotatedImageIngestRequest {
            png_bytes: &png_v2,
            width: 260,
            height: 180,
            source_app: "Tools3000.exe",
            base_group_key: "base_pixel_sha256_abc123",
            source_clipboard_id: Some(res1.item_id),
            fallback_same_base_ids: &[],
            policy: SameBaseImagePolicy::ReplaceBase,
        });
        assert_eq!(res2.item_id, res1.item_id);
        assert!(res2.replaced_existing);
        assert_eq!(mgr.query_items_json("", "image", "", 20, 0, false)["total"], 1);
        let item_v2 = mgr.get_item_json(res2.item_id).expect("v2 item exists");
        assert_eq!(item_v2["note"], "重要标注底图");
        assert_eq!(item_v2["imageWidth"], 260);
        assert_ne!(item_v2["imageFile"], item_v1["imageFile"]);

        // 4. append 模式：正常新增一条，总数变为 2
        let png_v3 = b"\x89PNG\r\n\x1a\nREANNOTATED_IMAGE_V3_APPEND".to_vec();
        let res3 = mgr.ingest_reannotated_image_png(ReannotatedImageIngestRequest {
            png_bytes: &png_v3,
            width: 300,
            height: 200,
            source_app: "Tools3000.exe",
            base_group_key: "base_pixel_sha256_abc123",
            source_clipboard_id: Some(res2.item_id),
            fallback_same_base_ids: &[],
            policy: SameBaseImagePolicy::Append,
        });
        assert_ne!(res3.item_id, res2.item_id);
        assert!(!res3.replaced_existing);
        assert_eq!(mgr.query_items_json("", "image", "", 20, 0, false)["total"], 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn supports_unlimited_and_million_max_items_and_image_storage_quota_settings() {
        let dir = unique_temp_dir("million_quota_settings");
        let bus = Arc::new(EventBus::new());
        let mgr = ClipboardManager::open(dir.clone(), Arc::clone(&bus));

        // 1. maxItems = 0（无限制）与 maxItems = 1_000_000（百万级）均原样归一化保留，不再截断至 5000
        let mut s = mgr.get_settings();
        s.max_items = 0;
        let updated = mgr.update_settings(s);
        assert_eq!(updated.max_items, 0);

        let mut s2 = updated;
        s2.max_items = 1_000_000;
        let updated2 = mgr.update_settings(s2);
        assert_eq!(updated2.max_items, 1_000_000);

        // 2. 非零超界夹紧至 1_000_000，极小非零夹紧至 20
        let mut s3 = updated2;
        s3.max_items = 9_999_999;
        assert_eq!(mgr.update_settings(s3).max_items, 1_000_000);
        let mut s4 = mgr.get_settings();
        s4.max_items = 5;
        assert_eq!(mgr.update_settings(s4).max_items, 20);

        // 3. 图片磁盘配额 patch 与实时 LRU 淘汰
        let mut s5 = mgr.get_settings();
        s5.max_items = 0;
        s5.max_image_storage_mb = 1;
        let updated5 = mgr.update_settings(s5);
        assert_eq!(updated5.max_image_storage_mb, 1);

        let mut ids = Vec::new();
        for i in 0..5u8 {
            let mut png = vec![i.wrapping_add(1); 400 * 1024];
            png[..8].copy_from_slice(b"\x89PNG\r\n\x1a\n");
            let id = mgr.ingest_image_png(&png, 640, 480, "Snip.exe", "", None);
            assert!(id > 0);
            ids.push(id);
        }
        // 5 * 400KB = 2MB > 1MB 配额 -> 最老图片被淘汰，最新图片保留
        assert!(mgr.get_item_json(ids[0]).is_none(), "oldest image should be LRU-evicted by 1MB quota");
        assert!(mgr.get_item_json(ids[4]).is_some(), "newest image must survive");
        let stats = mgr.get_stats_json();
        assert!(stats["imageDiskBytes"].as_u64().unwrap_or(u64::MAX) <= 1024 * 1024);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
