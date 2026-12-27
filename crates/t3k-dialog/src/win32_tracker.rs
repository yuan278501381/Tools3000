//! Win32 真实文件管理器聚合追踪器、Windows 最近位置读取器与活动目录探测器 (`win32_tracker.rs`)。
//!
//! 严格对照原 C++ `ExplorerTracker.cpp`、`SystemRecentFolders.cpp`、`ActiveFolderDetector.cpp`、
//! `DirectoryOpusHelper.cpp` 与 `ArkeIntegrationClient.cpp`：
//! - 100% 强制经 `SafePathProber` / `t3k_system::safe_path::probe_path_safe` 探测（0 裸 `GetFileAttributesW` / `SHGetFileInfoW`）；
//! - 严格通过注入的 `LnkTargetResolver` 解析 `.lnk` 目标（绝不调用 `IShellLinkW`，不直接依赖 `t3k_system::lnk_parser`）；
//! - `IShellWindows` / `IWebBrowser2` / `IShellBrowser` 精确识别 Win11 多标签活动 Tab；
//! - 覆盖 `FileManagerAdapterRegistry` 全部 16 类文件管理器窗口。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use t3k_logging::t3k_warn;

use crate::constants::{
    ARKE_COPYDATA_TAG, ARKE_COPYDATA_TIMEOUT_MS, ARKE_MAX_REPLY_BYTES, DOPUS_QUERY_TIMEOUT_MS,
    MAX_RECENT_SHORTCUTS_ENUMERATED, MAX_REGISTRY_VALUE_BYTES, MAX_SYSTEM_RECENT_PER_SOURCE,
    RECENT_SHORTCUT_SCAN_FACTOR, SYSTEM_RECENT_CACHE_TTL_MS, TRACKER_MIN_REFRESH_INTERVAL_MS,
    XYPLORER_COPYDATA_TAG, XYPLORER_COPYDATA_TIMEOUT_MS, XYPLORER_MAX_REPLY_BYTES,
};
use crate::file_manager::{
    CoreFileManagerKind, FileManagerAdapterRegistry, to_dialog_file_manager_kind,
};
use crate::policy::{FileManagerKind, extract_directory_from_file_manager_text};
use crate::tracker::{
    ExplorerTracker, LnkTargetResolver, RecentFolderEntry, RecentFolderMenuModel,
    RecentFolderSource, SafePathProber, SystemRecentSnapshot, SystemSafePathProber,
    build_recent_menu_model, folder_key, looks_available_safe, normalize_explorer_folder_path,
    parent_folder, parse_mru_list_ex, split_last_visited_value, valid_id_list_size,
};

/// Arke v1 状态查询快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArkeStateSnapshot {
    pub valid: bool,
    pub matched_target_window: bool,
    pub active_folder_utf8: String,
    pub all_open_folders_utf8: Vec<String>,
    pub active_selection_paths_utf8: Vec<String>,
}

/// Directory Opus 状态快照。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DirectoryOpusSnapshot {
    pub valid: bool,
    pub active_folder: String,
    pub all_open_folders: Vec<String>,
    pub selected_paths: Vec<String>,
}

fn push_unique_ci(out: &mut Vec<String>, val: String) {
    if val.is_empty() {
        return;
    }
    if !out.iter().any(|x| x.eq_ignore_ascii_case(&val)) {
        out.push(val);
    }
}

