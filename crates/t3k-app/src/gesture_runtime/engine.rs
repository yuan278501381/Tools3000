//! 手势核心状态机 (`GestureEngineState`) — 运行于独立高优先级 `GestureDispatchWorker` 线程。
//!
//! 1:1 复刻原版 `src/gesture/GestureEngine.cpp` 全部完整交互语义：
//! - 延迟激活 P3 轨迹（跨过 `minSegmentDistance` 才激活，普通右键点击 0 闪点）；
//! - 双键摇杆 4 组合 (`RButton+LClick` / `LButton+RClick` / `RButton+MClick` / `LButton+MClick`) + `#332` 权威左键快照自愈 + 摇杆未消费补发；
//! - 轨迹末端 7 种修饰后缀 (`+LClick`/`+MClick`/`+RClick`/`+X1Click`/`+X2Click`/`+WheelUp`/`+WheelDown`)；
//! - 按住触发键+滚轮 & 四边缘独立滚轮（含 120ms 虚拟桌面切换防抖）；
//! - 边缘中键单击 & 边缘滑动；
//! - 方向识别 + 单段对角展开 (`DR -> D-R`) + `$1` 形状相似度与自定义曲线兜底匹配；
//! - `instantExecute` 瞬发执行、`silentToast` 静默提示、截图/录屏/OCR 命令零残影瞬时清屏；
//! - 停顿取消 (`pauseCancelEnabled`/`pauseCancelMs`)、起始静止超时 (`initialTimeoutMs`)、UIPI 盲区漏发抬起检测、15 秒看门狗熔断与 10 秒乱画无语彩蛋；
//! - 绝不在任何路径上吞掉 `WM_MOUSEMOVE`，绝不在 `WH_MOUSE_LL` 回调里触碰任何互斥锁或 IPC！

use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Duration, Instant};

use t3k_gesture::constants::{
    DESKTOP_SPECIAL_PROFILE_NAME, EMPTY_SPACE_DOUBLE_CLICK_CODE, MOUSE_MOD_ALT, MOUSE_MOD_CTRL,
    MOUSE_MOD_SHIFT, MOUSE_MOD_WIN, TASKBAR_SPECIAL_PROFILE_NAME,
};
use t3k_gesture::module::GestureSharedState;
use t3k_gesture::{
    ActionType, BuiltinCommand, CloseTabFallbackPolicy, CompiledNamedShapeTemplate,
    CompiledShapeTemplate, Direction, EmptySpaceDoubleClickMatcher, EmptySpaceHitTarget,
    GESTURE_SPEECHLESS_MARKER, GESTURE_SPEECHLESS_THRESHOLD_MS, GestureAction, GestureHookFilter,
    GestureMapping, GestureRecognizer, GestureSpatialContext, GestureTargetMode,
    LIVE_GESTURE_MATCH_HOLD_MS, MouseEventType, PAUSE_CANCEL_JITTER_RADIUS_SQ,
    ProfileRecognitionHints, ROCKER_CODE_LEFT_MIDDLE, ROCKER_CODE_LEFT_RIGHT,
    ROCKER_CODE_RIGHT_LEFT, ROCKER_CODE_RIGHT_MIDDLE, RecognizedSegmentInfo, RecognizerConfig,
    ScreenEdgeZone, ShapeMatchCandidate, TrackPoint, TrackingSecondaryButtonDecision,
    TrackingWheelDecision, TriggerMode, allows_bare_right_code_fallback, builtin_gesture_shapes,
    cancels_gesture_tracking, compile_gesture_shape_templates, compile_named_shape_template,
    decide_tracking_secondary_button_down, decide_tracking_wheel_event, directions_to_code,
    format_full_gesture_code, format_shape_gesture_code, has_moved_beyond_pause_anchor,
    is_desktop_switch_throttled, is_gesture_exempt_interactive_class_name, is_gesture_trigger_down,
    is_within_rocker_left_move_limit, keep_live_gesture_match, resolve_stroke_mapping,
    should_clear_stale_left_hold, should_ignore_tracking_move,
    should_reinject_suppressed_rocker_miss, should_trigger_initial_timeout,
    should_trigger_pause_cancel, should_watchdog_abort_gesture, stroke_suffix_code_for_event,
    trigger_up_for,
};
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow};

use super::win32_probe::{
    detect_dpi_scale_at_point, is_point_or_foreground_higher_integrity,
    probe_empty_space_double_click_target, probe_window_scope_context,
    query_system_double_click_threshold, window_from_point_skipping_gesture_overlay,
};

/// 后台分发线程解码后的结构化鼠标事件。
#[derive(Debug, Clone, Copy)]
pub(crate) struct DispatchedMouseEvent {
    pub(crate) event_type: MouseEventType,
    pub(crate) position: TrackPoint,
    pub(crate) timestamp_ms: u64,
    pub(crate) down_was_suppressed: bool,
    pub(crate) has_left_hold_truth: bool,
    pub(crate) left_hold_truth: bool,
    pub(crate) foreground_hwnd: usize,
    pub(crate) modifiers: u8,
    pub(crate) edge_zone: ScreenEdgeZone,
}

/// 异步上下文解析结果（由 `GestureContextWorker` 产出，0 阻塞起笔）。
#[derive(Debug, Clone)]
pub(crate) struct AsyncContextResult {
    pub(crate) epoch: u64,
    pub(crate) disabled: bool,
    pub(crate) target_hwnd: usize,
    pub(crate) profile_name: Option<String>,
}

/// 引擎状态机输出到副作用执行层的指令（彻底将状态机与 IPC/SendInput/线程解耦，便于单元测试与零死锁！）。
#[derive(Debug, Clone)]
pub(crate) enum EngineEffect {
    TrailBegin {
        epoch: u64,
        points: Vec<TrackPoint>,
        code: String,
        hud_label: String,
        recognized: bool,
        hud_position: String,
        show_trail: bool,
        show_action_hint: bool,
        fade_enabled: bool,
        trail_color_mode: String,
        trail_color: String,
        trail_width: f32,
        trail_outline_width: f32,
    },
    TrailPoint {
        epoch: u64,
        points: Vec<TrackPoint>,
        code: String,
        hud_label: String,
        recognized: bool,
        cancelled: bool,
    },
    TrailEnd {
        epoch: u64,
        code: String,
        hud_label: String,
        recognized: bool,
        cancelled: bool,
        fade_enabled: bool,
    },
    TrailHideImmediate {
        epoch: u64,
    },
    TrailCancel {
        epoch: u64,
    },
    /// 无轨迹手势动作或实时状态独立居中 OSD 卡片（1:1 对齐 `GestureTrailOverlay::showStandaloneToast`）。
    StandaloneToast {
        text: String,
        icon: String,
        hold_ms: u32,
        fade_out_ms: u32,
    },
    /// 退出全屏手势录制顶部引导横幅并按需展示捕获结果卡片。
    FinishScreenRecordBanner {
        captured_label: String,
    },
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
        spatial: Option<GestureSpatialContext>,
    },
    RequestAsyncContext {
        epoch: u64,
        initial_fg: usize,
        start_pt: TrackPoint,
        target_mode: GestureTargetMode,
    },
    ScreenRecordCaptured {
        code: String,
        label: String,
        edge: String,
        trigger_button: String,
        modifiers: Vec<String>,
        is_wheel: bool,
        is_click: bool,
        is_rocker: bool,
        is_suffix: bool,
        points: Vec<TrackPoint>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrackingPhase {
    Idle,
    Tracking,
}

fn is_mouse_button_down(ev: MouseEventType) -> bool {
    matches!(
        ev,
        MouseEventType::LeftDown
            | MouseEventType::RightDown
            | MouseEventType::MiddleDown
            | MouseEventType::X1Down
            | MouseEventType::X2Down
    )
}

fn is_wheel_event(ev: MouseEventType) -> bool {
    matches!(ev, MouseEventType::WheelUp | MouseEventType::WheelDown)
}

fn trigger_key_for_down(ev: MouseEventType) -> &'static str {
    match ev {
        MouseEventType::RightDown => "right",
        MouseEventType::MiddleDown => "middle",
        MouseEventType::X1Down => "xbutton1",
        MouseEventType::X2Down => "xbutton2",
        MouseEventType::LeftDown => "left",
        _ => "",
    }
}

fn suffix_swallow_bit_for_down(ev: MouseEventType) -> u8 {
    match ev {
        MouseEventType::LeftDown => 1 << 0,
        MouseEventType::RightDown => 1 << 1,
        MouseEventType::MiddleDown => 1 << 2,
        MouseEventType::X1Down => 1 << 3,
        MouseEventType::X2Down => 1 << 4,
        _ => 0,
    }
}

fn suffix_swallow_bit_for_up(ev: MouseEventType) -> u8 {
    match ev {
        MouseEventType::LeftUp => 1 << 0,
        MouseEventType::RightUp => 1 << 1,
        MouseEventType::MiddleUp => 1 << 2,
        MouseEventType::X1Up => 1 << 3,
        MouseEventType::X2Up => 1 << 4,
        _ => 0,
    }
}

fn screen_edge_to_record_key(edge: ScreenEdgeZone) -> &'static str {
    match edge {
        ScreenEdgeZone::None => "",
        ScreenEdgeZone::Top => "top",
        ScreenEdgeZone::Bottom => "bottom",
        ScreenEdgeZone::Left => "left",
        ScreenEdgeZone::Right => "right",
    }
}

fn modifiers_to_record_list(mods: u8) -> Vec<String> {
    let mut out = Vec::new();
    if (mods & MOUSE_MOD_CTRL) != 0 {
        out.push("Ctrl".to_string());
    }
    if (mods & MOUSE_MOD_ALT) != 0 {
        out.push("Alt".to_string());
    }
    if (mods & MOUSE_MOD_SHIFT) != 0 {
        out.push("Shift".to_string());
    }
    if (mods & MOUSE_MOD_WIN) != 0 {
        out.push("Win".to_string());
    }
    out
}

fn action_hud_label(action: &GestureAction) -> String {
    if !action.name.trim().is_empty() {
        action.name.trim().to_string()
    } else if !action.description.trim().is_empty() {
        action.description.trim().to_string()
    } else {
        action.builtin_cmd.as_code().to_string()
    }
}

