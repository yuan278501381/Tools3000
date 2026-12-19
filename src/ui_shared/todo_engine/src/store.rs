// ─────────────────────────────────────────────────────────────────────────────
// store.rs — 纯 Rust 原子 WAL + 快照事务存储引擎（0 外部 C 依赖、亚毫秒检索）
//
// 持久化策略:
//   - 主快照: <data_dir>/todo.db.json（唯一临时文件 + sync_all + Win32 MoveFileExW 原子替换）
//   - 热备快照: <data_dir>/todo.db.json.bak（主快照损坏时自动隔离 .corrupt.<ts> 并无缝回退恢复）
//   - 预写日志: <data_dir>/todo.wal.jsonl（每次写操作 0.1ms 增量追加，达到阈值自动压实）
//   - 跨进程独占锁: <data_dir>/todo.lock（PID 存活校验 + Token 归属防误删 + UI 短超时防冻屏）
//   - 托管附件目录: <data_dir>/attachments/（仅存放剪贴板截图等托管副本，本地引用零复制）
//   - 启动自愈: 加载 todo.db.json 后重放 todo.wal.jsonl 中未压实事务，极端断电 0 丢失
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{
    default_kanban_statuses, extract_hashtags, first_kanban_status_id_of_kind,
    first_open_kanban_status_id, normalize_line_breaks, now_unix_ms, now_utc_rfc3339,
    parse_reminder_unix_ms, resolve_effective_status_id, shift_reminder_for_next_due,
    today_iso_date, KanbanStatus, KanbanStatusKind, ListViewPref, RecurrenceRule, SmartCounts,
    TodoAttachment, TodoDatabase, TodoList, TodoListGroup, TodoSortBy, TodoStep, TodoTask,
    KANBAN_VIEW_MODE_KANBAN, KANBAN_VIEW_MODE_LIST, LIST_ALL, LIST_ASSIGNED, LIST_COMPLETED,
    LIST_GLOBAL_BOARD, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED, LIST_TASKS,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const WAL_COMPACT_THRESHOLD: usize = 32;
const LOCK_FILE_NAME: &str = "todo.lock";
pub const DEFAULT_LOCK_RETRY_DEADLINE_MS: u64 = 2_000;
pub const UI_LOCK_RETRY_DEADLINE_MS: u64 = 350;
const LOCK_STALE_SECS: u64 = 15;
const LOCK_HARD_STALE_SECS: u64 = 60;
const LOCK_POLL_INTERVAL_MS: u64 = 15;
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
        // SAFETY: src_w 与 dst_w 均为以 NUL 结尾的有效 UTF-16 宽字符串，MoveFileExW 仅读取指针内容。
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

fn try_read_snapshot(path: &Path) -> Result<SnapshotReadOutcome, String> {
    match fs::read_to_string(path) {
        Ok(raw) => match serde_json::from_str::<TodoDatabase>(&raw) {
            Ok(db) => Ok(SnapshotReadOutcome::Loaded(db)),
            Err(_) => Ok(SnapshotReadOutcome::Corrupt),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(SnapshotReadOutcome::Missing),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => Ok(SnapshotReadOutcome::Corrupt),
        Err(e) => Err(format!("read snapshot failed: {e}")),
    }
}

struct FileLockGuard {
    path: PathBuf,
    token: String,
}

impl FileLockGuard {
    #[allow(dead_code)]
    fn acquire(data_dir: &Path) -> Result<Self, String> {
        Self::acquire_with_timeout(data_dir, DEFAULT_LOCK_RETRY_DEADLINE_MS)
    }

    fn acquire_with_timeout(data_dir: &Path, max_wait_ms: u64) -> Result<Self, String> {
        fs::create_dir_all(data_dir).map_err(|e| format!("create todo dir failed: {e}"))?;
        let lock_path = data_dir.join(LOCK_FILE_NAME);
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
                                if age >= Duration::from_secs(LOCK_STALE_SECS) {
                                    let should_reclaim =
                                        if age >= Duration::from_secs(LOCK_HARD_STALE_SECS) {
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
                        return Err(format!(
                            "acquire todo lock timeout after {}ms: {}",
                            max_wait_ms,
                            lock_path.display()
                        ));
                    }
                    let remain = deadline.saturating_duration_since(now);
                    thread::sleep(remain.min(Duration::from_millis(LOCK_POLL_INTERVAL_MS)));
                }
                Err(e) => return Err(format!("acquire todo lock failed: {e}")),
            }
        }
    }
}

impl Drop for FileLockGuard {
    fn drop(&mut self) {
        if let Ok(content) = fs::read_to_string(&self.path) {
            if parse_lock_token(&content) == Some(self.token.as_str()) {
                let _ = fs::remove_file(&self.path);
            }
        }
    }
}

