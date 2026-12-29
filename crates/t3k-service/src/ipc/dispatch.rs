//! 全量 25 Action 管道路由分发器 + 默认检索（name / content / both 渐进搜索）。
//!
//! 100% 协议兼容 `src/service/main.cpp`、`src/cli/src/pipe_client.rs` 与 `src/search/SearchPlugin.cpp`，
//! 并全面启用按 `client_sid` 分桶隔离的 `ViewportSessionStore` / `QueryEpochRegistry` / `HistoryRegistry`。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, RwLock};

use serde_json::{Value, json};

use crate::content::extractors::ContentSearchEngine;
use crate::content::policy::{ContentPlanCacheStore, ContentPlanInvalidationReason};
use crate::index::exclude_store::{
    IndexExcludeStore, VolumeReadinessInfo, evaluate_query_readiness, normalize_drive_json,
    normalize_volume_tokens_json,
};
use crate::index::mft_usn::VolumeIndex;
use crate::index::snapshot_v3::{
    VolumeSnapshotInput, inspect_snapshot_stats, load_snapshot_v3, save_snapshot_v3,
    should_rebuild_for_usn_journal_id_mismatch,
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
    MIN_MAIN_PIPE_WORKERS, QueryConcurrencyGate, ServiceMemoryMode, perform_process_memory_trim,
};
use crate::lifecycle::scm::ScmStatusController;
use crate::query::cancellation::QueryEpochRegistry;
use crate::query::history::HistoryRegistry;
use crate::query::viewport::ViewportSessionStore;
use crate::win_utils::{current_epoch_ms, monotonic_tick_ms, query_self_memory_usage};

/// 搜索服务核心共享运行态（零全局裸可变静态变量，100% 线程安全且可多实例隔离单测）。
pub struct ServiceRuntimeState {
    pub volumes: RwLock<Vec<Arc<VolumeIndex>>>,
    pub exclude_store: IndexExcludeStore,
    pub viewport_store: ViewportSessionStore,
    pub epoch_registry: QueryEpochRegistry,
    pub history_registry: HistoryRegistry,
    pub content_engine: ContentSearchEngine,
    pub content_plan_cache: ContentPlanCacheStore,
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
    pub compliance: RwLock<ServiceComplianceSnapshot>,
}

