//! 标准安装模式自定义数据目录 14 字段预检与两阶段冷迁移引擎 (`DataDirMigrationManager`)。
//!
//! 严格对照原 C++ `src/core/utils/DataDirMigrationManager.{h,cpp}` 与 GPUI `data_dir_migration.rs`：
//! 1. **14 字段预检契约 (`inspect_target`)**：拦截便携模式、UNC、盘符根、系统受保护目录 /
//!    安装目录、环形嵌套（自身/子目录/父目录）、不可信重解析点、无写权限与空间不足，
//!    自动识别 `KNOWN_DATA_ENTRIES` 已有数据（`hasExistingData`/`canAdopt`）或非空目录追加 `Tools3000Data`；
//! 2. **HKCU 主指针契约**：主指针写 `HKCU\Software\<prefix>\DataDir`（支持可注入 `registry_sub_key`
//!    零污染测试），绝不向 `Program Files` 安装目录写入 `custom_data_dir.txt` 触发 UAC 失败；
//! 3. **冷态 `--migrate-data-dir <job.json>` 执行引擎**：
//!    等待 `parentPid` 退场（有界 15s 超时，0 `INFINITE`）-> 白名单复制 -> 关键文件字节 1:1 校验 ->
//!    原子切换 HKCU 指针 -> 失败回滚清理暂存新文件 -> 仅清扫白名单源条目。

use std::collections::HashSet;
use std::fs;
#[cfg(not(windows))]
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::constants::{CUSTOM_DATA_DIR_REG_VALUE_NAME, DEFAULT_CUSTOM_DATA_DIR_REG_SUBKEY};
use crate::fs_atomic::{atomic_write_str, ensure_directory_safe_no_reparse, path_contains_reparse_point};
use crate::paths::{
    is_known_tools3000_data_entry, is_local_drive_subdirectory, is_unc_or_device_path, trim_path_text,
};

pub const DEFAULT_SUBDIR_NAME: &str = "Tools3000Data";
pub const SPACE_SAFETY_MARGIN_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_PARENT_WAIT_MS: u32 = 15_000;
const COPY_BUFFER_BYTES: usize = 256 * 1024;

/// 数据目录迁移状态机阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationPhase {
    Idle,
    Precheck,
    QuiesceAndSpawnWorker,
    WaitForParent,
    Copying,
    Verifying,
    SwitchingPointer,
    CleanupWhitelist,
    Relaunch,
    RolledBack,
}

/// 目标预检输入上下文。
#[derive(Debug, Clone, Default)]
pub struct DataDirInspectInput {
    pub current_dir: PathBuf,
    pub raw_target_dir: PathBuf,
    pub is_portable: bool,
    pub default_dir: PathBuf,
    pub exe_dir: PathBuf,
    pub reset_to_default: bool,
    pub windows_dir: Option<PathBuf>,
    pub protected_dirs: Vec<PathBuf>,
    /// 单元测试专用：覆盖目标磁盘剩余空间探测，确定性覆盖空间不足路径。
    pub simulated_target_free_bytes_for_test: Option<u64>,
}

/// 14 字段预检结构化结果（1:1 对齐 GPUI `data_dir_migration.rs`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataDirInspectResult {
    pub ok: bool,
    pub reason: String,
    pub reason_message: String,
    pub current_dir: String,
    pub raw_target_dir: String,
    pub effective_target_dir: String,
    pub default_data_dir: String,
    pub adopt_dir: String,
    pub has_existing_data: bool,
    pub requires_subdir: bool,
    pub can_adopt: bool,
    pub can_migrate: bool,
    pub source_bytes: u64,
    pub target_free_bytes: u64,
}

/// 冷迁移作业描述文件契约（`%TEMP%\Tools3000_migrate_<pid>.json`）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataDirMigrationJob {
    pub mode: String, // "migrate" | "adopt" | "reset_default"
    pub source_dir: PathBuf,
    pub target_dir: PathBuf,
    pub parent_pid: u32,
    #[serde(default)]
    pub relaunch_exe: Option<PathBuf>,
    #[serde(default = "default_true")]
    pub cleanup_source: bool,
    #[serde(default = "default_true")]
    pub wait_for_parent: bool,
    #[serde(default)]
    pub result_file_path: Option<PathBuf>,
}

fn default_true() -> bool {
    true
}

/// 冷迁移执行结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataDirMigrationResult {
    pub ok: bool,
    pub phase: MigrationPhase,
    pub mode: String,
    pub target_dir: String,
    pub error_code: String,
    pub error_message: String,
    pub copied_files: u64,
    pub copied_bytes: u64,
    pub rolled_back: bool,
    pub warnings: Vec<String>,
}

fn normalize_cmp(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let mut s = stripped.replace('/', "\\").to_ascii_lowercase();
    while s.contains("\\\\") {
        s = s.replace("\\\\", "\\");
    }
    while s.len() > 3 && s.ends_with('\\') {
        s.pop();
    }
    s
}

fn is_under_or_equal(candidate: &str, base: &str) -> bool {
    !base.is_empty()
        && candidate.len() >= base.len()
        && candidate.starts_with(base)
        && (candidate.len() == base.len() || candidate.as_bytes()[base.len()] == b'\\')
}

fn is_strict_sub(candidate: &str, base: &str) -> bool {
    !base.is_empty()
        && candidate.len() > base.len()
        && candidate.starts_with(base)
        && candidate.as_bytes()[base.len()] == b'\\'
}

fn is_drive_root(path: &Path) -> bool {
    let norm = normalize_cmp(path);
    let b = norm.as_bytes();
    norm.len() == 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\'
}

fn collect_system_protected_dirs(input: &DataDirInspectInput) -> Vec<String> {
    let mut dirs = Vec::new();
    if let Some(ref w) = input.windows_dir {
        dirs.push(normalize_cmp(w));
    } else if let Some(w) = std::env::var_os("SystemRoot") {
        dirs.push(normalize_cmp(Path::new(&w)));
    }
    for env_key in ["ProgramFiles", "ProgramFiles(x86)", "ProgramW6432", "ProgramData"] {
        if let Some(v) = std::env::var_os(env_key) {
            let p = normalize_cmp(Path::new(&v));
            if !p.is_empty() {
                dirs.push(p);
            }
        }
    }
    for p in &input.protected_dirs {
        let norm = normalize_cmp(p);
        if !norm.is_empty() {
            dirs.push(norm);
        }
    }
    dirs
}

fn is_transient_lock_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    matches!(lower.as_str(), "lock" | "tmp" | "shm" | "pid")
}