fn file_disk_signature(path: &Path) -> (u64, u64) {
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

fn compute_disk_signature(snapshot_path: &Path, wal_path: &Path) -> (u64, u64, u64, u64) {
    let (sm, sl) = file_disk_signature(snapshot_path);
    let (wm, wl) = file_disk_signature(wal_path);
    (sm, sl, wm, wl)
}

static ID_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_unique_id(prefix: &str) -> String {
    let ts = now_unix_ms() as u64;
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{ts:x}_{seq:x}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum WalRecord {
    UpsertGroup {
        group: TodoListGroup,
    },
    DeleteGroup {
        group_id: String,
    },
    UpsertList {
        list: TodoList,
    },
    DeleteList {
        list_id: String,
    },
    DeleteListWithTasks {
        list_id: String,
        delete_tasks: bool,
    },
    UpsertTask {
        task: TodoTask,
    },
    DeleteTask {
        task_id: String,
    },
    UpsertViewPref {
        view_id: String,
        pref: ListViewPref,
    },
    /// 写入某块看板的状态列配置：board_id 为空字符串表示全局看板，否则为自定义清单 ID
    UpsertBoardStatuses {
        board_id: String,
        statuses: Vec<KanbanStatus>,
    },
    ReplaceAll {
        db: TodoDatabase,
    },
}

#[derive(Debug, Clone, Default)]
pub struct QuickAddParams {
    pub title: String,
    pub list_id: String,
    pub note: String,
    pub important: bool,
    pub in_my_day: bool,
    pub due_date: String,
    pub reminder_at: String,
    pub assignee: String,
    pub attached_path: String,
    pub source_app: String,
}

pub struct TodoStore {
    data_dir: PathBuf,
    snapshot_path: PathBuf,
    wal_path: PathBuf,
    db: TodoDatabase,
    wal_entries_since_compact: usize,
    last_disk_signature: (u64, u64, u64, u64),
    lock_timeout_ms: u64,
}

impl TodoStore {
    pub fn default_data_dir() -> PathBuf {
        if let Ok(explicit) = std::env::var("TOOLS3000_TODO_DIR") {
            let trimmed = explicit.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        if let Ok(root) = std::env::var("TOOLS3000_DATA_ROOT") {
            let trimmed = root.trim();
            if !trimmed.is_empty() {
                let root_path = PathBuf::from(trimmed);
                let todo_dir = root_path.join("todo");
                if todo_dir.is_dir() || root_path.is_dir() {
                    return todo_dir;
                }
            }
        }
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("Tools3000").join("todo");
        }
        std::env::temp_dir().join("Tools3000").join("todo")
    }

    pub fn attachments_dir(&self) -> PathBuf {
        self.data_dir.join("attachments")
    }

    fn load_db_from_disk_locked(
        snapshot_path: &Path,
        wal_path: &Path,
    ) -> Result<(TodoDatabase, usize, bool, bool), String> {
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
                    if let Ok(rec) = serde_json::from_str::<WalRecord>(trimmed) {
                        Self::apply_record_in_mem(&mut db, rec);
                        replayed += 1;
                    }
                }
            }
        }

        // 自愈 Microsoft To Do UWP 历史导入遗留的孤立 `\r` (U+000D) 换行符，统一规范为 `\n`
        let mut normalized_any = false;
        for task in &mut db.tasks {
            let norm_title = normalize_line_breaks(&task.title);
            if norm_title != task.title {
                task.title = norm_title;
                normalized_any = true;
            }
            let norm_note = normalize_line_breaks(&task.note);
            if norm_note != task.note {
                task.note = norm_note;
                normalized_any = true;
            }
        }
        Ok((db, replayed, normalized_any, recovered_from_backup))
    }

    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self, String> {
        Self::open_with_lock_timeout(data_dir, UI_LOCK_RETRY_DEADLINE_MS)
    }

    pub fn open_with_lock_timeout(
        data_dir: impl AsRef<Path>,
        lock_timeout_ms: u64,
    ) -> Result<Self, String> {
        let dir = data_dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir).map_err(|e| format!("create todo dir failed: {e}"))?;
        let _lock = FileLockGuard::acquire_with_timeout(&dir, lock_timeout_ms)?;
        let snapshot_path = dir.join("todo.db.json");
        let wal_path = dir.join("todo.wal.jsonl");

        let (db, replayed, normalized_any, recovered_from_backup) =
            Self::load_db_from_disk_locked(&snapshot_path, &wal_path)?;

        let mut store = Self {
            data_dir: dir,
            snapshot_path,
            wal_path,
            db,
            wal_entries_since_compact: replayed,
            last_disk_signature: (0, 0, 0, 0),
            lock_timeout_ms,
        };
        store.refresh_my_day_for_today_locked(&today_iso_date());
        if store.wal_entries_since_compact > 0 || normalized_any || recovered_from_backup {
            let _ = store.compact_snapshot_locked(!recovered_from_backup);
        }
        store.last_disk_signature = store.disk_signature();
        Ok(store)
    }

    pub fn set_lock_timeout_ms(&mut self, lock_timeout_ms: u64) {
        self.lock_timeout_ms = lock_timeout_ms;
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn database(&self) -> &TodoDatabase {
        &self.db
    }

    /// 获取当前磁盘上 todo.db.json 与 todo.wal.jsonl 的轻量签名 `(snap_mtime, snap_len, wal_mtime, wal_len)`
    pub fn disk_signature(&self) -> (u64, u64, u64, u64) {
        compute_disk_signature(&self.snapshot_path, &self.wal_path)
    }

    /// 零成本检测磁盘快照或 WAL 是否被外部进程（如 `t3k todo`）修改
    pub fn has_external_disk_changes(&self) -> bool {
        self.disk_signature() != self.last_disk_signature
    }

    /// 若磁盘签名相较上次记录发生变化，自动持锁重载并返回 `true`；无变化时返回 `false`
    pub fn sync_from_disk_if_changed(&mut self) -> bool {
        if !self.has_external_disk_changes() {
            return false;
        }
        self.reload_from_disk().is_ok()
    }

    /// 跨日自动刷新「我的一天」：非今天的已过期 My Day 自动移出今日（保留在原清单，绝不丢失任务），
    /// 截止日期恰好是今天的未完成任务自动浮现至「我的一天」。
    pub fn refresh_my_day_for_today(&mut self, today: &str) {
        let needs_local_change = self.db.tasks.iter().any(|task| {
            (task.in_my_day && !task.my_day_date.is_empty() && task.my_day_date != today)
                || (!task.completed && !task.in_my_day && task.due_date == today)
        });
        if !needs_local_change && !self.has_external_disk_changes() {
            return;
        }
        let today_owned = today.to_string();
        let _ = self.with_write_tx(|db| {
            let changed_ids = Self::apply_my_day_refresh_on_db(db, &today_owned);
            let mut records = Vec::with_capacity(changed_ids.len());
            for id in changed_ids {
                if let Some(t) = db.tasks.iter().find(|x| x.id == id).cloned() {
                    records.push(WalRecord::UpsertTask { task: t });
                }
            }
            Ok(((), records))
        });
    }

    fn refresh_my_day_for_today_locked(&mut self, today: &str) {
        let changed_ids = Self::apply_my_day_refresh_on_db(&mut self.db, today);
        let mut records = Vec::with_capacity(changed_ids.len());
        for id in changed_ids {
            if let Some(t) = self.db.tasks.iter().find(|x| x.id == id).cloned() {
                records.push(WalRecord::UpsertTask { task: t });
            }
        }
        if !records.is_empty() && Self::append_wal_records_locked(&self.wal_path, &records).is_ok() {
            self.wal_entries_since_compact += records.len();
        }
    }

    fn apply_my_day_refresh_on_db(db: &mut TodoDatabase, today: &str) -> Vec<String> {
        let mut changed_ids = Vec::new();
        for task in &mut db.tasks {
            if task.in_my_day && !task.my_day_date.is_empty() && task.my_day_date != today {
                task.in_my_day = false;
                task.my_day_date.clear();
                changed_ids.push(task.id.clone());
            } else if !task.completed && !task.in_my_day && task.due_date == today {
                task.in_my_day = true;
                task.my_day_date = today.to_string();
                changed_ids.push(task.id.clone());
            }
        }
        changed_ids
    }

    fn apply_record_in_mem(db: &mut TodoDatabase, rec: WalRecord) {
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
                // 安全解散组：绝不删清单或任务，全部归还顶层独立清单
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
            WalRecord::UpsertBoardStatuses { board_id, statuses } => {
                if board_id.trim().is_empty() {
                    db.global_kanban_statuses = statuses;
                } else if let Some(list) = db.lists.iter_mut().find(|l| l.id == board_id) {
                    list.kanban_statuses = statuses;
                }
            }
            WalRecord::ReplaceAll { db: new_db } => {
                *db = new_db;
            }
        }
    }

    fn append_wal_records_locked(wal_path: &Path, records: &[WalRecord]) -> Result<(), String> {
        if records.is_empty() {
            return Ok(());
        }
        let mut buf = String::new();
        for rec in records {
            let line = serde_json::to_string(rec).map_err(|e| format!("serialize wal: {e}"))?;
            buf.push_str(&line);
            buf.push('\n');
        }
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(wal_path)
            .map_err(|e| format!("open wal: {e}"))?;
        file.write_all(buf.as_bytes())
            .map_err(|e| format!("write wal: {e}"))?;
        file.sync_data().map_err(|e| format!("sync wal: {e}"))?;
        Ok(())
    }

    /// 原子事务写入口：持锁 -> 检测外部磁盘变更并先重载合并 -> 在最新状态上执行变更 -> 落盘 WAL / 压实 -> 提交内存。
    /// 失败时绝不污染 `self.db`，根治跨进程 Lost Update 与内存/磁盘分裂。
    fn with_write_tx<T>(
        &mut self,
        op: impl FnOnce(&mut TodoDatabase) -> Result<(T, Vec<WalRecord>), String>,
    ) -> Result<T, String> {
        let _lock = FileLockGuard::acquire_with_timeout(&self.data_dir, self.lock_timeout_ms)?;
        let cur_sig = self.disk_signature();
        let (mut working_db, mut working_wal_entries, recovered_from_backup) =
            if cur_sig != self.last_disk_signature {
                let (fresh_db, replayed, _normalized, recovered) =
                    Self::load_db_from_disk_locked(&self.snapshot_path, &self.wal_path)?;
                (fresh_db, replayed, recovered)
            } else {
                (self.db.clone(), self.wal_entries_since_compact, false)
            };

        let (result, records) = op(&mut working_db)?;

        if !records.is_empty() {
            Self::append_wal_records_locked(&self.wal_path, &records)?;
            working_wal_entries += records.len();
        }

        // WAL 已成功落盘后再提交内存态，确保后续即便压实偶发失败，内存仍与磁盘（快照+WAL）保持真值一致
        self.db = working_db;
        self.wal_entries_since_compact = working_wal_entries;
        self.last_disk_signature = self.disk_signature();

        if self.wal_entries_since_compact >= WAL_COMPACT_THRESHOLD || recovered_from_backup {
            self.compact_snapshot_locked(!recovered_from_backup)?;
            self.last_disk_signature = self.disk_signature();
        }
        Ok(result)
    }

    fn compact_db_to_disk_locked(
        data_dir: &Path,
        snapshot_path: &Path,
        wal_path: &Path,
        db: &TodoDatabase,
        backup_existing: bool,
    ) -> Result<(), String> {
        let payload =
            serde_json::to_string_pretty(db).map_err(|e| format!("serialize snapshot: {e}"))?;
        let seq = SNAPSHOT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_path = data_dir.join(format!("todo.db.json.{}.{}.tmp", std::process::id(), seq));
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
                return Err(format!("write tmp: {e}"));
            }
        }
        if backup_existing
            && fs::metadata(snapshot_path)
                .map(|m| m.is_file() && m.len() > 0)
                .unwrap_or(false)
        {
            let bak = snapshot_backup_path(snapshot_path);
            let bak_tmp =
                data_dir.join(format!("todo.db.json.bak.{}.{}.tmp", std::process::id(), seq));
            if fs::copy(snapshot_path, &bak_tmp).is_ok() {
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
        if let Err(e) = atomic_replace_with_retry(&tmp_path, snapshot_path) {
            let _ = fs::remove_file(&tmp_path);
            return Err(format!("replace snapshot: {e}"));
        }
        let _ = fs::write(wal_path, b"");
        Ok(())
    }

    fn compact_snapshot_locked(&mut self, backup_existing: bool) -> Result<(), String> {
        Self::compact_db_to_disk_locked(
            &self.data_dir,
            &self.snapshot_path,
            &self.wal_path,
            &self.db,
            backup_existing,
        )?;
        self.wal_entries_since_compact = 0;
        Ok(())
    }

    pub fn compact_snapshot(&mut self) -> Result<(), String> {
        let _lock = FileLockGuard::acquire_with_timeout(&self.data_dir, self.lock_timeout_ms)?;
        let mut recovered_from_backup = false;
        if self.disk_signature() != self.last_disk_signature {
            let (fresh_db, replayed, _normalized, recovered) =
                Self::load_db_from_disk_locked(&self.snapshot_path, &self.wal_path)?;
            self.db = fresh_db;
            self.wal_entries_since_compact = replayed;
            recovered_from_backup = recovered;
        }
        self.compact_snapshot_locked(!recovered_from_backup)?;
        self.last_disk_signature = self.disk_signature();
        Ok(())
    }

    pub fn create_list(&mut self, name: &str, color: &str, icon: &str) -> Result<TodoList, String> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err("list_name_empty".to_string());
        }
        let list = TodoList {
            id: next_unique_id("list"),
            name: clean.to_string(),
            color: if color.trim().is_empty() {
                "blue".into()
            } else {
                color.trim().into()
            },
            icon: if icon.trim().is_empty() {
                "list".into()
            } else {
                icon.trim().into()
            },
            created_at: now_unix_ms(),
            position: now_utc_rfc3339(),
            theme_id: String::new(),
            sort_by: TodoSortBy::Default,
            sort_asc: false,
            group_id: String::new(),
            kanban_statuses: default_kanban_statuses(),
        };
        self.with_write_tx(|db| {
            let rec = WalRecord::UpsertList { list: list.clone() };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((list, vec![rec]))
        })
    }

    pub fn create_group(&mut self, name: &str) -> Result<TodoListGroup, String> {
        let clean = name.trim();
        let resolved_name = if clean.is_empty() {
            "未命名的组".to_string()
        } else {
            clean.to_string()
        };
        let group = TodoListGroup {
            id: next_unique_id("grp"),
            name: resolved_name,
            position: now_utc_rfc3339(),
            collapsed: false,
            created_at: now_unix_ms(),
        };
        self.with_write_tx(|db| {
            let rec = WalRecord::UpsertGroup {
                group: group.clone(),
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((group, vec![rec]))
        })
    }

    pub fn rename_group(
        &mut self,
        group_id: &str,
        new_name: &str,
    ) -> Result<Option<TodoListGroup>, String> {
        let clean = new_name.trim();
        if clean.is_empty() {
            return Err("group_name_empty".to_string());
        }
        let gid = group_id.to_string();
        let clean_owned = clean.to_string();
        self.with_write_tx(|db| {
            let Some(group) = db.groups.iter_mut().find(|g| g.id == gid) else {
                return Ok((None, Vec::new()));
            };
            group.name = clean_owned;
            let cloned = group.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertGroup { group: cloned }],
            ))
        })
    }

    pub fn toggle_group_collapsed(&mut self, group_id: &str) -> Result<Option<bool>, String> {
        let gid = group_id.to_string();
        self.with_write_tx(|db| {
            let Some(group) = db.groups.iter_mut().find(|g| g.id == gid) else {
                return Ok((None, Vec::new()));
            };
            group.collapsed = !group.collapsed;
            let next = group.collapsed;
            let cloned = group.clone();
            Ok((Some(next), vec![WalRecord::UpsertGroup { group: cloned }]))
        })
    }

    /// 安全解散清单分组：仅删除组容器，组内所有清单安全释放回顶层（绝不删除清单与任务）
    pub fn delete_group(&mut self, group_id: &str) -> Result<bool, String> {
        let gid = group_id.to_string();
        self.with_write_tx(|db| {
            if !db.groups.iter().any(|g| g.id == gid) {
                return Ok((false, Vec::new()));
            }
            let rec = WalRecord::DeleteGroup { group_id: gid };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((true, vec![rec]))
        })
    }

    /// 将自定义清单移入指定分组（`group_id` 为空字符串时表示移出分组回到顶层）
    pub fn assign_list_to_group(&mut self, list_id: &str, group_id: &str) -> Result<bool, String> {
        let target = group_id.trim().to_string();
        let lid = list_id.to_string();
        self.with_write_tx(|db| {
            if !target.is_empty() && !db.groups.iter().any(|g| g.id == target) {
                return Err("group_not_found".to_string());
            }
            let Some(list) = db.lists.iter_mut().find(|l| l.id == lid) else {
                return Ok((false, Vec::new()));
            };
            if list.group_id == target {
                return Ok((true, Vec::new()));
            }
            list.group_id = target;
            let cloned = list.clone();
            Ok((true, vec![WalRecord::UpsertList { list: cloned }]))
        })
    }

    /// 深拷贝指定清单及其全部任务（保留分组、主题、排序及所有子步骤/备注/标签/附件）
    pub fn duplicate_list(&mut self, list_id: &str) -> Result<Option<TodoList>, String> {
        let lid = list_id.to_string();
        self.with_write_tx(|db| {
            let Some(orig) = db.lists.iter().find(|l| l.id == lid).cloned() else {
                return Ok((None, Vec::new()));
            };
            let now = now_unix_ms();
            let base_copy_name = format!("{} (副本)", orig.name);
            let mut copy_name = base_copy_name;
            let mut suffix = 2usize;
            while db
                .lists
                .iter()
                .any(|l| l.name.eq_ignore_ascii_case(&copy_name))
            {
                copy_name = format!("{} (副本 {})", orig.name, suffix);
                suffix += 1;
            }
            let new_list = TodoList {
                id: next_unique_id("list"),
                name: copy_name,
                color: orig.color.clone(),
                icon: orig.icon.clone(),
                created_at: now,
                position: now_utc_rfc3339(),
                theme_id: orig.theme_id.clone(),
                sort_by: orig.sort_by,
                sort_asc: orig.sort_asc,
                group_id: orig.group_id.clone(),
                kanban_statuses: if orig.kanban_statuses.is_empty() {
                    default_kanban_statuses()
                } else {
                    orig.kanban_statuses.clone()
                },
            };
            let source_tasks: Vec<TodoTask> = db
                .tasks
                .iter()
                .filter(|t| t.list_id == lid)
                .cloned()
                .collect();

            let mut records = Vec::with_capacity(1 + source_tasks.len());
            let list_rec = WalRecord::UpsertList {
                list: new_list.clone(),
            };
            Self::apply_record_in_mem(db, list_rec.clone());
            records.push(list_rec);

            for src in source_tasks {
                let copied_steps = src
                    .steps
                    .into_iter()
                    .map(|s| TodoStep {
                        id: next_unique_id("step"),
                        title: s.title,
                        completed: s.completed,
                    })
                    .collect();
                let copied_atts = src
                    .attachments
                    .into_iter()
                    .map(|mut a| {
                        a.id = next_unique_id("att");
                        a.is_managed_copy = false;
                        a
                    })
                    .collect();
                let cloned_task = TodoTask {
                    id: next_unique_id("task"),
                    list_id: new_list.id.clone(),
                    steps: copied_steps,
                    attachments: copied_atts,
                    created_at: now,
                    updated_at: now,
                    ..src
                };
                let task_rec = WalRecord::UpsertTask { task: cloned_task };
                Self::apply_record_in_mem(db, task_rec.clone());
                records.push(task_rec);
            }
            Ok((Some(new_list), records))
        })
    }

    pub fn rename_list(&mut self, list_id: &str, new_name: &str) -> Result<Option<TodoList>, String> {
        let clean = new_name.trim();
        if clean.is_empty() {
            return Err("list_name_empty".to_string());
        }
        let lid = list_id.to_string();
        let clean_owned = clean.to_string();
        self.with_write_tx(|db| {
            let Some(list) = db.lists.iter_mut().find(|l| l.id == lid) else {
                return Ok((None, Vec::new()));
            };
            list.name = clean_owned;
            let cloned = list.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertList { list: cloned }],
            ))
        })
    }

    pub fn delete_list(&mut self, list_id: &str) -> Result<bool, String> {
        self.delete_list_with_options(list_id, false)
    }

    pub fn delete_list_with_options(
        &mut self,
        list_id: &str,
        delete_tasks: bool,
    ) -> Result<bool, String> {
        let lid = list_id.to_string();
        self.with_write_tx(|db| {
            if !db.lists.iter().any(|l| l.id == lid) {
                return Ok((false, Vec::new()));
            }
            let rec = WalRecord::DeleteListWithTasks {
                list_id: lid,
                delete_tasks,
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((true, vec![rec]))
        })
    }

    fn normalize_board_record_id(board_id: &str) -> String {
        let trimmed = board_id.trim();
        if trimmed.is_empty() || trimmed == LIST_GLOBAL_BOARD {
            String::new()
        } else {
            trimmed.to_string()
        }
    }

    fn list_statuses_in_db(db: &TodoDatabase, list_id: &str) -> Vec<KanbanStatus> {
        db.lists
            .iter()
            .find(|l| l.id == list_id)
            .map(|l| {
                if l.kanban_statuses.is_empty() {
                    default_kanban_statuses()
                } else {
                    l.kanban_statuses.clone()
                }
            })
            .unwrap_or_else(default_kanban_statuses)
    }

    fn global_statuses_in_db(db: &TodoDatabase) -> Vec<KanbanStatus> {
        if db.global_kanban_statuses.is_empty() {
            default_kanban_statuses()
        } else {
            db.global_kanban_statuses.clone()
        }
    }

    fn board_statuses_in_db(db: &TodoDatabase, record_board_id: &str) -> Vec<KanbanStatus> {
        if record_board_id.trim().is_empty() {
            Self::global_statuses_in_db(db)
        } else {
            Self::list_statuses_in_db(db, record_board_id)
        }
    }

    /// 完成勾选 ↔ 看板状态列双向联动：
    /// - 完成：项目状态与全局状态分别落到各自看板首个完成列（若存在）；
    /// - 取消完成：若当前落在完成列，则回到各自看板首个待处理/非完成列。
    fn sync_task_status_for_completed(
        task: &mut TodoTask,
        list_statuses: &[KanbanStatus],
        global_statuses: &[KanbanStatus],
    ) {
        if task.completed {
            if let Some(done_id) =
                first_kanban_status_id_of_kind(list_statuses, KanbanStatusKind::Done)
            {
                task.project_status_id = done_id;
            } else if task.project_status_id.trim().is_empty()
                || !list_statuses
                    .iter()
                    .any(|s| s.id == task.project_status_id.trim())
            {
                task.project_status_id = resolve_effective_status_id(task, list_statuses, false);
            }
            if let Some(done_id) =
                first_kanban_status_id_of_kind(global_statuses, KanbanStatusKind::Done)
            {
                task.global_status_id = done_id;
            } else if task.global_status_id.trim().is_empty()
                || !global_statuses
                    .iter()
                    .any(|s| s.id == task.global_status_id.trim())
            {
                task.global_status_id = resolve_effective_status_id(task, global_statuses, true);
            }
        } else {
            let stored_project = task.project_status_id.trim().to_string();
            if list_statuses
                .iter()
                .any(|s| s.id == stored_project && s.is_done())
            {
                if let Some(open_id) = first_open_kanban_status_id(list_statuses) {
                    task.project_status_id = open_id;
                }
            } else if stored_project.is_empty()
                || !list_statuses.iter().any(|s| s.id == stored_project)
            {
                task.project_status_id = resolve_effective_status_id(task, list_statuses, false);
            }
            let stored_global = task.global_status_id.trim().to_string();
            if global_statuses
                .iter()
                .any(|s| s.id == stored_global && s.is_done())
            {
                if let Some(open_id) = first_open_kanban_status_id(global_statuses) {
                    task.global_status_id = open_id;
                }
            } else if stored_global.is_empty()
                || !global_statuses.iter().any(|s| s.id == stored_global)
            {
                task.global_status_id = resolve_effective_status_id(task, global_statuses, true);
            }
        }
    }

    /// 项目看板有效状态列（旧数据/空配置自动回退默认三列）
    pub fn kanban_statuses_for_list(&self, list_id: &str) -> Vec<KanbanStatus> {
        Self::list_statuses_in_db(&self.db, list_id)
    }

    /// 全局看板有效状态列
    pub fn global_kanban_statuses(&self) -> Vec<KanbanStatus> {
        Self::global_statuses_in_db(&self.db)
    }

    /// 通用看板状态列读取：传入清单 ID 或 LIST_GLOBAL_BOARD/"" 读取全局看板
    pub fn board_statuses(&self, board_id: &str) -> Vec<KanbanStatus> {
        let record = Self::normalize_board_record_id(board_id);
        Self::board_statuses_in_db(&self.db, &record)
    }

    /// 读取视图显示模式（"list" 或 "kanban"）
    pub fn get_view_mode(&self, view_id: &str) -> String {
        match self.db.view_prefs.get(view_id) {
            Some(pref) if pref.view_mode.trim().eq_ignore_ascii_case(KANBAN_VIEW_MODE_KANBAN) => {
                KANBAN_VIEW_MODE_KANBAN.to_string()
            }
            _ => KANBAN_VIEW_MODE_LIST.to_string(),
        }
    }

    /// 持久化视图显示模式（列表/看板），与主题/排序偏好共享同一 view_prefs 条目
    pub fn set_view_mode(&mut self, view_id: &str, mode: &str) -> Result<(), String> {
        let vid = view_id.to_string();
        let normalized = if mode.trim().eq_ignore_ascii_case(KANBAN_VIEW_MODE_KANBAN) {
            KANBAN_VIEW_MODE_KANBAN
        } else {
            KANBAN_VIEW_MODE_LIST
        };
        self.with_write_tx(|db| {
            let pref = db.view_prefs.entry(vid.clone()).or_default();
            pref.view_mode = normalized.to_string();
            let cloned = pref.clone();
            Ok((
                (),
                vec![WalRecord::UpsertViewPref {
                    view_id: vid.clone(),
                    pref: cloned,
                }],
            ))
        })
    }

    /// 新增看板状态列（项目看板传入清单 ID，全局看板传入 LIST_GLOBAL_BOARD 或空串）
    pub fn add_kanban_status(
        &mut self,
        board_id: &str,
        name: &str,
        kind: Option<KanbanStatusKind>,
        color: &str,
    ) -> Result<KanbanStatus, String> {
        let record_board = Self::normalize_board_record_id(board_id);
        let clean_name = {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                "新状态".to_string()
            } else {
                trimmed.to_string()
            }
        };
        let resolved_kind = kind.unwrap_or(KanbanStatusKind::Todo);
        let resolved_color = if color.trim().is_empty() {
            "blue".to_string()
        } else {
            color.trim().to_string()
        };
        self.with_write_tx(|db| {
            if !record_board.is_empty() && !db.lists.iter().any(|l| l.id == record_board) {
                return Err("kanban_board_not_found".to_string());
            }
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let new_status = KanbanStatus {
                id: next_unique_id("ks"),
                name: clean_name.clone(),
                color: resolved_color.clone(),
                kind: resolved_kind,
                collapsed: false,
                created_at: now_unix_ms(),
            };
            statuses.push(new_status.clone());
            let rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses,
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((new_status, vec![rec]))
        })
    }

    pub fn rename_kanban_status(
        &mut self,
        board_id: &str,
        status_id: &str,
        new_name: &str,
    ) -> Result<Option<KanbanStatus>, String> {
        let clean = new_name.trim();
        if clean.is_empty() {
            return Err("kanban_status_name_empty".to_string());
        }
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        let clean_owned = clean.to_string();
        self.with_write_tx(|db| {
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(status) = statuses.iter_mut().find(|s| s.id == sid) else {
                return Ok((None, Vec::new()));
            };
            status.name = clean_owned.clone();
            let updated = status.clone();
            let rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses,
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((Some(updated), vec![rec]))
        })
    }

    pub fn move_kanban_status(
        &mut self,
        board_id: &str,
        status_id: &str,
        delta: i32,
    ) -> Result<Vec<KanbanStatus>, String> {
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        self.with_write_tx(|db| {
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(idx) = statuses.iter().position(|s| s.id == sid) else {
                return Ok((statuses, Vec::new()));
            };
            let new_idx = (idx as i32 + delta).clamp(0, statuses.len().saturating_sub(1) as i32) as usize;
            if new_idx == idx {
                return Ok((statuses, Vec::new()));
            }
            let moved = statuses.remove(idx);
            statuses.insert(new_idx, moved);
            let rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses: statuses.clone(),
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((statuses, vec![rec]))
        })
    }

    pub fn toggle_kanban_status_collapsed(
        &mut self,
        board_id: &str,
        status_id: &str,
    ) -> Result<Option<bool>, String> {
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        self.with_write_tx(|db| {
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(status) = statuses.iter_mut().find(|s| s.id == sid) else {
                return Ok((None, Vec::new()));
            };
            status.collapsed = !status.collapsed;
            let collapsed = status.collapsed;
            let rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses,
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((Some(collapsed), vec![rec]))
        })
    }

    /// 修改看板状态列的语义标识色（如 blue / violet / amber / teal / rose / green / slate）
    pub fn set_kanban_status_color(
        &mut self,
        board_id: &str,
        status_id: &str,
        new_color: &str,
    ) -> Result<Option<KanbanStatus>, String> {
        let clean = new_color.trim();
        if clean.is_empty() {
            return Err("kanban_status_color_empty".to_string());
        }
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        let clean_owned = clean.to_string();
        self.with_write_tx(|db| {
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(status) = statuses.iter_mut().find(|s| s.id == sid) else {
                return Ok((None, Vec::new()));
            };
            if status.color == clean_owned {
                return Ok((Some(status.clone()), Vec::new()));
            }
            status.color = clean_owned.clone();
            let updated = status.clone();
            let rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses,
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((Some(updated), vec![rec]))
        })
    }

    pub fn set_kanban_status_kind(
        &mut self,
        board_id: &str,
        status_id: &str,
        new_kind: KanbanStatusKind,
    ) -> Result<Option<KanbanStatus>, String> {
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        let board_is_global = record_board.is_empty();
        self.with_write_tx(|db| {
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(status_idx) = statuses.iter().position(|s| s.id == sid) else {
                return Ok((None, Vec::new()));
            };
            let old_kind = statuses[status_idx].kind;
            if old_kind == new_kind {
                return Ok((Some(statuses[status_idx].clone()), Vec::new()));
            }
            let old_statuses_snapshot = statuses.clone();
            statuses[status_idx].kind = new_kind;
            let updated_status = statuses[status_idx].clone();
            let statuses_snapshot = statuses.clone();
            // 在应用新列语义前按旧状态解析受影响任务，避免完成态一致性回退导致漏判
            let affected: Vec<usize> = (0..db.tasks.len())
                .filter(|&idx| {
                    if !board_is_global && db.tasks[idx].list_id != record_board {
                        return false;
                    }
                    resolve_effective_status_id(&db.tasks[idx], &old_statuses_snapshot, board_is_global)
                        == sid
                })
                .collect();
            let status_rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses: statuses_snapshot,
            };
            Self::apply_record_in_mem(db, status_rec.clone());
            let mut records = vec![status_rec];

            let now = now_unix_ms();
            let global_statuses = Self::global_statuses_in_db(db);
            let mut task_records = Vec::new();
            for idx in affected {
                let task_list_id = db.tasks[idx].list_id.clone();
                let mut changed = false;
                if new_kind == KanbanStatusKind::Done && !db.tasks[idx].completed {
                    db.tasks[idx].completed = true;
                    db.tasks[idx].completed_at = Some(now);
                    changed = true;
                    if board_is_global {
                        let list_statuses = Self::list_statuses_in_db(db, &task_list_id);
                        if let Some(done_id) =
                            first_kanban_status_id_of_kind(&list_statuses, KanbanStatusKind::Done)
                        {
                            db.tasks[idx].project_status_id = done_id;
                        }
                    } else if let Some(done_id) =
                        first_kanban_status_id_of_kind(&global_statuses, KanbanStatusKind::Done)
                    {
                        db.tasks[idx].global_status_id = done_id;
                    }
                } else if old_kind == KanbanStatusKind::Done
                    && new_kind != KanbanStatusKind::Done
                    && db.tasks[idx].completed
                {
                    db.tasks[idx].completed = false;
                    db.tasks[idx].completed_at = None;
                    changed = true;
                    if board_is_global {
                        let list_statuses = Self::list_statuses_in_db(db, &task_list_id);
                        if let Some(open_id) = first_open_kanban_status_id(&list_statuses) {
                            db.tasks[idx].project_status_id = open_id;
                        }
                    } else if let Some(open_id) =
                        first_open_kanban_status_id(&global_statuses)
                    {
                        db.tasks[idx].global_status_id = open_id;
                    }
                }
                if changed {
                    db.tasks[idx].updated_at = now;
                    let cloned = db.tasks[idx].clone();
                    task_records.push(WalRecord::UpsertTask { task: cloned });
                }
            }
            records.extend(task_records);
            Ok((Some(updated_status), records))
        })
    }

    /// 删除状态列（至少保留一列）；该列任务自动迁移到剩余列（优先同语义类型列，否则首列）
    pub fn delete_kanban_status(
        &mut self,
        board_id: &str,
        status_id: &str,
    ) -> Result<bool, String> {
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        let board_is_global = record_board.is_empty();
        self.with_write_tx(|db| {
            let old_statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(idx) = old_statuses.iter().position(|s| s.id == sid) else {
                return Ok((false, Vec::new()));
            };
            if old_statuses.len() <= 1 {
                return Err("kanban_status_last_column".to_string());
            }
            let deleted = old_statuses[idx].clone();
            let mut statuses = old_statuses.clone();
            statuses.remove(idx);
            let fallback = statuses
                .iter()
                .find(|s| s.kind == deleted.kind)
                .cloned()
                .or_else(|| statuses.first().cloned())
                .ok_or_else(|| "kanban_status_last_column".to_string())?;
            let status_rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses,
            };
            Self::apply_record_in_mem(db, status_rec.clone());
            let mut records = vec![status_rec];
            let now = now_unix_ms();
            let mut affected = Vec::new();
            for idx in 0..db.tasks.len() {
                if !board_is_global && db.tasks[idx].list_id != record_board {
                    continue;
                }
                let eff = resolve_effective_status_id(&db.tasks[idx], &old_statuses, board_is_global);
                if eff == sid {
                    affected.push(idx);
                }
            }
            let global_statuses = Self::global_statuses_in_db(db);
            for idx in affected {
                let task_list_id = db.tasks[idx].list_id.clone();
                if board_is_global {
                    db.tasks[idx].global_status_id = fallback.id.clone();
                } else {
                    db.tasks[idx].project_status_id = fallback.id.clone();
                }
                // 若删除列与目标回退列的完成语义不同，同步完成勾选与另一块看板状态避免状态撕裂
                if fallback.is_done() && !db.tasks[idx].completed {
                    db.tasks[idx].completed = true;
                    db.tasks[idx].completed_at = Some(now);
                    if board_is_global {
                        let list_statuses = Self::list_statuses_in_db(db, &task_list_id);
                        if let Some(done_id) =
                            first_kanban_status_id_of_kind(&list_statuses, KanbanStatusKind::Done)
                        {
                            db.tasks[idx].project_status_id = done_id;
                        }
                    } else if let Some(done_id) =
                        first_kanban_status_id_of_kind(&global_statuses, KanbanStatusKind::Done)
                    {
                        db.tasks[idx].global_status_id = done_id;
                    }
                } else if !fallback.is_done() && deleted.is_done() && db.tasks[idx].completed {
                    db.tasks[idx].completed = false;
                    db.tasks[idx].completed_at = None;
                    if board_is_global {
                        let list_statuses = Self::list_statuses_in_db(db, &task_list_id);
                        if let Some(open_id) = first_open_kanban_status_id(&list_statuses) {
                            db.tasks[idx].project_status_id = open_id;
                        }
                    } else if let Some(open_id) = first_open_kanban_status_id(&global_statuses) {
                        db.tasks[idx].global_status_id = open_id;
                    }
                }
                db.tasks[idx].updated_at = now;
                let cloned = db.tasks[idx].clone();
                records.push(WalRecord::UpsertTask { task: cloned });
            }
            Ok((true, records))
        })
    }

    /// 拖动卡片跨列：更新项目看板或全局看板状态，并依据目标列语义联动 completed 完成勾选
    pub fn set_task_board_status(
        &mut self,
        task_id: &str,
        board_id: &str,
        status_id: &str,
    ) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        let record_board = Self::normalize_board_record_id(board_id);
        let status_id = status_id.trim().to_string();
        self.with_write_tx(|db| {
            let global_board = record_board.is_empty();
            let Some(task_idx) = db.tasks.iter().position(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            let task_list_id = db.tasks[task_idx].list_id.clone();
            let target_statuses = if global_board {
                Self::global_statuses_in_db(db)
            } else {
                Self::list_statuses_in_db(db, &task_list_id)
            };
            let Some(target_status) = target_statuses.iter().find(|s| s.id == status_id).cloned() else {
                return Err("kanban_status_not_found".to_string());
            };
            let global_statuses = Self::global_statuses_in_db(db);
            let list_statuses = Self::list_statuses_in_db(db, &task_list_id);
            let target_is_done = target_status.kind == KanbanStatusKind::Done;
            let now = now_unix_ms();
            let task = &mut db.tasks[task_idx];
            if target_is_done {
                if !task.completed {
                    task.completed = true;
                    task.completed_at = Some(now);
                } else if task.completed_at.is_none() {
                    task.completed_at = Some(now);
                }
            } else if task.completed {
                task.completed = false;
                task.completed_at = None;
            }
            if global_board {
                task.global_status_id = target_status.id.clone();
                if target_is_done {
                    if let Some(done_id) =
                        first_kanban_status_id_of_kind(&list_statuses, KanbanStatusKind::Done)
                    {
                        task.project_status_id = done_id;
                    }
                } else {
                    let stored_project = task.project_status_id.trim().to_string();
                    if list_statuses
                        .iter()
                        .any(|s| s.id == stored_project && s.is_done())
                    {
                        if let Some(open_id) = first_open_kanban_status_id(&list_statuses) {
                            task.project_status_id = open_id;
                        }
                    } else if stored_project.is_empty() {
                        if let Some(open_id) = first_open_kanban_status_id(&list_statuses) {
                            task.project_status_id = open_id;
                        }
                    }
                }
            } else {
                task.project_status_id = target_status.id.clone();
                if target_is_done {
                    if let Some(done_id) =
                        first_kanban_status_id_of_kind(&global_statuses, KanbanStatusKind::Done)
                    {
                        task.global_status_id = done_id;
                    }
                } else {
                    let stored_global = task.global_status_id.trim().to_string();
                    if global_statuses
                        .iter()
                        .any(|s| s.id == stored_global && s.is_done())
                    {
                        if let Some(open_id) = first_open_kanban_status_id(&global_statuses) {
                            task.global_status_id = open_id;
                        }
                    } else if stored_global.is_empty() {
                        if let Some(open_id) = first_open_kanban_status_id(&global_statuses) {
                            task.global_status_id = open_id;
                        }
                    }
                }
            }
            task.updated_at = now;
            let updated = task.clone();
            Ok((
                Some(updated.clone()),
                vec![WalRecord::UpsertTask { task: updated }],
            ))
        })
    }

    /// 项目看板拖拽快捷入口
    pub fn set_task_project_status(
        &mut self,
        task_id: &str,
        list_id: &str,
        status_id: &str,
    ) -> Result<Option<TodoTask>, String> {
        self.set_task_board_status(task_id, list_id, status_id)
    }

    /// 全局看板拖拽快捷入口
    pub fn set_task_global_status(
        &mut self,
        task_id: &str,
        status_id: &str,
    ) -> Result<Option<TodoTask>, String> {
        self.set_task_board_status(task_id, LIST_GLOBAL_BOARD, status_id)
    }

    pub fn get_view_theme(&self, view_id: &str) -> String {
        if let Some(list) = self.db.lists.iter().find(|l| l.id == view_id) {
            return list.theme_id.clone();
        }
        self.db
            .view_prefs
            .get(view_id)
            .map(|p| p.theme_id.clone())
            .unwrap_or_default()
    }

    pub fn set_view_theme(&mut self, view_id: &str, theme_id: &str) -> Result<(), String> {
        let vid = view_id.to_string();
        let trimmed = theme_id.trim().to_string();
        self.with_write_tx(|db| {
            if let Some(list) = db.lists.iter_mut().find(|l| l.id == vid) {
                list.theme_id = trimmed;
                let cloned = list.clone();
                return Ok(((), vec![WalRecord::UpsertList { list: cloned }]));
            }
            let pref = db.view_prefs.entry(vid.clone()).or_default();
            pref.theme_id = trimmed;
            let cloned = pref.clone();
            Ok((
                (),
                vec![WalRecord::UpsertViewPref {
                    view_id: vid,
                    pref: cloned,
                }],
            ))
        })
    }

    pub fn get_view_sort(&self, view_id: &str) -> (TodoSortBy, bool) {
        if let Some(list) = self.db.lists.iter().find(|l| l.id == view_id) {
            return (list.sort_by, list.sort_asc);
        }
        self.db
            .view_prefs
            .get(view_id)
            .map(|p| (p.sort_by, p.sort_asc))
            .unwrap_or((TodoSortBy::Default, false))
    }

    pub fn set_view_sort(
        &mut self,
        view_id: &str,
        sort_by: TodoSortBy,
        sort_asc: bool,
    ) -> Result<(), String> {
        let vid = view_id.to_string();
        self.with_write_tx(|db| {
            if let Some(list) = db.lists.iter_mut().find(|l| l.id == vid) {
                list.sort_by = sort_by;
                list.sort_asc = sort_asc;
                let cloned = list.clone();
                return Ok(((), vec![WalRecord::UpsertList { list: cloned }]));
            }
            let pref = db.view_prefs.entry(vid.clone()).or_default();
            pref.sort_by = sort_by;
            pref.sort_asc = sort_asc;
            let cloned = pref.clone();
            Ok((
                (),
                vec![WalRecord::UpsertViewPref {
                    view_id: vid,
                    pref: cloned,
                }],
            ))
        })
    }

    pub fn add_task(&mut self, params: QuickAddParams) -> Result<TodoTask, String> {
        let normalized_title = normalize_line_breaks(&params.title);
        let clean_title = normalized_title.trim();
        if clean_title.is_empty() {
            return Err("task_title_empty".to_string());
        }
        let normalized_note = normalize_line_breaks(&params.note);
        let today = today_iso_date();
        let now = now_unix_ms();

        let (resolved_list, auto_my_day, auto_important) = match params.list_id.as_str() {
            "" | LIST_MY_DAY => (LIST_TASKS.to_string(), true, params.important),
            LIST_IMPORTANT => (LIST_TASKS.to_string(), params.in_my_day, true),
            LIST_PLANNED | LIST_ASSIGNED | LIST_ALL | LIST_COMPLETED | LIST_TASKS => {
                (LIST_TASKS.to_string(), params.in_my_day, params.important)
            }
            custom => (custom.to_string(), params.in_my_day, params.important),
        };

        let in_my_day = params.in_my_day || auto_my_day;
        let due_date = if params.due_date.trim().is_empty() && params.list_id == LIST_PLANNED {
            today.clone()
        } else {
            params.due_date.trim().to_string()
        };

        let mut attachments = Vec::new();
        if !params.attached_path.trim().is_empty() {
            attachments.push(TodoAttachment::from_local_path(
                next_unique_id("att"),
                Path::new(params.attached_path.trim()),
                false,
            ));
        }

        let task = TodoTask {
            id: next_unique_id("task"),
            list_id: resolved_list,
            title: clean_title.to_string(),
            note: normalized_note,
            completed: false,
            important: auto_important,
            in_my_day,
            my_day_date: if in_my_day { today } else { String::new() },
            due_date,
            reminder_at: params.reminder_at.trim().to_string(),
            reminder_dismissed_at: String::new(),
            recurrence: RecurrenceRule::None,
            recurrence_interval: 1,
            recurrence_weekdays: Vec::new(),
            assignee: params.assignee.trim().to_string(),
            steps: Vec::new(),
            tags: extract_hashtags(clean_title),
            attached_path: params.attached_path,
            source_app: params.source_app,
            created_at: now,
            updated_at: now,
            completed_at: None,
            position: now_utc_rfc3339(),
            project_status_id: String::new(),
            global_status_id: String::new(),
            attachments,
        };
        self.with_write_tx(|db| {
            let rec = WalRecord::UpsertTask { task: task.clone() };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((task, vec![rec]))
        })
    }

    /// 切换任务完成状态；若为重复任务首次完成，自动生成下一周期新任务（子步骤复位 + 提醒时间按同 HH:MM 顺延）
    pub fn toggle_completed(&mut self, task_id: &str) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        self.with_write_tx(|db| {
            let Some(idx) = db.tasks.iter().position(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            let now = now_unix_ms();
            let was_completed = db.tasks[idx].completed;
            let next_completed = !was_completed;
            db.tasks[idx].completed = next_completed;
            db.tasks[idx].updated_at = now;
            db.tasks[idx].completed_at = if next_completed { Some(now) } else { None };
            // 完成勾选与项目看板/全局看板状态列双向联动
            let task_list_id = db.tasks[idx].list_id.clone();
            let list_statuses = Self::list_statuses_in_db(db, &task_list_id);
            let global_statuses = Self::global_statuses_in_db(db);
            Self::sync_task_status_for_completed(&mut db.tasks[idx], &list_statuses, &global_statuses);
            let updated = db.tasks[idx].clone();
            let mut records = vec![WalRecord::UpsertTask {
                task: updated.clone(),
            }];

            if next_completed && updated.recurrence != RecurrenceRule::None {
                let base = NaiveDate::parse_from_str(&updated.due_date, "%Y-%m-%d")
                    .unwrap_or_else(|_| chrono::Local::now().date_naive());
                if let Some(next_due) = updated.recurrence.next_due_date_with_options(
                    base,
                    updated.recurrence_interval,
                    &updated.recurrence_weekdays,
                ) {
                    let mut next_task = updated.clone();
                    next_task.id = next_unique_id("task");
                    next_task.completed = false;
                    next_task.completed_at = None;
                    next_task.created_at = now;
                    next_task.updated_at = now;
                    next_task.position = now_utc_rfc3339();
                    next_task.due_date = next_due.format("%Y-%m-%d").to_string();
                    next_task.in_my_day = false;
                    next_task.my_day_date.clear();
                    next_task.reminder_dismissed_at.clear();
                    // 下一期新任务回到未完成态：项目状态/全局状态分别回到各自看板的首个待处理列
                    let next_list_statuses = Self::list_statuses_in_db(db, &next_task.list_id);
                    let next_global_statuses = Self::global_statuses_in_db(db);
                    next_task.project_status_id =
                        first_kanban_status_id_of_kind(&next_list_statuses, KanbanStatusKind::Todo)
                            .or_else(|| first_open_kanban_status_id(&next_list_statuses))
                            .unwrap_or_default();
                    next_task.global_status_id =
                        first_kanban_status_id_of_kind(&next_global_statuses, KanbanStatusKind::Todo)
                            .or_else(|| first_open_kanban_status_id(&next_global_statuses))
                            .unwrap_or_default();
                    if !updated.reminder_at.trim().is_empty() {
                        next_task.reminder_at =
                            shift_reminder_for_next_due(&updated.reminder_at, next_due);
                    }
                    for step in &mut next_task.steps {
                        step.completed = false;
                    }
                    let next_rec = WalRecord::UpsertTask { task: next_task };
                    Self::apply_record_in_mem(db, next_rec.clone());
                    records.push(next_rec);
                }
            }
            Ok((Some(updated), records))
        })
    }

    pub fn toggle_important(&mut self, task_id: &str) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            task.important = !task.important;
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertTask { task: cloned }],
            ))
        })
    }

    pub fn toggle_my_day(&mut self, task_id: &str) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        let today = today_iso_date();
        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            task.in_my_day = !task.in_my_day;
            task.my_day_date = if task.in_my_day {
                today
            } else {
                String::new()
            };
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertTask { task: cloned }],
            ))
        })
    }

    pub fn update_task_details(
        &mut self,
        task_id: &str,
        title: Option<&str>,
        note: Option<&str>,
        due_date: Option<&str>,
        recurrence: Option<RecurrenceRule>,
    ) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        let title_owned = title.map(str::to_string);
        let note_owned = note.map(str::to_string);
        let due_owned = due_date.map(str::to_string);
        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            if let Some(t) = title_owned.as_deref() {
                let normalized = normalize_line_breaks(t);
                let trimmed = normalized.trim();
                if !trimmed.is_empty() {
                    task.title = trimmed.to_string();
                    task.tags = extract_hashtags(trimmed);
                }
            }
            if let Some(n) = note_owned.as_deref() {
                task.note = normalize_line_breaks(n);
            }
            if let Some(d) = due_owned.as_deref() {
                task.due_date = d.trim().to_string();
            }
            if let Some(r) = recurrence {
                task.recurrence = r;
                if r == RecurrenceRule::None {
                    task.recurrence_interval = 1;
                    task.recurrence_weekdays.clear();
                }
            }
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertTask { task: cloned }],
            ))
        })
    }

    pub fn set_task_recurrence(
        &mut self,
        task_id: &str,
        rule: RecurrenceRule,
        interval: u32,
        weekdays: Vec<u8>,
    ) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            task.recurrence = rule;
            task.recurrence_interval = if rule == RecurrenceRule::None {
                1
            } else {
                interval.clamp(1, 99)
            };
            task.recurrence_weekdays = if rule == RecurrenceRule::Weekly {
                let mut clean: Vec<u8> = weekdays
                    .into_iter()
                    .filter(|&d| (1..=7).contains(&d))
                    .collect();
                clean.sort_unstable();
                clean.dedup();
                clean
            } else {
                Vec::new()
            };
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertTask { task: cloned }],
            ))
        })
    }

    pub fn set_task_reminder(
        &mut self,
        task_id: &str,
        reminder_at: &str,
    ) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        let next = reminder_at.trim().to_string();
        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            if task.reminder_at != next {
                task.reminder_at = next;
                task.reminder_dismissed_at.clear();
            }
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertTask { task: cloned }],
            ))
        })
    }

    pub fn mark_reminder_dismissed(
        &mut self,
        task_id: &str,
        reminder_at: &str,
    ) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        let ack = reminder_at.trim().to_string();
        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            task.reminder_dismissed_at = ack;
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertTask { task: cloned }],
            ))
        })
    }

    pub fn set_task_assignee(
        &mut self,
        task_id: &str,
        assignee: &str,
    ) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        let next_assignee = assignee.trim().to_string();
        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            task.assignee = next_assignee;
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertTask { task: cloned }],
            ))
        })
    }

    /// 汇总历史跟进人名单与进行中任务计数，用于详情栏一键联想补全
    pub fn known_assignees(&self) -> Vec<(String, usize)> {
        let mut stats: HashMap<String, (String, usize, i64)> = HashMap::new();
        for t in &self.db.tasks {
            let name = t.assignee.trim();
            if name.is_empty() {
                continue;
            }
            let key = name.to_ascii_lowercase();
            let entry = stats
                .entry(key)
                .or_insert_with(|| (name.to_string(), 0, t.updated_at));
            if !t.completed {
                entry.1 += 1;
            }
            if t.updated_at > entry.2 {
                entry.0 = name.to_string();
                entry.2 = t.updated_at;
            }
        }
        let mut out: Vec<(String, usize, i64)> = stats.into_values().collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)).then_with(|| a.0.cmp(&b.0)));
        out.into_iter().map(|(n, c, _)| (n, c)).collect()
    }

    pub fn move_task_to_list(
        &mut self,
        task_id: &str,
        target_list_id: &str,
    ) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        let target = if target_list_id.trim().is_empty() {
            LIST_TASKS.to_string()
        } else {
            target_list_id.trim().to_string()
        };
        self.with_write_tx(|db| {
            let target_statuses = Self::list_statuses_in_db(db, &target);
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            task.list_id = target;
            // 项目状态列随清单切换重置到目标项目看板的对应列（已完成→完成列，未完成→待处理列）
            let desired_status = if task.completed {
                first_kanban_status_id_of_kind(&target_statuses, KanbanStatusKind::Done)
                    .or_else(|| first_open_kanban_status_id(&target_statuses))
            } else {
                first_kanban_status_id_of_kind(&target_statuses, KanbanStatusKind::Todo)
                    .or_else(|| first_open_kanban_status_id(&target_statuses))
            };
            task.project_status_id = desired_status.unwrap_or_default();
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertTask { task: cloned }],
            ))
        })
    }

    pub fn add_local_file_attachment(
        &mut self,
        task_id: &str,
        path: &Path,
        is_managed_copy: bool,
    ) -> Result<Option<TodoTask>, String> {
        let att = TodoAttachment::from_local_path(next_unique_id("att"), path, is_managed_copy);
        self.add_attachment(task_id, att)
    }

    pub fn add_attachment(
        &mut self,
        task_id: &str,
        attachment: TodoAttachment,
    ) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            let key = attachment.dedup_key();
            if !task.attachments.iter().any(|cur| cur.dedup_key() == key) {
                task.attachments.push(attachment);
                task.updated_at = now_unix_ms();
                let cloned = task.clone();
                return Ok((
                    Some(cloned.clone()),
                    vec![WalRecord::UpsertTask { task: cloned }],
                ));
            }
            Ok((Some(task.clone()), Vec::new()))
        })
    }

    pub fn remove_attachment(
        &mut self,
        task_id: &str,
        attachment_id: &str,
    ) -> Result<Option<TodoTask>, String> {
        let managed_dir = self.attachments_dir();
        let tid = task_id.to_string();
        let aid = attachment_id.to_string();
        let (updated, removed_managed_path) = self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok(((None, None), Vec::new()));
            };
            let mut removed_path: Option<PathBuf> = None;
            let before = task.attachments.len();
            task.attachments.retain(|att| {
                let hit = att.id == aid || att.name == aid;
                if hit && att.is_managed_copy && !att.path.trim().is_empty() {
                    removed_path = Some(PathBuf::from(&att.path));
                }
                !hit
            });
            if task.attachments.len() != before {
                task.updated_at = now_unix_ms();
                let cloned = task.clone();
                return Ok((
                    (Some(cloned.clone()), removed_path),
                    vec![WalRecord::UpsertTask { task: cloned }],
                ));
            }
            Ok(((None, None), Vec::new()))
        })?;
        // 仅在事务安全落盘后再清理位于托管附件目录内的副本，绝不误删用户原始路径引用文件
        if let Some(p) = removed_managed_path {
            if p.starts_with(&managed_dir) {
                let _ = fs::remove_file(&p);
            }
        }
        Ok(updated)
    }

    /// 检索所有已到点（reminder_at <= now_ms）、未完成且尚未触发确认的提醒任务
    pub fn query_due_reminders(&self, now_ms: i64) -> Vec<TodoTask> {
        let mut due: Vec<(i64, TodoTask)> = self
            .db
            .tasks
            .iter()
            .filter_map(|t| {
                if t.completed || t.reminder_at.trim().is_empty() {
                    return None;
                }
                if t.reminder_dismissed_at.trim() == t.reminder_at.trim() {
                    return None;
                }
                let ts = parse_reminder_unix_ms(&t.reminder_at)?;
                if ts <= now_ms {
                    Some((ts, t.clone()))
                } else {
                    None
                }
            })
            .collect();
        due.sort_by_key(|(ts, _)| *ts);
        due.into_iter().map(|(_, t)| t).collect()
    }

    pub fn add_step(&mut self, task_id: &str, step_title: &str) -> Result<Option<TodoTask>, String> {
        let clean = step_title.trim();
        if clean.is_empty() {
            return Ok(None);
        }
        let tid = task_id.to_string();
        let clean_owned = clean.to_string();
        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            task.steps.push(TodoStep {
                id: next_unique_id("step"),
                title: clean_owned,
                completed: false,
            });
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            Ok((
                Some(cloned.clone()),
                vec![WalRecord::UpsertTask { task: cloned }],
            ))
        })
    }

    pub fn toggle_step(&mut self, task_id: &str, step_id: &str) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        let sid = step_id.to_string();
        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            if let Some(step) = task.steps.iter_mut().find(|s| s.id == sid) {
                step.completed = !step.completed;
                task.updated_at = now_unix_ms();
                let cloned = task.clone();
                return Ok((
                    Some(cloned.clone()),
                    vec![WalRecord::UpsertTask { task: cloned }],
                ));
            }
            Ok((None, Vec::new()))
        })
    }

    pub fn delete_step(&mut self, task_id: &str, step_id: &str) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        let sid = step_id.to_string();
        self.with_write_tx(|db| {
            let Some(task) = db.tasks.iter_mut().find(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            let before = task.steps.len();
            task.steps.retain(|s| s.id != sid);
            if task.steps.len() != before {
                task.updated_at = now_unix_ms();
                let cloned = task.clone();
                return Ok((
                    Some(cloned.clone()),
                    vec![WalRecord::UpsertTask { task: cloned }],
                ));
            }
            Ok((None, Vec::new()))
        })
    }

    pub fn delete_task(&mut self, task_id: &str) -> Result<bool, String> {
        let tid = task_id.to_string();
        self.with_write_tx(|db| {
            if !db.tasks.iter().any(|t| t.id == tid) {
                return Ok((false, Vec::new()));
            }
            let rec = WalRecord::DeleteTask { task_id: tid };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((true, vec![rec]))
        })
    }

    pub fn replace_all_and_compact(&mut self, new_db: TodoDatabase) -> Result<(), String> {
        let _lock = FileLockGuard::acquire_with_timeout(&self.data_dir, self.lock_timeout_ms)?;
        Self::compact_db_to_disk_locked(
            &self.data_dir,
            &self.snapshot_path,
            &self.wal_path,
            &new_db,
            true,
        )?;
        self.db = new_db;
        self.wal_entries_since_compact = 0;
        self.last_disk_signature = self.disk_signature();
        Ok(())
    }

    /// 从磁盘重新加载 todo.db.json 并重放未压实的 todo.wal.jsonl（供外部备份还原或 CLI 写入后无缝热重载）
    pub fn reload_from_disk(&mut self) -> Result<(), String> {
        let fresh = Self::open_with_lock_timeout(&self.data_dir, self.lock_timeout_ms)?;
        self.db = fresh.db;
        self.wal_entries_since_compact = fresh.wal_entries_since_compact;
        self.last_disk_signature = fresh.last_disk_signature;
        Ok(())
    }

    /// 导出当前完整已压实内存态的统一稳定 TodoDatabase JSON（供 .t3kpack v2 备份无缝嵌入）
    pub fn export_snapshot_json(&self) -> Result<String, String> {
        serde_json::to_string_pretty(&self.db)
            .map_err(|e| format!("serialize todo snapshot failed: {e}"))
    }

    /// 从统一 TodoDatabase JSON 恢复整库并立即压实落盘，返回恢复的任务总数
    pub fn restore_from_snapshot_json(&mut self, snapshot_json: &str) -> Result<usize, String> {
        let mut parsed: TodoDatabase = serde_json::from_str(snapshot_json)
            .map_err(|e| format!("parse todo snapshot failed: {e}"))?;
        for task in &mut parsed.tasks {
            task.title = normalize_line_breaks(&task.title);
            task.note = normalize_line_breaks(&task.note);
        }
        let count = parsed.tasks.len();
        self.replace_all_and_compact(parsed)?;
        Ok(count)
    }

    pub fn get_task(&self, task_id: &str) -> Option<&TodoTask> {
        self.db.tasks.iter().find(|t| t.id == task_id)
    }

    pub fn smart_counts(&self) -> SmartCounts {
        let mut counts = SmartCounts::default();
        for t in &self.db.tasks {
            if t.completed {
                counts.completed += 1;
                continue;
            }
            counts.all_active += 1;
            if t.in_my_day {
                counts.my_day += 1;
            }
            if t.important {
                counts.important += 1;
            }
            if !t.due_date.is_empty() {
                counts.planned += 1;
            }
            if !t.assignee.trim().is_empty() {
                counts.assigned += 1;
            }
            if t.list_id == LIST_TASKS {
                counts.tasks_inbox += 1;
            }
        }
        counts
    }

    pub fn active_count_for_list(&self, list_id: &str) -> usize {
        self.db
            .tasks
            .iter()
            .filter(|t| !t.completed && t.list_id == list_id)
            .count()
    }

    pub fn total_count_for_list(&self, list_id: &str) -> usize {
        self.db
            .tasks
            .iter()
            .filter(|t| t.list_id == list_id)
            .count()
    }

    /// 按智能视图/自定义清单 + 可选搜索关键词查询任务列表，自动尊重各视图独立持久化的排序策略
    pub fn query_tasks(&self, view_id: &str, search_query: &str) -> Vec<TodoTask> {
        let q = search_query.trim().to_ascii_lowercase();
        let mut out: Vec<TodoTask> = self
            .db
            .tasks
            .iter()
            .filter(|t| {
                let in_view = if !q.is_empty() {
                    true
                } else {
                    match view_id {
                        LIST_MY_DAY => t.in_my_day,
                        LIST_IMPORTANT => t.important,
                        LIST_PLANNED => !t.due_date.is_empty(),
                        LIST_ASSIGNED => !t.assignee.trim().is_empty(),
                        LIST_ALL => true,
                        LIST_COMPLETED => t.completed,
                        LIST_TASKS => t.list_id == LIST_TASKS,
                        other => t.list_id == other,
                    }
                };
                if !in_view {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                t.title.to_ascii_lowercase().contains(&q)
                    || t.note.to_ascii_lowercase().contains(&q)
                    || t.assignee.to_ascii_lowercase().contains(&q)
                    || t.tags.iter().any(|tag| tag.to_ascii_lowercase().contains(&q))
                    || t.steps
                        .iter()
                        .any(|s| s.title.to_ascii_lowercase().contains(&q))
                    || t.attachments
                        .iter()
                        .any(|att| att.name.to_ascii_lowercase().contains(&q))
            })
            .cloned()
            .collect();

        let (sort_by, sort_asc) = if q.is_empty() {
            self.get_view_sort(view_id)
        } else {
            (TodoSortBy::Default, false)
        };
        let planned_mode = view_id == LIST_PLANNED && q.is_empty();

        out.sort_by(|a, b| {
            let cmp_pos_desc = || {
                a.position
                    .is_empty()
                    .cmp(&b.position.is_empty())
                    .then_with(|| b.position.cmp(&a.position))
            };

            let base_completed = a.completed.cmp(&b.completed);
            if base_completed != std::cmp::Ordering::Equal {
                return base_completed;
            }

            if a.completed && sort_by == TodoSortBy::Default {
                return b
                    .completed_at
                    .cmp(&a.completed_at)
                    .then_with(cmp_pos_desc)
                    .then_with(|| b.created_at.cmp(&a.created_at));
            }

            let primary = match sort_by {
                TodoSortBy::Default => {
                    if planned_mode {
                        a.due_date
                            .is_empty()
                            .cmp(&b.due_date.is_empty())
                            .then_with(|| a.due_date.cmp(&b.due_date))
                            .then_with(|| b.important.cmp(&a.important))
                            .then_with(cmp_pos_desc)
                            .then_with(|| b.created_at.cmp(&a.created_at))
                    } else {
                        b.important
                            .cmp(&a.important)
                            .then_with(cmp_pos_desc)
                            .then_with(|| b.created_at.cmp(&a.created_at))
                    }
                }
                TodoSortBy::Importance => {
                    let ord = b.important.cmp(&a.important);
                    if sort_asc { ord.reverse() } else { ord }
                }
                TodoSortBy::DueDate => {
                    let empty_ord = a.due_date.is_empty().cmp(&b.due_date.is_empty());
                    if empty_ord != std::cmp::Ordering::Equal {
                        empty_ord
                    } else {
                        let ord = a.due_date.cmp(&b.due_date);
                        if sort_asc { ord } else { ord.reverse() }
                    }
                }
                TodoSortBy::MyDay => {
                    let ord = b.in_my_day.cmp(&a.in_my_day);
                    if sort_asc { ord.reverse() } else { ord }
                }
                TodoSortBy::Alphabetical => {
                    let ord = a
                        .title
                        .to_ascii_lowercase()
                        .cmp(&b.title.to_ascii_lowercase());
                    if sort_asc { ord } else { ord.reverse() }
                }
                TodoSortBy::CreatedAt => {
                    let ord = a.created_at.cmp(&b.created_at);
                    if sort_asc { ord } else { ord.reverse() }
                }
            };

            primary
                .then_with(cmp_pos_desc)
                .then_with(|| b.created_at.cmp(&a.created_at))
        });
        out
    }
}

