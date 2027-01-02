//! P1 输入热路径增强子模块 (`runtime_inbound/input_bridges.rs`)：
//! 1. `MouseRemapTimerDriver` — 独立条件变量后台定时器线程驱动 `MouseRemapperController::on_tick`；
//! 2. `RawInputMouseTracker` — `RIDEV_INPUTSINK` 实时追踪鼠标 `VID/PID` 设备路径与名称；
//! 3. `target_is_own_process_at_point` — `WindowFromPoint` 判定命中 Tools3000 自身进程；
//! 4. `#522` `DeferredClipboardHandshake` Win32 延迟渲染隐藏窗、全格式快照（32MB 上限）、
//!    3 项官方隐私标记 + Nonce、修饰键释放等待、慢脚本前景窗漂移守卫与终端智能粘贴；
//! 5. `record_text_expander_rule_hit_async` & `is_text_expander_reset_vk`；
//! 6. P3 `translate.{orbRectChanged,openSettings,replaceInPlace,getConfig,zhConvert,speak,lookup}` /
//!    `ocr.{recognizeVlm,recognizeImageFile,recognizeRegion}` / `settings.openPage` 上行补齐。

use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, RwLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{Value, json};
use t3k_actions::BuiltinCommandBus;
use t3k_clipboard::{ClipboardManager, ScopedClipboardSession};
use t3k_extension_sdk::RpcRequest;
use t3k_hooks::constants::{
    APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN, TAG_INTERNAL_MOUSE,
    TAG_INTERNAL_TEXT_EXPANDER, TAG_REMAPPER_OUTPUT, VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN,
    VK_END, VK_ESCAPE, VK_HOME, VK_INSERT, VK_LEFT, VK_LWIN, VK_MENU, VK_NEXT, VK_PRIOR,
    VK_RETURN, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_TAB, VK_UP,
};
use t3k_hooks::{KeyboardHookEvent, MouseHookEvent};
use t3k_ipc::{HostEnvelope, MessageBridge, OutboundPriority};
use t3k_logging::t3k_warn;
use t3k_remapper::{MouseRemapContext, MouseRemapperController, parse_device_info_from_path};
use t3k_text_expander::{
    ClipboardFormatBlob, ClipboardSnapshot, ContentMode, ExpandedOutput, HandshakeRestoreAction,
    TextExpanderManager, TextExpanderMatcher, Win32PrivateClipboardFormats,
    apply_delimiter_retention, compute_effective_erase_count, compute_post_backspace_delay_ms,
    evaluate_rule_expansion, is_fast_direct_unicode_candidate, is_safe_restorable_clipboard_format,
    template_uses_clipboard,
};
use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThreadId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClassNameW,
    GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, HWND_MESSAGE, KillTimer, MSG,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, RegisterClassExW, SetTimer, TranslateMessage,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_QUIT, WM_TIMER, WNDCLASSEXW, WindowFromPoint,
};
use windows::core::{PCWSTR, PWSTR};

use crate::input_exec;
use crate::managed_registry::ResidentRole;
use crate::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};

const CF_UNICODETEXT_ID: u32 = 13;
const MAX_CLIPBOARD_SNAPSHOT_BYTES: usize = 32 * 1024 * 1024;
const SLOW_EXPANSION_DRIFT_GUARD_MS: u64 = 150;
const MODIFIER_RELEASE_MAX_WAIT_MS: u64 = 250;

/// 进程级 P1 输入热路径扩展状态（不改动 `P1RuntimeCoordinator` 结构体布局，保 100% 单测结构兼容）。
pub(crate) struct CoordinatorAuxRuntime {
    pub(crate) fullscreen_suspended: AtomicBool,
    pub(crate) mouse_remap_timer: Mutex<Option<Arc<MouseRemapTimerDriver>>>,
    pub(crate) raw_input_mouse: Arc<RawInputMouseTracker>,
    pub(crate) te_last_fg_hwnd: AtomicUsize,
    pub(crate) te_last_key_tick_ms: AtomicU64,
    pub(crate) spotlight_shake_enabled: AtomicBool,
    pub(crate) spotlight_trail_enabled: AtomicBool,
    pub(crate) spotlight_ripple_enabled: AtomicBool,
    pub(crate) spotlight_wake_last_ms: AtomicU64,
    pub(crate) spotlight_wake_inflight: AtomicBool,
    pub(crate) mouse_shake_detector: Mutex<t3k_hooks::MouseShakeDetector>,
    pub(crate) spotlight_shake_cfg: Mutex<t3k_hooks::MouseShakeConfig>,
    pub(crate) remote_runtimes: Mutex<HashMap<usize, Arc<Mutex<RemoteMasterRuntimeState>>>>,
    pub(crate) hotkey_pauses: Mutex<HashMap<usize, Arc<t3k_hooks::HotkeyPauseAggregator>>>,
}

impl CoordinatorAuxRuntime {
    fn new() -> Self {
        Self {
            fullscreen_suspended: AtomicBool::new(false),
            mouse_remap_timer: Mutex::new(None),
            raw_input_mouse: Arc::new(RawInputMouseTracker::new()),
            te_last_fg_hwnd: AtomicUsize::new(0),
            te_last_key_tick_ms: AtomicU64::new(0),
            spotlight_shake_enabled: AtomicBool::new(false),
            spotlight_trail_enabled: AtomicBool::new(false),
            spotlight_ripple_enabled: AtomicBool::new(false),
            spotlight_wake_last_ms: AtomicU64::new(0),
            spotlight_wake_inflight: AtomicBool::new(false),
            mouse_shake_detector: Mutex::new(t3k_hooks::MouseShakeDetector::new()),
            spotlight_shake_cfg: Mutex::new(t3k_hooks::MouseShakeConfig::default()),
            remote_runtimes: Mutex::new(HashMap::new()),
            hotkey_pauses: Mutex::new(HashMap::new()),
        }
    }

