//! 多源融合检索目录：已安装应用、浏览器书签、极客系统命令白名单、置顶项、排除规则、
//! 单位/数学实时计算与 Everything 1.4 外部桥接纯策略。
//!
//! 架构红线：
//! - 全部路径存活探测严格经 `t3k_system::safe_path::probe_path_safe`（严禁裸 `GetFileAttributesW`），
//!   彻底防止 OneDrive 云占位水化与 SMB 离线假死；
//! - 系统命令仅允许静态只读白名单 `commandId` 解析执行，零信任拒绝任意命令注入；
//! - 全部离线本地检索 < 1ms 瞬出，严守 `DEMAND_START` 绝不拉起搜索服务。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_system::fs_atomic::{atomic_write_bytes, path_contains_reparse_point};
use t3k_system::safe_path::{SafePathProbeResult, SafeProbeOptions, probe_path_safe};

use crate::constants::{
    DEFAULT_RESULT_TYPE_ORDER, MAX_BOOKMARK_ENTRIES, SEARCH_SAFE_PROBE_TIMEOUT_MS,
};
use crate::matcher::{
    build_initials_acronym, build_pinyin_components, compact_alpha_num_lower,
    extract_boundary_words_lower, score_text_relevance,
};
use crate::query_utils::{
    normalize_disabled_result_types, normalize_result_type_order,
};

/// 依赖倒置安全路径探测接口（生产实现走 `t3k_system::safe_path::probe_path_safe`）。
pub trait SearchSafePathProber: Send + Sync {
    fn probe(&self, path: &str, block_cloud_placeholder: bool) -> SafePathProbeResult;
}

#[derive(Debug, Default)]
pub struct DefaultSearchSafePathProber;

impl SearchSafePathProber for DefaultSearchSafePathProber {
    fn probe(&self, path: &str, block_cloud_placeholder: bool) -> SafePathProbeResult {
        let opts = SafeProbeOptions {
            timeout_ms: SEARCH_SAFE_PROBE_TIMEOUT_MS,
            block_cloud_placeholder,
            allow_elevated_mapped_drive_fallback: true,
            ..SafeProbeOptions::default()
        };
        probe_path_safe(Path::new(path), &opts)
    }
}

// ── 1. 应用索引与 3 档融合排序器 ─────────────────────────────────────────────

/// 3 档融合排序档案。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RankingProfile {
    #[default]
    BalancedFrecency,
    FilesFirst,
    LauncherFirst,
}

impl RankingProfile {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "files_first" | "filesfirst" => Self::FilesFirst,
            "launcher_first" | "launcherfirst" => Self::LauncherFirst,
            _ => Self::BalancedFrecency,
        }
    }

    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::BalancedFrecency => "balanced_frecency",
            Self::FilesFirst => "files_first",
            Self::LauncherFirst => "launcher_first",
        }
    }

    pub fn default_result_type_order(&self) -> Vec<String> {
        let arr: [&str; 7] = match self {
            Self::BalancedFrecency => DEFAULT_RESULT_TYPE_ORDER,
            Self::FilesFirst => [
                "folder", "file", "shortcut", "app", "command", "bookmark", "web",
            ],
            Self::LauncherFirst => [
                "app", "command", "shortcut", "bookmark", "file", "folder", "web",
            ],
        };
        arr.iter().map(|s| (*s).to_string()).collect()
    }
}

/// 单条已安装/便携应用索引项。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledAppEntry {
    pub name: String,
    pub path: String,
    pub source: String,
    pub target_path: String,
    pub aliases_lower: Vec<String>,
    pub name_words_lower: Vec<String>,
    pub acronym_lower: String,
    pub pinyin_full_lower: String,
}

