//! 抗重解析点/硬链接原子文件写入引擎与旋转盘 (HDD/SSD) 检测器。
//!
//! 严格对照原 C++ `src/common/AtomicFile.h` 与 `WinUtilsPaths.cpp::isPathOnRotationalDisk`：
//! 1. 写入前后双向校验目标与所有祖先目录，基于 `FILE_FLAG_OPEN_REPARSE_POINT` 拦截
//!    Junction / Symlink / MountPoint；
//! 2. 强制 `GetFileType == FILE_TYPE_DISK` 且 `nNumberOfLinks <= 1`，彻底阻断设备文件与硬链接覆写；
//! 3. `FlushFileBuffers` 硬件刷盘 + `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)`；
//! 4. `{10, 20, 35}ms` 退避重试应对杀软/索引器瞬时共享锁。

use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI8, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use crate::constants::{ATOMIC_RENAME_RETRY_BACKOFF_MS, ATOMIC_WRITE_MAX_CHUNK_BYTES};

static TEMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

/// 将路径分隔符规范化为 Windows 反斜杠。
pub(crate) fn normalize_win_separators(raw: &str) -> String {
    raw.replace('/', "\\")
}

/// 计算受信任卷根前缀长度（`\\?\C:\` -> 7，`C:\` -> 3，UNC `\\server\share\` -> 对应长度）。
pub(crate) fn compute_safe_root_prefix_len(norm_path: &str) -> usize {
    let bytes = norm_path.as_bytes();
    if bytes.len() >= 7
        && norm_path.starts_with(r"\\?\")
        && bytes[4].is_ascii_alphabetic()
        && bytes[5] == b':'
        && bytes[6] == b'\\'
    {
        return 7;
    }
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        return 3;
    }
    if bytes.len() >= 2 && bytes[0] == b'\\' && bytes[1] == b'\\' {
        if let Some(first_rel) = norm_path[2..].find('\\') {
            let first_sep = 2 + first_rel;
            if let Some(second_rel) = norm_path[first_sep + 1..].find('\\') {
                return first_sep + 1 + second_rel + 1;
            }
        }
        return norm_path.len();
    }
    0
}

