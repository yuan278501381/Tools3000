//! 统一存储路径安全探测、云占位符零水合守卫与网络路径熔断器。
//!
//! 严格对照原 C++ `src/common/SafePathProbe.h`：
//! 1. 0 I/O 路径拓扑分类（UNC / WSL / 映射盘 / 本地盘）+ 15s/2s TTL 驱动器类型缓存；
//! 2. 云占位符零水合掩码 (`0x1000 | 0x40000 | 0x400000`)；
//! 3. UAC 提权态 `HKCU\Network\<Drive>\RemotePath`（基于 `windows-registry 0.101.0`）只读映射回退；
//! 4. 按主机/共享分桶的 `NetworkPathCircuitBreaker`（30s 冷却、`Closed/Open/HalfOpen` 单试探针、256 桶 LRU）；
//! 5. `TOOLS3000_SIMULATE_SLOW_PATH` 混沌慢路径仿真钩子与有界超时探测。

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::constants::{
    CLOUD_PLACEHOLDER_ATTR_MASK, DEFAULT_CIRCUIT_COOLDOWN_MS, DEFAULT_NETWORK_PROBE_TIMEOUT_MS,
    DRIVE_TYPE_CACHE_TTL_MS, ENV_SIMULATE_SLOW_PATH, MAPPED_DRIVE_REG_CACHE_TTL_MS,
    MAX_CIRCUIT_TRACKED_SCOPES, MAX_IN_FLIGHT_ASYNC_PROBES, UNKNOWN_DRIVE_TYPE_CACHE_TTL_MS,
};

/// 路径底层存储介质分类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PathMediaClass {
    LocalFixed,
    RamDisk,
    Removable,
    CdRom,
    NetworkUnc,
    NetworkMapped,
    Wsl,
    Unknown,
}

/// 网络路径熔断器三态机。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CircuitState {
    Closed,
    Open,
    HalfOpen,
}

/// 安全路径探测结论状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProbeStatus {
    Ok,
    NotFound,
    CloudPlaceholderBlocked,
    NetworkTimeout,
    CircuitOpen,
    AccessDenied,
    Error,
}

const INVALID_FILE_ATTRS: u32 = u32::MAX;
const ATTR_DIRECTORY: u32 = 0x0000_0010;

/// 判定文件属性是否命中云按需占位文件掩码（OneDrive / iCloud / SharePoint）。
#[inline]
pub const fn is_cloud_placeholder_attributes(attrs: u32) -> bool {
    attrs != INVALID_FILE_ATTRS && (attrs & CLOUD_PLACEHOLDER_ATTR_MASK) != 0
}

/// 判定文件属性是否安全可直接读取文件内容（存在、非目录、非云占位符）。
#[inline]
pub const fn is_safe_to_read_file_content_attributes(attrs: u32) -> bool {
    attrs != INVALID_FILE_ATTRS
        && (attrs & ATTR_DIRECTORY) == 0
        && (attrs & CLOUD_PLACEHOLDER_ATTR_MASK) == 0
}

/// 判定存储介质是否属于可能阻塞 I/O 的网络或远程共享类别。
#[inline]
pub const fn is_network_or_remote_media(media: PathMediaClass) -> bool {
    matches!(
        media,
        PathMediaClass::NetworkUnc | PathMediaClass::NetworkMapped | PathMediaClass::Wsl
    )
}

/// 判定 Win32 错误码是否属于网络/NAS 离线或超时类错误（决定是否计入熔断器）。
#[inline]
pub const fn is_network_offline_win32_error(err: u32) -> bool {
    matches!(
        err,
        53      // ERROR_BAD_NETPATH
        | 64    // ERROR_NETNAME_DELETED
        | 1231  // ERROR_NETWORK_UNREACHABLE
        | 59    // ERROR_UNEXP_NET_ERR
        | 121   // ERROR_SEM_TIMEOUT
        | 258   // WAIT_TIMEOUT
        | 1232  // ERROR_HOST_UNREACHABLE
        | 67    // ERROR_BAD_NET_NAME
        | 55    // ERROR_DEV_NOT_EXIST
        | 51    // ERROR_REM_NOT_LIST
        | 54    // ERROR_NETWORK_BUSY
        | 1203  // ERROR_NO_NET_OR_BAD_PATH
        | 1201  // ERROR_CONNECTION_UNAVAIL
        | 995   // ERROR_OPERATION_ABORTED
    )
}

/// 默认单调时钟（毫秒）。
pub fn default_monotonic_clock_ms() -> u64 {
    #[cfg(windows)]
    {
        use windows::Win32::System::SystemInformation::GetTickCount64;
        // SAFETY: GetTickCount64 为无副作用标准单调时钟查询。
        unsafe { GetTickCount64() }
    }
    #[cfg(not(windows))]
    {
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
    }
}

#[inline]
const fn is_path_sep(b: u8) -> bool {
    b == b'\\' || b == b'/'
}

/// 若路径为 `\\?\UNC\...`（兼容 `/` 与大小写）返回主机名偏移 8；普通 `\\host...` 返回 2；否则 `None`。
fn find_unc_host_offset(path: &str) -> Option<usize> {
    let bytes = path.as_bytes();
    if bytes.len() < 3 || !is_path_sep(bytes[0]) || !is_path_sep(bytes[1]) {
        return None;
    }
    if bytes[2] == b'.' {
        return None;
    }
    if bytes[2] == b'?' {
        if bytes.len() >= 9
            && is_path_sep(bytes[3])
            && path[4..7].eq_ignore_ascii_case("UNC")
            && is_path_sep(bytes[7])
            && !is_path_sep(bytes[8])
        {
            return Some(8);
        }
        return None;
    }
    if is_path_sep(bytes[2]) {
        return None;
    }
    Some(2)
}

/// 0 I/O 判定是否为 UNC 网络共享路径（含 `\\?\UNC\...`）。
pub fn is_unc_path(path: &str) -> bool {
    find_unc_host_offset(path).is_some()
}

/// 0 I/O 判定是否为 WSL 虚拟共享路径（`\\wsl$\...` 或 `\\wsl.localhost\...`）。
pub fn is_wsl_path(path: &str) -> bool {
    let Some(host_off) = find_unc_host_offset(path) else {
        return false;
    };
    let rest = &path[host_off..];
    let host_end = rest
        .bytes()
        .position(is_path_sep)
        .unwrap_or(rest.len());
    let host = &rest[..host_end];
    host.eq_ignore_ascii_case("wsl$") || host.eq_ignore_ascii_case("wsl.localhost")
}

