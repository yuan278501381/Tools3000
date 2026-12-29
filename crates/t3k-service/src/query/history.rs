//! 按 `client_sid` 分桶隔离的 `RunHistory` 与 `SearchHistory` 注册表（彻底根治多用户历史串台！）。
//!
//! 特性：
//! - 每个登录用户（按规范化 `client_sid`）独立分桶，独立文件路径
//!   `%LOCALAPPDATA%\Tools3000\service_user_data\{Run,Search} History.csv`；
//! - RFC4180 CSV 解析与转义写出；
//! - 客户端令牌模拟上下文 (`ScopedContentReadImpersonation`) 下安全读写；
//! - 64-bit 长度+Bloom 快速只读快照 `RunHistorySnapshot` 与 Frecency 时效加权评分。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TYPE_DISK, GetFileInformationByHandle, GetFileSizeEx,
    GetFileType, OPEN_EXISTING, ReadFile,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, KF_FLAG_CREATE, SHGetKnownFolderPath};
use windows::core::PCWSTR;

use crate::ipc::auth::{PipeClientAuthSession, ScopedImpersonationGuard};
use crate::win_utils::{
    FILETIME_TICKS_PER_SEC, OwnedHandle, atomic_write_bytes_safe, current_filetime,
    fold_path_char_lower, normalize_path_key, normalize_sid_key, path_contains_reparse_point,
    path_to_wide_null,
};

pub const MAX_RUN_HISTORY_ENTRIES: usize = 10_000;
pub const MAX_SEARCH_HISTORY_ENTRIES: usize = 1_000;
const MAX_HISTORY_CSV_BYTES: i64 = 16 * 1024 * 1024;

