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
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use t3k_gesture::{
    DEFAULT_PULSE_FADE_MS, DEFAULT_PULSE_HOLD_MS, ScreenRect, TrackPoint,
    compute_fullscreen_avoidance_span, compute_gesture_hud_center, gesture_fade_alpha,
    gesture_fade_should_finish, gesture_should_interpolate_cursor_tip,
    gesture_success_pulse_intensity, is_gesture_speechless_marker,
    should_show_gesture_result_toast,
};
use t3k_graphics::{PointF, RectI, SharedGpuContext};
use t3k_ipc::{
    DEFAULT_GESTURE_TRAIL_CAPACITY, GestureTrailRingView, NamedWakeEvent, SharedMemoryMapping,
    gesture_trail_shm_name, gesture_trail_shm_total_bytes, gesture_trail_wake_event_name,
};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_system::memory::{
    close_low_memory_notification, create_low_memory_notification, query_low_memory_notification,
    trim_working_set_guarded,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWM_WINDOW_CORNER_PREFERENCE, DWMWA_TRANSITIONS_FORCEDISABLED,
    DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmFlush, DwmSetWindowAttribute,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, SetEvent, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
    WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetCursorPos,
    GetSystemMetrics, HTTRANSPARENT, HWND_TOPMOST, IsWindow, IsWindowVisible, MA_NOACTIVATE, MSG,
    MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, QS_ALLINPUT,
    RegisterClassExW, SC_CONTEXTHELP, SC_KEYMENU, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN,
    SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_HIDE, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SetPropW, SetWindowPos,
    ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WM_CLOSE, WM_DISPLAYCHANGE, WM_DPICHANGED,
    WM_ERASEBKGND, WM_HELP, WM_MOUSEACTIVATE, WM_NCHITTEST, WM_PAINT, WM_QUIT, WM_SYSCOMMAND,
    WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::PCWSTR;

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
use crate::overlays::gesture_hotzone::stroke_state::{
    EndPresentationPlan, RenderStrokeState, ScopedMmcss, append_dedup_points,
    resolve_end_presentation_plan, to_wide_null,
};
use crate::overlays::gesture_hotzone::trail_render::{
    GestureTrailVisualStyle, StandaloneToastIcon, compute_screen_record_banner_center,
    draw_hud_card_v1725, draw_screen_record_banner_v1725, draw_standalone_toast_v1725,
    draw_trail_geometry_v1725, resolve_standalone_toast_hud_position, resolve_trail_rgb,
};
use crate::render::d2d::SharedGraphics;
use crate::surface_host::{mark_layered_window_visible, mark_window_hidden};
use crate::theme_sync::OverlayThemeHub;

pub const CLASS_GESTURE_DCOMP_OVERLAY: &str = "Tools3000_GestureOverlay";

const IDLE_SURFACE_RELEASE_DELAY: Duration = Duration::from_secs(15);
/// L2 超长完全空闲深度销毁阈值（90 秒无任何绘制时销毁 DCompCompositorState 与 GPU 设备壳至 all_zero=true）。
const IDLE_DEEP_L2_RELEASE_DELAY: Duration = Duration::from_secs(90);
const STALE_DRAWING_WATCHDOG_MS: u64 = 10_000;

/// P3 高优手势渲染线程直连 P1 32KB 无锁手势轨迹 SHM 环 + Win32 NamedWakeEvent 消费端。
struct GestureTrailShmConsumer {
    _mapping: SharedMemoryMapping,
    ring: GestureTrailRingView,
    wake_event: NamedWakeEvent,
}

impl GestureTrailShmConsumer {
    fn try_attach_from_ipc() -> Option<Self> {
        let (parent_pid, ns) = crate::ipc_client::OverlayIpcClient::global().parent_pid_and_namespace();
        if parent_pid == 0 {
            return None;
        }
        let shm_name = gesture_trail_shm_name(&ns, parent_pid);
        let ev_name = gesture_trail_wake_event_name(&ns, parent_pid);
        let total = gesture_trail_shm_total_bytes(DEFAULT_GESTURE_TRAIL_CAPACITY);
        let mut mapping = SharedMemoryMapping::open_named(&shm_name, total, true).ok()?;
        let mapped_len = mapping.len();
        let base = NonNull::new(mapping.as_mut_ptr()?)?;
        let ring = unsafe { GestureTrailRingView::attach(base, mapped_len).ok()? };
        let wake_event = NamedWakeEvent::open_named(&ev_name).ok()?;
        t3k_info!(
            "[INFO] GestureRenderEngine attached lock-free SHM trail ring (parent_pid={}, ns={})",
            parent_pid,
            ns
        );
        Some(Self {
            _mapping: mapping,
            ring,
            wake_event,
        })
    }

    #[inline]
    fn wake_handle(&self) -> HANDLE {
        self.wake_event.raw_handle()
    }

    fn drain_for_epoch(&self, active_epoch: u64, out: &mut Vec<TrackPoint>) -> usize {
        out.clear();
        for _ in 0..256 {
            let Some(slot) = self.ring.pop() else {
                break;
            };
            if active_epoch != 0 && slot.epoch == active_epoch {
                out.push(TrackPoint::new(slot.x, slot.y));
            }
        }
        out.len()
    }
}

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
    /// 独立居中实时 OSD（用于亮度/应用音量/录制捕获/黑名单反馈，1:1 对齐 `showStandaloneToast`）。
    #[allow(dead_code)]
    ShowStandaloneToast {
        text: String,
        icon: StandaloneToastIcon,
        hold_ms: u32,
        fade_out_ms: u32,
    },
    /// 开启或更新全屏手势录制顶部常驻引导横幅（空文本等价关闭，1:1 对齐 `setScreenRecordBanner`）。
    #[allow(dead_code)]
    SetScreenRecordBanner {
        banner_text: String,
    },
    /// 退出全屏手势录制引导横幅，按需淡出或弹独立 OSD 展示捕获结果（1:1 对齐 `finishScreenRecordBanner`）。
    #[allow(dead_code)]
    FinishScreenRecordBanner {
        captured_label: String,
    },
    /// 在全屏录制横幅常驻期间仅清空已绘轨迹线、保留顶部横幅（1:1 对齐 `clearTrailForScreenRecord`）。
    #[allow(dead_code)]
    ClearTrailForScreenRecord,
    /// 热同步手势 DComp 覆盖层防捕获显示亲和性（响应 `/capture/hideGestureTrailInCapture` 开关变更）。
    RefreshDisplayAffinity,
    /// L2 深度冷路径同步归零：由主 UI 线程在释放全进程 `SharedGpuContext` 前同步等待本线程 drop `DCompCompositorState`。
    Stage2ReleaseSync {
        done: Arc<(Mutex<bool>, Condvar)>,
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
    /// 覆盖已入队（尚未 Commit 首帧）/ 正在绘制 / 正在淡出 / 录制横幅常驻全生命周期，杜绝冷修剪误打断。
    active_or_pending: Arc<AtomicBool>,
    /// 全屏手势录制顶部引导横幅常驻状态（供外部即时查询）。
    screen_record_banner_active: Arc<AtomicBool>,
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
            screen_record_banner_active: Arc::new(AtomicBool::new(false)),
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

    /// 供主 UI 线程在 L2 深度释放 `SharedGpuContext` 前同步等待手势线程 drop `DCompCompositorState`（上限 `timeout_ms`，绝不死锁）。
    pub fn request_stage2_release_sync(&self, timeout_ms: u64) -> bool {
        if !self.started.load(Ordering::Acquire) {
            return true;
        }
        if self.has_active_or_pending_work() {
            return false;
        }
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        {
            let (lock, cv) = &*self.queue;
            let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
            g.cmds.push_back(GestureRenderCmd::Stage2ReleaseSync {
                done: Arc::clone(&done),
            });
            cv.notify_one();
        }
        self.wake();
        let (dlock, dcv) = &*done;
        let guard = dlock.lock().unwrap_or_else(|p| p.into_inner());
        if *guard {
            return true;
        }
        let (g2, _) = dcv
            .wait_timeout_while(guard, Duration::from_millis(timeout_ms), |v| !*v)
            .unwrap_or_else(|p| p.into_inner());
        *g2
    }

    /// 若独立手势渲染线程已启动，投递防捕获显示亲和性热刷新指令（零阻塞，不拉起空闲未启动线程）。
    pub fn refresh_display_affinity(&self) {
        if self.started.load(Ordering::Acquire) {
            self.send(GestureRenderCmd::RefreshDisplayAffinity);
        }
    }

    #[allow(dead_code)]
    pub fn is_visible(&self) -> bool {
        self.visible.load(Ordering::Acquire)
    }

    #[allow(dead_code)]
    pub fn is_screen_record_banner_active(&self) -> bool {
        self.screen_record_banner_active.load(Ordering::Acquire)
    }

    /// 显示独立居中实时 OSD（用于亮度/应用音量/录制捕获/黑名单等无轨迹瞬态提示）。
    #[allow(dead_code)]
    pub fn show_standalone_toast(
        &self,
        text: impl Into<String>,
        icon: StandaloneToastIcon,
        hold_ms: u32,
        fade_out_ms: u32,
    ) {
        let text = text.into();
        if text.trim().is_empty() {
            return;
        }
        self.send(GestureRenderCmd::ShowStandaloneToast {
            text,
            icon,
            hold_ms,
            fade_out_ms,
        });
    }

    /// 开启或更新全屏手势录制顶部常驻引导横幅（传空字符串即关闭隐藏）。
    #[allow(dead_code)]
    pub fn set_screen_record_banner(&self, banner_text: impl Into<String>) {
        self.send(GestureRenderCmd::SetScreenRecordBanner {
            banner_text: banner_text.into(),
        });
    }

    /// 结束全屏手势录制顶部引导横幅，按需展示捕获结果卡片。
    #[allow(dead_code)]
    pub fn finish_screen_record_banner(&self, captured_label: impl Into<String>) {
        self.send(GestureRenderCmd::FinishScreenRecordBanner {
            captured_label: captured_label.into(),
        });
    }

    /// 录制态清屏：仅清除已绘手势轨迹并保持顶部录制横幅常驻显示。
    #[allow(dead_code)]
    pub fn clear_trail_for_screen_record(&self) {
        self.send(GestureRenderCmd::ClearTrailForScreenRecord);
    }

    /// 精确判定手势渲染引擎是否存在任意活跃或待提交工作（已入队未 Commit、绘制中、淡出中、录制横幅常驻或窗体可见）。
    pub fn has_active_or_pending_work(&self) -> bool {
        if self.visible.load(Ordering::Acquire)
            || self.active_or_pending.load(Ordering::Acquire)
            || self.screen_record_banner_active.load(Ordering::Acquire)
        {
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
        let screen_record_banner_active = Arc::clone(&self.screen_record_banner_active);
        let stage2_release_requested = Arc::clone(&self.stage2_release_requested);
        let cold_trim_gate = Arc::clone(&self.cold_trim_gate);
        let builder = thread::Builder::new().name("t3k-gesture-render".to_string());
        match builder.spawn(move || {
            run_gesture_render_thread(
                queue,
                running,
                visible,
                active_or_pending,
                screen_record_banner_active,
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
        match &cmd {
            GestureRenderCmd::Configure { keep_warm, .. } => {
                self.keep_warm.store(*keep_warm, Ordering::Release);
            }
            GestureRenderCmd::SetScreenRecordBanner { banner_text } => {
                self.screen_record_banner_active
                    .store(!banner_text.trim().is_empty(), Ordering::Release);
            }
            GestureRenderCmd::ShowStandaloneToast { .. }
            | GestureRenderCmd::FinishScreenRecordBanner { .. }
            | GestureRenderCmd::HideImmediate { .. }
            | GestureRenderCmd::Cancel { .. }
            | GestureRenderCmd::Shutdown => {
                self.screen_record_banner_active
                    .store(false, Ordering::Release);
            }
            _ => {}
        }
        if matches!(
            cmd,
            GestureRenderCmd::Begin { .. }
                | GestureRenderCmd::Points { .. }
                | GestureRenderCmd::End { .. }
                | GestureRenderCmd::ShowStandaloneToast { .. }
                | GestureRenderCmd::SetScreenRecordBanner { .. }
                | GestureRenderCmd::FinishScreenRecordBanner { .. }
                | GestureRenderCmd::ClearTrailForScreenRecord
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
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 & 0xFFF0) as u32;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_HELP => LRESULT(1),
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
            match unsafe {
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
            } {
                Ok(h) if !h.0.is_null() => h,
                Ok(_) => {
                    if !helper_hwnd.0.is_null() {
                        unsafe {
                            let _ = DestroyWindow(helper_hwnd);
                        }
                    }
                    return Err("CreateWindowExW(GestureOverlay) returned null HWND".to_string());
                }
                Err(e) => {
                    if !helper_hwnd.0.is_null() {
                        unsafe {
                            let _ = DestroyWindow(helper_hwnd);
                        }
                    }
                    return Err(format!("CreateWindowExW(GestureOverlay) failed: {e}"));
                }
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
        let hide_gesture = crate::capture_visibility::should_exclude_from_capture(
            crate::capture_visibility::OverlayCaptureVisibilityCategory::GestureTrail,
        );
        crate::native_win::apply_display_affinity(hwnd, hide_gesture);
        let _ = ShowWindow(hwnd, SW_HIDE);
    }

    Ok((hwnd, helper_hwnd, using_no_redir))
}

#[allow(clippy::too_many_arguments)]
fn run_gesture_render_thread(
    queue: Arc<(Mutex<SharedQueueState>, Condvar)>,
    running: Arc<AtomicBool>,
    visible_flag: Arc<AtomicBool>,
    active_or_pending: Arc<AtomicBool>,
    banner_active_flag: Arc<AtomicBool>,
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
        drop(mmcss);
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
            drop(gfx);
            drop(mmcss);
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
    let mut shm_consumer: Option<GestureTrailShmConsumer> = GestureTrailShmConsumer::try_attach_from_ipc();
    let mut shm_attach_last_try: Option<Instant> = None;
    let mut shm_pts_buf: Vec<TrackPoint> = Vec::with_capacity(64);

    let hide_all = |st: &mut RenderStrokeState,
                    comp: &mut Option<DCompCompositorState>,
                    hwnd: HWND,
                    visible_flag: &AtomicBool,
                    banner_active_flag: &AtomicBool| {
        st.is_drawing = false;
        st.drawing_epoch = 0;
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
        st.standalone_toast_mode = false;
        st.instant_no_fade_hold = false;
        st.standalone_toast_icon = StandaloneToastIcon::None;
        st.screen_record_banner_active = false;
        st.screen_record_banner_presented = false;
        st.screen_record_banner_text.clear();
        banner_active_flag.store(false, Ordering::Release);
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
                GestureRenderCmd::Stage2ReleaseSync { done } => {
                    if !st.is_drawing && !st.is_fading && !st.screen_record_banner_active {
                        if let Some(mut c) = compositor.take() {
                            c.release_surfaces_and_trim();
                            drop(c);
                        }
                        gfx.invalidate_dc_target();
                        idle_comp_since = None;
                        idle_surface_since = None;
                    }
                    let (dlock, dcv) = &*done;
                    let mut g = dlock.lock().unwrap_or_else(|p| p.into_inner());
                    *g = true;
                    dcv.notify_all();
                }
                GestureRenderCmd::RefreshDisplayAffinity => {
                    let hide_gesture = crate::capture_visibility::should_exclude_from_capture(
                        crate::capture_visibility::OverlayCaptureVisibilityCategory::GestureTrail,
                    );
                    crate::native_win::apply_display_affinity(hwnd, hide_gesture);
                    if st.layered_fallback_hwnd != 0 {
                        crate::native_win::apply_display_affinity(
                            HWND(st.layered_fallback_hwnd as *mut c_void),
                            hide_gesture,
                        );
                    }
                }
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
                    if !st.should_accept_begin(epoch) {
                        t3k_warn!(
                            "手势渲染丢弃过时 Begin 指令: epoch={} active_epoch={} ended_epoch={}",
                            epoch,
                            st.active_epoch,
                            st.ended_epoch
                        );
                        continue;
                    }
                    if let Some(ov) = style_override {
                        st.style = ov;
                    }
                    if epoch != 0 {
                        st.active_epoch = epoch.max(st.active_epoch);
                    }
                    st.drawing_epoch = epoch;
                    st.is_drawing = true;
                    st.is_fading = false;
                    st.fade_clock_started = false;
                    st.post_pulse_baked = false;
                    st.standalone_toast_mode = false;
                    st.standalone_toast_icon = StandaloneToastIcon::None;
                    st.live_stroke_surface = false;
                    st.points.clear();
                    let _ = append_dedup_points(&mut st.points, &points);
                    st.hud_label = hud_label.trim().to_string();
                    st.excessive = is_gesture_speechless_marker(&st.hud_label);
                    st.is_recognized =
                        st.screen_record_banner_active || recognized || !st.hud_label.is_empty();
                    if st.screen_record_banner_active {
                        st.screen_record_banner_presented = false;
                    }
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
                    if !st.should_accept_points(epoch) {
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
                    if !st.should_accept_end(epoch) {
                        continue;
                    }
                    if epoch != 0 {
                        st.active_epoch = st.active_epoch.max(epoch);
                        st.ended_epoch = st.ended_epoch.max(epoch);
                    }
                    st.is_drawing = false;
                    st.drawing_epoch = 0;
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
                    let has_action_toast = should_show_gesture_result_toast(
                        st.is_recognized,
                        !st.hud_label.is_empty(),
                        is_exc,
                    );
                    let has_visual = is_exc
                        || (st.style.show_trail && !st.points.is_empty())
                        || (st.style.show_action_hint && has_action_toast);
                    match resolve_end_presentation_plan(
                        fade_enabled,
                        is_exc,
                        has_visual,
                        !st.points.is_empty(),
                        st.style.show_action_hint,
                        has_action_toast,
                    ) {
                        EndPresentationPlan::Hide => {
                            hide_all(
                                &mut st,
                                &mut compositor,
                                hwnd,
                                &visible_flag,
                                &banner_active_flag,
                            );
                            pacer.set_idle();
                        }
                        EndPresentationPlan::FadeWithPulse => {
                            st.standalone_toast_mode = false;
                            st.instant_no_fade_hold = false;
                            st.standalone_toast_icon = StandaloneToastIcon::None;
                            st.is_fading = true;
                            st.fade_clock_started = false;
                            st.post_pulse_baked = false;
                            st.fade_alpha = 1.0;
                            st.pulse_intensity = if st.is_recognized { 1.0 } else { 0.0 };
                            st.dirty = true;
                            pacer.begin_fadeout();
                        }
                        EndPresentationPlan::InstantNoFadeHold => {
                            st.standalone_toast_mode = false;
                            st.instant_no_fade_hold = true;
                            st.standalone_toast_icon = StandaloneToastIcon::None;
                            st.is_fading = true;
                            st.fade_clock_started = false;
                            st.post_pulse_baked = false;
                            st.fade_alpha = 1.0;
                            st.pulse_intensity = 0.0;
                            st.dirty = true;
                            pacer.begin_fadeout();
                        }
                    }
                }
                GestureRenderCmd::HideImmediate { epoch } => {
                    if epoch == 0 || epoch >= st.active_epoch {
                        if epoch != 0 {
                            st.active_epoch = st.active_epoch.max(epoch);
                            st.ended_epoch = st.ended_epoch.max(epoch);
                        }
                        hide_all(
                            &mut st,
                            &mut compositor,
                            hwnd,
                            &visible_flag,
                            &banner_active_flag,
                        );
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
                    if st.should_accept_cancel(epoch) {
                        if epoch != 0 {
                            st.active_epoch = st.active_epoch.max(epoch);
                            st.ended_epoch = st.ended_epoch.max(epoch);
                        }
                        hide_all(
                            &mut st,
                            &mut compositor,
                            hwnd,
                            &visible_flag,
                            &banner_active_flag,
                        );
                        pacer.set_idle();
                    }
                }
                GestureRenderCmd::ShowStandaloneToast {
                    text,
                    icon,
                    hold_ms,
                    fade_out_ms,
                } => {
                    if st.apply_standalone_toast(&text, icon, hold_ms, fade_out_ms) {
                        banner_active_flag.store(false, Ordering::Release);
                        pacer.begin_fadeout();
                    }
                }
                GestureRenderCmd::SetScreenRecordBanner { banner_text } => {
                    if st.apply_set_screen_record_banner(&banner_text) {
                        banner_active_flag.store(true, Ordering::Release);
                        pacer.begin_stroke();
                    } else {
                        hide_all(
                            &mut st,
                            &mut compositor,
                            hwnd,
                            &visible_flag,
                            &banner_active_flag,
                        );
                        pacer.set_idle();
                    }
                }
                GestureRenderCmd::FinishScreenRecordBanner { captured_label } => {
                    banner_active_flag.store(false, Ordering::Release);
                    if st.apply_finish_screen_record_banner(&captured_label) {
                        pacer.begin_fadeout();
                    } else {
                        hide_all(
                            &mut st,
                            &mut compositor,
                            hwnd,
                            &visible_flag,
                            &banner_active_flag,
                        );
                        pacer.set_idle();
                    }
                }
                GestureRenderCmd::ClearTrailForScreenRecord => {
                    if st.apply_clear_trail_for_screen_record() {
                        if let Some(ref mut c) = compositor {
                            unsafe {
                                let _ = c.trail_visual.SetContent(None);
                            }
                            c.trail_bound = false;
                        }
                        pacer.begin_stroke();
                    } else {
                        hide_all(
                            &mut st,
                            &mut compositor,
                            hwnd,
                            &visible_flag,
                            &banner_active_flag,
                        );
                        pacer.set_idle();
                    }
                }
            }
        }

        // 1.5 消费 P1 无锁 32KB SHM 手势轨迹点环（0 JSON / 0 管道排队，CPU 100% 满载跟手）
        if shm_consumer.is_none()
            && st.is_drawing
            && shm_attach_last_try.is_none_or(|t| t.elapsed() >= Duration::from_secs(2))
        {
            shm_attach_last_try = Some(Instant::now());
            shm_consumer = GestureTrailShmConsumer::try_attach_from_ipc();
        }
        if let Some(ref shm) = shm_consumer {
            let drained = shm.drain_for_epoch(st.drawing_epoch, &mut shm_pts_buf);
            if drained > 0 && st.is_drawing && !st.is_fading {
                st.last_point_ms = now_ms;
                if append_dedup_points(&mut st.points, &shm_pts_buf) {
                    st.dirty = true;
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

        // 3. 活跃绘制态超时兜底看门狗（10s 无任何输入防极端跨进程断链残留；录制横幅常驻态绝不误清）
        if st.is_drawing
            && !st.is_fading
            && !st.screen_record_banner_active
            && now_ms.saturating_sub(st.last_point_ms) >= STALE_DRAWING_WATCHDOG_MS
        {
            hide_all(
                &mut st,
                &mut compositor,
                hwnd,
                &visible_flag,
                &banner_active_flag,
            );
            pacer.set_idle();
        }

        let banner_holding = st.screen_record_banner_active;
        let active_now = st.is_drawing
            || st.is_fading
            || (banner_holding && !st.is_banner_static_idle());
        if !active_now {
            mmcss.leave();
            pacer.set_idle();

            // L1 (15s 常规闲置释放大表面 + DXGI Trim，保活极轻核心 GPU 设备壳防重复重建)
            // + L2 (5 分钟超长闲置 / 系统低内存 / 设置页主动清理彻底销毁合成器并归零 GPU 引用计数)
            // 注意：全屏录制顶部横幅常驻期间严禁释放表面或销毁合成器！
            let now_inst = Instant::now();
            let comp_release_delay =
                current_compositor_idle_release_delay().max(IDLE_DEEP_L2_RELEASE_DELAY);
            let explicit_stage2 = !banner_holding
                && (stage2_release_requested.swap(false, Ordering::AcqRel)
                    || consume_trim_memory_epoch(&mut last_trim_mem_epoch));
            let low_mem_now = !banner_holding && consume_low_memory_epoch(&mut last_low_mem_epoch);
            let mut wait_ms = u32::MAX;

            if banner_holding {
                idle_surface_since = None;
                idle_comp_since = None;
            } else if explicit_stage2 || low_mem_now {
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
                        SharedGpuContext::global().trim_cold_path();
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

            // 仅在队列严格为空且非录制横幅常驻时才清除 active_or_pending，杜绝冷修剪竞态
            let has_pending = {
                let (lock, _) = &*queue;
                let g = lock.lock().unwrap_or_else(|p| p.into_inner());
                let pending = !g.cmds.is_empty();
                if !pending && !banner_holding {
                    active_or_pending.store(false, Ordering::Release);
                }
                pending
            };
            if has_pending {
                continue;
            }

            let mut wait_handles = [HANDLE::default(); 2];
            let mut wait_count = 0usize;
            wait_handles[wait_count] = wake_event;
            wait_count += 1;
            if let Some(ref shm) = shm_consumer {
                let sh = shm.wake_handle();
                if !sh.is_invalid() && !sh.0.is_null() {
                    wait_handles[wait_count] = sh;
                    wait_count += 1;
                }
            }
            unsafe {
                let _ = MsgWaitForMultipleObjectsEx(
                    Some(&wait_handles[..wait_count]),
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
        } else if (st.is_drawing || banner_holding) && pacer.phase() != PacerPhase::Active {
            pacer.begin_stroke();
        }

        let shm_wake = shm_consumer.as_ref().map(GestureTrailShmConsumer::wake_handle);
        let ready_to_present = pacer.wait_or_pace_with_extra(wake_event, shm_wake);
        if !ready_to_present {
            continue;
        }

        // 5. 处理淡出与松手高光脉冲节拍（兼容独立 OSD 与普通手势结果卡）
        if st.is_fading {
            let (hold_ms, fade_ms) = st.effective_fade_durations();
            let elapsed_ms = if st.fade_clock_started {
                st.fade_start.elapsed().as_millis().min(u32::MAX as u128) as u32
            } else {
                0
            };
            if gesture_fade_should_finish(st.fade_clock_started, elapsed_ms, hold_ms, fade_ms) {
                hide_all(
                    &mut st,
                    &mut compositor,
                    hwnd,
                    &visible_flag,
                    &banner_active_flag,
                );
                pacer.set_idle();
                continue;
            }
            let alpha = gesture_fade_alpha(st.fade_clock_started, elapsed_ms, hold_ms, fade_ms);
            let pulse = if st.standalone_toast_mode || st.instant_no_fade_hold {
                0.0
            } else {
                gesture_success_pulse_intensity(
                    true,
                    st.is_recognized,
                    st.fade_clock_started,
                    elapsed_ms,
                    DEFAULT_PULSE_HOLD_MS,
                    DEFAULT_PULSE_FADE_MS,
                )
            };
            st.fade_alpha = alpha;
            st.pulse_intensity = pulse;

            // DComp 硬件 0 重绘淡出快车道：独立 OSD / 瞬时硬切卡片首帧固化后、或普通卡片脉冲结束固化后，仅修改 EffectGroup Opacity！
            let pulse_done = st.standalone_toast_mode
                || st.instant_no_fade_hold
                || !st.is_recognized
                || elapsed_ms >= DEFAULT_PULSE_HOLD_MS + DEFAULT_PULSE_FADE_MS;
            if let Some(ref c) = compositor
                && st.fade_clock_started
                && pulse_done
                && st.post_pulse_baked
            {
                c.set_visual_opacity(alpha);
                pacer.advance_deadline();
                continue;
            }
            if st.fade_clock_started && pulse_done {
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
            && !st.standalone_toast_mode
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

        let banner_mode = st.is_banner_mode();
        let standalone_mode = st.standalone_toast_mode;
        let effective_text = st.effective_toast_text().to_string();
        let show_toast = st.excessive
            || (standalone_mode && !effective_text.trim().is_empty())
            || (banner_mode && !effective_text.trim().is_empty())
            || (st.style.show_action_hint
                && should_show_gesture_result_toast(
                    st.is_recognized && !st.cancelled,
                    !effective_text.trim().is_empty(),
                    st.excessive,
                ));
        let draw_line =
            !standalone_mode && (banner_mode || st.style.show_trail) && !st.points.is_empty();
        if !draw_line && !show_toast {
            if st.is_fading {
                hide_all(
                    &mut st,
                    &mut compositor,
                    hwnd,
                    &visible_flag,
                    &banner_active_flag,
                );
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
                    banner_mode || (st.is_recognized && !st.cancelled),
                    &mut tree_dirty,
                    &mut deferred,
                );
                if trail_ok {
                    st.live_stroke_surface = true;
                }
            } else if st.live_stroke_surface || comp.trail_bound {
                unsafe {
                    let _ = comp.trail_visual.SetContent(None);
                }
                comp.trail_bound = false;
                st.live_stroke_surface = false;
                tree_dirty = true;
            }

            if trail_ok {
                let toast_ok = if show_toast {
                    comp.render_toast_ex(
                        &gfx,
                        &effective_text,
                        st.excessive,
                        banner_mode || (st.is_recognized && !st.cancelled),
                        st.is_fading,
                        if standalone_mode || banner_mode {
                            0.0
                        } else {
                            st.pulse_intensity
                        },
                        st.fade_alpha,
                        st.style.hud_position,
                        display_meta.work_rect,
                        anchor,
                        virt,
                        dpi_scale,
                        trail_rgb,
                        &palette,
                        i18n,
                        banner_mode,
                        standalone_mode,
                        st.standalone_toast_icon,
                        &mut tree_dirty,
                    )
                } else {
                    comp.hide_toast(&mut tree_dirty);
                    true
                };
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

                if draw_line || (show_toast && toast_ok) {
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
                                SWP_NOMOVE
                                    | SWP_NOSIZE
                                    | SWP_NOACTIVATE
                                    | SWP_NOOWNERZORDER
                                    | SWP_SHOWWINDOW,
                            );
                            if !was_visible {
                                let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                            }
                        }
                    }
                    presented = true;
                }
            } else {
                // 设备丢失或单帧渲染失败，记录诊断并清空回退 GDI
                t3k_warn!(
                    "手势 DComp 轨迹帧渲染失败，重置合成器并平滑回退 GDI 分层渲染 (epoch={}, points={})",
                    st.active_epoch,
                    st.points.len()
                );
                deferred.release();
                compositor = None;
                last_comp_fail = Some(Instant::now());
            }
        }

        // 8. GDI Layered 兼容降级路径（Win10 老驱动 / Server 2019 / WARP / RDP）
        if !presented {
            presented = render_layered_fallback_frame(
                &mut st,
                &effective_text,
                virt,
                display_meta.work_rect,
                anchor,
                dpi_scale,
                trail_rgb,
                show_toast,
                draw_line,
                banner_mode,
                standalone_mode,
            );
        }
        drop(_frame_trim_guard);

        if presented {
            if !visible_flag.swap(true, Ordering::AcqRel) {
                mark_layered_window_visible("gesture_trail_overlay", now_epoch_ms());
            }
            if banner_mode {
                st.screen_record_banner_presented = true;
            }
            if st.is_fading && !st.fade_clock_started {
                st.fade_start = Instant::now();
                st.fade_clock_started = true;
                if standalone_mode {
                    st.post_pulse_baked = true;
                }
            }
        } else if st.is_fading {
            hide_all(
                &mut st,
                &mut compositor,
                hwnd,
                &visible_flag,
                &banner_active_flag,
            );
            pacer.set_idle();
            continue;
        }

        pacer.advance_deadline();
    }

    // 优雅收尾销毁所有窗口与 DComp 资源（严格先释放所有 COM 图形对象再 DestroyWindow 与 CoUninitialize）
    hide_all(
        &mut st,
        &mut compositor,
        hwnd,
        &visible_flag,
        &banner_active_flag,
    );
    active_or_pending.store(false, Ordering::Release);
    drop(compositor);
    drop(gfx);
    drop(mmcss);
    unsafe {
        if st.layered_fallback_hwnd != 0 {
            let fb_hwnd = HWND(st.layered_fallback_hwnd as *mut c_void);
            if IsWindow(Some(fb_hwnd)).as_bool() {
                let _ = DestroyWindow(fb_hwnd);
            }
            st.layered_fallback_hwnd = 0;
        }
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
    effective_text: &str,
    virt: ScreenRect,
    work_rect: ScreenRect,
    anchor: TrackPoint,
    dpi_scale: f32,
    trail_rgb: (f32, f32, f32),
    show_toast: bool,
    draw_line: bool,
    banner_mode: bool,
    standalone_mode: bool,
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
    let est_w = ((if banner_mode { 760.0 } else { 420.0 }) * dpi_scale).ceil() as i32;
    let est_h = (116.0 * dpi_scale).ceil() as i32;
    let hud_center = if banner_mode {
        compute_screen_record_banner_center(work_rect, dpi_scale)
    } else {
        let effective_pos = if standalone_mode {
            resolve_standalone_toast_hud_position(st.style.hud_position)
        } else {
            st.style.hud_position
        };
        compute_gesture_hud_center(effective_pos, work_rect, anchor, est_w, est_h, dpi_scale)
    };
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
    let hud_label = effective_text.to_string();
    let style = st.style.clone();
    let recognized = banner_mode || (st.is_recognized && !st.cancelled);
    let is_fading = st.is_fading;
    let excessive = st.excessive;
    let fade_alpha = st.fade_alpha;
    let pulse = if standalone_mode || banner_mode {
        0.0
    } else {
        st.pulse_intensity
    };
    let standalone_icon = st.standalone_toast_icon;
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
                let max_w = (work_rect.width() - 32).max(200) as f32;
                if banner_mode && !excessive {
                    draw_screen_record_banner_v1725(
                        gfx,
                        rt,
                        hud_local,
                        max_w,
                        &hud_label,
                        dpi_scale,
                        trail_rgb,
                        palette,
                        fade_alpha,
                        i18n,
                    );
                } else if standalone_mode && !excessive {
                    draw_standalone_toast_v1725(
                        gfx,
                        rt,
                        hud_local,
                        max_w,
                        &hud_label,
                        standalone_icon,
                        dpi_scale,
                        trail_rgb,
                        palette,
                        fade_alpha,
                        i18n,
                    );
                } else {
                    draw_hud_card_v1725(
                        gfx,
                        rt,
                        hud_local,
                        max_w,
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