fn normalize_folder_slash(raw: &str) -> String {
    let mut s = raw.trim().replace('/', "\\");
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn join_dir_and_item(folder: &str, item: &str) -> String {
    if item.is_empty() {
        return String::new();
    }
    let b = item.as_bytes();
    if (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || (b.len() >= 4 && b[0] == b'\\' && b[1] == b'\\')
    {
        return normalize_folder_slash(item);
    }
    if folder.is_empty() {
        return String::new();
    }
    let joined = Path::new(folder).join(item);
    normalize_folder_slash(&joined.to_string_lossy())
}

/// 解析 Arke v1 `state` 响应 JSON（100% 离线可测）。
pub fn parse_arke_state_reply_json(reply_json: &str, target_hwnd: usize) -> ArkeStateSnapshot {
    let mut snap = ArkeStateSnapshot::default();
    let Ok(doc) = serde_json::from_str::<Value>(reply_json) else {
        return snap;
    };
    let Some(obj) = doc.as_object() else {
        return snap;
    };
    if obj.get("v").and_then(Value::as_i64) != Some(1) {
        return snap;
    }
    if obj.get("ok").and_then(Value::as_bool) != Some(true) {
        return snap;
    }
    snap.valid = true;

    let Some(windows) = obj.get("windows").and_then(Value::as_array) else {
        return snap;
    };

    let parse_hex_hwnd = |raw: &str| -> Option<usize> {
        let trimmed = raw
            .trim()
            .strip_prefix("0x")
            .or_else(|| raw.trim().strip_prefix("0X"))?;
        usize::from_str_radix(trimmed, 16).ok()
    };

    let mut chosen: Option<&Value> = None;
    if target_hwnd != 0 {
        for win in windows {
            if let Some(hwnd_str) = win.get("hwnd").and_then(Value::as_str)
                && parse_hex_hwnd(hwnd_str) == Some(target_hwnd)
            {
                chosen = Some(win);
                snap.matched_target_window = true;
                break;
            }
        }
    }
    if chosen.is_none() {
        chosen = windows
            .iter()
            .find(|w| w.get("active").and_then(Value::as_bool) == Some(true))
            .or_else(|| windows.first());
    }

    let extract_pane_folder = |pane: &Value| -> String {
        let raw = pane
            .get("path")
            .or_else(|| pane.get("folder"))
            .or_else(|| pane.get("dir"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        normalize_folder_slash(raw)
    };

    if let Some(win) = chosen
        && let Some(tabs) = win.get("tabs").and_then(Value::as_array)
    {
        let active_tab = tabs
            .iter()
            .find(|t| t.get("active").and_then(Value::as_bool) == Some(true))
            .or_else(|| tabs.first());
        if let Some(tab) = active_tab
            && let Some(panes) = tab.get("panes").and_then(Value::as_array)
        {
            let active_pane = panes
                .iter()
                .find(|p| p.get("active").and_then(Value::as_bool) == Some(true))
                .or_else(|| panes.first());
            if let Some(pane) = active_pane {
                snap.active_folder_utf8 = extract_pane_folder(pane);
                push_unique_ci(
                    &mut snap.all_open_folders_utf8,
                    snap.active_folder_utf8.clone(),
                );
                if let Some(sels) = pane.get("selection").and_then(Value::as_array) {
                    for sel in sels {
                        let raw_item = if let Some(s) = sel.as_str() {
                            s.to_string()
                        } else {
                            sel.get("path")
                                .or_else(|| sel.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or_default()
                                .to_string()
                        };
                        let full = join_dir_and_item(&snap.active_folder_utf8, &raw_item);
                        push_unique_ci(&mut snap.active_selection_paths_utf8, full);
                    }
                }
            }
        }
    }

    let collect_win = |win: &Value, dst: &mut Vec<String>| {
        if let Some(tabs) = win.get("tabs").and_then(Value::as_array) {
            for tab in tabs {
                if let Some(panes) = tab.get("panes").and_then(Value::as_array) {
                    for pane in panes {
                        push_unique_ci(dst, extract_pane_folder(pane));
                    }
                }
            }
        }
    };
    if let Some(cw) = chosen {
        collect_win(cw, &mut snap.all_open_folders_utf8);
    }
    for win in windows {
        if chosen.is_some_and(|cw| std::ptr::eq(cw, win)) {
            continue;
        }
        collect_win(win, &mut snap.all_open_folders_utf8);
    }
    snap
}

/// 解码 Directory Opus `dopusrt.exe /info` XML 字节流（兼容 UTF-16LE / UTF-16BE / UTF-8 BOM）。
pub fn decode_dopus_xml_bytes(raw: &[u8]) -> String {
    if raw.is_empty() {
        return String::new();
    }
    if raw.len() >= 2 && raw[0] == 0xFF && raw[1] == 0xFE {
        let u16_len = (raw.len() - 2) / 2;
        let units: Vec<u16> = (0..u16_len)
            .map(|i| u16::from_le_bytes([raw[2 + i * 2], raw[2 + i * 2 + 1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if raw.len() >= 2 && raw[0] == 0xFE && raw[1] == 0xFF {
        let u16_len = (raw.len() - 2) / 2;
        let units: Vec<u16> = (0..u16_len)
            .map(|i| u16::from_be_bytes([raw[2 + i * 2], raw[2 + i * 2 + 1]]))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    let body = raw.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(raw);
    String::from_utf8_lossy(body).into_owned()
}

fn unescape_xml_entities(raw: &str) -> String {
    raw.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
}

fn extract_xml_attr(attrs: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let idx = attrs.find(&needle)?;
    let rest = &attrs[idx + needle.len()..];
    let end = rest.find('"')?;
    Some(unescape_xml_entities(&rest[..end]))
}

fn is_dopus_virtual_uri(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    lower.starts_with("lib://")
        || lower.starts_with("coll://")
        || lower.starts_with("ftp://")
        || lower.starts_with("::{")
        || lower.starts_with("shell:")
}

/// 解析 Directory Opus `/info ...,paths` XML 输出（100% 离线可测）。
pub fn parse_dopus_paths_xml(xml: &str, target_hwnd: usize) -> DirectoryOpusSnapshot {
    let mut snap = DirectoryOpusSnapshot::default();
    if xml.trim().is_empty() {
        return snap;
    }

    #[derive(Clone)]
    struct Entry {
        path: String,
        score: i32,
        order: usize,
    }
    let mut entries = Vec::new();
    let mut seq = 0usize;
    let mut cur_lister_match = false;
    let mut cur_lister_active = false;
    let mut pos = 0usize;

    while let Some(rel_lt) = xml[pos..].find('<') {
        let tag_start = pos + rel_lt;
        let Some(rel_gt) = xml[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + rel_gt;
        let tag_raw = xml[tag_start + 1..tag_end].trim();
        pos = tag_end + 1;

        if tag_raw.starts_with('?') || tag_raw.starts_with('!') {
            continue;
        }
        if tag_raw.starts_with("/lister") {
            cur_lister_match = false;
            cur_lister_active = false;
            continue;
        }
        if tag_raw.starts_with('/') {
            continue;
        }
        let self_closing = tag_raw.ends_with('/');
        let tag_inner = tag_raw.trim_end_matches('/').trim();
        let (tag_name, attrs) = tag_inner
            .split_once(char::is_whitespace)
            .unwrap_or((tag_inner, ""));

        if tag_name.eq_ignore_ascii_case("lister") {
            let h_attr = extract_xml_attr(attrs, "hwnd").unwrap_or_default();
            let parsed_h = h_attr
                .trim()
                .strip_prefix("0x")
                .or_else(|| h_attr.trim().strip_prefix("0X"))
                .and_then(|s| usize::from_str_radix(s, 16).ok())
                .or_else(|| h_attr.trim().parse::<usize>().ok())
                .unwrap_or(0);
            cur_lister_match = target_hwnd != 0 && parsed_h == target_hwnd;
            cur_lister_active = extract_xml_attr(attrs, "active")
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            snap.valid = true;
            continue;
        }

        if tag_name.eq_ignore_ascii_case("path") {
            snap.valid = true;
            let body = if !self_closing
                && let Some(close_rel) = xml[pos..].find("</path>")
            {
                let b = unescape_xml_entities(xml[pos..pos + close_rel].trim());
                pos += close_rel + "</path>".len();
                b
            } else {
                String::new()
            };
            let cand = extract_xml_attr(attrs, "display_path")
                .filter(|s| !s.is_empty())
                .unwrap_or(body);
            if cand.is_empty() || is_dopus_virtual_uri(&cand) {
                continue;
            }
            let norm = normalize_folder_slash(&cand);
            let active_tab = extract_xml_attr(attrs, "active_tab")
                .or_else(|| extract_xml_attr(attrs, "active"))
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            let is_source = extract_xml_attr(attrs, "tab_state")
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("source"));
            let mut score = 0;
            if cur_lister_match {
                score += 2000;
            }
            if cur_lister_active {
                score += 400;
            }
            if active_tab {
                score += 150;
            }
            if is_source {
                score += 100;
            }
            entries.push(Entry {
                path: norm,
                score,
                order: seq,
            });
            seq += 1;
        }
    }

    entries.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.order.cmp(&b.order)));
    for e in entries {
        if snap.active_folder.is_empty() {
            snap.active_folder = e.path.clone();
        }
        push_unique_ci(&mut snap.all_open_folders, e.path);
    }
    snap
}

/// 解析 Directory Opus `/info ...,listsel` XML 输出（100% 离线可测）。
pub fn parse_dopus_listsel_xml(xml: &str, target_hwnd: usize) -> Vec<String> {
    if xml.trim().is_empty() {
        return Vec::new();
    }
    #[derive(Clone)]
    struct SelEntry {
        path: String,
        score: i32,
        order: usize,
        matched_target: bool,
    }
    let mut entries = Vec::new();
    let mut seq = 0usize;
    let mut cur_lister_match = false;
    let mut cur_lister_active = false;
    let mut cur_tab_active = false;
    let mut cur_tab_source = false;
    let mut cur_parent_dir = String::new();
    let mut saw_target_lister = false;
    let mut pos = 0usize;

    while let Some(rel_lt) = xml[pos..].find('<') {
        let tag_start = pos + rel_lt;
        let Some(rel_gt) = xml[tag_start..].find('>') else {
            break;
        };
        let tag_end = tag_start + rel_gt;
        let tag_raw = xml[tag_start + 1..tag_end].trim();
        pos = tag_end + 1;

        if tag_raw.starts_with('?') || tag_raw.starts_with('!') {
            continue;
        }
        if tag_raw.starts_with("/lister") {
            cur_lister_match = false;
            cur_lister_active = false;
            cur_parent_dir.clear();
            continue;
        }
        if tag_raw.starts_with("/tab") || tag_raw.starts_with("/items") {
            cur_tab_active = false;
            cur_tab_source = false;
            cur_parent_dir.clear();
            continue;
        }
        if tag_raw.starts_with('/') {
            continue;
        }

        let self_closing = tag_raw.ends_with('/');
        let tag_inner = tag_raw.trim_end_matches('/').trim();
        let (tag_name, attrs) = tag_inner
            .split_once(char::is_whitespace)
            .unwrap_or((tag_inner, ""));

        if tag_name.eq_ignore_ascii_case("lister") {
            let h_attr = extract_xml_attr(attrs, "hwnd").unwrap_or_default();
            let parsed_h = h_attr
                .trim()
                .strip_prefix("0x")
                .or_else(|| h_attr.trim().strip_prefix("0X"))
                .and_then(|s| usize::from_str_radix(s, 16).ok())
                .or_else(|| h_attr.trim().parse::<usize>().ok())
                .unwrap_or(0);
            cur_lister_match = target_hwnd != 0 && parsed_h == target_hwnd;
            if cur_lister_match {
                saw_target_lister = true;
            }
            cur_lister_active = extract_xml_attr(attrs, "active")
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            if let Some(p) = extract_xml_attr(attrs, "path")
                && !is_dopus_virtual_uri(&p)
            {
                cur_parent_dir = normalize_folder_slash(&p);
            }
            continue;
        }

        if tag_name.eq_ignore_ascii_case("tab") || tag_name.eq_ignore_ascii_case("items") {
            cur_tab_active = extract_xml_attr(attrs, "active")
                .or_else(|| extract_xml_attr(attrs, "active_tab"))
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("true"));
            cur_tab_source = extract_xml_attr(attrs, "tab_state")
                .or_else(|| extract_xml_attr(attrs, "state"))
                .is_some_and(|v| v == "1" || v.eq_ignore_ascii_case("source"));
            if let Some(p) = extract_xml_attr(attrs, "path")
                .or_else(|| extract_xml_attr(attrs, "display_path"))
                && !is_dopus_virtual_uri(&p)
            {
                cur_parent_dir = normalize_folder_slash(&p);
            }
            continue;
        }

        if tag_name.eq_ignore_ascii_case("item") {
            let body = if !self_closing
                && let Some(close_rel) = xml[pos..].find("</item>")
            {
                let b = unescape_xml_entities(xml[pos..pos + close_rel].trim());
                pos += close_rel + "</item>".len();
                b
            } else {
                String::new()
            };

            let cand = extract_xml_attr(attrs, "display_path")
                .or_else(|| extract_xml_attr(attrs, "path"))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if let Some(name) = extract_xml_attr(attrs, "name") {
                        join_dir_and_item(&cur_parent_dir, &name)
                    } else {
                        join_dir_and_item(&cur_parent_dir, &body)
                    }
                });
            if cand.is_empty() || is_dopus_virtual_uri(&cand) {
                continue;
            }
            let norm = normalize_folder_slash(&cand);
            let mut score = 0;
            if cur_lister_match {
                score += 2000;
            }
            if cur_lister_active {
                score += 400;
            }
            if cur_tab_active {
                score += 150;
            }
            if cur_tab_source {
                score += 100;
            }
            entries.push(SelEntry {
                path: norm,
                score,
                order: seq,
                matched_target: cur_lister_match,
            });
            seq += 1;
        }
    }

    if target_hwnd != 0 && saw_target_lister {
        entries.retain(|e| e.matched_target);
    }
    entries.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.order.cmp(&b.order)));
    let mut out = Vec::new();
    for e in entries {
        push_unique_ci(&mut out, e.path);
    }
    out
}

/// 扫描给定目录中的 `.lnk` 并使用注入的 `LnkTargetResolver` 解析真实目标目录（0 `IShellLinkW`、0 裸 `GetFileAttributesW`）。
pub fn collect_recent_items_from_dir(
    recent_dir: &Path,
    max_count: usize,
    lnk_resolver: &LnkTargetResolver,
    prober: &dyn SafePathProber,
) -> Vec<RecentFolderEntry> {
    if max_count == 0 || !recent_dir.is_dir() {
        return Vec::new();
    }
    let Ok(rd) = std::fs::read_dir(recent_dir) else {
        return Vec::new();
    };
    struct Candidate {
        write_time_ns: u128,
        path: PathBuf,
    }
    let mut candidates = Vec::new();
    for entry in rd.flatten() {
        if candidates.len() >= MAX_RECENT_SHORTCUTS_ENUMERATED {
            break;
        }
        let p = entry.path();
        if !p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
        {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            continue;
        }
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_nanos());
        candidates.push(Candidate {
            write_time_ns: mtime,
            path: p,
        });
    }

    candidates.sort_by_key(|a| std::cmp::Reverse(a.write_time_ns));
    let scan_limit = candidates
        .len()
        .min(max_count.saturating_mul(RECENT_SHORTCUT_SCAN_FACTOR));
    let recent_key = folder_key(&recent_dir.to_string_lossy());
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for cand in candidates.into_iter().take(scan_limit) {
        if out.len() >= max_count {
            break;
        }
        let Some(target_buf) = lnk_resolver(&cand.path) else {
            continue;
        };
        let target_str = target_buf.to_string_lossy().into_owned();
        if target_str.is_empty() {
            continue;
        }
        // 严格经 SafePathProber 判定目录与存在性
        let probe = prober.probe(&target_str, true);
        let folder = if probe.is_accessible_directory() {
            probe.resolved_path
        } else {
            match parent_folder(&target_str) {
                Some(p) => p,
                None => continue,
            }
        };
        if folder.is_empty() || !looks_available_safe(&folder, prober) {
            continue;
        }
        let key = folder_key(&folder);
        if key == recent_key
            || key.starts_with(&format!(r"{recent_key}\"))
            || !seen.insert(key)
        {
            continue;
        }
        out.push(RecentFolderEntry {
            path: folder,
            process_name: String::new(),
            source: RecentFolderSource::RecentItems,
        });
    }
    out
}

/// Windows 系统最近位置缓存与读取器（支持注入 `LnkTargetResolver`）。
pub struct SystemRecentFolders {
    prober: Arc<dyn SafePathProber>,
    lnk_resolver: Option<LnkTargetResolver>,
    cache: Mutex<(u64, bool, SystemRecentSnapshot)>,
}

impl Default for SystemRecentFolders {
    fn default() -> Self {
        Self::new()
    }
}

impl SystemRecentFolders {
    pub fn new() -> Self {
        Self::with_deps(Arc::new(SystemSafePathProber), None)
    }

    pub fn with_deps(
        prober: Arc<dyn SafePathProber>,
        lnk_resolver: Option<LnkTargetResolver>,
    ) -> Self {
        Self {
            prober,
            lnk_resolver,
            cache: Mutex::new((0, false, SystemRecentSnapshot::default())),
        }
    }

    pub fn set_lnk_resolver(&mut self, resolver: Option<LnkTargetResolver>) {
        self.lnk_resolver = resolver;
        self.invalidate();
    }

    pub fn invalidate(&self) {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        guard.1 = false;
    }

    pub fn is_windows_recent_tracking_allowed() -> bool {
        #[cfg(windows)]
        {
            win32_recent::is_windows_recent_tracking_allowed_win32()
        }
        #[cfg(not(windows))]
        {
            true
        }
    }

    /// 采集三类系统最近位置快照，使用注入的 `LnkTargetResolver` 解析 `.lnk`。
    pub fn collect_snapshot_with_resolver(
        max_per_source: usize,
        lnk_resolver: Option<&LnkTargetResolver>,
        prober: &dyn SafePathProber,
    ) -> SystemRecentSnapshot {
        let mut snap = SystemRecentSnapshot::default();
        if max_per_source == 0 || !Self::is_windows_recent_tracking_allowed() {
            return snap;
        }
        #[cfg(windows)]
        {
            snap = win32_recent::collect_snapshot_win32(max_per_source, lnk_resolver, prober);
        }
        #[cfg(not(windows))]
        {
            let _ = (lnk_resolver, prober);
        }
        snap
    }

    pub fn snapshot(&self, max_age_ms: u64) -> SystemRecentSnapshot {
        let now = monotonic_ms();
        {
            let guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
            if guard.1 && now.saturating_sub(guard.0) <= max_age_ms {
                return guard.2.clone();
            }
        }
        let fresh = Self::collect_snapshot_with_resolver(
            MAX_SYSTEM_RECENT_PER_SOURCE,
            self.lnk_resolver.as_ref(),
            &*self.prober,
        );
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        *guard = (monotonic_ms(), true, fresh.clone());
        fresh
    }
}

/// 真实 Win32 资源管理器与 16 类文件管理器聚合追踪器。
pub struct Win32ExplorerTracker {
    tracker: Arc<ExplorerTracker>,
    prober: Arc<dyn SafePathProber>,
    lnk_resolver: Mutex<Option<LnkTargetResolver>>,
    recent_folders: Mutex<SystemRecentFolders>,
    last_refresh_ms: Mutex<u64>,
}

impl Default for Win32ExplorerTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl Win32ExplorerTracker {
    pub fn new() -> Self {
        Self::with_deps(
            Arc::new(ExplorerTracker::new()),
            Arc::new(SystemSafePathProber),
            None,
        )
    }

    pub fn with_lnk_resolver(resolver: LnkTargetResolver) -> Self {
        let prober: Arc<dyn SafePathProber> = Arc::new(SystemSafePathProber);
        let tracker = Arc::new(ExplorerTracker::with_prober(Arc::clone(&prober)));
        Self::with_deps(tracker, prober, Some(resolver))
    }

    pub fn with_deps(
        tracker: Arc<ExplorerTracker>,
        prober: Arc<dyn SafePathProber>,
        lnk_resolver: Option<LnkTargetResolver>,
    ) -> Self {
        let recent = SystemRecentFolders::with_deps(Arc::clone(&prober), lnk_resolver.clone());
        Self {
            tracker,
            prober,
            lnk_resolver: Mutex::new(lnk_resolver),
            recent_folders: Mutex::new(recent),
            last_refresh_ms: Mutex::new(0),
        }
    }

    pub fn set_lnk_resolver(&self, resolver: Option<LnkTargetResolver>) {
        if let Ok(mut g) = self.lnk_resolver.lock() {
            *g = resolver.clone();
        }
        if let Ok(mut rf) = self.recent_folders.lock() {
            rf.set_lnk_resolver(resolver);
        }
    }

    pub fn tracker(&self) -> &Arc<ExplorerTracker> {
        &self.tracker
    }

    pub fn notify_file_manager_activated(&self, hwnd: usize) {
        self.tracker.notify_file_manager_activated(hwnd);
    }

    /// 检测窗口句柄归属的文件管理器类型。
    pub fn detect_file_manager_kind(hwnd: usize) -> FileManagerKind {
        #[cfg(windows)]
        {
            win32_impl::detect_file_manager_kind_win32(hwnd)
        }
        #[cfg(not(windows))]
        {
            let _ = hwnd;
            FileManagerKind::None
        }
    }

    /// 扫描全部已打开的资源管理器 (`IShellWindows`) 与 15 类第三方文件管理器窗口并刷新去重快照。
    pub fn refresh_open_windows(&self) -> Vec<String> {
        let collected = {
            #[cfg(windows)]
            {
                win32_impl::collect_all_open_file_managers_win32(&*self.prober)
            }
            #[cfg(not(windows))]
            {
                Vec::new()
            }
        };
        if let Ok(mut last) = self.last_refresh_ms.lock() {
            *last = monotonic_ms();
        }
        self.tracker.update_open_windows(&collected)
    }

    /// 按需刷新后返回最活跃文件管理器路径。
    pub fn get_active_explorer_path_fresh(&self, max_stale_ms: u64) -> Option<String> {
        let now = monotonic_ms();
        let stale = self
            .last_refresh_ms
            .lock()
            .map(|last| now.saturating_sub(*last) > max_stale_ms.max(TRACKER_MIN_REFRESH_INTERVAL_MS))
            .unwrap_or(true);
        if stale {
            let _ = self.refresh_open_windows();
        }
        self.tracker.get_active_explorer_path()
    }

    /// 生成融合 Tools3000 记忆与 Windows 最近位置的「最近」菜单模型。
    pub fn collect_recent_menu_model(
        &self,
        current_process: &str,
        tools_app_memory_path: &str,
        tools_history: &[String],
        max_recent: usize,
    ) -> RecentFolderMenuModel {
        let snap = self
            .recent_folders
            .lock()
            .map(|rf| rf.snapshot(SYSTEM_RECENT_CACHE_TTL_MS))
            .unwrap_or_default();
        build_recent_menu_model(
            current_process,
            tools_app_memory_path,
            tools_history,
            &snap,
            max_recent,
        )
    }

    /// 识别并提取指定顶层窗口的活跃目录（`ActiveFolderDetector` 统一入口）。
    pub fn detect_active_folder_for_window(&self, hwnd: usize) -> Option<String> {
        if hwnd == 0 {
            return None;
        }
        #[cfg(windows)]
        {
            win32_impl::detect_active_folder_for_window_win32(hwnd, &*self.prober)
        }
        #[cfg(not(windows))]
        {
            None
        }
    }

    /// 提取当前前台窗口活跃目录。
    pub fn detect_foreground_active_folder(&self) -> Option<String> {
        #[cfg(windows)]
        {
            use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
            let fg = unsafe { GetForegroundWindow() };
            if fg.0.is_null() {
                None
            } else {
                self.detect_active_folder_for_window(fg.0 as usize)
            }
        }
        #[cfg(not(windows))]
        {
            None
        }
    }
}

fn monotonic_ms() -> u64 {
    #[cfg(windows)]
    {
        unsafe { windows::Win32::System::SystemInformation::GetTickCount64() }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// 供 `win32_tracker` 与 `selection_provider` 共享的 Win32 进程/窗口/IPC 工具集。
#[cfg(windows)]
pub(crate) mod win32_shared {
    use super::*;
    use std::ffi::c_void;
    use std::io::{Read, Write};
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetClassNameW,
        GetWindowLongPtrW, GetWindowTextW, GetWindowThreadProcessId, HWND_MESSAGE, IsWindow,
        MSGFLT_ALLOW, RegisterClassExW, SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_NORMAL,
        SendMessageTimeoutW, SetWindowLongPtrW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA,
        WM_GETTEXT, WNDCLASSEXW,
    };
    use windows::core::{PCWSTR, PWSTR};

    const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;

    pub fn to_wide_nul(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub fn get_class_name(hwnd: HWND) -> String {
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return String::new();
        }
        let mut buf = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, &mut buf) };
        if len <= 0 {
            String::new()
        } else {
            String::from_utf16_lossy(&buf[..len as usize])
        }
    }

    pub fn get_process_name_from_window(hwnd: HWND) -> String {
        if hwnd.0.is_null() {
            return String::new();
        }
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return String::new();
        }
        let Ok(proc_h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return String::new();
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                proc_h,
                windows::Win32::System::Threading::PROCESS_NAME_FORMAT(0),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        };
        unsafe {
            let _ = CloseHandle(proc_h);
        }
        if ok.is_err() || len == 0 {
            return String::new();
        }
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit_once(['\\', '/'])
            .map_or(full.clone(), |(_, n)| n.to_string())
    }

    pub fn read_window_text_bounded(hwnd: HWND, max_chars: usize) -> String {
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } || max_chars < 2 {
            return String::new();
        }
        let mut buf = vec![0u16; max_chars];
        let mut copied: usize = 0;
        let ok = unsafe {
            SendMessageTimeoutW(
                hwnd,
                WM_GETTEXT,
                WPARAM(max_chars),
                LPARAM(buf.as_mut_ptr() as isize),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                80,
                Some(&mut copied),
            )
        };
        if ok.0 == 0 || copied == 0 {
            let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
            if len <= 0 {
                return String::new();
            }
            return String::from_utf16_lossy(&buf[..len as usize]);
        }
        let take = copied.min(max_chars - 1);
        let nul = buf[..take].iter().position(|&c| c == 0).unwrap_or(take);
        String::from_utf16_lossy(&buf[..nul])
    }

    pub fn is_directory_valid_safe(path: &str, prober: &dyn SafePathProber) -> bool {
        if path.is_empty() {
            return false;
        }
        if path.starts_with(r"\\") {
            return t3k_system::safe_path::has_valid_unc_share_syntax(path);
        }
        prober.probe(path, false).is_accessible_directory()
    }

    /// 经 Arke 官方 v1 命名管道或 WM_COPYDATA 查询状态。
    pub fn query_arke_window_state(
        arke_hwnd: HWND,
        include_selection: bool,
    ) -> ArkeStateSnapshot {
        let req_json = format!(
            r#"{{"v":1,"cmd":"state","includeSelection":{}}}"#,
            if include_selection { "true" } else { "false" }
        );
        // 1. 命名管道优先
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(arke_hwnd, Some(&mut pid));
        }
        let mut session_id = 0u32;
        if pid != 0 {
            let _ = unsafe { ProcessIdToSessionId(pid, &mut session_id) };
        }
        let user = std::env::var("USERNAME").unwrap_or_default();
        if !user.is_empty() {
            let pipe_path = format!(r"\\.\pipe\arke.{session_id}.{user}");
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&pipe_path)
            {
                let mut payload = req_json.as_bytes().to_vec();
                payload.push(b'\n');
                if file.write_all(&payload).is_ok() {
                    let mut buf = Vec::with_capacity(4096);
                    let mut chunk = [0u8; 4096];
                    if let Ok(n) = file.read(buf_slice_fallback(&mut chunk))
                        && n > 0
                    {
                        buf.extend_from_slice(&chunk[..n]);
                        while buf.len() < ARKE_MAX_REPLY_BYTES && !buf.contains(&b'\n') {
                            match file.read(&mut chunk) {
                                Ok(0) | Err(_) => break,
                                Ok(m) => buf.extend_from_slice(&chunk[..m]),
                            }
                        }
                        if let Ok(text) = std::str::from_utf8(&buf) {
                            let snap = parse_arke_state_reply_json(text.trim(), arke_hwnd.0 as usize);
                            if snap.valid {
                                return snap;
                            }
                        }
                    }
                }
            }
        }

        // 2. 回退 WM_COPYDATA
        if let Some(reply_bytes) = exchange_copydata_with_message_window(
            arke_hwnd,
            ARKE_COPYDATA_TAG,
            req_json.as_bytes(),
            ARKE_COPYDATA_TIMEOUT_MS,
            ARKE_MAX_REPLY_BYTES,
        ) && let Ok(text) = std::str::from_utf8(&reply_bytes)
        {
            return parse_arke_state_reply_json(text, arke_hwnd.0 as usize);
        }
        ArkeStateSnapshot::default()
    }

    #[inline]
    fn buf_slice_fallback(s: &mut [u8]) -> &mut [u8] {
        s
    }

    /// 经 XYplorer WM_COPYDATA 发送 UTF-16LE 脚本并获取回包字节。
    pub fn query_xyplorer_copydata(
        xy_hwnd: HWND,
        script: &str,
        max_bytes: usize,
    ) -> Option<Vec<u8>> {
        let wide: Vec<u16> = script.encode_utf16().collect();
        let bytes = unsafe {
            std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), wide.len() * 2)
        };
        exchange_copydata_with_message_window(
            xy_hwnd,
            XYPLORER_COPYDATA_TAG,
            bytes,
            XYPLORER_COPYDATA_TIMEOUT_MS,
            max_bytes.min(XYPLORER_MAX_REPLY_BYTES),
        )
    }

    struct ReplyCtx {
        expected_tag: usize,
        max_bytes: usize,
        data: Vec<u8>,
        received: bool,
    }

    unsafe extern "system" fn copydata_reply_wnd_proc(
        hwnd: HWND,
        msg: u32,
        _wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_COPYDATA {
            let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut ReplyCtx;
            if !ptr.is_null() {
                let ctx = unsafe { &mut *ptr };
                let cds = unsafe { &*(lparam.0 as *const COPYDATASTRUCT) };
                if !ctx.received
                    && cds.dwData == ctx.expected_tag
                    && !cds.lpData.is_null()
                    && cds.cbData > 0
                    && (cds.cbData as usize) <= ctx.max_bytes
                {
                    let slice = unsafe {
                        std::slice::from_raw_parts(
                            cds.lpData.cast::<u8>(),
                            cds.cbData as usize,
                        )
                    };
                    ctx.data = slice.to_vec();
                    ctx.received = true;
                    return LRESULT(1);
                }
            }
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, msg, _wparam, lparam) }
    }

    /// 创建临时 `HWND_MESSAGE` 窗、放行 UIPI `WM_COPYDATA` 并同步交换一次 `WM_COPYDATA`。
    pub fn exchange_copydata_with_message_window(
        target_hwnd: HWND,
        tag: usize,
        payload_bytes: &[u8],
        timeout_ms: u32,
        max_reply_bytes: usize,
    ) -> Option<Vec<u8>> {
        if target_hwnd.0.is_null() || !unsafe { IsWindow(Some(target_hwnd)).as_bool() } {
            return None;
        }
        let cls_name = to_wide_nul("Tools3000_CopyDataReplyWnd_M2");
        let hinst = unsafe { GetModuleHandleW(PCWSTR::null()) }
            .map(|m| windows::Win32::Foundation::HINSTANCE(m.0))
            .unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(copydata_reply_wnd_proc),
            hInstance: hinst,
            lpszClassName: PCWSTR(cls_name.as_ptr()),
            ..Default::default()
        };
        let _ = unsafe { RegisterClassExW(&wc) };

        let Ok(reply_hwnd) = (unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cls_name.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst),
                None,
            )
        }) else {
            return None;
        };

        let _ = unsafe {
            windows::Win32::UI::WindowsAndMessaging::ChangeWindowMessageFilterEx(
                reply_hwnd,
                WM_COPYDATA,
                MSGFLT_ALLOW,
                None,
            )
        };

        let mut ctx = ReplyCtx {
            expected_tag: tag,
            max_bytes: max_reply_bytes,
            data: Vec::new(),
            received: false,
        };
        unsafe {
            SetWindowLongPtrW(reply_hwnd, GWLP_USERDATA, &mut ctx as *mut _ as isize);
        }

        let cds = COPYDATASTRUCT {
            dwData: tag,
            cbData: payload_bytes.len() as u32,
            lpData: payload_bytes.as_ptr() as *mut c_void,
        };
        let mut ignored = 0usize;
        let _ = unsafe {
            SendMessageTimeoutW(
                target_hwnd,
                WM_COPYDATA,
                WPARAM(reply_hwnd.0 as usize),
                LPARAM(&cds as *const _ as isize),
                SMTO_ABORTIFHUNG | SMTO_NORMAL,
                timeout_ms,
                Some(&mut ignored),
            )
        };
        unsafe {
            SetWindowLongPtrW(reply_hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(reply_hwnd);
        }
        if ctx.received { Some(ctx.data) } else { None }
    }

    /// 获取已注册的本地 `HWND_MESSAGE` 回调句柄以供 XYplorer 脚本格式化。
    pub fn exchange_xyplorer_script_with_placeholder<F>(
        target_hwnd: HWND,
        build_script: F,
    ) -> Option<Vec<u8>>
    where
        F: FnOnce(usize) -> String,
    {
        if target_hwnd.0.is_null() || !unsafe { IsWindow(Some(target_hwnd)).as_bool() } {
            return None;
        }
        let cls_name = to_wide_nul("Tools3000_CopyDataReplyWnd_M2");
        let hinst = unsafe { GetModuleHandleW(PCWSTR::null()) }
            .map(|m| windows::Win32::Foundation::HINSTANCE(m.0))
            .unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(copydata_reply_wnd_proc),
            hInstance: hinst,
            lpszClassName: PCWSTR(cls_name.as_ptr()),
            ..Default::default()
        };
        let _ = unsafe { RegisterClassExW(&wc) };

        let Ok(reply_hwnd) = (unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(cls_name.as_ptr()),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst),
                None,
            )
        }) else {
            return None;
        };

        let _ = unsafe {
            windows::Win32::UI::WindowsAndMessaging::ChangeWindowMessageFilterEx(
                reply_hwnd,
                WM_COPYDATA,
                MSGFLT_ALLOW,
                None,
            )
        };

        let mut ctx = ReplyCtx {
            expected_tag: XYPLORER_COPYDATA_TAG,
            max_bytes: XYPLORER_MAX_REPLY_BYTES,
            data: Vec::new(),
            received: false,
        };
        unsafe {
            SetWindowLongPtrW(reply_hwnd, GWLP_USERDATA, &mut ctx as *mut _ as isize);
        }

        let script = build_script(reply_hwnd.0 as usize);
        let wide: Vec<u16> = script.encode_utf16().collect();
        let cds = COPYDATASTRUCT {
            dwData: XYPLORER_COPYDATA_TAG,
            cbData: (wide.len() * 2) as u32,
            lpData: wide.as_ptr() as *mut c_void,
        };
        let mut ignored = 0usize;
        let _ = unsafe {
            SendMessageTimeoutW(
                target_hwnd,
                WM_COPYDATA,
                WPARAM(reply_hwnd.0 as usize),
                LPARAM(&cds as *const _ as isize),
                SMTO_ABORTIFHUNG | SMTO_NORMAL,
                XYPLORER_COPYDATA_TIMEOUT_MS,
                Some(&mut ignored),
            )
        };
        unsafe {
            SetWindowLongPtrW(reply_hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(reply_hwnd);
        }
        if ctx.received { Some(ctx.data) } else { None }
    }

    /// 运行 `dopusrt.exe /info <xml>,<cmd>` 并读取 XML 输出（带超时安全清理）。
    pub fn run_dopusrt_info_xml(
        dopus_hwnd: HWND,
        cmd_suffix: &str,
        prober: &dyn SafePathProber,
    ) -> String {
        let mut pid = 0u32;
        unsafe {
            GetWindowThreadProcessId(dopus_hwnd, Some(&mut pid));
        }
        if pid == 0 {
            return String::new();
        }
        let Ok(proc_h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            return String::new();
        };
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                proc_h,
                windows::Win32::System::Threading::PROCESS_NAME_FORMAT(0),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        };
        unsafe {
            let _ = CloseHandle(proc_h);
        }
        if ok.is_err() || len == 0 {
            return String::new();
        }
        let exe = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
        let Some(dir) = exe.parent() else {
            return String::new();
        };
        let dopusrt = dir.join("dopusrt.exe");
        let dopusrt_str = dopusrt.to_string_lossy().into_owned();
        if !prober.probe(&dopusrt_str, false).is_ok() {
            return String::new();
        }

        let tmp_path = std::env::temp_dir().join(format!(
            "t3k_dopus_{}_{}.xml",
            std::process::id(),
            monotonic_ms()
        ));
        let arg = format!("{},{}", tmp_path.to_string_lossy(), cmd_suffix);
        let Ok(mut child) = Command::new(&dopusrt)
            .arg("/info")
            .arg(&arg)
            .creation_flags(CREATE_NO_WINDOW_FLAG)
            .spawn()
        else {
            return String::new();
        };

        let deadline = std::time::Instant::now()
            + std::time::Duration::from_millis(u64::from(DOPUS_QUERY_TIMEOUT_MS));
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = std::fs::remove_file(&tmp_path);
                        return String::new();
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
        let bytes = std::fs::read(&tmp_path).unwrap_or_default();
        let _ = std::fs::remove_file(&tmp_path);
        decode_dopus_xml_bytes(&bytes)
    }
}