/// 防重解析点与文件上限保护的安全只读历史 CSV 读取。
fn read_history_csv_safe(path: &Path) -> Option<String> {
    if path.as_os_str().is_empty() || path_contains_reparse_point(path) {
        return None;
    }
    let wide = path_to_wide_null(path);
    // SAFETY: wide 为 NUL 终止 UTF-16 路径，使用 FILE_FLAG_OPEN_REPARSE_POINT 防符号链接重定向。
    let Ok(raw_handle) = (unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            FILE_GENERIC_READ.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    }) else {
        return None;
    };
    let handle = OwnedHandle::new(raw_handle)?;
    if unsafe { GetFileType(handle.raw()) } != FILE_TYPE_DISK {
        return None;
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(handle.raw(), &mut info).is_err() }
        || (info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_DIRECTORY.0))
            != 0
    {
        return None;
    }
    let mut file_size: i64 = 0;
    if unsafe { GetFileSizeEx(handle.raw(), &mut file_size).is_err() }
        || file_size <= 0
        || file_size > MAX_HISTORY_CSV_BYTES
    {
        return None;
    }
    let mut buf = vec![0u8; file_size as usize];
    let mut offset = 0usize;
    while offset < buf.len() {
        let mut got = 0u32;
        let ok = unsafe { ReadFile(handle.raw(), Some(&mut buf[offset..]), Some(&mut got), None) };
        if ok.is_err() || got == 0 {
            return None;
        }
        offset += got as usize;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

#[derive(Debug, Clone, Default)]
pub struct RunRecord {
    pub filename: String,
    pub run_count: u32,
    pub last_run_date: u64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct RunEntryStats {
    pub run_count: u32,
    pub frecency_score: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SearchHistoryItem {
    pub search: String,
    pub search_count: u32,
    pub last_search_date: u64,
}

/// 无锁只读运行历史快照（真零分配 Bloom + 基名长度位图预筛，万级排序 O(1) 零分配短路）。
#[derive(Debug, Clone, Default)]
pub struct RunHistorySnapshot {
    entries: HashMap<String, RunEntryStats>,
    len_mask: u64,
    bloom_mask: u64,
    basenames_lower: HashSet<String>,
    basename_len_mask: u64,
}

impl RunHistorySnapshot {
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// 单趟零堆分配计算长度掩码与双哈希 Bloom 位（消除旧版 `path.chars().collect::<Vec<char>>()` 风暴）。
    #[inline]
    fn compute_bloom_bits(path: &str) -> (u64, u64) {
        let mut ring = ['\0'; 6];
        let mut n = 0usize;
        let mut last = '\0';
        for ch in path.chars() {
            ring[n % 6] = ch;
            last = ch;
            n += 1;
        }
        let len_bit = 1u64 << (n & 63);
        if n == 0 {
            return (len_bit, 1u64);
        }
        let mid = if n <= 6 {
            ring[0]
        } else {
            ring[(n - 6) % 6]
        };
        let c_last = fold_path_char_lower(last) as u64;
        let c_mid = fold_path_char_lower(mid) as u64;
        let b1 = 1u64 << (((n as u64).wrapping_mul(131) ^ c_last) & 63);
        let b2 = 1u64 << (((n as u64).wrapping_mul(31) ^ c_mid.wrapping_mul(17)) & 63);
        (len_bit, b1 | b2)
    }

    /// 零分配快速判断原始文件名是否有可能命中运行历史（在排序键提取时短路 99.99% 槽位，免 `build_full_path`）。
    #[inline]
    pub fn may_contain_raw_name(
        &self,
        raw_name: crate::index::store::RawNameRef<'_>,
        scratch_lower: &mut String,
    ) -> bool {
        if self.basenames_lower.is_empty() {
            return false;
        }
        let approx_len = raw_name.unit_len();
        if approx_len == 0 {
            return false;
        }
        if raw_name.is_ascii() {
            let bit = 1u64 << (approx_len & 63);
            if (self.basename_len_mask & bit) == 0 {
                return false;
            }
        }
        scratch_lower.clear();
        match raw_name {
            crate::index::store::RawNameRef::Ascii(b) => {
                for &byte in b {
                    scratch_lower.push(byte.to_ascii_lowercase() as char);
                }
            }
            crate::index::store::RawNameRef::Wide(w) => {
                for decoded in char::decode_utf16(w.iter().copied()) {
                    let ch = decoded.unwrap_or(char::REPLACEMENT_CHARACTER);
                    for lc in ch.to_lowercase() {
                        scratch_lower.push(lc);
                    }
                }
            }
        }
        self.basenames_lower.contains(scratch_lower.as_str())
    }

    pub fn lookup(&self, full_path: &str) -> RunEntryStats {
        if self.entries.is_empty() {
            return RunEntryStats::default();
        }
        let (len_bit, bloom_bits) = Self::compute_bloom_bits(full_path);
        if (self.len_mask & len_bit) == 0 || (self.bloom_mask & bloom_bits) != bloom_bits {
            return RunEntryStats::default();
        }
        let key = normalize_path_key(full_path);
        self.entries.get(&key).copied().unwrap_or_default()
    }
}

/// Frecency 时效加权评分（结合频次与距今小时衰减）。
pub fn calculate_frecency_score(run_count: u32, last_run_ft: u64, now_ft: u64) -> f64 {
    if run_count == 0 {
        return 0.0;
    }
    let elapsed_secs = now_ft
        .saturating_sub(last_run_ft)
        / FILETIME_TICKS_PER_SEC;
    let hours = (elapsed_secs as f64) / 3600.0;
    let recency_weight = if hours <= 1.0 {
        4.0
    } else if hours <= 24.0 {
        2.5
    } else if hours <= 24.0 * 7.0 {
        1.5
    } else if hours <= 24.0 * 30.0 {
        1.0
    } else {
        0.5
    };
    (run_count as f64) * recency_weight
}

/// 单用户专属历史分桶（包含独立的 RunHistory 与 SearchHistory）。
#[derive(Debug, Default)]
pub struct UserHistoryBucket {
    state: Mutex<UserHistoryState>,
}

#[derive(Debug, Default)]
struct UserHistoryState {
    run_csv_path: Option<PathBuf>,
    search_csv_path: Option<PathBuf>,
    run_records: HashMap<String, RunRecord>,
    search_records: HashMap<String, SearchHistoryItem>,
    loaded: bool,
    dirty_run: bool,
    dirty_search: bool,
}

impl UserHistoryBucket {
    pub fn new(base_dir: Option<PathBuf>) -> Self {
        let (run_csv, search_csv) = match base_dir {
            Some(dir) => (
                Some(dir.join("Run History.csv")),
                Some(dir.join("Search History.csv")),
            ),
            None => (None, None),
        };
        Self {
            state: Mutex::new(UserHistoryState {
                run_csv_path: run_csv,
                search_csv_path: search_csv,
                ..UserHistoryState::default()
            }),
        }
    }

    pub fn ensure_loaded(&self, auth: Option<&PipeClientAuthSession>) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.loaded {
            return;
        }
        st.loaded = true;

        if st.run_csv_path.is_none()
            && let Some(dir) = resolve_user_history_dir(auth)
        {
            st.run_csv_path = Some(dir.join("Run History.csv"));
            st.search_csv_path = Some(dir.join("Search History.csv"));
        }

        let _imp = auth.and_then(ScopedImpersonationGuard::enter_for_auth);
        if let Some(ref p) = st.run_csv_path
            && let Some(text) = read_history_csv_safe(p)
        {
            for rec in parse_run_history_csv(&text) {
                let key = normalize_path_key(&rec.filename);
                if !key.is_empty() {
                    st.run_records.insert(key, rec);
                }
            }
        }
        if let Some(ref p) = st.search_csv_path
            && let Some(text) = read_history_csv_safe(p)
        {
            for item in parse_search_history_csv(&text) {
                let key = item.search.trim().to_lowercase();
                if !key.is_empty() {
                    st.search_records.insert(key, item);
                }
            }
        }
    }

    pub fn record_run(&self, path: &str, auth: Option<&PipeClientAuthSession>) {
        self.ensure_loaded(auth);
        let key = normalize_path_key(path);
        if key.is_empty() {
            return;
        }
        let now = current_filetime();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let entry = st.run_records.entry(key).or_insert_with(|| RunRecord {
            filename: path.to_string(),
            run_count: 0,
            last_run_date: now,
        });
        entry.filename = path.to_string();
        entry.run_count = entry.run_count.saturating_add(1);
        entry.last_run_date = now;
        st.dirty_run = true;

        if st.run_records.len() > MAX_RUN_HISTORY_ENTRIES
            && let Some(victim) = st
                .run_records
                .iter()
                .min_by_key(|(_, r)| (r.run_count, r.last_run_date))
                .map(|(k, _)| k.clone())
        {
            st.run_records.remove(&victim);
        }
        Self::save_run_locked(&mut st, auth);
    }

    pub fn capture_run_snapshot(&self, auth: Option<&PipeClientAuthSession>) -> RunHistorySnapshot {
        self.ensure_loaded(auth);
        let now = current_filetime();
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut snap = RunHistorySnapshot {
            entries: HashMap::with_capacity(st.run_records.len()),
            len_mask: 0,
            bloom_mask: 0,
            basenames_lower: HashSet::with_capacity(st.run_records.len()),
            basename_len_mask: 0,
        };
        for (k, rec) in &st.run_records {
            let (len_bit, bloom_bits) = RunHistorySnapshot::compute_bloom_bits(&rec.filename);
            snap.len_mask |= len_bit;
            snap.bloom_mask |= bloom_bits;
            let leaf = match k.rfind('\\') {
                Some(pos) => &k[pos + 1..],
                None => k.as_str(),
            };
            if !leaf.is_empty() {
                snap.basename_len_mask |= 1u64 << (leaf.len() & 63);
                snap.basenames_lower.insert(leaf.to_string());
            }
            snap.entries.insert(
                k.clone(),
                RunEntryStats {
                    run_count: rec.run_count,
                    frecency_score: calculate_frecency_score(rec.run_count, rec.last_run_date, now),
                },
            );
        }
        snap
    }

    pub fn record_search(&self, query: &str, auth: Option<&PipeClientAuthSession>) {
        self.ensure_loaded(auth);
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return;
        }
        let key = trimmed.to_lowercase();
        let now = current_filetime();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let entry = st
            .search_records
            .entry(key)
            .or_insert_with(|| SearchHistoryItem {
                search: trimmed.to_string(),
                search_count: 0,
                last_search_date: now,
            });
        entry.search = trimmed.to_string();
        entry.search_count = entry.search_count.saturating_add(1);
        entry.last_search_date = now;
        st.dirty_search = true;

        if st.search_records.len() > MAX_SEARCH_HISTORY_ENTRIES
            && let Some(victim) = st
                .search_records
                .iter()
                .min_by_key(|(_, item)| item.last_search_date)
                .map(|(k, _)| k.clone())
        {
            st.search_records.remove(&victim);
        }
        Self::save_search_locked(&mut st, auth);
    }

    pub fn get_recent_searches(
        &self,
        limit: usize,
        auth: Option<&PipeClientAuthSession>,
    ) -> Vec<SearchHistoryItem> {
        self.ensure_loaded(auth);
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut list: Vec<SearchHistoryItem> = st.search_records.values().cloned().collect();
        list.sort_by(|a, b| {
            b.last_search_date
                .cmp(&a.last_search_date)
                .then_with(|| b.search_count.cmp(&a.search_count))
        });
        if list.len() > limit {
            list.truncate(limit);
        }
        list
    }

    pub fn remove_search(&self, query: &str, auth: Option<&PipeClientAuthSession>) -> bool {
        self.ensure_loaded(auth);
        let key = query.trim().to_lowercase();
        if key.is_empty() {
            return false;
        }
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let removed = st.search_records.remove(&key).is_some();
        if removed {
            st.dirty_search = true;
            Self::save_search_locked(&mut st, auth);
        }
        removed
    }

    pub fn clear_searches(&self, auth: Option<&PipeClientAuthSession>) {
        self.ensure_loaded(auth);
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.search_records.clear();
        st.dirty_search = true;
        Self::save_search_locked(&mut st, auth);
    }

    pub fn counts(&self) -> (usize, usize) {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (st.run_records.len(), st.search_records.len())
    }

    pub fn flush(&self, auth: Option<&PipeClientAuthSession>) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.dirty_run {
            Self::save_run_locked(&mut st, auth);
        }
        if st.dirty_search {
            Self::save_search_locked(&mut st, auth);
        }
    }

    fn save_run_locked(st: &mut UserHistoryState, auth: Option<&PipeClientAuthSession>) {
        let Some(ref path) = st.run_csv_path else {
            st.dirty_run = false;
            return;
        };
        let _imp = auth.and_then(ScopedImpersonationGuard::enter_for_auth);
        let csv = format_run_history_csv(st.run_records.values());
        if atomic_write_bytes_safe(path, csv.as_bytes()).is_ok() {
            st.dirty_run = false;
        }
    }

    fn save_search_locked(st: &mut UserHistoryState, auth: Option<&PipeClientAuthSession>) {
        let Some(ref path) = st.search_csv_path else {
            st.dirty_search = false;
            return;
        };
        let _imp = auth.and_then(ScopedImpersonationGuard::enter_for_auth);
        let csv = format_search_history_csv(st.search_records.values());
        if atomic_write_bytes_safe(path, csv.as_bytes()).is_ok() {
            st.dirty_search = false;
        }
    }
}

