//! 按应用/按文件类型记忆最近路径、收藏夹、排除名单与抗重解析点原子持久化引擎。
//!
//! 严格对照原 C++ `src/dialog/PathMemoryManager.{h,cpp}`：
//! - 新装默认 `direct_type_in_dialog = false`、`direct_type_in_explorer = false`；
//! - 全部磁盘持久化经 `t3k_system::fs_atomic::atomic_write_str` 落盘；
//! - 全部路径探测经 `t3k_system::safe_path::probe_path_safe` 执行（杜绝云占位水化与 SMB 假死）。

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_hooks::HotkeyDef;
use t3k_system::fs_atomic::atomic_write_str;
use t3k_system::safe_path::{SafeProbeOptions, probe_path_safe};

use crate::constants::{
    DEFAULT_INLINE_SEARCH_HOTKEY, DEFAULT_QUICK_JUMP_HOTKEY, DEFAULT_RIBBON_POSITION,
    DIALOG_SAFE_PROBE_TIMEOUT_MS, MAX_RECENT_PATHS,
};

/// 单个应用的路径记忆与固定母工作区记录。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppMemoryItem {
    pub process_name: String,
    #[serde(alias = "path")]
    pub last_path: String,
    #[serde(default)]
    pub fixed_workspace: String,
    #[serde(default)]
    pub is_fixed: bool,
    #[serde(default, alias = "timestamp")]
    pub last_used_timestamp: u64,
}

/// 对话框增强模块完整配置与持久化状态。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DialogConfigSnapshot {
    pub enabled: bool,
    pub per_app_memory: bool,
    pub quick_switch: bool,
    pub auto_switch: bool,
    pub ribbon_enabled: bool,
    pub inline_search_enabled: bool,
    /// 新装默认严格为 `false`，仅用户显式启用后接管列表区直接键入。
    pub direct_type_in_dialog: bool,
    /// 新装默认严格为 `false`。
    pub direct_type_in_explorer: bool,
    pub include_system_recent: bool,
    pub ribbon_position: String,
    pub quick_jump_hotkey: String,
    pub inline_search_hotkey: String,
    pub context_menu_add_favorite: bool,
}