impl InstalledAppEntry {
    /// 构造标准应用索引项并自动派生词边界与拼音特征。
    pub fn build(
        display_name: impl Into<String>,
        utf8_path: impl Into<String>,
        source: impl Into<String>,
        target_path: impl Into<String>,
        extra_aliases: Vec<String>,
    ) -> Self {
        let name = display_name.into();
        let path = utf8_path.into();
        let source = source.into();
        let target_path = target_path.into();
        let name_words_lower = extract_boundary_words_lower(&name);
        let py = build_pinyin_components(&name);
        let acronym_lower = if py.has_hanzi && !py.acronym_lower.is_empty() {
            py.acronym_lower.clone()
        } else {
            build_initials_acronym(&name)
        };
        let mut aliases_lower: Vec<String> = extra_aliases
            .into_iter()
            .map(|a| a.trim().to_ascii_lowercase())
            .filter(|a| !a.is_empty())
            .collect();
        if let Some(stem) = path
            .rsplit_once(['\\', '/'])
            .map(|(_, f)| f)
            .and_then(|f| f.rsplit_once('.').map(|(s, _)| s))
        {
            let low = stem.to_ascii_lowercase();
            if !low.is_empty() && !aliases_lower.contains(&low) {
                aliases_lower.push(low);
            }
        }
        Self {
            name,
            path,
            source,
            target_path,
            aliases_lower,
            name_words_lower,
            acronym_lower,
            pinyin_full_lower: py.full_lower,
        }
    }
}

/// 在应用条目集合中执行词边界 + 拼音 + 别名多维评分检索。
pub fn search_installed_apps(
    entries: &[InstalledAppEntry],
    raw_query: &str,
    limit: usize,
    allow_empty_query: bool,
    pinyin_enabled: bool,
) -> Vec<Value> {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() && !allow_empty_query {
        return Vec::new();
    }
    let q_lower = trimmed.to_lowercase();
    let mut scored: Vec<(i32, &InstalledAppEntry)> = Vec::new();
    for entry in entries {
        if trimmed.is_empty() {
            scored.push((500, entry));
            continue;
        }
        let mut score = score_text_relevance(&entry.name, trimmed, pinyin_enabled);
        for alias in &entry.aliases_lower {
            if alias == &q_lower {
                score = score.max(970);
            } else if alias.starts_with(&q_lower) {
                score = score.max(880);
            } else if alias.contains(&q_lower) {
                score = score.max(760);
            }
        }
        if score > 0 {
            scored.push((score, entry));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored
        .into_iter()
        .take(limit)
        .map(|(score, e)| {
            json!({
                "name": e.name,
                "path": e.path,
                "appSource": e.source,
                "isDirectory": false,
                "resultType": "app",
                "score": score as f64,
                "launcherScore": score,
            })
        })
        .collect()
}

/// 统一 Frecency 频次与近期衰减记录。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrecencyRecord {
    pub run_count: u32,
    pub last_run_epoch_ms: i64,
}

impl FrecencyRecord {
    /// 计算基于运行频次与时间半衰期的 Frecency 分数。
    pub fn compute_score(&self, now_epoch_ms: i64) -> f64 {
        if self.run_count == 0 {
            return 0.0;
        }
        let age_ms = (now_epoch_ms - self.last_run_epoch_ms).max(0) as f64;
        let age_days = age_ms / 86_400_000.0;
        let recency_weight = if age_days <= 1.0 {
            4.0
        } else if age_days <= 7.0 {
            2.5
        } else if age_days <= 30.0 {
            1.5
        } else {
            0.7
        };
        (self.run_count as f64) * 50.0 * recency_weight
    }
}

/// 融合排序选项。
#[derive(Debug, Clone)]
pub struct FusionOptions {
    pub profile: RankingProfile,
    pub max_total_results: usize,
    pub result_type_order: Vec<String>,
    pub disabled_types: HashSet<String>,
}

impl Default for FusionOptions {
    fn default() -> Self {
        Self {
            profile: RankingProfile::BalancedFrecency,
            max_total_results: 100,
            result_type_order: Vec::new(),
            disabled_types: HashSet::new(),
        }
    }
}

pub(crate) fn normalize_target_dedup_key(raw: &str) -> String {
    let mut out = raw.trim().to_ascii_lowercase();
    let is_uri = out.contains("://") || out.starts_with("shell:");
    if !is_uri {
        out = out.replace('/', "\\");
        while out.len() > 3 && out.ends_with('\\') {
            out.pop();
        }
    }
    out
}

/// 多源结果融合与去重引擎（按 `resultTypeOrder` 或 3 档预设排序并屏蔽 `disabledTypes`）。
pub fn fuse_search_results(
    files: &[Value],
    apps: &[Value],
    commands: &[Value],
    bookmarks: &[Value],
    shortcuts: &[Value],
    options: &FusionOptions,
) -> Vec<Value> {
    let order = if options.result_type_order.is_empty() {
        options.profile.default_result_type_order()
    } else {
        normalize_result_type_order(&json!(options.result_type_order))
    };

    let mut folders_bucket = Vec::new();
    let mut files_bucket = Vec::new();
    for item in files {
        let is_dir = item
            .get("isDirectory")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if is_dir {
            folders_bucket.push(item.clone());
        } else {
            files_bucket.push(item.clone());
        }
    }

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for rtype in &order {
        if options.disabled_types.contains(rtype) {
            continue;
        }
        let slice: &[Value] = match rtype.as_str() {
            "app" => apps,
            "command" => commands,
            "shortcut" => shortcuts,
            "folder" => &folders_bucket,
            "file" => &files_bucket,
            "bookmark" => bookmarks,
            _ => &[],
        };
        for item in slice {
            if out.len() >= options.max_total_results {
                return out;
            }
            let key = item
                .get("path")
                .and_then(Value::as_str)
                .map(normalize_target_dedup_key)
                .unwrap_or_default();
            if !key.is_empty() && !seen.insert(key) {
                continue;
            }
            out.push(item.clone());
        }
    }
    out
}

// ── 2. 浏览器书签离线索引 ────────────────────────────────────────────────────

/// 单条浏览器书签记录。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkEntry {
    pub title: String,
    pub url: String,
    pub folder_path: String,
    pub browser_source: String,
    pub title_lower: String,
    pub url_lower: String,
    pub host_lower: String,
    pub folder_lower: String,
}

