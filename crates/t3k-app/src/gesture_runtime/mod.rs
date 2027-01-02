//! 四线程无锁鼠标手势运行时 (`GestureRuntime`) — 1:1 复刻原版流畅、零阻塞、零连坐架构。
//!
//! 线程拓扑（与 `WH_MOUSE_LL` 独立输入线程 100% 物理隔离）：
//! 1. `t3k-gesture-dispatch` (`THREAD_PRIORITY_HIGHEST`)：等待 Win32 `wake_event`，批量排空
//!    `GestureHookFilter` 的 Wait-Free 4096 槽 SPSC 环形缓冲并驱动 `GestureEngineState`；
//! 2. `t3k-gesture-action`：FIFO 有界队列（上限 32），顺序执行两阶段 10ms 点击补发、
//!    `SendKeys` / 40ms 关窗闭环 / 全部 `BuiltinCommand` / `RunProgram` / `ShellCommand` / `LuaScript`；
//! 3. `t3k-gesture-watchdog`：40ms(追踪)/80ms(空闲) 低开销看门狗，同步配置修订、刷新前台绕行掩码
//!    （全屏游戏 / 远控 VM / 32 款专业 CAD·UG·EDA·3D / ScopeRule / 任务栏·桌面 0ms 直通），
//!    并处理初始超时、停顿取消、UIPI 漏发抬起与 15s 熔断；
//! 4. `t3k-gesture-context` (`THREAD_PRIORITY_HIGHEST`)：按下触发键瞬间异步解析光标下窗口与 Profile。

pub(crate) mod action_dispatch;
pub(crate) mod engine;
pub(crate) mod win32_probe;

use std::collections::VecDeque;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::json;
use t3k_actions::BuiltinCommandBus;
use t3k_gesture::module::GestureSharedState;
use t3k_gesture::{
    CloseTabFallbackPolicy, GestureAction, GestureHookFilter, GestureSpatialContext,
    GestureTargetMode, GestureTriggerMask, HookPlatformProbe, MouseEventType, ScreenEdgeZone,
    ScreenRect, TrackPoint, TriggerMode, TriggerModeState, WindowScopeContext,
    is_gesture_exempt_interactive_class_name, is_gesture_pass_through_class_name,
    is_professional_right_click_app_process, is_remote_or_vm_client_process,
    resolve_special_target_bypass,
};
use t3k_hooks::MouseHookEvent;
use t3k_ipc::{
    DEFAULT_GESTURE_TRAIL_CAPACITY, GestureTrailRingView, GestureTrailShmSlot, HostEnvelope,
    MessageBridge, NamedWakeEvent, OutboundPriority, SharedMemoryMapping, gesture_trail_shm_name,
    gesture_trail_shm_total_bytes, gesture_trail_wake_event_name,
};
use t3k_logging::t3k_info;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::Threading::{
    CreateEventW, GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_HIGHEST, WaitForSingleObject,
};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetForegroundWindow};
use windows::core::PCWSTR;

use self::engine::{AsyncContextResult, DispatchedMouseEvent, EngineEffect, GestureEngineState};
use self::win32_probe::{
    Win32HookPlatformProbe, detect_screen_edge_zone_at_point, probe_window_scope_context,
    query_live_gesture_modifiers, query_window_screen_rect, reinject_trigger_click_staged,
    reinject_trigger_down_only_guarded, should_skip_cached_foreground_reprobe,
    window_from_point_skipping_gesture_overlay,
};
use crate::input_exec::{monotonic_epoch_ms, monotonic_ms};
use crate::managed_registry::{ManagedChildRegistry, ResidentRole};

const MAX_ACTION_QUEUE_LEN: usize = 32;
/// 异步上下文同步等待预算（毫秒，1:1 对齐 `v1.7.25` `ensureTrackingContextResolvedLocked(15)`）。
const ASYNC_CONTEXT_SYNC_WAIT_MS: u64 = 15;

type WatchdogSignalPair = (Mutex<()>, Condvar);

/// 全局前台窗口变更 0ms 唤醒槽（供 `DialogWin32Host` 的 `EVENT_SYSTEM_FOREGROUND` 零开销唤醒手势看门狗）。
static FOREGROUND_WATCHDOG_CV: OnceLock<Mutex<Weak<WatchdogSignalPair>>> = OnceLock::new();

pub(crate) fn notify_global_foreground_changed() {
    if let Some(cell) = FOREGROUND_WATCHDOG_CV.get()
        && let Ok(guard) = cell.try_lock()
        && let Some(cv_pair) = guard.upgrade()
    {
        cv_pair.1.notify_one();
    }
}

pub(crate) type HotkeyDispatchCallback = Arc<dyn Fn(&str) + Send + Sync + 'static>;

enum ActionJob {
    ReinjectClick {
        trigger: MouseEventType,
    },
    ReinjectDownOnly {
        trigger: MouseEventType,
        hw_pressed: bool,
    },
    ExecuteAction {
        action: Box<GestureAction>,
        start_hwnd: usize,
        prev_foreground_hwnd: usize,
        start_pt: TrackPoint,
        end_pt: TrackPoint,
        is_edge_triggered: bool,
        target_mode: GestureTargetMode,
        close_tab_policy: CloseTabFallbackPolicy,
        #[allow(dead_code)]
        spatial: Option<GestureSpatialContext>,
    },
}

struct ContextJob {
    epoch: u64,
    initial_fg: usize,
    start_pt: TrackPoint,
    target_mode: GestureTargetMode,
}

#[derive(Default)]
struct BypassEvalCache {
    last_hwnd: usize,
    last_rect: ScreenRect,
    last_title: String,
    last_revision: u64,
    last_full_probe_ms: u64,
}

/// 冷唤醒 P3 `OverlayHost` 期间的有序屏障：
/// 防止 `ensure_resident` 提前注册管道后，高优分发线程把同 epoch 的 `TrailEnd` 抢先压入管道，
/// 导致后到的 `TrailBegin` 命中 `epoch <= ended_epoch` 被静默丢弃。
#[derive(Default)]
struct ColdWakeTrailBarrier {
    waking_epoch: u64,
    buffered_points: Vec<HostEnvelope>,
    buffered_end: Option<HostEnvelope>,
    cancelled: bool,
}

impl ColdWakeTrailBarrier {
    fn begin_wake(&mut self, epoch: u64) {
        self.waking_epoch = epoch;
        self.buffered_points.clear();
        self.buffered_end = None;
        self.cancelled = false;
    }

    fn try_buffer_point(&mut self, epoch: u64, env: HostEnvelope) -> Option<HostEnvelope> {
        if self.waking_epoch == epoch && epoch != 0 {
            if self.buffered_points.len() >= 32 {
                self.buffered_points.remove(0);
            }
            self.buffered_points.push(env);
            None
        } else {
            Some(env)
        }
    }

    fn try_buffer_end(&mut self, epoch: u64, env: HostEnvelope) -> Option<HostEnvelope> {
        if self.waking_epoch == epoch && epoch != 0 {
            self.buffered_end = Some(env);
            None
        } else {
            Some(env)
        }
    }

    fn cancel_if_matching(&mut self, epoch: u64) {
        if self.waking_epoch != 0 && (epoch == 0 || epoch >= self.waking_epoch) {
            self.cancelled = true;
            self.buffered_points.clear();
            self.buffered_end = None;
        }
    }

    fn finish_wake(
        &mut self,
        epoch: u64,
    ) -> Option<(bool, Vec<HostEnvelope>, Option<HostEnvelope>)> {
        if self.waking_epoch != epoch {
            return None;
        }
        self.waking_epoch = 0;
        let cancelled = self.cancelled;
        let pts = std::mem::take(&mut self.buffered_points);
        let end = self.buffered_end.take();
        self.cancelled = false;
        Some((cancelled, pts, end))
    }
}

/// P1 -> P3 手势高频轨迹点无锁 32KB SHM 直通生产端（彻底消灭高频 `trailPoint` JSON 序列化与管道排队）。
struct GestureTrailShmProducer {
    _mapping: SharedMemoryMapping,
    ring: GestureTrailRingView,
    wake_event: NamedWakeEvent,
}

impl GestureTrailShmProducer {
    fn create_for_namespace(ns_prefix: &str) -> Option<Self> {
        let pid = std::process::id();
        let shm_name = gesture_trail_shm_name(ns_prefix, pid);
        let ev_name = gesture_trail_wake_event_name(ns_prefix, pid);
        let total = gesture_trail_shm_total_bytes(DEFAULT_GESTURE_TRAIL_CAPACITY);
        let mut mapping = SharedMemoryMapping::create_named_rw_exclusive(&shm_name, total).ok()?;
        let base = NonNull::new(mapping.as_mut_ptr()?)?;
        let ring = unsafe {
            GestureTrailRingView::init_in_buffer(base, DEFAULT_GESTURE_TRAIL_CAPACITY as u32).ok()?
        };
        let wake_event = NamedWakeEvent::create_named(&ev_name).ok()?;
        Some(Self {
            _mapping: mapping,
            ring,
            wake_event,
        })
    }

    #[inline]
    fn push_points(&self, epoch: u64, points: &[TrackPoint], timestamp_ms: u32) {
        if points.is_empty() {
            return;
        }
        for &pt in points {
            let _ = self.ring.try_push(GestureTrailShmSlot {
                epoch,
                x: pt.x,
                y: pt.y,
                flags: 0,
                timestamp_ms,
                _reserved: [0; 2],
            });
        }
        self.wake_event.signal();
    }
}

#[derive(Default, PartialEq, Eq)]
struct LastSentTrailMeta {
    epoch: u64,
    hud_label: String,
    recognized: bool,
    cancelled: bool,
}