impl Default for DialogConfigSnapshot {
    fn default() -> Self {
        Self {
            enabled: true,
            per_app_memory: true,
            quick_switch: true,
            auto_switch: true,
            ribbon_enabled: true,
            inline_search_enabled: true,
            direct_type_in_dialog: false,
            direct_type_in_explorer: false,
            include_system_recent: true,
            ribbon_position: DEFAULT_RIBBON_POSITION.to_string(),
            quick_jump_hotkey: DEFAULT_QUICK_JUMP_HOTKEY.to_string(),
            inline_search_hotkey: DEFAULT_INLINE_SEARCH_HOTKEY.to_string(),
            context_menu_add_favorite: false,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct PathMemoryState {
    config: DialogConfigSnapshot,
    app_memories: HashMap<String, AppMemoryItem>,
    file_type_memories: HashMap<String, String>,
    recent_paths: Vec<String>,
    favorites: Vec<String>,
    blacklist: Vec<String>,
}

/// 规整丝带停靠位置（非法值安全回退 `"top-right"`）。
pub fn sanitize_ribbon_position(pos: &str) -> String {
    match pos {
        "top-right" | "top-center" | "bottom-right" | "bottom-center" | "top" | "bottom" => {
            pos.to_string()
        }
        _ => DEFAULT_RIBBON_POSITION.to_string(),
    }
}

/// 规整对话框作用域热键字符串（空串表示禁用；非法或不安全热键回退 `fallback`）。
pub fn sanitize_hotkey_string(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    match HotkeyDef::from_str_def(trimmed) {
        Some(def) if def.is_permitted_by_policy(false) => def.to_display_string(),
        _ => fallback.to_string(),
    }
}

/// 进程名规范化键（去除父路径并转小写）。
pub fn canonical_process_key(process_name: &str) -> String {
    let base = process_name
        .rsplit_once(['\\', '/'])
        .map_or(process_name, |(_, f)| f);
    base.trim().to_ascii_lowercase()
}

/// 文件扩展名规范化键（去前导点、去空白、转小写）。
pub fn canonical_file_type_key(ext: &str) -> String {
    ext.trim().trim_start_matches('.').to_ascii_lowercase()
}

/// 路径去引号、统一反斜杠与词法规整（无磁盘 I/O）。
pub fn normalize_path_utf8(raw: &str) -> String {
    let mut s = raw.trim();
    while s.len() >= 2
        && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
    {
        s = &s[1..s.len() - 1];
    }
    let s = s.trim();
    if s.is_empty() {
        return String::new();
    }
    let mut norm = s.replace('/', "\\");
    // 折叠中间多余反斜杠（保留开头 UNC `\\`）
    let is_unc = norm.starts_with(r"\\");
    let body = if is_unc { &norm[2..] } else { norm.as_str() };
    let mut collapsed = String::with_capacity(norm.len());
    if is_unc {
        collapsed.push_str(r"\\");
    }
    let mut prev_slash = false;
    for ch in body.chars() {
        if ch == '\\' {
            if !prev_slash {
                collapsed.push('\\');
                prev_slash = true;
            }
        } else {
            collapsed.push(ch);
            prev_slash = false;
        }
    }
    norm = collapsed;
    while norm.len() > 3 && norm.ends_with('\\') {
        norm.pop();
    }
    let bytes = norm.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        norm.push('\\');
    }
    norm
}

fn eq_ignore_case_path(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn push_recent_path(recent_paths: &mut Vec<String>, folder_path: String) {
    recent_paths.retain(|item| !eq_ignore_case_path(item, &folder_path));
    recent_paths.insert(0, folder_path);
    if recent_paths.len() > MAX_RECENT_PATHS {
        recent_paths.truncate(MAX_RECENT_PATHS);
    }
}

fn is_existing_directory_safe(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let opts = SafeProbeOptions {
        timeout_ms: DIALOG_SAFE_PROBE_TIMEOUT_MS,
        block_cloud_placeholder: false,
        allow_elevated_mapped_drive_fallback: true,
        ..SafeProbeOptions::default()
    };
    probe_path_safe(Path::new(path), &opts).is_accessible_directory()
}

/// 将文件/文件夹选择结果统一转换为后续对话框应进入的目录（100% 走 `t3k_system::safe_path`）。
pub fn directory_for_selection(selected_path: &str, current_folder: &str) -> String {
    let norm_current = normalize_path_utf8(current_folder);
    if selected_path.trim().is_empty() {
        if !norm_current.is_empty() && is_existing_directory_safe(&norm_current) {
            return norm_current;
        }
        return String::new();
    }

    let raw_selected = normalize_path_utf8(selected_path);
    if raw_selected.is_empty() {
        return String::new();
    }
    let selected_path_buf = Path::new(&raw_selected);
    let resolved = if selected_path_buf.is_relative() {
        if norm_current.is_empty() {
            return String::new();
        }
        let joined = Path::new(&norm_current).join(selected_path_buf);
        normalize_path_utf8(&joined.to_string_lossy())
    } else {
        raw_selected
    };

    let opts = SafeProbeOptions {
        timeout_ms: DIALOG_SAFE_PROBE_TIMEOUT_MS,
        block_cloud_placeholder: false,
        allow_elevated_mapped_drive_fallback: true,
        ..SafeProbeOptions::default()
    };
    let probe = probe_path_safe(Path::new(&resolved), &opts);
    if probe.is_ok() {
        if probe.is_directory {
            let parent = Path::new(&resolved)
                .parent()
                .map(|p| normalize_path_utf8(&p.to_string_lossy()))
                .unwrap_or_default();
            if !norm_current.is_empty() && eq_ignore_case_path(&parent, &norm_current) {
                return norm_current;
            }
            return resolved;
        }
        return Path::new(&resolved)
            .parent()
            .map(|p| normalize_path_utf8(&p.to_string_lossy()))
            .unwrap_or_default();
    }

    // 保存对话框尚未创建目标文件时，若父目录真实存在则记住父目录
    if let Some(parent) = Path::new(&resolved).parent() {
        let parent_str = normalize_path_utf8(&parent.to_string_lossy());
        if !parent_str.is_empty() && is_existing_directory_safe(&parent_str) {
            return parent_str;
        }
    }
    if !norm_current.is_empty() && is_existing_directory_safe(&norm_current) {
        return norm_current;
    }
    String::new()
}

fn current_unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 对话框路径记忆变更持久化回调签名（持锁外触发，供宿主 `ConfigStore` 双向同步）。
pub type DialogPersistHookFn = Arc<dyn Fn(&Value) + Send + Sync>;
type WeakDialogPersistHookFn = Weak<dyn Fn(&Value) + Send + Sync>;

static STORAGE_PATH_HOOKS: OnceLock<Mutex<HashMap<PathBuf, WeakDialogPersistHookFn>>> =
    OnceLock::new();

fn storage_path_hooks() -> &'static Mutex<HashMap<PathBuf, WeakDialogPersistHookFn>> {
    STORAGE_PATH_HOOKS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn canonicalize_storage_key(p: &Path) -> PathBuf {
    let parent_canon = p
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .map(|d| std::fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf()));
    match (parent_canon, p.file_name()) {
        (Some(dir), Some(name)) => dir.join(name),
        _ => std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()),
    }
}

thread_local! {
    static LAST_IN_MEMORY_PERSIST_SLOT: std::cell::RefCell<Option<Weak<Mutex<Option<DialogPersistHookFn>>>>> =
        const { std::cell::RefCell::new(None) };
}

/// 按磁盘持久化路径绑定弱引用同步钩子（宿主退出自动失效无内存泄漏）；
/// 若当前线程刚初始化无盘 `PathMemoryManager`（如 `probe_mode`），同步挂载到其线程局部槽位。
pub fn register_persist_hook_for_storage_path(path: &Path, hook: &DialogPersistHookFn) {
    let key = canonicalize_storage_key(path);
    let mut map = storage_path_hooks()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    map.retain(|_, v| v.strong_count() > 0);
    map.insert(key, Arc::downgrade(hook));
    drop(map);

    LAST_IN_MEMORY_PERSIST_SLOT.with(|cell| {
        if let Some(weak_slot) = cell.borrow().as_ref()
            && let Some(slot) = weak_slot.upgrade()
        {
            *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(hook));
        }
    });
}