    /// 从 `ConfigStore` 同步 `/spotlight/{triggerShakeMouse,mouseTrailEnabled,clickRippleEnabled}` 与摇晃阈值。
    pub(crate) fn sync_spotlight_mouse_flags(&self, cfg: &t3k_config::ConfigStore) {
        let plugin_en = cfg
            .get_value("/plugins/spotlight/enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let sp_en = cfg
            .get_value("/spotlight/enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let active = plugin_en && sp_en;
        let shake = active
            && cfg
                .get_value("/spotlight/triggerShakeMouse")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        let trail = active
            && cfg
                .get_value("/spotlight/mouseTrailEnabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        let ripple = active
            && cfg
                .get_value("/spotlight/clickRippleEnabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
        self.spotlight_shake_enabled.store(shake, Ordering::Release);
        self.spotlight_trail_enabled.store(trail, Ordering::Release);
        self.spotlight_ripple_enabled.store(ripple, Ordering::Release);

        if let Ok(mut sc) = self.spotlight_shake_cfg.lock() {
            if let Some(rev) = cfg
                .get_value("/spotlight/shakeThreshold")
                .or_else(|| cfg.get_value("/spotlight/shakeReversalThreshold"))
                .and_then(|v| v.as_i64())
            {
                sc.reversal_threshold = (rev as i32).clamp(2, 16);
            }
            if let Some(dist) = cfg
                .get_value("/spotlight/shakeMinDistance")
                .or_else(|| cfg.get_value("/spotlight/shakeMinDistanceDip"))
                .and_then(|v| v.as_i64())
            {
                sc.min_distance_dip = (dist as i32).clamp(40, 1200);
            }
        }
    }

    #[inline]
    pub(crate) fn needs_overlay_for_spotlight_mouse_features(&self) -> bool {
        self.spotlight_shake_enabled.load(Ordering::Acquire)
            || self.spotlight_trail_enabled.load(Ordering::Acquire)
            || self.spotlight_ripple_enabled.load(Ordering::Acquire)
    }

    /// 无锁 CAS 节流冷唤醒 P3 `OverlayHost`，用于鼠标拖尾/点击波纹冷态自动拉起。
    pub(crate) fn maybe_cold_wake_overlay_for_spotlight(&self, coord: &Arc<P1RuntimeCoordinator>) {
        if coord.is_probe_mode()
            || coord.is_shutting_down_atomic()
            || coord.is_overlay_host_running_atomic()
        {
            return;
        }
        let now = monotonic_ms();
        let last = self.spotlight_wake_last_ms.load(Ordering::Relaxed);
        if last != 0 && now.saturating_sub(last) < 3_000 {
            return;
        }
        if self
            .spotlight_wake_inflight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        self.spotlight_wake_last_ms.store(now, Ordering::Release);
        let reg = Arc::clone(coord.registry());
        let br = Arc::clone(coord.bridge());
        let _ = thread::Builder::new()
            .name("t3k-spotlight-wake".to_string())
            .spawn(move || {
                let _ = reg.ensure_resident(ResidentRole::OverlayHost, Some(br), None, true, now);
                aux_runtime()
                    .spotlight_wake_inflight
                    .store(false, Ordering::Release);
            });
    }

    /// `WH_MOUSE_LL` `WM_MOUSEMOVE` 热路径驱动 `MouseShakeDetector` + 拖尾冷唤醒（0 阻塞）。
    pub(crate) fn on_mouse_move_for_spotlight(
        &self,
        coord: &Arc<P1RuntimeCoordinator>,
        x: i32,
        y: i32,
        timestamp_ms: u32,
    ) {
        if self.spotlight_trail_enabled.load(Ordering::Relaxed)
            && !coord.is_overlay_host_running_atomic()
        {
            self.maybe_cold_wake_overlay_for_spotlight(coord);
        }
        if !self.spotlight_shake_enabled.load(Ordering::Relaxed) {
            return;
        }
        let btn_down = unsafe {
            ((GetAsyncKeyState(0x01) as u16)
                | (GetAsyncKeyState(0x02) as u16)
                | (GetAsyncKeyState(0x04) as u16))
                & 0x8000
                != 0
        };
        let cfg = self
            .spotlight_shake_cfg
            .try_lock()
            .map(|g| *g)
            .unwrap_or_default();
        let triggered = self
            .mouse_shake_detector
            .try_lock()
            .map(|mut det| det.feed(x, y, i64::from(timestamp_ms), 1.0, btn_down, &cfg))
            .unwrap_or(false);
        if triggered {
            let reg = Arc::clone(coord.registry());
            let br = Arc::clone(coord.bridge());
            let sp_cfg = coord.config_store().get_value("/spotlight");
            let now = monotonic_ms();
            let _ = thread::Builder::new()
                .name("t3k-shake-spotlight".to_string())
                .spawn(move || {
                    if reg
                        .ensure_resident(ResidentRole::OverlayHost, Some(br), None, true, now)
                        .is_ok()
                    {
                        if let Some(cfg_val) = sp_cfg {
                            let _ = reg.send_resident_envelope(
                                ResidentRole::OverlayHost,
                                &HostEnvelope::cmd("spotlight", "updateSettings", cfg_val),
                                OutboundPriority::ControlHigh,
                            );
                        }
                        let _ = reg.send_resident_envelope(
                            ResidentRole::OverlayHost,
                            &HostEnvelope::cmd(
                                "spotlight",
                                "show",
                                json!({ "x": x, "y": y, "source": "mouseShake" }),
                            ),
                            OutboundPriority::ControlHigh,
                        );
                    }
                });
        }
    }

    /// `WH_MOUSE_LL` 离散点击事件触发点击波纹冷唤醒（0 阻塞）。
    pub(crate) fn on_mouse_click_for_spotlight(&self, coord: &Arc<P1RuntimeCoordinator>) {
        if self.spotlight_ripple_enabled.load(Ordering::Relaxed)
            && !coord.is_overlay_host_running_atomic()
        {
            self.maybe_cold_wake_overlay_for_spotlight(coord);
        }
    }
}

pub(crate) fn aux_runtime() -> &'static CoordinatorAuxRuntime {
    static AUX: OnceLock<CoordinatorAuxRuntime> = OnceLock::new();
    AUX.get_or_init(CoordinatorAuxRuntime::new)
}

// ── 1. MouseRemapper 后台定时器线程 ───────────────────────────────────────────

struct MouseTimerState {
    stopped: bool,
    next_deadline_ms: u64,
}

/// 驱动 `MouseRemapperController::on_tick(now_ms)` 的零轮询条件变量后台定时器线程。
pub(crate) struct MouseRemapTimerDriver {
    state: Arc<(Mutex<MouseTimerState>, Condvar)>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl MouseRemapTimerDriver {
    pub(crate) fn start(
        remapper: Arc<MouseRemapperController>,
        bus: Arc<BuiltinCommandBus>,
        bridge: Arc<MessageBridge>,
    ) -> Arc<Self> {
        let state = Arc::new((
            Mutex::new(MouseTimerState {
                stopped: false,
                next_deadline_ms: 0,
            }),
            Condvar::new(),
        ));
        let st_bg = Arc::clone(&state);
        let worker = thread::Builder::new()
            .name("t3k-mouse-remap-timer".to_string())
            .spawn(move || {
                let (lock, cv) = &*st_bg;
                loop {
                    let deadline = {
                        let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
                        loop {
                            if g.stopped {
                                return;
                            }
                            if g.next_deadline_ms == 0 {
                                g = cv.wait(g).unwrap_or_else(|p| p.into_inner());
                                continue;
                            }
                            let now = monotonic_ms();
                            if now >= g.next_deadline_ms {
                                let d = g.next_deadline_ms;
                                g.next_deadline_ms = 0;
                                break d;
                            }
                            let wait_ms = g.next_deadline_ms.saturating_sub(now).min(1000);
                            let (next_g, _) = cv
                                .wait_timeout(g, Duration::from_millis(wait_ms))
                                .unwrap_or_else(|p| p.into_inner());
                            g = next_g;
                        }
                    };
                    let _ = deadline;
                    let decisions = remapper.on_tick(monotonic_ms());
                    let mut earliest_next = 0u64;
                    for dec in decisions {
                        if dec.schedule_timer
                            && dec.next_timer_deadline_ms > 0
                            && (earliest_next == 0 || dec.next_timer_deadline_ms < earliest_next)
                        {
                            earliest_next = dec.next_timer_deadline_ms;
                        }
                        input_exec::execute_mouse_remap_decision(dec, &bus, &bridge);
                    }
                    if earliest_next > 0 {
                        let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
                        if !g.stopped
                            && (g.next_deadline_ms == 0 || earliest_next < g.next_deadline_ms)
                        {
                            g.next_deadline_ms = earliest_next;
                        }
                    }
                }
            })
            .ok();
        Arc::new(Self {
            state,
            worker: Mutex::new(worker),
        })
    }

    pub(crate) fn arm_deadline(&self, deadline_ms: u64) {
        if deadline_ms == 0 {
            return;
        }
        let (lock, cv) = &*self.state;
        if let Ok(mut g) = lock.lock()
            && !g.stopped
            && (g.next_deadline_ms == 0 || deadline_ms < g.next_deadline_ms)
        {
            g.next_deadline_ms = deadline_ms;
            cv.notify_one();
        }
    }

    pub(crate) fn stop(&self) {
        let (lock, cv) = &*self.state;
        if let Ok(mut g) = lock.lock() {
            g.stopped = true;
            g.next_deadline_ms = 0;
            cv.notify_all();
        }
        if let Ok(mut w) = self.worker.lock()
            && let Some(h) = w.take()
            && h.thread().id() != thread::current().id()
        {
            let _ = h.join();
        }
    }
}

// ── 2. Raw Input (RIDEV_INPUTSINK) 实时鼠标设备 VID/PID 追踪器 ────────────────

/// 零阻塞实时鼠标设备追踪器（注册在主宿主隐藏消息窗，接收 `WM_INPUT`）。
pub(crate) struct RawInputMouseTracker {
    cache: Mutex<HashMap<usize, (String, String)>>,
    active: RwLock<(String, String)>,
}

impl RawInputMouseTracker {
    pub(crate) fn new() -> Self {
        Self {
            cache: Mutex::new(HashMap::new()),
            active: RwLock::new((String::new(), String::new())),
        }
    }

    /// 为宿主隐藏消息窗注册 `RIDEV_INPUTSINK` 鼠标 Raw Input（全局后台接收，不抢焦点）。
    pub(crate) fn register_for_window(&self, hwnd: HWND) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        #[cfg(windows)]
        {
            #[repr(C)]
            struct RawInputDeviceRaw {
                us_usage_page: u16,
                us_usage: u16,
                dw_flags: u32,
                hwnd_target: *mut c_void,
            }
            #[link(name = "user32")]
            unsafe extern "system" {
                fn RegisterRawInputDevices(
                    p_raw_input_devices: *const RawInputDeviceRaw,
                    ui_num_devices: u32,
                    cb_size: u32,
                ) -> i32;
            }
            const HID_USAGE_PAGE_GENERIC: u16 = 0x01;
            const HID_USAGE_GENERIC_MOUSE: u16 = 0x02;
            const RIDEV_INPUTSINK: u32 = 0x0000_0100;

            let rid = RawInputDeviceRaw {
                us_usage_page: HID_USAGE_PAGE_GENERIC,
                us_usage: HID_USAGE_GENERIC_MOUSE,
                dw_flags: RIDEV_INPUTSINK,
                hwnd_target: hwnd.0,
            };
            unsafe {
                RegisterRawInputDevices(
                    &rid,
                    1,
                    std::mem::size_of::<RawInputDeviceRaw>() as u32,
                ) != 0
            }
        }
        #[cfg(not(windows))]
        {
            let _ = hwnd;
            false
        }
    }

    /// 响应宿主消息窗 `WM_INPUT (0x00FF)`：O(1) 解析并缓存活动鼠标的 `device_id` (`VID_xxxx&PID_xxxx`) 与友好名。
    pub(crate) fn handle_wm_input(&self, lparam: isize) {
        if lparam == 0 {
            return;
        }
        #[cfg(windows)]
        {
            #[repr(C)]
            struct RawInputHeaderRaw {
                dw_type: u32,
                dw_size: u32,
                h_device: *mut c_void,
                w_param: usize,
            }
            #[link(name = "user32")]
            unsafe extern "system" {
                fn GetRawInputData(
                    h_raw_input: *mut c_void,
                    ui_command: u32,
                    p_data: *mut c_void,
                    pcb_size: *mut u32,
                    cb_size_header: u32,
                ) -> u32;
                fn GetRawInputDeviceInfoW(
                    h_device: *mut c_void,
                    ui_command: u32,
                    p_data: *mut c_void,
                    pcb_size: *mut u32,
                ) -> u32;
            }
            const RID_HEADER: u32 = 0x1000_0005;
            const RIM_TYPEMOUSE: u32 = 0;
            const RIDI_DEVICENAME: u32 = 0x2000_0007;

            let mut header = RawInputHeaderRaw {
                dw_type: 0,
                dw_size: 0,
                h_device: null_mut(),
                w_param: 0,
            };
            let mut size = std::mem::size_of::<RawInputHeaderRaw>() as u32;
            let ret = unsafe {
                GetRawInputData(
                    lparam as *mut c_void,
                    RID_HEADER,
                    (&mut header as *mut RawInputHeaderRaw).cast(),
                    &mut size,
                    std::mem::size_of::<RawInputHeaderRaw>() as u32,
                )
            };
            if ret == u32::MAX || header.dw_type != RIM_TYPEMOUSE || header.h_device.is_null() {
                return;
            }
            let h_key = header.h_device as usize;
            let resolved = if let Ok(c) = self.cache.lock()
                && let Some(hit) = c.get(&h_key)
            {
                hit.clone()
            } else {
                let mut name_len = 0u32;
                let _ = unsafe {
                    GetRawInputDeviceInfoW(
                        header.h_device,
                        RIDI_DEVICENAME,
                        null_mut(),
                        &mut name_len,
                    )
                };
                if name_len == 0 || name_len > 1024 {
                    return;
                }
                let mut buf = vec![0u16; name_len as usize];
                let got = unsafe {
                    GetRawInputDeviceInfoW(
                        header.h_device,
                        RIDI_DEVICENAME,
                        buf.as_mut_ptr().cast(),
                        &mut name_len,
                    )
                };
                if got == u32::MAX {
                    return;
                }
                let trim_len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                let raw_path = String::from_utf16_lossy(&buf[..trim_len]);
                let info = parse_device_info_from_path(&raw_path);
                let pair = (info.device_id, info.display_name);
                if let Ok(mut c) = self.cache.lock() {
                    if c.len() >= 32 {
                        c.clear();
                    }
                    c.insert(h_key, pair.clone());
                }
                pair
            };
            if let Ok(mut a) = self.active.try_write() {
                *a = resolved;
            }
        }
        #[cfg(not(windows))]
        {
            let _ = lparam;
        }
    }

    pub(crate) fn snapshot_active(&self) -> (String, String) {
        self.active
            .try_read()
            .map(|g| g.clone())
            .unwrap_or_default()
    }
}

/// 判定屏幕坐标 `(x, y)` 命中的窗口是否归属 Tools3000 自身进程体系（主宿主/P2/P3/P4/看图器）。
pub(crate) fn target_is_own_process_at_point(x: i32, y: i32) -> bool {
    let h = unsafe { WindowFromPoint(POINT { x, y }) };
    if h.0.is_null() {
        return false;
    }
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return true;
    }
    let exe = query_exe_name_lower(pid);
    matches!(
        exe.as_str(),
        "tools3000.exe"
            | "tools3000_gpuihost.exe"
            | "tools3000_overlay.exe"
            | "tools3000_worker.exe"
            | "tools3000_picasa_viewer.exe"
            | "tools3000_viewer.exe"
    )
}

fn query_exe_name_lower(pid: u32) -> String {
    let Ok(h) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let out = if unsafe {
        QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .is_ok()
        && len > 0
    {
        let full = String::from_utf16_lossy(&buf[..len as usize]);
        full.rsplit(['\\', '/'])
            .next()
            .unwrap_or(&full)
            .to_ascii_lowercase()
    } else {
        String::new()
    };
    unsafe {
        let _ = CloseHandle(h);
    }
    out
}

// ── 3. TextExpander 热路径护栏 + 命中计数持久化 + #522 非阻塞剪贴板握手 ────────

/// 导航键 / 控制键清空 TextExpander 缓冲判据（1:1 对齐 `main:TextExpanderManager.cpp:1460`）。
#[inline]
pub(crate) const fn is_text_expander_reset_vk(vk: u32) -> bool {
    matches!(
        vk,
        VK_LEFT
            | VK_RIGHT
            | VK_UP
            | VK_DOWN
            | VK_HOME
            | VK_END
            | VK_PRIOR
            | VK_NEXT
            | VK_DELETE
            | VK_ESCAPE
            | VK_INSERT
    )
}

/// 异步递增并落盘 TextExpander 规则命中计数 (`hitCount`)。
pub(crate) fn record_text_expander_rule_hit_async(
    te_mgr: &Arc<TextExpanderManager>,
    rule_id: String,
) {
    if rule_id.is_empty() {
        return;
    }
    let mgr = Arc::clone(te_mgr);
    let _ = thread::Builder::new()
        .name("t3k-te-hit-count".to_string())
        .spawn(move || {
            let Some(mut rule) = mgr.list_rules().into_iter().find(|r| r.id == rule_id) else {
                return;
            };
            rule.hit_count = rule.hit_count.saturating_add(1);
            if let Ok(mut val) = serde_json::to_value(&rule)
                && let Some(obj) = val.as_object_mut()
            {
                obj.insert("hitCount".to_string(), json!(rule.hit_count));
                let _ = mgr.upsert_rule(&val);
            }
        });
}

#[cfg(windows)]
mod win32_clip_ffi {
    use super::*;

    pub const GMEM_MOVEABLE: u32 = 0x0002;
    pub const WM_RENDERFORMAT: u32 = 0x0305;
    pub const WM_RENDERALLFORMATS: u32 = 0x0306;
    pub const WM_DESTROYCLIPBOARD: u32 = 0x0307;

    #[link(name = "user32")]
    unsafe extern "system" {
        pub fn OpenClipboard(hwnd_new_owner: *mut c_void) -> i32;
        pub fn CloseClipboard() -> i32;
        pub fn EmptyClipboard() -> i32;
        pub fn EnumClipboardFormats(format: u32) -> u32;
        pub fn GetClipboardData(u_format: u32) -> *mut c_void;
        pub fn SetClipboardData(u_format: u32, h_mem: *mut c_void) -> *mut c_void;
        pub fn IsClipboardFormatAvailable(format: u32) -> i32;
        pub fn GetClipboardSequenceNumber() -> u32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> *mut c_void;
        pub fn GlobalFree(h_mem: *mut c_void) -> *mut c_void;
        pub fn GlobalLock(h_mem: *mut c_void) -> *mut c_void;
        pub fn GlobalUnlock(h_mem: *mut c_void) -> i32;
        pub fn GlobalSize(h_mem: *mut c_void) -> usize;
    }

    pub fn alloc_global_bytes(data: &[u8]) -> *mut c_void {
        let alloc_len = data.len().max(1);
        let h = unsafe { GlobalAlloc(GMEM_MOVEABLE, alloc_len) };
        if h.is_null() {
            return null_mut();
        }
        let ptr = unsafe { GlobalLock(h) };
        if ptr.is_null() {
            unsafe {
                let _ = GlobalFree(h);
            }
            return null_mut();
        }
        if !data.is_empty() {
            unsafe {
                std::ptr::copy_nonoverlapping(data.as_ptr(), ptr as *mut u8, data.len());
            }
        } else {
            unsafe {
                *(ptr as *mut u8) = 0;
            }
        }
        unsafe {
            let _ = GlobalUnlock(h);
        }
        h
    }

    pub fn write_private_markers_and_nonce_locked(
        fmts: Win32PrivateClipboardFormats,
        nonce: u64,
    ) {
        let zero_dword = 0u32.to_le_bytes();
        let one_dword = 1u32.to_le_bytes();
        if fmts.exclude_monitor != 0 {
            let h = alloc_global_bytes(&zero_dword);
            if !h.is_null() && unsafe { SetClipboardData(fmts.exclude_monitor, h) }.is_null() {
                unsafe {
                    let _ = GlobalFree(h);
                }
            }
        }
        if fmts.can_include_history != 0 {
            let h = alloc_global_bytes(&zero_dword);
            if !h.is_null() && unsafe { SetClipboardData(fmts.can_include_history, h) }.is_null() {
                unsafe {
                    let _ = GlobalFree(h);
                }
            }
        }
        if fmts.viewer_ignore != 0 {
            let h = alloc_global_bytes(&one_dword);
            if !h.is_null() && unsafe { SetClipboardData(fmts.viewer_ignore, h) }.is_null() {
                unsafe {
                    let _ = GlobalFree(h);
                }
            }
        }
        if fmts.text_expander_nonce != 0 {
            let h = alloc_global_bytes(&nonce.to_le_bytes());
            if !h.is_null()
                && unsafe { SetClipboardData(fmts.text_expander_nonce, h) }.is_null()
            {
                unsafe {
                    let _ = GlobalFree(h);
                }
            }
        }
    }

    pub fn probe_nonce_on_clipboard_locked(nonce_fmt: u32, expected: u64) -> bool {
        if nonce_fmt == 0 || unsafe { IsClipboardFormatAvailable(nonce_fmt) } == 0 {
            return false;
        }
        let h = unsafe { GetClipboardData(nonce_fmt) };
        if h.is_null() || unsafe { GlobalSize(h) } < 8 {
            return false;
        }
        let ptr = unsafe { GlobalLock(h) } as *const u8;
        if ptr.is_null() {
            return false;
        }
        let mut bytes = [0u8; 8];
        unsafe {
            std::ptr::copy_nonoverlapping(ptr, bytes.as_mut_ptr(), 8);
            let _ = GlobalUnlock(h);
        }
        u64::from_le_bytes(bytes) == expected
    }

    pub fn capture_full_clipboard_snapshot_locked(nonce_fmt: u32) -> ClipboardSnapshot {
        let has_unicode = unsafe { IsClipboardFormatAvailable(CF_UNICODETEXT_ID) } != 0;
        let mut snap = ClipboardSnapshot {
            captured: true,
            was_empty: true,
            truncated_by_size_limit: false,
            plain_text: String::new(),
            blobs: Vec::new(),
        };
        let mut total_bytes = 0usize;
        let mut fmt = unsafe { EnumClipboardFormats(0) };
        while fmt != 0 {
            snap.was_empty = false;
            if is_safe_restorable_clipboard_format(fmt, has_unicode, nonce_fmt) {
                let h = unsafe { GetClipboardData(fmt) };
                if !h.is_null() {
                    let sz = unsafe { GlobalSize(h) };
                    if sz > 0 && sz <= MAX_CLIPBOARD_SNAPSHOT_BYTES {
                        if total_bytes.saturating_add(sz) > MAX_CLIPBOARD_SNAPSHOT_BYTES {
                            snap.truncated_by_size_limit = true;
                        } else {
                            let ptr = unsafe { GlobalLock(h) } as *const u8;
                            if !ptr.is_null() {
                                let mut buf = vec![0u8; sz];
                                unsafe {
                                    std::ptr::copy_nonoverlapping(ptr, buf.as_mut_ptr(), sz);
                                    let _ = GlobalUnlock(h);
                                }
                                total_bytes = total_bytes.saturating_add(sz);
                                snap.blobs.push(ClipboardFormatBlob {
                                    format: fmt,
                                    bytes: buf,
                                });
                            }
                        }
                    }
                }
            }
            fmt = unsafe { EnumClipboardFormats(fmt) };
        }
        snap
    }

    pub fn restore_full_clipboard_snapshot_locked(snap: &ClipboardSnapshot) -> bool {
        if unsafe { EmptyClipboard() } == 0 {
            return false;
        }
        if snap.was_empty {
            return true;
        }
        let mut wrote_any = false;
        for blob in &snap.blobs {
            let h = alloc_global_bytes(&blob.bytes);
            if !h.is_null() {
                if unsafe { SetClipboardData(blob.format, h) }.is_null() {
                    unsafe {
                        let _ = GlobalFree(h);
                    }
                } else {
                    wrote_any = true;
                }
            }
        }
        wrote_any || snap.blobs.is_empty()
    }
}

#[derive(Clone)]
struct TeClipboardOwnerContext {
    te_mgr: Arc<TextExpanderManager>,
    cb_mgr: Arc<ClipboardManager>,
    fmts: Win32PrivateClipboardFormats,
}

struct TeClipboardOwnerHost {
    thread_id: u32,
    hwnd_raw: usize,
    ctx: Arc<Mutex<Option<TeClipboardOwnerContext>>>,
    pending_job: Arc<Mutex<Option<TeOwnerMountJob>>>,
}

type TeOwnerMountResult = (u64, bool, bool);
type TeOwnerMountDoneChannel = Arc<(Mutex<Option<TeOwnerMountResult>>, Condvar)>;
type TePendingJobSlot = Arc<Mutex<Option<TeOwnerMountJob>>>;

struct TeOwnerMountJob {
    text: String,
    restore_clipboard: bool,
    done_tx: TeOwnerMountDoneChannel,
}

const WM_TE_MOUNT_DEFERRED: u32 = WM_APP + 0x41;
const WM_TE_ARM_RESTORE: u32 = WM_APP + 0x42;
const TIMER_ID_TE_RESTORE_POLL: usize = 0x5221;

static TE_OWNER_HOST: OnceLock<Mutex<Option<TeClipboardOwnerHost>>> = OnceLock::new();
static TE_WND_CTX: OnceLock<Arc<Mutex<Option<TeClipboardOwnerContext>>>> = OnceLock::new();
static TE_SELF_EMPTYING_CLIPBOARD: AtomicBool = AtomicBool::new(false);

struct SelfEmptyClipboardGuard;

impl SelfEmptyClipboardGuard {
    fn enter() -> Self {
        TE_SELF_EMPTYING_CLIPBOARD.store(true, Ordering::Release);
        Self
    }
}

impl Drop for SelfEmptyClipboardGuard {
    fn drop(&mut self) {
        TE_SELF_EMPTYING_CLIPBOARD.store(false, Ordering::Release);
    }
}

#[cfg(windows)]
fn clone_te_wnd_ctx() -> Option<TeClipboardOwnerContext> {
    TE_WND_CTX
        .get()
        .and_then(|cell| cell.lock().ok())
        .and_then(|g| g.clone())
}

#[cfg(windows)]
unsafe extern "system" fn te_clipboard_owner_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    use win32_clip_ffi::*;

    if msg == WM_RENDERFORMAT || msg == WM_RENDERALLFORMATS {
        let fmt = if msg == WM_RENDERALLFORMATS {
            CF_UNICODETEXT_ID
        } else {
            wparam.0 as u32
        };
        if let Some(ctx) = clone_te_wnd_ctx()
            && let Some(text) = ctx
                .te_mgr
                .with_handshake(|h| h.on_wm_render_format(fmt, monotonic_ms()))
        {
            let mut utf16_bytes = Vec::with_capacity((text.len() + 1) * 2);
            for u in text.encode_utf16().chain(std::iter::once(0u16)) {
                utf16_bytes.extend_from_slice(&u.to_le_bytes());
            }
            if msg == WM_RENDERALLFORMATS {
                if unsafe { OpenClipboard(hwnd.0) } != 0 {
                    let h = alloc_global_bytes(&utf16_bytes);
                    if !h.is_null() && unsafe { SetClipboardData(CF_UNICODETEXT_ID, h) }.is_null()
                    {
                        unsafe {
                            let _ = GlobalFree(h);
                        }
                    }
                    unsafe {
                        let _ = CloseClipboard();
                    }
                }
            } else {
                let h = alloc_global_bytes(&utf16_bytes);
                if !h.is_null() && unsafe { SetClipboardData(CF_UNICODETEXT_ID, h) }.is_null() {
                    unsafe {
                        let _ = GlobalFree(h);
                    }
                }
            }
        }
        return LRESULT(0);
    }

    if msg == WM_DESTROYCLIPBOARD {
        if TE_SELF_EMPTYING_CLIPBOARD.load(Ordering::Acquire) {
            return LRESULT(0);
        }
        if let Some(ctx) = clone_te_wnd_ctx() {
            let cancelled = ctx.te_mgr.with_handshake(|h| h.on_wm_destroy_clipboard());
            if cancelled {
                unsafe {
                    let _ = KillTimer(Some(hwnd), TIMER_ID_TE_RESTORE_POLL);
                }
                let seq = unsafe { GetClipboardSequenceNumber() };
                ctx.cb_mgr.end_internal_clipboard_bypass(seq);
            }
        }
        return LRESULT(0);
    }

    if msg == WM_TIMER && wparam.0 == TIMER_ID_TE_RESTORE_POLL {
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER_ID_TE_RESTORE_POLL);
        }
        if let Some(ctx) = clone_te_wnd_ctx() {
            let fmts = ctx.fmts;
            let probe_fn = |expected_paste_seq: u64| -> bool {
                let mut s = ScopedClipboardSession::new_win32();
                if s.open(hwnd.0 as usize, 3, 10, None) {
                    probe_nonce_on_clipboard_locked(fmts.text_expander_nonce, expected_paste_seq)
                } else {
                    false
                }
            };
            let action = ctx
                .te_mgr
                .with_handshake(|h| h.poll_restore(monotonic_ms(), probe_fn));
            match action {
                HandshakeRestoreAction::Wait { remaining_ms } => {
                    let next_ms = remaining_ms.clamp(25, 1_500) as u32;
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_ID_TE_RESTORE_POLL, next_ms, None);
                    }
                }
                HandshakeRestoreAction::RestoreSnapshot { snapshot, .. } => {
                    let mut s = ScopedClipboardSession::new_win32();
                    if s.open(hwnd.0 as usize, 5, 15, None) {
                        let _empty_guard = SelfEmptyClipboardGuard::enter();
                        let _ = restore_full_clipboard_snapshot_locked(&snapshot);
                    }
                    drop(s);
                    let seq = unsafe { GetClipboardSequenceNumber() };
                    ctx.cb_mgr.end_internal_clipboard_bypass(seq);
                }
                HandshakeRestoreAction::Cancelled(_) | HandshakeRestoreAction::Idle => {
                    let seq = unsafe { GetClipboardSequenceNumber() };
                    ctx.cb_mgr.end_internal_clipboard_bypass(seq);
                }
            }
        }
        return LRESULT(0);
    }

    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

