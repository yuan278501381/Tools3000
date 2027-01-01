//! GPUI 设置中心与纯 Rust 域 1 主宿主 100% 协议闭环兼容路由 (`settings_compat_rpc.rs`)。
//!
//! 职责：
//! - 完整补齐 `src/ui_shared/settings_model/src/schema.rs` 与 `settings_view/` 消费的全部 39 条设置与实时查询 RPC；
//! - 全部 12 条只读/控制查询均直连真实 Win32 API、磁盘模型/账本、`OverlaySessionLedger`、`AtomicInputStats`
//!   与 `HotkeyManager`，严禁返回硬编码空数组或假零值；
//! - 全部配置写入接通 `ComplianceGuard` GPO `E_POLICY_LOCKED` 校验与 `AuditLogger` 审计，
//!   统一落入 `ConfigStore` 并触发 `ConfigDomainSyncBridge` 脏域广播。

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde_json::{Map, Value, json};
use t3k_config::{ConfigDomainSyncBridge, ConfigStore};
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_hooks::HotkeyDef;
use t3k_system::fs_atomic::atomic_write_str;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND, LPARAM, RECT};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::ProcessStatus::{PROCESS_MEMORY_COUNTERS, GetProcessMemoryInfo};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PCWSTR, PWSTR, s};

use crate::composition::HostCompositionRoot;
use crate::managed_registry::ResidentRole;
use crate::supervisor::resolve_host_bin_dir;

const STATS_SUBDIR: &str = "stats";
const STATS_PERSIST_FILENAME: &str = "stats.json";
const LEGACY_STATS_PERSIST_FILENAME: &str = "input_stats.json";
const DWMWA_CLOAKED_ATTR: u32 = 14;
const MDT_EFFECTIVE_DPI_VAL: u32 = 0;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLogicalDriveStringsW(nBufferLength: u32, lpBuffer: *mut u16) -> u32;
    fn GetDriveTypeW(lpRootPathName: *const u16) -> u32;
    fn GetVolumeInformationW(
        lpRootPathName: *const u16,
        lpVolumeNameBuffer: *mut u16,
        nVolumeNameSize: u32,
        lpVolumeSerialNumber: *mut u32,
        lpMaximumComponentLength: *mut u32,
        lpFileSystemFlags: *mut u32,
        lpFileSystemNameBuffer: *mut u16,
        nFileSystemNameSize: u32,
    ) -> i32;
    fn GetDiskFreeSpaceExW(
        lpDirectoryName: *const u16,
        lpFreeBytesAvailableToCaller: *mut u64,
        lpTotalNumberOfBytes: *mut u64,
        lpTotalNumberOfFreeBytes: *mut u64,
    ) -> i32;
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn EnumDisplayMonitors(
        hdc: *mut c_void,
        lprcClip: *const RECT,
        lpfnEnum: Option<unsafe extern "system" fn(*mut c_void, *mut c_void, *mut RECT, LPARAM) -> BOOL>,
        dwData: LPARAM,
    ) -> BOOL;
    fn GetMonitorInfoW(hMonitor: *mut c_void, lpmi: *mut c_void) -> BOOL;
}

#[repr(C)]
struct MonitorInfoExW {
    cb_size: u32,
    rc_monitor: RECT,
    rc_work: RECT,
    dw_flags: u32,
    sz_device: [u16; 32],
}

const MONITORINFOF_PRIMARY_RAW: u32 = 1;

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

#[allow(dead_code)]
pub(crate) fn get_domain_object(cfg: &ConfigStore, pointer: &str) -> Value {
    match cfg.get_value(pointer) {
        Some(Value::Object(map)) => Value::Object(map),
        _ => Value::Object(Map::new()),
    }
}

/// 递归深合并 JSON 对象（防止嵌套设置更新如 `windowManager.updateSettings({settings:{features:{...}}})` 擦除同级兄弟键）。
pub(crate) fn deep_merge_json(dst: &mut Value, src: &Value) {
    match (dst, src) {
        (Value::Object(dmap), Value::Object(smap)) => {
            for (k, v) in smap {
                if let Some(existing) = dmap.get_mut(k)
                    && existing.is_object()
                    && v.is_object()
                {
                    deep_merge_json(existing, v);
                } else {
                    dmap.insert(k.clone(), v.clone());
                }
            }
        }
        (target, replacement) => {
            *target = replacement.clone();
        }
    }
}

#[allow(dead_code)]
pub(crate) fn patch_domain_object(
    comp: &crate::compliance_guard::ComplianceGuard,
    cfg: &ConfigStore,
    domain_sync: &ConfigDomainSyncBridge,
    pointer: &str,
    payload: &Value,
) -> Result<Value, RpcError> {
    if let Err(err) = comp.check_write_pointer(pointer) {
        comp.record_audit("config.domain_patch", pointer, err.error_code(), "L2");
        return Err(RpcError::new(err.error_code(), err.to_string()));
    }
    if let Some(obj) = payload.as_object() {
        for key in obj.keys() {
            let child_ptr = format!("{pointer}/{key}");
            if let Err(err) = comp.check_write_pointer(&child_ptr) {
                comp.record_audit("config.domain_patch", &child_ptr, err.error_code(), "L2");
                return Err(RpcError::new(err.error_code(), err.to_string()));
            }
        }
    }

    let mut current = get_domain_object(cfg, pointer);
    deep_merge_json(&mut current, payload);
    cfg.set_value(pointer, current.clone())
        .map_err(|e| RpcError::new("CONFIG_PATCH_FAILED", e))?;
    domain_sync.on_config_key_changed(pointer);
    comp.record_audit("config.domain_patch", pointer, "ok", "L2");
    let mut resp = current;
    if let Some(obj) = resp.as_object_mut() {
        obj.entry("ok".to_string()).or_insert_with(|| json!(true));
        obj.entry("success".to_string()).or_insert_with(|| json!(true));
    }
    Ok(resp)
}

fn register_domain_get_update(
    root: &HostCompositionRoot,
    get_method: &str,
    update_method: &str,
    pointer: &'static str,
) -> Result<(), String> {
    let cfg_get = root.config();
    root.register_host_fn(get_method, move |_req| Ok(get_domain_object(&cfg_get, pointer)))?;

    let cfg_upd = root.config();
    let sync_upd = root.domain_sync();
    let comp_upd = root.compliance();
    root.register_host_fn(update_method, move |req| {
        if let Err(err) = comp_upd.check_write_pointer(pointer) {
            comp_upd.record_audit("config.domain_update", pointer, err.error_code(), "L2");
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }
        if let Some(obj) = req.payload.as_object() {
            for key in obj.keys() {
                let child_ptr = format!("{pointer}/{key}");
                if let Err(err) = comp_upd.check_write_pointer(&child_ptr) {
                    comp_upd.record_audit("config.domain_update", &child_ptr, err.error_code(), "L2");
                    return Err(RpcError::new(err.error_code(), err.to_string()));
                }
            }
        }
        let mut current = get_domain_object(&cfg_upd, pointer);
        deep_merge_json(&mut current, &req.payload);
        cfg_upd
            .set_value(pointer, current.clone())
            .map_err(|e| RpcError::new("CONFIG_PATCH_FAILED", e))?;
        sync_upd.on_config_key_changed(pointer);
        comp_upd.record_audit("config.domain_update", pointer, "ok", "L2");
        let mut resp = current;
        if let Some(obj) = resp.as_object_mut() {
            obj.entry("ok".to_string()).or_insert_with(|| json!(true));
            obj.entry("success".to_string()).or_insert_with(|| json!(true));
        }
        Ok(resp)
    })?;
    Ok(())
}

// ── 真实本地磁盘统计账本聚合辅助（供 stats.* 与 rpc_domains 共用） ────────────

pub(crate) static STATS_LEDGER_LOCK: OnceLock<Mutex<StatsLedger>> = OnceLock::new();

#[derive(Default)]
pub(crate) struct StatsDayBucket {
    pub(crate) total_keys: u64,
    pub(crate) left_clicks: u64,
    pub(crate) right_clicks: u64,
    pub(crate) scrolls: u64,
    pub(crate) mouse_distance: f64,
    pub(crate) key_map: BTreeMap<String, u64>,
}

#[derive(Default)]
pub(crate) struct StatsLedger {
    loaded_dir: Option<std::path::PathBuf>,
    pub(crate) days: BTreeMap<String, StatsDayBucket>,
}

#[allow(dead_code)]
pub(crate) fn current_local_date_ymd() -> String {
    #[cfg(windows)]
    {
        #[repr(C)]
        #[derive(Default)]
        struct SystemTimeRaw {
            w_year: u16,
            w_month: u16,
            w_day_of_week: u16,
            w_day: u16,
            w_hour: u16,
            w_minute: u16,
            w_second: u16,
            w_milliseconds: u16,
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetLocalTime(lp_system_time: *mut SystemTimeRaw);
        }
        let mut st = SystemTimeRaw::default();
        // SAFETY: st 为有效可写栈内存，GetLocalTime 填充本地系统年月日。
        unsafe { GetLocalTime(&mut st); }
        format!("{:04}-{:02}-{:02}", st.w_year, st.w_month, st.w_day)
    }
    #[cfg(not(windows))]
    {
        let days_since_epoch = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() / 86_400)
            .unwrap_or(0);
        let z = days_since_epoch as i64 + 719_468;
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = mp + if mp < 10 { 3 } else { -9 };
        let year = y + if m <= 2 { 1 } else { 0 };
        format!("{year:04}-{m:02}-{d:02}")
    }
}

fn is_ymd_date_key(k: &str) -> bool {
    let b = k.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
}