/// 四线程无锁手势运行时控制器。
pub struct GestureRuntime {
    shared: Arc<GestureSharedState>,
    hook_filter: Arc<GestureHookFilter>,
    probe: Arc<Win32HookPlatformProbe>,
    wake_event_raw: usize,
    engine: Arc<Mutex<GestureEngineState>>,
    registry: Arc<ManagedChildRegistry>,
    bridge: Arc<MessageBridge>,
    actions_bus: Arc<BuiltinCommandBus>,
    hotkey_dispatch: HotkeyDispatchCallback,
    action_queue: Arc<(Mutex<VecDeque<ActionJob>>, Condvar)>,
    context_slot: Arc<(Mutex<Option<ContextJob>>, Condvar)>,
    /// 异步上下文已落地代际信号（供 `ensure_tracking_context_resolved(15ms)` 零忙等同步）。
    context_done: Arc<(Mutex<u64>, Condvar)>,
    watchdog_cv: Arc<(Mutex<()>, Condvar)>,
    bypass_cache: Arc<Mutex<BypassEvalCache>>,
    cold_wake_barrier: Arc<Mutex<ColdWakeTrailBarrier>>,
    trail_shm: Option<GestureTrailShmProducer>,
    last_trail_meta: Mutex<LastSentTrailMeta>,
    /// 记录最近一次推送给 P3 的全屏录制横幅状态，用于精确捕获上升沿/下降沿。
    last_screen_record_banner_on: AtomicBool,
    /// 最近一次同步清屏屏障时间戳（用于截屏动作前确保 P3 管道 `trailHideImmediate` 严格先落地）。
    last_trail_hide_sync_ms: AtomicU64,
    keep_warm_enabled: Arc<AtomicBool>,
    packet_counter: Arc<AtomicU64>,
    running: Arc<AtomicBool>,
    workers: Mutex<Vec<JoinHandle<()>>>,
}

/// 裁决当前手势运行时是否向 P3 `OverlayHost` 开启 `keepWarm` 轻量待机保活（生产与 `Tools3000RustE2E` 沙箱同享）。
pub fn should_enable_gesture_keep_warm(
    is_test_build: bool,
    namespace_prefix: &str,
    gesture_enabled: bool,
    show_trail: bool,
    show_action_hint: bool,
    keep_warm_pref: bool,
) -> bool {
    if is_test_build
        || !keep_warm_pref
        || !gesture_enabled
        || !(show_trail || show_action_hint)
    {
        return false;
    }
    let ns = namespace_prefix.trim();
    ns == t3k_isolation::constants::PROD_NAMESPACE_PREFIX || ns == "Tools3000RustE2E"
}

impl GestureRuntime {
    pub(crate) fn new(
        shared: Arc<GestureSharedState>,
        registry: Arc<ManagedChildRegistry>,
        bridge: Arc<MessageBridge>,
        actions_bus: Arc<BuiltinCommandBus>,
        hotkey_dispatch: HotkeyDispatchCallback,
        packet_counter: Arc<AtomicU64>,
    ) -> Arc<Self> {
        let wake_event_raw = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .map(|h| h.0 as usize)
            .unwrap_or(0);
        let hook_filter = Arc::new(GestureHookFilter::new());
        let probe = Arc::new(Win32HookPlatformProbe::new(wake_event_raw));
        let engine = Arc::new(Mutex::new(GestureEngineState::new(
            Arc::clone(&shared),
            Arc::clone(&hook_filter),
        )));
        let trail_shm = if cfg!(test) {
            None
        } else {
            GestureTrailShmProducer::create_for_namespace(&registry.namespace_prefix())
        };
        let rt = Arc::new(Self {
            shared,
            hook_filter,
            probe,
            wake_event_raw,
            engine,
            registry,
            bridge,
            actions_bus,
            hotkey_dispatch,
            action_queue: Arc::new((Mutex::new(VecDeque::with_capacity(16)), Condvar::new())),
            context_slot: Arc::new((Mutex::new(None), Condvar::new())),
            context_done: Arc::new((Mutex::new(0), Condvar::new())),
            watchdog_cv: Arc::new((Mutex::new(()), Condvar::new())),
            bypass_cache: Arc::new(Mutex::new(BypassEvalCache::default())),
            cold_wake_barrier: Arc::new(Mutex::new(ColdWakeTrailBarrier::default())),
            trail_shm,
            last_trail_meta: Mutex::new(LastSentTrailMeta::default()),
            last_screen_record_banner_on: AtomicBool::new(false),
            last_trail_hide_sync_ms: AtomicU64::new(0),
            keep_warm_enabled: Arc::new(AtomicBool::new(true)),
            packet_counter,
            running: Arc::new(AtomicBool::new(false)),
            workers: Mutex::new(Vec::new()),
        });
        if let Ok(mut slot) = FOREGROUND_WATCHDOG_CV
            .get_or_init(|| Mutex::new(Weak::new()))
            .lock()
        {
            *slot = Arc::downgrade(&rt.watchdog_cv);
        }
        rt.sync_hook_filter_from_shared();
        rt
    }

    /// 供 `MouseSlotKind::Gesture` 在 `WH_MOUSE_LL` 独立输入线程上纳秒级无锁调用：
    /// **0 互斥锁、0 堆分配、0 IPC、0 SendInput、`WM_MOUSEMOVE` 恒返回 `false`！**
    #[inline]
    pub fn on_low_level_mouse_event(&self, ev: &MouseHookEvent) -> bool {
        self.packet_counter.fetch_add(1, Ordering::Relaxed);
        self.hook_filter.handle_raw_mouse_event(
            ev.msg,
            ev.x,
            ev.y,
            ev.mouse_data,
            u64::from(ev.timestamp_ms),
            &*self.probe,
        )
    }

    /// 获取底层无锁过滤器引用（供外部同步暂停态与电源恢复清理）。
    #[inline]
    pub fn hook_filter(&self) -> &Arc<GestureHookFilter> {
        &self.hook_filter
    }

    /// 启动 4 条独立后台工作线程（分发 / 动作 / 看门狗 / 异步上下文）。
    pub fn start(self: &Arc<Self>) {
        if self.running.swap(true, Ordering::AcqRel) {
            return;
        }
        self.sync_hook_filter_from_shared();
        self.refresh_foreground_bypass(true);
        self.hook_filter.set_worker_active(true);

        let mut list = Vec::with_capacity(4);

        // 1. GestureDispatchWorker (THREAD_PRIORITY_HIGHEST)
        let rt_disp = Arc::clone(self);
        if let Ok(h) = thread::Builder::new()
            .name("t3k-gesture-dispatch".to_string())
            .spawn(move || rt_disp.dispatch_worker_loop())
        {
            list.push(h);
        }

        // 2. GestureActionWorker
        let rt_act = Arc::clone(self);
        if let Ok(h) = thread::Builder::new()
            .name("t3k-gesture-action".to_string())
            .spawn(move || rt_act.action_worker_loop())
        {
            list.push(h);
        }

        // 3. GestureContextWorker (THREAD_PRIORITY_HIGHEST)
        let rt_ctx = Arc::clone(self);
        if let Ok(h) = thread::Builder::new()
            .name("t3k-gesture-context".to_string())
            .spawn(move || rt_ctx.context_worker_loop())
        {
            list.push(h);
        }

        // 4. GestureWatchdogWorker
        let rt_wd = Arc::clone(self);
        if let Ok(h) = thread::Builder::new()
            .name("t3k-gesture-watchdog".to_string())
            .spawn(move || rt_wd.watchdog_worker_loop())
        {
            list.push(h);
        }

        *self.workers.lock().unwrap_or_else(|p| p.into_inner()) = list;

        // 生产模式轻预热 OverlayHost：延迟 1.2s 异步静默建联空壳管道与挂起态高优手势渲染线程
        // （不创建 D3D11 设备，0 GPU 内存占用，冷启 0 阻塞），确保 CPU 100% 满载下首笔手势 0ms 零延迟起绘！
        if !cfg!(test)
            && !crate::elevation::is_auto_elevate_suppressed(
                &self.registry.namespace_prefix(),
                false,
                false,
            )
        {
            let rt_warm = Arc::clone(self);
            let _ = thread::Builder::new()
                .name("t3k-gest-prewarm".to_string())
                .spawn(move || {
                    thread::sleep(Duration::from_millis(1200));
                    if !rt_warm.running.load(Ordering::Acquire) {
                        return;
                    }
                    let s = rt_warm.shared.settings_snapshot();
                    if s.enabled && (s.show_trail || s.show_action_hint) {
                        let ts = monotonic_ms();
                        if rt_warm
                            .registry
                            .ensure_resident(
                                ResidentRole::OverlayHost,
                                Some(Arc::clone(&rt_warm.bridge)),
                                None,
                                true,
                                ts,
                            )
                            .is_ok()
                        {
                            rt_warm.push_gesture_visual_config_to_overlay();
                        }
                    }
                });
        }

        t3k_info!("手势引擎已启动: 手势低级鼠标钩子已接入全局单一输入源, 四线程无锁运行时就绪");
    }

    /// 安全停止 4 条后台线程（OS 关机快车道可跳过阻塞 join）。
    pub fn stop(&self, is_os_shutdown: bool) {
        if !self.running.swap(false, Ordering::AcqRel) {
            return;
        }
        self.hook_filter.set_worker_active(false);
        self.hook_filter.set_paused(true);
        self.probe.notify_worker();
        self.action_queue.1.notify_all();
        self.context_slot.1.notify_all();
        self.watchdog_cv.1.notify_all();

        if !is_os_shutdown {
            let handles = std::mem::take(&mut *self.workers.lock().unwrap_or_else(|p| p.into_inner()));
            for h in handles {
                let _ = h.join();
            }
        }
    }

    /// 电源/会话中断时取消正在进行的追踪并复位钩子状态。
    pub fn cancel_active_gesture(&self) {
        if let Ok(mut barrier) = self.cold_wake_barrier.lock() {
            barrier.cancel_if_matching(0);
        }
        let mut effects = Vec::new();
        if let Ok(mut eng) = self.engine.lock() {
            eng.cancel_tracking(&mut effects);
        }
        self.apply_effects(effects);
    }

    /// 探测当前是否正在追踪鼠标手势或触发键处于按住状态（供电源唤醒判断是否需应急刷清）。
    pub fn has_active_gesture_or_trigger(&self) -> bool {
        self.hook_filter.is_tracking() || self.hook_filter.is_trigger_button_down()
    }