/// 书签排除过滤配置。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookmarkFilterConfig {
    pub excluded_browsers: Vec<String>,
    pub excluded_folders: Vec<String>,
}

/// 判断 URL 是否为安全 HTTP/HTTPS 网址。
pub fn is_safe_http_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.len() < 10 {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    low.starts_with("http://") || low.starts_with("https://")
}

/// 提取小写主机名（零外部依赖）。
pub fn extract_url_host_lower(url: &str) -> String {
    let trimmed = url.trim();
    let after_scheme = trimmed
        .split_once("://")
        .map_or(trimmed, |(_, rest)| rest);
    let host_port = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default();
    let host = host_port.split(':').next().unwrap_or_default();
    host.to_ascii_lowercase()
}

/// 从 Chromium 系 `Bookmarks` JSON 递归解析书签条目（支持离线单测）。
pub fn parse_chromium_bookmark_json(
    root: &Value,
    browser_source: &str,
    max_entries: usize,
) -> Vec<BookmarkEntry> {
    let mut out = Vec::new();
    let Some(roots) = root.get("roots").and_then(Value::as_object) else {
        return out;
    };
    let cap = max_entries.min(MAX_BOOKMARK_ENTRIES);

    fn walk(
        node: &Value,
        folder_path: &str,
        browser_source: &str,
        cap: usize,
        out: &mut Vec<BookmarkEntry>,
    ) {
        if out.len() >= cap {
            return;
        }
        let Some(obj) = node.as_object() else {
            return;
        };
        let node_type = obj.get("type").and_then(Value::as_str).unwrap_or_default();
        let name = obj
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if node_type == "url" {
            let url = obj
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim();
            if is_safe_http_url(url) {
                let title = if name.is_empty() { url } else { name };
                out.push(BookmarkEntry {
                    title: title.to_string(),
                    url: url.to_string(),
                    folder_path: folder_path.to_string(),
                    browser_source: browser_source.to_string(),
                    title_lower: title.to_lowercase(),
                    url_lower: url.to_lowercase(),
                    host_lower: extract_url_host_lower(url),
                    folder_lower: folder_path.to_lowercase(),
                });
            }
            return;
        }
        if let Some(children) = obj.get("children").and_then(Value::as_array) {
            let next_folder = if name.is_empty() {
                folder_path.to_string()
            } else if folder_path.is_empty() {
                name.to_string()
            } else {
                format!("{folder_path}/{name}")
            };
            for child in children {
                if out.len() >= cap {
                    break;
                }
                walk(child, &next_folder, browser_source, cap, out);
            }
        }
    }

    for (_, branch) in roots {
        walk(branch, "", browser_source, cap, &mut out);
    }
    out
}