#[cfg(test)]
mod sync_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_SYNC_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_sync_dir(tag: &str) -> PathBuf {
        let seq = NEXT_SYNC_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "tools3000_todo_sync_{tag}_{}_{}_{}",
            std::process::id(),
            now_unix_ms(),
            seq
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn sync_from_disk_if_changed_reloads_external_wal_and_clears_dirty_flag() {
        let dir = temp_sync_dir("external_wal");
        let mut ui_store = TodoStore::open(&dir).expect("open ui store");
        let t1 = ui_store
            .add_task(QuickAddParams {
                title: "UI 创建的任务".into(),
                ..Default::default()
            })
            .expect("add t1");
        // 本进程刚写入后不应误报外部变更
        assert!(!ui_store.has_external_disk_changes());
        assert!(!ui_store.sync_from_disk_if_changed());

        // 模拟外部 t3k todo CLI 进程向 todo.wal.jsonl 追加新任务与更新已有任务备注
        let mut updated_t1 = t1.clone();
        updated_t1.completed = true;
        updated_t1.note = "[2026-12-17 11:30 · Agent] 已完成全部步骤".into();
        let ext_task = TodoTask {
            id: "task_ext_cli_1".into(),
            list_id: LIST_TASKS.into(),
            title: "外部 CLI 新建任务 #cli".into(),
            note: "由 t3k todo 创建".into(),
            completed: false,
            important: true,
            in_my_day: true,
            my_day_date: today_iso_date(),
            due_date: String::new(),
            reminder_at: String::new(),
            reminder_dismissed_at: String::new(),
            recurrence: RecurrenceRule::None,
            recurrence_interval: 1,
            recurrence_weekdays: Vec::new(),
            assignee: String::new(),
            steps: vec![TodoStep {
                id: "step_ext_1".into(),
                title: "校验 WAL 互操作".into(),
                completed: true,
            }],
            tags: vec!["cli".into()],
            attached_path: String::new(),
            source_app: "tools3000-cli".into(),
            created_at: now_unix_ms(),
            updated_at: now_unix_ms(),
            completed_at: None,
            position: now_utc_rfc3339(),
            project_status_id: String::new(),
            global_status_id: String::new(),
            attachments: Vec::new(),
        };

        let wal_path = dir.join("todo.wal.jsonl");
        let mut wal_file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&wal_path)
            .expect("open wal");
        writeln!(
            wal_file,
            "{}",
            serde_json::to_string(&WalRecord::UpsertTask { task: updated_t1 }).unwrap()
        )
        .unwrap();
        writeln!(
            wal_file,
            "{}",
            serde_json::to_string(&WalRecord::UpsertTask { task: ext_task }).unwrap()
        )
        .unwrap();
        wal_file.sync_data().unwrap();