    /// 将 `GestureSharedState` 的最新配置/Profiles/ScopeRules 原子同步至 `GestureHookFilter`。
    pub fn sync_hook_filter_from_shared(&self) {
        let s = self.shared.settings_snapshot();
        let paused_effective = !s.enabled
            || self.shared.is_effectively_paused(monotonic_epoch_ms())
            || s.recording_mode;
        self.hook_filter.set_screen_record_mode(s.screen_recording);
        self.hook_filter
            .set_paused(!s.screen_recording && paused_effective);
        self.hook_filter.set_bypass_modifier(s.bypass_modifier);
        self.hook_filter
            .set_rocker_drag_threshold_px(s.min_segment_distance.max(8));
        self.hook_filter.set_ignore_next_count(s.ignore_next_count);

        let mask = self.shared.compute_active_trigger_mask();
        let need_right = (mask & GestureTriggerMask::RIGHT) != 0;
        let need_mid = (mask & GestureTriggerMask::MIDDLE) != 0;
        let need_x1 = (mask & GestureTriggerMask::X1) != 0;
        let need_x2 = (mask & GestureTriggerMask::X2) != 0;
        let need_edge = (mask & GestureTriggerMask::ANY_EDGE) != 0;
        let active_btn_count =
            usize::from(need_right) + usize::from(need_mid) + usize::from(need_x1) + usize::from(need_x2);
        let reconciled = if active_btn_count == 1 && !need_edge {
            if need_right {
                TriggerMode::RightOnly
            } else if need_mid {
                TriggerMode::MiddleOnly
            } else if need_x1 {
                TriggerMode::X1Only
            } else {
                TriggerMode::X2Only
            }
        } else if active_btn_count > 1 || (need_edge && (need_mid || need_x1 || need_x2)) {
            TriggerMode::All
        } else if active_btn_count == 1 && need_edge {
            if need_right {
                TriggerMode::RightOnly
            } else {
                TriggerMode::All
            }
        } else {
            s.trigger_mode
        };
        self.hook_filter.set_trigger_mode(reconciled);
        self.hook_filter.set_active_trigger_mask(mask);
        self.hook_filter
            .set_bound_stroke_suffix_mask(self.shared.compute_bound_stroke_suffix_mask());

        let (rocker_on, rl, lr, rm, lm) = self.shared.compute_rocker_bindings_for_profile(None);
        self.hook_filter
            .set_rocker_bindings(rocker_on, rl, lr, rm, lm);
        // `#499` 同步桌面/任务栏空白处左键双击 (`LDBL`) 钩子布防位
        self.hook_filter
            .set_left_double_click_armed(self.shared.has_any_enabled_empty_space_double_click());
        // `#331` 配置变更/恢复/切键时自动复位 SendInput 熔断器，避免偶发杀软拦截永久锁死触发键
        if s.enabled && !paused_effective {
            self.shared.reinject_guard().clear_all();
            self.hook_filter.set_reinject_blocked_button_mask(0);
        }

        // 全屏手势直绘录制横幅上升沿/下降沿自动联动 P3
        let prev_sr = self
            .last_screen_record_banner_on
            .swap(s.screen_recording, Ordering::AcqRel);
        if s.screen_recording && !prev_sr {
            if let Ok(mut eng) = self.engine.lock() {
                eng.mark_screen_record_started();
            }
            let banner = "屏幕录制手势中：按住触发键划出轨迹或按滚轮/摇杆，按 Esc 取消";
            self.send_overlay_gesture_cmd_with_wake(
                "setScreenRecordBanner",
                json!({ "text": banner }),
            );
        } else if !s.screen_recording && prev_sr {
            if let Ok(mut eng) = self.engine.lock() {
                eng.clear_screen_record_session();
            }
            let _ = self.registry.send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd(
                    "gesture",
                    "finishScreenRecordBanner",
                    json!({ "capturedLabel": "" }),
                ),
                OutboundPriority::ControlHigh,
            );
        }

