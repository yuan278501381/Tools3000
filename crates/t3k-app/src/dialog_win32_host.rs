//! 对话框 Win32 WinEvent 宿主 (`dialog_win32_host.rs`)。
//!
//! 职责：
//! 1. 在独立带消息泵线程监听 `SetWinEventHook(EVENT_OBJECT_SHOW / EVENT_OBJECT_FOCUS / EVENT_SYSTEM_FOREGROUND)`
//!    及生命周期/位置事件，零阻塞驱动 `t3k_dialog::DialogFeatureModule`；
//! 2. 识别标准 `#32770`（5 类架构）与非标准对话框（WPS / Qt / JetBrains 有界 UIA 验证），
//!    驱动 `AutoSwitchStateMachine` 三明治自动同步，并向 P3 `OverlayHost` 发送 `dialog.showRibbon` / `dialog.hideRibbon`；
//! 3. 对外提供可组合根/运行期协调器启停的 `DialogWin32HostHandle`，退出时 `PostThreadMessageW(WM_QUIT)` + 确定性 `join()`。

use std::collections::{HashMap, VecDeque};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use t3k_dialog::constants::EVENT_OBJECT_INVOKED;
use t3k_dialog::{
    AutoSwitchStateMachine, DialogArchitecture, DialogControlSnapshot, DialogFeatureModule,
    DialogHostCandidateSignals, DialogHostKind, DialogMode, FileManagerKind, ForegroundWindowRole,
    NonStandardDialogKind, ScreenRect, classify_dialog_host_candidate,
    downgrade_archive_path_to_parent_dir, should_process_dialog_win_event,
};
use t3k_logging::{t3k_debug, t3k_info, t3k_warn};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_OBJECT_DESTROY, EVENT_OBJECT_FOCUS, EVENT_OBJECT_HIDE,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_SHOW, EVENT_SYSTEM_FOREGROUND, GA_ROOT, GW_OWNER,
    GetAncestor, GetClassNameW, GetDlgCtrlID, GetForegroundWindow, GetMessageW, GetWindow,
    GetWindowLongPtrW, GetWindowRect, GetWindowTextW, GetWindowThreadProcessId, GWL_STYLE,
    IsIconic, IsWindow, IsWindowVisible, MSG, PM_NOREMOVE, PeekMessageW,
    PostThreadMessageW, TranslateMessage, WINEVENT_OUTOFCONTEXT,
    WM_APP, WM_QUIT, WS_POPUP,
};
use windows::core::{PWSTR, s, w};

/// 向 P3 `OverlayHost` 投递对话框指令的回调 (`target`, `method`, `payload`)。
pub type OverlayDialogEnvelopeSender = Arc<dyn Fn(&str, &str, Value) + Send + Sync>;

const WM_DIALOG_HOST_SYNC_HOOKS: u32 = WM_APP + 0x31;
const WM_DIALOG_HOST_REFRESH_OVERLAY: u32 = WM_APP + 0x32;
const REJECTED_NON_STD_TTL: Duration = Duration::from_millis(5_000);
const LOCATION_THROTTLE: Duration = Duration::from_millis(33);
const STARTUP_WAIT_TIMEOUT: Duration = Duration::from_millis(1_500);
const MAX_ASYNC_TASKS: usize = 32;

/// 将 `DialogMode` 映射为 P3 `ipc_dispatch.rs` 期望的字符串协议值。
#[inline]
pub const fn dialog_mode_to_overlay_str(mode: DialogMode) -> &'static str {
    match mode {
        DialogMode::SaveFile => "save",
        DialogMode::PickFolder => "folder",
        DialogMode::OpenFile | DialogMode::Unknown => "open",
    }
}

/// 构造发送至 P3 `OverlayHost` 的 `dialog.showRibbon` 全量上下文载荷（含 5 项扩展上下文）。
#[allow(clippy::too_many_arguments)]
pub fn build_show_ribbon_payload_extended(
    hwnd: usize,
    rect: ScreenRect,
    mode: DialogMode,
    position: &str,
    current_folder: &str,
    explorer_folders: &[String],
    favorite_folders: &[String],
    recent_folders: &[String],
    process_name: &str,
    app_last_folder: &str,
    fixed_workspace: &str,
    system_recent_folders: &[String],
    workspace_folders: &[String],
) -> Value {
    json!({
        "hwnd": hwnd as u64,
        "rect": {
            "x": rect.left,
            "y": rect.top,
            "width": rect.width().max(1),
            "height": rect.height().max(1),
        },
        "mode": dialog_mode_to_overlay_str(mode),
        "position": position,
        "currentFolder": current_folder,
        "explorerFolders": explorer_folders,
        "favoriteFolders": favorite_folders,
        "recentFolders": recent_folders,
        "processName": process_name,
        "appLastFolder": app_last_folder,
        "fixedWorkspace": fixed_workspace,
        "systemRecentFolders": system_recent_folders,
        "workspaceFolders": workspace_folders,
    })
}

/// 构造发送至 P3 `OverlayHost` 的 `dialog.showRibbon` 载荷（附带当前路径、资源管理器、收藏夹与最近目录）。
#[allow(clippy::too_many_arguments)]
pub fn build_show_ribbon_payload_with_folders(
    hwnd: usize,
    rect: ScreenRect,
    mode: DialogMode,
    position: &str,
    current_folder: &str,
    explorer_folders: &[String],
    favorite_folders: &[String],
    recent_folders: &[String],
) -> Value {
    build_show_ribbon_payload_extended(
        hwnd,
        rect,
        mode,
        position,
        current_folder,
        explorer_folders,
        favorite_folders,
        recent_folders,
        "",
        "",
        "",
        &[],
        &[],
    )
}

/// 构造发送至 P3 `OverlayHost` 的 `dialog.showRibbon` 载荷。
pub fn build_show_ribbon_payload(
    hwnd: usize,
    rect: ScreenRect,
    mode: DialogMode,
    position: &str,
) -> Value {
    build_show_ribbon_payload_with_folders(hwnd, rect, mode, position, "", &[], &[], &[])
}

