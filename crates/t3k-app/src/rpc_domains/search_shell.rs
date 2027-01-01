//! `search.*` 29 条缺失路由补齐（严守 `DEMAND_START` 与 P4 Shell 隔离红线）。

use std::collections::{HashMap, VecDeque};
use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once, OnceLock};

use serde_json::{Map, Value, json};
use t3k_extension_sdk::{RpcError, RpcRequest};
use t3k_ipc::{SearchPipeClient, Win32SearchPipeTransport};
use t3k_search::{SearchLifecycleTrigger, exchange_running_service_action};
use t3k_system::safe_path::{SafeProbeOptions, probe_path_safe};

use crate::composition::HostCompositionRoot;
use crate::managed_registry::{ResidentRole, WorkerMode};

use super::{
    check_and_set_pointer, copy_unicode_text_safely, dispatch_p4_worker_job,
    dispatch_shell_menu_worker, monotonic_now_ms, notify_resident, open_folder_or_select,
    open_folder_or_select_with_config, open_whitelisted_url, probe_local_path_nonblocking,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchLaunchRoute {
    /// 目标要求提权（`runas`）：保持高权限提权执行。
    ElevatedRunAs,
    /// 当前宿主提权运行且非提权启动目标：优先走 Medium-IL 降权启动（`IShellDispatch2` / Explorer Token）。
    DemotedMediumIl,
    /// 当前宿主非提权运行：直接常规启动。
    DirectOpen,
}

#[inline]
fn resolve_search_launch_route(verb: Option<&str>, current_elevated: bool) -> SearchLaunchRoute {
    let is_runas = verb
        .map(str::trim)
        .is_some_and(|v| v.eq_ignore_ascii_case("runas"));
    if is_runas {
        SearchLaunchRoute::ElevatedRunAs
    } else if current_elevated {
        SearchLaunchRoute::DemotedMediumIl
    } else {
        SearchLaunchRoute::DirectOpen
    }
}

#[cfg(windows)]
fn try_shell_dispatch_medium_il(file: &str, params: Option<&str>) -> bool {
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
        CoInitializeEx, CoUninitialize, IServiceProvider,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Shell::{
        IShellBrowser, IShellDispatch2, IShellFolderViewDual, IShellWindows, SID_STopLevelBrowser,
        SVGIO_BACKGROUND, SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellWindows,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{BSTR, Interface};

    struct ScopedSta(bool);
    impl Drop for ScopedSta {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }
    let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let _sta = ScopedSta(hr.is_ok());

    let Ok(shell_windows) =
        (unsafe { CoCreateInstance::<_, IShellWindows>(&ShellWindows, None, CLSCTX_ALL) })
    else {
        return false;
    };
    let mut hwnd_desk = 0i32;
    let empty = VARIANT::default();
    let Ok(disp) = (unsafe {
        shell_windows.FindWindowSW(&empty, &empty, SWC_DESKTOP, &mut hwnd_desk, SWFO_NEEDDISPATCH)
    }) else {
        return false;
    };
    let Ok(sp) = disp.cast::<IServiceProvider>() else {
        return false;
    };
    let Ok(browser) = (unsafe { sp.QueryService::<IShellBrowser>(&SID_STopLevelBrowser) }) else {
        return false;
    };
    let Ok(view) = (unsafe { browser.QueryActiveShellView() }) else {
        return false;
    };
    let Ok(folder_view_dual) =
        (unsafe { view.GetItemObject::<IShellFolderViewDual>(SVGIO_BACKGROUND) })
    else {
        return false;
    };
    let Ok(app_disp) = (unsafe { folder_view_dual.Application() }) else {
        return false;
    };
    let Ok(shell_dispatch) = app_disp.cast::<IShellDispatch2>() else {
        return false;
    };

    let file_bstr = BSTR::from(file);
    let v_args = VARIANT::from(BSTR::from(params.unwrap_or("")));
    let v_dir = VARIANT::from(BSTR::from(""));
    let v_op = VARIANT::from(BSTR::from("open"));
    let v_show = VARIANT::from(SW_SHOWNORMAL.0);

    unsafe {
        shell_dispatch
            .ShellExecute(&file_bstr, &v_args, &v_dir, &v_op, &v_show)
            .is_ok()
    }
}

#[cfg(windows)]
fn is_direct_executable_target(file: &str) -> bool {
    let low = file.trim().trim_matches('"').to_ascii_lowercase();
    if low.starts_with("shell:") || low.starts_with("ms-settings:") || low.contains("://") {
        return false;
    }
    low.ends_with(".exe") || (!low.contains('\\') && !low.contains('/') && !low.contains('.'))
}

#[cfg(windows)]
fn try_demoted_token_create_process(file: &str, params: Option<&str>) -> bool {
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::System::Threading::{
        CREATE_UNICODE_ENVIRONMENT, PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn CreateProcessAsUserW(
            hToken: HANDLE,
            lpApplicationName: *const u16,
            lpCommandLine: *mut u16,
            lpProcessAttributes: *const c_void,
            lpThreadAttributes: *const c_void,
            bInheritHandles: i32,
            dwCreationFlags: u32,
            lpEnvironment: *const c_void,
            lpCurrentDirectory: *const u16,
            lpStartupInfo: *const STARTUPINFOW,
            lpProcessInformation: *mut PROCESS_INFORMATION,
        ) -> i32;
    }

    if !is_direct_executable_target(file) {
        return false;
    }
    let Ok(token) = t3k_isolation::build_medium_il_demoted_token() else {
        return false;
    };

    let clean_file = file.trim().trim_matches('"');
    let cmd_line = match params.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => format!("\"{clean_file}\" {p}"),
        None => format!("\"{clean_file}\""),
    };
    let mut cmd_w: Vec<u16> = OsStr::new(&cmd_line)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let si = STARTUPINFOW {
        cb: std::mem::size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: SW_SHOWNORMAL.0 as u16,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();
    let ok = unsafe {
        CreateProcessAsUserW(
            token.raw_handle(),
            std::ptr::null(),
            cmd_w.as_mut_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            CREATE_UNICODE_ENVIRONMENT.0,
            std::ptr::null(),
            std::ptr::null(),
            &si,
            &mut pi,
        )
    };
    if ok != 0 {
        unsafe {
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
        true
    } else {
        false
    }
}

#[cfg(windows)]
fn shell_execute_verb(verb: Option<&str>, file: &str, params: Option<&str>) -> Result<(), String> {
    use windows::Win32::UI::Shell::{
        SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::PCWSTR;

    if resolve_search_launch_route(verb, crate::elevation::is_current_process_elevated())
        == SearchLaunchRoute::DemotedMediumIl
    {
        if try_shell_dispatch_medium_il(file, params) {
            return Ok(());
        }
        if try_demoted_token_create_process(file, params) {
            return Ok(());
        }
    }

    let to_wide = |s: &str| -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    };
    let verb_w = verb.map(to_wide);
    let file_w = to_wide(file);
    let params_w = params.filter(|s| !s.is_empty()).map(to_wide);

    let mut sei = SHELLEXECUTEINFOW {
        cbSize: std::mem::size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: verb_w
            .as_ref()
            .map(|v| PCWSTR(v.as_ptr()))
            .unwrap_or(PCWSTR::null()),
        lpFile: PCWSTR(file_w.as_ptr()),
        lpParameters: params_w
            .as_ref()
            .map(|v| PCWSTR(v.as_ptr()))
            .unwrap_or(PCWSTR::null()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut sei) }
        .map_err(|e| format!("ShellExecuteExW({file}) failed: {e}"))
}

#[cfg(not(windows))]
fn shell_execute_verb(_verb: Option<&str>, _file: &str, _params: Option<&str>) -> Result<(), String> {
    Err("ShellExecuteExW only supported on Windows".to_string())
}

/// 跨模块复用：通过 Medium-IL 降权壳层（`IShellDispatch2` / Explorer Token）优先打开本地文件，回退 `ShellExecuteExW`。
pub(crate) fn open_path_via_system_shell_demoted(file: &str) -> Result<(), String> {
    shell_execute_verb(Some("open"), file, None)
}

fn execute_whitelisted_system_command(cmd_id: &str, as_admin: bool, dry_run: bool) -> Result<Value, RpcError> {
    let spec = t3k_search::find_system_command_by_id(cmd_id).ok_or_else(|| {
        RpcError::new(
            "UNKNOWN_SYSTEM_COMMAND",
            format!("command id '{cmd_id}' not in static whitelist"),
        )
    })?;
    let effective_admin = as_admin || (spec.is_hosts_editor && spec.supports_run_as);
    let verb = if effective_admin && spec.supports_run_as {
        Some("runas")
    } else {
        Some("open")
    };
    let hosts_path;
    let params: Option<&str> = if spec.is_hosts_editor {
        let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        hosts_path = format!(r"{sys_root}\System32\drivers\etc\hosts");
        Some(hosts_path.as_str())
    } else if !spec.exec_params.is_empty() {
        Some(spec.exec_params)
    } else {
        None
    };

    if dry_run {
        return Ok(json!({
            "success": true,
            "dryRun": true,
            "commandId": spec.id,
            "execFile": spec.exec_file,
            "execParams": params.unwrap_or(""),
            "verb": verb.unwrap_or("open"),
        }));
    }

    if let Err(primary_err) = shell_execute_verb(verb, spec.exec_file, params) {
        if !spec.fallback_exec_file.is_empty() {
            shell_execute_verb(verb, spec.fallback_exec_file, None).map_err(|fb_err| {
                RpcError::new(
                    "OPEN_SYSTEM_COMMAND_FAILED",
                    format!("{primary_err}; fallback failed: {fb_err}"),
                )
            })?;
        } else {
            return Err(RpcError::new("OPEN_SYSTEM_COMMAND_FAILED", primary_err));
        }
    }

    Ok(json!({
        "success": true,
        "commandId": spec.id,
        "path": format!("cmd://{}", spec.id),
        "asAdmin": effective_admin && spec.supports_run_as,
    }))
}

#[cfg(windows)]
#[repr(C)]
struct ShFileInfoW {
    h_icon: *mut c_void,
    i_icon: i32,
    dw_attributes: u32,
    sz_display_name: [u16; 260],
    sz_type_name: [u16; 80],
}

#[cfg(windows)]
impl Default for ShFileInfoW {
    fn default() -> Self {
        Self {
            h_icon: std::ptr::null_mut(),
            i_icon: 0,
            dw_attributes: 0,
            sz_display_name: [0; 260],
            sz_type_name: [0; 80],
        }
    }
}

#[cfg(windows)]
#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetFileInfoW(
        psz_path: *const u16,
        dw_file_attributes: u32,
        psfi: *mut ShFileInfoW,
        cb_file_info: u32,
        u_flags: u32,
    ) -> usize;
}

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn DestroyIcon(hIcon: *mut c_void) -> i32;
}