/// 完整鼠标手势状态机（线程安全由调用方 `Mutex` 保障，绝不在钩子回调里加锁）。
pub(crate) struct GestureEngineState {
    shared: Arc<GestureSharedState>,
    hook_filter: Arc<GestureHookFilter>,
    phase: TrackingPhase,
    recognizer: GestureRecognizer,
    trail_epoch: u64,
    active_trigger_down: MouseEventType,
    active_trigger_up: MouseEventType,
    active_down_was_suppressed: bool,
    gesture_start_pt: TrackPoint,
    gesture_end_pt: TrackPoint,
    gesture_modifiers: u8,
    gesture_edge_zone: ScreenEdgeZone,
    gesture_start_hwnd: usize,
    previous_foreground_hwnd: usize,
    active_profile_name: Option<String>,
    profile_resolved: bool,
    context_epoch: u64,
    tracking_dpi_scale: f64,
    tracking_start_time: Instant,
    last_hook_event_time: Instant,
    pause_anchor_pt: TrackPoint,
    pause_anchor_time: Instant,
    has_moved_beyond_threshold: bool,
    trail_overlay_activated: bool,
    pending_trail_points: Vec<TrackPoint>,
    /// 1000Hz 高频采样 8ms 节流攒批缓冲（杜绝节流窗内中间点静默丢弃导致轨迹发棱折线）。
    pending_shm_points: Vec<TrackPoint>,
    last_trail_send_ms: u64,
    gesture_consumed: bool,
    wheel_executed: bool,
    rocker_executed: bool,
    suffix_executed: bool,
    instant_executed: bool,
    pause_canceled: bool,
    speechless_shown: bool,
    entered_higher_integrity: bool,
    /// 全屏手势直绘捕获完成后，若触发键仍在按住状态则吞掉其配对抬起，防止录完立刻弹出系统右键菜单。
    screen_record_suppress_release: bool,
    screen_record_started_at: Option<Instant>,
    /// 桌面/任务栏空白处左键双击 (`LDBL`) 状态机（1:1 复接 `t3k_gesture::EmptySpaceDoubleClickMatcher`）。
    empty_space_dbl_matcher: EmptySpaceDoubleClickMatcher,
    last_live_code: String,
    last_live_matched_hud: String,
    last_live_matched_code: String,
    last_live_matched_at: Option<Instant>,
    last_recognized_dirs: Vec<Direction>,
    last_live_eval_pt: TrackPoint,
    last_live_eval_time: Instant,
    has_live_eval_pt: bool,
    last_desktop_switch_time: Option<Instant>,
    // 摇杆 & 后缀成对 UP 消费状态
    left_hold_active: bool,
    left_hold_moved_too_far: bool,
    left_hold_start_pt: TrackPoint,
    left_hold_start_hwnd: usize,
    left_rocker_swallow_right_up: bool,
    left_rocker_swallow_middle_up: bool,
    right_rocker_swallow_left_up: bool,
    right_rocker_swallow_middle_up: bool,
    suffix_swallow_up_mask: u8,
    // 预编译多原型方向曲线与 `$1` 自由形状模板缓存（单笔追踪复用，0 重复编译）
    compiled_shape_templates: Vec<CompiledShapeTemplate>,
    compiled_named_templates: Vec<CompiledNamedShapeTemplate>,
    compiled_prefix: String,
}

impl GestureEngineState {
    pub(crate) fn new(
        shared: Arc<GestureSharedState>,
        hook_filter: Arc<GestureHookFilter>,
    ) -> Self {
        let now = Instant::now();
        Self {
            shared,
            hook_filter,
            phase: TrackingPhase::Idle,
            recognizer: GestureRecognizer::new(RecognizerConfig::default()),
            trail_epoch: 0,
            active_trigger_down: MouseEventType::Move,
            active_trigger_up: MouseEventType::Move,
            active_down_was_suppressed: false,
            gesture_start_pt: TrackPoint::default(),
            gesture_end_pt: TrackPoint::default(),
            gesture_modifiers: 0,
            gesture_edge_zone: ScreenEdgeZone::None,
            gesture_start_hwnd: 0,
            previous_foreground_hwnd: 0,
            active_profile_name: None,
            profile_resolved: false,
            context_epoch: 0,
            tracking_dpi_scale: 1.0,
            tracking_start_time: now,
            last_hook_event_time: now,
            pause_anchor_pt: TrackPoint::default(),
            pause_anchor_time: now,
            has_moved_beyond_threshold: false,
            trail_overlay_activated: false,
            pending_trail_points: Vec::with_capacity(64),
            pending_shm_points: Vec::with_capacity(32),
            last_trail_send_ms: 0,
            gesture_consumed: false,
            wheel_executed: false,
            rocker_executed: false,
            suffix_executed: false,
            instant_executed: false,
            pause_canceled: false,
            speechless_shown: false,
            entered_higher_integrity: false,
            screen_record_suppress_release: false,
            screen_record_started_at: None,
            empty_space_dbl_matcher: EmptySpaceDoubleClickMatcher::new(),
            last_live_code: String::new(),
            last_live_matched_hud: String::new(),
            last_live_matched_code: String::new(),
            last_live_matched_at: None,
            last_recognized_dirs: Vec::new(),
            last_live_eval_pt: TrackPoint::default(),
            last_live_eval_time: now,
            has_live_eval_pt: false,
            last_desktop_switch_time: None,
            left_hold_active: false,
            left_hold_moved_too_far: false,
            left_hold_start_pt: TrackPoint::default(),
            left_hold_start_hwnd: 0,
            left_rocker_swallow_right_up: false,
            left_rocker_swallow_middle_up: false,
            right_rocker_swallow_left_up: false,
            right_rocker_swallow_middle_up: false,
            suffix_swallow_up_mask: 0,
            compiled_shape_templates: Vec::new(),
            compiled_named_templates: Vec::new(),
            compiled_prefix: String::new(),
        }
    }

    pub(crate) fn is_tracking(&self) -> bool {
        self.phase == TrackingPhase::Tracking
    }

    pub(crate) fn is_profile_resolved(&self) -> bool {
        self.profile_resolved
    }

    pub(crate) fn current_context_epoch(&self) -> u64 {
        self.context_epoch
    }

    pub(crate) fn current_trail_epoch(&self) -> u64 {
        self.trail_epoch
    }

    pub(crate) fn snapshot_live_trail_points(&self) -> Vec<TrackPoint> {
        self.recognizer.points().to_vec()
    }

    pub(crate) fn mark_screen_record_started(&mut self) {
        self.screen_record_started_at = Some(Instant::now());
        self.screen_record_suppress_release = false;
    }

    pub(crate) fn clear_screen_record_session(&mut self) {
        self.screen_record_started_at = None;
        self.screen_record_suppress_release = false;
    }

    /// 供看门狗检查全屏直绘录制是否超时（30s）或按下 Esc 取消。
    pub(crate) fn check_screen_record_watchdog(
        &mut self,
        esc_pressed: bool,
        out: &mut Vec<EngineEffect>,
    ) -> bool {
        let Some(started) = self.screen_record_started_at else {
            return false;
        };
        if esc_pressed || started.elapsed() >= Duration::from_secs(30) {
            self.screen_record_started_at = None;
            self.screen_record_suppress_release = false;
            self.shared.set_screen_recording(false);
            if self.phase == TrackingPhase::Tracking {
                self.cancel_tracking(out);
            }
            out.push(EngineEffect::FinishScreenRecordBanner {
                captured_label: String::new(),
            });
            return true;
        }
        false
    }

    /// 接收后台 `GestureContextWorker` 异步解析完的窗口与 Profile 上下文。
    pub(crate) fn apply_async_context(&mut self, res: AsyncContextResult, out: &mut Vec<EngineEffect>) {
        if self.phase != TrackingPhase::Tracking || res.epoch != self.context_epoch {
            return;
        }
        let settings = self.shared.settings_snapshot();
        let trig_key = trigger_key_for_down(self.active_trigger_down);
        let trigger_disabled = !trig_key.is_empty()
            && !self
                .shared
                .is_trigger_allowed_in_profile(res.profile_name.as_deref(), trig_key);
        if res.disabled || trigger_disabled {
            let trigger = self.active_trigger_down;
            let down_suppressed = self.active_down_was_suppressed;
            let hw_pressed = self.hook_filter.is_hardware_button_pressed(trigger);
            self.cancel_tracking(out);
            if down_suppressed {
                out.push(EngineEffect::ReinjectDownOnly {
                    trigger,
                    hw_pressed,
                });
            }
            return;
        }
        self.gesture_start_hwnd = res.target_hwnd;
        self.active_profile_name = res.profile_name;
        self.profile_resolved = true;
        let required_prefix = format_full_gesture_code(
            self.gesture_edge_zone,
            self.gesture_modifiers,
            self.active_trigger_down,
            "",
        );
        // 1:1 对齐 v1.7.25：异步 Profile 到达时同步斜向 8 方向感知掩码并无损重放已采集点
        let hints = self.shared.compute_profile_recognition_hints(
            self.active_profile_name.as_deref(),
            &required_prefix,
            settings.trigger_mode,
        );
        self.recognizer.update_profile_hints(hints);
        self.rebuild_shape_cache(&required_prefix, settings.trigger_mode);
        self.last_live_code.clear();
    }

    /// 看门狗定期调用（40ms 追踪期）：处理起始静止超时、停顿取消、UIPI 盲区漏发抬起、10s 无语彩蛋与 15s 超时熔断。
    pub(crate) fn on_watchdog_tick(&mut self, out: &mut Vec<EngineEffect>) {
        if self.phase != TrackingPhase::Tracking {
            return;
        }
        let settings = self.shared.settings_snapshot();
        let now = Instant::now();
        let elapsed_ms = now.duration_since(self.tracking_start_time).as_millis() as i64;
        let idle_ms = now.duration_since(self.last_hook_event_time).as_millis() as i64;

        // 1. UIPI 跨高权限窗口盲区漏发抬起检测
        if self.check_uipi_missed_release(idle_ms) {
            t3k_info!("手势看门狗检测到跨高权限窗 UIPI 漏发抬起，自动清理冻结手势");
            self.cancel_tracking(out);
            return;
        }

        // 2. 起始静止超时 (initialTimeoutMs)：长按不移动直接退回原生按键按下（如右键拖动/上下文操作）
        let non_stroke = self.wheel_executed || self.rocker_executed || self.suffix_executed;
        if !self.instant_executed
            && !non_stroke
            && should_trigger_initial_timeout(
                self.has_moved_beyond_threshold,
                !self.last_recognized_dirs.is_empty(),
                elapsed_ms,
                settings.initial_timeout_ms,
            )
        {
            let trigger = self.active_trigger_down;
            let down_suppressed = self.active_down_was_suppressed;
            let hw_pressed = self.hook_filter.is_hardware_button_pressed(trigger);
            self.cancel_tracking(out);
            if down_suppressed {
                out.push(EngineEffect::ReinjectDownOnly {
                    trigger,
                    hw_pressed,
                });
            }
            return;
        }

        // 3. 划动中途停顿超时自动取消 (Pause-to-Cancel)
        let paused_ms = now.duration_since(self.pause_anchor_time).as_millis() as i64;
        if should_trigger_pause_cancel(
            settings.pause_cancel_enabled,
            self.has_moved_beyond_threshold,
            self.instant_executed,
            non_stroke,
            self.pause_canceled,
            paused_ms,
            settings.pause_cancel_ms,
        ) {
            self.pause_canceled = true;
            self.gesture_consumed = true;
            if self.trail_overlay_activated {
                out.push(EngineEffect::TrailEnd {
                    epoch: self.trail_epoch,
                    code: String::new(),
                    hud_label: String::new(),
                    recognized: false,
                    cancelled: true,
                    fade_enabled: settings.trail_fade_enabled,
                });
                self.trail_overlay_activated = false;
            }
            return;
        }

        // 4. 连续乱画满 10 秒拟人「无语」彩蛋
        if !self.speechless_shown
            && self.has_moved_beyond_threshold
            && !self.instant_executed
            && !non_stroke
            && !self.pause_canceled
            && elapsed_ms >= GESTURE_SPEECHLESS_THRESHOLD_MS
        {
            self.speechless_shown = true;
            self.gesture_consumed = true;
            if settings.show_trail {
                if !self.trail_overlay_activated {
                    self.activate_overlay(out, &settings);
                }
                out.push(EngineEffect::TrailPoint {
                    epoch: self.trail_epoch,
                    points: Vec::new(),
                    code: String::new(),
                    hud_label: GESTURE_SPEECHLESS_MARKER.to_string(),
                    recognized: false,
                    cancelled: true,
                });
            }
        }

        // 5. 15 秒 / 8 秒静默强制超时熔断，彻底杜绝任何死锁冻结
        if should_watchdog_abort_gesture(elapsed_ms, idle_ms) {
            t3k_warn!(
                "手势看门狗触发超时熔断重置状态机: elapsed_ms={}, idle_ms={}",
                elapsed_ms,
                idle_ms
            );
            self.cancel_tracking(out);
        }
    }