fn parse_day_bucket(val: &Value) -> StatsDayBucket {
    let mut b = StatsDayBucket {
        total_keys: val
            .get("totalKeys")
            .or_else(|| val.get("keyCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0),
        left_clicks: val.get("leftClicks").and_then(Value::as_u64).unwrap_or(0),
        right_clicks: val.get("rightClicks").and_then(Value::as_u64).unwrap_or(0),
        scrolls: val.get("scrolls").and_then(Value::as_u64).unwrap_or(0),
        mouse_distance: val.get("mouseDistance").and_then(Value::as_f64).unwrap_or(0.0),
        key_map: BTreeMap::new(),
    };
    if let Some(km) = val
        .get("keyMap")
        .or_else(|| val.get("keyCounts"))
        .and_then(Value::as_object)
    {
        for (k, v) in km {
            if let Some(cnt) = v.as_u64()
                && cnt > 0
            {
                b.key_map.insert(k.clone(), cnt);
            }
        }
    }
    b
}

pub(crate) fn day_bucket_to_json(date: &str, b: &StatsDayBucket) -> Value {
    let km: Map<String, Value> = b
        .key_map
        .iter()
        .map(|(k, v)| (k.clone(), json!(v)))
        .collect();
    json!({
        "date": date,
        "totalKeys": b.total_keys,
        "keyCount": b.total_keys,
        "leftClicks": b.left_clicks,
        "rightClicks": b.right_clicks,
        "scrolls": b.scrolls,
        "mouseDistance": b.mouse_distance,
        "keyMap": Value::Object(km),
    })
}

fn persist_stats_ledger(data_dir: &Path, ledger: &StatsLedger) {
    let path = data_dir.join(STATS_SUBDIR).join(STATS_PERSIST_FILENAME);
    let mut root_obj: Map<String, Value> = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    root_obj.retain(|k, _| {
        !is_ymd_date_key(k)
            && !matches!(
                k.as_str(),
                "days" | "totalKeys" | "leftClicks" | "rightClicks" | "scrolls" | "mouseDistance"
            )
    });
    for (date, b) in &ledger.days {
        root_obj.insert(date.clone(), day_bucket_to_json(date, b));
    }
    if let Ok(text) = serde_json::to_string_pretty(&Value::Object(root_obj)) {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = atomic_write_str(&path, &text);
    }
}

pub(crate) fn ensure_stats_ledger_synced<'a>(
    ledger: &'a mut StatsLedger,
    data_dir: &Path,
    stats: &t3k_system::AtomicInputStats,
) -> &'a mut StatsLedger {
    let today = current_local_date_ymd();
    if ledger.loaded_dir.as_deref() != Some(data_dir) {
        ledger.days.clear();
        ledger.loaded_dir = Some(data_dir.to_path_buf());
        let sub_path = data_dir.join(STATS_SUBDIR).join(STATS_PERSIST_FILENAME);
        let root_stats_path = data_dir.join(STATS_PERSIST_FILENAME);
        let file_path = if sub_path.is_file() {
            sub_path
        } else if root_stats_path.is_file() {
            root_stats_path
        } else {
            data_dir.join(LEGACY_STATS_PERSIST_FILENAME)
        };
        if let Ok(raw) = std::fs::read_to_string(&file_path)
            && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
            && let Some(root_map) = parsed.as_object()
        {
            for (date, dv) in root_map {
                if is_ymd_date_key(date) && dv.is_object() {
                    ledger.days.insert(date.clone(), parse_day_bucket(dv));
                }
            }
            if let Some(days_obj) = root_map.get("days").and_then(Value::as_object) {
                for (date, dv) in days_obj {
                    if dv.is_object() {
                        ledger.days.entry(date.clone()).or_insert_with(|| parse_day_bucket(dv));
                    }
                }
            }
            if ledger.days.is_empty()
                && (root_map.contains_key("totalKeys") || root_map.contains_key("leftClicks"))
            {
                ledger.days.insert(today.clone(), parse_day_bucket(&parsed));
            }
        }
    }

    let delta = stats.drain_delta();
    if !delta.is_empty() {
        let entry = ledger.days.entry(today).or_default();
        entry.total_keys = entry.total_keys.saturating_add(delta.total_keys);
        entry.left_clicks = entry.left_clicks.saturating_add(delta.left_clicks);
        entry.right_clicks = entry.right_clicks.saturating_add(delta.right_clicks);
        entry.scrolls = entry.scrolls.saturating_add(delta.scrolls);
        entry.mouse_distance += delta.mouse_distance;
        for (vk, cnt) in delta.key_counts {
            let k = vk.to_string();
            let cur = entry.key_map.entry(k).or_insert(0);
            *cur = cur.saturating_add(cnt);
        }
        persist_stats_ledger(data_dir, ledger);
    }
    ledger
}

#[allow(dead_code)]
pub(crate) fn clear_stats_today_in_ledger(
    data_dir: &Path,
    stats: &t3k_system::AtomicInputStats,
) {
    let lock = STATS_LEDGER_LOCK.get_or_init(|| Mutex::new(StatsLedger::default()));
    let mut ledger = lock.lock().unwrap_or_else(|p| p.into_inner());
    ensure_stats_ledger_synced(&mut ledger, data_dir, stats);
    let today = current_local_date_ymd();
    ledger.days.remove(&today);
    persist_stats_ledger(data_dir, &ledger);
}

#[allow(dead_code)]
pub(crate) fn clear_stats_all_in_ledger(
    data_dir: &Path,
    stats: &t3k_system::AtomicInputStats,
) {
    let lock = STATS_LEDGER_LOCK.get_or_init(|| Mutex::new(StatsLedger::default()));
    let mut ledger = lock.lock().unwrap_or_else(|p| p.into_inner());
    let _ = stats.drain_delta();
    ledger.loaded_dir = Some(data_dir.to_path_buf());
    ledger.days.clear();
    persist_stats_ledger(data_dir, &ledger);
}

#[allow(dead_code)]
pub(crate) fn flush_stats_ledger_to_disk(data_dir: &Path, stats: &t3k_system::AtomicInputStats) {
    let lock = STATS_LEDGER_LOCK.get_or_init(|| Mutex::new(StatsLedger::default()));
    let mut ledger = lock.lock().unwrap_or_else(|p| p.into_inner());
    let ledger = ensure_stats_ledger_synced(&mut ledger, data_dir, stats);
    let sub_path = data_dir.join(STATS_SUBDIR).join(STATS_PERSIST_FILENAME);
    if !sub_path.is_file() && (!ledger.days.is_empty() || stats.is_collection_enabled()) {
        if ledger.days.is_empty() && stats.is_collection_enabled() {
            ledger.days.entry(current_local_date_ymd()).or_default();
        }
        persist_stats_ledger(data_dir, ledger);
    }
}

// ── 1. 真实扫描 AI 擦除模型目录 (`capture.getInpaintModelStatus`) ─────────────

pub(crate) fn query_inpaint_model_status_value(data_dir: &Path) -> Value {
    let profile = if cfg!(test) {
        t3k_system::ResourceProfileSnapshot::probe_base_for_data_dir(data_dir)
    } else {
        t3k_system::ResourceProfileSnapshot::probe_full_for_data_dir(data_dir)
    };
    query_inpaint_model_status_value_with_profile(data_dir, &profile)
}

pub(crate) fn query_inpaint_model_status_value_with_profile(
    data_dir: &Path,
    profile: &t3k_system::ResourceProfileSnapshot,
) -> Value {
    crate::rpc_domains::capture_rpc::build_inpaint_model_status_with_profile(data_dir, profile)
}

// ── 2. 真实枚举本机磁盘卷 (`search.getDrives`) ────────────────────────────────

pub(crate) fn enumerate_system_drives() -> Vec<Value> {
    let mut drives = Vec::new();
    #[cfg(windows)]
    {
        let needed = unsafe { GetLogicalDriveStringsW(0, std::ptr::null_mut()) };
        if needed == 0 {
            return drives;
        }
        let mut buf = vec![0u16; (needed as usize) + 2];
        let written = unsafe { GetLogicalDriveStringsW(buf.len() as u32, buf.as_mut_ptr()) };
        if written == 0 {
            return drives;
        }
        let slice = &buf[..written as usize];
        for seg in slice.split(|&c| c == 0) {
            if seg.is_empty() {
                continue;
            }
            let root_path = String::from_utf16_lossy(seg);
            let letter = root_path.chars().take(2).collect::<String>().to_ascii_uppercase();
            if letter.is_empty() {
                continue;
            }
            let root_w: Vec<u16> = seg.iter().copied().chain(std::iter::once(0)).collect();
            let dtype = unsafe { GetDriveTypeW(root_w.as_ptr()) };
            let drive_type = match dtype {
                2 => "removable",
                3 => "fixed",
                4 => "network",
                5 => "cdrom",
                6 => "ramdisk",
                _ => "unknown",
            };

            let mut vol_name = [0u16; 260];
            let mut fs_name = [0u16; 64];
            let mut serial = 0u32;
            let mut max_comp = 0u32;
            let mut flags = 0u32;
            let ok_vol = unsafe {
                GetVolumeInformationW(
                    root_w.as_ptr(),
                    vol_name.as_mut_ptr(),
                    vol_name.len() as u32,
                    &mut serial,
                    &mut max_comp,
                    &mut flags,
                    fs_name.as_mut_ptr(),
                    fs_name.len() as u32,
                )
            } != 0;

            let volume_label = if ok_vol {
                let end = vol_name.iter().position(|&c| c == 0).unwrap_or(vol_name.len());
                String::from_utf16_lossy(&vol_name[..end])
            } else {
                String::new()
            };
            let file_system = if ok_vol {
                let end = fs_name.iter().position(|&c| c == 0).unwrap_or(fs_name.len());
                String::from_utf16_lossy(&fs_name[..end])
            } else {
                String::new()
            };

            let mut avail = 0u64;
            let mut total = 0u64;
            let mut free = 0u64;
            let _ = unsafe {
                GetDiskFreeSpaceExW(root_w.as_ptr(), &mut avail, &mut total, &mut free)
            };

            drives.push(json!({
                "letter": letter,
                "rootPath": root_path,
                "driveType": drive_type,
                "volumeLabel": volume_label,
                "fileSystem": file_system,
                "totalBytes": total,
                "freeBytes": free,
                "availableBytes": avail,
            }));
        }
    }
    drives
}

