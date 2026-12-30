//! 双轮驱动全共享滚动日志文件槽与异步日志管线。
//!
//! 核心不变量（对齐原 C++ `WideUniversalRotatingFileSink` + `Logger`）：
//! 1. 活动文件恒定为 `{stem}.log`；历史归档格式 `{stem}_{YYYY-MM-DD}_{seq:03}.log[.gz]`；
//! 2. 双轮滚动：体积触发（超过 `max_file_size_bytes` 当日序号递增）+ 时钟触发（跨自然日归位 `001`）；
//! 3. 句柄治理：`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE` 全共享打开 +
//!    空闲超时（默认 10s）后台自动释放物理句柄（0 句柄锁死）+ 外部删除/移动自动重建自愈；
//! 4. 3 维物理配额清理：单文件上限 + 保留天数上限（默认 7 天，0 永久保留）+ 总容量上限（默认 50MB）；
//! 5. 纯 Rust `flate2`（`miniz_oxide`）后台异步 gzip 归档压缩；
//! 6. 8192 有界异步队列与优雅 `shutdown_flush()`，绝不阻塞热路径或泄漏未刷写日志。

use std::collections::VecDeque;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use flate2::Compression;
use flate2::write::GzEncoder;

use crate::constants::{
    DEFAULT_ASYNC_QUEUE_CAPACITY, DEFAULT_GZIP_COMPRESSION_LEVEL, DEFAULT_IDLE_HANDLE_TIMEOUT_MS,
    DEFAULT_LOG_FILE_STEM, DEFAULT_MAX_FILE_SIZE_BYTES, DEFAULT_MAX_TOTAL_SIZE_BYTES,
    DEFAULT_RETENTION_DAYS, GZIP_LOG_EXTENSION, GZIP_STREAM_CHUNK_BYTES, GZIP_TEMP_SUFFIX,
    LOG_EXTENSION, MIDNIGHT_GRACE_OFFSET_MS, MIN_MIDNIGHT_WAIT_MS,
};
use crate::level::{DEFAULT_LOG_LEVEL, LogLevel};
use crate::trace_id::LocalTimestamp;

/// 滚动文件槽物理配置。
#[derive(Debug, Clone)]
pub struct RotatingSinkConfig {
    pub log_dir: PathBuf,
    pub log_file_stem: String,
    pub max_file_size_bytes: u64,
    pub retention_days: u32,
    pub max_total_size_bytes: u64,
    pub idle_handle_timeout_ms: u64,
    pub enable_compression: bool,
    pub async_queue_capacity: usize,
    pub min_level: LogLevel,
}

impl RotatingSinkConfig {
    /// 构造带全套生产默认值的配置对象。
    pub fn new(log_dir: impl Into<PathBuf>) -> Self {
        Self {
            log_dir: log_dir.into(),
            log_file_stem: DEFAULT_LOG_FILE_STEM.to_string(),
            max_file_size_bytes: DEFAULT_MAX_FILE_SIZE_BYTES,
            retention_days: DEFAULT_RETENTION_DAYS,
            max_total_size_bytes: DEFAULT_MAX_TOTAL_SIZE_BYTES,
            idle_handle_timeout_ms: DEFAULT_IDLE_HANDLE_TIMEOUT_MS,
            enable_compression: true,
            async_queue_capacity: DEFAULT_ASYNC_QUEUE_CAPACITY,
            min_level: DEFAULT_LOG_LEVEL,
        }
    }