#[cfg(windows)]
fn ensure_te_clipboard_owner_host(
    te_mgr: &Arc<TextExpanderManager>,
    cb_mgr: &Arc<ClipboardManager>,
) -> Option<(u32, usize, TePendingJobSlot)> {
    use win32_clip_ffi::*;

    let slot = TE_OWNER_HOST.get_or_init(|| Mutex::new(None));
    let mut g = slot.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(ref h) = *g {
        if let Ok(mut cg) = h.ctx.lock() {
            *cg = Some(TeClipboardOwnerContext {
                te_mgr: Arc::clone(te_mgr),
                cb_mgr: Arc::clone(cb_mgr),
                fmts: Win32PrivateClipboardFormats::register_or_get(),
            });
        }
        return Some((h.thread_id, h.hwnd_raw, Arc::clone(&h.pending_job)));
    }

    let ctx_arc = Arc::clone(TE_WND_CTX.get_or_init(|| Arc::new(Mutex::new(None))));
    if let Ok(mut cg) = ctx_arc.lock() {
        *cg = Some(TeClipboardOwnerContext {
            te_mgr: Arc::clone(te_mgr),
            cb_mgr: Arc::clone(cb_mgr),
            fmts: Win32PrivateClipboardFormats::register_or_get(),
        });
    }
    let pending_job: Arc<Mutex<Option<TeOwnerMountJob>>> = Arc::new(Mutex::new(None));
    let ready = Arc::new((Mutex::new(None::<(u32, usize)>), Condvar::new()));

    let ctx_bg = Arc::clone(&ctx_arc);
    let job_bg = Arc::clone(&pending_job);
    let ready_bg = Arc::clone(&ready);
    let _ = thread::Builder::new()
        .name("t3k-te-clip-owner".to_string())
        .spawn(move || {
            let mut msg = MSG::default();
            unsafe {
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            }
            let tid = unsafe { GetCurrentThreadId() };
            let cls_w: Vec<u16> = "Tools3000_TeClipOwner\0".encode_utf16().collect();
            let hinst = unsafe { GetModuleHandleW(PCWSTR::null()) }
                .map(|m| windows::Win32::Foundation::HINSTANCE(m.0))
                .unwrap_or_default();
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(te_clipboard_owner_wnd_proc),
                hInstance: hinst,
                lpszClassName: PCWSTR(cls_w.as_ptr()),
                ..Default::default()
            };
            let _ = unsafe { RegisterClassExW(&wc) };
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(cls_w.as_ptr()),
                    PCWSTR::null(),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    Some(HWND_MESSAGE),
                    None,
                    Some(hinst),
                    None,
                )
            }
            .unwrap_or_default();
            let hwnd_raw = hwnd.0 as usize;
            {
                let (lk, cv) = &*ready_bg;
                if let Ok(mut rg) = lk.lock() {
                    *rg = Some((tid, hwnd_raw));
                    cv.notify_all();
                }
            }
            if hwnd_raw == 0 {
                return;
            }
            while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
                if msg.message == WM_TE_MOUNT_DEFERRED {
                    let job_opt = job_bg.lock().ok().and_then(|mut j| j.take());
                    if let Some(job) = job_opt {
                        let ctx_opt = ctx_bg.lock().ok().and_then(|cg| cg.clone());
                        let res = if let Some(ctx) = ctx_opt {
                            ctx.cb_mgr.begin_internal_clipboard_bypass();
                            let mut s = ScopedClipboardSession::new_win32();
                            if s.open(hwnd_raw, 5, 15, None) {
                                let fmts = ctx.fmts;
                                let (paste_seq, inherited) = ctx.te_mgr.with_handshake(|h| {
                                    h.begin_deferred_expansion(
                                        job.text.clone(),
                                        |prev_seq| {
                                            probe_nonce_on_clipboard_locked(
                                                fmts.text_expander_nonce,
                                                prev_seq,
                                            )
                                        },
                                        || {
                                            if job.restore_clipboard {
                                                capture_full_clipboard_snapshot_locked(
                                                    fmts.text_expander_nonce,
                                                )
                                            } else {
                                                ClipboardSnapshot::default()
                                            }
                                        },
                                    )
                                });
                                let emptied = {
                                    let _empty_guard = SelfEmptyClipboardGuard::enter();
                                    (unsafe { EmptyClipboard() }) != 0
                                };
                                if emptied {
                                    write_private_markers_and_nonce_locked(fmts, paste_seq);
                                    if job.restore_clipboard {
                                        // 延迟渲染握手：写入 NULL 触发目标粘贴方发回 WM_RENDERFORMAT
                                        let _ = unsafe {
                                            SetClipboardData(CF_UNICODETEXT_ID, null_mut())
                                        };
                                    } else {
                                        // 不需还原时直接实体写入 + 3 项隐私标记（依然零污染 Win+V 与自身历史）
                                        let mut utf16 = Vec::with_capacity((job.text.len() + 1) * 2);
                                        for u in job.text.encode_utf16().chain(std::iter::once(0u16))
                                        {
                                            utf16.extend_from_slice(&u.to_le_bytes());
                                        }
                                        let hmem = alloc_global_bytes(&utf16);
                                        if !hmem.is_null()
                                            && unsafe { SetClipboardData(CF_UNICODETEXT_ID, hmem) }
                                                .is_null()
                                        {
                                            unsafe {
                                                let _ = GlobalFree(hmem);
                                            }
                                        }
                                    }
                                    (paste_seq, inherited, true)
                                } else {
                                    (0, false, false)
                                }
                            } else {
                                (0, false, false)
                            }
                        } else {
                            (0, false, false)
                        };
                        let (lk, cv) = &*job.done_tx;
                        if let Ok(mut dg) = lk.lock() {
                            *dg = Some(res);
                            cv.notify_all();
                        }
                    }
                    continue;
                }
                if msg.message == WM_TE_ARM_RESTORE {
                    let delay_ms = (msg.wParam.0 as u32).clamp(60, 1_500);
                    unsafe {
                        let _ = SetTimer(Some(hwnd), TIMER_ID_TE_RESTORE_POLL, delay_ms, None);
                    }
                    continue;
                }
                unsafe {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            unsafe {
                let _ = KillTimer(Some(hwnd), TIMER_ID_TE_RESTORE_POLL);
                let _ = DestroyWindow(hwnd);
            }
        });

    let (lk, cv) = &*ready;
    let mut rg = lk.lock().unwrap_or_else(|p| p.into_inner());
    let wait_res = cv
        .wait_timeout_while(rg, Duration::from_millis(800), |v| v.is_none())
        .unwrap_or_else(|p| p.into_inner());
    rg = wait_res.0;
    let (tid, hwnd_raw) = (*rg)?;
    if hwnd_raw == 0 {
        return None;
    }
    *g = Some(TeClipboardOwnerHost {
        thread_id: tid,
        hwnd_raw,
        ctx: ctx_arc,
        pending_job: Arc::clone(&pending_job),
    });
    Some((tid, hwnd_raw, pending_job))
}