/// 构造发送至 P3 `OverlayHost` 的 `dialog.hideRibbon` 载荷。
pub fn build_hide_ribbon_payload(hwnd: usize) -> Value {
    json!({
        "hwnd": hwnd as u64,
    })
}

#[derive(Debug, Clone)]
struct DialogHostSession {
    host_kind: DialogHostKind,
    non_standard_kind: NonStandardDialogKind,
    is_wps_office: bool,
    architecture: DialogArchitecture,
    mode: DialogMode,
    process_name: String,
    current_folder: String,
    initialized: bool,
    confirmed: bool,
    cancelled: bool,
    is_installer: bool,
}

#[derive(Debug, Clone)]
struct RejectedNonStdEntry {
    title: String,
    rejected_at: Instant,
}

struct HostState {
    sessions: HashMap<usize, DialogHostSession>,
    rejected_non_std: HashMap<usize, RejectedNonStdEntry>,
    auto_switch: AutoSwitchStateMachine,
    active_ribbon_hwnd: Option<usize>,
    last_location_emit: Option<Instant>,
}

impl Default for HostState {
    fn default() -> Self {
        Self {
            sessions: HashMap::new(),
            rejected_non_std: HashMap::new(),
            auto_switch: AutoSwitchStateMachine::new(),
            active_ribbon_hwnd: None,
            last_location_emit: None,
        }
    }
}

struct DialogHostRuntime {
    module: Arc<DialogFeatureModule>,
    overlay_sender: OverlayDialogEnvelopeSender,
    running: AtomicBool,
    dynamic_hooks_wanted: AtomicBool,
    hook_thread_id: AtomicU32,
    hook_show: AtomicUsize,
    hook_focus: AtomicUsize,
    hook_foreground: AtomicUsize,
    hook_location: AtomicUsize,
    hook_invoke: AtomicUsize,
    state: Mutex<HostState>,
    worker_queue: Mutex<VecDeque<Box<dyn FnOnce() + Send>>>,
    worker_cv: Condvar,
    startup_ready: Mutex<bool>,
    startup_cv: Condvar,
}

static ACTIVE_HOST_RUNTIME: OnceLock<Mutex<Option<Arc<DialogHostRuntime>>>> = OnceLock::new();

fn active_runtime_slot() -> &'static Mutex<Option<Arc<DialogHostRuntime>>> {
    ACTIVE_HOST_RUNTIME.get_or_init(|| Mutex::new(None))
}

/// 对话框 Win32 事件宿主生命周期句柄（由组合根/运行期协调器持有并在退场时确定性释放）。
pub struct DialogWin32HostHandle {
    runtime: Arc<DialogHostRuntime>,
    hook_thread: Mutex<Option<JoinHandle<()>>>,
    worker_thread: Mutex<Option<JoinHandle<()>>>,
}

impl DialogWin32HostHandle {
    /// 启动 Win32 `SetWinEventHook` 宿主监听循环与异步工作线程。
    pub fn start(
        module: Arc<DialogFeatureModule>,
        overlay_sender: OverlayDialogEnvelopeSender,
    ) -> Result<Self, String> {
        let runtime = Arc::new(DialogHostRuntime {
            module,
            overlay_sender,
            running: AtomicBool::new(true),
            dynamic_hooks_wanted: AtomicBool::new(false),
            hook_thread_id: AtomicU32::new(0),
            hook_show: AtomicUsize::new(0),
            hook_focus: AtomicUsize::new(0),
            hook_foreground: AtomicUsize::new(0),
            hook_location: AtomicUsize::new(0),
            hook_invoke: AtomicUsize::new(0),
            state: Mutex::new(HostState::default()),
            worker_queue: Mutex::new(VecDeque::new()),
            worker_cv: Condvar::new(),
            startup_ready: Mutex::new(false),
            startup_cv: Condvar::new(),
        });

        {
            let mut slot = active_runtime_slot()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if slot.is_some() {
                return Err("DialogWin32Host is already running".to_string());
            }
            *slot = Some(Arc::clone(&runtime));
        }

        let worker_rt = Arc::clone(&runtime);
        let worker_handle = thread::Builder::new()
            .name("t3k-dialog-nav-worker".to_string())
            .spawn(move || worker_loop(&worker_rt))
            .map_err(|e| format!("failed to spawn dialog worker thread: {e}"))?;

        let hook_rt = Arc::clone(&runtime);
        let hook_handle = match thread::Builder::new()
            .name("t3k-dialog-winevent".to_string())
            .spawn(move || hook_thread_main(&hook_rt))
        {
            Ok(h) => h,
            Err(e) => {
                runtime.running.store(false, Ordering::Release);
                runtime.worker_cv.notify_all();
                let _ = worker_handle.join();
                let mut slot = active_runtime_slot()
                    .lock()
                    .unwrap_or_else(|e2| e2.into_inner());
                *slot = None;
                return Err(format!("failed to spawn dialog WinEvent thread: {e}"));
            }
        };

        {
            let mut ready = runtime
                .startup_ready
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let deadline = Instant::now() + STARTUP_WAIT_TIMEOUT;
            while !*ready {
                let rem = deadline.saturating_duration_since(Instant::now());
                if rem.is_zero() {
                    break;
                }
                let (guard, timeout_res) = runtime
                    .startup_cv
                    .wait_timeout(ready, rem)
                    .unwrap_or_else(|e| e.into_inner());
                ready = guard;
                if timeout_res.timed_out() {
                    break;
                }
            }
        }

        if runtime.hook_show.load(Ordering::Acquire) == 0 {
            t3k_warn!("DialogWin32Host: SetWinEventHook(SHOW) 注册未就绪");
        } else {
            t3k_info!(
                "DialogWin32Host 启动完成, hook_tid={}",
                runtime.hook_thread_id.load(Ordering::Acquire)
            );
        }

        Ok(Self {
            runtime,
            hook_thread: Mutex::new(Some(hook_handle)),
            worker_thread: Mutex::new(Some(worker_handle)),
        })
    }