fn normalize_bookmark_folder_path_lower(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for seg in raw.split(['/', '\\']) {
        let trimmed = seg.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(&trimmed.to_lowercase());
    }
    out
}

fn bookmark_folder_matches_rule(entry_folder_lower: &str, rule_folder_lower: &str) -> bool {
    if entry_folder_lower.is_empty() || rule_folder_lower.is_empty() {
        return false;
    }
    if entry_folder_lower == rule_folder_lower {
        return true;
    }
    if entry_folder_lower.len() > rule_folder_lower.len()
        && entry_folder_lower.starts_with(rule_folder_lower)
        && entry_folder_lower.as_bytes()[rule_folder_lower.len()] == b'/'
    {
        return true;
    }
    let mut search_from = 0usize;
    while let Some(rel) = entry_folder_lower[search_from..].find(rule_folder_lower) {
        let pos = search_from + rel;
        let left_ok = pos == 0 || entry_folder_lower.as_bytes()[pos - 1] == b'/';
        let end_pos = pos + rule_folder_lower.len();
        let right_ok =
            end_pos == entry_folder_lower.len() || entry_folder_lower.as_bytes()[end_pos] == b'/';
        if left_ok && right_ok {
            return true;
        }
        let step = entry_folder_lower[pos..]
            .chars()
            .next()
            .map_or(1, char::len_utf8);
        search_from = pos + step;
    }
    false
}

/// 判定单条书签是否命中排除规则（支持全浏览器或 `Chrome:工作/归档` 及任意嵌套子目录段边界屏蔽）。
pub fn is_bookmark_excluded(entry: &BookmarkEntry, filter: &BookmarkFilterConfig) -> bool {
    if filter.excluded_browsers.is_empty() && filter.excluded_folders.is_empty() {
        return false;
    }
    if filter
        .excluded_browsers
        .iter()
        .any(|b| b.trim().eq_ignore_ascii_case(&entry.browser_source))
    {
        return true;
    }
    if !filter.excluded_folders.is_empty() && !entry.folder_path.is_empty() {
        let norm_entry_folder = normalize_bookmark_folder_path_lower(&entry.folder_path);
        for rule in &filter.excluded_folders {
            let trimmed = rule.trim();
            if trimmed.is_empty() {
                continue;
            }
            let (target_browser, folder_prefix) = match trimmed.split_once(':') {
                Some((b, f)) if !b.trim().is_empty() && !f.trim().is_empty() => {
                    (Some(b.trim()), f.trim())
                }
                _ => (None, trimmed),
            };
            if let Some(tb) = target_browser
                && !tb.eq_ignore_ascii_case(&entry.browser_source)
            {
                continue;
            }
            let norm_rule = normalize_bookmark_folder_path_lower(folder_prefix);
            if bookmark_folder_matches_rule(&norm_entry_folder, &norm_rule) {
                return true;
            }
        }
    }
    false
}