    fn check_uipi_missed_release(&mut self, idle_ms: i64) -> bool {
        if !self.active_down_was_suppressed {
            return false;
        }
        let over_uipi = is_point_or_foreground_higher_integrity(self.gesture_end_pt);
        if over_uipi {
            self.entered_higher_integrity = true;
        }
        self.entered_higher_integrity && idle_ms >= 80
    }

    /// 消费来自 `GestureDispatchWorker` 的一条鼠标事件，产出全部副作用指令。
    pub(crate) fn on_mouse_event(&mut self, ev: DispatchedMouseEvent, out: &mut Vec<EngineEffect>) {
        let settings = self.shared.settings_snapshot();
        let screen_recording = settings.screen_recording;

        if self.screen_record_suppress_release {
            if matches!(
                ev.event_type,
                MouseEventType::RightUp
                    | MouseEventType::MiddleUp
                    | MouseEventType::X1Up
                    | MouseEventType::X2Up
                    | MouseEventType::LeftUp
            ) {
                self.screen_record_suppress_release = false;
                self.hook_filter.reset_trigger_state(true, None);
                self.reset_tracking_fields();
                return;
            }
            if ev.event_type == MouseEventType::Move {
                return;
            }
            self.screen_record_suppress_release = false;
        }

        if !screen_recording && (!settings.enabled || settings.paused || settings.recording_mode) {
            let _ = self.consume_paired_up(ev.event_type);
            if self.phase == TrackingPhase::Tracking {
                self.cancel_tracking(out);
            }
            return;
        }

        match self.phase {
            TrackingPhase::Idle => self.on_idle_event(ev, &settings, out),
            TrackingPhase::Tracking => self.on_tracking_event(ev, &settings, out),
        }
    }

    fn consume_paired_up(&mut self, ty: MouseEventType) -> bool {
        if ty == MouseEventType::RightUp && self.left_rocker_swallow_right_up {
            self.left_rocker_swallow_right_up = false;
            return true;
        }
        if ty == MouseEventType::MiddleUp && self.left_rocker_swallow_middle_up {
            self.left_rocker_swallow_middle_up = false;
            return true;
        }
        if ty == MouseEventType::LeftUp && self.right_rocker_swallow_left_up {
            self.right_rocker_swallow_left_up = false;
            return true;
        }
        if ty == MouseEventType::MiddleUp && self.right_rocker_swallow_middle_up {
            self.right_rocker_swallow_middle_up = false;
            return true;
        }
        let bit = suffix_swallow_bit_for_up(ty);
        if bit != 0 && (self.suffix_swallow_up_mask & bit) != 0 {
            self.suffix_swallow_up_mask &= !bit;
            return true;
        }
        false
    }

    fn on_idle_event(
        &mut self,
        ev: DispatchedMouseEvent,
        settings: &t3k_gesture::GestureSettingsSnapshot,
        out: &mut Vec<EngineEffect>,
    ) {
        if self.consume_paired_up(ev.event_type) {
            return;
        }
        if ev.event_type == MouseEventType::Move {
            if self.left_hold_active
                && !self.left_hold_moved_too_far
                && !is_within_rocker_left_move_limit(self.left_hold_start_pt, ev.position)
            {
                self.left_hold_moved_too_far = true;
            }
            if self.empty_space_dbl_matcher.has_pending_first_click() {
                let th = query_system_double_click_threshold();
                self.empty_space_dbl_matcher.on_pointer_move(ev.position, th);
            }
            return;
        }
        if ev.event_type == MouseEventType::LeftUp {
            self.left_hold_active = false;
            self.left_hold_moved_too_far = false;
            let th = query_system_double_click_threshold();
            self.empty_space_dbl_matcher.on_left_up(ev.position, th);
            return;
        }

        // `#332` 权威左键快照自愈
        if should_clear_stale_left_hold(
            self.left_hold_active,
            ev.has_left_hold_truth,
            ev.left_hold_truth,
        ) {
            self.left_hold_active = false;
            self.left_hold_moved_too_far = false;
        }

        // 左键起手双键摇杆 (LButton+RClick / LButton+MClick) — 补齐光标窗口黑名单/全屏/Profile 校验 (P1-8)
        if matches!(
            ev.event_type,
            MouseEventType::RightDown | MouseEventType::MiddleDown
        ) && self.left_hold_active
            && (settings.screen_recording || settings.enable_rocker_gestures)
        {
            let is_mid = ev.event_type == MouseEventType::MiddleDown;
            let code = if is_mid {
                ROCKER_CODE_LEFT_MIDDLE
            } else {
                ROCKER_CODE_LEFT_RIGHT
            };
            let within = !self.left_hold_moved_too_far
                && is_within_rocker_left_move_limit(self.left_hold_start_pt, ev.position);
            let mut consumed = false;
            if within {
                if settings.screen_recording {
                    if is_mid {
                        self.left_rocker_swallow_middle_up = true;
                    } else {
                        self.left_rocker_swallow_right_up = true;
                    }
                    self.emit_screen_record_captured(
                        code,
                        ScreenEdgeZone::None,
                        ev.event_type,
                        ev.modifiers,
                        false,
                        false,
                        true,
                        false,
                        Vec::new(),
                        true,
                        out,
                    );
                    consumed = true;
                } else {
                    // 校验光标下真实窗口黑名单/全屏游戏/专属 Profile（杜绝在黑名单/游戏窗上误触左键摇杆）
                    let target_hwnd = window_from_point_skipping_gesture_overlay(
                        self.left_hold_start_pt.x,
                        self.left_hold_start_pt.y,
                    )
                    .or_else(|| {
                        (self.left_hold_start_hwnd != 0)
                            .then_some(HWND(self.left_hold_start_hwnd as *mut c_void))
                    });
                    let (rocker_allowed, resolved_hwnd) = if let Some(h) = target_hwnd {
                        let (ctx, _, _) = probe_window_scope_context(h);
                        if is_gesture_exempt_interactive_class_name(&ctx.class_name)
                            || (settings.auto_bypass_fullscreen && ctx.is_fullscreen_or_game)
                        {
                            (false, h.0 as usize)
                        } else {
                            (
                                self.shared.scope_engine().evaluate(&ctx).is_some(),
                                h.0 as usize,
                            )
                        }
                    } else {
                        (true, self.left_hold_start_hwnd)
                    };
                    if rocker_allowed
                        && let Some(mapping) = self.resolve_mapping_for_hwnd(
                            resolved_hwnd,
                            code,
                            code,
                            "",
                            settings.trigger_mode,
                        )
                    {
                        if is_mid {
                            self.left_rocker_swallow_middle_up = true;
                        } else {
                            self.left_rocker_swallow_right_up = true;
                        }
                        self.dispatch_matched_mapping(
                            &mapping,
                            code,
                            resolved_hwnd,
                            ev.foreground_hwnd,
                            self.left_hold_start_pt,
                            ev.position,
                            false,
                            settings,
                            None,
                            out,
                        );
                        consumed = true;
                    }
                }
            }
            if should_reinject_suppressed_rocker_miss(ev.down_was_suppressed, consumed) {
                self.hook_filter.clear_swallow_up_for_trigger(ev.event_type);
                out.push(EngineEffect::ReinjectClick {
                    trigger: ev.event_type,
                });
            }
            return;
        }

        // 普通左键按下：记录摇杆锚点并检测 `#499` 桌面/任务栏空白处左键双击 (`LDBL`)（100% 透传）
        let active_mask = self.hook_filter.active_trigger_mask();
        let mode = self.hook_filter.trigger_mode();
        if ev.event_type == MouseEventType::LeftDown
            && !is_gesture_trigger_down(ev.event_type, mode, active_mask, ev.edge_zone)
        {
            self.right_rocker_swallow_left_up = false;
            if settings.screen_recording || settings.enable_rocker_gestures {
                self.left_hold_active = true;
                self.left_hold_moved_too_far = false;
                self.left_hold_start_pt = ev.position;
                self.left_hold_start_hwnd = ev.foreground_hwnd;
            }
            if !settings.screen_recording
                && settings.enabled
                && !settings.paused
                && self.shared.has_any_enabled_empty_space_double_click()
            {
                let th = query_system_double_click_threshold();
                if self.empty_space_dbl_matcher.on_left_down(
                    ev.position,
                    ev.timestamp_ms as i64,
                    ev.modifiers,
                    th,
                ) {
                    let hit = probe_empty_space_double_click_target(ev.position.x, ev.position.y);
                    let prof_opt = match hit {
                        EmptySpaceHitTarget::Desktop => Some(DESKTOP_SPECIAL_PROFILE_NAME),
                        EmptySpaceHitTarget::Taskbar => Some(TASKBAR_SPECIAL_PROFILE_NAME),
                        EmptySpaceHitTarget::None => None,
                    };
                    if let Some(prof) = prof_opt
                        && let Some(mapping) =
                            self.resolve_exact_mapping(EMPTY_SPACE_DOUBLE_CLICK_CODE, Some(prof))
                    {
                        self.dispatch_matched_mapping(
                            &mapping,
                            EMPTY_SPACE_DOUBLE_CLICK_CODE,
                            ev.foreground_hwnd,
                            ev.foreground_hwnd,
                            ev.position,
                            ev.position,
                            false,
                            settings,
                            None,
                            out,
                        );
                    }
                }
            }
            return;
        }

        if is_mouse_button_down(ev.event_type) {
            self.suffix_swallow_up_mask &= !suffix_swallow_bit_for_down(ev.event_type);
        }
        if ev.event_type == MouseEventType::RightDown {
            self.left_rocker_swallow_right_up = false;
        }
        if ev.event_type == MouseEventType::MiddleDown {
            self.right_rocker_swallow_middle_up = false;
            self.left_rocker_swallow_middle_up = false;
        }

        if is_gesture_trigger_down(ev.event_type, mode, active_mask, ev.edge_zone) {
            self.begin_tracking(ev, settings, out);
        } else if is_wheel_event(ev.event_type) && ev.edge_zone != ScreenEdgeZone::None {
            // 屏幕四边缘独立滚轮（音量 / 亮度 / 虚拟桌面 / 当前应用音量）
            self.gesture_modifiers = ev.modifiers;
            self.gesture_edge_zone = ev.edge_zone;
            self.active_trigger_down = MouseEventType::Move;
            self.gesture_start_hwnd = ev.foreground_hwnd;
            self.previous_foreground_hwnd = ev.foreground_hwnd;
            self.gesture_start_pt = ev.position;
            self.handle_wheel_gesture(ev, settings, out);
        }
    }