fn wait_physical_modifiers_released(max_wait_ms: u64) {
    let start = monotonic_ms();
    while monotonic_ms().saturating_sub(start) < max_wait_ms {
        let down = unsafe {
            let ctrl = (GetAsyncKeyState(VK_CONTROL as i32) as u16 & 0x8000) != 0;
            let alt = (GetAsyncKeyState(VK_MENU as i32) as u16 & 0x8000) != 0;
            let shift = (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0;
            let win = ((GetAsyncKeyState(VK_LWIN as i32) as u16
                | GetAsyncKeyState(VK_RWIN as i32) as u16)
                & 0x8000)
                != 0;
            ctrl || alt || shift || win
        };
        if !down {
            return;
        }
        thread::sleep(Duration::from_millis(10));
    }
}

/// 终端窗智能粘贴分发：Windows Terminal / PowerShell / Alacritty / WezTerm / Kitty 用 `Ctrl+Shift+V`，
/// MinTTY 用 `Shift+Insert`，其余普通应用用 `Ctrl+V`。
pub(crate) fn send_paste_shortcut_for_window(target_hwnd: usize) {
    let mut exe_lower = String::new();
    let mut cls_lower = String::new();
    if target_hwnd != 0 {
        let h = HWND(target_hwnd as *mut c_void);
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
        if pid != 0 {
            exe_lower = query_exe_name_lower(pid);
        }
        let mut cbuf = [0u16; 96];
        let clen = unsafe { GetClassNameW(h, &mut cbuf) };
        if clen > 0 {
            cls_lower = String::from_utf16_lossy(&cbuf[..clen as usize]).to_ascii_lowercase();
        }
    }

    if exe_lower == "mintty.exe" || cls_lower == "mintty" {
        input_exec::send_combo(
            APP_MOD_MASK_SHIFT,
            0,
            VK_INSERT,
            TAG_INTERNAL_TEXT_EXPANDER,
        );
        return;
    }

    let is_modern_terminal = matches!(
        exe_lower.as_str(),
        "windowsterminal.exe"
            | "wezterm-gui.exe"
            | "alacritty.exe"
            | "kitty.exe"
            | "hyper.exe"
            | "tabby.exe"
            | "warp.exe"
            | "rio.exe"
            | "powershell.exe"
            | "pwsh.exe"
            | "cmd.exe"
    ) || exe_lower.starts_with("conemu")
        || cls_lower == "cascadia_hosting_window_class"
        || cls_lower == "consolewindowclass";

    if is_modern_terminal {
        input_exec::send_combo(
            APP_MOD_MASK_CTRL | APP_MOD_MASK_SHIFT,
            0,
            b'V' as u32,
            TAG_INTERNAL_TEXT_EXPANDER,
        );
    } else {
        input_exec::send_combo(
            APP_MOD_MASK_CTRL,
            0,
            b'V' as u32,
            TAG_INTERNAL_TEXT_EXPANDER,
        );
    }
}

/// `#522` 全量非阻塞剪贴板握手展开管线（替代简配 160ms sleep）。
#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_text_expansion_with_handshake(
    te_mgr: &Arc<TextExpanderManager>,
    cb_mgr: &Arc<ClipboardManager>,
    rule_id: &str,
    backspaces: usize,
    text: &str,
    move_left_steps: usize,
    restore_clipboard: bool,
    target_fg_hwnd: usize,
    eval_elapsed_ms: u64,
) {
    // 1. 慢脚本 (>150ms) 前景窗漂移守卫：避免把展开文本误粘贴到用户刚切换的新窗口
    if eval_elapsed_ms > SLOW_EXPANSION_DRIFT_GUARD_MS && target_fg_hwnd != 0 {
        let cur_fg = unsafe { GetForegroundWindow().0 as usize };
        if cur_fg != 0 && cur_fg != target_fg_hwnd {
            t3k_warn!(
                "TextExpander 慢脚本展开期间前景窗漂移 (elapsed={}ms)，已中止粘贴防串窗",
                eval_elapsed_ms
            );
            return;
        }
    }

    // 2. 等待物理修饰键释放（防止残留 Ctrl/Alt/Shift 干扰退格与粘贴组合键）
    wait_physical_modifiers_released(MODIFIER_RELEASE_MAX_WAIT_MS);

    // 3. 发送退格并按公式等待目标编辑器消化完成
    if backspaces > 0 {
        input_exec::execute_text_expansion_injection(backspaces, "", 0);
        let wait_ms = compute_post_backspace_delay_ms(backspaces);
        if wait_ms > 0 {
            thread::sleep(Duration::from_millis(u64::from(wait_ms)));
        }
    }

    // 4. 在专用隐藏剪贴板宿主窗上挂载全格式快照 + 3 项官方隐私标记 + Nonce + 延迟渲染握手
    #[cfg(windows)]
    if let Some((tid, _hwnd_raw, job_slot)) = ensure_te_clipboard_owner_host(te_mgr, cb_mgr) {
        let done_tx = Arc::new((Mutex::new(None::<(u64, bool, bool)>), Condvar::new()));
        if let Ok(mut slot) = job_slot.lock() {
            *slot = Some(TeOwnerMountJob {
                text: text.to_string(),
                restore_clipboard,
                done_tx: Arc::clone(&done_tx),
            });
        }
        unsafe {
            let _ = PostThreadMessageW(tid, WM_TE_MOUNT_DEFERRED, WPARAM(0), LPARAM(0));
        }
        let mounted = {
            let (lk, cv) = &*done_tx;
            let guard = lk.lock().unwrap_or_else(|p| p.into_inner());
            let (g, _) = cv
                .wait_timeout_while(guard, Duration::from_millis(500), |v| v.is_none())
                .unwrap_or_else(|p| p.into_inner());
            *g
        };

        if let Some((paste_seq, inherited, true)) = mounted {
            thread::sleep(Duration::from_millis(12));
            let active_fg = if target_fg_hwnd != 0 {
                target_fg_hwnd
            } else {
                unsafe { GetForegroundWindow().0 as usize }
            };
            send_paste_shortcut_for_window(active_fg);
            let paste_ms = monotonic_ms();

            if restore_clipboard {
                te_mgr.with_handshake(|h| {
                    h.on_paste_dispatched(rule_id, paste_seq, paste_ms, inherited);
                });
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_TE_ARM_RESTORE, WPARAM(120), LPARAM(0));
                }
            } else {
                let seq = unsafe { win32_clip_ffi::GetClipboardSequenceNumber() };
                cb_mgr.end_internal_clipboard_bypass(seq);
            }

            if move_left_steps > 0 {
                thread::sleep(Duration::from_millis(28));
                input_exec::execute_text_expansion_injection(0, "", move_left_steps);
            }
            return;
        }
        let seq = unsafe { win32_clip_ffi::GetClipboardSequenceNumber() };
        cb_mgr.end_internal_clipboard_bypass(seq);
    }

    // 兜底：若剪贴板握手初始化失败，退回 SendInput 直接 Unicode 注入
    input_exec::execute_text_expansion_injection(0, text, move_left_steps);
}

