//! 录制指示器、60FPS 倒计时窗与穿透录制边框 (`studio_ocr/recording_indicator/mod.rs`)。
//!
//! 1:1 复刻原正式版 `RecordingIndicator` 家族：
//! 1. `Tools3000_RecordingCountdown` (`WDA_NONE` 非隐身 60FPS 电影片头倒计时窗)；
//! 2. `Tools3000_RecordingIndicatorBorder` (`WS_EX_TRANSPARENT | WS_EX_NOACTIVATE` + `WDA_EXCLUDEFROMCAPTURE`
//!    外扩不侵占录制像素的呼吸录制边框)；
//! 3. `Tools3000_RecordingIndicator` (`FloatingGlassBar` 微晶悬浮控制条：6 点抓手、红点脉冲、
//!    等宽 `tabular-nums` 计时、分辨率/帧数、系统声/麦克风双电平柱、快速标注入口、按键回显开关、
//!    置底、快照、暂停/继续、醒目红停止胶囊、迷你折叠/展开与完成态快捷浮岛)；
//! 4. 停录与控制命令经 `OverlayIpcClient::global()` 委托 P1 / P4 `Tools3000_Worker.exe`。

pub mod capture_pump;
pub mod countdown;
pub mod metrics;
pub mod render;
pub mod stop_flow;
pub mod timeline_recorder;
pub mod window_capturer;

pub use self::capture_pump::{attach_record_encode_shm, stop_video_frame_producer};
pub use self::stop_flow::{
    RecordingFinalizeOutcome, RecordingSessionOptions, RecordingStopResolution,
    apply_recording_finalize_outcome, cancel_recording_and_hide,
    drain_pending_recording_finalize_on_ui_thread, stop_recording_and_hide,
    sync_keycast_recording_docking, validate_recording_output_file,
};

use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_capture_record::{RecordScopeMode, RecordState, RecordingSettings};
use t3k_graphics::{GLASS_SHADOW_PAD_SIDE_DIP, GLASS_SHADOW_PAD_TOP_DIP, RectI};
use t3k_logging::t3k_info;
use tools3000_ipc_client::HostEnvelope;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowRect, HTCLIENT, HTTRANSPARENT, IDC_HAND,
    IDC_SIZEALL, LoadCursorW, MNC_CLOSE, SC_CONTEXTHELP, SC_KEYMENU, SWP_NOACTIVATE, SWP_NOSIZE,
    SWP_NOZORDER, SetCursor, SetTimer, SetWindowPos, WM_CANCELMODE, WM_CAPTURECHANGED, WM_CLOSE,
    WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP,
    WM_MENUCHAR, WM_MOUSEMOVE, WM_NCHITTEST, WM_SETCURSOR, WM_SYSCOMMAND, WM_TIMER,
};

use crate::ipc_client::OverlayIpcClient;
use crate::ipc_dispatch::{OverlayUiCommand, push_ui_command};
use crate::native_win::{
    capture_virtual_screen_bgra, crop_image_buf, hide_native_window, now_epoch_ms,
    query_virtual_screen_full_rect, resolve_capture_save_dir, write_image_png_to_dir,
    write_image_to_clipboard_dib,
};
use crate::theme_sync::OverlayThemeHub;

use self::capture_pump::{set_sync_start_ready, trigger_countdown_sync_start_async};
use self::countdown::{destroy_countdown_window_locked, render_countdown_window_locked};
use self::metrics::{
    COMPLETED_AUTO_DISMISS_MS, IndicatorButton, RecordingBarLayout, clamp_panel_to_work_area,
    hit_test_bar_button, should_auto_dismiss_completed_indicator,
};
use self::render::{
    is_cursor_inside_rect, query_work_area_at_point, render_border_window_locked,
    sync_and_render_bar_window_locked,
};
use self::stop_flow::{WM_RECORDING_FINALIZE_DONE, apply_session_options_to_indicator};
use self::timeline_recorder::{set_timeline_recorder_paused, start_timeline_recorder};

pub const CLASS_RECORDING_COUNTDOWN: &str = "Tools3000_RecordingCountdown";
pub const CLASS_RECORDING_BORDER: &str = "Tools3000_RecordingIndicatorBorder";
pub const CLASS_RECORDING_INDICATOR: &str = "Tools3000_RecordingIndicator";

pub(super) const RENDER_TIMER_ID: usize = 3001;

/// 录制边框实时穿透参数配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LivePassthroughBorderSpec {
    pub target_rect: RectI,
    pub stroke_thickness_px: i32,
    pub border_color_hex: String,
    pub ex_style_passthrough: bool,
    pub exclude_from_capture: bool,
}

impl LivePassthroughBorderSpec {
    pub fn from_rect(rect: RectI, recording: bool) -> Self {
        let color = if recording { "#EF4444" } else { "#F59E0B" }.to_string();
        Self {
            target_rect: rect,
            stroke_thickness_px: 2,
            border_color_hex: color,
            ex_style_passthrough: true,
            exclude_from_capture: true,
        }
    }
}

/// 顶部悬浮录屏控制条布局与瞬时交互状态。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordingFloatingBarState {
    pub bar_rect: RectI,
    pub elapsed_ms: u64,
    pub countdown_remaining_sec: u32,
    pub mic_level_norm: f32,
    pub sys_level_norm: f32,
    pub mic_muted: bool,
    pub sys_muted: bool,
    pub keycast_enabled: bool,
}

/// 录屏指示器宿主运行态快照。
#[derive(Debug, Clone)]
pub struct RecordingIndicator {
    pub visible: bool,
    pub session_id: String,
    pub state: RecordState,
    pub scope: RecordScopeMode,
    pub settings: RecordingSettings,
    pub border: LivePassthroughBorderSpec,
    pub floating_bar: RecordingFloatingBarState,
    pub border_hwnd_raw: usize,
    pub bar_hwnd_raw: usize,
    pub countdown_hwnd_raw: usize,
    pub border_corner_radius: f32,
    pub frame_count: u64,
    pub collapsed_mini: bool,
    pub annotator_active: bool,
    pub window_capture_mode: bool,
    pub target_window_minimized: bool,
    pub window_in_background: bool,
    pub system_audio_active: bool,
    pub microphone_active: bool,
    pub storage_warning: bool,
    pub estimated_remaining_sec: i64,
    pub performance_limited: bool,
    pub effective_fps: f64,
    pub saving: bool,
    pub completed: bool,
    pub completed_is_gif: bool,
    pub completed_file_path: String,
    pub completed_show_ms: u64,
    pub countdown_initial_total: u32,
    pub countdown_start_ms: u64,
    pub countdown_digit_ms: u64,
    pub countdown_last_digit: u32,
    pub pulse_origin_ms: u64,
    pub ui_scale: f32,
    pub logical_width: i32,
    pub hovered_button: IndicatorButton,
    pub pressed_button: IndicatorButton,
    pub is_dragging: bool,
    pub drag_offset: (i32, i32),
    pub active_layout: RecordingBarLayout,
    // ── 本次录屏会话快照（#565 同源真相，倒计时/采集/停录严禁回读磁盘旧配置） ──
    pub session_studio_mode: bool,
    pub session_format: String,
    pub session_output_path: String,
    pub session_zoom_mode: i32,
    pub session_typing_auto_zoom: bool,
    pub session_show_click_effects: bool,
    pub session_copy_to_clipboard: bool,
    pub session_fps: u32,
    pub session_bitrate_mbps: u32,
    pub session_include_keycast: bool,
    pub session_target_window_hwnd: usize,
    /// 单一事实源活跃录制累计毫秒（严格扣除暂停时长）。
    pub active_elapsed_accum_ms: u64,
    pub active_segment_start_ms: u64,
}

impl Default for RecordingIndicator {
    fn default() -> Self {
        let default_rect = RectI::new(120, 120, 1400, 840);
        Self {
            visible: false,
            session_id: String::new(),
            state: RecordState::Idle,
            scope: RecordScopeMode::Region,
            settings: RecordingSettings::default(),
            border: LivePassthroughBorderSpec::from_rect(default_rect, false),
            floating_bar: RecordingFloatingBarState {
                bar_rect: RectI::default(),
                elapsed_ms: 0,
                countdown_remaining_sec: 0,
                mic_level_norm: 0.0,
                sys_level_norm: 0.0,
                mic_muted: false,
                sys_muted: false,
                keycast_enabled: false,
            },
            border_hwnd_raw: 0,
            bar_hwnd_raw: 0,
            countdown_hwnd_raw: 0,
            border_corner_radius: 0.0,
            frame_count: 0,
            collapsed_mini: false,
            annotator_active: false,
            window_capture_mode: false,
            target_window_minimized: false,
            window_in_background: false,
            system_audio_active: true,
            microphone_active: false,
            storage_warning: false,
            estimated_remaining_sec: -1,
            performance_limited: false,
            effective_fps: 0.0,
            saving: false,
            completed: false,
            completed_is_gif: false,
            completed_file_path: String::new(),
            completed_show_ms: 0,
            countdown_initial_total: 3,
            countdown_start_ms: 0,
            countdown_digit_ms: 0,
            countdown_last_digit: 0,
            pulse_origin_ms: 0,
            ui_scale: 1.0,
            logical_width: 0,
            hovered_button: IndicatorButton::None,
            pressed_button: IndicatorButton::None,
            is_dragging: false,
            drag_offset: (0, 0),
            active_layout: RecordingBarLayout::default(),
            session_studio_mode: true,
            session_format: "mp4".to_string(),
            session_output_path: String::new(),
            session_zoom_mode: 1,
            session_typing_auto_zoom: false,
            session_show_click_effects: false,
            session_copy_to_clipboard: true,
            session_fps: 30,
            session_bitrate_mbps: 8,
            session_include_keycast: true,
            session_target_window_hwnd: 0,
            active_elapsed_accum_ms: 0,
            active_segment_start_ms: 0,
        }
    }
}

