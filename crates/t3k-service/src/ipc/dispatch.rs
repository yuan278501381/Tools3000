//! 全量 25 Action 管道路由分发器 + 默认检索（name / content / both 渐进搜索）。
//!
//! 100% 协议兼容 `src/service/main.cpp`、`src/cli/src/pipe_client.rs` 与 `src/search/SearchPlugin.cpp`，
//! 并全面启用按 `client_sid` 分桶隔离的 `ViewportSessionStore` / `QueryEpochRegistry` / `HistoryRegistry`。

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use serde_json::{Value, json};

use crate::content::extractors::ContentSearchEngine;
use crate::content::policy::{
    ContentPlanCacheStore, ContentPlanInvalidationReason, DeferredHeavyIndexQueue,
};
use crate::index::delta_sidecar::{
    delta_sidecar_size_bytes, load_delta_sidecar, remove_delta_sidecar, resolve_delta_sidecar_path,
    save_delta_sidecar_from_volumes,
};
use crate::index::exclude_store::{
    IndexExcludeStore, VolumeReadinessInfo, evaluate_query_readiness, normalize_drive_json,
    normalize_volume_tokens_json,
};
use crate::index::mft_usn::{UsnCatchUpOutcome, VolumeIndex};
use crate::index::snapshot_v3::{
    cleanup_stale_snapshot_files, inspect_snapshot_stats, load_snapshot_v3,
    save_snapshot_v3_from_volumes, should_rebuild_for_usn_journal_id_mismatch,
};
use crate::index::volume_mount::{
    DRIVE_FIXED_TYPE, DRIVE_RAMDISK_TYPE, DRIVE_REMOVABLE_TYPE, enumerate_local_fixed_volumes,
    is_drive_letter_volume_key, make_drive_volume_descriptor,
};
use crate::ipc::auth::{
    PipeClientAuthSession, expand_query_env_for_client, is_action_allowed_for_external,
    is_external_client_source, is_path_allowed_for_client,
};
use crate::ipc::folder_handlers::{
    ExternalFolderStagingStore, is_folder_index_pipe_action, try_handle_folder_index_action,
};
use crate::ipc::protocol::{MAX_HISTORY_RESULTS, MAX_PATH_UTF8_BYTES, MAX_QUERY_UTF8_BYTES};
use crate::ipc::search_exec::{
    handle_default_search, handle_fetch_viewport_page, handle_open_viewport,
};
use crate::lifecycle::compliance::{
    ServiceComplianceSnapshot, audit_sddl_consistency, is_unc_or_network_path,
};
use crate::lifecycle::memory_policy::{
    MIN_MAIN_PIPE_WORKERS, PeriodicPersistenceInput, QueryConcurrencyGate, ServiceMemoryMode,
    ShutdownPersistenceInput, SnapshotPersistenceAction, decide_periodic_persistence_action,
    decide_shutdown_persistence_action, perform_process_memory_trim,
};
use crate::lifecycle::runtime_support::log_info;
use crate::lifecycle::scm::ScmStatusController;
use crate::query::cancellation::QueryEpochRegistry;
use crate::query::history::HistoryRegistry;
use crate::query::viewport::ViewportSessionStore;
use crate::win_utils::{
    current_epoch_ms, detect_system_or_db_on_rotational_hdd, monotonic_tick_ms,
    query_self_memory_usage, query_volume_physical_disk_number,
};

/// RAII 在途用户查询计数守卫：所有查询入口进入时递增 `in_flight_user_queries`，退场自动递减。
pub struct InFlightQueryGuard<'a> {
    counter: &'a AtomicUsize,
}

impl<'a> InFlightQueryGuard<'a> {
    pub fn enter(state: &'a ServiceRuntimeState) -> Self {
        state.in_flight_user_queries.fetch_add(1, Ordering::AcqRel);
        Self {
            counter: &state.in_flight_user_queries,
        }
    }
}

impl Drop for InFlightQueryGuard<'_> {
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

/// 搜索服务核心共享运行态（零全局裸可变静态变量，100% 线程安全且可多实例隔离单测）。
pub struct ServiceRuntimeState {
    pub volumes: RwLock<Vec<Arc<VolumeIndex>>>,
    pub exclude_store: IndexExcludeStore,
    pub viewport_store: ViewportSessionStore,
    pub epoch_registry: QueryEpochRegistry,
    pub history_registry: HistoryRegistry,
    pub content_engine: ContentSearchEngine,
    pub content_plan_cache: ContentPlanCacheStore,
    pub content_deferred_queues: Mutex<HashMap<u64, Arc<DeferredHeavyIndexQueue>>>,
    pub folder_staging: ExternalFolderStagingStore,
    pub concurrency_gate: QueryConcurrencyGate,
    pub scm: Arc<ScmStatusController>,

    pub db_path: RwLock<Option<PathBuf>>,
    pub db_on_rotational_hdd: AtomicBool,
    pub is_running: AtomicBool,
    pub search_index_ready: AtomicBool,
    pub parsers_assembled: AtomicBool,
    pub rebuild_in_progress: AtomicBool,
    pub snapshot_in_progress: AtomicBool,
    pub initial_index_workers: AtomicUsize,
    pub dynamic_index_workers: AtomicUsize,
    pub in_flight_user_queries: AtomicUsize,
    pub main_pipe_worker_count: AtomicUsize,

    pub memory_mode: AtomicU8,
    pub idle_trim_minutes: AtomicU32,
    pub idle_stop_minutes: AtomicU32,
    pub last_user_activity_tick: AtomicU64,
    pub activity_epoch: AtomicU64,
    pub last_trimmed_at_ms: AtomicU64,
    pub trimmed_during_idle: AtomicBool,
    pub last_delta_or_full_save_tick: AtomicU64,
    pub last_full_compact_tick: AtomicU64,
    pub compliance: RwLock<ServiceComplianceSnapshot>,
}

impl ServiceRuntimeState {
    pub fn new(db_path: Option<PathBuf>, scm: Arc<ScmStatusController>) -> Self {
        let exclude_store = IndexExcludeStore::new();
        if let Some(ref p) = db_path {
            exclude_store.init_and_load(p);
        }
        let now_tick = monotonic_tick_ms();
        Self {
            volumes: RwLock::new(Vec::new()),
            exclude_store,
            viewport_store: ViewportSessionStore::new(),
            epoch_registry: QueryEpochRegistry::new(),
            history_registry: HistoryRegistry::new(),
            content_engine: ContentSearchEngine::new(),
            content_plan_cache: ContentPlanCacheStore::new(),
            content_deferred_queues: Mutex::new(HashMap::new()),
            folder_staging: ExternalFolderStagingStore::new(),
            concurrency_gate: QueryConcurrencyGate::new(),
            scm,
            db_path: RwLock::new(db_path),
            db_on_rotational_hdd: AtomicBool::new(false),
            is_running: AtomicBool::new(true),
            search_index_ready: AtomicBool::new(false),
            parsers_assembled: AtomicBool::new(false),
            rebuild_in_progress: AtomicBool::new(false),
            snapshot_in_progress: AtomicBool::new(false),
            initial_index_workers: AtomicUsize::new(0),
            dynamic_index_workers: AtomicUsize::new(0),
            in_flight_user_queries: AtomicUsize::new(0),
            main_pipe_worker_count: AtomicUsize::new(MIN_MAIN_PIPE_WORKERS),
            memory_mode: AtomicU8::new(ServiceMemoryMode::IdleTrim as u8),
            idle_trim_minutes: AtomicU32::new(15),
            idle_stop_minutes: AtomicU32::new(30),
            last_user_activity_tick: AtomicU64::new(now_tick),
            activity_epoch: AtomicU64::new(1),
            last_trimmed_at_ms: AtomicU64::new(0),
            trimmed_during_idle: AtomicBool::new(false),
            last_delta_or_full_save_tick: AtomicU64::new(now_tick),
            last_full_compact_tick: AtomicU64::new(now_tick),
            compliance: RwLock::new(ServiceComplianceSnapshot::default()),
        }
    }

