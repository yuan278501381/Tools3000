//! 已打开资源管理器 / DOpus / Total Commander 路径聚合追踪器与 Windows 最近位置解析器。
//!
//! 架构铁律：
//! - **100% 强制经 `t3k_system::safe_path` 探测**（严禁裸 `GetFileAttributesW` / `SHGetFileInfoW`），
//!   彻底防止 OneDrive 云占位符水化爆盘与 SMB 离线共享挂死；
//! - 完整移植 `ExplorerTracker` LRU 多管理器聚合去重与 `SystemRecentFolders` 越界安全二进制解析。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use t3k_system::safe_path::{
    PathMediaClass, ProbeStatus, SafePathProbeResult, SafeProbeOptions, classify_path_media,
    is_network_or_remote_media, probe_path_safe,
};

use crate::constants::{
    DIALOG_SAFE_PROBE_TIMEOUT_MS, MAX_LAST_VISITED_EXE_CHARS, MAX_MRU_INDICES,
    SHELL_LINK_CLSID_LE, SHELL_LINK_FLAG_HAS_ID_LIST, SHELL_LINK_HEADER_SIZE,
};
use crate::policy::{
    FileManagerKind, downgrade_archive_path_to_parent_dir, extract_directory_from_file_manager_text,
    resolve_quick_jump_directory_candidate,
};

/// 依赖倒置 `.lnk` 目标路径解析回调（由宿主组合根注入 `t3k_system::lnk_parser`，零循环依赖）。
pub type LnkTargetResolver = Arc<dyn Fn(&Path) -> Option<PathBuf> + Send + Sync>;

/// 依赖倒置路径探测抽象（默认生产实现直连 `t3k_system::safe_path::probe_path_safe`）。
pub trait SafePathProber: Send + Sync {
    fn probe(&self, path: &str, block_cloud_placeholder: bool) -> SafePathProbeResult;
}

/// 生产级安全路径探测器（100% 委托 `t3k_system::safe_path::probe_path_safe`）。
#[derive(Debug, Default)]
pub struct SystemSafePathProber;

impl SafePathProber for SystemSafePathProber {
    fn probe(&self, path: &str, block_cloud_placeholder: bool) -> SafePathProbeResult {
        let opts = SafeProbeOptions {
            timeout_ms: DIALOG_SAFE_PROBE_TIMEOUT_MS,
            block_cloud_placeholder,
            allow_elevated_mapped_drive_fallback: true,
            ..SafeProbeOptions::default()
        };
        probe_path_safe(Path::new(path), &opts)
    }
}

/// 单个已打开文件管理器窗口的路径快照。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OpenExplorerWindow {
    pub hwnd: usize,
    pub kind: FileManagerKind,
    pub raw_path: String,
    pub resolved_dir: String,
}

/// URL 百分号解码与 `file:///` 路径提取（零磁盘 I/O，兼容中文 UTF-8 编码与长路径）。
pub fn normalize_explorer_folder_path(raw_path: &str) -> String {
    let trimmed = raw_path.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let decoded = if let Some(rest) = trimmed
        .strip_prefix("file:///")
        .or_else(|| trimmed.strip_prefix("FILE:///"))
    {
        percent_decode_utf8(rest)
    } else if let Some(rest) = trimmed
        .strip_prefix("file://")
        .or_else(|| trimmed.strip_prefix("FILE://"))
    {
        format!(r"\\{}", percent_decode_utf8(rest))
    } else {
        trimmed.to_string()
    };

    let mut norm = decoded.replace('/', "\\");
    if let Some(stripped) = norm.strip_prefix(r"\\?\UNC\") {
        norm = format!(r"\\{stripped}");
    } else if let Some(stripped) = norm.strip_prefix(r"\\?\") {
        norm = stripped.to_string();
    }
    while norm.len() > 3 && norm.ends_with('\\') {
        norm.pop();
    }
    let bytes = norm.as_bytes();
    if bytes.len() == 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        norm.push('\\');
    }
    norm
}