/// 进程退出时安全回收 TextExpander 隐藏剪贴板宿主线程。
pub(crate) fn shutdown_te_clipboard_owner_host() {
    if let Some(slot) = TE_OWNER_HOST.get()
        && let Ok(mut g) = slot.lock()
        && let Some(h) = g.take()
    {
        unsafe {
            let _ = PostThreadMessageW(h.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

// ── 4. P3 划词翻译与 OCR 扩展上行回调补齐 ─────────────────────────────────────

/// 拦截并转发 P3 `translate.*` / `ocr.*` / `settings.openPage` 上行事件与 RPC。
pub(crate) fn try_handle_extra_overlay_inbound(
    coord: &Arc<P1RuntimeCoordinator>,
    env: &HostEnvelope,
) -> bool {
    let target = env.target.as_str();
    let method = env.method.as_str();
    let now_ms = monotonic_ms();

    // 1. translate.orbRectChanged：更新划词悬浮球几何与显隐状态，精确防点击自毁
    if method == "translate.orbRectChanged"
        || (target == "translate" && method == "orbRectChanged")
    {
        super::selection_translate::update_selection_orb_rect_from_overlay(&env.payload);
        return true;
    }

    // 2. translate.openSettings / settings.openPage -> 拉起 P2 设置对应页面（完整透传 subTab 与前台授权）
    if method == "translate.openSettings"
        || (target == "translate" && method == "openSettings")
        || method == "settings.openPage"
        || (target == "settings" && method == "openPage")
    {
        let nav_payload = super::capture_sync::build_settings_navigate_payload(
            target,
            method,
            &env.payload,
        );
        let _ = coord.registry().ensure_resident(
            ResidentRole::GpuiHost,
            Some(Arc::clone(coord.bridge())),
            None,
            false,
            now_ms,
        );
        let _ = coord
            .registry()
            .grant_foreground_if_needed(ResidentRole::GpuiHost, false);
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::cmd("settings", "navigate", nav_payload),
            OutboundPriority::ControlHigh,
        );
        return true;
    }

    // 3. translate.replaceInPlace (RPC/Event)：无损写剪贴板并向当前目标窗发 Ctrl+V 原位替换
    if method == "translate.replaceInPlace"
        || (target == "translate" && method == "replaceInPlace")
    {
        let text = env
            .payload
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let rpc_id = env.id;
        let t_owned = env.target.clone();
        let m_owned = env.method.clone();
        let trace = env.trace_id.clone();
        let c_bg = Arc::clone(coord);
        let _ = thread::Builder::new()
            .name("t3k-tr-replace".to_string())
            .spawn(move || {
                let mut ok = false;
                if !text.is_empty()
                    && crate::clipboard_win32::write_text_and_rich_to_os_clipboard(
                        c_bg.clipboard_mgr(),
                        &text,
                        None,
                        None,
                    )
                {
                    let fg = unsafe { GetForegroundWindow().0 as isize };
                    crate::clipboard_win32_focus::schedule_synthetic_ctrl_v_paste_v2(
                        fg,
                        false,
                        Some(Arc::clone(c_bg.keyboard_hook())),
                    );
                    ok = true;
                }
                if rpc_id != 0 {
                    let _ = c_bg.registry().send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope {
                            kind: "rpc_resp".to_string(),
                            id: rpc_id,
                            target: t_owned,
                            method: m_owned,
                            payload: json!({ "success": ok }),
                            trace_id: trace,
                        },
                        OutboundPriority::ControlHigh,
                    );
                }
            });
        return true;
    }

    // 4. translate.getConfig (RPC)：优先透传至 MessageBridge 域处理器，回退返回 /translate 完整配置
    if method == "translate.getConfig" || (target == "translate" && method == "getConfig") {
        let resp = coord.bridge().dispatch_sync(RpcRequest {
            method: "translate.getConfig".to_string(),
            trace_id: env.trace_id.clone().unwrap_or_default(),
            payload: env.payload.clone(),
        });
        let cfg = if resp.ok && resp.data.is_some() {
            resp.data.unwrap_or_else(|| json!({}))
        } else {
            let resp2 = coord.bridge().dispatch_sync(RpcRequest {
                method: "translate.getSettings".to_string(),
                trace_id: env.trace_id.clone().unwrap_or_default(),
                payload: env.payload.clone(),
            });
            if resp2.ok && resp2.data.is_some() {
                resp2.data.unwrap_or_else(|| json!({}))
            } else {
                coord
                    .config_store()
                    .get_value("/translate")
                    .unwrap_or_else(|| json!({}))
            }
        };
        if env.id != 0 {
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope {
                    kind: "rpc_resp".to_string(),
                    id: env.id,
                    target: env.target.clone(),
                    method: env.method.clone(),
                    payload: cfg,
                    trace_id: env.trace_id.clone(),
                },
                OutboundPriority::ControlHigh,
            );
        }
        return true;
    }

    // 5. translate.zhConvert (RPC)：直接走 OpenCC 简繁互转
    if method == "translate.zhConvert" || (target == "translate" && method == "zhConvert") {
        let text = env
            .payload
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("");
        let profile = env
            .payload
            .get("profile")
            .and_then(Value::as_str)
            .unwrap_or("standard");
        let dir = match env
            .payload
            .get("direction")
            .and_then(Value::as_str)
            .unwrap_or("auto")
            .to_ascii_lowercase()
            .as_str()
        {
            "s2t" | "to_traditional" => crate::opencc::ChineseConvertDirection::ToTraditional,
            "t2s" | "to_simplified" => crate::opencc::ChineseConvertDirection::ToSimplified,
            _ => crate::opencc::ChineseConvertDirection::Auto,
        };
        let converted = crate::opencc::convert_chinese_script(
            text,
            dir,
            crate::opencc::ChineseConvertProfile::parse(profile),
        );
        if env.id != 0 {
            let _ = coord.registry().send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope {
                    kind: "rpc_resp".to_string(),
                    id: env.id,
                    target: env.target.clone(),
                    method: env.method.clone(),
                    payload: json!({
                        "success": true,
                        "result": converted.text,
                        "text": converted.text,
                        "toTraditional": converted.to_traditional,
                        "profile": converted.profile.as_str(),
                    }),
                    trace_id: env.trace_id.clone(),
                },
                OutboundPriority::ControlHigh,
            );
        }
        return true;
    }

    // 6. translate.speak / translate.lookup（OCR 结果窗工具栏事件 -> 转发至 MessageBridge RPC）
    if method == "translate.speak" || (target == "translate" && method == "speak") {
        let br = Arc::clone(coord.bridge());
        let payload = env.payload.clone();
        let _ = thread::Builder::new()
            .name("t3k-ocr-tts".to_string())
            .spawn(move || {
                let _ = br.dispatch_sync(RpcRequest {
                    method: "translate.speakTts".to_string(),
                    trace_id: "ocr-speak".to_string(),
                    payload,
                });
            });
        return true;
    }
    if method == "translate.lookup" || (target == "translate" && method == "lookup") {
        let c_bg = Arc::clone(coord);
        let payload = env.payload.clone();
        let _ = thread::Builder::new()
            .name("t3k-ocr-lookup".to_string())
            .spawn(move || {
                let word = payload
                    .get("text")
                    .or_else(|| payload.get("word"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if word.is_empty() {
                    return;
                }
                let _ = c_bg.bridge().dispatch_sync(RpcRequest {
                    method: "translate.lookupWord".to_string(),
                    trace_id: "ocr-lookup".to_string(),
                    payload: json!({ "word": word, "text": word }),
                });
                let _ = c_bg.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd(
                        "translate",
                        "showQuickPopup",
                        json!({ "sourceText": word, "text": word }),
                    ),
                    OutboundPriority::ControlHigh,
                );
            });
        return true;
    }

    // 7. ocr.recognizeVlm / ocr.recognizeImageFile / ocr.recognizeRegion 回调转发
    super::ocr_bridge::try_handle_ocr_inbound(coord, env)
}

/// 键盘槽 9 (TextExpander) 实时匹配与 `#522` 非阻塞剪贴板握手展开入口（供 `runtime_wiring.rs` 委托以控体积）。
pub(crate) fn handle_text_expander_key_event(
    ev: &KeyboardHookEvent,
    fg_exe: &str,
    te_mgr: &Arc<TextExpanderManager>,
    te_matcher: &Arc<Mutex<(u64, TextExpanderMatcher)>>,
    cb_te: &Arc<ClipboardManager>,
    cfg_te: &Arc<t3k_config::ConfigStore>,
) -> bool {
    let mut te_settings = te_mgr.get_settings();
    if let Some(cfg_enabled) = cfg_te
        .get_value("/textExpander/enabled")
        .and_then(|v| v.as_bool())
    {
        te_settings.enabled = cfg_enabled;
    }
    if !te_settings.enabled {
        return false;
    }
    let cur_fg_hwnd = unsafe { GetForegroundWindow().0 as usize };
    let aux_te = aux_runtime();
    let prev_fg_hwnd = aux_te.te_last_fg_hwnd.swap(cur_fg_hwnd, Ordering::AcqRel);
    let prev_key_ms = aux_te
        .te_last_key_tick_ms
        .swap(ev.now_tick_ms, Ordering::AcqRel);
    let need_reset = (prev_fg_hwnd != 0 && prev_fg_hwnd != cur_fg_hwnd)
        || (prev_key_ms != 0 && ev.now_tick_ms.saturating_sub(prev_key_ms) > 10_000);
    let mods = ev.live_logical_mod_mask;
    let ctrl_down = (mods & APP_MOD_MASK_CTRL) != 0;
    let alt_down = (mods & APP_MOD_MASK_ALT) != 0;
    let win_down = (mods & APP_MOD_MASK_WIN) != 0;
    let is_alt_gr = ctrl_down && alt_down && !win_down;

    let cur_ver = te_mgr.rules_version();
    if let Ok(mut guard) = te_matcher.try_lock() {
        if guard.0 != cur_ver {
            guard.1.set_rules(te_mgr.list_rules());
            guard.0 = cur_ver;
        }
        if need_reset {
            guard.1.clear();
        }
        if win_down || ((ctrl_down || alt_down) && !is_alt_gr) {
            guard.1.clear();
            return false;
        }
        if ev.vk_code == VK_BACK {
            guard.1.backspace();
            return false;
        }
        if is_text_expander_reset_vk(ev.vk_code) {
            guard.1.clear();
            return false;
        }
        if let Some(ch) =
            input_exec::vk_to_typed_char(ev.vk_code, ev.scan_code, ev.live_logical_mod_mask)
            && let Some(hit) = guard.1.push_char_with_policy(ch, fg_exe, &te_settings)
        {
            // Delimiter 模式下仅同步吞掉 Tab / Enter，Space 严禁吞键以防吞掉中文/日文 IME 候选词选词
            let consume_delimiter =
                hit.triggered_by_delimiter && (ev.vk_code == VK_TAB || ev.vk_code == VK_RETURN);
            let backspaces = compute_effective_erase_count(&hit, consume_delimiter);
            let restore_cb = te_settings.restore_clipboard;
            let rule_id = hit.rule.id.clone();
            let te_mgr_bg = Arc::clone(te_mgr);
            let cb_bg = Arc::clone(cb_te);
            let cfg_bg = Arc::clone(cfg_te);
            thread::spawn(move || {
                let eval_start = monotonic_ms();
                let clip_text = if template_uses_clipboard(&hit.rule.replacement)
                    || hit.rule.replacement.contains("{clipboard}")
                    || hit.rule.content_mode != ContentMode::Text
                {
                    crate::builtin_commands_wiring::read_current_clipboard_unicode_text()
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                let eval_opt = te_mgr_bg.dynamic_evaluator();
                let ui_lang = cfg_bg.get_or("/general/language", "zh-CN".to_string());
                let script_res = evaluate_rule_expansion(
                    &hit.rule,
                    &hit.matched_text,
                    &hit.captures,
                    &clip_text,
                    input_exec::current_local_datetime(),
                    &ui_lang,
                    eval_opt.as_ref(),
                );
                if !script_res.success {
                    return;
                }
                let eval_elapsed = monotonic_ms().saturating_sub(eval_start);
                let mut expanded = ExpandedOutput {
                    text: script_res.output,
                    move_left_steps: script_res.move_left_steps,
                };
                apply_delimiter_retention(&mut expanded, &hit);
                record_text_expander_rule_hit_async(&te_mgr_bg, rule_id.clone());
                if is_fast_direct_unicode_candidate(&expanded.text) {
                    input_exec::execute_text_expansion_injection(
                        backspaces,
                        &expanded.text,
                        expanded.move_left_steps,
                    );
                } else {
                    execute_text_expansion_with_handshake(
                        &te_mgr_bg,
                        &cb_bg,
                        &rule_id,
                        backspaces,
                        &expanded.text,
                        expanded.move_left_steps,
                        restore_cb,
                        cur_fg_hwnd,
                        eval_elapsed,
                    );
                }
            });
            return consume_delimiter;
        }
    }
    false
}

/// 鼠标槽 5 (MouseRemap) 实时热路径入口（Raw Input VID/PID + 后台定时器 + 自身进程判别 + 全屏协同）。
pub(crate) fn handle_mouse_remap_event(
    ev: &MouseHookEvent,
    live_mods: u8,
    m_remap: &Arc<MouseRemapperController>,
    fg_ms: &Arc<Mutex<(usize, String, String)>>,
    bus_ms: &Arc<BuiltinCommandBus>,
    br_ms: &Arc<MessageBridge>,
) -> bool {
    // 1ns 无锁快退：禁用态绝对 0 Mutex、0 OpenProcess、0 WindowFromPoint
    if !m_remap.is_enabled() {
        return false;
    }
    let aux = aux_runtime();
    if ev.msg == 0x0200
        || ev.extra_info == TAG_INTERNAL_MOUSE
        || ev.extra_info == TAG_REMAPPER_OUTPUT
        || aux.fullscreen_suspended.load(Ordering::Relaxed)
    {
        return false;
    }
    let (_, fg_exe, _) = fg_ms
        .try_lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| (0, String::new(), String::new()));
    let (dev_id, dev_name) = aux.raw_input_mouse.snapshot_active();
    let target_own = target_is_own_process_at_point(ev.x, ev.y);
    let dec = m_remap.on_mouse_message(
        ev.msg,
        ev.mouse_data,
        &MouseRemapContext {
            modifiers: live_mods,
            now_ms: monotonic_ms(),
            foreground_process: fg_exe,
            active_device_id: dev_id,
            active_device_name: dev_name,
            target_is_own_process: target_own,
        },
    );
    if dec.schedule_timer
        && dec.next_timer_deadline_ms > 0
        && let Ok(g) = aux.mouse_remap_timer.try_lock()
        && let Some(ref driver) = *g
    {
        driver.arm_deadline(dec.next_timer_deadline_ms);
    }
    let consume = dec.consume_event;
    input_exec::execute_mouse_remap_decision(dec, bus_ms, br_ms);
    consume
}

// ── 7. RemoteMasterEngine 运行时接线、0409 输入法切换、nativeCapture 与钩子健康检测 ──

pub(crate) struct RemoteMasterRuntimeState {
    pub(crate) engine: t3k_hooks::RemoteMasterEngine,
    pub(crate) window_kit: crate::window_manager_ctrl::lifecycle::WindowKitController,
    pub(crate) last_pushed_muted_flags: u32,
    pub(crate) last_fg_hwnd: usize,
    pub(crate) last_fg_rect: (i32, i32, i32, i32),
    pub(crate) last_fg_check_ms: u64,
    pub(crate) last_synced_exe: String,
}

impl Default for RemoteMasterRuntimeState {
    fn default() -> Self {
        Self {
            engine: t3k_hooks::RemoteMasterEngine::default(),
            window_kit: crate::window_manager_ctrl::lifecycle::WindowKitController::new(),
            last_pushed_muted_flags: u32::MAX,
            last_fg_hwnd: 0,
            last_fg_rect: (0, 0, 0, 0),
            last_fg_check_ms: 0,
            last_synced_exe: String::new(),
        }
    }
}

/// 纯策略：判定 P1 主循环前景全屏/远控守卫是否需要执行完整内核重探（`hwnd` 或几何变动 0ms 立即重探，静止态 400ms 复验）。
#[inline]
pub(crate) const fn should_reprobe_foreground_guard(
    same_hwnd: bool,
    same_rect: bool,
    elapsed_ms: u64,
) -> bool {
    !(same_hwnd && same_rect && elapsed_ms < 400)
}

/// 按 `hwnd` + 窗口矩形缓存去重驱动 P1 前景全屏避让、远控增强与进程感知热键/映射同步（大幅降低后台内核态 CPU 空转）。
pub(crate) fn poll_foreground_guards_cached(coord: &Arc<P1RuntimeCoordinator>, now_ms: u64) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

    let (hwnd, exe, cls) = crate::input_exec::probe_foreground_window_info();
    let hwnd_u = hwnd as usize;
    let cur_rect = if hwnd_u != 0 {
        let mut rc = RECT::default();
        if unsafe { GetWindowRect(HWND(hwnd_u as *mut c_void), &mut rc) }.is_ok() {
            (rc.left, rc.top, rc.right, rc.bottom)
        } else {
            (0, 0, 0, 0)
        }
    } else {
        (0, 0, 0, 0)
    };

    let (need_reprobe, exe_changed) = {
        let rt = remote_runtime_for(coord);
        let mut st = rt.lock().unwrap_or_else(|p| p.into_inner());
        let same_hwnd = st.last_fg_hwnd == hwnd_u;
        let same_rect = st.last_fg_rect == cur_rect;
        let reprobe = should_reprobe_foreground_guard(
            same_hwnd,
            same_rect,
            now_ms.saturating_sub(st.last_fg_check_ms),
        );
        if reprobe {
            st.last_fg_hwnd = hwnd_u;
            st.last_fg_rect = cur_rect;
            st.last_fg_check_ms = now_ms;
        }
        let exe_diff = !exe.is_empty() && st.last_synced_exe != exe;
        if exe_diff {
            st.last_synced_exe = exe.clone();
        }
        (reprobe, exe_diff)
    };

    if need_reprobe {
        let is_fs = crate::keycast_bridge::is_keycast_fullscreen_exclusive(hwnd_u, &cls, &exe);
        coord.set_cached_fg_fullscreen(is_fs);
        if let Ok(mut guard) = coord.cached_fg_context().try_lock() {
            *guard = (hwnd_u, exe.clone(), cls.clone());
        }
        let fs_mode = coord
            .config_store()
            .get_value("/general/fullscreenMode")
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "smart".to_string());
        let fs_scope = if !is_fs {
            t3k_hooks::FullscreenSuspendScope::None
        } else if fs_mode.eq_ignore_ascii_case("strict") {
            t3k_hooks::FullscreenSuspendScope::StrictAll
        } else if fs_mode.eq_ignore_ascii_case("off") || fs_mode.eq_ignore_ascii_case("never") {
            t3k_hooks::FullscreenSuspendScope::None
        } else {
            t3k_hooks::FullscreenSuspendScope::SmartFullscreen
        };
        let _ = coord.hotkeys().set_fullscreen_suspend_scope(fs_scope);
        let fs_suspended = fs_scope != t3k_hooks::FullscreenSuspendScope::None;
        coord.kbd_remapper().set_fullscreen_suspended(fs_suspended);
        aux_runtime()
            .fullscreen_suspended
            .store(fs_suspended, Ordering::Relaxed);
        poll_remote_master_and_sync_muted(coord, hwnd_u, &exe, &cls, fs_suspended);
    }

    if exe_changed {
        coord.kbd_remapper().update_foreground_process(&exe);
        coord.mouse_remapper().update_foreground_process(&exe);
        let _ = coord.hotkeys().update_foreground_process(&exe);
    }
}

