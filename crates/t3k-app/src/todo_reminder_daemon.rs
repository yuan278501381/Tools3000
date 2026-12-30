//! To Do 后台零轮询定时提醒守护线程 + Win32 COM `IShellLinkW` 快捷方式工厂（含 `PKEY_AppUserModel_ID`）。
//!
//! 严格对齐 `main` To Do 提醒契约：
//! 1. 使用 Win32 `FindFirstChangeNotificationW` 监听 `<data_dir>/todo` 文件变更，并按
//!    `(earliest_future_ms - now_ms)` 精准睡眠（0 忙轮询，支持停止 Event 瞬时退出）；
//! 2. 解析 `reminder_at` 时使用本机实时 `GetTimeZoneInformation` UTC 偏移，杜绝零时区漂移；
//! 3. 到期触发时校验 `/plugins/todo/enabled` 与 `/todo/enabled`，向 GPUI 推送 `todo:reminderDue`
//!    并触发托盘通知，且以 `(task_id, reminder_at)` 幂等防重；
//! 4. 提供通用 COM `IShellLinkW` + `IPropertyStore` 创建/更新 `.lnk` 快捷方式工具（供 To Do 固定清单、
//!    WindowKit 工作区桌面快捷方式与 `--update-shortcuts` 复用）。

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_logging::{t3k_info, t3k_warn};

use crate::managed_registry::{ManagedChildRegistry, ResidentRole};

const MAX_IDLE_WAIT_MS: u32 = 15 * 60 * 1000;
const DUE_GRACE_PAST_MS: i64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TodoReminderItem {
    pub task_id: String,
    pub list_id: String,
    pub title: String,
    pub due_date: String,
    pub reminder_at: String,
    pub reminder_unix_ms: i64,
    pub assignee: String,
}

/// 查询当前本机实时 UTC 偏移（分钟，东八区为 `+480`）。
pub fn local_utc_offset_minutes() -> i64 {
    #[cfg(windows)]
    {
        use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut tzi = TIME_ZONE_INFORMATION::default();
        let mode = unsafe { GetTimeZoneInformation(&mut tzi) };
        let bias = match mode {
            2 => tzi.Bias + tzi.DaylightBias,
            1 => tzi.Bias + tzi.StandardBias,
            _ => tzi.Bias,
        };
        // Win32 Bias 满足 UTC = Local + Bias，故 Local - UTC = -Bias
        -(i64::from(bias))
    }
    #[cfg(not(windows))]
    {
        0
    }
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = month as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + (day as u64) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

/// 解析 To Do `reminder_at` 字符串为 UTC Unix 毫秒时间戳。
///
/// 支持：
/// - RFC3339 显式时区：`2026-10-05T09:30:00Z` / `2026-10-05T09:30:00+08:00`
/// - 无时区本地时间：`2026-10-05T09:30` / `2026-10-05 09:30:00`（严格使用 `local_offset_min` 换算 UTC）
pub fn parse_todo_reminder_unix_ms(raw: &str, local_offset_min: i64) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 16 {
        return None;
    }
    let bytes = s.as_bytes();
    if bytes[4] != b'-' || bytes[7] != b'-' || !matches!(bytes[10], b'T' | b't' | b' ') {
        return None;
    }
    let year: i64 = s[0..4].parse().ok()?;
    let month: u32 = s[5..7].parse().ok()?;
    let day: u32 = s[8..10].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let time_part = &s[11..];
    if time_part.len() < 5 || time_part.as_bytes()[2] != b':' {
        return None;
    }
    let hour: i64 = time_part[0..2].parse().ok()?;
    let minute: i64 = time_part[3..5].parse().ok()?;
    if !(0..=23).contains(&hour) || !(0..=59).contains(&minute) {
        return None;
    }
    let mut rest = &time_part[5..];
    let mut second: i64 = 0;
    if let Some(after_colon) = rest.strip_prefix(':')
        && after_colon.len() >= 2
    {
        second = after_colon[0..2].parse().ok()?;
        rest = &after_colon[2..];
    }
    if !(0..=59).contains(&second) {
        return None;
    }
    // 跳过可选小数秒 `.123`
    if let Some(after_dot) = rest.strip_prefix('.') {
        let digits = after_dot
            .bytes()
            .take_while(|b| b.is_ascii_digit())
            .count();
        rest = &after_dot[digits..];
    }

    let tz_offset_min = if rest.eq_ignore_ascii_case("z") {
        0i64
    } else if rest.len() >= 6 && (rest.starts_with('+') || rest.starts_with('-')) {
        let sign = if rest.starts_with('-') { -1i64 } else { 1i64 };
        let tz_h: i64 = rest[1..3].parse().ok()?;
        let tz_m: i64 = if rest.as_bytes()[3] == b':' {
            rest[4..6].parse().ok()?
        } else {
            rest[3..5].parse().ok()?
        };
        sign * (tz_h * 60 + tz_m)
    } else {
        local_offset_min
    };

    let days = days_from_civil(year, month, day);
    let wall_secs = days * 86_400 + hour * 3_600 + minute * 60 + second;
    let utc_secs = wall_secs - tz_offset_min * 60;
    Some(utc_secs * 1000)
}