    fn normalized(mut self) -> Self {
        if self.log_file_stem.trim().is_empty() {
            self.log_file_stem = DEFAULT_LOG_FILE_STEM.to_string();
        }
        if self.max_file_size_bytes == 0 {
            self.max_file_size_bytes = DEFAULT_MAX_FILE_SIZE_BYTES;
        }
        if self.async_queue_capacity == 0 {
            self.async_queue_capacity = DEFAULT_ASYNC_QUEUE_CAPACITY;
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ArchiveFileInfo {
    full_path: PathBuf,
    date_str: String,
    year: i32,
    month: u32,
    day: u32,
    seq: u32,
    is_gz: bool,
    file_size: u64,
}

/// 解析归档文件名：`{stem}_{YYYY-MM-DD}_{seq:03}.log[.gz]`。
fn parse_archive_file_name(path: &Path, stem: &str) -> Option<ArchiveFileInfo> {
    let name = path.file_name()?.to_str()?;
    let prefix = format!("{stem}_");
    let rest_ext = name.strip_prefix(&prefix)?;

    let (without_ext, is_gz) = if let Some(s) = rest_ext.strip_suffix(GZIP_LOG_EXTENSION) {
        (s, true)
    } else {
        let s = rest_ext.strip_suffix(LOG_EXTENSION)?;
        (s, false)
    };

    // 格式要求: YYYY-MM-DD_NNN (至少 12 字节)
    if without_ext.len() < 12 {
        return None;
    }
    let bytes = without_ext.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' || bytes[10] != b'_' {
        return None;
    }
    let year: i32 = without_ext[0..4].parse().ok()?;
    let month: u32 = without_ext[5..7].parse().ok()?;
    let day: u32 = without_ext[8..10].parse().ok()?;
    if !(2000..=2100).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let seq: u32 = without_ext[11..].parse().ok()?;
    let file_size = fs::metadata(path).map(|m| m.len()).unwrap_or(0);

    Some(ArchiveFileInfo {
        full_path: path.to_path_buf(),
        date_str: without_ext[0..10].to_string(),
        year,
        month,
        day,
        seq,
        is_gz,
        file_size,
    })
}

/// 将格里高利日期转为自 1970-01-01 起的整数天数（Howard Hinnant 算法，零外部依赖）。
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

fn calculate_days_diff(
    today_y: i32,
    today_m: u32,
    today_d: u32,
    arc_y: i32,
    arc_m: u32,
    arc_d: u32,
) -> i64 {
    days_from_civil(today_y, today_m, today_d) - days_from_civil(arc_y, arc_m, arc_d)
}

fn parse_day_ymd(day_str: &str) -> Option<(i32, u32, u32)> {
    if day_str.len() < 10 {
        return None;
    }
    let b = day_str.as_bytes();
    if b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y: i32 = day_str[0..4].parse().ok()?;
    let m: u32 = day_str[5..7].parse().ok()?;
    let d: u32 = day_str[8..10].parse().ok()?;
    Some((y, m, d))
}

/// 纯 Rust `flate2`（`miniz_oxide`）流式 gzip 压缩，先写临时文件再原子替换目标 `.log.gz`。
fn compress_file_gzip(src_path: &Path, dest_gz_path: &Path) -> io::Result<()> {
    let mut src = File::open(src_path)?;
    let mut temp_os = dest_gz_path.as_os_str().to_os_string();
    temp_os.push(GZIP_TEMP_SUFFIX);
    let temp_path = PathBuf::from(temp_os);

    let write_result = (|| -> io::Result<()> {
        let out_file = File::create(&temp_path)?;
        let mut encoder =
            GzEncoder::new(out_file, Compression::new(DEFAULT_GZIP_COMPRESSION_LEVEL));
        let mut buf = vec![0u8; GZIP_STREAM_CHUNK_BYTES];
        loop {
            let n = src.read(&mut buf)?;
            if n == 0 {
                break;
            }
            encoder.write_all(&buf[..n])?;
        }
        let mut out_file = encoder.finish()?;
        out_file.flush()?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&temp_path);
        return Err(err);
    }

    if let Err(err) = move_file_replace_write_through(&temp_path, dest_gz_path) {
        let _ = fs::remove_file(&temp_path);
        return Err(err);
    }
    Ok(())
}

#[cfg(windows)]
mod win_io {
    use std::ffi::OsStr;
    use std::io;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, INVALID_HANDLE_VALUE};
    use windows::Win32::Storage::FileSystem::{
        CREATE_ALWAYS, CopyFileW, CreateFileW, FILE_APPEND_DATA, FILE_ATTRIBUTE_NORMAL,
        FILE_GENERIC_WRITE, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
        FILE_SHARE_WRITE, FileTimeToLocalFileTime, FlushFileBuffers, GetFileAttributesW,
        GetFileSizeEx, GetFileTime, INVALID_FILE_ATTRIBUTES, MOVEFILE_REPLACE_EXISTING,
        MOVEFILE_WRITE_THROUGH, MoveFileExW, OPEN_ALWAYS, SYNCHRONIZE, TRUNCATE_EXISTING,
        WriteFile,
    };
    use windows::Win32::System::Time::FileTimeToSystemTime;
    use windows::Win32::Foundation::SYSTEMTIME;
    use windows::core::PCWSTR;

    pub fn to_wide_null(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub struct SharedWinFile {
        handle: HANDLE,
    }

    // SAFETY: Win32 文件句柄由外层 `Mutex<SinkIoState>` 严格串行访问，可安全跨线程转移所有权。
    unsafe impl Send for SharedWinFile {}

    impl SharedWinFile {
        pub fn open_shared(path: &Path, truncate: bool) -> io::Result<(Self, u64)> {
            let wide = to_wide_null(path.as_os_str());
            let desired_access = if truncate {
                FILE_GENERIC_WRITE.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0
            } else {
                FILE_APPEND_DATA.0 | FILE_READ_ATTRIBUTES.0 | SYNCHRONIZE.0
            };
            let disposition = if truncate { CREATE_ALWAYS } else { OPEN_ALWAYS };
            let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

            // SAFETY: wide 为以 NUL 结尾的有效 UTF-16 路径缓冲，返回句柄立即受 SharedWinFile 托管。
            let handle = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    desired_access,
                    share,
                    None,
                    disposition,
                    FILE_ATTRIBUTE_NORMAL,
                    None,
                )
            }
            .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;

            if handle.is_invalid() || handle == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }

            let mut size: i64 = 0;
            // SAFETY: handle 为刚打开的有效文件句柄。
            let size_ok = unsafe { GetFileSizeEx(handle, &mut size) }.is_ok();
            let file_size = if size_ok && size > 0 { size as u64 } else { 0 };
            Ok((Self { handle }, file_size))
        }

        pub fn write_all_bytes(&mut self, data: &[u8]) -> io::Result<u64> {
            let mut offset = 0usize;
            while offset < data.len() {
                let end = (offset + u32::MAX as usize).min(data.len());
                let slice = &data[offset..end];
                let mut written: u32 = 0;
                // SAFETY: handle 有效且 slice 在调用期间有效。
                unsafe {
                    WriteFile(self.handle, Some(slice), Some(&mut written), None)
                        .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;
                }
                if written == 0 {
                    return Err(io::Error::new(
                        io::ErrorKind::WriteZero,
                        "WriteFile wrote 0 bytes",
                    ));
                }
                offset += written as usize;
            }
            Ok(offset as u64)
        }

        pub fn flush_buffers(&mut self) -> io::Result<()> {
            // SAFETY: handle 为本对象独占打开的有效内核句柄。
            unsafe { FlushFileBuffers(self.handle) }
                .map_err(|e| io::Error::from_raw_os_error(e.code().0))
        }