/// 线程安全对话框路径记忆、收藏夹与黑名单管理器。
pub struct PathMemoryManager {
    state: Mutex<PathMemoryState>,
    storage_path: Mutex<Option<PathBuf>>,
    persist_hook: Arc<Mutex<Option<DialogPersistHookFn>>>,
}

impl Default for PathMemoryManager {
    fn default() -> Self {
        Self::new()
    }
}

impl PathMemoryManager {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(PathMemoryState::default()),
            storage_path: Mutex::new(None),
            persist_hook: Arc::new(Mutex::new(None)),
        }
    }

    /// 将无磁盘路径实例的持久化槽位发布给当前线程同根后续注册器（仅供同线程组合根挂载）。
    pub fn publish_in_memory_hook_slot_for_current_thread(&self) {
        if self
            .storage_path
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_none()
        {
            let weak = Arc::downgrade(&self.persist_hook);
            LAST_IN_MEMORY_PERSIST_SLOT.with(|cell| {
                *cell.borrow_mut() = Some(weak);
            });
        }
    }

    /// 绑定原子持久化磁盘路径并尝试加载既有数据。
    pub fn with_storage_path(path: PathBuf) -> Self {
        let mgr = Self::new();
        {
            let mut slot = mgr.storage_path.lock().unwrap_or_else(|e| e.into_inner());
            *slot = Some(path);
        }
        let _ = mgr.load_from_disk();
        mgr
    }

    pub fn set_storage_path(&self, path: Option<PathBuf>) {
        let mut slot = self.storage_path.lock().unwrap_or_else(|e| e.into_inner());
        *slot = path;
    }

    pub fn set_persist_hook(&self, hook: Option<DialogPersistHookFn>) {
        *self
            .persist_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = hook;
    }

    fn notify_persist_hook(&self) {
        let direct = self
            .persist_hook
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let path_hook = if direct.is_none() {
            let path_opt = self
                .storage_path
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            path_opt.and_then(|p| {
                let key = canonicalize_storage_key(&p);
                let mut map = storage_path_hooks()
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let upgraded = map.get(&key).and_then(Weak::upgrade);
                if upgraded.is_none() {
                    map.remove(&key);
                }
                upgraded
            })
        } else {
            None
        };
        if let Some(cb) = direct.or(path_hook) {
            let snap = self.export_json();
            cb(&snap);
        }
    }

    pub fn config_snapshot(&self) -> DialogConfigSnapshot {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.config.clone()
    }

    /// 更新配置快照并在绑定持久化路径时原子刷盘。
    pub fn update_config_snapshot<F>(&self, mutator: F) -> DialogConfigSnapshot
    where
        F: FnOnce(&mut DialogConfigSnapshot),
    {
        let snapshot = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            mutator(&mut guard.config);
            guard.config.ribbon_position =
                sanitize_ribbon_position(&guard.config.ribbon_position);
            guard.config.clone()
        };
        let _ = self.save_to_disk();
        self.notify_persist_hook();
        snapshot
    }

    pub fn record_app_path(&self, process_name: &str, folder_path: &str) {
        if process_name.trim().is_empty() || folder_path.trim().is_empty() {
            return;
        }
        if self.is_process_blacklisted(process_name) {
            return;
        }
        let key = canonical_process_key(process_name);
        let norm_folder = normalize_path_utf8(folder_path);
        if key.is_empty() || norm_folder.is_empty() {
            return;
        }
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let now = current_unix_seconds();
            let entry = guard.app_memories.entry(key).or_default();
            entry.process_name = process_name.to_string();
            entry.last_path = norm_folder.clone();
            entry.last_used_timestamp = now;
            push_recent_path(&mut guard.recent_paths, norm_folder);
        }
        let _ = self.save_to_disk();
        self.notify_persist_hook();
    }

    pub fn record_app_selection(
        &self,
        process_name: &str,
        selected_path: &str,
        current_folder: &str,
    ) {
        let dir = directory_for_selection(selected_path, current_folder);
        if !dir.is_empty() {
            self.record_app_path(process_name, &dir);
            if let Some(ext) = Path::new(selected_path).extension().and_then(|e| e.to_str()) {
                self.record_file_type_path(ext, &dir);
            }
        }
    }

    /// 按文件扩展名记忆最近使用目录。
    pub fn record_file_type_path(&self, ext: &str, folder_path: &str) {
        let key = canonical_file_type_key(ext);
        let norm = normalize_path_utf8(folder_path);
        if key.is_empty() || norm.is_empty() {
            return;
        }
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.file_type_memories.insert(key, norm);
        }
        let _ = self.save_to_disk();
    }

    pub fn get_file_type_path(&self, ext: &str) -> Option<String> {
        let key = canonical_file_type_key(ext);
        if key.is_empty() {
            return None;
        }
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.file_type_memories.get(&key).cloned()
    }

    pub fn get_app_path(&self, process_name: &str) -> Option<String> {
        let key = canonical_process_key(process_name);
        if key.is_empty() {
            return None;
        }
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .app_memories
            .get(&key)
            .map(|item| item.last_path.clone())
            .filter(|p| !p.is_empty())
    }

    pub fn get_effective_app_path(&self, process_name: &str) -> Option<String> {
        let key = canonical_process_key(process_name);
        if key.is_empty() {
            return None;
        }
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.app_memories.get(&key).and_then(|item| {
            if item.is_fixed && !item.fixed_workspace.is_empty() {
                Some(item.fixed_workspace.clone())
            } else if !item.last_path.is_empty() {
                Some(item.last_path.clone())
            } else {
                None
            }
        })
    }

    pub fn set_app_fixed_workspace(
        &self,
        process_name: &str,
        workspace_path: &str,
        is_fixed: bool,
    ) {
        let key = canonical_process_key(process_name);
        if key.is_empty() {
            return;
        }
        let norm = normalize_path_utf8(workspace_path);
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let entry = guard.app_memories.entry(key).or_default();
            entry.process_name = process_name.to_string();
            entry.fixed_workspace = norm.clone();
            entry.is_fixed = is_fixed;
            if entry.last_path.is_empty() {
                entry.last_path = norm;
            }
        }
        let _ = self.save_to_disk();
        self.notify_persist_hook();
    }

    pub fn remove_app_memory(&self, process_name: &str) {
        let key = canonical_process_key(process_name);
        if key.is_empty() {
            return;
        }
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.app_memories.remove(&key);
        }
        let _ = self.save_to_disk();
        self.notify_persist_hook();
    }

    pub fn clear_app_memories(&self) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.app_memories.clear();
        }
        let _ = self.save_to_disk();
        self.notify_persist_hook();
    }

    pub fn get_all_app_memories(&self) -> Vec<AppMemoryItem> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut list: Vec<AppMemoryItem> = guard.app_memories.values().cloned().collect();
        list.sort_by(|a, b| {
            b.last_used_timestamp
                .cmp(&a.last_used_timestamp)
                .then_with(|| a.process_name.cmp(&b.process_name))
        });
        list
    }

    pub fn record_recent_path(&self, folder_path: &str) {
        let norm = normalize_path_utf8(folder_path);
        if norm.is_empty() {
            return;
        }
        let changed = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if guard
                .recent_paths
                .first()
                .is_some_and(|first| eq_ignore_case_path(first, &norm))
            {
                false
            } else {
                push_recent_path(&mut guard.recent_paths, norm);
                true
            }
        };
        if changed {
            let _ = self.save_to_disk();
        }
    }

    pub fn get_recent_paths(&self, max_count: usize) -> Vec<String> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.recent_paths.iter().take(max_count).cloned().collect()
    }

    pub fn clear_recent_paths(&self) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.recent_paths.clear();
        }
        let _ = self.save_to_disk();
        self.notify_persist_hook();
    }

    pub fn get_favorites(&self) -> Vec<String> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.favorites.clone()
    }

    pub fn set_favorites(&self, favorites: Vec<String>) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.favorites = favorites;
        }
        let _ = self.save_to_disk();
        self.notify_persist_hook();
    }

    pub fn add_favorite(&self, folder_path: &str) {
        let norm = normalize_path_utf8(folder_path);
        if norm.is_empty() {
            return;
        }
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if !guard
                .favorites
                .iter()
                .any(|existing| eq_ignore_case_path(existing, &norm))
            {
                guard.favorites.push(norm);
            }
        }
        let _ = self.save_to_disk();
        self.notify_persist_hook();
    }

    pub fn remove_favorite(&self, folder_path: &str) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .favorites
                .retain(|existing| !eq_ignore_case_path(existing, folder_path));
        }
        let _ = self.save_to_disk();
        self.notify_persist_hook();
    }

    pub fn is_process_blacklisted(&self, process_name: &str) -> bool {
        if process_name.trim().is_empty() {
            return false;
        }
        let target = canonical_process_key(process_name);
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .blacklist
            .iter()
            .any(|item| canonical_process_key(item) == target)
    }

    pub fn get_blacklist(&self) -> Vec<String> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.blacklist.clone()
    }

    pub fn set_blacklist(&self, blacklist: Vec<String>) {
        {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.blacklist = blacklist;
        }
        let _ = self.save_to_disk();
        self.notify_persist_hook();
    }

    /// 导出完整 `/dialog` 持久化 JSON 对象（与原 C++ `PathMemoryManager::saveConfig` 契约对齐）。
    pub fn export_json(&self) -> Value {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut mem_obj = serde_json::Map::new();
        for (key, item) in &guard.app_memories {
            mem_obj.insert(
                key.clone(),
                json!({
                    "processName": item.process_name,
                    "path": item.last_path,
                    "fixedWorkspace": item.fixed_workspace,
                    "isFixed": item.is_fixed,
                    "timestamp": item.last_used_timestamp,
                }),
            );
        }
        json!({
            "enabled": guard.config.enabled,
            "perAppMemory": guard.config.per_app_memory,
            "quickSwitch": guard.config.quick_switch,
            "autoSwitch": guard.config.auto_switch,
            "ribbonEnabled": guard.config.ribbon_enabled,
            "inlineSearchEnabled": guard.config.inline_search_enabled,
            "enableInlineSearch": guard.config.inline_search_enabled,
            "directTypeInDialog": guard.config.direct_type_in_dialog,
            "directTypeInExplorer": guard.config.direct_type_in_explorer,
            "includeSystemRecent": guard.config.include_system_recent,
            "ribbonPosition": guard.config.ribbon_position,
            "quickJumpHotkey": guard.config.quick_jump_hotkey,
            "inlineSearchHotkey": guard.config.inline_search_hotkey,
            "contextMenuAddFavorite": guard.config.context_menu_add_favorite,
            "favorites": guard.favorites,
            "recentPaths": guard.recent_paths,
            "blacklist": guard.blacklist,
            "appMemories": Value::Object(mem_obj),
            "fileTypeMemories": guard.file_type_memories,
        })
    }

    /// 从 `/dialog` JSON 对象导入并规整状态。
    pub fn import_json(&self, val: &Value) {
        let Some(obj) = val.as_object() else {
            return;
        };
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
            guard.config.enabled = v;
        }
        if let Some(v) = obj.get("perAppMemory").and_then(Value::as_bool) {
            guard.config.per_app_memory = v;
        }
        if let Some(v) = obj.get("quickSwitch").and_then(Value::as_bool) {
            guard.config.quick_switch = v;
        }
        if let Some(v) = obj.get("autoSwitch").and_then(Value::as_bool) {
            guard.config.auto_switch = v;
        }
        if let Some(v) = obj.get("ribbonEnabled").and_then(Value::as_bool) {
            guard.config.ribbon_enabled = v;
        }
        if let Some(v) = obj
            .get("enableInlineSearch")
            .or_else(|| obj.get("inlineSearchEnabled"))
            .and_then(Value::as_bool)
        {
            guard.config.inline_search_enabled = v;
        }
        if let Some(v) = obj.get("directTypeInDialog").and_then(Value::as_bool) {
            guard.config.direct_type_in_dialog = v;
        }
        if let Some(v) = obj.get("directTypeInExplorer").and_then(Value::as_bool) {
            guard.config.direct_type_in_explorer = v;
        }
        if let Some(v) = obj.get("includeSystemRecent").and_then(Value::as_bool) {
            guard.config.include_system_recent = v;
        }
        if let Some(v) = obj.get("ribbonPosition").and_then(Value::as_str) {
            guard.config.ribbon_position = sanitize_ribbon_position(v);
        }
        if let Some(v) = obj.get("quickJumpHotkey").and_then(Value::as_str) {
            guard.config.quick_jump_hotkey =
                sanitize_hotkey_string(v, DEFAULT_QUICK_JUMP_HOTKEY);
        }
        if let Some(v) = obj.get("inlineSearchHotkey").and_then(Value::as_str) {
            guard.config.inline_search_hotkey =
                sanitize_hotkey_string(v, DEFAULT_INLINE_SEARCH_HOTKEY);
        }
        if let Some(v) = obj.get("contextMenuAddFavorite").and_then(Value::as_bool) {
            guard.config.context_menu_add_favorite = v;
        }
        if let Some(arr) = obj.get("favorites").and_then(Value::as_array) {
            guard.favorites = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
        }
        if let Some(arr) = obj.get("recentPaths").and_then(Value::as_array) {
            guard.recent_paths = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .take(MAX_RECENT_PATHS)
                .collect();
        }
        if let Some(arr) = obj.get("blacklist").and_then(Value::as_array) {
            guard.blacklist = arr
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect();
        }
        if let Some(mems) = obj.get("appMemories").and_then(Value::as_object) {
            guard.app_memories.clear();
            for (proc_key, item) in mems {
                let Some(item_obj) = item.as_object() else {
                    continue;
                };
                let key = canonical_process_key(proc_key);
                if key.is_empty() {
                    continue;
                }
                let mem = AppMemoryItem {
                    process_name: item_obj
                        .get("processName")
                        .and_then(Value::as_str)
                        .unwrap_or(proc_key)
                        .to_string(),
                    last_path: item_obj
                        .get("path")
                        .or_else(|| item_obj.get("lastPath"))
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    fixed_workspace: item_obj
                        .get("fixedWorkspace")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    is_fixed: item_obj
                        .get("isFixed")
                        .and_then(Value::as_bool)
                        .unwrap_or(false),
                    last_used_timestamp: item_obj
                        .get("timestamp")
                        .or_else(|| item_obj.get("lastUsedTimestamp"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                };
                if !mem.last_path.is_empty() || !mem.fixed_workspace.is_empty() {
                    guard.app_memories.insert(key, mem);
                }
            }
        }
        if let Some(ft) = obj.get("fileTypeMemories").and_then(Value::as_object) {
            guard.file_type_memories.clear();
            for (ext, p) in ft {
                if let Some(path_str) = p.as_str() {
                    let key = canonical_file_type_key(ext);
                    let norm = normalize_path_utf8(path_str);
                    if !key.is_empty() && !norm.is_empty() {
                        guard.file_type_memories.insert(key, norm);
                    }
                }
            }
        }
    }

    /// 经 `t3k_system::fs_atomic::atomic_write_str` 原子持久化至磁盘（防重解析点/半写损坏）。
    pub fn save_to_disk(&self) -> io::Result<()> {
        let path = {
            let slot = self.storage_path.lock().unwrap_or_else(|e| e.into_inner());
            slot.clone()
        };
        let Some(target) = path else {
            return Ok(());
        };
        let payload = serde_json::to_string_pretty(&self.export_json())
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        atomic_write_str(&target, &payload)
    }

    /// 从磁盘加载持久化数据。
    pub fn load_from_disk(&self) -> io::Result<bool> {
        let path = {
            let slot = self.storage_path.lock().unwrap_or_else(|e| e.into_inner());
            slot.clone()
        };
        let Some(target) = path else {
            return Ok(false);
        };
        if !target.exists() {
            return Ok(false);
        }
        let raw = std::fs::read_to_string(&target)?;
        let val: Value = serde_json::from_str(&raw)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        self.import_json(&val);
        Ok(true)
    }
}