fn percent_decode_utf8(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2]))
        {
            out.push((h << 4) | l);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[derive(Default)]
struct ExplorerTrackerState {
    active_monitoring: bool,
    recent_manager_hwnds: Vec<usize>,
    per_window_paths: HashMap<usize, OpenExplorerWindow>,
    aggregated_open_paths: Vec<String>,
}

/// 资源管理器 / DOpus / Total Commander 多源路径聚合追踪器。
pub struct ExplorerTracker {
    state: Mutex<ExplorerTrackerState>,
    prober: Arc<dyn SafePathProber>,
}

impl Default for ExplorerTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl ExplorerTracker {
    pub fn new() -> Self {
        Self::with_prober(Arc::new(SystemSafePathProber))
    }

    pub fn with_prober(prober: Arc<dyn SafePathProber>) -> Self {
        Self {
            state: Mutex::new(ExplorerTrackerState::default()),
            prober,
        }
    }

    pub fn set_active_monitoring(&self, active: bool) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.active_monitoring = active;
    }

    pub fn is_active_monitoring(&self) -> bool {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.active_monitoring
    }

    /// 记录受支持文件管理器窗口的最近激活顺序（LRU 队首最新）。
    pub fn notify_file_manager_activated(&self, hwnd: usize) {
        if hwnd == 0 {
            return;
        }
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.recent_manager_hwnds.retain(|&h| h != hwnd);
        guard.recent_manager_hwnds.insert(0, hwnd);
        if guard.recent_manager_hwnds.len() > 64 {
            guard.recent_manager_hwnds.truncate(64);
        }
    }

    /// 使用 `t3k_system::safe_path` 验证并规整单个文件管理器窗口上报的路径（自动跳过云占位符与离线网络盘）。
    pub fn validate_candidate_directory(&self, kind: FileManagerKind, raw_text: &str) -> Option<String> {
        let cleaned = match kind {
            FileManagerKind::WindowsExplorer => normalize_explorer_folder_path(raw_text),
            _ => {
                let extracted = extract_directory_from_file_manager_text(kind, raw_text);
                if extracted.is_empty() {
                    normalize_explorer_folder_path(raw_text)
                } else {
                    extracted
                }
            }
        };
        if cleaned.is_empty() {
            return None;
        }
        let cleaned = if kind == FileManagerKind::WinRar {
            downgrade_archive_path_to_parent_dir(&cleaned)
        } else {
            cleaned
        };
        if cleaned.is_empty() {
            return None;
        }

        // 100% 强制经 SafePathProber（生产走 t3k_system::safe_path::probe_path_safe），
        // block_cloud_placeholder = true 彻底杜绝 OneDrive 占位文件意外水化。
        let probe = self.prober.probe(&cleaned, true);
        match probe.status {
            ProbeStatus::Ok => {
                if probe.is_cloud_placeholder {
                    return None;
                }
                resolve_quick_jump_directory_candidate(
                    &probe.resolved_path,
                    probe.is_directory,
                    !probe.is_directory,
                )
            }
            ProbeStatus::CloudPlaceholderBlocked
            | ProbeStatus::NetworkTimeout
            | ProbeStatus::CircuitOpen
            | ProbeStatus::NotFound
            | ProbeStatus::AccessDenied
            | ProbeStatus::Error => None,
        }
    }

    /// 批量更新当前打开的 Explorer / DOpus / TC 窗口快照并完成快速去重聚合。
    pub fn update_open_windows(&self, windows: &[(usize, FileManagerKind, String)]) -> Vec<String> {
        let mut validated = HashMap::with_capacity(windows.len());
        let mut order = Vec::with_capacity(windows.len());
        for (hwnd, kind, raw) in windows {
            if let Some(dir) = self.validate_candidate_directory(*kind, raw) {
                validated.insert(
                    *hwnd,
                    OpenExplorerWindow {
                        hwnd: *hwnd,
                        kind: *kind,
                        raw_path: raw.clone(),
                        resolved_dir: dir,
                    },
                );
                order.push(*hwnd);
            }
        }

        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.per_window_paths = validated;

        let mut seen = HashSet::new();
        let mut aggregated = Vec::new();
        // 先按 LRU 激活顺序汇入，再按快照枚举顺序补齐
        for &hwnd in &guard.recent_manager_hwnds {
            if let Some(win) = guard.per_window_paths.get(&hwnd) {
                let key = folder_key(&win.resolved_dir);
                if !key.is_empty() && seen.insert(key) {
                    aggregated.push(win.resolved_dir.clone());
                }
            }
        }
        for hwnd in order {
            if let Some(win) = guard.per_window_paths.get(&hwnd) {
                let key = folder_key(&win.resolved_dir);
                if !key.is_empty() && seen.insert(key) {
                    aggregated.push(win.resolved_dir.clone());
                }
            }
        }
        guard.aggregated_open_paths = aggregated.clone();
        aggregated
    }

    /// 按 LRU 优先级返回当前最活跃文件管理器路径（O(1) 无阻塞快照读）。
    pub fn get_active_explorer_path(&self) -> Option<String> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        for &hwnd in &guard.recent_manager_hwnds {
            if let Some(win) = guard.per_window_paths.get(&hwnd) {
                return Some(win.resolved_dir.clone());
            }
        }
        guard.aggregated_open_paths.first().cloned()
    }

    /// 返回去重后的全部已打开文件管理器路径快照。
    pub fn get_all_open_explorer_paths(&self) -> Vec<String> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.aggregated_open_paths.clone()
    }

    /// O(1) 读取指定窗口的缓存目录路径。
    pub fn get_cached_path_for_window(&self, hwnd: usize) -> Option<String> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .per_window_paths
            .get(&hwnd)
            .map(|w| w.resolved_dir.clone())
    }
}

