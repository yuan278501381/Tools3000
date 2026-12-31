//! Win32 公共薄封装与跨架构基础工具（x64 & ARM64 安全，零 Emoji）。

use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_OFFLINE,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN,
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFileAttributesW, INVALID_FILE_ATTRIBUTES, MOVEFILE_REPLACE_EXISTING,
    MOVEFILE_WRITE_THROUGH, MoveFileExW, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, DEVICE_TRIM_DESCRIPTOR, IOCTL_STORAGE_GET_DEVICE_NUMBER,
    IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_DEVICE_NUMBER,
    STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty, StorageDeviceTrimProperty,
};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::SystemInformation::{GetSystemWindowsDirectoryW, GetTickCount64};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::{PCWSTR, PWSTR};

/// Windows FILETIME 与 Unix Epoch (1970-01-01) 之间的 100ns 偏移量。
pub const WINDOWS_TO_UNIX_EPOCH_TICKS: u64 = 116_444_736_000_000_000;
/// 1 秒对应的 Windows FILETIME tick 数（100ns 为单位）。
pub const FILETIME_TICKS_PER_SEC: u64 = 10_000_000;
/// 1 天对应的 Windows FILETIME tick 数。
pub const ONE_DAY_FILETIME: u64 = 864_000_000_000;

/// 云占位按需文件属性掩码（OneDrive / iCloud / 企业网盘，严禁触发云端回源水合）。
pub const CLOUD_PLACEHOLDER_ATTR_MASK: u32 =
    FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;

/// RAII 托管 Win32 `HANDLE`（确保零句柄泄漏，安全支持跨线程转移）。
#[derive(Debug)]
pub struct OwnedHandle(pub HANDLE);

// SAFETY: Win32 内核对象句柄（文件、管道、事件、互斥锁、作业对象、令牌）均为进程级整数标识，可安全跨线程传递。
unsafe impl Send for OwnedHandle {}
unsafe impl Sync for OwnedHandle {}

impl OwnedHandle {
    pub fn new(handle: HANDLE) -> Option<Self> {
        if handle.is_invalid() || handle.0.is_null() {
            None
        } else {
            Some(Self(handle))
        }
    }

    pub fn raw(&self) -> HANDLE {
        self.0
    }

    pub fn is_valid(&self) -> bool {
        !self.0.is_invalid() && !self.0.0.is_null()
    }

    /// 交出裸句柄所有权且不再关闭。
    pub fn into_raw(mut self) -> HANDLE {
        let h = self.0;
        self.0 = HANDLE::default();
        h
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0.0.is_null() {
            // SAFETY: OwnedHandle 独占该句柄所有权，仅在析构时关闭一次。
            unsafe {
                let _ = CloseHandle(self.0);
            }
            self.0 = HANDLE::default();
        }
    }
}

/// RAII 托管 `LocalAlloc` 分配的宽字符串缓冲。
pub struct OwnedLocalPwstr(pub PWSTR);

impl Drop for OwnedLocalPwstr {
    fn drop(&mut self) {
        if !self.0.0.is_null() {
            // SAFETY: 仅托管 Win32 LocalAlloc 族 API（如 ConvertSidToStringSidW）返回的指针。
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0.0.cast())));
            }
            self.0 = PWSTR::null();
        }
    }
}

/// RAII 托管 `LocalAlloc` 分配的安全描述符指针。
pub struct OwnedLocalMem(pub *mut core::ffi::c_void);

impl Drop for OwnedLocalMem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 仅托管 ConvertStringSecurityDescriptorToSecurityDescriptorW 等分配的缓冲。
            unsafe {
                let _ = LocalFree(Some(HLOCAL(self.0)));
            }
            self.0 = core::ptr::null_mut();
        }
    }
}

/// 将 UTF-8 字符串编码为以 NUL 结尾的 UTF-16 切片。
pub fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// 将 `Path` 编码为以 NUL 结尾的 UTF-16 切片。
pub fn path_to_wide_null(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
}

/// 将 UTF-16 字符串（不含 NUL）转为 `String`（容错替换孤立代理对）。
pub fn utf16_to_string(slice: &[u16]) -> String {
    let end = slice.iter().position(|&u| u == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..end])
}

/// 单调毫秒时钟（等价于 `GetTickCount64`）。
#[inline]
pub fn monotonic_tick_ms() -> u64 {
    // SAFETY: GetTickCount64 为无副作用线程安全查询。
    unsafe { GetTickCount64() }
}