/// 离线检索书签集合（先按 `BookmarkFilterConfig` 过滤，过滤后再按 `url_lower` 跨浏览器去重，
/// 确保排除 Edge 后 Chrome 同 URL 书签自动接棒呈现）。
pub fn search_bookmarks(
    entries: &[BookmarkEntry],
    raw_query: &str,
    limit: usize,
    filter: Option<&BookmarkFilterConfig>,
    pinyin_enabled: bool,
) -> Vec<Value> {
    search_bookmarks_with_options(entries, raw_query, limit, false, filter, pinyin_enabled)
}

/// 离线检索书签集合（支持显式 `bm:` 空查询浏览全部未排除书签）。
pub fn search_bookmarks_with_options(
    entries: &[BookmarkEntry],
    raw_query: &str,
    limit: usize,
    allow_empty_query: bool,
    filter: Option<&BookmarkFilterConfig>,
    pinyin_enabled: bool,
) -> Vec<Value> {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() && !allow_empty_query {
        return Vec::new();
    }
    let cap = if limit == 0 { 50 } else { limit.min(200) };
    let q_low = trimmed.to_lowercase();
    let mut scored: Vec<(i32, &BookmarkEntry)> = Vec::new();
    for entry in entries {
        if let Some(f) = filter
            && is_bookmark_excluded(entry, f)
        {
            continue;
        }
        if trimmed.is_empty() {
            scored.push((500, entry));
            continue;
        }
        let mut sc = score_text_relevance(&entry.title, trimmed, pinyin_enabled);
        if entry.host_lower.contains(&q_low) {
            sc = sc.max(820);
        } else if entry.url_lower.contains(&q_low) {
            sc = sc.max(700);
        } else if !entry.folder_lower.is_empty() && entry.folder_lower.contains(&q_low) {
            sc = sc.max(550);
        }
        if sc > 0 {
            scored.push((sc, entry));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
    let mut out = Vec::with_capacity(scored.len().min(cap));
    let mut emitted_urls = HashSet::new();
    for (sc, b) in scored {
        if out.len() >= cap {
            break;
        }
        if !b.url_lower.is_empty() && !emitted_urls.insert(b.url_lower.clone()) {
            continue;
        }
        out.push(json!({
            "name": b.title,
            "path": b.url,
            "folderPath": b.folder_path,
            "bookmarkFolder": b.folder_path,
            "browserSource": b.browser_source,
            "isDirectory": false,
            "resultType": "bookmark",
            "score": sc as f64,
        }));
    }
    out
}

// ── 3. 进程内极客系统命令静态只读白名单目录（全量 122 项，位于 system_commands.rs） ──

pub use crate::system_commands::{
    BUILTIN_SYSTEM_COMMANDS, SystemCommandSpec, extract_command_id_from_uri,
    find_system_command_by_id, search_system_commands, should_mix_launcher_in_general_query,
};

pub use crate::catalog_extras::*;

const MAX_FRECENCY_RECORDS: usize = 4_096;
const MAX_FRECENCY_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_FRECENCY_RUN_COUNT: u32 = 1_000_000;

/// 解析默认启动器 Frecency 落盘路径（`<AppDataDir>/launcher_frecency.json`）。
pub fn default_frecency_storage_path() -> Option<PathBuf> {
    for env_key in ["TOOLS3000_DATA_DIR", "TOOLS3000_DATA_ROOT"] {
        if let Ok(raw) = std::env::var(env_key) {
            let trimmed = raw.trim().trim_matches('"');
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed).join("launcher_frecency.json"));
            }
        }
    }
    if let Some(custom) = t3k_system::paths::read_configured_custom_data_dir_from_registry(
        t3k_system::constants::DEFAULT_CUSTOM_DATA_DIR_REG_SUBKEY,
    ) && !custom.as_os_str().is_empty()
        && custom.is_dir()
        && !path_contains_reparse_point(&custom)
    {
        return Some(custom.join("launcher_frecency.json"));
    }
    Some(
        t3k_system::paths::resolve_current_app_data_directory()
            .path
            .join("launcher_frecency.json"),
    )
}