impl ServiceRuntimeState {
    pub fn new(db_path: Option<PathBuf>, scm: Arc<ScmStatusController>) -> Self {
        let exclude_store = IndexExcludeStore::new();
        if let Some(ref p) = db_path {
            exclude_store.init_and_load(p);
        }
        Self {
            volumes: RwLock::new(Vec::new()),
            exclude_store,
            viewport_store: ViewportSessionStore::new(),
            epoch_registry: QueryEpochRegistry::new(),
            history_registry: HistoryRegistry::new(),
            content_engine: ContentSearchEngine::new(),
            content_plan_cache: ContentPlanCacheStore::new(),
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
            idle_trim_minutes: AtomicU32::new(2),
            idle_stop_minutes: AtomicU32::new(30),
            last_user_activity_tick: AtomicU64::new(monotonic_tick_ms()),
            activity_epoch: AtomicU64::new(1),
            last_trimmed_at_ms: AtomicU64::new(0),
            trimmed_during_idle: AtomicBool::new(false),
            compliance: RwLock::new(ServiceComplianceSnapshot::default()),
        }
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
            let _ = self
                .content_plan_cache
                .invalidate(ContentPlanInvalidationReason::RoutineUsnFlush);
        }
        total
    }

    pub fn request_shutdown(&self) {
        self.is_running.store(false, Ordering::Release);
        self.epoch_registry.cancel_all_clients();
        self.concurrency_gate.notify_all();
        self.scm.signal_stop();
    }

    pub fn save_current_snapshot(&self) -> bool {
        let db_path = match self.db_path.read().unwrap_or_else(|e| e.into_inner()).clone() {
            Some(p) => p,
            None => return false,
        };
        self.snapshot_in_progress.store(true, Ordering::Release);
        self.flush_all_pending_usn();

        let vols = self.snapshot_volumes();
        let local_vols: Vec<Arc<VolumeIndex>> = vols
            .into_iter()
            .filter(|v| !v.is_external_folder)
            .collect();

        // 持有各卷读锁导出快照（短临界区）
        let guards: Vec<_> = local_vols
            .iter()
            .map(|v| {
                (
                    v.desc.drive_letter,
                    v.desc.volume_serial,
                    v.current_usn(),
                    v.usn_journal_id(),
                    if v.desc.has_guid_bytes {
                        Some(v.desc.guid_bytes)
                    } else {
                        None
                    },
                    Arc::clone(v),
                )
            })
            .collect();

        // 借助闭包逐卷借用读锁（避免长期持有多卷写锁）
        let ok = if guards.is_empty() {
            false
        } else {
            // 为简化生命周期：若仅 1 卷直接读锁导出，多卷时通过一次性克隆快照输入构建
            let mut ok_flag = false;
            if guards.len() == 1 {
                let (dl, ser, usn, jid, guid, ref v) = guards[0];
                v.with_store_read(|store| {
                    let inputs = [VolumeSnapshotInput {
                        drive_letter: dl,
                        volume_serial: ser,
                        last_usn: usn,
                        usn_journal_id: jid,
                        guid_bytes: guid,
                        store,
                    }];
                    ok_flag = save_snapshot_v3(&db_path, &inputs).is_ok();
                });
            } else {
                // 多卷安全收集（逐卷只读镜像）
                let mut cloned_stores = Vec::with_capacity(guards.len());
                for (_, _, _, _, _, v) in &guards {
                    let mut copy = crate::index::store::FileIndexStore::new(
                        v.desc.drive_letter,
                        v.desc.mount_root.clone(),
                    );
                    v.with_store_read(|store| {
                        store.for_each_live(|_, rec, is_base| {
                            let init = crate::index::store::FileRecordInit {
                                frn: rec.frn,
                                parent_frn: rec.parent_frn,
                                file_name: store.record_name(rec, is_base),
                                is_directory: rec.is_directory(),
                                file_attributes: rec.unpack_attributes(),
                                file_size: store.file_size_of(rec, is_base),
                                creation_time: store.creation_time_of(rec),
                                last_write_time: store.last_write_time_of(rec),
                            };
                            copy.upsert(&init, rec.is_metadata_hydrated(), true);
                        });
                    });
                    cloned_stores.push(copy);
                }
                let inputs: Vec<VolumeSnapshotInput<'_>> = guards
                    .iter()
                    .zip(cloned_stores.iter())
                    .map(|((dl, ser, usn, jid, guid, _), store)| VolumeSnapshotInput {
                        drive_letter: *dl,
                        volume_serial: *ser,
                        last_usn: *usn,
                        usn_journal_id: *jid,
                        guid_bytes: *guid,
                        store,
                    })
                    .collect();
                ok_flag = save_snapshot_v3(&db_path, &inputs).is_ok();
            }
            ok_flag
        };

        self.snapshot_in_progress.store(false, Ordering::Release);
        ok
    }

    /// 评估当前查询放行状态（Partial-Ready + 外部卷合并）。
    pub fn evaluate_readiness(&self, requested_drives: &[char]) -> crate::index::exclude_store::PartialQueryReadiness {
        let vols = self.snapshot_volumes();
        let mut infos = Vec::new();
        let mut any_external_ready = false;
        for v in &vols {
            if v.is_external_folder {
                if v.is_ready_for_query() {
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
        let readiness = state.evaluate_readiness(&pre_drives);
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
            &state.volumes,
            &state.folder_staging,
            || {
                let _ = state
                    .content_plan_cache
                    .invalidate(ContentPlanInvalidationReason::VolumeMountOrUnload);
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
                combined_gen = combined_gen
                    .wrapping_add(v.index_generation())
                    .wrapping_add(v.pending_usn_change_count() as u64);
                total_records += v.file_count() as u64;
            }
            let ready = state.search_index_ready.load(Ordering::Acquire)
                || state.evaluate_readiness(&[]).allow_query;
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
                let _ = state
                    .content_plan_cache
                    .invalidate(ContentPlanInvalidationReason::ExcludeConfigChanged);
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
                            st_mount.add_volume(Arc::clone(&vol));
                            st_mount.dynamic_index_workers.fetch_add(1, Ordering::AcqRel);
                            vol.enumerate_files();
                            st_mount.dynamic_index_workers.fetch_sub(1, Ordering::AcqRel);
                        }
                        let _ = st_mount
                            .content_plan_cache
                            .invalidate(ContentPlanInvalidationReason::VolumeMountOrUnload);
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
                .content_plan_cache
                .invalidate(ContentPlanInvalidationReason::ManualMemoryTrim);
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
                        .content_plan_cache
                        .invalidate(ContentPlanInvalidationReason::VolumeRebuild);
                    st_clone.rebuild_in_progress.store(false, Ordering::Release);
                });
            json!({ "success": true, "rebuilding": true, "alreadyRunning": false })
        }
        "catchup" | "sync" => {
            state.mark_user_activity();
            let flushed = state.flush_all_pending_usn() > 0;
            let mut updated = flushed;
            for v in state.snapshot_volumes() {
                if v.catch_up_usn_journal() {
                    updated = true;
                }
            }
            if updated {
                let _ = state
                    .content_plan_cache
                    .invalidate(ContentPlanInvalidationReason::ExplicitSyncCatchUp);
            }
            json!({ "success": true, "synced": true, "updated": updated })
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
                let _ = state.save_current_snapshot();
            }
            state.request_shutdown();
            json!({ "success": true, "stopping": true })
        }
        other => json!({ "success": false, "error": format!("unknown action: {other}") }),
    }
}