/// 0 I/O 校验 UNC 路径是否具备合法 `\\host\share` 双段语法。
pub fn has_valid_unc_share_syntax(path: &str) -> bool {
    let Some(host_off) = find_unc_host_offset(path) else {
        return false;
    };
    let rest = &path[host_off..];
    let Some(host_end) = rest.bytes().position(is_path_sep) else {
        return false;
    };
    if host_end == 0 || host_end + 1 >= rest.len() {
        return false;
    }
    !is_path_sep(rest.as_bytes()[host_end + 1])
}

/// 0 I/O 提取路径开头的盘符（大写 ASCII `A..=Z`），兼容 `\\?\C:\...`，排除 `C:rel` 与 `http:`。
pub fn extract_drive_letter(path: &str) -> Option<char> {
    let bytes = path.as_bytes();
    let off = if bytes.len() >= 6
        && is_path_sep(bytes[0])
        && is_path_sep(bytes[1])
        && bytes[2] == b'?'
        && is_path_sep(bytes[3])
    {
        4
    } else {
        0
    };
    if bytes.len() < off + 2 {
        return None;
    }
    if !bytes[off].is_ascii_alphabetic() || bytes[off + 1] != b':' {
        return None;
    }
    if bytes.len() > off + 2 && !is_path_sep(bytes[off + 2]) {
        return None;
    }
    Some(bytes[off].to_ascii_uppercase() as char)
}

/// 提取按主机/共享分桶的规范化熔断作用域键（如 `\\nas\team` 或 `z:`）。
pub fn extract_network_scope_key(path: &str) -> String {
    if let Some(host_off) = find_unc_host_offset(path) {
        let rest = &path[host_off..];
        let host_end = rest.bytes().position(is_path_sep).unwrap_or(rest.len());
        let host = &rest[..host_end];
        if host.is_empty() {
            return String::new();
        }
        let mut key = String::with_capacity(2 + host.len() + 32);
        key.push_str(r"\\");
        key.push_str(&host.to_lowercase());

        if host_end < rest.len() {
            let after_host = &rest[host_end..];
            let share_start = after_host
                .bytes()
                .position(|b| !is_path_sep(b))
                .unwrap_or(after_host.len());
            let share_tail = &after_host[share_start..];
            let share_end = share_tail
                .bytes()
                .position(is_path_sep)
                .unwrap_or(share_tail.len());
            if share_end > 0 {
                key.push('\\');
                key.push_str(&share_tail[..share_end].to_lowercase());
            }
        }
        return key;
    }

    if let Some(drive) = extract_drive_letter(path) {
        return format!("{}:", drive.to_ascii_lowercase());
    }
    String::new()
}

fn to_lower_normalized_win_path(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let trimmed_raw = if bytes.len() >= 6
        && is_path_sep(bytes[0])
        && is_path_sep(bytes[1])
        && bytes[2] == b'?'
        && is_path_sep(bytes[3])
        && bytes[4].is_ascii_alphabetic()
        && bytes[5] == b':'
    {
        &raw[4..]
    } else {
        raw
    };
    let mut out = trimmed_raw.replace('/', "\\").to_lowercase();
    while out.len() > 3 && out.ends_with('\\') {
        out.pop();
    }
    out
}

fn is_path_prefix_match_lower(norm_path_lower: &str, norm_prefix_lower: &str) -> bool {
    if norm_prefix_lower.is_empty() || norm_path_lower.len() < norm_prefix_lower.len() {
        return false;
    }
    if !norm_path_lower.starts_with(norm_prefix_lower) {
        return false;
    }
    if norm_path_lower.len() == norm_prefix_lower.len() {
        return true;
    }
    norm_prefix_lower.ends_with('\\')
        || norm_path_lower.as_bytes()[norm_prefix_lower.len()] == b'\\'
}

#[derive(Clone, Copy, Default)]
struct DriveTypeCacheSlot {
    drive_type: u32,
    updated_at_ms: u64,
    valid: bool,
}

fn drive_type_cache() -> &'static Mutex<[DriveTypeCacheSlot; 26]> {
    static CACHE: OnceLock<Mutex<[DriveTypeCacheSlot; 26]>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new([DriveTypeCacheSlot::default(); 26]))
}

/// 清空驱动器类型缓存（插拔设备或测试用）。
pub fn invalidate_drive_type_cache() {
    let mut guard = match drive_type_cache().lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    for slot in guard.iter_mut() {
        *slot = DriveTypeCacheSlot::default();
    }
}

/// 分类路径对应的存储介质类别（UNC/WSL 绝对 0 I/O，本地/映射盘带 15s/2s TTL 缓存）。
pub fn classify_path_media(path: &str) -> PathMediaClass {
    if path.is_empty() {
        return PathMediaClass::Unknown;
    }
    if is_wsl_path(path) {
        return PathMediaClass::Wsl;
    }
    if is_unc_path(path) {
        return PathMediaClass::NetworkUnc;
    }
    let Some(drive) = extract_drive_letter(path) else {
        return PathMediaClass::Unknown;
    };

    #[cfg(windows)]
    {
        use windows::Win32::Storage::FileSystem::GetDriveTypeW;
        use windows::core::PCWSTR;

        const DRIVE_UNKNOWN: u32 = 0;
        const DRIVE_NO_ROOT_DIR: u32 = 1;
        const DRIVE_REMOVABLE: u32 = 2;
        const DRIVE_FIXED: u32 = 3;
        const DRIVE_REMOTE: u32 = 4;
        const DRIVE_CDROM: u32 = 5;
        const DRIVE_RAMDISK: u32 = 6;

        let idx = (drive as u8 - b'A') as usize;
        let now_ms = default_monotonic_clock_ms();

        let cached_type = {
            let guard = match drive_type_cache().lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            let slot = guard[idx];
            if slot.valid {
                let ttl = if slot.drive_type == DRIVE_UNKNOWN || slot.drive_type == DRIVE_NO_ROOT_DIR
                {
                    UNKNOWN_DRIVE_TYPE_CACHE_TTL_MS
                } else {
                    DRIVE_TYPE_CACHE_TTL_MS
                };
                if now_ms >= slot.updated_at_ms && (now_ms - slot.updated_at_ms) < ttl {
                    Some(slot.drive_type)
                } else {
                    None
                }
            } else {
                None
            }
        };

        let drive_type = match cached_type {
            Some(dt) => dt,
            None => {
                let root_w: [u16; 4] = [drive as u16, b':' as u16, b'\\' as u16, 0];
                // SAFETY: root_w 为以 NUL 结尾的有效 UTF-16 卷根路径。
                let dt = unsafe { GetDriveTypeW(PCWSTR(root_w.as_ptr())) };
                let mut guard = match drive_type_cache().lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                guard[idx] = DriveTypeCacheSlot {
                    drive_type: dt,
                    updated_at_ms: now_ms,
                    valid: true,
                };
                dt
            }
        };

        match drive_type {
            DRIVE_FIXED => PathMediaClass::LocalFixed,
            DRIVE_RAMDISK => PathMediaClass::RamDisk,
            DRIVE_REMOVABLE => PathMediaClass::Removable,
            DRIVE_CDROM => PathMediaClass::CdRom,
            DRIVE_REMOTE => PathMediaClass::NetworkMapped,
            _ => PathMediaClass::Unknown,
        }
    }

    #[cfg(not(windows))]
    {
        let _ = drive;
        PathMediaClass::LocalFixed
    }
}