    /// 统一失效内容搜索渐进计划缓存并同步清理关联的延后重型队列。
    pub fn invalidate_content_plan_cache(&self, reason: ContentPlanInvalidationReason) -> bool {
        let cleared = self.content_plan_cache.invalidate(reason);
        if cleared {
            self.content_deferred_queues
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clear();
        }
        cleared
    }

    /// 获取或创建与指定 `plan_id` 绑定的跨切片延后重型索引队列。
    pub fn deferred_queue_for_plan(&self, plan_id: u64) -> Arc<DeferredHeavyIndexQueue> {
        if plan_id == 0 {
            return Arc::new(DeferredHeavyIndexQueue::default());
        }
        let mut guard = self
            .content_deferred_queues
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(q) = guard.get(&plan_id) {
            return Arc::clone(q);
        }
        while guard.len() >= ContentPlanCacheStore::MAX_PLANS {
            if let Some(&min_id) = guard.keys().min() {
                guard.remove(&min_id);
            } else {
                break;
            }
        }
        let created = Arc::new(DeferredHeavyIndexQueue::default());
        guard.insert(plan_id, Arc::clone(&created));
        created
    }

    pub fn is_airgap_mode(&self) -> bool {
        self.compliance
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .airgap_mode
    }

    pub fn set_compliance_snapshot(&self, snapshot: ServiceComplianceSnapshot) {
        *self.compliance.write().unwrap_or_else(|e| e.into_inner()) = snapshot;
    }

    pub fn compliance_snapshot(&self) -> ServiceComplianceSnapshot {
        self.compliance
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// 供自动化测试构造轻量就绪态服务实例（不触碰真实系统卷与生产历史文件）。
    pub fn new_ready_for_test(temp_root: PathBuf) -> Self {
        let db_path = temp_root.join("Tools3000.db");
        let scm = Arc::new(ScmStatusController::new());
        let mut st = Self::new(Some(db_path), scm);
        st.history_registry = HistoryRegistry::with_override_root(temp_root.join("user_history"));
        st.parsers_assembled.store(true, Ordering::Release);
        st.search_index_ready.store(true, Ordering::Release);
        st
    }

    pub fn snapshot_volumes(&self) -> Vec<Arc<VolumeIndex>> {
        self.volumes.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn add_volume(&self, volume: Arc<VolumeIndex>) {
        self.volumes
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .push(volume);
    }

    pub fn mark_user_activity(&self) {
        self.activity_epoch.fetch_add(1, Ordering::AcqRel);
        self.last_user_activity_tick
            .store(monotonic_tick_ms(), Ordering::Release);
        if self.trimmed_during_idle.swap(false, Ordering::AcqRel) {
            self.set_all_cold_usn_batching(false);
        }
    }

    pub fn set_all_cold_usn_batching(&self, enabled: bool) {
        for v in self.snapshot_volumes() {
            v.set_cold_usn_batching(enabled);
        }
    }

    pub fn flush_all_pending_usn(&self) -> usize {
        let mut total = 0usize;
        for v in self.snapshot_volumes() {
            total += v.flush_pending_usn_changes();
        }
        if total > 0 {
            let _ = self.invalidate_content_plan_cache(ContentPlanInvalidationReason::RoutineUsnFlush);
        }
        total
    }

    pub fn request_shutdown(&self) {
        self.is_running.store(false, Ordering::Release);
        self.epoch_registry.cancel_all_clients();
        self.concurrency_gate.notify_all();
        self.scm.signal_stop();
    }

    /// 零克隆流式写出全量 `EASYDB03` 快照并热切只读 mmap 基线、清理过期 `.delta` 与 `.old.*` 残留。
    pub fn save_current_snapshot(&self) -> bool {
        let db_path = match self.db_path.read().unwrap_or_else(|e| e.into_inner()).clone() {
            Some(p) => p,
            None => return false,
        };
        if self
            .snapshot_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return false;
        }
        let ok = self.save_full_snapshot_inner(&db_path);
        self.snapshot_in_progress.store(false, Ordering::Release);
        ok
    }

    fn save_full_snapshot_inner(&self, db_path: &Path) -> bool {
        self.flush_all_pending_usn();

        let local_vols: Vec<Arc<VolumeIndex>> = self
            .snapshot_volumes()
            .into_iter()
            .filter(|v| !v.is_external_folder)
            .collect();
        if local_vols.is_empty() {
            return false;
        }

        // 零克隆逐卷顺序在单卷短暂读锁下流式写盘，绝不将多卷全量克隆进堆内存！
        let Ok((_header, exported_meta)) = save_snapshot_v3_from_volumes(db_path, &local_vols)
        else {
            return false;
        };

        // 写盘后立即打开新只读 mmap 视图并热切各卷基线，瞬间归还旧私有堆并清理过时文件
        if let Ok(new_snap) = load_snapshot_v3(db_path) {
            for (dir_idx, exported_gen, exported_usn) in &exported_meta {
                if let (Some(vol), Some(base)) =
                    (local_vols.get(*dir_idx), new_snap.volumes.get(*dir_idx))
                    && !vol.try_swap_mapped_baseline_after_save(Arc::clone(base), *exported_gen)
                {
                    vol.mark_persisted(*exported_usn);
                }
            }
        } else {
            for (dir_idx, _, exported_usn) in &exported_meta {
                if let Some(vol) = local_vols.get(*dir_idx) {
                    vol.mark_persisted(*exported_usn);
                }
            }
        }

        let _ = remove_delta_sidecar(db_path);
        cleanup_stale_snapshot_files(db_path);
        let now = monotonic_tick_ms();
        self.last_delta_or_full_save_tick
            .store(now, Ordering::Release);
        self.last_full_compact_tick.store(now, Ordering::Release);
        true
    }

    /// 按 `ServiceMemoryPolicy` 决策执行周期/关机持久化（轻量 `.delta` 侧车 WAL vs 全量 `EASYDB03` 压实）。
    pub fn persist_snapshot_if_needed(
        &self,
        is_shutdown: bool,
        force_save: bool,
    ) -> SnapshotPersistenceAction {
        let db_path = match self.db_path.read().unwrap_or_else(|e| e.into_inner()).clone() {
            Some(p) => p,
            None => return SnapshotPersistenceAction::None,
        };
        if self
            .snapshot_in_progress
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return SnapshotPersistenceAction::None;
        }

        struct SnapshotFlagReset<'a>(&'a AtomicBool);
        impl Drop for SnapshotFlagReset<'_> {
            fn drop(&mut self) {
                self.0.store(false, Ordering::Release);
            }
        }
        let _reset_guard = SnapshotFlagReset(&self.snapshot_in_progress);

        self.flush_all_pending_usn();
        let local_vols: Vec<Arc<VolumeIndex>> = self
            .snapshot_volumes()
            .into_iter()
            .filter(|v| !v.is_external_folder)
            .collect();
        if local_vols.is_empty() {
            return SnapshotPersistenceAction::None;
        }

        let mut all_populated_mapped = true;
        let mut any_unmapped_populated = false;
        let mut shared_baseline_id: Option<(u64, u64)> = None;
        let mut baseline_consistent = true;
        let mut total_delta_records = 0usize;
        let mut total_private_bytes = 0u64;
        let mut total_mutations = 0u64;
        let mut max_usn_span = 0u64;
        let mut any_near_wrap = false;
        let mut any_usn_advanced = false;
        let mut any_populated = false;

        for vol in &local_vols {
            let (live, mapped, base_id, delta_cnt, priv_bytes) = vol.with_store_read(|s| {
                (
                    s.live_count(),
                    s.is_baseline_active(),
                    s.baseline_identity(),
                    s.delta_record_count(),
                    s.private_heap_bytes(),
                )
            });
            if live > 0 {
                any_populated = true;
                if mapped {
                    if let Some(id) = base_id {
                        match shared_baseline_id {
                            None => shared_baseline_id = Some(id),
                            Some(prev) if prev != id => baseline_consistent = false,
                            _ => {}
                        }
                    } else {
                        baseline_consistent = false;
                    }
                } else {
                    all_populated_mapped = false;
                    any_unmapped_populated = true;
                }
            }
            total_delta_records = total_delta_records.saturating_add(delta_cnt);
            total_private_bytes = total_private_bytes.saturating_add(priv_bytes);
            total_mutations =
                total_mutations.saturating_add(vol.meaningful_mutations_since_persist());
            max_usn_span = max_usn_span.max(vol.usn_span_since_persist_bytes());
            if vol.is_near_usn_wrap() {
                any_near_wrap = true;
            }
            if vol.has_usn_advanced_since_persist() {
                any_usn_advanced = true;
            }
        }

        if !any_populated {
            return SnapshotPersistenceAction::None;
        }

        let db_stats = inspect_snapshot_stats(&db_path);
        let delta_bytes = delta_sidecar_size_bytes(&db_path);
        let has_baseline_snapshot =
            db_stats.exists && shared_baseline_id.is_some() && baseline_consistent;
        let now = monotonic_tick_ms();
        let since_delta_or_full = now.saturating_sub(
            self.last_delta_or_full_save_tick
                .load(Ordering::Acquire),
        );
        let since_full = now.saturating_sub(self.last_full_compact_tick.load(Ordering::Acquire));

        let decision = if is_shutdown {
            decide_shutdown_persistence_action(&ShutdownPersistenceInput {
                force_save,
                has_baseline_snapshot,
                all_populated_volumes_mapped: all_populated_mapped && baseline_consistent,
                any_unmapped_populated_volume: any_unmapped_populated,
                existing_db_bytes: db_stats.file_size,
                delta_sidecar_bytes: delta_bytes,
                total_delta_records,
                total_private_index_bytes: total_private_bytes,
                meaningful_mutations_since_persist: total_mutations,
                max_usn_span_since_persist_bytes: max_usn_span,
                any_usn_advanced_since_persist: any_usn_advanced,
            })
        } else {
            decide_periodic_persistence_action(&PeriodicPersistenceInput {
                all_populated_volumes_mapped: all_populated_mapped && baseline_consistent,
                any_unmapped_populated_volume: any_unmapped_populated,
                has_baseline_snapshot,
                existing_db_bytes: db_stats.file_size,
                delta_sidecar_bytes: delta_bytes,
                total_delta_records,
                total_private_index_bytes: total_private_bytes,
                meaningful_mutations_since_persist: total_mutations,
                max_usn_span_since_persist_bytes: max_usn_span,
                any_volume_near_usn_wrap: any_near_wrap,
                since_last_delta_or_full_save_ms: since_delta_or_full,
                since_last_full_compact_ms: since_full,
            })
        };

        match decision {
            SnapshotPersistenceAction::None => SnapshotPersistenceAction::None,
            SnapshotPersistenceAction::SaveDeltaSidecar => {
                if let Some((base_ts, base_sz)) = shared_baseline_id
                    && save_delta_sidecar_from_volumes(&db_path, base_ts, base_sz, &local_vols)
                        .is_ok()
                {
                    for vol in &local_vols {
                        vol.mark_persisted(vol.current_usn());
                    }
                    self.last_delta_or_full_save_tick
                        .store(monotonic_tick_ms(), Ordering::Release);
                    SnapshotPersistenceAction::SaveDeltaSidecar
                } else {
                    SnapshotPersistenceAction::None
                }
            }
            SnapshotPersistenceAction::CompactFullSnapshot => {
                if self.save_full_snapshot_inner(&db_path) {
                    SnapshotPersistenceAction::CompactFullSnapshot
                } else {
                    SnapshotPersistenceAction::None
                }
            }
        }
    }

    /// 评估当前查询放行状态（Partial-Ready + 外部卷合并）。
    pub fn evaluate_readiness(
        &self,
        requested_drives: &[char],
    ) -> crate::index::exclude_store::PartialQueryReadiness {
        self.evaluate_readiness_for_client(requested_drives, "")
    }

    /// 按 `client_sid` 评估当前查询放行状态（外部卷仅计入属于该客户端 SID 的卷）。
    pub fn evaluate_readiness_for_client(
        &self,
        requested_drives: &[char],
        client_sid: &str,
    ) -> crate::index::exclude_store::PartialQueryReadiness {
        let vols = self.snapshot_volumes();
        let mut infos = Vec::new();
        let mut any_external_ready = false;
        for v in &vols {
            if v.is_external_folder {
                if v.is_owned_by_sid(client_sid) && v.is_ready_for_query() {
                    any_external_ready = true;
                }
                continue;
            }
            infos.push(VolumeReadinessInfo {
                drive_letter: v.desc.drive_letter,
                ready: v.is_ready_for_query(),
                host_drive_letter: v.desc.host_drive_letter,
                volume_key: v.desc.volume_key.clone(),
            });
        }
        evaluate_query_readiness(
            self.parsers_assembled.load(Ordering::Acquire),
            &infos,
            requested_drives,
            self.initial_index_workers.load(Ordering::Acquire) > 0,
            any_external_ready,
        )
    }

    fn collect_volume_telemetry_json(&self) -> (Value, usize, usize, usize, usize, u64, Vec<char>) {
        let vols = self.snapshot_volumes();
        let mut arr = Vec::new();
        let mut total_vols = 0usize;
        let mut indexed_vols = 0usize;
        let mut mft_count = 0usize;
        let mut fallback_count = 0usize;
        let mut total_records = 0u64;
        let mut indexing_drives = Vec::new();

        for v in &vols {
            if v.is_external_folder {
                continue;
            }
            total_vols += 1;
            let ready = v.is_ready_for_query();
            let fc = v.file_count() as u64;
            total_records += fc;
            if ready {
                indexed_vols += 1;
            } else if let Some(d) = v.desc.drive_letter {
                indexing_drives.push(d);
            }
            if v.is_fallback_directory_walk() {
                fallback_count += 1;
            } else {
                mft_count += 1;
            }
            arr.push(json!({
                "drive": v.desc.drive_letter.map(|c| c.to_string()).unwrap_or_default(),
                "volumeKey": v.desc.volume_key,
                "rootPath": v.desc.mount_root,
                "volumeLabel": v.desc.volume_label,
                "volumeGuid": v.desc.volume_guid,
                "isMountPoint": v.desc.is_mount_point_volume(),
                "phase": v.scan_phase().as_str(),
                "ready": ready,
                "fallback": v.is_fallback_directory_walk(),
                "fileCount": fc,
                "scannedRecords": v.scanned_records(),
                "estimatedRecords": v.estimated_records()
            }));
        }
        (
            Value::Array(arr),
            total_vols,
            indexed_vols,
            mft_count,
            fallback_count,
            total_records,
            indexing_drives,
        )
    }

    fn index_backend_label(mft_count: usize, fallback_count: usize) -> &'static str {
        if mft_count > 0 && fallback_count > 0 {
            "hybrid"
        } else if mft_count > 0 {
            "mft_usn"
        } else if fallback_count > 0 {
            "directory_walk"
        } else {
            "none"
        }
    }
}

