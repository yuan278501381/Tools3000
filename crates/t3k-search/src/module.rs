//! `t3k-search` `FeatureModule` 声明与强类型 `search.*` RPC 路由注册器。
//!
//! 严格遵守 `DEMAND_START` 红线：
//! - 激活策略为 `ActivationPolicy::LazyOnHotkey`（严禁 `EagerTiny`）；
//! - `search.getServiceStatus`、`search.getSettings`、`search.getIndexedFoldersStatus`、
//!   `search.windowShown`、`search.windowHidden` 100% 零副作用只读，绝不拉起搜索服务；
//! - 仅 `search.query` / `search.openViewport` 收到用户显式非空需文件服务的查询时才经
//!   `t3k_ipc::SearchPipeClient` 按需唤醒。

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcRegistrationError, RpcRouter,
};
use t3k_ipc::{SearchPipeClient, SearchPipeStatus, Win32SearchPipeTransport};
use t3k_logging::t3k_info;

use crate::catalog::{
    RankingProfile, SearchCatalog, normalize_excluded_file_pattern_list_json,
    normalize_excluded_path_list_json, normalize_home_section_order,
    sanitize_pinned_categories_json, sanitize_pinned_items_json,
};
use crate::constants::{
    DEFAULT_SEARCH_HOTKEY, RPC_SEARCH_CANCEL, RPC_SEARCH_CLEAR_SEARCH_HISTORY,
    RPC_SEARCH_CLOSE_VIEWPORT, RPC_SEARCH_FETCH_VIEWPORT_PAGE,
    RPC_SEARCH_GET_INDEXED_FOLDERS_STATUS, RPC_SEARCH_GET_SEARCH_HISTORY,
    RPC_SEARCH_GET_SERVICE_STATUS, RPC_SEARCH_GET_SETTINGS, RPC_SEARCH_OPEN_VIEWPORT,
    RPC_SEARCH_QUERY, RPC_SEARCH_QUERY_LOCAL_INSTANT, RPC_SEARCH_RECORD_RUN,
    RPC_SEARCH_RECORD_SEARCH, RPC_SEARCH_REMOVE_SEARCH_HISTORY, RPC_SEARCH_SAVE_SETTINGS,
    RPC_SEARCH_SET_INDEX_EXCLUDE_DRIVES, RPC_SEARCH_SYNC_INDEXED_FOLDER,
    RPC_SEARCH_UPDATE_SETTINGS, RPC_SEARCH_WINDOW_HIDDEN, RPC_SEARCH_WINDOW_SHOWN,
    SEARCH_CONFIG_POINTER, SEARCH_CONFIG_SCHEMA_VERSION, SEARCH_I18N_NAMESPACE, SEARCH_MODULE_ID,
};
use crate::folder_worker::{
    UserFolderIndexWorker, parse_and_sanitize_indexed_folders_json,
};
use crate::query_utils::{
    QueryPrefixKind, ResultTypeSyncState, normalize_default_search_category,
    normalize_result_type_order, parse_quick_prefix, reconcile_search_result_type_settings,
    resolve_effective_default_pinned_search_id, resolve_viewport_filter_options,
    sanitize_pinned_searches_default,
};
use crate::startup_policy::{SearchLifecycleTrigger, evaluate_demand_start_guard};

/// 搜索宿主配置快照。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchSettingsSnapshot {
    pub enabled: bool,
    pub pinyin_enabled: bool,
    pub include_bookmarks: bool,
    pub enable_apps_and_commands: bool,
    pub ranking_profile: RankingProfile,
    pub default_category: String,
    pub default_pinned_search_id: String,
    pub max_results: usize,
    pub disabled_result_types: Vec<String>,
    pub result_type_order: Vec<String>,
    pub home_section_order: Vec<String>,
    pub index_exclude_drives: Vec<String>,
    pub custom_excluded_paths: Vec<String>,
    pub custom_excluded_file_patterns: Vec<String>,
    pub pinned_searches: Value,
    pub pinned_items: Value,
    pub pinned_categories: Value,
    pub web_search: Value,
}