/// 将映射盘路径（如 `Z:\docs\a.txt`）按给定远程 UNC 根（如 `\\nas\share`）改写为无双斜杠规范 UNC 路径。
pub fn rewrite_mapped_drive_to_unc(path: &str, remote_root: &str) -> Option<String> {
    if path.is_empty() || remote_root.is_empty() {
        return None;
    }
    let bytes = path.as_bytes();
    let off = if bytes.len() >= 6
        && is_path_sep(bytes[0])
        && is_path_sep(bytes[1])
        && bytes[2] == b'?'
        && is_path_sep(bytes[3])
    {
        4
    } else {
        0
    };
    if bytes.len() < off + 2 || !bytes[off].is_ascii_alphabetic() || bytes[off + 1] != b':' {
        return None;
    }
    if bytes.len() > off + 2 && !is_path_sep(bytes[off + 2]) {
        return None;
    }

    let unc_host_off = find_unc_host_offset(remote_root)?;
    let mut clean_root = String::with_capacity(remote_root.len() + 2);
    clean_root.push_str(r"\\");
    let mut prev_sep = false;
    for ch in remote_root[unc_host_off..].chars() {
        let norm = if ch == '/' { '\\' } else { ch };
        if norm == '\\' {
            if prev_sep {
                continue;
            }
            prev_sep = true;
        } else {
            prev_sep = false;
        }
        clean_root.push(norm);
    }
    while clean_root.len() > 2 && clean_root.ends_with('\\') {
        clean_root.pop();
    }
    if clean_root.len() <= 2 {
        return None;
    }

    let tail = path[off + 2..].trim_start_matches(['\\', '/']);
    if tail.is_empty() {
        return Some(clean_root);
    }

    let mut result = String::with_capacity(clean_root.len() + 1 + tail.len());
    result.push_str(&clean_root);
    result.push('\\');
    let mut tail_prev_sep = true;
    for ch in tail.chars() {
        let norm = if ch == '/' { '\\' } else { ch };
        if norm == '\\' {
            if tail_prev_sep {
                continue;
            }
            tail_prev_sep = true;
        } else {
            tail_prev_sep = false;
        }
        result.push(norm);
    }
    while result.len() > clean_root.len() && result.ends_with('\\') {
        result.pop();
    }
    Some(result)
}

#[derive(Clone, Default)]
struct MappedDriveRegSlot {
    remote_unc: String,
    updated_at_ms: u64,
    valid: bool,
}

fn mapped_drive_reg_cache() -> &'static Mutex<[MappedDriveRegSlot; 26]> {
    static CACHE: OnceLock<Mutex<[MappedDriveRegSlot; 26]>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(std::array::from_fn(|_| MappedDriveRegSlot::default())))
}

/// 清空 `HKCU\Network\<Drive>\RemotePath` 缓存。
pub fn invalidate_mapped_drive_cache() {
    let mut guard = match mapped_drive_reg_cache().lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    for slot in guard.iter_mut() {
        *slot = MappedDriveRegSlot::default();
    }
}

/// 纯本地只读查询 `HKCU\Network\<Drive>\RemotePath`（0 网络 I/O、0 写注册表，默认 30s TTL 缓存）。
pub fn read_remembered_mapped_drive_remote_unc(
    drive_letter: char,
    bypass_cache: bool,
) -> Option<String> {
    let upper = drive_letter.to_ascii_uppercase();
    if !upper.is_ascii_uppercase() {
        return None;
    }
    let idx = (upper as u8 - b'A') as usize;
    let now_ms = default_monotonic_clock_ms();

    if !bypass_cache {
        let guard = match mapped_drive_reg_cache().lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let slot = &guard[idx];
        if slot.valid
            && now_ms >= slot.updated_at_ms
            && (now_ms - slot.updated_at_ms) < MAPPED_DRIVE_REG_CACHE_TTL_MS
        {
            return (!slot.remote_unc.is_empty()).then(|| slot.remote_unc.clone());
        }
    }

    #[cfg(windows)]
    let remote = {
        let subkey = format!(r"Network\{upper}");
        windows_registry::CURRENT_USER
            .open(&subkey)
            .ok()
            .and_then(|key| key.get_string("RemotePath").ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_default()
    };
    #[cfg(not(windows))]
    let remote = String::new();

    {
        let mut guard = match mapped_drive_reg_cache().lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard[idx] = MappedDriveRegSlot {
            remote_unc: remote.clone(),
            updated_at_ms: now_ms,
            valid: true,
        };
    }

    (!remote.is_empty()).then_some(remote)
}

/// 尝试将 UAC 提权态下失联的映射盘路径透明解析为等价 UNC 路径。
pub fn try_resolve_elevated_mapped_drive_unc(path: &str, bypass_cache: bool) -> Option<String> {
    let drive = extract_drive_letter(path)?;
    let remote_root = read_remembered_mapped_drive_remote_unc(drive, bypass_cache)?;
    rewrite_mapped_drive_to_unc(path, &remote_root)
}

// ── 网络路径熔断器 (NetworkPathCircuitBreaker) ─────────────────────────────────

/// 网络路径熔断器配置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CircuitBreakerConfig {
    pub timeout_failure_threshold: u32,
    pub network_error_failure_threshold: u32,
    pub cooldown_ms: u64,
    pub max_tracked_scopes: usize,
}