/// 严格校验目标目录中是否存在非空的 `config\config.json`（与 `main:DataDirMigrationManager.cpp:347-352` 1:1 对齐）。
pub fn has_existing_tools3000_data(dir: &Path) -> bool {
    let cfg_path = dir.join("config").join("config.json");
    fs::metadata(&cfg_path)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

fn dir_is_non_empty(dir: &Path) -> bool {
    let Ok(mut entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.next().is_some()
}

fn measure_dir_bytes_bounded(dir: &Path, depth: usize) -> u64 {
    if depth > 16 || !dir.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_file() {
            if is_transient_lock_extension(&path) {
                continue;
            }
            if let Ok(m) = entry.metadata() {
                total = total.saturating_add(m.len());
            }
        } else if ft.is_dir() {
            total = total.saturating_add(measure_dir_bytes_bounded(&path, depth + 1));
        }
    }
    total
}

fn measure_source_whitelisted_bytes(source_dir: &Path) -> u64 {
    if !source_dir.is_dir() {
        return 0;
    }
    let Ok(entries) = fs::read_dir(source_dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !is_known_tools3000_data_entry(name_str) {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_file() {
            if is_transient_lock_extension(&path) {
                continue;
            }
            if let Ok(m) = entry.metadata() {
                total = total.saturating_add(m.len());
            }
        } else if ft.is_dir() {
            total = total.saturating_add(measure_dir_bytes_bounded(&path, 0));
        }
    }
    total
}

fn query_volume_free_bytes(path: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        use windows::core::PCWSTR;

        let mut probe = path.to_path_buf();
        while !probe.exists() {
            if !probe.pop() {
                break;
            }
        }
        if !probe.exists() {
            let norm = normalize_cmp(path);
            if norm.len() >= 3 && norm.as_bytes()[1] == b':' {
                probe = PathBuf::from(&norm[..3]);
            }
        }
        let wide: Vec<u16> = probe
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut free_avail = 0u64;
        // SAFETY: wide 为合法 NUL 结尾 UTF-16 路径。
        unsafe {
            GetDiskFreeSpaceExW(
                PCWSTR(wide.as_ptr()),
                Some(&mut free_avail),
                None,
                None,
            )
            .ok()?;
        }
        Some(free_avail)
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Some(1024 * 1024 * 1024)
    }
}

fn probe_directory_writable(candidate: &Path) -> bool {
    let mut existing = candidate.to_path_buf();
    let mut created_dirs: Vec<PathBuf> = Vec::new();
    while !existing.exists() {
        created_dirs.push(existing.clone());
        if !existing.pop() {
            return false;
        }
    }
    if !existing.is_dir() {
        return false;
    }

    // 在最深已存在祖先上执行只写探针（不向磁盘残留任何空目录）
    let probe_path = existing.join(format!(
        ".t3k_mig_probe_{}_{}.tmp",
        std::process::id(),
        crate::safe_path::default_monotonic_clock_ms()
    ));
    let ok = fs::write(&probe_path, b"1").is_ok();
    let _ = fs::remove_file(&probe_path);
    ok
}

fn make_fail(
    mut res: DataDirInspectResult,
    reason: &str,
    msg: &str,
) -> DataDirInspectResult {
    res.ok = false;
    res.can_migrate = false;
    res.reason = reason.to_string();
    res.reason_message = msg.to_string();
    res
}

/// 标准安装版自定义数据目录 6 重安全体检与目标探测（0 磁盘残留副作用）。
pub fn inspect_target(input: &DataDirInspectInput) -> DataDirInspectResult {
    let cur_str = input.current_dir.to_string_lossy().into_owned();
    let default_str = input.default_dir.to_string_lossy().into_owned();
    let chosen_raw = if input.reset_to_default {
        input.default_dir.clone()
    } else {
        let cleaned = trim_path_text(&input.raw_target_dir.to_string_lossy());
        PathBuf::from(cleaned)
    };
    let raw_str = chosen_raw.to_string_lossy().into_owned();
    let source_bytes = measure_source_whitelisted_bytes(&input.current_dir);

    let mut res = DataDirInspectResult {
        ok: false,
        reason: String::new(),
        reason_message: String::new(),
        current_dir: cur_str.clone(),
        raw_target_dir: raw_str.clone(),
        effective_target_dir: raw_str.clone(),
        default_data_dir: default_str,
        adopt_dir: String::new(),
        has_existing_data: false,
        requires_subdir: false,
        can_adopt: false,
        can_migrate: false,
        source_bytes,
        target_free_bytes: 0,
    };

    if input.is_portable {
        return make_fail(
            res,
            "portable_mode_active",
            "当前处于便携模式，无法更改安装版数据目录",
        );
    }
    if raw_str.is_empty() || !chosen_raw.is_absolute() {
        return make_fail(
            res,
            "relative_path",
            "请选择有效的本地绝对目录路径",
        );
    }
    if is_unc_or_device_path(&raw_str) {
        return make_fail(
            res,
            "unc_network_path",
            "不支持网络共享路径 (UNC)，请选择本地磁盘上的文件夹",
        );
    }
    if is_drive_root(&chosen_raw) {
        return make_fail(
            res,
            "drive_root",
            "不能直接选择磁盘根目录，请新建或选择子文件夹",
        );
    }

    let raw_norm = normalize_cmp(&chosen_raw);
    if !input.exe_dir.as_os_str().is_empty() {
        let exe_norm = normalize_cmp(&input.exe_dir);
        if is_under_or_equal(&raw_norm, &exe_norm) {
            return make_fail(
                res,
                "app_install_dir",
                "不能选择 Tools3000 程序安装目录，请更换为独立的数据目录",
            );
        }
    }

    if let Some(user_profile) = std::env::var_os("USERPROFILE")
        && raw_norm == normalize_cmp(Path::new(&user_profile))
    {
        return make_fail(
            res,
            "system_protected_dir",
            "不能直接选择用户主目录根路径，请选择独立文件夹",
        );
    }

    for prot in collect_system_protected_dirs(input) {
        if is_under_or_equal(&raw_norm, &prot) {
            return make_fail(
                res,
                "system_protected_dir",
                "不能选择系统受保护目录，请选择独立文件夹（如 D:\\Tools3000Data）",
            );
        }
    }

    if path_contains_reparse_point(&chosen_raw) {
        return make_fail(
            res,
            "reparse_or_symlink",
            "不支持符号链接或目录联接，请选择真实本地文件夹",
        );
    }

    if chosen_raw.exists() && !chosen_raw.is_dir() {
        return make_fail(
            res,
            "invalid_path",
            "目标路径不是有效目录",
        );
    }

    // 探测已有 Tools3000 数据（严格要求非空 config\config.json）或非空普通目录自动追加 Tools3000Data 防覆盖
    let default_norm = normalize_cmp(&input.default_dir);
    let is_targeting_default =
        input.reset_to_default || (!default_norm.is_empty() && raw_norm == default_norm);

    let mut effective_target = chosen_raw.clone();
    if is_targeting_default {
        res.has_existing_data = has_existing_tools3000_data(&chosen_raw);
        res.can_adopt = res.has_existing_data;
        if res.has_existing_data {
            res.adopt_dir = raw_str.clone();
        }
        res.requires_subdir = false;
    } else if chosen_raw.is_dir() {
        if has_existing_tools3000_data(&chosen_raw) {
            // 目标已有 Tools3000 数据：沿用指向 raw_target，但若用户选择迁移则落入 Tools3000Data 子目录防止静默覆盖！
            res.has_existing_data = true;
            res.can_adopt = true;
            res.adopt_dir = raw_str.clone();
            res.requires_subdir = false;
            effective_target = chosen_raw.join(DEFAULT_SUBDIR_NAME);
        } else {
            let sub = chosen_raw.join(DEFAULT_SUBDIR_NAME);
            if sub.is_dir() && has_existing_tools3000_data(&sub) {
                res.has_existing_data = true;
                res.can_adopt = true;
                res.requires_subdir = true;
                res.adopt_dir = sub.to_string_lossy().into_owned();
                effective_target = sub;
            } else if dir_is_non_empty(&chosen_raw) {
                res.requires_subdir = true;
                effective_target = sub;
            }
        }
    }

    res.effective_target_dir = effective_target.to_string_lossy().into_owned();

    if !is_local_drive_subdirectory(&res.effective_target_dir) {
        return make_fail(
            res,
            "invalid_path",
            "目标目录必须为本地驱动器子目录",
        );
    }

    // 环形嵌套校验（对原始目标与最终有效目标双重防线，避免选定 current_dir 后因追加 Tools3000Data 绕过 same_directory）
    if !cur_str.is_empty() {
        let cur_norm = normalize_cmp(&input.current_dir);
        let eff_norm = normalize_cmp(&effective_target);
        if raw_norm == cur_norm || eff_norm == cur_norm {
            return make_fail(
                res,
                "same_directory",
                "所选目录与当前数据目录相同，无需更改",
            );
        }
        if is_strict_sub(&raw_norm, &cur_norm) || is_strict_sub(&eff_norm, &cur_norm) {
            return make_fail(
                res,
                "inside_current_dir",
                "目标目录不能位于当前数据目录内部，请选择独立位置",
            );
        }
        if is_strict_sub(&cur_norm, &raw_norm) || is_strict_sub(&cur_norm, &eff_norm) {
            return make_fail(
                res,
                "contains_current_dir",
                "目标目录不能包含当前数据目录，请选择独立位置",
            );
        }
    }

    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::GetDriveTypeW;
        use windows::core::PCWSTR;
        let norm = normalize_cmp(&effective_target);
        let drive_u = norm.as_bytes()[0].to_ascii_uppercase() as u16;
        let root_w: [u16; 4] = [drive_u, b':' as u16, b'\\' as u16, 0];
        let dt = unsafe { GetDriveTypeW(PCWSTR(root_w.as_ptr())) };
        if matches!(dt, 0 | 1 | 4 | 5) {
            return make_fail(
                res,
                "drive_offline",
                "目标驱动器不可用、已离线或为远程/只读介质",
            );
        }
    }

    if !probe_directory_writable(&effective_target) {
        return make_fail(
            res,
            "not_writable",
            "目标目录没有写入权限，请选择有读写权限的本地文件夹",
        );
    }

    let free_bytes = input
        .simulated_target_free_bytes_for_test
        .or_else(|| query_volume_free_bytes(&effective_target))
        .unwrap_or(0);
    res.target_free_bytes = free_bytes;

    let required_bytes = source_bytes
        .saturating_add(source_bytes / 4)
        .saturating_add(SPACE_SAFETY_MARGIN_BYTES);
    if free_bytes < required_bytes {
        return make_fail(
            res,
            "insufficient_space",
            "目标磁盘可用空间不足，无法完整复制当前数据",
        );
    }

    res.ok = true;
    res.can_migrate = true;
    res
}

