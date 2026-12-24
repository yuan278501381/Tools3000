// ─────────────────────────────────────────────────────────────────────────────
// todo_store/wal.rs — 数据目录解析、跨进程独占锁与 WAL 事务/压实引擎
// ─────────────────────────────────────────────────────────────────────────────

use super::datetime::{normalize_line_breaks, now_unix_ms};
use super::types::{TodoDatabase, TodoStoreError, WalRecord, LIST_TASKS};
use crate::constants::{
    TODO_LOCK_FILE_NAME, TODO_LOCK_POLL_INTERVAL_MS, TODO_LOCK_RETRY_DEADLINE_MS,
    TODO_LOCK_STALE_SECS, TODO_WAL_COMPACT_THRESHOLD,
};
use crate::json::{parse_json, JsonValue};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TODO_LOCK_HARD_STALE_SECS: u64 = 60;
const ATOMIC_REPLACE_MAX_ATTEMPTS: usize = 5;
const ATOMIC_REPLACE_RETRY_DELAY_MS: u64 = 15;

static LOCK_TOKEN_SEQ: AtomicU64 = AtomicU64::new(1);
static SNAPSHOT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);
static CORRUPT_QUARANTINE_SEQ: AtomicU64 = AtomicU64::new(1);

#[cfg(windows)]
mod win32_fs {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
    const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    const ERROR_ACCESS_DENIED: u32 = 5;

    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(
            lp_existing_file_name: *const u16,
            lp_new_file_name: *const u16,
            dw_flags: u32,
        ) -> i32;
        fn OpenProcess(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            dw_process_id: u32,
        ) -> *mut core::ffi::c_void;
        fn GetExitCodeProcess(
            h_process: *mut core::ffi::c_void,
            lp_exit_code: *mut u32,
        ) -> i32;
        fn CloseHandle(h_object: *mut core::ffi::c_void) -> i32;
        fn GetLastError() -> u32;
    }

    fn to_wide_null(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn atomic_replace_file(src: &Path, dst: &Path) -> io::Result<()> {
        let src_w = to_wide_null(src.as_os_str());
        let dst_w = to_wide_null(dst.as_os_str());
        // SAFETY: src_w 与 dst_w 为 NUL 结尾有效 UTF-16 宽字符串，MoveFileExW 仅读取指针内容。
        let ok = unsafe {
            MoveFileExW(
                src_w.as_ptr(),
                dst_w.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    pub fn is_process_alive(pid: u32) -> Option<bool> {
        if pid == 0 {
            return None;
        }
        if pid == std::process::id() {
            return Some(true);
        }
        // SAFETY: OpenProcess/GetExitCodeProcess/CloseHandle 为标准 Win32 kernel32 API，句柄非空时必关闭。
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                let err = GetLastError();
                return Some(err == ERROR_ACCESS_DENIED);
            }
            let mut exit_code: u32 = 0;
            let got = GetExitCodeProcess(handle, &mut exit_code);
            let _ = CloseHandle(handle);
            if got != 0 {
                Some(exit_code == STILL_ACTIVE)
            } else {
                None
            }
        }
    }
}

#[cfg(not(windows))]
mod win32_fs {
    use std::fs;
    use std::io;
    use std::path::Path;

    pub fn atomic_replace_file(src: &Path, dst: &Path) -> io::Result<()> {
        fs::rename(src, dst)
    }

    pub fn is_process_alive(pid: u32) -> Option<bool> {
        if pid == 0 {
            return None;
        }
        if pid == std::process::id() {
            return Some(true);
        }
        None
    }
}

fn atomic_replace_with_retry(src: &Path, dst: &Path) -> io::Result<()> {
    let mut last_err: Option<io::Error> = None;
    for attempt in 0..ATOMIC_REPLACE_MAX_ATTEMPTS {
        match win32_fs::atomic_replace_file(src, dst) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt + 1 < ATOMIC_REPLACE_MAX_ATTEMPTS {
                    thread::sleep(Duration::from_millis(ATOMIC_REPLACE_RETRY_DELAY_MS));
                }
            }
        }
    }
    Err(last_err.unwrap_or_else(|| io::Error::new(io::ErrorKind::Other, "atomic replace failed")))
}