impl Default for CircuitBreakerConfig {
    fn default() -> Self {
        Self {
            timeout_failure_threshold: 1,
            network_error_failure_threshold: 2,
            cooldown_ms: DEFAULT_CIRCUIT_COOLDOWN_MS,
            max_tracked_scopes: MAX_CIRCUIT_TRACKED_SCOPES,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct CircuitEntry {
    state: Option<CircuitState>,
    consecutive_timeouts: u32,
    consecutive_net_errors: u32,
    opened_at_ms: u64,
    last_touch_ms: u64,
    half_open_probe_in_flight: bool,
}

impl CircuitEntry {
    fn current_state(&self) -> CircuitState {
        self.state.unwrap_or(CircuitState::Closed)
    }
}

/// 按主机/共享分桶的网络路径熔断器（30s 冷却、`Closed/Open/HalfOpen` 单试探针、256 桶 LRU）。
pub struct NetworkPathCircuitBreaker {
    config: CircuitBreakerConfig,
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
    entries: Mutex<HashMap<String, CircuitEntry>>,
}

impl NetworkPathCircuitBreaker {
    /// 创建带默认时钟的熔断器。
    pub fn new(config: CircuitBreakerConfig) -> Self {
        Self::with_clock(config, default_monotonic_clock_ms)
    }

    /// 创建可注入确定性时钟的熔断器（零 sleep 离线单元测试专用）。
    pub fn with_clock<F>(config: CircuitBreakerConfig, clock: F) -> Self
    where
        F: Fn() -> u64 + Send + Sync + 'static,
    {
        Self {
            config,
            clock: Box::new(clock),
            entries: Mutex::new(HashMap::new()),
        }
    }

    /// 全局共享熔断器单例。
    pub fn global() -> &'static Self {
        static GLOBAL: OnceLock<NetworkPathCircuitBreaker> = OnceLock::new();
        GLOBAL.get_or_init(|| Self::new(CircuitBreakerConfig::default()))
    }

    /// 申请一次探测许可：
    /// - `Closed`：立即放行；
    /// - `Open` 且仍在冷却期：0ms 拒绝返回 `(false, CircuitState::Open)`；
    /// - `Open` 且冷却期满：升为 `HalfOpen` 并仅放行 1 枚试探针，后续并发请求拒绝防惊群。
    pub fn try_acquire_probe(&self, scope_key: &str) -> (bool, CircuitState) {
        if scope_key.is_empty() {
            return (true, CircuitState::Closed);
        }
        let now_ms = (self.clock)();
        let mut map = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let Some(entry) = map.get_mut(scope_key) else {
            return (true, CircuitState::Closed);
        };
        entry.last_touch_ms = now_ms;
        match entry.current_state() {
            CircuitState::Closed => (true, CircuitState::Closed),
            CircuitState::Open => {
                if now_ms >= entry.opened_at_ms
                    && (now_ms - entry.opened_at_ms) >= self.config.cooldown_ms
                {
                    entry.state = Some(CircuitState::HalfOpen);
                    entry.half_open_probe_in_flight = true;
                    (true, CircuitState::HalfOpen)
                } else {
                    (false, CircuitState::Open)
                }
            }
            CircuitState::HalfOpen => {
                if entry.half_open_probe_in_flight {
                    (false, CircuitState::Open)
                } else {
                    entry.half_open_probe_in_flight = true;
                    (true, CircuitState::HalfOpen)
                }
            }
        }
    }

    /// 记录探测成功：复位至 `Closed`。
    pub fn record_success(&self, scope_key: &str) {
        if scope_key.is_empty() {
            return;
        }
        let now_ms = (self.clock)();
        let mut map = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        if let Some(entry) = map.get_mut(scope_key) {
            entry.state = Some(CircuitState::Closed);
            entry.consecutive_timeouts = 0;
            entry.consecutive_net_errors = 0;
            entry.opened_at_ms = 0;
            entry.half_open_probe_in_flight = false;
            entry.last_touch_ms = now_ms;
        }
    }

    /// 记录一次探测超时（`HalfOpen` 探针失败立即重开冷却；`Closed` 达到阈值跳闸）。
    pub fn record_timeout(&self, scope_key: &str) {
        if scope_key.is_empty() {
            return;
        }
        let now_ms = (self.clock)();
        let mut map = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let entry = self.get_or_create_locked(&mut map, scope_key, now_ms);
        entry.half_open_probe_in_flight = false;
        entry.last_touch_ms = now_ms;

        if entry.current_state() == CircuitState::HalfOpen {
            entry.state = Some(CircuitState::Open);
            entry.opened_at_ms = now_ms;
            return;
        }

        let threshold = self.config.timeout_failure_threshold.max(1);
        entry.consecutive_timeouts = entry.consecutive_timeouts.saturating_add(1);
        if entry.consecutive_timeouts >= threshold {
            entry.state = Some(CircuitState::Open);
            entry.opened_at_ms = now_ms;
            entry.consecutive_timeouts = 0;
            entry.consecutive_net_errors = 0;
        }
    }

    /// 记录 Win32 错误：非离线类错误（如文件不存在/拒绝访问）说明主机在线，直接恢复 `Closed`。
    pub fn record_network_error(&self, scope_key: &str, win32_error: u32) {
        if scope_key.is_empty() {
            return;
        }
        if !is_network_offline_win32_error(win32_error) {
            self.record_success(scope_key);
            return;
        }

        let now_ms = (self.clock)();
        let mut map = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let entry = self.get_or_create_locked(&mut map, scope_key, now_ms);
        entry.half_open_probe_in_flight = false;
        entry.last_touch_ms = now_ms;

        if entry.current_state() == CircuitState::HalfOpen {
            entry.state = Some(CircuitState::Open);
            entry.opened_at_ms = now_ms;
            return;
        }

        let threshold = self.config.network_error_failure_threshold.max(1);
        entry.consecutive_net_errors = entry.consecutive_net_errors.saturating_add(1);
        if entry.consecutive_net_errors >= threshold {
            entry.state = Some(CircuitState::Open);
            entry.opened_at_ms = now_ms;
            entry.consecutive_net_errors = 0;
            entry.consecutive_timeouts = 0;
        }
    }

    /// 只读观测当前分桶状态。
    pub fn inspect_state(&self, scope_key: &str) -> CircuitState {
        if scope_key.is_empty() {
            return CircuitState::Closed;
        }
        let now_ms = (self.clock)();
        let map = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let Some(entry) = map.get(scope_key) else {
            return CircuitState::Closed;
        };
        if entry.current_state() == CircuitState::Open
            && now_ms >= entry.opened_at_ms
            && (now_ms - entry.opened_at_ms) >= self.config.cooldown_ms
        {
            return CircuitState::HalfOpen;
        }
        entry.current_state()
    }

    /// 返回当前已追踪的分桶数量（验证 256 桶 LRU 上限）。
    pub fn tracked_scope_count(&self) -> usize {
        let map = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        map.len()
    }

    pub fn reset(&self) {
        let mut map = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        map.clear();
    }

    pub fn reset_scope(&self, scope_key: &str) {
        if scope_key.is_empty() {
            return;
        }
        let mut map = match self.entries.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        map.remove(scope_key);
    }

    fn get_or_create_locked<'a>(
        &self,
        map: &'a mut HashMap<String, CircuitEntry>,
        scope_key: &str,
        now_ms: u64,
    ) -> &'a mut CircuitEntry {
        if !map.contains_key(scope_key) {
            let max_scopes = self.config.max_tracked_scopes.max(1);
            if map.len() >= max_scopes
                && let Some(oldest_key) = map
                    .iter()
                    .min_by_key(|(_, v)| v.last_touch_ms)
                    .map(|(k, _)| k.clone())
            {
                map.remove(&oldest_key);
            }
            map.insert(
                scope_key.to_string(),
                CircuitEntry {
                    state: Some(CircuitState::Closed),
                    last_touch_ms: now_ms,
                    ..CircuitEntry::default()
                },
            );
        }
        map.get_mut(scope_key).expect("entry just inserted")
    }
}