#[cfg(windows)]
mod win_impl {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows::Win32::Foundation::{
        CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND,
        ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION, HANDLE, INVALID_HANDLE_VALUE,
    };
    use windows::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, CREATE_ALWAYS, CreateDirectoryW, CreateFileW, DeleteFileW,
        FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_WRITE,
        FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
        FILE_TYPE_DISK, FlushFileBuffers, GetFileAttributesW, GetFileInformationByHandle,
        GetFileType, INVALID_FILE_ATTRIBUTES, MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH,
        MoveFileExW, OPEN_EXISTING, WriteFile,
    };
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::Win32::System::Ioctl::{
        DEVICE_SEEK_PENALTY_DESCRIPTOR, DEVICE_TRIM_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY,
        PropertyStandardQuery, STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty,
        StorageDeviceTrimProperty,
    };
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::core::PCWSTR;

    pub fn to_wide_null(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub struct OwnedHandle(pub HANDLE);

    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() && self.0 != INVALID_HANDLE_VALUE {
                // SAFETY: OwnedHandle 独占该 Win32 句柄，仅在析构时关闭一次。
                unsafe {
                    let _ = CloseHandle(self.0);
                }
                self.0 = INVALID_HANDLE_VALUE;
            }
        }
    }

    pub fn current_tid() -> u32 {
        // SAFETY: 标准无副作用 Win32 线程 ID 查询。
        unsafe { GetCurrentThreadId() }
    }

    pub fn is_handle_reparse_or_unsafe(handle: HANDLE, allow_directory: bool) -> bool {
        if handle.is_invalid() || handle == INVALID_HANDLE_VALUE {
            return true;
        }
        // SAFETY: handle 为刚打开的有效对象句柄。
        if unsafe { GetFileType(handle) } != FILE_TYPE_DISK {
            return true;
        }
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(handle, &mut info) }.is_err() {
            return true;
        }
        if (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
            return true;
        }
        if !allow_directory && (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0 {
            return true;
        }
        false
    }

    pub fn is_existing_path_reparse_point(path: &Path, allow_directory: bool) -> bool {
        let wide = to_wide_null(path.as_os_str());
        // SAFETY: wide 为以 NUL 结尾的有效 UTF-16 路径。
        let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            let err = io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
            if err == ERROR_FILE_NOT_FOUND.0 || err == ERROR_PATH_NOT_FOUND.0 {
                return false;
            }
            return true;
        }
        if (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
            return true;
        }

        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        };
        let Ok(raw) = handle else {
            let err = io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32;
            if err == ERROR_FILE_NOT_FOUND.0 || err == ERROR_PATH_NOT_FOUND.0 {
                return false;
            }
            return true;
        };
        let guard = OwnedHandle(raw);
        is_handle_reparse_or_unsafe(guard.0, allow_directory)
    }

    pub fn create_and_verify_dir_component(dir: &Path) -> io::Result<()> {
        let wide = to_wide_null(dir.as_os_str());
        // SAFETY: wide 为有效 UTF-16 路径。
        if let Err(err) = unsafe { CreateDirectoryW(PCWSTR(wide.as_ptr()), None) } {
            let code = (err.code().0 as u32) & 0xFFFF;
            if code != ERROR_ALREADY_EXISTS.0 {
                return Err(io::Error::from_raw_os_error(err.code().0));
            }
        }

        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        }
        .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
        let guard = OwnedHandle(handle);

        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        let is_disk = unsafe { GetFileType(guard.0) } == FILE_TYPE_DISK;
        let info_ok = unsafe { GetFileInformationByHandle(guard.0, &mut info) }.is_ok();
        let valid_dir = is_disk
            && info_ok
            && (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0) != 0
            && (info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0) == 0;

        if !valid_dir {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "directory component failed reparse/disk verification",
            ));
        }
        Ok(())
    }

    pub fn write_verified_temp_file(
        temp_path: &Path,
        content: &[u8],
        flush_to_disk: bool,
        max_chunk: usize,
    ) -> io::Result<()> {
        let wide = to_wide_null(temp_path.as_os_str());
        // SAFETY: wide 为有效 UTF-16 路径。
        let handle = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_GENERIC_WRITE.0,
                windows::Win32::Storage::FileSystem::FILE_SHARE_MODE(0),
                None,
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        }
        .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
        let guard = OwnedHandle(handle);

        // 严格防硬链接、防重解析点、防非磁盘句柄（例如管道/设备/目录）
        let mut temp_info = BY_HANDLE_FILE_INFORMATION::default();
        let is_disk = unsafe { GetFileType(guard.0) } == FILE_TYPE_DISK;
        let info_ok = unsafe { GetFileInformationByHandle(guard.0, &mut temp_info) }.is_ok();
        let temp_safe = is_disk
            && info_ok
            && (temp_info.dwFileAttributes
                & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_DIRECTORY.0))
                == 0
            && temp_info.nNumberOfLinks <= 1;

        if !temp_safe {
            drop(guard);
            let _ = unsafe { DeleteFileW(PCWSTR(wide.as_ptr())) };
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "temp file failed disk/reparse/hardlink safety check",
            ));
        }

        let mut offset = 0usize;
        while offset < content.len() {
            let end = (offset + max_chunk).min(content.len());
            let slice = &content[offset..end];
            let mut written: u32 = 0;
            let res = unsafe { WriteFile(guard.0, Some(slice), Some(&mut written), None) };
            if res.is_err() || written as usize != slice.len() {
                drop(guard);
                let _ = unsafe { DeleteFileW(PCWSTR(wide.as_ptr())) };
                return Err(io::Error::new(
                    io::ErrorKind::WriteZero,
                    "WriteFile failed or short write during atomic write",
                ));
            }
            offset += written as usize;
        }

        if flush_to_disk && let Err(err) = unsafe { FlushFileBuffers(guard.0) } {
            drop(guard);
            let _ = unsafe { DeleteFileW(PCWSTR(wide.as_ptr())) };
            return Err(io::Error::from_raw_os_error(err.code().0));
        }

        Ok(())
    }

    pub fn delete_file_best_effort(path: &Path) {
        let wide = to_wide_null(path.as_os_str());
        // SAFETY: wide 为有效 UTF-16 路径。
        unsafe {
            let _ = DeleteFileW(PCWSTR(wide.as_ptr()));
        }
    }

    pub fn try_move_replace(
        temp_path: &Path,
        target_path: &Path,
        flush_to_disk: bool,
    ) -> Result<(), (io::Error, bool)> {
        let src_w = to_wide_null(temp_path.as_os_str());
        let dst_w = to_wide_null(target_path.as_os_str());
        let flags = if flush_to_disk {
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH
        } else {
            MOVEFILE_REPLACE_EXISTING
        };
        // SAFETY: src_w / dst_w 均为有效 UTF-16 路径。
        match unsafe { MoveFileExW(PCWSTR(src_w.as_ptr()), PCWSTR(dst_w.as_ptr()), flags) } {
            Ok(()) => Ok(()),
            Err(err) => {
                let win32_code = (err.code().0 as u32) & 0xFFFF;
                let retryable =
                    win32_code == ERROR_SHARING_VIOLATION.0 || win32_code == ERROR_ACCESS_DENIED.0;
                Err((io::Error::from_raw_os_error(err.code().0), retryable))
            }
        }
    }

    /// 检测给定目标文件的硬链接数量是否 `> 1`（目标已存在时拒绝向多硬链接文件落盘）。
    pub fn target_has_multiple_hard_links(target_path: &Path) -> bool {
        let wide = to_wide_null(target_path.as_os_str());
        let Ok(raw) = (unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                FILE_READ_ATTRIBUTES.0,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                None,
            )
        }) else {
            return false;
        };
        let guard = OwnedHandle(raw);
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        if unsafe { GetFileInformationByHandle(guard.0, &mut info) }.is_err() {
            return true;
        }
        info.nNumberOfLinks > 1
    }

    pub fn probe_drive_is_rotational(drive_upper: u8) -> bool {
        let vol_str = format!(r"\\.\{}:", drive_upper as char);
        let wide = to_wide_null(OsStr::new(&vol_str));
        // SAFETY: 0 权限打开逻辑卷句柄仅查询存储设备属性，无需管理员权限。
        let Ok(raw) = (unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }) else {
            return false;
        };
        let guard = OwnedHandle(raw);

        let seek_query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceSeekPenaltyProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut seek_desc = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
        let mut bytes_ret: u32 = 0;
        let seek_ok = unsafe {
            DeviceIoControl(
                guard.0,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some((&seek_query as *const STORAGE_PROPERTY_QUERY).cast()),
                std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                Some((&mut seek_desc as *mut DEVICE_SEEK_PENALTY_DESCRIPTOR).cast()),
                std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
                Some(&mut bytes_ret),
                None,
            )
        }
        .is_ok();
        if seek_ok && (bytes_ret as usize) >= std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>()
        {
            return seek_desc.IncursSeekPenalty != 0;
        }

        // 部分老式 SATA/RAID 控制器不支持 SeekPenalty，回退检测 TRIM 支持
        let trim_query = STORAGE_PROPERTY_QUERY {
            PropertyId: StorageDeviceTrimProperty,
            QueryType: PropertyStandardQuery,
            AdditionalParameters: [0],
        };
        let mut trim_desc = DEVICE_TRIM_DESCRIPTOR::default();
        bytes_ret = 0;
        let trim_ok = unsafe {
            DeviceIoControl(
                guard.0,
                IOCTL_STORAGE_QUERY_PROPERTY,
                Some((&trim_query as *const STORAGE_PROPERTY_QUERY).cast()),
                std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                Some((&mut trim_desc as *mut DEVICE_TRIM_DESCRIPTOR).cast()),
                std::mem::size_of::<DEVICE_TRIM_DESCRIPTOR>() as u32,
                Some(&mut bytes_ret),
                None,
            )
        }
        .is_ok();
        if trim_ok && (bytes_ret as usize) >= std::mem::size_of::<DEVICE_TRIM_DESCRIPTOR>() {
            return trim_desc.TrimEnabled == 0;
        }
        false
    }
}

