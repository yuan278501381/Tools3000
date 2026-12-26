//! 配置原子持久化、`.bak` 热备双写、0 字节/损坏自愈、SSD/HDD 脏合并刷盘与 4MB 防穿越导入导出。
//!
//! 严格对照原 C++ `ConfigManager.cpp`：
//! 1. 基于 `t3k-system::fs_atomic` 同步维护 `config.json` + 非空 `config.json.bak` 热备；
//! 2. 0 字节/损坏自愈：损坏时先留存 `config.json.corrupt.<ts>` 再从有效 `.bak` 自动无损恢复；
//!    0 字节占位文件若有 `.bak` 则从 `.bak` 恢复，否则静默重建不产生 0 字节 `.corrupt` 垃圾；
//! 3. 脏合并异步刷盘策略：SSD `200ms` / HDD `800ms`（可测试覆盖窗口）；
//! 4. 导入/导出严格路径校验：绝对路径 + 零 `..` 路径穿越 + `.json` 扩展名 + 非重解析点 + `<= 4 MiB`。

use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};
use t3k_logging::{t3k_error, t3k_info, t3k_warn};
use t3k_system::fs_atomic::{
    atomic_write_str, ensure_directory_safe_no_reparse, is_path_on_rotational_disk,
    path_contains_reparse_point,
};

use crate::constants::{
    CONFIG_BACKUP_SUFFIX, CONFIG_CORRUPT_PREFIX, DEFAULT_CONFIG_FILENAME, HDD_DIRTY_DEBOUNCE_MS,
    MAX_TRANSFER_CONFIG_BYTES, SSD_DIRTY_DEBOUNCE_MS, WILDCARD_NOTIFICATION_KEY,
};
use crate::store::ConfigStore;

/// 启动加载阶段的状态回执。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadOutcome {
    LoadedPrimary,
    RecoveredFromBackup,
    CreatedDefault,
    RecoveredCorruptFromBackup,
    ResetCorruptToDefault,
}

/// 计算配置热备文件路径（`config.json` -> `config.json.bak`）。
pub fn config_backup_path(config_path: &Path) -> PathBuf {
    let mut os = config_path.as_os_str().to_os_string();
    os.push(CONFIG_BACKUP_SUFFIX);
    PathBuf::from(os)
}

/// 根据目标路径底层介质返回脏合并防抖时长（SSD 200ms / HDD 800ms）。
pub fn dirty_debounce_for_path(path: &Path) -> Duration {
    if is_path_on_rotational_disk(path) {
        Duration::from_millis(HDD_DIRTY_DEBOUNCE_MS)
    } else {
        Duration::from_millis(SSD_DIRTY_DEBOUNCE_MS)
    }
}

/// 校验导入/导出路径安全性：绝对路径 + 无 `..` 穿越 + `.json` 扩展名 + 无重解析点 + 4MB 上限。
pub fn validate_transfer_path(input: &Path, importing: bool) -> Result<PathBuf, String> {
    if input.as_os_str().is_empty() {
        return Err("transfer path is empty".to_string());
    }
    if !input.is_absolute() {
        return Err("transfer path must be absolute".to_string());
    }
    if input
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err("transfer path must not contain '..' traversal".to_string());
    }
    let Some(ext) = input.extension().and_then(|e| e.to_str()) else {
        return Err("transfer path must have .json extension".to_string());
    };
    if !ext.eq_ignore_ascii_case("json") {
        return Err("transfer path extension must be .json".to_string());
    }
    if path_contains_reparse_point(input) {
        return Err("transfer path contains forbidden reparse point".to_string());
    }

    if importing {
        let meta = fs::metadata(input).map_err(|e| format!("cannot stat import file: {e}"))?;
        if !meta.is_file() {
            return Err("import target must be a regular file".to_string());
        }
        if meta.len() > MAX_TRANSFER_CONFIG_BYTES {
            return Err(format!(
                "import config exceeds max size limit ({} bytes > {} bytes)",
                meta.len(),
                MAX_TRANSFER_CONFIG_BYTES
            ));
        }
        return Ok(input.to_path_buf());
    }

    let Some(parent) = input.parent() else {
        return Err("export path has no parent directory".to_string());
    };
    if !parent.is_dir() {
        return Err("export parent directory does not exist".to_string());
    }
    if input.exists() && input.is_dir() {
        return Err("export target cannot be an existing directory".to_string());
    }
    Ok(input.to_path_buf())
}

