//! 崩溃转储 (`MiniDumpWriteDump`)、异常会话哨兵 (`CrashSessionTracker`)、8 秒退场熔断看门狗、
//! 安装器初始模块导入 (`initial_modules.json`)、`--window-pos=` 与冷迁移结果 Toast 消费 (`crash_guard.rs`)。
//!
//! 严格遵守零冷启重型 DLL 红线：`dbghelp.dll` 仅在真实未捕获异常发生时惰性按需加载，平时零预载。

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_config::{ConfigStore, constants::WILDCARD_NOTIFICATION_KEY};
use t3k_logging::{flush_global_logger, t3k_error, t3k_info, t3k_warn};
use t3k_system::data_dir_migration::{default_result_file_path, read_result_file};
use t3k_system::fs_atomic::atomic_write_str;

const SESSION_SENTINEL_FILENAME: &str = "session_sentinel.json";
const INITIAL_MODULES_FILENAME: &str = "initial_modules.json";
const MAX_DUMP_DIR_WCHARS: usize = 200;

static DUMP_DIR_BUF: Mutex<[u16; MAX_DUMP_DIR_WCHARS + 1]> = Mutex::new([0u16; MAX_DUMP_DIR_WCHARS + 1]);
static DUMP_DIR_LEN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static EXIT_WATCHDOG_CANCELLED: AtomicBool = AtomicBool::new(false);

/// 为当前进程显式声明 Windows AppUserModelID (`Yy1.Tools3000`)，保障 Toast 通知与任务栏分组归属一致。
pub fn set_process_aumid_win32(aumid: &str) {
    #[cfg(windows)]
    {
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> i32;
        }
        let wide: Vec<u16> = aumid.encode_utf16().chain(std::iter::once(0)).collect();
        let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(wide.as_ptr()) };
        if hr < 0 {
            t3k_warn!("SetCurrentProcessExplicitAppUserModelID({aumid}) 返回 HRESULT=0x{:08X}", hr as u32);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = aumid;
    }
}

#[cfg(windows)]
mod win32_crash_ffi {
    use super::*;

    pub const GENERIC_WRITE: u32 = 0x4000_0000;
    pub const CREATE_ALWAYS: u32 = 2;
    pub const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
    pub const INVALID_HANDLE_VAL: isize = -1;
    pub const EXCEPTION_CONTINUE_SEARCH: i32 = 0;
    pub const MINI_DUMP_NORMAL: u32 = 0x0000_0000;
    pub const MINI_DUMP_WITH_THREAD_INFO: u32 = 0x0000_1000;
    pub const MINI_DUMP_WITH_INDIRECTLY_REFERENCED_MEMORY: u32 = 0x0000_0040;
    pub const LOAD_LIBRARY_SEARCH_SYSTEM32_FLAG: u32 = 0x0000_0800;

    #[repr(C)]
    pub struct SystemTimeRaw {
        pub w_year: u16,
        pub w_month: u16,
        pub w_day_of_week: u16,
        pub w_day: u16,
        pub w_hour: u16,
        pub w_minute: u16,
        pub w_second: u16,
        pub w_milliseconds: u16,
    }

    #[repr(C)]
    pub struct MiniDumpExceptionInformation {
        pub thread_id: u32,
        pub exception_pointers: *mut c_void,
        pub client_pointers: i32,
    }

