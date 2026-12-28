//! 独立高优先级 MMCSS + DirectComposition 局部滞回 DXGI Flip SwapChain 手势渲染引擎 (`engine_dcomp.rs`)。
//!
//! 1:1 复刻原正式版 `v1.7.25` (`src/gesture/GestureTrailOverlay.cpp`) 的高负载无卡段架构：
//! 1. **独立 OS 渲染线程 (`t3k-gesture-render`)**：永久 `THREAD_PRIORITY_HIGHEST`，活跃绘制/淡出期
//!    动态挂载 Windows MMCSS (`DisplayPostProcessing` / `Games`, `AVRT_PRIORITY_HIGH`) + `timeBeginPeriod(1)`，
//!    退回闲置即刻释放（0% CPU、0 功耗负担）；
//! 2. **零主循环排队**：P3 高优 IPC 读线程收到 `gesture.*` 指令后直写状态并 `SetEvent(wake_event)`，
//!    完全绕开 P3 主 UI 消息循环；
//! 3. **DirectComposition GPU 硬件直通**：独立 `WS_EX_NOREDIRECTIONBITMAP` 窗口 (`vw-1, vh-1` + `NonRudeHWND`)
//!    + `trail_visual` (局部滞回 `IDXGISwapChain1` 离屏原子切换，0 `ResizeBuffers` 闪白)
//!    + `toast_visual` (独立双缓冲 `IDCompositionSurface` + `SetOffsetX/Y` 零 `SetWindowPos` 定位)
//!    + `IDCompositionEffectGroup` 0 重绘硬件淡出，失败平滑自动回退至 GDI Layered；
//! 4. **CPU 100% 满载跟手保障**：活跃绘制态每帧采样 `GetCursorPos` + `gesture_should_interpolate_cursor_tip`，
//!    即便跨进程管道因满载短暂抖动，高优 MMCSS 线程仍直追物理光标尖端 GPU 连续绘制，永不断线卡段！

use std::collections::VecDeque;
use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use t3k_gesture::{
    DEFAULT_PULSE_FADE_MS, DEFAULT_PULSE_HOLD_MS, DEFAULT_TRAIL_FADE_HOLD_MS,
    DEFAULT_TRAIL_FADE_OUT_MS, SPEECHLESS_FADE_HOLD_MS, SPEECHLESS_FADE_OUT_MS, ScreenRect,
    TrackPoint, compute_fullscreen_avoidance_span, compute_gesture_hud_center, gesture_fade_alpha,
    gesture_fade_should_finish, gesture_should_interpolate_cursor_tip,
    gesture_success_pulse_intensity, is_gesture_speechless_marker,
    should_show_gesture_result_toast,
};
use t3k_graphics::{PointF, RectI, SharedGpuContext};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::memory::{
    close_low_memory_notification, create_low_memory_notification, query_low_memory_notification,
    trim_working_set_guarded,
};
use windows::Win32::Foundation::{
    CloseHandle, FreeLibrary, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmFlush, DwmSetWindowAttribute,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LoadLibraryW,
};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, SetEvent, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetSystemMetrics, HTTRANSPARENT, HWND_TOPMOST, IsWindow, IsWindowVisible, MA_NOACTIVATE, MSG,
    MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    RegisterClassExW, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
    SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetPropW, SetWindowDisplayAffinity, SetWindowPos,
    ShowWindow, TranslateMessage, WDA_NONE, WINDOW_EX_STYLE, WM_CLOSE, WM_DISPLAYCHANGE,
    WM_DPICHANGED, WM_ERASEBKGND, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WM_QUIT, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, s};

use crate::native_win::{
    ensure_layered_popup_window, hide_native_window, now_epoch_ms, present_layered_d2d_window,
};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::gesture_hotzone::dcomp_compositor::{
    DCompCompositorState, DeferredTrailCleanup, GESTURE_OVERLAY_EXCLUDE_FROM_CAPTURE,
    clamp_layered_fallback_rect_avoiding_fullscreen,
    normalize_gesture_compositor_overlay_ex_style, normalize_gesture_layered_fallback_ex_style,
};
use crate::overlays::gesture_hotzone::pacer::{NativeGesturePacer, PacerPhase};
use crate::overlays::gesture_hotzone::trail_render::{
    GestureTrailVisualStyle, draw_hud_card_v1725, draw_trail_geometry_v1725, resolve_trail_rgb,
};
use crate::render::d2d::SharedGraphics;
use crate::surface_host::{mark_layered_window_visible, mark_window_hidden};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_GESTURE_DCOMP_OVERLAY: &str = "Tools3000_GestureOverlay";

const MAX_TRAIL_POINTS: usize = 4096;
const IDLE_SURFACE_RELEASE_DELAY: Duration = Duration::from_secs(15);
const STALE_DRAWING_WATCHDOG_MS: u64 = 10_000;

static LOW_MEMORY_SIGNAL_EPOCH: AtomicU64 = AtomicU64::new(0);
static TRIM_MEMORY_SIGNAL_EPOCH: AtomicU64 = AtomicU64::new(0);
static OBSERVERS_INSTALLED: OnceLock<()> = OnceLock::new();

/// 读取硬件分档后的阶段 2 合成器空闲释放阈值（8GB=15s / 16GB=25s / 32GB+=45s）。
#[inline]
pub fn current_compositor_idle_release_delay() -> Duration {
    Duration::from_millis(
        crate::ipc_dispatch::overlay_compositor_idle_release_ms().clamp(1_000, 120_000),
    )
}

/// 读取当前全局低内存通知代际序号。
#[inline]
pub fn current_low_memory_epoch() -> u64 {
    LOW_MEMORY_SIGNAL_EPOCH.load(Ordering::Acquire)
}

/// 按消费端独立代际检查是否收到新的低内存通知（绝不吞掉其他线程/模块待消费的低内存信号）。
#[inline]
pub fn consume_low_memory_epoch(last_seen: &mut u64) -> bool {
    let cur = LOW_MEMORY_SIGNAL_EPOCH.load(Ordering::Acquire);
    if cur > *last_seen {
        *last_seen = cur;
        true
    } else {
        false
    }
}

/// 读取当前全局主动清理内存通知代际序号。
#[inline]
pub fn current_trim_memory_epoch() -> u64 {
    TRIM_MEMORY_SIGNAL_EPOCH.load(Ordering::Acquire)
}

/// 按消费端独立代际检查是否收到新的主动清理内存信号（避免多线程重复 `swap` 互相吞掉信号）。
#[inline]
pub fn consume_trim_memory_epoch(last_seen: &mut u64) -> bool {
    let cur = TRIM_MEMORY_SIGNAL_EPOCH.load(Ordering::Acquire);
    if cur > *last_seen {
        *last_seen = cur;
        true
    } else {
        false
    }
}