    fn begin_tracking(
        &mut self,
        ev: DispatchedMouseEvent,
        settings: &t3k_gesture::GestureSettingsSnapshot,
        out: &mut Vec<EngineEffect>,
    ) {
        let now = Instant::now();
        self.trail_epoch = self.trail_epoch.saturating_add(1).max(1);
        self.active_trigger_down = ev.event_type;
        self.active_trigger_up = trigger_up_for(ev.event_type);
        self.active_down_was_suppressed =
            ev.event_type != MouseEventType::LeftDown && ev.down_was_suppressed;
        self.gesture_start_pt = ev.position;
        self.gesture_end_pt = ev.position;
        self.gesture_modifiers = ev.modifiers;
        self.gesture_edge_zone = ev.edge_zone;
        self.previous_foreground_hwnd = ev.foreground_hwnd;
        self.gesture_start_hwnd = ev.foreground_hwnd;
        self.active_profile_name = None;
        self.profile_resolved = settings.screen_recording;
        self.tracking_start_time = now;
        self.last_hook_event_time = now;
        self.pause_anchor_pt = ev.position;
        self.pause_anchor_time = now;
        self.has_moved_beyond_threshold = false;
        self.trail_overlay_activated = false;
        self.pending_trail_points.clear();
        self.pending_shm_points.clear();
        self.last_trail_send_ms = ev.timestamp_ms;
        self.gesture_consumed = false;
        self.wheel_executed = false;
        self.rocker_executed = false;
        self.suffix_executed = false;
        self.instant_executed = false;
        self.pause_canceled = false;
        self.speechless_shown = false;
        self.entered_higher_integrity = false;
        self.last_live_code.clear();
        self.last_live_matched_hud.clear();
        self.last_live_matched_code.clear();
        self.last_live_matched_at = None;
        self.last_recognized_dirs.clear();
        self.has_live_eval_pt = false;
        self.last_live_eval_time = now;

        self.tracking_dpi_scale = detect_dpi_scale_at_point(ev.position.x, ev.position.y);
        let required_prefix = format_full_gesture_code(
            ev.edge_zone,
            ev.modifiers,
            ev.event_type,
            "",
        );
        let initial_hints = if settings.screen_recording {
            ProfileRecognitionHints {
                active_diagonal_mask: ProfileRecognitionHints::BIT_UR
                    | ProfileRecognitionHints::BIT_UL
                    | ProfileRecognitionHints::BIT_DL
                    | ProfileRecognitionHints::BIT_DR,
            }
        } else {
            self.shared.compute_profile_recognition_hints(
                None,
                &required_prefix,
                settings.trigger_mode,
            )
        };
        self.recognizer.set_config(RecognizerConfig {
            min_segment_distance: settings.min_segment_distance.max(8),
            enable_scribble_cancel: settings.enable_scribble_cancel,
            dpi_scale: self.tracking_dpi_scale,
            profile_hints: initial_hints,
            ..RecognizerConfig::default()
        });
        self.recognizer.reset();
        self.recognizer.add_point(ev.position.x, ev.position.y);
        self.rebuild_shape_cache(&required_prefix, settings.trigger_mode);

        if settings.show_trail || settings.screen_recording {
            self.pending_trail_points.push(ev.position);
        }

        self.phase = TrackingPhase::Tracking;
        self.hook_filter.set_is_tracking(true);

        if !settings.screen_recording {
            self.context_epoch = self.context_epoch.saturating_add(1).max(1);
            out.push(EngineEffect::RequestAsyncContext {
                epoch: self.context_epoch,
                initial_fg: ev.foreground_hwnd,
                start_pt: ev.position,
                target_mode: settings.target_mode,
            });
        }
    }

    fn on_tracking_event(
        &mut self,
        ev: DispatchedMouseEvent,
        settings: &t3k_gesture::GestureSettingsSnapshot,
        out: &mut Vec<EngineEffect>,
    ) {
        let now = Instant::now();
        // 1:1 对齐 v1.7.25 `GestureEngine.cpp:2624`：移动流超时 > 15s 立即复位
        if now.duration_since(self.tracking_start_time) > Duration::from_secs(15) {
            t3k_warn!("手势追踪超过 15 秒未完成，自动重置状态机");
            self.cancel_tracking(out);
            return;
        }
        self.last_hook_event_time = now;

        if ev.event_type == MouseEventType::Move {
            self.update_tracking(ev, settings, out);
            return;
        }
        if ev.event_type == self.active_trigger_up {
            self.end_tracking(ev, settings, out);
            return;
        }
        if ev.event_type != self.active_trigger_up && self.consume_paired_up(ev.event_type) {
            return;
        }
        if is_mouse_button_down(ev.event_type) && ev.event_type != self.active_trigger_down {
            let moved = self.has_moved_beyond_threshold
                || self.has_moved_past_min_seg(ev.position);
            let decision = decide_tracking_secondary_button_down(
                self.active_trigger_down,
                ev.event_type,
                moved,
                settings.enable_rocker_gestures || settings.screen_recording,
                self.wheel_executed,
                self.rocker_executed,
                self.suffix_executed,
                self.instant_executed,
                self.pause_canceled,
                self.speechless_shown,
            );
            match decision {
                TrackingSecondaryButtonDecision::StrokeSuffix => {
                    if self.handle_stroke_suffix(ev, settings, out) {
                        return;
                    }
                }
                TrackingSecondaryButtonDecision::RightHoldRocker => {
                    if self.handle_right_hold_rocker(ev, settings, out) {
                        return;
                    }
                }
                TrackingSecondaryButtonDecision::SwallowInPlaceCombo => {
                    self.suffix_swallow_up_mask |= suffix_swallow_bit_for_down(ev.event_type);
                    return;
                }
                TrackingSecondaryButtonDecision::CancelAndPassThrough => {}
            }
            self.cancel_tracking(out);
            return;
        }
        if cancels_gesture_tracking(ev.event_type, self.active_trigger_down) {
            self.cancel_tracking(out);
            return;
        }
        if is_wheel_event(ev.event_type) {
            let moved = self.has_moved_beyond_threshold
                || self.has_moved_past_min_seg(ev.position);
            let decision = decide_tracking_wheel_event(
                moved,
                self.wheel_executed,
                self.rocker_executed,
                self.suffix_executed,
                self.instant_executed,
                self.pause_canceled,
                self.speechless_shown,
            );
            match decision {
                TrackingWheelDecision::PassThrough => {}
                TrackingWheelDecision::StrokeSuffixOnly => {
                    let _ = self.handle_stroke_suffix(ev, settings, out);
                }
                TrackingWheelDecision::TryStrokeSuffixFirst => {
                    if !self.handle_stroke_suffix(ev, settings, out)
                        && self.recognizer.current_directions_simplified().is_empty()
                    {
                        self.handle_wheel_gesture(ev, settings, out);
                    }
                }
                TrackingWheelDecision::InPlaceWheel => {
                    self.handle_wheel_gesture(ev, settings, out);
                }
            }
        }
    }

    fn has_moved_past_min_seg(&self, pt: TrackPoint) -> bool {
        let dx = f64::from(pt.x - self.gesture_start_pt.x);
        let dy = f64::from(pt.y - self.gesture_start_pt.y);
        let thresh = self.recognizer.scaled_min_segment_px();
        dx * dx + dy * dy >= thresh * thresh
    }

    fn activate_overlay(
        &mut self,
        out: &mut Vec<EngineEffect>,
        settings: &t3k_gesture::GestureSettingsSnapshot,
    ) {
        let has_visual = settings.show_trail || settings.show_action_hint || settings.screen_recording;
        if self.trail_overlay_activated || !has_visual {
            return;
        }
        self.trail_overlay_activated = true;
        let pts = if self.pending_trail_points.is_empty() {
            self.recognizer.points().to_vec()
        } else {
            std::mem::take(&mut self.pending_trail_points)
        };
        t3k_info!(
            "手势追踪开始: x={}, y={}, epoch={}",
            self.gesture_start_pt.x,
            self.gesture_start_pt.y,
            self.trail_epoch
        );
        out.push(EngineEffect::TrailBegin {
            epoch: self.trail_epoch,
            points: pts,
            code: String::new(),
            hud_label: String::new(),
            recognized: false,
            hud_position: settings.hud_position.as_str().to_string(),
            show_trail: settings.show_trail || settings.screen_recording,
            show_action_hint: settings.show_action_hint || settings.screen_recording,
            fade_enabled: settings.trail_fade_enabled,
            trail_color_mode: settings.trail_color_mode.clone(),
            trail_color: settings.trail_color.clone(),
            trail_width: settings.trail_width,
            trail_outline_width: settings.trail_outline_width,
        });
    }

    /// 判断当前追踪会话是否属于「仅绑定边缘中键单击、未绑定边缘滑动」（防中键拖拽误出轨迹线，1:1 对齐 P2-3）。
    fn is_edge_middle_click_only_session(&self) -> bool {
        if self.active_trigger_down != MouseEventType::MiddleDown
            || self.gesture_edge_zone == ScreenEdgeZone::None
        {
            return false;
        }
        let mask = self.hook_filter.active_trigger_mask();
        let (click_bit, slide_bit) = match self.gesture_edge_zone {
            ScreenEdgeZone::Top => (
                t3k_gesture::GestureTriggerMask::EDGE_TOP_MIDDLE_CLICK,
                t3k_gesture::GestureTriggerMask::EDGE_TOP_SLIDE
                    | t3k_gesture::GestureTriggerMask::EDGE_TOP_MIDDLE,
            ),
            ScreenEdgeZone::Bottom => (
                t3k_gesture::GestureTriggerMask::EDGE_BOTTOM_MIDDLE_CLICK,
                t3k_gesture::GestureTriggerMask::EDGE_BOTTOM_SLIDE,
            ),
            ScreenEdgeZone::Left => (
                t3k_gesture::GestureTriggerMask::EDGE_LEFT_MIDDLE_CLICK,
                t3k_gesture::GestureTriggerMask::EDGE_LEFT_SLIDE,
            ),
            ScreenEdgeZone::Right => (
                t3k_gesture::GestureTriggerMask::EDGE_RIGHT_MIDDLE_CLICK,
                t3k_gesture::GestureTriggerMask::EDGE_RIGHT_SLIDE,
            ),
            ScreenEdgeZone::None => return false,
        };
        (mask & click_bit) != 0 && (mask & slide_bit) == 0
    }