/// 初始化阶段白名单检查（未就绪时仅允许控制/状态/配置/外部文件夹指令通行）。
pub fn is_action_allowed_during_init(action: &str) -> bool {
    matches!(
        action,
        "shutdown"
            | "cancel"
            | "getDbStats"
            | "getMemoryStats"
            | "getComplianceStatus"
            | "updateMemoryPolicy"
            | "updateIndexExcludeDrives"
            | "getIndexGeneration"
            | "closeViewport"
    ) || is_folder_index_pipe_action(action)
}

/// 判断 action 是否属于 SYSTEM 服务边界下必须具备管理员或 SYSTEM 特权的控制/写指令。
pub fn is_privileged_control_action(action: &str) -> bool {
    matches!(
        action,
        "shutdown"
            | "rebuild"
            | "reindex"
            | "updateIndexExcludeDrives"
            | "updateMemoryPolicy"
            | "trimMemory"
            | "saveSnapshot"
            | "syncVolumes"
    )
}

/// 主入口：处理单帧客户端请求字节并返回容错 UTF-8 JSON 响应体。
pub fn dispatch_pipe_request_bytes(
    state: &Arc<ServiceRuntimeState>,
    raw_bytes: &[u8],
    auth: &PipeClientAuthSession,
) -> Vec<u8> {
    let raw_str = String::from_utf8_lossy(raw_bytes);
    let resp = dispatch_pipe_request(state, raw_str.trim(), auth);
    serde_json::to_vec(&resp).unwrap_or_else(|_| br#"{"success":false,"error":"json serialize error"}"#.to_vec())
}

/// 分发全部 25 个 `action` 与默认搜索查询（纯逻辑+内存引擎，支持离线单测与真实管道）。
pub fn dispatch_pipe_request(
    state: &Arc<ServiceRuntimeState>,
    raw_input: &str,
    auth: &PipeClientAuthSession,
) -> Value {
    if !auth.authorized {
        return json!({
            "success": false,
            "results": [],
            "error": "access denied"
        });
    }

    let is_json = raw_input.starts_with('{');
    let parsed_json = if is_json {
        match serde_json::from_str::<Value>(raw_input) {
            Ok(v) if v.is_object() => Some(v),
            Ok(_) => {
                return json!({ "results": [], "error": "invalid request: expected JSON object" });
            }
            Err(e) => {
                return json!({ "results": [], "error": format!("invalid request: {e}") });
            }
        }
    } else {
        None
    };

    // 初始化阶段白名单拦截
    {
        let mut allowed_during_init = false;
        let mut pre_drives = Vec::new();
        if let Some(ref req) = parsed_json {
            if let Some(act) = req.get("action").and_then(Value::as_str) {
                allowed_during_init = is_action_allowed_during_init(act);
            }
            if let Some(d) = req.get("drives").or_else(|| req.get("enabledDrives")) {
                pre_drives = normalize_drive_json(d);
            }
        }
        let readiness = state.evaluate_readiness_for_client(&pre_drives, &auth.client_sid);
        if !allowed_during_init && !readiness.allow_query {
            let drives_arr: Vec<Value> = readiness
                .indexing_drives
                .iter()
                .map(|c| Value::String(c.to_string()))
                .collect();
            return json!({
                "results": [],
                "available": false,
                "initializing": true,
                "partialIndex": true,
                "indexingDrives": drives_arr,
                "error": "search service initializing"
            });
        }
    }

    let is_external = parsed_json
        .as_ref()
        .and_then(|v| v.get("clientSource"))
        .and_then(Value::as_str)
        .is_some_and(is_external_client_source);

    if let Some(ref req) = parsed_json
        && let Some(act) = req.get("action").and_then(Value::as_str)
    {
        if is_external && !is_action_allowed_for_external(act) {
            return json!({
                "success": false,
                "error": format!("read-only external API forbids mutating action: {act}")
            });
        }

        if auth.is_system_service_boundary()
            && is_privileged_control_action(act)
            && !auth.is_privileged_admin_or_system()
        {
            return json!({
                "success": false,
                "error": "access denied: administrator privilege required"
            });
        }

        // 7 条外部文件夹协议（airgap_mode 严禁挂载远程 UNC/网络共享路径）
        if is_folder_index_pipe_action(act) && state.is_airgap_mode() {
            let candidate_path = req
                .get("rootPath")
                .or_else(|| req.get("path"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if is_unc_or_network_path(candidate_path) {
                return json!({
                    "success": false,
                    "error": "airgap_mode forbids UNC/network paths"
                });
            }
        }
        if let Some(folder_resp) = try_handle_folder_index_action(
            act,
            req,
            auth,
            &state.volumes,
            &state.folder_staging,
            || {
                let _ = state
                    .invalidate_content_plan_cache(ContentPlanInvalidationReason::VolumeMountOrUnload);
            },
        ) {
            return folder_resp;
        }

        if act == "search" {
            return handle_default_search(state, parsed_json.as_ref(), raw_input, auth, is_external);
        }

        return handle_named_action(state, act, req, auth, is_external);
    }

    handle_default_search(state, parsed_json.as_ref(), raw_input, auth, is_external)
}

fn handle_named_action(
    state: &Arc<ServiceRuntimeState>,
    act: &str,
    req: &Value,
    auth: &PipeClientAuthSession,
    is_external: bool,
) -> Value {
    if auth.is_system_service_boundary()
        && is_privileged_control_action(act)
        && !auth.is_privileged_admin_or_system()
    {
        return json!({
            "success": false,
            "error": "access denied: administrator privilege required"
        });
    }
    let client_sid = auth.client_sid.as_str();
    match act {
        "cancel" => {
            // 按 client_sid 独立取消，绝不误杀并发 RDP 其他用户的查询！
            state.epoch_registry.cancel_for_client(client_sid);
            state.concurrency_gate.notify_all();
            json!({ "success": true, "cancelled": true })
        }
        "getIndexGeneration" => {
            let vols = state.snapshot_volumes();
            let mut combined_gen = 0u64;
            let mut total_records = 0u64;
            for v in &vols {
                if v.is_external_folder && !v.is_owned_by_sid(client_sid) {
                    continue;
                }
                combined_gen = combined_gen
                    .wrapping_add(v.index_generation())
                    .wrapping_add(v.pending_usn_change_count() as u64);
                total_records += v.file_count() as u64;
            }
            let ready = state.search_index_ready.load(Ordering::Acquire)
                || state
                    .evaluate_readiness_for_client(&[], client_sid)
                    .allow_query;
            json!({
                "success": true,
                "running": true,
                "ready": ready,
                "indexGeneration": combined_gen,
                "totalIndexedFiles": total_records
            })
        }
        "getMemoryStats" => {
            let (ws_bytes, priv_bytes) = query_self_memory_usage();
            let now = monotonic_tick_ms();
            let last = state.last_user_activity_tick.load(Ordering::Acquire);
            let idle_secs = if last > 0 && now > last {
                (now - last) / 1000
            } else {
                0
            };
            let mode = ServiceMemoryMode::from_u8(state.memory_mode.load(Ordering::Acquire));
            let excluded_keys = state.exclude_store.excluded_volume_keys();
            let (vols_json, total_vols, indexed_vols, mft_cnt, fb_cnt, _, _) =
                state.collect_volume_telemetry_json();
            let is_indexing = !state.parsers_assembled.load(Ordering::Acquire)
                || state.initial_index_workers.load(Ordering::Acquire) > 0
                || state.dynamic_index_workers.load(Ordering::Acquire) > 0
                || state.rebuild_in_progress.load(Ordering::Acquire)
                || indexed_vols < total_vols;
            let comp = state.compliance_snapshot();
            json!({
                "success": true,
                "running": true,
                "indexing": is_indexing,
                "workingSetBytes": ws_bytes,
                "privateBytes": priv_bytes,
                "memoryMode": mode.as_str(),
                "idleTrimMinutes": state.idle_trim_minutes.load(Ordering::Acquire),
                "idleStopMinutes": state.idle_stop_minutes.load(Ordering::Acquire),
                "idleSeconds": idle_secs,
                "lastTrimmedAt": state.last_trimmed_at_ms.load(Ordering::Acquire),
                "serviceRunMode": if state.scm.is_running_as_service() { "scm_system" } else { "portable_process" },
                "indexBackend": ServiceRuntimeState::index_backend_label(mft_cnt, fb_cnt),
                "mftDriveCount": mft_cnt,
                "fallbackDriveCount": fb_cnt,
                "osBuild": windows_version::OsVersion::current().build,
                "excludedDrives": excluded_keys,
                "volumes": vols_json,
                "airgapMode": comp.airgap_mode,
                "sddlConsistent": comp.sddl_consistent,
                "demandStartVerified": comp.demand_start_verified
            })
        }
        "getComplianceStatus" => {
            let comp = state.compliance_snapshot();
            let sddl_audit = audit_sddl_consistency(Some(client_sid).filter(|s| !s.is_empty()));
            json!({
                "success": true,
                "compliance": comp,
                "sddlAudit": sddl_audit
            })
        }
        "updateIndexExcludeDrives" => {
            let next_excluded = req
                .get("excludeDrives")
                .or_else(|| req.get("drives"))
                .map(normalize_volume_tokens_json)
                .unwrap_or_default();
            let diff = state.exclude_store.update_volume_keys(&next_excluded);
            if !diff.added_keys.is_empty() || !diff.removed_keys.is_empty() {
                let _ = state.invalidate_content_plan_cache(
                    ContentPlanInvalidationReason::ExcludeConfigChanged,
                );
            }
            if !diff.added_keys.is_empty() {
                let drop_set: HashSet<&str> = diff.added_keys.iter().map(String::as_str).collect();
                let mut guard = state.volumes.write().unwrap_or_else(|e| e.into_inner());
                guard.retain(|v| {
                    if v.is_external_folder {
                        return true;
                    }
                    if drop_set.contains(v.desc.volume_key.as_str()) {
                        v.release_volume_handle_for_removal();
                        false
                    } else {
                        true
                    }
                });
            }
            if !diff.removed_keys.is_empty() {
                let remount_set: HashSet<String> = diff.removed_keys.iter().cloned().collect();
                let st_mount = Arc::clone(state);
                let _ = std::thread::Builder::new()
                    .name("t3k-remount-excluded".to_string())
                    .spawn(move || {
                        let descriptors = enumerate_local_fixed_volumes(None, true, true);
                        for desc in descriptors {
                            if !remount_set.contains(&desc.volume_key) {
                                continue;
                            }
                            if st_mount
                                .exclude_store
                                .is_excluded_volume(&desc.volume_key, desc.drive_letter)
                            {
                                continue;
                            }
                            let already = st_mount
                                .snapshot_volumes()
                                .iter()
                                .any(|v| !v.is_external_folder && v.desc.volume_key == desc.volume_key);
                            if already {
                                continue;
                            }
                            let vol = Arc::new(VolumeIndex::new_local(desc));
                            vol.probe_and_set_rotational_disk();
                            st_mount.add_volume(Arc::clone(&vol));
                            st_mount.dynamic_index_workers.fetch_add(1, Ordering::AcqRel);
                            vol.enumerate_files();
                            st_mount.dynamic_index_workers.fetch_sub(1, Ordering::AcqRel);
                        }
                        let _ = st_mount.invalidate_content_plan_cache(
                            ContentPlanInvalidationReason::VolumeMountOrUnload,
                        );
                    });
            }
            json!({
                "success": true,
                "persisted": diff.persisted,
                "excludedDrives": diff.current_keys,
                "unloaded": diff.added_keys,
                "mounted": diff.removed_keys
            })
        }
        "updateMemoryPolicy" => {
            if let Some(m) = req.get("memoryMode").and_then(Value::as_str) {
                let next = ServiceMemoryMode::parse(m);
                state.memory_mode.store(next as u8, Ordering::Release);
                state.trimmed_during_idle.store(false, Ordering::Release);
                state.set_all_cold_usn_batching(false);
                state.flush_all_pending_usn();
            }
            if let Some(v) = req.get("idleTrimMinutes").and_then(Value::as_i64) {
                state
                    .idle_trim_minutes
                    .store(v.clamp(1, 120) as u32, Ordering::Release);
                state.trimmed_during_idle.store(false, Ordering::Release);
                state.set_all_cold_usn_batching(false);
                state.flush_all_pending_usn();
            }
            if let Some(v) = req.get("idleStopMinutes").and_then(Value::as_i64) {
                state
                    .idle_stop_minutes
                    .store(v.clamp(1, 1440) as u32, Ordering::Release);
            }
            let active = ServiceMemoryMode::from_u8(state.memory_mode.load(Ordering::Acquire));
            json!({
                "success": true,
                "memoryMode": active.as_str(),
                "idleTrimMinutes": state.idle_trim_minutes.load(Ordering::Acquire),
                "idleStopMinutes": state.idle_stop_minutes.load(Ordering::Acquire)
            })
        }
        "trimMemory" => {
            let is_manual = req.get("manual").and_then(Value::as_bool).unwrap_or(true);
            state.content_engine.text_cache.clear();
            let _ = state
                .invalidate_content_plan_cache(ContentPlanInvalidationReason::ManualMemoryTrim);
            if is_manual {
                state.content_engine.slow_breaker.clear();
            } else {
                state.viewport_store.clear_if_idle(60_000);
            }
            let (before_ws, after_ws, _) = perform_process_memory_trim(
                state.db_on_rotational_hdd.load(Ordering::Acquire),
                is_manual,
            );
            let now_ms = current_epoch_ms();
            state.last_trimmed_at_ms.store(now_ms, Ordering::Release);
            if !is_manual {
                state.trimmed_during_idle.store(true, Ordering::Release);
                state.set_all_cold_usn_batching(true);
            }
            let (cur_ws, cur_priv) = query_self_memory_usage();
            json!({
                "success": true,
                "running": true,
                "manual": is_manual,
                "beforeWorkingSetBytes": before_ws,
                "afterWorkingSetBytes": after_ws,
                "workingSetBytes": cur_ws,
                "privateBytes": cur_priv,
                "lastTrimmedAt": now_ms
            })
        }
        "rebuild" | "reindex" => {
            state.mark_user_activity();
            let already = state.rebuild_in_progress.swap(true, Ordering::AcqRel);
            if already {
                return json!({
                    "success": false,
                    "rebuilding": false,
                    "alreadyRunning": true
                });
            }
            let st_clone = Arc::clone(state);
            let _ = std::thread::Builder::new()
                .name("t3k-rebuild".to_string())
                .spawn(move || {
                    for v in st_clone.snapshot_volumes() {
                        if !v.is_external_folder {
                            v.enumerate_files();
                        }
                    }
                    let _ = st_clone
                        .invalidate_content_plan_cache(ContentPlanInvalidationReason::VolumeRebuild);
                    st_clone.rebuild_in_progress.store(false, Ordering::Release);
                });
            json!({ "success": true, "rebuilding": true, "alreadyRunning": false })
        }
        "catchup" | "sync" => {
            state.mark_user_activity();
            let flushed = state.flush_all_pending_usn() > 0;
            let mut updated = flushed;
            let mut rebuilt = false;
            for v in state.snapshot_volumes() {
                match v.catch_up_usn_journal_detailed() {
                    UsnCatchUpOutcome::Updated(_) => {
                        updated = true;
                    }
                    UsnCatchUpOutcome::JournalGap(reason) => {
                        log_info(&format!(
                            "USN journal gap during explicit sync on volume {}: {}; rebuilding",
                            v.desc.volume_key, reason
                        ));
                        v.enumerate_files();
                        rebuilt = true;
                        updated = true;
                    }
                    UsnCatchUpOutcome::UpToDate | UsnCatchUpOutcome::TransientError(_) => {}
                }
            }
            if rebuilt {
                let _ = state
                    .invalidate_content_plan_cache(ContentPlanInvalidationReason::VolumeRebuild);
            } else if updated {
                let _ = state.invalidate_content_plan_cache(
                    ContentPlanInvalidationReason::ExplicitSyncCatchUp,
                );
            }
            json!({ "success": true, "synced": true, "updated": updated, "rebuilt": rebuilt })
        }
        "syncVolumes" => {
            state.mark_user_activity();
            let requested = req
                .get("drives")
                .map(normalize_drive_json)
                .unwrap_or_default();
            let mut mounted = 0usize;
            for d in requested {
                let key = d.to_string();
                if state.exclude_store.is_excluded_volume(&key, Some(d)) {
                    continue;
                }
                let exists = state
                    .snapshot_volumes()
                    .iter()
                    .any(|v| v.desc.volume_key == key);
                if !exists && let Some(mut desc) = make_drive_volume_descriptor(d) {
                    let wide = crate::win_utils::to_wide_null(&desc.mount_root);
                    let dt = unsafe {
                        windows::Win32::Storage::FileSystem::GetDriveTypeW(
                            windows::core::PCWSTR(wide.as_ptr()),
                        )
                    };
                    if matches!(dt, DRIVE_FIXED_TYPE | DRIVE_REMOVABLE_TYPE | DRIVE_RAMDISK_TYPE) {
                        desc.drive_type = dt;
                        let vol = Arc::new(VolumeIndex::new_local(desc));
                        vol.probe_and_set_rotational_disk();
                        vol.enumerate_files();
                        state.add_volume(vol);
                        mounted += 1;
                    }
                }
            }
            json!({ "success": true, "mounted": mounted })
        }
        "recordRun" => {
            state.mark_user_activity();
            let Some(path_utf8) = req.get("path").and_then(Value::as_str) else {
                return json!({ "success": false });
            };
            if path_utf8.len() > MAX_PATH_UTF8_BYTES {
                return json!({ "success": false, "error": "path exceeds limit" });
            }
            let expanded = expand_query_env_for_client(path_utf8, auth);
            if state.is_airgap_mode() && is_unc_or_network_path(&expanded) {
                return json!({ "success": false, "error": "airgap_mode forbids UNC/network paths" });
            }
            if !is_path_allowed_for_client(&expanded, auth) {
                return json!({ "success": false, "error": "access denied" });
            }
            state
                .history_registry
                .bucket_for(client_sid)
                .record_run(&expanded, Some(auth));
            json!({ "success": true })
        }
        "recordSearch" => {
            state.mark_user_activity();
            let term = req
                .get("query")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    req.get("search")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                });
            let Some(q) = term else {
                return json!({ "success": false });
            };
            if q.len() > MAX_QUERY_UTF8_BYTES {
                return json!({ "success": false, "error": "query exceeds limit" });
            }
            state
                .history_registry
                .bucket_for(client_sid)
                .record_search(q, Some(auth));
            json!({ "success": true })
        }
        "getSearchHistory" => {
            let limit = match req.get("limit") {
                None => 30usize,
                Some(v) => {
                    if let Some(u) = v.as_u64() {
                        (u as usize).min(MAX_HISTORY_RESULTS)
                    } else if let Some(i) = v.as_i64() {
                        if i <= 0 {
                            0
                        } else {
                            (i as usize).min(MAX_HISTORY_RESULTS)
                        }
                    } else {
                        return json!({ "success": false, "error": "limit must be an integer" });
                    }
                }
            };
            let list = state
                .history_registry
                .bucket_for(client_sid)
                .get_recent_searches(limit, Some(auth));
            let arr: Vec<Value> = list
                .into_iter()
                .map(|item| {
                    json!({
                        "search": item.search,
                        "searchCount": item.search_count,
                        "lastSearchDate": item.last_search_date
                    })
                })
                .collect();
            json!({ "success": true, "history": arr })
        }
        "removeSearchHistory" => {
            let term = req
                .get("search")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    req.get("query")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                });
            let Some(q) = term else {
                return json!({ "success": false });
            };
            if q.len() > MAX_QUERY_UTF8_BYTES {
                return json!({ "success": false, "error": "search exceeds limit" });
            }
            let ok = state
                .history_registry
                .bucket_for(client_sid)
                .remove_search(q, Some(auth));
            json!({ "success": ok })
        }
        "clearSearchHistory" => {
            state
                .history_registry
                .bucket_for(client_sid)
                .clear_searches(Some(auth));
            json!({ "success": true })
        }
        "getDbStats" => {
            let db_path = state.db_path.read().unwrap_or_else(|e| e.into_inner()).clone();
            let stats = db_path
                .as_deref()
                .map(inspect_snapshot_stats)
                .unwrap_or_default();
            let excluded_keys = state.exclude_store.excluded_volume_keys();
            let (vols_json, total_vols, indexed_vols, mft_cnt, fb_cnt, mem_records, indexing_drives) =
                state.collect_volume_telemetry_json();
            let ready = state.search_index_ready.load(Ordering::Acquire);
            let init_w = state.initial_index_workers.load(Ordering::Acquire);
            let dyn_w = state.dynamic_index_workers.load(Ordering::Acquire);
            let rebuilding = state.rebuild_in_progress.load(Ordering::Acquire);
            let snapshotting = state.snapshot_in_progress.load(Ordering::Acquire);
            let is_indexing = !ready || init_w > 0 || dyn_w > 0 || rebuilding || indexed_vols < total_vols;
            let partial = indexed_vols > 0 && !indexing_drives.is_empty();
            let (run_cnt, search_cnt) = state.history_registry.bucket_for(client_sid).counts();
            let effective_records = if mem_records > 0 { mem_records } else { stats.total_records };
            let effective_vols = if total_vols > 0 { total_vols as u32 } else { stats.volume_count };
            let comp = state.compliance_snapshot();

            json!({
                "success": true,
                "dbPath": db_path.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                "dbSize": stats.file_size,
                "timestamp": stats.timestamp,
                "totalRecords": effective_records,
                "volumeCount": effective_vols,
                "indexedVolumes": indexed_vols,
                "totalVolumes": total_vols,
                "exists": stats.exists || mem_records > 0,
                "indexing": is_indexing,
                "partialIndex": partial,
                "indexingDrives": indexing_drives.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
                "excludedDrives": excluded_keys,
                "phase": if snapshotting { "saving" } else if is_indexing { "scanning" } else { "idle" },
                "progressPercent": if is_indexing { 50 } else { 100 },
                "volumes": vols_json,
                "initialWorkers": init_w,
                "dynamicWorkers": dyn_w,
                "rebuildInProgress": rebuilding,
                "snapshotInProgress": snapshotting,
                "serviceRunMode": if state.scm.is_running_as_service() { "scm_system" } else { "portable_process" },
                "indexBackend": ServiceRuntimeState::index_backend_label(mft_cnt, fb_cnt),
                "mftDriveCount": mft_cnt,
                "fallbackDriveCount": fb_cnt,
                "runHistoryCount": run_cnt,
                "searchHistoryCount": search_cnt,
                "airgapMode": comp.airgap_mode,
                "sddlConsistent": comp.sddl_consistent,
                "demandStartVerified": comp.demand_start_verified
            })
        }
        "saveSnapshot" => {
            state.mark_user_activity();
            let ok = state.save_current_snapshot();
            json!({ "success": ok })
        }
        "closeViewport" => {
            let sid = req.get("sessionId").and_then(Value::as_u64).unwrap_or(0);
            state.viewport_store.close_session(sid, client_sid);
            json!({ "success": true })
        }
        "fetchViewportPage" => handle_fetch_viewport_page(state, req, auth, is_external),
        "openViewport" => handle_open_viewport(state, req, auth, is_external),
        "shutdown" => {
            let should_save = req
                .get("saveSnapshot")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if should_save {
                state.history_registry.flush_all();
                let _ = state.persist_snapshot_if_needed(true, false);
            }
            state.request_shutdown();
            json!({ "success": true, "stopping": true })
        }
        other => json!({ "success": false, "error": format!("unknown action: {other}") }),
    }
}

