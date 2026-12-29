//! 外部文件夹后台实时监控引擎：安全扫描 (`SafePathProber` + 真实 FILETIME)、
//! 内存目录树 (`FolderTreeState`)、Overlapped `ReadDirectoryChangesW` + 300ms 防抖
//! `folderIndexDelta`、定时重扫 (`rescanIntervalMinutes`) 与 `WM_DEVICECHANGE` 设备插拔监听。
//!
//! 严格对照原 C++ `src/search/UserFolderIndexWorker.cpp`：
//! - 扫描全链路遵守 `SafePathProber`（防云占位水化与 SMB 假死），跳过重解析点防 NAS 符号链接环路；
//! - 实时监听采用 Overlapped `ReadDirectoryChangesW`，变更经 300ms 防抖批合并后以 `<= 384 KiB`
//!   分块推送 `folderIndexDelta`，并同步落盘 `T3KFIDX1` 快照；
//! - 断网/断盘时严禁清空历史索引，保持 `offline_cached` 并指数退避重连，设备到达时立刻唤醒清零退避。

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use serde_json::{Value, json};
use t3k_system::safe_path::{ProbeStatus, is_cloud_placeholder_attributes, is_network_offline_win32_error};

use crate::catalog::SearchSafePathProber;
use crate::constants::MAX_FOLDER_CHUNK_PAYLOAD_BYTES;
use crate::folder_worker::{
    ExternalFolderRecord, ExternalFolderSnapshot, FolderIndexPipeSender, IndexedFolderConfig,
    IndexedFolderStatus, build_folder_index_begin_payload, build_folder_index_chunk_payloads,
    build_folder_index_commit_payload, encode_compact_external_record_json, load_folder_snapshot,
    monotonic_tick_ms, save_folder_snapshot, snapshot_path_for_folder,
};

pub const DEFAULT_DELTA_DEBOUNCE_MS: u64 = 300;
const RECONNECT_BACKOFF_MS: &[u32] = &[5_000, 15_000, 30_000, 60_000, 120_000];
const MAX_DELTA_DELETES_PER_FRAME: usize = 4_000;
const MAX_DELTA_UPSERTS_PER_FRAME: usize = 2_000;
const ATTR_DIRECTORY: u32 = 0x0000_0010;
const ATTR_REPARSE_POINT: u32 = 0x0000_0400;