fn try_load_valid_backup(config_path: &Path) -> Option<Value> {
    let bak_path = config_backup_path(config_path);
    let meta = fs::metadata(&bak_path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_TRANSFER_CONFIG_BYTES {
        return None;
    }
    let raw = fs::read_to_string(&bak_path).ok()?;
    let parsed: Value = serde_json::from_str(&raw).ok()?;
    match &parsed {
        Value::Object(map) if !map.is_empty() => Some(parsed),
        _ => None,
    }
}

fn backup_corrupt_primary(config_path: &Path) -> Option<PathBuf> {
    if !config_path.is_file() {
        return None;
    }
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut corrupt_os = config_path.as_os_str().to_os_string();
    corrupt_os.push(format!("{CONFIG_CORRUPT_PREFIX}{stamp}"));
    let corrupt_path = PathBuf::from(corrupt_os);
    if fs::copy(config_path, &corrupt_path).is_ok() {
        t3k_warn!("损坏配置已保留到: {}", corrupt_path.display());
        Some(corrupt_path)
    } else {
        None
    }
}

struct FlushControl {
    running: bool,
    dirty: bool,
    dirty_seq: u64,
    flushed_seq: u64,
    deadline: Instant,
}

struct PersistenceInner {
    store: ConfigStore,
    config_path: PathBuf,
    debounce_override: Option<Duration>,
    io_mutex: Mutex<()>,
    flush_ctrl: Mutex<FlushControl>,
    flush_cv: Condvar,
    disk_write_count: AtomicU64,
    initialized: AtomicBool,
}

impl PersistenceInner {
    fn write_snapshot_locked(&self, snapshot: &Value) -> io::Result<()> {
        let payload = serde_json::to_string_pretty(snapshot)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

        atomic_write_str(&self.config_path, &payload)?;
        if let Value::Object(map) = snapshot
            && !map.is_empty()
        {
            let bak = config_backup_path(&self.config_path);
            let _ = atomic_write_str(&bak, &payload);
        }
        self.disk_write_count.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }

    fn effective_debounce(&self) -> Duration {
        self.debounce_override
            .unwrap_or_else(|| dirty_debounce_for_path(&self.config_path))
    }

    fn mark_dirty_and_schedule(&self) {
        let is_running = {
            let mut ctrl = match self.flush_ctrl.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if !ctrl.running {
                false
            } else {
                ctrl.dirty_seq += 1;
                if !ctrl.dirty {
                    ctrl.dirty = true;
                    ctrl.deadline = Instant::now() + self.effective_debounce();
                }
                true
            }
        };

        if is_running {
            self.flush_cv.notify_one();
        } else {
            let _ = self.flush_sync();
        }
    }

    fn flush_pending_dirty(&self) -> io::Result<()> {
        let target_seq = {
            let ctrl = match self.flush_ctrl.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if !ctrl.dirty && ctrl.flushed_seq >= ctrl.dirty_seq {
                return Ok(());
            }
            ctrl.dirty_seq
        };

        let _io = match self.io_mutex.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let snap_seq = {
            let ctrl = match self.flush_ctrl.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if ctrl.flushed_seq >= target_seq && !ctrl.dirty {
                return Ok(());
            }
            ctrl.dirty_seq
        };
        let snapshot = self.store.snapshot();
        self.write_snapshot_locked(&snapshot)?;

        let mut ctrl = match self.flush_ctrl.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if snap_seq > ctrl.flushed_seq {
            ctrl.flushed_seq = snap_seq;
        }
        if ctrl.flushed_seq >= ctrl.dirty_seq {
            ctrl.dirty = false;
        }
        Ok(())
    }

    fn flush_sync(&self) -> io::Result<()> {
        let has_pending = {
            let ctrl = match self.flush_ctrl.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            ctrl.dirty || ctrl.flushed_seq < ctrl.dirty_seq
        };
        if has_pending {
            return self.flush_pending_dirty();
        }
        let _io = match self.io_mutex.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if self.config_path.is_file() {
            return Ok(());
        }
        let snapshot = self.store.snapshot();
        self.write_snapshot_locked(&snapshot)
    }

    fn worker_loop(self: Arc<Self>) {
        loop {
            {
                let mut ctrl = match self.flush_ctrl.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                while ctrl.running && !ctrl.dirty {
                    ctrl = self.flush_cv.wait(ctrl).unwrap_or_else(|e| e.into_inner());
                }
                if !ctrl.running && !ctrl.dirty {
                    break;
                }
                if ctrl.dirty && ctrl.running {
                    let deadline = ctrl.deadline;
                    let now = Instant::now();
                    if deadline > now {
                        let (guard, _) = self
                            .flush_cv
                            .wait_timeout_while(ctrl, deadline - now, |c| c.running)
                            .unwrap_or_else(|e| e.into_inner());
                        ctrl = guard;
                    }
                }
                drop(ctrl);
            }

            if let Err(err) = self.flush_pending_dirty() {
                t3k_error!("配置原子硬件刷盘失败: {err}");
            }

            let ctrl = match self.flush_ctrl.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if !ctrl.running && !ctrl.dirty {
                break;
            }
        }
    }
}

/// 具备热备自愈与 SSD/HDD 脏合并刷盘能力的持久化配置管理器。
pub struct PersistedConfigManager {
    inner: Arc<PersistenceInner>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl PersistedConfigManager {
    /// 打开并初始化持久化配置目录（自动完成 0 字节/损坏自愈与 `.bak` 补建）。
    pub fn open(config_dir: &Path) -> io::Result<(Self, LoadOutcome)> {
        Self::open_with_options(config_dir, DEFAULT_CONFIG_FILENAME, None)
    }

    /// 以自定义文件名和可选防抖窗口打开配置管理器（防抖窗口为 `None` 时自动按 SSD 200ms / HDD 800ms 选择）。
    pub fn open_with_options(
        config_dir: &Path,
        filename: &str,
        debounce_override: Option<Duration>,
    ) -> io::Result<(Self, LoadOutcome)> {
        ensure_directory_safe_no_reparse(config_dir)?;
        let config_path = config_dir.join(if filename.is_empty() {
            DEFAULT_CONFIG_FILENAME
        } else {
            filename
        });

        let inner = Arc::new(PersistenceInner {
            store: ConfigStore::new(),
            config_path,
            debounce_override,
            io_mutex: Mutex::new(()),
            flush_ctrl: Mutex::new(FlushControl {
                running: true,
                dirty: false,
                dirty_seq: 0,
                flushed_seq: 0,
                deadline: Instant::now(),
            }),
            flush_cv: Condvar::new(),
            disk_write_count: AtomicU64::new(0),
            initialized: AtomicBool::new(false),
        });

        let outcome = Self::load_or_recover(&inner)?;
        inner.initialized.store(true, Ordering::Release);

        let worker_inner = Arc::clone(&inner);
        let handle = thread::Builder::new()
            .name("t3k-cfg-flush".to_string())
            .spawn(move || worker_inner.worker_loop())
            .ok();

        Ok((
            Self {
                inner,
                worker: Mutex::new(handle),
            },
            outcome,
        ))
    }

    fn load_or_recover(inner: &PersistenceInner) -> io::Result<LoadOutcome> {
        let _io = match inner.io_mutex.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };

        let (loaded, outcome, should_write_primary) = match fs::metadata(&inner.config_path) {
            Err(_) => {
                if let Some(bak) = try_load_valid_backup(&inner.config_path) {
                    t3k_warn!(
                        "主配置文件缺失，已从热备自动恢复: {}",
                        config_backup_path(&inner.config_path).display()
                    );
                    (bak, LoadOutcome::RecoveredFromBackup, true)
                } else {
                    (Value::Object(Map::new()), LoadOutcome::CreatedDefault, true)
                }
            }
            Ok(meta) if meta.len() == 0 => {
                if let Some(bak) = try_load_valid_backup(&inner.config_path) {
                    t3k_warn!("主配置文件为 0 字节，已从热备自动无损恢复");
                    (bak, LoadOutcome::RecoveredFromBackup, true)
                } else {
                    // 0 字节占位文件：静默重建默认配置，绝不留下 0 字节 .corrupt 垃圾文件
                    (Value::Object(Map::new()), LoadOutcome::CreatedDefault, true)
                }
            }
            Ok(_) => {
                let parse_result = fs::read_to_string(&inner.config_path)
                    .map_err(|e| e.to_string())
                    .and_then(|raw| {
                        serde_json::from_str::<Value>(&raw).map_err(|e| e.to_string())
                    })
                    .and_then(|val| {
                        if val.is_object() {
                            Ok(val)
                        } else {
                            Err("config root must be a JSON object".to_string())
                        }
                    });

                match parse_result {
                    Ok(valid_val) => {
                        t3k_info!("配置文件加载成功");
                        (valid_val, LoadOutcome::LoadedPrimary, false)
                    }
                    Err(err_msg) => {
                        t3k_error!("配置文件解析失败: {err_msg}");
                        let _ = backup_corrupt_primary(&inner.config_path);
                        if let Some(bak) = try_load_valid_backup(&inner.config_path) {
                            (bak, LoadOutcome::RecoveredCorruptFromBackup, true)
                        } else {
                            (
                                Value::Object(Map::new()),
                                LoadOutcome::ResetCorruptToDefault,
                                true,
                            )
                        }
                    }
                }
            }
        };

        if should_write_primary {
            inner.write_snapshot_locked(&loaded)?;
        } else if let Value::Object(ref map) = loaded
            && !map.is_empty()
        {
            // 启动首次加载到有效非空配置且尚无有效 .bak 时，立即补建一份热备快照
            let bak_path = config_backup_path(&inner.config_path);
            let need_bak = fs::metadata(&bak_path).map(|m| m.len() == 0).unwrap_or(true);
            if need_bak && let Ok(payload) = serde_json::to_string_pretty(&loaded) {
                let _ = atomic_write_str(&bak_path, &payload);
            }
        }

        let _ = inner.store.replace_root(loaded, "");
        Ok(outcome)
    }

    /// 访问底层 `ConfigStore`（只读查询与订阅回调）。
    pub fn store(&self) -> &ConfigStore {
        &self.inner.store
    }

    /// 返回当前配置文件路径。
    pub fn config_path(&self) -> &Path {
        &self.inner.config_path
    }

    /// 返回累计物理原子落盘次数。
    pub fn disk_write_count(&self) -> u64 {
        self.inner.disk_write_count.load(Ordering::Relaxed)
    }

    /// 设置配置项并进入 SSD/HDD 脏合并刷盘窗口。
    pub fn set_value(&self, pointer: &str, value: Value) -> Result<bool, String> {
        let changed = self.inner.store.set_value(pointer, value)?;
        if changed {
            self.inner.mark_dirty_and_schedule();
        }
        Ok(changed)
    }

    /// 删除配置项并进入脏合并刷盘窗口。
    pub fn remove(&self, pointer: &str) -> Result<bool, String> {
        let changed = self.inner.store.remove(pointer)?;
        if changed {
            self.inner.mark_dirty_and_schedule();
        }
        Ok(changed)
    }

    /// RFC 7396 `merge_patch`（自动 no-op 预检 + `/search/pipeToken` 永久保留 + 脏合并刷盘）。
    pub fn merge_patch(&self, patch: &Value, notification_key: &str) -> Result<bool, String> {
        let changed = self.inner.store.merge_patch(patch, notification_key)?;
        if changed {
            self.inner.mark_dirty_and_schedule();
        }
        Ok(changed)
    }

    /// 清空全部配置并立即原子落盘（保留既有非空 `/search/pipeToken`，同时清理旧 `.bak`）。
    pub fn reset(&self) -> io::Result<()> {
        let _io = match self.inner.io_mutex.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let next = self.inner.store.reset();
        self.inner.write_snapshot_locked(&next)?;
        let _ = fs::remove_file(config_backup_path(&self.inner.config_path));
        let mut ctrl = match self.inner.flush_ctrl.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        ctrl.dirty_seq += 1;
        ctrl.flushed_seq = ctrl.dirty_seq;
        ctrl.dirty = false;
        Ok(())
    }

    /// 立即将待刷脏配置同步原子落盘（用于测试断言与关机快车道）。
    pub fn flush(&self) -> io::Result<()> {
        self.inner.flush_sync()
    }

    /// 安全导出当前配置至指定绝对 `.json` 路径（防 `..` 穿越与重解析点）。
    pub fn export_to(&self, file_path: &Path) -> Result<(), String> {
        let safe_path = validate_transfer_path(file_path, false)?;
        let payload = self
            .inner
            .store
            .to_pretty_json()
            .map_err(|e| format!("serialize config failed: {e}"))?;
        atomic_write_str(&safe_path, &payload).map_err(|e| format!("export write failed: {e}"))
    }

    /// 安全从指定 `.json` 文件合并导入配置（<= 4MB + 防穿越 + 保留 `/search/pipeToken`）。
    pub fn import_from(&self, file_path: &Path) -> Result<bool, String> {
        let safe_path = validate_transfer_path(file_path, true)?;
        let raw =
            fs::read_to_string(&safe_path).map_err(|e| format!("read import file failed: {e}"))?;
        let incoming: Value =
            serde_json::from_str(&raw).map_err(|e| format!("parse import JSON failed: {e}"))?;
        if !incoming.is_object() {
            return Err("imported config root must be a JSON object".to_string());
        }
        self.merge_patch(&incoming, WILDCARD_NOTIFICATION_KEY)
    }

    /// 优雅停止后台合并刷盘线程并确保最后一次脏数据无损落盘。
    pub fn shutdown(&self) {
        {
            let mut ctrl = match self.inner.flush_ctrl.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            ctrl.running = false;
        }
        self.inner.flush_cv.notify_all();
        let handle = match self.worker.lock() {
            Ok(mut g) => g.take(),
            Err(p) => p.into_inner().take(),
        };
        if let Some(h) = handle {
            let _ = h.join();
        }
        let _ = self.inner.flush_sync();
    }
}

impl Drop for PersistedConfigManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use serde_json::json;

    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "t3k_cfg_persist_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn corrupt_and_zero_byte_configs_self_heal_from_hot_backup() {
        let dir = unique_dir("self_heal");
        {
            let (mgr, outcome) = PersistedConfigManager::open(&dir).unwrap();
            assert_eq!(outcome, LoadOutcome::CreatedDefault);
            mgr.set_value("/general/theme", json!("dark")).unwrap();
            mgr.set_value("/search/pipeToken", json!("tok-42")).unwrap();
            mgr.flush().unwrap();
            mgr.shutdown();
        }

        let primary = dir.join(DEFAULT_CONFIG_FILENAME);
        let bak = config_backup_path(&primary);
        assert!(primary.is_file() && bak.is_file());

        // 破坏主文件为非法 JSON -> 必须生成 .corrupt.<ts> 并从 .bak 自动恢复
        fs::write(&primary, "{corrupted json!!!").unwrap();
        {
            let (mgr, outcome) = PersistedConfigManager::open(&dir).unwrap();
            assert_eq!(outcome, LoadOutcome::RecoveredCorruptFromBackup);
            assert_eq!(mgr.store().get_or("/general/theme", String::new()), "dark");
            assert_eq!(mgr.store().get_or("/search/pipeToken", String::new()), "tok-42");
            mgr.shutdown();
        }

        let corrupt_files: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.contains(".corrupt."))
            .collect();
        assert_eq!(corrupt_files.len(), 1);

        // 破坏主文件为 0 字节 -> 自动从 .bak 恢复，且不增加多余 0 字节 .corrupt 文件
        fs::write(&primary, b"").unwrap();
        {
            let (mgr, outcome) = PersistedConfigManager::open(&dir).unwrap();
            assert_eq!(outcome, LoadOutcome::RecoveredFromBackup);
            assert_eq!(mgr.store().get_or("/general/theme", String::new()), "dark");
            mgr.shutdown();
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn dirty_coalescing_batches_rapid_writes_into_single_disk_flush() {
        let dir = unique_dir("coalesce");
        let (mgr, _) = PersistedConfigManager::open_with_options(
            &dir,
            DEFAULT_CONFIG_FILENAME,
            Some(Duration::from_millis(80)),
        )
        .unwrap();
        let baseline_writes = mgr.disk_write_count();

        for i in 0..20 {
            mgr.set_value("/capture/quality", json!(50 + i)).unwrap();
        }
        // 等待合并窗口到期
        thread::sleep(Duration::from_millis(180));
        let delta_writes = mgr.disk_write_count() - baseline_writes;
        assert!(
            delta_writes <= 2,
            "20 rapid writes should coalesce into 1 disk flush, got {delta_writes}"
        );
        mgr.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn import_export_blocks_traversal_wrong_ext_and_oversized_4mb_payload() {
        let dir = unique_dir("transfer");
        let (mgr, _) = PersistedConfigManager::open(&dir).unwrap();
        mgr.set_value("/search/pipeToken", json!("keep-me")).unwrap();
        mgr.set_value("/general/language", json!("zh-CN")).unwrap();
        mgr.flush().unwrap();

        // 拒绝相对路径、.. 路径穿越、非 .json 扩展名
        assert!(mgr.export_to(Path::new("relative.json")).is_err());
        assert!(mgr.export_to(&dir.join("..").join("escape.json")).is_err());
        assert!(mgr.export_to(&dir.join("bad.txt")).is_err());

        // 正常导出再合并导入（验证 pipeToken 保留）
        let exported = dir.join("export.json");
        mgr.export_to(&exported).unwrap();
        assert!(exported.is_file());

        let incoming = dir.join("import.json");
        fs::write(
            &incoming,
            r#"{"general":{"language":"ja-JP"},"search":{"pipeToken":"evil"}}"#,
        )
        .unwrap();
        assert!(mgr.import_from(&incoming).unwrap());
        assert_eq!(mgr.store().get_or("/general/language", String::new()), "ja-JP");
        assert_eq!(mgr.store().get_or("/search/pipeToken", String::new()), "keep-me");

        // 超过 4 MiB 的导入文件必须被拒绝
        let huge = dir.join("huge.json");
        let mut oversized = vec![b' '; (MAX_TRANSFER_CONFIG_BYTES as usize) + 64];
        oversized[0] = b'{';
        let last = oversized.len() - 1;
        oversized[last] = b'}';
        fs::write(&huge, &oversized).unwrap();
        assert!(mgr.import_from(&huge).is_err());

        mgr.shutdown();
        let _ = fs::remove_dir_all(&dir);
    }
}