/// 原子写入 HKCU `DataDir` 注册表指针并调用 `RegFlushKey` 落盘（标准安装模式主指针，0 UAC 写入安装目录）。
pub fn write_custom_data_dir_pointer(target_dir: &Path, registry_sub_key: Option<&str>) -> bool {
    let subkey = registry_sub_key.unwrap_or(DEFAULT_CUSTOM_DATA_DIR_REG_SUBKEY);
    let cleaned = trim_path_text(&target_dir.to_string_lossy());
    if cleaned.is_empty() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::ERROR_SUCCESS;
        use windows::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RegCloseKey,
            RegCreateKeyExW, RegFlushKey, RegSetValueExW,
        };
        use windows::core::PCWSTR;

        let subkey_w: Vec<u16> = std::ffi::OsStr::new(subkey)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let val_name_w: Vec<u16> = std::ffi::OsStr::new(CUSTOM_DATA_DIR_REG_VALUE_NAME)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let val_data_w: Vec<u16> = std::ffi::OsStr::new(&cleaned)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let val_bytes: &[u8] = unsafe {
            core::slice::from_raw_parts(
                val_data_w.as_ptr() as *const u8,
                val_data_w.len() * core::mem::size_of::<u16>(),
            )
        };

        let mut hkey = HKEY::default();
        let create_err = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey_w.as_ptr()),
                None,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            )
        };
        if create_err != ERROR_SUCCESS {
            return false;
        }
        let set_err = unsafe {
            RegSetValueExW(
                hkey,
                PCWSTR(val_name_w.as_ptr()),
                None,
                REG_SZ,
                Some(val_bytes),
            )
        };
        if set_err == ERROR_SUCCESS {
            let _ = unsafe { RegFlushKey(hkey) };
        }
        let _ = unsafe { RegCloseKey(hkey) };
        set_err == ERROR_SUCCESS
    }
    #[cfg(not(windows))]
    {
        let _ = (subkey, cleaned);
        false
    }
}

/// 删除 HKCU `DataDir` 指针并调用 `RegFlushKey` 落盘（不存在视为幂等成功）。
pub fn clear_custom_data_dir_pointer(registry_sub_key: Option<&str>) -> bool {
    let subkey = registry_sub_key.unwrap_or(DEFAULT_CUSTOM_DATA_DIR_REG_SUBKEY);
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows::Win32::System::Registry::{
            HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, RegCloseKey, RegDeleteValueW, RegFlushKey,
            RegOpenKeyExW,
        };
        use windows::core::PCWSTR;

        let subkey_w: Vec<u16> = std::ffi::OsStr::new(subkey)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let val_name_w: Vec<u16> = std::ffi::OsStr::new(CUSTOM_DATA_DIR_REG_VALUE_NAME)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let mut hkey = HKEY::default();
        let open_err = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey_w.as_ptr()),
                None,
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if open_err == ERROR_FILE_NOT_FOUND {
            return true;
        }
        if open_err != ERROR_SUCCESS {
            return false;
        }
        let del_err = unsafe { RegDeleteValueW(hkey, PCWSTR(val_name_w.as_ptr())) };
        let ok = del_err == ERROR_SUCCESS || del_err == ERROR_FILE_NOT_FOUND;
        if del_err == ERROR_SUCCESS {
            let _ = unsafe { RegFlushKey(hkey) };
        }
        let _ = unsafe { RegCloseKey(hkey) };
        ok
    }
    #[cfg(not(windows))]
    {
        let _ = subkey;
        true
    }
}

/// 读取 HKCU `DataDir` 指针。
pub fn read_custom_data_dir_pointer(registry_sub_key: Option<&str>) -> Option<PathBuf> {
    let subkey = registry_sub_key.unwrap_or(DEFAULT_CUSTOM_DATA_DIR_REG_SUBKEY);
    crate::paths::read_configured_custom_data_dir_from_registry(subkey)
}

pub fn default_result_file_path() -> PathBuf {
    std::env::temp_dir().join("Tools3000_migrate_result.json")
}

pub fn write_job_file(path: &Path, job: &DataDirMigrationJob) -> Result<(), String> {
    let json = serde_json::to_string_pretty(job).map_err(|e| e.to_string())?;
    atomic_write_str(path, &json).map_err(|e| e.to_string())
}

pub fn read_job_file(path: &Path) -> Option<DataDirMigrationJob> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write_result_file(path: &Path, result: &DataDirMigrationResult) -> Result<(), String> {
    let json = serde_json::to_string_pretty(result).map_err(|e| e.to_string())?;
    atomic_write_str(path, &json).map_err(|e| e.to_string())
}

pub fn read_result_file(path: &Path) -> Option<DataDirMigrationResult> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