    fn update_tracking(
        &mut self,
        ev: DispatchedMouseEvent,
        settings: &t3k_gesture::GestureSettingsSnapshot,
        out: &mut Vec<EngineEffect>,
    ) {
        self.gesture_end_pt = ev.position;
        if should_ignore_tracking_move(
            self.instant_executed,
            self.pause_canceled,
            self.wheel_executed,
            self.rocker_executed,
            self.suffix_executed,
        ) {
            return;
        }
        if !settings.screen_recording && self.is_edge_middle_click_only_session() {
            return;
        }

        let now = Instant::now();
        let elapsed_ms = now.duration_since(self.tracking_start_time).as_millis() as i64;
        let jitter_sq = ((PAUSE_CANCEL_JITTER_RADIUS_SQ as f64)
            * self.tracking_dpi_scale
            * self.tracking_dpi_scale)
            .round() as i64;
        let was_beyond = self.has_moved_beyond_threshold;
        if !self.has_moved_beyond_threshold && self.has_moved_past_min_seg(ev.position) {
            self.has_moved_beyond_threshold = true;
            self.pause_anchor_pt = ev.position;
            self.pause_anchor_time = now;
        } else if was_beyond
            && has_moved_beyond_pause_anchor(
                ev.position.x,
                ev.position.y,
                self.pause_anchor_pt.x,
                self.pause_anchor_pt.y,
                jitter_sq.max(PAUSE_CANCEL_JITTER_RADIUS_SQ),
            )
        {
            self.pause_anchor_pt = ev.position;
            self.pause_anchor_time = now;
        }

        if should_trigger_initial_timeout(
            self.has_moved_beyond_threshold,
            !self.last_recognized_dirs.is_empty(),
            elapsed_ms,
            settings.initial_timeout_ms,
        ) {
            let trigger = self.active_trigger_down;
            let down_suppressed = self.active_down_was_suppressed;
            let hw_pressed = self.hook_filter.is_hardware_button_pressed(trigger);
            self.cancel_tracking(out);
            if down_suppressed {
                out.push(EngineEffect::ReinjectDownOnly {
                    trigger,
                    hw_pressed,
                });
            }
            return;
        }

        self.recognizer.add_point(ev.position.x, ev.position.y);

        // 尚未跨过最小识别距离前绝不唤醒覆盖层，彻底杜绝普通右键点击闪出起始点
        if !self.has_moved_beyond_threshold && elapsed_ms < GESTURE_SPEECHLESS_THRESHOLD_MS {
            if (settings.show_trail || settings.screen_recording)
                && self.pending_trail_points.len() < 128
            {
                let should_push = self.pending_trail_points.last().is_none_or(|p| {
                    let dx = ev.position.x - p.x;
                    let dy = ev.position.y - p.y;
                    dx * dx + dy * dy >= 4
                });
                if should_push {
                    self.pending_trail_points.push(ev.position);
                }
            }
            return;
        }

        if !self.trail_overlay_activated {
            self.activate_overlay(out, settings);
        }

        // 实时评估方向与预览动作胶囊（每 >= 6dp 或 25ms 重评一次）
        let eval_r = (6.0 * self.tracking_dpi_scale).round().max(6.0) as i64;
        let edx = i64::from(ev.position.x - self.last_live_eval_pt.x);
        let edy = i64::from(ev.position.y - self.last_live_eval_pt.y);
        let need_eval = !self.has_live_eval_pt
            || edx * edx + edy * edy >= eval_r * eval_r
            || now.duration_since(self.last_live_eval_time) >= Duration::from_millis(25);

        let mut live_code = self.last_live_code.clone();
        let mut live_hud = String::new();
        let mut live_recognized = false;
        let mut live_cancelled = false;
        let mut instant_match: Option<(GestureMapping, String)> = None;

        if need_eval {
            self.has_live_eval_pt = true;
            self.last_live_eval_pt = ev.position;
            self.last_live_eval_time = now;
            let scribble = self.has_moved_beyond_threshold && self.recognizer.is_scribble_canceled();
            if scribble {
                self.gesture_consumed = true;
                live_cancelled = true;
                live_code.clear();
                self.last_live_code.clear();
                self.last_live_matched_hud.clear();
                self.last_live_matched_code.clear();
                self.last_live_matched_at = None;
            } else {
                let live_eval = self.recognizer.current_evaluation();
                let bare = live_eval.code;
                self.last_live_code = bare.clone();
                self.last_recognized_dirs = live_eval.directions;
                live_code = bare.clone();
                let mut matched_now = false;
                if !bare.is_empty() && !settings.screen_recording {
                    let prefix = format_full_gesture_code(
                        self.gesture_edge_zone,
                        self.gesture_modifiers,
                        self.active_trigger_down,
                        "",
                    );
                    let full = format!("{prefix}{bare}");
                    let resolved = self.resolve_stroke_mapping(
                        &full,
                        &bare,
                        &prefix,
                        Some(&live_eval.simplified_segments),
                        settings.shape_match_threshold,
                        settings.min_segment_distance,
                        settings.trigger_mode,
                    );
                    if let Some(mapping) = resolved.mapping {
                        matched_now = true;
                        live_recognized = true;
                        if !mapping.silent_toast && settings.show_action_hint {
                            live_hud = action_hud_label(&mapping.action);
                        }
                        self.last_live_matched_hud = live_hud.clone();
                        self.last_live_matched_code = bare.clone();
                        self.last_live_matched_at = Some(now);
                        if !resolved.is_shape_fallback
                            && mapping.instant_execute
                            && mapping.action.action_type != ActionType::None
                            && !self.instant_executed
                        {
                            instant_match = Some((mapping, resolved.matched_code));
                        }
                    }
                }
                if !matched_now {
                    let unmatched_elapsed = self
                        .last_live_matched_at
                        .map_or(u64::MAX, |t| now.duration_since(t).as_millis() as u64);
                    if keep_live_gesture_match(
                        false,
                        self.last_live_matched_at.is_some(),
                        unmatched_elapsed,
                        LIVE_GESTURE_MATCH_HOLD_MS,
                    ) {
                        live_recognized = true;
                        live_hud = self.last_live_matched_hud.clone();
                        if !self.last_live_matched_code.is_empty() {
                            live_code = self.last_live_matched_code.clone();
                        }
                    } else {
                        self.last_live_matched_hud.clear();
                        self.last_live_matched_code.clear();
                        self.last_live_matched_at = None;
                    }
                }
            }
        } else if self.last_live_matched_at.is_some() {
            live_recognized = true;
            live_hud = self.last_live_matched_hud.clone();
        }

        // 1000Hz 高频攒批推送：节流窗内每帧先入 pending_shm_points，到期或状态变化时整批一次发出（0 丢点！）
        if self.trail_overlay_activated {
            if self.pending_shm_points.last().copied() != Some(ev.position) {
                if self.pending_shm_points.len() >= 64 {
                    self.pending_shm_points.remove(0);
                }
                self.pending_shm_points.push(ev.position);
            }
            if ev.timestamp_ms.saturating_sub(self.last_trail_send_ms) >= 8 || need_eval {
                self.last_trail_send_ms = ev.timestamp_ms;
                let batch = if self.pending_shm_points.is_empty() {
                    vec![ev.position]
                } else {
                    std::mem::take(&mut self.pending_shm_points)
                };
                out.push(EngineEffect::TrailPoint {
                    epoch: self.trail_epoch,
                    points: batch,
                    code: live_code,
                    hud_label: live_hud,
                    recognized: live_recognized,
                    cancelled: live_cancelled,
                });
            }
        }

        if let Some((mapping, matched_code)) = instant_match {
            self.instant_executed = true;
            self.gesture_consumed = true;
            self.gesture_end_pt = ev.position;
            let bounds = self.recognizer.raw_screen_bounds();
            let spatial = bounds.is_valid().then_some(GestureSpatialContext {
                screen_bounds: bounds,
                dpi_scale: self.tracking_dpi_scale,
            });
            self.dispatch_matched_mapping(
                &mapping,
                &matched_code,
                self.gesture_start_hwnd,
                self.previous_foreground_hwnd,
                self.gesture_start_pt,
                ev.position,
                self.gesture_edge_zone != ScreenEdgeZone::None,
                settings,
                spatial,
                out,
            );
        }
    }