    pub fn is_running(&self) -> bool {
        self.runtime.running.load(Ordering::Acquire)
    }

    pub fn tracked_dialog_count(&self) -> usize {
        self.runtime
            .state
            .lock()
            .map(|s| s.sessions.len())
            .unwrap_or(0)
    }

    pub fn notify_config_changed(&self) {
        if !self.is_running() {
            return;
        }
        let cfg = self.runtime.module.memory().config_snapshot();
        if !cfg.enabled {
            sync_dynamic_hooks_wanted(&self.runtime, false);
            hide_ribbon_if_active(&self.runtime);
        } else {
            let has_sessions = self.tracked_dialog_count() > 0;
            sync_dynamic_hooks_wanted(&self.runtime, has_sessions);
            if !cfg.ribbon_enabled {
                hide_ribbon_if_active(&self.runtime);
            } else {
                self.refresh_active_overlay();
            }
        }
    }

    pub fn refresh_active_overlay(&self) {
        let tid = self.runtime.hook_thread_id.load(Ordering::Acquire);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_DIALOG_HOST_REFRESH_OVERLAY, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// 确定性停止 WinEvent 宿主并回收全部后台线程。
    pub fn stop(&self) {
        if !self.runtime.running.swap(false, Ordering::AcqRel) {
            return;
        }
        hide_ribbon_if_active(&self.runtime);
        self.runtime.dynamic_hooks_wanted.store(false, Ordering::Release);

        let tid = self.runtime.hook_thread_id.load(Ordering::Acquire);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }

        if let Ok(mut guard) = self.hook_thread.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }

        self.runtime.worker_cv.notify_all();
        if let Ok(mut guard) = self.worker_thread.lock()
            && let Some(handle) = guard.take()
        {
            let _ = handle.join();
        }

        if let Ok(mut slot) = active_runtime_slot().lock()
            && slot
                .as_ref()
                .is_some_and(|arc| Arc::ptr_eq(arc, &self.runtime))
        {
            *slot = None;
        }
        t3k_info!("DialogWin32Host 已停止并回收全部线程资源");
    }
}

impl Drop for DialogWin32HostHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn post_async_task(rt: &Arc<DialogHostRuntime>, task: impl FnOnce() + Send + 'static) {
    if !rt.running.load(Ordering::Acquire) {
        return;
    }
    let mut q = rt.worker_queue.lock().unwrap_or_else(|e| e.into_inner());
    if q.len() >= MAX_ASYNC_TASKS {
        q.pop_front();
    }
    q.push_back(Box::new(task));
    rt.worker_cv.notify_one();
}

fn worker_loop(rt: &Arc<DialogHostRuntime>) {
    while rt.running.load(Ordering::Acquire) {
        let task = {
            let mut q = rt.worker_queue.lock().unwrap_or_else(|e| e.into_inner());
            while rt.running.load(Ordering::Acquire) && q.is_empty() {
                q = rt.worker_cv.wait(q).unwrap_or_else(|e| e.into_inner());
            }
            if !rt.running.load(Ordering::Acquire) {
                break;
            }
            q.pop_front()
        };
        if let Some(job) = task {
            job();
        }
    }
}

fn hide_ribbon_if_active(rt: &Arc<DialogHostRuntime>) {
    let target = {
        let mut st = rt.state.lock().unwrap_or_else(|e| e.into_inner());
        st.active_ribbon_hwnd.take()
    };
    if let Some(hwnd) = target {
        (rt.overlay_sender)("dialog", "hideRibbon", build_hide_ribbon_payload(hwnd));
    }
}