impl Default for SearchSettingsSnapshot {
    fn default() -> Self {
        Self {
            enabled: true,
            pinyin_enabled: true,
            include_bookmarks: true,
            enable_apps_and_commands: true,
            ranking_profile: RankingProfile::BalancedFrecency,
            default_category: "all".to_string(),
            default_pinned_search_id: String::new(),
            max_results: 100,
            disabled_result_types: Vec::new(),
            result_type_order: RankingProfile::BalancedFrecency.default_result_type_order(),
            home_section_order: vec![
                "pinnedItems".to_string(),
                "pinnedSearches".to_string(),
                "history".to_string(),
            ],
            index_exclude_drives: Vec::new(),
            custom_excluded_paths: Vec::new(),
            custom_excluded_file_patterns: Vec::new(),
            pinned_searches: Value::Array(Vec::new()),
            pinned_items: Value::Array(Vec::new()),
            pinned_categories: Value::Array(Vec::new()),
            web_search: json!({ "enabled": true, "showInResults": true }),
        }
    }
}

/// 搜索宿主功能模块。
pub struct SearchFeatureModule {
    settings: Arc<Mutex<SearchSettingsSnapshot>>,
    catalog: Arc<Mutex<SearchCatalog>>,
    history: Arc<Mutex<Vec<String>>>,
    folder_worker: Arc<UserFolderIndexWorker>,
    pipe_client: Arc<SearchPipeClient>,
    next_query_id: Arc<AtomicU64>,
}

impl Default for SearchFeatureModule {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchFeatureModule {
    pub fn new() -> Self {
        let pipe_client = Arc::new(SearchPipeClient::new(
            "",
            "",
            false,
            Arc::new(Win32SearchPipeTransport),
        ));
        Self::with_components(
            Arc::new(Mutex::new(SearchCatalog::new())),
            Arc::new(UserFolderIndexWorker::new()),
            pipe_client,
        )
    }