/// 检查目标路径及其卷根以下所有祖先目录是否包含 Junction / Symlink / MountPoint 重解析点
/// 或不安全的非磁盘内核句柄。
pub fn path_contains_reparse_point(target_path: &Path) -> bool {
    let raw = target_path.to_string_lossy();
    if raw.is_empty() {
        return true;
    }
    let norm = normalize_win_separators(&raw);
    let root_len = compute_safe_root_prefix_len(&norm);

    #[cfg(windows)]
    {
        let mut pos = root_len;
        while pos < norm.len() {
            let Some(rel_sep) = norm[pos..].find('\\') else {
                break;
            };
            let next_sep = pos + rel_sep;
            if next_sep > pos {
                let ancestor = Path::new(&norm[..next_sep]);
                if win_impl::is_existing_path_reparse_point(ancestor, true) {
                    return true;
                }
            }
            pos = next_sep + 1;
        }

        let mut trimmed = norm.as_str();
        while trimmed.len() > root_len && trimmed.ends_with('\\') {
            trimmed = &trimmed[..trimmed.len() - 1];
        }
        trimmed.len() > root_len
            && win_impl::is_existing_path_reparse_point(Path::new(trimmed), true)
    }

    #[cfg(not(windows))]
    {
        let _ = root_len;
        target_path
            .symlink_metadata()
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false)
    }
}