fn query_dialog_visible_bounds(raw_hwnd: HWND) -> Option<RECT> {
    use std::sync::OnceLock;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::core::{HRESULT, PCWSTR};
    type DwmGetWindowAttributeFn =
        unsafe extern "system" fn(HWND, u32, *mut c_void, u32) -> HRESULT;
    static DWM_GET_ATTR: OnceLock<Option<DwmGetWindowAttributeFn>> = OnceLock::new();
    const DWMWA_EXTENDED_FRAME_BOUNDS_ATTR: u32 = 9;

    let mut rc = RECT::default();
    if let Some(f) = *DWM_GET_ATTR.get_or_init(|| {
        let name: Vec<u16> = "dwmapi.dll\0".encode_utf16().collect();
        let hmod = unsafe {
            LoadLibraryExW(PCWSTR(name.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        }
        .ok()?;
        let proc = unsafe { GetProcAddress(hmod, windows::core::s!("DwmGetWindowAttribute")) }?;
        Some(unsafe {
            std::mem::transmute::<unsafe extern "system" fn() -> isize, DwmGetWindowAttributeFn>(
                proc,
            )
        })
    }) {
        let hr = unsafe {
            f(
                raw_hwnd,
                DWMWA_EXTENDED_FRAME_BOUNDS_ATTR,
                (&mut rc as *mut RECT).cast(),
                std::mem::size_of::<RECT>() as u32,
            )
        };
        if hr.is_ok() && rc.right > rc.left && rc.bottom > rc.top {
            return Some(rc);
        }
    }
    if unsafe { GetWindowRect(raw_hwnd, &mut rc).is_ok() }
        && rc.right > rc.left
        && rc.bottom > rc.top
    {
        Some(rc)
    } else {
        None
    }
}

fn show_or_update_ribbon(
    rt: &Arc<DialogHostRuntime>,
    hwnd: usize,
    mode: DialogMode,
) {
    let cfg = rt.module.memory().config_snapshot();
    if !cfg.enabled || !cfg.ribbon_enabled {
        return;
    }
    let raw_hwnd = HWND(hwnd as *mut c_void);
    let Some(rc) = query_dialog_visible_bounds(raw_hwnd) else {
        return;
    };
    let screen_rc = ScreenRect::new(rc.left, rc.top, rc.right, rc.bottom);
    let (mut current_folder, process_name) = {
        let mut st = rt.state.lock().unwrap_or_else(|e| e.into_inner());
        st.active_ribbon_hwnd = Some(hwnd);
        st.last_location_emit = Some(Instant::now());
        st.sessions
            .get(&hwnd)
            .map(|ses| (ses.current_folder.clone(), ses.process_name.clone()))
            .unwrap_or_default()
    };
    if current_folder.is_empty()
        && let Some(detected) = rt.module.navigator().get_current_dialog_folder(hwnd)
        && !detected.is_empty()
    {
        current_folder = detected;
    }
    let explorer_folders = rt.module.win32_tracker().refresh_open_windows();
    let favorite_folders = rt.module.memory().get_favorites();
    let recent_folders = rt.module.memory().get_recent_paths(12);
    let app_last_folder = if process_name.is_empty() {
        String::new()
    } else {
        rt.module
            .memory()
            .get_app_path(&process_name)
            .unwrap_or_default()
    };
    let all_app_memories = rt.module.memory().get_all_app_memories();
    let proc_key = t3k_dialog::canonical_process_key(&process_name);
    let fixed_workspace = if proc_key.is_empty() {
        String::new()
    } else {
        all_app_memories
            .iter()
            .find(|item| {
                item.is_fixed
                    && !item.fixed_workspace.trim().is_empty()
                    && t3k_dialog::canonical_process_key(&item.process_name) == proc_key
            })
            .map(|item| item.fixed_workspace.clone())
            .unwrap_or_default()
    };
    let mut workspace_folders: Vec<String> = Vec::new();
    for item in &all_app_memories {
        let ws = item.fixed_workspace.trim();
        if item.is_fixed
            && !ws.is_empty()
            && !workspace_folders.iter().any(|p| p.eq_ignore_ascii_case(ws))
        {
            workspace_folders.push(ws.to_string());
        }
    }
    let system_recent_folders: Vec<String> = if cfg.include_system_recent {
        let model = rt.module.win32_tracker().collect_recent_menu_model(
            &process_name,
            &app_last_folder,
            &recent_folders,
            12,
        );
        let mut sys_out: Vec<String> = Vec::new();
        for entry in model.this_app.iter().chain(model.recent.iter()) {
            if matches!(
                entry.source,
                t3k_dialog::RecentFolderSource::AppLastVisited
                    | t3k_dialog::RecentFolderSource::SavedOrOpenedFile
                    | t3k_dialog::RecentFolderSource::RecentItems
            ) && !entry.path.trim().is_empty()
                && !sys_out.iter().any(|p| p.eq_ignore_ascii_case(&entry.path))
            {
                sys_out.push(entry.path.clone());
            }
        }
        sys_out
    } else {
        Vec::new()
    };
    let mut payload = build_show_ribbon_payload_extended(
        hwnd,
        screen_rc,
        mode,
        &cfg.ribbon_position,
        &current_folder,
        &explorer_folders,
        &favorite_folders,
        &recent_folders,
        &process_name,
        &app_last_folder,
        &fixed_workspace,
        &system_recent_folders,
        &workspace_folders,
    );
    if !cfg.inline_search_hotkey.trim().is_empty()
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert(
            "inlineSearchHotkey".to_string(),
            json!(cfg.inline_search_hotkey.trim()),
        );
    }
    (rt.overlay_sender)("dialog", "showRibbon", payload);
}

fn sync_dynamic_hooks_wanted(rt: &Arc<DialogHostRuntime>, want: bool) {
    let prev = rt.dynamic_hooks_wanted.swap(want, Ordering::AcqRel);
    if prev == want {
        return;
    }
    rt.module.tracker().set_active_monitoring(want);
    let tid = rt.hook_thread_id.load(Ordering::Acquire);
    if tid != 0 {
        unsafe {
            let _ = PostThreadMessageW(
                tid,
                WM_DIALOG_HOST_SYNC_HOOKS,
                WPARAM(usize::from(want)),
                LPARAM(0),
            );
        }
    }
}

fn apply_dynamic_hooks_on_hook_thread(rt: &Arc<DialogHostRuntime>, enable: bool) {
    if enable {
        if rt.hook_location.load(Ordering::Acquire) == 0 {
            let h = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_LOCATIONCHANGE,
                    EVENT_OBJECT_LOCATIONCHANGE,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            rt.hook_location.store(h.0 as usize, Ordering::Release);
        }
        if rt.hook_invoke.load(Ordering::Acquire) == 0 {
            let h = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_INVOKED,
                    EVENT_OBJECT_INVOKED,
                    None,
                    Some(win_event_proc),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            rt.hook_invoke.store(h.0 as usize, Ordering::Release);
        }
    } else {
        let loc = rt.hook_location.swap(0, Ordering::AcqRel);
        if loc != 0 {
            unsafe {
                let _ = UnhookWinEvent(HWINEVENTHOOK(loc as *mut c_void));
            }
        }
        let inv = rt.hook_invoke.swap(0, Ordering::AcqRel);
        if inv != 0 {
            unsafe {
                let _ = UnhookWinEvent(HWINEVENTHOOK(inv as *mut c_void));
            }
        }
    }
}

fn hook_thread_main(rt: &Arc<DialogHostRuntime>) {
    let mut msg = MSG::default();
    unsafe {
        let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
    }
    rt.hook_thread_id
        .store(unsafe { GetCurrentThreadId() }, Ordering::Release);

    if rt.running.load(Ordering::Acquire) {
        let h_show = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_DESTROY,
                EVENT_OBJECT_HIDE,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        rt.hook_show.store(h_show.0 as usize, Ordering::Release);

        let h_focus = unsafe {
            SetWinEventHook(
                EVENT_OBJECT_FOCUS,
                EVENT_OBJECT_FOCUS,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        rt.hook_focus.store(h_focus.0 as usize, Ordering::Release);

        let h_fg = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(win_event_proc),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        rt.hook_foreground.store(h_fg.0 as usize, Ordering::Release);
    }

    {
        let mut ready = rt.startup_ready.lock().unwrap_or_else(|e| e.into_inner());
        *ready = true;
    }
    rt.startup_cv.notify_all();

    while rt.running.load(Ordering::Acquire) && unsafe { GetMessageW(&mut msg, None, 0, 0).0 > 0 } {
        if msg.hwnd.0.is_null() && msg.message == WM_DIALOG_HOST_SYNC_HOOKS {
            apply_dynamic_hooks_on_hook_thread(rt, msg.wParam.0 != 0);
            continue;
        }
        if msg.hwnd.0.is_null() && msg.message == WM_DIALOG_HOST_REFRESH_OVERLAY {
            let fg = unsafe { GetForegroundWindow() };
            if !fg.0.is_null() {
                let root = root_window(fg);
                let hwnd_val = root.0 as usize;
                let mode_opt = rt
                    .state
                    .lock()
                    .ok()
                    .and_then(|s| s.sessions.get(&hwnd_val).map(|ses| ses.mode));
                if let Some(mode) = mode_opt {
                    show_or_update_ribbon(rt, hwnd_val, mode);
                }
            }
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    apply_dynamic_hooks_on_hook_thread(rt, false);
    for slot in [&rt.hook_show, &rt.hook_focus, &rt.hook_foreground] {
        let h = slot.swap(0, Ordering::AcqRel);
        if h != 0 {
            unsafe {
                let _ = UnhookWinEvent(HWINEVENTHOOK(h as *mut c_void));
            }
        }
    }
    rt.hook_thread_id.store(0, Ordering::Release);
}

unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _id_event_thread: u32,
    _event_time: u32,
) {
    let hwnd_val = hwnd.0 as usize;
    if !should_process_dialog_win_event(event, hwnd_val, id_object, id_child) {
        return;
    }
    if event == EVENT_SYSTEM_FOREGROUND {
        // 0ms 前台窗口切换唤醒手势绕行掩码刷新（无需额外 WinEvent 线程，消除切入游戏/CAD/VM 的 80ms 盲窗）
        crate::gesture_runtime::notify_global_foreground_changed();
    }
    let rt_opt = active_runtime_slot()
        .lock()
        .ok()
        .and_then(|g| g.clone());
    let Some(rt) = rt_opt else {
        return;
    };
    if !rt.running.load(Ordering::Acquire) {
        return;
    }
    if !rt.module.memory().config_snapshot().enabled {
        return;
    }

    let root = root_window(hwnd);
    let root_val = root.0 as usize;
    if root_val == 0 {
        return;
    }

    match event {
        EVENT_OBJECT_SHOW => {
            if root == hwnd {
                handle_dialog_shown(&rt, root);
            }
        }
        EVENT_OBJECT_FOCUS => {
            handle_dialog_focus(&rt, root);
        }
        EVENT_SYSTEM_FOREGROUND => {
            handle_foreground_change(&rt, root);
        }
        EVENT_OBJECT_HIDE | EVENT_OBJECT_DESTROY => {
            if root == hwnd {
                handle_dialog_closed(&rt, root_val, event == EVENT_OBJECT_HIDE);
            }
        }
        EVENT_OBJECT_LOCATIONCHANGE => {
            handle_location_change(&rt, root_val);
        }
        EVENT_OBJECT_INVOKED => {
            handle_dialog_invoked(&rt, hwnd, root_val, id_child);
        }
        _ => {}
    }
}

fn root_window(hwnd: HWND) -> HWND {
    if hwnd.0.is_null() {
        return HWND::default();
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if root.0.is_null() { hwnd } else { root }
}

fn get_class_name(hwnd: HWND) -> String {
    let mut buf = [0u16; 96];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn get_window_title(hwnd: HWND) -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(hwnd, &mut buf) };
    if len <= 0 {
        String::new()
    } else {
        String::from_utf16_lossy(&buf[..len as usize])
    }
}

fn get_process_name(hwnd: HWND) -> String {
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return String::new();
    }
    let Ok(proc_h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    let mut buf = [0u16; 520];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            proc_h,
            windows::Win32::System::Threading::PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    };
    unsafe {
        let _ = CloseHandle(proc_h);
    }
    if ok.is_err() || len == 0 {
        return String::new();
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    full.rsplit_once(['\\', '/'])
        .map_or(full.clone(), |(_, n)| n.to_string())
}

fn query_window_dpi_scale(hwnd: HWND) -> f32 {
    type GetDpiForWindowFn = unsafe extern "system" fn(HWND) -> u32;
    type MonitorFromWindowFn = unsafe extern "system" fn(HWND, u32) -> *mut c_void;
    type GetDpiForMonitorFn =
        unsafe extern "system" fn(*mut c_void, u32, *mut u32, *mut u32) -> i32;

    static DPI_FNS: OnceLock<(
        Option<GetDpiForWindowFn>,
        Option<MonitorFromWindowFn>,
        Option<GetDpiForMonitorFn>,
    )> = OnceLock::new();

    let (get_win_dpi, mon_from_win, get_mon_dpi) = *DPI_FNS.get_or_init(|| unsafe {
        let u32_mod = GetModuleHandleW(w!("user32.dll")).ok();
        let win_dpi = u32_mod
            .and_then(|m| GetProcAddress(m, s!("GetDpiForWindow")))
            .map(|p| std::mem::transmute::<unsafe extern "system" fn() -> isize, GetDpiForWindowFn>(p));
        let mon_win = u32_mod
            .and_then(|m| GetProcAddress(m, s!("MonitorFromWindow")))
            .map(|p| {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, MonitorFromWindowFn>(p)
            });
        let shcore = LoadLibraryExW(w!("shcore.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok();
        let mon_dpi = shcore
            .and_then(|m| GetProcAddress(m, s!("GetDpiForMonitor")))
            .map(|p| {
                std::mem::transmute::<unsafe extern "system" fn() -> isize, GetDpiForMonitorFn>(p)
            });
        (win_dpi, mon_win, mon_dpi)
    });

    let win_s = get_win_dpi
        .map(|f| unsafe { f(hwnd) })
        .filter(|&d| d >= 48)
        .map_or(1.0, |d| d as f32 / 96.0);

    let mon_s = if let (Some(mf), Some(gd)) = (mon_from_win, get_mon_dpi) {
        const MONITOR_DEFAULTTONEAREST_FLAG: u32 = 2;
        const MDT_EFFECTIVE_DPI_FLAG: u32 = 0;
        let mon = unsafe { mf(hwnd, MONITOR_DEFAULTTONEAREST_FLAG) };
        if !mon.is_null() {
            let mut mx = 96u32;
            let mut my = 96u32;
            if unsafe { gd(mon, MDT_EFFECTIVE_DPI_FLAG, &mut mx, &mut my) } == 0 && mx >= 48 {
                mx as f32 / 96.0
            } else {
                1.0
            }
        } else {
            1.0
        }
    } else {
        1.0
    };

    t3k_dialog::compute_effective_dialog_dpi_scale(win_s, mon_s)
}

fn probe_dialog_candidate(hwnd: HWND) -> Option<(DialogHostKind, NonStandardDialogKind, bool, DialogMode, String)> {
    if hwnd.0.is_null() || !unsafe { IsWindow(Some(hwnd)).as_bool() } {
        return None;
    }
    let cls = get_class_name(hwnd);
    if cls.is_empty() {
        return None;
    }
    if cls == "#32770" {
        return Some((
            DialogHostKind::StandardWin32,
            NonStandardDialogKind::None,
            false,
            DialogMode::Unknown,
            String::new(),
        ));
    }
    if !t3k_dialog::is_potential_non_standard_dialog_class_fast(&cls) {
        return None;
    }
    if !unsafe { IsWindowVisible(hwnd).as_bool() } || unsafe { IsIconic(hwnd).as_bool() } {
        return None;
    }
    let mut rc = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rc).is_err() } {
        return None;
    }
    let proc_name = get_process_name(hwnd);
    let title = get_window_title(hwnd);
    let style = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    let owner = unsafe { GetWindow(hwnd, GW_OWNER) }.ok().is_some_and(|h| !h.0.is_null());
    let sig = DialogHostCandidateSignals {
        class_name: cls,
        process_name: proc_name.clone(),
        window_title: title.clone(),
        is_visible: true,
        is_minimized: false,
        has_owner_or_popup_style: owner || (style & WS_POPUP.0) != 0,
        width_px: rc.right - rc.left,
        height_px: rc.bottom - rc.top,
        dpi_scale: query_window_dpi_scale(hwnd),
    };
    let desc = classify_dialog_host_candidate(&sig);
    if desc.host_kind == DialogHostKind::None {
        None
    } else {
        Some((
            desc.host_kind,
            desc.non_standard_kind,
            desc.is_wps_office,
            desc.inferred_mode,
            proc_name,
        ))
    }
}

fn handle_dialog_shown(rt: &Arc<DialogHostRuntime>, hwnd: HWND) {
    let hwnd_val = hwnd.0 as usize;
    let Some((host_kind, ns_kind, is_wps, title_mode, proc_hint)) = probe_dialog_candidate(hwnd)
    else {
        return;
    };
    if !proc_hint.is_empty() && rt.module.memory().is_process_blacklisted(&proc_hint) {
        return;
    }

    let added = {
        let mut st = rt.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.sessions.contains_key(&hwnd_val) {
            false
        } else {
            if host_kind == DialogHostKind::NonStandardOverlay
                && let Some(rej) = st.rejected_non_std.get(&hwnd_val)
                && rej.rejected_at.elapsed() <= REJECTED_NON_STD_TTL
                && rej.title == get_window_title(hwnd)
            {
                return;
            }
            st.sessions.insert(
                hwnd_val,
                DialogHostSession {
                    host_kind,
                    non_standard_kind: ns_kind,
                    is_wps_office: is_wps,
                    architecture: DialogArchitecture::Unknown,
                    mode: title_mode,
                    process_name: proc_hint.clone(),
                    current_folder: String::new(),
                    initialized: false,
                    confirmed: false,
                    cancelled: false,
                    is_installer: false,
                },
            );
            true
        }
    };
    if !added {
        return;
    }
    sync_dynamic_hooks_wanted(rt, true);

    let rt_bg = Arc::clone(rt);
    post_async_task(rt, move || {
        thread::sleep(Duration::from_millis(45));
        let h = HWND(hwnd_val as *mut c_void);
        if !rt_bg.running.load(Ordering::Acquire) || !unsafe { IsWindow(Some(h)).as_bool() } {
            remove_session_and_sync(&rt_bg, hwnd_val);
            return;
        }
        if host_kind == DialogHostKind::StandardWin32 {
            let Some(snap) = rt_bg.module.navigator().inspect_window(hwnd_val) else {
                remove_session_and_sync(&rt_bg, hwnd_val);
                return;
            };
            if snap.is_progress_or_transfer
                || snap.is_property_sheet
                || snap.architecture == DialogArchitecture::Unknown
                || snap.is_installer_or_wizard
                || rt_bg
                    .module
                    .memory()
                    .is_process_blacklisted(&snap.process_name)
            {
                remove_session_and_sync(&rt_bg, hwnd_val);
                return;
            }
            let cur_folder = rt_bg
                .module
                .navigator()
                .get_current_dialog_folder(hwnd_val)
                .unwrap_or_default();
            {
                let mut st = rt_bg.state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(ses) = st.sessions.get_mut(&hwnd_val) {
                    ses.architecture = snap.architecture;
                    ses.mode = snap.mode;
                    ses.process_name = snap.process_name.clone();
                    ses.current_folder = cur_folder;
                    ses.is_installer = snap.is_installer_or_wizard;
                    ses.initialized = true;
                }
            }
            show_or_update_ribbon(&rt_bg, hwnd_val, snap.mode);
            t3k_debug!(
                "DialogWin32Host 已追踪标准对话框: hwnd=0x{:X}, arch={:?}, mode={:?}",
                hwnd_val,
                snap.architecture,
                snap.mode
            );
        } else {
            let Some(insp) = rt_bg
                .module
                .navigator()
                .inspect_non_standard_window(hwnd_val, ns_kind, is_wps)
            else {
                reject_non_standard_session(&rt_bg, hwnd_val, get_window_title(h));
                return;
            };
            if !insp.verified {
                reject_non_standard_session(&rt_bg, hwnd_val, get_window_title(h));
                return;
            }
            let final_mode = if title_mode != DialogMode::Unknown {
                title_mode
            } else {
                insp.detected_mode
            };
            {
                let mut st = rt_bg.state.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(ses) = st.sessions.get_mut(&hwnd_val) {
                    ses.mode = final_mode;
                    ses.current_folder = insp.current_folder.clone();
                    ses.initialized = true;
                }
            }
            show_or_update_ribbon(&rt_bg, hwnd_val, final_mode);
        }
    });
}

fn remove_session_and_sync(rt: &Arc<DialogHostRuntime>, hwnd_val: usize) {
    let empty = {
        let mut st = rt.state.lock().unwrap_or_else(|e| e.into_inner());
        st.sessions.remove(&hwnd_val);
        st.auto_switch.on_dialog_closed(hwnd_val);
        st.sessions.is_empty()
    };
    if empty {
        sync_dynamic_hooks_wanted(rt, false);
    }
}

fn reject_non_standard_session(rt: &Arc<DialogHostRuntime>, hwnd_val: usize, title: String) {
    let empty = {
        let mut st = rt.state.lock().unwrap_or_else(|e| e.into_inner());
        st.sessions.remove(&hwnd_val);
        if st.rejected_non_std.len() >= 64 {
            st.rejected_non_std.clear();
        }
        st.rejected_non_std.insert(
            hwnd_val,
            RejectedNonStdEntry {
                title,
                rejected_at: Instant::now(),
            },
        );
        st.sessions.is_empty()
    };
    if empty {
        sync_dynamic_hooks_wanted(rt, false);
    }
}

fn handle_dialog_focus(rt: &Arc<DialogHostRuntime>, root: HWND) {
    let root_val = root.0 as usize;
    let existing = {
        let st = rt.state.lock().unwrap_or_else(|e| e.into_inner());
        st.sessions
            .get(&root_val)
            .filter(|s| s.initialized)
            .map(|s| s.mode)
    };
    if let Some(mode) = existing {
        show_or_update_ribbon(rt, root_val, mode);
    } else {
        handle_dialog_shown(rt, root);
    }
}

fn handle_foreground_change(rt: &Arc<DialogHostRuntime>, root: HWND) {
    let root_val = root.0 as usize;
    let cls = get_class_name(root);
    // 若切至 P3 丝带自身窗口，保持当前附着态与 Auto-Switch 状态机不变
    if cls == "Tools3000_DialogRibbonOverlay" {
        return;
    }

    let fm_kind = t3k_dialog::Win32ExplorerTracker::detect_file_manager_kind(root_val);
    let is_fm = fm_kind != FileManagerKind::None;
    if is_fm {
        rt.module
            .win32_tracker()
            .notify_file_manager_activated(root_val);
    }

    let mut is_tracked = false;
    let mut tracked_mode = None;
    let decision = {
        let mut st = rt.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ses) = st.sessions.get(&root_val) {
            if ses.host_kind == DialogHostKind::StandardWin32 || ses.initialized {
                is_tracked = true;
            }
            if ses.initialized {
                tracked_mode = Some(ses.mode);
            }
        }
        let role = if is_tracked {
            ForegroundWindowRole::TrackedDialog
        } else if is_fm {
            ForegroundWindowRole::SupportedFileManager
        } else {
            ForegroundWindowRole::Other
        };
        let is_owner = if !is_tracked && st.auto_switch.is_ready_to_sync() {
            let active_dlg = st.auto_switch.active_dialog();
            let owner = unsafe { GetWindow(HWND(active_dlg as *mut c_void), GW_OWNER) }
                .ok()
                .map(|h| root_window(h).0 as usize)
                .unwrap_or(0);
            owner != 0 && owner == root_val
        } else {
            false
        };
        let now_ms = t3k_system::safe_path::default_monotonic_clock_ms();
        st.auto_switch
            .on_foreground_changed(root_val, role, now_ms, is_owner)
    };

    if !is_tracked {
        handle_dialog_shown(rt, root);
        hide_ribbon_if_active(rt);
    } else if let Some(mode) = tracked_mode {
        show_or_update_ribbon(rt, root_val, mode);
    }

    if decision.should_sync && rt.module.memory().config_snapshot().auto_switch {
        let rt_bg = Arc::clone(rt);
        let dlg_hwnd = decision.target_dialog;
        let fm_hwnd = decision.source_file_manager;
        post_async_task(rt, move || {
            trigger_auto_switch_sync(&rt_bg, dlg_hwnd, fm_hwnd);
        });
    }
}

fn trigger_auto_switch_sync(rt: &Arc<DialogHostRuntime>, dlg_hwnd: usize, fm_hwnd: usize) {
    let h = HWND(dlg_hwnd as *mut c_void);
    if !rt.running.load(Ordering::Acquire) || !unsafe { IsWindow(Some(h)).as_bool() } {
        return;
    }
    if fm_hwnd != 0 {
        rt.module
            .win32_tracker()
            .notify_file_manager_activated(fm_hwnd);
    }
    let Some(mut target_dir) = rt.module.win32_tracker().get_active_explorer_path_fresh(260)
    else {
        return;
    };
    target_dir = downgrade_archive_path_to_parent_dir(&target_dir);
    if target_dir.is_empty() {
        return;
    }

    let ses_opt = rt
        .state
        .lock()
        .ok()
        .and_then(|s| s.sessions.get(&dlg_hwnd).cloned());
    let Some(ses) = ses_opt else {
        return;
    };
    if !ses.initialized || ses.is_installer {
        return;
    }
    if !ses.current_folder.is_empty() && ses.current_folder.eq_ignore_ascii_case(&target_dir) {
        return;
    }

    let nav_res = if ses.non_standard_kind != NonStandardDialogKind::None {
        if let Some(insp) = rt.module.navigator().inspect_non_standard_window(
            dlg_hwnd,
            ses.non_standard_kind,
            ses.is_wps_office,
        ) {
            rt.module
                .navigator()
                .navigate_non_standard(dlg_hwnd, &insp, &target_dir)
        } else {
            return;
        }
    } else {
        let snap = rt
            .module
            .navigator()
            .inspect_window(dlg_hwnd)
            .unwrap_or(DialogControlSnapshot {
                dialog_hwnd: dlg_hwnd,
                architecture: ses.architecture,
                mode: ses.mode,
                ..DialogControlSnapshot::default()
            });
        rt.module.navigator().navigate_standard(&snap, &target_dir)
    };

    if nav_res.is_ok() {
        if let Ok(mut st) = rt.state.lock()
            && let Some(s) = st.sessions.get_mut(&dlg_hwnd)
        {
            s.current_folder = target_dir.clone();
        }
        t3k_info!("DialogWin32Host Auto-Switch 同步目录成功: {target_dir}");
    }
}

fn handle_location_change(rt: &Arc<DialogHostRuntime>, root_val: usize) {
    let info = {
        let st = rt.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.active_ribbon_hwnd != Some(root_val) {
            return;
        }
        if st
            .last_location_emit
            .is_some_and(|t| t.elapsed() < LOCATION_THROTTLE)
        {
            return;
        }
        st.sessions
            .get(&root_val)
            .filter(|s| s.initialized)
            .map(|s| s.mode)
    };
    if let Some(mode) = info {
        show_or_update_ribbon(rt, root_val, mode);
    }
}

fn handle_dialog_invoked(rt: &Arc<DialogHostRuntime>, hwnd: HWND, root_val: usize, id_child: i32) {
    let ctrl_id = if hwnd.0 as usize == root_val {
        id_child
    } else {
        unsafe { GetDlgCtrlID(hwnd) }
    };
    if let Ok(mut st) = rt.state.lock()
        && let Some(ses) = st.sessions.get_mut(&root_val)
    {
        if ctrl_id == 1 {
            ses.confirmed = true;
            ses.cancelled = false;
        } else if ctrl_id == 2 {
            ses.cancelled = true;
            ses.confirmed = false;
        }
    }
}

fn handle_dialog_closed(rt: &Arc<DialogHostRuntime>, hwnd_val: usize, readable: bool) {
    let ses_opt = {
        let mut st = rt.state.lock().unwrap_or_else(|e| e.into_inner());
        st.rejected_non_std.remove(&hwnd_val);
        st.auto_switch.on_dialog_closed(hwnd_val);
        st.sessions.remove(&hwnd_val)
    };
    if let Some(ses) = ses_opt {
        if rt
            .state
            .lock()
            .map(|s| s.sessions.is_empty())
            .unwrap_or(true)
        {
            sync_dynamic_hooks_wanted(rt, false);
        }
        if rt
            .state
            .lock()
            .ok()
            .and_then(|s| s.active_ribbon_hwnd)
            == Some(hwnd_val)
        {
            hide_ribbon_if_active(rt);
        }

        if ses.initialized && !ses.is_installer && !ses.cancelled && ses.confirmed {
            let folder = if readable && unsafe { IsWindow(Some(HWND(hwnd_val as *mut c_void))).as_bool() }
            {
                rt.module
                    .navigator()
                    .get_current_dialog_folder(hwnd_val)
                    .unwrap_or(ses.current_folder)
            } else {
                ses.current_folder
            };
            if !folder.is_empty() && !ses.process_name.is_empty() {
                rt.module.memory().record_app_path(&ses.process_name, &folder);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn ribbon_payload_builders_match_overlay_host_ipc_contract() {
        let rect = ScreenRect::new(100, 120, 900, 620);
        let show = build_show_ribbon_payload(0x1234, rect, DialogMode::SaveFile, "top-right");
        assert_eq!(show["hwnd"], json!(0x1234));
        assert_eq!(show["mode"], json!("save"));
        assert_eq!(show["position"], json!("top-right"));
        assert_eq!(show["rect"]["x"], json!(100));
        assert_eq!(show["rect"]["y"], json!(120));
        assert_eq!(show["rect"]["width"], json!(800));
        assert_eq!(show["rect"]["height"], json!(500));

        let show_rich = build_show_ribbon_payload_with_folders(
            0x1234,
            rect,
            DialogMode::OpenFile,
            "bottom-left",
            r"C:\Work",
            &[r"D:\Docs".to_string()],
            &[r"E:\Fav".to_string()],
            &[r"C:\Recent".to_string()],
        );
        assert_eq!(show_rich["currentFolder"], json!(r"C:\Work"));
        assert_eq!(show_rich["explorerFolders"], json!([r"D:\Docs"]));
        assert_eq!(show_rich["favoriteFolders"], json!([r"E:\Fav"]));
        assert_eq!(show_rich["recentFolders"], json!([r"C:\Recent"]));

        let hide = build_hide_ribbon_payload(0x1234);
        assert_eq!(hide["hwnd"], json!(0x1234));
        assert_eq!(dialog_mode_to_overlay_str(DialogMode::PickFolder), "folder");
        assert_eq!(dialog_mode_to_overlay_str(DialogMode::OpenFile), "open");
    }

    #[test]
    fn dialog_win32_host_starts_and_stops_cleanly_with_dedicated_hook_pump() {
        let module = Arc::new(DialogFeatureModule::new());
        let sent_count = Arc::new(AtomicUsize::new(0));
        let sent_clone = Arc::clone(&sent_count);
        let sender: OverlayDialogEnvelopeSender = Arc::new(move |_t, _m, _p| {
            sent_clone.fetch_add(1, Ordering::AcqRel);
        });

        let host = DialogWin32HostHandle::start(Arc::clone(&module), sender)
            .expect("DialogWin32HostHandle::start should succeed");
        assert!(host.is_running());
        assert_eq!(host.tracked_dialog_count(), 0);
        host.notify_config_changed();
        host.stop();
        assert!(!host.is_running());
    }
}