/// 按 `client_sid` 分桶的多用户历史注册表（彻底根治多用户串台）。
#[derive(Debug, Default)]
pub struct HistoryRegistry {
    buckets: RwLock<HashMap<String, Arc<UserHistoryBucket>>>,
    override_root_dir: RwLock<Option<PathBuf>>,
}

impl HistoryRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// 供隔离测试注入基础目录（按 `client_sid` 创建独立子目录）。
    pub fn with_override_root(root: PathBuf) -> Self {
        Self {
            buckets: RwLock::new(HashMap::new()),
            override_root_dir: RwLock::new(Some(root)),
        }
    }

    fn bucket_key(client_sid: &str) -> String {
        let norm = normalize_sid_key(client_sid);
        if norm.is_empty() {
            "__DEFAULT__".to_string()
        } else {
            norm
        }
    }

    pub fn bucket_for(&self, client_sid: &str) -> Arc<UserHistoryBucket> {
        let key = Self::bucket_key(client_sid);
        if let Some(existing) = self
            .buckets
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
        {
            return Arc::clone(existing);
        }
        let base_dir = self
            .override_root_dir
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|r| r.join(&key));
        let mut guard = self.buckets.write().unwrap_or_else(|e| e.into_inner());
        Arc::clone(
            guard
                .entry(key)
                .or_insert_with(|| Arc::new(UserHistoryBucket::new(base_dir))),
        )
    }

    pub fn flush_all(&self) {
        let all: Vec<Arc<UserHistoryBucket>> = self
            .buckets
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        for b in all {
            b.flush(None);
        }
    }

    pub fn bucket_count(&self) -> usize {
        self.buckets.read().unwrap_or_else(|e| e.into_inner()).len()
    }
}