fn is_sibling_host_process_name(exe_lower: &str) -> bool {
    matches!(
        exe_lower,
        "tools3000_gpuihost.exe"
            | "tools3000_overlay.exe"
            | "tools3000_windowkit.exe"
            | "tools3000_clipboardui.exe"
    )
}

#[cfg(windows)]
fn has_running_sibling_hosts_in_dir(bin_dir_norm: &str, self_pid: u32) -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::core::PWSTR;

    #[repr(C)]
    struct ProcessEntry32W {
        dw_size: u32,
        cnt_usage: u32,
        th32_process_id: u32,
        th32_default_heap_id: usize,
        th32_module_id: u32,
        cnt_threads: u32,
        th32_parent_process_id: u32,
        pc_pri_class_base: i32,
        dw_flags: u32,
        sz_exe_file: [u16; 260],
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateToolhelp32Snapshot(dw_flags: u32, th32_process_id: u32) -> HANDLE;
        fn Process32FirstW(h_snapshot: HANDLE, lppe: *mut ProcessEntry32W) -> i32;
        fn Process32NextW(h_snapshot: HANDLE, lppe: *mut ProcessEntry32W) -> i32;
    }

    const TH32CS_SNAPPROCESS: u32 = 0x0000_0002;

    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snap == INVALID_HANDLE_VALUE || snap.0.is_null() {
        return false;
    }

    let mut pe = ProcessEntry32W {
        dw_size: core::mem::size_of::<ProcessEntry32W>() as u32,
        cnt_usage: 0,
        th32_process_id: 0,
        th32_default_heap_id: 0,
        th32_module_id: 0,
        cnt_threads: 0,
        th32_parent_process_id: 0,
        pc_pri_class_base: 0,
        dw_flags: 0,
        sz_exe_file: [0u16; 260],
    };

    let mut found = false;
    if unsafe { Process32FirstW(snap, &mut pe) } != 0 {
        loop {
            if pe.th32_process_id != 0 && pe.th32_process_id != self_pid {
                let end = pe
                    .sz_exe_file
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.sz_exe_file.len());
                let exe_lower = String::from_utf16_lossy(&pe.sz_exe_file[..end]).to_ascii_lowercase();
                if is_sibling_host_process_name(&exe_lower) {
                    if bin_dir_norm.is_empty() {
                        found = true;
                        break;
                    }
                    if let Ok(hproc) = unsafe {
                        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pe.th32_process_id)
                    } {
                        let mut buf = vec![0u16; 1024];
                        let mut len = buf.len() as u32;
                        let matched = if unsafe {
                            QueryFullProcessImageNameW(
                                hproc,
                                PROCESS_NAME_FORMAT(0),
                                PWSTR(buf.as_mut_ptr()),
                                &mut len,
                            )
                        }
                        .is_ok()
                        {
                            let proc_path = PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]));
                            proc_path
                                .parent()
                                .map(normalize_cmp)
                                .is_some_and(|p| p == bin_dir_norm)
                        } else {
                            false
                        };
                        let _ = unsafe { CloseHandle(hproc) };
                        if matched {
                            found = true;
                            break;
                        }
                    }
                }
            }
            if unsafe { Process32NextW(snap, &mut pe) } == 0 {
                break;
            }
        }
    }
    let _ = unsafe { CloseHandle(snap) };
    found
}

fn wait_for_parent_and_sibling_hosts_exit(
    parent_pid: u32,
    relaunch_exe: Option<&Path>,
    timeout_ms: u32,
) {
    let deadline = std::time::Instant::now() + Duration::from_millis(timeout_ms as u64);

    if parent_pid != 0 && parent_pid != std::process::id() {
        #[cfg(windows)]
        {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Threading::{
                OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject,
            };

            if let Ok(handle) = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, parent_pid) }
                && !handle.is_invalid()
            {
                let remain = deadline
                    .saturating_duration_since(std::time::Instant::now())
                    .as_millis()
                    .min(u32::MAX as u128) as u32;
                let _ = unsafe { WaitForSingleObject(handle, remain) };
                let _ = unsafe { CloseHandle(handle) };
            }
        }
    }

    // 同步等待同目录伴生宿主进程（Tools3000_GpuiHost.exe / Tools3000_Overlay.exe 等）释放文件锁退场
    #[cfg(windows)]
    {
        let bin_dir_norm = relaunch_exe
            .and_then(|p| p.parent())
            .map(normalize_cmp)
            .unwrap_or_default();
        let self_pid = std::process::id();
        while std::time::Instant::now() < deadline {
            if !has_running_sibling_hosts_in_dir(&bin_dir_norm, self_pid) {
                break;
            }
            thread::sleep(Duration::from_millis(80));
        }
    }
    #[cfg(not(windows))]
    {
        let _ = relaunch_exe;
    }
}

/// 判定 Win32 底层 I/O 错误码是否属于必须立即中止并回滚的硬错误（如磁盘已满 / 介质写保护 / 硬件故障）。
pub fn is_hard_fatal_copy_error(os_error: Option<i32>) -> bool {
    matches!(
        os_error,
        Some(
            19  // ERROR_WRITE_PROTECT
            | 21 // ERROR_NOT_READY
            | 23 // ERROR_CRC
            | 27 // ERROR_SECTOR_NOT_FOUND
            | 29 // ERROR_WRITE_FAULT
            | 39 // ERROR_HANDLE_DISK_FULL
            | 53 // ERROR_BAD_NETPATH
            | 55 // ERROR_DEV_NOT_EXIST
            | 112 // ERROR_DISK_FULL
            | 1117 // ERROR_IO_DEVICE
        )
    )
}