fn current_unix_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// 从 `<todo_dir>/todo.db.json` 与增量 `todo.wal.jsonl` 读取当前全部活跃未完成提醒任务。
pub fn load_active_todo_reminders(todo_dir: &Path, local_offset_min: i64) -> Vec<TodoReminderItem> {
    let mut tasks_by_id: HashMap<String, Value> = HashMap::new();
    let db_path = todo_dir.join("todo.db.json");
    if let Ok(raw) = fs::read_to_string(&db_path)
        && let Ok(doc) = serde_json::from_str::<Value>(&raw)
        && let Some(arr) = doc.get("tasks").and_then(Value::as_array)
    {
        for t in arr {
            if let Some(id) = t.get("id").and_then(Value::as_str) {
                tasks_by_id.insert(id.to_string(), t.clone());
            }
        }
    }

    // 重放 WAL 中未压实的任务增删改记录
    let wal_path = todo_dir.join("todo.wal.jsonl");
    if let Ok(raw) = fs::read_to_string(&wal_path) {
        for line in raw.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(entry) = serde_json::from_str::<Value>(trimmed) else {
                continue;
            };
            // 兼容 {"UpsertTask": {...}} / {"DeleteTask": "id"} / {"op":"upsert_task","task":{...}}
            if let Some(t) = entry
                .get("UpsertTask")
                .or_else(|| entry.get("upsert_task"))
                .or_else(|| entry.get("task"))
                && let Some(id) = t.get("id").and_then(Value::as_str)
            {
                tasks_by_id.insert(id.to_string(), t.clone());
            } else if let Some(del_id) = entry
                .get("DeleteTask")
                .or_else(|| entry.get("delete_task"))
                .and_then(Value::as_str)
            {
                tasks_by_id.remove(del_id);
            }
        }
    }

    let mut out = Vec::new();
    for task in tasks_by_id.values() {
        let completed = task
            .get("completed")
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || task
                .get("work_state")
                .or_else(|| task.get("workState"))
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case("done") || s.eq_ignore_ascii_case("completed"));
        if completed {
            continue;
        }
        let Some(rem_str) = task
            .get("reminder_at")
            .or_else(|| task.get("reminderAt"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(rem_ms) = parse_todo_reminder_unix_ms(rem_str, local_offset_min) else {
            continue;
        };
        let task_id = task
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if task_id.is_empty() {
            continue;
        }
        let list_id = task
            .get("list_id")
            .or_else(|| task.get("listId"))
            .and_then(Value::as_str)
            .unwrap_or("tasks")
            .to_string();
        let title = task
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let due_date = task
            .get("due_date")
            .or_else(|| task.get("dueDate"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let assignee = task
            .get("assignee")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        out.push(TodoReminderItem {
            task_id,
            list_id,
            title,
            due_date,
            reminder_at: rem_str.to_string(),
            reminder_unix_ms: rem_ms,
            assignee,
        });
    }
    out.sort_by_key(|r| r.reminder_unix_ms);
    out
}

/// 后台零轮询 To Do 提醒守护线程句柄（Drop 时通过 Win32 Event 瞬时唤醒退出）。
pub struct TodoReminderDaemonHandle {
    stop_flag: Arc<AtomicBool>,
    #[cfg(windows)]
    stop_event: usize,
    join: Option<JoinHandle<()>>,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn FindFirstChangeNotificationW(
        lp_path_name: *const u16,
        b_watch_subtree: i32,
        dw_notify_filter: u32,
    ) -> *mut c_void;
    fn FindNextChangeNotification(h_change_handle: *mut c_void) -> i32;
    fn FindCloseChangeNotification(h_change_handle: *mut c_void) -> i32;
}

impl TodoReminderDaemonHandle {
    pub fn start(
        data_dir: PathBuf,
        config: Arc<ConfigStore>,
        registry: Arc<ManagedChildRegistry>,
    ) -> Option<Self> {
        let todo_dir = data_dir.join("todo");
        let _ = fs::create_dir_all(&todo_dir);
        let stop_flag = Arc::new(AtomicBool::new(false));

        #[cfg(windows)]
        let stop_event = unsafe {
            windows::Win32::System::Threading::CreateEventW(None, true, false, None)
                .map(|h| h.0 as usize)
                .unwrap_or(0)
        };

        let stop_bg = Arc::clone(&stop_flag);
        let join = std::thread::Builder::new()
            .name("t3k-todo-reminder".to_string())
            .spawn(move || {
                run_reminder_loop(
                    &todo_dir,
                    &config,
                    &registry,
                    &stop_bg,
                    #[cfg(windows)]
                    stop_event,
                );
            })
            .ok()?;

        Some(Self {
            stop_flag,
            #[cfg(windows)]
            stop_event,
            join: Some(join),
        })
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        #[cfg(windows)]
        if self.stop_event != 0 {
            unsafe {
                let _ = windows::Win32::System::Threading::SetEvent(
                    windows::Win32::Foundation::HANDLE(self.stop_event as *mut c_void),
                );
            }
        }
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
        #[cfg(windows)]
        if self.stop_event != 0 {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(
                    windows::Win32::Foundation::HANDLE(self.stop_event as *mut c_void),
                );
            }
            self.stop_event = 0;
        }
    }
}

impl Drop for TodoReminderDaemonHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn is_todo_plugin_enabled(cfg: &ConfigStore) -> bool {
    let p_en = cfg.get_or("/plugins/todo/enabled", true);
    let t_en = cfg.get_or("/todo/enabled", true);
    p_en && t_en
}

fn run_reminder_loop(
    todo_dir: &Path,
    config: &ConfigStore,
    registry: &ManagedChildRegistry,
    stop_flag: &AtomicBool,
    #[cfg(windows)] stop_event: usize,
) {
    const FILE_NOTIFY_CHANGE_FILE_NAME: u32 = 0x0000_0001;
    const FILE_NOTIFY_CHANGE_SIZE: u32 = 0x0000_0008;
    const FILE_NOTIFY_CHANGE_LAST_WRITE: u32 = 0x0000_0010;
    const INVALID_HANDLE: isize = -1;
    const WAIT_OBJECT_0: u32 = 0;

    let mut fired_keys: HashSet<(String, String)> = HashSet::new();

    #[cfg(windows)]
    let watch_handle: *mut c_void = {
        let wide: Vec<u16> = todo_dir
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            FindFirstChangeNotificationW(
                wide.as_ptr(),
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE,
            )
        }
    };

    while !stop_flag.load(Ordering::Acquire) {
        let now_ms = current_unix_ms();
        let offset_min = local_utc_offset_minutes();
        let items = load_active_todo_reminders(todo_dir, offset_min);

        let mut next_wait_ms: u32 = MAX_IDLE_WAIT_MS;
        let enabled = is_todo_plugin_enabled(config);

        for item in &items {
            let key = (item.task_id.clone(), item.reminder_at.clone());
            if fired_keys.contains(&key) {
                continue;
            }
            if item.reminder_unix_ms <= now_ms {
                if now_ms - item.reminder_unix_ms <= DUE_GRACE_PAST_MS && enabled {
                    fired_keys.insert(key);
                    let payload = json!({
                        "taskId": item.task_id,
                        "listId": item.list_id,
                        "title": item.title,
                        "dueDate": item.due_date,
                        "reminderAt": item.reminder_at,
                        "assignee": item.assignee,
                    });
                    let _ = registry.send_resident_envelope(
                        ResidentRole::GpuiHost,
                        &HostEnvelope::event("todo", "reminderDue", payload),
                        OutboundPriority::ControlHigh,
                    );
                    t3k_info!(
                        "[INFO] To Do 定时提醒到期触发: taskId={}, title={}",
                        item.task_id,
                        item.title
                    );
                } else {
                    fired_keys.insert(key);
                }
            } else {
                let delta = (item.reminder_unix_ms - now_ms).clamp(500, i64::from(MAX_IDLE_WAIT_MS))
                    as u32;
                next_wait_ms = next_wait_ms.min(delta);
                break;
            }
        }

        if fired_keys.len() > 2048 {
            fired_keys.clear();
        }

        #[cfg(windows)]
        {
            use windows::Win32::Foundation::HANDLE;
            use windows::Win32::System::Threading::WaitForMultipleObjects;

            let mut handles = [
                HANDLE(stop_event as *mut c_void),
                HANDLE(std::ptr::null_mut()),
            ];
            let count = if !watch_handle.is_null() && watch_handle as isize != INVALID_HANDLE {
                handles[1] = HANDLE(watch_handle);
                2usize
            } else {
                1usize
            };
            let wait_res = unsafe { WaitForMultipleObjects(&handles[..count], false, next_wait_ms) };
            if wait_res.0 == WAIT_OBJECT_0 {
                break;
            }
            if count == 2 && wait_res.0 == WAIT_OBJECT_0 + 1 {
                unsafe {
                    let _ = FindNextChangeNotification(watch_handle);
                }
                // 短暂合并连续写盘事件（WAL + Snapshot）
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
        }
        #[cfg(not(windows))]
        {
            std::thread::sleep(std::time::Duration::from_millis(u64::from(next_wait_ms.min(1000))));
        }
    }

    #[cfg(windows)]
    if !watch_handle.is_null() && watch_handle as isize != INVALID_HANDLE {
        unsafe {
            let _ = FindCloseChangeNotification(watch_handle);
        }
    }
}

// ── Win32 COM IShellLinkW + PKEY_AppUserModel_ID 快捷方式创建器 ──────────────

/// 通过 Win32 `SHGetKnownFolderPath(FOLDERID_Programs)` 解析当前用户开始菜单 `Programs` 目录
/// （避免绕过路径 SSOT 硬拼 `%APPDATA%`，同时原生支持用户重定向的开始菜单路径）。
pub fn resolve_start_menu_programs_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        use windows::Win32::System::Com::CoTaskMemFree;
        use windows::Win32::UI::Shell::{FOLDERID_Programs, KF_FLAG_DEFAULT, SHGetKnownFolderPath};

        unsafe {
            let pwstr = SHGetKnownFolderPath(&FOLDERID_Programs, KF_FLAG_DEFAULT, None).ok()?;
            let res = pwstr.to_string().ok().map(PathBuf::from);
            CoTaskMemFree(Some(pwstr.0.cast()));
            res
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 使用 Win32 COM `IShellLinkW` + `IPropertyStore` + `IPersistFile` 创建真实 Windows `.lnk` 快捷方式。
pub fn create_windows_shell_shortcut_lnk(
    lnk_path: &Path,
    target_exe: &Path,
    arguments: &str,
    description: &str,
    icon_path: Option<&Path>,
    app_user_model_id: Option<&str>,
) -> Result<(), String> {
    if let Some(parent) = lnk_path.parent() {
        let _ = fs::create_dir_all(parent);
    }

    #[cfg(windows)]
    {
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
            CoUninitialize, IPersistFile,
        };
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        use windows::core::{HSTRING, Interface, PCWSTR};

        let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };

        unsafe {
            let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let need_uninit = hr.is_ok();
            let result = (|| -> Result<(), String> {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("CoCreateInstance(ShellLink) failed: {e}"))?;

                let target_w = to_wide(&target_exe.display().to_string());
                link.SetPath(PCWSTR(target_w.as_ptr()))
                    .map_err(|e| format!("IShellLinkW::SetPath failed: {e}"))?;

                if let Some(work_dir) = target_exe.parent() {
                    let wd_w = to_wide(&work_dir.display().to_string());
                    let _ = link.SetWorkingDirectory(PCWSTR(wd_w.as_ptr()));
                }
                if !arguments.trim().is_empty() {
                    let args_w = to_wide(arguments);
                    link.SetArguments(PCWSTR(args_w.as_ptr()))
                        .map_err(|e| format!("IShellLinkW::SetArguments failed: {e}"))?;
                }
                if !description.trim().is_empty() {
                    let desc_w = to_wide(description);
                    let _ = link.SetDescription(PCWSTR(desc_w.as_ptr()));
                }
                let icon_target = icon_path.unwrap_or(target_exe);
                let icon_w = to_wide(&icon_target.display().to_string());
                let _ = link.SetIconLocation(PCWSTR(icon_w.as_ptr()), 0);

                // 可选写入 PKEY_AppUserModel_ID（确保开始菜单与 Toast 通知关联身份）
                if let Some(aumid) = app_user_model_id.filter(|s| !s.trim().is_empty()) {
                    let _ = set_shell_link_app_user_model_id(&link, aumid);
                }

                let persist: IPersistFile = link
                    .cast()
                    .map_err(|e| format!("QueryInterface(IPersistFile) failed: {e}"))?;
                let lnk_h = HSTRING::from(lnk_path.as_os_str());
                persist
                    .Save(PCWSTR(lnk_h.as_ptr()), true)
                    .map_err(|e| format!("IPersistFile::Save failed: {e}"))?;
                Ok(())
            })();
            if need_uninit {
                CoUninitialize();
            }
            if let Err(ref e) = result {
                t3k_warn!("[WARN] 创建快捷方式失败 ({}): {e}", lnk_path.display());
            }
            result
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (lnk_path, target_exe, arguments, description, icon_path, app_user_model_id);
        Err("Windows IShellLinkW is only supported on Windows".to_string())
    }
}