/// 逐级安全创建目录树，并用 `FILE_FLAG_OPEN_REPARSE_POINT` 核验每一级组件，杜绝穿越 Junction/Symlink。
pub fn ensure_directory_safe_no_reparse(dir_path: &Path) -> io::Result<()> {
    let raw = dir_path.to_string_lossy();
    if raw.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "directory path is empty",
        ));
    }
    let mut norm = normalize_win_separators(&raw);
    let root_len = compute_safe_root_prefix_len(&norm);
    while norm.len() > root_len && norm.ends_with('\\') {
        norm.pop();
    }
    if norm.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "normalized directory path is empty",
        ));
    }
    if norm.len() <= root_len {
        return Ok(());
    }

    #[cfg(windows)]
    {
        let mut pos = root_len;
        while pos <= norm.len() {
            let next_sep = norm[pos..].find('\\').map(|rel| pos + rel);
            let end_pos = next_sep.unwrap_or(norm.len());
            if end_pos > pos {
                let component = Path::new(&norm[..end_pos]);
                win_impl::create_and_verify_dir_component(component)?;
            }
            match next_sep {
                Some(sep) => pos = sep + 1,
                None => break,
            }
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        std::fs::create_dir_all(dir_path)
    }
}

/// 原子写入二进制文件（抗重解析点 + `FILE_TYPE_DISK` + 防硬链接 + `FlushFileBuffers` +
/// `MoveFileExW(REPLACE_EXISTING | WRITE_THROUGH)` + `{10, 20, 35}ms` 退避重试）。
pub fn atomic_write_bytes(target_path: &Path, content: &[u8], flush_to_disk: bool) -> io::Result<()> {
    let raw = target_path.to_string_lossy();
    if raw.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "target path is empty",
        ));
    }
    if path_contains_reparse_point(target_path) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "target path or ancestor contains reparse point",
        ));
    }

    #[cfg(windows)]
    {
        if win_impl::is_existing_path_reparse_point(target_path, false) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "target path is a directory, reparse point, or unsafe object",
            ));
        }
        if win_impl::target_has_multiple_hard_links(target_path) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "target path has multiple hard links",
            ));
        }
    }

    let norm_target = normalize_win_separators(&raw);
    if let Some(last_sep) = norm_target.rfind('\\') {
        let root_len = compute_safe_root_prefix_len(&norm_target);
        let parent_end = last_sep.max(root_len);
        if parent_end > root_len {
            let parent_dir = Path::new(&norm_target[..parent_end]);
            ensure_directory_safe_no_reparse(parent_dir)?;
        }
    }

    let pid = std::process::id();
    #[cfg(windows)]
    let tid = win_impl::current_tid();
    #[cfg(not(windows))]
    let tid = 0u32;
    let seq = TEMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);

    let mut temp_os = target_path.as_os_str().to_os_string();
    temp_os.push(format!(".{pid}.{tid}.{seq}.tmp"));
    let temp_path = PathBuf::from(temp_os);

    #[cfg(windows)]
    {
        if win_impl::is_existing_path_reparse_point(&temp_path, false) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "temp file path is an existing reparse point or unsafe object",
            ));
        }

        win_impl::write_verified_temp_file(
            &temp_path,
            content,
            flush_to_disk,
            ATOMIC_WRITE_MAX_CHUNK_BYTES,
        )?;

        // 原子替换前二次核验目标与祖先链，压缩 TOCTOU 窗口
        if path_contains_reparse_point(target_path)
            || win_impl::is_existing_path_reparse_point(target_path, false)
            || win_impl::target_has_multiple_hard_links(target_path)
        {
            win_impl::delete_file_best_effort(&temp_path);
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "target failed pre-rename reparse/hardlink re-verification",
            ));
        }

        let mut last_err = None;
        for backoff_ms in ATOMIC_RENAME_RETRY_BACKOFF_MS
            .iter()
            .copied()
            .map(Some)
            .chain(std::iter::once(None))
        {
            match win_impl::try_move_replace(&temp_path, target_path, flush_to_disk) {
                Ok(()) => return Ok(()),
                Err((err, retryable)) => {
                    last_err = Some(err);
                    if !retryable {
                        break;
                    }
                    if let Some(ms) = backoff_ms {
                        thread::sleep(Duration::from_millis(ms));
                    }
                }
            }
        }
        win_impl::delete_file_best_effort(&temp_path);
        Err(last_err.unwrap_or_else(|| io::Error::other("MoveFileExW failed")))
    }

    #[cfg(not(windows))]
    {
        use std::io::Write;
        let mut f = std::fs::File::create(&temp_path)?;
        f.write_all(content)?;
        if flush_to_disk {
            f.sync_all()?;
        }
        drop(f);
        std::fs::rename(&temp_path, target_path)
    }
}