        pub fn last_write_local_day(&self) -> Option<String> {
            let mut ft_write = FILETIME::default();
            // SAFETY: handle 有效。
            unsafe { GetFileTime(self.handle, None, None, Some(&mut ft_write)) }.ok()?;
            let mut local_ft = FILETIME::default();
            let mut st = SYSTEMTIME::default();
            unsafe {
                FileTimeToLocalFileTime(&ft_write, &mut local_ft).ok()?;
                FileTimeToSystemTime(&local_ft, &mut st).ok()?;
            }
            Some(format!("{:04}-{:02}-{:02}", st.wYear, st.wMonth, st.wDay))
        }
    }

    impl Drop for SharedWinFile {
        fn drop(&mut self) {
            if !self.handle.is_invalid() && self.handle != INVALID_HANDLE_VALUE {
                // SAFETY: SharedWinFile 独占句柄所有权，析构时关闭一次。
                unsafe {
                    let _ = CloseHandle(self.handle);
                }
                self.handle = INVALID_HANDLE_VALUE;
            }
        }
    }

    pub fn path_exists_fast(path: &Path) -> bool {
        let wide = to_wide_null(path.as_os_str());
        // SAFETY: wide 为以 NUL 结尾的有效 UTF-16 字符串。
        unsafe { GetFileAttributesW(PCWSTR(wide.as_ptr())) != INVALID_FILE_ATTRIBUTES }
    }

    pub fn move_replace_write_through(src: &Path, dst: &Path) -> io::Result<()> {
        let src_w = to_wide_null(src.as_os_str());
        let dst_w = to_wide_null(dst.as_os_str());
        // SAFETY: src_w / dst_w 均为以 NUL 结尾的有效 UTF-16 路径。
        unsafe {
            MoveFileExW(
                PCWSTR(src_w.as_ptr()),
                PCWSTR(dst_w.as_ptr()),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
            )
        }
        .map_err(|e| io::Error::from_raw_os_error(e.code().0))
    }

    pub fn copy_and_truncate_fallback(src: &Path, dst: &Path) -> io::Result<()> {
        let src_w = to_wide_null(src.as_os_str());
        let dst_w = to_wide_null(dst.as_os_str());
        // SAFETY: src_w / dst_w 均为有效 UTF-16 路径。
        unsafe { CopyFileW(PCWSTR(src_w.as_ptr()), PCWSTR(dst_w.as_ptr()), false) }
            .map_err(|e| io::Error::from_raw_os_error(e.code().0))?;

        let share = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        if let Ok(h) = unsafe {
            CreateFileW(
                PCWSTR(src_w.as_ptr()),
                FILE_GENERIC_WRITE.0,
                share,
                None,
                TRUNCATE_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                None,
            )
        } && !h.is_invalid()
        {
            unsafe {
                let _ = CloseHandle(h);
            }
        }
        Ok(())
    }
}

#[cfg(windows)]
fn move_file_replace_write_through(src: &Path, dst: &Path) -> io::Result<()> {
    win_io::move_replace_write_through(src, dst)
}

#[cfg(not(windows))]
fn move_file_replace_write_through(src: &Path, dst: &Path) -> io::Result<()> {
    fs::rename(src, dst)
}

struct SinkIoState {
    #[cfg(windows)]
    file: Option<win_io::SharedWinFile>,
    #[cfg(not(windows))]
    file: Option<File>,
    current_file_size: u64,
    dirty_since_flush: bool,
    urgent_flush_pending: bool,
    active_file_day: String,
    simulated_day: Option<String>,
    last_write_instant: Instant,
}

struct WorkerSignalState {
    stop: bool,
    compression_queue: Vec<PathBuf>,
    janitor_pending: bool,
    wakeup_pending: bool,
}

struct RotatingSinkInner {
    log_dir: PathBuf,
    log_file_stem: String,
    active_path: PathBuf,
    max_file_size_bytes: AtomicU64,
    retention_days: AtomicU32,
    max_total_size_bytes: AtomicU64,
    idle_handle_timeout_ms: AtomicU64,
    enable_compression: AtomicBool,
    file_handle_open: AtomicBool,
    io_state: Mutex<SinkIoState>,
    worker_state: Mutex<WorkerSignalState>,
    worker_cv: Condvar,
    compression_lock: Mutex<()>,
}

impl RotatingSinkInner {
    fn current_day_string_locked(io: &SinkIoState) -> String {
        if let Some(ref sim) = io.simulated_day {
            return sim.clone();
        }
        LocalTimestamp::now_local().format_day()
    }

    fn open_handle_locked(&self, io: &mut SinkIoState, truncate: bool) {
        let _ = fs::create_dir_all(&self.log_dir);
        #[cfg(windows)]
        let opened = win_io::SharedWinFile::open_shared(&self.active_path, truncate);
        #[cfg(not(windows))]
        let opened = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(!truncate)
            .truncate(truncate)
            .open(&self.active_path)
            .map(|f| {
                let sz = f.metadata().map(|m| m.len()).unwrap_or(0);
                (f, sz)
            });

        match opened {
            Ok((handle, size)) => {
                io.file = Some(handle);
                io.current_file_size = size;
                io.last_write_instant = Instant::now();
                let was_open = self.file_handle_open.swap(true, Ordering::AcqRel);
                if !was_open {
                    self.notify_worker_wakeup();
                }
            }
            Err(_) => {
                io.file = None;
                io.current_file_size = 0;
                self.file_handle_open.store(false, Ordering::Release);
            }
        }
    }

    fn close_handle_locked(&self, io: &mut SinkIoState, force_flush: bool) {
        if let Some(mut handle) = io.file.take() {
            if force_flush || io.urgent_flush_pending {
                #[cfg(windows)]
                let _ = handle.flush_buffers();
                #[cfg(not(windows))]
                let _ = handle.flush();
                io.urgent_flush_pending = false;
            }
            io.dirty_since_flush = false;
            drop(handle);
            self.file_handle_open.store(false, Ordering::Release);
        }
    }