/// 将待建库本地卷按介质与物理磁盘号分组：
/// - 非机械盘（SSD/NVMe）：每卷独立一组全并发建库；
/// - 机械旋转硬盘：按物理磁盘编号合并为同盘串行组，严禁同机械盘多分区并发争抢磁头。
pub(crate) fn group_volumes_for_bootstrap<F>(
    vols: Vec<Arc<VolumeIndex>>,
    resolve_disk_num: F,
) -> Vec<(String, bool, Vec<Arc<VolumeIndex>>)>
where
    F: Fn(&VolumeIndex) -> Option<u32>,
{
    let mut groups: Vec<(String, bool, Vec<Arc<VolumeIndex>>)> = Vec::new();
    let mut hdd_by_disk: BTreeMap<u32, Vec<Arc<VolumeIndex>>> = BTreeMap::new();

    for vol in vols {
        if vol.is_rotational_disk() {
            let disk_id = resolve_disk_num(&vol).unwrap_or(u32::MAX);
            hdd_by_disk.entry(disk_id).or_default().push(vol);
        } else {
            groups.push((vol.desc.volume_key.clone(), false, vec![vol]));
        }
    }

    for (disk_id, disk_vols) in hdd_by_disk {
        let label = if disk_id == u32::MAX {
            "hdd-unknown".to_string()
        } else {
            format!("hdd-disk-{disk_id}")
        };
        groups.push((label, true, disk_vols));
    }
    groups
}