/// 进程级一次性安装 `T3kLowMemObserver` 低内存观察线程与设置页 `trimMemoryRequested` / `resourceProfile` 回调。
pub fn ensure_memory_governance_observers_installed() {
    OBSERVERS_INSTALLED.get_or_init(|| {
        crate::ipc_dispatch::register_trim_memory_hook(Arc::new(|| {
            TRIM_MEMORY_SIGNAL_EPOCH.fetch_add(1, Ordering::AcqRel);
            GestureRenderEngine::global().request_stage2_release();
            crate::ipc_dispatch::wake_main_ui_thread();
        }));
        crate::ipc_dispatch::register_resource_profile_hook(Arc::new(|_snap| {
            GestureRenderEngine::global().wake();
            crate::ipc_dispatch::wake_main_ui_thread();
        }));

        if let Some(low_mem_raw) = create_low_memory_notification() {
            let _ = thread::Builder::new()
                .name("T3kLowMemObserver".to_string())
                .spawn(move || {
                    let h = HANDLE(low_mem_raw as usize as *mut c_void);
                    loop {
                        let wait_res = unsafe { WaitForSingleObject(h, u32::MAX) };
                        if wait_res.0 != 0 {
                            break;
                        }
                        LOW_MEMORY_SIGNAL_EPOCH.fetch_add(1, Ordering::AcqRel);
                        t3k_info!(
                            "[INFO] T3kLowMemObserver signaled: triggering stage 2 GPU release and waking main UI thread"
                        );
                        GestureRenderEngine::global().request_stage2_release();
                        crate::ipc_dispatch::wake_main_ui_thread();

                        // 电平退避：若系统仍处于低内存持续状态，5s 间隔检查直到水位回落，严防自旋空转
                        while query_low_memory_notification(low_mem_raw) {
                            thread::sleep(Duration::from_secs(5));
                        }
                    }
                    close_low_memory_notification(low_mem_raw);
                });
        }
    });
}

/// 阶段 2 闲置/低内存冷路径释放：释放合成器全部表面与对象，联动 `SharedGpuContext::release_idle_devices_if_unused()`
/// 使 D3D11/D2D/DComp COM 引用计数归 0，并调用静默水位守卫冷路径 `trim_working_set_guarded(false, false)` (HDD 零换页)。
fn release_idle_compositor_and_trim_cold_path(
    compositor: &mut Option<DCompCompositorState>,
    gfx: &SharedGraphics,
    low_memory: bool,
) {
    if let Some(mut c) = compositor.take() {
        c.release_surfaces_and_trim();
        drop(c);
    }
    gfx.invalidate_dc_target();
    let released_gpu = SharedGpuContext::global().release_idle_devices_if_unused();
    let trimmed = trim_working_set_guarded(false, false);
    t3k_info!(
        "[INFO] GestureRenderEngine stage-2 release: low_memory={} gpu_devices_zeroed={} ws_trimmed={}",
        low_memory,
        released_gpu,
        trimmed
    );
}

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

/// 动态挂载 Windows MMCSS 实时图形调度服务 (`avrt.dll`)，闲置态 0 占用。
struct ScopedMmcss {
    avrt_mod: windows::Win32::Foundation::HMODULE,
    set_fn: Option<unsafe extern "system" fn(*const u16, *mut u32) -> HANDLE>,
    revert_fn: Option<unsafe extern "system" fn(HANDLE) -> i32>,
    set_prio_fn: Option<unsafe extern "system" fn(HANDLE, i32) -> i32>,
    winmm_mod: windows::Win32::Foundation::HMODULE,
    time_begin_fn: Option<unsafe extern "system" fn(u32) -> u32>,
    time_end_fn: Option<unsafe extern "system" fn(u32) -> u32>,
    active_task: HANDLE,
    timer_period_active: bool,
}

impl ScopedMmcss {
    fn new() -> Self {
        unsafe {
            let avrt_name = to_wide_null("avrt.dll");
            let avrt_mod = LoadLibraryW(PCWSTR(avrt_name.as_ptr())).unwrap_or_default();
            let (set_fn, revert_fn, set_prio_fn) = if !avrt_mod.is_invalid() && !avrt_mod.0.is_null() {
                (
                    GetProcAddress(avrt_mod, s!("AvSetMmThreadCharacteristicsW")).map(|f| {
                        std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            unsafe extern "system" fn(*const u16, *mut u32) -> HANDLE,
                        >(f)
                    }),
                    GetProcAddress(avrt_mod, s!("AvRevertMmThreadCharacteristics")).map(|f| {
                        std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            unsafe extern "system" fn(HANDLE) -> i32,
                        >(f)
                    }),
                    GetProcAddress(avrt_mod, s!("AvSetMmThreadPriority")).map(|f| {
                        std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            unsafe extern "system" fn(HANDLE, i32) -> i32,
                        >(f)
                    }),
                )
            } else {
                (None, None, None)
            };

            let winmm_name = to_wide_null("winmm.dll");
            let winmm_mod = LoadLibraryW(PCWSTR(winmm_name.as_ptr())).unwrap_or_default();
            let (time_begin_fn, time_end_fn) = if !winmm_mod.is_invalid() && !winmm_mod.0.is_null() {
                (
                    GetProcAddress(winmm_mod, s!("timeBeginPeriod")).map(|f| {
                        std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            unsafe extern "system" fn(u32) -> u32,
                        >(f)
                    }),
                    GetProcAddress(winmm_mod, s!("timeEndPeriod")).map(|f| {
                        std::mem::transmute::<
                            unsafe extern "system" fn() -> isize,
                            unsafe extern "system" fn(u32) -> u32,
                        >(f)
                    }),
                )
            } else {
                (None, None)
            };

            Self {
                avrt_mod,
                set_fn,
                revert_fn,
                set_prio_fn,
                winmm_mod,
                time_begin_fn,
                time_end_fn,
                active_task: HANDLE::default(),
                timer_period_active: false,
            }
        }
    }

    fn enter(&mut self) {
        if !self.timer_period_active
            && let Some(begin_fn) = self.time_begin_fn
            && unsafe { begin_fn(1) } == 0
        {
            self.timer_period_active = true;
        }
        if !self.active_task.is_invalid() && !self.active_task.0.is_null() {
            return;
        }
        let Some(set_fn) = self.set_fn else {
            return;
        };
        let mut idx = 0u32;
        let primary = to_wide_null("DisplayPostProcessing");
        let mut h = unsafe { set_fn(primary.as_ptr(), &mut idx) };
        if h.is_invalid() || h.0.is_null() {
            idx = 0;
            let fallback = to_wide_null("Games");
            h = unsafe { set_fn(fallback.as_ptr(), &mut idx) };
        }
        if !h.is_invalid() && !h.0.is_null() {
            self.active_task = h;
            if let Some(prio_fn) = self.set_prio_fn {
                // AVRT_PRIORITY_HIGH = 1
                unsafe {
                    let _ = prio_fn(h, 1);
                }
            }
        }
    }

    fn leave(&mut self) {
        if !self.active_task.is_invalid() && !self.active_task.0.is_null() {
            if let Some(revert_fn) = self.revert_fn {
                unsafe {
                    let _ = revert_fn(self.active_task);
                }
            }
            self.active_task = HANDLE::default();
        }
        if self.timer_period_active {
            if let Some(end_fn) = self.time_end_fn {
                unsafe {
                    let _ = end_fn(1);
                }
            }
            self.timer_period_active = false;
        }
    }
}

impl Drop for ScopedMmcss {
    fn drop(&mut self) {
        self.leave();
        unsafe {
            if !self.avrt_mod.is_invalid() && !self.avrt_mod.0.is_null() {
                let _ = FreeLibrary(self.avrt_mod);
            }
            if !self.winmm_mod.is_invalid() && !self.winmm_mod.0.is_null() {
                let _ = FreeLibrary(self.winmm_mod);
            }
        }
    }
}