    fn next_sequence_for_date(&self, date_str: &str) -> u32 {
        let mut max_seq = 0u32;
        if let Ok(entries) = fs::read_dir(&self.log_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file()
                    && let Some(info) = parse_archive_file_name(&path, &self.log_file_stem)
                    && info.date_str == date_str
                {
                    max_seq = max_seq.max(info.seq);
                }
            }
        }
        max_seq.saturating_add(1)
    }

    fn rotate_locked(&self, io: &mut SinkIoState) {
        self.close_handle_locked(io, true);

        if self.active_path.exists() && io.current_file_size > 0 {
            let date_str = if io.active_file_day.is_empty() {
                Self::current_day_string_locked(io)
            } else {
                io.active_file_day.clone()
            };
            let seq = self.next_sequence_for_date(&date_str);
            let archive_name = format!(
                "{}_{}_{:03}{}",
                self.log_file_stem, date_str, seq, LOG_EXTENSION
            );
            let archive_path = self.log_dir.join(archive_name);

            let archive_created = if move_file_replace_write_through(&self.active_path, &archive_path)
                .is_ok()
            {
                true
            } else {
                #[cfg(windows)]
                {
                    win_io::copy_and_truncate_fallback(&self.active_path, &archive_path).is_ok()
                }
                #[cfg(not(windows))]
                {
                    fs::copy(&self.active_path, &archive_path).is_ok()
                }
            };

            if archive_created {
                let mut ws = match self.worker_state.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                if self.enable_compression.load(Ordering::Relaxed) {
                    ws.compression_queue.push(archive_path);
                }
                ws.janitor_pending = true;
                self.worker_cv.notify_one();
            }
        }

        io.active_file_day = Self::current_day_string_locked(io);
        self.open_handle_locked(io, true);
        io.current_file_size = 0;
    }

    fn write_formatted(&self, level: LogLevel, payload: &[u8]) {
        let mut io = match self.io_state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };

        // 1. 外部删除或重命名自愈探测：若磁盘文件被外部移除，立刻脱钩旧句柄并在原地重建
        if io.file.is_some() {
            #[cfg(windows)]
            let still_exists = win_io::path_exists_fast(&self.active_path);
            #[cfg(not(windows))]
            let still_exists = self.active_path.exists();
            if !still_exists {
                io.file = None;
                self.file_handle_open.store(false, Ordering::Release);
                io.current_file_size = 0;
            }
        }

        if io.file.is_none() {
            self.open_handle_locked(&mut io, false);
            if io.file.is_none() {
                return;
            }
        }

        // 2. 双轮混合滚动判定：先时钟跨日，再体积超限
        let current_day = Self::current_day_string_locked(&io);
        let max_file_size = self.max_file_size_bytes.load(Ordering::Relaxed);
        if !io.active_file_day.is_empty() && current_day != io.active_file_day {
            if io.current_file_size > 0 {
                self.rotate_locked(&mut io);
            } else {
                io.active_file_day = current_day;
            }
        } else if io.active_file_day.is_empty() {
            io.active_file_day = current_day;
        } else if io.current_file_size > 0
            && io.current_file_size.saturating_add(payload.len() as u64) > max_file_size
        {
            self.rotate_locked(&mut io);
        }

        // 3. 稳健写入（带一次断链自愈重试，0 panic）
        let write_ok = self.try_write_bytes_locked(&mut io, payload);
        if !write_ok {
            self.close_handle_locked(&mut io, false);
            self.open_handle_locked(&mut io, false);
            let _ = self.try_write_bytes_locked(&mut io, payload);
        }

        io.dirty_since_flush = true;
        if level.requires_urgent_flush() {
            io.urgent_flush_pending = true;
        }
        io.last_write_instant = Instant::now();
    }

    fn try_write_bytes_locked(&self, io: &mut SinkIoState, payload: &[u8]) -> bool {
        let Some(ref mut handle) = io.file else {
            return false;
        };
        #[cfg(windows)]
        let res = handle.write_all_bytes(payload);
        #[cfg(not(windows))]
        let res = handle.write_all(payload).map(|_| payload.len() as u64);

        match res {
            Ok(written) => {
                io.current_file_size = io.current_file_size.saturating_add(written);
                true
            }
            Err(_) => false,
        }
    }

    fn flush_sync(&self, force_hardware_flush: bool) {
        let mut io = match self.io_state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let needs_flush = io.dirty_since_flush || force_hardware_flush;
        let urgent = force_hardware_flush || io.urgent_flush_pending;
        if needs_flush && let Some(ref mut handle) = io.file {
            if urgent {
                #[cfg(windows)]
                let _ = handle.flush_buffers();
                #[cfg(not(windows))]
                let _ = handle.flush();
                io.urgent_flush_pending = false;
            }
            io.dirty_since_flush = false;
        }
    }

    fn compress_pending_sync(&self, extra_paths: Vec<PathBuf>) {
        let mut uncompressed = extra_paths;
        {
            let mut ws = match self.worker_state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            uncompressed.append(&mut ws.compression_queue);
        }

        if let Ok(entries) = fs::read_dir(&self.log_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file()
                    && let Some(info) = parse_archive_file_name(&path, &self.log_file_stem)
                    && !info.is_gz
                {
                    uncompressed.push(path);
                }
            }
        }
        uncompressed.sort();
        uncompressed.dedup();

        let _comp_guard = match self.compression_lock.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        for path in uncompressed {
            if path.is_file() {
                let mut gz_os = path.as_os_str().to_os_string();
                gz_os.push(".gz");
                let gz_path = PathBuf::from(gz_os);
                if compress_file_gzip(&path, &gz_path).is_ok() {
                    let _ = fs::remove_file(&path);
                }
            }
        }
    }

    fn clean_old_files_locked(&self, io: &SinkIoState) {
        let Ok(entries) = fs::read_dir(&self.log_dir) else {
            return;
        };
        let mut archives = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && let Some(info) = parse_archive_file_name(&path, &self.log_file_stem)
            {
                archives.push(info);
            }
        }

        let cur_day = Self::current_day_string_locked(io);
        let (today_y, today_m, today_d) = parse_day_ymd(&cur_day).unwrap_or_else(|| {
            let now = LocalTimestamp::now_local();
            (i32::from(now.year), u32::from(now.month), u32::from(now.day))
        });

        // 维度 1：按保留天数清理（retention == 0 为永久保留）
        let retention = self.retention_days.load(Ordering::Relaxed);
        let mut kept = Vec::with_capacity(archives.len());
        for arc in archives {
            let expired = if retention > 0 {
                calculate_days_diff(today_y, today_m, today_d, arc.year, arc.month, arc.day)
                    > i64::from(retention)
            } else {
                false
            };
            if expired {
                let _ = fs::remove_file(&arc.full_path);
            } else {
                kept.push(arc);
            }
        }

        // 维度 2：按总容量上限从最老归档级联修剪
        let mut total_bytes = if io.current_file_size > 0 {
            io.current_file_size
        } else {
            fs::metadata(&self.active_path).map(|m| m.len()).unwrap_or(0)
        };
        for arc in &kept {
            total_bytes = total_bytes.saturating_add(arc.file_size);
        }

        let max_total = self.max_total_size_bytes.load(Ordering::Relaxed);
        if total_bytes > max_total {
            kept.sort_by(|a, b| {
                a.year
                    .cmp(&b.year)
                    .then_with(|| a.month.cmp(&b.month))
                    .then_with(|| a.day.cmp(&b.day))
                    .then_with(|| a.seq.cmp(&b.seq))
                    .then_with(|| a.is_gz.cmp(&b.is_gz))
                    .then_with(|| a.full_path.cmp(&b.full_path))
            });

            for arc in kept {
                if total_bytes <= max_total {
                    break;
                }
                if fs::remove_file(&arc.full_path).is_ok() {
                    total_bytes = total_bytes.saturating_sub(arc.file_size);
                }
            }
        }
    }

    fn notify_worker_wakeup(&self) {
        let mut ws = match self.worker_state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        ws.wakeup_pending = true;
        self.worker_cv.notify_one();
    }

    fn compute_ms_until_next_midnight() -> u64 {
        let now = LocalTimestamp::now_local();
        let elapsed_ms = (u64::from(now.hour) * 3_600
            + u64::from(now.minute) * 60
            + u64::from(now.second))
            * 1_000
            + u64::from(now.millisecond);
        const DAY_MS: u64 = 24 * 3_600 * 1_000;
        DAY_MS
            .saturating_sub(elapsed_ms)
            .saturating_add(MIDNIGHT_GRACE_OFFSET_MS)
            .max(MIN_MIDNIGHT_WAIT_MS)
    }

    fn worker_loop(self: Arc<Self>) {
        loop {
            let idle_ms = self.idle_handle_timeout_ms.load(Ordering::Relaxed);
            let mut wait_ms = Self::compute_ms_until_next_midnight();

            if idle_ms > 0 && self.file_handle_open.load(Ordering::Acquire) {
                let elapsed_ms = {
                    let io = match self.io_state.lock() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    io.last_write_instant.elapsed().as_millis() as u64
                };
                let remaining = if elapsed_ms >= idle_ms {
                    1
                } else {
                    idle_ms.saturating_sub(elapsed_ms).saturating_add(5)
                };
                wait_ms = wait_ms.min(remaining);
            }

            let (to_compress, do_janitor) = {
                let ws = match self.worker_state.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                let (mut guard, _) = self
                    .worker_cv
                    .wait_timeout_while(ws, Duration::from_millis(wait_ms), |s| {
                        !s.stop
                            && s.compression_queue.is_empty()
                            && !s.janitor_pending
                            && !s.wakeup_pending
                    })
                    .unwrap_or_else(|e| e.into_inner());

                if guard.stop && guard.compression_queue.is_empty() {
                    break;
                }
                let batch = std::mem::take(&mut guard.compression_queue);
                let janitor = guard.janitor_pending;
                guard.janitor_pending = false;
                guard.wakeup_pending = false;
                (batch, janitor)
            };

            // 1. 后台耗时 gzip 压缩（独立互斥锁，不阻塞写入热路径）
            if !to_compress.is_empty() && self.enable_compression.load(Ordering::Relaxed) {
                let _comp_guard = match self.compression_lock.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                for path in to_compress {
                    if path.is_file() {
                        let mut gz_os = path.as_os_str().to_os_string();
                        gz_os.push(".gz");
                        let gz_path = PathBuf::from(gz_os);
                        if compress_file_gzip(&path, &gz_path).is_ok() {
                            let _ = fs::remove_file(&path);
                        }
                    }
                }
            }

            // 2. 空闲超时自动释放物理句柄（0 句柄锁死）
            if idle_ms > 0 {
                let mut io = match self.io_state.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                if io.file.is_some()
                    && (io.last_write_instant.elapsed().as_millis() as u64) >= idle_ms
                {
                    self.close_handle_locked(&mut io, false);
                }
            }

            // 3. 跨自然日时钟驱动主动轮转
            {
                let mut io = match self.io_state.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                let cur_day = Self::current_day_string_locked(&io);
                if !io.active_file_day.is_empty() && cur_day != io.active_file_day {
                    if io.current_file_size > 0 {
                        self.rotate_locked(&mut io);
                    } else {
                        io.active_file_day = cur_day;
                    }
                }
            }

            // 4. 3 维配额自净
            if do_janitor {
                let io = match self.io_state.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                self.clean_old_files_locked(&io);
            }
        }
    }
}

