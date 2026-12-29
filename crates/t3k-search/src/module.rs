//! `t3k-search` `FeatureModule` 声明与强类型 `search.*` RPC 路由注册器。
//!
//! 严格遵守 `DEMAND_START` 红线：
//! - 激活策略为 `ActivationPolicy::LazyOnHotkey`（严禁 `EagerTiny`）；
//! - `search.getServiceStatus`、`search.getSettings`、`search.getIndexedFoldersStatus`、
//!   `search.windowShown`、`search.windowHidden` 100% 零副作用只读，绝不拉起搜索服务；
//! - 仅 `search.query` / `search.openViewport` 收到用户显式非空需文件服务的查询时才经
//!   `t3k_ipc::SearchPipeClient` 按需唤醒。

use std::collections::HashSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule, HotkeySpec,
    ModuleDescriptor, RpcRegistrationError, RpcRouter,
};
use t3k_ipc::{
    SearchPipeClient, SearchPipeStatus, SearchPipeTransport, Win32SearchPipeTransport,
};
use t3k_logging::t3k_info;

/// 全局按需拉起搜索服务回调（仅在 `DEMAND_START` 守卫全部放行时由显式查询触发）。
pub type SearchDemandStartHook = Arc<dyn Fn() -> bool + Send + Sync>;

static GLOBAL_DEMAND_START_HOOK: OnceLock<Mutex<Option<SearchDemandStartHook>>> = OnceLock::new();

/// 注册全局按需拉起搜索服务回调（供 P1 宿主在 `rpc_domains::search_shell` 绑定 `ResidentRole::SearchService`）。
pub fn set_global_demand_start_hook(hook: SearchDemandStartHook) {
    let slot = GLOBAL_DEMAND_START_HOOK.get_or_init(|| Mutex::new(None));
    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(hook);
}

fn try_invoke_demand_start_hook() -> bool {
    let Some(slot) = GLOBAL_DEMAND_START_HOOK.get() else {
        return false;
    };
    let cb = slot.lock().unwrap_or_else(|e| e.into_inner()).clone();
    cb.is_some_and(|f| f())
}

/// 在绝不唤醒服务 (`auto_start = false`) 的前提下向已运行的 `Tools3000_Service.exe` 发送只读/同步指令。
pub fn exchange_running_service_action(
    pipe_client: &SearchPipeClient,
    payload: &Value,
) -> Option<Value> {
    let endpoint = pipe_client.resolve_active_endpoint(1)?;
    let bytes = serde_json::to_vec(payload).ok()?;
    let raw = Win32SearchPipeTransport
        .exchange_frame(&endpoint.pipe_name, &bytes)
        .ok()?;
    serde_json::from_slice::<Value>(&raw).ok()
}

fn exchange_service_action_with_demand(
    pipe_client: &SearchPipeClient,
    payload: &Value,
    allow_start: bool,
) -> Result<Value, String> {
    let mut endpoint = pipe_client.resolve_active_endpoint(if allow_start { 40 } else { 1 });
    if endpoint.is_none() && allow_start && try_invoke_demand_start_hook() {
        for _ in 0..10 {
            endpoint = pipe_client.resolve_active_endpoint(40);
            if endpoint.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(35));
        }
    }
    let Some(ep) = endpoint else {
        if allow_start {
            return Ok(json!({
                "success": true,
                "available": false,
                "status": "starting",
                "initializing": true,
                "results": [],
            }));
        }
        return Err("search service not running".to_string());
    };
    let bytes = serde_json::to_vec(payload).map_err(|e| format!("serialize failed: {e}"))?;
    let raw = Win32SearchPipeTransport.exchange_frame(&ep.pipe_name, &bytes)?;
    serde_json::from_slice::<Value>(&raw).map_err(|e| format!("invalid service JSON: {e}"))
}