// ── SystemRecentFolders 纯解析与安全菜单聚合 ─────────────────────────────────

/// 「最近」菜单条目来源。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RecentFolderSource {
    ToolsAppMemory = 0,
    ToolsHistory = 1,
    AppLastVisited = 2,
    SavedOrOpenedFile = 3,
    #[default]
    RecentItems = 4,
}

/// 单条「最近」文件夹记录。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentFolderEntry {
    pub path: String,
    pub process_name: String,
    pub source: RecentFolderSource,
}

/// Windows 三类最近位置快照。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemRecentSnapshot {
    pub app_last_visited: Vec<RecentFolderEntry>,
    pub saved_or_opened: Vec<RecentFolderEntry>,
    pub recent_items: Vec<RecentFolderEntry>,
}

impl SystemRecentSnapshot {
    pub fn is_empty(&self) -> bool {
        self.app_last_visited.is_empty()
            && self.saved_or_opened.is_empty()
            && self.recent_items.is_empty()
    }
}

/// 「最近」菜单融合模型：当前应用上次位置在前，其余来源轮转去重。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecentFolderMenuModel {
    pub this_app: Vec<RecentFolderEntry>,
    pub recent: Vec<RecentFolderEntry>,
}

impl RecentFolderMenuModel {
    pub fn total_count(&self) -> usize {
        self.this_app.len() + self.recent.len()
    }
}

/// 解析 `MRUListEx`（小端 `u32` 数组，遇到 `0xFFFF_FFFF` 结束）。
pub fn parse_mru_list_ex(data: &[u8]) -> Vec<u32> {
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    let mut off = 0;
    while off + 4 <= data.len() && order.len() < MAX_MRU_INDICES {
        let index = u32::from_le_bytes([data[off], data[off + 1], data[off + 2], data[off + 3]]);
        if index == u32::MAX {
            break;
        }
        if seen.insert(index) {
            order.push(index);
        }
        off += 4;
    }
    order
}

/// 校验 `ITEMIDLIST` 结构完整（各 `SHITEMID` 不越界且以 2 字节 `0` 结尾），返回含结束符字节数。
pub fn valid_id_list_size(data: &[u8]) -> usize {
    let mut off = 0;
    while off + 2 <= data.len() {
        let cb = u16::from_le_bytes([data[off], data[off + 1]]) as usize;
        if cb == 0 {
            return off + 2;
        }
        if cb < 2 || cb > data.len() - off {
            return 0;
        }
        off += cb;
    }
    0
}