fn current_epoch_seconds() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(windows)]
fn to_win32_long_path_wide(raw: &str) -> Vec<u16> {
    let long = if raw.starts_with(r"\\?\") {
        raw.to_string()
    } else if let Some(rest) = raw.strip_prefix(r"\\") {
        format!(r"\\?\UNC\{rest}")
    } else if raw.len() >= 3 && raw.as_bytes()[1] == b':' {
        format!(r"\\?\{raw}")
    } else {
        raw.to_string()
    };
    long.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
fn filetime_to_u64(ft: windows::Win32::Foundation::FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

fn normalize_relative_path(raw: &str) -> String {
    let mut parts = Vec::new();
    for seg in raw.split(['\\', '/']) {
        let t = seg.trim();
        if t.is_empty() || t == "." || t == ".." {
            continue;
        }
        parts.push(t);
    }
    parts.join("\\")
}

/// 内存目录树状态（支持路径 -> 稳定 ID 映射、子树删除与增量合并）。
#[derive(Default)]
pub struct FolderTreeState {
    next_id: u64,
    by_rel_lower: HashMap<String, u64>,
    by_id: HashMap<u64, ExternalFolderRecord>,
    id_to_rel_lower: HashMap<u64, String>,
    children_of: HashMap<u64, HashSet<u64>>,
}

impl FolderTreeState {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            by_rel_lower: HashMap::new(),
            by_id: HashMap::new(),
            id_to_rel_lower: HashMap::new(),
            children_of: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    pub fn find_id_by_rel_path(&self, rel: &str) -> Option<u64> {
        let key = normalize_relative_path(rel).to_ascii_lowercase();
        self.by_rel_lower.get(&key).copied()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_path(
        &mut self,
        rel_path: &str,
        parent_id: u64,
        file_name: String,
        is_directory: bool,
        attributes: u32,
        file_size: u64,
        creation_time: u64,
        last_write_time: u64,
    ) -> ExternalFolderRecord {
        let norm_rel = normalize_relative_path(rel_path);
        let key = norm_rel.to_ascii_lowercase();
        let id = if let Some(&existing) = self.by_rel_lower.get(&key) {
            existing
        } else {
            let assigned = self.next_id.max(1);
            self.next_id = assigned.saturating_add(1);
            self.by_rel_lower.insert(key.clone(), assigned);
            self.id_to_rel_lower.insert(assigned, key);
            assigned
        };
        if let Some(prev) = self.by_id.get(&id)
            && prev.parent_id != parent_id
            && let Some(old_set) = self.children_of.get_mut(&prev.parent_id)
        {
            old_set.remove(&id);
        }
        let rec = ExternalFolderRecord {
            id,
            parent_id,
            file_name,
            is_directory,
            attributes,
            file_size: if is_directory { 0 } else { file_size },
            creation_time,
            last_write_time,
        };
        self.by_id.insert(id, rec.clone());
        self.children_of.entry(parent_id).or_default().insert(id);
        rec
    }

    pub fn ensure_ancestors_exist(
        &mut self,
        rel_path: &str,
        out_upserts: &mut Vec<ExternalFolderRecord>,
    ) -> u64 {
        let norm = normalize_relative_path(rel_path);
        let segs: Vec<&str> = norm.split('\\').collect();
        if segs.len() <= 1 {
            return 0;
        }
        let mut parent_id = 0u64;
        let mut cur_rel = String::new();
        for &seg in &segs[..segs.len() - 1] {
            if !cur_rel.is_empty() {
                cur_rel.push('\\');
            }
            cur_rel.push_str(seg);
            if let Some(existing) = self.find_id_by_rel_path(&cur_rel) {
                parent_id = existing;
            } else {
                let rec = self.upsert_path(
                    &cur_rel,
                    parent_id,
                    seg.to_string(),
                    true,
                    ATTR_DIRECTORY,
                    0,
                    0,
                    0,
                );
                parent_id = rec.id;
                out_upserts.push(rec);
            }
        }
        parent_id
    }

    pub fn erase_subtree_by_rel_path(&mut self, rel_path: &str, out_deletes: &mut Vec<u64>) {
        let Some(root_id) = self.find_id_by_rel_path(rel_path) else {
            return;
        };
        let mut queue = VecDeque::new();
        queue.push_back(root_id);
        while let Some(id) = queue.pop_front() {
            if let Some(children) = self.children_of.remove(&id) {
                for child_id in children {
                    queue.push_back(child_id);
                }
            }
            if let Some(rec) = self.by_id.remove(&id)
                && let Some(sibs) = self.children_of.get_mut(&rec.parent_id)
            {
                sibs.remove(&id);
            }
            if let Some(rel_low) = self.id_to_rel_lower.remove(&id) {
                self.by_rel_lower.remove(&rel_low);
            }
            out_deletes.push(id);
        }
    }

    pub fn load_from_snapshot(&mut self, records: &[ExternalFolderRecord]) {
        *self = Self::new();
        let mut id_map: HashMap<u64, &ExternalFolderRecord> = HashMap::with_capacity(records.len());
        let mut max_id = 0u64;
        for rec in records {
            if rec.id == 0 || rec.file_name.is_empty() {
                continue;
            }
            max_id = max_id.max(rec.id);
            id_map.insert(rec.id, rec);
        }
        self.next_id = max_id.saturating_add(1).max(1);

        let mut path_cache: HashMap<u64, String> = HashMap::with_capacity(records.len());
        for rec in records {
            if rec.id == 0 || rec.file_name.is_empty() {
                continue;
            }
            let mut chain = Vec::new();
            let mut cur = Some(rec);
            let mut depth = 0usize;
            while let Some(node) = cur {
                if depth > 64 {
                    break;
                }
                depth += 1;
                if let Some(cached) = path_cache.get(&node.id) {
                    chain.push(cached.clone());
                    break;
                }
                chain.push(node.file_name.clone());
                if node.parent_id == 0 {
                    break;
                }
                cur = id_map.get(&node.parent_id).copied();
            }
            chain.reverse();
            let rel = normalize_relative_path(&chain.join("\\"));
            let rel_low = rel.to_ascii_lowercase();
            path_cache.insert(rec.id, rel);
            self.by_rel_lower.insert(rel_low.clone(), rec.id);
            self.id_to_rel_lower.insert(rec.id, rel_low);
            self.by_id.insert(rec.id, rec.clone());
            self.children_of.entry(rec.parent_id).or_default().insert(rec.id);
        }
    }

    pub fn export_records(&self) -> Vec<ExternalFolderRecord> {
        let mut list: Vec<ExternalFolderRecord> = self.by_id.values().cloned().collect();
        list.sort_by_key(|r| r.id);
        list
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScanOutcome {
    Succeeded,
    NetworkLost,
    Aborted,
}

/// 经 `SearchSafePathProber` 校验目录连通性并扫描全部记录（带真实 `creation_time`/`last_write_time`、
/// 跳过云占位与重解析点环路）。
pub fn scan_directory_records_safe(
    root: &Path,
    prober: &dyn SearchSafePathProber,
    max_records: usize,
    stop_flag: Option<&AtomicBool>,
) -> Result<Vec<ExternalFolderRecord>, String> {
    let root_str = root.to_string_lossy().to_string();
    let probe = prober.probe(&root_str, true);
    if probe.status != ProbeStatus::Ok || !probe.is_directory {
        return Err(format!("folder unreachable or blocked ({:?})", probe.status));
    }
    let mut tree = FolderTreeState::new();
    let mut err_out = String::new();
    let is_network = root_str.starts_with(r"\\");
    match scan_tree_into_state(
        &root_str,
        is_network,
        max_records,
        stop_flag,
        None,
        &mut tree,
        &mut err_out,
    ) {
        ScanOutcome::Succeeded => Ok(tree.export_records()),
        ScanOutcome::Aborted => Err("scan aborted".to_string()),
        ScanOutcome::NetworkLost => Err(if err_out.is_empty() {
            "network lost during scan".to_string()
        } else {
            err_out
        }),
    }
}

#[cfg(windows)]
fn scan_tree_into_state(
    root_path: &str,
    is_network_drive: bool,
    max_records: usize,
    stop_flag: Option<&AtomicBool>,
    progress_counter: Option<&AtomicU64>,
    out_tree: &mut FolderTreeState,
    out_err: &mut String,
) -> ScanOutcome {
    use windows::Win32::Foundation::{
        ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, ERROR_NOT_SUPPORTED, GetLastError,
    };
    use windows::Win32::Storage::FileSystem::{
        FIND_FIRST_EX_FLAGS, FIND_FIRST_EX_LARGE_FETCH, FindClose, FindExInfoBasic,
        FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, WIN32_FIND_DATAW,
    };
    use windows::core::PCWSTR;

    let mut base = root_path.trim().replace('/', "\\");
    if !base.ends_with('\\') {
        base.push('\\');
    }
    let mut queue: VecDeque<(String, u64)> = VecDeque::new();
    queue.push_back((String::new(), 0));
    let mut use_large_fetch = true;
    let mut scanned = 0u64;
    let mut dirs_visited = 0u64;

    while let Some((cur_rel, cur_id)) = queue.pop_front() {
        if stop_flag.is_some_and(|s| s.load(Ordering::Acquire)) {
            return ScanOutcome::Aborted;
        }
        if out_tree.len() >= max_records {
            break;
        }
        let dir_full = if cur_rel.is_empty() {
            base.clone()
        } else {
            format!("{base}{cur_rel}\\")
        };
        let pattern = to_win32_long_path_wide(&format!("{dir_full}*"));
        let mut ffd = WIN32_FIND_DATAW::default();
        let flags = if use_large_fetch {
            FIND_FIRST_EX_LARGE_FETCH
        } else {
            FIND_FIRST_EX_FLAGS(0)
        };
        let mut h_find_res = unsafe {
            FindFirstFileExW(
                PCWSTR(pattern.as_ptr()),
                FindExInfoBasic,
                (&mut ffd as *mut WIN32_FIND_DATAW).cast(),
                FindExSearchNameMatch,
                None,
                flags,
            )
        };
        if h_find_res.is_err() && use_large_fetch {
            let err = unsafe { GetLastError() };
            if err == ERROR_INVALID_PARAMETER || err == ERROR_NOT_SUPPORTED {
                use_large_fetch = false;
                h_find_res = unsafe {
                    FindFirstFileExW(
                        PCWSTR(pattern.as_ptr()),
                        FindExInfoBasic,
                        (&mut ffd as *mut WIN32_FIND_DATAW).cast(),
                        FindExSearchNameMatch,
                        None,
                        FIND_FIRST_EX_FLAGS(0),
                    )
                };
            }
        }
        let Ok(h_find) = h_find_res else {
            let final_err = unsafe { GetLastError() }.0;
            if cur_id == 0 && is_network_offline_win32_error(final_err) {
                *out_err = format!("scan_root_err_{final_err}");
                return ScanOutcome::NetworkLost;
            }
            if is_network_drive && is_network_offline_win32_error(final_err) {
                *out_err = format!("scan_net_err_{final_err}");
                return ScanOutcome::NetworkLost;
            }
            continue;
        };

        loop {
            if stop_flag.is_some_and(|s| s.load(Ordering::Acquire)) {
                unsafe {
                    let _ = FindClose(h_find);
                }
                return ScanOutcome::Aborted;
            }
            if out_tree.len() >= max_records {
                break;
            }
            let name_len = ffd
                .cFileName
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(ffd.cFileName.len());
            let name = String::from_utf16_lossy(&ffd.cFileName[..name_len]);
            if name != "." && name != ".." && !name.is_empty() {
                let attrs = ffd.dwFileAttributes;
                let is_dir = (attrs & ATTR_DIRECTORY) != 0;
                let is_reparse = (attrs & ATTR_REPARSE_POINT) != 0;
                // 跳过云占位文件（严防触碰水化）与重解析点符号链接
                if !is_cloud_placeholder_attributes(attrs) && !(is_dir && is_reparse) {
                    let child_rel = if cur_rel.is_empty() {
                        name.clone()
                    } else {
                        format!("{cur_rel}\\{name}")
                    };
                    let f_size = if is_dir {
                        0
                    } else {
                        ((ffd.nFileSizeHigh as u64) << 32) | (ffd.nFileSizeLow as u64)
                    };
                    let rec = out_tree.upsert_path(
                        &child_rel,
                        cur_id,
                        name,
                        is_dir,
                        attrs,
                        f_size,
                        filetime_to_u64(ffd.ftCreationTime),
                        filetime_to_u64(ffd.ftLastWriteTime),
                    );
                    scanned += 1;
                    if is_dir && !is_reparse {
                        queue.push_back((child_rel, rec.id));
                    }
                    if let Some(counter) = progress_counter
                        && (scanned & 0x3FF) == 0
                    {
                        counter.store(scanned, Ordering::Release);
                    }
                }
            }

            if unsafe { FindNextFileW(h_find, &mut ffd) }.is_err() {
                let loop_err = unsafe { GetLastError() };
                if loop_err != ERROR_NO_MORE_FILES
                    && is_network_drive
                    && is_network_offline_win32_error(loop_err.0)
                {
                    unsafe {
                        let _ = FindClose(h_find);
                    }
                    *out_err = format!("scan_next_err_{}", loop_err.0);
                    return ScanOutcome::NetworkLost;
                }
                break;
            }
        }
        unsafe {
            let _ = FindClose(h_find);
        }

        dirs_visited += 1;
        if is_network_drive {
            if (dirs_visited & 0x0F) == 0 {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        } else if (dirs_visited & 0x3F) == 0 {
            std::thread::yield_now();
        }
    }
    if let Some(counter) = progress_counter {
        counter.store(scanned, Ordering::Release);
    }
    ScanOutcome::Succeeded
}

#[cfg(not(windows))]
fn scan_tree_into_state(
    root_path: &str,
    _is_network_drive: bool,
    max_records: usize,
    stop_flag: Option<&AtomicBool>,
    progress_counter: Option<&AtomicU64>,
    out_tree: &mut FolderTreeState,
    _out_err: &mut String,
) -> ScanOutcome {
    let mut queue: VecDeque<(PathBuf, String, u64)> = VecDeque::new();
    queue.push_back((PathBuf::from(root_path), String::new(), 0));
    let mut scanned = 0u64;
    while let Some((dir, cur_rel, cur_id)) = queue.pop_front() {
        if stop_flag.is_some_and(|s| s.load(Ordering::Acquire)) {
            return ScanOutcome::Aborted;
        }
        if out_tree.len() >= max_records {
            break;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for ent in rd.flatten() {
            if out_tree.len() >= max_records {
                break;
            }
            let Ok(ft) = ent.file_type() else { continue };
            if ft.is_symlink() {
                continue;
            }
            let is_dir = ft.is_dir();
            let name = ent.file_name().to_string_lossy().to_string();
            if name.is_empty() {
                continue;
            }
            let child_rel = if cur_rel.is_empty() {
                name.clone()
            } else {
                format!("{cur_rel}\\{name}")
            };
            let size = if is_dir {
                0
            } else {
                ent.metadata().map(|m| m.len()).unwrap_or(0)
            };
            let rec = out_tree.upsert_path(
                &child_rel,
                cur_id,
                name,
                is_dir,
                if is_dir { ATTR_DIRECTORY } else { 0x80 },
                size,
                0,
                0,
            );
            scanned += 1;
            if is_dir {
                queue.push_back((ent.path(), child_rel, rec.id));
            }
        }
    }
    if let Some(counter) = progress_counter {
        counter.store(scanned, Ordering::Release);
    }
    ScanOutcome::Succeeded
}

/// 分块推送增量 `folderIndexDelta`（严格遵守单帧 JSON `<= 384 KiB`）。
pub fn push_chunked_delta_to_service(
    sender: &dyn FolderIndexPipeSender,
    cfg: &IndexedFolderConfig,
    volume_key: &str,
    deletes: &[u64],
    upserts: &[ExternalFolderRecord],
    sync_epoch: u64,
    stop_flag: &AtomicBool,
) -> bool {
    if deletes.is_empty() && upserts.is_empty() {
        return true;
    }
    let mut del_idx = 0usize;
    let mut ups_idx = 0usize;
    while del_idx < deletes.len() || ups_idx < upserts.len() {
        if stop_flag.load(Ordering::Acquire) {
            return false;
        }
        let mut del_arr = Vec::new();
        let mut ups_arr = Vec::new();
        let mut est_bytes = 256usize + volume_key.len();

        while del_idx < deletes.len()
            && est_bytes + 24 < MAX_FOLDER_CHUNK_PAYLOAD_BYTES
            && del_arr.len() < MAX_DELTA_DELETES_PER_FRAME
        {
            del_arr.push(deletes[del_idx]);
            del_idx += 1;
            est_bytes += 20;
        }
        while ups_idx < upserts.len() && ups_arr.len() < MAX_DELTA_UPSERTS_PER_FRAME {
            let rec = &upserts[ups_idx];
            let encoded = encode_compact_external_record_json(rec);
            let row_bytes = serde_json::to_vec(&encoded).map(|v| v.len() + 1).unwrap_or(128);
            if (!ups_arr.is_empty() || !del_arr.is_empty())
                && est_bytes + row_bytes > MAX_FOLDER_CHUNK_PAYLOAD_BYTES
            {
                break;
            }
            ups_arr.push(encoded);
            est_bytes += row_bytes;
            ups_idx += 1;
        }

        let payload = json!({
            "action": "folderIndexDelta",
            "folderId": cfg.id,
            "volumeKey": volume_key,
            "rootPath": cfg.path,
            "displayLabel": cfg.display_label,
            "remoteUnc": cfg.remote_unc,
            "isNetworkDrive": cfg.is_network_drive,
            "online": true,
            "lastSyncEpochSec": sync_epoch,
            "deletes": del_arr,
            "upserts": ups_arr,
        });
        match sender.send_request(&payload) {
            Ok(resp) if resp.get("success").and_then(Value::as_bool).unwrap_or(true) => {}
            _ => return false,
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn push_full_tree_to_service(
    sender: &dyn FolderIndexPipeSender,
    cfg: &IndexedFolderConfig,
    volume_key: &str,
    records: &[ExternalFolderRecord],
    online: bool,
    sync_epoch: u64,
    sync_token: u64,
    stop_flag: &AtomicBool,
) -> bool {
    let begin = build_folder_index_begin_payload(cfg, volume_key, sync_token, records.len());
    if sender.send_request(&begin).is_err() {
        return false;
    }
    let chunks = build_folder_index_chunk_payloads(volume_key, sync_token, records);
    for chunk in chunks {
        if stop_flag.load(Ordering::Acquire) {
            return false;
        }
        if sender.send_request(&chunk).is_err() {
            return false;
        }
    }
    let commit = build_folder_index_commit_payload(volume_key, sync_token, online, sync_epoch);
    sender.send_request(&commit).is_ok()
}

/// 单个受控外部文件夹的后台监听运行实例。
pub(crate) struct FolderRuntime {
    pub volume_key: String,
    pub config: Mutex<IndexedFolderConfig>,
    pub stop_requested: AtomicBool,
    pub manual_sync_requested: AtomicBool,
    pub device_changed_requested: AtomicBool,
    pub scanned_live: AtomicU64,
    wake_event_raw: AtomicIsize,
    worker_thread: Mutex<Option<JoinHandle<()>>>,
}

impl FolderRuntime {
    pub fn spawn(
        volume_key: String,
        cfg: IndexedFolderConfig,
        statuses: Arc<Mutex<HashMap<String, IndexedFolderStatus>>>,
        snapshot_dir: Option<PathBuf>,
        prober: Arc<dyn SearchSafePathProber>,
        sender: Arc<dyn FolderIndexPipeSender>,
        debounce_ms: u64,
    ) -> Arc<Self> {
        let wake_event_raw = create_wake_event_raw();
        let rt = Arc::new(Self {
            volume_key: volume_key.clone(),
            config: Mutex::new(cfg),
            stop_requested: AtomicBool::new(false),
            manual_sync_requested: AtomicBool::new(false),
            device_changed_requested: AtomicBool::new(false),
            scanned_live: AtomicU64::new(0),
            wake_event_raw: AtomicIsize::new(wake_event_raw),
            worker_thread: Mutex::new(None),
        });
        let rt_bg = Arc::clone(&rt);
        let thread_name = format!(
            "t3k-folder-mon-{}",
            volume_key.chars().take(12).collect::<String>()
        );
        if let Ok(handle) = std::thread::Builder::new().name(thread_name).spawn(move || {
            run_folder_monitor_loop(
                &rt_bg,
                &statuses,
                snapshot_dir.as_deref(),
                prober.as_ref(),
                sender.as_ref(),
                debounce_ms,
            );
        }) {
            *rt.worker_thread.lock().unwrap_or_else(|e| e.into_inner()) = Some(handle);
        }
        rt
    }

    pub fn update_config(&self, cfg: IndexedFolderConfig) {
        *self.config.lock().unwrap_or_else(|e| e.into_inner()) = cfg;
        self.signal_wake();
    }

    pub fn signal_wake(&self) {
        #[cfg(windows)]
        {
            use std::ffi::c_void;
            use windows::Win32::Foundation::HANDLE;
            use windows::Win32::System::Threading::SetEvent;
            let raw = self.wake_event_raw.load(Ordering::Acquire);
            if raw != 0 {
                unsafe {
                    let _ = SetEvent(HANDLE(raw as *mut c_void));
                }
            }
        }
    }

    pub fn stop_and_join(&self) {
        self.stop_requested.store(true, Ordering::Release);
        self.signal_wake();
        if let Some(handle) = self
            .worker_thread
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            && handle.thread().id() != std::thread::current().id()
        {
            let _ = handle.join();
        }
        #[cfg(windows)]
        {
            use std::ffi::c_void;
            use windows::Win32::Foundation::{CloseHandle, HANDLE};
            let raw = self.wake_event_raw.swap(0, Ordering::AcqRel);
            if raw != 0 {
                unsafe {
                    let _ = CloseHandle(HANDLE(raw as *mut c_void));
                }
            }
        }
    }
}

impl Drop for FolderRuntime {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

fn create_wake_event_raw() -> isize {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::CreateEventW;
        use windows::core::PCWSTR;
        unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map(|h| h.0 as isize)
            .unwrap_or(0)
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[allow(clippy::too_many_arguments)]
fn update_shared_status(
    statuses: &Mutex<HashMap<String, IndexedFolderStatus>>,
    volume_key: &str,
    cfg: &IndexedFolderConfig,
    online: bool,
    has_cached: bool,
    phase: &str,
    scanned_count: u64,
    file_count: u64,
    last_sync_epoch_sec: u64,
    last_error: &str,
) {
    let mut guard = statuses.lock().unwrap_or_else(|e| e.into_inner());
    let st = guard.entry(volume_key.to_string()).or_default();
    st.id = cfg.id.clone();
    st.volume_key = volume_key.to_string();
    st.path = cfg.path.clone();
    st.display_label = cfg.display_label.clone();
    st.remote_unc = cfg.remote_unc.clone();
    st.is_network_drive = cfg.is_network_drive;
    st.enabled = cfg.enabled;
    st.monitor_changes = cfg.monitor_changes;
    st.rescan_interval_minutes = cfg.rescan_interval_minutes;
    st.online = online;
    st.has_cached_index = has_cached;
    st.phase = phase.to_string();
    st.scanned_count = scanned_count;
    st.file_count = file_count;
    st.last_sync_epoch_sec = last_sync_epoch_sec;
    st.last_error = last_error.to_string();
}

#[cfg(windows)]
fn reconcile_pending_rel_paths(
    cfg: &IndexedFolderConfig,
    prober: &dyn SearchSafePathProber,
    tree: &mut FolderTreeState,
    rel_paths: &[String],
    stop_flag: &AtomicBool,
    out_deletes: &mut Vec<u64>,
    out_upserts: &mut Vec<ExternalFolderRecord>,
) -> bool {
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, GetLastError};
    use windows::Win32::Storage::FileSystem::{
        GetFileAttributesExW, GetFileExInfoStandard, WIN32_FILE_ATTRIBUTE_DATA,
    };
    use windows::core::PCWSTR;

    let mut base = cfg.path.trim().replace('/', "\\");
    if !base.ends_with('\\') {
        base.push('\\');
    }

    let mut dedup = HashSet::new();
    let mut unique = Vec::new();
    for raw in rel_paths {
        let norm = normalize_relative_path(raw);
        if norm.is_empty() {
            continue;
        }
        if dedup.insert(norm.to_ascii_lowercase()) {
            unique.push(norm);
        }
    }
    unique.sort_by_key(String::len);

    for rel in unique {
        if stop_flag.load(Ordering::Acquire) {
            return false;
        }
        let full_str = format!("{base}{rel}");
        let full_w = to_win32_long_path_wide(&full_str);
        let mut attr = WIN32_FILE_ATTRIBUTE_DATA::default();
        let ok = unsafe {
            GetFileAttributesExW(
                PCWSTR(full_w.as_ptr()),
                GetFileExInfoStandard,
                (&mut attr as *mut WIN32_FILE_ATTRIBUTE_DATA).cast(),
            )
        };
        if ok.is_err() {
            let err = unsafe { GetLastError() };
            if err == ERROR_FILE_NOT_FOUND || err == ERROR_PATH_NOT_FOUND {
                if cfg.is_network_drive {
                    let root_probe = prober.probe(&cfg.path, true);
                    if root_probe.status != ProbeStatus::Ok {
                        return true;
                    }
                }
                tree.erase_subtree_by_rel_path(&rel, out_deletes);
            } else if is_network_offline_win32_error(err.0) {
                return true;
            }
            continue;
        }

        let attrs = attr.dwFileAttributes;
        if is_cloud_placeholder_attributes(attrs) {
            continue;
        }
        let is_dir = (attrs & ATTR_DIRECTORY) != 0;
        let is_reparse = (attrs & ATTR_REPARSE_POINT) != 0;
        if is_dir && is_reparse {
            continue;
        }
        let leaf = rel
            .rsplit_once('\\')
            .map_or(rel.as_str(), |(_, f)| f)
            .to_string();
        let parent_id = tree.ensure_ancestors_exist(&rel, out_upserts);
        let existed_before = tree.find_id_by_rel_path(&rel).is_some();
        let f_size = if is_dir {
            0
        } else {
            ((attr.nFileSizeHigh as u64) << 32) | (attr.nFileSizeLow as u64)
        };
        let node_rec = tree.upsert_path(
            &rel,
            parent_id,
            leaf,
            is_dir,
            attrs,
            f_size,
            filetime_to_u64(attr.ftCreationTime),
            filetime_to_u64(attr.ftLastWriteTime),
        );
        out_upserts.push(node_rec.clone());

        // 新建/迁入目录时递归补齐子树记录
        if is_dir && !is_reparse && !existed_before {
            let mut sub_tree = FolderTreeState::new();
            let mut sub_err = String::new();
            let sub_dir = format!("{base}{rel}\\");
            if scan_tree_into_state(
                &sub_dir,
                cfg.is_network_drive,
                50_000,
                Some(stop_flag),
                None,
                &mut sub_tree,
                &mut sub_err,
            ) == ScanOutcome::Succeeded
            {
                let mut id_to_rel: HashMap<u64, String> = HashMap::new();
                for sub_rec in sub_tree.export_records() {
                    let parent_rel = if sub_rec.parent_id == 0 {
                        rel.clone()
                    } else {
                        id_to_rel
                            .get(&sub_rec.parent_id)
                            .cloned()
                            .unwrap_or_else(|| rel.clone())
                    };
                    let child_rel = format!("{parent_rel}\\{}", sub_rec.file_name);
                    id_to_rel.insert(sub_rec.id, child_rel.clone());
                    let p_id = tree.ensure_ancestors_exist(&child_rel, out_upserts);
                    let inserted = tree.upsert_path(
                        &child_rel,
                        p_id,
                        sub_rec.file_name,
                        sub_rec.is_directory,
                        sub_rec.attributes,
                        sub_rec.file_size,
                        sub_rec.creation_time,
                        sub_rec.last_write_time,
                    );
                    out_upserts.push(inserted);
                }
            }
        }
    }
    false
}

fn run_folder_monitor_loop(
    rt: &FolderRuntime,
    statuses: &Mutex<HashMap<String, IndexedFolderStatus>>,
    snapshot_dir: Option<&Path>,
    prober: &dyn SearchSafePathProber,
    sender: &dyn FolderIndexPipeSender,
    debounce_ms: u64,
) {
    let snap_path = snapshot_dir.map(|d| snapshot_path_for_folder(d, &rt.volume_key));
    let mut tree = FolderTreeState::new();
    let mut has_cached_index = false;
    let mut last_sync_epoch_sec = 0u64;
    let mut sync_seq = 1u64;

    // Step A: 优先加载磁盘 .t3kfidx 缓存实现断网秒搜
    if let Some(ref sp) = snap_path
        && let Ok(cached) = load_folder_snapshot(sp)
    {
        tree.load_from_snapshot(&cached.records);
        has_cached_index = true;
        last_sync_epoch_sec = cached.last_sync_epoch_sec;
        let cfg = rt.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let exported = tree.export_records();
        sync_seq = sync_seq.saturating_add(1);
        let _ = push_full_tree_to_service(
            sender,
            &cfg,
            &rt.volume_key,
            &exported,
            false,
            last_sync_epoch_sec,
            sync_seq,
            &rt.stop_requested,
        );
        update_shared_status(
            statuses,
            &rt.volume_key,
            &cfg,
            false,
            true,
            "offline_cached",
            exported.len() as u64,
            exported.len() as u64,
            last_sync_epoch_sec,
            "",
        );
    }

    let mut backoff_idx = 0usize;

    while !rt.stop_requested.load(Ordering::Acquire) {
        let cfg = rt.config.lock().unwrap_or_else(|e| e.into_inner()).clone();

        // Step B: 安全连通性探测（离线时指数退避，绝不清空缓存）
        let probe = prober.probe(&cfg.path, true);
        if probe.status != ProbeStatus::Ok || !probe.is_directory {
            let err_msg = format!("probe_{:?}", probe.status);
            update_shared_status(
                statuses,
                &rt.volume_key,
                &cfg,
                false,
                has_cached_index,
                "offline_cached",
                tree.len() as u64,
                tree.len() as u64,
                last_sync_epoch_sec,
                &err_msg,
            );
            let wait_ms = RECONNECT_BACKOFF_MS[backoff_idx.min(RECONNECT_BACKOFF_MS.len() - 1)];
            backoff_idx = backoff_idx.saturating_add(1);
            wait_wake_event(rt.wake_event_raw.load(Ordering::Acquire), wait_ms);
            if rt.manual_sync_requested.swap(false, Ordering::AcqRel)
                || rt.device_changed_requested.swap(false, Ordering::AcqRel)
            {
                backoff_idx = 0;
            }
            continue;
        }

        backoff_idx = 0;
        rt.manual_sync_requested.store(false, Ordering::Release);
        rt.device_changed_requested.store(false, Ordering::Release);

        // Step C: 全量 / 校准扫描
        update_shared_status(
            statuses,
            &rt.volume_key,
            &cfg,
            true,
            has_cached_index,
            "scanning",
            0,
            tree.len() as u64,
            last_sync_epoch_sec,
            "",
        );
        let mut fresh_tree = FolderTreeState::new();
        let mut scan_err = String::new();
        let outcome = scan_tree_into_state(
            &cfg.path,
            cfg.is_network_drive,
            250_000,
            Some(&rt.stop_requested),
            Some(&rt.scanned_live),
            &mut fresh_tree,
            &mut scan_err,
        );
        if outcome == ScanOutcome::Aborted || rt.stop_requested.load(Ordering::Acquire) {
            break;
        }
        if outcome == ScanOutcome::NetworkLost {
            update_shared_status(
                statuses,
                &rt.volume_key,
                &cfg,
                false,
                has_cached_index,
                "offline_cached",
                tree.len() as u64,
                tree.len() as u64,
                last_sync_epoch_sec,
                &scan_err,
            );
            continue;
        }

        tree = fresh_tree;
        has_cached_index = true;
        last_sync_epoch_sec = current_epoch_seconds();
        let exported = tree.export_records();
        if let Some(ref sp) = snap_path {
            let snap = ExternalFolderSnapshot {
                folder_id: cfg.id.clone(),
                root_path: cfg.path.clone(),
                display_label: cfg.display_label.clone(),
                remote_unc: cfg.remote_unc.clone(),
                is_network_drive: cfg.is_network_drive,
                last_sync_epoch_sec,
                records: exported.clone(),
            };
            let _ = save_folder_snapshot(sp, &snap);
        }
        sync_seq = sync_seq.saturating_add(1);
        let _ = push_full_tree_to_service(
            sender,
            &cfg,
            &rt.volume_key,
            &exported,
            true,
            last_sync_epoch_sec,
            sync_seq,
            &rt.stop_requested,
        );
        update_shared_status(
            statuses,
            &rt.volume_key,
            &cfg,
            true,
            true,
            "watching",
            exported.len() as u64,
            exported.len() as u64,
            last_sync_epoch_sec,
            "",
        );

        // Step D: Overlapped ReadDirectoryChangesW 实时监听 + 300ms 防抖 folderIndexDelta + rescanIntervalMinutes
        run_watch_phase(
            rt,
            statuses,
            snap_path.as_deref(),
            prober,
            sender,
            &mut tree,
            &mut last_sync_epoch_sec,
            debounce_ms.max(50),
        );
    }
}

fn wait_wake_event(wake_raw: isize, wait_ms: u32) {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::Threading::WaitForSingleObject;
        if wake_raw != 0 {
            unsafe {
                let _ = WaitForSingleObject(HANDLE(wake_raw as *mut c_void), wait_ms);
            }
            return;
        }
    }
    #[cfg(not(windows))]
    let _ = wake_raw;
    std::thread::sleep(std::time::Duration::from_millis(wait_ms as u64));
}

#[cfg(windows)]
#[allow(clippy::too_many_arguments)]
fn run_watch_phase(
    rt: &FolderRuntime,
    statuses: &Mutex<HashMap<String, IndexedFolderStatus>>,
    snap_path: Option<&Path>,
    prober: &dyn SearchSafePathProber,
    sender: &dyn FolderIndexPipeSender,
    tree: &mut FolderTreeState,
    last_sync_epoch_sec: &mut u64,
    debounce_ms: u64,
) {
    use std::ffi::c_void;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_INVALID_FUNCTION, ERROR_IO_PENDING, ERROR_NOT_SUPPORTED,
        ERROR_NOTIFY_ENUM_DIR, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_EVENT,
        WAIT_OBJECT_0, WAIT_TIMEOUT,
    };
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY,
        FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE,
        FILE_NOTIFY_CHANGE_SIZE, FILE_NOTIFY_INFORMATION, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_EXISTING, ReadDirectoryChangesW,
    };
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForMultipleObjects};
    use windows::core::PCWSTR;

    let sync_completed_tick = monotonic_tick_ms();
    let wake_handle = HANDLE(rt.wake_event_raw.load(Ordering::Acquire) as *mut c_void);

    let mut h_dir = INVALID_HANDLE_VALUE;
    let mut h_io_event = HANDLE::default();
    let mut watch_active = false;
    let mut io_pending = false;
    let mut ov = OVERLAPPED::default();
    // 4B 对齐的 64 KiB 通知缓冲
    let mut notify_buf_u32 = vec![0u32; 16 * 1024];

    let is_watch_unsupported = |err: u32| -> bool {
        err == ERROR_INVALID_FUNCTION.0 || err == ERROR_NOT_SUPPORTED.0 || err == 50
    };

    let open_watch = |live_cfg: &IndexedFolderConfig,
                      h_dir: &mut HANDLE,
                      h_io_event: &mut HANDLE,
                      watch_active: &mut bool| {
        if !live_cfg.monitor_changes || *watch_active {
            return;
        }
        let dir_w = to_win32_long_path_wide(&live_cfg.path);
        let Ok(opened) = (unsafe {
            CreateFileW(
                PCWSTR(dir_w.as_ptr()),
                FILE_LIST_DIRECTORY.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
                None,
            )
        }) else {
            return;
        };
        if opened == INVALID_HANDLE_VALUE || opened.0.is_null() {
            return;
        }
        let Ok(ev) = (unsafe { CreateEventW(None, true, false, PCWSTR::null()) }) else {
            unsafe {
                let _ = CloseHandle(opened);
            }
            return;
        };
        *h_dir = opened;
        *h_io_event = ev;
        *watch_active = true;
    };

    let close_watch = |h_dir: &mut HANDLE,
                       h_io_event: &mut HANDLE,
                       watch_active: &mut bool,
                       io_pending: &mut bool,
                       ov: &OVERLAPPED| {
        if *h_dir != INVALID_HANDLE_VALUE && !h_dir.0.is_null() {
            unsafe {
                let _ = CancelIoEx(*h_dir, None);
            }
            if *io_pending && !h_io_event.0.is_null() {
                let mut dummy = 0u32;
                unsafe {
                    let _ = GetOverlappedResult(*h_dir, ov, &mut dummy, true);
                }
            }
            unsafe {
                let _ = CloseHandle(*h_dir);
            }
            *h_dir = INVALID_HANDLE_VALUE;
        }
        if !h_io_event.0.is_null() {
            unsafe {
                let _ = CloseHandle(*h_io_event);
            }
            *h_io_event = HANDLE::default();
        }
        *watch_active = false;
        *io_pending = false;
    };

    let issue_read = |h_dir: HANDLE,
                      h_io_event: HANDLE,
                      watch_active: bool,
                      io_pending: &mut bool,
                      ov: &mut OVERLAPPED,
                      buf_u32: &mut [u32]|
     -> u32 {
        if !watch_active || h_dir == INVALID_HANDLE_VALUE || h_io_event.0.is_null() {
            return 6;
        }
        unsafe {
            let _ = ResetEvent(h_io_event);
        }
        *ov = OVERLAPPED {
            hEvent: h_io_event,
            ..OVERLAPPED::default()
        };
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME
            | FILE_NOTIFY_CHANGE_DIR_NAME
            | FILE_NOTIFY_CHANGE_SIZE
            | FILE_NOTIFY_CHANGE_LAST_WRITE;
        let res = unsafe {
            ReadDirectoryChangesW(
                h_dir,
                buf_u32.as_mut_ptr().cast(),
                (buf_u32.len() * 4) as u32,
                true,
                filter,
                None,
                Some(ov as *mut OVERLAPPED),
                None,
            )
        };
        if res.is_ok() {
            *io_pending = true;
            0
        } else {
            let err = unsafe { GetLastError() };
            if err == ERROR_IO_PENDING {
                *io_pending = true;
                0
            } else {
                *io_pending = false;
                err.0
            }
        }
    };

    let initial_cfg = rt.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    open_watch(&initial_cfg, &mut h_dir, &mut h_io_event, &mut watch_active);
    if watch_active {
        let ie = issue_read(
            h_dir,
            h_io_event,
            watch_active,
            &mut io_pending,
            &mut ov,
            &mut notify_buf_u32,
        );
        if ie != 0 {
            close_watch(&mut h_dir, &mut h_io_event, &mut watch_active, &mut io_pending, &ov);
            if is_network_offline_win32_error(ie) {
                return;
            }
        }
    }

    let mut pending_rel_paths: Vec<String> = Vec::new();
    let mut debounce_deadline_tick: u64 = 0;

    while !rt.stop_requested.load(Ordering::Acquire) {
        let live_cfg = rt.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let now_tick = monotonic_tick_ms();

        // 1. 到达 300ms 防抖期限 -> 批量对齐并发送 folderIndexDelta
        if !pending_rel_paths.is_empty() && now_tick >= debounce_deadline_tick {
            let batch = std::mem::take(&mut pending_rel_paths);
            debounce_deadline_tick = 0;
            let mut deletes = Vec::new();
            let mut upserts = Vec::new();
            let net_lost = reconcile_pending_rel_paths(
                &live_cfg,
                prober,
                tree,
                &batch,
                &rt.stop_requested,
                &mut deletes,
                &mut upserts,
            );
            if net_lost {
                break;
            }
            if !deletes.is_empty() || !upserts.is_empty() {
                *last_sync_epoch_sec = current_epoch_seconds();
                let _ = push_chunked_delta_to_service(
                    sender,
                    &live_cfg,
                    &rt.volume_key,
                    &deletes,
                    &upserts,
                    *last_sync_epoch_sec,
                    &rt.stop_requested,
                );
                if let Some(sp) = snap_path {
                    let snap = ExternalFolderSnapshot {
                        folder_id: live_cfg.id.clone(),
                        root_path: live_cfg.path.clone(),
                        display_label: live_cfg.display_label.clone(),
                        remote_unc: live_cfg.remote_unc.clone(),
                        is_network_drive: live_cfg.is_network_drive,
                        last_sync_epoch_sec: *last_sync_epoch_sec,
                        records: tree.export_records(),
                    };
                    let _ = save_folder_snapshot(sp, &snap);
                }
                update_shared_status(
                    statuses,
                    &rt.volume_key,
                    &live_cfg,
                    true,
                    true,
                    "watching",
                    tree.len() as u64,
                    tree.len() as u64,
                    *last_sync_epoch_sec,
                    "",
                );
            }
        }

        // 2. 定时重扫周期检查（rescanIntervalMinutes）
        let mut wait_ms: u32 = if live_cfg.is_network_drive { 15_000 } else { 30_000 };
        if live_cfg.rescan_interval_minutes > 0 {
            let interval_ms = (live_cfg.rescan_interval_minutes as u64) * 60_000;
            if now_tick.saturating_sub(sync_completed_tick) >= interval_ms {
                break;
            }
            let remain = (sync_completed_tick.saturating_add(interval_ms)).saturating_sub(now_tick);
            wait_ms = wait_ms.min(remain.min(u32::MAX as u64) as u32).max(1);
        }
        if !pending_rel_paths.is_empty() {
            let remain = debounce_deadline_tick.saturating_sub(now_tick);
            wait_ms = wait_ms.min(remain.min(u32::MAX as u64) as u32).max(1);
        }

        let handles = [wake_handle, h_io_event];
        let count = if watch_active && io_pending && !h_io_event.0.is_null() {
            2
        } else {
            1
        };
        let wr = unsafe { WaitForMultipleObjects(&handles[..count], false, wait_ms) };
        if rt.stop_requested.load(Ordering::Acquire) {
            break;
        }

        if wr == WAIT_OBJECT_0 {
            if rt.manual_sync_requested.swap(false, Ordering::AcqRel) {
                break;
            }
            if rt.device_changed_requested.swap(false, Ordering::AcqRel) {
                let p = prober.probe(&live_cfg.path, true);
                if p.status != ProbeStatus::Ok {
                    break;
                }
            }
            if !live_cfg.monitor_changes && watch_active {
                close_watch(&mut h_dir, &mut h_io_event, &mut watch_active, &mut io_pending, &ov);
            } else if live_cfg.monitor_changes && !watch_active {
                open_watch(&live_cfg, &mut h_dir, &mut h_io_event, &mut watch_active);
                if watch_active {
                    let ie = issue_read(
                        h_dir,
                        h_io_event,
                        watch_active,
                        &mut io_pending,
                        &mut ov,
                        &mut notify_buf_u32,
                    );
                    if ie != 0 {
                        close_watch(&mut h_dir, &mut h_io_event, &mut watch_active, &mut io_pending, &ov);
                        if is_network_offline_win32_error(ie) {
                            break;
                        }
                    }
                }
            }
        } else if count == 2 && wr == WAIT_EVENT(WAIT_OBJECT_0.0 + 1) {
            let mut transferred = 0u32;
            let ov_res = unsafe { GetOverlappedResult(h_dir, &ov, &mut transferred, false) };
            io_pending = false;
            if ov_res.is_err() {
                let err = unsafe { GetLastError() };
                if rt.stop_requested.load(Ordering::Acquire) {
                    break;
                }
                if err == ERROR_NOTIFY_ENUM_DIR {
                    break;
                }
                if is_watch_unsupported(err.0) {
                    close_watch(&mut h_dir, &mut h_io_event, &mut watch_active, &mut io_pending, &ov);
                } else {
                    break;
                }
            } else if transferred == 0 {
                // 内核通知缓冲溢出 -> 跳出做一次平滑校准扫描
                break;
            } else {
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        notify_buf_u32.as_ptr().cast::<u8>(),
                        (transferred as usize).min(notify_buf_u32.len() * 4),
                    )
                };
                let mut offset = 0usize;
                let fname_off = std::mem::offset_of!(FILE_NOTIFY_INFORMATION, FileName);
                while offset + fname_off <= bytes.len() {
                    let fni = unsafe { &*(bytes.as_ptr().add(offset) as *const FILE_NOTIFY_INFORMATION) };
                    let name_bytes = fni.FileNameLength as usize;
                    if name_bytes >= 2 && offset + fname_off + name_bytes <= bytes.len() {
                        let u16_len = name_bytes / 2;
                        let name_ptr = unsafe { bytes.as_ptr().add(offset + fname_off) as *const u16 };
                        let slice = unsafe { std::slice::from_raw_parts(name_ptr, u16_len) };
                        let rel = String::from_utf16_lossy(slice);
                        if !rel.is_empty() {
                            pending_rel_paths.push(rel);
                        }
                    }
                    if fni.NextEntryOffset == 0 {
                        break;
                    }
                    offset = offset.saturating_add(fni.NextEntryOffset as usize);
                }
                if !pending_rel_paths.is_empty() {
                    debounce_deadline_tick = monotonic_tick_ms().saturating_add(debounce_ms);
                }
                let re_err = issue_read(
                    h_dir,
                    h_io_event,
                    watch_active,
                    &mut io_pending,
                    &mut ov,
                    &mut notify_buf_u32,
                );
                if re_err != 0 {
                    if re_err == ERROR_NOTIFY_ENUM_DIR.0 {
                        break;
                    }
                    let net_lost = is_network_offline_win32_error(re_err);
                    close_watch(&mut h_dir, &mut h_io_event, &mut watch_active, &mut io_pending, &ov);
                    if net_lost {
                        break;
                    }
                }
            }
        } else if wr == WAIT_TIMEOUT && live_cfg.is_network_drive && !watch_active {
            let p = prober.probe(&live_cfg.path, true);
            if p.status != ProbeStatus::Ok {
                break;
            }
        }
    }

    close_watch(&mut h_dir, &mut h_io_event, &mut watch_active, &mut io_pending, &ov);
}

#[cfg(not(windows))]
#[allow(clippy::too_many_arguments)]
fn run_watch_phase(
    rt: &FolderRuntime,
    _statuses: &Mutex<HashMap<String, IndexedFolderStatus>>,
    _snap_path: Option<&Path>,
    _prober: &dyn SearchSafePathProber,
    _sender: &dyn FolderIndexPipeSender,
    _tree: &mut FolderTreeState,
    _last_sync_epoch_sec: &mut u64,
    _debounce_ms: u64,
) {
    let sync_completed = monotonic_tick_ms();
    while !rt.stop_requested.load(Ordering::Acquire) {
        if rt.manual_sync_requested.swap(false, Ordering::AcqRel) {
            break;
        }
        let interval_min = rt
            .config
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .rescan_interval_minutes;
        if interval_min > 0
            && monotonic_tick_ms().saturating_sub(sync_completed) >= (interval_min as u64) * 60_000
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// 隐藏 `WM_DEVICECHANGE` 设备插拔监听窗（仅在 `UserFolderIndexWorker::activate` 后启动，严守 `DEMAND_START`）。
pub(crate) struct DeviceChangeWatcher {
    stop_flag: Arc<AtomicBool>,
    hwnd_raw: Arc<AtomicIsize>,
    thread_handle: Mutex<Option<JoinHandle<()>>>,
}

impl DeviceChangeWatcher {
    pub fn start(on_device_change: Arc<dyn Fn() + Send + Sync>) -> Self {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        let mut handle_opt = None;
        #[cfg(windows)]
        {
            let sf = Arc::clone(&stop_flag);
            let hr = Arc::clone(&hwnd_raw);
            if let Ok(h) = std::thread::Builder::new()
                .name("t3k-folder-devwatch".to_string())
                .spawn(move || {
                    win_device_watcher::run_loop(sf, hr, on_device_change);
                })
            {
                handle_opt = Some(h);
            }
        }
        #[cfg(not(windows))]
        let _ = on_device_change;
        Self {
            stop_flag,
            hwnd_raw,
            thread_handle: Mutex::new(handle_opt),
        }
    }

    pub fn stop(&self) {
        self.stop_flag.store(true, Ordering::Release);
        #[cfg(windows)]
        {
            let raw = self.hwnd_raw.swap(0, Ordering::AcqRel);
            if raw != 0 {
                win_device_watcher::post_close(raw);
            }
        }
        if let Some(h) = self
            .thread_handle
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            && h.thread().id() != std::thread::current().id()
        {
            let _ = h.join();
        }
    }
}

impl Drop for DeviceChangeWatcher {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
mod win_device_watcher {
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CREATESTRUCTW, CreateWindowExW, DBT_DEVICEARRIVAL, DBT_DEVNODES_CHANGED, DefWindowProcW,
        DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, IsWindow,
        MSG, PostMessageW, PostQuitMessage, SetWindowLongPtrW, TranslateMessage, WM_CLOSE,
        WM_DESTROY, WM_DEVICECHANGE, WM_NCCREATE, WNDPROC, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
        WS_POPUP,
    };
    use windows::core::PCWSTR;

    #[repr(C)]
    struct RawWndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: WNDPROC,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: *mut c_void,
        h_icon: *mut c_void,
        h_cursor: *mut c_void,
        hbr_background: *mut c_void,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: *mut c_void,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassExW(lpwcx: *const RawWndClassExW) -> u16;
    }

    struct WatcherCtx {
        callback: Arc<dyn Fn() + Send + Sync>,
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_NCCREATE {
            let cs = lparam.0 as *const CREATESTRUCTW;
            if !cs.is_null() {
                unsafe { SetWindowLongPtrW(hwnd, GWLP_USERDATA, (*cs).lpCreateParams as isize) };
            }
            return LRESULT(1);
        }
        if msg == WM_DEVICECHANGE {
            let wp = wparam.0 as u32;
            if wp == DBT_DEVICEARRIVAL || wp == DBT_DEVNODES_CHANGED {
                let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const WatcherCtx;
                if !ptr.is_null() {
                    let ctx = unsafe { &*ptr };
                    (ctx.callback)();
                }
            }
            return LRESULT(1);
        }
        if msg == WM_CLOSE {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return LRESULT(0);
        }
        if msg == WM_DESTROY {
            unsafe { PostQuitMessage(0) };
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    pub fn post_close(hwnd_raw: isize) {
        let hwnd = HWND(hwnd_raw as *mut c_void);
        if !hwnd.0.is_null() && unsafe { IsWindow(Some(hwnd)) }.as_bool() {
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn run_loop(
        stop_flag: Arc<AtomicBool>,
        hwnd_raw: Arc<AtomicIsize>,
        callback: Arc<dyn Fn() + Send + Sync>,
    ) {
        let h_inst = unsafe { GetModuleHandleW(PCWSTR::null()) }.unwrap_or_default();
        let class_w: Vec<u16> = "Tools3000_UserFolderDeviceWatcher"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let wc = RawWndClassExW {
            cb_size: std::mem::size_of::<RawWndClassExW>() as u32,
            style: 0,
            lpfn_wnd_proc: Some(wnd_proc),
            cb_cls_extra: 0,
            cb_wnd_extra: 0,
            h_instance: h_inst.0,
            h_icon: std::ptr::null_mut(),
            h_cursor: std::ptr::null_mut(),
            hbr_background: std::ptr::null_mut(),
            lpsz_menu_name: std::ptr::null(),
            lpsz_class_name: class_w.as_ptr(),
            h_icon_sm: std::ptr::null_mut(),
        };
        unsafe {
            let _ = RegisterClassExW(&wc);
        }

        let ctx = Box::new(WatcherCtx { callback });
        let ctx_ptr = Box::into_raw(ctx);
        let title_w = [0u16];
        let hwnd_res = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                PCWSTR(class_w.as_ptr()),
                PCWSTR(title_w.as_ptr()),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(h_inst.into()),
                Some(ctx_ptr.cast()),
            )
        };
        let Ok(hwnd) = hwnd_res else {
            unsafe {
                drop(Box::from_raw(ctx_ptr));
            }
            return;
        };
        if hwnd.0.is_null() {
            unsafe {
                drop(Box::from_raw(ctx_ptr));
            }
            return;
        }
        hwnd_raw.store(hwnd.0 as isize, Ordering::Release);
        if stop_flag.load(Ordering::Acquire) {
            hwnd_raw.store(0, Ordering::Release);
            unsafe {
                let _ = DestroyWindow(hwnd);
                drop(Box::from_raw(ctx_ptr));
            }
            return;
        }
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        hwnd_raw.store(0, Ordering::Release);
        unsafe {
            drop(Box::from_raw(ctx_ptr));
        }
    }
}