/// 当前 UTC 毫秒时间戳（Unix Epoch）。
pub fn current_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 当前系统 UTC `FILETIME`（100ns ticks since 1601-01-01）。
pub fn current_filetime() -> u64 {
    let secs_ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let ticks = secs_ns
        .as_secs()
        .saturating_mul(FILETIME_TICKS_PER_SEC)
        .saturating_add((secs_ns.subsec_nanos() / 100) as u64);
    ticks.saturating_add(WINDOWS_TO_UNIX_EPOCH_TICKS)
}

/// `FILETIME` 结构转 64 位整数。
#[inline]
pub const fn filetime_to_u64(ft: FILETIME) -> u64 {
    ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64)
}

/// Windows FILETIME 转 32 位 Unix 秒（与 C++ `FileIndexStore::fileTimeToUnixSec` 100% 一致）。
#[inline]
pub const fn filetime_to_unix_sec(ft: u64) -> u32 {
    if ft <= WINDOWS_TO_UNIX_EPOCH_TICKS {
        return 0;
    }
    let secs = (ft - WINDOWS_TO_UNIX_EPOCH_TICKS) / FILETIME_TICKS_PER_SEC;
    if secs > u32::MAX as u64 {
        u32::MAX
    } else {
        secs as u32
    }
}

/// 32 位 Unix 秒转 Windows FILETIME（与 C++ `FileIndexStore::unixSecToFileTime` 100% 一致）。
#[inline]
pub const fn unix_sec_to_filetime(sec: u32) -> u64 {
    if sec == 0 {
        return 0;
    }
    (sec as u64) * FILETIME_TICKS_PER_SEC + WINDOWS_TO_UNIX_EPOCH_TICKS
}

/// 判断 Win32 文件属性是否包含云占位按需召回标志。
#[inline]
pub const fn is_cloud_placeholder_attrs(attrs: u32) -> bool {
    (attrs & CLOUD_PLACEHOLDER_ATTR_MASK) != 0
}

/// 检查路径链路是否包含重解析点（防符号链接 / 目录联接穿越攻击）。
pub fn path_contains_reparse_point(path: &Path) -> bool {
    let mut current = PathBuf::new();
    for comp in path.components() {
        current.push(comp.as_os_str());
        let s = current.to_string_lossy();
        // 跳过盘符根本身（如 C:\）
        if s.len() <= 3 && s.ends_with('\\') {
            continue;
        }
        let wide = path_to_wide_null(&current);
        // SAFETY: wide 为以 NUL 结尾的合法 UTF-16 路径。
        let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
        if attrs == INVALID_FILE_ATTRIBUTES {
            continue;
        }
        if (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) != 0 {
            return true;
        }
    }
    false
}

/// 安全确保目录存在且链路无重解析点。
pub fn ensure_directory_safe_no_reparse(dir: &Path) -> bool {
    if dir.as_os_str().is_empty() {
        return false;
    }
    if path_contains_reparse_point(dir) {
        return false;
    }
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let wide = path_to_wide_null(dir);
    // SAFETY: wide 以 NUL 结尾。
    let attrs = unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) };
    attrs != INVALID_FILE_ATTRIBUTES
        && (attrs & FILE_ATTRIBUTE_DIRECTORY.0) != 0
        && (attrs & FILE_ATTRIBUTE_REPARSE_POINT.0) == 0
}

/// 查询当前进程 WorkingSet 与 PrivateBytes（兼容 x64 与 ARM64）。
pub fn query_self_memory_usage() -> (u64, u64) {
    let mut pmc = PROCESS_MEMORY_COUNTERS_EX {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: pmc 已设置精确结构体大小，K32GetProcessMemoryInfo 仅写入该缓冲。
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            (&mut pmc as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        )
    };
    if ok.as_bool() {
        (pmc.WorkingSetSize as u64, pmc.PrivateUsage as u64)
    } else {
        (0, 0)
    }
}

/// 将单个字符折叠为小写（路径分隔符 `/` 统一归一化为 `\`）。
#[inline]
pub fn fold_path_char_lower(ch: char) -> char {
    if ch == '/' {
        '\\'
    } else if ch.is_ascii_uppercase() {
        ch.to_ascii_lowercase()
    } else if ch.is_ascii() {
        ch
    } else {
        ch.to_lowercase().next().unwrap_or(ch)
    }
}

/// 将路径归一化为用于去重/映射键的小写反斜杠字符串。
pub fn normalize_path_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        out.push(fold_path_char_lower(ch));
    }
    out
}