fn next_lock_token() -> String {
    let seq = LOCK_TOKEN_SEQ.fetch_add(1, Ordering::Relaxed);
    let ts = now_unix_ms().max(0) as u64;
    format!("{:x}-{:x}-{:x}", std::process::id(), ts, seq)
}

fn parse_lock_pid(content: &str) -> Option<u32> {
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("pid=") {
            let digits = rest.split_whitespace().next().unwrap_or("");
            if let Ok(pid) = digits.parse::<u32>() {
                return Some(pid);
            }
        }
    }
    None
}

fn parse_lock_token(content: &str) -> Option<&str> {
    for line in content.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("token=") {
            let tok = rest.trim();
            if !tok.is_empty() {
                return Some(tok);
            }
        }
    }
    None
}

fn snapshot_backup_path(snapshot_path: &Path) -> PathBuf {
    let mut os = snapshot_path.as_os_str().to_os_string();
    os.push(".bak");
    PathBuf::from(os)
}

fn quarantine_corrupt_snapshot(snapshot_path: &Path) {
    if !snapshot_path.exists() {
        return;
    }
    let epoch_ms = now_unix_ms().max(0);
    let mut base = snapshot_path.as_os_str().to_os_string();
    base.push(format!(".corrupt.{epoch_ms}"));
    let mut corrupt_path = PathBuf::from(base);
    if corrupt_path.exists() {
        let seq = CORRUPT_QUARANTINE_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut alt = snapshot_path.as_os_str().to_os_string();
        alt.push(format!(".corrupt.{epoch_ms}.{seq}"));
        corrupt_path = PathBuf::from(alt);
    }
    if fs::rename(snapshot_path, &corrupt_path).is_err() {
        let _ = fs::copy(snapshot_path, &corrupt_path);
    }
}

enum SnapshotReadOutcome {
    Loaded(TodoDatabase),
    Missing,
    Corrupt,
}