    pub type TopLevelExceptionFilterFn = unsafe extern "system" fn(*mut c_void) -> i32;
    pub type MiniDumpWriteDumpFn = unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut c_void,
        u32,
        *const MiniDumpExceptionInformation,
        *const c_void,
        *const c_void,
    ) -> i32;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn SetUnhandledExceptionFilter(
            lp_top_level_exception_filter: Option<TopLevelExceptionFilterFn>,
        ) -> Option<TopLevelExceptionFilterFn>;
        pub fn GetLocalTime(lp_system_time: *mut SystemTimeRaw);
        pub fn GetCurrentProcess() -> *mut c_void;
        pub fn GetCurrentProcessId() -> u32;
        pub fn GetCurrentThreadId() -> u32;
        pub fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *const c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: *mut c_void,
        ) -> *mut c_void;
        pub fn CloseHandle(h_object: *mut c_void) -> i32;
        pub fn LoadLibraryExW(
            lp_lib_file_name: *const u16,
            h_file: *mut c_void,
            dw_flags: u32,
        ) -> *mut c_void;
        pub fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *const c_void;
        pub fn TerminateProcess(h_process: *mut c_void, u_exit_code: u32) -> i32;
    }

    unsafe extern "system" fn crash_exception_filter(exception_pointers: *mut c_void) -> i32 {
        let dir_len = DUMP_DIR_LEN.load(Ordering::Acquire);
        if dir_len == 0 {
            return EXCEPTION_CONTINUE_SEARCH;
        }
        let mut path_buf = [0u16; 320];
        let mut pos = if let Ok(g) = DUMP_DIR_BUF.try_lock() {
            let n = dir_len.min(MAX_DUMP_DIR_WCHARS);
            path_buf[..n].copy_from_slice(&g[..n]);
            n
        } else {
            return EXCEPTION_CONTINUE_SEARCH;
        };

        let mut st = SystemTimeRaw {
            w_year: 0,
            w_month: 0,
            w_day_of_week: 0,
            w_day: 0,
            w_hour: 0,
            w_minute: 0,
            w_second: 0,
            w_milliseconds: 0,
        };
        unsafe { GetLocalTime(&mut st) };
        let pid = unsafe { GetCurrentProcessId() };

        let append_ascii = |buf: &mut [u16], p: &mut usize, s: &[u8]| {
            for &b in s {
                if *p + 1 < buf.len() {
                    buf[*p] = u16::from(b);
                    *p += 1;
                }
            }
            buf[*p] = 0;
        };
        let append_fixed = |buf: &mut [u16], p: &mut usize, mut val: u32, width: usize| {
            let mut tmp = [b'0'; 10];
            for i in 0..width.min(10) {
                tmp[width - 1 - i] = b'0' + (val % 10) as u8;
                val /= 10;
            }
            append_ascii(buf, p, &tmp[..width.min(10)]);
        };

        append_ascii(&mut path_buf, &mut pos, b"\\Tools3000_crash_");
        append_fixed(&mut path_buf, &mut pos, u32::from(st.w_year), 4);
        append_fixed(&mut path_buf, &mut pos, u32::from(st.w_month), 2);
        append_fixed(&mut path_buf, &mut pos, u32::from(st.w_day), 2);
        append_ascii(&mut path_buf, &mut pos, b"_");
        append_fixed(&mut path_buf, &mut pos, u32::from(st.w_hour), 2);
        append_fixed(&mut path_buf, &mut pos, u32::from(st.w_minute), 2);
        append_fixed(&mut path_buf, &mut pos, u32::from(st.w_second), 2);
        append_ascii(&mut path_buf, &mut pos, b"_");
        append_fixed(&mut path_buf, &mut pos, pid % 100_000, 5);
        append_ascii(&mut path_buf, &mut pos, b".dmp");

        let h_file = unsafe {
            CreateFileW(
                path_buf.as_ptr(),
                GENERIC_WRITE,
                0,
                std::ptr::null(),
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            )
        };
        if !h_file.is_null() && h_file as isize != INVALID_HANDLE_VAL {
            let dbghelp_w: [u16; 12] = [
                b'd' as u16,
                b'b' as u16,
                b'g' as u16,
                b'h' as u16,
                b'e' as u16,
                b'l' as u16,
                b'p' as u16,
                b'.' as u16,
                b'd' as u16,
                b'l' as u16,
                b'l' as u16,
                0,
            ];
            let h_mod = unsafe {
                LoadLibraryExW(
                    dbghelp_w.as_ptr(),
                    std::ptr::null_mut(),
                    LOAD_LIBRARY_SEARCH_SYSTEM32_FLAG,
                )
            };
            if !h_mod.is_null() {
                let proc =
                    unsafe { GetProcAddress(h_mod, c"MiniDumpWriteDump".as_ptr().cast::<u8>()) };
                if !proc.is_null() {
                    let write_dump: MiniDumpWriteDumpFn =
                        unsafe { std::mem::transmute::<*const c_void, MiniDumpWriteDumpFn>(proc) };
                    let mei = MiniDumpExceptionInformation {
                        thread_id: unsafe { GetCurrentThreadId() },
                        exception_pointers,
                        client_pointers: 0,
                    };
                    let dump_type = MINI_DUMP_NORMAL
                        | MINI_DUMP_WITH_THREAD_INFO
                        | MINI_DUMP_WITH_INDIRECTLY_REFERENCED_MEMORY;
                    let _ = unsafe {
                        write_dump(
                            GetCurrentProcess(),
                            pid,
                            h_file,
                            dump_type,
                            if exception_pointers.is_null() {
                                std::ptr::null()
                            } else {
                                &mei
                            },
                            std::ptr::null(),
                            std::ptr::null(),
                        )
                    };
                }
            }
            unsafe {
                let _ = CloseHandle(h_file);
            }
        }

        EXCEPTION_CONTINUE_SEARCH
    }

    pub fn install_filter_raw() {
        unsafe {
            let _ = SetUnhandledExceptionFilter(Some(crash_exception_filter));
        }
    }
}

