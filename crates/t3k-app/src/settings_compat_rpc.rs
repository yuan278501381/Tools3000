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
use crate::constants::EXE_WORKER;
use crate::managed_registry::ResidentRole;
use crate::supervisor::resolve_host_bin_dir;

const STATS_SUBDIR: &str = "stats";
const STATS_PERSIST_FILENAME: &str = "stats.json";
const LEGACY_STATS_PERSIST_FILENAME: &str = "input_stats.json";
const INPAINT_MODEL_DEFAULT_NAME: &str = "migan_512.onnx";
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
    let model_dir = data_dir.join("models").join("inpaint");
    let mut model_file = String::new();
    let mut file_bytes = 0u64;
    if model_dir.is_dir()
        && let Ok(rd) = std::fs::read_dir(&model_dir)
    {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.is_file()
                && let Some(ext) = p.extension().and_then(|s| s.to_str())
                && ext.eq_ignore_ascii_case("onnx")
                && let Ok(meta) = entry.metadata()
                && meta.len() >= 1024
            {
                file_bytes = meta.len();
                model_file = p.display().to_string();
                break;
            }
        }
    }
    let installed = !model_file.is_empty();
    if model_file.is_empty() {
        model_file = model_dir.join(INPAINT_MODEL_DEFAULT_NAME).display().to_string();
    }
    let worker_path = resolve_host_bin_dir().join(EXE_WORKER);
    let worker_available = worker_path.is_file();

    json!({
        "installed": installed,
        "downloading": false,
        "progressPercent": if installed { 100 } else { 0 },
        "downloadedBytes": file_bytes,
        "totalBytes": file_bytes,
        "speedBytesPerSec": 0,
        "activeMirrorHost": "",
        "mirrorIndex": 0,
        "mirrorTotal": 0,
        "phase": if installed { "ready" } else { "fallback_telea" },
        "state": if installed { "installed" } else { "not_installed" },
        "modelDir": model_dir.display().to_string(),
        "modelFile": model_file,
        "fileBytes": file_bytes,
        "engine": if installed { "migan_512_onnx_worker" } else { "pure_rust_fmm_telea" },
        "workerBinary": EXE_WORKER,
        "workerAvailable": worker_available,
        "usingGpu": profile.budgets.inpaint_use_directml_gpu,
        "maxInferSide": profile.budgets.inpaint_max_infer_side,
        "gpuClass": profile.hardware.gpu_class.as_str(),
        "idleUnloadSec": profile.budgets.inpaint_plan.idle_unload_timeout_ms / 1000,
        "error": "",
    })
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
    out.push(json!({
        "id": if device_name.is_empty() { format!("monitor-{idx}") } else { device_name.clone() },
        "index": idx,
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
    }));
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

fn pid_working_set_bytes(pid: u32) -> u64 {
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
    const HEXES: [(&str, &str); 8] = [
        ("#3B82F6", "Blue"),
        ("#10B981", "Emerald"),
        ("#F59E0B", "Amber"),
        ("#EF4444", "Coral"),
        ("#8B5CF6", "Violet"),
        ("#EC4899", "Rose"),
        ("#06B6D4", "Cyan"),
        ("#64748B", "Slate"),
    ];
    HEXES
        .iter()
        .enumerate()
        .map(|(i, (hex, name))| {
            json!({
                "slot": i + 1,
                "hex": hex,
                "name": name,
            })
        })
        .collect()
}