static INDICATOR_STATE: OnceLock<Mutex<RecordingIndicator>> = OnceLock::new();
static COUNTDOWN_LAST_TICK_MS: AtomicU64 = AtomicU64::new(0);
static LAST_COUNTDOWN_FRAME_MS: AtomicU64 = AtomicU64::new(0);
static LAST_PULSE_FRAME_MS: AtomicU64 = AtomicU64::new(0);
static LAST_BORDER_PULSE_MS: AtomicU64 = AtomicU64::new(0);
static ACTIVE_TIMER_HWND: AtomicUsize = AtomicUsize::new(0);
static ACTIVE_TIMER_INTERVAL_MS: AtomicU32 = AtomicU32::new(0);

pub(super) fn state_lock() -> &'static Mutex<RecordingIndicator> {
    INDICATOR_STATE.get_or_init(|| Mutex::new(RecordingIndicator::default()))
}

fn sync_recording_render_timer_locked(guard: &RecordingIndicator) {
    if cfg!(test) || guard.bar_hwnd_raw == 0 {
        return;
    }
    let interval = if guard.floating_bar.countdown_remaining_sec > 0 {
        16u32
    } else {
        80u32
    };
    if ACTIVE_TIMER_HWND.load(Ordering::Acquire) == guard.bar_hwnd_raw
        && ACTIVE_TIMER_INTERVAL_MS.load(Ordering::Acquire) == interval
    {
        return;
    }
    let hwnd = HWND(guard.bar_hwnd_raw as *mut c_void);
    unsafe {
        let _ = SetTimer(Some(hwnd), RENDER_TIMER_ID, interval, None);
    }
    ACTIVE_TIMER_HWND.store(guard.bar_hwnd_raw, Ordering::Release);
    ACTIVE_TIMER_INTERVAL_MS.store(interval, Ordering::Release);
}

fn render_recording_windows_locked(guard: &mut RecordingIndicator, now_ms: u64) {
    if !guard.visible {
        return;
    }

    // 1. 倒计时窗 (`WDA_NONE`, 60FPS 电影片头微晶徽章)
    if guard.floating_bar.countdown_remaining_sec > 0 {
        render_countdown_window_locked(guard, now_ms);
    } else {
        hide_native_window("recording_countdown", guard.countdown_hwnd_raw);
    }

    // 2. 穿透录制边框窗（画在录制区外侧）
    if !guard.saving && !guard.completed {
        render_border_window_locked(guard, now_ms);
        LAST_BORDER_PULSE_MS.store(now_ms, Ordering::Release);
    } else {
        hide_native_window("recording_indicator_border", guard.border_hwnd_raw);
    }

    // 3. 悬浮录屏控制条 (`FloatingGlassBar` 微晶灵动岛)
    sync_and_render_bar_window_locked(guard, now_ms);
    sync_recording_render_timer_locked(guard);
}

/// 带完整会话快照开启或刷新 `LivePassthrough` 录屏指示边框、控制条与可选倒计时窗。
pub fn start_recording_indicator_with_session(
    session_id: impl Into<String>,
    target_rect: RectI,
    scope: RecordScopeMode,
    state: RecordState,
    countdown_remaining_sec: u32,
    session_opts: Option<&RecordingSessionOptions>,
) -> RecordingIndicator {
    let now = now_epoch_ms();
    let sid: String = session_id.into();
    let (snap, started_new_recording_now, should_dock_keycast) = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        let same_session = guard.visible && guard.session_id == sid;
        if !same_session {
            guard.target_window_minimized = false;
            guard.storage_warning = false;
            guard.estimated_remaining_sec = -1;
            guard.performance_limited = false;
            guard.effective_fps = 0.0;
            guard.session_id = sid.clone();
            guard.floating_bar.bar_rect = RectI::default();
            guard.logical_width = 0;
            guard.frame_count = 0;
            guard.floating_bar.elapsed_ms = 0;
            guard.floating_bar.mic_muted = false;
            guard.floating_bar.sys_muted = false;
            guard.active_elapsed_accum_ms = 0;
            guard.active_segment_start_ms = 0;
            guard.saving = false;
            guard.completed = false;
            guard.completed_is_gif = false;
            guard.completed_file_path.clear();
            guard.collapsed_mini = false;
            guard.pulse_origin_ms = now;

            if let Some(opts) = session_opts {
                apply_session_options_to_indicator(&mut guard, opts, scope);
            } else {
                let default_opts = RecordingSessionOptions::default();
                apply_session_options_to_indicator(&mut guard, &default_opts, scope);
            }
        } else if let Some(opts) = session_opts {
            apply_session_options_to_indicator(&mut guard, opts, scope);
        }

        let effective_state = if countdown_remaining_sec > 0 {
            RecordState::Countdown
        } else {
            state
        };
        guard.visible = true;
        guard.scope = scope;
        guard.state = effective_state;
        guard.window_capture_mode = matches!(scope, RecordScopeMode::Window);
        guard.border = LivePassthroughBorderSpec::from_rect(
            target_rect,
            matches!(effective_state, RecordState::Recording),
        );
        guard.floating_bar.countdown_remaining_sec = countdown_remaining_sec;
        let started_now = if countdown_remaining_sec > 0 {
            set_sync_start_ready(false);
            if guard.countdown_start_ms == 0 {
                guard.countdown_start_ms = now;
                guard.countdown_digit_ms = now;
                guard.countdown_initial_total = countdown_remaining_sec;
                guard.countdown_last_digit = countdown_remaining_sec;
            }
            false
        } else {
            guard.countdown_start_ms = 0;
            guard.countdown_digit_ms = 0;
            guard.countdown_last_digit = 0;
            if matches!(effective_state, RecordState::Recording) && guard.active_segment_start_ms == 0 {
                guard.active_segment_start_ms = now;
                set_sync_start_ready(true);
                !same_session
            } else {
                false
            }
        };

        COUNTDOWN_LAST_TICK_MS.store(now, Ordering::Release);
        LAST_COUNTDOWN_FRAME_MS.store(now, Ordering::Release);
        LAST_PULSE_FRAME_MS.store(now, Ordering::Release);

        render_recording_windows_locked(&mut guard, now);
        (guard.clone(), started_now, guard.session_include_keycast)
    };

    if should_dock_keycast {
        sync_keycast_recording_docking(true, snap.border.target_rect);
    }
    if started_new_recording_now {
        start_timeline_recorder(snap.border.target_rect, snap.session_fps.max(15));
    }

    let theme = OverlayThemeHub::global().snapshot();
    t3k_info!(
        "录屏指示器激活: session={}, state={:?}, studio={}, fmt={}, area={}x{}, theme_dark={}",
        snap.session_id,
        snap.state,
        snap.session_studio_mode,
        snap.session_format,
        snap.border.target_rect.width(),
        snap.border.target_rect.height(),
        theme.effective_dark
    );
    snap
}

/// 兼容入口：开启或刷新 `LivePassthrough` 录屏指示边框、控制条与可选倒计时窗。
pub fn start_or_update_recording_indicator(
    session_id: impl Into<String>,
    target_rect: RectI,
    scope: RecordScopeMode,
    state: RecordState,
    countdown_remaining_sec: u32,
) -> RecordingIndicator {
    start_recording_indicator_with_session(
        session_id,
        target_rect,
        scope,
        state,
        countdown_remaining_sec,
        None,
    )
}

/// 更新录制控制条时长与实时双轨音量电平表（0.0 ~ 1.0）。
pub fn update_recording_telemetry(elapsed_ms: u64, mic_level: f32, sys_level: f32) {
    let now = now_epoch_ms();
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    if elapsed_ms > 0 {
        guard.floating_bar.elapsed_ms = elapsed_ms;
        guard.active_elapsed_accum_ms = elapsed_ms;
        if matches!(guard.state, RecordState::Recording) {
            guard.active_segment_start_ms = now;
        }
    }
    guard.floating_bar.mic_level_norm = mic_level.clamp(0.0, 1.0);
    guard.floating_bar.sys_level_norm = sys_level.clamp(0.0, 1.0);
    if mic_level > 0.001 {
        guard.microphone_active = true;
    }
    if sys_level > 0.001 {
        guard.system_audio_active = true;
    }
    if guard.visible {
        render_recording_windows_locked(&mut guard, now);
    }
}

/// 更新录制累计帧数。
#[allow(dead_code)]
pub fn update_recording_frame_count(frame_count: u64) {
    let now = now_epoch_ms();
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.frame_count = frame_count;
    if guard.visible {
        render_recording_windows_locked(&mut guard, now);
    }
}

pub fn toggle_mic_muted() -> bool {
    let now = now_epoch_ms();
    let (muted, session_id) = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        guard.floating_bar.mic_muted = !guard.floating_bar.mic_muted;
        if guard.visible {
            render_recording_windows_locked(&mut guard, now);
        }
        (guard.floating_bar.mic_muted, guard.session_id.clone())
    };
    let _ = OverlayIpcClient::global().delegate_to_worker(
        "record-encode",
        if muted { "muteMic" } else { "unmuteMic" },
        json!({ "sessionId": session_id, "muted": muted }),
        |_| {},
    );
    muted
}

pub fn toggle_sys_muted() -> bool {
    let now = now_epoch_ms();
    let (muted, session_id) = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        guard.floating_bar.sys_muted = !guard.floating_bar.sys_muted;
        if guard.visible {
            render_recording_windows_locked(&mut guard, now);
        }
        (guard.floating_bar.sys_muted, guard.session_id.clone())
    };
    let _ = OverlayIpcClient::global().delegate_to_worker(
        "record-encode",
        if muted { "muteSys" } else { "unmuteSys" },
        json!({ "sessionId": session_id, "muted": muted }),
        |_| {},
    );
    muted
}