/// 标准化用户 SID 字符串（去空白并转为大写，作为多用户分桶键）。
pub fn normalize_sid_key(sid: &str) -> String {
    sid.trim().to_ascii_uppercase()
}

static ATOMIC_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// 防重解析点 + 临时文件落盘 + `sync_all` + `MoveFileExW` 原子替换写出文件。
pub fn atomic_write_bytes_safe(path: &Path, data: &[u8]) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err("target path is empty".to_string());
    }
    if path_contains_reparse_point(path) {
        return Err("refusing atomic write through reparse point".to_string());
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && !ensure_directory_safe_no_reparse(parent)
    {
        return Err("failed to ensure safe parent directory".to_string());
    }

    let pid = std::process::id();
    let seq = ATOMIC_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let base_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("t3k_file");
    let tmp_path = path.with_file_name(format!("{base_name}.tmp.{pid}.{seq}"));

    let write_res = (|| -> std::io::Result<()> {
        let mut f = File::create(&tmp_path)?;
        f.write_all(data)?;
        f.flush()?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("write temp file failed: {e}"));
    }

    let wide_tmp = path_to_wide_null(&tmp_path);
    let wide_dst = path_to_wide_null(path);
    // SAFETY: wide_tmp / wide_dst 均为 NUL 终止 UTF-16 路径。
    let moved = unsafe {
        MoveFileExW(
            PCWSTR(wide_tmp.as_ptr()),
            PCWSTR(wide_dst.as_ptr()),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if let Err(e) = moved {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("atomic MoveFileExW failed: {e}"));
    }
    Ok(())
}

fn query_handle_seek_penalty(handle: HANDLE) -> Option<bool> {
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut desc = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut bytes_ret: u32 = 0;
    // SAFETY: query 与 desc 均指向有效栈内存且长度与类型精确匹配。
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&query as *const STORAGE_PROPERTY_QUERY).cast()),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some((&mut desc as *mut DEVICE_SEEK_PENALTY_DESCRIPTOR).cast()),
            std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32,
            Some(&mut bytes_ret),
            None,
        )
    }
    .is_ok();
    if ok && (bytes_ret as usize) >= std::mem::size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() {
        Some(desc.IncursSeekPenalty != 0)
    } else {
        None
    }
}

fn query_handle_trim_rotational_fallback(handle: HANDLE) -> Option<bool> {
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceTrimProperty,
        QueryType: PropertyStandardQuery,
        AdditionalParameters: [0],
    };
    let mut desc = DEVICE_TRIM_DESCRIPTOR::default();
    let mut bytes_ret: u32 = 0;
    // SAFETY: query 与 desc 均指向有效栈内存且长度与类型精确匹配。
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&query as *const STORAGE_PROPERTY_QUERY).cast()),
            std::mem::size_of::<STORAGE_PROPERTY_QUERY>() as u32,
            Some((&mut desc as *mut DEVICE_TRIM_DESCRIPTOR).cast()),
            std::mem::size_of::<DEVICE_TRIM_DESCRIPTOR>() as u32,
            Some(&mut bytes_ret),
            None,
        )
    }
    .is_ok();
    if ok && (bytes_ret as usize) >= std::mem::size_of::<DEVICE_TRIM_DESCRIPTOR>() {
        Some(desc.TrimEnabled == 0)
    } else {
        None
    }
}