/// 拆分 `LastVisitedPidlMRU` 二进制值：`UTF-16` 可执行文件名 + 紧随其后的 `PIDL` 偏移。
pub fn split_last_visited_value(data: &[u8]) -> Option<(String, usize)> {
    let mut units = Vec::new();
    let mut off = 0;
    let mut terminated = false;
    while off + 2 <= data.len() && units.len() <= MAX_LAST_VISITED_EXE_CHARS {
        let unit = u16::from_le_bytes([data[off], data[off + 1]]);
        if unit == 0 {
            terminated = true;
            break;
        }
        units.push(unit);
        off += 2;
    }
    if !terminated || units.is_empty() || units.len() > MAX_LAST_VISITED_EXE_CHARS {
        return None;
    }
    let id_list_offset = (units.len() + 1) * 2;
    if id_list_offset >= data.len() || valid_id_list_size(&data[id_list_offset..]) == 0 {
        return None;
    }
    let exe_name = String::from_utf16_lossy(&units);
    Some((exe_name, id_list_offset))
}

/// MS-SHLLINK `.lnk` 头部解析结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShellLinkIdListSlice {
    pub offset: usize,
    pub length: usize,
    pub target_attributes: u32,
}

/// 在 `.lnk`（MS-SHLLINK）中定位 `LinkTargetIDList` 并提取目标属性（越界安全）。
pub fn find_shell_link_id_list(data: &[u8]) -> Option<ShellLinkIdListSlice> {
    if data.len() < SHELL_LINK_HEADER_SIZE + 2 {
        return None;
    }
    let header_size = u32::from_le_bytes([data[0], data[1], data[2], data[3]]) as usize;
    if header_size != SHELL_LINK_HEADER_SIZE {
        return None;
    }
    if data[4..20] != SHELL_LINK_CLSID_LE {
        return None;
    }
    let flags = u32::from_le_bytes([data[0x14], data[0x15], data[0x16], data[0x17]]);
    if (flags & SHELL_LINK_FLAG_HAS_ID_LIST) == 0 {
        return None;
    }
    let id_list_size =
        u16::from_le_bytes([data[SHELL_LINK_HEADER_SIZE], data[SHELL_LINK_HEADER_SIZE + 1]])
            as usize;
    let id_list_offset = SHELL_LINK_HEADER_SIZE + 2;
    if id_list_size < 2 || id_list_size > data.len() - id_list_offset {
        return None;
    }
    if valid_id_list_size(&data[id_list_offset..id_list_offset + id_list_size]) == 0 {
        return None;
    }
    let target_attributes = u32::from_le_bytes([data[0x18], data[0x19], data[0x1A], data[0x1B]]);
    Some(ShellLinkIdListSlice {
        offset: id_list_offset,
        length: id_list_size,
        target_attributes,
    })
}

/// 进程名比较（忽略目录与 ASCII 大小写）。
pub fn same_process_name(a: &str, b: &str) -> bool {
    let xa = a.rsplit_once(['\\', '/']).map_or(a, |(_, f)| f);
    let xb = b.rsplit_once(['\\', '/']).map_or(b, |(_, f)| f);
    !xa.is_empty() && xa.eq_ignore_ascii_case(xb)
}