fn try_read_snapshot(path: &Path) -> Result<SnapshotReadOutcome, TodoStoreError> {
    match fs::read_to_string(path) {
        Ok(raw) => match parse_json(&raw) {
            Ok(val) if matches!(val, JsonValue::Object(_)) => {
                Ok(SnapshotReadOutcome::Loaded(TodoDatabase::from_json(&val)))
            }
            _ => Ok(SnapshotReadOutcome::Corrupt),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(SnapshotReadOutcome::Missing),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(SnapshotReadOutcome::Corrupt),
        Err(e) => Err(TodoStoreError::Storage(format!(
            "read snapshot failed: {e}"
        ))),
    }
}

fn restore_snapshot_from_backup_best_effort(data_dir: &Path, bak_path: &Path, snapshot_path: &Path) {
    let seq = SNAPSHOT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = data_dir.join(format!("todo.db.json.{}.{}.tmp", std::process::id(), seq));
    if fs::copy(bak_path, &tmp_path).is_ok() {
        if let Ok(f) = OpenOptions::new().write(true).open(&tmp_path) {
            let _ = f.sync_all();
        }
        if atomic_replace_with_retry(&tmp_path, snapshot_path).is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
    } else {
        let _ = fs::remove_file(&tmp_path);
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 数据目录解析与跨进程独占锁
// ─────────────────────────────────────────────────────────────────────────────

pub fn resolve_todo_data_dir_with_roots_ex(
    explicit_dir: Option<&str>,
    env_todo_dir: Option<&str>,
    env_data_root: Option<&str>,
    exe_dir: Option<&Path>,
    custom_data_dir: Option<&str>,
    local_app_data: Option<&str>,
) -> PathBuf {
    if let Some(raw) = explicit_dir.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(raw);
    }
    if let Some(raw) = env_todo_dir.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(raw);
    }
    if let Some(root) = env_data_root.map(str::trim).filter(|s| !s.is_empty()) {
        let root_path = PathBuf::from(root);
        let todo_dir = root_path.join("todo");
        if todo_dir.is_dir() || root_path.is_dir() {
            return todo_dir;
        }
    }
    // 便携模式探测：命中即 100% 忽略 HKCU 自定义目录指针与 %LOCALAPPDATA%
    if let Some(dir) = exe_dir {
        for portable_root in [".tools3000", "data", "portable_data"] {
            let root_dir = dir.join(portable_root);
            if root_dir.is_dir() {
                return root_dir.join("todo");
            }
        }
        if dir.join("portable.flag").is_file() && !dir.join("unins000.exe").exists() {
            return dir.join("data").join("todo");
        }
    }
    // 安装版自定义数据目录指针（HKCU\Software\Tools3000\DataDir）
    if let Some(custom_dir) =
        custom_data_dir.and_then(crate::config::validate_existing_custom_data_dir)
    {
        return custom_dir.join("todo");
    }
    if let Some(lad) = local_app_data.map(str::trim).filter(|s| !s.is_empty()) {
        return PathBuf::from(lad).join("Tools3000").join("todo");
    }
    env::temp_dir().join("Tools3000").join("todo")
}

pub fn resolve_todo_data_dir_with_roots(
    explicit_dir: Option<&str>,
    env_todo_dir: Option<&str>,
    env_data_root: Option<&str>,
    exe_dir: Option<&Path>,
    local_app_data: Option<&str>,
) -> PathBuf {
    resolve_todo_data_dir_with_roots_ex(
        explicit_dir,
        env_todo_dir,
        env_data_root,
        exe_dir,
        None,
        local_app_data,
    )
}

pub fn resolve_todo_data_dir(explicit_dir: Option<&str>) -> PathBuf {
    let env_todo = env::var("TOOLS3000_TODO_DIR").ok();
    let env_root = env::var("TOOLS3000_DATA_ROOT").ok();
    let exe_path = env::current_exe().ok();
    let exe_dir = exe_path.as_deref().and_then(|p| p.parent());
    let custom_data_dir = crate::config::read_hkcu_custom_data_dir()
        .map(|p| p.to_string_lossy().into_owned());
    let local_app_data = env::var("LOCALAPPDATA").ok();
    resolve_todo_data_dir_with_roots_ex(
        explicit_dir,
        env_todo.as_deref(),
        env_root.as_deref(),
        exe_dir,
        custom_data_dir.as_deref(),
        local_app_data.as_deref(),
    )
}

struct TodoFileLock {
    path: PathBuf,
    token: String,
}

impl TodoFileLock {
    fn acquire(data_dir: &Path) -> Result<Self, TodoStoreError> {
        Self::acquire_with_timeout(data_dir, TODO_LOCK_RETRY_DEADLINE_MS)
    }

    fn acquire_with_timeout(data_dir: &Path, max_wait_ms: u64) -> Result<Self, TodoStoreError> {
        fs::create_dir_all(data_dir)
            .map_err(|e| TodoStoreError::Storage(format!("create todo dir failed: {e}")))?;
        let lock_path = data_dir.join(TODO_LOCK_FILE_NAME);
        let deadline = Instant::now() + Duration::from_millis(max_wait_ms);

        loop {
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&lock_path)
            {
                Ok(mut f) => {
                    let token = next_lock_token();
                    let body = format!("pid={}\ntoken={}\n", std::process::id(), token);
                    let _ = f.write_all(body.as_bytes());
                    let _ = f.flush();
                    drop(f);
                    return Ok(Self {
                        path: lock_path,
                        token,
                    });
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::AlreadyExists | io::ErrorKind::PermissionDenied
                    ) =>
                {
                    if let Ok(meta) = fs::metadata(&lock_path) {
                        if let Ok(modified) = meta.modified() {
                            if let Ok(age) = SystemTime::now().duration_since(modified) {
                                if age >= Duration::from_secs(TODO_LOCK_STALE_SECS) {
                                    let should_reclaim =
                                        if age >= Duration::from_secs(TODO_LOCK_HARD_STALE_SECS) {
                                            true
                                        } else {
                                            match fs::read_to_string(&lock_path)
                                                .ok()
                                                .and_then(|raw| parse_lock_pid(&raw))
                                            {
                                                Some(owner_pid) => matches!(
                                                    win32_fs::is_process_alive(owner_pid),
                                                    Some(false)
                                                ),
                                                None => true,
                                            }
                                        };
                                    if should_reclaim {
                                        let _ = fs::remove_file(&lock_path);
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(TodoStoreError::Storage(format!(
                            "acquire todo lock timeout after {}ms: {}",
                            max_wait_ms,
                            lock_path.display()
                        )));
                    }
                    let remain = deadline.saturating_duration_since(now);
                    thread::sleep(remain.min(Duration::from_millis(TODO_LOCK_POLL_INTERVAL_MS)));
                }
                Err(e) => {
                    return Err(TodoStoreError::Storage(format!(
                        "acquire todo lock failed: {e}"
                    )))
                }
            }
        }
    }
}

impl Drop for TodoFileLock {
    fn drop(&mut self) {
        if let Ok(content) = fs::read_to_string(&self.path) {
            if parse_lock_token(&content) == Some(self.token.as_str()) {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

fn file_sig(path: &Path) -> (u64, u64) {
    match fs::metadata(path) {
        Ok(meta) => {
            let mtime_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0);
            (mtime_ns, meta.len())
        }
        Err(_) => (0, 0),
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// CliTodoStore 主实现
// ─────────────────────────────────────────────────────────────────────────────

pub struct CliTodoStore {
    pub(super) data_dir: PathBuf,
    pub(super) snapshot_path: PathBuf,
    pub(super) wal_path: PathBuf,
    pub(super) db: TodoDatabase,
    pub(super) wal_entries_since_compact: usize,
    pub(super) last_disk_signature: (u64, u64, u64, u64),
}

impl CliTodoStore {
    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self, TodoStoreError> {
        let dir = data_dir.as_ref().to_path_buf();
        let snapshot_path = dir.join("todo.db.json");
        let wal_path = dir.join("todo.wal.jsonl");
        let _lock = TodoFileLock::acquire(&dir)?;
        let (db, replayed, recovered_from_backup) =
            Self::load_from_disk_locked(&dir, &snapshot_path, &wal_path)?;
        if recovered_from_backup {
            let bak_path = snapshot_backup_path(&snapshot_path);
            if bak_path.is_file() {
                restore_snapshot_from_backup_best_effort(&dir, &bak_path, &snapshot_path);
            }
        }
        let sig = Self::compute_sig(&snapshot_path, &wal_path);
        Ok(Self {
            data_dir: dir,
            snapshot_path,
            wal_path,
            db,
            wal_entries_since_compact: replayed,
            last_disk_signature: sig,
        })
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    #[cfg(test)]
    pub fn database(&self) -> &TodoDatabase {
        &self.db
    }

    fn compute_sig(snapshot_path: &Path, wal_path: &Path) -> (u64, u64, u64, u64) {
        let (sm, sl) = file_sig(snapshot_path);
        let (wm, wl) = file_sig(wal_path);
        (sm, sl, wm, wl)
    }

    fn load_from_disk_locked(
        _data_dir: &Path,
        snapshot_path: &Path,
        wal_path: &Path,
    ) -> Result<(TodoDatabase, usize, bool), TodoStoreError> {
        let bak_path = snapshot_backup_path(snapshot_path);
        let (mut db, recovered_from_backup) = match try_read_snapshot(snapshot_path)? {
            SnapshotReadOutcome::Loaded(loaded) => (loaded, false),
            SnapshotReadOutcome::Corrupt => {
                // 主快照损坏：绝不静默归零，先隔离损坏现场再回退 .bak 热备
                quarantine_corrupt_snapshot(snapshot_path);
                match try_read_snapshot(&bak_path) {
                    Ok(SnapshotReadOutcome::Loaded(bak_db)) => (bak_db, true),
                    _ => (TodoDatabase::default(), false),
                }
            }
            SnapshotReadOutcome::Missing => match try_read_snapshot(&bak_path) {
                Ok(SnapshotReadOutcome::Loaded(bak_db)) => (bak_db, true),
                _ => (TodoDatabase::default(), false),
            },
        };

        let mut replayed = 0usize;
        if wal_path.is_file() {
            if let Ok(file) = File::open(wal_path) {
                for line in BufReader::new(file).lines().map_while(Result::ok) {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(val) = parse_json(trimmed) {
                        if let Some(rec) = WalRecord::from_json(&val) {
                            Self::apply_record_in_mem(&mut db, rec);
                            replayed += 1;
                        }
                    }
                }
            }
        }

        for task in &mut db.tasks {
            task.title = normalize_line_breaks(&task.title);
            task.note = normalize_line_breaks(&task.note);
        }
        Ok((db, replayed, recovered_from_backup))
    }

    pub(super) fn apply_record_in_mem(db: &mut TodoDatabase, rec: WalRecord) {
        match rec {
            WalRecord::UpsertGroup { group } => {
                if let Some(existing) = db.groups.iter_mut().find(|g| g.id == group.id) {
                    *existing = group;
                } else {
                    db.groups.push(group);
                }
            }
            WalRecord::DeleteGroup { group_id } => {
                db.groups.retain(|g| g.id != group_id);
                for l in &mut db.lists {
                    if l.group_id == group_id {
                        l.group_id.clear();
                    }
                }
            }
            WalRecord::UpsertList { list } => {
                if let Some(existing) = db.lists.iter_mut().find(|l| l.id == list.id) {
                    *existing = list;
                } else {
                    db.lists.push(list);
                }
            }
            WalRecord::DeleteList { list_id } => {
                db.lists.retain(|l| l.id != list_id);
                for t in &mut db.tasks {
                    if t.list_id == list_id {
                        t.list_id = LIST_TASKS.to_string();
                    }
                }
            }
            WalRecord::DeleteListWithTasks {
                list_id,
                delete_tasks,
            } => {
                db.lists.retain(|l| l.id != list_id);
                if delete_tasks {
                    db.tasks.retain(|t| t.list_id != list_id);
                } else {
                    for t in &mut db.tasks {
                        if t.list_id == list_id {
                            t.list_id = LIST_TASKS.to_string();
                        }
                    }
                }
            }
            WalRecord::UpsertTask { task } => {
                if let Some(existing) = db.tasks.iter_mut().find(|t| t.id == task.id) {
                    *existing = task;
                } else {
                    db.tasks.push(task);
                }
            }
            WalRecord::DeleteTask { task_id } => {
                db.tasks.retain(|t| t.id != task_id);
            }
            WalRecord::UpsertViewPref { view_id, pref } => {
                db.view_prefs.insert(view_id, pref);
            }
            WalRecord::ReplaceAll { db: new_db } => {
                *db = new_db;
            }
        }
    }

    pub(super) fn with_write_tx<T>(
        &mut self,
        op: impl FnOnce(&mut Self) -> Result<(T, Vec<WalRecord>), TodoStoreError>,
    ) -> Result<T, TodoStoreError> {
        let _lock = TodoFileLock::acquire(&self.data_dir)?;
        let cur_sig = Self::compute_sig(&self.snapshot_path, &self.wal_path);
        let mut recovered_from_backup = false;
        if cur_sig != self.last_disk_signature {
            let (fresh_db, replayed, recovered) =
                Self::load_from_disk_locked(&self.data_dir, &self.snapshot_path, &self.wal_path)?;
            self.db = fresh_db;
            self.wal_entries_since_compact = replayed;
            recovered_from_backup = recovered;
        }

        let prev_db = self.db.clone();
        let prev_wal_entries = self.wal_entries_since_compact;
        let (result, records) = match op(self) {
            Ok(pair) => pair,
            Err(e) => {
                self.db = prev_db;
                self.wal_entries_since_compact = prev_wal_entries;
                return Err(e);
            }
        };

        if !records.is_empty() {
            let mut payload = String::new();
            for rec in &records {
                payload.push_str(&rec.to_json().to_json_string());
                payload.push('\n');
            }
            let write_res = (|| -> io::Result<()> {
                let mut file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&self.wal_path)?;
                file.write_all(payload.as_bytes())?;
                file.sync_data()?;
                Ok(())
            })();
            if let Err(e) = write_res {
                self.db = prev_db;
                self.wal_entries_since_compact = prev_wal_entries;
                return Err(TodoStoreError::Storage(format!("write wal failed: {e}")));
            }
            self.wal_entries_since_compact += records.len();
        }

        self.last_disk_signature = Self::compute_sig(&self.snapshot_path, &self.wal_path);

        if self.wal_entries_since_compact >= TODO_WAL_COMPACT_THRESHOLD || recovered_from_backup {
            self.compact_snapshot_locked(!recovered_from_backup)?;
            self.last_disk_signature = Self::compute_sig(&self.snapshot_path, &self.wal_path);
        }
        Ok(result)
    }

    fn compact_snapshot_locked(&mut self, backup_existing: bool) -> Result<(), TodoStoreError> {
        let payload = self.db.to_json().to_json_pretty();
        let seq = SNAPSHOT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = self
            .data_dir
            .join(format!("todo.db.json.{}.{}.tmp", std::process::id(), seq));
        {
            let write_res = (|| -> io::Result<()> {
                let mut file = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&tmp_path)?;
                file.write_all(payload.as_bytes())?;
                file.sync_all()?;
                Ok(())
            })();
            if let Err(e) = write_res {
                let _ = fs::remove_file(&tmp_path);
                return Err(TodoStoreError::Storage(format!(
                    "write snapshot tmp failed: {e}"
                )));
            }
        }
        if backup_existing
            && fs::metadata(&self.snapshot_path)
                .map(|m| m.is_file() && m.len() > 0)
                .unwrap_or(false)
        {
            let bak = snapshot_backup_path(&self.snapshot_path);
            let bak_tmp = self
                .data_dir
                .join(format!("todo.db.json.bak.{}.{}.tmp", std::process::id(), seq));
            if fs::copy(&self.snapshot_path, &bak_tmp).is_ok() {
                if let Ok(f) = OpenOptions::new().write(true).open(&bak_tmp) {
                    let _ = f.sync_all();
                }
                if atomic_replace_with_retry(&bak_tmp, &bak).is_err() {
                    let _ = fs::remove_file(&bak_tmp);
                }
            } else {
                let _ = fs::remove_file(&bak_tmp);
            }
        }
        if let Err(e) = atomic_replace_with_retry(&tmp_path, &self.snapshot_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(TodoStoreError::Storage(format!(
                "replace snapshot failed: {e}"
            )));
        }
        let _ = fs::write(&self.wal_path, b"");
        self.wal_entries_since_compact = 0;
        Ok(())
    }
}

#[cfg(test)]
mod wal_hardening_tests {
    use super::*;
    use crate::todo_store::types::{AddTaskRequest, NoteMutation, UpdateTaskPatch};

    fn temp_wal_dir(tag: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!(
            "t3k_cli_wal_hardening_{tag}_{}_{}",
            std::process::id(),
            now_unix_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn corrupt_snapshot_quarantines_and_recovers_all_tasks_from_bak_and_wal() {
        let dir = temp_wal_dir("corrupt_bak");
        let mut store = CliTodoStore::open(&dir).expect("open empty");
        let list = store
            .create_list("发布清单", None, Some("blue"), None)
            .expect("create list");
        let t1 = store
            .add_task(AddTaskRequest {
                title: "保留在热备中的核心任务".into(),
                list: Some(list.id.clone()),
                note: Some("重要上下文".into()),
                important: true,
                ..Default::default()
            })
            .expect("add t1");
        // 手动触发两次压实以生成 todo.db.json 与 todo.db.json.bak
        store.compact_snapshot_locked(true).expect("first compact");
        let _t2 = store
            .add_task(AddTaskRequest {
                title: "第二次压实任务".into(),
                list: Some(list.id),
                ..Default::default()
            })
            .expect("add t2");
        store.compact_snapshot_locked(true).expect("second compact");
        assert!(dir.join("todo.db.json.bak").is_file());

        // 破坏主快照 todo.db.json 为非法 JSON，并在 WAL 追加一条新记录
        fs::write(dir.join("todo.db.json"), "{broken_snapshot_payload").expect("corrupt main");
        let wal_entry = r#"{"op":"upsert_task","task":{"id":"task_wal_extra_1","list_id":"tasks","title":"灾后 WAL 新任务","note":"","completed":false,"important":false,"in_my_day":false,"my_day_date":"","due_date":"","reminder_at":"","reminder_dismissed_at":"","recurrence":"none","recurrence_interval":1,"recurrence_weekdays":[],"assignee":"","steps":[],"tags":[],"attached_path":"","source_app":"tools3000-cli","created_at":100,"updated_at":100,"completed_at":null,"position":"2026-12-17T05:00:00.000Z","attachments":[]}}"#;
        fs::write(dir.join("todo.wal.jsonl"), format!("{wal_entry}\n")).expect("write wal");

        // 重开必须隔离 .corrupt.* 并从 .bak + WAL 完整恢复全部任务（绝不归零）
        let recovered = CliTodoStore::open(&dir).expect("open recovered");
        assert_eq!(recovered.database().lists.len(), 1);
        let r1 = recovered
            .get_task_by_ref(&t1.id)
            .expect("bak task must be recovered");
        assert_eq!(r1.title, "保留在热备中的核心任务");
        assert_eq!(r1.note, "重要上下文");
        assert!(recovered.get_task_by_ref("task_wal_extra_1").is_ok());

        let has_corrupt = fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(Result::ok)
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("todo.db.json.corrupt.")
            });
        assert!(has_corrupt, "corrupt snapshot must be quarantined");

        // 第二次重开（此时已自愈主快照）仍必须保留全部任务
        let reopened = CliTodoStore::open(&dir).expect("reopen after heal");
        assert!(reopened.get_task_by_ref(&t1.id).is_ok());
        assert!(reopened.get_task_by_ref("task_wal_extra_1").is_ok());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_update_on_stale_cli_store_preserves_external_note_without_lost_update() {
        let dir = temp_wal_dir("no_lost_update");
        let mut store_a = CliTodoStore::open(&dir).expect("open a");
        let t = store_a
            .add_task(AddTaskRequest {
                title: "并发写测试任务".into(),
                note: Some("基础备注".into()),
                ..Default::default()
            })
            .expect("add task");

        // 另一实例 store_b 追加备注
        let mut store_b = CliTodoStore::open(&dir).expect("open b");
        store_b
            .mutate_note(
                &t.id,
                NoteMutation::Append("外部 Agent 追加进展".into()),
                Some("Codex"),
            )
            .expect("append note");

        // 未重载的 store_a 将同一任务切换为 important = true
        let updated = store_a
            .update_task(
                &t.id,
                UpdateTaskPatch {
                    important: Some(true),
                    ..Default::default()
                },
            )
            .expect("update important");
        assert!(updated.important);
        assert!(updated.note.contains("外部 Agent 追加进展"));

        let verified = CliTodoStore::open(&dir).expect("reopen verify");
        let disk_t = verified.get_task_by_ref(&t.id).expect("task present");
        assert!(disk_t.important);
        assert!(disk_t.note.contains("外部 Agent 追加进展"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn todo_file_lock_drop_verifies_token_and_never_deletes_other_owners_lock() {
        let dir = temp_wal_dir("lock_token");
        let lock_path = dir.join(TODO_LOCK_FILE_NAME);

        // 1. 正常获取与释放
        {
            let guard = TodoFileLock::acquire_with_timeout(&dir, 200).expect("acquire");
            let content = fs::read_to_string(&lock_path).expect("read lock");
            assert_eq!(parse_lock_pid(&content), Some(std::process::id()));
            assert_eq!(parse_lock_token(&content), Some(guard.token.as_str()));
        }
        assert!(!lock_path.exists(), "own lock should be cleaned on drop");

        // 2. 锁文件被替换为其他 token 时，旧 guard Drop 绝不可误删
        {
            let guard = TodoFileLock::acquire_with_timeout(&dir, 200).expect("acquire 2");
            fs::write(&lock_path, "pid=888888\ntoken=other-live-process-token\n")
                .expect("replace lock");
            drop(guard);
        }
        assert!(
            lock_path.exists(),
            "old guard must not delete another owner's lock"
        );
        let content = fs::read_to_string(&lock_path).expect("read remaining");
        assert_eq!(parse_lock_token(&content), Some("other-live-process-token"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_todo_data_dir_hkcu_priority_and_invalid_or_offline_fallback() {
        let base = temp_wal_dir("hkcu_priority");
        let env_root = base.join("env_root");
        let portable_exe = base.join("portable_bin");
        let installed_exe = base.join("installed_bin");
        let custom_dir = base.join("custom_hkcu_root");
        let lad = base.join("LocalAppData");

        fs::create_dir_all(&env_root).unwrap();
        fs::create_dir_all(portable_exe.join("data")).unwrap();
        fs::create_dir_all(&installed_exe).unwrap();
        fs::create_dir_all(&custom_dir).unwrap();
        fs::create_dir_all(&lad).unwrap();

        // 1. TOOLS3000_DATA_ROOT > portable > HKCU > %LOCALAPPDATA%\Tools3000
        assert_eq!(
            resolve_todo_data_dir_with_roots_ex(
                None,
                None,
                Some(env_root.to_str().unwrap()),
                Some(&portable_exe),
                Some(custom_dir.to_str().unwrap()),
                Some(lad.to_str().unwrap()),
            ),
            env_root.join("todo")
        );

        // 2. 便携模式 100% 忽略 HKCU 自定义目录指针（即便便携 todo 子目录尚未创建）
        assert_eq!(
            resolve_todo_data_dir_with_roots_ex(
                None,
                None,
                None,
                Some(&portable_exe),
                Some(custom_dir.to_str().unwrap()),
                Some(lad.to_str().unwrap()),
            ),
            portable_exe.join("data").join("todo")
        );

        // 3. 标准安装模式下，存在的 HKCU 自定义目录生效
        assert_eq!(
            resolve_todo_data_dir_with_roots_ex(
                None,
                None,
                None,
                Some(&installed_exe),
                Some(custom_dir.to_str().unwrap()),
                Some(lad.to_str().unwrap()),
            ),
            custom_dir.join("todo")
        );

        // 4. UNC / 相对路径 / 盘符根目录 / 离线盘符安全回退至 %LOCALAPPDATA%\Tools3000\todo
        let offline_drive = ('Q'..='Z')
            .rev()
            .find(|l| !PathBuf::from(format!("{l}:\\")).exists())
            .unwrap_or('Z');
        let offline_dir = format!("{offline_drive}:\\Tools3000Data");
        let expected_std = lad.join("Tools3000").join("todo");
        for bad in [
            "",
            "relative\\path",
            "D:\\",
            "\\\\server\\share\\Tools3000Data",
            "//server/share/Tools3000Data",
            "C:\\Tools3000\\..\\bad",
            offline_dir.as_str(),
        ] {
            assert_eq!(
                resolve_todo_data_dir_with_roots_ex(
                    None,
                    None,
                    None,
                    Some(&installed_exe),
                    Some(bad),
                    Some(lad.to_str().unwrap()),
                ),
                expected_std,
                "invalid/offline custom path {bad:?} must fall back cleanly"
            );
        }

        let _ = fs::remove_dir_all(&base);
    }
}