/// 通过 `IOCTL_STORAGE_QUERY_PROPERTY` (`StorageDeviceSeekPenaltyProperty` + TRIM 兜底 + 物理盘兜底)
/// 探测卷或设备路径底层介质是否为机械旋转硬盘（0 权限查询，非管理员亦可用）。
pub fn detect_volume_rotational_disk(device_path: &str) -> bool {
    if device_path.is_empty() {
        return false;
    }
    let wide = to_wide_null(device_path);
    // SAFETY: wide 为 NUL 终止设备路径（如 `\\.\C:` 或 `\\?\Volume{...}`），0 访问权限仅查询元数据。
    let Ok(raw) = (unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }) else {
        return false;
    };
    let Some(vol_handle) = OwnedHandle::new(raw) else {
        return false;
    };

    if let Some(rot) = query_handle_seek_penalty(vol_handle.raw()) {
        return rot;
    }
    if let Some(rot) = query_handle_trim_rotational_fallback(vol_handle.raw()) {
        return rot;
    }

    // 二级物理盘兜底：查询卷所属物理盘号再向 `\\.\PhysicalDriveN` 询问寻道惩罚/TRIM
    let mut dev_num = STORAGE_DEVICE_NUMBER::default();
    let mut bytes_ret: u32 = 0;
    // SAFETY: dev_num 有效可写，长度精确匹配。
    let got_dev = unsafe {
        DeviceIoControl(
            vol_handle.raw(),
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            None,
            0,
            Some((&mut dev_num as *mut STORAGE_DEVICE_NUMBER).cast()),
            std::mem::size_of::<STORAGE_DEVICE_NUMBER>() as u32,
            Some(&mut bytes_ret),
            None,
        )
    }
    .is_ok();
    drop(vol_handle);

    if got_dev && (bytes_ret as usize) >= std::mem::size_of::<STORAGE_DEVICE_NUMBER>() {
        let phys_path = format!(r"\\.\PhysicalDrive{}", dev_num.DeviceNumber);
        let wide_phys = to_wide_null(&phys_path);
        // SAFETY: wide_phys 为 NUL 终止物理盘设备路径。
        if let Ok(phys_raw) = (unsafe {
            CreateFileW(
                PCWSTR(wide_phys.as_ptr()),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        }) && let Some(phys_handle) = OwnedHandle::new(phys_raw)
        {
            if let Some(rot) = query_handle_seek_penalty(phys_handle.raw()) {
                return rot;
            }
            if let Some(rot) = query_handle_trim_rotational_fallback(phys_handle.raw()) {
                return rot;
            }
        }
    }
    false
}

/// 探测指定盘符（如 `'C'`）是否位于机械旋转硬盘。
pub fn detect_drive_rotational_disk(drive_letter: char) -> bool {
    if !drive_letter.is_ascii_alphabetic() {
        return false;
    }
    let dev = format!(r"\\.\{}:", drive_letter.to_ascii_uppercase());
    detect_volume_rotational_disk(&dev)
}

/// 查询卷所属的物理磁盘编号（`STORAGE_DEVICE_NUMBER.DeviceNumber`，0 权限仅查询元数据）。
pub fn query_volume_physical_disk_number(
    device_path: &str,
    drive_letter: Option<char>,
) -> Option<u32> {
    let owned_dev;
    let target_dev = if !device_path.is_empty() {
        device_path
    } else {
        let d = drive_letter.filter(|c| c.is_ascii_alphabetic())?;
        owned_dev = format!(r"\\.\{}:", d.to_ascii_uppercase());
        owned_dev.as_str()
    };
    let wide = to_wide_null(target_dev);
    let raw = unsafe {
        CreateFileW(
            PCWSTR(wide.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAGS_AND_ATTRIBUTES(0),
            None,
        )
    }
    .ok()?;
    let vol_handle = OwnedHandle::new(raw)?;
    let mut dev_num = STORAGE_DEVICE_NUMBER::default();
    let mut bytes_ret: u32 = 0;
    let ok = unsafe {
        DeviceIoControl(
            vol_handle.raw(),
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            None,
            0,
            Some((&mut dev_num as *mut STORAGE_DEVICE_NUMBER).cast()),
            std::mem::size_of::<STORAGE_DEVICE_NUMBER>() as u32,
            Some(&mut bytes_ret),
            None,
        )
    }
    .is_ok();
    if ok && (bytes_ret as usize) >= std::mem::size_of::<STORAGE_DEVICE_NUMBER>() {
        Some(dev_num.DeviceNumber)
    } else {
        None
    }
}

/// 探测系统分页盘（Windows 系统盘）或数据库所在盘是否位于机械旋转硬盘。
pub fn detect_system_or_db_on_rotational_hdd(db_path: Option<&Path>) -> bool {
    let mut win_dir = [0u16; 260];
    // SAFETY: win_dir 为有效栈缓冲。
    let len = unsafe { GetSystemWindowsDirectoryW(Some(&mut win_dir)) } as usize;
    let sys_drive = if len >= 2 && win_dir[1] == b':' as u16 && win_dir[0] <= 0x7F {
        (win_dir[0] as u8 as char).to_ascii_uppercase()
    } else {
        'C'
    };

    let db_drive = db_path
        .and_then(|p| p.to_str())
        .and_then(|s| {
            let trimmed = s.strip_prefix(r"\\?\").unwrap_or(s);
            let b = trimmed.as_bytes();
            if b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' {
                Some((b[0] as char).to_ascii_uppercase())
            } else {
                None
            }
        })
        .unwrap_or(sys_drive);

    let sys_hdd = detect_drive_rotational_disk(sys_drive);
    if sys_hdd {
        return true;
    }
    if db_drive != sys_drive {
        detect_drive_rotational_disk(db_drive)
    } else {
        false
    }
}