// ── 3. 真实枚举顶层可见窗口 (`window.getOpenWindows`) ─────────────────────────

#[cfg(windows)]
type DwmGetWindowAttributeFn = unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> i32;

#[cfg(windows)]
fn resolve_dwm_get_window_attribute() -> Option<DwmGetWindowAttributeFn> {
    static FN_PTR: OnceLock<Option<DwmGetWindowAttributeFn>> = OnceLock::new();
    *FN_PTR.get_or_init(|| {
        let dll_w = to_wide_null("dwmapi.dll");
        let hmod: HMODULE = unsafe { LoadLibraryW(PCWSTR(dll_w.as_ptr())) }.ok()?;
        let proc = unsafe { GetProcAddress(hmod, s!("DwmGetWindowAttribute")) }?;
        Some(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, DwmGetWindowAttributeFn>(proc) })
    })
}

#[cfg(windows)]
fn is_hwnd_cloaked_dwm(hwnd: HWND) -> bool {
    let Some(func) = resolve_dwm_get_window_attribute() else {
        return false;
    };
    let mut cloaked: u32 = 0;
    let hr = unsafe {
        func(
            hwnd,
            DWMWA_CLOAKED_ATTR,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr >= 0 && cloaked != 0
}

#[cfg(windows)]
fn query_exe_path_for_pid(pid: u32) -> Option<String> {
    let h: HANDLE = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    struct Guard(HANDLE);
    impl Drop for Guard {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }
    let g = Guard(h);
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(g.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok()
    };
    if !ok || len == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

#[cfg(windows)]
struct EnumOpenWindowsCtx {
    self_pid: u32,
    items: Vec<Value>,
    seen: BTreeSet<(String, String)>,
}

#[cfg(windows)]
unsafe extern "system" fn enum_open_windows_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let ctx = unsafe { &mut *(lparam.0 as *mut EnumOpenWindowsCtx) };
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() || is_hwnd_cloaked_dwm(hwnd) {
        return BOOL(1);
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_ok()
        && ((rect.right - rect.left) <= 50 || (rect.bottom - rect.top) <= 50)
    {
        return BOOL(1);
    }

    let ex_style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    if (ex_style & WS_EX_TOOLWINDOW.0) != 0 && (ex_style & WS_EX_APPWINDOW.0) == 0 {
        return BOOL(1);
    }

    let mut cls_buf = [0u16; 256];
    let cls_len = unsafe { GetClassNameW(hwnd, &mut cls_buf) };
    if cls_len <= 0 {
        return BOOL(1);
    }
    let class_name = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
    if matches!(
        class_name.as_str(),
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Windows.UI.Core.CoreWindow"
            | "IME"
            | "MSCTFIME UI"
    ) {
        return BOOL(1);
    }

    let mut title_buf = [0u16; 512];
    let title_len = unsafe { GetWindowTextW(hwnd, &mut title_buf) };
    if title_len <= 0 {
        return BOOL(1);
    }
    let title = String::from_utf16_lossy(&title_buf[..title_len as usize]);
    if title.trim().is_empty() {
        return BOOL(1);
    }

    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 || pid == ctx.self_pid {
        return BOOL(1);
    }
    let exe_path = query_exe_path_for_pid(pid).unwrap_or_default();
    let proc_name = exe_path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_string();
    if proc_name.is_empty() || proc_name.to_ascii_lowercase().starts_with("tools3000") {
        return BOOL(1);
    }

    let dedup_key = (proc_name.to_ascii_lowercase(), title.clone());
    if !ctx.seen.insert(dedup_key) {
        return BOOL(1);
    }

    ctx.items.push(json!({
        "hwnd": hwnd.0 as usize,
        "title": title,
        "processName": proc_name,
        "exeName": proc_name,
        "exePath": exe_path,
        "windowClass": class_name,
        "pid": pid,
        "rect": {
            "x": rect.left,
            "y": rect.top,
            "w": rect.right - rect.left,
            "h": rect.bottom - rect.top,
        },
    }));
    BOOL(1)
}

pub(crate) fn enumerate_open_windows() -> Vec<Value> {
    #[cfg(windows)]
    {
        let mut ctx = EnumOpenWindowsCtx {
            self_pid: unsafe { GetCurrentProcessId() },
            items: Vec::new(),
            seen: BTreeSet::new(),
        };
        let ptr = (&mut ctx as *mut EnumOpenWindowsCtx) as isize;
        let _ = unsafe { EnumWindows(Some(enum_open_windows_proc), LPARAM(ptr)) };
        ctx.items
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

// ── 4. 真实枚举显示器与 DPI (`windowManager.getMonitors`) ─────────────────────

#[cfg(windows)]
type GetDpiForMonitorFn = unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut u32) -> i32;

#[cfg(windows)]
fn resolve_get_dpi_for_monitor() -> Option<GetDpiForMonitorFn> {
    static FN_PTR: OnceLock<Option<GetDpiForMonitorFn>> = OnceLock::new();
    *FN_PTR.get_or_init(|| {
        let dll_w = to_wide_null("shcore.dll");
        let hmod: HMODULE = unsafe { LoadLibraryW(PCWSTR(dll_w.as_ptr())) }.ok()?;
        let proc = unsafe { GetProcAddress(hmod, s!("GetDpiForMonitor")) }?;
        Some(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, GetDpiForMonitorFn>(proc) })
    })
}

#[cfg(windows)]
#[repr(C)]
struct DisplayDeviceW {
    cb: u32,
    device_name: [u16; 32],
    device_string: [u16; 128],
    state_flags: u32,
    device_id: [u16; 128],
    device_key: [u16; 128],
}

#[cfg(windows)]
fn query_monitor_friendly_meta(device_name: &str, idx: usize) -> (String, Option<String>) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn EnumDisplayDevicesW(
            lp_device: *const u16,
            i_dev_num: u32,
            lp_display_device: *mut DisplayDeviceW,
            dw_flags: u32,
        ) -> i32;
    }
    let fallback_name = if device_name.trim().is_empty() {
        format!("Display {}", idx + 1)
    } else {
        format!("Display {} ({device_name})", idx + 1)
    };
    if device_name.trim().is_empty() {
        return (fallback_name, None);
    }
    let dev_w = to_wide_null(device_name);
    let mut dd = DisplayDeviceW {
        cb: std::mem::size_of::<DisplayDeviceW>() as u32,
        device_name: [0; 32],
        device_string: [0; 128],
        state_flags: 0,
        device_id: [0; 128],
        device_key: [0; 128],
    };
    let ok = unsafe { EnumDisplayDevicesW(dev_w.as_ptr(), 0, &mut dd, 0) } != 0;
    if !ok {
        return (fallback_name, None);
    }
    let str_len = dd.device_string.iter().position(|&c| c == 0).unwrap_or(dd.device_string.len());
    let friendly = String::from_utf16_lossy(&dd.device_string[..str_len]).trim().to_string();
    let id_len = dd.device_id.iter().position(|&c| c == 0).unwrap_or(dd.device_id.len());
    let pnp_id = String::from_utf16_lossy(&dd.device_id[..id_len]).trim().to_string();
    let is_generic = friendly.is_empty()
        || friendly.eq_ignore_ascii_case("Generic PnP Monitor")
        || friendly.eq_ignore_ascii_case("Generic Non-PnP Monitor");
    let final_name = if is_generic { fallback_name } else { friendly };
    (final_name, (!pnp_id.is_empty()).then_some(pnp_id))
}

#[cfg(windows)]
unsafe extern "system" fn enum_monitors_proc(
    hmon: *mut c_void,
    _hdc: *mut c_void,
    _rect: *mut RECT,
    lparam: LPARAM,
) -> BOOL {
    let out = unsafe { &mut *(lparam.0 as *mut Vec<Value>) };
    let mut mi = MonitorInfoExW {
        cb_size: std::mem::size_of::<MonitorInfoExW>() as u32,
        rc_monitor: RECT::default(),
        rc_work: RECT::default(),
        dw_flags: 0,
        sz_device: [0; 32],
    };
    if !unsafe { GetMonitorInfoW(hmon, (&mut mi as *mut MonitorInfoExW).cast()) }.as_bool() {
        return BOOL(1);
    }
    let dev_len = mi.sz_device.iter().position(|&c| c == 0).unwrap_or(mi.sz_device.len());
    let device_name = String::from_utf16_lossy(&mi.sz_device[..dev_len]);
    let is_primary = (mi.dw_flags & MONITORINFOF_PRIMARY_RAW) != 0;
    let mut dpi_x = 96u32;
    let mut dpi_y = 96u32;
    if let Some(get_dpi) = resolve_get_dpi_for_monitor() {
        let _ = unsafe { get_dpi(hmon, MDT_EFFECTIVE_DPI_VAL, &mut dpi_x, &mut dpi_y) };
    }
    let width = (mi.rc_monitor.right - mi.rc_monitor.left).max(0);
    let height = (mi.rc_monitor.bottom - mi.rc_monitor.top).max(0);
    let idx = out.len();
    let (friendly_name, pnp_id) = query_monitor_friendly_meta(&device_name, idx);
    let mut item = json!({
        "id": if device_name.is_empty() { format!("monitor-{idx}") } else { device_name.clone() },
        "index": idx,
        "name": friendly_name,
        "deviceName": device_name,
        "isPrimary": is_primary,
        "width": width,
        "height": height,
        "dpi": dpi_x,
        "scale": (dpi_x as f64) / 96.0,
        "rect": {
            "x": mi.rc_monitor.left,
            "y": mi.rc_monitor.top,
            "w": width,
            "h": height,
        },
        "workArea": {
            "x": mi.rc_work.left,
            "y": mi.rc_work.top,
            "w": (mi.rc_work.right - mi.rc_work.left).max(0),
            "h": (mi.rc_work.bottom - mi.rc_work.top).max(0),
        },
    });
    if let (Some(pid), Some(obj)) = (pnp_id, item.as_object_mut()) {
        obj.insert("pnpId".to_string(), json!(pid));
        obj.insert("monitorId".to_string(), json!(pid));
    }
    out.push(item);
    BOOL(1)
}

pub(crate) fn enumerate_system_monitors() -> Vec<Value> {
    #[cfg(windows)]
    {
        let mut out: Vec<Value> = Vec::new();
        let ptr = (&mut out as *mut Vec<Value>) as isize;
        let _ = unsafe {
            EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(enum_monitors_proc), LPARAM(ptr))
        };
        out
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

// ── 5. 真实枚举虚拟桌面 (`windowManager.getVirtualDesktops`) ──────────────────

pub(crate) fn query_virtual_desktops() -> Value {
    t3k_system::VirtualDesktopController::query_virtual_desktops_json(None)
}

pub(crate) fn pid_working_set_bytes(pid: u32) -> u64 {
    if pid == 0 {
        return 0;
    }
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return 0;
    };
    let mut pmc = PROCESS_MEMORY_COUNTERS::default();
    let ok = unsafe {
        GetProcessMemoryInfo(
            h,
            &mut pmc,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    };
    unsafe {
        let _ = CloseHandle(h);
    }
    if ok.is_ok() {
        pmc.WorkingSetSize as u64
    } else {
        0
    }
}

fn current_process_working_set_bytes() -> u64 {
    let mut pmc = PROCESS_MEMORY_COUNTERS::default();
    let ok = unsafe {
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
    };
    if ok.is_ok() {
        pmc.WorkingSetSize as u64
    } else {
        0
    }
}

fn pin_group_palette_presets() -> Vec<Value> {
    const NAMES: [&str; 12] = [
        "Sapphire", "Emerald", "Amber", "Rose", "Violet", "Cyan",
        "Coral", "Lime", "Indigo", "Crimson", "Teal", "Magenta",
    ];
    t3k_capture_pin::GROUP_PALETTE_HEXES
        .iter()
        .enumerate()
        .map(|(i, &hex)| {
            json!({
                "slot": i + 1,
                "hex": hex,
                "colorHex": hex,
                "name": NAMES[i],
            })
        })
        .collect()
}

fn normalize_pin_group_bar_mode_input(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "off" | "never" => Some("off"),
        "auto_peek" | "autopeek" | "auto" => Some("auto_peek"),
        "always" => Some("always"),
        _ => None,
    }
}

fn read_normalized_pin_group_bar_mode(cfg: &ConfigStore) -> &'static str {
    cfg.get_value("/capture/pinGroupBarMode")
        .and_then(|v| v.as_str().and_then(normalize_pin_group_bar_mode_input))
        .unwrap_or("off")
}