    fn end_tracking(
        &mut self,
        ev: DispatchedMouseEvent,
        settings: &t3k_gesture::GestureSettingsSnapshot,
        out: &mut Vec<EngineEffect>,
    ) {
        self.hook_filter.reset_trigger_state(true, None);

        let trigger = self.active_trigger_down;
        let down_suppressed = self.active_down_was_suppressed;
        let overlay_active = self.trail_overlay_activated;
        let epoch = self.trail_epoch;

        if self.instant_executed
            || self.pause_canceled
            || self.wheel_executed
            || self.rocker_executed
            || self.suffix_executed
        {
            if (self.wheel_executed || self.rocker_executed || self.suffix_executed)
                && overlay_active
            {
                out.push(EngineEffect::TrailCancel { epoch });
            }
            self.reset_tracking_fields();
            return;
        }

        let start_pt = self.gesture_start_pt;
        let end_pt = ev.position;
        self.gesture_end_pt = end_pt;
        let start_hwnd = self.gesture_start_hwnd;
        let prev_fg = self.previous_foreground_hwnd;
        let mods = self.gesture_modifiers;
        let edge = self.gesture_edge_zone;
        let elapsed_ms = Instant::now()
            .duration_since(self.tracking_start_time)
            .as_millis() as i64;

        // 10 秒乱画无语彩蛋松手
        if self.speechless_shown || elapsed_ms >= GESTURE_SPEECHLESS_THRESHOLD_MS {
            if settings.show_trail {
                out.push(EngineEffect::TrailEnd {
                    epoch,
                    code: String::new(),
                    hud_label: GESTURE_SPEECHLESS_MARKER.to_string(),
                    recognized: false,
                    cancelled: true,
                    fade_enabled: settings.trail_fade_enabled,
                });
            }
            self.reset_tracking_fields();
            return;
        }

        self.recognizer.add_point(end_pt.x, end_pt.y);
        let exceeded = self.has_moved_beyond_threshold || self.has_moved_past_min_seg(end_pt);
        let scribble = self.recognizer.is_scribble_canceled();
        let finalized = self.recognizer.finalize();
        let has_valid = finalized.as_ref().is_some_and(|r| r.is_valid());
        let mut was_consumed = self.gesture_consumed;
        if scribble || (exceeded && !has_valid) {
            was_consumed = true;
        }

        let required_prefix = format_full_gesture_code(edge, mods, trigger, "");

        // 屏幕直接录制模式（含边缘中键单击与轨迹捕获；捕获完成即自动退出并关横幅）
        if settings.screen_recording {
            if !exceeded && !scribble && trigger == MouseEventType::MiddleDown {
                let click_code =
                    format_full_gesture_code(edge, mods, MouseEventType::MiddleDown, "Click");
                self.emit_screen_record_captured(
                    &click_code,
                    edge,
                    trigger,
                    mods,
                    false,
                    true,
                    false,
                    false,
                    Vec::new(),
                    false,
                    out,
                );
            } else if let Some(res) = finalized {
                let full = format!("{required_prefix}{}", res.code);
                self.emit_screen_record_captured(
                    &full,
                    edge,
                    trigger,
                    mods,
                    false,
                    false,
                    false,
                    false,
                    res.raw_points,
                    false,
                    out,
                );
            } else if overlay_active {
                out.push(EngineEffect::TrailCancel { epoch });
            }
            self.reset_tracking_fields();
            return;
        }

        // 中键边缘单击精确匹配（未超阈值时检查 Middle+Click / Edge+Middle+Click）
        if !exceeded && !scribble && !was_consumed && trigger == MouseEventType::MiddleDown {
            let click_code = format_full_gesture_code(edge, mods, MouseEventType::MiddleDown, "Click");
            if let Some(mapping) =
                self.resolve_exact_mapping(&click_code, self.active_profile_name.as_deref())
            {
                self.dispatch_matched_mapping(
                    &mapping,
                    &click_code,
                    start_hwnd,
                    prev_fg,
                    start_pt,
                    end_pt,
                    edge != ScreenEdgeZone::None,
                    settings,
                    None,
                    out,
                );
                self.reset_tracking_fields();
                return;
            }
        }

        // 轨迹未超过阈值：视为普通单击，补发两阶段原生右键/中键点击！
        let allow_shape_fallback = !has_valid
            && exceeded
            && !scribble
            && (settings.shape_match_threshold < 100 || !self.compiled_named_templates.is_empty())
            && self.recognizer.points().len() >= 2;
        if !has_valid && !allow_shape_fallback {
            if overlay_active {
                out.push(EngineEffect::TrailCancel { epoch });
            }
            self.reset_tracking_fields();
            if !was_consumed && down_suppressed {
                t3k_info!("还原为普通点击: trigger={:?}", trigger);
                out.push(EngineEffect::ReinjectClick { trigger });
            }
            return;
        }

        let overlay_pts = self.recognizer.points().len();
        let bare_code = finalized
            .as_ref()
            .map(|r| r.code.clone())
            .unwrap_or_default();
        let full_code = format!("{required_prefix}{bare_code}");
        let spatial = finalized
            .as_ref()
            .map(|r| r.spatial_context())
            .or_else(|| {
                let b = self.recognizer.raw_screen_bounds();
                b.is_valid().then_some(GestureSpatialContext {
                    screen_bounds: b,
                    dpi_scale: self.tracking_dpi_scale,
                })
            });

        let resolved = self.resolve_stroke_mapping(
            &full_code,
            &bare_code,
            &required_prefix,
            finalized.as_ref().map(|r| r.simplified_segments.as_slice()),
            settings.shape_match_threshold,
            settings.min_segment_distance,
            settings.trigger_mode,
        );
        if let Some(mapping) = resolved.mapping {
            t3k_info!(
                "手势识别成功: code={}, matched={}, trim={}, shape={}, action={}, profile={}, overlayPoints={}",
                full_code,
                resolved.matched_code,
                resolved.is_leading_inertia_trim,
                resolved.is_shape_fallback,
                mapping.action.name,
                self.active_profile_name.as_deref().unwrap_or("default"),
                overlay_pts
            );
            self.dispatch_matched_mapping(
                &mapping,
                &resolved.matched_code,
                start_hwnd,
                prev_fg,
                start_pt,
                end_pt,
                edge != ScreenEdgeZone::None,
                settings,
                spatial,
                out,
            );
        } else {
            t3k_info!(
                "手势识别完成: code={}, bareCode={}, overlayPoints={}",
                full_code,
                bare_code,
                overlay_pts
            );
            if overlay_active {
                out.push(EngineEffect::TrailEnd {
                    epoch,
                    code: bare_code,
                    hud_label: String::new(),
                    recognized: false,
                    cancelled: false,
                    fade_enabled: settings.trail_fade_enabled,
                });
            }
        }

        self.reset_tracking_fields();
    }

    fn handle_right_hold_rocker(
        &mut self,
        ev: DispatchedMouseEvent,
        settings: &t3k_gesture::GestureSettingsSnapshot,
        out: &mut Vec<EngineEffect>,
    ) -> bool {
        let is_mid = ev.event_type == MouseEventType::MiddleDown;
        let code = if is_mid {
            ROCKER_CODE_RIGHT_MIDDLE
        } else {
            ROCKER_CODE_RIGHT_LEFT
        };
        if settings.screen_recording {
            self.rocker_executed = true;
            self.gesture_consumed = true;
            if is_mid {
                self.right_rocker_swallow_middle_up = true;
            } else {
                self.right_rocker_swallow_left_up = true;
            }
            self.emit_screen_record_captured(
                code,
                ScreenEdgeZone::None,
                self.active_trigger_down,
                self.gesture_modifiers,
                false,
                false,
                true,
                false,
                Vec::new(),
                true,
                out,
            );
            return true;
        }
        let Some(mapping) = self.resolve_mapping_for_hwnd(
            self.gesture_start_hwnd,
            code,
            code,
            "",
            settings.trigger_mode,
        ) else {
            return false;
        };
        self.rocker_executed = true;
        self.gesture_consumed = true;
        if is_mid {
            self.right_rocker_swallow_middle_up = true;
        } else {
            self.right_rocker_swallow_left_up = true;
        }
        self.dispatch_matched_mapping(
            &mapping,
            code,
            self.gesture_start_hwnd,
            self.previous_foreground_hwnd,
            self.gesture_start_pt,
            ev.position,
            false,
            settings,
            None,
            out,
        );
        true
    }

    fn handle_stroke_suffix(
        &mut self,
        ev: DispatchedMouseEvent,
        settings: &t3k_gesture::GestureSettingsSnapshot,
        out: &mut Vec<EngineEffect>,
    ) -> bool {
        let Some(suf) = stroke_suffix_code_for_event(ev.event_type) else {
            return false;
        };
        if self.recognizer.is_scribble_canceled() {
            return false;
        }
        let dirs = self.recognizer.current_directions_simplified();
        if dirs.is_empty() {
            return false;
        }
        let bare_dir = directions_to_code(&dirs);
        let bare = format!("{bare_dir}+{suf}");
        let prefix = format_full_gesture_code(
            self.gesture_edge_zone,
            self.gesture_modifiers,
            self.active_trigger_down,
            "",
        );
        let full = format!("{prefix}{bare}");
        if settings.screen_recording {
            self.suffix_executed = true;
            self.gesture_consumed = true;
            self.suffix_swallow_up_mask |= suffix_swallow_bit_for_down(ev.event_type);
            self.emit_screen_record_captured(
                &full,
                self.gesture_edge_zone,
                self.active_trigger_down,
                self.gesture_modifiers,
                is_wheel_event(ev.event_type),
                false,
                false,
                true,
                self.recognizer.points().to_vec(),
                true,
                out,
            );
            return true;
        }
        let Some(mapping) = self.resolve_mapping_for_hwnd(
            self.gesture_start_hwnd,
            &full,
            &bare,
            &prefix,
            settings.trigger_mode,
        ) else {
            return false;
        };
        self.suffix_executed = true;
        self.gesture_consumed = true;
        self.suffix_swallow_up_mask |= suffix_swallow_bit_for_down(ev.event_type);
        self.dispatch_matched_mapping(
            &mapping,
            &full,
            self.gesture_start_hwnd,
            self.previous_foreground_hwnd,
            self.gesture_start_pt,
            ev.position,
            self.gesture_edge_zone != ScreenEdgeZone::None,
            settings,
            None,
            out,
        );
        true
    }