        // 同步任务栏 / 桌面 0ms 直通位
        let profiles = self.shared.profiles_snapshot();
        let eval_tb = self.shared.scope_engine().evaluate(&WindowScopeContext {
            process_name: "explorer.exe".to_string(),
            class_name: "Shell_TrayWnd".to_string(),
            is_taskbar: true,
            ..Default::default()
        });
        let eval_desk = self.shared.scope_engine().evaluate(&WindowScopeContext {
            process_name: "explorer.exe".to_string(),
            class_name: "Progman".to_string(),
            is_desktop: true,
            ..Default::default()
        });
        let tb = resolve_special_target_bypass(
            eval_tb.as_deref(),
            &profiles,
            "special_taskbar",
            true,
        );
        let dk = resolve_special_target_bypass(
            eval_desk.as_deref(),
            &profiles,
            "special_desktop",
            false,
        );
        self.hook_filter
            .set_taskbar_bypass_state(tb.right, tb.middle, tb.all);
        self.hook_filter
            .set_desktop_bypass_state(dk.right, dk.middle, dk.all);
        self.push_gesture_visual_config_to_overlay();
    }

    /// 动态更新 `/gesture/keepWarm` 与 `--no-keep-warm` 解析后的有效保活开关。
    pub fn set_keep_warm_enabled(&self, enabled: bool) {
        self.keep_warm_enabled.store(enabled, Ordering::Release);
    }

    /// 将当前手势视觉样式与轻量待机保活状态实时同步至 P3 `Tools3000_Overlay.exe`。
    pub fn push_gesture_visual_config_to_overlay(&self) {
        let s = self.shared.settings_snapshot();
        let keep_warm = should_enable_gesture_keep_warm(
            cfg!(test),
            &self.registry.namespace_prefix(),
            s.enabled,
            s.show_trail,
            s.show_action_hint,
            self.keep_warm_enabled.load(Ordering::Acquire),
        );
        let _ = self.registry.send_resident_envelope(
            ResidentRole::OverlayHost,
            &HostEnvelope::cmd(
                "gesture",
                "configure",
                json!({
                    "enabled": s.enabled,
                    "showTrail": s.show_trail,
                    "showActionHint": s.show_action_hint,
                    "fadeEnabled": s.trail_fade_enabled,
                    "hudPosition": s.hud_position.as_str(),
                    "trailColorMode": s.trail_color_mode,
                    "trailColor": s.trail_color,
                    "trailWidth": s.trail_width,
                    "trailOutlineWidth": s.trail_outline_width,
                    "keepWarm": keep_warm,
                }),
            ),
            OutboundPriority::ControlHigh,
        );
    }

    /// 带惰性唤醒的 P3 手势指令派发（用于独立居中 OSD 与全屏录制顶部横幅）。
    fn send_overlay_gesture_cmd_with_wake(&self, method: &str, payload: serde_json::Value) {
        let env = HostEnvelope::cmd("gesture", method, payload);
        if !self.registry.send_resident_envelope(
            ResidentRole::OverlayHost,
            &env,
            OutboundPriority::ControlHigh,
        ) {
            let reg = Arc::clone(&self.registry);
            let br = Arc::clone(&self.bridge);
            let ts = monotonic_ms();
            let _ = thread::Builder::new()
                .name("t3k-gest-osd-wake".to_string())
                .spawn(move || {
                    if reg
                        .ensure_resident(ResidentRole::OverlayHost, Some(br), None, true, ts)
                        .is_ok()
                    {
                        let _ = reg.send_resident_envelope(
                            ResidentRole::OverlayHost,
                            &env,
                            OutboundPriority::ControlHigh,
                        );
                    }
                });
        }
    }

    /// 1:1 对齐 `v1.7.25` `ensureTrackingContextResolvedLocked(15ms)`：
    /// 松手 / 摇杆 / 滚轮 / 后缀关键事件到达时，若后台 `GestureContextWorker` 尚未落地本笔上下文，最多等待 15ms。
    fn ensure_tracking_context_resolved(&self, max_wait_ms: u64) {
        let target_epoch = match self.engine.lock() {
            Ok(eng) => {
                if !eng.is_tracking() || eng.is_profile_resolved() {
                    return;
                }
                eng.current_context_epoch()
            }
            Err(_) => return,
        };
        if target_epoch == 0 {
            return;
        }
        let deadline = Instant::now() + Duration::from_millis(max_wait_ms);
        let (lock, cv) = &*self.context_done;
        let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
        while *g < target_epoch && self.running.load(Ordering::Acquire) {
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
    }

    fn dispatch_worker_loop(&self) {
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        }
        let mut cached_fg: usize = 0;
        let mut cached_mods: u8 = 0;
        let mut cached_edge = ScreenEdgeZone::None;
        let mut effects = Vec::with_capacity(8);
        let mut total_packets: u64 = 0;

        while self.running.load(Ordering::Acquire) {
            let mut processed = 0usize;
            while processed < 128 {
                let Some(pkt) = self.hook_filter.ring().pop() else {
                    break;
                };
                processed += 1;
                total_packets += 1;
                let Some(ev_ty) = pkt.to_mouse_event_type() else {
                    continue;
                };
                let is_tracking = self.hook_filter.is_tracking();
                let starting_left = ev_ty == MouseEventType::LeftDown && !is_tracking;
                let need_refresh_meta = matches!(
                    ev_ty,
                    MouseEventType::RightDown
                        | MouseEventType::MiddleDown
                        | MouseEventType::X1Down
                        | MouseEventType::X2Down
                ) || starting_left
                    || (matches!(ev_ty, MouseEventType::WheelUp | MouseEventType::WheelDown)
                        && !is_tracking);

                if need_refresh_meta {
                    let fg = unsafe { GetForegroundWindow() };
                    cached_fg = fg.0 as usize;
                    cached_mods = query_live_gesture_modifiers();
                    let raw_edge = detect_screen_edge_zone_at_point(pkt.x, pkt.y, 4);
                    cached_edge = self.hook_filter.active_screen_edge_zone(raw_edge, ev_ty);
                }

                let ev = DispatchedMouseEvent {
                    event_type: ev_ty,
                    position: TrackPoint::new(pkt.x, pkt.y),
                    timestamp_ms: pkt.timestamp_ms,
                    down_was_suppressed: pkt.down_was_suppressed(),
                    has_left_hold_truth: pkt.has_left_hold_truth(),
                    left_hold_truth: pkt.left_hold_truth(),
                    foreground_hwnd: cached_fg,
                    modifiers: cached_mods,
                    edge_zone: cached_edge,
                };

                // 关键终结/组合事件到达前同步等待异步上下文（上限 15ms，彻底消灭极速划动误用 default Profile 或漏黑名单）
                if is_tracking
                    && matches!(
                        ev_ty,
                        MouseEventType::RightUp
                            | MouseEventType::MiddleUp
                            | MouseEventType::X1Up
                            | MouseEventType::X2Up
                            | MouseEventType::LeftDown
                            | MouseEventType::MiddleDown
                            | MouseEventType::WheelUp
                            | MouseEventType::WheelDown
                    )
                {
                    self.ensure_tracking_context_resolved(ASYNC_CONTEXT_SYNC_WAIT_MS);
                }

                effects.clear();
                if let Ok(mut eng) = self.engine.lock() {
                    eng.on_mouse_event(ev, &mut effects);
                }
                if !effects.is_empty() {
                    self.apply_effects(std::mem::take(&mut effects));
                }

                if matches!(
                    ev_ty,
                    MouseEventType::RightUp
                        | MouseEventType::MiddleUp
                        | MouseEventType::X1Up
                        | MouseEventType::X2Up
                        | MouseEventType::LeftUp
                ) || (matches!(ev_ty, MouseEventType::WheelUp | MouseEventType::WheelDown)
                    && !self.hook_filter.is_trigger_button_down()
                    && !self.hook_filter.is_tracking())
                {
                    cached_fg = 0;
                    cached_mods = 0;
                    cached_edge = ScreenEdgeZone::None;
                }
            }

            if processed == 0 {
                let wait_ms = if self.hook_filter.is_trigger_button_down()
                    || self.hook_filter.is_tracking()
                {
                    2
                } else {
                    250
                };
                if self.wake_event_raw != 0 {
                    unsafe {
                        let _ = WaitForSingleObject(
                            HANDLE(self.wake_event_raw as *mut c_void),
                            wait_ms,
                        );
                    }
                } else {
                    thread::sleep(Duration::from_millis(u64::from(wait_ms)));
                }
            }
        }
        t3k_info!(
            "GestureDispatchWorker: 异步手势输入分发工作线程已安全停止, 累计处理包数={}",
            total_packets
        );
    }

    fn context_worker_loop(&self) {
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        }
        while self.running.load(Ordering::Acquire) {
            let job = {
                let (lock, cv) = &*self.context_slot;
                let mut g = lock.lock().unwrap_or_else(|p| p.into_inner());
                while g.is_none() && self.running.load(Ordering::Acquire) {
                    g = cv.wait(g).unwrap_or_else(|p| p.into_inner());
                }
                if !self.running.load(Ordering::Acquire) {
                    break;
                }
                g.take()
            };
            let Some(job) = job else {
                continue;
            };
            let target = match job.target_mode {
                GestureTargetMode::Foreground => {
                    if job.initial_fg != 0 {
                        Some(HWND(job.initial_fg as *mut c_void))
                    } else {
                        None
                    }
                }
                GestureTargetMode::UnderPointer | GestureTargetMode::EndPointer => {
                    window_from_point_skipping_gesture_overlay(job.start_pt.x, job.start_pt.y)
                        .or_else(|| {
                            (job.initial_fg != 0).then_some(HWND(job.initial_fg as *mut c_void))
                        })
                }
            };
            let settings = self.shared.settings_snapshot();
            let (disabled, profile_name, target_raw) = if let Some(hwnd) = target {
                let (ctx, _, _) = probe_window_scope_context(hwnd);
                if is_gesture_exempt_interactive_class_name(&ctx.class_name) {
                    (true, None, hwnd.0 as usize)
                } else {
                    let evaluated = self.shared.scope_engine().evaluate(&ctx);
                    match evaluated {
                        None => (true, None, hwnd.0 as usize),
                        Some(pname) => {
                            let prof_opt = (!pname.is_empty()).then_some(pname);
                            // 专业右键软件自动避让（覆盖全部触发模式，除非用户在专属 Profile 显式开启右键）
                            let pro_blocked = settings.auto_bypass_pro_right_click_apps
                                && is_professional_right_click_app_process(&ctx.process_name)
                                && prof_opt.as_deref().is_none_or(|n| {
                                    self.shared
                                        .profile_snapshot(n)
                                        .is_none_or(|p| p.get_trigger_state("right") != TriggerModeState::Enabled)
                                });
                            (pro_blocked, prof_opt, hwnd.0 as usize)
                        }
                    }
                }
            } else {
                (false, None, 0)
            };

            let mut effects = Vec::new();
            if let Ok(mut eng) = self.engine.lock() {
                eng.apply_async_context(
                    AsyncContextResult {
                        epoch: job.epoch,
                        disabled,
                        target_hwnd: target_raw,
                        profile_name,
                    },
                    &mut effects,
                );
            }
            {
                let (dlock, dcv) = &*self.context_done;
                if let Ok(mut done_ep) = dlock.lock()
                    && job.epoch > *done_ep
                {
                    *done_ep = job.epoch;
                }
                dcv.notify_all();
            }
            if !effects.is_empty() {
                self.apply_effects(effects);
            }
        }
    }

    fn watchdog_worker_loop(&self) {
        while self.running.load(Ordering::Acquire) {
            let fast = self.hook_filter.is_tracking() || self.hook_filter.is_screen_record_mode();
            let wait_ms = if fast { 40 } else { 80 };
            {
                let (lock, cv) = &*self.watchdog_cv;
                let g = lock.lock().unwrap_or_else(|p| p.into_inner());
                let _ = cv.wait_timeout(g, Duration::from_millis(wait_ms));
            }
            if !self.running.load(Ordering::Acquire) {
                break;
            }

            // 1. 监听设置修订与定时暂停到期 -> 实时热同步钩子状态
            let rev = self.shared.revision();
            let rev_changed = self
                .bypass_cache
                .lock()
                .map(|c| c.last_revision != rev)
                .unwrap_or(false);
            let s = self.shared.settings_snapshot();
            let expired_pause =
                s.paused && s.pause_until_epoch_ms > 0 && monotonic_epoch_ms() >= s.pause_until_epoch_ms;
            if expired_pause {
                self.shared.set_paused(false);
            }
            if rev_changed || expired_pause {
                self.sync_hook_filter_from_shared();
            }

            // 2. 空闲态低频刷新前台窗口绕行掩码（全屏游戏 / 远控 VM / CAD·UG·EDA·3D / ScopeRule）
            if !self.hook_filter.is_tracking() && !self.hook_filter.is_screen_record_mode() {
                self.refresh_foreground_bypass(rev_changed);
            }

            // 3. 追踪态驱动看门狗（初始超时 / 停顿取消 / UIPI 漏发抬起 / 8s 无语 / 15s 熔断）
            if self.hook_filter.is_tracking() {
                let mut effects = Vec::new();
                if let Ok(mut eng) = self.engine.lock() {
                    eng.on_watchdog_tick(&mut effects);
                }
                if !effects.is_empty() {
                    self.apply_effects(effects);
                }
            }

            // 4. 全屏直绘手势录制态：监听 VK_ESCAPE 取消与 30s 自动超时退出
            if self.hook_filter.is_screen_record_mode() {
                let esc_down = self.probe.is_vk_physically_down(0x1B);
                let mut effects = Vec::new();
                let exited = self
                    .engine
                    .lock()
                    .map(|mut eng| eng.check_screen_record_watchdog(esc_down, &mut effects))
                    .unwrap_or(false);
                if exited {
                    self.last_screen_record_banner_on.store(false, Ordering::Release);
                    self.sync_hook_filter_from_shared();
                }
                if !effects.is_empty() {
                    self.apply_effects(effects);
                }
            }
        }
    }

    fn refresh_foreground_bypass(&self, force: bool) {
        let s = self.shared.settings_snapshot();
        let rev = self.shared.revision();
        if s.screen_recording || !s.enabled || s.paused || s.recording_mode {
            self.hook_filter.set_bypass_hook(false);
            if let Ok(mut c) = self.bypass_cache.lock() {
                c.last_revision = rev;
            }
            return;
        }

        let fg = unsafe { GetForegroundWindow() };
        let root = if !fg.0.is_null() {
            let r = unsafe { GetAncestor(fg, GA_ROOT) };
            if !r.0.is_null() { r } else { fg }
        } else {
            HWND(std::ptr::null_mut())
        };
        let root_raw = root.0 as usize;
        if root_raw == 0 {
            self.hook_filter.set_bypass_hook(false);
            if let Ok(mut c) = self.bypass_cache.lock() {
                c.last_hwnd = 0;
                c.last_revision = rev;
            }
            return;
        }

        let now_ms = monotonic_ms();
        let fast_rect = query_window_screen_rect(root);
        if let Ok(c) = self.bypass_cache.lock()
            && should_skip_cached_foreground_reprobe(
                force,
                c.last_hwnd == root_raw,
                c.last_rect == fast_rect,
                c.last_revision == rev,
                now_ms.saturating_sub(c.last_full_probe_ms),
                400,
            )
        {
            return;
        }

        let (ctx, win_rect, client_rect) = probe_window_scope_context(root);
        if is_gesture_pass_through_class_name(&ctx.class_name) {
            return;
        }

        if !force
            && let Ok(mut c) = self.bypass_cache.lock()
            && c.last_hwnd == root_raw
            && c.last_rect == win_rect
            && c.last_title == ctx.window_title
            && c.last_revision == rev
        {
            c.last_full_probe_ms = now_ms;
            return;
        }

        let mut bypass_all = false;
        let mut bypass_mask = 0u32;
        let mut fullscreen_bypass = false;
        let mut from_remote_vm = false;
        let mut active_profile_for_rocker: Option<String> = None;

        if is_gesture_exempt_interactive_class_name(&ctx.class_name) {
            bypass_all = true;
            fullscreen_bypass = true;
        } else {
            let is_remote_vm = is_remote_or_vm_client_process(&ctx.process_name);
            if s.auto_bypass_fullscreen && (ctx.is_fullscreen_or_game || is_remote_vm) {
                bypass_all = true;
                fullscreen_bypass = ctx.is_fullscreen_or_game;
                from_remote_vm = is_remote_vm && !ctx.is_fullscreen_or_game;
                if ctx.is_fullscreen_or_game {
                    self.hook_filter.set_recent_bypassed_game_hwnd(root_raw);
                }
            }
            if !bypass_all {
                match self.shared.scope_engine().evaluate(&ctx) {
                    None => bypass_all = true,
                    Some(pname) => {
                        let prof_opt = (!pname.is_empty()).then_some(pname);
                        active_profile_for_rocker = prof_opt.clone();
                        let is_pro = s.auto_bypass_pro_right_click_apps
                            && is_professional_right_click_app_process(&ctx.process_name);
                        let explicit_prof = prof_opt
                            .as_deref()
                            .and_then(|n| self.shared.profile_snapshot(n));
                        let key_disabled = |key: &str| -> bool {
                            if is_pro
                                && (key == "right" || key == "middle")
                                && explicit_prof
                                    .as_ref()
                                    .is_none_or(|p| p.get_trigger_state(key) != TriggerModeState::Enabled)
                            {
                                return true;
                            }
                            !self
                                .shared
                                .is_trigger_allowed_in_profile(prof_opt.as_deref(), key)
                        };
                        if key_disabled("right") {
                            bypass_mask |= GestureTriggerMask::RIGHT;
                        }
                        if key_disabled("middle") {
                            bypass_mask |= GestureTriggerMask::MIDDLE;
                        }
                        if key_disabled("xbutton1") {
                            bypass_mask |= GestureTriggerMask::X1;
                        }
                        if key_disabled("xbutton2") {
                            bypass_mask |= GestureTriggerMask::X2;
                        }
                        if key_disabled("left") {
                            bypass_mask |= GestureTriggerMask::LEFT;
                        }
                        // P1-6: 补齐 4 方向边缘中键单击按应用禁用位
                        if key_disabled("edge_top_middle_click") {
                            bypass_mask |= GestureTriggerMask::EDGE_TOP_MIDDLE_CLICK;
                        }
                        if key_disabled("edge_bottom_middle_click") {
                            bypass_mask |= GestureTriggerMask::EDGE_BOTTOM_MIDDLE_CLICK;
                        }
                        if key_disabled("edge_left_middle_click") {
                            bypass_mask |= GestureTriggerMask::EDGE_LEFT_MIDDLE_CLICK;
                        }
                        if key_disabled("edge_right_middle_click") {
                            bypass_mask |= GestureTriggerMask::EDGE_RIGHT_MIDDLE_CLICK;
                        }
                    }
                }
            }
        }

        let target_rect = if from_remote_vm && client_rect.is_valid() {
            client_rect
        } else {
            win_rect
        };
        let restrict_to_rect = (bypass_all || bypass_mask != 0)
            && !fullscreen_bypass
            && target_rect.is_valid()
            && s.target_mode == GestureTargetMode::UnderPointer;
        let allow_edge_wheel = bypass_all && is_remote_or_vm_client_process(&ctx.process_name);

        self.hook_filter.set_bypass_state_mask(
            bypass_all,
            bypass_mask,
            restrict_to_rect,
            target_rect,
            allow_edge_wheel,
        );

        let rocker_globally_blocked =
            !restrict_to_rect && (bypass_all || (bypass_mask & GestureTriggerMask::RIGHT) != 0);
        if rocker_globally_blocked {
            self.hook_filter
                .set_rocker_bindings(false, false, false, false, false);
        } else {
            // P1-6: 传入当前前台专属 Profile，单应用专属摇杆配置与禁用立即生效
            let (on, rl, lr, rm, lm) = self
                .shared
                .compute_rocker_bindings_for_profile(active_profile_for_rocker.as_deref());
            self.hook_filter.set_rocker_bindings(on, rl, lr, rm, lm);
        }

        if let Ok(mut c) = self.bypass_cache.lock() {
            c.last_hwnd = root_raw;
            c.last_rect = win_rect;
            c.last_title = ctx.window_title;
            c.last_revision = rev;
            c.last_full_probe_ms = now_ms;
        }
    }

    fn apply_effects(&self, effects: Vec<EngineEffect>) {
        for eff in effects {
            match eff {
                EngineEffect::RequestAsyncContext {
                    epoch,
                    initial_fg,
                    start_pt,
                    target_mode,
                } => {
                    let (lock, cv) = &*self.context_slot;
                    if let Ok(mut slot) = lock.lock() {
                        *slot = Some(ContextJob {
                            epoch,
                            initial_fg,
                            start_pt,
                            target_mode,
                        });
                    }
                    cv.notify_one();
                }
                EngineEffect::TrailBegin {
                    epoch,
                    points,
                    code,
                    hud_label,
                    recognized,
                    hud_position,
                    show_trail,
                    show_action_hint,
                    fade_enabled,
                    trail_color_mode,
                    trail_color,
                    trail_width,
                    trail_outline_width,
                } => {
                    if let Ok(mut meta) = self.last_trail_meta.lock() {
                        *meta = LastSentTrailMeta {
                            epoch,
                            hud_label: hud_label.clone(),
                            recognized,
                            cancelled: false,
                        };
                    }
                    let pts_json: Vec<serde_json::Value> =
                        points.iter().map(|p| json!([p.x, p.y])).collect();
                    let env = HostEnvelope::cmd(
                        "gesture",
                        "trailBegin",
                        json!({
                            "epoch": epoch,
                            "points": pts_json,
                            "code": code,
                            "hudLabel": hud_label,
                            "recognized": recognized,
                            "hudPosition": hud_position,
                            "showTrail": show_trail,
                            "showActionHint": show_action_hint,
                            "fadeEnabled": fade_enabled,
                            "trailColorMode": trail_color_mode,
                            "trailColor": trail_color,
                            "trailWidth": trail_width,
                            "trailOutlineWidth": trail_outline_width,
                        }),
                    );
                    if !self.registry.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &env,
                        OutboundPriority::ControlHigh,
                    ) {
                        if let Ok(mut barrier) = self.cold_wake_barrier.lock() {
                            barrier.begin_wake(epoch);
                        }
                        let reg = Arc::clone(&self.registry);
                        let br = Arc::clone(&self.bridge);
                        let eng = Arc::clone(&self.engine);
                        let hk = Arc::clone(&self.hook_filter);
                        let barrier_arc = Arc::clone(&self.cold_wake_barrier);
                        let ts = monotonic_ms();
                        let hud_pos = hud_position.clone();
                        let color_mode = trail_color_mode.clone();
                        let color_hex = trail_color.clone();
                        let _ = thread::Builder::new().name("t3k-gest-wake".into()).spawn(move || {
                            let wake_ok = reg
                                .ensure_resident(ResidentRole::OverlayHost, Some(br), None, true, ts)
                                .is_ok();
                            let Some((cancelled, buffered_pts, buffered_end)) = barrier_arc
                                .lock()
                                .ok()
                                .and_then(|mut b| b.finish_wake(epoch))
                            else {
                                return;
                            };
                            if !wake_ok || cancelled {
                                return;
                            }
                            let live_pts_opt = if hk.is_tracking()
                                && let Ok(guard) = eng.lock()
                                && guard.is_tracking()
                                && guard.current_trail_epoch() == epoch
                            {
                                Some(
                                    guard
                                        .snapshot_live_trail_points()
                                        .iter()
                                        .map(|p| json!([p.x, p.y]))
                                        .collect::<Vec<_>>(),
                                )
                            } else {
                                None
                            };
                            if live_pts_opt.is_none() && buffered_end.is_none() {
                                return;
                            }
                            let used_live = live_pts_opt.as_ref().is_some_and(|v| !v.is_empty());
                            let fresh_env = match live_pts_opt {
                                Some(live_pts) if !live_pts.is_empty() => HostEnvelope::cmd(
                                    "gesture",
                                    "trailBegin",
                                    json!({
                                        "epoch": epoch,
                                        "points": live_pts,
                                        "code": code,
                                        "hudLabel": hud_label,
                                        "recognized": recognized,
                                        "hudPosition": hud_pos,
                                        "showTrail": show_trail,
                                        "showActionHint": show_action_hint,
                                        "fadeEnabled": fade_enabled,
                                        "trailColorMode": color_mode,
                                        "trailColor": color_hex,
                                        "trailWidth": trail_width,
                                        "trailOutlineWidth": trail_outline_width,
                                    }),
                                ),
                                _ => env,
                            };
                            let _ = reg.send_resident_envelope(
                                ResidentRole::OverlayHost,
                                &fresh_env,
                                OutboundPriority::ControlHigh,
                            );
                            if !used_live {
                                for pt_env in buffered_pts {
                                    let _ = reg.send_resident_envelope(
                                        ResidentRole::OverlayHost,
                                        &pt_env,
                                        OutboundPriority::ControlHigh,
                                    );
                                }
                            }
                            if let Some(end_env) = buffered_end {
                                let _ = reg.send_resident_envelope(
                                    ResidentRole::OverlayHost,
                                    &end_env,
                                    OutboundPriority::ControlHigh,
                                );
                            }
                        });
                    }
                }
                EngineEffect::TrailPoint {
                    epoch,
                    points,
                    code,
                    hud_label,
                    recognized,
                    cancelled,
                } => {
                    let is_waking = self
                        .cold_wake_barrier
                        .lock()
                        .ok()
                        .is_some_and(|b| b.waking_epoch == epoch && epoch != 0);
                    let meta_unchanged = self.last_trail_meta.lock().ok().is_some_and(|mut m| {
                        let same = m.epoch == epoch
                            && m.hud_label == hud_label
                            && m.recognized == recognized
                            && m.cancelled == cancelled;
                        if !same {
                            m.epoch = epoch;
                            m.hud_label = hud_label.clone();
                            m.recognized = recognized;
                            m.cancelled = cancelled;
                        }
                        same
                    });
                    if !is_waking
                        && let Some(ref shm) = self.trail_shm
                    {
                        shm.push_points(epoch, &points, monotonic_ms() as u32);
                        if meta_unchanged {
                            // 纯坐标增量走无锁 32KB SHM + NamedWakeEvent 直通 P3 高优 MMCSS 线程，
                            // 彻底消灭高频点 JSON 序列化与命名管道排队（CPU 100% 满载跟手对标 WGestures 2）！
                            continue;
                        }
                    }
                    let pts_json: Vec<serde_json::Value> =
                        points.iter().map(|p| json!([p.x, p.y])).collect();
                    let env = HostEnvelope::cmd(
                        "gesture",
                        "trailPoint",
                        json!({
                            "epoch": epoch,
                            "points": pts_json,
                            "code": code,
                            "hudLabel": hud_label,
                            "recognized": recognized,
                            "cancelled": cancelled,
                        }),
                    );
                    let to_send = self
                        .cold_wake_barrier
                        .lock()
                        .ok()
                        .map_or(Some(env.clone()), |mut b| b.try_buffer_point(epoch, env));
                    if let Some(send_env) = to_send {
                        let _ = self.registry.send_resident_envelope(
                            ResidentRole::OverlayHost,
                            &send_env,
                            OutboundPriority::ControlHigh,
                        );
                    }
                }
                EngineEffect::TrailEnd {
                    epoch,
                    code,
                    hud_label,
                    recognized,
                    cancelled,
                    fade_enabled,
                } => {
                    if let Ok(mut meta) = self.last_trail_meta.lock() {
                        *meta = LastSentTrailMeta::default();
                    }
                    let env = HostEnvelope::cmd(
                        "gesture",
                        "trailEnd",
                        json!({
                            "epoch": epoch,
                            "code": code,
                            "hudLabel": hud_label,
                            "recognized": recognized,
                            "cancelled": cancelled,
                            "fadeEnabled": fade_enabled,
                        }),
                    );
                    let to_send = self
                        .cold_wake_barrier
                        .lock()
                        .ok()
                        .map_or(Some(env.clone()), |mut b| b.try_buffer_end(epoch, env));
                    if let Some(send_env) = to_send {
                        let _ = self.registry.send_resident_envelope(
                            ResidentRole::OverlayHost,
                            &send_env,
                            OutboundPriority::ControlHigh,
                        );
                    }
                }
                EngineEffect::TrailHideImmediate { epoch } => {
                    if let Ok(mut b) = self.cold_wake_barrier.lock() {
                        b.cancel_if_matching(epoch);
                    }
                    let _ = self.registry.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd(
                            "gesture",
                            "trailHideImmediate",
                            json!({ "epoch": epoch }),
                        ),
                        OutboundPriority::ControlHigh,
                    );
                    self.last_trail_hide_sync_ms
                        .store(monotonic_ms(), Ordering::Release);
                }
                EngineEffect::TrailCancel { epoch } => {
                    if let Ok(mut b) = self.cold_wake_barrier.lock() {
                        b.cancel_if_matching(epoch);
                    }
                    let _ = self.registry.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd("gesture", "trailCancel", json!({ "epoch": epoch })),
                        OutboundPriority::ControlHigh,
                    );
                }
                EngineEffect::FinishScreenRecordBanner { captured_label } => {
                    self.last_screen_record_banner_on
                        .store(false, Ordering::Release);
                    self.send_overlay_gesture_cmd_with_wake(
                        "finishScreenRecordBanner",
                        json!({ "capturedLabel": captured_label }),
                    );
                }
                EngineEffect::ReinjectClick { trigger } => {
                    self.enqueue_action_job(ActionJob::ReinjectClick { trigger });
                }
                EngineEffect::ReinjectDownOnly {
                    trigger,
                    hw_pressed,
                } => {
                    self.enqueue_action_job(ActionJob::ReinjectDownOnly {
                        trigger,
                        hw_pressed,
                    });
                }
                EngineEffect::ExecuteAction {
                    action,
                    start_hwnd,
                    prev_foreground_hwnd,
                    start_pt,
                    end_pt,
                    is_edge_triggered,
                    target_mode,
                    close_tab_policy,
                    spatial,
                } => {
                    self.enqueue_action_job(ActionJob::ExecuteAction {
                        action,
                        start_hwnd,
                        prev_foreground_hwnd,
                        start_pt,
                        end_pt,
                        is_edge_triggered,
                        target_mode,
                        close_tab_policy,
                        spatial,
                    });
                }
                EngineEffect::ScreenRecordCaptured {
                    code,
                    label,
                    edge,
                    trigger_button,
                    modifiers,
                    is_wheel,
                    is_click,
                    is_rocker,
                    is_suffix,
                    points,
                } => {
                    let pts_json: Vec<serde_json::Value> =
                        points.iter().map(|p| json!([p.x, p.y])).collect();
                    let _ = self.registry.send_resident_envelope(
                        ResidentRole::GpuiHost,
                        &HostEnvelope::event(
                            "gesture",
                            "screenRecordCaptured",
                            json!({
                                "code": code,
                                "label": label,
                                "edge": edge,
                                "triggerButton": trigger_button,
                                "modifiers": modifiers,
                                "isWheel": is_wheel,
                                "isClick": is_click,
                                "isRocker": is_rocker,
                                "isSuffix": is_suffix,
                                "points": pts_json,
                            }),
                        ),
                        OutboundPriority::ControlHigh,
                    );
                }
            }
        }
    }

    fn enqueue_action_job(&self, job: ActionJob) {
        let (lock, cv) = &*self.action_queue;
        if let Ok(mut q) = lock.lock() {
            if q.len() >= MAX_ACTION_QUEUE_LEN {
                q.pop_front();
            }
            q.push_back(job);
        }
        cv.notify_one();
    }

    fn action_worker_loop(&self) {
        while self.running.load(Ordering::Acquire) {
            let job = {
                let (lock, cv) = &*self.action_queue;
                let mut q = lock.lock().unwrap_or_else(|p| p.into_inner());
                while q.is_empty() && self.running.load(Ordering::Acquire) {
                    q = cv.wait(q).unwrap_or_else(|p| p.into_inner());
                }
                if !self.running.load(Ordering::Acquire) {
                    break;
                }
                q.pop_front()
            };
            let Some(job) = job else {
                continue;
            };
            match job {
                ActionJob::ReinjectClick { trigger } => {
                    reinject_trigger_click_staged(
                        trigger,
                        self.shared.reinject_guard(),
                        &self.hook_filter,
                        monotonic_ms(),
                        |msg| {
                            let _ = self.registry.send_resident_envelope(
                                ResidentRole::OverlayHost,
                                &HostEnvelope::cmd("toast", "show", json!({ "text": msg })),
                                OutboundPriority::ControlHigh,
                            );
                        },
                    );
                }
                ActionJob::ReinjectDownOnly {
                    trigger,
                    hw_pressed,
                } => {
                    reinject_trigger_down_only_guarded(trigger, hw_pressed, &self.hook_filter);
                }
                ActionJob::ExecuteAction {
                    action,
                    start_hwnd,
                    prev_foreground_hwnd,
                    start_pt,
                    end_pt,
                    is_edge_triggered,
                    target_mode,
                    close_tab_policy,
                    spatial,
                } => {
                    // P0-9 截屏/录屏/OCR 前清屏同步屏障：若刚刚投递了 trailHideImmediate，
                    // 等待至少 24ms 保障 P3 DComp 清屏 + DwmFlush 落帧后再启动抓屏，彻底消灭蓝线残影拍进底图！
                    if action.action_type == t3k_gesture::ActionType::BuiltinCommand
                        && action.builtin_cmd.is_screen_capture_command()
                    {
                        let hide_ts = self.last_trail_hide_sync_ms.swap(0, Ordering::AcqRel);
                        if hide_ts != 0 {
                            let elapsed = monotonic_ms().saturating_sub(hide_ts);
                            if elapsed < 24 {
                                thread::sleep(Duration::from_millis(24 - elapsed));
                            }
                        }
                    }
                    action_dispatch::execute_gesture_action_job(
                        *action,
                        start_hwnd,
                        prev_foreground_hwnd,
                        start_pt,
                        end_pt,
                        is_edge_triggered,
                        target_mode,
                        close_tab_policy,
                        spatial,
                        &self.actions_bus,
                        &self.bridge,
                        &self.hotkey_dispatch,
                    );
                }
            }
        }
    }
}

