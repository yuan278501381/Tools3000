//! 服务启动基础设施：宽字符安全滚动日志、便携/数据目录寻址与单实例互斥锁。

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use t3k_isolation::{RuntimeNamespace, detect_portable_data_dir};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{FOLDERID_ProgramData, KF_FLAG_CREATE, SHGetKnownFolderPath};
use windows::core::PCWSTR;

use crate::cli::ENV_TOOLS3000_DATA_ROOT;
use crate::win_utils::{
    OwnedHandle, current_epoch_ms, ensure_directory_safe_no_reparse, path_contains_reparse_point,
    to_wide_null,
};

/// 单日志滚动上限：5 MiB。
pub const MAX_LOG_FILE_BYTES: u64 = 5 * 1024 * 1024;
/// 历史日志轮转保留份数。
pub const MAX_ROTATED_LOG_FILES: usize = 3;

/// 服务数据库默认文件名。
pub const SERVICE_DB_FILENAME: &str = "Tools3000.db";

/// 全局单实例互斥锁获取结果。
#[derive(Debug)]
pub enum SingleInstanceLockResult {
    Acquired(OwnedHandle),
    AlreadyRunning,
    Failed(u32),
}

/// 进程级宽字符安全滚动日志器（0 Emoji，状态标签固定 ASCII `[INFO]`/`[WARN]`/`[ERROR]`）。
pub struct ServiceLogger {
    inner: Mutex<LogState>,
}

struct LogState {
    base_path: PathBuf,
    current_size: u64,
    console_mirror: bool,
}

static GLOBAL_LOGGER: OnceLock<ServiceLogger> = OnceLock::new();

impl ServiceLogger {
    pub fn init(log_dir: Option<PathBuf>, console_mirror: bool) {
        let dir = log_dir.unwrap_or_else(default_log_dir);
        let _ = fs::create_dir_all(&dir);
        let base_path = dir.join("Tools3000_Service.log");
        let current_size = fs::metadata(&base_path).map(|m| m.len()).unwrap_or(0);
        let _ = GLOBAL_LOGGER.set(Self {
            inner: Mutex::new(LogState {
                base_path,
                current_size,
                console_mirror,
            }),
        });
    }

    pub fn log(level: &str, message: &str) {
        let ts = current_epoch_ms();
        let line = format!("[{ts}] [{level}] {message}\n");
        if let Some(logger) = GLOBAL_LOGGER.get()
            && let Ok(mut guard) = logger.inner.lock()
        {
            if guard.console_mirror {
                let _ = std::io::stderr().write_all(line.as_bytes());
            }
            if guard.current_size.saturating_add(line.len() as u64) > MAX_LOG_FILE_BYTES {
                rotate_log_files(&guard.base_path, MAX_ROTATED_LOG_FILES);
                guard.current_size = 0;
            }
            if let Ok(mut file) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&guard.base_path)
                && file.write_all(line.as_bytes()).is_ok()
            {
                guard.current_size = guard.current_size.saturating_add(line.len() as u64);
            }
        }
    }
}

pub fn log_info(msg: &str) {
    ServiceLogger::log("INFO", msg);
}

pub fn log_warn(msg: &str) {
    ServiceLogger::log("WARN", msg);
}

pub fn log_error(msg: &str) {
    ServiceLogger::log("ERROR", msg);
}

fn rotated_log_path(base: &Path, idx: usize) -> PathBuf {
    if idx == 0 {
        return base.to_path_buf();
    }
    let stem = base.file_stem().and_then(|s| s.to_str()).unwrap_or("Tools3000_Service");
    let ext = base.extension().and_then(|s| s.to_str()).unwrap_or("log");
    base.with_file_name(format!("{stem}.{idx}.{ext}"))
}

fn rotate_log_files(base: &Path, max_files: usize) {
    for i in (1..=max_files).rev() {
        let src = rotated_log_path(base, i - 1);
        let dst = rotated_log_path(base, i);
        if !src.exists() {
            continue;
        }
        if i == max_files {
            let _ = fs::remove_file(&dst);
        }
        let _ = fs::rename(&src, &dst);
    }
}

fn default_log_dir() -> PathBuf {
    // SAFETY: FOLDERID_ProgramData 为静态只读已知目录标识。
    if let Ok(raw) = unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramData, KF_FLAG_CREATE, None) } {
        let path_str = unsafe { raw.to_string().unwrap_or_default() };
        unsafe {
            windows::Win32::System::Com::CoTaskMemFree(Some(raw.0.cast()));
        }
        if !path_str.is_empty() {
            return PathBuf::from(path_str).join("Tools3000").join("logs");
        }
    }
    std::env::temp_dir().join("Tools3000").join("logs")
}

/// 获取当前可执行文件所在目录。
pub fn get_service_exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