/// 同步接口的通用全共享双轮滚动文件槽。
pub struct RotatingFileSink {
    inner: Arc<RotatingSinkInner>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl RotatingFileSink {
    /// 创建并启动滚动文件槽及其后台归档压缩/空闲释放线程。
    pub fn new(config: RotatingSinkConfig) -> Self {
        let cfg = config.normalized();
        let active_path = cfg
            .log_dir
            .join(format!("{}{}", cfg.log_file_stem, LOG_EXTENSION));

        let inner = Arc::new(RotatingSinkInner {
            log_dir: cfg.log_dir,
            log_file_stem: cfg.log_file_stem,
            active_path,
            max_file_size_bytes: AtomicU64::new(cfg.max_file_size_bytes),
            retention_days: AtomicU32::new(cfg.retention_days),
            max_total_size_bytes: AtomicU64::new(cfg.max_total_size_bytes),
            idle_handle_timeout_ms: AtomicU64::new(cfg.idle_handle_timeout_ms),
            enable_compression: AtomicBool::new(cfg.enable_compression),
            file_handle_open: AtomicBool::new(false),
            io_state: Mutex::new(SinkIoState {
                file: None,
                current_file_size: 0,
                dirty_since_flush: false,
                urgent_flush_pending: false,
                active_file_day: String::new(),
                simulated_day: None,
                last_write_instant: Instant::now(),
            }),
            worker_state: Mutex::new(WorkerSignalState {
                stop: false,
                compression_queue: Vec::new(),
                janitor_pending: true,
                wakeup_pending: false,
            }),
            worker_cv: Condvar::new(),
            compression_lock: Mutex::new(()),
        });

        {
            let mut io = match inner.io_state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            inner.open_handle_locked(&mut io, false);
            #[cfg(windows)]
            if let Some(ref handle) = io.file
                && io.current_file_size > 0
                && let Some(day) = handle.last_write_local_day()
            {
                io.active_file_day = day;
            }
            if io.active_file_day.is_empty() {
                io.active_file_day = RotatingSinkInner::current_day_string_locked(&io);
            }
        }

        let worker_inner = Arc::clone(&inner);
        let handle = thread::Builder::new()
            .name("t3k-log-janitor".to_string())
            .spawn(move || worker_inner.worker_loop())
            .ok();

        Self {
            inner,
            worker: Mutex::new(handle),
        }
    }

    /// 写入一条已格式化的日志字节流。
    pub fn write_entry(&self, level: LogLevel, line_bytes: &[u8]) {
        self.inner.write_formatted(level, line_bytes);
    }

    /// 刷盘当前已打开句柄。
    pub fn flush(&self) {
        self.inner.flush_sync(false);
    }

    /// 强制硬件刷盘并立即落盘（用于关机快车道与优雅关闭）。
    pub fn flush_hardware(&self) {
        self.inner.flush_sync(true);
    }

    /// 强制执行一次就地滚动归档。
    pub fn force_rotate(&self) {
        let mut io = match self.inner.io_state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        self.inner.rotate_locked(&mut io);
    }

    /// 同步触发一次待压缩归档压缩与 3 维配额自净。
    pub fn trigger_janitor_sync(&self) {
        if self.inner.enable_compression.load(Ordering::Relaxed) {
            self.inner.compress_pending_sync(Vec::new());
        }
        let io = match self.inner.io_state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        self.inner.clean_old_files_locked(&io);
    }

    /// 获取当前活动日志文件路径。
    pub fn active_log_path(&self) -> &Path {
        &self.inner.active_path
    }

    /// 当前物理文件句柄是否处于打开状态（空闲超时自动关闭后返回 `false`）。
    pub fn is_file_handle_open(&self) -> bool {
        self.inner.file_handle_open.load(Ordering::Acquire)
    }

    /// 动态调整归档保留天数（0 表示永久保留）。
    pub fn set_retention_days(&self, days: u32) {
        self.inner.retention_days.store(days, Ordering::Relaxed);
        let mut ws = match self.inner.worker_state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        ws.janitor_pending = true;
        self.inner.worker_cv.notify_one();
    }

    /// 获取当前保留天数配置。
    pub fn retention_days(&self) -> u32 {
        self.inner.retention_days.load(Ordering::Relaxed)
    }

    /// 动态调整空闲句柄释放超时（毫秒；0 禁用自动释放）。
    pub fn set_idle_timeout_ms(&self, timeout_ms: u64) {
        self.inner
            .idle_handle_timeout_ms
            .store(timeout_ms, Ordering::Relaxed);
        self.inner.notify_worker_wakeup();
    }

    /// 动态调整总容量上限（字节）。
    pub fn set_max_total_size_bytes(&self, bytes: u64) {
        self.inner
            .max_total_size_bytes
            .store(bytes, Ordering::Relaxed);
        let mut ws = match self.inner.worker_state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        ws.janitor_pending = true;
        self.inner.worker_cv.notify_one();
    }

    /// 动态开关后台 gzip 压缩。
    pub fn set_compression_enabled(&self, enabled: bool) {
        self.inner
            .enable_compression
            .store(enabled, Ordering::Relaxed);
        if enabled {
            let mut ws = match self.inner.worker_state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            ws.janitor_pending = true;
            self.inner.worker_cv.notify_one();
        }
    }

    /// 获取当前活跃日期字符串（`YYYY-MM-DD`）。
    pub fn active_day(&self) -> String {
        let io = match self.inner.io_state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        io.active_file_day.clone()
    }

    /// 供单元测试注入模拟自然日（如 `"2026-12-28"`），立即触发跨日滚动验证。
    pub fn set_simulated_day_for_test(&self, day: Option<&str>) {
        {
            let mut io = match self.inner.io_state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            io.simulated_day = day.map(ToString::to_string);
        }
        self.inner.notify_worker_wakeup();
    }

    /// 优雅停止后台工作线程、强制刷盘并释放物理文件句柄。
    pub fn shutdown_flush(&self) {
        {
            let mut ws = match self.inner.worker_state.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            ws.stop = true;
            self.inner.worker_cv.notify_all();
        }

        let handle = match self.worker.lock() {
            Ok(mut g) => g.take(),
            Err(p) => p.into_inner().take(),
        };
        if let Some(h) = handle {
            let _ = h.join();
        }

        let mut io = match self.inner.io_state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        self.inner.close_handle_locked(&mut io, true);
    }
}

impl Drop for RotatingFileSink {
    fn drop(&mut self) {
        self.shutdown_flush();
    }
}

enum QueueCommand {
    Record { level: LogLevel, line: String },
    Flush(Arc<(Mutex<bool>, Condvar)>),
    Shutdown,
}

struct QueueState {
    queue: VecDeque<QueueCommand>,
    closed: bool,
}

/// 带 8192 有界异步队列的统一日志器。
pub struct AsyncLogger {
    sink: Arc<RotatingFileSink>,
    min_level: AtomicU32,
    capacity: usize,
    dropped_count: AtomicU64,
    queue_state: Arc<(Mutex<QueueState>, Condvar)>,
    consumer: Mutex<Option<JoinHandle<()>>>,
}

impl AsyncLogger {
    /// 启动带 8192 有界队列的异步日志管线。
    pub fn new(config: RotatingSinkConfig) -> Self {
        let cfg = config.normalized();
        let min_level = cfg.min_level as u32;
        let capacity = cfg.async_queue_capacity;
        let sink = Arc::new(RotatingFileSink::new(cfg));

        let queue_state = Arc::new((
            Mutex::new(QueueState {
                queue: VecDeque::with_capacity(capacity.min(256)),
                closed: false,
            }),
            Condvar::new(),
        ));

        let worker_sink = Arc::clone(&sink);
        let worker_q = Arc::clone(&queue_state);
        let consumer_handle = thread::Builder::new()
            .name("t3k-log-async".to_string())
            .spawn(move || Self::consumer_loop(worker_sink, worker_q))
            .ok();

        Self {
            sink,
            min_level: AtomicU32::new(min_level),
            capacity,
            dropped_count: AtomicU64::new(0),
            queue_state,
            consumer: Mutex::new(consumer_handle),
        }
    }