impl Drop for GestureRuntime {
    fn drop(&mut self) {
        self.stop(false);
        if self.wake_event_raw != 0 {
            unsafe {
                let _ = CloseHandle(HANDLE(self.wake_event_raw as *mut c_void));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_gesture::hook_state::{
        WM_MOUSEMOVE_CODE, WM_RBUTTONDOWN_CODE, WM_RBUTTONUP_CODE,
    };
    use t3k_gesture::{ActionType, BuiltinCommand, GestureHookPointClass, HookPlatformProbe, KeyStroke};

    struct SilentTestProbe;
    impl HookPlatformProbe for SilentTestProbe {
        fn classify_point(&self, _x: i32, _y: i32) -> GestureHookPointClass {
            GestureHookPointClass::default()
        }
        fn detect_screen_edge(&self, _x: i32, _y: i32) -> ScreenEdgeZone {
            ScreenEdgeZone::None
        }
        fn is_bypass_modifier_pressed(&self, _m: t3k_gesture::GestureBypassModifier) -> bool {
            false
        }
        fn is_logical_left_button_physically_down(&self) -> bool {
            false
        }
        fn is_vk_physically_down(&self, _vk: u16) -> bool {
            false
        }
        fn notify_worker(&self) {}
    }

    #[test]
    fn legacy_v1725_config_json_loads_profiles_builtin_indices_and_settings_losslessly() {
        let shared = Arc::new(GestureSharedState::new());
        let legacy_cfg = json!({
            "enabled": true,
            "triggerButton": "right",
            "trailVisible": true,
            "trailFadeEnabled": true,
            "showActionHint": true,
            "minSegmentDistance": 28,
            "shapeMatchThreshold": 80,
            "enableRockerGestures": true,
            "pauseCancelEnabled": true,
            "pauseCancelMs": 750,
            "bypassModifier": "shift",
            "targetMode": "underPointer",
            "profiles": [
                {
                    "name": "default",
                    "mappings": [
                        {
                            "id": "D-R",
                            "enabled": true,
                            "gestureCode": "D-R",
                            "action": { "type": 2, "builtinCmd": 1, "name": "关闭标签页" }
                        },
                        {
                            "id": "U-D",
                            "enabled": true,
                            "gestureCode": "U-D",
                            "action": { "type": 0, "keyStroke": "Ctrl+R", "name": "刷新" }
                        },
                        {
                            "id": "RightEdge+WheelUp",
                            "enabled": true,
                            "gestureCode": "RightEdge+WheelUp",
                            "action": { "type": 2, "builtinCmd": 44, "name": "当前应用音量加" }
                        },
                        {
                            "id": "L-R",
                            "enabled": true,
                            "gestureCode": "L-R",
                            "action": { "type": 2, "builtinCmd": 10, "name": "屏幕截图" }
                        }
                    ],
                    "triggerStates": {
                        "right": "enabled"
                    }
                }
            ]
        });
        shared.load_from_config_json(&legacy_cfg);

        let snap = shared.settings_snapshot();
        assert_eq!(snap.min_segment_distance, 28);
        assert_eq!(snap.pause_cancel_ms, 750);
        assert_eq!(snap.bypass_modifier, t3k_gesture::GestureBypassModifier::Shift);

        // 验证原版 C++ BuiltinCommand 编号 1/10/44 精确映射不发生错位！
        assert_eq!(
            shared.resolve_action(None, "D-R").unwrap().builtin_cmd,
            BuiltinCommand::CloseTab
        );
        assert_eq!(
            shared.resolve_action(None, "L-R").unwrap().builtin_cmd,
            BuiltinCommand::TakeScreenshot
        );
        assert_eq!(
            shared
                .resolve_action(None, "RightEdge+WheelUp")
                .unwrap()
                .builtin_cmd,
            BuiltinCommand::AppVolumeUp
        );
        let refresh = shared.resolve_action(None, "U-D").unwrap();
        assert_eq!(refresh.action_type, ActionType::SendKeys);
        assert_eq!(refresh.key_stroke.to_display_string(), "Ctrl+R");
    }

    #[test]
    fn high_rate_1000hz_right_drag_through_hook_filter_never_swallows_move_or_blocks() {
        let shared = Arc::new(GestureSharedState::new());
        let filter = Arc::new(GestureHookFilter::new());
        let mut engine = GestureEngineState::new(Arc::clone(&shared), Arc::clone(&filter));
        let probe = SilentTestProbe;

        let t0 = std::time::Instant::now();
        // 模拟 1000Hz 右键按住划出 D-R 共 500 帧，校验 0 帧吞掉 WM_MOUSEMOVE
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONDOWN_CODE, 400, 300, 0, 1000, &probe));
        for i in 1..=250 {
            assert!(!filter.handle_raw_mouse_event(
                WM_MOUSEMOVE_CODE,
                400,
                300 + i,
                0,
                1000 + i as u64,
                &probe
            ));
        }
        for i in 1..=250 {
            assert!(!filter.handle_raw_mouse_event(
                WM_MOUSEMOVE_CODE,
                400 + i,
                550,
                0,
                1250 + i as u64,
                &probe
            ));
        }
        assert!(filter.handle_raw_mouse_event(WM_RBUTTONUP_CODE, 650, 550, 0, 1501, &probe));
        let hook_elapsed = t0.elapsed();
        assert!(
            hook_elapsed < Duration::from_millis(20),
            "502 hook packets must finish lock-free within 20ms, took {hook_elapsed:?}"
        );

        let mut all_effects = Vec::new();
        while let Some(pkt) = filter.ring().pop() {
            let ev_ty = pkt.to_mouse_event_type().unwrap();
            engine.on_mouse_event(
                DispatchedMouseEvent {
                    event_type: ev_ty,
                    position: TrackPoint::new(pkt.x, pkt.y),
                    timestamp_ms: pkt.timestamp_ms,
                    down_was_suppressed: pkt.down_was_suppressed(),
                    has_left_hold_truth: pkt.has_left_hold_truth(),
                    left_hold_truth: pkt.left_hold_truth(),
                    foreground_hwnd: 0,
                    modifiers: 0,
                    edge_zone: ScreenEdgeZone::None,
                },
                &mut all_effects,
            );
        }
        assert!(all_effects
            .iter()
            .any(|e| matches!(e, EngineEffect::TrailBegin { .. })));
        assert!(all_effects
            .iter()
            .any(|e| matches!(e, EngineEffect::TrailEnd { recognized: true, .. })));
        assert!(all_effects.iter().any(|e| matches!(
            e,
            EngineEffect::ExecuteAction { action, .. }
            if action.action_type == ActionType::SendKeys
                && action.key_stroke == KeyStroke::parse_str("Ctrl+W")
        )));
    }

    #[test]
    fn professional_cad_and_remote_vm_and_reinject_breaker_policies_match_v1725() {
        assert!(is_professional_right_click_app_process("acad.exe"));
        assert!(is_professional_right_click_app_process("SLDWORKS.EXE"));
        assert!(is_professional_right_click_app_process("CAXA2026.exe"));
        assert!(is_professional_right_click_app_process("blender.exe"));
        assert!(!is_professional_right_click_app_process("chrome.exe"));

        assert!(is_remote_or_vm_client_process("mstsc.exe"));
        assert!(is_remote_or_vm_client_process("vmware.exe"));
        assert!(is_remote_or_vm_client_process("ToDesk.exe"));
        assert!(!is_remote_or_vm_client_process("Code.exe"));
    }

    #[test]
    fn live_dual_process_gesture_trail_and_1000hz_stress_without_stealing_cursor() {
        use std::path::PathBuf;
        use std::time::Instant;
        use t3k_isolation::RuntimeNamespace;
        use windows::Win32::Foundation::LPARAM;
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible,
        };
        use windows::core::BOOL;

        let Ok(bin_dir_str) = std::env::var("TOOLS3000_LIVE_OVERLAY_DIR") else {
            return;
        };
        let bin_dir = PathBuf::from(bin_dir_str);
        if !bin_dir.join("Tools3000_Overlay.exe").is_file() {
            panic!(
                "TOOLS3000_LIVE_OVERLAY_DIR 缺少 Tools3000_Overlay.exe: {}",
                bin_dir.display()
            );
        }

        unsafe extern "system" fn find_overlay_trail_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let state = unsafe { &mut *(lparam.0 as *mut (u32, bool)) };
            let mut pid = 0u32;
            unsafe {
                let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
            }
            if pid != state.0 {
                return BOOL(1);
            }
            let mut cls = [0u16; 128];
            let len = unsafe { GetClassNameW(hwnd, &mut cls) } as usize;
            let name = String::from_utf16_lossy(&cls[..len]);
            if (name == "Tools3000_GestureOverlay" || name == "Tools3000_GestureTrailOverlay")
                && unsafe { IsWindowVisible(hwnd).as_bool() }
            {
                state.1 = true;
                return BOOL(0);
            }
            BOOL(1)
        }