/// 下发到专属高优先级手势渲染线程的轻量指令。
#[derive(Debug, Clone)]
pub enum GestureRenderCmd {
    Configure {
        style: GestureTrailVisualStyle,
        keep_warm: bool,
    },
    Begin {
        epoch: u64,
        points: Vec<TrackPoint>,
        #[allow(dead_code)]
        code: String,
        hud_label: String,
        recognized: bool,
        style_override: Option<GestureTrailVisualStyle>,
    },
    Points {
        epoch: u64,
        points: Vec<TrackPoint>,
        #[allow(dead_code)]
        code: String,
        hud_label: String,
        recognized: bool,
        cancelled: bool,
    },
    End {
        epoch: u64,
        #[allow(dead_code)]
        code: String,
        hud_label: String,
        recognized: bool,
        cancelled: bool,
        fade_enabled: bool,
    },
    HideImmediate {
        epoch: u64,
    },
    Cancel {
        epoch: u64,
    },
    Shutdown,
}

#[derive(Default)]
struct SharedQueueState {
    cmds: VecDeque<GestureRenderCmd>,
    applied_hide_epoch: u64,
}

/// 进程级高优先级手势渲染引擎句柄（0 经过 P3 主 UI 消息循环，直达 `t3k-gesture-render` 线程）。
pub struct GestureRenderEngine {
    queue: Arc<(Mutex<SharedQueueState>, Condvar)>,
    wake_event_raw: AtomicU64,
    running: Arc<AtomicBool>,
    visible: Arc<AtomicBool>,
    /// 覆盖已入队（尚未 Commit 首帧）/ 正在绘制 / 正在淡出全生命周期，杜绝冷修剪在首帧前误打断 D2D 管线。
    active_or_pending: Arc<AtomicBool>,
    /// 低内存通知 / 设置页「立即清理内存」触发的阶段 2 立即释放信号。
    stage2_release_requested: Arc<AtomicBool>,
    /// 协调 P3 主循环冷路径 `trim_cold_path` 与独立渲染线程帧提交的零竞争互斥门禁（主循环仅 `try_lock` 绝不阻塞渲染）。
    cold_trim_gate: Arc<Mutex<()>>,
    keep_warm: Arc<AtomicBool>,
    started: AtomicBool,
    thread_handle: Mutex<Option<thread::JoinHandle<()>>>,
}

impl GestureRenderEngine {
    pub fn global() -> &'static Self {
        static INST: OnceLock<GestureRenderEngine> = OnceLock::new();
        INST.get_or_init(Self::new_unstarted)
    }

    fn new_unstarted() -> Self {
        Self {
            queue: Arc::new((Mutex::new(SharedQueueState::default()), Condvar::new())),
            wake_event_raw: AtomicU64::new(0),
            running: Arc::new(AtomicBool::new(false)),
            visible: Arc::new(AtomicBool::new(false)),
            active_or_pending: Arc::new(AtomicBool::new(false)),
            stage2_release_requested: Arc::new(AtomicBool::new(false)),
            cold_trim_gate: Arc::new(Mutex::new(())),
            keep_warm: Arc::new(AtomicBool::new(false)),
            started: AtomicBool::new(false),
            thread_handle: Mutex::new(None),
        }
    }

    /// 触发阶段 2 释放信号（销毁合成器与空闲 GPU 设备），并立即唤醒渲染线程。
    pub fn request_stage2_release(&self) {
        self.stage2_release_requested.store(true, Ordering::Release);
        self.wake();
    }

    #[allow(dead_code)]
    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Acquire)
    }

    /// 精确判定手势渲染引擎是否存在任意活跃或待提交工作（已入队未 Commit、绘制中、淡出中或窗体可见）。
    pub fn has_active_or_pending_work(&self) -> bool {
        if self.visible.load(Ordering::Acquire) || self.active_or_pending.load(Ordering::Acquire) {
            return true;
        }
        let (lock, _) = &*self.queue;
        lock.try_lock().map_or(true, |g| !g.cmds.is_empty())
    }

    /// 仅当手势渲染线程严格处于空闲（未在提交 GPU 帧且无待处理指令）时才执行冷路径修剪/退场回调；
    /// 若恰逢起笔瞬间则毫秒退让返回 `false`，彻底根除 `ClearState()`/`ClearResources(0)` 跨线程并发竞态。
    pub fn try_run_cold_trim_if_idle<F>(&self, f: F) -> bool
    where
        F: FnOnce(),
    {
        let Ok(_gate) = self.cold_trim_gate.try_lock() else {
            return false;
        };
        if self.has_active_or_pending_work() {
            return false;
        }
        f();
        true
    }

    pub fn is_keep_warm(&self) -> bool {
        self.keep_warm.load(Ordering::Acquire)
    }

    /// 惰性拉起独立高优先级手势渲染线程（仅在生产/实机运行首次收到手势指令时调用一次）。
    pub fn ensure_started(&self) {
        if self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        ensure_memory_governance_observers_installed();
        let wake_h = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .unwrap_or_default();
        let wake_raw = wake_h.0 as usize as u64;
        self.wake_event_raw.store(wake_raw, Ordering::Release);
        self.running.store(true, Ordering::Release);

        let queue = Arc::clone(&self.queue);
        let running = Arc::clone(&self.running);
        let visible = Arc::clone(&self.visible);
        let active_or_pending = Arc::clone(&self.active_or_pending);
        let stage2_release_requested = Arc::clone(&self.stage2_release_requested);
        let cold_trim_gate = Arc::clone(&self.cold_trim_gate);
        let builder = thread::Builder::new().name("t3k-gesture-render".to_string());
        match builder.spawn(move || {
            run_gesture_render_thread(
                queue,
                running,
                visible,
                active_or_pending,
                stage2_release_requested,
                cold_trim_gate,
                HANDLE(wake_raw as usize as *mut c_void),
            );
            if wake_raw != 0 {
                unsafe {
                    let _ = CloseHandle(HANDLE(wake_raw as usize as *mut c_void));
                }
            }
        }) {
            Ok(h) => {
                *self.thread_handle.lock().unwrap_or_else(|p| p.into_inner()) = Some(h);
                t3k_info!("手势独立高优先级 DComp 渲染引擎线程已就绪 (t3k-gesture-render)");
            }
            Err(err) => {
                self.started.store(false, Ordering::Release);
                self.running.store(false, Ordering::Release);
                t3k_warn!("创建手势独立渲染线程失败: {err}");
            }
        }
    }

    /// 投递一条指令并立即唤醒高优先级渲染线程（可在 P3 管道接收线程直接调用，零阻塞）。
    pub fn send(&self, cmd: GestureRenderCmd) {
        if let GestureRenderCmd::Configure { keep_warm, .. } = &cmd {
            self.keep_warm.store(*keep_warm, Ordering::Release);
        }
        if matches!(
            cmd,
            GestureRenderCmd::Begin { .. }
                | GestureRenderCmd::Points { .. }
                | GestureRenderCmd::End { .. }
        ) {
            self.active_or_pending.store(true, Ordering::Release);
        }
        if !matches!(cmd, GestureRenderCmd::Shutdown) {
            self.ensure_started();
        } else if !self.started.load(Ordering::Acquire) {
            return;
        }
        {
            let (lock, _) = &*self.queue;
            let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
            if g.cmds.len() >= 1024 {
                g.cmds.pop_front();
            }
            g.cmds.push_back(cmd);
        }
        self.wake();
    }

    /// 带有限超时等待 `HideImmediate` 渲染完成 + `DwmFlush`（防止手势触发截图拍进轨迹残影）。
    pub fn hide_immediate_and_sync(&self, epoch: u64, timeout_ms: u64) {
        if !self.started.load(Ordering::Acquire) {
            return;
        }
        self.send(GestureRenderCmd::HideImmediate { epoch });
        let (lock, cv) = &*self.queue;
        let deadline = Instant::now() + Duration::from_millis(timeout_ms.min(120));
        let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
        while g.applied_hide_epoch < epoch && self.running.load(Ordering::Acquire) {
            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let (next_g, res) = cv
                .wait_timeout(g, deadline.saturating_duration_since(now))
                .unwrap_or_else(|p| p.into_inner());
            g = next_g;
            if res.timed_out() {
                break;
            }
        }
        drop(g);
        unsafe {
            let _ = DwmFlush();
        }
    }

    pub fn shutdown(&self) {
        if !self.started.load(Ordering::Acquire) {
            return;
        }
        self.running.store(false, Ordering::Release);
        self.send(GestureRenderCmd::Shutdown);
        if let Some(h) = self
            .thread_handle
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            let _ = h.join();
        }
        self.started.store(false, Ordering::Release);
    }

    #[inline]
    fn wake(&self) {
        let raw = self.wake_event_raw.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = SetEvent(HANDLE(raw as usize as *mut c_void));
            }
        }
    }
}