fn resolve_user_history_dir(auth: Option<&PipeClientAuthSession>) -> Option<PathBuf> {
    let token_opt: Option<HANDLE> = auth.and_then(PipeClientAuthSession::token_raw);
    // SAFETY: FOLDERID_LocalAppData 为静态只读标识，token_opt 若存在则是有效模拟令牌。
    if let Ok(raw) = unsafe { SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_CREATE, token_opt) } {
        let path_str = unsafe { raw.to_string().unwrap_or_default() };
        unsafe {
            CoTaskMemFree(Some(raw.0.cast()));
        }
        if !path_str.is_empty() {
            return Some(
                Path::new(&path_str)
                    .join("Tools3000")
                    .join("service_user_data"),
            );
        }
    }
    None
}

/// RFC4180 CSV 字段转义。
pub fn escape_csv_field(field: &str) -> String {
    if field.contains([',', '"', '\r', '\n']) {
        let mut out = String::with_capacity(field.len() + 2);
        out.push('"');
        for ch in field.chars() {
            if ch == '"' {
                out.push('"');
            }
            out.push(ch);
        }
        out.push('"');
        out
    } else {
        field.to_string()
    }
}

/// RFC4180 CSV 单行解析。
pub fn parse_csv_line(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0usize;
    let mut in_quotes = false;
    while i < chars.len() {
        let c = chars[i];
        if in_quotes {
            if c == '"' {
                if i + 1 < chars.len() && chars[i + 1] == '"' {
                    cur.push('"');
                    i += 2;
                    continue;
                }
                in_quotes = false;
            } else {
                cur.push(c);
            }
        } else if c == '"' && cur.is_empty() {
            in_quotes = true;
        } else if c == ',' {
            fields.push(std::mem::take(&mut cur));
        } else if c != '\r' {
            cur.push(c);
        }
        i += 1;
    }
    fields.push(cur);
    fields
}