    fn consumer_loop(
        sink: Arc<RotatingFileSink>,
        queue_state: Arc<(Mutex<QueueState>, Condvar)>,
    ) {
        loop {
            let cmd = {
                let (lock, cv) = &*queue_state;
                let mut guard = match lock.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                while guard.queue.is_empty() && !guard.closed {
                    guard = cv.wait(guard).unwrap_or_else(|e| e.into_inner());
                }
                match guard.queue.pop_front() {
                    Some(item) => item,
                    None if guard.closed => break,
                    None => continue,
                }
            };

            match cmd {
                QueueCommand::Record { level, line } => {
                    sink.write_entry(level, line.as_bytes());
                    if level.requires_urgent_flush() {
                        sink.flush();
                    }
                }
                QueueCommand::Flush(done) => {
                    sink.flush_hardware();
                    let (m, c) = &*done;
                    let mut flag = match m.lock() {
                        Ok(g) => g,
                        Err(p) => p.into_inner(),
                    };
                    *flag = true;
                    c.notify_all();
                }
                QueueCommand::Shutdown => {
                    sink.flush_hardware();
                    break;
                }
            }
        }
    }

    /// 设置最小输出日志级别。
    pub fn set_level(&self, level: LogLevel) {
        self.min_level.store(level as u32, Ordering::Relaxed);
    }