// ── 混沌慢路径仿真与安全探测入口 ──────────────────────────────────────────────

/// 混沌慢路径仿真规则（格式：`prefix|delayMs;prefix2|delayMs2`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulatedSlowPathRule {
    pub prefix_lower: String,
    pub delay_ms: u32,
}

/// 解析 `TOOLS3000_SIMULATE_SLOW_PATH` 规则串（非法延迟回退 1000ms，上限 60000ms）。
pub fn parse_simulated_slow_path_spec(spec: &str) -> Vec<SimulatedSlowPathRule> {
    let mut rules = Vec::new();
    if spec.is_empty() {
        return rules;
    }
    for token in spec.split(';') {
        if token.trim().is_empty() {
            continue;
        }
        let (prefix_raw, delay_ms) = if let Some(pipe_pos) = token.rfind('|') {
            let delay_str = token[pipe_pos + 1..].trim();
            let parsed_delay = delay_str
                .parse::<u64>()
                .ok()
                .filter(|&v| v > 0)
                .map(|v| v.min(60_000) as u32)
                .unwrap_or(1_000);
            (&token[..pipe_pos], parsed_delay)
        } else {
            (token, 1_000)
        };
        let norm_lower = to_lower_normalized_win_path(prefix_raw.trim());
        if !norm_lower.is_empty() {
            rules.push(SimulatedSlowPathRule {
                prefix_lower: norm_lower,
                delay_ms,
            });
        }
    }
    rules
}

struct EnvSlowPathCache {
    initialized: AtomicBool,
    has_rules: AtomicBool,
    rules: Mutex<Vec<SimulatedSlowPathRule>>,
}

fn env_slow_path_cache() -> &'static EnvSlowPathCache {
    static CACHE: OnceLock<EnvSlowPathCache> = OnceLock::new();
    CACHE.get_or_init(|| EnvSlowPathCache {
        initialized: AtomicBool::new(false),
        has_rules: AtomicBool::new(false),
        rules: Mutex::new(Vec::new()),
    })
}

/// 重新从进程环境变量 `TOOLS3000_SIMULATE_SLOW_PATH` 加载慢路径规则。
pub fn reload_simulated_slow_path_from_env() {
    let cache = env_slow_path_cache();
    let mut guard = match cache.rules.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    *guard = std::env::var(ENV_SIMULATE_SLOW_PATH)
        .ok()
        .map(|s| parse_simulated_slow_path_spec(&s))
        .unwrap_or_default();
    cache.has_rules.store(!guard.is_empty(), Ordering::Release);
    cache.initialized.store(true, Ordering::Release);
}

fn match_simulated_slow_path(path: &str, override_spec: Option<&str>) -> Option<(u32, String)> {
    if let Some(spec) = override_spec
        && !spec.is_empty()
    {
        let rules = parse_simulated_slow_path_spec(spec);
        let norm = to_lower_normalized_win_path(path);
        for rule in rules {
            if is_path_prefix_match_lower(&norm, &rule.prefix_lower) {
                return Some((rule.delay_ms, rule.prefix_lower));
            }
        }
        return None;
    }

    let cache = env_slow_path_cache();
    if !cache.initialized.load(Ordering::Acquire) {
        reload_simulated_slow_path_from_env();
    }
    if !cache.has_rules.load(Ordering::Acquire) {
        return None;
    }
    let norm = to_lower_normalized_win_path(path);
    let guard = match cache.rules.lock() {
        Ok(g) => g,
        Err(p) => p.into_inner(),
    };
    for rule in guard.iter() {
        if is_path_prefix_match_lower(&norm, &rule.prefix_lower) {
            return Some((rule.delay_ms, rule.prefix_lower.clone()));
        }
    }
    None
}

/// 安全路径探测选项。
pub struct SafeProbeOptions<'a> {
    pub timeout_ms: u32,
    pub allow_elevated_mapped_drive_fallback: bool,
    pub block_cloud_placeholder: bool,
    pub use_circuit_breaker: bool,
    pub breaker: Option<&'a NetworkPathCircuitBreaker>,
    pub simulated_slow_path_override: Option<&'a str>,
}

impl Default for SafeProbeOptions<'_> {
    fn default() -> Self {
        Self {
            timeout_ms: DEFAULT_NETWORK_PROBE_TIMEOUT_MS,
            allow_elevated_mapped_drive_fallback: true,
            block_cloud_placeholder: true,
            use_circuit_breaker: true,
            breaker: None,
            simulated_slow_path_override: None,
        }
    }
}

/// 安全路径探测结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafePathProbeResult {
    pub status: ProbeStatus,
    pub attributes: u32,
    pub media_class: PathMediaClass,
    pub resolved_path: String,
    pub is_directory: bool,
    pub is_cloud_placeholder: bool,
    pub from_circuit_breaker: bool,
    pub used_elevated_unc_fallback: bool,
    pub win32_error: u32,
    pub file_size: u64,
}

impl SafePathProbeResult {
    pub fn is_ok(&self) -> bool {
        self.status == ProbeStatus::Ok
    }

    pub fn is_accessible_file(&self) -> bool {
        self.status == ProbeStatus::Ok && !self.is_directory && !self.is_cloud_placeholder
    }

    pub fn is_accessible_directory(&self) -> bool {
        self.status == ProbeStatus::Ok && self.is_directory
    }