/// 切换暂停 / 恢复并向 P4 推流编码器同步控制命令（精准冻结/续接活跃时长与事件轨）。
pub fn toggle_pause_recording() -> RecordState {
    let now = now_epoch_ms();
    let (next_state, session_id, target_rect, was_visible) = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        guard.state = match guard.state {
            RecordState::Recording => {
                if guard.active_segment_start_ms > 0 {
                    guard.active_elapsed_accum_ms = guard
                        .active_elapsed_accum_ms
                        .saturating_add(now.saturating_sub(guard.active_segment_start_ms));
                    guard.active_segment_start_ms = 0;
                    guard.floating_bar.elapsed_ms = guard.active_elapsed_accum_ms;
                }
                RecordState::Paused
            }
            RecordState::Paused => {
                guard.active_segment_start_ms = now;
                RecordState::Recording
            }
            other => other,
        };
        guard.border = LivePassthroughBorderSpec::from_rect(
            guard.border.target_rect,
            matches!(guard.state, RecordState::Recording),
        );
        if guard.visible {
            render_recording_windows_locked(&mut guard, now);
        }
        (
            guard.state,
            guard.session_id.clone(),
            guard.border.target_rect,
            guard.visible,
        )
    };
    set_timeline_recorder_paused(next_state == RecordState::Paused);
    if was_visible && matches!(next_state, RecordState::Recording | RecordState::Paused) {
        crate::capture::live_window::sync_recording_shortcut_hint(next_state, target_rect);
    }
    let action = if next_state == RecordState::Paused {
        "pause"
    } else {
        "resume"
    };
    let _ = OverlayIpcClient::global().delegate_to_worker(
        "record-encode",
        action,
        json!({ "sessionId": session_id }),
        |_| {},
    );
    next_state
}

/// 切换录制中按键回显并同步 P1 `recording.keycastToggle` 与 `KeycastHostOverlay`。
pub fn toggle_keycast_enabled() -> bool {
    let now = now_epoch_ms();
    let (next_enabled, session_id) = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        guard.floating_bar.keycast_enabled = !guard.floating_bar.keycast_enabled;
        if guard.visible {
            render_recording_windows_locked(&mut guard, now);
        }
        (guard.floating_bar.keycast_enabled, guard.session_id.clone())
    };
    push_ui_command(OverlayUiCommand::RecordingKeycastToggle {
        enabled: Some(next_enabled),
    });
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().send_raw_envelope(&HostEnvelope {
            kind: "event".to_string(),
            id: 0,
            target: "recording".to_string(),
            method: "keycastToggle".to_string(),
            payload: json!({ "enabled": next_enabled, "sessionId": session_id }),
            trace_id: None,
        });
    }
    next_enabled
}

/// 录制中快速标注画笔入口：真实分发 `OverlayUiCommand::AnnotatorToggle`（复用既有 Phase 4 通道）。
pub fn toggle_annotator_entry() -> bool {
    let now = now_epoch_ms();
    let active = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        guard.annotator_active = !guard.annotator_active;
        if guard.visible {
            render_recording_windows_locked(&mut guard, now);
        }
        guard.annotator_active
    };
    push_ui_command(OverlayUiCommand::AnnotatorToggle);
    active
}

/// 切换控制条迷你折叠态 / 完整展开态。
pub fn toggle_mini_collapsed() -> bool {
    let now = now_epoch_ms();
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.collapsed_mini = !guard.collapsed_mini;
    guard.hovered_button = IndicatorButton::None;
    guard.pressed_button = IndicatorButton::None;
    if guard.visible {
        render_recording_windows_locked(&mut guard, now);
    }
    guard.collapsed_mini
}

/// 切换窗口录制目标置底 (`sendToBack`)。
#[allow(dead_code)]
pub fn toggle_send_to_back() -> bool {
    let now = now_epoch_ms();
    let (in_bg, session_id) = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        guard.window_in_background = !guard.window_in_background;
        if guard.visible {
            render_recording_windows_locked(&mut guard, now);
        }
        (guard.window_in_background, guard.session_id.clone())
    };
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().send_raw_envelope(&HostEnvelope {
            kind: "event".to_string(),
            id: 0,
            target: "recording".to_string(),
            method: "sendToBack".to_string(),
            payload: json!({ "sessionId": session_id, "background": in_bg }),
            trace_id: None,
        });
    }
    in_bg
}

/// 跳过倒计时立即进入正式录制（留 65ms DWM 消隐后发 `recording.syncStart` 实现音画锁相）。
pub fn skip_countdown() {
    let now = now_epoch_ms();
    let (target_rect, sid, fps) = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        if !guard.visible || guard.floating_bar.countdown_remaining_sec == 0 {
            return;
        }
        guard.floating_bar.countdown_remaining_sec = 0;
        guard.state = RecordState::Recording;
        guard.active_elapsed_accum_ms = 0;
        guard.active_segment_start_ms = now;
        guard.border = LivePassthroughBorderSpec::from_rect(guard.border.target_rect, true);
        destroy_countdown_window_locked(&mut guard);
        render_recording_windows_locked(&mut guard, now);
        (
            guard.border.target_rect,
            guard.session_id.clone(),
            guard.session_fps.max(15),
        )
    };
    crate::capture::live_window::sync_recording_shortcut_hint(RecordState::Recording, target_rect);
    trigger_countdown_sync_start_async(sid, target_rect, fps);
}

/// 切换保存中状态指示条（屏蔽录制控制按钮防重入，并立即隐藏录屏快捷键指引条防滞留）。
#[allow(dead_code)]
pub fn show_saving_indicator() {
    crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
    let now = now_epoch_ms();
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.visible = true;
    guard.saving = true;
    guard.completed = false;
    guard.floating_bar.countdown_remaining_sec = 0;
    destroy_countdown_window_locked(&mut guard);
    hide_native_window("recording_indicator_border", guard.border_hwnd_raw);
    render_recording_windows_locked(&mut guard, now);
}

/// 切换完成态快捷浮岛（`INDICATOR_COMPLETED_WIDTH=448`：钉选 GIF / 打开文件夹 / 复制文件 / 关闭）。
#[allow(dead_code)]
pub fn show_completed_indicator(file_path: impl Into<String>, duration_sec: f64) {
    crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
    let now = now_epoch_ms();
    let path_str = file_path.into();
    let is_gif = Path::new(&path_str)
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("gif"));
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.visible = true;
    guard.saving = false;
    guard.completed = true;
    guard.completed_is_gif = is_gif;
    guard.completed_file_path = path_str;
    guard.completed_show_ms = now;
    guard.collapsed_mini = false;
    guard.floating_bar.elapsed_ms = (duration_sec.max(0.0) * 1000.0).round() as u64;
    guard.floating_bar.countdown_remaining_sec = 0;
    destroy_countdown_window_locked(&mut guard);
    hide_native_window("recording_indicator_border", guard.border_hwnd_raw);
    render_recording_windows_locked(&mut guard, now);
}

/// 主题或材质热切换时立即重绘全部可见录制窗口（零闪烁）。
#[allow(dead_code)]
pub fn reload_recording_indicator_theme() {
    let now = now_epoch_ms();
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    if guard.visible {
        render_recording_windows_locked(&mut guard, now);
    }
}

/// 当前是否处于录屏倒计时或录制/暂停会话中。
pub fn is_recording_active() -> bool {
    let guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.visible
        && matches!(
            guard.state,
            RecordState::Countdown | RecordState::Recording | RecordState::Paused
        )
}

/// 在录制过程中抓取当前录制区域的快照 PNG 并写入截图目录与剪贴板。
pub fn take_recording_snapshot() -> Option<std::path::PathBuf> {
    let tgt = {
        let guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        guard.border.target_rect
    };
    let vbounds = query_virtual_screen_full_rect();
    let full = capture_virtual_screen_bgra(vbounds)?;
    let rel = RectI::new(
        tgt.left - vbounds.left,
        tgt.top - vbounds.top,
        tgt.right - vbounds.left,
        tgt.bottom - vbounds.top,
    );
    let cropped = crop_image_buf(&full, rel)?;
    let dir = resolve_capture_save_dir();
    let path = write_image_png_to_dir(&cropped, &dir, "snapshot").ok()?;
    let _ = write_image_to_clipboard_dib(&cropped);
    t3k_info!("录屏快照已保存: {}", path.display());
    Some(path)
}