// ── 窗口过程与专属渲染线程主循环 ─────────────────────────────────────────────

unsafe extern "system" fn dcomp_gesture_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            unsafe {
                let mut ps = windows::Win32::Graphics::Gdi::PAINTSTRUCT::default();
                let _ = windows::Win32::Graphics::Gdi::BeginPaint(hwnd, &mut ps);
                let _ = windows::Win32::Graphics::Gdi::EndPaint(hwnd, &ps);
            }
            LRESULT(0)
        }
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_CLOSE => {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

fn query_virtual_avoidance_rect() -> ScreenRect {
    unsafe {
        let vx = GetSystemMetrics(SM_XVIRTUALSCREEN);
        let vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
        let vw = compute_fullscreen_avoidance_span(GetSystemMetrics(SM_CXVIRTUALSCREEN).max(64));
        let vh = compute_fullscreen_avoidance_span(GetSystemMetrics(SM_CYVIRTUALSCREEN).max(64));
        ScreenRect::new(vx, vy, vx + vw, vy + vh)
    }
}

fn create_dcomp_overlay_window(virt: ScreenRect) -> Result<(HWND, HWND, bool), String> {
    let hinst = unsafe { GetModuleHandleW(PCWSTR::null()).unwrap_or_default() };
    let cls_w = to_wide_null(CLASS_GESTURE_DCOMP_OVERLAY);
    let wc = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(dcomp_gesture_wnd_proc),
        hInstance: hinst.into(),
        lpszClassName: PCWSTR(cls_w.as_ptr()),
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassExW(&wc);
    }

    let static_w = to_wide_null("STATIC");
    let helper_title = to_wide_null("Tools3000_GestureTrailHelperOwner");
    let helper_hwnd = unsafe {
        CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            PCWSTR(static_w.as_ptr()),
            PCWSTR(helper_title.as_ptr()),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinst.into()),
            None,
        )
        .unwrap_or_default()
    };
    let non_rude = to_wide_null("NonRudeHWND");
    if !helper_hwnd.0.is_null() {
        unsafe {
            let _ = SetPropW(
                helper_hwnd,
                PCWSTR(non_rude.as_ptr()),
                Some(HANDLE(std::ptr::dangling_mut::<c_void>())),
            );
        }
    }

    let title_w = to_wide_null("Tools3000 Gesture Trail");
    // 1:1 对齐原版 normalizeGestureCompositorOverlayExStyle：必须包含 WS_EX_LAYERED | WS_EX_TRANSPARENT 保障跨进程点击穿透
    let comp_ex = WINDOW_EX_STYLE(normalize_gesture_compositor_overlay_ex_style(0));
    let mut using_no_redir = true;
    let hwnd = match unsafe {
        CreateWindowExW(
            comp_ex,
            PCWSTR(cls_w.as_ptr()),
            PCWSTR(title_w.as_ptr()),
            WS_POPUP,
            virt.left,
            virt.top,
            virt.width(),
            virt.height(),
            (!helper_hwnd.0.is_null()).then_some(helper_hwnd),
            None,
            Some(hinst.into()),
            None,
        )
    } {
        Ok(h) if !h.0.is_null() => h,
        _ => {
            using_no_redir = false;
            let lay_ex = WINDOW_EX_STYLE(normalize_gesture_layered_fallback_ex_style(0));
            unsafe {
                CreateWindowExW(
                    lay_ex,
                    PCWSTR(cls_w.as_ptr()),
                    PCWSTR(title_w.as_ptr()),
                    WS_POPUP,
                    virt.left,
                    virt.top,
                    virt.width(),
                    virt.height(),
                    (!helper_hwnd.0.is_null()).then_some(helper_hwnd),
                    None,
                    Some(hinst.into()),
                    None,
                )
                .map_err(|e| format!("CreateWindowExW(GestureOverlay) failed: {e}"))?
            }
        }
    };

    unsafe {
        let _ = SetPropW(
            hwnd,
            PCWSTR(non_rude.as_ptr()),
            Some(HANDLE(std::ptr::dangling_mut::<c_void>())),
        );
        let no_corners: DWM_WINDOW_CORNER_PREFERENCE = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&no_corners as *const DWM_WINDOW_CORNER_PREFERENCE).cast(),
            std::mem::size_of::<DWM_WINDOW_CORNER_PREFERENCE>() as u32,
        );
        let disable_trans: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TRANSITIONS_FORCEDISABLED,
            (&disable_trans as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = SetWindowDisplayAffinity(hwnd, WDA_NONE);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }

    Ok((hwnd, helper_hwnd, using_no_redir))
}

struct RenderStrokeState {
    style: GestureTrailVisualStyle,
    active_epoch: u64,
    ended_epoch: u64,
    is_drawing: bool,
    is_fading: bool,
    fade_clock_started: bool,
    fade_start: Instant,
    post_pulse_baked: bool,
    fade_alpha: f32,
    pulse_intensity: f32,
    live_stroke_surface: bool,
    points: Vec<TrackPoint>,
    hud_label: String,
    is_recognized: bool,
    cancelled: bool,
    excessive: bool,
    last_point_ms: u64,
    dirty: bool,
    need_raise_zorder: bool,
    layered_fallback_hwnd: usize,
}

impl Default for RenderStrokeState {
    fn default() -> Self {
        Self {
            style: GestureTrailVisualStyle::default(),
            active_epoch: 0,
            ended_epoch: 0,
            is_drawing: false,
            is_fading: false,
            fade_clock_started: false,
            fade_start: Instant::now(),
            post_pulse_baked: false,
            fade_alpha: 1.0,
            pulse_intensity: 0.0,
            live_stroke_surface: false,
            points: Vec::with_capacity(256),
            hud_label: String::new(),
            is_recognized: false,
            cancelled: false,
            excessive: false,
            last_point_ms: 0,
            dirty: false,
            need_raise_zorder: false,
            layered_fallback_hwnd: 0,
        }
    }
}