/// 可检索工作区条目（由窗口管理单一事实源实时同步，供全局搜索离线瞬搜并通过 `ws://<id>` 一键拉起）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchableWorkspaceEntry {
    pub id: String,
    pub name: String,
    pub app_count: usize,
    pub app_summary: String,
}

/// 在工作区集合中执行名称 + 拼音 + 应用摘要模糊检索（返回 `ws://<id>` 协议条目）。
pub fn search_workspaces(
    entries: &[SearchableWorkspaceEntry],
    raw_query: &str,
    limit: usize,
    allow_empty_query: bool,
    pinyin_enabled: bool,
) -> Vec<Value> {
    let trimmed = raw_query.trim();
    if trimmed.is_empty() && !allow_empty_query {
        return Vec::new();
    }
    let q_lower = trimmed.to_lowercase();
    let generic_ws = matches!(q_lower.as_str(), "ws" | "workspace" | "workspaces" | "工作区");
    let mut scored: Vec<(i32, &SearchableWorkspaceEntry)> = Vec::new();
    for entry in entries {
        if entry.id.trim().is_empty() || entry.name.trim().is_empty() {
            continue;
        }
        if trimmed.is_empty() {
            scored.push((480, entry));
            continue;
        }
        let mut score = score_text_relevance(&entry.name, trimmed, pinyin_enabled);
        if !entry.app_summary.is_empty() {
            let sub_score = score_text_relevance(&entry.app_summary, trimmed, pinyin_enabled);
            if sub_score > 0 {
                score = score.max((sub_score * 8) / 10);
            }
        }
        if generic_ws {
            score = score.max(820);
        }
        if score > 0 {
            scored.push((score, entry));
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    scored
        .into_iter()
        .take(limit)
        .map(|(score, e)| {
            json!({
                "name": e.name,
                "path": format!("ws://{}", e.id),
                "subtitle": e.app_summary,
                "workspaceId": e.id,
                "appCount": e.app_count,
                "isDirectory": false,
                "resultType": "command",
                "commandCategory": "workspace",
                "score": score as f64,
                "launcherScore": score,
            })
        })
        .collect()
}

/// 多源融合索引目录（进程内离线状态仓，供 `SearchFeatureModule` 统一编排）。
#[derive(Default)]
pub struct SearchCatalog {
    pub apps: Vec<InstalledAppEntry>,
    pub bookmarks: Vec<BookmarkEntry>,
    pub workspaces: Vec<SearchableWorkspaceEntry>,
    pub pinned_items: Value,
    pub frecency: HashMap<String, FrecencyRecord>,
    pub bookmark_filter: BookmarkFilterConfig,
    frecency_path: Option<PathBuf>,
    frecency_loaded: bool,
}

impl SearchCatalog {
    pub fn new() -> Self {
        Self {
            apps: Vec::new(),
            bookmarks: Vec::new(),
            workspaces: Vec::new(),
            pinned_items: Value::Array(Vec::new()),
            frecency: HashMap::new(),
            bookmark_filter: BookmarkFilterConfig::default(),
            frecency_path: None,
            frecency_loaded: false,
        }
    }

    /// 绑定 Frecency 原子持久化文件路径（如 `<data_dir>/launcher_frecency.json`）。
    pub fn set_frecency_storage_path(&mut self, path: PathBuf) {
        if self.frecency_path.as_ref() != Some(&path) {
            self.frecency_path = Some(path);
            self.frecency_loaded = false;
        }
    }

    pub fn frecency_storage_path(&self) -> Option<&Path> {
        self.frecency_path.as_deref()
    }

    fn prune_frecency(&mut self, now_epoch_ms: i64) {
        if self.frecency.len() <= MAX_FRECENCY_RECORDS {
            return;
        }
        let mut items: Vec<(String, FrecencyRecord)> = self.frecency.drain().collect();
        items.sort_by(|a, b| {
            let sa = a.1.compute_score(now_epoch_ms);
            let sb = b.1.compute_score(now_epoch_ms);
            sb.total_cmp(&sa)
                .then_with(|| b.1.last_run_epoch_ms.cmp(&a.1.last_run_epoch_ms))
        });
        items.truncate(MAX_FRECENCY_RECORDS);
        self.frecency = items.into_iter().collect();
    }

    /// 从磁盘安全加载 `launcher_frecency.json`（抗重解析点，损坏时静默容错）。
    pub fn load_frecency_from_disk(&mut self) -> bool {
        let Some(path) = self.frecency_path.clone() else {
            return false;
        };
        self.frecency_loaded = true;
        if path.as_os_str().is_empty() || path_contains_reparse_point(&path) {
            return false;
        }
        let Ok(meta) = std::fs::metadata(&path) else {
            return false;
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_FRECENCY_FILE_BYTES {
            return false;
        }
        let Ok(raw) = std::fs::read_to_string(&path) else {
            return false;
        };
        let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
            return false;
        };
        let Some(entries_obj) = parsed
            .get("entries")
            .and_then(Value::as_object)
            .or_else(|| parsed.as_object())
        else {
            return false;
        };
        let mut loaded_any = false;
        for (raw_k, val) in entries_obj {
            let Some(obj) = val.as_object() else {
                continue;
            };
            let key = normalize_target_dedup_key(raw_k);
            if key.is_empty() {
                continue;
            }
            let run_count = obj
                .get("runCount")
                .and_then(Value::as_u64)
                .unwrap_or(0)
                .min(MAX_FRECENCY_RUN_COUNT as u64) as u32;
            let last_run_epoch_ms = obj
                .get("lastRunEpochMs")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            if run_count > 0 {
                let slot = self.frecency.entry(key).or_default();
                if run_count > slot.run_count {
                    slot.run_count = run_count;
                }
                if last_run_epoch_ms > slot.last_run_epoch_ms {
                    slot.last_run_epoch_ms = last_run_epoch_ms;
                }
                loaded_any = true;
            }
        }
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        self.prune_frecency(now_ms);
        loaded_any
    }

    /// 确保已配置磁盘路径时至少执行过一次惰性加载。
    pub fn ensure_frecency_loaded(&mut self) {
        if !self.frecency_loaded && self.frecency_path.is_some() {
            let _ = self.load_frecency_from_disk();
        }
    }

    /// 原子落盘 Frecency 记录到配置的磁盘路径（抗重解析点 + 临时文件刷盘替换）。
    pub fn save_frecency_to_disk(&self) -> Result<(), String> {
        let Some(path) = self.frecency_path.as_ref() else {
            return Ok(());
        };
        if path.as_os_str().is_empty() {
            return Ok(());
        }
        let mut entries = serde_json::Map::with_capacity(self.frecency.len());
        for (k, rec) in &self.frecency {
            if rec.run_count == 0 {
                continue;
            }
            entries.insert(
                k.clone(),
                json!({
                    "runCount": rec.run_count,
                    "lastRunEpochMs": rec.last_run_epoch_ms,
                }),
            );
        }
        let doc = json!({
            "version": 1,
            "entries": Value::Object(entries),
        });
        let bytes = serde_json::to_vec(&doc).map_err(|e| format!("serialize frecency failed: {e}"))?;
        atomic_write_bytes(path, &bytes, true)
            .map_err(|e| format!("atomic write frecency failed: {e}"))
    }

    pub fn record_run(&mut self, raw_key: &str, now_epoch_ms: i64) {
        let key = normalize_target_dedup_key(raw_key);
        if key.is_empty() {
            return;
        }
        self.ensure_frecency_loaded();
        let rec = self.frecency.entry(key).or_default();
        rec.run_count = rec.run_count.saturating_add(1).min(MAX_FRECENCY_RUN_COUNT);
        rec.last_run_epoch_ms = now_epoch_ms;
        self.prune_frecency(now_epoch_ms);
        let _ = self.save_frecency_to_disk();
    }

    /// 为结果列表注入 `runCount` / `frecencyScore` 频次衰减加成（对齐 `LauncherFrecencyStore::applyToResults`）。
    pub fn apply_frecency_to_results(&self, results: &mut [Value], now_epoch_ms: i64) {
        if self.frecency.is_empty() {
            return;
        }
        for item in results.iter_mut() {
            let Some(obj) = item.as_object_mut() else {
                continue;
            };
            let Some(path) = obj.get("path").and_then(Value::as_str) else {
                continue;
            };
            let key = normalize_target_dedup_key(path);
            let Some(rec) = self.frecency.get(&key) else {
                continue;
            };
            let existing_runs = obj.get("runCount").and_then(Value::as_u64).unwrap_or(0) as u32;
            let existing_score = obj
                .get("frecencyScore")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let computed = rec.compute_score(now_epoch_ms);
            obj.insert(
                "runCount".to_string(),
                Value::from(existing_runs.max(rec.run_count)),
            );
            obj.insert(
                "frecencyScore".to_string(),
                json!(existing_score.max(computed)),
            );
        }
    }

    /// 统计当前已扫描发现的浏览器书签来源及数量（供 `search.getSettings` 展示）。
    pub fn discovered_browsers_summary(&self) -> Vec<(String, usize)> {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for bm in &self.bookmarks {
            if !bm.browser_source.is_empty() {
                *counts.entry(bm.browser_source.clone()).or_insert(0) += 1;
            }
        }
        let mut out: Vec<(String, usize)> = counts.into_iter().collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    /// 进程内瞬时离线多源检索（应用 + 系统命令 + 书签 + 置顶精确直达 + 数学/单位换算，0 服务唤醒）。
    pub fn query_local_instant(
        &self,
        raw_query: &str,
        limit: usize,
        pinyin_enabled: bool,
        prefer_chinese: bool,
        disabled_types: &[String],
    ) -> Vec<Value> {
        let trimmed = raw_query.trim();
        if trimmed.is_empty() {
            return Vec::new();
        }
        let dis_set: HashSet<String> = normalize_disabled_result_types(&json!(disabled_types))
            .into_iter()
            .collect();
        let mut results = Vec::new();
        if let Some(calc) = evaluate_instant_math_or_unit(trimmed) {
            results.push(json!({
                "name": calc.display_value,
                "path": format!("calc://{}", calc.expression),
                "expression": calc.expression,
                "numericValue": calc.numeric_value,
                "unit": calc.unit,
                "isDirectory": false,
                "resultType": "calculator",
                "score": 999_000.0,
            }));
        }

        let apps = if dis_set.contains("app") {
            Vec::new()
        } else {
            search_installed_apps(&self.apps, trimmed, limit, false, pinyin_enabled)
        };
        let cmds = if dis_set.contains("command") {
            Vec::new()
        } else {
            let mut merged_cmds =
                search_system_commands(trimmed, limit, false, false, prefer_chinese, pinyin_enabled);
            if !self.workspaces.is_empty() {
                merged_cmds.extend(search_workspaces(
                    &self.workspaces,
                    trimmed,
                    limit,
                    false,
                    pinyin_enabled,
                ));
            }
            merged_cmds
        };
        let bms = if dis_set.contains("bookmark") {
            Vec::new()
        } else {
            search_bookmarks(
                &self.bookmarks,
                trimmed,
                limit,
                Some(&self.bookmark_filter),
                pinyin_enabled,
            )
        };

        let opts = FusionOptions {
            max_total_results: limit,
            disabled_types: dis_set,
            ..FusionOptions::default()
        };
        let fused = fuse_search_results(&[], &apps, &cmds, &bms, &[], &opts);
        results.extend(fused);

        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        self.apply_frecency_to_results(&mut results, now_ms);

        let exact_pinned = match_pinned_items_for_exact_keyword(&self.pinned_items, trimmed);
        let merged = prepend_pinned_keyword_matches(&exact_pinned, &results);
        merged.into_iter().take(limit).collect()
    }

    pub fn compact_key(text: &str) -> String {
        compact_alpha_num_lower(text)
    }
}