/// 主消息循环定时驱动录屏倒计时 60FPS 动效、递减、录制时长刷新、异步停录终态与完成态自动隐藏。
pub fn tick_recording_countdown_and_telemetry(now_ms: u64) {
    drain_pending_recording_finalize_on_ui_thread();

    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    if !guard.visible {
        return;
    }

    if guard.completed {
        let hovering = guard.hovered_button != IndicatorButton::None
            || is_cursor_inside_rect(guard.floating_bar.bar_rect);
        let pressing = guard.pressed_button != IndicatorButton::None;
        if hovering || pressing {
            guard.completed_show_ms = now_ms;
            return;
        }
        let elapsed = now_ms.saturating_sub(guard.completed_show_ms) as u32;
        if should_auto_dismiss_completed_indicator(
            elapsed,
            COMPLETED_AUTO_DISMISS_MS,
            hovering,
            pressing,
        ) {
            guard.visible = false;
            guard.completed = false;
            let bar_raw = guard.bar_hwnd_raw;
            drop(guard);
            hide_native_window("recording_indicator_bar", bar_raw);
            crate::capture::live_window::shortcut_hint::hide_shortcut_hint_if_recording();
        }
        return;
    }

    if guard.floating_bar.countdown_remaining_sec > 0 {
        let last_sec = COUNTDOWN_LAST_TICK_MS.load(Ordering::Acquire);
        if now_ms.saturating_sub(last_sec) >= 1000 {
            COUNTDOWN_LAST_TICK_MS.store(now_ms, Ordering::Release);
            guard.floating_bar.countdown_remaining_sec -= 1;
            if guard.floating_bar.countdown_remaining_sec == 0 {
                guard.state = RecordState::Recording;
                guard.active_elapsed_accum_ms = 0;
                guard.active_segment_start_ms = now_ms;
                guard.border =
                    LivePassthroughBorderSpec::from_rect(guard.border.target_rect, true);
                destroy_countdown_window_locked(&mut guard);
                render_recording_windows_locked(&mut guard, now_ms);
                let rect = guard.border.target_rect;
                let sid = guard.session_id.clone();
                let fps = guard.session_fps.max(15);
                drop(guard);
                crate::capture::live_window::sync_recording_shortcut_hint(
                    RecordState::Recording,
                    rect,
                );
                // 倒计时归零后留 65ms DWM 消隐 -> 发送 recording.syncStart 锁相音画零点并启动事件轨
                trigger_countdown_sync_start_async(sid, rect, fps);
                return;
            }
            render_recording_windows_locked(&mut guard, now_ms);
            LAST_COUNTDOWN_FRAME_MS.store(now_ms, Ordering::Release);
            return;
        }

        // 60FPS 倒计时片头物理动效刷新 (~16ms)
        let last_frame = LAST_COUNTDOWN_FRAME_MS.load(Ordering::Acquire);
        if now_ms.saturating_sub(last_frame) >= 15 {
            LAST_COUNTDOWN_FRAME_MS.store(now_ms, Ordering::Release);
            render_countdown_window_locked(&mut guard, now_ms);
        }
    } else if matches!(guard.state, RecordState::Recording | RecordState::Paused) {
        let mut need_render = false;
        if matches!(guard.state, RecordState::Recording) && guard.active_segment_start_ms > 0 {
            let new_elapsed = guard
                .active_elapsed_accum_ms
                .saturating_add(now_ms.saturating_sub(guard.active_segment_start_ms));
            if new_elapsed / 250 != guard.floating_bar.elapsed_ms / 250 {
                guard.floating_bar.elapsed_ms = new_elapsed;
                need_render = true;
            }
        }
        let last_pulse = LAST_PULSE_FRAME_MS.load(Ordering::Acquire);
        if need_render || now_ms.saturating_sub(last_pulse) >= 60 {
            LAST_PULSE_FRAME_MS.store(now_ms, Ordering::Release);
            // 呼吸刷新周期仅刷控制条；大面积外扩边框按 120ms 轻频节流，消除双窗频繁竞态
            sync_and_render_bar_window_locked(&mut guard, now_ms);
            let last_border = LAST_BORDER_PULSE_MS.load(Ordering::Acquire);
            if !guard.saving
                && !guard.completed
                && now_ms.saturating_sub(last_border) >= 120
            {
                LAST_BORDER_PULSE_MS.store(now_ms, Ordering::Release);
                render_border_window_locked(&mut guard, now_ms);
            }
            sync_recording_render_timer_locked(&guard);
        }
    }
}

/// 进程热重启 Ledger 恢复钩子：重绘录制态红色外框与控制条。
pub fn restore_indicator_from_ledger() {
    let (was_visible, rect, session_id, state) = {
        let guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        (
            guard.visible,
            guard.border.target_rect,
            guard.session_id.clone(),
            guard.state,
        )
    };
    if was_visible {
        let _ = start_or_update_recording_indicator(
            session_id,
            rect,
            RecordScopeMode::Region,
            state,
            0,
        );
    }
}

#[allow(dead_code)]
pub fn destroy_indicator_windows_for_test() {
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.visible = false;
    destroy_countdown_window_locked(&mut guard);
    crate::native_win::destroy_native_window(
        "recording_indicator_border",
        &mut guard.border_hwnd_raw,
    );
    crate::native_win::destroy_native_window("recording_indicator_bar", &mut guard.bar_hwnd_raw);
}

#[cfg(test)]
pub fn current_indicator_snapshot() -> RecordingIndicator {
    state_lock()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

fn client_phys_to_logical_panel(lparam: LPARAM, ui_scale: f32) -> (f32, f32) {
    let px = (lparam.0 & 0xFFFF) as i16 as f32;
    let py = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32;
    let safe = if ui_scale > 0.1 { ui_scale } else { 1.0 };
    (
        px / safe - GLASS_SHADOW_PAD_SIDE_DIP,
        py / safe - GLASS_SHADOW_PAD_TOP_DIP,
    )
}

pub(super) fn copy_file_path_to_clipboard(path: &str) -> bool {
    use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GMEM_ZEROINIT, GlobalAlloc, GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_HDROP;
    use windows::Win32::UI::Shell::DROPFILES;

    if path.trim().is_empty() {
        return false;
    }
    let wide: Vec<u16> = path.encode_utf16().chain([0u16, 0u16]).collect();
    let hdr_bytes = size_of::<DROPFILES>();
    let total_bytes = hdr_bytes + wide.len() * 2;
    unsafe {
        let Ok(hmem) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total_bytes) else {
            return false;
        };
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            let _ = GlobalFree(Some(hmem));
            return false;
        }
        let df = DROPFILES {
            pFiles: hdr_bytes as u32,
            pt: POINT::default(),
            fNC: windows::core::BOOL(0),
            fWide: windows::core::BOOL(1),
        };
        std::ptr::copy_nonoverlapping(&df as *const DROPFILES as *const u8, ptr, hdr_bytes);
        std::ptr::copy_nonoverlapping(
            wide.as_ptr() as *const u8,
            ptr.add(hdr_bytes),
            wide.len() * 2,
        );
        let _ = GlobalUnlock(hmem);

        if OpenClipboard(None).is_err() {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
            return false;
        }
        let _ = EmptyClipboard();
        let ok = SetClipboardData(CF_HDROP.0 as u32, Some(HANDLE(hmem.0))).is_ok();
        let _ = CloseClipboard();
        if !ok {
            let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
        }
        ok
    }
}

fn execute_bar_button_action(btn: IndicatorButton) {
    match btn {
        IndicatorButton::Stop => {
            let _ = stop_recording_and_hide();
        }
        IndicatorButton::Pause => {
            let _ = toggle_pause_recording();
        }
        IndicatorButton::Mic => {
            let _ = toggle_mic_muted();
        }
        IndicatorButton::SysAudio => {
            let _ = toggle_sys_muted();
        }
        IndicatorButton::Annotator => {
            let _ = toggle_annotator_entry();
        }
        IndicatorButton::Keycast => {
            let _ = toggle_keycast_enabled();
        }
        IndicatorButton::SendToBack => {
            let _ = toggle_send_to_back();
        }
        IndicatorButton::Shortcuts => {
            // 就地弹出原生 `CaptureBindingPopup`（录屏 Tab），并同步通知 P1 `recording.openShortcuts`
            let (owner_hwnd, anchor, sid) = {
                let st = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                let h = HWND(st.bar_hwnd_raw as *mut c_void);
                let rc = if st.floating_bar.bar_rect.is_valid() {
                    st.floating_bar.bar_rect
                } else {
                    RectI::from_xywh(600, 120, 320, 44)
                };
                (h, rc, st.session_id.clone())
            };
            crate::capture::live_window::binding_popup::open_binding_popup(
                owner_hwnd,
                crate::capture::live_window::binding_popup::BindingScope::Record,
                anchor,
            );
            if OverlayIpcClient::global().has_pipe_session() {
                let _ = OverlayIpcClient::global().notify_host(
                    "recording.openShortcuts",
                    json!({ "sessionId": sid }),
                );
            }
        }
        IndicatorButton::Snapshot => {
            let _ = take_recording_snapshot();
        }
        IndicatorButton::MiniToggle => {
            let _ = toggle_mini_collapsed();
        }
        IndicatorButton::PinGif => {
            let path = state_lock()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .completed_file_path
                .clone();
            if !path.is_empty() {
                push_ui_command(OverlayUiCommand::PinCreateOrPaste {
                    payload: json!({ "filePath": path }),
                });
            }
        }
        IndicatorButton::OpenFolder => {
            let path = state_lock()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .completed_file_path
                .clone();
            if !path.is_empty() {
                let _ = OverlayIpcClient::global().delegate_to_worker(
                    "shell-menu",
                    "showInFolder",
                    json!({ "path": path }),
                    |_| {},
                );
            }
        }
        IndicatorButton::CopyFile => {
            let path = state_lock()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .completed_file_path
                .clone();
            let _ = copy_file_path_to_clipboard(&path);
        }
        IndicatorButton::Close => {
            let bar_raw = {
                let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                guard.visible = false;
                guard.completed = false;
                guard.bar_hwnd_raw
            };
            hide_native_window("recording_indicator_bar", bar_raw);
            crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
        }
        IndicatorButton::None | IndicatorButton::Grip => {}
    }
}