/// 有界真 LRU 图标缓存（取代旧版满 512 整表 `clear()` 引发的滚动雪崩）。
const ICON_LRU_CAPACITY: usize = 1024;
/// Shell 图标提取最大并发数（防止无界并发冲击 shell32，同时彻底消除全局串行大锁）。
const MAX_ICON_EXTRACT_CONCURRENCY: usize = 4;

struct IconLruCache {
    capacity: usize,
    tick: u64,
    map: HashMap<String, (String, u64)>,
    order: VecDeque<(String, u64)>,
}

impl IconLruCache {
    fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(16),
            tick: 0,
            map: HashMap::with_capacity(capacity.min(1024)),
            order: VecDeque::with_capacity(capacity.min(1024)),
        }
    }

    fn get(&mut self, key: &str) -> Option<String> {
        let val = self.map.get(key)?.0.clone();
        self.tick = self.tick.wrapping_add(1);
        let stamp = self.tick;
        if let Some(entry) = self.map.get_mut(key) {
            entry.1 = stamp;
        }
        self.order.push_back((key.to_string(), stamp));
        self.compact_order_if_bloated();
        Some(val)
    }

    fn put(&mut self, key: String, val: String) {
        self.tick = self.tick.wrapping_add(1);
        let stamp = self.tick;
        if let Some(entry) = self.map.get_mut(&key) {
            entry.0 = val;
            entry.1 = stamp;
            self.order.push_back((key, stamp));
            self.compact_order_if_bloated();
            return;
        }
        while self.map.len() >= self.capacity {
            let Some((old_key, old_stamp)) = self.order.pop_front() else {
                break;
            };
            if self
                .map
                .get(&old_key)
                .is_some_and(|(_, cur_stamp)| *cur_stamp == old_stamp)
            {
                self.map.remove(&old_key);
                break;
            }
        }
        self.order.push_back((key.clone(), stamp));
        self.map.insert(key, (val, stamp));
        self.compact_order_if_bloated();
    }

    fn compact_order_if_bloated(&mut self) {
        if self.order.len() > self.capacity.saturating_mul(4) {
            let mut live: Vec<(String, u64)> = self
                .map
                .iter()
                .map(|(k, (_, ts))| (k.clone(), *ts))
                .collect();
            live.sort_unstable_by_key(|(_, ts)| *ts);
            self.order = live.into_iter().collect();
        }
    }
}

struct IconConcurrencyGate {
    active: Mutex<usize>,
    cv: Condvar,
    limit: usize,
}

struct IconConcurrencyPermit<'a> {
    gate: &'a IconConcurrencyGate,
}

impl Drop for IconConcurrencyPermit<'_> {
    fn drop(&mut self) {
        let mut g = self.gate.active.lock().unwrap_or_else(|p| p.into_inner());
        *g = g.saturating_sub(1);
        self.gate.cv.notify_one();
    }
}

impl IconConcurrencyGate {
    fn new(limit: usize) -> Self {
        Self {
            active: Mutex::new(0),
            cv: Condvar::new(),
            limit: limit.max(1),
        }
    }

    fn acquire(&self) -> IconConcurrencyPermit<'_> {
        let mut g = self.active.lock().unwrap_or_else(|p| p.into_inner());
        while *g >= self.limit {
            g = self.cv.wait(g).unwrap_or_else(|p| p.into_inner());
        }
        *g += 1;
        IconConcurrencyPermit { gate: self }
    }
}

static ICON_EXTRACTION_CALLS: AtomicU64 = AtomicU64::new(0);

fn icon_concurrency_gate() -> &'static IconConcurrencyGate {
    static GATE: OnceLock<IconConcurrencyGate> = OnceLock::new();
    GATE.get_or_init(|| IconConcurrencyGate::new(MAX_ICON_EXTRACT_CONCURRENCY))
}

fn extract_shell_small_icon_data_url(path_or_ext: &str, is_dir: bool) -> String {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{S_FALSE, S_OK};
        use windows::Win32::System::Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
        };

        const SHGFI_ICON: u32 = 0x0000_0100;
        const SHGFI_SMALLICON: u32 = 0x0000_0001;
        const SHGFI_USEFILEATTRIBUTES: u32 = 0x0000_0010;
        const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
        const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;

        // 仅在进程首次调用 SHGetFileInfoW 时串行暖机 shell32 系统图像列表，避免并发初始化竞态；
        // 暖机完成后使用最多 4 路并发信号量，彻底消除全局串行大锁阻塞。
        static SHELL_IMAGE_LIST_WARMUP: Once = Once::new();
        SHELL_IMAGE_LIST_WARMUP.call_once(|| {
            let co_hr =
                unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
            let mut sfi = ShFileInfoW::default();
            let wide: Vec<u16> = OsStr::new("file.bin")
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            let ok = unsafe {
                SHGetFileInfoW(
                    wide.as_ptr(),
                    FILE_ATTRIBUTE_NORMAL,
                    &mut sfi,
                    std::mem::size_of::<ShFileInfoW>() as u32,
                    SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
                )
            };
            if ok != 0 && !sfi.h_icon.is_null() {
                unsafe {
                    let _ = DestroyIcon(sfi.h_icon);
                }
            }
            if co_hr == S_OK || co_hr == S_FALSE {
                unsafe { CoUninitialize() };
            }
        });

        let _permit = icon_concurrency_gate().acquire();
        ICON_EXTRACTION_CALLS.fetch_add(1, Ordering::Relaxed);

        struct ScopedComInit(bool);
        impl Drop for ScopedComInit {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }
        let co_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        let _com_guard = ScopedComInit(co_hr == S_OK || co_hr == S_FALSE);

        // P1 主进程内严禁对真实文件路径无 SHGFI_USEFILEATTRIBUTES 调用 SHGetFileInfoW：
        // 统一提取扩展名合成占位符 + 强制传递 SHGFI_USEFILEATTRIBUTES，
        // 彻底避免加载百度网盘 YunShellExtV164.dll、.NET CLR (clr.dll/mscoree.dll) 等第三方 Shell 扩展。
        let target = if is_dir {
            "folder".to_string()
        } else {
            let trimmed = path_or_ext.trim();
            if trimmed.is_empty() {
                "file.bin".to_string()
            } else if trimmed.starts_with('.') {
                format!("dummy{trimmed}")
            } else if let Some(ext) = Path::new(trimmed).extension().and_then(|s| s.to_str())
                && !ext.is_empty()
            {
                format!("dummy.{ext}")
            } else {
                "file.bin".to_string()
            }
        };
        let wide: Vec<u16> = OsStr::new(&target).encode_wide().chain(std::iter::once(0)).collect();
        let attrs = if is_dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        let mut sfi = ShFileInfoW::default();
        let ok = unsafe {
            SHGetFileInfoW(
                wide.as_ptr(),
                attrs,
                &mut sfi,
                std::mem::size_of::<ShFileInfoW>() as u32,
                SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES,
            )
        };
        if ok == 0 || sfi.h_icon.is_null() {
            return String::new();
        }
        let res = super::system_ops::hicon_to_png_data_url(sfi.h_icon);
        unsafe {
            let _ = DestroyIcon(sfi.h_icon);
        }
        res.unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        let _ = (path_or_ext, is_dir);
        String::new()
    }
}