        let is_trail_visible_for_pid = |pid: u32| -> bool {
            if pid == 0 {
                return false;
            }
            let mut state = (pid, false);
            unsafe {
                let _ = EnumWindows(
                    Some(find_overlay_trail_cb),
                    LPARAM(&mut state as *mut (u32, bool) as isize),
                );
            }
            state.1
        };

        let data_dir = std::env::temp_dir().join(format!(
            "t3k_live_gest_dual_{}_{}",
            std::process::id(),
            monotonic_ms()
        ));
        let _ = std::fs::create_dir_all(&data_dir);
        let ns = RuntimeNamespace {
            prefix: format!("T3kGestLive{}", std::process::id()),
            allow_scm_service: false,
            data_dir_override: Some(data_dir.clone()),
            repo_isolation_root: None,
        };

        let shared = Arc::new(GestureSharedState::new());
        // 关闭自动全屏/远控绕行，确保无论用户前台打开什么软件（如 VMware），隔离测试均确定性运行且绝不向任何窗口发键
        shared.load_from_config_json(&json!({
            "enabled": true,
            "paused": false,
            "triggerButton": "right",
            "trailVisible": true,
            "trailFadeEnabled": true,
            "showActionHint": true,
            "autoBypassFullscreen": false,
            "autoBypassProRightClickApps": false,
            "initialTimeoutMs": 2000,
            "pauseCancelEnabled": false,
            "pauseCancelMs": 800,
            "minSegmentDistance": 16,
            "profiles": [{
                "name": "default",
                "enabled": true,
                "mappings": [
                    { "gestureCode": "R-D", "enabled": true, "action": { "name": "TestRD", "type": 0, "builtinCmd": 0 } },
                    { "gestureCode": "L", "enabled": true, "action": { "name": "TestLeft", "type": 0, "builtinCmd": 0 } }
                ]
            }]
        }));