fn copy_file_buffered(src: &Path, dst: &Path) -> Result<u64, std::io::Error> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
        use windows::Win32::Storage::FileSystem::{
            CREATE_ALWAYS, CreateFileW, DeleteFileW, FILE_ATTRIBUTE_NORMAL,
            FILE_FLAG_SEQUENTIAL_SCAN, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
            FlushFileBuffers, GetFileTime, OPEN_EXISTING, ReadFile, SetFileTime, WriteFile,
        };
        use windows::core::PCWSTR;

        const GENERIC_READ: u32 = 0x8000_0000;
        const GENERIC_WRITE: u32 = 0x4000_0000;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        const ERROR_LOCK_VIOLATION: i32 = 33;

        if let Some(parent) = dst.parent() {
            let _ = fs::create_dir_all(parent);
        }

        let src_w: Vec<u16> = src
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let dst_w: Vec<u16> = dst
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        let mut h_src: Option<HANDLE> = None;
        let mut last_err: Option<std::io::Error> = None;
        for attempt in 0..4 {
            match unsafe {
                CreateFileW(
                    PCWSTR(src_w.as_ptr()),
                    GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAG_SEQUENTIAL_SCAN,
                    None,
                )
            } {
                Ok(h) => {
                    h_src = Some(h);
                    break;
                }
                Err(_) => {
                    let io_err = std::io::Error::last_os_error();
                    let code = io_err.raw_os_error();
                    last_err = Some(io_err);
                    if !matches!(code, Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)) {
                        break;
                    }
                    if attempt < 3 {
                        thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }
        let h_src = match h_src {
            Some(h) => h,
            None => return Err(last_err.unwrap_or_else(|| std::io::Error::other("open src failed"))),
        };

        struct HandleGuard(HANDLE);
        impl Drop for HandleGuard {
            fn drop(&mut self) {
                if !self.0.is_invalid() && !self.0.0.is_null() {
                    let _ = unsafe { CloseHandle(self.0) };
                }
            }
        }
        let _src_guard = HandleGuard(h_src);

        let h_dst = match unsafe {
            CreateFileW(
                PCWSTR(dst_w.as_ptr()),
                GENERIC_WRITE,
                windows::Win32::Storage::FileSystem::FILE_SHARE_MODE(0),
                None,
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        } {
            Ok(h) => h,
            Err(_) => return Err(std::io::Error::last_os_error()),
        };
        let mut dst_guard = Some(HandleGuard(h_dst));

        let mut buf = vec![0u8; COPY_BUFFER_BYTES];
        let mut total = 0u64;
        loop {
            let mut bytes_read = 0u32;
            if unsafe { ReadFile(h_src, Some(buf.as_mut_slice()), Some(&mut bytes_read), None) }
                .is_err()
            {
                let err = std::io::Error::last_os_error();
                dst_guard.take();
                let _ = unsafe { DeleteFileW(PCWSTR(dst_w.as_ptr())) };
                return Err(err);
            }
            if bytes_read == 0 {
                break;
            }
            let mut offset = 0usize;
            let limit = bytes_read as usize;
            while offset < limit {
                let mut written = 0u32;
                if unsafe {
                    WriteFile(h_dst, Some(&buf[offset..limit]), Some(&mut written), None)
                }
                .is_err()
                    || written == 0
                {
                    let err = std::io::Error::last_os_error();
                    dst_guard.take();
                    let _ = unsafe { DeleteFileW(PCWSTR(dst_w.as_ptr())) };
                    return Err(err);
                }
                offset += written as usize;
                total = total.saturating_add(written as u64);
            }
        }

        let _ = unsafe { FlushFileBuffers(h_dst) };
        let mut ft_create = FILETIME::default();
        let mut ft_access = FILETIME::default();
        let mut ft_write = FILETIME::default();
        if unsafe {
            GetFileTime(
                h_src,
                Some(&mut ft_create),
                Some(&mut ft_access),
                Some(&mut ft_write),
            )
        }
        .is_ok()
        {
            let _ = unsafe {
                SetFileTime(
                    h_dst,
                    Some(&ft_create),
                    Some(&ft_access),
                    Some(&ft_write),
                )
            };
        }
        drop(dst_guard);
        Ok(total)
    }
    #[cfg(not(windows))]
    {
        let mut last_err = None;
        for attempt in 0..4 {
            match (|| -> Result<u64, std::io::Error> {
                let mut reader = fs::File::open(src)?;
                let mut writer = fs::File::create(dst)?;
                let mut buf = vec![0u8; COPY_BUFFER_BYTES];
                let mut total = 0u64;
                loop {
                    let n = reader.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    writer.write_all(&buf[..n])?;
                    total = total.saturating_add(n as u64);
                }
                writer.sync_all()?;
                Ok(total)
            })() {
                Ok(bytes) => return Ok(bytes),
                Err(e) => {
                    last_err = Some(e);
                    if attempt < 3 {
                        thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        }
        Err(last_err.unwrap_or_else(|| std::io::Error::other("copy failed")))
    }
}

fn is_critical_relative_path(rel: &Path) -> bool {
    let s = rel.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
    matches!(
        s.as_str(),
        "config\\config.json"
            | "config.json"
            | "clipboard\\clipboard.db"
            | "todo\\todo.db.json"
            | "todo\\todo.wal.jsonl"
    )
}

fn copy_whitelisted_tree(
    src_root: &Path,
    dst_root: &Path,
    created_files: &mut Vec<PathBuf>,
    created_dirs: &mut Vec<PathBuf>,
    copied_files: &mut u64,
    copied_bytes: &mut u64,
    warnings: &mut Vec<String>,
) -> Result<(), (String, String)> {
    ensure_directory_safe_no_reparse(dst_root).map_err(|e| {
        (
            "target_create_failed".to_string(),
            format!("创建目标目录失败: {e}"),
        )
    })?;

    let entries = fs::read_dir(src_root).map_err(|e| {
        (
            "source_read_failed".to_string(),
            format!("读取源数据目录失败: {e}"),
        )
    })?;

    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !is_known_tools3000_data_entry(name_str) {
            continue;
        }
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let src_item = entry.path();
        let dst_item = dst_root.join(&name);

        if ft.is_file() {
            if is_transient_lock_extension(&src_item) {
                continue;
            }
            let rel = PathBuf::from(name_str);
            match copy_file_buffered(&src_item, &dst_item) {
                Ok(n) => {
                    created_files.push(dst_item);
                    *copied_files += 1;
                    *copied_bytes = copied_bytes.saturating_add(n);
                }
                Err(e) => {
                    if is_hard_fatal_copy_error(e.raw_os_error()) {
                        return Err((
                            "hard_io_error".to_string(),
                            format!("目标磁盘写入遇到致命错误 ({name_str}): {e}"),
                        ));
                    }
                    if is_critical_relative_path(&rel) {
                        return Err((
                            "critical_copy_failed".to_string(),
                            format!("复制关键数据文件失败 ({name_str}): {e}"),
                        ));
                    }
                    warnings.push(format!("skipped:{name_str}:{e}"));
                }
            }
        } else if ft.is_dir() {
            copy_dir_recursive(
                &src_item,
                &dst_item,
                &PathBuf::from(name_str),
                created_files,
                created_dirs,
                copied_files,
                copied_bytes,
                warnings,
            )?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn copy_dir_recursive(
    src_dir: &Path,
    dst_dir: &Path,
    rel_prefix: &Path,
    created_files: &mut Vec<PathBuf>,
    created_dirs: &mut Vec<PathBuf>,
    copied_files: &mut u64,
    copied_bytes: &mut u64,
    warnings: &mut Vec<String>,
) -> Result<(), (String, String)> {
    let existed = dst_dir.exists();
    ensure_directory_safe_no_reparse(dst_dir).map_err(|e| {
        (
            "target_create_failed".to_string(),
            format!("创建子目录失败: {e}"),
        )
    })?;
    if !existed {
        created_dirs.push(dst_dir.to_path_buf());
    }

    let entries = fs::read_dir(src_dir).map_err(|e| {
        (
            "source_read_failed".to_string(),
            format!("读取子目录失败: {e}"),
        )
    })?;

    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name();
        let src_child = entry.path();
        let dst_child = dst_dir.join(&name);
        let rel_child = rel_prefix.join(&name);

        if ft.is_dir() {
            copy_dir_recursive(
                &src_child,
                &dst_child,
                &rel_child,
                created_files,
                created_dirs,
                copied_files,
                copied_bytes,
                warnings,
            )?;
        } else if ft.is_file() {
            if is_transient_lock_extension(&src_child) {
                continue;
            }
            match copy_file_buffered(&src_child, &dst_child) {
                Ok(n) => {
                    created_files.push(dst_child);
                    *copied_files += 1;
                    *copied_bytes = copied_bytes.saturating_add(n);
                }
                Err(e) => {
                    if is_hard_fatal_copy_error(e.raw_os_error()) {
                        return Err((
                            "hard_io_error".to_string(),
                            format!("目标磁盘写入遇到致命错误 ({}): {e}", rel_child.display()),
                        ));
                    }
                    if is_critical_relative_path(&rel_child) {
                        return Err((
                            "critical_copy_failed".to_string(),
                            format!("复制关键文件失败 ({}): {e}", rel_child.display()),
                        ));
                    }
                    warnings.push(format!("skipped:{}:{e}", rel_child.display()));
                }
            }
        }
    }
    Ok(())
}

fn verify_critical_files(source_dir: &Path, target_dir: &Path) -> Result<(), (String, String)> {
    const CRITICAL_REL_PATHS: &[&str] = &[
        r"config\config.json",
        "config.json",
        r"clipboard\clipboard.db",
        r"todo\todo.db.json",
        r"todo\todo.wal.jsonl",
    ];
    for rel in CRITICAL_REL_PATHS {
        let src = source_dir.join(rel);
        if !src.is_file() {
            continue;
        }
        let src_len = fs::metadata(&src)
            .map_err(|_| {
                (
                    "verification_failed".to_string(),
                    "关键文件读取校验失败，已中止迁移并保持原目录不变".to_string(),
                )
            })?
            .len();
        let dst = target_dir.join(rel);
        if !dst.is_file() {
            return Err((
                "verification_failed".to_string(),
                "目标目录缺失关键数据文件，已中止迁移并保持原目录不变".to_string(),
            ));
        }
        let dst_len = fs::metadata(&dst)
            .map_err(|_| {
                (
                    "verification_failed".to_string(),
                    "目标关键文件校验失败，已中止迁移并保持原目录不变".to_string(),
                )
            })?
            .len();
        if src_len != dst_len {
            return Err((
                "verification_failed".to_string(),
                "目标关键数据文件字节校验不一致，已中止迁移并保持原目录不变".to_string(),
            ));
        }
    }
    Ok(())
}

fn rollback_copied_artifacts(created_files: &[PathBuf], created_dirs: &[PathBuf]) {
    for f in created_files.iter().rev() {
        let _ = fs::remove_file(f);
    }
    for d in created_dirs.iter().rev() {
        let _ = fs::remove_dir(d);
    }
}

fn remove_path_tree_no_follow_reparse(path: &Path) {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{
            DeleteFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_READONLY,
            FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAGS_AND_ATTRIBUTES, GetFileAttributesW,
            INVALID_FILE_ATTRIBUTES, RemoveDirectoryW, SetFileAttributesW,
        };
        use windows::core::PCWSTR;

        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            return;
        }
        if (attrs & FILE_ATTRIBUTE_READONLY.0) != 0 {
            let _ = unsafe {
                SetFileAttributesW(
                    PCWSTR(wide.as_ptr()),
                    FILE_FLAGS_AND_ATTRIBUTES(attrs & !FILE_ATTRIBUTE_READONLY.0),
                )
            };
        }
        if (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
            if (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
                let _ = unsafe { RemoveDirectoryW(PCWSTR(wide.as_ptr())) };
            } else {
                let _ = unsafe { DeleteFileW(PCWSTR(wide.as_ptr())) };
            }
            return;
        }
        if (attrs & FILE_ATTRIBUTE_DIRECTORY.0) == 0 {
            let _ = unsafe { DeleteFileW(PCWSTR(wide.as_ptr())) };
            return;
        }
        if let Ok(entries) = fs::read_dir(path) {
            let children: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            for child in children {
                remove_path_tree_no_follow_reparse(&child);
            }
        }
        let _ = unsafe { RemoveDirectoryW(PCWSTR(wide.as_ptr())) };
    }
    #[cfg(not(windows))]
    {
        if path.is_symlink() {
            let _ = fs::remove_file(path);
        } else if path.is_dir() {
            let _ = fs::remove_dir_all(path);
        } else {
            let _ = fs::remove_file(path);
        }
    }
}

fn cleanup_whitelisted_source_entries(source_dir: &Path) {
    let Ok(entries) = fs::read_dir(source_dir) else {
        return;
    };
    let mut seen = HashSet::new();
    let mut targets = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !is_known_tools3000_data_entry(name_str) {
            continue;
        }
        if !seen.insert(name_str.to_ascii_lowercase()) {
            continue;
        }
        targets.push(entry.path());
    }
    for path in targets {
        remove_path_tree_no_follow_reparse(&path);
    }
    // 仅当源目录 100% 为空时移除源目录本身（fs::remove_dir / RemoveDirectoryW 天然保证非空不删）
    let _ = fs::remove_dir(source_dir);
}

/// 执行两阶段冷迁移事务（等待父进程与伴生宿主 -> 二次安全校验 -> 白名单安全复制 -> 关键文件校验 -> 原子切指针 -> 白名单清源）。
pub fn execute_migration_job(
    job: &DataDirMigrationJob,
    registry_sub_key: Option<&str>,
) -> DataDirMigrationResult {
    let result_path = job
        .result_file_path
        .clone()
        .unwrap_or_else(default_result_file_path);

    let persist = |res: DataDirMigrationResult| -> DataDirMigrationResult {
        let _ = write_result_file(&result_path, &res);
        res
    };

    let mut res = DataDirMigrationResult {
        ok: false,
        phase: MigrationPhase::Precheck,
        mode: job.mode.clone(),
        target_dir: job.target_dir.to_string_lossy().into_owned(),
        error_code: String::new(),
        error_message: String::new(),
        copied_files: 0,
        copied_bytes: 0,
        rolled_back: false,
        warnings: Vec::new(),
    };

    if !matches!(job.mode.as_str(), "migrate" | "adopt" | "reset_default") {
        res.error_code = "invalid_mode".to_string();
        res.error_message = "不支持的数据目录迁移模式".to_string();
        return persist(res);
    }

    // 1. 等待父进程与同目录伴生宿主退出（有界超时，必须在任何文件 I/O 与校验前执行释放锁）
    if job.wait_for_parent && (job.parent_pid > 0 || job.relaunch_exe.is_some()) {
        res.phase = MigrationPhase::WaitForParent;
        wait_for_parent_and_sibling_hosts_exit(
            job.parent_pid,
            job.relaunch_exe.as_deref(),
            MAX_PARENT_WAIT_MS,
        );
    }

    // 2. 执行期二次校验：合法本地目录、禁止重解析点与父子重叠
    if job.target_dir.as_os_str().is_empty()
        || !job.target_dir.is_absolute()
        || is_unc_or_device_path(&job.target_dir.to_string_lossy())
        || is_drive_root(&job.target_dir)
    {
        res.error_code = "invalid_target".to_string();
        res.error_message = "目标目录路径无效，已保持原目录不变".to_string();
        return persist(res);
    }

    if path_contains_reparse_point(&job.target_dir) {
        res.error_code = "untrusted_reparse".to_string();
        res.error_message = "目标路径包含不受信任的重解析点或符号链接，已中止迁移".to_string();
        return persist(res);
    }

    if !job.source_dir.as_os_str().is_empty() {
        let src_norm = normalize_cmp(&job.source_dir);
        let dst_norm = normalize_cmp(&job.target_dir);
        if src_norm == dst_norm {
            res.error_code = "same_directory".to_string();
            res.error_message = "源目录与目标目录相同，无需迁移".to_string();
            return persist(res);
        }
        if job.mode != "adopt"
            && (is_strict_sub(&dst_norm, &src_norm) || is_strict_sub(&src_norm, &dst_norm))
        {
            res.error_code = "overlapping_directories".to_string();
            res.error_message = "源数据目录与目标目录存在父子包含重叠，已中止迁移".to_string();
            return persist(res);
        }
    }

    // 2A. adopt 分支二次强校验：必须存在非空 config\config.json，绝不盲切 HKCU 指针
    if job.mode == "adopt" && !has_existing_tools3000_data(&job.target_dir) {
        res.error_code = "adopt_config_missing".to_string();
        res.error_message =
            "目标目录中未找到有效的 config/config.json，无法直接沿用".to_string();
        return persist(res);
    }

    // 2B. 复制与关键文件字节校验（仅 migrate / reset_default 模式）
    let mut created_files = Vec::new();
    let mut created_dirs = Vec::new();
    if job.mode != "adopt" && job.source_dir.is_dir() {
        res.phase = MigrationPhase::Copying;
        if let Err((code, msg)) = copy_whitelisted_tree(
            &job.source_dir,
            &job.target_dir,
            &mut created_files,
            &mut created_dirs,
            &mut res.copied_files,
            &mut res.copied_bytes,
            &mut res.warnings,
        ) {
            rollback_copied_artifacts(&created_files, &created_dirs);
            res.phase = MigrationPhase::RolledBack;
            res.rolled_back = true;
            res.error_code = code;
            res.error_message = msg;
            return persist(res);
        }

        res.phase = MigrationPhase::Verifying;
        if let Err((code, msg)) = verify_critical_files(&job.source_dir, &job.target_dir) {
            rollback_copied_artifacts(&created_files, &created_dirs);
            res.phase = MigrationPhase::RolledBack;
            res.rolled_back = true;
            res.error_code = code;
            res.error_message = msg;
            return persist(res);
        }
    }

    // 3. 原子切换 HKCU 注册表指针（此前任何失败绝不触碰注册表）
    res.phase = MigrationPhase::SwitchingPointer;
    let switched = if job.mode == "reset_default" {
        clear_custom_data_dir_pointer(registry_sub_key)
    } else {
        write_custom_data_dir_pointer(&job.target_dir, registry_sub_key)
    };
    if !switched {
        rollback_copied_artifacts(&created_files, &created_dirs);
        res.phase = MigrationPhase::RolledBack;
        res.rolled_back = true;
        res.error_code = "registry_write_failed".to_string();
        res.error_message = "更新 HKCU 数据目录指针失败，已回滚并保持原目录不变".to_string();
        return persist(res);
    }

    // 4. 白名单清理源目录（仅在指针切换成功后执行；adopt 模式绝不删源目录）
    if job.mode != "adopt" && job.cleanup_source && job.source_dir.is_dir() {
        res.phase = MigrationPhase::CleanupWhitelist;
        cleanup_whitelisted_source_entries(&job.source_dir);
    }

    res.phase = if job.relaunch_exe.is_some() {
        MigrationPhase::Relaunch
    } else {
        MigrationPhase::Idle
    };
    res.ok = true;
    persist(res)
}

fn relaunch_executable_clean_env(exe: &Path) {
    if !exe.is_file() {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows::Win32::System::Threading::CREATE_BREAKAWAY_FROM_JOB;

        let mut cmd = std::process::Command::new(exe);
        cmd.env_remove("TOOLS3000_DATA_ROOT");
        cmd.env_remove("TOOLS3000_DATA_DIR");
        if let Some(work_dir) = exe.parent() {
            cmd.current_dir(work_dir);
        }
        cmd.creation_flags(CREATE_BREAKAWAY_FROM_JOB.0);
        if cmd.spawn().is_ok() {
            return;
        }
    }
    let mut fallback = std::process::Command::new(exe);
    fallback.env_remove("TOOLS3000_DATA_ROOT");
    fallback.env_remove("TOOLS3000_DATA_DIR");
    if let Some(work_dir) = exe.parent() {
        fallback.current_dir(work_dir);
    }
    let _ = fallback.spawn();
}

/// `--migrate-data-dir <job.json>` 冷态子进程入口（返回进程退出码：0=成功，非0=失败）。
///
/// 关键保障：无论迁移成功还是失败/回滚，只要 `job.relaunch_exe` 有效均重新拉起主程序，
/// 以便重启后的主程序读取并展示迁移结果 Toast（绝不因失败导致应用彻底消失）。
pub fn run_cold_migration_job(
    job_file_path: &Path,
    registry_sub_key: Option<&str>,
) -> i32 {
    let job_opt = read_job_file(job_file_path);
    let _ = fs::remove_file(job_file_path);
    let Some(job) = job_opt else {
        let failed = DataDirMigrationResult {
            ok: false,
            phase: MigrationPhase::RolledBack,
            mode: String::new(),
            target_dir: String::new(),
            error_code: "invalid_job_file".to_string(),
            error_message: "无法读取数据目录迁移任务描述文件".to_string(),
            copied_files: 0,
            copied_bytes: 0,
            rolled_back: false,
            warnings: Vec::new(),
        };
        let _ = write_result_file(&default_result_file_path(), &failed);
        return 1;
    };

    let res = execute_migration_job(&job, registry_sub_key);
    if let Some(ref exe) = job.relaunch_exe {
        relaunch_executable_clean_env(exe);
    }
    if res.ok { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn unique_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("t3k_mig_{tag}_{}_{}", std::process::id(), id));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_reg_key(tag: &str) -> String {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        format!(r"Software\Tools3000RustTests\Mig_{tag}_{}_{}", std::process::id(), id)
    }

    #[cfg(windows)]
    fn cleanup_test_reg_key(subkey: &str) {
        let _ = windows_registry::CURRENT_USER.remove_tree(subkey);
    }

    #[test]
    fn inspect_target_emits_all_14_fields_and_enforces_6_rules() {
        let root = unique_dir("inspect");
        let current = root.join("CurrentData");
        let default_dir = root.join("DefaultData");
        let exe_dir = root.join("InstallDir");
        fs::create_dir_all(current.join("config")).unwrap();
        fs::write(current.join("config").join("config.json"), b"{\"ok\":true}").unwrap();
        fs::create_dir_all(&exe_dir).unwrap();

        // 1. 便携模式拦截
        let r_port = inspect_target(&DataDirInspectInput {
            current_dir: current.clone(),
            raw_target_dir: root.join("Target1"),
            is_portable: true,
            default_dir: default_dir.clone(),
            exe_dir: exe_dir.clone(),
            ..Default::default()
        });
        assert!(!r_port.ok);
        assert_eq!(r_port.reason, "portable_mode_active");

        // 2. UNC / 盘符根 / 安装目录拦截
        let r_unc = inspect_target(&DataDirInspectInput {
            current_dir: current.clone(),
            raw_target_dir: PathBuf::from(r"\\192.168.1.2\share\t3k"),
            default_dir: default_dir.clone(),
            exe_dir: exe_dir.clone(),
            ..Default::default()
        });
        assert_eq!(r_unc.reason, "unc_network_path");

        let r_root = inspect_target(&DataDirInspectInput {
            current_dir: current.clone(),
            raw_target_dir: PathBuf::from(r"C:\"),
            default_dir: default_dir.clone(),
            exe_dir: exe_dir.clone(),
            ..Default::default()
        });
        assert_eq!(r_root.reason, "drive_root");

        let r_inst = inspect_target(&DataDirInspectInput {
            current_dir: current.clone(),
            raw_target_dir: exe_dir.join("sub"),
            default_dir: default_dir.clone(),
            exe_dir: exe_dir.clone(),
            ..Default::default()
        });
        assert_eq!(r_inst.reason, "app_install_dir");

        // 3. 环形嵌套拦截
        let r_same = inspect_target(&DataDirInspectInput {
            current_dir: current.clone(),
            raw_target_dir: current.clone(),
            default_dir: default_dir.clone(),
            exe_dir: exe_dir.clone(),
            simulated_target_free_bytes_for_test: Some(512 * 1024 * 1024),
            ..Default::default()
        });
        assert_eq!(r_same.reason, "same_directory");

        let r_inside = inspect_target(&DataDirInspectInput {
            current_dir: current.clone(),
            raw_target_dir: current.join("nested"),
            default_dir: default_dir.clone(),
            exe_dir: exe_dir.clone(),
            simulated_target_free_bytes_for_test: Some(512 * 1024 * 1024),
            ..Default::default()
        });
        assert_eq!(r_inside.reason, "inside_current_dir");

        // 4. 非空普通目录自动追加 Tools3000Data + 14 字段 JSON 序列化完整核验
        let non_empty = root.join("SomeNonEmpty");
        fs::create_dir_all(&non_empty).unwrap();
        fs::write(non_empty.join("unrelated.txt"), b"hello").unwrap();
        let r_ok = inspect_target(&DataDirInspectInput {
            current_dir: current.clone(),
            raw_target_dir: non_empty.clone(),
            default_dir: default_dir.clone(),
            exe_dir: exe_dir.clone(),
            simulated_target_free_bytes_for_test: Some(512 * 1024 * 1024),
            ..Default::default()
        });
        assert!(r_ok.ok);
        assert!(r_ok.requires_subdir);
        assert!(!r_ok.has_existing_data);
        assert_eq!(
            PathBuf::from(&r_ok.effective_target_dir),
            non_empty.join(DEFAULT_SUBDIR_NAME)
        );
        let json_val = serde_json::to_value(&r_ok).unwrap();
        let obj = json_val.as_object().unwrap();
        for key in [
            "ok",
            "reason",
            "reasonMessage",
            "currentDir",
            "rawTargetDir",
            "effectiveTargetDir",
            "defaultDataDir",
            "adoptDir",
            "hasExistingData",
            "requiresSubdir",
            "canAdopt",
            "canMigrate",
            "sourceBytes",
            "targetFreeBytes",
        ] {
            assert!(obj.contains_key(key), "missing 14-field inspect key: {key}");
        }
        assert_eq!(obj.len(), 14);

        // 5. 空间不足阻断但保留 hasExistingData / canAdopt，且已有数据时 effectiveTargetDir 追加 Tools3000Data 防覆盖
        let existing_target = root.join("ExistingData");
        fs::create_dir_all(existing_target.join("config")).unwrap();
        fs::write(existing_target.join("config").join("config.json"), b"{\"existing\":1}").unwrap();
        let r_space = inspect_target(&DataDirInspectInput {
            current_dir: current.clone(),
            raw_target_dir: existing_target.clone(),
            default_dir,
            exe_dir,
            simulated_target_free_bytes_for_test: Some(1024),
            ..Default::default()
        });
        assert!(!r_space.ok);
        assert_eq!(r_space.reason, "insufficient_space");
        assert!(r_space.has_existing_data);
        assert!(r_space.can_adopt);
        assert_eq!(PathBuf::from(&r_space.adopt_dir), existing_target);
        assert_eq!(
            PathBuf::from(&r_space.effective_target_dir),
            existing_target.join(DEFAULT_SUBDIR_NAME)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn cold_migration_copies_verifies_switches_hkcu_cleans_whitelist_and_rolls_back() {
        let root = unique_dir("exec");
        let source = root.join("SourceData");
        let target = root.join("TargetData");
        let result_path = root.join("mig_result.json");
        let job_path = root.join("mig_job.json");

        fs::create_dir_all(source.join("config")).unwrap();
        fs::write(source.join("config").join("config.json"), b"{\"theme\":\"dark\"}").unwrap();
        fs::write(source.join("user_unrelated_note.txt"), b"keep_me").unwrap();

        let reg_key = test_reg_key("cold");
        let job = DataDirMigrationJob {
            mode: "migrate".to_string(),
            source_dir: source.clone(),
            target_dir: target.clone(),
            parent_pid: 0,
            relaunch_exe: None,
            cleanup_source: true,
            wait_for_parent: false,
            result_file_path: Some(result_path.clone()),
        };
        write_job_file(&job_path, &job).unwrap();

        let code = run_cold_migration_job(&job_path, Some(&reg_key));
        assert_eq!(code, 0);
        assert!(!job_path.exists());
        assert_eq!(
            fs::read(target.join("config").join("config.json")).unwrap(),
            b"{\"theme\":\"dark\"}"
        );
        // 源目录仅清扫白名单，非白名单用户文件 100% 保留
        assert!(!source.join("config").exists());
        assert!(source.join("user_unrelated_note.txt").exists());
        #[cfg(windows)]
        {
            assert_eq!(read_custom_data_dir_pointer(Some(&reg_key)), Some(target.clone()));
            cleanup_test_reg_key(&reg_key);
        }

        // 回滚测试：非法 UNC 目标不修改注册表指针
        let bad_job = DataDirMigrationJob {
            mode: "migrate".to_string(),
            source_dir: target.clone(),
            target_dir: PathBuf::from(r"\\192.168.0.10\share\bad"),
            parent_pid: 0,
            relaunch_exe: None,
            cleanup_source: true,
            wait_for_parent: false,
            result_file_path: Some(result_path.clone()),
        };
        let reg_key_rb = test_reg_key("rb");
        let rb_res = execute_migration_job(&bad_job, Some(&reg_key_rb));
        assert!(!rb_res.ok);
        #[cfg(windows)]
        {
            assert_eq!(read_custom_data_dir_pointer(Some(&reg_key_rb)), None);
            cleanup_test_reg_key(&reg_key_rb);
        }

        // adopt 模式即便传入 cleanup_source=true 也绝不删除源目录数据
        let adopt_src = root.join("AdoptSource");
        let adopt_dst = root.join("AdoptTarget");
        fs::create_dir_all(adopt_src.join("config")).unwrap();
        fs::write(adopt_src.join("config").join("config.json"), b"{\"keep\":1}").unwrap();
        fs::create_dir_all(adopt_dst.join("config")).unwrap();
        fs::write(adopt_dst.join("config").join("config.json"), b"{\"existing\":2}").unwrap();
        let reg_key_adopt = test_reg_key("adopt");
        let adopt_res = execute_migration_job(
            &DataDirMigrationJob {
                mode: "adopt".to_string(),
                source_dir: adopt_src.clone(),
                target_dir: adopt_dst.clone(),
                parent_pid: 0,
                relaunch_exe: None,
                cleanup_source: true,
                wait_for_parent: false,
                result_file_path: Some(result_path.clone()),
            },
            Some(&reg_key_adopt),
        );
        assert!(adopt_res.ok);
        assert!(adopt_src.join("config").join("config.json").is_file());
        #[cfg(windows)]
        {
            assert_eq!(
                read_custom_data_dir_pointer(Some(&reg_key_adopt)),
                Some(adopt_dst.clone())
            );
            cleanup_test_reg_key(&reg_key_adopt);
        }

        let _ = fs::remove_dir_all(&root);
    }
}