fn build_read_only_search_pipe_client(
    cfg: &t3k_config::ConfigStore,
    ns: &t3k_isolation::RuntimeNamespace,
) -> SearchPipeClient {
    let sid = t3k_system::query_current_process_user_sid().unwrap_or_default();
    let is_isolated_ns = !ns.allow_scm_service
        || ns.prefix != t3k_isolation::constants::PROD_NAMESPACE_PREFIX;
    let mut token = cfg
        .get_value("/search/pipeToken")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    if is_isolated_ns && token.trim().is_empty() {
        token = format!("iso_{}", ns.prefix);
    }
    let bin_dir = crate::supervisor::resolve_host_bin_dir();
    let portable = is_isolated_ns
        || (bin_dir.join("portable.flag").is_file() && !bin_dir.join("unins000.exe").is_file());
    SearchPipeClient::new(sid, token, portable, Arc::new(Win32SearchPipeTransport))
}

fn flush_deferred_search_policies_after_wakeup(
    cfg: &t3k_config::ConfigStore,
    ns: &t3k_isolation::RuntimeNamespace,
) {
    let pipe_client = build_read_only_search_pipe_client(cfg, ns);
    if pipe_client.resolve_active_endpoint(40).is_none() {
        return;
    }
    if let Some(Value::Array(drives)) = cfg.get_value("/search/indexExcludeDrives") {
        let _ = exchange_running_service_action(
            &pipe_client,
            &json!({
                "action": "updateIndexExcludeDrives",
                "excludeDrives": drives,
            }),
        );
    }
    let memory_mode = cfg
        .get_value("/search/memoryMode")
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_else(|| "idle_trim".to_string());
    let idle_trim = cfg
        .get_value("/search/idleTrimMinutes")
        .and_then(|v| v.as_u64())
        .unwrap_or(2);
    let idle_stop = cfg
        .get_value("/search/idleStopMinutes")
        .and_then(|v| v.as_u64())
        .unwrap_or(30);
    let stop_on_exit = cfg
        .get_value("/search/stopServiceOnExit")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let _ = exchange_running_service_action(
        &pipe_client,
        &json!({
            "action": "updateMemoryPolicy",
            "memoryMode": memory_mode,
            "idleTrimMinutes": idle_trim,
            "idleStopMinutes": idle_stop,
            "stopServiceOnExit": stop_on_exit,
        }),
    );
}