use crate::catalog::{
    RankingProfile, SearchCatalog, normalize_excluded_file_pattern_list_json,
    normalize_excluded_path_list_json, normalize_format_list_json, normalize_home_section_order,
    sanitize_pinned_categories_json, sanitize_pinned_items_json, search_bookmarks,
    search_installed_apps, search_system_commands, should_mix_launcher_in_general_query,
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
use crate::everything_ipc::{
    EverythingIpcBridge, EverythingIpcQuery, EverythingIpcQueryReply, EverythingIpcResultItem,
    translate_external_query,
};
use crate::folder_worker::{
    ExternalFolderRecord, FolderIndexPipeSender, UserFolderIndexWorker,
    parse_and_sanitize_indexed_folders_json,
};
use crate::query_utils::{
    QueryPrefixKind, ResultTypeSyncState, normalize_default_search_category,
    normalize_result_type_order, parse_quick_prefix, reconcile_search_result_type_settings,
    resolve_effective_default_pinned_search_id, resolve_viewport_filter_options,
    sanitize_pinned_searches_default,
};
use crate::startup_policy::{SearchLifecycleTrigger, evaluate_demand_start_guard};

/// 搜索设置持久化回调（将变更写回 P1 `ConfigStore` `/search/*`）。
pub type SearchSettingsPersistHook = Arc<dyn Fn(&SearchSettingsSnapshot) + Send + Sync>;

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
    #[serde(default)]
    pub disabled_content_exts: Vec<String>,
    #[serde(default = "default_folder_file_order")]
    pub folder_file_order: String,
    pub pinned_searches: Value,
    pub pinned_items: Value,
    pub pinned_categories: Value,
    pub web_search: Value,
    #[serde(default)]
    pub everything_ipc_compat: bool,
}

fn default_folder_file_order() -> String {
    "folders_first".to_string()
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
            disabled_content_exts: Vec::new(),
            folder_file_order: default_folder_file_order(),
            pinned_searches: Value::Array(Vec::new()),
            pinned_items: Value::Array(Vec::new()),
            pinned_categories: Value::Array(Vec::new()),
            web_search: json!({ "enabled": true, "showInResults": true }),
            everything_ipc_compat: false,
        }
    }
}

/// 搜索宿主功能模块。
pub struct SearchFeatureModule {
    settings: Arc<Mutex<SearchSettingsSnapshot>>,
    catalog: Arc<Mutex<SearchCatalog>>,
    history: Arc<Mutex<Vec<String>>>,
    folder_worker: Arc<UserFolderIndexWorker>,
    pipe_client: Arc<Mutex<Arc<SearchPipeClient>>>,
    next_query_id: Arc<AtomicU64>,
    everything_bridge: Arc<Mutex<EverythingIpcBridge>>,
    persist_hook: Arc<Mutex<Option<SearchSettingsPersistHook>>>,
    local_scan_started: Arc<AtomicBool>,
}

impl Default for SearchFeatureModule {
    fn default() -> Self {
        Self::new()
    }
}

impl SearchFeatureModule {
    pub fn new() -> Self {
        let user_sid = t3k_system::query_current_process_user_sid().unwrap_or_default();
        let pipe_token = std::env::var("TOOLS3000_SEARCH_PIPE_TOKEN")
            .ok()
            .or_else(|| std::env::var("TOOLS3000_PIPE_TOKEN").ok())
            .unwrap_or_default();
        Self::with_pipe_identity(user_sid, pipe_token, false)
    }