    pub fn with_components(
        catalog: Arc<Mutex<SearchCatalog>>,
        folder_worker: Arc<UserFolderIndexWorker>,
        pipe_client: Arc<SearchPipeClient>,
    ) -> Self {
        Self {
            settings: Arc::new(Mutex::new(SearchSettingsSnapshot::default())),
            catalog,
            history: Arc::new(Mutex::new(Vec::new())),
            folder_worker,
            pipe_client,
            next_query_id: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn catalog(&self) -> &Arc<Mutex<SearchCatalog>> {
        &self.catalog
    }

    pub fn folder_worker(&self) -> &Arc<UserFolderIndexWorker> {
        &self.folder_worker
    }

    pub fn pipe_client(&self) -> &Arc<SearchPipeClient> {
        &self.pipe_client
    }
}

fn apply_settings_update(
    settings_arc: &Arc<Mutex<SearchSettingsSnapshot>>,
    folder_worker: &Arc<UserFolderIndexWorker>,
    catalog: &Arc<Mutex<SearchCatalog>>,
    params: &Value,
) -> Value {
    let Some(obj) = params.as_object() else {
        return json!({ "success": false });
    };
    let mut cfg = settings_arc.lock().unwrap_or_else(|e| e.into_inner());

    let sync_state = ResultTypeSyncState {
        disabled_result_types: cfg.disabled_result_types.clone(),
        include_bookmarks: cfg.include_bookmarks,
        enable_apps_and_commands: cfg.enable_apps_and_commands,
        web_search: cfg.web_search.clone(),
    };
    let incoming_ws = obj.get("webSearch").filter(|v| v.is_object());
    let patch = reconcile_search_result_type_settings(&sync_state, params, incoming_ws);
    if let Some(d) = patch.disabled_result_types {
        cfg.disabled_result_types = d;
    }
    if let Some(bm) = patch.include_bookmarks {
        cfg.include_bookmarks = bm;
    }
    if let Some(ac) = patch.enable_apps_and_commands {
        cfg.enable_apps_and_commands = ac;
    }
    if let Some(ws) = patch.web_search {
        cfg.web_search = ws;
    }

    if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
        cfg.enabled = v;
    }
    if let Some(v) = obj.get("pinyinEnabled").and_then(Value::as_bool) {
        cfg.pinyin_enabled = v;
    }
    if let Some(v) = obj.get("rankingProfile").and_then(Value::as_str) {
        cfg.ranking_profile = RankingProfile::parse(v);
    }
    if let Some(v) = obj.get("defaultCategory").and_then(Value::as_str) {
        cfg.default_category = normalize_default_search_category(v);
    }
    if let Some(v) = obj.get("pinnedSearches") {
        cfg.pinned_searches = sanitize_pinned_searches_default(v);
    }
    if let Some(v) = obj.get("defaultPinnedSearchId").and_then(Value::as_str) {
        cfg.default_pinned_search_id =
            resolve_effective_default_pinned_search_id(v, &cfg.pinned_searches);
    } else {
        cfg.default_pinned_search_id = resolve_effective_default_pinned_search_id(
            &cfg.default_pinned_search_id,
            &cfg.pinned_searches,
        );
    }
    if let Some(v) = obj.get("maxResults").and_then(Value::as_u64) {
        cfg.max_results = (v as usize).min(2000);
    }
    if let Some(v) = obj.get("resultTypeOrder") {
        cfg.result_type_order = normalize_result_type_order(v);
    }
    if let Some(v) = obj.get("homeSectionOrder") {
        cfg.home_section_order = normalize_home_section_order(v);
    }
    if let Some(v) = obj.get("customExcludedPaths") {
        cfg.custom_excluded_paths = normalize_excluded_path_list_json(v);
    }
    if let Some(v) = obj.get("customExcludedFilePatterns") {
        cfg.custom_excluded_file_patterns = normalize_excluded_file_pattern_list_json(v);
    }
    if let Some(v) = obj.get("pinnedItems") {
        let clean = sanitize_pinned_items_json(v);
        cfg.pinned_items = clean.clone();
        let mut cat = catalog.lock().unwrap_or_else(|e| e.into_inner());
        cat.pinned_items = clean;
    }
    if let Some(v) = obj.get("pinnedCategories") {
        cfg.pinned_categories = sanitize_pinned_categories_json(v);
    }
    if let Some(v) = obj.get("indexedFolders") {
        let parsed = parse_and_sanitize_indexed_folders_json(v);
        folder_worker.set_configs(parsed);
    }
    json!({ "success": true })
}

impl FeatureModule for SearchFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: SEARCH_MODULE_ID.to_string(),
            i18n_namespace: SEARCH_I18N_NAMESPACE.to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnHotkey,
            hotkeys: vec![HotkeySpec {
                action_id: "search.toggle".to_string(),
                default_shortcut: DEFAULT_SEARCH_HOTKEY.to_string(),
                allow_in_fullscreen_default: false,
            }],
            config_sections: vec![ConfigSectionSpec {
                section_pointer: SEARCH_CONFIG_POINTER.to_string(),
                schema_version: SEARCH_CONFIG_SCHEMA_VERSION,
                defaults: serde_json::to_value(SearchSettingsSnapshot::default())
                    .unwrap_or_else(|_| json!({})),
            }],
            compat_dimensions: vec![
                CompatDimension::MultiUserAndSessionSecurity,
                CompatDimension::SafeStorageCloudAndNetworkPath,
                CompatDimension::I18n16LocalesAndRtl,
                CompatDimension::PortableAndAtomicPersistence,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        // 1. search.query
        {
            let settings = Arc::clone(&self.settings);
            let catalog = Arc::clone(&self.catalog);
            let pipe = Arc::clone(&self.pipe_client);
            let qid_gen = Arc::clone(&self.next_query_id);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_QUERY, move |req| {
                let raw_query = req
                    .payload
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let limit = req
                    .payload
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(30) as usize;
                let auto_start = req
                    .payload
                    .get("autoStart")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let explicit_user = req
                    .payload
                    .get("explicitUserTyped")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let has_folder_scope = req
                    .payload
                    .get("folderScope")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());

                let cfg = settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let parsed = parse_quick_prefix(raw_query);
                let vp_filter = resolve_viewport_filter_options(
                    &req.payload,
                    &cfg.disabled_result_types,
                    cfg.max_results,
                );

                // 纯离线前缀查询（app: / bm: / cmd: / set:）100% 本地完成，绝不拉起服务
                let local_only_prefix = matches!(
                    parsed.kind,
                    QueryPrefixKind::App
                        | QueryPrefixKind::Bookmark
                        | QueryPrefixKind::Command
                        | QueryPrefixKind::Setting
                );
                let local_hits = {
                    let cat = catalog.lock().unwrap_or_else(|e| e.into_inner());
                    cat.query_local_instant(
                        if parsed.explicit {
                            &parsed.clean_query
                        } else {
                            raw_query
                        },
                        limit,
                        cfg.pinyin_enabled,
                        true,
                        &cfg.disabled_result_types,
                    )
                };

                if local_only_prefix || !explicit_user {
                    return Ok(json!({
                        "status": "ready",
                        "available": true,
                        "serviceTriggered": false,
                        "results": local_hits,
                    }));
                }

                let guard = evaluate_demand_start_guard(
                    SearchLifecycleTrigger::ExplicitUserQuery,
                    raw_query,
                    has_folder_scope,
                    &vp_filter,
                    auto_start,
                );
                if guard.bypass_to_local_only {
                    return Ok(json!({
                        "status": "ready",
                        "available": true,
                        "serviceTriggered": false,
                        "results": local_hits,
                    }));
                }

                let qid = qid_gen.fetch_add(1, Ordering::AcqRel);
                let only_folders = parsed.kind == QueryPrefixKind::FolderOnly;
                let resp = pipe.query_files(
                    raw_query,
                    qid,
                    limit,
                    only_folders,
                    &[],
                    explicit_user,
                    guard.allow_start_service,
                    None,
                );
                let mut combined = local_hits;
                for item in resp.items {
                    combined.push(json!({
                        "name": item.name,
                        "path": item.path,
                        "isDirectory": item.is_directory,
                        "size": item.size,
                        "lastWriteTime": item.last_write_time,
                        "resultType": if item.is_directory { "folder" } else { "file" },
                        "score": item.match_rank,
                    }));
                }
                let status_str = match resp.status {
                    SearchPipeStatus::Ready => "ready",
                    SearchPipeStatus::Starting => "starting",
                    SearchPipeStatus::ServiceNotRunning => "service_not_running",
                    SearchPipeStatus::Cancelled => "cancelled",
                    _ => "unavailable",
                };
                Ok(json!({
                    "status": status_str,
                    "available": resp.status == SearchPipeStatus::Ready,
                    "serviceTriggered": guard.allow_start_service,
                    "queryId": resp.query_id,
                    "results": combined,
                }))
            })?;
        }