#[inline]
fn coord_aux_key(coord: &P1RuntimeCoordinator) -> usize {
    coord as *const P1RuntimeCoordinator as usize
}

fn load_remote_settings_from_store(cfg: &t3k_config::ConfigStore) -> t3k_hooks::RemoteMasterSettings {
    let rb = cfg.get_value("/remote_boost");
    let legacy_cls = cfg.get_value("/remote/targetClasses");
    let plugin_en = cfg
        .get_value("/plugins/remote_boost/enabled")
        .or_else(|| cfg.get_value("/plugins/remote/enabled"))
        .and_then(|v| v.as_bool());
    t3k_hooks::RemoteMasterSettings::from_config_values(rb.as_ref(), legacy_cls.as_ref(), plugin_en)
}

pub(crate) fn remote_runtime_for(coord: &P1RuntimeCoordinator) -> Arc<Mutex<RemoteMasterRuntimeState>> {
    let key = coord_aux_key(coord);
    let mut map = aux_runtime().remote_runtimes.lock().unwrap_or_else(|p| p.into_inner());
    Arc::clone(map.entry(key).or_insert_with(|| {
        let mut st = RemoteMasterRuntimeState::default();
        st.engine.update_settings(load_remote_settings_from_store(coord.config_store()));
        Arc::new(Mutex::new(st))
    }))
}

fn hotkey_pause_for(coord: &P1RuntimeCoordinator) -> Arc<t3k_hooks::HotkeyPauseAggregator> {
    let key = coord_aux_key(coord);
    let mut map = aux_runtime().hotkey_pauses.lock().unwrap_or_else(|p| p.into_inner());
    Arc::clone(map.entry(key).or_insert_with(|| Arc::new(t3k_hooks::HotkeyPauseAggregator::new())))
}