    pub fn is_network_failure(&self) -> bool {
        matches!(
            self.status,
            ProbeStatus::NetworkTimeout | ProbeStatus::CircuitOpen
        )
    }
}

fn map_win32_error_to_probe_status(err: u32) -> ProbeStatus {
    match err {
        2 | 3 | 15 | 123 | 161 => ProbeStatus::NotFound,
        5 | 32 | 1326 => ProbeStatus::AccessDenied,
        258 | 121 => ProbeStatus::NetworkTimeout,
        _ => ProbeStatus::Error,
    }
}

#[derive(Clone, Copy, Default)]
struct RawAttrSnapshot {
    attributes: u32,
    file_size: u64,
}

fn query_file_attributes_raw(path: &str) -> Result<RawAttrSnapshot, u32> {
    #[cfg(windows)]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::Storage::FileSystem::{
            GetFileAttributesExW, GetFileExInfoStandard, WIN32_FILE_ATTRIBUTE_DATA,
        };
        use windows::core::PCWSTR;

        let wide: Vec<u16> = OsStr::new(path)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut fad = WIN32_FILE_ATTRIBUTE_DATA::default();
        // SAFETY: wide 为以 NUL 结尾的有效 UTF-16 字符串，fad 大小与类型匹配 GetFileExInfoStandard。
        let ok = unsafe {
            GetFileAttributesExW(
                PCWSTR(wide.as_ptr()),
                GetFileExInfoStandard,
                (&mut fad as *mut WIN32_FILE_ATTRIBUTE_DATA).cast(),
            )
        };
        match ok {
            Ok(()) => Ok(RawAttrSnapshot {
                attributes: fad.dwFileAttributes,
                file_size: ((fad.nFileSizeHigh as u64) << 32) | (fad.nFileSizeLow as u64),
            }),
            Err(e) => Err((e.code().0 as u32) & 0xFFFF),
        }
    }
    #[cfg(not(windows))]
    {
        match std::fs::metadata(Path::new(path)) {
            Ok(meta) => Ok(RawAttrSnapshot {
                attributes: if meta.is_dir() { ATTR_DIRECTORY } else { 0x80 },
                file_size: meta.len(),
            }),
            Err(_) => Err(2),
        }
    }
}

fn finalize_probe_result(
    candidate: String,
    media: PathMediaClass,
    snap: RawAttrSnapshot,
    block_cloud: bool,
) -> SafePathProbeResult {
    let is_dir = (snap.attributes & ATTR_DIRECTORY) != 0;
    let is_cloud = !is_dir && is_cloud_placeholder_attributes(snap.attributes);
    let status = if is_cloud && block_cloud {
        ProbeStatus::CloudPlaceholderBlocked
    } else {
        ProbeStatus::Ok
    };
    SafePathProbeResult {
        status,
        attributes: snap.attributes,
        media_class: media,
        resolved_path: candidate,
        is_directory: is_dir,
        is_cloud_placeholder: is_cloud,
        from_circuit_breaker: false,
        used_elevated_unc_fallback: false,
        win32_error: 0,
        file_size: snap.file_size,
    }
}

static IN_FLIGHT_ASYNC_PROBES: AtomicUsize = AtomicUsize::new(0);

#[cfg(windows)]
fn cancel_thread_sync_io_best_effort(handle: *mut core::ffi::c_void) {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::core::{PCSTR, PCWSTR};

    if handle.is_null() {
        return;
    }
    type CancelSyncIoFn = unsafe extern "system" fn(*mut core::ffi::c_void) -> i32;
    static CANCEL_FN: OnceLock<Option<CancelSyncIoFn>> = OnceLock::new();
    let func = *CANCEL_FN.get_or_init(|| {
        let k32: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        // SAFETY: 标准查询已加载 kernel32.dll 导出符号 CancelSynchronousIo。
        let module = unsafe { GetModuleHandleW(PCWSTR(k32.as_ptr())) }.ok()?;
        let proc = unsafe { GetProcAddress(module, PCSTR(c"CancelSynchronousIo".as_ptr().cast())) }?;
        Some(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, CancelSyncIoFn>(proc) })
    });
    if let Some(f) = func {
        // SAFETY: handle 为正在执行同步 I/O 的 Win32 线程句柄。
        unsafe {
            let _ = f(handle);
        }
    }
}