pub(super) unsafe extern "system" fn recording_bar_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_NCHITTEST => {
            let mut pt = POINT {
                x: (lparam.0 & 0xFFFF) as i16 as i32,
                y: ((lparam.0 >> 16) & 0xFFFF) as i16 as i32,
            };
            let _ = unsafe { windows::Win32::Graphics::Gdi::ScreenToClient(hwnd, &mut pt) };
            let (inside_panel, is_dragging) = {
                let guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                let safe = if guard.ui_scale > 0.1 {
                    guard.ui_scale
                } else {
                    1.0
                };
                let lx = pt.x as f32 / safe - GLASS_SHADOW_PAD_SIDE_DIP;
                let ly = pt.y as f32 / safe - GLASS_SHADOW_PAD_TOP_DIP;
                let pw = guard.active_layout.total_logical_width.max(120) as f32;
                let ph = metrics::INDICATOR_HEIGHT as f32;
                (lx >= -2.0 && lx <= pw + 2.0 && ly >= -2.0 && ly <= ph + 2.0, guard.is_dragging)
            };
            if is_dragging || inside_panel {
                LRESULT(HTCLIENT as isize)
            } else {
                LRESULT(HTTRANSPARENT as isize)
            }
        }
        WM_SETCURSOR => {
            let mut pt = POINT::default();
            let over_btn = unsafe { GetCursorPos(&mut pt) }.is_ok() && {
                let mut rc = RECT::default();
                let _ = unsafe { GetWindowRect(hwnd, &mut rc) };
                let guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                let safe = if guard.ui_scale > 0.1 {
                    guard.ui_scale
                } else {
                    1.0
                };
                let lx = (pt.x - rc.left) as f32 / safe - GLASS_SHADOW_PAD_SIDE_DIP;
                let ly = (pt.y - rc.top) as f32 / safe - GLASS_SHADOW_PAD_TOP_DIP;
                let hit = hit_test_bar_button(&guard.active_layout, (lx, ly), 0.0);
                hit != IndicatorButton::None && hit != IndicatorButton::Grip
            };
            let cursor_id = if over_btn { IDC_HAND } else { IDC_SIZEALL };
            if let Ok(cur) = unsafe { LoadCursorW(None, cursor_id) } {
                unsafe { SetCursor(Some(cur)) };
            }
            LRESULT(1)
        }
        WM_LBUTTONDOWN => {
            let hit = {
                let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                let lpt = client_phys_to_logical_panel(lparam, guard.ui_scale);
                let btn = hit_test_bar_button(&guard.active_layout, lpt, 0.0);
                if btn != IndicatorButton::None && btn != IndicatorButton::Grip {
                    guard.pressed_button = btn;
                    render_recording_windows_locked(&mut guard, now_epoch_ms());
                } else {
                    let mut cursor = POINT::default();
                    let _ = unsafe { GetCursorPos(&mut cursor) };
                    let mut wrc = RECT::default();
                    let _ = unsafe { GetWindowRect(hwnd, &mut wrc) };
                    guard.is_dragging = true;
                    guard.drag_offset = (cursor.x - wrc.left, cursor.y - wrc.top);
                }
                true
            };
            if hit {
                unsafe {
                    let _ = SetCapture(hwnd);
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let mut cursor = POINT::default();
            let _ = unsafe { GetCursorPos(&mut cursor) };
            let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
            if guard.is_dragging {
                let pad_x = (GLASS_SHADOW_PAD_SIDE_DIP * guard.ui_scale.max(0.85)).round() as i32;
                let pad_t = (GLASS_SHADOW_PAD_TOP_DIP * guard.ui_scale.max(0.85)).round() as i32;
                let raw_win_x = cursor.x - guard.drag_offset.0;
                let raw_win_y = cursor.y - guard.drag_offset.1;
                let raw_panel_x = raw_win_x + pad_x;
                let raw_panel_y = raw_win_y + pad_t;
                let pw = guard.floating_bar.bar_rect.width().max(1);
                let ph = guard.floating_bar.bar_rect.height().max(1);
                let work = query_work_area_at_point((cursor.x, cursor.y));
                let (clamped_px, clamped_py) =
                    clamp_panel_to_work_area(raw_panel_x, raw_panel_y, pw, ph, work);
                guard.floating_bar.bar_rect =
                    RectI::new(clamped_px, clamped_py, clamped_px + pw, clamped_py + ph);
                unsafe {
                    let _ = SetWindowPos(
                        hwnd,
                        None,
                        clamped_px - pad_x,
                        clamped_py - pad_t,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                return LRESULT(0);
            }

            let mut tme = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut tme) };

            let lpt = client_phys_to_logical_panel(lparam, guard.ui_scale);
            let mut next_hover = hit_test_bar_button(&guard.active_layout, lpt, 0.0);
            if next_hover == IndicatorButton::None {
                let g = guard.active_layout.grip_rect;
                if g.is_valid()
                    && lpt.0 >= g.left
                    && lpt.0 <= g.right
                    && lpt.1 >= g.top
                    && lpt.1 <= g.bottom
                {
                    next_hover = IndicatorButton::Grip;
                }
            }
            if next_hover != guard.hovered_button {
                guard.hovered_button = next_hover;
                render_recording_windows_locked(&mut guard, now_epoch_ms());
            }
            LRESULT(0)
        }
        WM_MOUSELEAVE => {
            let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
            if guard.hovered_button != IndicatorButton::None {
                guard.hovered_button = IndicatorButton::None;
                render_recording_windows_locked(&mut guard, now_epoch_ms());
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let (pressed, was_dragging, should_fire) = {
                let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                let pressed = guard.pressed_button;
                let was_dragging = guard.is_dragging;
                guard.pressed_button = IndicatorButton::None;
                guard.is_dragging = false;
                let lpt = client_phys_to_logical_panel(lparam, guard.ui_scale);
                let fire = pressed != IndicatorButton::None
                    && hit_test_bar_button(&guard.active_layout, lpt, 4.0) == pressed;
                (pressed, was_dragging, fire)
            };
            unsafe {
                let _ = ReleaseCapture();
            }
            if should_fire {
                execute_bar_button_action(pressed);
            } else if pressed != IndicatorButton::None || was_dragging {
                let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                if guard.visible {
                    render_recording_windows_locked(&mut guard, now_epoch_ms());
                }
            }
            LRESULT(0)
        }
        WM_CANCELMODE | WM_CAPTURECHANGED => {
            let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
            let had = guard.pressed_button != IndicatorButton::None || guard.is_dragging;
            guard.pressed_button = IndicatorButton::None;
            guard.is_dragging = false;
            if msg == WM_CANCELMODE {
                drop(guard);
                unsafe {
                    let _ = ReleaseCapture();
                }
                let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                if had && guard.visible {
                    render_recording_windows_locked(&mut guard, now_epoch_ms());
                }
            } else if had && guard.visible {
                render_recording_windows_locked(&mut guard, now_epoch_ms());
            }
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
            if guard.visible {
                render_recording_windows_locked(&mut guard, now_epoch_ms());
            }
            LRESULT(0)
        }
        WM_TIMER if wparam.0 == RENDER_TIMER_ID => {
            tick_recording_countdown_and_telemetry(now_epoch_ms());
            LRESULT(0)
        }
        WM_RECORDING_FINALIZE_DONE => {
            drain_pending_recording_finalize_on_ui_thread();
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            let in_countdown = {
                let g = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                matches!(g.state, RecordState::Countdown)
                    || g.floating_bar.countdown_remaining_sec > 0
            };
            if in_countdown {
                let _ = cancel_recording_and_hide();
            } else {
                let _ = stop_recording_and_hide();
            }
            LRESULT(0)
        }
        WM_KEYDOWN if wparam.0 as u16 == VK_SPACE.0 => {
            skip_countdown();
            LRESULT(0)
        }
        WM_SYSCOMMAND => {
            let cmd = (wparam.0 as u32) & 0xFFF0;
            if cmd == SC_KEYMENU || cmd == SC_CONTEXTHELP {
                return LRESULT(0);
            }
            unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
        }
        WM_MENUCHAR => LRESULT(((MNC_CLOSE as usize) << 16) as isize),
        WM_HELP => LRESULT(1),
        WM_CLOSE => {
            let _ = stop_recording_and_hide();
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            if ACTIVE_TIMER_HWND.load(Ordering::Acquire) == hwnd.0 as usize {
                ACTIVE_TIMER_HWND.store(0, Ordering::Release);
                ACTIVE_TIMER_INTERVAL_MS.store(0, Ordering::Release);
            }
            if let Ok(mut guard) = state_lock().try_lock()
                && guard.bar_hwnd_raw == hwnd.0 as usize
            {
                guard.bar_hwnd_raw = 0;
            }
            crate::capture::live_window::shortcut_hint::hide_shortcut_hint_if_recording();
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native_win::compute_effective_ui_scale;
    use t3k_system::SurfaceMaterialKind;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowDisplayAffinity, GetWindowLongW, WS_EX_LAYERED, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    };

    struct TestWindowCleanup;
    impl Drop for TestWindowCleanup {
        fn drop(&mut self) {
            destroy_indicator_windows_for_test();
        }
    }

    #[test]
    fn live_passthrough_border_and_stop_lifecycle_work() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let _cleanup = TestWindowCleanup;
        let target = RectI::new(100, 100, 900, 600);
        let snap = start_or_update_recording_indicator(
            "rec_test_1",
            target,
            RecordScopeMode::Region,
            RecordState::Recording,
            0,
        );
        assert!(snap.visible);
        assert!(snap.border.ex_style_passthrough);
        assert_eq!(snap.border.border_color_hex, "#EF4444");
        assert_ne!(snap.bar_hwnd_raw, 0);
        assert_ne!(snap.border_hwnd_raw, 0);

        // 验证穿透录制边框具备全部必要扩展样式与双向防捕获热切换能力（开发测试期默认 WDA_NONE，开启后切 WDA_EXCLUDEFROMCAPTURE）
        crate::capture_visibility::reset_policy_for_test(
            crate::capture_visibility::OverlayCaptureVisibilityPolicy::default(),
        );
        let border_hwnd = HWND(snap.border_hwnd_raw as *mut c_void);
        let ex = unsafe { GetWindowLongW(border_hwnd, GWL_EXSTYLE) } as u32;
        assert_ne!(ex & WS_EX_TRANSPARENT.0, 0);
        assert_ne!(ex & WS_EX_LAYERED.0, 0);
        assert_ne!(ex & WS_EX_TOPMOST.0, 0);
        assert_ne!(ex & WS_EX_TOOLWINDOW.0, 0);
        assert_ne!(ex & WS_EX_NOACTIVATE.0, 0);
        let mut aff = 0xFFFFu32;
        assert!(unsafe { GetWindowDisplayAffinity(border_hwnd, &mut aff) }.is_ok());
        assert_eq!(aff, 0); // WDA_NONE（测试期默认允许截取）

        // 开启 /recording/hideIndicatorInCapture 后零重启热切至安全防捕获亲和性
        let hide_policy = crate::capture_visibility::OverlayCaptureVisibilityPolicy {
            hide_recording_indicator: true,
            ..Default::default()
        };
        crate::capture_visibility::set_policy_and_reapply(hide_policy);
        assert!(unsafe { GetWindowDisplayAffinity(border_hwnd, &mut aff) }.is_ok());
        let caps = t3k_system::RuntimeCapabilitiesHub::global().snapshot();
        let expected = crate::native_win::resolve_safe_display_affinity(
            true,
            caps.is_remote_session,
            caps.os_build,
        );
        assert_eq!(aff, expected.0);
        crate::capture_visibility::reset_policy_for_test(
            crate::capture_visibility::OverlayCaptureVisibilityPolicy::default(),
        );

        let mut brc = RECT::default();
        assert!(unsafe { GetWindowRect(border_hwnd, &mut brc) }.is_ok());
        assert!(brc.left < target.left && brc.top < target.top);
        assert!(brc.right > target.right && brc.bottom > target.bottom);

        update_recording_telemetry(2450, 0.72, 0.45);
        let cur = current_indicator_snapshot();
        assert_eq!(cur.floating_bar.elapsed_ms, 2450);
        assert!((cur.floating_bar.mic_level_norm - 0.72).abs() < 1e-4);
        assert!((cur.floating_bar.sys_level_norm - 0.45).abs() < 1e-4);

        // 切换暂停态 -> 边框变琥珀金
        assert_eq!(toggle_pause_recording(), RecordState::Paused);
        assert_eq!(current_indicator_snapshot().border.border_color_hex, "#F59E0B");

        // 切换按键回显、快速标注、迷你折叠态
        assert!(toggle_keycast_enabled());
        assert!(current_indicator_snapshot().floating_bar.keycast_enabled);
        assert!(toggle_annotator_entry());
        assert!(current_indicator_snapshot().annotator_active);
        assert!(toggle_mini_collapsed());
        assert!(current_indicator_snapshot().collapsed_mini);
        assert!(!toggle_mini_collapsed());

        assert!(stop_recording_and_hide());
        assert!(!current_indicator_snapshot().visible);
    }

    #[test]
    fn countdown_window_uses_wda_none_and_matches_effective_ui_scale() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let _cleanup = TestWindowCleanup;
        let target = RectI::new(280, 200, 760, 520);
        let snap = start_or_update_recording_indicator(
            "rec_cd_test",
            target,
            RecordScopeMode::Region,
            RecordState::Countdown,
            3,
        );
        assert_ne!(snap.countdown_hwnd_raw, 0);
        let cd_hwnd = HWND(snap.countdown_hwnd_raw as *mut c_void);
        let mut aff = 999u32;
        assert!(unsafe { GetWindowDisplayAffinity(cd_hwnd, &mut aff) }.is_ok());
        assert_eq!(aff, 0, "countdown must stay WDA_NONE");

        let mut cd_rc = RECT::default();
        assert!(unsafe { GetWindowRect(cd_hwnd, &mut cd_rc) }.is_ok());
        let scale = compute_effective_ui_scale(Some(cd_hwnd));
        let h_expected = (204.0 * scale).round() as i32;
        assert!(
            ((cd_rc.bottom - cd_rc.top) - h_expected).abs() <= 4,
            "countdown height={} vs expected={h_expected}",
            cd_rc.bottom - cd_rc.top
        );

        assert!(stop_recording_and_hide());
    }

    #[test]
    fn completed_and_saving_states_render_cleanly_across_materials() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let _cleanup = TestWindowCleanup;
        let _ = start_or_update_recording_indicator(
            "rec_done_test",
            RectI::new(160, 120, 880, 620),
            RecordScopeMode::Region,
            RecordState::Recording,
            0,
        );
        show_saving_indicator();
        assert!(current_indicator_snapshot().saving);

        show_completed_indicator(r"C:\tmp\demo_clip.gif", 4.2);
        let done = current_indicator_snapshot();
        assert!(done.completed);
        assert!(done.completed_is_gif);
        assert_eq!(done.active_layout.total_logical_width, 448 + 28 + 5);

        // 验证 5 档材质切换热重绘不崩溃
        for mat in ["solid", "warm", "mica", "mica_alt", "acrylic"] {
            let _ = OverlayThemeHub::global().apply_theme_snapshot_json(&json!({
                "surfaceMaterial": mat,
                "effectiveDark": mat == "acrylic"
            }));
            reload_recording_indicator_theme();
        }
        let _ = OverlayThemeHub::global().apply_theme_snapshot_json(&json!({
            "surfaceMaterial": format!("{:?}", SurfaceMaterialKind::Mica).to_lowercase()
        }));

        assert!(stop_recording_and_hide());
    }

    #[test]
    fn same_session_update_preserves_session_id_and_bar_state() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let _cleanup = TestWindowCleanup;
        let target = RectI::new(140, 120, 940, 620);
        let s1 = start_or_update_recording_indicator(
            "rec_persist_1",
            target,
            RecordScopeMode::Region,
            RecordState::Recording,
            0,
        );
        assert_eq!(s1.session_id, "rec_persist_1");

        update_recording_telemetry(4200, 0.5, 0.3);
        assert!(toggle_mini_collapsed());
        let bar_rect_before_refresh = current_indicator_snapshot().floating_bar.bar_rect;

        // 同 session_id 二次刷新不得重置 session_id / bar_rect / elapsed_ms / collapsed_mini
        let s1_again = start_or_update_recording_indicator(
            "rec_persist_1",
            target,
            RecordScopeMode::Region,
            RecordState::Recording,
            0,
        );
        assert_eq!(s1_again.session_id, "rec_persist_1");
        assert_eq!(s1_again.floating_bar.bar_rect, bar_rect_before_refresh);
        assert_eq!(s1_again.floating_bar.elapsed_ms, 4200);
        assert!(s1_again.collapsed_mini);

        // 切换新 session_id 时必须更新 session_id 并重置会话态
        let s2 = start_or_update_recording_indicator(
            "rec_persist_2",
            target,
            RecordScopeMode::Region,
            RecordState::Recording,
            0,
        );
        assert_eq!(s2.session_id, "rec_persist_2");
        assert_eq!(s2.floating_bar.elapsed_ms, 0);
        assert!(!s2.collapsed_mini);

        assert!(stop_recording_and_hide());
    }

    #[test]
    fn finalize_never_creates_fake_mp4_and_routes_by_session_studio_mode() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let _cleanup = TestWindowCleanup;
        let tmp = std::env::temp_dir().join(format!(
            "t3k_rec_no_fake_mp4_{}_{}",
            std::process::id(),
            now_epoch_ms()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // 1. 缺失文件或 <=2KB 空壳 MP4 必走 Failed，绝不伪造文件
        let missing = tmp.join("missing_rec.mp4");
        let res_missing = apply_recording_finalize_outcome(RecordingFinalizeOutcome {
            session_id: "sess_missing".to_string(),
            worker_ok: true,
            output_path: missing.display().to_string(),
            format: "mp4".to_string(),
            studio_mode: true,
            copy_to_clipboard: true,
            zoom_mode: 1,
            typing_auto_zoom: false,
            show_click_effects: false,
            elapsed_ms: 1500,
            width: 640,
            height: 360,
            error_message: String::new(),
            timeline: t3k_capture_record::StudioTimelineData::default(),
        });
        assert!(matches!(res_missing, RecordingStopResolution::Failed { .. }));
        assert!(!missing.exists(), "严禁伪造假 MP4 文件");

        let tiny = tmp.join("tiny_shell.mp4");
        std::fs::write(&tiny, vec![0u8; 1548]).unwrap();
        assert!(validate_recording_output_file(&tiny, "mp4").is_err());

        // 2. 构造合法真实尺寸 MP4 (>= 1024B 且含完整顶层 ftyp + moov + mdat)
        let mut valid_mp4 = Vec::with_capacity(4096);
        valid_mp4.extend_from_slice(&24u32.to_be_bytes());
        valid_mp4.extend_from_slice(b"ftypisom\0\0\x02\0isomiso2");
        valid_mp4.extend_from_slice(&16u32.to_be_bytes());
        valid_mp4.extend_from_slice(b"moov\0\0\0\0\0\0\0\0");
        valid_mp4.extend_from_slice(&4056u32.to_be_bytes());
        valid_mp4.extend_from_slice(b"mdat");
        valid_mp4.resize(4096, 0x11);

        let real_mp4 = tmp.join("real_rec.mp4");
        std::fs::write(&real_mp4, &valid_mp4).unwrap();
        assert!(validate_recording_output_file(&real_mp4, "mp4").is_ok());

        // 3. session_studio_mode=false 时直出且按 copy_to_clipboard=true 标记复制
        let res_direct = apply_recording_finalize_outcome(RecordingFinalizeOutcome {
            session_id: "sess_direct".to_string(),
            worker_ok: true,
            output_path: real_mp4.display().to_string(),
            format: "mp4".to_string(),
            studio_mode: false,
            copy_to_clipboard: true,
            zoom_mode: 1,
            typing_auto_zoom: false,
            show_click_effects: false,
            elapsed_ms: 2200,
            width: 640,
            height: 360,
            error_message: String::new(),
            timeline: t3k_capture_record::StudioTimelineData::default(),
        });
        assert_eq!(
            res_direct,
            RecordingStopResolution::CompletedDirect {
                path: real_mp4.display().to_string(),
                copied_to_clipboard: true,
            }
        );

        // 4. session_studio_mode=true 且非 GIF 时打开演播室
        let res_studio = apply_recording_finalize_outcome(RecordingFinalizeOutcome {
            session_id: "sess_studio".to_string(),
            worker_ok: true,
            output_path: real_mp4.display().to_string(),
            format: "mp4".to_string(),
            studio_mode: true,
            copy_to_clipboard: false,
            zoom_mode: 1,
            typing_auto_zoom: false,
            show_click_effects: false,
            elapsed_ms: 2200,
            width: 640,
            height: 360,
            error_message: String::new(),
            timeline: t3k_capture_record::StudioTimelineData::default(),
        });
        assert_eq!(
            res_studio,
            RecordingStopResolution::OpenedStudio {
                path: real_mp4.display().to_string(),
            }
        );
        if let Ok(mut st) = crate::studio_ocr::studio_preview::global_studio_preview().lock() {
            st.close_window();
            crate::native_win::destroy_native_window("studio_preview_window", &mut st.hwnd_raw);
        }

        // 5. GIF / WebM 格式头校验
        let gif_path = tmp.join("ok.gif");
        let mut gif_bytes = b"GIF89a".to_vec();
        gif_bytes.resize(128, 0);
        std::fs::write(&gif_path, &gif_bytes).unwrap();
        assert!(validate_recording_output_file(&gif_path, "gif").is_ok());

        let webm_path = tmp.join("ok.webm");
        let mut webm_bytes = vec![0x1A, 0x45, 0xDF, 0xA3];
        webm_bytes.resize(600, 0);
        std::fs::write(&webm_path, &webm_bytes).unwrap();
        assert!(validate_recording_output_file(&webm_path, "webm").is_ok());

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn recording_finalize_accepts_static_scene_1994b_mp4_with_valid_boxes_and_opens_studio() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let _cleanup = TestWindowCleanup;
        let tmp = std::env::temp_dir().join(format!(
            "t3k_rec_1994b_e2e_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // 1. 1548B 全零伪造文件依然必须确定性拒绝
        let tiny_zero = tmp.join("tiny_shell.mp4");
        std::fs::write(&tiny_zero, vec![0u8; 1548]).unwrap();
        assert!(validate_recording_output_file(&tiny_zero, "mp4").is_err());

        // 2. 1994B 含真实 ftyp + moov + mdat 的静止画面短 MP4 必须放行并进入 OpenedStudio
        let mut short_mp4 = Vec::with_capacity(1994);
        short_mp4.extend_from_slice(&24u32.to_be_bytes());
        short_mp4.extend_from_slice(b"ftypisom\0\0\x02\0isomiso2");
        short_mp4.extend_from_slice(&16u32.to_be_bytes());
        short_mp4.extend_from_slice(b"moov\0\0\0\0\0\0\0\0");
        short_mp4.extend_from_slice(&1954u32.to_be_bytes());
        short_mp4.extend_from_slice(b"mdat");
        short_mp4.resize(1994, 0x22);

        let valid_short = tmp.join("static_green_1994.mp4");
        std::fs::write(&valid_short, &short_mp4).unwrap();
        assert_eq!(validate_recording_output_file(&valid_short, "mp4"), Ok(1994));

        let res_studio = apply_recording_finalize_outcome(RecordingFinalizeOutcome {
            session_id: "sess_static_1994".to_string(),
            worker_ok: true,
            output_path: valid_short.display().to_string(),
            format: "mp4".to_string(),
            studio_mode: true,
            copy_to_clipboard: false,
            zoom_mode: 1,
            typing_auto_zoom: false,
            show_click_effects: false,
            elapsed_ms: 1200,
            width: 640,
            height: 360,
            error_message: String::new(),
            timeline: t3k_capture_record::StudioTimelineData::default(),
        });
        assert_eq!(
            res_studio,
            RecordingStopResolution::OpenedStudio {
                path: valid_short.display().to_string(),
            }
        );
        if let Ok(mut st) = crate::studio_ocr::studio_preview::global_studio_preview().lock() {
            st.close_window();
            crate::native_win::destroy_native_window("studio_preview_window", &mut st.hwnd_raw);
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn validate_recording_mp4_rejects_missing_moov_missing_mdat_and_truncated_faststart() {
        let tmp = std::env::temp_dir().join(format!(
            "t3k_rec_isobmff_neg_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();

        // 1. ftyp + mdat 缺失 moov（未封尾截断 MP4 >= 1024B）-> 必须 Err
        let mut missing_moov = Vec::with_capacity(1536);
        missing_moov.extend_from_slice(&24u32.to_be_bytes());
        missing_moov.extend_from_slice(b"ftypisom\0\0\x02\0isomiso2");
        missing_moov.extend_from_slice(&(1536u32 - 24).to_be_bytes());
        missing_moov.extend_from_slice(b"mdat");
        missing_moov.resize(1536, 0x33);
        let p_no_moov = tmp.join("missing_moov.mp4");
        std::fs::write(&p_no_moov, &missing_moov).unwrap();
        let err_no_moov = validate_recording_output_file(&p_no_moov, "mp4").unwrap_err();
        assert!(err_no_moov.contains("moov"), "unexpected err: {err_no_moov}");

        // 2. ftyp + moov 缺失 mdat（空壳 MP4 >= 1024B）-> 必须 Err
        let mut missing_mdat = Vec::with_capacity(1536);
        missing_mdat.extend_from_slice(&24u32.to_be_bytes());
        missing_mdat.extend_from_slice(b"ftypisom\0\0\x02\0isomiso2");
        missing_mdat.extend_from_slice(&16u32.to_be_bytes());
        missing_mdat.extend_from_slice(b"moov\0\0\0\0\0\0\0\0");
        missing_mdat.extend_from_slice(&(1536u32 - 40).to_be_bytes());
        missing_mdat.extend_from_slice(b"free");
        missing_mdat.resize(1536, 0);
        let p_no_mdat = tmp.join("missing_mdat.mp4");
        std::fs::write(&p_no_mdat, &missing_mdat).unwrap();
        let err_no_mdat = validate_recording_output_file(&p_no_mdat, "mp4").unwrap_err();
        assert!(err_no_mdat.contains("mdat"), "unexpected err: {err_no_mdat}");

        // 3. +faststart（ftyp + moov + mdat 声明长度超过真实文件长度）截断 MP4 -> 必须 Err
        let mut truncated_faststart = Vec::with_capacity(1536);
        truncated_faststart.extend_from_slice(&24u32.to_be_bytes());
        truncated_faststart.extend_from_slice(b"ftypisom\0\0\x02\0isomiso2");
        truncated_faststart.extend_from_slice(&16u32.to_be_bytes());
        truncated_faststart.extend_from_slice(b"moov\0\0\0\0\0\0\0\0");
        truncated_faststart.extend_from_slice(&2048u32.to_be_bytes());
        truncated_faststart.extend_from_slice(b"mdat");
        truncated_faststart.resize(1536, 0x44);
        let p_trunc = tmp.join("truncated_faststart.mp4");
        std::fs::write(&p_trunc, &truncated_faststart).unwrap();
        let err_trunc = validate_recording_output_file(&p_trunc, "mp4").unwrap_err();
        assert!(err_trunc.contains("truncated"), "unexpected err: {err_trunc}");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn pause_duration_is_excluded_from_elapsed_recording_ms() {
        let _ui_guard = crate::native_win::lock_test_ui();
        let _cleanup = TestWindowCleanup;
        let _ = start_or_update_recording_indicator(
            "rec_pause_clock",
            RectI::new(100, 100, 740, 460),
            RecordScopeMode::Region,
            RecordState::Recording,
            0,
        );
        {
            let mut g = state_lock().lock().unwrap_or_else(|p| p.into_inner());
            g.active_elapsed_accum_ms = 0;
            g.active_segment_start_ms = 10_000;
        }
        tick_recording_countdown_and_telemetry(12_000);
        assert_eq!(current_indicator_snapshot().floating_bar.elapsed_ms, 2_000);

        // 暂停：冻结于当前累计，之后任意流逝都不增加 elapsed_ms
        {
            let mut g = state_lock().lock().unwrap_or_else(|p| p.into_inner());
            g.active_elapsed_accum_ms = 2_000;
            g.active_segment_start_ms = 0;
            g.state = RecordState::Paused;
            g.floating_bar.elapsed_ms = 2_000;
        }
        tick_recording_countdown_and_telemetry(42_000);
        assert_eq!(
            current_indicator_snapshot().floating_bar.elapsed_ms,
            2_000,
            "暂停 30 秒绝不可计入录制时长"
        );
        let _ = cancel_recording_and_hide();
    }

    #[test]
    fn recording_stop_cancel_and_pause_sync_shortcut_hint_without_leak() {
        use crate::capture::live_window::shortcut_hint::{
            ShortcutHintContext, destroy_shortcut_hint_window, set_shortcut_hints_enabled_cache,
            shortcut_hint_debug_state,
        };
        let _ui_guard = crate::native_win::lock_test_ui();
        let _cleanup = TestWindowCleanup;
        set_shortcut_hints_enabled_cache(true);

        let target = RectI::new(120, 100, 920, 620);
        let _ = start_or_update_recording_indicator(
            "rec_hint_stop",
            target,
            RecordScopeMode::Region,
            RecordState::Recording,
            0,
        );
        crate::capture::live_window::sync_recording_shortcut_hint(RecordState::Recording, target);
        let (ctx0, alpha0, presented0) = shortcut_hint_debug_state();
        assert_eq!(ctx0, Some(ShortcutHintContext::Recording));
        assert!(alpha0 > 0 && presented0);

        // 暂停/恢复联动 RecordingPaused / Recording
        assert_eq!(toggle_pause_recording(), RecordState::Paused);
        assert_eq!(
            shortcut_hint_debug_state().0,
            Some(ShortcutHintContext::RecordingPaused)
        );
        assert_eq!(toggle_pause_recording(), RecordState::Recording);
        assert_eq!(
            shortcut_hint_debug_state().0,
            Some(ShortcutHintContext::Recording)
        );

        // 正常停录必须立即隐藏 ShortcutHintOverlay 并复位状态
        assert!(stop_recording_and_hide());
        assert_eq!(shortcut_hint_debug_state(), (None, 0, false));

        // 取消录屏路径同样必须隐藏 ShortcutHintOverlay 并复位状态
        let _ = start_or_update_recording_indicator(
            "rec_hint_cancel",
            target,
            RecordScopeMode::Region,
            RecordState::Countdown,
            3,
        );
        crate::capture::live_window::sync_recording_shortcut_hint(RecordState::Countdown, target);
        assert_eq!(
            shortcut_hint_debug_state().0,
            Some(ShortcutHintContext::Recording)
        );
        assert!(cancel_recording_and_hide());
        assert_eq!(shortcut_hint_debug_state(), (None, 0, false));

        destroy_shortcut_hint_window();
    }

    #[test]
    fn countdown_and_recording_bar_preserve_nonzero_dcomp_atlas_offset() {
        use t3k_graphics::{GlassPanelStyle, SurfaceMaterial};
        use windows::Win32::Graphics::Direct2D::Common::{
            D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
        };
        use windows::Win32::Graphics::Direct2D::{
            D2D1_ANTIALIAS_MODE_ALIASED, D2D1_RENDER_TARGET_PROPERTIES,
            D2D1_RENDER_TARGET_TYPE_DEFAULT, D2D1_RENDER_TARGET_USAGE_NONE, ID2D1RenderTarget,
        };
        use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
        use windows::Win32::Graphics::Imaging::{
            CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, IWICImagingFactory,
            WICBitmapCacheOnDemand,
        };
        use windows::Win32::System::Com::{
            CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        };
        use windows::core::Interface;
        use windows_numerics::Matrix3x2;

        let gfx = crate::render::d2d::SharedGraphics::new().expect("SharedGraphics::new");
        let i18n = crate::overlay_i18n::OverlayI18n::global();
        let palette = OverlayThemeHub::global().current_palette();
        let style = OverlayThemeHub::global().current_floating_style();

        let (canvas_w, canvas_h) = (760u32, 420u32);
        let (off_x, off_y) = (128u32, 96u32);
        let atlas_xf = Matrix3x2::translation(off_x as f32, off_y as f32);

        let count_non_zero_alpha = |buf: &[u8], x0: u32, y0: u32, x1: u32, y1: u32| -> usize {
            let mut n = 0usize;
            for y in y0..y1 {
                for x in x0..x1 {
                    let a = buf[((y * canvas_w + x) * 4 + 3) as usize];
                    if a > 8 {
                        n += 1;
                    }
                }
            }
            n
        };

        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let wic: IWICImagingFactory =
                CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
                    .expect("IWICImagingFactory");
            let rt_props = D2D1_RENDER_TARGET_PROPERTIES {
                r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: 96.0,
                dpiY: 96.0,
                usage: D2D1_RENDER_TARGET_USAGE_NONE,
                minLevel: Default::default(),
            };

            // 1) 验证倒计时窗在 DComp 非零图集偏移下完全渲染在槽位内且原点 0 泄漏
            let bmp_cd = wic
                .CreateBitmap(
                    canvas_w,
                    canvas_h,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapCacheOnDemand,
                )
                .expect("CreateBitmap countdown");
            let wic_rt = gfx
                .d2d_factory
                .CreateWicBitmapRenderTarget(&bmp_cd, &rt_props)
                .expect("CreateWicBitmapRenderTarget countdown");
            let rt: ID2D1RenderTarget = wic_rt.cast().expect("cast RT");
            rt.BeginDraw();
            rt.SetTransform(&atlas_xf);
            rt.PushAxisAlignedClip(
                &crate::render::d2d::rect_f(0.0, 0.0, 360.0, 204.0),
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            countdown::draw_countdown_scene_d2d(
                &gfx,
                &rt,
                360.0,
                1.0,
                3,
                3,
                180.0,
                180.0,
                "",
                false,
                palette.panel_bg,
                palette.primary_text,
                palette.panel_outer_border,
                i18n,
            );
            let mut after_cd = Matrix3x2::default();
            rt.GetTransform(&mut after_cd);
            rt.PopAxisAlignedClip();
            rt.EndDraw(None, None).expect("EndDraw countdown");
            assert!((after_cd.m31 - off_x as f32).abs() < 0.01);
            assert!((after_cd.m32 - off_y as f32).abs() < 0.01);

            let mut buf_cd = vec![0u8; (canvas_w * canvas_h * 4) as usize];
            bmp_cd
                .CopyPixels(std::ptr::null(), canvas_w * 4, &mut buf_cd)
                .expect("CopyPixels countdown");
            let slot_px_cd = count_non_zero_alpha(&buf_cd, off_x, off_y, off_x + 360, off_y + 204);
            let origin_px_cd = count_non_zero_alpha(&buf_cd, 0, 0, 120, 90);
            assert!(
                slot_px_cd > 5000,
                "倒计时窗在 DComp 非零图集偏移槽位内必须绘制出完整像素, actual={slot_px_cd}"
            );
            assert_eq!(origin_px_cd, 0, "倒计时窗严禁抹除图集偏移向 (0,0) 泄漏绘制");

            // 2) 验证录屏悬浮控制条在 DComp 非零图集偏移下完全渲染在槽位内且原点 0 泄漏
            let guard = RecordingIndicator::default();
            let layout = render::build_layout_for_state(
                Some(&gfx),
                &guard,
                "REC",
                "00:05",
                "1920×1080",
                "150 帧",
                "后台",
                "",
                false,
                false,
                false,
            );
            let bar_w = (layout.total_logical_width as f32 + 48.0).min(600.0);
            let bar_h = 110.0_f32;
            let bmp_bar = wic
                .CreateBitmap(
                    canvas_w,
                    canvas_h,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapCacheOnDemand,
                )
                .expect("CreateBitmap bar");
            let wic_rt_bar = gfx
                .d2d_factory
                .CreateWicBitmapRenderTarget(&bmp_bar, &rt_props)
                .expect("CreateWicBitmapRenderTarget bar");
            let rt_bar: ID2D1RenderTarget = wic_rt_bar.cast().expect("cast RT bar");
            let gp_style = GlassPanelStyle {
                overlay_style: style,
                material: SurfaceMaterial::Acrylic,
                is_dark: palette.is_dark,
                shadow_scale: 1.0,
                fast_interactive_mode: false,
            };
            let params = render::BarRenderParams {
                layout,
                ui_scale: 1.0,
                status_txt: "REC".to_string(),
                timer_txt: "00:05".to_string(),
                res_txt: "1920×1080".to_string(),
                frame_txt: "150 帧".to_string(),
                bg_label: "后台".to_string(),
                saving_detail: String::new(),
                completed_file_name: String::new(),
                is_paused: false,
                counting_down: false,
                saving: false,
                completed: false,
                completed_is_gif: false,
                collapsed_mini: false,
                mic_muted: false,
                sys_muted: false,
                mic_level_norm: 0.3,
                sys_level_norm: 0.5,
                keycast_enabled: true,
                annotator_active: false,
                window_in_background: false,
                hovered_button: IndicatorButton::None,
                pressed_button: IndicatorButton::None,
                now_ms: 1000,
                pulse_origin_ms: 0,
            };
            rt_bar.BeginDraw();
            rt_bar.SetTransform(&atlas_xf);
            rt_bar.PushAxisAlignedClip(
                &crate::render::d2d::rect_f(0.0, 0.0, bar_w, bar_h),
                D2D1_ANTIALIAS_MODE_ALIASED,
            );
            render::draw_recording_bar_scene_d2d(
                &gfx,
                &rt_bar,
                &palette,
                &gp_style,
                None,
                true,
                &params,
                i18n,
            );
            let mut after_bar = Matrix3x2::default();
            rt_bar.GetTransform(&mut after_bar);
            rt_bar.PopAxisAlignedClip();
            rt_bar.EndDraw(None, None).expect("EndDraw bar");
            assert!((after_bar.m31 - off_x as f32).abs() < 0.01);
            assert!((after_bar.m32 - off_y as f32).abs() < 0.01);

            let mut buf_bar = vec![0u8; (canvas_w * canvas_h * 4) as usize];
            bmp_bar
                .CopyPixels(std::ptr::null(), canvas_w * 4, &mut buf_bar)
                .expect("CopyPixels bar");
            let slot_px_bar = count_non_zero_alpha(
                &buf_bar,
                off_x,
                off_y,
                (off_x + bar_w as u32).min(canvas_w),
                (off_y + bar_h as u32).min(canvas_h),
            );
            let origin_px_bar = count_non_zero_alpha(&buf_bar, 0, 0, 120, 90);
            assert!(
                slot_px_bar > 3000,
                "录屏悬浮条在 DComp 非零图集偏移槽位内必须绘制出完整像素, actual={slot_px_bar}"
            );
            assert_eq!(origin_px_bar, 0, "录屏悬浮条严禁抹除图集偏移向 (0,0) 泄漏绘制");
        }
    }
}