        let registry = Arc::new(ManagedChildRegistry::new(ns, bin_dir, data_dir.clone()));
        let bridge = Arc::new(MessageBridge::new());
        let actions_bus = Arc::new(BuiltinCommandBus::new());
        let packet_counter = Arc::new(AtomicU64::new(0));
        let rt = GestureRuntime::new(
            Arc::clone(&shared),
            Arc::clone(&registry),
            Arc::clone(&bridge),
            actions_bus,
            Arc::new(|_| {}),
            Arc::clone(&packet_counter),
        );
        rt.start();

        let mk = |msg: u32, x: i32, y: i32, ts: u32| MouseHookEvent {
            msg,
            x,
            y,
            mouse_data: 0,
            is_injected: false,
            extra_info: 0,
            timestamp_ms: ts,
        };

        // 1. 一次真实 R-D 划动：验证冷启拉起真实 Tools3000_Overlay.exe、450ms 停顿期间轨迹窗真实可见不被误杀、松手后 650ms 内 100% 消失
        let mut ts = 10_000u32;
        assert!(rt.on_low_level_mouse_event(&mk(WM_RBUTTONDOWN_CODE, 420, 320, ts)));
        let mut cx = 420;
        let mut cy = 320;
        for _ in 0..16 {
            cx += 12;
            ts += 10;
            // 铁律：WM_MOUSEMOVE 恒返回 false，绝不吞移动！
            assert!(!rt.on_low_level_mouse_event(&mk(WM_MOUSEMOVE_CODE, cx, cy, ts)));
            thread::sleep(Duration::from_millis(8));
        }
        // 中途停顿 450ms（超过旧版致命 220ms GetAsyncKeyState 阈值），断言真实轨迹窗仍然可见！
        thread::sleep(Duration::from_millis(450));
        let overlay_pid = registry.resident_pid(ResidentRole::OverlayHost).unwrap_or(0);
        assert!(overlay_pid > 0, "真实 Tools3000_Overlay.exe 应已被按需拉起");
        let vis_at_450 = is_trail_visible_for_pid(overlay_pid);
        if !vis_at_450 {
            if let Ok(entries) = std::fs::read_dir(data_dir.join("logs")) {
                for ent in entries.flatten() {
                    if let Ok(txt) = std::fs::read_to_string(ent.path()) {
                        eprintln!("=== {} ===\n{}", ent.path().display(), txt);
                    }
                }
            }
            rt.stop(false);
            registry.shutdown_all();
            let _ = std::fs::remove_dir_all(&data_dir);
            panic!("划动中途停顿 450ms 时 Tools3000_GestureTrailOverlay 必须保持可见 (overlay_pid={overlay_pid})");
        }