/// 原子写入 UTF-8 文本文件（默认强制硬件刷盘 `FlushFileBuffers` + `WRITE_THROUGH`）。
pub fn atomic_write_str(target_path: &Path, content: &str) -> io::Result<()> {
    atomic_write_bytes(target_path, content.as_bytes(), true)
}

/// 探测指定路径所在卷是否为机械旋转磁盘 (HDD)，带 26 盘符无锁原子缓存（0 管理员权限）。
pub fn is_path_on_rotational_disk(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    let bytes = stripped.as_bytes();
    let drive_upper = if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        bytes[0].to_ascii_uppercase()
    } else {
        return false;
    };

    static ROTATIONAL_CACHE: [AtomicI8; 26] = [const { AtomicI8::new(0) }; 26];
    let idx = usize::from(drive_upper - b'A');
    let cached = ROTATIONAL_CACHE[idx].load(Ordering::Acquire);
    if cached != 0 {
        return cached == 2;
    }

    #[cfg(windows)]
    let is_rotational = win_impl::probe_drive_is_rotational(drive_upper);
    #[cfg(not(windows))]
    let is_rotational = false;

    ROTATIONAL_CACHE[idx].store(if is_rotational { 2 } else { 1 }, Ordering::Release);
    is_rotational
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    fn unique_test_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "t3k_fs_atomic_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn atomic_write_creates_and_replaces_file_cleanly() {
        let dir = unique_test_dir("basic");
        let target = dir.join("nested").join("config.json");

        atomic_write_str(&target, r#"{"v":1}"#).expect("first atomic write should succeed");
        assert_eq!(fs::read_to_string(&target).unwrap(), r#"{"v":1}"#);

        atomic_write_str(&target, r#"{"v":2}"#).expect("second atomic replace should succeed");
        assert_eq!(fs::read_to_string(&target).unwrap(), r#"{"v":2}"#);

        // 确认无残留 .tmp 文件
        let tmp_count = fs::read_dir(target.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .count();
        assert_eq!(tmp_count, 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_blocks_hardlink_target_and_directory_target() {
        let dir = unique_test_dir("hardlink");
        let original = dir.join("original.txt");
        let linked = dir.join("linked.txt");
        fs::write(&original, b"seed").unwrap();
        fs::hard_link(&original, &linked).expect("create hard link on NTFS");

        // 多硬链接目标必须被拒绝写入，防止特权/常规写入篡改链接源
        let res = atomic_write_str(&linked, "tampered");
        assert!(res.is_err(), "hardlink target must be blocked");
        assert_eq!(fs::read_to_string(&original).unwrap(), "seed");

        // 目标本身为目录也必须被拒绝
        let subdir = dir.join("as_dir");
        fs::create_dir_all(&subdir).unwrap();
        assert!(atomic_write_str(&subdir, "nope").is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn junction_reparse_point_in_ancestor_is_detected_and_blocked() {
        let dir = unique_test_dir("junction");
        let real_target = dir.join("real_target");
        let junction_dir = dir.join("junction_link");
        fs::create_dir_all(&real_target).unwrap();

        // 使用内置 cmd mklink /J 无需管理员权限即可在 NTFS 创建目录联接点
        let status = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junction_dir.to_string_lossy(),
                &real_target.to_string_lossy(),
            ])
            .output();

        if let Ok(out) = status
            && out.status.success()
        {
            let file_via_junction = junction_dir.join("escape.json");
            assert!(
                path_contains_reparse_point(&file_via_junction),
                "junction ancestor must be flagged as reparse point"
            );
            assert!(
                atomic_write_str(&file_via_junction, r#"{"evil":true}"#).is_err(),
                "atomic write through junction must fail closed"
            );
            assert!(!real_target.join("escape.json").exists());
        }

        let _ = fs::remove_dir_all(&dir);
    }
}