/// 解析服务数据库路径（严格遵守 LocalSystem 忽略 `--db-dir` 的提权隔离红线）。
pub fn resolve_service_db_path_with(
    custom_db_dir: Option<&Path>,
    is_local_system: bool,
    exe_dir: Option<&Path>,
    env_data_root: Option<&str>,
    namespace: &RuntimeNamespace,
) -> Option<PathBuf> {
    if is_local_system {
        if let Some(dir) = exe_dir.and_then(detect_portable_data_dir)
            && !path_contains_reparse_point(&dir)
            && ensure_directory_safe_no_reparse(&dir)
        {
            return Some(dir.join(SERVICE_DB_FILENAME));
        }
        // LocalSystem 默认落盘至 %ProgramData%\<ns>\Tools3000.db
        if let Ok(raw) = unsafe { SHGetKnownFolderPath(&FOLDERID_ProgramData, KF_FLAG_CREATE, None) } {
            let path_str = unsafe { raw.to_string().unwrap_or_default() };
            unsafe {
                windows::Win32::System::Com::CoTaskMemFree(Some(raw.0.cast()));
            }
            if !path_str.is_empty() {
                let dir = PathBuf::from(path_str).join(&namespace.prefix);
                if ensure_directory_safe_no_reparse(&dir) {
                    return Some(dir.join(SERVICE_DB_FILENAME));
                }
            }
        }
        return None;
    }

    // 1. 显式 --db-dir（仅接受绝对路径）
    if let Some(dir) = custom_db_dir {
        if dir.is_absolute() {
            let _ = fs::create_dir_all(dir);
            return Some(dir.join(SERVICE_DB_FILENAME));
        }
        log_warn("Ignoring non-absolute --db-dir argument");
    }

    // 2. 隔离沙箱覆写 TOOLS3000_DATA_DIR
    if let Some(ref ns_dir) = namespace.data_dir_override
        && ns_dir.is_absolute()
    {
        let _ = fs::create_dir_all(ns_dir);
        return Some(ns_dir.join(SERVICE_DB_FILENAME));
    }

    // 3. 环境变量 TOOLS3000_DATA_ROOT
    if let Some(env_val) = env_data_root.map(str::trim).filter(|s| !s.is_empty()) {
        let env_path = PathBuf::from(env_val);
        if env_path.is_absolute() {
            let _ = fs::create_dir_all(&env_path);
            return Some(env_path.join(SERVICE_DB_FILENAME));
        }
    }

    // 4. 可执行文件同级便携目录
    if let Some(portable_dir) = exe_dir.and_then(detect_portable_data_dir) {
        let _ = fs::create_dir_all(&portable_dir);
        return Some(portable_dir.join(SERVICE_DB_FILENAME));
    }

    // 5. 默认用户 %LOCALAPPDATA%\<prefix>
    if let Ok(local_app) = std::env::var("LOCALAPPDATA")
        && !local_app.trim().is_empty()
    {
        let dir = PathBuf::from(local_app).join(&namespace.prefix);
        let _ = fs::create_dir_all(&dir);
        return Some(dir.join(SERVICE_DB_FILENAME));
    }

    None
}

/// 运行期读取真实环境解析服务数据库路径。
pub fn resolve_service_db_path(
    custom_db_dir: Option<&Path>,
    is_local_system: bool,
    namespace: &RuntimeNamespace,
) -> Option<PathBuf> {
    let exe_dir = get_service_exe_dir();
    let env_root = std::env::var(ENV_TOOLS3000_DATA_ROOT).ok();
    resolve_service_db_path_with(
        custom_db_dir,
        is_local_system,
        exe_dir.as_deref(),
        env_root.as_deref(),
        namespace,
    )
}

/// 计算单实例互斥锁名称（严格隔离 `--portable-isolated` 与沙箱命名空间，绝不抢占生产服务）。
pub fn build_single_instance_mutex_name(
    isolated_portable_token: Option<&str>,
    namespace: &RuntimeNamespace,
    is_prod_global: bool,
) -> String {
    if let Some(tok) = isolated_portable_token.filter(|t| !t.is_empty()) {
        return format!(r"Local\Tools3000_Service_Instance_{tok}");
    }
    if is_prod_global {
        r"Global\Tools3000_Service_Instance".to_string()
    } else {
        namespace.single_instance_mutex("Service")
    }
}

/// 获取服务单实例互斥锁（持有 `OwnedHandle` 直至进程退出）。
pub fn acquire_single_instance_lock(
    isolated_portable_token: Option<&str>,
    namespace: &RuntimeNamespace,
    is_prod_global: bool,
) -> SingleInstanceLockResult {
    let primary_name = build_single_instance_mutex_name(isolated_portable_token, namespace, is_prod_global);
    let mut wide = to_wide_null(&primary_name);
    // SAFETY: wide 为合法 NUL 结尾 UTF-16 字符串。
    let mut handle = unsafe { CreateMutexW(None, true, PCWSTR(wide.as_ptr())) };
    let mut last_err = unsafe { GetLastError() };

    if handle.is_err() && last_err == ERROR_ACCESS_DENIED && primary_name.starts_with(r"Global\") {
        let fallback = primary_name.replacen(r"Global\", r"Local\", 1);
        wide = to_wide_null(&fallback);
        handle = unsafe { CreateMutexW(None, true, PCWSTR(wide.as_ptr())) };
        last_err = unsafe { GetLastError() };
    }

    match handle {
        Ok(h) => {
            let Some(owned) = OwnedHandle::new(h) else {
                return SingleInstanceLockResult::Failed(last_err.0);
            };
            if last_err == ERROR_ALREADY_EXISTS {
                drop(owned);
                SingleInstanceLockResult::AlreadyRunning
            } else {
                SingleInstanceLockResult::Acquired(owned)
            }
        }
        Err(_) => SingleInstanceLockResult::Failed(last_err.0),
    }
}