struct ScopedBackgroundIoPriority(bool);

impl ScopedBackgroundIoPriority {
    fn enter(enable: bool) -> Self {
        if enable {
            use windows::Win32::System::Threading::{
                GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN,
            };
            let ok = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) }
                .is_ok();
            Self(ok)
        } else {
            Self(false)
        }
    }
}

impl Drop for ScopedBackgroundIoPriority {
    fn drop(&mut self) {
        if self.0 {
            use windows::Win32::System::Threading::{
                GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_END,
            };
            unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END);
            }
        }
    }
}

/// 启动期自动发现并加载本机固定卷（优先真只读 mmap 加载 `EASYDB03` 快照 + `EASYDL01` `.delta` 侧车回放 +
/// `UsnJournalID` 校验 + 秒级 USN 追平；遇断层立即自愈全量 MFT 重建；同物理机械盘多分区串行防争抢磁头）。
pub fn bootstrap_local_volumes(state: &Arc<ServiceRuntimeState>, only_drive: Option<char>) {
    let db_path_opt = state.db_path.read().unwrap_or_else(|e| e.into_inner()).clone();
    let db_on_hdd = detect_system_or_db_on_rotational_hdd(db_path_opt.as_deref());
    state
        .db_on_rotational_hdd
        .store(db_on_hdd, Ordering::Release);

    if let Some(ref p) = db_path_opt {
        cleanup_stale_snapshot_files(p);
    }

    let loaded_snapshot = db_path_opt
        .as_deref()
        .and_then(|p| load_snapshot_v3(p).ok());

    let loaded_delta = if let (Some(p), Some(snap)) = (db_path_opt.as_deref(), loaded_snapshot.as_ref()) {
        let sidecar_path = resolve_delta_sidecar_path(p);
        if sidecar_path.exists() {
            match load_delta_sidecar(p, snap.header.timestamp, snap.header.file_size_bytes) {
                Ok(delta) => Some(Arc::new(delta)),
                Err(_) => {
                    let _ = remove_delta_sidecar(p);
                    None
                }
            }
        } else {
            None
        }
    } else {
        None
    };

    let descriptors = enumerate_local_fixed_volumes(only_drive, true, true);
    for desc in descriptors {
        if state
            .exclude_store
            .is_excluded_volume(&desc.volume_key, desc.drive_letter)
        {
            continue;
        }
        let vol = Arc::new(VolumeIndex::new_local(desc));
        vol.probe_and_set_rotational_disk();
        state.add_volume(vol);
    }
    state.parsers_assembled.store(true, Ordering::Release);

    let vols = state.snapshot_volumes();
    state
        .initial_index_workers
        .store(vols.len(), Ordering::Release);

    let grouped = group_volumes_for_bootstrap(vols, |vol| {
        query_volume_physical_disk_number(&vol.desc.device_path, vol.desc.drive_letter)
    });

    let any_rebuilt_from_gap = Arc::new(AtomicBool::new(false));
    let mut handles = Vec::with_capacity(grouped.len());
    for (group_label, is_rotational_group, group_vols) in grouped {
        let st = Arc::clone(state);
        let gap_flag = Arc::clone(&any_rebuilt_from_gap);
        let snap_ref = loaded_snapshot.clone();
        let delta_ref = loaded_delta.clone();
        let vol_count = group_vols.len();

        if let Ok(h) = std::thread::Builder::new()
            .name(format!("t3k-idx-{group_label}"))
            .spawn(move || {
                let _bg_io = ScopedBackgroundIoPriority::enter(is_rotational_group);
                for vol in group_vols {
                    let matched_baseline = snap_ref.as_ref().and_then(|snap| {
                        snap.volumes
                            .iter()
                            .find(|base| {
                                if vol.desc.has_guid_bytes && base.has_guid {
                                    base.guid_bytes == vol.desc.guid_bytes
                                        && base.volume_serial == vol.desc.volume_serial
                                } else {
                                    base.drive_letter == vol.desc.drive_letter
                                        && base.volume_serial == vol.desc.volume_serial
                                        && base.volume_serial != 0
                                }
                            })
                            .cloned()
                    });
                    let matched_delta = delta_ref.as_ref().and_then(|delta| {
                        delta
                            .volumes
                            .iter()
                            .find(|dv| {
                                dv.drive_letter == vol.desc.drive_letter
                                    && (dv.volume_serial == 0
                                        || vol.desc.volume_serial == 0
                                        || dv.volume_serial == vol.desc.volume_serial)
                            })
                            .cloned()
                    });

                    let mut loaded_from_snap = false;
                    if let Some(base) = matched_baseline
                        && let Some(live_jid) = vol.query_live_usn_journal_id()
                        && !should_rebuild_for_usn_journal_id_mismatch(base.usn_journal_id, live_jid)
                    {
                        vol.attach_snapshot_baseline(base);
                        if let Some(ref delta_vol) = matched_delta {
                            let _ = vol.apply_delta_sidecar_volume(delta_vol);
                        }
                        match vol.catch_up_usn_journal_detailed() {
                            UsnCatchUpOutcome::JournalGap(reason) => {
                                log_info(&format!(
                                    "USN journal gap on startup for volume {}: {}; triggering full MFT rebuild",
                                    vol.desc.volume_key, reason
                                ));
                                gap_flag.store(true, Ordering::Release);
                                loaded_from_snap = false;
                            }
                            UsnCatchUpOutcome::Updated(_)
                            | UsnCatchUpOutcome::UpToDate
                            | UsnCatchUpOutcome::TransientError(_) => {
                                loaded_from_snap = true;
                            }
                        }
                    }
                    if !loaded_from_snap {
                        vol.enumerate_files();
                    }
                    st.initial_index_workers.fetch_sub(1, Ordering::AcqRel);
                }
            })
        {
            handles.push(h);
        } else {
            state
                .initial_index_workers
                .fetch_sub(vol_count, Ordering::AcqRel);
        }
    }
    for h in handles {
        let _ = h.join();
    }
    if any_rebuilt_from_gap.load(Ordering::Acquire) {
        let _ = state.invalidate_content_plan_cache(ContentPlanInvalidationReason::VolumeRebuild);
    }
    state.search_index_ready.store(true, Ordering::Release);
    // 严禁在建库/加载快照完成后立刻调用 SetProcessWorkingSetSizeEx(-1, -1) 驱逐刚读入的 350~500MB
    // 活跃索引工作集（否则首搜与二次搜索立刻触发大面积硬缺页风暴）；仅紧缩私有进程堆碎片。
    crate::lifecycle::memory_policy::compact_process_heap_only();
}