fn probe_single_target(
    candidate: &str,
    media: PathMediaClass,
    opts: &SafeProbeOptions<'_>,
) -> SafePathProbeResult {
    let sim_match = match_simulated_slow_path(candidate, opts.simulated_slow_path_override);
    let needs_async = is_network_or_remote_media(media) || sim_match.is_some();

    if !needs_async {
        return match query_file_attributes_raw(candidate) {
            Ok(snap) => finalize_probe_result(
                candidate.to_string(),
                media,
                snap,
                opts.block_cloud_placeholder,
            ),
            Err(err) => SafePathProbeResult {
                status: map_win32_error_to_probe_status(err),
                attributes: INVALID_FILE_ATTRS,
                media_class: media,
                resolved_path: candidate.to_string(),
                is_directory: false,
                is_cloud_placeholder: false,
                from_circuit_breaker: false,
                used_elevated_unc_fallback: false,
                win32_error: err,
                file_size: 0,
            },
        };
    }

    let scope_key = if is_network_or_remote_media(media) {
        extract_network_scope_key(candidate)
    } else if let Some((_, ref prefix)) = sim_match {
        format!("sim:{prefix}")
    } else {
        String::new()
    };

    let breaker: &NetworkPathCircuitBreaker = match opts.breaker {
        Some(b) => b,
        None => NetworkPathCircuitBreaker::global(),
    };
    if opts.use_circuit_breaker && !scope_key.is_empty() {
        let (allowed, _) = breaker.try_acquire_probe(&scope_key);
        if !allowed {
            return SafePathProbeResult {
                status: ProbeStatus::CircuitOpen,
                attributes: INVALID_FILE_ATTRS,
                media_class: media,
                resolved_path: candidate.to_string(),
                is_directory: false,
                is_cloud_placeholder: false,
                from_circuit_breaker: true,
                used_elevated_unc_fallback: false,
                win32_error: 1231, // ERROR_NETWORK_UNREACHABLE
                file_size: 0,
            };
        }
    }

    // 有界在途异步探测限流守卫
    let mut prev = IN_FLIGHT_ASYNC_PROBES.load(Ordering::Acquire);
    loop {
        if prev >= MAX_IN_FLIGHT_ASYNC_PROBES {
            if opts.use_circuit_breaker && !scope_key.is_empty() {
                breaker.record_timeout(&scope_key);
            }
            return SafePathProbeResult {
                status: ProbeStatus::NetworkTimeout,
                attributes: INVALID_FILE_ATTRS,
                media_class: media,
                resolved_path: candidate.to_string(),
                is_directory: false,
                is_cloud_placeholder: false,
                from_circuit_breaker: false,
                used_elevated_unc_fallback: false,
                win32_error: 258, // WAIT_TIMEOUT
                file_size: 0,
            };
        }
        match IN_FLIGHT_ASYNC_PROBES.compare_exchange_weak(
            prev,
            prev + 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => break,
            Err(actual) => prev = actual,
        }
    }

    struct AsyncState {
        done: bool,
        cancel_requested: bool,
        result: Result<RawAttrSnapshot, u32>,
    }

    let state = Arc::new((
        Mutex::new(AsyncState {
            done: false,
            cancel_requested: false,
            result: Err(258),
        }),
        Condvar::new(),
    ));

    let worker_state = Arc::clone(&state);
    let candidate_owned = candidate.to_string();
    let sim_delay_ms = sim_match.as_ref().map(|(d, _)| *d).unwrap_or(0);

    let spawn_res = thread::Builder::new()
        .name("t3k-path-probe".to_string())
        .spawn(move || {
            struct DecrementGuard;
            impl Drop for DecrementGuard {
                fn drop(&mut self) {
                    IN_FLIGHT_ASYNC_PROBES.fetch_sub(1, Ordering::AcqRel);
                }
            }
            let _guard = DecrementGuard;

            if sim_delay_ms > 0 {
                let (m, cv) = &*worker_state;
                let guard = match m.lock() {
                    Ok(g) => g,
                    Err(p) => p.into_inner(),
                };
                let (mut guard, _) = cv
                    .wait_timeout_while(guard, Duration::from_millis(u64::from(sim_delay_ms)), |s| {
                        !s.cancel_requested
                    })
                    .unwrap_or_else(|e| e.into_inner());
                if guard.cancel_requested {
                    guard.result = Err(258);
                    guard.done = true;
                    cv.notify_all();
                    return;
                }
            }

            let probe_out = query_file_attributes_raw(&candidate_owned);
            let (m, cv) = &*worker_state;
            let mut guard = match m.lock() {
                Ok(g) => g,
                Err(p) => p.into_inner(),
            };
            guard.result = probe_out;
            guard.done = true;
            cv.notify_all();
        });

    let Ok(handle) = spawn_res else {
        IN_FLIGHT_ASYNC_PROBES.fetch_sub(1, Ordering::AcqRel);
        return SafePathProbeResult {
            status: ProbeStatus::Error,
            attributes: INVALID_FILE_ATTRS,
            media_class: media,
            resolved_path: candidate.to_string(),
            is_directory: false,
            is_cloud_placeholder: false,
            from_circuit_breaker: false,
            used_elevated_unc_fallback: false,
            win32_error: 8,
            file_size: 0,
        };
    };

    let wait_ms = u64::from(opts.timeout_ms.max(1));
    let (completed, outcome) = {
        let (m, cv) = &*state;
        let guard = match m.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let (mut guard, _) = cv
            .wait_timeout_while(guard, Duration::from_millis(wait_ms), |s| !s.done)
            .unwrap_or_else(|e| e.into_inner());
        if guard.done {
            (true, guard.result)
        } else {
            guard.cancel_requested = true;
            (false, Err(258))
        }
    };

    if completed {
        let _ = handle.join();
        return match outcome {
            Ok(snap) => {
                if opts.use_circuit_breaker && !scope_key.is_empty() {
                    breaker.record_success(&scope_key);
                }
                finalize_probe_result(
                    candidate.to_string(),
                    media,
                    snap,
                    opts.block_cloud_placeholder,
                )
            }
            Err(err) => {
                if opts.use_circuit_breaker && !scope_key.is_empty() {
                    breaker.record_network_error(&scope_key, err);
                }
                SafePathProbeResult {
                    status: map_win32_error_to_probe_status(err),
                    attributes: INVALID_FILE_ATTRS,
                    media_class: media,
                    resolved_path: candidate.to_string(),
                    is_directory: false,
                    is_cloud_placeholder: false,
                    from_circuit_breaker: false,
                    used_elevated_unc_fallback: false,
                    win32_error: err,
                    file_size: 0,
                }
            }
        };
    }

    // 超时后触发唤醒与内核 CancelSynchronousIo 最佳努力取消，15ms 宽限回收线程
    state.1.notify_all();
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        cancel_thread_sync_io_best_effort(handle.as_raw_handle());
    }
    let cancelled_cleanly = {
        let (m, cv) = &*state;
        let guard = match m.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        let (guard, _) = cv
            .wait_timeout_while(guard, Duration::from_millis(15), |s| !s.done)
            .unwrap_or_else(|e| e.into_inner());
        guard.done
    };
    if cancelled_cleanly {
        let _ = handle.join();
    } else {
        drop(handle);
    }

    if opts.use_circuit_breaker && !scope_key.is_empty() {
        breaker.record_timeout(&scope_key);
    }
    SafePathProbeResult {
        status: ProbeStatus::NetworkTimeout,
        attributes: INVALID_FILE_ATTRS,
        media_class: media,
        resolved_path: candidate.to_string(),
        is_directory: false,
        is_cloud_placeholder: false,
        from_circuit_breaker: false,
        used_elevated_unc_fallback: false,
        win32_error: 258,
        file_size: 0,
    }
}