fn push_muted_flags_if_changed(
    coord: &P1RuntimeCoordinator,
    st: &mut RemoteMasterRuntimeState,
    fullscreen: bool,
    remote: bool,
) {
    let bits = st.window_kit.sync_muted_flags(fullscreen, remote);
    if st.last_pushed_muted_flags == bits {
        return;
    }
    st.last_pushed_muted_flags = bits;
    if coord.registry().resident_pid(ResidentRole::OverlayHost).is_none() {
        return;
    }
    let recording =
        (bits & crate::window_manager_ctrl::lifecycle::WINDOW_KIT_MUTED_BIT_RECORDING) != 0;
    let payload = json!({
        "flags": bits, "fullscreen": fullscreen, "remote": remote, "recording": recording
    });
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd("windowManager", "setMutedFlags", payload),
        OutboundPriority::ControlHigh,
    );
}

/// 接线 `KeyboardHookEngine` 原生录键 (`hotkey:nativeKeyCaptured`)、`RemoteMasterEngine` 与 `WM_HOTKEY` 健康探针。
pub(crate) fn wire_native_capture_and_remote_hooks(coord: &Arc<P1RuntimeCoordinator>) {
    let rt = remote_runtime_for(coord);
    let reg_cap = Arc::clone(coord.registry());
    coord.keyboard_hook().set_native_capture_callback(Some(Arc::new(move |combo| {
        if combo != "Win" && t3k_hooks::HotkeyDef::from_str_def(&combo).is_none() {
            t3k_warn!("KeyboardHook 原生录键丢弃非法热键: raw={combo}");
            return;
        }
        let reg_bg = Arc::clone(&reg_cap);
        let _ = thread::Builder::new().name("t3k-native-key-cap".into()).spawn(move || {
            let _ = reg_bg.send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::event("settings", "hotkey:nativeKeyCaptured", json!({ "hotkey": combo })),
                OutboundPriority::ControlHigh,
            );
        });
    })));

    let rt_hook = Arc::clone(&rt);
    coord.keyboard_hook().set_remote_master_interceptor(Some(Arc::new(move |ev| {
        let Ok(mut st) = rt_hook.try_lock() else { return false };
        if !st.engine.settings().enabled || !st.engine.is_remote_foreground() {
            return false;
        }
        let act_hwnd = st.engine.active_hwnd();
        let fg_now = unsafe { GetForegroundWindow().0 as usize };
        if act_hwnd != 0 && fg_now != 0 && fg_now != act_hwnd {
            st.engine.reset_transient_key_state();
            return false;
        }
        let ctx = t3k_hooks::RemoteKeyEvalContext {
            vk_code: ev.vk_code, scan_code: ev.scan_code, is_key_up: ev.is_key_up,
            is_injected: ev.is_injected, ll_flags: ev.ll_flags,
            live_logical_mod_mask: ev.live_logical_mod_mask,
            now_tick_ms: ev.now_tick_ms, bypass_injected_for_test: false,
        };
        match st.engine.evaluate_low_level_key(&ctx) {
            t3k_hooks::RemoteTunnelKeyAction::PassThrough => false,
            t3k_hooks::RemoteTunnelKeyAction::ConsumeAndEmergencyFlush => {
                drop(st);
                let _ = thread::Builder::new().name("t3k-remote-flush".into()).spawn(|| {
                    let _ = input_exec::execute_emergency_modifier_flush();
                });
                true
            }
            t3k_hooks::RemoteTunnelKeyAction::TunnelPostToForeground {
                msg, vk, scan_code, is_extended, is_key_up, is_alt_down,
            } => {
                let target = if act_hwnd != 0 { act_hwnd } else { fg_now };
                drop(st);
                t3k_hooks::post_key_to_remote_target(target, msg, vk, scan_code, is_extended, is_key_up, is_alt_down);
                true
            }
            t3k_hooks::RemoteTunnelKeyAction::PassThroughAndReleaseRemoteWin => {
                let target = if act_hwnd != 0 { act_hwnd } else { fg_now };
                drop(st);
                t3k_hooks::post_key_to_remote_target(target, 0x0101, t3k_hooks::constants::VK_LWIN, 0x5B, true, true, false);
                false
            }
        }
    })));

    let weak_c = Arc::downgrade(coord);
    crate::message_loop::register_wm_hotkey_health_probe(
        coord.hotkeys(),
        Arc::new(move || {
            if let Some(c) = weak_c.upgrade() {
                let _ = ensure_input_hooks_healthy_on_external_trigger(&c);
            }
        }),
    );

    // 注入键盘映射真实外部程序启动器（供 keyboardRemapper.testLaunchProgram 真实试跑）
    coord
        .kbd_remapper()
        .set_launch_program_handler(Arc::new(input_exec::try_launch_program_spec));
}

/// 从 `ConfigStore` 热同步 `RemoteMasterEngine` 配置（并在关闭时立刻恢复输入法与热键挂起态）。
pub(crate) fn sync_remote_master_from_config(coord: &P1RuntimeCoordinator) {
    let settings = load_remote_settings_from_store(coord.config_store());
    let (ime_work, fs) = {
        let rt = remote_runtime_for(coord);
        let mut st = rt.lock().unwrap_or_else(|p| p.into_inner());
        let was_remote = st.engine.is_remote_foreground();
        let prev_hwnd = st.engine.active_hwnd();
        st.engine.update_settings(settings.clone());
        if !settings.enabled && (was_remote || st.engine.is_ime_sanitized()) {
            let tr = t3k_hooks::RemoteForegroundTransition {
                is_remote: false,
                prev_is_remote: was_remote,
                gained_or_switched_hwnd: None,
                lost_prev_hwnd: Some(prev_hwnd),
                was_raw_input: false,
                classification: t3k_hooks::RemoteClientClassification::NotRemote,
                active_process: String::new(),
            };
            let work = st.engine.begin_ime_transition(&tr);
            let fs = (coord.arbitrator().context_bits()
                & t3k_hooks::input_context_bits::FULLSCREEN)
                != 0;
            push_muted_flags_if_changed(coord, &mut st, fs, false);
            (work, Some(fs))
        } else {
            (t3k_hooks::RemoteImeWork::None, None)
        }
    };
    if fs.is_some() {
        let _ = t3k_hooks::execute_remote_ime_work(ime_work, &t3k_hooks::Win32ImeLayoutBackend);
        let _ = coord.hotkeys().set_remote_suspended(false);
    }
}

/// 驱动 `RemoteMasterEngine`（22 进程 / 11 类名 / WSLg & DWM Cloaked / `0409` 切窗还原）并增量推送 `setMutedFlags`。
pub(crate) fn poll_remote_master_and_sync_muted(
    coord: &P1RuntimeCoordinator,
    hwnd: usize,
    exe: &str,
    cls: &str,
    fs_suspended: bool,
) {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, GetWindowTextW, IsIconic, IsWindowVisible};

    let (visible, iconic, cloaked, width_px, height_px, title) = if hwnd != 0 {
        let h = HWND(hwnd as *mut c_void);
        let vis = unsafe { IsWindowVisible(h).as_bool() };
        let ico = unsafe { IsIconic(h).as_bool() };
        let clk = u32::from(vis && !ico && t3k_hooks::is_hwnd_cloaked(h));
        let mut rc = RECT::default();
        let (w, ht) = if unsafe { GetWindowRect(h, &mut rc).is_ok() } {
            (rc.right - rc.left, rc.bottom - rc.top)
        } else {
            (0, 0)
        };
        let mut tbuf = [0u16; 128];
        let tlen = unsafe { GetWindowTextW(h, &mut tbuf) };
        let title_str = if tlen > 0 { String::from_utf16_lossy(&tbuf[..tlen as usize]) } else { String::new() };
        (vis, ico, clk, w, ht, title_str)
    } else {
        (false, false, 0, 0, 0, String::new())
    };

    let (tr, ime_work) = {
        let rt = remote_runtime_for(coord);
        let mut st = rt.lock().unwrap_or_else(|p| p.into_inner());
        let probe = t3k_hooks::RemoteWindowProbe {
            process_image_path: exe,
            class_name: cls,
            window_title: &title,
            visible,
            iconic,
            dwm_cloaked: cloaked,
            on_current_virtual_desktop: cloaked == 0,
            width_px,
            height_px,
        };
        let tr = st.engine.on_foreground_changed_with_hwnd(hwnd, &probe);
        let ime_work = st.engine.begin_ime_transition(&tr);
        push_muted_flags_if_changed(coord, &mut st, fs_suspended, tr.is_remote);
        (tr, ime_work)
    };
    // 严格释锁后执行跨窗口 IME / TSF COM 调用，彻底消除持锁期间键盘钩子 try_lock 竞争与 Rule-R4 风险
    if let Some(snap) =
        t3k_hooks::execute_remote_ime_work(ime_work, &t3k_hooks::Win32ImeLayoutBackend)
    {
        let rt = remote_runtime_for(coord);
        let mut st = rt.lock().unwrap_or_else(|p| p.into_inner());
        st.engine.commit_ime_captured_snapshot(snap);
    }

    let _ = coord.hotkeys().set_remote_suspended(tr.is_remote);
    if tr.lost_prev_hwnd.is_some() && tr.prev_is_remote {
        let _ = ensure_input_hooks_healthy_on_focus_restore(coord);
    }
}

pub(crate) fn build_remote_settings_json(coord: &P1RuntimeCoordinator) -> Value {
    let rt = remote_runtime_for(coord);
    let st = rt.lock().unwrap_or_else(|p| p.into_inner());
    serde_json::to_value(st.engine.settings()).unwrap_or_else(|_| json!({}))
}

pub(crate) fn update_remote_settings_from_rpc(
    coord: &P1RuntimeCoordinator,
    sync: &t3k_config::ConfigDomainSyncBridge,
    comp: &crate::compliance_guard::ComplianceGuard,
    payload: &Value,
) -> Result<Value, t3k_extension_sdk::RpcError> {
    use t3k_extension_sdk::RpcError;
    if !payload.is_object() {
        return Err(RpcError::new("INVALID_PARAMS", "invalid remote settings payload"));
    }
    if let Err(err) = comp.check_write_pointer("/remote_boost") {
        comp.record_audit("remote.updateSettings", "/remote_boost", err.error_code(), "L2");
        return Err(RpcError::new(err.error_code(), err.to_string()));
    }
    if let Some(raw_em) = payload.get("emergencyShortcut") {
        let Some(em_str) = raw_em.as_str() else {
            return Err(RpcError::new("INVALID_EMERGENCY_SHORTCUT", "emergencyShortcut must be string"));
        };
        if !em_str.trim().is_empty() && !t3k_hooks::parse_emergency_shortcut(em_str).valid {
            return Err(RpcError::new("INVALID_EMERGENCY_SHORTCUT", format!("unsafe or invalid emergencyShortcut: {em_str}")));
        }
    }

    let mut cur = serde_json::to_value(load_remote_settings_from_store(coord.config_store())).unwrap_or_else(|_| json!({}));
    crate::settings_compat_rpc::deep_merge_json(&mut cur, payload);
    let next_settings: t3k_hooks::RemoteMasterSettings = serde_json::from_value(cur.clone()).unwrap_or_default();

    coord.config_store().set_value("/remote_boost", cur.clone()).map_err(|e| RpcError::new("CONFIG_SET_FAILED", e))?;
    let _ = coord.config_store().set_value("/plugins/remote_boost/enabled", json!(next_settings.enabled));
    let _ = coord.config_store().set_value("/plugins/remote/enabled", json!(next_settings.enabled));
    sync.on_config_key_changed("/remote_boost");
    comp.record_audit("remote.updateSettings", "/remote_boost", "ok", "L2");
    sync_remote_master_from_config(coord);

    if coord.registry().resident_pid(ResidentRole::GpuiHost).is_some() {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event("remote", "remote:stateChanged", json!({ "enabled": next_settings.enabled })),
            OutboundPriority::Normal,
        );
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event("plugins", "plugins:changed", json!({ "id": "remote_boost", "enabled": next_settings.enabled })),
            OutboundPriority::Normal,
        );
    }
    let mut resp = cur;
    if let Some(obj) = resp.as_object_mut() {
        obj.insert("ok".into(), json!(true));
        obj.insert("success".into(), json!(true));
    }
    Ok(resp)
}