#[cfg(windows)]
unsafe fn set_shell_link_app_user_model_id(
    link: &windows::Win32::UI::Shell::IShellLinkW,
    aumid: &str,
) -> Result<(), String> {
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::core::{GUID, Interface};

    // IID_IPropertyStore = {886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99}
    const IID_IPROPERTY_STORE: GUID = GUID::from_u128(0x886d8eeb_8cf2_4446_8d02_cdba1dbdcf99);
    // PKEY_AppUserModel_ID = {9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3}, pid 5
    const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };

    #[repr(C)]
    struct PropVariantLpwstr {
        vt: u16,
        reserved1: u16,
        reserved2: u16,
        reserved3: u16,
        pwsz_val: *const u16,
        pad: usize,
    }

    #[repr(C)]
    struct IPropertyStoreVtbl {
        query_interface: usize,
        add_ref: usize,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        get_count: usize,
        get_at: usize,
        get_value: usize,
        set_value: unsafe extern "system" fn(
            *mut c_void,
            *const PROPERTYKEY,
            *const PropVariantLpwstr,
        ) -> i32,
        commit: unsafe extern "system" fn(*mut c_void) -> i32,
    }

    let raw_link = link.as_raw();
    let mut store_ptr: *mut c_void = std::ptr::null_mut();
    // IUnknown::QueryInterface is vtable[0]
    let vtbl = unsafe { *(raw_link as *const *const usize) };
    let qi: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> i32 =
        unsafe { std::mem::transmute(*vtbl) };
    let hr = unsafe { qi(raw_link, &IID_IPROPERTY_STORE, &mut store_ptr) };
    if hr < 0 || store_ptr.is_null() {
        return Err(format!("QueryInterface(IPropertyStore) failed: 0x{hr:08X}"));
    }

    let wide: Vec<u16> = aumid.encode_utf16().chain(std::iter::once(0)).collect();
    let pv = PropVariantLpwstr {
        vt: 31, // VT_LPWSTR
        reserved1: 0,
        reserved2: 0,
        reserved3: 0,
        pwsz_val: wide.as_ptr(),
        pad: 0,
    };
    let ps_vtbl = unsafe { &*(*(store_ptr as *const *const IPropertyStoreVtbl)) };
    let hr_set = unsafe { (ps_vtbl.set_value)(store_ptr, &PKEY_APP_USER_MODEL_ID, &pv) };
    let hr_commit = if hr_set >= 0 {
        unsafe { (ps_vtbl.commit)(store_ptr) }
    } else {
        hr_set
    };
    unsafe {
        let _ = (ps_vtbl.release)(store_ptr);
    }
    if hr_commit >= 0 {
        Ok(())
    } else {
        Err(format!("IPropertyStore commit failed: 0x{hr_commit:08X}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reminder_parser_applies_local_utc_offset_and_explicit_timezone() {
        // UTC+8 (480 min): 2026-10-05 09:30 本地时间 == 2026-10-05T01:30:00Z
        let local_ms = parse_todo_reminder_unix_ms("2026-10-05 09:30", 480).unwrap();
        let explicit_utc = parse_todo_reminder_unix_ms("2026-10-05T01:30:00Z", 480).unwrap();
        let explicit_tz = parse_todo_reminder_unix_ms("2026-10-05T09:30:00+08:00", 0).unwrap();
        assert_eq!(local_ms, explicit_utc);
        assert_eq!(local_ms, explicit_tz);

        // 零时区偏移 vs 东八区偏移必须严格相差 8 小时，杜绝硬编码 0 偏移漂移 Bug
        let wrong_zero = parse_todo_reminder_unix_ms("2026-10-05 09:30", 0).unwrap();
        assert_eq!(wrong_zero - local_ms, 8 * 3600 * 1000);
    }

    #[test]
    fn load_active_todo_reminders_replays_wal_and_skips_completed() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("t3k_todo_rem_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("todo.db.json"),
            r#"{"tasks":[
                {"id":"t1","list_id":"l1","title":"Morning Standup","reminder_at":"2026-10-05 09:30","completed":false},
                {"id":"t2","list_id":"l1","title":"Done Task","reminder_at":"2026-10-05 08:00","completed":true}
            ]}"#,
        )
        .unwrap();
        fs::write(
            dir.join("todo.wal.jsonl"),
            "{\"UpsertTask\":{\"id\":\"t3\",\"list_id\":\"l2\",\"title\":\"WAL Task\",\"reminder_at\":\"2026-10-05T09:00:00+08:00\",\"completed\":false}}\n",
        )
        .unwrap();

        let items = load_active_todo_reminders(&dir, 480);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].task_id, "t3");
        assert_eq!(items[1].task_id, "t1");
        let _ = fs::remove_dir_all(&dir);
    }
}