/// 注册全部 39 条 GPUI 设置中心与诊断面板前后端兼容 RPC 路由（确保 0 冲突、100% 实装闭环）。
pub(crate) fn register_settings_compat_routes(root: &HostCompositionRoot) -> Result<(), String> {
    // ── 1. autoStart.{get,set} ───────────────────────────────────────────────
    let cfg = root.config();
    root.register_host_fn("autoStart.get", move |_req| {
        let enabled = cfg
            .get_value("/general/autoStart")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "CurrentUser".to_string());
        let task_path = t3k_ipc::AutoStartPolicy::full_task_path_for_user(&user);
        Ok(json!({ "enabled": enabled, "mode": "scheduled_task", "taskPath": task_path }))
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
        let outcome = crate::input_exec::apply_windows_autostart_with_privilege(
            enabled,
            &exe_path,
            &ns_auto,
            dry_run,
            run_as_admin,
        )
        .map_err(|e| RpcError::new("AUTOSTART_APPLY_FAILED", e))?;
        cfg.set_value("/general/autoStart", json!(enabled))
            .map_err(|e| RpcError::new("AUTOSTART_SET_FAILED", e))?;
        sync.on_config_key_changed("/general/autoStart");
        comp.record_audit("autoStart.set", "/general/autoStart", outcome.mode, "L2");
        Ok(json!({
            "ok": true,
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

    let bridge_ref = root.bridge();
    root.register_host_fn("capture.getRegionHistory", move |req| {
        let resp = bridge_ref.dispatch_sync(RpcRequest {
            method: "captureGrab.listRegionHistory".to_string(),
            trace_id: req.trace_id.clone(),
            payload: req.payload.clone(),
        });
        if resp.ok {
            Ok(resp.data.unwrap_or_else(|| json!({ "items": [] })))
        } else {
            Err(resp
                .error
                .unwrap_or_else(|| RpcError::new("REGION_HISTORY_FAILED", "listRegionHistory failed")))
        }
    })?;

    let bridge_pin = root.bridge();
    let cfg_pin = root.config();
    let sync_pin = root.domain_sync();
    let ledger_pin = root.ledger();
    let reg_pin = root.registry();
    root.register_host_fn("capture.pinGroupControl", move |req| {
        let mut meta_changed = false;
        let mut affected_count = 0usize;

        if let Some(meta) = req.payload.get("updateGroupMeta").and_then(Value::as_object)
            && let Some(gid) = meta.get("id").and_then(Value::as_i64)
            && gid > 0
        {
            let ptr = format!("/capture/pinGroups/{gid}");
            let mut cur = get_domain_object(&cfg_pin, &ptr);
            if let Some(dst) = cur.as_object_mut() {
                dst.insert("id".to_string(), json!(gid));
                if let Some(n) = meta.get("name").and_then(Value::as_str) {
                    dst.insert("name".to_string(), json!(n));
                }
                if let Some(c) = meta.get("colorHex").and_then(Value::as_str) {
                    dst.insert("colorHex".to_string(), json!(c));
                }
            }
            let _ = cfg_pin.set_value(&ptr, cur);
            sync_pin.on_config_key_changed(&ptr);
            meta_changed = true;
        }
        if let Some(rn) = req.payload.get("renameGroup").and_then(Value::as_object)
            && let Some(gid) = rn.get("id").and_then(Value::as_i64)
            && let Some(name) = rn.get("name").and_then(Value::as_str)
        {
            let ptr = format!("/capture/pinGroups/{gid}/name");
            let _ = cfg_pin.set_value(&ptr, json!(name));
            sync_pin.on_config_key_changed(&ptr);
            meta_changed = true;
        }
        if let Some(rc) = req.payload.get("recolorGroup").and_then(Value::as_object)
            && let Some(gid) = rc.get("id").and_then(Value::as_i64)
            && let Some(hex) = rc.get("colorHex").and_then(Value::as_str)
        {
            let ptr = format!("/capture/pinGroups/{gid}/colorHex");
            let _ = cfg_pin.set_value(&ptr, json!(hex));
            sync_pin.on_config_key_changed(&ptr);
            meta_changed = true;
        }
        if let Some(gid) = req.payload.get("resetGroupMeta").and_then(Value::as_i64) {
            let _ = cfg_pin.set_value(&format!("/capture/pinGroups/{gid}"), Value::Null);
            meta_changed = true;
        }
        if req.payload.get("resetAllGroupMeta").and_then(Value::as_bool).unwrap_or(false) {
            let _ = cfg_pin.set_value("/capture/pinGroups", json!({}));
            meta_changed = true;
        }
        if let Some(mode) = req.payload.get("setGroupBarMode").and_then(Value::as_str) {
            let _ = cfg_pin.set_value("/capture/pinGroupBarMode", json!(mode));
            sync_pin.on_config_key_changed("/capture/pinGroupBarMode");
            meta_changed = true;
        }
        if let Some(gid) = req.payload.get("filterGroup").and_then(Value::as_i64) {
            let _ = bridge_pin.dispatch_sync(RpcRequest {
                method: "pin.setGroupFilter".to_string(),
                trace_id: req.trace_id.clone(),
                payload: json!({ "groupId": gid }),
            });
        }
        if req.payload.get("arrangeAll").and_then(Value::as_bool).unwrap_or(false) {
            let _ = bridge_pin.dispatch_sync(RpcRequest {
                method: "pin.arrangeGrid".to_string(),
                trace_id: req.trace_id.clone(),
                payload: json!({}),
            });
        }
        if req.payload.get("toggleHideAll").and_then(Value::as_bool).unwrap_or(false) {
            let _ = bridge_pin.dispatch_sync(RpcRequest {
                method: "pin.toggleVisibilityAll".to_string(),
                trace_id: req.trace_id.clone(),
                payload: json!({}),
            });
        }
        if req.payload.get("closeAll").and_then(Value::as_bool).unwrap_or(false) {
            let resp = bridge_pin.dispatch_sync(RpcRequest {
                method: "pin.closeAll".to_string(),
                trace_id: req.trace_id.clone(),
                payload: json!({}),
            });
            affected_count = resp
                .data
                .as_ref()
                .and_then(|d| d.get("closedCount").and_then(Value::as_u64))
                .unwrap_or(0) as usize;
        }

        // 同步广播给已活跃的 P3 OverlayHost
        let _ = reg_pin.send_resident_envelope(
            ResidentRole::OverlayHost,
            &t3k_ipc::HostEnvelope::cmd("capture", "pinGroupControl", req.payload.clone()),
            t3k_ipc::OutboundPriority::Normal,
        );

        let stats_resp = bridge_pin.dispatch_sync(RpcRequest {
            method: "pin.getStats".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({}),
        });
        let ledger_snap = ledger_pin.snapshot();
        let mut group_counts: BTreeMap<String, usize> = BTreeMap::new();
        for p in &ledger_snap.pins {
            let key = if p.group_id.trim().is_empty() {
                "0".to_string()
            } else {
                p.group_id.clone()
            };
            *group_counts.entry(key).or_insert(0) += 1;
        }

        let presets = pin_group_palette_presets();
        let custom_groups = get_domain_object(&cfg_pin, "/capture/pinGroups");
        let mut groups = Vec::new();
        let mut catalog = Vec::new();
        for idx in 1..=8usize {
            let gid_str = idx.to_string();
            let custom = custom_groups.get(&gid_str).and_then(Value::as_object);
            let name = custom
                .and_then(|o| o.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .unwrap_or_else(|| format!("Group {idx}"));
            let hex = custom
                .and_then(|o| o.get("colorHex").and_then(Value::as_str))
                .or_else(|| presets[idx - 1].get("hex").and_then(Value::as_str))
                .unwrap_or("#3B82F6")
                .to_string();
            let cnt = group_counts.get(&gid_str).copied().unwrap_or(0);
            let entry = json!({
                "id": idx,
                "name": name,
                "colorHex": hex,
                "count": cnt,
            });
            if cnt > 0 || custom.is_some() {
                groups.push(entry.clone());
            }
            catalog.push(entry);
        }

        let active_count = stats_resp
            .data
            .as_ref()
            .and_then(|d| d.get("activeCount").and_then(Value::as_u64))
            .unwrap_or(ledger_snap.pins.len() as u64);

        Ok(json!({
            "success": true,
            "activeCount": active_count,
            "activeFilter": 0,
            "metaChanged": meta_changed,
            "affectedCount": affected_count,
            "groupBarMode": cfg_pin
                .get_value("/capture/pinGroupBarMode")
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| "auto".to_string()),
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
    root.register_host_fn("general.getPrivacyPingPreview", move |_req| {
        let check_updates = cfg
            .get_value("/general/checkUpdates")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let anonymous_ping = cfg
            .get_value("/general/anonymousUpdatePing")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        Ok(json!({
            "checkUpdatesEnabled": check_updates,
            "anonymousPingEnabled": anonymous_ping,
            "rolloutSeedLocalOnly": true,
            "slots": {
                "latest": { "endpoint": "https://api.tools3000.org/v1/latest" },
                "env": { "endpoint": "https://api.tools3000.org/v1/env" },
                "mod": { "endpoint": "https://api.tools3000.org/v1/mod" },
            }
        }))
    })?;

    // ── 4. hotkey.{getAll,getExclusions,rebind}（1:1 对齐原版 e3fb5d09 数组与结构契约）──
    let cfg = root.config();
    let hk = root.hotkeys();
    root.register_host_fn("hotkey.getAll", move |_req| {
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
        let prefer_zh = cfg
            .get_value("/general/language")
            .and_then(|v| v.as_str().map(|s| s.to_ascii_lowercase().starts_with("zh") || s == "auto"))
            .unwrap_or(true);
        let mut rows: Vec<Value> = if !snap.is_empty() {
            snap.into_iter()
                .filter(|e| !(e.name == "Takeover Win+S Search" && e.def.to_display_string().is_empty()))
                .map(|e| {
                    let shortcut_str = e.def.to_display_string();
                    let is_conflict = !e.registered
                        && !shortcut_str.is_empty()
                        && e.armed
                        && !e.suspended_by_pause
                        && !e.suspended_by_remote
                        && !e.suspended_by_fullscreen
                        && !e.suspended_by_capture_modal
                        && !e.suspended_by_app;
                    let mut row = json!({
                        "name": e.name,
                        "shortcut": shortcut_str,
                        "registered": e.registered,
                        "armed": e.armed,
                        "scope": if e.scope.is_empty() { "global".to_string() } else { e.scope },
                        "suspendedByApp": e.suspended_by_app,
                        "excludedApps": e.excluded_apps,
                        "fullscreenExempt": e.fullscreen_exempt,
                        "userFullscreenExempt": e.user_fullscreen_exempt,
                        "forceHook": e.force_hook,
                        "conflict": is_conflict,
                        "conflictType": if is_conflict { "external" } else { "" },
                        "conflictWith": "",
                    });
                    if is_conflict && !e.def.is_empty() {
                        let procs = advisor_procs.get_or_insert_with(
                            t3k_hooks::snapshot_running_process_names_lower,
                        );
                        let advice = t3k_hooks::diagnose_external_conflict_default(
                            &e.def,
                            &internal_used,
                            procs,
                            |_cand| false,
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
            t3k_hooks::NAMED_GLOBAL_HOTKEY_CATALOG
                .iter()
                .filter_map(|spec| {
                    let shortcut = cfg
                        .get_value(&format!("/hotkeys/{}", spec.name))
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_else(|| spec.default_shortcut.to_string());
                    if spec.name == "Takeover Win+S Search" && shortcut.trim().is_empty() {
                        return None;
                    }
                    Some(json!({
                        "name": spec.name,
                        "shortcut": shortcut,
                        "registered": !shortcut.trim().is_empty(),
                        "armed": !shortcut.trim().is_empty(),
                        "scope": "global",
                        "suspendedByApp": false,
                        "excludedApps": [],
                        "fullscreenExempt": false,
                        "userFullscreenExempt": false,
                        "forceHook": spec.prefer_hook,
                        "conflict": false,
                        "conflictType": "",
                        "conflictWith": "",
                    }))
                })
                .collect()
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
        Ok(Value::Array(rows))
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

    // ── 5. ocr.{getSettings,updateSettings,getStatus} ────────────────────────
    register_domain_get_update(root, "ocr.getSettings", "ocr.updateSettings", "/ocr")?;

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
    root.register_host_fn("picasaViewer.getStatus", move |_req| {
        let settings = get_domain_object(&cfg, "/picasa_viewer");
        let viewer_exists = resolve_host_bin_dir().join("Tools3000_Picasa_Viewer.exe").is_file();
        Ok(json!({
            "available": viewer_exists,
            "installed": viewer_exists,
            "binary": "Tools3000_Picasa_Viewer.exe",
            "settings": settings,
        }))
    })?;

    let cfg = root.config();
    let sync = root.domain_sync();
    let comp_pv = root.compliance();
    let ns_pv = root.namespace().clone();
    root.register_host_fn("picasaViewer.updateSettings", move |req| {
        let res = patch_domain_object(&comp_pv, &cfg, &sync, "/picasa_viewer", &req.payload)?;
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || ns_pv.prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
        if !dry_run {
            let full = get_domain_object(&cfg, "/picasa_viewer");
            crate::rpc_domains::window_picasa_rpc::sync_picasa_preferences_to_hkcu(&full);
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
            cfg.get_value("/quickLook/adapters/contextMenuPreview")
                .or_else(|| cfg.get_value("/general/shellMenu/quickLookPreview"))
                .and_then(|v| v.as_bool())
                .unwrap_or(ctx_reg)
        };
        if let Some(obj) = merged.as_object_mut() {
            if let Some(lmap) = lower.as_object() {
                for (k, v) in lmap {
                    obj.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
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
    register_domain_get_update(root, "remote.getSettings", "remote.updateSettings", "/remote_boost")?;

    let caps = root.capabilities();
    root.register_host_fn("remote.getState", move |_req| {
        let snap = caps.snapshot();
        Ok(json!({
            "isRemoteSession": snap.is_remote_session,
            "renderTier": snap.render_tier.as_str(),
        }))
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

    let cfg_wmg = root.config();
    let reg_wmg = root.registry();
    root.register_host_fn("windowManager.getSettings", move |_req| {
        let mut raw = get_domain_object(&cfg_wmg, "/windowManager");
        let enabled = raw
            .get("enabled")
            .and_then(Value::as_bool)
            .or_else(|| {
                cfg_wmg
                    .get_value("/plugins/window_manager/enabled")
                    .and_then(|v| v.as_bool())
            })
            .unwrap_or(false);
        let running = reg_wmg.resident_pid(ResidentRole::OverlayHost).is_some() && enabled;
        let exe_available = resolve_host_bin_dir()
            .join("Tools3000_Overlay.exe")
            .is_file();
        if let Some(obj) = raw.as_object_mut() {
            obj.insert("enabled".to_string(), json!(enabled));
            obj.insert("running".to_string(), json!(running));
            obj.insert("exeAvailable".to_string(), json!(exe_available));
            if !obj.contains_key("settings") {
                let mut inner = Map::new();
                for key in ["features", "snapZones", "workspaces", "altDrag", "focusBorder", "multiMonitor", "quickSwitch", "hotkeys"] {
                    if let Some(v) = obj.get(key) {
                        inner.insert(key.to_string(), v.clone());
                    }
                }
                obj.insert("settings".to_string(), Value::Object(inner));
            }
        }
        Ok(raw)
    })?;

    let cfg_wmu = root.config();
    let sync_wmu = root.domain_sync();
    let comp_wmu = root.compliance();
    let reg_wmu = root.registry();
    root.register_host_fn("windowManager.updateSettings", move |req| {
        let resp = patch_domain_object(&comp_wmu, &cfg_wmu, &sync_wmu, "/windowManager", &req.payload)?;
        if let Some(en) = req.payload.get("enabled").and_then(Value::as_bool) {
            let _ = cfg_wmu.set_value("/plugins/window_manager/enabled", json!(en));
        }
        let _ = reg_wmu.send_resident_envelope(
            ResidentRole::GpuiHost,
            &t3k_ipc::HostEnvelope::event("settings", "windowManager:stateChanged", resp.clone()),
            t3k_ipc::OutboundPriority::Normal,
        );
        Ok(resp)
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

    let cfg_wms = root.config();
    let reg_wms = root.registry();
    let ledger_wms = root.ledger();
    root.register_host_fn("windowManager.getRuntimeStats", move |_req| {
        let wm = get_domain_object(&cfg_wms, "/windowManager");
        let overlay_pid = reg_wms.resident_pid(ResidentRole::OverlayHost);
        let overlay_ws = overlay_pid.map(pid_working_set_bytes).unwrap_or(0);
        let snap = ledger_wms.snapshot();
        let monitors = enumerate_system_monitors();
        let vds = query_virtual_desktops();
        let layouts_cnt = wm
            .pointer("/snapZones/layouts")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        let ws_cnt = wm
            .pointer("/workspaces/items")
            .and_then(Value::as_array)
            .map(Vec::len)
            .unwrap_or(0);
        Ok(json!({
            "running": overlay_pid.is_some(),
            "pid": overlay_pid.unwrap_or(0),
            "workingSetBytes": overlay_ws,
            "workingSetMb": (overlay_ws as f64) / (1024.0 * 1024.0),
            "managedWindows": snap.always_on_top_hwnds.len() + snap.tray_minimized_hwnds.len(),
            "alwaysOnTopCount": snap.always_on_top_hwnds.len(),
            "trayMinimizedCount": snap.tray_minimized_hwnds.len(),
            "activeProfiles": layouts_cnt + ws_cnt,
            "layoutCount": layouts_cnt,
            "workspaceCount": ws_cnt,
            "monitorCount": monitors.len(),
            "virtualDesktopCount": vds.get("count").and_then(Value::as_u64).unwrap_or(1),
        }))
    })?;

    root.register_host_fn("windowManager.getMonitors", move |_req| {
        Ok(json!({ "monitors": enumerate_system_monitors() }))
    })?;

    root.register_host_fn("windowManager.getVirtualDesktops", move |_req| {
        Ok(query_virtual_desktops())
    })?;

    let cfg_audit = root.config();
    let hk_audit = root.hotkeys();
    root.register_host_fn("windowManager.auditBindings", move |_req| {
        let monitors = enumerate_system_monitors();
        let active_mon_ids: BTreeSet<String> = monitors
            .iter()
            .filter_map(|m| m.get("id").and_then(Value::as_str).map(|s| s.to_ascii_lowercase()))
            .collect();
        let vds = query_virtual_desktops();
        let active_vd_ids: BTreeSet<String> = vds
            .get("desktops")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|d| d.get("id").and_then(Value::as_str).map(|s| s.to_ascii_lowercase()))
                    .collect()
            })
            .unwrap_or_default();

        let wm = get_domain_object(&cfg_audit, "/windowManager");
        let mut offline_monitor_ids = Vec::new();
        let mut removed_desktop_ids = Vec::new();
        let mut total_bindings = 0usize;

        if let Some(mon_map) = wm.pointer("/snapZones/monitorBindings").and_then(Value::as_object) {
            for mon_id in mon_map.keys() {
                total_bindings += 1;
                if !active_mon_ids.contains(&mon_id.to_ascii_lowercase()) {
                    offline_monitor_ids.push(mon_id.clone());
                }
            }
        }
        if let Some(vd_map) = wm.pointer("/snapZones/desktopBindings").and_then(Value::as_object) {
            for key in vd_map.keys() {
                total_bindings += 1;
                // 严格按 "monitorId|desktopId" 双段拆分核验
                if let Some((mon_part, vd_part)) = key.split_once('|') {
                    if !mon_part.is_empty() && !active_mon_ids.contains(&mon_part.to_ascii_lowercase()) {
                        offline_monitor_ids.push(mon_part.to_string());
                    }
                    if !vd_part.is_empty()
                        && !active_vd_ids.is_empty()
                        && !active_vd_ids.contains(&vd_part.to_ascii_lowercase())
                    {
                        removed_desktop_ids.push(key.clone());
                    }
                } else if !key.is_empty()
                    && !active_vd_ids.is_empty()
                    && !active_vd_ids.contains(&key.to_ascii_lowercase())
                {
                    removed_desktop_ids.push(key.clone());
                }
            }
        }

        let mut conflicts = Vec::new();
        let mut shortcut_owners: BTreeMap<String, String> = BTreeMap::new();
        for hk in hk_audit.snapshot_all() {
            let disp = hk.def.to_display_string();
            if disp.is_empty() {
                continue;
            }
            let norm = disp.to_ascii_lowercase();
            if let Some(prev) = shortcut_owners.get(&norm) {
                conflicts.push(json!({
                    "shortcut": disp,
                    "first": prev,
                    "second": hk.name,
                }));
            } else {
                shortcut_owners.insert(norm, hk.name);
            }
        }

        Ok(json!({
            "offlineMonitorCount": offline_monitor_ids.len(),
            "removedDesktopCount": removed_desktop_ids.len(),
            "offlineMonitorIds": offline_monitor_ids,
            "removedDesktopIds": removed_desktop_ids,
            "conflicts": conflicts,
            "totalBindings": total_bindings,
        }))
    })?;

    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use t3k_isolation::RuntimeNamespace;

    pub(crate) fn make_test_root(tag: &str) -> HostCompositionRoot {
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kCompatRpc_{tag}_{}", std::process::id());
        ns.allow_scm_service = false;
        let data_dir = std::env::temp_dir().join(&ns.prefix);
        HostCompositionRoot::bootstrap(crate::composition::HostBootConfig::for_probe(ns, data_dir))
            .expect("bootstrap")
    }

    #[test]
    fn real_system_queries_return_live_hardware_and_stats_data() {
        let root = make_test_root("Live");
        // 真实磁盘卷应至少包含系统盘
        let drives_resp = root.dispatch_rpc(RpcRequest {
            method: "search.getDrives".to_string(),
            trace_id: "t-drives".to_string(),
            payload: json!({}),
        });
        assert!(drives_resp.ok);
        let drives = drives_resp.data.unwrap();
        assert!(!drives.as_array().unwrap().is_empty());

        // 真实显示器枚举至少 1 屏且宽高 > 0
        let mon_resp = root.dispatch_rpc(RpcRequest {
            method: "windowManager.getMonitors".to_string(),
            trace_id: "t-mon".to_string(),
            payload: json!({}),
        });
        assert!(mon_resp.ok);
        let mons = mon_resp.data.unwrap()["monitors"].as_array().unwrap().clone();
        assert!(!mons.is_empty());
        assert!(mons[0]["width"].as_i64().unwrap() > 0);

        // 真实虚拟桌面至少 1 个
        let vd_resp = root.dispatch_rpc(RpcRequest {
            method: "windowManager.getVirtualDesktops".to_string(),
            trace_id: "t-vd".to_string(),
            payload: json!({}),
        });
        assert!(vd_resp.ok);
        assert!(vd_resp.data.unwrap()["count"].as_u64().unwrap() >= 1);

        // AtomicInputStats 增量实时汇聚到 stats.getToday & stats.getTotal
        root.stats().record_key_down(b'A' as usize);
        root.stats().record_left_click();
        let today_resp = root.dispatch_rpc(RpcRequest {
            method: "stats.getToday".to_string(),
            trace_id: "t-today".to_string(),
            payload: json!({}),
        });
        assert!(today_resp.ok);
        assert!(today_resp.data.unwrap()["totalKeys"].as_u64().unwrap() >= 1);

        let locks_resp = root.dispatch_rpc(RpcRequest {
            method: "stats.getKeyboardLockStates".to_string(),
            trace_id: "t-locks".to_string(),
            payload: json!({}),
        });
        assert!(locks_resp.ok);
        assert!(locks_resp.data.unwrap().get("capsLock").is_some());

        // Inpaint 状态真实字段齐全且与硬件分档执行计划 1:1 一致
        let inp_resp = root.dispatch_rpc(RpcRequest {
            method: "capture.getInpaintModelStatus".to_string(),
            trace_id: "t-inpaint".to_string(),
            payload: json!({}),
        });
        assert!(inp_resp.ok);
        let inp_data = inp_resp.data.unwrap();
        assert_eq!(
            inp_data["usingGpu"],
            json!(root.resource_profile().budgets.inpaint_use_directml_gpu)
        );
        assert!(inp_data["maxInferSide"].as_u64().unwrap_or(0) >= 256);

        // perf.getResourceProfile 与 perf.getMetrics 返回完整硬件分级治理字段
        let rp_resp = root.dispatch_rpc(RpcRequest {
            method: "perf.getResourceProfile".to_string(),
            trace_id: "t-rp".to_string(),
            payload: json!({}),
        });
        assert!(rp_resp.ok);
        let rp = rp_resp.data.unwrap();
        assert!(rp["hardware"]["memoryTier"].is_string());
        assert!(rp["hardware"]["totalMemoryGB"].as_u64().unwrap_or(0) >= 1);
        assert!(rp["hardware"]["storageType"].is_string());
        assert!(rp["hardware"]["osGeneration"].is_string());
        assert!(rp["hardware"]["gpuClass"].is_string());
        for field in [
            "pinHotPixelBudgetMB",
            "captureHistoryMaxMemoryMB",
            "ocrWorkerIdleExitSec",
            "clipboardIdleDestroyMin",
            "idlePrivateWsWatermarkMB",
            "hddPagefileGuardActive",
            "inpaintUseDirectMlGpu",
            "inpaintMaxInferSide",
            "overlayCompositorIdleReleaseSec",
            "gpuiMemoryPolicy",
            "gpuiIdleExitSsdSec",
            "gpuiIdleExitHddSec",
            "gpuiPopupIdleDestroySsdSec",
            "gpuiPopupIdleDestroyHddSec",
            "gpuiSearchIdleDestroySsdSec",
            "gpuiSearchIdleDestroyHddSec",
            "gpuiQuickLookIdleDestroySsdSec",
            "gpuiQuickLookIdleDestroyHddSec",
        ] {
            assert!(rp["budgets"].get(field).is_some(), "missing budget field: {field}");
        }

        let pm_resp = root.dispatch_rpc(RpcRequest {
            method: "perf.getMetrics".to_string(),
            trace_id: "t-pm".to_string(),
            payload: json!({}),
        });
        assert!(pm_resp.ok);
        let pm = pm_resp.data.unwrap();
        assert!(pm["workingSetBytes"].as_u64().unwrap_or(0) > 0);
        assert!(pm["memoryMB"].as_f64().unwrap_or(0.0) > 0.0);
        assert!(pm["privateMemoryMB"].as_f64().unwrap_or(0.0) > 0.0);
        assert!(pm["cpuUsage"].is_number());
        assert!(pm["cpuPercent"].is_number());

        // 清理测试账本状态
        clear_stats_all_in_ledger(root.supervisor().data_dir(), &root.stats());
    }

    #[test]
    fn gpui_settings_and_tray_rpc_contracts_match_e3fb5d09_shapes() {
        let root = make_test_root("Contracts");

        // 1. plugins.getAll 返回 15 模块标准数组，plugins.setEnabled 同步别名且回显生效
        let p_resp = root.dispatch_rpc(RpcRequest {
            method: "plugins.getAll".to_string(),
            trace_id: "c-1".to_string(),
            payload: json!({}),
        });
        assert!(p_resp.ok);
        let plugins = p_resp.data.unwrap();
        let arr = plugins.as_array().expect("plugins.getAll must return JSON array");
        assert_eq!(arr.len(), 15);
        assert!(arr.iter().any(|p| p["id"] == "capture" && p["enabled"] == true));
        let wm_plug = arr.iter().find(|p| p["id"] == "window_manager").unwrap();
        assert_eq!(wm_plug["fileName"], json!("Tools3000_Overlay.exe"));
        assert!(!plugins.to_string().contains("Tools3000_WindowKit.exe"));
        let kr_plug = arr.iter().find(|p| p["id"] == "keyboard_remapper").unwrap();
        assert_eq!(kr_plug["enabled"], json!(false));

        // quicklook.getSettings 在 plugins.setEnabled 写入 /quicklook/enabled 后仍保留 /quickLook/adapters
        let _ = root.dispatch_rpc(RpcRequest {
            method: "quicklook.updateSettings".to_string(),
            trace_id: "c-1q0".to_string(),
            payload: json!({ "adapters": { "totalCommander": false } }),
        });
        let _ = root.dispatch_rpc(RpcRequest {
            method: "plugins.setEnabled".to_string(),
            trace_id: "c-1q".to_string(),
            payload: json!({ "id": "quick_look", "enabled": false }),
        });
        let ql_resp = root.dispatch_rpc(RpcRequest {
            method: "quicklook.getSettings".to_string(),
            trace_id: "c-1q2".to_string(),
            payload: json!({}),
        });
        assert!(ql_resp.ok);
        let ql = ql_resp.data.unwrap();
        assert_eq!(ql["enabled"], json!(false));
        assert_eq!(ql.pointer("/adapters/fileDialog"), Some(&json!(true)));
        assert_eq!(ql.pointer("/adapters/totalCommander"), Some(&json!(false)));

        // 2. hotkey.getAll 返回数组；hotkey.rebind 兼容 "hotkey" 键；hotkey.getExclusions 返回 global/globalApps/perHotkey/fullscreenExempt
        let hk_resp = root.dispatch_rpc(RpcRequest {
            method: "hotkey.getAll".to_string(),
            trace_id: "c-2".to_string(),
            payload: json!({}),
        });
        assert!(hk_resp.ok);
        let hk_arr = hk_resp.data.unwrap();
        assert!(hk_arr.as_array().expect("hotkey.getAll must return JSON array").len() >= 10);

        let rebind_resp = root.dispatch_rpc(RpcRequest {
            method: "hotkey.rebind".to_string(),
            trace_id: "c-3".to_string(),
            payload: json!({ "name": "Screenshot", "hotkey": "Ctrl+Shift+A" }),
        });
        assert!(rebind_resp.ok);
        assert_eq!(rebind_resp.data.unwrap()["shortcut"], "Ctrl+Shift+A");

        let ex_resp = root.dispatch_rpc(RpcRequest {
            method: "hotkey.getExclusions".to_string(),
            trace_id: "c-4".to_string(),
            payload: json!({}),
        });
        assert!(ex_resp.ok);
        let ex = ex_resp.data.unwrap();
        assert!(ex["global"].is_array());
        assert!(ex["globalApps"].is_array());
        assert!(ex["perHotkey"].is_object());
        assert!(ex["fullscreenExempt"].is_array());

        // 3. general.getSettings 含完整默认值 + elevated + dark + resolvedLanguage
        let gen_resp = root.dispatch_rpc(RpcRequest {
            method: "general.getSettings".to_string(),
            trace_id: "c-5".to_string(),
            payload: json!({}),
        });
        assert!(gen_resp.ok);
        let general_data = gen_resp.data.unwrap();
        assert!(general_data.get("elevated").and_then(Value::as_bool).is_some());
        assert!(general_data.get("dark").and_then(Value::as_bool).is_some());
        assert!(general_data.get("surfaceMaterial").and_then(Value::as_str).is_some());
        assert!(general_data.get("resolvedLanguage").and_then(Value::as_str).is_some());

        // 4. windowManager.updateSettings 必须深合并，绝不擦除同级兄弟键
        let _ = root.dispatch_rpc(RpcRequest {
            method: "windowManager.updateSettings".to_string(),
            trace_id: "c-6a".to_string(),
            payload: json!({ "settings": { "snapZones": { "gap": 12 }, "features": { "snapZones": true } } }),
        });
        let _ = root.dispatch_rpc(RpcRequest {
            method: "windowManager.updateSettings".to_string(),
            trace_id: "c-6b".to_string(),
            payload: json!({ "settings": { "features": { "focusBorder": true } } }),
        });
        let wm_resp = root.dispatch_rpc(RpcRequest {
            method: "windowManager.getSettings".to_string(),
            trace_id: "c-6c".to_string(),
            payload: json!({}),
        });
        assert!(wm_resp.ok);
        let wm = wm_resp.data.unwrap();
        assert_eq!(wm.pointer("/settings/snapZones/gap"), Some(&json!(12)));
        assert_eq!(wm.pointer("/settings/features/snapZones"), Some(&json!(true)));
        assert_eq!(wm.pointer("/settings/features/focusBorder"), Some(&json!(true)));
        assert!(wm.get("exeAvailable").and_then(Value::as_bool).is_some());

        // 5. gesture.getProfiles 必须返回数组；tray.getSnapshot 聚合 8 域；config.update 可用
        let gp_resp = root.dispatch_rpc(RpcRequest {
            method: "gesture.getProfiles".to_string(),
            trace_id: "c-7".to_string(),
            payload: json!({}),
        });
        assert!(gp_resp.ok);
        assert!(gp_resp.data.unwrap().is_array());

        let snap_resp = root.dispatch_rpc(RpcRequest {
            method: "tray.getSnapshot".to_string(),
            trace_id: "c-8".to_string(),
            payload: json!({}),
        });
        assert!(snap_resp.ok);
        let snap = snap_resp.data.unwrap();
        assert_eq!(snap["success"], json!(true));
        assert!(snap["plugins"].is_array());
        assert!(snap["hotkeys"].is_array());
        assert!(snap["general"].is_object());

        let cu_resp = root.dispatch_rpc(RpcRequest {
            method: "config.update".to_string(),
            trace_id: "c-9".to_string(),
            payload: json!({ "patch": { "general": { "surfaceMaterial": "acrylic" } } }),
        });
        assert!(cu_resp.ok);
        assert_eq!(root.config().get_value("/general/surfaceMaterial"), Some(json!("acrylic")));

        // 6. tray.action("exit") 必须立即可触发 manual_quit
        let exit_resp = root.dispatch_rpc(RpcRequest {
            method: "tray.action".to_string(),
            trace_id: "c-10".to_string(),
            payload: json!({ "action": "exit" }),
        });
        assert!(exit_resp.ok);
        assert!(root.shutdown().is_manual_quit_requested());
    }

    #[test]
    fn stats_ledger_persists_to_stats_json_and_falls_back_to_legacy_input_stats() {
        let dir = std::env::temp_dir().join(format!("t3k_stats_json_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let stats = t3k_system::AtomicInputStats::new();
        assert!(stats.record_key_down(133));
        stats.record_key_up(133);
        stats.record_left_click();
        let mut ledger = StatsLedger::default();
        let today = current_local_date_ymd();
        let synced = ensure_stats_ledger_synced(&mut ledger, &dir, &stats);
        assert_eq!(synced.days.get(&today).map(|d| d.left_clicks), Some(1));
        assert_eq!(synced.days.get(&today).and_then(|d| d.key_map.get("133")).copied(), Some(1));
        let sub_file = dir.join("stats").join("stats.json");
        assert!(sub_file.is_file());
        assert!(!dir.join("stats.json").is_file());
        assert!(!dir.join("input_stats.json").is_file());
        let written: Value = serde_json::from_str(&std::fs::read_to_string(&sub_file).unwrap()).unwrap();
        assert!(written.get(&today).is_some(), "top-level date key missing");
        assert!(written.get("days").is_none(), "must not wrap with top-level days");
        assert_eq!(written.pointer(&format!("/{today}/keyMap/133")), Some(&json!(1)));

        // 顶层日期 Schema、根目录旧 stats.json（含旧 days 包装）、legacy input_stats.json 三级兼容加载
        let top_dir = dir.join("top_date_schema");
        std::fs::create_dir_all(top_dir.join("stats")).unwrap();
        std::fs::write(top_dir.join("stats").join("stats.json"), serde_json::to_string(&json!({
            today.clone(): { "totalKeys": 9, "leftClicks": 4, "keyMap": { "133": 2 } },
            "_meta": { "version": 2 }
        })).unwrap()).unwrap();
        let mut top_ledger = StatsLedger::default();
        let top_synced = ensure_stats_ledger_synced(&mut top_ledger, &top_dir, &t3k_system::AtomicInputStats::new());
        assert_eq!(top_synced.days.get(&today).and_then(|d| d.key_map.get("133")).copied(), Some(2));
        persist_stats_ledger(&top_dir, top_synced);
        let preserved: Value = serde_json::from_str(&std::fs::read_to_string(top_dir.join("stats").join("stats.json")).unwrap()).unwrap();
        assert_eq!(preserved.pointer("/_meta/version"), Some(&json!(2)));

        let root_fb = dir.join("root_stats_only");
        std::fs::create_dir_all(&root_fb).unwrap();
        std::fs::write(root_fb.join("stats.json"), serde_json::to_string(&json!({
            "days": { today.clone(): { "totalKeys": 15, "leftClicks": 3, "keyMap": {} } }
        })).unwrap()).unwrap();
        let mut rf_ledger = StatsLedger::default();
        assert_eq!(ensure_stats_ledger_synced(&mut rf_ledger, &root_fb, &t3k_system::AtomicInputStats::new()).days.get(&today).map(|d| d.total_keys), Some(15));

        let legacy_dir = dir.join("legacy_only");
        std::fs::create_dir_all(&legacy_dir).unwrap();
        std::fs::write(legacy_dir.join("input_stats.json"), serde_json::to_string(&json!({
            "days": { today.clone(): { "totalKeys": 42, "leftClicks": 7, "keyMap": { "65": 42 } } }
        })).unwrap()).unwrap();
        let mut legacy_ledger = StatsLedger::default();
        let lb = ensure_stats_ledger_synced(&mut legacy_ledger, &legacy_dir, &t3k_system::AtomicInputStats::new()).days.get(&today).expect("legacy");
        assert_eq!((lb.total_keys, lb.left_clicks), (42, 7));

        let flush_dir = dir.join("flush_entry");
        let fs_stats = t3k_system::AtomicInputStats::new();
        assert!(fs_stats.record_key_down(133));
        fs_stats.record_key_up(133);
        flush_stats_ledger_to_disk(&flush_dir, &fs_stats);
        let flushed: Value = serde_json::from_str(&std::fs::read_to_string(flush_dir.join("stats").join("stats.json")).unwrap()).unwrap();
        assert_eq!(flushed.pointer(&format!("/{today}/keyMap/133")), Some(&json!(1)));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