        for _ in 0..16 {
            cy += 12;
            ts += 10;
            assert!(!rt.on_low_level_mouse_event(&mk(WM_MOUSEMOVE_CODE, cx, cy, ts)));
            thread::sleep(Duration::from_millis(8));
        }
        ts += 10;
        assert!(rt.on_low_level_mouse_event(&mk(WM_RBUTTONUP_CODE, cx, cy, ts)));

        // 松手后等待 650ms（> 150ms 停留 + 180ms 淡出），断言轨迹 100% 彻底隐藏零残留！
        thread::sleep(Duration::from_millis(650));
        assert!(
            !is_trail_visible_for_pid(overlay_pid),
            "手势松手 650ms 后 Tools3000_GestureTrailOverlay 必须完全隐藏零残留"
        );

        // 2. 1000Hz 1000 点高压圆周划动：断言 0 吞移动、热路径耗时极低、松手后零残留
        let stress_t0 = Instant::now();
        ts += 1000;
        assert!(rt.on_low_level_mouse_event(&mk(WM_RBUTTONDOWN_CODE, 620, 420, ts)));
        for i in 0..1000 {
            let ang = (std::f64::consts::TAU * f64::from(i)) / 200.0;
            let px = 500 + (120.0 * ang.cos()) as i32;
            let py = 420 + (120.0 * ang.sin()) as i32;
            ts += 1;
            assert!(!rt.on_low_level_mouse_event(&mk(WM_MOUSEMOVE_CODE, px, py, ts)));
        }
        ts += 1;
        assert!(rt.on_low_level_mouse_event(&mk(WM_RBUTTONUP_CODE, 620, 420, ts)));
        let hook_1000_elapsed = stress_t0.elapsed();
        assert!(
            hook_1000_elapsed < Duration::from_millis(50),
            "1002 次无锁钩子回调应在 50ms 内完成（实际 {:?}）",
            hook_1000_elapsed
        );

        thread::sleep(Duration::from_millis(750));
        assert!(
            !is_trail_visible_for_pid(overlay_pid),
            "1000Hz 圆周高压划动松手后轨迹浮层必须 100% 消失无残留"
        );

        // 3. 连续 15 次极速连击（交替快速划动释放）验证无死锁、无残留
        for k in 0..15 {
            ts += 40;
            let bx = 460 + (k % 5) * 15;
            let by = 360 + (k % 3) * 15;
            assert!(rt.on_low_level_mouse_event(&mk(WM_RBUTTONDOWN_CODE, bx, by, ts)));
            for step in 1..=6 {
                ts += 2;
                assert!(!rt.on_low_level_mouse_event(&mk(
                    WM_MOUSEMOVE_CODE,
                    bx - step * 14,
                    by,
                    ts
                )));
            }
            ts += 2;
            assert!(rt.on_low_level_mouse_event(&mk(WM_RBUTTONUP_CODE, bx - 84, by, ts)));
            thread::sleep(Duration::from_millis(12));
        }
        thread::sleep(Duration::from_millis(700));
        assert!(
            !is_trail_visible_for_pid(overlay_pid),
            "15 次高频连击结束后轨迹浮层必须 100% 消失无残留"
        );

        // 4. 真实全核 CPU 100% 满负荷压测：开满逻辑核数计算忙等线程压满 CPU，验证高优 MMCSS + DComp 轨迹在满载下仍极速呈屏零卡段、零残留！
        let cpu_cores = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4);
        let burn_stop = Arc::new(AtomicBool::new(false));
        let mut burners = Vec::with_capacity(cpu_cores);
        for seed in 0..cpu_cores {
            let stop_flag = Arc::clone(&burn_stop);
            burners.push(thread::spawn(move || {
                let mut acc = (seed as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
                while !stop_flag.load(Ordering::Relaxed) {
                    for _ in 0..4096 {
                        acc = acc.wrapping_mul(6364136223846793005).wrapping_add(1);
                    }
                    std::hint::black_box(acc);
                }
            }));
        }
        // 等待满载线程全面打满所有 CPU 核心
        thread::sleep(Duration::from_millis(80));
        let full_load_t0 = Instant::now();
        ts += 1000;
        assert!(rt.on_low_level_mouse_event(&mk(WM_RBUTTONDOWN_CODE, 440, 340, ts)));
        let mut fx = 440;
        let mut fy = 340;
        let mut full_load_visible_ms: Option<u128> = None;
        for step in 0..24 {
            if step < 12 {
                fx += 14;
            } else {
                fy += 14;
            }
            ts += 8;
            assert!(!rt.on_low_level_mouse_event(&mk(WM_MOUSEMOVE_CODE, fx, fy, ts)));
            thread::sleep(Duration::from_millis(8));
            if full_load_visible_ms.is_none() && is_trail_visible_for_pid(overlay_pid) {
                full_load_visible_ms = Some(full_load_t0.elapsed().as_millis());
            }
        }
        if full_load_visible_ms.is_none() {
            thread::sleep(Duration::from_millis(100));
            if is_trail_visible_for_pid(overlay_pid) {
                full_load_visible_ms = Some(full_load_t0.elapsed().as_millis());
            }
        }
        ts += 8;
        assert!(rt.on_low_level_mouse_event(&mk(WM_RBUTTONUP_CODE, fx, fy, ts)));
        let vis_under_100pct = full_load_visible_ms.is_some();
        thread::sleep(Duration::from_millis(750));
        let clean_under_100pct = !is_trail_visible_for_pid(overlay_pid);
        burn_stop.store(true, Ordering::Relaxed);
        for b in burners {
            let _ = b.join();
        }
        assert!(
            vis_under_100pct,
            "全核 CPU 100% 满载 ({cpu_cores} 核) 下独立 MMCSS+DComp 轨迹窗口必须正常可见不卡段"
        );
        assert!(
            clean_under_100pct,
            "全核 CPU 100% 满载 ({cpu_cores} 核) 下松手后轨迹浮层必须 100% 消失无残留"
        );

        println!(
            "[LIVE-DUAL-E2E-PASS] overlay_pid={} | 1002_hook_calls={:?} | total_packets={} | 450ms_hold_visible=true | cpu_100pct_{}cores_visible_ms={:?} | release_residual=false",
            overlay_pid,
            hook_1000_elapsed,
            packet_counter.load(Ordering::Relaxed),
            cpu_cores,
            full_load_visible_ms
        );

        rt.stop(false);
        registry.shutdown_all();
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn cold_wake_barrier_prevents_trail_end_from_overtaking_trail_begin() {
        let mut barrier = ColdWakeTrailBarrier::default();
        barrier.begin_wake(7);

        let pt_env = HostEnvelope::cmd("gesture", "trailPoint", json!({ "epoch": 7 }));
        let end_env = HostEnvelope::cmd("gesture", "trailEnd", json!({ "epoch": 7 }));
        assert!(barrier.try_buffer_point(7, pt_env).is_none());
        assert!(barrier.try_buffer_end(7, end_env).is_none());

        // 不同 epoch 的指令不受旧冷唤醒屏障阻塞
        let other = HostEnvelope::cmd("gesture", "trailEnd", json!({ "epoch": 8 }));
        assert!(barrier.try_buffer_end(8, other).is_some());

        let (cancelled, pts, end) = barrier.finish_wake(7).expect("wake state");
        assert!(!cancelled);
        assert_eq!(pts.len(), 1);
        assert!(end.is_some());
        assert!(barrier.finish_wake(7).is_none());

        // 若冷唤醒期间收到取消，唤醒完成后不再补发旧轨迹
        barrier.begin_wake(9);
        let _ = barrier.try_buffer_end(
            9,
            HostEnvelope::cmd("gesture", "trailEnd", json!({ "epoch": 9 })),
        );
        barrier.cancel_if_matching(9);
        let (cancelled2, pts2, end2) = barrier.finish_wake(9).expect("cancelled wake state");
        assert!(cancelled2);
        assert!(pts2.is_empty());
        assert!(end2.is_none());
    }

    #[test]
    fn sandbox_e2e_and_prod_keep_warm_respect_config_and_cli_override() {
        assert!(should_enable_gesture_keep_warm(
            false,
            t3k_isolation::constants::PROD_NAMESPACE_PREFIX,
            true,
            true,
            false,
            true,
        ));
        assert!(should_enable_gesture_keep_warm(
            false,
            "Tools3000RustE2E",
            true,
            false,
            true,
            true,
        ));
        // /gesture/keepWarm = false 或 --no-keep-warm 必须同时压制生产与 E2E 沙箱保活
        assert!(!should_enable_gesture_keep_warm(
            false,
            "Tools3000RustE2E",
            true,
            true,
            true,
            false,
        ));
        assert!(!should_enable_gesture_keep_warm(
            false,
            t3k_isolation::constants::PROD_NAMESPACE_PREFIX,
            true,
            true,
            true,
            false,
        ));
        // 单元测试进程与无关沙箱保持关闭，禁用手势时关闭
        assert!(!should_enable_gesture_keep_warm(
            true,
            "Tools3000RustE2E",
            true,
            true,
            true,
            true,
        ));
        assert!(!should_enable_gesture_keep_warm(
            false,
            "Tools3000RustE2E",
            false,
            true,
            true,
            true,
        ));
    }
}