    /// 获取当前最小输出日志级别。
    pub fn level(&self) -> LogLevel {
        LogLevel::from_u8(self.min_level.load(Ordering::Relaxed) as u8)
    }

    /// 提交一条异步日志记录（队列满时高优先级尝试直写，普通日志丢弃并累计 `dropped_count`，绝不 OOM）。
    pub fn log(&self, level: LogLevel, trace_id: &str, message: &str) {
        if (level as u32) < self.min_level.load(Ordering::Relaxed) {
            return;
        }
        let stamp = LocalTimestamp::now_local().format_log_stamp();
        let tid = current_os_thread_id();
        let line = format!(
            "[{stamp}] {} [tid:{tid}] [{trace_id}] {message}\n",
            level.as_ascii_tag()
        );

        let (lock, cv) = &*self.queue_state;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if guard.closed {
            drop(guard);
            return;
        }
        if guard.queue.len() >= self.capacity {
            if level.requires_urgent_flush() {
                drop(guard);
                self.sink.write_entry(level, line.as_bytes());
                self.sink.flush_hardware();
            } else {
                self.dropped_count.fetch_add(1, Ordering::Relaxed);
            }
            return;
        }
        guard.queue.push_back(QueueCommand::Record { level, line });
        cv.notify_one();
    }

    /// 同步屏障刷盘：等待此前入队的全部日志落盘并完成硬件刷盘。
    pub fn flush(&self) {
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        {
            let (lock, cv) = &*self.queue_state;
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if guard.closed {
                drop(guard);
                self.sink.flush_hardware();
                return;
            }
            guard.queue.push_back(QueueCommand::Flush(Arc::clone(&done)));
            cv.notify_one();
        }
        let (m, c) = &*done;
        let mut flag = match m.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        while !*flag {
            flag = c.wait(flag).unwrap_or_else(|e| e.into_inner());
        }
    }

    /// 优雅关闭并排空全部队列与底层文件槽句柄。
    pub fn shutdown_flush(&self) {
        {
            let (lock, cv) = &*self.queue_state;
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            if !guard.closed {
                guard.closed = true;
                guard.queue.push_back(QueueCommand::Shutdown);
                cv.notify_all();
            }
        }
        let handle = match self.consumer.lock() {
            Ok(mut g) => g.take(),
            Err(p) => p.into_inner().take(),
        };
        if let Some(h) = handle {
            let _ = h.join();
        }
        self.sink.shutdown_flush();
    }

    /// 返回底层滚动文件槽引用（用于配额查询与测试断言）。
    pub fn sink(&self) -> &RotatingFileSink {
        &self.sink
    }