    /// 使用显式 UserSID / PipeToken / 便携模式构造（确保 EverythingIpcBridge 与 search.query 连接真实 SearchService 管道）。
    pub fn with_pipe_identity(
        client_sid: impl Into<String>,
        pipe_token: impl Into<String>,
        force_portable: bool,
    ) -> Self {
        let pipe_client = Arc::new(SearchPipeClient::new(
            client_sid,
            pipe_token,
            force_portable,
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
            pipe_client: Arc::new(Mutex::new(pipe_client)),
            next_query_id: Arc::new(AtomicU64::new(1)),
            everything_bridge: Arc::new(Mutex::new(EverythingIpcBridge::new())),
            persist_hook: Arc::new(Mutex::new(None)),
            local_scan_started: Arc::new(AtomicBool::new(false)),
        }
    }

    /// 绑定搜索设置持久化回调（供 P1 组合根持久化至 `ConfigStore` `/search/*`）。
    pub fn set_settings_persist_hook(&self, hook: SearchSettingsPersistHook) {
        *self.persist_hook.lock().unwrap_or_else(|e| e.into_inner()) = Some(hook);
    }

    /// 在后台异步离线扫描一次本机开始菜单应用与 Chromium 浏览器书签（绝不阻塞启动，绝不唤醒搜索服务）。
    pub fn spawn_background_local_catalog_scan(&self) {
        trigger_background_local_scan_once(&self.local_scan_started, &self.catalog);
    }

    /// 运行时热更新 `SearchPipeClient` 端点身份（如写入 `pipe_token` / `client_sid`）。
    pub fn configure_pipe_identity(
        &self,
        client_sid: impl Into<String>,
        pipe_token: impl Into<String>,
        force_portable: bool,
    ) {
        let next = Arc::new(SearchPipeClient::new(
            client_sid,
            pipe_token,
            force_portable,
            Arc::new(Win32SearchPipeTransport),
        ));
        *self.pipe_client.lock().unwrap_or_else(|e| e.into_inner()) = next;
    }

    pub fn set_pipe_client(&self, client: Arc<SearchPipeClient>) {
        *self.pipe_client.lock().unwrap_or_else(|e| e.into_inner()) = client;
    }

    pub fn everything_bridge(&self) -> &Arc<Mutex<EverythingIpcBridge>> {
        &self.everything_bridge
    }

    pub fn catalog(&self) -> &Arc<Mutex<SearchCatalog>> {
        &self.catalog
    }

    pub fn folder_worker(&self) -> &Arc<UserFolderIndexWorker> {
        &self.folder_worker
    }

    pub fn pipe_client(&self) -> Arc<SearchPipeClient> {
        Arc::clone(&self.pipe_client.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

fn build_ipc_query_handler(
    pipe_client_slot: Arc<Mutex<Arc<SearchPipeClient>>>,
    next_query_id: Arc<AtomicU64>,
) -> crate::everything_ipc::QueryHandler {
    Arc::new(move |ipc_q: &EverythingIpcQuery| {
        let translated = translate_external_query(ipc_q);
        if translated.query.trim().is_empty() {
            return EverythingIpcQueryReply::default();
        }
        let qid = next_query_id.fetch_add(1, Ordering::AcqRel);
        let max_results = (ipc_q.max_results as usize).clamp(1, 2000);
        let pipe_client = Arc::clone(&pipe_client_slot.lock().unwrap_or_else(|e| e.into_inner()));
        let resp = pipe_client.query_files(
            &translated.query,
            qid,
            max_results,
            false,
            &[],
            true,
            true,
            None,
        );
        let mut items = Vec::with_capacity(resp.items.len());
        let mut total_folders = 0u32;
        let mut total_files = 0u32;
        for hit in resp.items {
            if hit.is_directory {
                total_folders += 1;
            } else {
                total_files += 1;
            }
            let (parent, name) = crate::everything_ipc::split_full_path(&hit.path);
            let file_name = if name.is_empty() { hit.name } else { name };
            items.push(EverythingIpcResultItem {
                file_name,
                path: parent,
                full_path: hit.path,
                is_directory: hit.is_directory,
                file_size: hit.size,
                date_created: 0,
                date_modified: hit.last_write_time,
                date_accessed: 0,
                file_attributes: if hit.is_directory { 0x10 } else { 0x80 },
            });
        }
        EverythingIpcQueryReply {
            total_folders,
            total_files,
            total_items: items.len() as u32,
            items,
        }
    })
}

fn trigger_background_local_scan_once(
    started: &Arc<AtomicBool>,
    catalog: &Arc<Mutex<SearchCatalog>>,
) {
    if started.swap(true, Ordering::AcqRel) {
        return;
    }
    let cat_bg = Arc::clone(catalog);
    let _ = std::thread::Builder::new()
        .name("t3k-search-local-scan".to_string())
        .spawn(move || {
            let (apps, bookmarks) = crate::scanner::scan_local_catalog_snapshot();
            let mut guard = cat_bg.lock().unwrap_or_else(|e| e.into_inner());
            if guard.apps.is_empty() && !apps.is_empty() {
                guard.apps = apps;
            }
            if guard.bookmarks.is_empty() && !bookmarks.is_empty() {
                guard.bookmarks = bookmarks;
            }
        });
}

fn expand_common_env_vars(raw: &str) -> String {
    if !raw.contains('%') {
        return raw.to_string();
    }
    let mut out = raw.to_string();
    for var in [
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "PROGRAMDATA",
        "TEMP",
        "TMP",
        "WINDIR",
        "SYSTEMROOT",
    ] {
        let token = format!("%{var}%");
        let low = out.to_ascii_uppercase();
        if low.contains(&token)
            && let Ok(val) = std::env::var(var)
            && !val.trim().is_empty()
        {
            let mut replaced = String::with_capacity(out.len() + val.len());
            let mut rest = out.as_str();
            while let Some(pos) = rest.to_ascii_uppercase().find(&token) {
                replaced.push_str(&rest[..pos]);
                replaced.push_str(&val);
                rest = &rest[pos + token.len()..];
            }
            replaced.push_str(rest);
            out = replaced;
        }
    }
    out
}

fn query_local_prefix_hits(
    cat: &SearchCatalog,
    parsed: &crate::query_utils::ParsedQuickPrefix,
    raw_query: &str,
    limit: usize,
    cfg: &SearchSettingsSnapshot,
) -> Vec<Value> {
    match parsed.kind {
        QueryPrefixKind::App => search_installed_apps(
            &cat.apps,
            &parsed.clean_query,
            limit,
            true,
            cfg.pinyin_enabled,
        ),
        QueryPrefixKind::Bookmark => search_bookmarks(
            &cat.bookmarks,
            &parsed.clean_query,
            limit,
            Some(&cat.bookmark_filter),
            cfg.pinyin_enabled,
        ),
        QueryPrefixKind::Command => search_system_commands(
            &parsed.clean_query,
            limit,
            true,
            false,
            true,
            cfg.pinyin_enabled,
        ),
        QueryPrefixKind::Setting => search_system_commands(
            &parsed.clean_query,
            limit,
            true,
            true,
            true,
            cfg.pinyin_enabled,
        ),
        _ => cat.query_local_instant(
            if parsed.explicit {
                &parsed.clean_query
            } else {
                raw_query
            },
            limit,
            cfg.pinyin_enabled,
            true,
            &cfg.disabled_result_types,
        ),
    }
}

struct RunningPipeFolderSender {
    pipe: Arc<SearchPipeClient>,
}

impl FolderIndexPipeSender for RunningPipeFolderSender {
    fn send_request(&self, request: &Value) -> Result<Value, String> {
        exchange_running_service_action(&self.pipe, request)
            .ok_or_else(|| "search service not running".to_string())
    }
}

fn scan_directory_records_for_folder_sync(root: &Path, max_records: usize) -> Vec<ExternalFolderRecord> {
    let mut out = Vec::new();
    let mut stack: Vec<(std::path::PathBuf, u64)> = vec![(root.to_path_buf(), 0)];
    let mut next_id: u64 = 1;
    while let Some((dir, parent_id)) = stack.pop() {
        if out.len() >= max_records {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            if out.len() >= max_records {
                break;
            }
            let Ok(ft) = ent.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let is_dir = ft.is_dir();
            let name = ent.file_name().to_string_lossy().to_string();
            if name.is_empty() {
                continue;
            }
            let meta = ent.metadata().ok();
            let size = if is_dir {
                0
            } else {
                meta.as_ref().map(|m| m.len()).unwrap_or(0)
            };
            let id = next_id;
            next_id += 1;
            out.push(ExternalFolderRecord {
                id,
                parent_id,
                file_name: name,
                is_directory: is_dir,
                attributes: if is_dir { 0x10 } else { 0x80 },
                file_size: size,
                creation_time: 0,
                last_write_time: 0,
            });
            if is_dir {
                stack.push((ent.path(), id));
            }
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn apply_settings_update(
    settings_arc: &Arc<Mutex<SearchSettingsSnapshot>>,
    folder_worker: &Arc<UserFolderIndexWorker>,
    catalog: &Arc<Mutex<SearchCatalog>>,
    everything_bridge: &Arc<Mutex<EverythingIpcBridge>>,
    pipe_client_slot: &Arc<Mutex<Arc<SearchPipeClient>>>,
    next_query_id: &Arc<AtomicU64>,
    persist_hook: &Arc<Mutex<Option<SearchSettingsPersistHook>>>,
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
    if let Some(v) = obj
        .get("disabledContentExts")
        .or_else(|| obj.get("contentDisabledExts"))
    {
        cfg.disabled_content_exts = normalize_format_list_json(v);
    }
    if let Some(v) = obj.get("folderFileOrder").and_then(Value::as_str) {
        let low = v.trim().to_ascii_lowercase();
        if matches!(low.as_str(), "folders_first" | "files_first" | "mixed") {
            cfg.folder_file_order = low;
        }
    }
    let mut exclude_drives_updated = false;
    if let Some(arr) = obj.get("indexExcludeDrives").and_then(Value::as_array) {
        cfg.index_exclude_drives = arr
            .iter()
            .filter_map(Value::as_str)
            .map(|s| s.trim().to_ascii_uppercase())
            .filter(|s| !s.is_empty())
            .collect();
        exclude_drives_updated = true;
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
    if obj.contains_key("clientSid") || obj.contains_key("pipeToken") || obj.contains_key("forcePortable") {
        let sid = obj
            .get("clientSid")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| t3k_system::query_current_process_user_sid().unwrap_or_default());
        let token = obj
            .get("pipeToken")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let force_portable = obj
            .get("forcePortable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let next = Arc::new(SearchPipeClient::new(
            sid,
            token,
            force_portable,
            Arc::new(Win32SearchPipeTransport),
        ));
        *pipe_client_slot.lock().unwrap_or_else(|e| e.into_inner()) = next;
    }
    let mut sync_ipc_target: Option<bool> = None;
    if let Some(v) = obj.get("everythingIpcCompat").and_then(Value::as_bool)
        && cfg.everything_ipc_compat != v
    {
        cfg.everything_ipc_compat = v;
        sync_ipc_target = Some(v);
    }
    let cfg_snapshot = cfg.clone();
    drop(cfg);

    if let Some(hook) = persist_hook.lock().unwrap_or_else(|e| e.into_inner()).clone() {
        hook(&cfg_snapshot);
    }

    // 严守 DEMAND_START：仅当搜索服务已在线时热推送排除盘符与内存策略，绝不主动拉起服务
    let pipe_now = Arc::clone(&pipe_client_slot.lock().unwrap_or_else(|e| e.into_inner()));
    if exclude_drives_updated {
        let _ = exchange_running_service_action(
            &pipe_now,
            &json!({
                "action": "updateIndexExcludeDrives",
                "excludeDrives": cfg_snapshot.index_exclude_drives,
            }),
        );
    }
    if obj.contains_key("memoryMode")
        || obj.contains_key("idleTrimMinutes")
        || obj.contains_key("idleStopMinutes")
    {
        let mut policy_req = json!({ "action": "updateMemoryPolicy" });
        if let Some(v) = obj.get("memoryMode") {
            policy_req["memoryMode"] = v.clone();
        }
        if let Some(v) = obj.get("idleTrimMinutes") {
            policy_req["idleTrimMinutes"] = v.clone();
        }
        if let Some(v) = obj.get("idleStopMinutes") {
            policy_req["idleStopMinutes"] = v.clone();
        }
        let _ = exchange_running_service_action(&pipe_now, &policy_req);
    }

    if let Some(enable_ipc) = sync_ipc_target {
        let mut bridge = everything_bridge.lock().unwrap_or_else(|e| e.into_inner());
        if enable_ipc {
            let handler = build_ipc_query_handler(
                Arc::clone(pipe_client_slot),
                Arc::clone(next_query_id),
            );
            let _ = bridge.start(handler, None, None);
        } else {
            bridge.stop();
        }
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
                    query_local_prefix_hits(&cat, &parsed, raw_query, limit, &cfg)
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
                let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                if guard.allow_start_service && pipe_snap.resolve_active_endpoint(20).is_none() {
                    let _ = try_invoke_demand_start_hook();
                }
                let resp = pipe_snap.query_files(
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
            let pipe = Arc::clone(&self.pipe_client);
            let local_scan = Arc::clone(&self.local_scan_started);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_OPEN_VIEWPORT, move |req| {
                let started = std::time::Instant::now();
                trigger_background_local_scan_once(&local_scan, &catalog);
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

                let cfg = settings.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let parsed = parse_quick_prefix(raw_query);
                let vp_opts = resolve_viewport_filter_options(
                    &req.payload,
                    &cfg.disabled_result_types,
                    cfg.max_results,
                );
                let local_only_prefix = matches!(
                    parsed.kind,
                    QueryPrefixKind::App
                        | QueryPrefixKind::Bookmark
                        | QueryPrefixKind::Command
                        | QueryPrefixKind::Setting
                );
                let guard = evaluate_demand_start_guard(
                    SearchLifecycleTrigger::ExplicitUserQuery,
                    raw_query,
                    has_scope,
                    &vp_opts,
                    auto_start && explicit_user,
                );

                if local_only_prefix || (!raw_query.trim().is_empty() && guard.bypass_to_local_only && !has_scope) {
                    let cat = catalog.lock().unwrap_or_else(|e| e.into_inner());
                    let local_hits = query_local_prefix_hits(
                        &cat,
                        &parsed,
                        raw_query,
                        vp_opts.max_results.max(50),
                        &cfg,
                    );
                    let elapsed_ms = started.elapsed().as_millis() as u64;
                    return Ok(json!({
                        "success": true,
                        "available": true,
                        "status": "ready",
                        "sessionId": 0,
                        "sessionMode": "local_offline",
                        "totalMatched": local_hits.len(),
                        "offset": 0,
                        "pinnedResults": [],
                        "results": local_hits,
                        "elapsedMs": elapsed_ms,
                    }));
                }

                // 准备本地融合前置项（应用/系统命令/书签/计算器/置顶精确直达）
                let pinned_local: Vec<Value> = if !raw_query.trim().is_empty()
                    && (should_mix_launcher_in_general_query(raw_query)
                        || crate::catalog::evaluate_instant_math_or_unit(raw_query).is_some())
                {
                    let cat = catalog.lock().unwrap_or_else(|e| e.into_inner());
                    cat.query_local_instant(
                        raw_query,
                        12,
                        cfg.pinyin_enabled,
                        true,
                        &cfg.disabled_result_types,
                    )
                } else {
                    Vec::new()
                };

                let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                let mut svc_req = req.payload.clone();
                if let Some(obj) = svc_req.as_object_mut() {
                    obj.insert("action".to_string(), json!("openViewport"));
                    obj.entry("pinyinEnabled".to_string())
                        .or_insert_with(|| json!(cfg.pinyin_enabled));
                    if !cfg.disabled_content_exts.is_empty() && !obj.contains_key("contentDisabledExts") {
                        obj.insert(
                            "contentDisabledExts".to_string(),
                            json!(cfg.disabled_content_exts),
                        );
                    }
                    if !cfg.custom_excluded_paths.is_empty()
                        || !cfg.custom_excluded_file_patterns.is_empty()
                    {
                        let mut merged_ex: Vec<String> = obj
                            .get("excludes")
                            .and_then(Value::as_array)
                            .map(|a| {
                                a.iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect()
                            })
                            .unwrap_or_default();
                        let mut seen_ex: HashSet<String> =
                            merged_ex.iter().map(|s| s.to_ascii_lowercase()).collect();
                        for p in cfg
                            .custom_excluded_paths
                            .iter()
                            .chain(cfg.custom_excluded_file_patterns.iter())
                        {
                            let expanded = expand_common_env_vars(p);
                            if !expanded.trim().is_empty()
                                && seen_ex.insert(expanded.to_ascii_lowercase())
                            {
                                merged_ex.push(expanded);
                            }
                        }
                        obj.insert("excludes".to_string(), json!(merged_ex));
                    }
                } else {
                    svc_req = json!({
                        "action": "openViewport",
                        "query": raw_query,
                        "pinyinEnabled": cfg.pinyin_enabled,
                    });
                }

                match exchange_service_action_with_demand(
                    &pipe_snap,
                    &svc_req,
                    guard.allow_start_service,
                ) {
                    Ok(mut svc_resp) => {
                        if let Some(obj) = svc_resp.as_object_mut() {
                            obj.entry("success".to_string()).or_insert_with(|| json!(true));
                            obj.entry("available".to_string()).or_insert_with(|| json!(true));
                            obj.entry("status".to_string()).or_insert_with(|| json!("ready"));
                            if !pinned_local.is_empty() {
                                obj.insert("pinnedResults".to_string(), json!(pinned_local));
                            } else {
                                obj.entry("pinnedResults".to_string()).or_insert_with(|| json!([]));
                            }
                            obj.entry("results".to_string()).or_insert_with(|| json!([]));
                        }
                        Ok(svc_resp)
                    }
                    Err(err_msg) => {
                        let cat = catalog.lock().unwrap_or_else(|e| e.into_inner());
                        let local_hits = query_local_prefix_hits(
                            &cat,
                            &parsed,
                            raw_query,
                            vp_opts.max_results.max(50),
                            &cfg,
                        );
                        let elapsed_ms = started.elapsed().as_millis() as u64;
                        Ok(json!({
                            "success": true,
                            "available": false,
                            "status": "local_offline",
                            "sessionId": 0,
                            "sessionMode": "local_offline",
                            "totalMatched": local_hits.len(),
                            "offset": 0,
                            "pinnedResults": [],
                            "results": local_hits,
                            "elapsedMs": elapsed_ms,
                            "serviceError": err_msg,
                        }))
                    }
                }
            })?;
        }

        {
            let pipe = Arc::clone(&self.pipe_client);
            router.register_fn(
                SEARCH_MODULE_ID,
                RPC_SEARCH_FETCH_VIEWPORT_PAGE,
                move |req| {
                    let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                    let mut svc_req = req.payload.clone();
                    if let Some(obj) = svc_req.as_object_mut() {
                        obj.insert("action".to_string(), json!("fetchViewportPage"));
                    } else {
                        svc_req = json!({ "action": "fetchViewportPage" });
                    }
                    if let Some(mut resp) = exchange_running_service_action(&pipe_snap, &svc_req) {
                        if let Some(obj) = resp.as_object_mut() {
                            obj.entry("success".to_string()).or_insert_with(|| json!(true));
                            obj.entry("results".to_string()).or_insert_with(|| json!([]));
                        }
                        return Ok(resp);
                    }
                    Ok(json!({ "success": false, "stale": true, "results": [], "hasMore": false }))
                },
            )?;
        }
        {
            let pipe = Arc::clone(&self.pipe_client);
            router.register_fn(
                SEARCH_MODULE_ID,
                RPC_SEARCH_CLOSE_VIEWPORT,
                move |req| {
                    let sid = req.payload.get("sessionId").and_then(Value::as_u64).unwrap_or(0);
                    if sid != 0 {
                        let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                        let _ = exchange_running_service_action(
                            &pipe_snap,
                            &json!({ "action": "closeViewport", "sessionId": sid }),
                        );
                    }
                    Ok(json!({ "success": true }))
                },
            )?;
        }

        // 4. search.getServiceStatus (纯只读探测，绝不拉起服务)
        {
            let pipe = Arc::clone(&self.pipe_client);
            let bridge = Arc::clone(&self.everything_bridge);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_GET_SERVICE_STATUS, move |_req| {
                let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                let running = pipe_snap.is_service_running_now(1);
                let ev_status = bridge
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .status();
                Ok(json!({
                    "running": running,
                    "status": if running { "ready" } else { "stopped" },
                    "everythingIpc": ev_status,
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
            let br = Arc::clone(&self.everything_bridge);
            let pipe = Arc::clone(&self.pipe_client);
            let qid = Arc::clone(&self.next_query_id);
            let persist = Arc::clone(&self.persist_hook);
            router.register_fn(SEARCH_MODULE_ID, method, move |req| {
                Ok(apply_settings_update(
                    &settings,
                    &fw,
                    &cat,
                    &br,
                    &pipe,
                    &qid,
                    &persist,
                    &req.payload,
                ))
            })?;
        }

        // 6. search.recordRun / recordSearch / history CRUD
        {
            let cat = Arc::clone(&self.catalog);
            let pipe = Arc::clone(&self.pipe_client);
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
                    let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                    let _ = exchange_running_service_action(
                        &pipe_snap,
                        &json!({ "action": "recordRun", "path": key }),
                    );
                }
                Ok(json!({ "success": true }))
            })?;
        }
        {
            let history = Arc::clone(&self.history);
            let pipe = Arc::clone(&self.pipe_client);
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
                    let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                    let _ = exchange_running_service_action(
                        &pipe_snap,
                        &json!({ "action": "recordSearch", "query": q }),
                    );
                }
                Ok(json!({ "success": true }))
            })?;
        }
        {
            let history = Arc::clone(&self.history);
            let pipe = Arc::clone(&self.pipe_client);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_GET_SEARCH_HISTORY, move |req| {
                let limit = req
                    .payload
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(50)
                    .clamp(1, 200);
                let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                if let Some(mut resp) = exchange_running_service_action(
                    &pipe_snap,
                    &json!({ "action": "getSearchHistory", "limit": limit }),
                ) && resp.get("history").and_then(Value::as_array).is_some()
                {
                    if let Some(obj) = resp.as_object_mut() {
                        obj.entry("success".to_string()).or_insert_with(|| json!(true));
                    }
                    return Ok(resp);
                }
                let guard = history.lock().unwrap_or_else(|e| e.into_inner());
                let items: Vec<Value> = guard
                    .iter()
                    .take(limit as usize)
                    .map(|q| {
                        json!({
                            "search": q,
                            "searchCount": 1,
                            "lastSearchDate": 0,
                        })
                    })
                    .collect();
                Ok(json!({ "success": true, "history": items }))
            })?;
        }
        {
            let history = Arc::clone(&self.history);
            let pipe = Arc::clone(&self.pipe_client);
            router.register_fn(
                SEARCH_MODULE_ID,
                RPC_SEARCH_REMOVE_SEARCH_HISTORY,
                move |req| {
                    if let Some(q) = req
                        .payload
                        .as_str()
                        .or_else(|| req.payload.get("query").and_then(Value::as_str))
                        .or_else(|| req.payload.get("search").and_then(Value::as_str))
                    {
                        let mut guard = history.lock().unwrap_or_else(|e| e.into_inner());
                        guard.retain(|item| !item.eq_ignore_ascii_case(q));
                        let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                        let _ = exchange_running_service_action(
                            &pipe_snap,
                            &json!({ "action": "removeSearchHistory", "query": q }),
                        );
                    }
                    Ok(json!({ "success": true }))
                },
            )?;
        }
        {
            let history = Arc::clone(&self.history);
            let pipe = Arc::clone(&self.pipe_client);
            router.register_fn(
                SEARCH_MODULE_ID,
                RPC_SEARCH_CLEAR_SEARCH_HISTORY,
                move |_req| {
                    history.lock().unwrap_or_else(|e| e.into_inner()).clear();
                    let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                    let _ = exchange_running_service_action(
                        &pipe_snap,
                        &json!({ "action": "clearSearchHistory" }),
                    );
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
            let pipe = Arc::clone(&self.pipe_client);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_SYNC_INDEXED_FOLDER, move |req| {
                let target_id = req
                    .payload
                    .get("id")
                    .or_else(|| req.payload.get("folderId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                if !pipe_snap.is_service_running_now(1) {
                    return Ok(json!({
                        "success": true,
                        "active": fw.is_active(),
                        "serviceRunning": false,
                        "synced": 0,
                        "folders": fw.get_statuses(),
                    }));
                }
                if !fw.is_active() {
                    fw.activate(Arc::new(RunningPipeFolderSender {
                        pipe: Arc::clone(&pipe_snap),
                    }));
                }
                let epoch_sec = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let mut synced = 0usize;
                for cfg in fw.get_configs() {
                    if !cfg.enabled {
                        continue;
                    }
                    if let Some(tid) = target_id
                        && cfg.id != tid
                        && !cfg.path.eq_ignore_ascii_case(tid)
                    {
                        continue;
                    }
                    let recs = scan_directory_records_for_folder_sync(Path::new(&cfg.path), 100_000);
                    if fw
                        .sync_folder_records(&cfg, recs, epoch_sec.max(1), epoch_sec)
                        .is_ok()
                    {
                        synced += 1;
                    }
                }
                Ok(json!({
                    "success": true,
                    "active": fw.is_active(),
                    "serviceRunning": true,
                    "synced": synced,
                    "folders": fw.get_statuses(),
                }))
            })?;
        }
        {
            let settings = Arc::clone(&self.settings);
            let pipe = Arc::clone(&self.pipe_client);
            let persist = Arc::clone(&self.persist_hook);
            router.register_fn(
                SEARCH_MODULE_ID,
                RPC_SEARCH_SET_INDEX_EXCLUDE_DRIVES,
                move |req| {
                    let drives = req
                        .payload
                        .get("drives")
                        .or_else(|| req.payload.get("excludeDrives"))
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
                    let snap = {
                        let mut g = settings.lock().unwrap_or_else(|e| e.into_inner());
                        g.index_exclude_drives = drives.clone();
                        g.clone()
                    };
                    if let Some(hook) = persist.lock().unwrap_or_else(|e| e.into_inner()).clone() {
                        hook(&snap);
                    }
                    // 仅当搜索服务已在线时热同步排除盘符，严守 DEMAND_START 绝不唤醒服务
                    let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                    let synced = exchange_running_service_action(
                        &pipe_snap,
                        &json!({
                            "action": "updateIndexExcludeDrives",
                            "excludeDrives": drives,
                        }),
                    )
                    .is_some();
                    Ok(json!({ "success": true, "syncedToService": synced }))
                },
            )?;
        }

        // 8. 窗口显隐与取消（绝不触发服务拉起）
        router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_WINDOW_SHOWN, move |_req| {
            Ok(json!({ "success": true, "serviceStarted": false }))
        })?;
        {
            let pipe = Arc::clone(&self.pipe_client);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_WINDOW_HIDDEN, move |_req| {
                let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                let _ = exchange_running_service_action(
                    &pipe_snap,
                    &json!({ "action": "closeViewport", "sessionId": 0 }),
                );
                Ok(json!({ "success": true }))
            })?;
        }
        {
            let pipe = Arc::clone(&self.pipe_client);
            router.register_fn(SEARCH_MODULE_ID, RPC_SEARCH_CANCEL, move |_req| {
                let pipe_snap = Arc::clone(&pipe.lock().unwrap_or_else(|e| e.into_inner()));
                let _ = exchange_running_service_action(&pipe_snap, &json!({ "action": "cancel" }));
                Ok(json!({ "success": true }))
            })?;
        }

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("按需激活搜索宿主模块 (t3k-search, DEMAND_START)");
        Ok(())
    }

    fn on_deactivate(&self) -> Result<(), String> {
        self.everything_bridge
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stop();
        self.folder_worker.shutdown();
        t3k_info!("停用搜索宿主模块 (t3k-search)");
        Ok(())
    }
}