/// 去重键：统一反斜杠、去除末尾分隔符（保留盘符根）、小写化。
pub fn folder_key(utf8_path: &str) -> String {
    let mut s = utf8_path.replace('/', "\\").to_lowercase();
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

/// 由路径提取父目录（`"C:\\a\\b.txt"` -> `"C:\\a"`，`"C:\\b.txt"` -> `"C:\\"`，UNC 根返回 `None`）。
pub fn parent_folder(utf8_path: &str) -> Option<String> {
    let mut s = utf8_path.to_string();
    while s.len() > 3 && (s.ends_with('\\') || s.ends_with('/')) {
        s.pop();
    }
    let pos = s.rfind(['\\', '/'])?;
    let bytes = s.as_bytes();
    let is_unc = bytes.len() >= 2
        && (bytes[0] == b'\\' || bytes[0] == b'/')
        && (bytes[1] == b'\\' || bytes[1] == b'/');
    if is_unc {
        let seps = s[2..pos].chars().filter(|&c| c == '\\' || c == '/').count();
        if seps == 0 {
            return None;
        }
        return Some(s[..pos].to_string());
    }
    if bytes.len() >= 2 && bytes[1] == b':' {
        if bytes.len() <= 3 {
            return None;
        }
        if pos == 2 {
            return Some(s[..3].to_string());
        }
    }
    if pos < 2 {
        return None;
    }
    Some(s[..pos].to_string())
}

/// 合并 Tools3000 记忆与 Windows 最近位置，轮转去重生成「最近」菜单模型。
pub fn build_recent_menu_model(
    current_process: &str,
    tools_app_memory_path: &str,
    tools_history: &[String],
    system: &SystemRecentSnapshot,
    max_recent: usize,
) -> RecentFolderMenuModel {
    let mut model = RecentFolderMenuModel::default();
    let mut seen = HashSet::new();

    let mut push_unique = |dst: &mut Vec<RecentFolderEntry>, entry: RecentFolderEntry| -> bool {
        if entry.path.is_empty() {
            return false;
        }
        let key = folder_key(&entry.path);
        if key.is_empty() || !seen.insert(key) {
            return false;
        }
        dst.push(entry);
        true
    };

    if !tools_app_memory_path.is_empty() {
        push_unique(
            &mut model.this_app,
            RecentFolderEntry {
                path: tools_app_memory_path.to_string(),
                process_name: current_process.to_string(),
                source: RecentFolderSource::ToolsAppMemory,
            },
        );
    }

    let mut other_apps = Vec::new();
    for entry in &system.app_last_visited {
        if !current_process.is_empty() && same_process_name(&entry.process_name, current_process) {
            push_unique(&mut model.this_app, entry.clone());
        } else {
            other_apps.push(entry.clone());
        }
    }

    let history: Vec<RecentFolderEntry> = tools_history
        .iter()
        .map(|p| RecentFolderEntry {
            path: p.clone(),
            process_name: String::new(),
            source: RecentFolderSource::ToolsHistory,
        })
        .collect();

    let sources: [&[RecentFolderEntry]; 4] = [
        &history,
        &other_apps,
        &system.saved_or_opened,
        &system.recent_items,
    ];
    let mut cursor = [0usize; 4];

    while model.recent.len() < max_recent {
        let mut consumed_any = false;
        for (i, list) in sources.iter().enumerate() {
            if model.recent.len() >= max_recent {
                break;
            }
            while cursor[i] < list.len() {
                consumed_any = true;
                let item = list[cursor[i]].clone();
                cursor[i] += 1;
                if push_unique(&mut model.recent, item) {
                    break;
                }
            }
        }
        if !consumed_any {
            break;
        }
    }
    model
}

/// 使用 `t3k_system::safe_path` 安全校验最近文件夹可用性（绝不触发网络 I/O 挂起或云占位水化）。
pub fn looks_available_safe(utf8_folder: &str, prober: &dyn SafePathProber) -> bool {
    if utf8_folder.trim().is_empty() {
        return false;
    }
    let media = classify_path_media(utf8_folder);
    // UNC / 映射网络盘 / WSL / 光驱不主动触碰磁盘，避免菜单弹出挂起
    if is_network_or_remote_media(media) || media == PathMediaClass::CdRom {
        return true;
    }
    if matches!(
        media,
        PathMediaClass::LocalFixed | PathMediaClass::RamDisk | PathMediaClass::Removable
    ) {
        let res = prober.probe(utf8_folder, true);
        return res.is_accessible_directory();
    }
    false
}