/// 统一安全探测入口：0 I/O 拓扑分类 -> 云占位符零水合拦截 -> 熔断器保护 -> UAC 映射盘透明回退 UNC。
pub fn probe_path_safe(path: &Path, opts: &SafeProbeOptions<'_>) -> SafePathProbeResult {
    let raw = path.to_string_lossy();
    if raw.is_empty() {
        return SafePathProbeResult {
            status: ProbeStatus::NotFound,
            attributes: INVALID_FILE_ATTRS,
            media_class: PathMediaClass::Unknown,
            resolved_path: String::new(),
            is_directory: false,
            is_cloud_placeholder: false,
            from_circuit_breaker: false,
            used_elevated_unc_fallback: false,
            win32_error: 123,
            file_size: 0,
        };
    }

    let media = classify_path_media(&raw);
    let res = probe_single_target(&raw, media, opts);

    if !res.is_ok()
        && res.status != ProbeStatus::CloudPlaceholderBlocked
        && opts.allow_elevated_mapped_drive_fallback
        && !is_unc_path(&raw)
        && !is_wsl_path(&raw)
    {
        let eligible = extract_drive_letter(&raw).is_some()
            && matches!(res.win32_error, 2 | 3 | 15 | 53 | 64 | 1201);
        if eligible && let Some(unc_candidate) = try_resolve_elevated_mapped_drive_unc(&raw, false) {
            let mut unc_res = probe_single_target(&unc_candidate, PathMediaClass::NetworkUnc, opts);
            if unc_res.is_ok()
                || unc_res.status == ProbeStatus::CloudPlaceholderBlocked
                || unc_res.is_network_failure()
            {
                unc_res.used_elevated_unc_fallback = true;
                return unc_res;
            }
        }
    }

    res
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    #[test]
    fn cloud_placeholder_mask_blocks_all_three_flags_without_hydration() {
        assert_eq!(CLOUD_PLACEHOLDER_ATTR_MASK, 0x0044_1000);
        assert!(is_cloud_placeholder_attributes(0x0000_1000));
        assert!(is_cloud_placeholder_attributes(0x0004_0000));
        assert!(is_cloud_placeholder_attributes(0x0040_0000));
        assert!(!is_cloud_placeholder_attributes(0x0000_0020)); // ARCHIVE
        assert!(!is_cloud_placeholder_attributes(u32::MAX));

        assert!(!is_safe_to_read_file_content_attributes(0x0040_0000));
        assert!(!is_safe_to_read_file_content_attributes(ATTR_DIRECTORY));
        assert!(is_safe_to_read_file_content_attributes(0x0000_0020));
    }

    #[test]
    fn zero_io_topology_and_mapped_drive_rewrite() {
        assert!(is_unc_path(r"\\nas01\share\doc.txt"));
        assert!(is_unc_path(r"\\?\UNC\nas01\share\doc.txt"));
        assert!(!is_unc_path(r"\\?\C:\Windows\System32"));
        assert!(!is_unc_path(r"\\.\PhysicalDrive0"));

        assert!(is_wsl_path(r"\\wsl$\Ubuntu\home\user"));
        assert!(is_wsl_path(r"\\wsl.localhost\Debian\etc"));
        assert!(!is_wsl_path(r"\\nas\wsl$\share"));

        assert!(has_valid_unc_share_syntax(r"\\nas\share"));
        assert!(!has_valid_unc_share_syntax(r"\\nas\"));

        assert_eq!(extract_drive_letter(r"z:\work\a.txt"), Some('Z'));
        assert_eq!(extract_drive_letter(r"\\?\D:\data"), Some('D'));
        assert_eq!(extract_drive_letter("http://example.com"), None);
        assert_eq!(extract_drive_letter("C:relative.txt"), None);

        assert_eq!(
            extract_network_scope_key(r"\\NAS01\TeamShare\Sub\a.txt"),
            r"\\nas01\teamshare"
        );
        assert_eq!(extract_network_scope_key(r"Z:\folder\a.txt"), "z:");

        assert_eq!(
            rewrite_mapped_drive_to_unc(r"Z:\docs\report.pdf", r"\\nas\team\"),
            Some(r"\\nas\team\docs\report.pdf".to_string())
        );
        assert_eq!(
            rewrite_mapped_drive_to_unc(r"\\?\Z:\", r"\\?\UNC\nas\team"),
            Some(r"\\nas\team".to_string())
        );
    }

    #[test]
    fn circuit_breaker_transitions_cooldown_single_probe_and_lru_256() {
        let now = Arc::new(AtomicU64::new(1_000));
        let now_clone = Arc::clone(&now);
        let breaker = NetworkPathCircuitBreaker::with_clock(
            CircuitBreakerConfig {
                timeout_failure_threshold: 1,
                network_error_failure_threshold: 2,
                cooldown_ms: 30_000,
                max_tracked_scopes: MAX_CIRCUIT_TRACKED_SCOPES,
            },
            move || now_clone.load(Ordering::Relaxed),
        );

        let scope = r"\\offline-nas\share";
        assert_eq!(breaker.try_acquire_probe(scope), (true, CircuitState::Closed));

        // 单次超时触发 Open
        breaker.record_timeout(scope);
        assert_eq!(breaker.inspect_state(scope), CircuitState::Open);
        assert_eq!(breaker.try_acquire_probe(scope), (false, CircuitState::Open));

        // 29.9s 仍在冷却期
        now.store(30_999, Ordering::Relaxed);
        assert_eq!(breaker.try_acquire_probe(scope), (false, CircuitState::Open));

        // 满 30s 自动升为 HalfOpen，仅放行 1 枚试探针
        now.store(31_000, Ordering::Relaxed);
        assert_eq!(
            breaker.try_acquire_probe(scope),
            (true, CircuitState::HalfOpen)
        );
        assert_eq!(
            breaker.try_acquire_probe(scope),
            (false, CircuitState::Open)
        );

        // 探针成功后恢复 Closed
        breaker.record_success(scope);
        assert_eq!(breaker.inspect_state(scope), CircuitState::Closed);

        // 验证 256 桶 LRU 上限不无限膨胀
        for i in 0..300u64 {
            now.store(40_000 + i, Ordering::Relaxed);
            breaker.record_timeout(&format!(r"\\host-{i}\share"));
        }
        assert_eq!(breaker.tracked_scope_count(), MAX_CIRCUIT_TRACKED_SCOPES);
    }

    #[test]
    fn chaos_slow_path_triggers_timeout_and_trips_circuit_breaker() {
        let dir = std::env::temp_dir();
        let dir_str = dir.to_string_lossy().to_string();
        let spec = format!("{dir_str}|2000");

        let now = Arc::new(AtomicU64::new(100));
        let now_c = Arc::clone(&now);
        let breaker = NetworkPathCircuitBreaker::with_clock(
            CircuitBreakerConfig::default(),
            move || now_c.load(Ordering::Relaxed),
        );

        let opts = SafeProbeOptions {
            timeout_ms: 40,
            use_circuit_breaker: true,
            breaker: Some(&breaker),
            simulated_slow_path_override: Some(&spec),
            ..SafeProbeOptions::default()
        };

        let first = probe_path_safe(&dir, &opts);
        assert_eq!(first.status, ProbeStatus::NetworkTimeout);

        // 熔断器已经跳闸，第二次必须 0ms 直接返回 CircuitOpen
        let second = probe_path_safe(&dir, &opts);
        assert_eq!(second.status, ProbeStatus::CircuitOpen);
        assert!(second.from_circuit_breaker);
    }
}