pub(crate) fn register(root: &HostCompositionRoot) -> Result<(), String> {
    let data_dir = root.supervisor().data_dir().to_path_buf();

    // P1/P2: plugins.setEnabled("search", ...) <-> /search/enabled 与右键菜单别名热同步（严守 DEMAND_START 0 唤醒）
    {
        static SEARCH_CFG_SYNC_GUARD: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        struct SearchCfgSyncGuard;
        impl Drop for SearchCfgSyncGuard {
            fn drop(&mut self) {
                SEARCH_CFG_SYNC_GUARD.store(false, std::sync::atomic::Ordering::Release);
            }
        }
        let cfg_watch = root.config();
        let br_watch = root.bridge();
        let _ = root.config().on_change(move |key: &str| {
            if SEARCH_CFG_SYNC_GUARD.load(std::sync::atomic::Ordering::Acquire) {
                return;
            }
            if key == "/plugins/search/enabled" {
                if let Some(en) = cfg_watch.get_value(key).and_then(|v| v.as_bool()) {
                    SEARCH_CFG_SYNC_GUARD.store(true, std::sync::atomic::Ordering::Release);
                    let _reset = SearchCfgSyncGuard;
                    let _ = cfg_watch.set_value("/search/enabled", json!(en));
                    let _ = br_watch.dispatch_sync(RpcRequest {
                        method: "search.updateSettings".to_string(),
                        trace_id: String::new(),
                        payload: json!({ "enabled": en }),
                    });
                }
            } else if key == "/search/enabled" {
                if let Some(en) = cfg_watch.get_value(key).and_then(|v| v.as_bool()) {
                    SEARCH_CFG_SYNC_GUARD.store(true, std::sync::atomic::Ordering::Release);
                    let _reset = SearchCfgSyncGuard;
                    let _ = cfg_watch.set_value("/plugins/search/enabled", json!(en));
                    let _ = br_watch.dispatch_sync(RpcRequest {
                        method: "search.updateSettings".to_string(),
                        trace_id: String::new(),
                        payload: json!({ "enabled": en }),
                    });
                }
            } else if key == "/search/contextMenuFolderSearch" {
                if let Some(b) = cfg_watch.get_value(key).and_then(|v| v.as_bool()) {
                    SEARCH_CFG_SYNC_GUARD.store(true, std::sync::atomic::Ordering::Release);
                    let _reset = SearchCfgSyncGuard;
                    let _ = cfg_watch.set_value("/search/contextMenuSearchFolder", json!(b));
                }
            } else if key == "/search/contextMenuSearchFolder"
                && let Some(b) = cfg_watch.get_value(key).and_then(|v| v.as_bool())
            {
                SEARCH_CFG_SYNC_GUARD.store(true, std::sync::atomic::Ordering::Release);
                let _reset = SearchCfgSyncGuard;
                let _ = cfg_watch.set_value("/search/contextMenuFolderSearch", json!(b));
            }
        });
    }

    // 注入 DEMAND_START 显式拉起回调给 t3k-search（仅在 evaluate_demand_start_guard 放行时调用）
    let reg_hook = root.registry();
    let br_hook = root.bridge();
    let cfg_hook = root.config();
    let coord_hook = root.coordinator();
    let ns_hook = root.namespace().clone();
    t3k_search::set_global_demand_start_hook(Arc::new(move || {
        let ok = reg_hook
            .ensure_resident(
                ResidentRole::SearchService,
                Some(Arc::clone(&br_hook)),
                Some(SearchLifecycleTrigger::ExplicitUserQuery),
                true,
                monotonic_now_ms(),
            )
            .is_ok();
        if ok {
            if let Some(active_tok) = reg_hook.active_search_pipe_token()
                && !active_tok.is_empty()
            {
                let cur = cfg_hook
                    .get_value("/search/pipeToken")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                if cur != active_tok {
                    let _ = cfg_hook.set_value("/search/pipeToken", json!(active_tok));
                    coord_hook.sync_search_pipe_token();
                }
            }
            flush_deferred_search_policies_after_wakeup(&cfg_hook, &ns_hook);
        }
        ok
    }));

    // 1. search.batchGetIcons (支持 GPUI `items` 对象映射与兼容 `paths` 数组，真 LRU 缓存防满 512 清空雪崩)
    root.register_host_fn("search.batchGetIcons", move |req| {
        static ICON_CACHE: OnceLock<Mutex<IconLruCache>> = OnceLock::new();
        let cache_lock = ICON_CACHE.get_or_init(|| Mutex::new(IconLruCache::new(ICON_LRU_CAPACITY)));

        if let Some(items) = req.payload.get("items").and_then(Value::as_array) {
            let mut icons_map = Map::new();
            for item in items.iter().take(48) {
                let key = item
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let ext = item.get("ext").and_then(Value::as_str).unwrap_or("");
                let is_dir = item
                    .get("isDirectory")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let path = item.get("path").and_then(Value::as_str).unwrap_or("");
                let resolved_key = if !key.is_empty() {
                    key
                } else if is_dir {
                    "::dir::".to_string()
                } else if !path.is_empty() {
                    format!("path:{}", path.replace('/', "\\").to_ascii_lowercase())
                } else {
                    ext.to_string()
                };
                if resolved_key.is_empty() || icons_map.contains_key(&resolved_key) {
                    continue;
                }
                let cached = {
                    cache_lock
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .get(&resolved_key)
                };
                let uri = match cached {
                    Some(u) => u,
                    None => {
                        let target = if !path.is_empty() { path } else { ext };
                        let extracted = extract_shell_small_icon_data_url(target, is_dir);
                        if !extracted.is_empty() {
                            cache_lock
                                .lock()
                                .unwrap_or_else(|p| p.into_inner())
                                .put(resolved_key.clone(), extracted.clone());
                        }
                        extracted
                    }
                };
                icons_map.insert(resolved_key, json!(uri));
            }
            return Ok(json!({ "icons": Value::Object(icons_map), "truncated": items.len() > 48 }));
        }

        let paths = req
            .payload
            .get("paths")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let items: Vec<Value> = paths
            .iter()
            .filter_map(Value::as_str)
            .take(128)
            .map(|p| {
                let is_dir = Path::new(p).is_dir();
                let ext = Path::new(p)
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let cache_key = if is_dir {
                    "::dir::".to_string()
                } else {
                    format!("path:{}", p.replace('/', "\\").to_ascii_lowercase())
                };
                let cached = {
                    cache_lock
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(&cache_key)
                };
                let icon_data_url = match cached {
                    Some(u) => u,
                    None => {
                        let extracted = extract_shell_small_icon_data_url(p, is_dir);
                        if !extracted.is_empty() {
                            cache_lock
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .put(cache_key, extracted.clone());
                        }
                        extracted
                    }
                };
                json!({
                    "path": p,
                    "extension": ext,
                    "isDir": is_dir,
                    "iconDataUrl": icon_data_url,
                })
            })
            .collect();
        Ok(json!({ "icons": items }))
    })?;

    // 2. search.batchGetProperties (支持 GPUI `items`+`properties` 5 大分桶 + P4 ShellProp 隔离 + LRU 缓存，与兼容 `paths`)
    let reg_props = root.registry();
    let dir_props = data_dir.clone();
    root.register_host_fn("search.batchGetProperties", move |req| {
        if let Some(items) = req.payload.get("items").and_then(Value::as_array) {
            let props: Vec<String> = req
                .payload
                .get("properties")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let values = super::search_props::extract_items_properties_batch(
                Some(&reg_props),
                Some(&dir_props),
                items,
                &props,
            );
            return Ok(json!({ "values": Value::Object(values) }));
        }

        let paths = req
            .payload
            .get("paths")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut items = Vec::new();
        for p in paths.iter().filter_map(Value::as_str).take(128) {
            let probe = probe_path_safe(Path::new(p), &SafeProbeOptions::default());
            let meta = if probe.is_ok() {
                std::fs::metadata(p).ok()
            } else {
                None
            };
            items.push(json!({
                "path": p,
                "safeToOpen": probe.is_ok(),
                "sizeBytes": meta.as_ref().map(|m| m.len()).unwrap_or(probe.file_size),
                "isDir": meta.as_ref().map(|m| m.is_dir()).unwrap_or(probe.is_directory),
            }));
        }
        Ok(json!({ "items": items }))
    })?;

    // 3-5. search.browse* -> P4 ShellDialog
    for (method, title, mode) in [
        ("search.browseExcludeDirectory", "Select Excluded Directory", "pick_folder"),
        ("search.browseFolder", "Select Search Folder", "pick_folder"),
        ("search.browseLocalLaunchTarget", "Select Launch Target", "open_file"),
    ] {
        let reg = root.registry();
        let dir = data_dir.clone();
        root.register_host_fn(method, move |req| {
            let mut job = json!({ "mode": mode, "title": title });
            if let Some(p) = req.payload.get("autoSelectPathForTest") {
                job["autoSelectPathForTest"] = p.clone();
            }
            Ok(dispatch_p4_worker_job(&reg, &dir, WorkerMode::ShellDialog, job))
        })?;
    }

    // 6. search.copyFile (优先写入真实 Windows CF_HDROP 文件列表，支持单 path 与 paths 数组)
    let coord_cf = root.coordinator();
    root.register_host_fn("search.copyFile", move |req| {
        let mut raw_paths: Vec<String> = Vec::new();
        if let Some(arr) = req.payload.get("paths").and_then(Value::as_array) {
            for v in arr.iter().take(128) {
                if let Some(s) = v.as_str()
                    && !s.trim().is_empty()
                {
                    raw_paths.push(s.to_string());
                }
            }
        }
        if raw_paths.is_empty() {
            let raw = req
                .payload
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
            raw_paths.push(raw.to_string());
        }
        let mut resolved = Vec::with_capacity(raw_paths.len());
        for raw in &raw_paths {
            let p = probe_local_path_nonblocking(raw)?;
            resolved.push(p.display().to_string());
        }
        let hdrop_ok = crate::clipboard_win32::write_files_to_os_clipboard(
            coord_cf.clipboard_mgr(),
            &resolved,
        );
        if !hdrop_ok {
            copy_unicode_text_safely(&resolved.join("\r\n"))
                .map_err(|e| RpcError::new("COPY_FILE_FAILED", e))?;
        }
        Ok(json!({
            "success": true,
            "path": resolved.first().cloned().unwrap_or_default(),
            "paths": resolved,
            "format": if hdrop_ok { "CF_HDROP" } else { "CF_UNICODETEXT" },
        }))
    })?;

    // 7-8. search.getDbStats / search.getIndexGeneration (严守 DEMAND_START，只读查询绝不唤醒服务)
    let br_stats = root.bridge();
    let reg_stats = root.registry();
    let dir_stats = data_dir.clone();
    let cfg_stats = root.config();
    let ns_stats = root.namespace().clone();
    root.register_host_fn("search.getDbStats", move |req| {
        let pipe_client = build_read_only_search_pipe_client(&cfg_stats, &ns_stats);
        if let Some(mut live) = exchange_running_service_action(&pipe_client, &json!({ "action": "getDbStats" })) {
            if let Some(obj) = live.as_object_mut() {
                obj.entry("running".to_string()).or_insert_with(|| json!(true));
                obj.entry("serviceRunning".to_string()).or_insert_with(|| json!(true));
                obj.entry("demandStartGuarded".to_string()).or_insert_with(|| json!(true));
            }
            return Ok(live);
        }
        let st = br_stats.dispatch_sync(RpcRequest {
            method: "search.getServiceStatus".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({}),
        });
        let st_data = st.data.as_ref();
        let running = st_data
            .and_then(|d| d.get("running").and_then(Value::as_bool))
            .unwrap_or(false)
            || reg_stats.resident_pid(ResidentRole::SearchService).is_some();
        let db_dir = dir_stats.join("search_db");
        let mut db_bytes = 0u64;
        if let Ok(rd) = std::fs::read_dir(&db_dir) {
            for ent in rd.flatten() {
                if let Ok(m) = ent.metadata()
                    && m.is_file()
                {
                    db_bytes = db_bytes.saturating_add(m.len());
                }
            }
        }
        let indexed_files = st_data
            .and_then(|d| d.get("indexedFiles").or_else(|| d.get("totalRecords")).and_then(Value::as_u64))
            .or_else(|| cfg_stats.get_value("/search/lastIndexedFiles").and_then(|v| v.as_u64()))
            .unwrap_or(0);
        let indexed_folders = st_data
            .and_then(|d| d.get("indexedFolders").and_then(Value::as_u64))
            .or_else(|| cfg_stats.get_value("/search/lastIndexedFolders").and_then(|v| v.as_u64()))
            .unwrap_or(0);
        Ok(json!({
            "running": running,
            "serviceRunning": running,
            "demandStartGuarded": true,
            "dbDir": db_dir.display().to_string(),
            "dbBytes": db_bytes,
            "dbSize": db_bytes,
            "indexedFiles": indexed_files,
            "totalFiles": indexed_files,
            "totalRecords": indexed_files,
            "indexedFolders": indexed_folders,
        }))
    })?;

    let cfg_gen = root.config();
    let ns_gen = root.namespace().clone();
    root.register_host_fn("search.getIndexGeneration", move |_req| {
        let pipe_client = build_read_only_search_pipe_client(&cfg_gen, &ns_gen);
        if let Some(mut live) = exchange_running_service_action(&pipe_client, &json!({ "action": "getIndexGeneration" })) {
            if let Some(obj) = live.as_object_mut() {
                let gen_val = obj
                    .get("indexGeneration")
                    .or_else(|| obj.get("generation"))
                    .and_then(Value::as_u64)
                    .unwrap_or(1);
                obj.entry("running".to_string()).or_insert_with(|| json!(true));
                obj.entry("ready".to_string()).or_insert_with(|| json!(true));
                obj.entry("indexGeneration".to_string()).or_insert_with(|| json!(gen_val));
                obj.entry("generation".to_string()).or_insert_with(|| json!(gen_val));
            }
            return Ok(live);
        }
        let generation = cfg_gen
            .get_value("/search/indexGeneration")
            .and_then(|v| v.as_u64())
            .unwrap_or(1);
        Ok(json!({
            "running": false,
            "ready": false,
            "indexGeneration": 0,
            "generation": generation,
            "totalIndexedFiles": 0,
        }))
    })?;

    // 9-11. search.getMaximized / installSystemService / isPinned
    let cfg_gm = root.config();
    root.register_host_fn("search.getMaximized", move |_req| {
        let m = cfg_gm
            .get_value("/search/maximized")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Ok(json!({ "maximized": m }))
    })?;

    let ns_iss = root.namespace().clone();
    let comp_iss = root.compliance();
    root.register_host_fn("search.installSystemService", move |req| {
        let svc_bin = crate::supervisor::resolve_host_bin_dir().join("Tools3000_Service.exe");
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !ns_iss.allow_scm_service || dry_run {
            comp_iss.record_audit("search.installSystemService", svc_bin.display().to_string(), "sandbox_skipped", "L2");
            return Ok(json!({
                "success": svc_bin.is_file() || dry_run,
                "binary": svc_bin.display().to_string(),
                "allowScmService": ns_iss.allow_scm_service,
                "scmSkippedForSandbox": true,
                "startType": "DEMAND_START",
            }));
        }
        if !svc_bin.is_file() {
            return Ok(json!({
                "success": false,
                "binary": svc_bin.display().to_string(),
                "error": "Tools3000_Service.exe not found",
            }));
        }
        let bin_arg = format!(
            "binPath= \"{}\" --demand-start --namespace {}",
            svc_bin.display(),
            ns_iss.prefix
        );
        let query_exists = std::process::Command::new("sc.exe")
            .args(["query", "Tools3000_SearchService"])
            .output()
            .is_ok_and(|o| o.status.success());
        let out = if query_exists {
            std::process::Command::new("sc.exe")
                .args([
                    "config",
                    "Tools3000_SearchService",
                    &bin_arg,
                    "start=",
                    "demand",
                    "DisplayName=",
                    "Tools3000 Search Service",
                ])
                .output()
                .map_err(|e| RpcError::new("SCM_CONFIG_FAILED", e.to_string()))?
        } else {
            std::process::Command::new("sc.exe")
                .args([
                    "create",
                    "Tools3000_SearchService",
                    &bin_arg,
                    "start=",
                    "demand",
                    "DisplayName=",
                    "Tools3000 Search Service",
                ])
                .output()
                .map_err(|e| RpcError::new("SCM_CREATE_FAILED", e.to_string()))?
        };
        let ok = out.status.success();
        if ok {
            // 允许标准登录用户按需启动/查询服务（DEMAND_START 必须允许无 UAC 唤醒）
            let _ = std::process::Command::new("sc.exe")
                .args([
                    "sdset",
                    "Tools3000_SearchService",
                    "D:(A;;CCLCSWRPWPDTLOCRRC;;;SY)(A;;CCDCLCSWRPWPDTLOCRSDRCWDWO;;;BA)(A;;CCLCSWRPLOCRRC;;;AU)",
                ])
                .output();
        }
        comp_iss.record_audit(
            "search.installSystemService",
            svc_bin.display().to_string(),
            if ok { "installed" } else { "scm_err" },
            "L2",
        );
        Ok(json!({
            "success": ok,
            "updatedExisting": query_exists,
            "binary": svc_bin.display().to_string(),
            "allowScmService": true,
            "startType": "DEMAND_START",
            "stdout": String::from_utf8_lossy(&out.stdout).to_string(),
            "stderr": String::from_utf8_lossy(&out.stderr).to_string(),
        }))
    })?;

    let cfg_pin = root.config();
    root.register_host_fn("search.isPinned", move |_req| {
        let p = cfg_pin
            .get_value("/search/pinned")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Ok(json!({ "pinned": p }))
    })?;

    // 12-16. search.{openFile, openFileAsAdmin, openFolder, openWithNotepad, quickLook}
    let br_of = root.bridge();
    root.register_host_fn("search.openFile", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        // 1) 静态白名单系统命令 cmd://<id>
        if let Some(cmd_id) = t3k_search::extract_command_id_from_uri(raw) {
            let res = execute_whitelisted_system_command(&cmd_id, false, dry_run)?;
            let _ = br_of.dispatch_sync(RpcRequest {
                method: "search.recordRun".to_string(),
                trace_id: req.trace_id.clone(),
                payload: json!({ "path": format!("cmd://{cmd_id}") }),
            });
            return Ok(res);
        }

        // 1b) 窗口管理工作区一键拉起 ws://<workspaceId>
        if raw.len() > 5 && raw[..5].eq_ignore_ascii_case("ws://") {
            let ws_id = raw[5..].trim();
            if ws_id.is_empty() {
                return Err(RpcError::new("INVALID_PARAMS", "missing workspace id in ws:// URI"));
            }
            if !dry_run {
                let launch_res = br_of.dispatch_sync(RpcRequest {
                    method: "windowManager.launchWorkspace".to_string(),
                    trace_id: req.trace_id.clone(),
                    payload: json!({ "workspaceId": ws_id }),
                });
                if !launch_res.ok {
                    return Err(launch_res.error.unwrap_or_else(|| {
                        RpcError::new("LAUNCH_WORKSPACE_FAILED", format!("failed to launch workspace '{ws_id}'"))
                    }));
                }
            }
            let _ = br_of.dispatch_sync(RpcRequest {
                method: "search.recordRun".to_string(),
                trace_id: req.trace_id.clone(),
                payload: json!({ "path": format!("ws://{ws_id}") }),
            });
            return Ok(json!({
                "success": true,
                "path": format!("ws://{ws_id}"),
                "workspaceId": ws_id,
                "kind": "workspace",
                "dryRun": dry_run,
            }));
        }

        // 2) 安全 HTTP/HTTPS 网址（书签/网页直达）
        let low = raw.to_ascii_lowercase();
        if low.starts_with("http://") || low.starts_with("https://") {
            if !dry_run {
                open_whitelisted_url(raw)?;
            }
            let _ = br_of.dispatch_sync(RpcRequest {
                method: "search.recordRun".to_string(),
                trace_id: req.trace_id.clone(),
                payload: json!({ "path": raw }),
            });
            return Ok(json!({ "success": true, "path": raw, "kind": "url", "dryRun": dry_run }));
        }

        // 3) UWP shell:AppsFolder\... 应用启动
        if low.starts_with("shell:appsfolder\\") {
            if !dry_run {
                shell_execute_verb(Some("open"), raw, None)
                    .map_err(|e| RpcError::new("OPEN_UWP_FAILED", e))?;
            }
            let _ = br_of.dispatch_sync(RpcRequest {
                method: "search.recordRun".to_string(),
                trace_id: req.trace_id.clone(),
                payload: json!({ "path": raw }),
            });
            return Ok(json!({ "success": true, "path": raw, "kind": "uwp", "dryRun": dry_run }));
        }

        // 4) 即时计算器结果 calc://... -> 直接复制结果文本
        if let Some(expr) = raw.strip_prefix("calc://") {
            let value_text = req
                .payload
                .get("name")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(expr);
            if !dry_run {
                let _ = copy_unicode_text_safely(value_text);
            }
            return Ok(json!({ "success": true, "path": raw, "copied": value_text, "kind": "calculator" }));
        }

        // 5) 本地文件 / 目录（支持可选 launchArgs 参数透传）
        let p = probe_local_path_nonblocking(raw)?;
        let launch_args = req
            .payload
            .get("launchArgs")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if !dry_run {
            if let Some(args) = launch_args {
                shell_execute_verb(Some("open"), &p.display().to_string(), Some(args))
                    .map_err(|e| RpcError::new("OPEN_FILE_FAILED", e))?;
            } else {
                open_folder_or_select(&p, false)
                    .map_err(|e| RpcError::new("OPEN_FILE_FAILED", e))?;
            }
        }
        let _ = br_of.dispatch_sync(RpcRequest {
            method: "search.recordRun".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({ "path": p.display().to_string() }),
        });
        Ok(json!({ "success": true, "path": p.display().to_string(), "dryRun": dry_run }))
    })?;

    let br_admin = root.bridge();
    root.register_host_fn("search.openFileAsAdmin", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        if let Some(cmd_id) = t3k_search::extract_command_id_from_uri(raw) {
            let res = execute_whitelisted_system_command(&cmd_id, true, dry_run)?;
            let _ = br_admin.dispatch_sync(RpcRequest {
                method: "search.recordRun".to_string(),
                trace_id: req.trace_id.clone(),
                payload: json!({ "path": format!("cmd://{cmd_id}") }),
            });
            return Ok(res);
        }

        let p = probe_local_path_nonblocking(raw)?;
        let launch_args = req
            .payload
            .get("launchArgs")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if !dry_run {
            shell_execute_verb(Some("runas"), &p.display().to_string(), launch_args)
                .map_err(|e| RpcError::new("OPEN_AS_ADMIN_FAILED", e))?;
        }
        let _ = br_admin.dispatch_sync(RpcRequest {
            method: "search.recordRun".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({ "path": p.display().to_string() }),
        });
        Ok(json!({
            "success": true,
            "path": p.display().to_string(),
            "verb": "runas",
            "dryRun": dry_run,
        }))
    })?;

    let cfg_of = root.config();
    root.register_host_fn("search.openFolder", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let low = raw.to_ascii_lowercase();
        if low.starts_with("http://") || low.starts_with("https://") {
            open_whitelisted_url(raw)?;
            return Ok(json!({ "success": true, "path": raw, "kind": "url" }));
        }
        if low.starts_with("shell:appsfolder\\") {
            shell_execute_verb(Some("open"), raw, None)
                .map_err(|e| RpcError::new("OPEN_UWP_FAILED", e))?;
            return Ok(json!({ "success": true, "path": raw, "kind": "uwp" }));
        }
        let p = probe_local_path_nonblocking(raw)?;
        let select_item = !p.is_dir();
        open_folder_or_select_with_config(Some(&cfg_of), &p, select_item)
            .map_err(|e| RpcError::new("OPEN_FOLDER_FAILED", e))?;
        Ok(json!({
            "success": true,
            "path": p.display().to_string(),
            "revealedItem": select_item,
        }))
    })?;

    root.register_host_fn("search.openWithNotepad", move |req| {
        let raw = req
            .payload
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let quoted_arg = format!("\"{}\"", p.display());
        shell_execute_verb(Some("open"), "notepad.exe", Some(&quoted_arg))
            .map_err(|e| RpcError::new("NOTEPAD_LAUNCH_FAILED", e))?;
        Ok(json!({ "success": true, "path": p.display().to_string() }))
    })?;

    let br_ql = root.bridge();
    root.register_host_fn("search.quickLook", move |req| {
        let resp = br_ql.dispatch_sync(RpcRequest {
            method: "quicklook.previewFile".to_string(),
            trace_id: req.trace_id.clone(),
            payload: req.payload.clone(),
        });
        if resp.ok {
            Ok(resp.data.unwrap_or_else(|| json!({ "success": true })))
        } else {
            Err(resp.error.unwrap_or_else(|| RpcError::new("QUICKLOOK_FAILED", "failed")))
        }
    })?;

    // 17-21. search.{rebuildIndex, renamePath, resetPlacement, setMaximized, setPinned}
    let reg_reb = root.registry();
    let br_reb = root.bridge();
    let cfg_reb = root.config();
    let coord_reb = root.coordinator();
    let ns_reb = root.namespace().clone();
    root.register_host_fn("search.rebuildIndex", move |_req| {
        let enabled = cfg_reb
            .get_value("/search/enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if !enabled {
            return Ok(json!({
                "success": true,
                "allowStartService": false,
                "reason": "feature_disabled",
                "rebuilding": false,
                "serviceResponse": Value::Null,
            }));
        }
        let wake_res = reg_reb.ensure_resident(
            ResidentRole::SearchService,
            Some(Arc::clone(&br_reb)),
            Some(SearchLifecycleTrigger::ExplicitUserQuery),
            true,
            monotonic_now_ms(),
        );
        let allow_start = wake_res.is_ok();
        let mut pipe_resp = Value::Null;
        if allow_start {
            if let Some(active_tok) = reg_reb.active_search_pipe_token()
                && !active_tok.is_empty()
            {
                let cur = cfg_reb
                    .get_value("/search/pipeToken")
                    .and_then(|v| v.as_str().map(str::to_string))
                    .unwrap_or_default();
                if cur != active_tok {
                    let _ = cfg_reb.set_value("/search/pipeToken", json!(active_tok));
                    coord_reb.sync_search_pipe_token();
                }
            }
            let pipe_client = build_read_only_search_pipe_client(&cfg_reb, &ns_reb);
            flush_deferred_search_policies_after_wakeup(&cfg_reb, &ns_reb);
            if let Some(resp) =
                exchange_running_service_action(&pipe_client, &json!({ "action": "rebuild" }))
            {
                pipe_resp = resp;
            }
        }
        Ok(json!({
            "success": true,
            "allowStartService": allow_start,
            "reason": if allow_start { "explicit_user_query" } else { "search_service_unavailable" },
            "error": wake_res.err(),
            "rebuilding": pipe_resp.get("rebuilding").and_then(Value::as_bool).unwrap_or(false),
            "serviceResponse": pipe_resp,
        }))
    })?;

    let comp_ren = root.compliance();
    root.register_host_fn("search.renamePath", move |req| {
        let src = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("oldPath"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let new_name = req
            .payload
            .get("newName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains(['\\', '/', ':']))
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "invalid 'newName'"))?;
        let src_p = probe_local_path_nonblocking(src)?;
        let parent = src_p
            .parent()
            .ok_or_else(|| RpcError::new("INVALID_PATH", "cannot rename root path"))?;
        let dst_p = parent.join(new_name);
        std::fs::rename(&src_p, &dst_p).map_err(|e| RpcError::new("RENAME_FAILED", e.to_string()))?;
        comp_ren.record_audit("search.renamePath", dst_p.display().to_string(), "ok", "L2");
        Ok(json!({
            "success": true,
            "oldPath": src_p.display().to_string(),
            "newPath": dst_p.display().to_string(),
        }))
    })?;

    let cfg_rp = root.config();
    let sync_rp = root.domain_sync();
    let comp_rp = root.compliance();
    let reg_rp = root.registry();
    let br_rp = root.bridge();
    root.register_host_fn("search.resetPlacement", move |_req| {
        check_and_set_pointer(&comp_rp, &cfg_rp, &sync_rp, "search.resetPlacement", "/search/windowPlacement", Value::Null)?;
        let ui = notify_resident(
            &reg_rp,
            &br_rp,
            ResidentRole::GpuiHost,
            "search",
            "resetPlacement",
            json!({}),
            true,
            false,
        );
        Ok(json!({ "success": true, "ui": ui }))
    })?;

    let cfg_sm = root.config();
    let sync_sm = root.domain_sync();
    let comp_sm = root.compliance();
    let reg_sm = root.registry();
    let br_sm = root.bridge();
    root.register_host_fn("search.setMaximized", move |req| {
        let m = req.payload.get("maximized").and_then(Value::as_bool).unwrap_or(false);
        check_and_set_pointer(&comp_sm, &cfg_sm, &sync_sm, "search.setMaximized", "/search/maximized", json!(m))?;
        let ui = notify_resident(
            &reg_sm,
            &br_sm,
            ResidentRole::GpuiHost,
            "search",
            "setMaximized",
            json!({ "maximized": m }),
            true,
            false,
        );
        Ok(json!({ "success": true, "maximized": m, "ui": ui }))
    })?;

    let cfg_sp = root.config();
    let sync_sp = root.domain_sync();
    let comp_sp = root.compliance();
    let reg_sp = root.registry();
    let br_sp = root.bridge();
    root.register_host_fn("search.setPinned", move |req| {
        let p = req.payload.get("pinned").and_then(Value::as_bool).unwrap_or(false);
        check_and_set_pointer(&comp_sp, &cfg_sp, &sync_sp, "search.setPinned", "/search/pinned", json!(p))?;
        let ui = notify_resident(
            &reg_sp,
            &br_sp,
            ResidentRole::GpuiHost,
            "search",
            "setPinned",
            json!({ "pinned": p }),
            true,
            false,
        );
        Ok(json!({ "success": true, "pinned": p, "ui": ui }))
    })?;

    // 22-23. search.{showFileProperties, showShellContextMenu} -> 不 60s 强杀的 ShellMenu Worker
    let reg_prop = root.registry();
    let dir_prop = data_dir.clone();
    root.register_host_fn("search.showFileProperties", move |req| {
        let raw = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("filePath"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(dispatch_shell_menu_worker(
            &reg_prop,
            &dir_prop,
            json!({
                "action": "properties",
                "path": p.display().to_string(),
                "dryRunForTest": dry_run,
            }),
            false,
            dry_run,
        ))
    })?;

    let reg_ctx = root.registry();
    let dir_ctx = data_dir;
    root.register_host_fn("search.showShellContextMenu", move |req| {
        let raw = req
            .payload
            .get("path")
            .or_else(|| req.payload.get("filePath"))
            .and_then(Value::as_str)
            .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing 'path'"))?;
        let p = probe_local_path_nonblocking(raw)?;
        let extended = req
            .payload
            .get("extended")
            .or_else(|| req.payload.get("extendedVerbs"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        Ok(dispatch_shell_menu_worker(
            &reg_ctx,
            &dir_ctx,
            json!({
                "action": "context_menu",
                "path": p.display().to_string(),
                "screenX": req.payload.get("x").or_else(|| req.payload.get("screenX")),
                "screenY": req.payload.get("y").or_else(|| req.payload.get("screenY")),
                "extended": extended,
                "extendedVerbs": extended,
                "dryRunForTest": dry_run,
            }),
            true,
            dry_run,
        ))
    })?;

    // 24-29. search.{stopService, sync, toggle, toggleMaximized, trimMemory, warmup}
    let reg_stop = root.registry();
    let ns_stop = root.namespace().clone();
    let cfg_stop = root.config();
    root.register_host_fn("search.stopService", move |req| {
        let dry_run = req
            .payload
            .get("dryRunForTest")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // 1. 若服务已在线，优先发送优雅停机+刷盘指令（严守 DEMAND_START，绝不主动启动）
        let mut graceful_sent = false;
        if !dry_run {
            let pipe_client = build_read_only_search_pipe_client(&cfg_stop, &ns_stop);
            if exchange_running_service_action(
                &pipe_client,
                &json!({ "action": "shutdown", "saveSnapshot": true }),
            )
            .is_some()
            {
                graceful_sent = true;
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
        }
        let was_active = reg_stop.resident_pid(ResidentRole::SearchService).is_some();
        let stopped_resident = if was_active {
            reg_stop.stop_resident(ResidentRole::SearchService)
        } else {
            false
        };
        let scm_stopped = if ns_stop.allow_scm_service && !dry_run {
            std::process::Command::new("sc.exe")
                .args(["stop", "Tools3000_SearchService"])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        } else {
            false
        };
        Ok(json!({
            "success": true,
            "gracefulShutdownSent": graceful_sent,
            "wasRunning": was_active || graceful_sent,
            "stoppedResident": stopped_resident,
            "scmStopped": scm_stopped,
        }))
    })?;

    let br_sync = root.bridge();
    let cfg_sync = root.config();
    let ns_sync = root.namespace().clone();
    root.register_host_fn("search.sync", move |req| {
        // 若服务已在线则执行增量 USN catchup（绝不唤醒未运行的服务）
        let pipe_client = build_read_only_search_pipe_client(&cfg_sync, &ns_sync);
        let catchup = exchange_running_service_action(&pipe_client, &json!({ "action": "catchup" }));
        let resp = br_sync.dispatch_sync(RpcRequest {
            method: "search.getIndexedFoldersStatus".to_string(),
            trace_id: req.trace_id.clone(),
            payload: json!({}),
        });
        let mut data = resp.data.unwrap_or_else(|| json!({ "success": true }));
        if let Some(obj) = data.as_object_mut() {
            obj.insert("success".to_string(), json!(true));
            obj.insert("serviceCatchup".to_string(), catchup.unwrap_or(Value::Null));
        }
        Ok(data)
    })?;

    let reg_tog = root.registry();
    let br_tog = root.bridge();
    root.register_host_fn("search.toggle", move |req| {
        Ok(notify_resident(
            &reg_tog,
            &br_tog,
            ResidentRole::GpuiHost,
            "search",
            "toggle",
            req.payload.clone(),
            false,
            true,
        ))
    })?;

    let cfg_tm = root.config();
    let sync_tm = root.domain_sync();
    let comp_tm = root.compliance();
    let reg_tm = root.registry();
    let br_tm = root.bridge();
    root.register_host_fn("search.toggleMaximized", move |_req| {
        let cur = cfg_tm
            .get_value("/search/maximized")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let next = !cur;
        check_and_set_pointer(&comp_tm, &cfg_tm, &sync_tm, "search.toggleMaximized", "/search/maximized", json!(next))?;
        let ui = notify_resident(
            &reg_tm,
            &br_tm,
            ResidentRole::GpuiHost,
            "search",
            "toggleMaximized",
            json!({ "maximized": next }),
            true,
            false,
        );
        Ok(json!({ "success": true, "maximized": next, "ui": ui }))
    })?;

    let reg_st = root.registry();
    let cfg_st = root.config();
    let ns_st = root.namespace().clone();
    root.register_host_fn("search.trimMemory", move |req| {
        // 严守 DEMAND_START：仅在已运行态才发送修剪指令，绝不主动启动
        let manual = req
            .payload
            .get("manual")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let pid = reg_st.resident_pid(ResidentRole::SearchService);
        let pipe_client = build_read_only_search_pipe_client(&cfg_st, &ns_st);
        let trim_resp = exchange_running_service_action(
            &pipe_client,
            &json!({ "action": "trimMemory", "manual": manual }),
        );
        Ok(json!({
            "success": true,
            "servicePid": pid,
            "wokeService": false,
            "trimmed": trim_resp.is_some(),
            "serviceResponse": trim_resp.unwrap_or(Value::Null),
        }))
    })?;

    let reg_wu = root.registry();
    let br_wu = root.bridge();
    let cfg_wu = root.config();
    let coord_wu = root.coordinator();
    let ns_wu = root.namespace().clone();
    root.register_host_fn("search.warmup", move |req| {
        let explicit = req
            .payload
            .get("explicitUserAction")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if !explicit {
            return Ok(json!({ "success": false, "blockedByDemandStart": true }));
        }
        let enabled = cfg_wu
            .get_value("/search/enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if !enabled {
            return Ok(json!({
                "success": true,
                "allowStartService": false,
                "reason": "feature_disabled",
            }));
        }
        // 与 set_global_demand_start_hook 走同一 SCM 优先唤醒入口，杜绝绕过 SCM 降级成普通子进程目录遍历
        match reg_wu.ensure_resident(
            ResidentRole::SearchService,
            Some(Arc::clone(&br_wu)),
            Some(SearchLifecycleTrigger::ExplicitUserQuery),
            true,
            monotonic_now_ms(),
        ) {
            Ok(pid) => {
                if let Some(active_tok) = reg_wu.active_search_pipe_token()
                    && !active_tok.is_empty()
                {
                    let cur = cfg_wu
                        .get_value("/search/pipeToken")
                        .and_then(|v| v.as_str().map(str::to_string))
                        .unwrap_or_default();
                    if cur != active_tok {
                        let _ = cfg_wu.set_value("/search/pipeToken", json!(active_tok));
                        coord_wu.sync_search_pipe_token();
                    }
                }
                flush_deferred_search_policies_after_wakeup(&cfg_wu, &ns_wu);
                Ok(json!({
                    "success": true,
                    "allowStartService": true,
                    "servicePid": pid,
                    "reason": "explicit_user_query",
                }))
            }
            Err(err) => Ok(json!({
                "success": true,
                "allowStartService": false,
                "reason": "search_service_unavailable",
                "error": err,
            })),
        }
    })?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;
    use t3k_extension_sdk::RpcRequest;

    use crate::managed_registry::ResidentRole;
    use crate::settings_compat_rpc::tests::make_test_root;

    #[test]
    fn search_shell_icons_properties_and_readonly_stats_respect_demand_start() {
        let root = make_test_root("SearchShell");
        let sys_exe = r"C:\Windows\System32\notepad.exe";

        let icons_resp = root.dispatch_rpc(RpcRequest {
            method: "search.batchGetIcons".to_string(),
            trace_id: "ss-icons".to_string(),
            payload: json!({
                "items": [{ "key": "k1", "path": sys_exe, "isFolder": false }]
            }),
        });
        assert!(icons_resp.ok);
        let icons_data = icons_resp.data.unwrap();
        assert!(icons_data["icons"].is_object());
        if Path::new(sys_exe).exists() {
            let url = icons_data["icons"]["k1"].as_str().unwrap_or("");
            assert!(url.starts_with("data:image/png;base64,"));
        }

        let props_resp = root.dispatch_rpc(RpcRequest {
            method: "search.batchGetProperties".to_string(),
            trace_id: "ss-props".to_string(),
            payload: json!({
                "items": [{ "path": sys_exe, "isFolder": false }],
                "properties": ["size", "mtime"]
            }),
        });
        assert!(props_resp.ok);
        let props_data = props_resp.data.unwrap();
        assert!(props_data["values"].is_object());
        assert!(props_data["values"][sys_exe].is_object());

        let db_resp = root.dispatch_rpc(RpcRequest {
            method: "search.getDbStats".to_string(),
            trace_id: "ss-db".to_string(),
            payload: json!({}),
        });
        assert!(db_resp.ok);
        let db = db_resp.data.unwrap();
        assert_eq!(db["running"], json!(false));
        assert_eq!(db["serviceRunning"], json!(false));
        assert_eq!(db["demandStartGuarded"], json!(true));

        let gen_resp = root.dispatch_rpc(RpcRequest {
            method: "search.getIndexGeneration".to_string(),
            trace_id: "ss-gen".to_string(),
            payload: json!({}),
        });
        assert!(gen_resp.ok);
        assert_eq!(gen_resp.data.unwrap()["running"], json!(false));
        assert!(root.registry().resident_pid(ResidentRole::SearchService).is_none());

        // 验证 openFile / openFileAsAdmin dryRun 对 cmd:// 白名单与 runas 路由（绝不误发 properties）
        let cmd_ok = root.dispatch_rpc(RpcRequest {
            method: "search.openFile".to_string(),
            trace_id: "ss-cmd".to_string(),
            payload: json!({ "path": "cmd://hosts", "dryRunForTest": true }),
        });
        assert!(cmd_ok.ok);
        let cmd_data = cmd_ok.data.unwrap();
        assert_eq!(cmd_data["commandId"], json!("hosts"));
        assert_eq!(cmd_data["verb"], json!("runas"));

        let cmd_bad = root.dispatch_rpc(RpcRequest {
            method: "search.openFile".to_string(),
            trace_id: "ss-cmd-bad".to_string(),
            payload: json!({ "path": "cmd://nonexistent_evil", "dryRunForTest": true }),
        });
        assert!(!cmd_bad.ok);

        let admin_ok = root.dispatch_rpc(RpcRequest {
            method: "search.openFileAsAdmin".to_string(),
            trace_id: "ss-admin".to_string(),
            payload: json!({ "path": sys_exe, "dryRunForTest": true }),
        });
        assert!(admin_ok.ok);
        assert_eq!(admin_ok.data.unwrap()["verb"], json!("runas"));

        // trimMemory / sync 均严守 DEMAND_START（0 唤醒）
        let trim_resp = root.dispatch_rpc(RpcRequest {
            method: "search.trimMemory".to_string(),
            trace_id: "ss-trim".to_string(),
            payload: json!({}),
        });
        assert!(trim_resp.ok);
        assert_eq!(trim_resp.data.unwrap()["wokeService"], json!(false));
        assert!(root.registry().resident_pid(ResidentRole::SearchService).is_none());
    }

    #[test]
    fn icon_lru_cache_evicts_single_coldest_entry_instead_of_clearing_whole_table() {
        let mut lru = super::IconLruCache::new(16);
        for i in 0..16 {
            lru.put(format!("k{i}"), format!("v{i}"));
        }
        // 访问热键 k0 刷新其新鲜度
        assert_eq!(lru.get("k0").as_deref(), Some("v0"));
        // 插入第 17 项，仅应淘汰最冷的 k1，其余 15 项含热键 k0 全部保留（彻底消灭整表清空雪崩）
        lru.put("k16".to_string(), "v16".to_string());
        assert_eq!(lru.map.len(), 16);
        assert_eq!(lru.get("k0").as_deref(), Some("v0"));
        assert!(lru.get("k1").is_none());
        assert_eq!(lru.get("k16").as_deref(), Some("v16"));
    }

    #[test]
    fn icon_extraction_always_uses_file_attributes_and_launch_route_demotes_when_elevated() {
        // 1. 防回退守卫：P1 主进程内 SHGetFileInfoW 必须始终传递 SHGFI_USEFILEATTRIBUTES
        let src = include_str!("search_shell.rs");
        let code_only = src.split("#[cfg(test)]").next().unwrap_or(src);
        assert!(
            code_only.contains("SHGFI_ICON | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES"),
            "P1 main process must always pass SHGFI_USEFILEATTRIBUTES to SHGetFileInfoW"
        );
        assert!(
            !code_only.contains("if use_attrs { SHGFI_USEFILEATTRIBUTES } else { 0 }"),
            "conditional omission of SHGFI_USEFILEATTRIBUTES is strictly forbidden in P1"
        );

        // 2. 对真实存在文件提取小图标必须返回有效 PNG data URL（由扩展名快速提取，不加载外部 Shell 扩展）
        let sys_exe = r"C:\Windows\System32\notepad.exe";
        let url = super::extract_shell_small_icon_data_url(sys_exe, false);
        assert!(url.starts_with("data:image/png;base64,"));

        // 3. 提权模式下普通目标与 UWP 必须路由至 Medium-IL 降权通道；runas 保持提权；非提权直开
        assert_eq!(
            super::resolve_search_launch_route(Some("open"), true),
            super::SearchLaunchRoute::DemotedMediumIl
        );
        assert_eq!(
            super::resolve_search_launch_route(None, true),
            super::SearchLaunchRoute::DemotedMediumIl
        );
        assert_eq!(
            super::resolve_search_launch_route(Some("runas"), true),
            super::SearchLaunchRoute::ElevatedRunAs
        );
        assert_eq!(
            super::resolve_search_launch_route(Some("open"), false),
            super::SearchLaunchRoute::DirectOpen
        );
    }
}