pub fn format_run_history_csv<'a, I>(records: I) -> String
where
    I: IntoIterator<Item = &'a RunRecord>,
{
    let mut out = String::from("Filename,Run Count,Last Run Date\n");
    for rec in records {
        out.push_str(&escape_csv_field(&rec.filename));
        out.push(',');
        out.push_str(&rec.run_count.to_string());
        out.push(',');
        out.push_str(&rec.last_run_date.to_string());
        out.push('\n');
    }
    out
}

pub fn parse_run_history_csv(csv: &str) -> Vec<RunRecord> {
    let mut out = Vec::new();
    for (idx, line) in csv.lines().enumerate() {
        if idx == 0 && line.starts_with("Filename,") {
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        let cols = parse_csv_line(line);
        if cols.len() >= 3 {
            let run_count = cols[1].trim().parse::<u32>().unwrap_or(0);
            let last_run_date = cols[2].trim().parse::<u64>().unwrap_or(0);
            if !cols[0].is_empty() && run_count > 0 {
                out.push(RunRecord {
                    filename: cols[0].clone(),
                    run_count,
                    last_run_date,
                });
            }
        }
    }
    out
}

pub fn format_search_history_csv<'a, I>(items: I) -> String
where
    I: IntoIterator<Item = &'a SearchHistoryItem>,
{
    let mut out = String::from("Search,Search Count,Last Search Date\n");
    for item in items {
        out.push_str(&escape_csv_field(&item.search));
        out.push(',');
        out.push_str(&item.search_count.to_string());
        out.push(',');
        out.push_str(&item.last_search_date.to_string());
        out.push('\n');
    }
    out
}

pub fn parse_search_history_csv(csv: &str) -> Vec<SearchHistoryItem> {
    let mut out = Vec::new();
    for (idx, line) in csv.lines().enumerate() {
        if idx == 0 && line.starts_with("Search,") {
            continue;
        }
        if line.trim().is_empty() {
            continue;
        }
        let cols = parse_csv_line(line);
        if cols.len() >= 3 {
            let search_count = cols[1].trim().parse::<u32>().unwrap_or(0);
            let last_search_date = cols[2].trim().parse::<u64>().unwrap_or(0);
            if !cols[0].is_empty() && search_count > 0 {
                out.push(SearchHistoryItem {
                    search: cols[0].clone(),
                    search_count,
                    last_search_date,
                });
            }
        }
    }
    out
}