    /// 返回有界队列满载时丢弃的普通日志计数。
    pub fn dropped_count(&self) -> u64 {
        self.dropped_count.load(Ordering::Relaxed)
    }
}

impl Drop for AsyncLogger {
    fn drop(&mut self) {
        self.shutdown_flush();
    }
}

fn current_os_thread_id() -> u32 {
    #[cfg(windows)]
    {
        use windows::Win32::System::Threading::GetCurrentThreadId;
        // SAFETY: GetCurrentThreadId 为无副作用标准 Win32 查询。
        unsafe { GetCurrentThreadId() }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::sync::atomic::{AtomicU64, Ordering};

    use flate2::read::GzDecoder;

    use super::*;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(1);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "t3k_logging_{tag}_{}_{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    #[test]
    fn size_and_day_dual_rotation_increments_and_resets_sequence() {
        let dir = unique_temp_dir("dual_rotate");
        let mut cfg = RotatingSinkConfig::new(&dir);
        cfg.log_file_stem = "app".to_string();
        cfg.max_file_size_bytes = 64;
        cfg.enable_compression = false;
        cfg.idle_handle_timeout_ms = 0;

        let sink = RotatingFileSink::new(cfg);
        sink.set_simulated_day_for_test(Some("2026-12-26"));
        // 写入触发对齐到模拟日期并触发两次体积滚动
        sink.write_entry(LogLevel::Info, &[b'A'; 40]);
        sink.write_entry(LogLevel::Info, &[b'B'; 40]);
        sink.write_entry(LogLevel::Info, &[b'C'; 40]);

        // 切到次日，触发跨日归档与序号归位 001
        sink.set_simulated_day_for_test(Some("2026-12-27"));
        sink.write_entry(LogLevel::Info, &[b'D'; 40]);
        sink.force_rotate();
        sink.shutdown_flush();

        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();

        assert!(
            names.iter().any(|n| n.starts_with("app_2026-12-26_001.log")),
            "expected day1 seq 001 in {names:?}"
        );
        assert!(
            names.iter().any(|n| n.starts_with("app_2026-12-26_002.log")),
            "expected day1 seq 002 in {names:?}"
        );
        assert!(
            names.iter().any(|n| n == "app_2026-12-27_001.log"),
            "expected day2 sequence reset to 001 in {names:?}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn idle_handle_auto_releases_and_reopens_without_locking_file() {
        let dir = unique_temp_dir("idle_release");
        let mut cfg = RotatingSinkConfig::new(&dir);
        cfg.idle_handle_timeout_ms = 60;
        cfg.enable_compression = false;

        let sink = RotatingFileSink::new(cfg);
        sink.write_entry(LogLevel::Info, b"line one\n");
        assert!(sink.is_file_handle_open());

        // 全共享打开下外部可同时读取
        let read_content = fs::read_to_string(sink.active_log_path()).expect("shared read allowed");
        assert!(read_content.contains("line one"));

        // 等待空闲超时自动释放句柄
        let deadline = Instant::now() + Duration::from_secs(2);
        while sink.is_file_handle_open() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(
            !sink.is_file_handle_open(),
            "file handle must auto-close after idle timeout"
        );

        // 下一次写入自动重开并续写
        sink.write_entry(LogLevel::Warn, b"line two\n");
        assert!(sink.is_file_handle_open());
        sink.shutdown_flush();

        let final_content = fs::read_to_string(sink.active_log_path()).unwrap();
        assert!(final_content.contains("line one"));
        assert!(final_content.contains("line two"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn gzip_compression_and_three_dimensional_quota_janitor() {
        let dir = unique_temp_dir("gzip_quota");
        let mut cfg = RotatingSinkConfig::new(&dir);
        cfg.log_file_stem = "svc".to_string();
        cfg.retention_days = 7;
        cfg.max_total_size_bytes = 256;
        cfg.enable_compression = true;
        cfg.idle_handle_timeout_ms = 0;

        let sink = RotatingFileSink::new(cfg);
        sink.set_simulated_day_for_test(Some("2026-12-26"));

        // 构造过期归档（10 天前）与近期归档（待 gzip 压缩）
        let expired = dir.join("svc_2026-12-10_001.log");
        fs::write(&expired, b"expired old log content").unwrap();

        let recent = dir.join("svc_2026-12-25_001.log");
        let recent_payload = "recent log payload line\n".repeat(4);
        fs::write(&recent, recent_payload.as_bytes()).unwrap();

        sink.trigger_janitor_sync();
        sink.shutdown_flush();

        assert!(!expired.exists(), "expired archive > 7 days must be removed");
        assert!(!recent.exists(), "raw archive must be removed after gzip");

        let recent_gz = dir.join("svc_2026-12-25_001.log.gz");
        assert!(recent_gz.exists(), "gzip archive must be produced");

        // 解压校验内容 100% 完整无损
        let gz_file = File::open(&recent_gz).unwrap();
        let mut decoder = GzDecoder::new(gz_file);
        let mut decoded = String::new();
        decoder.read_to_string(&mut decoded).unwrap();
        assert_eq!(decoded, recent_payload);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn async_logger_flushes_all_records_gracefully_on_shutdown() {
        let dir = unique_temp_dir("async_shutdown");
        let mut cfg = RotatingSinkConfig::new(&dir);
        cfg.enable_compression = false;
        cfg.idle_handle_timeout_ms = 0;
        cfg.min_level = LogLevel::Trace;

        let logger = AsyncLogger::new(cfg);
        for i in 0..32 {
            logger.log(
                LogLevel::Info,
                "20261226-120000-ABCD",
                &format!("async record #{i}"),
            );
        }
        logger.shutdown_flush();

        let content = fs::read_to_string(logger.sink().active_log_path()).unwrap();
        assert!(content.contains("[INFO]"));
        assert!(content.contains("[20261226-120000-ABCD]"));
        assert!(content.contains("async record #0"));
        assert!(content.contains("async record #31"));
        assert_eq!(logger.dropped_count(), 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn default_config_initializes_at_trace_with_rotation_and_quota_guards() {
        let dir = unique_temp_dir("default_trace");
        let cfg = RotatingSinkConfig::new(&dir);
        assert_eq!(cfg.min_level, DEFAULT_LOG_LEVEL);
        assert_eq!(cfg.min_level, LogLevel::Trace);
        assert_eq!(cfg.max_file_size_bytes, DEFAULT_MAX_FILE_SIZE_BYTES);
        assert_eq!(cfg.retention_days, DEFAULT_RETENTION_DAYS);
        assert_eq!(cfg.max_total_size_bytes, DEFAULT_MAX_TOTAL_SIZE_BYTES);
        assert_eq!(cfg.async_queue_capacity, DEFAULT_ASYNC_QUEUE_CAPACITY);
        assert!(cfg.enable_compression);

        let mut test_cfg = cfg;
        test_cfg.enable_compression = false;
        test_cfg.idle_handle_timeout_ms = 0;
        let logger = AsyncLogger::new(test_cfg);
        assert_eq!(logger.level(), LogLevel::Trace);

        logger.log(
            LogLevel::Trace,
            "20261230-100000-TRCE",
            "default trace line must be captured",
        );
        logger.set_level(LogLevel::Info);
        logger.log(
            LogLevel::Trace,
            "20261230-100001-DROP",
            "trace line filtered after set_level(Info)",
        );
        logger.shutdown_flush();

        let content = fs::read_to_string(logger.sink().active_log_path()).unwrap();
        assert!(content.contains("[TRACE]"));
        assert!(content.contains("default trace line must be captured"));
        assert!(!content.contains("trace line filtered after set_level(Info)"));
        let _ = fs::remove_dir_all(&dir);
    }
}