/// 启动期自动发现并加载本机固定卷（优先加载 `EASYDB03` 快照 + `UsnJournalID` 校验 + 秒级 USN 追平，
/// 仅快照缺失或 JournalID 失配时才退回全量 MFT 枚举；支持 `TOOLS3000_TEST_ONLY_DRIVE` 隔离单盘）。
pub fn bootstrap_local_volumes(state: &Arc<ServiceRuntimeState>, only_drive: Option<char>) {
    let loaded_snapshot = state
        .db_path
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
        .and_then(|p| load_snapshot_v3(&p).ok());

    let descriptors = enumerate_local_fixed_volumes(only_drive, true, true);
    for desc in descriptors {
        if state
            .exclude_store
            .is_excluded_volume(&desc.volume_key, desc.drive_letter)
        {
            continue;
        }
        let vol = Arc::new(VolumeIndex::new_local(desc));
        state.add_volume(vol);
    }
    state.parsers_assembled.store(true, Ordering::Release);

    let vols = state.snapshot_volumes();
    state
        .initial_index_workers
        .store(vols.len(), Ordering::Release);

    let mut handles = Vec::with_capacity(vols.len());
    for vol in vols {
        let st = Arc::clone(state);
        let matched_baseline = loaded_snapshot.as_ref().and_then(|snap| {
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
        if let Ok(h) = std::thread::Builder::new()
            .name(format!("t3k-idx-{}", vol.desc.volume_key))
            .spawn(move || {
                let mut loaded_from_snap = false;
                if let Some(base) = matched_baseline
                    && let Some(live_jid) = vol.query_live_usn_journal_id()
                    && !should_rebuild_for_usn_journal_id_mismatch(base.usn_journal_id, live_jid)
                {
                    vol.attach_snapshot_baseline(base);
                    let _ = vol.catch_up_usn_journal();
                    loaded_from_snap = true;
                }
                if !loaded_from_snap {
                    vol.enumerate_files();
                }
                st.initial_index_workers.fetch_sub(1, Ordering::AcqRel);
            })
        {
            handles.push(h);
        } else {
            state.initial_index_workers.fetch_sub(1, Ordering::AcqRel);
        }
    }
    for h in handles {
        let _ = h.join();
    }
    state.search_index_ready.store(true, Ordering::Release);
    // 建库收官冷路径：温和紧缩堆与工作集，立即归还索引初始化期暂态内存峰值
    let _ = crate::lifecycle::memory_policy::perform_process_memory_trim(false, false);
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
}