fn append_dedup_points(dst: &mut Vec<TrackPoint>, src: &[TrackPoint]) -> bool {
    let mut changed = false;
    for &p in src {
        if let Some(&last) = dst.last() {
            let dx = (p.x - last.x) as f32;
            let dy = (p.y - last.y) as f32;
            let min_d = if dst.len() > 120 { 2.5 } else { 1.0 };
            if dx * dx + dy * dy < min_d * min_d {
                continue;
            }
        }
        if dst.len() < MAX_TRAIL_POINTS {
            dst.push(p);
        } else if let Some(last) = dst.last_mut() {
            *last = p;
        }
        changed = true;
    }
    changed
}

fn run_gesture_render_thread(
    queue: Arc<(Mutex<SharedQueueState>, Condvar)>,
    running: Arc<AtomicBool>,
    visible_flag: Arc<AtomicBool>,
    active_or_pending: Arc<AtomicBool>,
    stage2_release_requested: Arc<AtomicBool>,
    cold_trim_gate: Arc<Mutex<()>>,
    wake_event: HANDLE,
) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
    }
    let mut mmcss = ScopedMmcss::new();
    let mut pacer = NativeGesturePacer::new();
    let Ok(gfx) = SharedGraphics::new() else {
        t3k_warn!("t3k-gesture-render 无法创建 SharedGraphics");
        unsafe {
            CoUninitialize();
        }
        return;
    };

    let mut virt = query_virtual_avoidance_rect();
    let (hwnd, helper_hwnd, using_no_redir) = match create_dcomp_overlay_window(virt) {
        Ok(v) => v,
        Err(err) => {
            t3k_warn!("t3k-gesture-render 建窗失败: {err}");
            unsafe {
                CoUninitialize();
            }
            return;
        }
    };

    let mut compositor: Option<DCompCompositorState> = None;
    let mut last_comp_fail: Option<Instant> = None;
    let mut st = RenderStrokeState::default();
    let mut idle_surface_since: Option<Instant> = None;
    let mut idle_comp_since: Option<Instant> = None;
    let mut last_low_mem_epoch = current_low_memory_epoch();
    let mut last_trim_mem_epoch = current_trim_memory_epoch();
    let mut local_cmds: Vec<GestureRenderCmd> = Vec::with_capacity(64);

    let hide_all = |st: &mut RenderStrokeState,
                    comp: &mut Option<DCompCompositorState>,
                    hwnd: HWND,
                    visible_flag: &AtomicBool| {
        st.is_drawing = false;
        st.is_fading = false;
        st.fade_clock_started = false;
        st.post_pulse_baked = false;
        st.live_stroke_surface = false;
        st.dirty = false;
        st.points.clear();
        st.hud_label.clear();
        st.is_recognized = false;
        st.cancelled = false;
        st.excessive = false;
        st.fade_alpha = 1.0;
        st.pulse_intensity = 0.0;
        if let Some(c) = comp.as_mut() {
            c.clear_visuals_and_commit();
        }
        if !hwnd.0.is_null() && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
        if st.layered_fallback_hwnd != 0 {
            hide_native_window("gesture_trail_overlay", st.layered_fallback_hwnd);
        }
        if visible_flag.swap(false, Ordering::AcqRel) {
            mark_window_hidden("gesture_trail_overlay", hwnd, now_epoch_ms());
        }
    };

    'render_loop: while running.load(Ordering::Acquire) {
        // 1. 排空 P1/IPC 投递的全部指令
        local_cmds.clear();
        {
            let (lock, _) = &*queue;
            let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
            while let Some(c) = g.cmds.pop_front() {
                local_cmds.push(c);
            }
        }

        let now_ms = now_epoch_ms();
        for cmd in local_cmds.drain(..) {
            match cmd {
                GestureRenderCmd::Shutdown => break 'render_loop,
                GestureRenderCmd::Configure { style, .. } => {
                    st.style = style;
                }
                GestureRenderCmd::Begin {
                    epoch,
                    points,
                    code: _,
                    hud_label,
                    recognized,
                    style_override,
                } => {
                    if epoch != 0
                        && ((st.active_epoch != 0 && epoch < st.active_epoch)
                            || epoch <= st.ended_epoch)
                    {
                        continue;
                    }
                    if let Some(ov) = style_override {
                        st.style = ov;
                    }
                    st.active_epoch = epoch.max(st.active_epoch);
                    st.is_drawing = true;
                    st.is_fading = false;
                    st.fade_clock_started = false;
                    st.post_pulse_baked = false;
                    st.live_stroke_surface = false;
                    st.points.clear();
                    let _ = append_dedup_points(&mut st.points, &points);
                    st.hud_label = hud_label.trim().to_string();
                    st.excessive = is_gesture_speechless_marker(&st.hud_label);
                    st.is_recognized = recognized || !st.hud_label.is_empty();
                    st.cancelled = false;
                    st.fade_alpha = 1.0;
                    st.pulse_intensity = 0.0;
                    st.last_point_ms = now_ms;
                    st.dirty = true;
                    st.need_raise_zorder = true;
                    pacer.begin_stroke();
                }
                GestureRenderCmd::Points {
                    epoch,
                    points,
                    code: _,
                    hud_label,
                    recognized,
                    cancelled,
                } => {
                    if !st.is_drawing {
                        continue;
                    }
                    if epoch != 0
                        && ((st.active_epoch != 0 && epoch < st.active_epoch)
                            || epoch <= st.ended_epoch)
                    {
                        continue;
                    }
                    st.last_point_ms = now_ms;
                    let _ = append_dedup_points(&mut st.points, &points);
                    let trimmed = hud_label.trim();
                    let is_exc = is_gesture_speechless_marker(trimmed);
                    if is_exc {
                        st.hud_label = trimmed.to_string();
                        st.excessive = true;
                        st.is_recognized = false;
                    } else {
                        st.excessive = false;
                        st.cancelled = cancelled;
                        st.is_recognized = recognized && !cancelled;
                        st.hud_label = if st.is_recognized {
                            trimmed.to_string()
                        } else {
                            String::new()
                        };
                    }
                    st.dirty = true;
                }
                GestureRenderCmd::End {
                    epoch,
                    code: _,
                    hud_label,
                    recognized,
                    cancelled,
                    fade_enabled,
                } => {
                    if epoch != 0 && st.active_epoch != 0 && epoch < st.active_epoch {
                        continue;
                    }
                    if epoch != 0 {
                        st.ended_epoch = st.ended_epoch.max(epoch);
                    }
                    st.is_drawing = false;
                    let trimmed = hud_label.trim();
                    let is_exc = is_gesture_speechless_marker(trimmed);
                    st.excessive = is_exc;
                    st.cancelled = cancelled && !is_exc;
                    st.is_recognized = !cancelled && !is_exc && (recognized || !trimmed.is_empty());
                    if is_exc || (st.style.show_action_hint && !trimmed.is_empty()) {
                        st.hud_label = trimmed.to_string();
                    } else if !st.style.show_action_hint {
                        st.hud_label.clear();
                    }
                    let has_visual = is_exc
                        || (st.style.show_trail && !st.points.is_empty())
                        || (st.style.show_action_hint
                            && should_show_gesture_result_toast(
                                st.is_recognized,
                                !st.hud_label.is_empty(),
                                is_exc,
                            ));
                    if (!fade_enabled && !is_exc) || !has_visual {
                        hide_all(&mut st, &mut compositor, hwnd, &visible_flag);
                        pacer.set_idle();
                    } else {
                        st.is_fading = true;
                        st.fade_clock_started = false;
                        st.post_pulse_baked = false;
                        st.fade_alpha = 1.0;
                        st.pulse_intensity = if st.is_recognized { 1.0 } else { 0.0 };
                        st.dirty = true;
                        pacer.begin_fadeout();
                    }
                }
                GestureRenderCmd::HideImmediate { epoch } => {
                    if epoch == 0 || epoch >= st.active_epoch {
                        if epoch != 0 {
                            st.ended_epoch = st.ended_epoch.max(epoch);
                        }
                        hide_all(&mut st, &mut compositor, hwnd, &visible_flag);
                        pacer.set_idle();
                    }
                    let (lock, cv) = &*queue;
                    let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
                    if epoch > g.applied_hide_epoch {
                        g.applied_hide_epoch = epoch;
                    }
                    cv.notify_all();
                }
                GestureRenderCmd::Cancel { epoch } => {
                    if epoch == 0 || epoch >= st.active_epoch {
                        if epoch != 0 {
                            st.ended_epoch = st.ended_epoch.max(epoch);
                        }
                        hide_all(&mut st, &mut compositor, hwnd, &visible_flag);
                        pacer.set_idle();
                    }
                }
            }
        }

        // 2. 泵空自身 HWND 窗口消息（处理 WM_DISPLAYCHANGE / WM_DPICHANGED）
        let mut msg = MSG::default();
        let mut display_changed = false;
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT {
                break 'render_loop;
            }
            if msg.message == WM_DISPLAYCHANGE || msg.message == WM_DPICHANGED {
                display_changed = true;
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if display_changed {
            pacer.invalidate_cache();
            let next_virt = query_virtual_avoidance_rect();
            if next_virt != virt {
                virt = next_virt;
                if let Some(ref mut c) = compositor {
                    c.release_surfaces_and_trim();
                }
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        virt.left,
                        virt.top,
                        virt.width(),
                        virt.height(),
                        SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
                    );
                }
            }
        }

        // 3. 活跃绘制态超时兜底看门狗（10s 无任何输入防极端跨进程断链残留，绝不用 GetAsyncKeyState 误杀）
        if st.is_drawing && !st.is_fading && now_ms.saturating_sub(st.last_point_ms) >= STALE_DRAWING_WATCHDOG_MS {
            hide_all(&mut st, &mut compositor, hwnd, &visible_flag);
            pacer.set_idle();
        }

        let active_now = st.is_drawing || st.is_fading;
        if !active_now {
            mmcss.leave();
            pacer.set_idle();

            // 阶段 1 (15s 无绘制空闲释放表面) + 阶段 2 (硬件分档 15s/25s/45s 或低内存/手动清理彻底销毁合成器并归零 GPU 引用计数)
            let now_inst = Instant::now();
            let comp_release_delay = current_compositor_idle_release_delay();
            let explicit_stage2 = stage2_release_requested.swap(false, Ordering::AcqRel)
                || consume_trim_memory_epoch(&mut last_trim_mem_epoch);
            let low_mem_now = consume_low_memory_epoch(&mut last_low_mem_epoch);
            let mut wait_ms = u32::MAX;

            if explicit_stage2 || low_mem_now {
                let _trim_guard = cold_trim_gate.lock().unwrap_or_else(|p| p.into_inner());
                release_idle_compositor_and_trim_cold_path(
                    &mut compositor,
                    &gfx,
                    low_mem_now,
                );
                idle_comp_since = None;
                idle_surface_since = None;
            } else if let Some(ref mut c) = compositor {
                if c.has_allocated_surfaces {
                    let since = *idle_surface_since.get_or_insert(now_inst);
                    if now_inst.duration_since(since) >= IDLE_SURFACE_RELEASE_DELAY {
                        let _trim_guard = cold_trim_gate.lock().unwrap_or_else(|p| p.into_inner());
                        c.release_surfaces_and_trim();
                        idle_surface_since = None;
                    } else {
                        let rem = IDLE_SURFACE_RELEASE_DELAY
                            .saturating_sub(now_inst.duration_since(since))
                            .as_millis()
                            .max(500) as u32;
                        wait_ms = wait_ms.min(rem);
                    }
                } else {
                    idle_surface_since = None;
                }
                let comp_since = *idle_comp_since.get_or_insert(now_inst);
                if now_inst.duration_since(comp_since) >= comp_release_delay {
                    let _trim_guard = cold_trim_gate.lock().unwrap_or_else(|p| p.into_inner());
                    release_idle_compositor_and_trim_cold_path(&mut compositor, &gfx, false);
                    idle_comp_since = None;
                    idle_surface_since = None;
                } else {
                    let rem = comp_release_delay
                        .saturating_sub(now_inst.duration_since(comp_since))
                        .as_millis()
                        .max(1000) as u32;
                    wait_ms = wait_ms.min(rem);
                }
            } else {
                idle_surface_since = None;
                idle_comp_since = None;
            }

            // 仅在队列严格为空时才清除 active_or_pending，杜绝在刚入队首笔时与 25s 冷修剪竞态
            let has_pending = {
                let (lock, _) = &*queue;
                let g = lock.lock().unwrap_or_else(|p| p.into_inner());
                let pending = !g.cmds.is_empty();
                if !pending {
                    active_or_pending.store(false, Ordering::Release);
                }
                pending
            };
            if has_pending {
                continue;
            }

            let handles = [wake_event];
            unsafe {
                let _ = MsgWaitForMultipleObjectsEx(
                    Some(&handles),
                    wait_ms,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
            }
            continue;
        }

        // 4. 活跃态：挂入 MMCSS + 1ms 时钟并按原生刷新率节拍呈现
        idle_surface_since = None;
        idle_comp_since = None;
        mmcss.enter();
        if st.is_fading && pacer.phase() != PacerPhase::Fadeout {
            pacer.begin_fadeout();
        } else if st.is_drawing && pacer.phase() != PacerPhase::Active {
            pacer.begin_stroke();
        }

        let ready_to_present = pacer.wait_or_pace(wake_event);
        if !ready_to_present {
            continue;
        }

        // 5. 处理淡出与松手高光脉冲节拍
        if st.is_fading {
            let (hold_ms, fade_ms) = if st.excessive {
                (SPEECHLESS_FADE_HOLD_MS, SPEECHLESS_FADE_OUT_MS)
            } else {
                (DEFAULT_TRAIL_FADE_HOLD_MS, DEFAULT_TRAIL_FADE_OUT_MS)
            };
            let elapsed_ms = if st.fade_clock_started {
                st.fade_start.elapsed().as_millis().min(u32::MAX as u128) as u32
            } else {
                0
            };
            if gesture_fade_should_finish(st.fade_clock_started, elapsed_ms, hold_ms, fade_ms) {
                hide_all(&mut st, &mut compositor, hwnd, &visible_flag);
                pacer.set_idle();
                continue;
            }
            let alpha = gesture_fade_alpha(st.fade_clock_started, elapsed_ms, hold_ms, fade_ms);
            let pulse = gesture_success_pulse_intensity(
                true,
                st.is_recognized,
                st.fade_clock_started,
                elapsed_ms,
                DEFAULT_PULSE_HOLD_MS,
                DEFAULT_PULSE_FADE_MS,
            );
            st.fade_alpha = alpha;
            st.pulse_intensity = pulse;

            // DComp 硬件 0 重绘淡出快车道：脉冲结束并固化一帧后，仅修改 EffectGroup Opacity！
            if let Some(ref c) = compositor
                && st.fade_clock_started
                && (!st.is_recognized || elapsed_ms >= DEFAULT_PULSE_HOLD_MS + DEFAULT_PULSE_FADE_MS)
                && st.post_pulse_baked
            {
                c.set_visual_opacity(alpha);
                pacer.advance_deadline();
                continue;
            }
            if st.fade_clock_started
                && (!st.is_recognized || elapsed_ms >= DEFAULT_PULSE_HOLD_MS + DEFAULT_PULSE_FADE_MS)
            {
                st.pulse_intensity = 0.0;
                st.post_pulse_baked = true;
            }
            st.dirty = true;
        }

        // 6. CPU 100% 满载物理光标尖端直采（只要鼠标能到，就能连续丝滑 GPU 绘制！）
        let mut cursor_pt_win = POINT::default();
        let has_cursor = unsafe { GetCursorPos(&mut cursor_pt_win) }.is_ok();
        if st.is_drawing
            && !st.is_fading
            && has_cursor
            && let Some(&last) = st.points.last()
            && gesture_should_interpolate_cursor_tip(
                false,
                true,
                cursor_pt_win.x as f32,
                cursor_pt_win.y as f32,
                last.x as f32,
                last.y as f32,
                1.0,
            )
        {
            let live_pt = TrackPoint::new(cursor_pt_win.x, cursor_pt_win.y);
            let _ = append_dedup_points(&mut st.points, &[live_pt]);
            st.last_point_ms = now_epoch_ms();
            st.dirty = true;
        }

        if !st.dirty {
            pacer.advance_deadline();
            continue;
        }
        st.dirty = false;

        let anchor = if has_cursor {
            TrackPoint::new(cursor_pt_win.x, cursor_pt_win.y)
        } else if let Some(&p) = st.points.last() {
            p
        } else {
            TrackPoint::new(virt.left + virt.width() / 2, virt.top + virt.height() / 2)
        };
        let display_meta = pacer.query_display_for_point(anchor.x, anchor.y);
        let dpi_scale = display_meta.dpi_scale.clamp(1.0, 4.0);
        let palette = OverlayThemeHub::global().current_palette();
        let trail_rgb = resolve_trail_rgb(&st.style, &palette);
        let i18n = OverlayI18n::global();

        let show_toast = st.excessive
            || (st.style.show_action_hint
                && should_show_gesture_result_toast(
                    st.is_recognized && !st.cancelled,
                    !st.hud_label.trim().is_empty(),
                    st.excessive,
                ));
        let draw_line = st.style.show_trail && !st.points.is_empty();
        if !draw_line && !show_toast {
            if st.is_fading {
                hide_all(&mut st, &mut compositor, hwnd, &visible_flag);
                pacer.set_idle();
            }
            continue;
        }

        // 7. 惰性构建 DirectComposition 硬件合成器（失败 5s 退避并平滑回退 GDI Layered）
        // 持 cold_trim_gate 守卫单帧提交，彻底隔离主循环 25s 冷修剪 ClearState() 竞态
        let _frame_trim_guard = cold_trim_gate.lock().unwrap_or_else(|p| p.into_inner());
        if compositor.is_none()
            && using_no_redir
            && last_comp_fail.is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
        {
            match DCompCompositorState::try_create(hwnd) {
                Ok(c) => {
                    compositor = Some(c);
                    last_comp_fail = None;
                }
                Err(err) => {
                    t3k_warn!("手势 DComp 硬件合成器不可用，平滑回退 GDI 分层渲染: {err}");
                    last_comp_fail = Some(Instant::now());
                }
            }
        }

        let mut presented = false;
        if let Some(ref mut comp) = compositor {
            let mut tree_dirty = false;
            let mut deferred = DeferredTrailCleanup::default();
            let mut trail_ok = true;
            if draw_line {
                let margin = ((st.style.line_width_dip + st.style.outline_width_dip) * dpi_scale * 3.0)
                    .ceil()
                    .max(48.0) as i32;
                let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
                for p in &st.points {
                    l = l.min(p.x - margin);
                    t = t.min(p.y - margin);
                    r = r.max(p.x + 1 + margin);
                    b = b.max(p.y + 1 + margin);
                }
                trail_ok = comp.render_trail_atomic(
                    &gfx,
                    (l, t, r, b),
                    virt,
                    st.live_stroke_surface,
                    &st.points,
                    dpi_scale,
                    trail_rgb,
                    !palette.is_dark,
                    palette.is_high_contrast,
                    &st.style,
                    st.is_recognized && !st.cancelled,
                    &mut tree_dirty,
                    &mut deferred,
                );
                if trail_ok {
                    st.live_stroke_surface = true;
                }
            } else if st.live_stroke_surface {
                unsafe {
                    let _ = comp.trail_visual.SetContent(None);
                }
                comp.trail_bound = false;
                st.live_stroke_surface = false;
                tree_dirty = true;
            }

            if trail_ok {
                if show_toast {
                    let _ = comp.render_toast(
                        &gfx,
                        &st.hud_label,
                        st.excessive,
                        st.is_recognized && !st.cancelled,
                        st.is_fading,
                        st.pulse_intensity,
                        st.fade_alpha,
                        st.style.hud_position,
                        display_meta.work_rect,
                        anchor,
                        virt,
                        dpi_scale,
                        trail_rgb,
                        &palette,
                        i18n,
                        &mut tree_dirty,
                    );
                } else {
                    comp.hide_toast(&mut tree_dirty);
                }
                if let Some(ref eff) = comp.trail_effect {
                    unsafe {
                        let _ = eff.SetOpacity2(st.fade_alpha.clamp(0.0, 1.0));
                    }
                    tree_dirty = true;
                }
                if tree_dirty {
                    unsafe {
                        let _ = comp.dcomp_device.Commit();
                    }
                }
                deferred.release();

                let was_visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
                if !was_visible || st.need_raise_zorder {
                    st.need_raise_zorder = false;
                    unsafe {
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_TOPMOST),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
                        );
                        if !was_visible {
                            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                        }
                    }
                }
                presented = true;
            } else {
                // 设备丢失，清空并回退 GDI
                deferred.release();
                compositor = None;
                last_comp_fail = Some(Instant::now());
            }
        }

        // 8. GDI Layered 兼容降级路径（Win10 老驱动 / Server 2019 / WARP / RDP）
        if !presented {
            presented = render_layered_fallback_frame(
                &mut st,
                virt,
                display_meta.work_rect,
                anchor,
                dpi_scale,
                trail_rgb,
                show_toast,
                draw_line,
            );
        }
        drop(_frame_trim_guard);

        if presented {
            if !visible_flag.swap(true, Ordering::AcqRel) {
                mark_layered_window_visible("gesture_trail_overlay", now_epoch_ms());
            }
            if st.is_fading && !st.fade_clock_started {
                st.fade_start = Instant::now();
                st.fade_clock_started = true;
            }
        } else if st.is_fading {
            hide_all(&mut st, &mut compositor, hwnd, &visible_flag);
            pacer.set_idle();
            continue;
        }

        pacer.advance_deadline();
    }

    // 优雅收尾销毁所有窗口与 DComp 资源
    hide_all(&mut st, &mut compositor, hwnd, &visible_flag);
    active_or_pending.store(false, Ordering::Release);
    drop(compositor);
    unsafe {
        if !hwnd.0.is_null() && IsWindow(Some(hwnd)).as_bool() {
            let _ = DestroyWindow(hwnd);
        }
        if !helper_hwnd.0.is_null() && IsWindow(Some(helper_hwnd)).as_bool() {
            let _ = DestroyWindow(helper_hwnd);
        }
        CoUninitialize();
    }
}