        assert!(ui_store.has_external_disk_changes());
        assert!(ui_store.sync_from_disk_if_changed());
        assert!(!ui_store.has_external_disk_changes());
        assert!(!ui_store.sync_from_disk_if_changed());

        let reloaded_t1 = ui_store.get_task(&t1.id).expect("t1 present");
        assert!(reloaded_t1.completed);
        assert!(reloaded_t1.note.contains("已完成全部步骤"));
        let reloaded_ext = ui_store
            .get_task("task_ext_cli_1")
            .expect("ext task loaded");
        assert_eq!(reloaded_ext.title, "外部 CLI 新建任务 #cli");
        assert_eq!(reloaded_ext.steps.len(), 1);
        assert!(reloaded_ext.steps[0].completed);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn concurrent_write_merges_external_wal_before_compaction() {
        let dir = temp_sync_dir("merge_compact");
        let mut ui_store = TodoStore::open(&dir).expect("open ui store");

        // 模拟外部进程写入任务 B
        let mut ext_store = TodoStore::open(&dir).expect("open ext store");
        let ext_task = ext_store
            .add_task(QuickAddParams {
                title: "外部并发写入任务".into(),
                ..Default::default()
            })
            .expect("ext add");

        // UI 端在尚未收到热刷新前就连续写入超过压实阈值，绝不可丢掉外部任务
        ui_store.wal_entries_since_compact = WAL_COMPACT_THRESHOLD - 1;
        let ui_task = ui_store
            .add_task(QuickAddParams {
                title: "UI 端同时写入任务".into(),
                ..Default::default()
            })
            .expect("ui add");

        let verify = TodoStore::open(&dir).expect("verify store");
        assert!(verify.get_task(&ext_task.id).is_some());
        assert!(verify.get_task(&ui_task.id).is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn todo_engine_replays_cli_formatted_wal_for_groups_lists_tasks_and_attachments() {
        let dir = temp_sync_dir("cli_wal_compat");
        let mut store = TodoStore::open(&dir).expect("open empty store");
        assert!(!store.has_external_disk_changes());

        // 模拟 t3k todo CLI 产出的完整多记录 WAL（含分组、清单进组、带重复周期与外部附件的任务、解散组、删除清单保留任务）
        let cli_wal = concat!(
            r#"{"op":"upsert_group","group":{"id":"grp_cli_1","name":"Platform","position":"2026-12-17T03:00:00.000Z","collapsed":false,"created_at":1797476400000}}"#, "\n",
            r#"{"op":"upsert_list","list":{"id":"list_cli_1","name":"Sprint 1","color":"teal","icon":"list","created_at":1797476400001,"position":"2026-12-17T03:00:00.001Z","theme_id":"","sort_by":"default","sort_asc":false,"group_id":"grp_cli_1"}}"#, "\n",
            r#"{"op":"upsert_task","task":{"id":"task_cli_1","list_id":"list_cli_1","title":"Ship t3k todo #cli","note":"[2026-12-17 11:00 · Claude] Ready","completed":false,"important":true,"in_my_day":true,"my_day_date":"2026-12-17","due_date":"2026-12-20","reminder_at":"2026-12-20 09:00","reminder_dismissed_at":"","recurrence":"weekly","recurrence_interval":2,"recurrence_weekdays":[1,4],"assignee":"Yy1","steps":[{"id":"step_cli_1","title":"Verify lock","completed":true}],"tags":["cli"],"attached_path":"","source_app":"tools3000-cli","created_at":1797476400002,"updated_at":1797476400002,"completed_at":null,"position":"2026-12-17T03:00:00.002Z","attachments":[{"id":"att_cli_1","name":"spec.md","path":"C:\\repo\\spec.md","size_bytes":128,"is_managed_copy":false,"added_at":1797476400002}]}}"#, "\n",
            r#"{"op":"delete_group","group_id":"grp_cli_1"}"#, "\n"
        );
        fs::write(dir.join("todo.wal.jsonl"), cli_wal).expect("write cli wal");

        assert!(store.has_external_disk_changes());
        assert!(store.sync_from_disk_if_changed());
        assert!(store.database().groups.is_empty());
        assert_eq!(store.database().lists.len(), 1);
        assert!(store.database().lists[0].group_id.is_empty());
        let task = store.get_task("task_cli_1").expect("cli task parsed cleanly");
        assert_eq!(task.title, "Ship t3k todo #cli");
        assert_eq!(task.recurrence, RecurrenceRule::Weekly);
        assert_eq!(task.recurrence_interval, 2);
        assert_eq!(task.recurrence_weekdays, vec![1, 4]);
        assert_eq!(task.steps.len(), 1);
        assert!(task.steps[0].completed);
        assert_eq!(task.attachments.len(), 1);
        assert_eq!(task.attachments[0].name, "spec.md");
        assert!(!task.attachments[0].is_managed_copy);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_snapshot_quarantines_evidence_and_recovers_full_tasks_from_bak_and_wal() {
        let dir = temp_sync_dir("corrupt_bak_recover");
        let task_a_id;
        {
            let mut store = TodoStore::open(&dir).expect("open store");
            let list = store
                .create_list("核心清单", "blue", "list")
                .expect("create list");
            let t_a = store
                .add_task(QuickAddParams {
                    title: "热备中的关键任务".into(),
                    list_id: list.id.clone(),
                    note: "绝不可归零".into(),
                    important: true,
                    ..Default::default()
                })
                .expect("add t_a");
            task_a_id = t_a.id;
            // 连续压实两次确保 todo.db.json 与 todo.db.json.bak 均已生成有效快照
            store.compact_snapshot().expect("first compact");
            store
                .add_task(QuickAddParams {
                    title: "主快照二次压实任务".into(),
                    list_id: list.id,
                    ..Default::default()
                })
                .expect("add t_b");
            store.compact_snapshot().expect("second compact");
        }
        assert!(dir.join("todo.db.json.bak").is_file());

        // 人为破坏主快照 todo.db.json 为截断非法 JSON，并追加一条新的 WAL 增量任务
        fs::write(dir.join("todo.db.json"), "{corrupted_json_truncated").expect("corrupt main");
        let wal_task = TodoTask {
            id: "task_wal_after_bak".into(),
            list_id: LIST_TASKS.into(),
            title: "灾后 WAL 增量任务".into(),
            note: String::new(),
            completed: false,
            important: false,
            in_my_day: false,
            my_day_date: String::new(),
            due_date: String::new(),
            reminder_at: String::new(),
            reminder_dismissed_at: String::new(),
            recurrence: RecurrenceRule::None,
            recurrence_interval: 1,
            recurrence_weekdays: Vec::new(),
            assignee: String::new(),
            steps: Vec::new(),
            tags: Vec::new(),
            attached_path: String::new(),
            source_app: "tools3000-cli".into(),
            created_at: now_unix_ms(),
            updated_at: now_unix_ms(),
            completed_at: None,
            position: now_utc_rfc3339(),
            project_status_id: String::new(),
            global_status_id: String::new(),
            attachments: Vec::new(),
        };
        let wal_line =
            serde_json::to_string(&WalRecord::UpsertTask { task: wal_task }).expect("ser wal");
        fs::write(dir.join("todo.wal.jsonl"), format!("{wal_line}\n")).expect("write wal");

        // 重开必须：1) 隔离出 todo.db.json.corrupt.* 现场；2) 从 .bak 无缝恢复全部清单与任务并重放 WAL
        let recovered = TodoStore::open(&dir).expect("recover from bak");
        assert_eq!(recovered.database().lists.len(), 1);
        let recovered_a = recovered
            .get_task(&task_a_id)
            .expect("task from .bak must be preserved");
        assert_eq!(recovered_a.title, "热备中的关键任务");
        assert_eq!(recovered_a.note, "绝不可归零");
        assert!(recovered.get_task("task_wal_after_bak").is_some());

        let has_corrupt_quarantine = fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(Result::ok)
            .any(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with("todo.db.json.corrupt.")
            });
        assert!(
            has_corrupt_quarantine,
            "corrupt snapshot must be quarantined to todo.db.json.corrupt.<epoch_ms>"
        );

        // 再次重开验证已自愈的主快照持久有效
        let reopened = TodoStore::open(&dir).expect("reopen after heal");
        assert!(reopened.get_task(&task_a_id).is_some());
        assert!(reopened.get_task("task_wal_after_bak").is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn toggle_important_on_stale_store_preserves_concurrent_cli_note_without_lost_update() {
        let dir = temp_sync_dir("no_lost_update");
        let mut ui_store = TodoStore::open(&dir).expect("open ui store");
        let t = ui_store
            .add_task(QuickAddParams {
                title: "跨进程协同任务".into(),
                note: "初始备注".into(),
                important: false,
                ..Default::default()
            })
            .expect("add task");

        // 模拟 CLI 进程追加了备注与子步骤（此时 ui_store 尚未收到 1.2s 热刷新）
        let mut cli_store = TodoStore::open(&dir).expect("open cli store");
        cli_store
            .update_task_details(
                &t.id,
                None,
                Some("初始备注\n\n[2026-12-17 15:00 · Agent] CLI 已完成验证"),
                None,
                None,
            )
            .expect("cli append note");
        cli_store
            .add_step(&t.id, "CLI 追加步骤")
            .expect("cli add step");
        assert!(ui_store.has_external_disk_changes());

        // 未重载的 ui_store 切换 important = true：必须先在锁内合并最新磁盘态再写入
        let updated = ui_store
            .toggle_important(&t.id)
            .expect("ui toggle important")
            .expect("task exists");
        assert!(updated.important);
        assert!(
            updated.note.contains("CLI 已完成验证"),
            "CLI note must not be lost: {}",
            updated.note
        );
        assert_eq!(updated.steps.len(), 1);
        assert_eq!(updated.steps[0].title, "CLI 追加步骤");

        // 重新从磁盘加载验证落盘真值同时保留双方修改
        let verified = TodoStore::open(&dir).expect("verify disk");
        let disk_task = verified.get_task(&t.id).expect("disk task present");
        assert!(disk_task.important);
        assert!(disk_task.note.contains("CLI 已完成验证"));
        assert_eq!(disk_task.steps.len(), 1);

        // 模拟锁被外部长期持有时 UI 写操作快速超时且绝不污染内存态
        let lock_path = dir.join(LOCK_FILE_NAME);
        fs::write(&lock_path, format!("pid={}\ntoken=external-holder\n", std::process::id()))
            .expect("create active lock");
        ui_store.set_lock_timeout_ms(60);
        let t0 = Instant::now();
        let err = ui_store
            .toggle_important(&t.id)
            .expect_err("must fail when locked");
        assert!(err.contains("timeout"), "unexpected error: {err}");
        assert!(
            t0.elapsed() < Duration::from_millis(500),
            "UI lock wait must stay short"
        );
        // 写失败绝不污染内存中的 important 值
        assert!(ui_store.get_task(&t.id).unwrap().important);
        let _ = fs::remove_file(&lock_path);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_lock_guard_drop_verifies_token_and_never_deletes_other_owners_lock() {
        let dir = temp_sync_dir("lock_token_guard");
        let lock_path = dir.join(LOCK_FILE_NAME);

        // 1. 正常持有并释放：写入 pid + token，Drop 正确清理自身锁
        {
            let guard = FileLockGuard::acquire_with_timeout(&dir, 200).expect("acquire lock");
            let content = fs::read_to_string(&lock_path).expect("read lock");
            assert_eq!(parse_lock_pid(&content), Some(std::process::id()));
            assert_eq!(parse_lock_token(&content), Some(guard.token.as_str()));
        }
        assert!(!lock_path.exists(), "own lock should be removed on drop");

        // 2. 锁文件已被替换成其他进程 token：旧 guard Drop 绝不可误删新锁
        {
            let guard = FileLockGuard::acquire_with_timeout(&dir, 200).expect("acquire lock 2");
            let replacement = "pid=999999\ntoken=brand-new-owner-token\n";
            fs::write(&lock_path, replacement).expect("simulate lock replacement");
            drop(guard);
        }
        assert!(
            lock_path.exists(),
            "old guard must not delete another owner's lock"
        );
        let remaining = fs::read_to_string(&lock_path).expect("read remaining lock");
        assert_eq!(parse_lock_token(&remaining), Some("brand-new-owner-token"));

        let _ = fs::remove_dir_all(&dir);
    }
}