    fn handle_wheel_gesture(
        &mut self,
        ev: DispatchedMouseEvent,
        settings: &t3k_gesture::GestureSettingsSnapshot,
        out: &mut Vec<EngineEffect>,
    ) {
        if self.phase == TrackingPhase::Tracking && self.pause_canceled {
            return;
        }
        let bare = if ev.event_type == MouseEventType::WheelUp {
            "WheelUp"
        } else {
            "WheelDown"
        };
        let prefix = format_full_gesture_code(
            self.gesture_edge_zone,
            self.gesture_modifiers,
            self.active_trigger_down,
            "",
        );
        let full = format!("{prefix}{bare}");
        // 全屏直绘录制拦截滚轮 / 边缘滚轮（避免直接触发真实音量/亮度/切页动作！）
        if settings.screen_recording {
            let holding_trigger = self.phase == TrackingPhase::Tracking;
            if holding_trigger {
                self.wheel_executed = true;
                self.gesture_consumed = true;
                self.pending_trail_points.clear();
            }
            self.emit_screen_record_captured(
                &full,
                self.gesture_edge_zone,
                self.active_trigger_down,
                self.gesture_modifiers,
                true,
                false,
                false,
                false,
                Vec::new(),
                holding_trigger,
                out,
            );
            return;
        }
        let Some(mapping) = self.resolve_mapping_for_hwnd(
            self.gesture_start_hwnd,
            &full,
            bare,
            &prefix,
            settings.trigger_mode,
        ) else {
            return;
        };
        // 120ms 虚拟桌面切换防抖节流
        if mapping.action.action_type == ActionType::BuiltinCommand
            && matches!(
                mapping.action.builtin_cmd,
                BuiltinCommand::PrevVirtualDesktop
                    | BuiltinCommand::NextVirtualDesktop
                    | BuiltinCommand::SwitchDesktop
            )
        {
            let now = Instant::now();
            if let Some(prev) = self.last_desktop_switch_time
                && is_desktop_switch_throttled(now.duration_since(prev).as_millis() as i64, 120)
            {
                if self.phase == TrackingPhase::Tracking {
                    self.wheel_executed = true;
                    self.gesture_consumed = true;
                }
                return;
            }
            self.last_desktop_switch_time = Some(now);
        }

        if self.phase == TrackingPhase::Tracking {
            self.wheel_executed = true;
            self.gesture_consumed = true;
            self.pending_trail_points.clear();
        }
        self.dispatch_matched_mapping(
            &mapping,
            &full,
            self.gesture_start_hwnd,
            self.previous_foreground_hwnd,
            self.gesture_start_pt,
            ev.position,
            self.gesture_edge_zone != ScreenEdgeZone::None,
            settings,
            None,
            out,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn dispatch_matched_mapping(
        &mut self,
        mapping: &GestureMapping,
        matched_code: &str,
        start_hwnd: usize,
        prev_fg: usize,
        start_pt: TrackPoint,
        end_pt: TrackPoint,
        is_edge_triggered: bool,
        settings: &t3k_gesture::GestureSettingsSnapshot,
        spatial: Option<GestureSpatialContext>,
        out: &mut Vec<EngineEffect>,
    ) {
        if mapping.action.action_type == ActionType::None {
            if self.trail_overlay_activated {
                out.push(EngineEffect::TrailEnd {
                    epoch: self.trail_epoch,
                    code: String::new(),
                    hud_label: String::new(),
                    recognized: false,
                    cancelled: false,
                    fade_enabled: settings.trail_fade_enabled,
                });
            }
            return;
        }

        let is_capture_cmd = mapping.action.action_type == ActionType::BuiltinCommand
            && mapping.action.builtin_cmd.is_screen_capture_command();
        let is_live_osd_cmd = mapping.action.action_type == ActionType::BuiltinCommand
            && mapping.action.builtin_cmd.is_live_osd_command();

        if is_capture_cmd {
            if self.trail_overlay_activated {
                out.push(EngineEffect::TrailHideImmediate {
                    epoch: self.trail_epoch,
                });
                self.trail_overlay_activated = false;
            }
        } else if is_live_osd_cmd {
            // 1:1 对齐 v1.7.25 `presentActionFeedbackHudLocked`:
            // 自带实时独立 OSD（亮度/应用音量/静音/置顶/暂停/免打扰）立即隐退轨迹，把独立渲染位无缝让给 standaloneToast
            if self.trail_overlay_activated {
                out.push(EngineEffect::TrailCancel {
                    epoch: self.trail_epoch,
                });
                self.trail_overlay_activated = false;
            }
        } else if mapping.silent_toast {
            if self.trail_overlay_activated {
                out.push(EngineEffect::TrailEnd {
                    epoch: self.trail_epoch,
                    code: matched_code.to_string(),
                    hud_label: String::new(),
                    recognized: true,
                    cancelled: false,
                    fade_enabled: settings.trail_fade_enabled,
                });
                self.trail_overlay_activated = false;
            }
        } else if settings.show_action_hint {
            let hud = action_hud_label(&mapping.action);
            if self.trail_overlay_activated {
                out.push(EngineEffect::TrailEnd {
                    epoch: self.trail_epoch,
                    code: matched_code.to_string(),
                    hud_label: hud,
                    recognized: true,
                    cancelled: false,
                    fade_enabled: settings.trail_fade_enabled,
                });
                self.trail_overlay_activated = false;
            } else if !hud.trim().is_empty() {
                // 非轨迹手势（4 组摇杆 / 按住滚轮 / 边缘滚轮 / 边缘中键点击 / 关轨迹开提示）：即时弹独立大号成功动作卡！
                out.push(EngineEffect::StandaloneToast {
                    text: hud,
                    icon: String::new(),
                    hold_ms: 480,
                    fade_out_ms: 160,
                });
            }
        } else if self.trail_overlay_activated {
            out.push(EngineEffect::TrailEnd {
                epoch: self.trail_epoch,
                code: matched_code.to_string(),
                hud_label: String::new(),
                recognized: true,
                cancelled: false,
                fade_enabled: settings.trail_fade_enabled,
            });
            self.trail_overlay_activated = false;
        }

        out.push(EngineEffect::ExecuteAction {
            action: Box::new(mapping.action.clone()),
            start_hwnd,
            prev_foreground_hwnd: prev_fg,
            start_pt,
            end_pt,
            is_edge_triggered,
            target_mode: settings.target_mode,
            close_tab_policy: settings.close_tab_fallback_policy,
            spatial,
        });
    }

    fn resolve_exact_mapping(
        &self,
        code: &str,
        profile_name: Option<&str>,
    ) -> Option<GestureMapping> {
        let res = self.shared.resolve_mapping(profile_name, code);
        if res.is_active() { res.mapping } else { None }
    }

    fn resolve_mapping_for_hwnd(
        &self,
        hwnd_raw: usize,
        full_code: &str,
        bare_code: &str,
        prefix: &str,
        trigger_mode: TriggerMode,
    ) -> Option<GestureMapping> {
        let prof_name = if self.profile_resolved {
            self.active_profile_name.clone()
        } else if hwnd_raw != 0 {
            let (ctx, _, _) = probe_window_scope_context(HWND(hwnd_raw as *mut c_void));
            self.shared
                .scope_engine()
                .evaluate(&ctx)
                .filter(|s| !s.is_empty())
        } else {
            None
        };
        if let Some(m) = self.resolve_exact_mapping(full_code, prof_name.as_deref()) {
            return Some(m);
        }
        let right_enabled = self
            .shared
            .is_trigger_allowed_in_profile(prof_name.as_deref(), "right");
        if allows_bare_right_code_fallback(prefix, trigger_mode, right_enabled) {
            return self.resolve_exact_mapping(bare_code, prof_name.as_deref());
        }
        None
    }

    /// 统一全屏直绘手势录制捕获收口：自动退出录制态、按需吞掉按键松手防弹右键菜单、推送 10 字段元数据并收起横幅。
    #[allow(clippy::too_many_arguments)]
    fn emit_screen_record_captured(
        &mut self,
        code: &str,
        edge: ScreenEdgeZone,
        trigger: MouseEventType,
        mods: u8,
        is_wheel: bool,
        is_click: bool,
        is_rocker: bool,
        is_suffix: bool,
        points: Vec<TrackPoint>,
        suppress_release: bool,
        out: &mut Vec<EngineEffect>,
    ) {
        self.screen_record_started_at = None;
        self.screen_record_suppress_release = suppress_release;
        self.shared.set_screen_recording(false);
        self.hook_filter.set_screen_record_mode(false);
        out.push(EngineEffect::FinishScreenRecordBanner {
            captured_label: code.to_string(),
        });
        out.push(EngineEffect::ScreenRecordCaptured {
            code: code.to_string(),
            label: code.to_string(),
            edge: screen_edge_to_record_key(edge).to_string(),
            trigger_button: trigger_key_for_down(trigger).to_string(),
            modifiers: modifiers_to_record_list(mods),
            is_wheel,
            is_click,
            is_rocker,
            is_suffix,
            points,
        });
    }

    /// 完整 5 级手势解析管线（100% 复接 `t3k_gesture::resolve_stroke_mapping`，零简配重写）：
    /// 1. 精确映射 + 应用显式禁用 (`AppDisabled`) 绝对阻断；
    /// 2. 32 点 `$1` 自由形状模板 (`shape_threshold >= 100` 时自动保持 72 默认阈值)；
    /// 3. 起笔微惯性回拉裁噪 (`try_trim_leading_inertia`)；
    /// 4. 带真实 `min_segment_distance` 与 `tracking_dpi_scale` 的多原型方向曲线兜底。
    #[allow(clippy::too_many_arguments)]
    fn resolve_stroke_mapping(
        &self,
        full_code: &str,
        bare_code: &str,
        prefix: &str,
        simplified_segments: Option<&[RecognizedSegmentInfo]>,
        shape_threshold: i32,
        min_seg_dist: i32,
        trigger_mode: TriggerMode,
    ) -> t3k_gesture::ResolvedStrokeMapping {
        let prof_name = self.active_profile_name.as_deref();
        let app_profile = prof_name.and_then(|n| self.shared.profile_snapshot(n));
        let default_profile = self.shared.profile_snapshot("default");
        let custom_shapes = self.shared.custom_shapes_snapshot();
        let right_enabled = self.shared.is_trigger_allowed_in_profile(prof_name, "right");
        let pts = self.recognizer.points();
        resolve_stroke_mapping(
            app_profile.as_ref(),
            default_profile.as_ref(),
            full_code,
            bare_code,
            prefix,
            pts,
            simplified_segments,
            shape_threshold,
            min_seg_dist,
            self.tracking_dpi_scale,
            trigger_mode,
            right_enabled,
            Some(&self.compiled_shape_templates),
            Some(&self.compiled_named_templates),
            &custom_shapes,
        )
    }

    fn rebuild_shape_cache(&mut self, required_prefix: &str, trigger_mode: TriggerMode) {
        self.compiled_prefix = required_prefix.to_string();
        let prof_name = self.active_profile_name.as_deref();
        let profiles = self.shared.profiles_snapshot();
        let custom_shapes = self.shared.custom_shapes_snapshot();
        let mut dir_candidates: Vec<ShapeMatchCandidate> = Vec::new();
        let mut named_templates: Vec<CompiledNamedShapeTemplate> = Vec::new();

        let right_enabled = self.shared.is_trigger_allowed_in_profile(prof_name, "right");
        let allow_bare = allows_bare_right_code_fallback(required_prefix, trigger_mode, right_enabled);

        let collect_from = |prof: &t3k_gesture::GestureProfile,
                            dirs_out: &mut Vec<ShapeMatchCandidate>,
                            named_out: &mut Vec<CompiledNamedShapeTemplate>| {
            for m in &prof.mappings {
                if !m.enabled || m.action.action_type == ActionType::None {
                    continue;
                }
                let bare_opt = if !required_prefix.is_empty() {
                    m.gesture_code
                        .strip_prefix(required_prefix)
                        .or_else(|| allow_bare.then_some(m.gesture_code.as_str()))
                } else {
                    Some(m.gesture_code.as_str())
                };
                let Some(bare) = bare_opt else {
                    continue;
                };
                if let Some(shape_id) = t3k_gesture::extract_shape_id_from_code(bare) {
                    if let Some(tpl) =
                        compile_named_shape_template(m.gesture_code.clone(), &shape_id, &custom_shapes)
                    {
                        named_out.push(tpl);
                    }
                } else if bare.contains('-') && !bare.contains('+') {
                    dirs_out.push(ShapeMatchCandidate {
                        code: m.gesture_code.clone(),
                        bare_direction: bare.to_string(),
                    });
                }
            }
        };

        if let Some(name) = prof_name
            && let Some(p) = profiles.get(name)
        {
            collect_from(p, &mut dir_candidates, &mut named_templates);
        }
        if let Some(def) = profiles.get("default") {
            collect_from(def, &mut dir_candidates, &mut named_templates);
        }
        // 避免未显式添加到 profile 时的自定义形状被跳过
        for spec in builtin_gesture_shapes() {
            let full = format!("{required_prefix}{}", spec.code);
            if !named_templates.iter().any(|t| t.code == full)
                && self.resolve_exact_mapping(&full, prof_name).is_some()
                && let Some(t) = compile_named_shape_template(full, spec.id, &custom_shapes)
            {
                named_templates.push(t);
            }
        }
        for c in &custom_shapes {
            let full = format!("{required_prefix}{}", format_shape_gesture_code(&c.id));
            if !named_templates.iter().any(|t| t.code == full)
                && self.resolve_exact_mapping(&full, prof_name).is_some()
                && let Some(t) = compile_named_shape_template(full, &c.id, &custom_shapes)
            {
                named_templates.push(t);
            }
        }

        self.compiled_shape_templates = compile_gesture_shape_templates(&dir_candidates);
        self.compiled_named_templates = named_templates;
    }

    pub(crate) fn cancel_tracking(&mut self, out: &mut Vec<EngineEffect>) {
        self.hook_filter.reset_trigger_state(false, None);
        if self.phase == TrackingPhase::Tracking {
            t3k_info!("手势追踪已取消: epoch={}", self.trail_epoch);
        }
        if self.trail_overlay_activated {
            out.push(EngineEffect::TrailCancel {
                epoch: self.trail_epoch,
            });
        }
        self.reset_tracking_fields();
        self.left_hold_active = false;
        self.left_hold_moved_too_far = false;
    }

    fn reset_tracking_fields(&mut self) {
        self.phase = TrackingPhase::Idle;
        self.hook_filter.set_is_tracking(false);
        self.recognizer.reset();
        self.active_trigger_down = MouseEventType::Move;
        self.active_trigger_up = MouseEventType::Move;
        self.active_down_was_suppressed = false;
        self.has_moved_beyond_threshold = false;
        self.trail_overlay_activated = false;
        self.pending_trail_points.clear();
        self.pending_shm_points.clear();
        self.gesture_consumed = false;
        self.wheel_executed = false;
        self.rocker_executed = false;
        self.suffix_executed = false;
        self.instant_executed = false;
        self.pause_canceled = false;
        self.speechless_shown = false;
        self.entered_higher_integrity = false;
        self.last_live_code.clear();
        self.last_live_matched_hud.clear();
        self.last_live_matched_code.clear();
        self.last_live_matched_at = None;
        self.last_recognized_dirs.clear();
    }
}

/// 根据目标模式解析动作最终作用窗口（穿透自身手势覆盖层）。
pub(crate) fn resolve_effective_action_target_hwnd(
    target_mode: GestureTargetMode,
    is_edge_triggered: bool,
    start_hwnd: usize,
    prev_foreground_hwnd: usize,
    start_pt: TrackPoint,
    end_pt: TrackPoint,
) -> Option<HWND> {
    let valid = |raw: usize| -> Option<HWND> {
        if raw == 0 {
            return None;
        }
        let h = HWND(raw as *mut c_void);
        unsafe { IsWindow(Some(h)) }.as_bool().then_some(h)
    };
    if is_edge_triggered {
        return valid(prev_foreground_hwnd)
            .or_else(|| valid(start_hwnd))
            .or_else(|| {
                let fg = unsafe { GetForegroundWindow() };
                (!fg.0.is_null()).then_some(fg)
            });
    }
    match target_mode {
        GestureTargetMode::Foreground => valid(prev_foreground_hwnd).or_else(|| valid(start_hwnd)),
        GestureTargetMode::EndPointer => {
            window_from_point_skipping_gesture_overlay(end_pt.x, end_pt.y)
                .or_else(|| window_from_point_skipping_gesture_overlay(start_pt.x, start_pt.y))
                .or_else(|| valid(prev_foreground_hwnd))
        }
        GestureTargetMode::UnderPointer => {
            window_from_point_skipping_gesture_overlay(start_pt.x, start_pt.y)
                .or_else(|| valid(start_hwnd))
                .or_else(|| valid(prev_foreground_hwnd))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_ev(ty: MouseEventType, x: i32, y: i32, ts: u64, suppressed: bool) -> DispatchedMouseEvent {
        DispatchedMouseEvent {
            event_type: ty,
            position: TrackPoint::new(x, y),
            timestamp_ms: ts,
            down_was_suppressed: suppressed,
            has_left_hold_truth: true,
            left_hold_truth: false,
            foreground_hwnd: 0,
            modifiers: 0,
            edge_zone: ScreenEdgeZone::None,
        }
    }

    #[test]
    fn short_right_click_triggers_reinject_without_flashing_trail() {
        let shared = Arc::new(GestureSharedState::new());
        let filter = Arc::new(GestureHookFilter::new());
        let mut engine = GestureEngineState::new(shared, filter);
        let mut out = Vec::new();

        engine.on_mouse_event(mk_ev(MouseEventType::RightDown, 400, 400, 10, true), &mut out);
        engine.on_mouse_event(mk_ev(MouseEventType::Move, 403, 402, 15, false), &mut out);
        engine.on_mouse_event(mk_ev(MouseEventType::RightUp, 403, 402, 20, true), &mut out);

        // 绝不闪出 TrailBegin，且精确输出 ReinjectClick(RightDown)
        assert!(!out.iter().any(|e| matches!(e, EngineEffect::TrailBegin { .. })));
        assert!(out.iter().any(|e| matches!(
            e,
            EngineEffect::ReinjectClick {
                trigger: MouseEventType::RightDown
            }
        )));
    }

    #[test]
    fn right_drag_down_right_executes_close_tab_and_fades_trail() {
        let shared = Arc::new(GestureSharedState::new());
        let filter = Arc::new(GestureHookFilter::new());
        let mut engine = GestureEngineState::new(shared, filter);
        let mut out = Vec::new();

        engine.on_mouse_event(mk_ev(MouseEventType::RightDown, 400, 400, 10, true), &mut out);
        for i in 1..=10 {
            engine.on_mouse_event(
                mk_ev(MouseEventType::Move, 400, 400 + i * 12, 10 + i as u64 * 4, false),
                &mut out,
            );
        }
        for i in 1..=10 {
            engine.on_mouse_event(
                mk_ev(MouseEventType::Move, 400 + i * 12, 520, 60 + i as u64 * 4, false),
                &mut out,
            );
        }
        engine.on_mouse_event(mk_ev(MouseEventType::RightUp, 520, 520, 120, true), &mut out);

        assert!(out.iter().any(|e| matches!(e, EngineEffect::TrailBegin { .. })));
        assert!(out.iter().any(|e| matches!(e, EngineEffect::TrailEnd { recognized: true, .. })));
        assert!(out.iter().any(|e| matches!(
            e,
            EngineEffect::ExecuteAction { action, .. }
            if action.action_type == ActionType::SendKeys
                && action.key_stroke == t3k_gesture::KeyStroke::parse_str("Ctrl+W")
        )));
        assert!(!out.iter().any(|e| matches!(e, EngineEffect::ReinjectClick { .. })));
    }

    #[test]
    fn right_left_rocker_executes_navigate_back_and_suppresses_right_click() {
        let shared = Arc::new(GestureSharedState::new());
        let filter = Arc::new(GestureHookFilter::new());
        let mut engine = GestureEngineState::new(shared, filter);
        let mut out = Vec::new();

        engine.on_mouse_event(mk_ev(MouseEventType::RightDown, 500, 500, 10, true), &mut out);
        engine.on_mouse_event(mk_ev(MouseEventType::LeftDown, 500, 500, 20, true), &mut out);
        engine.on_mouse_event(mk_ev(MouseEventType::LeftUp, 500, 500, 30, true), &mut out);
        engine.on_mouse_event(mk_ev(MouseEventType::RightUp, 500, 500, 40, true), &mut out);

        assert!(out.iter().any(|e| matches!(
            e,
            EngineEffect::ExecuteAction { action, .. }
            if action.action_type == ActionType::SendKeys
                && action.key_stroke == t3k_gesture::KeyStroke::parse_str("Alt+Left")
        )));
        assert!(
            out.iter().any(|e| matches!(e, EngineEffect::StandaloneToast { text, .. } if !text.is_empty())),
            "非轨迹摇杆手势执行成功后必须产出独立 OSD 动作提示卡"
        );
        assert!(
            !out.iter().any(|e| matches!(e, EngineEffect::TrailCancel { .. })),
            "摇杆执行后松开右键严禁发出 TrailCancel 误杀刚弹出的提示卡"
        );
        assert!(!out.iter().any(|e| matches!(e, EngineEffect::ReinjectClick { .. })));
    }

    #[test]
    fn app_disabled_blocks_fallback_and_1000hz_points_batch_without_loss() {
        let shared = Arc::new(GestureSharedState::new());
        // 在自定义 Profile 中显式禁用 D-R（即使 default 启用了关闭标签页，也严禁穿透到全局或相似曲线兜底）
        shared.load_from_config_json(&serde_json::json!({
            "enabled": true,
            "shapeMatchThreshold": 75,
            "profiles": [
                {
                    "name": "blocked_app",
                    "mappings": [
                        {
                            "id": "D-R",
                            "enabled": false,
                            "gestureCode": "D-R",
                            "action": { "type": 0, "keyStroke": "Ctrl+W", "name": "关闭标签页" }
                        }
                    ]
                }
            ]
        }));
        let filter = Arc::new(GestureHookFilter::new());
        let mut engine = GestureEngineState::new(Arc::clone(&shared), Arc::clone(&filter));
        let mut out = Vec::new();

        engine.on_mouse_event(mk_ev(MouseEventType::RightDown, 400, 400, 10, true), &mut out);
        engine.apply_async_context(
            AsyncContextResult {
                epoch: engine.current_context_epoch(),
                disabled: false,
                target_hwnd: 0,
                profile_name: Some("blocked_app".to_string()),
            },
            &mut out,
        );
        // 1000Hz 高频输入（1ms 间隔、每毫秒步进 2px，完整模拟真实 1000Hz 鼠标在 8ms/6px 节流窗内的微距移动）
        for i in 1..=60 {
            engine.on_mouse_event(
                mk_ev(MouseEventType::Move, 400, 400 + i * 2, 10 + i as u64, false),
                &mut out,
            );
        }
        for i in 1..=60 {
            engine.on_mouse_event(
                mk_ev(MouseEventType::Move, 400 + i * 2, 520, 70 + i as u64, false),
                &mut out,
            );
        }
        // 验证 8ms/6px 节流窗内中间采样点被攒批保留（单批点云 >= 2）而非丢弃
        let max_batch_len = out
            .iter()
            .filter_map(|e| match e {
                EngineEffect::TrailPoint { points, .. } => Some(points.len()),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        assert!(
            max_batch_len >= 2,
            "1000Hz 高频采样必须攒批发送而非丢弃中间点，实际 max_batch_len={max_batch_len}"
        );

        engine.on_mouse_event(mk_ev(MouseEventType::RightUp, 520, 520, 140, true), &mut out);
        assert!(
            !out.iter().any(|e| matches!(e, EngineEffect::ExecuteAction { .. })),
            "应用级显式禁用 D-R 后绝不可穿透全局或相似轨迹兜底误执行"
        );
    }

    #[test]
    fn screen_record_captures_wheel_with_metadata_and_suppresses_right_release() {
        let shared = Arc::new(GestureSharedState::new());
        shared.set_screen_recording(true);
        let filter = Arc::new(GestureHookFilter::new());
        let mut engine = GestureEngineState::new(Arc::clone(&shared), Arc::clone(&filter));
        engine.mark_screen_record_started();
        let mut out = Vec::new();

        engine.on_mouse_event(mk_ev(MouseEventType::RightDown, 500, 500, 10, true), &mut out);
        engine.on_mouse_event(mk_ev(MouseEventType::WheelUp, 500, 500, 20, true), &mut out);

        assert!(!shared.settings_snapshot().screen_recording, "捕获后必须自动退出录制态");
        assert!(out.iter().any(|e| matches!(
            e,
            EngineEffect::ScreenRecordCaptured { is_wheel: true, trigger_button, code, .. }
            if trigger_button == "right" && code.contains("WheelUp")
        )));
        assert!(out.iter().any(|e| matches!(e, EngineEffect::FinishScreenRecordBanner { .. })));
        assert!(!out.iter().any(|e| matches!(e, EngineEffect::ExecuteAction { .. })));

        // 松开右键必须被 suppress_release 吞掉，严禁回放右键菜单
        out.clear();
        engine.on_mouse_event(mk_ev(MouseEventType::RightUp, 500, 500, 35, true), &mut out);
        assert!(!out.iter().any(|e| matches!(e, EngineEffect::ReinjectClick { .. })));
    }
}