#[cfg(windows)]
mod win32_recent {
    use super::*;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{ERROR_SUCCESS, MAX_PATH};
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_BINARY, REG_VALUE_TYPE,
        RRF_RT_REG_DWORD, RegCloseKey, RegGetValueW, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::{CSIDL_RECENT, GPFIDL_DEFAULT, SHGetFolderPathW, SHGetPathFromIDListEx, SHGFP_TYPE_CURRENT};
    use windows::core::PCWSTR;

    use super::win32_shared::to_wide_nul;

    const SUBKEY_LAST_VISITED: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\ComDlg32\LastVisitedPidlMRU";
    const SUBKEY_OPEN_SAVE_ALL: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\ComDlg32\OpenSavePidlMRU\*";
    const SUBKEY_EXPLORER_POLICIES: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    const SUBKEY_EXPLORER_ADVANCED: &str =
        r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";

    struct ScopedStaGuard(bool);
    impl ScopedStaGuard {
        fn new() -> Self {
            let hr = unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
            };
            Self(hr.is_ok())
        }
    }
    impl Drop for ScopedStaGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn read_dword(root: HKEY, sub_key: &str, name: &str) -> Option<u32> {
        let sub_w = to_wide_nul(sub_key);
        let name_w = to_wide_nul(name);
        let mut val = 0u32;
        let mut cb = std::mem::size_of::<u32>() as u32;
        let status = unsafe {
            RegGetValueW(
                root,
                PCWSTR(sub_w.as_ptr()),
                PCWSTR(name_w.as_ptr()),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut val as *mut u32).cast::<c_void>()),
                Some(&mut cb),
            )
        };
        if status == ERROR_SUCCESS {
            Some(val)
        } else {
            None
        }
    }

    fn read_reg_binary(hkey: HKEY, name: &str) -> Option<Vec<u8>> {
        let name_w = to_wide_nul(name);
        let mut reg_type = REG_VALUE_TYPE::default();
        let mut cb = 0u32;
        let st1 = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(name_w.as_ptr()),
                None,
                Some(&mut reg_type),
                None,
                Some(&mut cb),
            )
        };
        if st1 != ERROR_SUCCESS
            || reg_type != REG_BINARY
            || cb == 0
            || (cb as usize) > MAX_REGISTRY_VALUE_BYTES
        {
            return None;
        }
        let mut buf = vec![0u8; cb as usize];
        let st2 = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(name_w.as_ptr()),
                None,
                Some(&mut reg_type),
                Some(buf.as_mut_ptr()),
                Some(&mut cb),
            )
        };
        if st2 != ERROR_SUCCESS || reg_type != REG_BINARY {
            return None;
        }
        buf.truncate(cb as usize);
        Some(buf)
    }

    fn id_list_to_path(data: &[u8]) -> Option<String> {
        let id_bytes = valid_id_list_size(data);
        if id_bytes == 0 {
            return None;
        }
        let aligned = data[..id_bytes].to_vec();
        let mut out = vec![0u16; 32_768];
        let ok = unsafe {
            SHGetPathFromIDListEx(
                aligned.as_ptr().cast::<ITEMIDLIST>(),
                &mut out,
                GPFIDL_DEFAULT,
            )
        };
        if !ok.as_bool() {
            return None;
        }
        let nul = out.iter().position(|&c| c == 0).unwrap_or(out.len());
        let s = String::from_utf16_lossy(&out[..nul]);
        if s.is_empty() { None } else { Some(s) }
    }

    fn read_last_visited_folders(max_count: usize) -> Vec<RecentFolderEntry> {
        let sub_w = to_wide_nul(SUBKEY_LAST_VISITED);
        let mut hkey = HKEY::default();
        if unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                Some(0),
                KEY_READ,
                &mut hkey,
            )
        } != ERROR_SUCCESS
            || hkey.is_invalid()
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Some(mru) = read_reg_binary(hkey, "MRUListEx") {
            for idx in parse_mru_list_ex(&mru) {
                if out.len() >= max_count {
                    break;
                }
                let Some(val) = read_reg_binary(hkey, &idx.to_string()) else {
                    continue;
                };
                let Some((exe, pidl_off)) = split_last_visited_value(&val) else {
                    continue;
                };
                if let Some(folder) = id_list_to_path(&val[pidl_off..]) {
                    out.push(RecentFolderEntry {
                        path: folder,
                        process_name: exe,
                        source: RecentFolderSource::AppLastVisited,
                    });
                }
            }
        }
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        out
    }

    fn read_saved_or_opened_folders(max_count: usize) -> Vec<RecentFolderEntry> {
        let sub_w = to_wide_nul(SUBKEY_OPEN_SAVE_ALL);
        let mut hkey = HKEY::default();
        if unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub_w.as_ptr()),
                Some(0),
                KEY_READ,
                &mut hkey,
            )
        } != ERROR_SUCCESS
            || hkey.is_invalid()
        {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        if let Some(mru) = read_reg_binary(hkey, "MRUListEx") {
            for idx in parse_mru_list_ex(&mru) {
                if out.len() >= max_count {
                    break;
                }
                let Some(val) = read_reg_binary(hkey, &idx.to_string()) else {
                    continue;
                };
                let Some(full_path) = id_list_to_path(&val) else {
                    continue;
                };
                let Some(folder) = parent_folder(&full_path) else {
                    continue;
                };
                if seen.insert(folder_key(&folder)) {
                    out.push(RecentFolderEntry {
                        path: folder,
                        process_name: String::new(),
                        source: RecentFolderSource::SavedOrOpenedFile,
                    });
                }
            }
        }
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        out
    }

    pub(super) fn is_windows_recent_tracking_allowed_win32() -> bool {
        if read_dword(HKEY_CURRENT_USER, SUBKEY_EXPLORER_POLICIES, "NoRecentDocsHistory")
            .is_some_and(|v| v != 0)
        {
            return false;
        }
        if read_dword(HKEY_LOCAL_MACHINE, SUBKEY_EXPLORER_POLICIES, "NoRecentDocsHistory")
            .is_some_and(|v| v != 0)
        {
            return false;
        }
        if read_dword(HKEY_CURRENT_USER, SUBKEY_EXPLORER_ADVANCED, "Start_TrackDocs") == Some(0) {
            return false;
        }
        true
    }

    pub(super) fn collect_snapshot_win32(
        max_per_source: usize,
        lnk_resolver: Option<&LnkTargetResolver>,
        prober: &dyn SafePathProber,
    ) -> SystemRecentSnapshot {
        let _sta = ScopedStaGuard::new();
        let temp_key = folder_key(&std::env::temp_dir().to_string_lossy());
        let filter_available = |entries: Vec<RecentFolderEntry>| -> Vec<RecentFolderEntry> {
            entries
                .into_iter()
                .filter(|e| {
                    let k = folder_key(&e.path);
                    if !temp_key.is_empty()
                        && (k == temp_key || k.starts_with(&format!(r"{temp_key}\")))
                    {
                        return false;
                    }
                    looks_available_safe(&e.path, prober)
                })
                .collect()
        };

        let app_last_visited = filter_available(read_last_visited_folders(max_per_source));
        let saved_or_opened = filter_available(read_saved_or_opened_folders(max_per_source));

        let recent_items = if let Some(resolver) = lnk_resolver {
            let mut recent_buf = [0u16; MAX_PATH as usize];
            let hr = unsafe {
                SHGetFolderPathW(
                    None,
                    CSIDL_RECENT as i32,
                    None,
                    SHGFP_TYPE_CURRENT.0 as u32,
                    &mut recent_buf,
                )
            };
            if hr.is_ok() {
                let nul = recent_buf
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(recent_buf.len());
                let recent_dir = PathBuf::from(String::from_utf16_lossy(&recent_buf[..nul]));
                filter_available(collect_recent_items_from_dir(
                    &recent_dir,
                    max_per_source,
                    resolver,
                    prober,
                ))
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };

        SystemRecentSnapshot {
            app_last_visited,
            saved_or_opened,
            recent_items,
        }
    }
}

#[cfg(windows)]
mod win32_impl {
    use super::*;
    use std::ffi::c_void;
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::System::Com::{
        CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        CoCreateInstance, CoInitializeEx, CoUninitialize, IServiceProvider,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ControlTypePropertyId,
        UIA_EditControlTypeId,
    };
    use windows::Win32::UI::Shell::{
        IShellBrowser, IShellWindows, IWebBrowserApp, SID_STopLevelBrowser, ShellWindows,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, EnumWindows, FindWindowExW, IsWindow, IsWindowVisible,
    };
    use windows::core::{BOOL, Interface, PCWSTR};

    use super::win32_shared::{
        get_class_name, get_process_name_from_window, is_directory_valid_safe, query_arke_window_state,
        query_xyplorer_copydata, read_window_text_bounded, run_dopusrt_info_xml, to_wide_nul,
    };

    struct ScopedStaCom(bool);
    impl ScopedStaCom {
        fn new() -> Self {
            let hr = unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
            };
            Self(hr.is_ok())
        }
    }
    impl Drop for ScopedStaCom {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    pub(super) fn detect_core_file_manager_kind_win32(hwnd: HWND) -> CoreFileManagerKind {
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return CoreFileManagerKind::None;
        }
        let cls = get_class_name(hwnd);
        let fast = FileManagerAdapterRegistry::identify_file_manager("", &cls);
        if fast != CoreFileManagerKind::None {
            return fast;
        }
        let proc_name = get_process_name_from_window(hwnd);
        if proc_name.is_empty() {
            CoreFileManagerKind::None
        } else {
            FileManagerAdapterRegistry::identify_file_manager(&proc_name, &cls)
        }
    }

    pub(super) fn detect_file_manager_kind_win32(raw_hwnd: usize) -> FileManagerKind {
        let hwnd = HWND(raw_hwnd as *mut c_void);
        to_dialog_file_manager_kind(detect_core_file_manager_kind_win32(hwnd))
    }

    fn find_active_shell_tab_hwnd(explorer_top: HWND) -> Option<HWND> {
        let cls = to_wide_nul("ShellTabWindowClass");
        let mut first = None;
        let mut prev = HWND::default();
        loop {
            let Ok(tab) = (unsafe {
                FindWindowExW(
                    Some(explorer_top),
                    if prev.0.is_null() { None } else { Some(prev) },
                    PCWSTR(cls.as_ptr()),
                    PCWSTR::null(),
                )
            }) else {
                break;
            };
            if tab.0.is_null() {
                break;
            }
            if first.is_none() {
                first = Some(tab);
            }
            if unsafe { IsWindowVisible(tab).as_bool() } {
                return Some(tab);
            }
            prev = tab;
        }
        first
    }

    fn extract_win32_third_party_folder(
        top_hwnd: HWND,
        kind: FileManagerKind,
        prober: &dyn SafePathProber,
    ) -> String {
        struct ScanCtx<'a> {
            kind: FileManagerKind,
            preferred: String,
            fallback: String,
            prober: &'a dyn SafePathProber,
        }
        unsafe extern "system" fn cb(child: HWND, lparam: LPARAM) -> BOOL {
            let c = unsafe { &mut *(lparam.0 as *mut ScanCtx<'_>) };
            if !unsafe { IsWindowVisible(child).as_bool() } {
                return BOOL(1);
            }
            let cls = get_class_name(child);
            let (is_pref, is_cand) = match c.kind {
                FileManagerKind::TotalCommander => (
                    cls == "TPathPanel",
                    cls == "TPathPanel" || cls == "Window" || cls == "TMyPanel",
                ),
                FileManagerKind::DirectoryOpus => {
                    let p = cls.to_ascii_lowercase().starts_with("dopus.path")
                        || cls.eq_ignore_ascii_case("dopus.breadcrumbs");
                    (p, p || cls == "Edit")
                }
                FileManagerKind::Xyplorer => (
                    cls == "ThunderRT6TextBox",
                    cls == "ThunderRT6TextBox" || cls == "Edit",
                ),
                FileManagerKind::QDir => (cls == "Edit", cls == "Edit" || cls == "ComboBox"),
                _ => (false, cls == "Edit"),
            };
            if !is_cand {
                return BOOL(1);
            }
            let raw = read_window_text_bounded(child, 520);
            let extracted = extract_directory_from_file_manager_text(c.kind, &raw);
            if !extracted.is_empty() && is_directory_valid_safe(&extracted, c.prober) {
                if is_pref {
                    if c.preferred.is_empty() {
                        c.preferred = extracted;
                    }
                } else if c.fallback.is_empty() {
                    c.fallback = extracted;
                }
            }
            BOOL(1)
        }
        let mut ctx = ScanCtx {
            kind,
            preferred: String::new(),
            fallback: String::new(),
            prober,
        };
        unsafe {
            let _ = EnumChildWindows(
                Some(top_hwnd),
                Some(cb),
                LPARAM(&mut ctx as *mut _ as isize),
            );
        }
        if !ctx.preferred.is_empty() {
            return ctx.preferred;
        }
        if !ctx.fallback.is_empty() {
            return ctx.fallback;
        }
        let title = read_window_text_bounded(top_hwnd, 520);
        let from_title = extract_directory_from_file_manager_text(kind, &title);
        if !from_title.is_empty() && is_directory_valid_safe(&from_title, prober) {
            return from_title;
        }
        String::new()
    }

    fn extract_modern_manager_folder_via_uia(
        top_hwnd: HWND,
        kind: FileManagerKind,
        prober: &dyn SafePathProber,
    ) -> String {
        let title = read_window_text_bounded(top_hwnd, 520);
        let from_title = extract_directory_from_file_manager_text(kind, &title);
        if !from_title.is_empty() && is_directory_valid_safe(&from_title, prober) {
            return from_title;
        }
        let Ok(uia) = (unsafe { CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) })
        else {
            return String::new();
        };
        let Ok(root) = (unsafe { uia.ElementFromHandle(top_hwnd) }) else {
            return String::new();
        };
        let edit_var = VARIANT::from(UIA_EditControlTypeId.0);
        let Ok(cond) = (unsafe { uia.CreatePropertyCondition(UIA_ControlTypePropertyId, &edit_var) })
        else {
            return String::new();
        };
        let Ok(edits) = (unsafe { root.FindAll(TreeScope_Descendants, &cond) }) else {
            return String::new();
        };
        let count = unsafe { edits.Length() }.unwrap_or(0).min(16);
        for i in 0..count {
            let Ok(el) = (unsafe { edits.GetElement(i) }) else {
                continue;
            };
            if let Ok(vp) = (unsafe {
                el.GetCurrentPatternAs::<windows::Win32::UI::Accessibility::IUIAutomationValuePattern>(
                    windows::Win32::UI::Accessibility::UIA_ValuePatternId,
                )
            }) && let Ok(val) = (unsafe { vp.CurrentValue() })
            {
                let dir = extract_directory_from_file_manager_text(
                    kind,
                    &String::from_utf16_lossy(&val),
                );
                if !dir.is_empty() && is_directory_valid_safe(&dir, prober) {
                    return dir;
                }
            }
        }
        String::new()
    }

    fn resolve_single_manager_folder(
        top_hwnd: HWND,
        core_kind: CoreFileManagerKind,
        prober: &dyn SafePathProber,
    ) -> Vec<(usize, FileManagerKind, String)> {
        let mut results = Vec::new();
        let kind = to_dialog_file_manager_kind(core_kind);
        let raw_hwnd = top_hwnd.0 as usize;

        match core_kind {
            CoreFileManagerKind::Arke => {
                let snap = query_arke_window_state(top_hwnd, false);
                if snap.valid {
                    if !snap.active_folder_utf8.is_empty()
                        && is_directory_valid_safe(&snap.active_folder_utf8, prober)
                    {
                        results.push((raw_hwnd, kind, snap.active_folder_utf8));
                    }
                    for dir in snap.all_open_folders_utf8 {
                        if is_directory_valid_safe(&dir, prober) {
                            results.push((0, kind, dir));
                        }
                    }
                }
            }
            CoreFileManagerKind::DirectoryOpus => {
                let win32_dir = extract_win32_third_party_folder(top_hwnd, kind, prober);
                if !win32_dir.is_empty() {
                    results.push((raw_hwnd, kind, win32_dir));
                } else {
                    let xml = run_dopusrt_info_xml(top_hwnd, "paths", prober);
                    let snap = parse_dopus_paths_xml(&xml, raw_hwnd);
                    if snap.valid {
                        if !snap.active_folder.is_empty()
                            && is_directory_valid_safe(&snap.active_folder, prober)
                        {
                            results.push((raw_hwnd, kind, snap.active_folder));
                        }
                        for dir in snap.all_open_folders {
                            if is_directory_valid_safe(&dir, prober) {
                                results.push((0, kind, dir));
                            }
                        }
                    }
                }
            }
            CoreFileManagerKind::Xyplorer => {
                let mut dir = extract_win32_third_party_folder(top_hwnd, kind, prober);
                if dir.is_empty()
                    && let Some(bytes) = query_xyplorer_copydata(top_hwnd, "::<curpath>", 4096)
                    && bytes.len() >= 2
                {
                    let units: Vec<u16> = bytes
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c))
                        .collect();
                    let s = String::from_utf16_lossy(&units)
                        .trim_end_matches('\0')
                        .to_string();
                    let cand = extract_directory_from_file_manager_text(kind, &s);
                    if !cand.is_empty() && is_directory_valid_safe(&cand, prober) {
                        dir = cand;
                    }
                }
                if !dir.is_empty() {
                    results.push((raw_hwnd, kind, dir));
                }
            }
            _ if kind == FileManagerKind::ModernThirdParty
                || kind == FileManagerKind::OneCommander =>
            {
                let dir = extract_modern_manager_folder_via_uia(top_hwnd, kind, prober);
                if !dir.is_empty() {
                    results.push((raw_hwnd, kind, dir));
                }
            }
            _ => {
                let dir = extract_win32_third_party_folder(top_hwnd, kind, prober);
                if !dir.is_empty() {
                    results.push((raw_hwnd, kind, dir));
                }
            }
        }
        results
    }

    pub(super) fn collect_all_open_file_managers_win32(
        prober: &dyn SafePathProber,
    ) -> Vec<(usize, FileManagerKind, String)> {
        let _sta = ScopedStaCom::new();
        let mut out: Vec<(usize, FileManagerKind, String)> = Vec::new();

        // 1. Windows Explorer (`IShellWindows` + `IWebBrowserApp` + `IShellBrowser`)
        if let Ok(shell_windows) =
            unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) }
        {
            let count = unsafe { shell_windows.Count() }.unwrap_or(0);
            for i in 0..count {
                let v_idx = VARIANT::from(i);
                let Ok(disp) = (unsafe { shell_windows.Item(&v_idx) }) else {
                    continue;
                };
                let Ok(app) = disp.cast::<IWebBrowserApp>() else {
                    continue;
                };
                let top_raw = unsafe { app.HWND() }.map(|h| h.0).unwrap_or(0);
                let top_hwnd = HWND(top_raw as *mut c_void);
                let Ok(url_bstr) = (unsafe { app.LocationURL() }) else {
                    continue;
                };
                let path = normalize_explorer_folder_path(&String::from_utf16_lossy(&url_bstr));
                if path.is_empty() {
                    continue;
                }
                if !top_hwnd.0.is_null() {
                    let active_tab = find_active_shell_tab_hwnd(top_hwnd);
                    let mut is_active_tab = active_tab.is_none();
                    if let Some(tab_hwnd) = active_tab
                        && let Ok(sp) = app.cast::<IServiceProvider>()
                        && let Ok(browser) =
                            (unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) })
                        && let Ok(browser_hwnd) = (unsafe { browser.GetWindow() })
                    {
                        is_active_tab = browser_hwnd == tab_hwnd;
                    }
                    if is_active_tab {
                        out.push((top_raw as usize, FileManagerKind::WindowsExplorer, path));
                    } else {
                        out.push((0, FileManagerKind::WindowsExplorer, path));
                    }
                }
            }
        }

        // 2. 枚举第三方文件管理器可见顶层窗口
        struct EnumCtx {
            found: Vec<(HWND, CoreFileManagerKind)>,
        }
        unsafe extern "system" fn enum_top_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let c = unsafe { &mut *(lparam.0 as *mut EnumCtx) };
            if !unsafe { IsWindowVisible(hwnd).as_bool() } {
                return BOOL(1);
            }
            let kind = detect_core_file_manager_kind_win32(hwnd);
            if kind != CoreFileManagerKind::None && kind != CoreFileManagerKind::WindowsExplorer {
                c.found.push((hwnd, kind));
                if c.found.len() >= 12 {
                    return BOOL(0);
                }
            }
            BOOL(1)
        }
        let mut enum_ctx = EnumCtx { found: Vec::new() };
        unsafe {
            let _ = EnumWindows(Some(enum_top_cb), LPARAM(&mut enum_ctx as *mut _ as isize));
        }
        for (top_hwnd, core_kind) in enum_ctx.found {
            let items = resolve_single_manager_folder(top_hwnd, core_kind, prober);
            for (h, k, p) in items {
                if !p.is_empty() {
                    out.push((h, k, p));
                }
            }
        }

        out
    }

    pub(super) fn detect_active_folder_for_window_win32(
        raw_hwnd: usize,
        prober: &dyn SafePathProber,
    ) -> Option<String> {
        let hwnd = HWND(raw_hwnd as *mut c_void);
        if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
            return None;
        }
        let core_kind = detect_core_file_manager_kind_win32(hwnd);
        if core_kind == CoreFileManagerKind::None {
            t3k_warn!("ActiveFolderDetector: 未识别为受支持的文件管理器窗口");
            return None;
        }
        if core_kind == CoreFileManagerKind::WindowsExplorer {
            let all = collect_all_open_file_managers_win32(prober);
            return all
                .into_iter()
                .find(|(h, k, _)| *h == raw_hwnd && *k == FileManagerKind::WindowsExplorer)
                .map(|(_, _, p)| p);
        }
        let items = resolve_single_manager_folder(hwnd, core_kind, prober);
        items
            .into_iter()
            .find(|(h, _, _)| *h == raw_hwnd)
            .map(|(_, _, p)| p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_items_dir_uses_injected_lnk_resolver_without_direct_parser_coupling() {
        let base = std::env::temp_dir().join(format!(
            "t3k_win32_recent_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let dir = base.join("Recent");
        let sub_dir = base.join("TargetWorkspace");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(&sub_dir).unwrap();
        let lnk_file = dir.join("Workspace.lnk");
        std::fs::write(&lnk_file, b"LNK_TEST_STUB").unwrap();

        let sub_clone = sub_dir.clone();
        let local_resolver: LnkTargetResolver = Arc::new(move |p: &Path| {
            if p.file_name().and_then(|n| n.to_str()) == Some("Workspace.lnk") {
                Some(sub_clone.clone())
            } else {
                None
            }
        });

        let prober = SystemSafePathProber;
        let entries = collect_recent_items_from_dir(&dir, 10, &local_resolver, &prober);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].source, RecentFolderSource::RecentItems);
        assert!(entries[0].path.ends_with("TargetWorkspace"));

        let tracker = Win32ExplorerTracker::with_lnk_resolver(local_resolver);
        assert!(tracker.tracker().get_all_open_explorer_paths().is_empty());

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn arke_and_dopus_parsers_extract_active_folder_and_selection_cleanly() {
        let arke_json = r#"{
            "v": 1,
            "ok": true,
            "windows": [{
                "hwnd": "0x1234",
                "active": true,
                "tabs": [{
                    "active": true,
                    "panes": [{
                        "active": true,
                        "path": "D:/Work/ArkeRepo/",
                        "selection": ["Cargo.toml", "src/lib.rs"]
                    }]
                }]
            }]
        }"#;
        let arke = parse_arke_state_reply_json(arke_json, 0x1234);
        assert!(arke.valid);
        assert!(arke.matched_target_window);
        assert_eq!(arke.active_folder_utf8, r"D:\Work\ArkeRepo");
        assert_eq!(
            arke.active_selection_paths_utf8,
            vec![
                r"D:\Work\ArkeRepo\Cargo.toml".to_string(),
                r"D:\Work\ArkeRepo\src\lib.rs".to_string(),
            ]
        );

        let dopus_paths_xml = r#"<dopus>
            <lister hwnd="0x5678" active="1">
                <path active_tab="1" tab_state="1">D:\Projects\Tools3000</path>
                <path active_tab="0">C:\Temp</path>
            </lister>
        </dopus>"#;
        let dopus = parse_dopus_paths_xml(dopus_paths_xml, 0x5678);
        assert!(dopus.valid);
        assert_eq!(dopus.active_folder, r"D:\Projects\Tools3000");
        assert_eq!(dopus.all_open_folders.len(), 2);

        let dopus_sel_xml = r#"<dopus>
            <lister hwnd="0x5678" active="1">
                <tab active="1" tab_state="1" path="D:\Projects\Tools3000">
                    <item name="README.md" />
                </tab>
            </lister>
        </dopus>"#;
        let sels = parse_dopus_listsel_xml(dopus_sel_xml, 0x5678);
        assert_eq!(sels, vec![r"D:\Projects\Tools3000\README.md".to_string()]);
    }
}