#[allow(clippy::too_many_arguments)]
fn render_layered_fallback_frame(
    st: &mut RenderStrokeState,
    virt: ScreenRect,
    work_rect: ScreenRect,
    anchor: TrackPoint,
    dpi_scale: f32,
    trail_rgb: (f32, f32, f32),
    show_toast: bool,
    draw_line: bool,
) -> bool {
    let margin = 56i32;
    let (mut l, mut t, mut r, mut b) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    if draw_line {
        for p in &st.points {
            l = l.min(p.x - margin);
            t = t.min(p.y - margin);
            r = r.max(p.x + margin);
            b = b.max(p.y + margin);
        }
    }
    let est_w = (360.0 * dpi_scale).ceil() as i32;
    let est_h = (110.0 * dpi_scale).ceil() as i32;
    let hud_center = compute_gesture_hud_center(
        st.style.hud_position,
        work_rect,
        anchor,
        est_w,
        est_h,
        dpi_scale,
    );
    if show_toast {
        l = l.min(hud_center.x - est_w / 2);
        t = t.min(hud_center.y - est_h / 2);
        r = r.max(hud_center.x + est_w / 2);
        b = b.max(hud_center.y + est_h / 2);
    }
    if r <= l || b <= t {
        return false;
    }
    let rect = clamp_layered_fallback_rect_avoiding_fullscreen(
        RectI::new(l, t, r.max(l + 24), b.max(t + 24)),
        virt,
    );
    let was_new = st.layered_fallback_hwnd == 0;
    let Ok(hwnd) = ensure_layered_popup_window(
        &mut st.layered_fallback_hwnd,
        "Tools3000_GestureTrailOverlay",
        "Tools3000 Gesture Trail",
        Some(dcomp_gesture_wnd_proc),
        windows::Win32::UI::WindowsAndMessaging::IDC_ARROW,
        rect,
        true,
        true,
        GESTURE_OVERLAY_EXCLUDE_FROM_CAPTURE,
        0,
    ) else {
        return false;
    };
    if was_new {
        let non_rude = to_wide_null("NonRudeHWND");
        unsafe {
            let _ = SetPropW(
                hwnd,
                PCWSTR(non_rude.as_ptr()),
                Some(HANDLE(std::ptr::dangling_mut::<c_void>())),
            );
        }
    }

    let pts = st.points.clone();
    let hud_label = st.hud_label.clone();
    let style = st.style.clone();
    let recognized = st.is_recognized && !st.cancelled;
    let is_fading = st.is_fading;
    let excessive = st.excessive;
    let fade_alpha = st.fade_alpha;
    let pulse = st.pulse_intensity;
    let hud_local = PointF::new(
        (hud_center.x - rect.left) as f32,
        (hud_center.y - rect.top) as f32,
    );

    present_layered_d2d_window(
        "gesture_trail_overlay",
        hwnd,
        rect,
        12,
        255,
        true,
        None,
        |gfx, rt, palette, _style| {
            if draw_line {
                draw_trail_geometry_v1725(
                    gfx,
                    rt,
                    &pts,
                    (rect.left, rect.top),
                    dpi_scale,
                    trail_rgb,
                    !palette.is_dark,
                    palette.is_high_contrast,
                    style.line_width_dip,
                    style.outline_width_dip,
                    recognized,
                    fade_alpha,
                );
            }
            if show_toast {
                let i18n = OverlayI18n::global();
                draw_hud_card_v1725(
                    gfx,
                    rt,
                    hud_local,
                    (work_rect.width() - 32).max(200) as f32,
                    &hud_label,
                    dpi_scale,
                    trail_rgb,
                    palette,
                    recognized,
                    is_fading,
                    excessive,
                    fade_alpha,
                    pulse,
                    i18n,
                );
            }
        },
    )
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_trim_gate_blocks_trim_when_stroke_is_pending_or_mid_frame() {
        let engine = GestureRenderEngine::new_unstarted();
        assert!(!engine.has_active_or_pending_work());

        let mut trim_runs = 0usize;
        assert!(engine.try_run_cold_trim_if_idle(|| trim_runs += 1));
        assert_eq!(trim_runs, 1);

        // 刚入队 Begin 尚未 Commit（visible 仍为 false）时必须阻止 25s 冷修剪
        engine.active_or_pending.store(true, Ordering::Release);
        assert!(engine.has_active_or_pending_work());
        assert!(!engine.try_run_cold_trim_if_idle(|| trim_runs += 1));
        assert_eq!(trim_runs, 1);

        // 渲染线程持 cold_trim_gate 正在提交 D2D/DComp 帧时必须非阻塞跳过冷修剪
        engine.active_or_pending.store(false, Ordering::Release);
        let guard = engine.cold_trim_gate.lock().unwrap();
        assert!(!engine.try_run_cold_trim_if_idle(|| trim_runs += 1));
        assert_eq!(trim_runs, 1);
        drop(guard);

        // 彻底回到空闲后才允许执行冷路径修剪
        assert!(engine.try_run_cold_trim_if_idle(|| trim_runs += 1));
        assert_eq!(trim_runs, 2);
    }

    #[test]
    fn low_memory_signal_epoch_notifies_multiple_consumers_independently() {
        let mut gesture_epoch = current_low_memory_epoch();
        let mut keycast_epoch = gesture_epoch;
        let mut main_epoch = gesture_epoch;

        assert!(!consume_low_memory_epoch(&mut gesture_epoch));
        assert!(!consume_low_memory_epoch(&mut keycast_epoch));
        assert!(!consume_low_memory_epoch(&mut main_epoch));

        // 模拟 T3kLowMemObserver 触发低内存事件：高优手势线程先消费后，Keycast 与主循环仍必须各自收到
        LOW_MEMORY_SIGNAL_EPOCH.fetch_add(1, Ordering::AcqRel);
        assert!(consume_low_memory_epoch(&mut gesture_epoch));
        assert!(!consume_low_memory_epoch(&mut gesture_epoch));

        assert!(consume_low_memory_epoch(&mut keycast_epoch));
        assert!(!consume_low_memory_epoch(&mut keycast_epoch));

        assert!(consume_low_memory_epoch(&mut main_epoch));
        assert!(!consume_low_memory_epoch(&mut main_epoch));
    }
}