        // 2. search.queryLocalInstant (100% 离线，0 服务唤醒)
        {
            let settings = Arc::clone(&self.settings);
            let catalog = Arc::clone(&self.catalog);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_QUERY_LOCAL_INSTANT, move |req| {
                let raw_query = req
                    .payload
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let limit = req
                    .payload
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(20) as usize;
                let cfg = settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let cat = catalog.lock().unwrap_or_else(|e| e.into_inner());
                let hits = cat.query_local_instant(
                    raw_query,
                    limit,
                    cfg.pinyin_enabled,
                    true,
                    &cfg.disabled_result_types,
                );
                Ok(json!({ "status": "ready", "results": hits }))
            })?;
        }

        // 3. search.openViewport / fetchViewportPage / closeViewport
        {
            let settings = Arc::clone(&self.settings);
            let catalog = Arc::clone(&self.catalog);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_OPEN_VIEWPORT, move |req| {
                let raw_query = req
                    .payload
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let has_scope = req
                    .payload
                    .get("folderScope")
                    .and_then(Value::as_str)
                    .is_some_and(|s| !s.trim().is_empty());
                let cfg = settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let vp_opts = resolve_viewport_filter_options(
                    &req.payload,
                    &cfg.disabled_result_types,
                    cfg.max_results,
                );
                let guard = evaluate_demand_start_guard(
                    SearchLifecycleTrigger::ExplicitUserQuery,
                    raw_query,
                    has_scope,
                    &vp_opts,
                    false,
                );
                let cat = catalog.lock().unwrap_or_else(|e| e.into_inner());
                let local_hits = cat.query_local_instant(
                    raw_query,
                    vp_opts.max_results.max(50),
                    cfg.pinyin_enabled,
                    true,
                    &cfg.disabled_result_types,
                );
                Ok(json!({
                    "viewportId": 1,
                    "bypassedFileService": guard.bypass_to_local_only,
                    "totalCount": local_hits.len(),
                    "items": local_hits,
                }))
            })?;
        }

        router.register_fn(
            SEARCH_MODULE_ID,
            RPC_SEARCH_FETCH_VIEWPORT_PAGE,
            move |_req| Ok(json!({ "items": [], "hasMore": false })),
        )?;
        router.register_fn(
            SEARCH_MODULE_ID,
            RPC_SEARCH_CLOSE_VIEWPORT,
            move |_req| Ok(json!({ "success": true })),
        )?;

        // 4. search.getServiceStatus (纯只读探测，绝不拉起服务)
        {
            let pipe = Arc::clone(&self.pipe_client);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_GET_SERVICE_STATUS, move |_req| {
                let running = pipe.is_service_running_now(1);
                Ok(json!({
                    "running": running,
                    "status": if running { "ready" } else { "stopped" },
                }))
            })?;
        }

        // 5. search.getSettings / updateSettings / saveSettings
        {
            let settings = Arc::clone(&self.settings);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_GET_SETTINGS, move |_req| {
                let snap = settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
                Ok(serde_json::to_value(&snap).unwrap_or_else(|_| json!({})))
            })?;
        }
        for method in [RPC_SEARCH_UPDATE_SETTINGS, RPC_SEARCH_SAVE_SETTINGS] {
            let settings = Arc::clone(&self.settings);
            let fw = Arc::clone(&self.folder_worker);
            let cat = Arc::clone(&self.catalog);
            router.register_fn(SEARCH_MODULE_ID, method, move |req| {
                Ok(apply_settings_update(&settings, &fw, &cat, &req.payload))
            })?;
        }

        // 6. search.recordRun / recordSearch / history CRUD
        {
            let cat = Arc::clone(&self.catalog);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_RECORD_RUN, move |req| {
                if let Some(key) = req
                    .payload
                    .as_str()
                    .or_else(|| req.payload.get("path").and_then(Value::as_str))
                {
                    let now_ms = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    cat.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .record_run(key, now_ms);
                }
                Ok(json!({ "success": true }))
            })?;
        }
        {
            let history = Arc::clone(&self.history);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_RECORD_SEARCH, move |req| {
                if let Some(q) = req
                    .payload
                    .as_str()
                    .or_else(|| req.payload.get("query").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    let mut guard = history.lock().unwrap_or_else(|e| e.into_inner());
                    guard.retain(|item| !item.eq_ignore_ascii_case(q));
                    guard.insert(0, q.to_string());
                    if guard.len() > 50 {
                        guard.truncate(50);
                    }
                }
                Ok(json!({ "success": true }))
            })?;
        }
        {
            let history = Arc::clone(&self.history);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_GET_SEARCH_HISTORY, move |_req| {
                let guard = history.lock().unwrap_or_else(|e| e.into_inner());
                Ok(json!(*guard))
            })?;
        }
        {
            let history = Arc::clone(&self.history);
            router.register_fn(
                SEARCH_MODULE_ID,
                RPC_SEARCH_REMOVE_SEARCH_HISTORY,
                move |req| {
                    if let Some(q) = req
                        .payload
                        .as_str()
                        .or_else(|| req.payload.get("query").and_then(Value::as_str))
                    {
                        let mut guard = history.lock().unwrap_or_else(|e| e.into_inner());
                        guard.retain(|item| !item.eq_ignore_ascii_case(q));
                    }
                    Ok(json!({ "success": true }))
                },
            )?;
        }
        {
            let history = Arc::clone(&self.history);
            router.register_fn(
                SEARCH_MODULE_ID,
                RPC_SEARCH_CLEAR_SEARCH_HISTORY,
                move |_req| {
                    history.lock().unwrap_or_else(|e| e.into_inner()).clear();
                    Ok(json!({ "success": true }))
                },
            )?;
        }

        // 7. 外部文件夹状态（只读零唤醒）、手动同步与排除盘符
        {
            let fw = Arc::clone(&self.folder_worker);
            router.register_fn(
                SEARCH_MODULE_ID,
                RPC_SEARCH_GET_INDEXED_FOLDERS_STATUS,
                move |_req| Ok(json!({ "folders": fw.get_statuses() })),
            )?;
        }
        {
            let fw = Arc::clone(&self.folder_worker);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_SYNC_INDEXED_FOLDER, move |_req| {
                Ok(json!({
                    "success": true,
                    "active": fw.is_active(),
                }))
            })?;
        }
        {
            let settings = Arc::clone(&self.settings);
            router.register_fn(
                SEARCH_MODULE_ID,
                RPC_SEARCH_SET_INDEX_EXCLUDE_DRIVES,
                move |req| {
                    let drives = req
                        .payload
                        .get("drives")
                        .or(Some(&req.payload))
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(|s| s.trim().to_ascii_uppercase())
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    settings
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .index_exclude_drives = drives;
                    Ok(json!({ "success": true }))
                },
            )?;
        }

        // 8. 窗口显隐与取消（绝不触发服务拉起）
        router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_WINDOW_SHOWN, move |_req| {
            Ok(json!({ "success": true, "serviceStarted": false }))
        })?;
        router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_WINDOW_HIDDEN, move |_req| {
            Ok(json!({ "success": true }))
        })?;
        router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_CANCEL, move |_req| {
            Ok(json!({ "success": true }))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("按需激活搜索宿主模块 (t3k-search, DEMAND_START)");
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.folder_worker.shutdown();
        t3k_info!("停用搜索宿主模块 (t3k-search)");
        Ok(())
    }
}