pub(crate) fn build_remote_state_json(coord: &P1RuntimeCoordinator, caps: &t3k_system::RuntimeCapabilitiesHub) -> Value {
    let snap = caps.snapshot();
    let rt = remote_runtime_for(coord);
    let st = rt.lock().unwrap_or_else(|p| p.into_inner());
    let settings = st.engine.settings();
    let is_fg = st.engine.is_remote_foreground();
    let active_proc = st.engine.active_process().to_string();
    let ime_sanitized = st.engine.is_ime_sanitized();
    let active_preset = match st.engine.active_classification() {
        t3k_hooks::RemoteClientClassification::StandardRemote => "standard",
        t3k_hooks::RemoteClientClassification::RawInputRemote => "raw_input",
        t3k_hooks::RemoteClientClassification::NotRemote => "",
    };
    json!({
        "enabled": settings.enabled, "isRemoteForeground": is_fg, "remoteActive": is_fg,
        "activeProcess": active_proc, "detectedApp": active_proc, "activePreset": active_preset,
        "rescueCombo": settings.emergency_shortcut, "imeSanitized": ime_sanitized, "imeEnforced": ime_sanitized,
        "hotkeyTunnelEnabled": settings.hotkey_tunnel_enabled, "emergencyFlushEnabled": settings.emergency_flush_enabled,
        "doubleRightCtrlTrigger": settings.double_right_ctrl_trigger, "imeSanitizerEnabled": settings.ime_sanitizer_enabled,
        "isRemoteSession": snap.is_remote_session, "renderTier": snap.render_tier.as_str(),
    })
}

/// 处理 `hotkey.setPaused` RPC：多调用方引用计数归并 + 原生录键通道 + 鼠标钩子与 WindowKit 录制静音联动。
pub(crate) fn handle_hotkey_set_paused_rpc(coord: &P1RuntimeCoordinator, payload: &Value) -> Value {
    let paused = payload.get("paused").and_then(Value::as_bool).unwrap_or(false);
    let native_capture = paused && payload.get("nativeCapture").and_then(Value::as_bool).unwrap_or(false);
    let allow_system_combos = native_capture && payload.get("allowSystemCombos").and_then(Value::as_bool).unwrap_or(false);
    let pause_mouse_hooks = payload.get("pauseMouseHooks").and_then(Value::as_bool).unwrap_or(paused);
    let source_id = payload
        .get("source").or_else(|| payload.get("caller")).or_else(|| payload.get("origin"))
        .and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if payload.get("nativeCapture").is_some() || payload.get("allowSystemCombos").is_some() || payload.get("pauseMouseHooks").is_some() {
                "settings"
            } else {
                "capture_binding_popup"
            }
        });

    let (eff, active_sources) = hotkey_pause_for(coord).update_source(
        source_id,
        t3k_hooks::HotkeyPauseState { paused, native_capture, allow_system_combos, pause_mouse_hooks },
    );

    coord.arbitrator().set_context_bit(t3k_hooks::input_context_bits::UI_RECORDING_HOTKEY, eff.paused);
    let summary = coord.hotkeys().set_paused(eff.paused);
    coord.keyboard_hook().set_native_capture_active(eff.native_capture, eff.allow_system_combos, monotonic_ms());
    coord.mouse_hook().set_paused(eff.pause_mouse_hooks);

    {
        let rt = remote_runtime_for(coord);
        let mut st = rt.lock().unwrap_or_else(|p| p.into_inner());
        let bits = st.window_kit.set_recording_muted(eff.pause_mouse_hooks);
        if st.last_pushed_muted_flags != bits {
            st.last_pushed_muted_flags = bits;
            if coord.registry().resident_pid(ResidentRole::OverlayHost).is_some() {
                let fs =
                    (bits & crate::window_manager_ctrl::lifecycle::WINDOW_KIT_MUTED_BIT_FULLSCREEN)
                        != 0;
                let rem =
                    (bits & crate::window_manager_ctrl::lifecycle::WINDOW_KIT_MUTED_BIT_REMOTE)
                        != 0;
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd("windowManager", "setMutedFlags", json!({
                        "flags": bits, "fullscreen": fs, "remote": rem, "recording": eff.pause_mouse_hooks,
                    })),
                    OutboundPriority::ControlHigh,
                );
            }
        }
    }

    json!({
        "success": true, "paused": coord.hotkeys().is_paused(),
        "nativeCapture": eff.native_capture, "allowSystemCombos": eff.allow_system_combos,
        "pauseMouseHooks": eff.pause_mouse_hooks, "activeSources": active_sources,
        "attempted": summary.attempted, "recovered": summary.recovered,
    })
}

pub(crate) fn ensure_input_hooks_healthy_on_external_trigger(coord: &P1RuntimeCoordinator) -> bool {
    let Ok(mut slot) = coord.input_hook_thread_mutex().try_lock() else { return true };
    let Some(ref mut thread_handle) = *slot else { return false };
    thread_handle.ensure_healthy_on_external_trigger(t3k_hooks::constants::DEFAULT_EXTERNAL_STALE_THRESHOLD_MS)
}

pub(crate) fn ensure_input_hooks_healthy_on_focus_restore(coord: &P1RuntimeCoordinator) -> bool {
    let Ok(mut slot) = coord.input_hook_thread_mutex().try_lock() else { return true };
    let Some(ref mut thread_handle) = *slot else { return false };
    thread_handle.ensure_healthy_on_focus_restore()
}

pub(crate) fn cleanup_coordinator_aux_state(coord: &P1RuntimeCoordinator) {
    let key = coord_aux_key(coord);
    if let Ok(mut map) = aux_runtime().remote_runtimes.lock() { map.remove(&key); }
    if let Ok(mut map) = aux_runtime().hotkey_pauses.lock() { map.remove(&key); }
    super::hot_corner::cleanup_hot_corner_hover_extra(coord);
    crate::message_loop::unregister_wm_hotkey_health_probe(coord.hotkeys());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings_compat_rpc::tests::make_test_root;

    #[test]
    fn remote_get_state_and_update_settings_reflect_real_22_process_engine() {
        let root = make_test_root("RemoteBoostE2E");
        let coord = root.coordinator();

        let init_state = root.dispatch_rpc(RpcRequest {
            method: "remote.getState".into(), trace_id: "rb-1".into(), payload: json!({}),
        }).data.unwrap();
        assert_eq!(init_state["enabled"], json!(false));
        assert_eq!(init_state["isRemoteForeground"], json!(false));
        assert_eq!(init_state["remoteActive"], json!(false));
        assert_eq!(init_state["rescueCombo"], json!("Ctrl+Alt+Backspace"));

        let init_cfg = root.dispatch_rpc(RpcRequest {
            method: "remote.getSettings".into(), trace_id: "rb-2".into(), payload: json!({}),
        }).data.unwrap();
        assert_eq!(init_cfg["enabled"], json!(false));
        assert_eq!(init_cfg["targetProcesses"].as_array().unwrap().len(), 22);
        assert_eq!(init_cfg["targetClasses"].as_array().unwrap().len(), 11);

        let upd = root.dispatch_rpc(RpcRequest {
            method: "remote.updateSettings".into(), trace_id: "rb-3".into(),
            payload: json!({ "enabled": true, "doubleRightCtrlTrigger": true }),
        });
        assert!(upd.ok);

        {
            let rt = remote_runtime_for(&coord);
            let mut st = rt.lock().unwrap();
            let probe = t3k_hooks::RemoteWindowProbe {
                process_image_path: r"C:\Program Files\RustDesk\RustDesk.exe",
                class_name: "RustDesk", window_title: "RustDesk",
                visible: true, iconic: false, dwm_cloaked: 0, on_current_virtual_desktop: true,
                width_px: 1920, height_px: 1080,
            };
            let tr = st.engine.on_foreground_changed_with_hwnd(0x4242, &probe);
            assert!(tr.is_remote);
            push_muted_flags_if_changed(&coord, &mut st, false, tr.is_remote);
            assert_eq!(
                st.window_kit.muted_flags()
                    & crate::window_manager_ctrl::lifecycle::WINDOW_KIT_MUTED_BIT_REMOTE,
                crate::window_manager_ctrl::lifecycle::WINDOW_KIT_MUTED_BIT_REMOTE
            );
        }
        let _ = coord.hotkeys().set_remote_suspended(true);
        assert!(coord.hotkeys().is_remote_suspended());

        let live_state = root.dispatch_rpc(RpcRequest {
            method: "remote.getState".into(), trace_id: "rb-4".into(), payload: json!({}),
        }).data.unwrap();
        assert_eq!(live_state["enabled"], json!(true));
        assert_eq!(live_state["isRemoteForeground"], json!(true));
        assert_eq!(live_state["remoteActive"], json!(true));
        assert_eq!(live_state["activeProcess"], json!("RustDesk.exe"));
        assert_eq!(live_state["detectedApp"], json!("RustDesk.exe"));
        assert_eq!(live_state["activePreset"], json!("standard"));
        assert_eq!(live_state["doubleRightCtrlTrigger"], json!(true));
    }

    #[test]
    fn hotkey_set_paused_rpc_refcounts_sources_and_drives_native_capture() {
        let root = make_test_root("SetPausedRefCount");
        let coord = root.coordinator();
        coord.keyboard_hook().set_native_capture_allow_external_fg_for_test(true);

        let r1 = root.dispatch_rpc(RpcRequest {
            method: "hotkey.setPaused".into(), trace_id: "sp-1".into(),
            payload: json!({ "paused": true, "nativeCapture": true, "allowSystemCombos": false, "pauseMouseHooks": true }),
        }).data.unwrap();
        assert_eq!((&r1["paused"], &r1["nativeCapture"], &r1["pauseMouseHooks"], &r1["activeSources"]), (&json!(true), &json!(true), &json!(true), &json!(1)));
        assert!(coord.keyboard_hook().is_native_capture_active());
        assert!(coord.mouse_hook().is_paused());

        let r2 = root.dispatch_rpc(RpcRequest {
            method: "hotkey.setPaused".into(), trace_id: "sp-2".into(), payload: json!({ "paused": true }),
        }).data.unwrap();
        assert_eq!(r2["activeSources"], json!(2));

        let r3 = root.dispatch_rpc(RpcRequest {
            method: "hotkey.setPaused".into(), trace_id: "sp-3".into(), payload: json!({ "paused": false }),
        }).data.unwrap();
        assert_eq!((&r3["paused"], &r3["nativeCapture"], &r3["activeSources"]), (&json!(true), &json!(true), &json!(1)));
        assert!(coord.hotkeys().is_paused());

        let r4 = root.dispatch_rpc(RpcRequest {
            method: "hotkey.setPaused".into(), trace_id: "sp-4".into(),
            payload: json!({ "paused": false, "nativeCapture": false, "allowSystemCombos": false, "pauseMouseHooks": false }),
        }).data.unwrap();
        assert_eq!((&r4["paused"], &r4["nativeCapture"], &r4["activeSources"]), (&json!(false), &json!(false), &json!(0)));
        assert!(!coord.hotkeys().is_paused());
        assert!(!coord.mouse_hook().is_paused());
    }

    #[test]
    fn foreground_guard_cache_skips_redundant_kernel_probes_while_tracking_geometry() {
        assert!(!should_reprobe_foreground_guard(true, true, 100));
        assert!(!should_reprobe_foreground_guard(true, true, 399));
        assert!(should_reprobe_foreground_guard(true, true, 400));
        assert!(should_reprobe_foreground_guard(false, true, 10));
        assert!(should_reprobe_foreground_guard(true, false, 10));
    }
}