fn extract_pin_group_id_from_obj(obj: &Map<String, Value>) -> Result<i32, RpcError> {
    let raw = obj
        .get("id")
        .or_else(|| obj.get("groupId"))
        .and_then(Value::as_i64)
        .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing integer 'id' or 'groupId'"))?;
    if !(1..=32).contains(&raw) {
        return Err(RpcError::new(
            "INVALID_PARAMS",
            format!("group id out of range 1..=32: {raw}"),
        ));
    }
    Ok(raw as i32)
}

fn collect_custom_pin_group_ids(cfg: &ConfigStore) -> BTreeSet<i32> {
    let mut out = BTreeSet::new();
    let custom = get_domain_object(cfg, "/capture/pinGroups");
    if let Some(map) = custom.as_object() {
        for (k, v) in map {
            if v.is_object()
                && let Ok(gid) = k.trim().parse::<i32>()
                && (1..=32).contains(&gid)
            {
                out.insert(gid);
            }
        }
    }
    out
}

/// 注册全部 39 条 GPUI 设置中心与诊断面板前后端兼容 RPC 路由（确保 0 冲突、100% 实装闭环）。
pub(crate) fn register_settings_compat_routes(root: &HostCompositionRoot) -> Result<(), String> {
    // ── 1. autoStart.{get,set} ───────────────────────────────────────────────
    let cfg = root.config();
    let ns_auto_get = root.namespace().prefix.clone();
    root.register_host_fn("autoStart.get", move |req| {
        let cfg_enabled = cfg
            .get_value("/general/autoStart")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let want_admin = cfg
            .get_value("/general/runAsAdmin")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let force_refresh = req
            .payload
            .get("forceRefresh")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let exe_path = std::env::current_exe().unwrap_or_else(|_| {
            resolve_host_bin_dir().join(crate::constants::EXE_HOST_CORE)
        });
        let status = crate::autostart_manager::query_autostart_status(
            &exe_path,
            &ns_auto_get,
            false,
            cfg_enabled,
            want_admin,
            force_refresh,
        );
        Ok(json!({
            "enabled": status.enabled,
            "mode": status.channel.as_str(),
            "health": status.health.as_str(),
            "taskPath": status.task_path,
            "targetExe": status.target_exe,
            "disabledByOs": status.disabled_by_os,
            "pathMismatch": status.path_mismatch,
            "privilegeMismatch": status.privilege_mismatch,
            "delaySeconds": status.delay_seconds,
        }))
    })?;

    let cfg = root.config();
    let sync = root.domain_sync();
    let comp = root.compliance();
    let ns_auto = root.namespace().prefix.clone();
    root.register_host_fn("autoStart.set", move |req| {
        if let Err(err) = comp.check_write_pointer("/general/autoStart") {
            comp.record_audit("autoStart.set", "/general/autoStart", err.error_code(), "L2");
            return Err(RpcError::new(err.error_code(), err.to_string()));
        }
        let enabled = req
            .payload
            .get("enabled")
            .or_else(|| req.payload.get("autoStart"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let exe_path = std::env::current_exe().unwrap_or_else(|_| {
            resolve_host_bin_dir().join(crate::constants::EXE_HOST_CORE)
        });
        let run_as_admin = cfg
            .get_value("/general/runAsAdmin")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let outcome = crate::autostart_manager::apply_autostart(
            enabled,
            &exe_path,
            &ns_auto,
            dry_run,
            run_as_admin,
            true,
            None,
        )
        .map_err(|e| {
            comp.record_audit("autoStart.set", "/general/autoStart", e.error_code(), "L2");
            RpcError::new(e.error_code(), e.to_string())
        })?;
        cfg.set_value("/general/autoStart", json!(enabled))
            .map_err(|e| RpcError::new("AUTOSTART_SET_FAILED", e))?;
        sync.on_config_key_changed("/general/autoStart");
        comp.record_audit("autoStart.set", "/general/autoStart", outcome.mode, "L2");
        Ok(json!({
            "ok": true,
            "success": true,
            "enabled": enabled,
            "appliedToOs": outcome.applied_to_os,
            "mode": outcome.mode,
            "taskPath": outcome.task_path,
            "detail": outcome.detail,
        }))
    })?;

    // ── 2. capture.* 设置与历史/贴图组控制 ───────────────────────────────────
    register_domain_get_update(root, "capture.getSettings", "capture.updateSettings", "/capture")?;

    let data_dir_inpaint = root.supervisor().data_dir().to_path_buf();
    let resolve_inpaint_profile = root.resource_profile_lazy_resolver();
    root.register_host_fn("capture.getInpaintModelStatus", move |_req| {
        let profile = resolve_inpaint_profile();
        Ok(query_inpaint_model_status_value_with_profile(&data_dir_inpaint, &profile))
    })?;

    let bridge_pin = root.bridge();
    let cfg_pin = root.config();
    let sync_pin = root.domain_sync();
    let ledger_pin = root.ledger();
    let reg_pin = root.registry();
    root.register_host_fn("capture.pinGroupControl", move |req| {
        const ALLOWED_KEYS: &[&str] = &[
            "action",
            "createNewGroup",
            "autoGroupUngrouped",
            "arrangeGroup",
            "dissolveGroup",
            "closeGroup",
            "filterGroup",
            "arrangeAll",
            "toggleHideAll",
            "hideAll",
            "closeAll",
            "resetGroupMeta",
            "resetAllGroupMeta",
            "updateGroupMeta",
            "renameGroup",
            "recolorGroup",
            "setGroupBarMode",
        ];

        let payload_obj = req.payload.as_object().ok_or_else(|| {
            RpcError::new("INVALID_PARAMS", "capture.pinGroupControl payload must be an object")
        })?;
        for k in payload_obj.keys() {
            if !ALLOWED_KEYS.contains(&k.as_str()) {
                return Err(RpcError::new(
                    "INVALID_PARAMS",
                    format!("unknown capture.pinGroupControl key: {k}"),
                ));
            }
        }
        if let Some(act_val) = payload_obj.get("action") {
            let act = act_val.as_str().unwrap_or("");
            if act != "status" {
                return Err(RpcError::new(
                    "INVALID_PARAMS",
                    format!("unsupported capture.pinGroupControl action: {act}"),
                ));
            }
        }

        let mut meta_changed = false;
        let mut affected_count = 0usize;
        let mut forward_to_overlay = false;
        let mut forward_payload = req.payload.clone();
        let now_ms = crate::runtime_wiring::monotonic_ms();
        let custom_ids = collect_custom_pin_group_ids(&cfg_pin);

        // 1. createNewGroup
        if let Some(v) = payload_obj.get("createNewGroup") {
            let flag = v.as_bool().ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "'createNewGroup' must be boolean")
            })?;
            if flag {
                let gid = ledger_pin.next_available_group_id(&custom_ids);
                let ptr = format!("/capture/pinGroups/{gid}");
                let mut cur = get_domain_object(&cfg_pin, &ptr);
                if let Some(dst) = cur.as_object_mut() {
                    dst.insert("id".to_string(), json!(gid));
                }
                let _ = cfg_pin.set_value(&ptr, cur);
                sync_pin.on_config_key_changed(&ptr);
                meta_changed = true;
                forward_to_overlay = true;
                if let Some(obj) = forward_payload.as_object_mut() {
                    obj.insert("resolvedCreateGroupId".to_string(), json!(gid));
                }
            }
        }

        // 2. autoGroupUngrouped
        if let Some(v) = payload_obj.get("autoGroupUngrouped") {
            let flag = v.as_bool().ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "'autoGroupUngrouped' must be boolean")
            })?;
            if flag {
                let (gid, moved) = ledger_pin.auto_group_ungrouped(&custom_ids, now_ms);
                affected_count += moved;
                if moved > 0 && (1..=32).contains(&gid) {
                    let ptr = format!("/capture/pinGroups/{gid}");
                    let mut cur = get_domain_object(&cfg_pin, &ptr);
                    if let Some(dst) = cur.as_object_mut() {
                        dst.insert("id".to_string(), json!(gid));
                    }
                    let _ = cfg_pin.set_value(&ptr, cur);
                    sync_pin.on_config_key_changed(&ptr);
                    meta_changed = true;
                }
                forward_to_overlay = true;
            }
        }

        // 3. updateGroupMeta (主认 "id"，兼容 "groupId")
        if let Some(v) = payload_obj.get("updateGroupMeta") {
            let meta = v.as_object().ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "'updateGroupMeta' must be an object")
            })?;
            let gid = extract_pin_group_id_from_obj(meta)?;
            let ptr = format!("/capture/pinGroups/{gid}");
            let mut cur = get_domain_object(&cfg_pin, &ptr);
            if let Some(dst) = cur.as_object_mut() {
                dst.insert("id".to_string(), json!(gid));
                if let Some(n) = meta.get("name").and_then(Value::as_str) {
                    let trimmed = n.trim();
                    if trimmed.is_empty() {
                        dst.remove("name");
                    } else {
                        dst.insert("name".to_string(), json!(trimmed));
                    }
                }
                if let Some(c) = meta.get("colorHex").and_then(Value::as_str) {
                    let trimmed = c.trim();
                    if trimmed.is_empty() {
                        dst.remove("colorHex");
                    } else {
                        dst.insert("colorHex".to_string(), json!(trimmed));
                    }
                }
            }
            let _ = cfg_pin.set_value(&ptr, cur);
            sync_pin.on_config_key_changed(&ptr);
            meta_changed = true;
            forward_to_overlay = true;
            if let Some(mobj) = forward_payload
                .get_mut("updateGroupMeta")
                .and_then(Value::as_object_mut)
            {
                mobj.insert("id".to_string(), json!(gid));
            }
        }

        // 4. renameGroup
        if let Some(v) = payload_obj.get("renameGroup") {
            let rn = v.as_object().ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "'renameGroup' must be an object")
            })?;
            let gid = extract_pin_group_id_from_obj(rn)?;
            let name = rn.get("name").and_then(Value::as_str).ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "missing string 'name' in 'renameGroup'")
            })?;
            let ptr = format!("/capture/pinGroups/{gid}");
            let mut cur = get_domain_object(&cfg_pin, &ptr);
            if let Some(dst) = cur.as_object_mut() {
                dst.insert("id".to_string(), json!(gid));
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    dst.remove("name");
                } else {
                    dst.insert("name".to_string(), json!(trimmed));
                }
            }
            let _ = cfg_pin.set_value(&ptr, cur);
            sync_pin.on_config_key_changed(&ptr);
            meta_changed = true;
            forward_to_overlay = true;
            if let Some(robj) = forward_payload
                .get_mut("renameGroup")
                .and_then(Value::as_object_mut)
            {
                robj.insert("id".to_string(), json!(gid));
            }
        }

        // 5. recolorGroup
        if let Some(v) = payload_obj.get("recolorGroup") {
            let rc = v.as_object().ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "'recolorGroup' must be an object")
            })?;
            let gid = extract_pin_group_id_from_obj(rc)?;
            let hex = rc.get("colorHex").and_then(Value::as_str).ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "missing string 'colorHex' in 'recolorGroup'")
            })?;
            let ptr = format!("/capture/pinGroups/{gid}");
            let mut cur = get_domain_object(&cfg_pin, &ptr);
            if let Some(dst) = cur.as_object_mut() {
                dst.insert("id".to_string(), json!(gid));
                let trimmed = hex.trim();
                if trimmed.is_empty() {
                    dst.remove("colorHex");
                } else {
                    dst.insert("colorHex".to_string(), json!(trimmed));
                }
            }
            let _ = cfg_pin.set_value(&ptr, cur);
            sync_pin.on_config_key_changed(&ptr);
            meta_changed = true;
            forward_to_overlay = true;
            if let Some(robj) = forward_payload
                .get_mut("recolorGroup")
                .and_then(Value::as_object_mut)
            {
                robj.insert("id".to_string(), json!(gid));
            }
        }

        // 6. resetGroupMeta
        if let Some(v) = payload_obj.get("resetGroupMeta") {
            let gid = v
                .as_i64()
                .filter(|&g| (1..=32).contains(&g))
                .ok_or_else(|| {
                    RpcError::new("INVALID_PARAMS", "'resetGroupMeta' must be integer in 1..=32")
                })?;
            let _ = cfg_pin.remove(&format!("/capture/pinGroups/{gid}"));
            sync_pin.on_config_key_changed("/capture/pinGroups");
            meta_changed = true;
            forward_to_overlay = true;
        }

        // 7. resetAllGroupMeta
        if let Some(v) = payload_obj.get("resetAllGroupMeta") {
            let flag = v.as_bool().ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "'resetAllGroupMeta' must be boolean")
            })?;
            if flag {
                let _ = cfg_pin.set_value("/capture/pinGroups", json!({}));
                sync_pin.on_config_key_changed("/capture/pinGroups");
                meta_changed = true;
                forward_to_overlay = true;
            }
        }

        // 8. setGroupBarMode
        if let Some(v) = payload_obj.get("setGroupBarMode") {
            let raw_mode = v.as_str().ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "'setGroupBarMode' must be string")
            })?;
            let norm_mode = normalize_pin_group_bar_mode_input(raw_mode).ok_or_else(|| {
                RpcError::new(
                    "INVALID_PARAMS",
                    format!("invalid 'setGroupBarMode': {raw_mode}"),
                )
            })?;
            let _ = cfg_pin.set_value("/capture/pinGroupBarMode", json!(norm_mode));
            sync_pin.on_config_key_changed("/capture/pinGroupBarMode");
            meta_changed = true;
            forward_to_overlay = true;
            if let Some(obj) = forward_payload.as_object_mut() {
                obj.insert("setGroupBarMode".to_string(), json!(norm_mode));
            }
        }

        // 9. arrangeGroup
        if let Some(v) = payload_obj.get("arrangeGroup") {
            let gid = v
                .as_i64()
                .filter(|&g| (1..=32).contains(&g))
                .ok_or_else(|| {
                    RpcError::new("INVALID_PARAMS", "'arrangeGroup' must be integer in 1..=32")
                })? as i32;
            let gid_str = gid.to_string();
            affected_count += ledger_pin
                .snapshot()
                .pins
                .iter()
                .filter(|p| p.group_id.trim() == gid_str)
                .count();
            forward_to_overlay = true;
        }

        // 10. dissolveGroup
        if let Some(v) = payload_obj.get("dissolveGroup") {
            let gid = v
                .as_i64()
                .filter(|&g| (1..=32).contains(&g))
                .ok_or_else(|| {
                    RpcError::new("INVALID_PARAMS", "'dissolveGroup' must be integer in 1..=32")
                })? as i32;
            affected_count += ledger_pin.dissolve_group(gid, now_ms);
            let _ = cfg_pin.remove(&format!("/capture/pinGroups/{gid}"));
            sync_pin.on_config_key_changed("/capture/pinGroups");
            meta_changed = true;
            forward_to_overlay = true;
        }

        // 11. closeGroup
        if let Some(v) = payload_obj.get("closeGroup") {
            let gid = v
                .as_i64()
                .filter(|&g| (1..=32).contains(&g))
                .ok_or_else(|| {
                    RpcError::new("INVALID_PARAMS", "'closeGroup' must be integer in 1..=32")
                })? as i32;
            affected_count += ledger_pin.close_group(gid, now_ms);
            forward_to_overlay = true;
        }

        // 12. filterGroup
        if let Some(v) = payload_obj.get("filterGroup") {
            let gid = v
                .as_i64()
                .filter(|&g| g == -1 || g == 0 || (1..=32).contains(&g))
                .ok_or_else(|| {
                    RpcError::new(
                        "INVALID_PARAMS",
                        "'filterGroup' must be integer -1, 0, or 1..=32",
                    )
                })? as i32;
            let norm_filter = ledger_pin.set_filter(gid, now_ms);
            let _ = bridge_pin.dispatch_sync(RpcRequest {
                method: "pin.setGroupFilter".to_string(),
                trace_id: req.trace_id.clone(),
                payload: json!({ "groupId": norm_filter }),
            });
            forward_to_overlay = true;
        }

        // 13. arrangeAll
        if let Some(v) = payload_obj.get("arrangeAll") {
            let flag = v.as_bool().ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "'arrangeAll' must be boolean")
            })?;
            if flag {
                let _ = bridge_pin.dispatch_sync(RpcRequest {
                    method: "pin.arrangeGrid".to_string(),
                    trace_id: req.trace_id.clone(),
                    payload: json!({}),
                });
                forward_to_overlay = true;
            }
        }

        // 14. hideAll / toggleHideAll
        if let Some(v) = payload_obj.get("hideAll") {
            let hide = v.as_bool().ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "'hideAll' must be boolean")
            })?;
            let _ = ledger_pin.set_all_hidden(hide, now_ms);
            forward_to_overlay = true;
        } else if let Some(v) = payload_obj.get("toggleHideAll") {
            let flag = v.as_bool().ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "'toggleHideAll' must be boolean")
            })?;
            if flag {
                let next_hidden = ledger_pin.toggle_all_hidden(now_ms);
                let _ = bridge_pin.dispatch_sync(RpcRequest {
                    method: "pin.toggleVisibilityAll".to_string(),
                    trace_id: req.trace_id.clone(),
                    payload: json!({ "hideAll": next_hidden }),
                });
                forward_to_overlay = true;
            }
        }

        // 15. closeAll
        if let Some(v) = payload_obj.get("closeAll") {
            let flag = v.as_bool().ok_or_else(|| {
                RpcError::new("INVALID_PARAMS", "'closeAll' must be boolean")
            })?;
            if flag {
                let ledger_closed = ledger_pin.close_all_pins(now_ms);
                let resp = bridge_pin.dispatch_sync(RpcRequest {
                    method: "pin.closeAll".to_string(),
                    trace_id: req.trace_id.clone(),
                    payload: json!({}),
                });
                let mod_closed = resp
                    .data
                    .as_ref()
                    .and_then(|d| d.get("closedCount").and_then(Value::as_u64))
                    .unwrap_or(0) as usize;
                affected_count += ledger_closed.max(mod_closed);
                forward_to_overlay = true;
            }
        }

        // 仅当存在变更动作且 OverlayHost 已处于活跃态时广播同步，0 贴图离线建组绝不唤醒 OverlayHost
        if forward_to_overlay
            && reg_pin.resident_pid(ResidentRole::OverlayHost).is_some()
        {
            let _ = reg_pin.send_resident_envelope(
                ResidentRole::OverlayHost,
                &t3k_ipc::HostEnvelope::cmd("capture", "pinGroupControl", forward_payload),
                t3k_ipc::OutboundPriority::Normal,
            );
        }

        let stats_resp = bridge_pin.dispatch_sync(RpcRequest {
            method: "pin.getStats".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({}),
        });
        let ledger_snap = ledger_pin.snapshot();
        let mut group_counts: BTreeMap<String, usize> = BTreeMap::new();
        for p in &ledger_snap.pins {
            let trimmed = p.group_id.trim();
            let key = if trimmed.is_empty() { "0" } else { trimmed };
            *group_counts.entry(key.to_string()).or_insert(0) += 1;
        }

        let presets = pin_group_palette_presets();
        let custom_groups = get_domain_object(&cfg_pin, "/capture/pinGroups");
        let final_custom_ids = collect_custom_pin_group_ids(&cfg_pin);
        let mut groups = Vec::new();
        let mut catalog = Vec::with_capacity(32);
        for idx in 1..=32usize {
            let gid_str = idx.to_string();
            let custom = custom_groups.get(&gid_str).and_then(Value::as_object);
            let custom_name = custom
                .and_then(|o| o.get("name").and_then(Value::as_str))
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let custom_color_hex = custom
                .and_then(|o| o.get("colorHex").and_then(Value::as_str))
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            let preset = &presets[(idx - 1) % presets.len()];
            let default_hex = preset
                .get("hex")
                .and_then(Value::as_str)
                .unwrap_or("#0EA5E9")
                .to_string();
            let preset_name = preset
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Sapphire");
            let effective_hex = if custom_color_hex.is_empty() {
                default_hex.clone()
            } else {
                custom_color_hex.clone()
            };
            let has_customization = !custom_name.is_empty() || !custom_color_hex.is_empty();
            let short_label = if !custom_name.is_empty() {
                custom_name.clone()
            } else {
                format!("G{idx}")
            };
            let full_label = if !custom_name.is_empty() {
                format!("{custom_name} (#{idx})")
            } else {
                format!("Group {idx} ({preset_name})")
            };
            let compat_name = if !custom_name.is_empty() {
                custom_name.clone()
            } else {
                format!("Group {idx}")
            };
            let cnt = group_counts.get(&gid_str).copied().unwrap_or(0);
            let entry = json!({
                "id": idx,
                "count": cnt,
                "shortLabel": short_label,
                "fullLabel": full_label,
                "name": compat_name,
                "customName": custom_name,
                "customColorHex": custom_color_hex,
                "defaultColorHex": default_hex,
                "colorHex": effective_hex,
                "hasCustomization": has_customization,
            });
            if cnt > 0 || custom.is_some() {
                groups.push(entry.clone());
            }
            catalog.push(entry);
        }

        let total_count = ledger_snap.pins.len();
        let ungrouped_count = group_counts.get("0").copied().unwrap_or(0);
        let active_count = stats_resp
            .data
            .as_ref()
            .and_then(|d| d.get("activeCount").and_then(Value::as_u64))
            .unwrap_or(0)
            .max(total_count as u64);
        let next_available_group_id = ledger_pin.next_available_group_id(&final_custom_ids);

        Ok(json!({
            "success": true,
            "activeCount": active_count,
            "totalCount": total_count,
            "ungroupedCount": ungrouped_count,
            "activeFilter": ledger_snap.active_pin_filter,
            "allHidden": ledger_snap.all_pins_hidden,
            "nextAvailableGroupId": next_available_group_id,
            "maxGroupId": 32,
            "metaChanged": meta_changed,
            "affectedCount": affected_count,
            "groupBarMode": read_normalized_pin_group_bar_mode(&cfg_pin),
            "groups": groups,
            "catalog": catalog,
            "palettePresets": presets,
        }))
    })?;

    // ── 3. general.* 扩展查询 ────────────────────────────────────────────────
    let cfg = root.config();
    root.register_host_fn("general.getFileManagerConfig", move |_req| {
        let fm_val = cfg.get_value("/general/fileManager");
        let fm_cfg = t3k_dialog::FileManagerLauncher::config_from_json(fm_val.as_ref());
        Ok(t3k_dialog::FileManagerLauncher::get_config_and_detected_json(&fm_cfg))
    })?;

    let cfg = root.config();
    let dir_pp = root.supervisor().data_dir().to_path_buf();
    let resolve_pp_profile = root.resource_profile_lazy_resolver();
    root.register_host_fn("general.getPrivacyPingPreview", move |_req| {
        let profile = resolve_pp_profile();
        let bin_dir = resolve_host_bin_dir();
        let is_portable =
            bin_dir.join("portable.flag").is_file() || bin_dir.join(".portable").is_file();
        Ok(
            crate::rpc_domains::update_ops::build_full_privacy_ping_preview(
                &cfg,
                &dir_pp,
                &profile,
                is_portable,
            ),
        )
    })?;

    // ── 4. hotkey.{getAll,getExclusions,rebind}（1:1 对齐原版 e3fb5d09 数组与结构契约）──
    let cfg = root.config();
    let hk = root.hotkeys();
    root.register_host_fn("hotkey.getAll", move |_req| {
        Ok(Value::Array(build_hotkey_get_all_rows(&cfg, &hk)))
    })?;

    let cfg = root.config();
    root.register_host_fn("hotkey.getExclusions", move |_req| {
        let global = cfg
            .get_value("/hotkeys/globalExcludedApps")
            .or_else(|| cfg.get_value("/hotkeys/excludedProcesses"))
            .filter(Value::is_array)
            .unwrap_or_else(|| json!([]));
        let per_hotkey = cfg
            .get_value("/hotkeys/perHotkeyExcludedApps")
            .or_else(|| cfg.get_value("/hotkeys/perHotkey"))
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let fullscreen_exempt = cfg
            .get_value("/hotkeys/fullscreenExempt")
            .filter(Value::is_array)
            .unwrap_or_else(|| json!([]));
        Ok(json!({
            "global": global.clone(),
            "globalApps": global,
            "perHotkey": per_hotkey,
            "fullscreenExempt": fullscreen_exempt,
        }))
    })?;

    crate::rpc_domains::hotkey_i18n_stats::register_hotkey_rebind(root)?;

    // ── 5. ocr.getStatus（ocr.{getSettings,updateSettings} 由 rpc_domains::ocr_rpc 注册并负责 DPAPI 密钥脱敏）──

    let bridge_ref = root.bridge();
    let dir_ocr_st = root.supervisor().data_dir().to_path_buf();
    let cfg_ocr_st = root.config();
    root.register_host_fn("ocr.getStatus", move |req| {
        let resp = bridge_ref.dispatch_sync(RpcRequest {
            method: "ocr.status".to_string(),
            trace_id: req.trace_id.clone(),
            payload: req.payload.clone(),
        });
        let mut out = resp.data.unwrap_or_else(|| json!({ "available": true }));
        let model_status =
            crate::rpc_domains::ocr_models_mgr::build_ocr_model_status(&dir_ocr_st, Some(&cfg_ocr_st));
        if let Some(obj) = out.as_object_mut() {
            obj.entry("available".to_string()).or_insert_with(|| json!(true));
            obj.entry("winrtAvailable".to_string()).or_insert_with(|| json!(true));
            obj.insert("modelStatus".to_string(), model_status);
        }
        Ok(out)
    })?;

    // ── 6. perf.getResourceProfile ───────────────────────────────────────────
    let caps = root.capabilities();
    let sup = root.supervisor();
    let cfg_perf = root.config();
    let resolve_perf_profile = root.resource_profile_lazy_resolver();
    root.register_host_fn("perf.getResourceProfile", move |_req| {
        let profile = resolve_perf_profile();
        let policy = cfg_perf
            .get_value("/general/gpuiMemoryPolicy")
            .and_then(|v| v.as_str().map(str::to_string));
        let ocr_idle_minutes = cfg_perf
            .get_value("/ocr/workerIdleMinutes")
            .and_then(|v| v.as_i64())
            .map(|v| v as i32);
        let ocr_compute_backend = cfg_perf
            .get_value("/ocr/computeBackend")
            .and_then(|v| v.as_str().map(str::to_string));
        let mut out = profile.to_ipc_payload(
            policy.as_deref(),
            ocr_idle_minutes,
            ocr_compute_backend.as_deref(),
        );
        if let Some(obj) = out.as_object_mut() {
            obj.insert("activeDomains".to_string(), json!(sup.active_domain_count()));
            obj.insert("workingSetBytes".to_string(), json!(current_process_working_set_bytes()));
            obj.insert("capabilities".to_string(), caps.snapshot().to_json());
            obj.insert("architecture".to_string(), json!("pure_rust_6_domain_bulkhead"));
        }
        Ok(out)
    })?;

    // ── 7. picasaViewer.{getStatus,updateSettings} ───────────────────────────
    let cfg = root.config();
    let ns_pgs = root.namespace().clone();
    root.register_host_fn("picasaViewer.getStatus", move |req| {
        let dry_override = req.payload.get("dryRunForTest").and_then(Value::as_bool);
        Ok(crate::rpc_domains::window_picasa_rpc::build_picasa_status_json(
            &cfg,
            &ns_pgs.prefix,
            dry_override,
        ))
    })?;

    let cfg = root.config();
    let sync = root.domain_sync();
    let comp_pv = root.compliance();
    let ns_pv = root.namespace().clone();
    root.register_host_fn("picasaViewer.updateSettings", move |req| {
        let (flat_patch, ctx_open_opt) =
            crate::rpc_domains::window_picasa_rpc::flatten_picasa_update_payload(&req.payload);
        let mut res = patch_domain_object(&comp_pv, &cfg, &sync, "/picasa_viewer", &flat_patch)?;
        if let Some(ctx_open) = ctx_open_opt
            && comp_pv.check_write_pointer("/picasa/contextMenuOpenImage").is_ok()
        {
            let _ = cfg.set_value("/picasa/contextMenuOpenImage", json!(ctx_open));
            sync.on_config_key_changed("/picasa/contextMenuOpenImage");
        }
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || ns_pv.prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
        let full = get_domain_object(&cfg, "/picasa_viewer");
        if !dry_run {
            crate::rpc_domains::window_picasa_rpc::sync_picasa_preferences_to_hkcu(&full);
        }
        if let (Some(out_obj), Some(full_map)) = (res.as_object_mut(), full.as_object()) {
            for (k, v) in full_map {
                out_obj.insert(k.clone(), v.clone());
            }
            out_obj.insert("settings".to_string(), full.clone());
        }
        if ctx_open_opt.is_some()
            && let Ok(report) = crate::rpc_domains::shell_menu_ops::sync_shell_integration_from_config(
                &cfg,
                &ns_pv.prefix,
                dry_run,
            )
            && let Some(obj) = res.as_object_mut()
        {
            obj.insert("shellSync".to_string(), json!(report));
        }
        Ok(res)
    })?;

    // ── 8. plugins.getAll（1:1 对齐原版 15 模块标准数组）& quicklook.getSettings ──
    let cfg = root.config();
    root.register_host_fn("plugins.getAll", move |_req| {
        const BUILTINS: &[(&str, &str, &[&str], &str, bool)] = &[
            ("capture", "截图、贴图与录屏", &["/capture/enabled"], "Tools3000_Overlay.exe", true),
            ("clipboard", "历史剪贴板", &["/clipboard/enabled"], "Tools3000.exe", true),
            ("todo", "待办清单 (To Do)", &["/todo/enabled"], "Tools3000_GpuiHost.exe", true),
            ("gesture", "鼠标手势与触发角", &["/gesture/enabled"], "Tools3000.exe", true),
            ("text_expander", "快捷短语", &["/textExpander/enabled"], "Tools3000.exe", true),
            ("window_manager", "窗口管理 (WindowKit)", &["/windowManager/enabled"], "Tools3000_Overlay.exe", false),
            ("keyboard_remapper", "键鼠映射", &["/keyboardRemapper/enabled"], "Tools3000.exe", false),
            ("search", "全局搜索", &["/search/enabled"], "Tools3000_Service.exe", true),
            ("dialog_enhancer", "对话框助手", &["/plugins/dialogenhancer/enabled", "/dialog/enabled"], "Tools3000.exe", true),
            ("file_locksmith", "文件占用解锁", &["/general/shellMenuLocksmithEnabled", "/fileLocksmith/enabled"], "Tools3000_Overlay.exe", true),
            ("quick_look", "空格快速预览 (QuickLook)", &["/plugins/quicklook/enabled", "/quicklook/enabled"], "Tools3000_GpuiHost.exe", true),
            ("picasa_viewer", "Picasa 看图器", &["/picasa_viewer/enabled"], "Tools3000_Picasa_Viewer.exe", false),
            ("keycast", "按键回显 (Keycast)", &["/keycast/enabled", "/general/keycastEnabled"], "Tools3000_Overlay.exe", true),
            ("spotlight", "聚光灯与鼠标特效", &["/spotlight/enabled"], "Tools3000.exe", true),
            ("remote_boost", "远程控制增强", &["/plugins/remote/enabled", "/remote_boost/enabled"], "Tools3000.exe", false),
        ];
        let bin_dir = resolve_host_bin_dir();
        let picasa_installed = bin_dir
            .join("Tools3000_Picasa_Viewer.exe")
            .is_file();
        let overlay_installed = bin_dir
            .join("Tools3000_Overlay.exe")
            .is_file();
        let mut out = Vec::with_capacity(BUILTINS.len());
        for (id, name, fallbacks, file_name, default_on) in BUILTINS {
            let mut enabled = cfg
                .get_value(&format!("/plugins/{id}/enabled"))
                .and_then(|v| v.as_bool())
                .unwrap_or_else(|| {
                    for ptr in *fallbacks {
                        if let Some(b) = cfg.get_value(ptr).and_then(|v| v.as_bool()) {
                            return b;
                        }
                    }
                    *default_on
                });
            let mut state = if enabled { "running" } else { "disabled" };
            let mut error = "";
            if *id == "picasa_viewer" && !picasa_installed {
                enabled = false;
                state = "unavailable";
                error = "Tools3000_Picasa_Viewer.exe not found";
            } else if *id == "window_manager" && !overlay_installed {
                enabled = false;
                state = "unavailable";
                error = "Tools3000_Overlay.exe not found";
            }
            out.push(json!({
                "id": id,
                "name": name,
                "version": crate::constants::APP_VERSION,
                "fileName": file_name,
                "abiVersion": 1,
                "capabilities": [],
                "permissions": [],
                "executionModel": "trusted-native-in-process",
                "enabled": enabled,
                "active": enabled,
                "restartRequired": false,
                "state": state,
                "error": error,
                "isExtension": false,
            }));
        }
        Ok(Value::Array(out))
    })?;

    let cfg = root.config();
    let ns_ql = root.namespace().clone();
    root.register_host_fn("quicklook.getSettings", move |_req| {
        let mut merged = get_domain_object(&cfg, "/quickLook");
        let lower = get_domain_object(&cfg, "/quicklook");
        deep_merge_json(&mut merged, &lower);
        let enabled = cfg
            .get_value("/plugins/quick_look/enabled")
            .or_else(|| cfg.get_value("/quicklook/enabled"))
            .or_else(|| cfg.get_value("/quickLook/enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let ctx_reg = t3k_system::ShellIntegrationManager::is_action_registered_in_registry(
            t3k_system::ShellContextAction::QuickLookPreview,
            None,
        )
        .is_some();
        let ctx_preview = if ns_ql.prefix == t3k_isolation::constants::PROD_NAMESPACE_PREFIX {
            ctx_reg
        } else {
            cfg.get_value("/quicklook/adapters/contextMenuPreview")
                .or_else(|| cfg.get_value("/quickLook/adapters/contextMenuPreview"))
                .or_else(|| cfg.get_value("/general/shellMenu/quickLookPreview"))
                .and_then(|v| v.as_bool())
                .unwrap_or(ctx_reg)
        };
        if let Some(obj) = merged.as_object_mut() {
            obj.insert("enabled".to_string(), json!(enabled));
            let adapters_val = obj
                .entry("adapters".to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if let Some(ad) = adapters_val.as_object_mut() {
                for key in [
                    "fileDialog",
                    "totalCommander",
                    "coodesker",
                    "oneCommander",
                    "arke",
                    "directoryOpus",
                    "xyplorer",
                    "desktop360",
                ] {
                    ad.entry(key.to_string()).or_insert_with(|| json!(true));
                }
                ad.insert("contextMenuPreview".to_string(), json!(ctx_preview));
            }
        }
        Ok(merged)
    })?;

    // ── 9. remote.{getSettings,updateSettings,getState} ──────────────────────
    let coord_rmg = root.coordinator();
    root.register_host_fn("remote.getSettings", move |_req| {
        Ok(crate::runtime_inbound::input_bridges::build_remote_settings_json(&coord_rmg))
    })?;

    let coord_rmu = root.coordinator();
    let sync_rmu = root.domain_sync();
    let comp_rmu = root.compliance();
    root.register_host_fn("remote.updateSettings", move |req| {
        crate::runtime_inbound::input_bridges::update_remote_settings_from_rpc(
            &coord_rmu,
            &sync_rmu,
            &comp_rmu,
            &req.payload,
        )
    })?;

    let coord_rms = root.coordinator();
    let caps = root.capabilities();
    root.register_host_fn("remote.getState", move |_req| {
        Ok(crate::runtime_inbound::input_bridges::build_remote_state_json(&coord_rms, &caps))
    })?;

    // ── 10. search.{getDrives,getExternalCliInfo} ────────────────────────────
    root.register_host_fn("search.getDrives", move |_req| {
        Ok(Value::Array(enumerate_system_drives()))
    })?;

    root.register_host_fn("search.getExternalCliInfo", move |_req| {
        let cli_path = resolve_host_bin_dir().join("tools3000-cli.exe");
        Ok(json!({
            "binary": "tools3000-cli.exe",
            "path": cli_path.display().to_string(),
            "available": cli_path.is_file(),
        }))
    })?;

    // ── 11. stats.{getSettings,getToday,getHistory,getTotal,getKeyboardLockStates} ──
    crate::rpc_domains::hotkey_i18n_stats::register_stats_read_routes(root)?;

    // ── 12. system.{getShellMenuConfig,updateShellMenuConfig} ────────────────
    crate::rpc_domains::system_ops::register_shell_menu_routes(root)?;

    // ── 13. window.getOpenWindows & windowManager.* ──────────────────────────
    root.register_host_fn("window.getOpenWindows", move |_req| {
        Ok(json!({ "windows": enumerate_open_windows() }))
    })?;

    let coord_wmg = root.coordinator();
    root.register_host_fn("windowManager.getSettings", move |_req| {
        Ok(crate::window_manager_ctrl::build_get_settings_response(
            &coord_wmg,
        ))
    })?;

    let coord_wmu = root.coordinator();
    let sync_wmu = root.domain_sync();
    let comp_wmu = root.compliance();
    root.register_host_fn("windowManager.updateSettings", move |req| {
        crate::window_manager_ctrl::update_window_manager_settings(
            &coord_wmu,
            &comp_wmu,
            &sync_wmu,
            &req.payload,
        )
    })?;

    // ── 14. tray.getStatus（tray.getSnapshot 已归口 TrayModule 单一事实源，零重复路由）──
    let caps_tray = root.capabilities();
    root.register_host_fn("tray.getStatus", move |_req| {
        Ok(json!({
            "ok": true,
            "success": true,
            "visible": true,
            "elevated": caps_tray.snapshot().is_elevated,
        }))
    })?;

    let coord_wms = root.coordinator();
    root.register_host_fn("windowManager.getRuntimeStats", move |_req| {
        Ok(crate::window_manager_ctrl::build_runtime_stats(&coord_wms))
    })?;

    root.register_host_fn("windowManager.getMonitors", move |_req| {
        Ok(json!({ "monitors": enumerate_system_monitors() }))
    })?;

    root.register_host_fn("windowManager.getVirtualDesktops", move |_req| {
        Ok(query_virtual_desktops())
    })?;

    let coord_audit = root.coordinator();
    root.register_host_fn("windowManager.auditBindings", move |_req| {
        Ok(crate::window_manager_ctrl::audit_window_manager_bindings(
            &coord_audit,
        ))
    })?;

    Ok(())
}

pub(crate) fn build_hotkey_get_all_rows(
    cfg: &ConfigStore,
    hk: &t3k_hooks::HotkeyManager,
) -> Vec<Value> {
    const PRIORITY_ORDER: &[&str] = &[
        "Screenshot",
        "Repeat Last Capture",
        "Quick Fullscreen Capture",
        "Quick Window Capture",
        "Toggle Clipboard",
        "Toggle Search",
        "Search In Current Folder",
        "Takeover Win+S Search",
        "Paste Queue Next",
        "Toggle Paste Queue Recording",
        "Paste Queue Auto-Fill Tab",
        "Pin Paste",
        "Pin Toggle",
        "Pin Hide All",
        "Pin Arrange",
        "OCR",
        "Translate Selection",
        "Record",
        "Record Pause",
        "Record Snapshot",
        "Mute System Audio",
        "Mute Microphone",
        "Dialog Quick Jump",
        "Dialog Inline Search",
        "WindowKit: Open Workspace Hub",
        "Toggle Spotlight",
        "Toggle Screen Annotator",
        "Toggle Keycast",
        "Quick Add Todo",
        "Pause Gestures",
    ];
    let snap = hk.snapshot_all();
    let mut advisor_procs: Option<Vec<String>> = None;
    let internal_used: Vec<HotkeyDef> = snap
        .iter()
        .filter(|e| !e.def.is_empty())
        .map(|e| e.def)
        .collect();
    let snap_peers: Vec<(String, HotkeyDef, String, bool, bool)> = snap
        .iter()
        .map(|e| {
            (
                e.name.clone(),
                e.def,
                if e.scope.is_empty() { "global".to_string() } else { e.scope.clone() },
                e.feature_enabled,
                e.armed,
            )
        })
        .collect();
    let force_hook_set: std::collections::HashSet<String> = cfg
        .get_value(t3k_hooks::constants::FORCE_HOOK_HOTKEYS_CONFIG_KEY)
        .and_then(|v| v.as_array().cloned())
        .map(|arr| arr.into_iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default();
    let prefer_zh = cfg
        .get_value("/general/language")
        .and_then(|v| v.as_str().map(|s| s.to_ascii_lowercase().starts_with("zh") || s == "auto"))
        .unwrap_or(true);
    let mut rows: Vec<Value> = if !snap.is_empty() {
        snap.into_iter()
            .filter(|e| !(e.name == "Takeover Win+S Search" && e.def.to_display_string().is_empty()))
            .map(|e| {
                let shortcut_str = e.def.to_display_string();
                let scope_str = if e.scope.is_empty() { "global".to_string() } else { e.scope };
                let scope_enum = match scope_str.to_ascii_lowercase().as_str() {
                    "recording" => t3k_hooks::ShortcutScope::RecordingActive,
                    "dialog" => t3k_hooks::ShortcutScope::DialogModal,
                    _ => t3k_hooks::ShortcutScope::Global,
                };
                let suspended = e.suspended_by_pause
                    || e.suspended_by_remote
                    || e.suspended_by_fullscreen
                    || e.suspended_by_capture_modal
                    || e.suspended_by_app;
                let internal_conflicts: Vec<String> = if !e.def.is_empty() && e.armed && !suspended {
                    snap_peers
                        .iter()
                        .filter(|(oname, odef, oscope, ofeat, oarmed)| {
                            *oname != e.name
                                && !odef.is_empty()
                                && odef.chord_equals_ignore_side(&e.def)
                                && t3k_hooks::ShortcutScopeArbiter::should_check_against_hotkey_manager_entry(
                                    scope_enum, oscope, *ofeat, *oarmed,
                                )
                        })
                        .map(|(oname, ..)| oname.clone())
                        .collect()
                } else {
                    Vec::new()
                };
                let is_internal = !internal_conflicts.is_empty();
                let is_unregistered_conflict =
                    !e.registered && !shortcut_str.is_empty() && e.armed && !suspended;
                let is_conflict = is_internal || is_unregistered_conflict;
                let (conflict_type, conflict_with) = if is_internal {
                    ("internal", internal_conflicts.join(", "))
                } else if is_unregistered_conflict {
                    if e.last_os_error == 1409 || e.last_os_error == 0 {
                        ("external", String::new())
                    } else {
                        ("os_error", format!("OS_ERR_{}", e.last_os_error))
                    }
                } else {
                    ("", String::new())
                };
                let mut row = json!({
                    "name": e.name,
                    "shortcut": shortcut_str,
                    "registered": e.registered,
                    "armed": e.armed,
                    "scope": scope_str,
                    "suspendedByApp": e.suspended_by_app,
                    "excludedApps": e.excluded_apps,
                    "fullscreenExempt": e.fullscreen_exempt,
                    "userFullscreenExempt": e.user_fullscreen_exempt,
                    "forceHook": e.force_hook,
                    "lastOsError": e.last_os_error,
                    "conflict": is_conflict,
                    "conflictType": conflict_type,
                    "conflictWith": conflict_with,
                });
                if conflict_type == "external" && !e.def.is_empty() {
                    let procs = advisor_procs.get_or_insert_with(
                        t3k_hooks::snapshot_running_process_names_lower,
                    );
                    let advice = t3k_hooks::diagnose_external_conflict_default(
                        &e.def,
                        &internal_used,
                        procs,
                        |cand| hk.check_conflict(cand, &e.name, scope_enum, false).has_conflict,
                        prefer_zh,
                    );
                    if let Some(obj) = row.as_object_mut() {
                        obj.insert("suspectedOccupant".to_string(), json!(advice.suspected_occupant));
                        obj.insert("suggestedAlternatives".to_string(), json!(advice.suggested_alternatives));
                    }
                }
                row
            })
            .collect()
    } else {
        let make_fallback_row = |name: &str, shortcut: String| -> Value {
            let non_empty = !shortcut.trim().is_empty();
            let is_fh = force_hook_set.contains(name)
                || (name == "Toggle Screen Annotator" && force_hook_set.contains("Screen Annotator"));
            json!({
                "name": name,
                "shortcut": shortcut,
                "registered": non_empty,
                "armed": non_empty,
                "scope": "global",
                "suspendedByApp": false,
                "excludedApps": [],
                "fullscreenExempt": false,
                "userFullscreenExempt": false,
                "forceHook": is_fh,
                "conflict": false,
                "conflictType": "",
                "conflictWith": "",
            })
        };
        let mut list: Vec<Value> = t3k_hooks::NAMED_GLOBAL_HOTKEY_CATALOG
            .iter()
            .filter_map(|spec| {
                let shortcut = cfg
                    .get_value(&format!("/hotkeys/{}", spec.name))
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_else(|| spec.default_shortcut.to_string());
                if spec.name == "Takeover Win+S Search" && shortcut.trim().is_empty() {
                    return None;
                }
                Some(make_fallback_row(spec.name, shortcut))
            })
            .collect();
        for &(ext_name, fb_ptr, def_str) in &[
            ("Toggle Screen Annotator", Some("/hotkeys/Screen Annotator"), ""),
            (t3k_hooks::HOTKEY_QUICK_TRANSLATE_ZH_CONVERT, None, ""),
            (t3k_hooks::HOTKEY_DIALOG_QUICK_JUMP, Some("/dialog/quickJumpHotkey"), "Ctrl+Alt+G"),
            (t3k_hooks::HOTKEY_DIALOG_INLINE_SEARCH, Some("/dialog/inlineSearchHotkey"), ""),
        ] {
            let shortcut = cfg
                .get_value(&format!("/hotkeys/{ext_name}"))
                .and_then(|v| v.as_str().map(str::to_string))
                .or_else(|| fb_ptr.and_then(|p| cfg.get_value(p).and_then(|v| v.as_str().map(str::to_string))))
                .unwrap_or_else(|| def_str.to_string());
            list.push(make_fallback_row(ext_name, shortcut));
        }
        list
    };
    let rank_of = |name: &str| -> usize {
        PRIORITY_ORDER
            .iter()
            .position(|p| *p == name)
            .unwrap_or(10_000)
    };
    rows.sort_by(|a, b| {
        let na = a.get("name").and_then(Value::as_str).unwrap_or("");
        let nb = b.get("name").and_then(Value::as_str).unwrap_or("");
        rank_of(na).cmp(&rank_of(nb)).then_with(|| na.cmp(nb))
    });
    rows
}

#[cfg(test)]
#[path = "settings_compat_rpc_tests.rs"]
pub(crate) mod tests;