#[allow(dead_code)]
fn _check_drive_key(k: &str) -> bool {
    is_drive_letter_volume_key(k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatch_pipe_request_supports_explicit_action_search() {
        let scm = Arc::new(ScmStatusController::new());
        let state = Arc::new(ServiceRuntimeState::new(None, scm));
        state.parsers_assembled.store(true, Ordering::Release);
        state.search_index_ready.store(true, Ordering::Release);

        let auth = PipeClientAuthSession::synthetic_for_test(
            "S-1-5-21-1000-2000-3000-1001",
            false,
            r"c:\users\",
            r"c:\users\tester\",
        );

        let payload = r#"{"action":"search","query":"example_nonexistent_token","limit":10,"pinyin":true}"#;
        let resp = dispatch_pipe_request(&state, payload, &auth);
        assert!(
            resp.get("results").and_then(Value::as_array).is_some(),
            "action=search must route to search handler, got: {resp}"
        );
        assert!(
            resp.get("error").is_none(),
            "action=search must not return unknown action error, got: {resp}"
        );
    }

    #[test]
    fn open_viewport_respects_content_filter_and_in_flight_guard() {
        use crate::index::mft_usn::{is_usn_journal_gap_error, is_usn_journal_gap_win32_error};
        use crate::index::store::FileRecordInit;
        use crate::index::volume_mount::VolumeDescriptor;
        use std::time::{SystemTime, UNIX_EPOCH};

        // 1. InFlightQueryGuard RAII 计数校验
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let tmp_dir = std::env::temp_dir().join(format!(
            "t3k_vp_content_test_{}_{ts}",
            std::process::id()
        ));
        std::fs::create_dir_all(&tmp_dir).expect("create temp dir");

        let match_path = tmp_dir.join("hit_doc.txt");
        let miss_path = tmp_dir.join("other_doc.txt");
        std::fs::write(&match_path, "first line\nUniqueViewportNeedle98765 here\n")
            .expect("write match");
        std::fs::write(&miss_path, "completely unrelated text\n").expect("write miss");

        let state = Arc::new(ServiceRuntimeState::new_ready_for_test(tmp_dir.clone()));
        assert_eq!(state.in_flight_user_queries.load(Ordering::Acquire), 0);
        {
            let _g = InFlightQueryGuard::enter(&state);
            assert_eq!(state.in_flight_user_queries.load(Ordering::Acquire), 1);
        }
        assert_eq!(state.in_flight_user_queries.load(Ordering::Acquire), 0);

        // 挂载含 2 个真实文件的本地卷
        let mount_root = format!("{}\\", tmp_dir.to_string_lossy().trim_end_matches('\\'));
        let vol = Arc::new(VolumeIndex::new_local(VolumeDescriptor {
            volume_key: "T".to_string(),
            drive_letter: Some('T'),
            host_drive_letter: Some('T'),
            mount_root,
            ..Default::default()
        }));
        vol.with_store_write(|s| {
            s.upsert(
                &FileRecordInit {
                    frn: 100,
                    parent_frn: 5,
                    file_name: "hit_doc.txt".to_string(),
                    is_directory: false,
                    file_attributes: 0x20,
                    file_size: 42,
                    ..Default::default()
                },
                true,
                false,
            );
            s.upsert(
                &FileRecordInit {
                    frn: 101,
                    parent_frn: 5,
                    file_name: "other_doc.txt".to_string(),
                    is_directory: false,
                    file_attributes: 0x20,
                    file_size: 26,
                    ..Default::default()
                },
                true,
                false,
            );
        });
        vol.set_ready_for_query(true);
        state.add_volume(vol);

        let auth = PipeClientAuthSession::synthetic_for_test(
            "S-1-5-21-1000-2000-3000-1001",
            true,
            r"c:\users\",
            r"c:\users\tester\",
        );

        // 2. openViewport 含 content: 仅返回内容命中项，绝不放行全盘全部文件
        let vp_hit = dispatch_pipe_request(
            &state,
            r#"{"action":"openViewport","query":"content:UniqueViewportNeedle98765","pageSize":16}"#,
            &auth,
        );
        assert_eq!(vp_hit.get("success").and_then(Value::as_bool), Some(true));
        assert_eq!(vp_hit.get("totalMatched").and_then(Value::as_u64), Some(1));
        let results = vp_hit
            .get("results")
            .and_then(Value::as_array)
            .expect("results array");
        assert_eq!(results.len(), 1);
        assert_eq!(
            results[0].get("name").and_then(Value::as_str),
            Some("hit_doc.txt")
        );
        assert!(results[0].get("snippets").and_then(Value::as_array).is_some_and(|a| !a.is_empty()));
        assert!(results[0].get("contentRelevanceTier").is_some());

        // 3. 空 content: 绝不能放行全盘文件
        let vp_empty = dispatch_pipe_request(
            &state,
            r#"{"action":"openViewport","query":"content:","pageSize":16}"#,
            &auth,
        );
        assert_eq!(vp_empty.get("totalMatched").and_then(Value::as_u64), Some(0));

        // 4. USN Journal 断层判定助手断言
        assert!(is_usn_journal_gap_win32_error(1181));
        assert!(is_usn_journal_gap_win32_error(1179));
        assert!(is_usn_journal_gap_win32_error(1178));
        assert!(!is_usn_journal_gap_win32_error(5));
        assert!(is_usn_journal_gap_error("usn_journal_gap:win32=1181"));
        assert!(is_usn_journal_gap_error("usn_journal_gap:journal_id_mismatch"));

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn rotational_hdd_partitions_on_same_physical_disk_serialize_while_ssds_run_in_parallel() {
        use crate::index::volume_mount::VolumeDescriptor;

        let make_vol = |drv: char, rot: bool| {
            let v = Arc::new(VolumeIndex::new_local(VolumeDescriptor {
                volume_key: drv.to_string(),
                drive_letter: Some(drv),
                host_drive_letter: Some(drv),
                mount_root: format!("{drv}:\\"),
                ..Default::default()
            }));
            v.set_rotational_disk(rot);
            v
        };

        let vols = vec![
            make_vol('C', false), // SSD
            make_vol('D', true),  // HDD Disk 1
            make_vol('E', true),  // HDD Disk 1
            make_vol('F', true),  // HDD Disk 2
            make_vol('G', false), // SSD
        ];

        let grouped = group_volumes_for_bootstrap(vols, |v| match v.desc.drive_letter {
            Some('D' | 'E') => Some(1),
            Some('F') => Some(2),
            _ => Some(0),
        });

        assert_eq!(grouped.len(), 4);
        assert_eq!(grouped[0].0, "C");
        assert!(!grouped[0].1);
        assert_eq!(grouped[0].2.len(), 1);

        assert_eq!(grouped[1].0, "G");
        assert!(!grouped[1].1);
        assert_eq!(grouped[1].2.len(), 1);

        assert_eq!(grouped[2].0, "hdd-disk-1");
        assert!(grouped[2].1);
        assert_eq!(grouped[2].2.len(), 2);

        assert_eq!(grouped[3].0, "hdd-disk-2");
        assert!(grouped[3].1);
        assert_eq!(grouped[3].2.len(), 1);
    }

    #[test]
    fn system_boundary_enforces_privilege_on_control_writes_ignoring_client_source() {
        let state = Arc::new(ServiceRuntimeState::new(
            None,
            Arc::new(ScmStatusController::new()),
        ));
        state.parsers_assembled.store(true, Ordering::Release);
        state.search_index_ready.store(true, Ordering::Release);

        let non_admin_under_sys = PipeClientAuthSession::synthetic_for_test(
            "S-1-5-21-1000-2000-3000-1001",
            false,
            r"C:\Users\",
            r"C:\Users\Alice\",
        )
        .with_system_service_boundary_for_test(true);

        // 非管理员无论是否省略 clientSource 或伪造 clientSource="ui"，全部 8 个特权控制写指令必须被拒绝
        for action in [
            "shutdown",
            "rebuild",
            "reindex",
            "updateIndexExcludeDrives",
            "updateMemoryPolicy",
            "trimMemory",
            "saveSnapshot",
            "syncVolumes",
        ] {
            for payload in [
                json!({ "action": action }).to_string(),
                json!({ "action": action, "clientSource": "ui" }).to_string(),
            ] {
                let resp = dispatch_pipe_request(&state, &payload, &non_admin_under_sys);
                assert_eq!(
                    resp.get("success").and_then(Value::as_bool),
                    Some(false),
                    "non-admin under SYSTEM boundary must be denied {action} with {payload}, got {resp}"
                );
                assert!(
                    resp.get("error")
                        .and_then(Value::as_str)
                        .is_some_and(|e| e.contains("administrator privilege required")),
                    "unexpected error message for {action}: {resp}"
                );
                assert!(
                    state.is_running.load(Ordering::Acquire),
                    "denied shutdown must not stop service"
                );
            }
        }

        // 管理员在 SYSTEM 边界下允许执行控制写操作
        let admin_under_sys = PipeClientAuthSession::synthetic_for_test(
            "S-1-5-21-1000-2000-3000-500",
            true,
            r"C:\Users\",
            r"C:\Users\Admin\",
        )
        .with_system_service_boundary_for_test(true);
        let ok_mem = dispatch_pipe_request(
            &state,
            r#"{"action":"updateMemoryPolicy","memoryMode":"idle_trim"}"#,
            &admin_under_sys,
        );
        assert_eq!(ok_mem.get("success").and_then(Value::as_bool), Some(true));

        // SYSTEM (S-1-5-18) 自身在 SYSTEM 边界下也允许执行控制写操作
        let system_client = PipeClientAuthSession::synthetic_for_test(
            "S-1-5-18",
            false,
            r"C:\Users\",
            r"C:\Windows\System32\config\systemprofile\",
        )
        .with_system_service_boundary_for_test(true);
        let ok_shutdown =
            dispatch_pipe_request(&state, r#"{"action":"shutdown"}"#, &system_client);
        assert_eq!(
            ok_shutdown.get("success").and_then(Value::as_bool),
            Some(true)
        );
        assert!(!state.is_running.load(Ordering::Acquire));
    }
}