/// 安装进程级 MiniDump 异常处理器（启动期零 `dbghelp.dll` 预载）。
pub fn install_crash_handler(dump_dir: &Path) {
    let _ = std::fs::create_dir_all(dump_dir);
    let mut wide: Vec<u16> = dump_dir
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .encode_utf16()
        .collect();
    if wide.len() > MAX_DUMP_DIR_WCHARS {
        wide.truncate(MAX_DUMP_DIR_WCHARS);
    }
    if let Ok(mut g) = DUMP_DIR_BUF.lock() {
        g.fill(0);
        for (idx, &ch) in wide.iter().enumerate() {
            g[idx] = ch;
        }
        DUMP_DIR_LEN.store(wide.len(), Ordering::Release);
    }
    #[cfg(windows)]
    win32_crash_ffi::install_filter_raw();
}

/// 子系统初始化完成后重新锚定异常过滤器，防第三方运行库覆写。
pub fn reinstall_crash_filter() {
    if DUMP_DIR_LEN.load(Ordering::Acquire) > 0 {
        #[cfg(windows)]
        win32_crash_ffi::install_filter_raw();
    }
}

/// 异常会话哨兵检测与新会话登记 (`CrashSessionTracker`)：
/// 返回 `true` 表示检测到上次运行发生未清理异常终止。
pub fn begin_crash_session_tracker(data_dir: &Path, version: &str) -> bool {
    let sentinel_path = data_dir.join(SESSION_SENTINEL_FILENAME);
    let mut detected_unclean_prev = false;
    if let Ok(raw) = std::fs::read_to_string(&sentinel_path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
    {
        let clean = val
            .get("cleanShutdown")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let prev_pid = val.get("pid").and_then(Value::as_u64).unwrap_or(0) as u32;
        if !clean && prev_pid != 0 && prev_pid != std::process::id() {
            detected_unclean_prev = true;
            let prev_ver = val
                .get("version")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            t3k_warn!(
                "[WARN] CrashSessionTracker: 检测到上次主宿主异常终止未正常退场 (prev_pid={}, prev_version={})",
                prev_pid,
                prev_ver
            );
        }
    }

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let next_payload = json!({
        "pid": std::process::id(),
        "version": version,
        "startedAtMs": now_ms,
        "cleanShutdown": false,
    });
    if let Ok(text) = serde_json::to_string_pretty(&next_payload) {
        let _ = std::fs::create_dir_all(data_dir);
        let _ = atomic_write_str(&sentinel_path, &text);
    }
    detected_unclean_prev
}

/// 标记当前会话已执行正常退场。
pub fn mark_clean_shutdown(data_dir: &Path, version: &str) {
    let sentinel_path = data_dir.join(SESSION_SENTINEL_FILENAME);
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let payload = json!({
        "pid": std::process::id(),
        "version": version,
        "endedAtMs": now_ms,
        "cleanShutdown": true,
    });
    if let Ok(text) = serde_json::to_string_pretty(&payload) {
        let _ = atomic_write_str(&sentinel_path, &text);
    }
}

/// 武装 8 秒退场熔断看门狗：若退出清理阶段因第三方插件或阻塞句柄挂死超过 `timeout_ms`，强制 `TerminateProcess`。
pub fn arm_exit_watchdog(timeout_ms: u64) {
    EXIT_WATCHDOG_CANCELLED.store(false, Ordering::Release);
    let limit = timeout_ms.max(1_000);
    let _ = thread::Builder::new()
        .name("t3k-exit-watchdog".to_string())
        .spawn(move || {
            let step = 100u64;
            let mut elapsed = 0u64;
            while elapsed < limit {
                if EXIT_WATCHDOG_CANCELLED.load(Ordering::Acquire) {
                    return;
                }
                thread::sleep(Duration::from_millis(step));
                elapsed = elapsed.saturating_add(step);
            }
            if EXIT_WATCHDOG_CANCELLED.load(Ordering::Acquire) {
                return;
            }
            t3k_error!(
                "[ERROR] 退场熔断看门狗超时 ({limit}ms)，主宿主清理挂死，强制终止当前进程以释放单实例锁"
            );
            flush_global_logger();
            #[cfg(windows)]
            unsafe {
                let _ = win32_crash_ffi::TerminateProcess(
                    win32_crash_ffi::GetCurrentProcess(),
                    1,
                );
            }
        });
}

/// 取消退场熔断看门狗（在 `run_host()` 正常收尾完成后调用）。
pub fn disarm_exit_watchdog() {
    EXIT_WATCHDOG_CANCELLED.store(true, Ordering::Release);
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            if (crc & 1) != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

fn deep_merge_json(dst: &mut Value, patch: &Value) {
    match (dst, patch) {
        (Value::Object(dst_map), Value::Object(patch_map)) => {
            for (k, v) in patch_map {
                match dst_map.get_mut(k) {
                    Some(existing) if existing.is_object() && v.is_object() => {
                        deep_merge_json(existing, v);
                    }
                    _ => {
                        dst_map.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        (dst_slot, patch_val) => {
            *dst_slot = patch_val.clone();
        }
    }
}

/// 1:1 复刻 `main:src/main.cpp:1276-1371`：检测并应用安装包生成的 `initial_modules.json`。
pub fn apply_initial_modules_if_needed(
    bin_dir: &Path,
    config: &ConfigStore,
    flush_fn: impl FnOnce(),
) -> bool {
    let init_path = bin_dir.join(INITIAL_MODULES_FILENAME);
    if !init_path.is_file() {
        return false;
    }
    let Ok(raw_bytes) = std::fs::read(&init_path) else {
        return false;
    };
    let mtime_secs = std::fs::metadata(&init_path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs());
    let crc = crc32_ieee(&raw_bytes);
    let stamp = format!("{mtime_secs}:{}:{crc}", raw_bytes.len());
    let applied_stamp = config
        .get_value("/general/appliedInitialModulesStamp")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    if stamp == applied_stamp {
        return false;
    }

    let Ok(mut patch) = serde_json::from_slice::<Value>(&raw_bytes) else {
        t3k_warn!("InitialModules: 解析 initial_modules.json 失败，已忽略");
        return false;
    };
    let Some(patch_obj) = patch.as_object_mut() else {
        return false;
    };
    let force_overwrite = patch_obj
        .remove("_forceOverwrite")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);

    let has_mature_user_config = config.get_value("/plugins").is_some()
        || config.get_value("/hotkeys").is_some()
        || config.get_value("/general/language").is_some()
        || !applied_stamp.is_empty();
    if has_mature_user_config && !force_overwrite {
        t3k_info!(
            "InitialModules: 检测到已有用户配置，跳过 initial_modules.json 以保护用户模块与热键"
        );
        let _ = config.set_value("/general/appliedInitialModulesStamp", json!(stamp));
        flush_fn();
        return false;
    }

    let mut root_snap = config.snapshot();
    deep_merge_json(&mut root_snap, &patch);
    if !root_snap.is_object() {
        root_snap = json!({});
    }
    if let Some(root_map) = root_snap.as_object_mut() {
        let general_obj = root_map
            .entry("general".to_string())
            .or_insert_with(|| json!({}));
        if let Some(gen_map) = general_obj.as_object_mut() {
            gen_map.insert("appliedInitialModulesStamp".to_string(), json!(stamp));
        }
    }
    let _ = config.replace_root(root_snap, WILDCARD_NOTIFICATION_KEY);
    flush_fn();
    t3k_info!("[OK] InitialModules: 已成功从安装包 initial_modules.json 同步初始模块开关");
    true
}

/// 消费冷迁移结果文件 (`%TEMP%\Tools3000_migrate_result.json`) 并生成待展示 Toast 文案。
pub fn consume_data_dir_migration_result_toast() -> Option<String> {
    let result_path: PathBuf = default_result_file_path();
    let res = read_result_file(&result_path)?;
    let _ = std::fs::remove_file(&result_path);
    if res.ok {
        let target = if res.target_dir.is_empty() {
            "新目录".to_string()
        } else {
            res.target_dir
        };
        if !res.warnings.is_empty() {
            Some(format!(
                "数据目录已迁移至 {target}（部分旧目录残留待手动清理）"
            ))
        } else {
            Some(format!("数据目录已成功迁移至 {target}"))
        }
    } else {
        let err = if !res.error_message.is_empty() {
            res.error_message.as_str()
        } else if !res.error_code.is_empty() {
            res.error_code.as_str()
        } else {
            "未知错误"
        };
        Some(format!("数据目录迁移失败，已保留原数据目录: {err}"))
    }
}

/// 从未识别命令行参数中解析 `--window-pos=x,y,w,h`（供重启恢复设置窗口位置）。
pub fn parse_window_pos_arg(unknown_args: &[String]) -> Option<(i32, i32, i32, i32)> {
    for (idx, raw) in unknown_args.iter().enumerate() {
        let lower = raw.to_ascii_lowercase();
        let val_opt = if let Some(rest) = lower.strip_prefix("--window-pos=") {
            Some(rest)
        } else if lower == "--window-pos" {
            unknown_args.get(idx + 1).map(String::as_str)
        } else {
            None
        };
        if let Some(val) = val_opt {
            let parts: Vec<i32> = val
                .split(',')
                .filter_map(|s| s.trim().parse::<i32>().ok())
                .collect();
            if parts.len() == 4 && parts[2] >= 200 && parts[3] >= 200 {
                return Some((parts[0], parts[1], parts[2], parts[3]));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_window_pos_variants_and_rejects_invalid() {
        assert_eq!(
            parse_window_pos_arg(&["--window-pos=120,80,1040,720".to_string()]),
            Some((120, 80, 1040, 720))
        );
        assert_eq!(
            parse_window_pos_arg(&[
                "--window-pos".to_string(),
                "-1200,40,980,680".to_string()
            ]),
            Some((-1200, 40, 980, 680))
        );
        assert_eq!(
            parse_window_pos_arg(&["--window-pos=10,10,50,50".to_string()]),
            None
        );
    }

    #[test]
    fn applies_initial_modules_json_once_and_respects_mature_config() {
        let tmp = std::env::temp_dir().join(format!("t3k_init_mod_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        let file = tmp.join(INITIAL_MODULES_FILENAME);
        std::fs::write(
            &file,
            r#"{"plugins":{"quicklook":{"enabled":true}},"quicklook":{"enabled":true}}"#,
        )
        .unwrap();

        let store = ConfigStore::new();
        assert!(apply_initial_modules_if_needed(&tmp, &store, || {}));
        assert_eq!(store.get_value("/quicklook/enabled"), Some(json!(true)));
        // 同 stamp 第二次不再重复应用
        assert!(!apply_initial_modules_if_needed(&tmp, &store, || {}));
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn crash_session_tracker_detects_unclean_previous_session() {
        let tmp = std::env::temp_dir().join(format!("t3k_crash_sess_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::write(
            tmp.join(SESSION_SENTINEL_FILENAME),
            r#"{"pid":999999,"version":"1.7.25","cleanShutdown":false}"#,
        )
        .unwrap();
        assert!(begin_crash_session_tracker(&tmp, "1.7.25"));
        mark_clean_shutdown(&tmp, "1.7.25");
        assert!(!begin_crash_session_tracker(&tmp, "1.7.25"));
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
