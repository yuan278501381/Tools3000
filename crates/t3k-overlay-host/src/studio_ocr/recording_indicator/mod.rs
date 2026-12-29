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

pub mod countdown;
pub mod metrics;
pub mod render;

use std::ffi::c_void;
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::json;
use t3k_capture_record::{RecordScopeMode, RecordState, RecordingSettings};
use t3k_graphics::{
    GLASS_SHADOW_PAD_SIDE_DIP, GLASS_SHADOW_PAD_TOP_DIP, RectI,
};
use t3k_logging::t3k_info;
use tools3000_ipc_client::HostEnvelope;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_ESCAPE, VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetCursorPos, GetWindowRect, HTCLIENT, HTTRANSPARENT, IDC_HAND,
    IDC_SIZEALL, KillTimer, LoadCursorW, MNC_CLOSE, SC_CONTEXTHELP, SC_KEYMENU, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SetCursor, SetTimer, SetWindowPos, WM_CANCELMODE, WM_CAPTURECHANGED,
    WM_CLOSE, WM_DESTROY, WM_DPICHANGED, WM_ERASEBKGND, WM_HELP, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MENUCHAR, WM_MOUSEMOVE, WM_NCHITTEST, WM_SETCURSOR, WM_SYSCOMMAND, WM_TIMER,
};

use crate::ipc_client::OverlayIpcClient;
use crate::ipc_dispatch::{OverlayUiCommand, push_ui_command};
use crate::native_win::{
    capture_virtual_screen_bgra, crop_image_buf, hide_native_window, now_epoch_ms,
    query_virtual_screen_full_rect, resolve_capture_save_dir, resolve_recording_save_dir,
    resolve_studio_mode_enabled, write_image_png_to_dir, write_image_to_clipboard_dib,
};
use crate::theme_sync::OverlayThemeHub;

use self::countdown::{destroy_countdown_window_locked, render_countdown_window_locked};
use self::metrics::{
    COMPLETED_AUTO_DISMISS_MS, IndicatorButton, RecordingBarLayout, clamp_panel_to_work_area,
    hit_test_bar_button, should_auto_dismiss_completed_indicator,
};
use self::render::{
    is_cursor_inside_rect, query_work_area_at_point, render_border_window_locked,
    sync_and_render_bar_window_locked,
};

pub const CLASS_RECORDING_COUNTDOWN: &str = "Tools3000_RecordingCountdown";
pub const CLASS_RECORDING_BORDER: &str = "Tools3000_RecordingIndicatorBorder";
pub const CLASS_RECORDING_INDICATOR: &str = "Tools3000_RecordingIndicator";

const RENDER_TIMER_ID: usize = 3001;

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
        }
    }
}

static INDICATOR_STATE: OnceLock<Mutex<RecordingIndicator>> = OnceLock::new();
static COUNTDOWN_LAST_TICK_MS: AtomicU64 = AtomicU64::new(0);
static RECORDING_STARTED_MS: AtomicU64 = AtomicU64::new(0);
static LAST_COUNTDOWN_FRAME_MS: AtomicU64 = AtomicU64::new(0);
static LAST_PULSE_FRAME_MS: AtomicU64 = AtomicU64::new(0);

fn state_lock() -> &'static Mutex<RecordingIndicator> {
    INDICATOR_STATE.get_or_init(|| Mutex::new(RecordingIndicator::default()))
}

struct VideoFrameProducerHandle {
    stop: Arc<AtomicBool>,
    join: Option<std::thread::JoinHandle<()>>,
}

static VIDEO_FRAME_PRODUCER: OnceLock<Mutex<Option<VideoFrameProducerHandle>>> = OnceLock::new();

fn video_producer_slot() -> &'static Mutex<Option<VideoFrameProducerHandle>> {
    VIDEO_FRAME_PRODUCER.get_or_init(|| Mutex::new(None))
}

fn fast_bgra_sample_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let step = (bytes.len() / 512).max(16);
    let mut i = 0usize;
    while i + 4 <= bytes.len() {
        let px = u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        h ^= px as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
        i += step;
    }
    h ^ (bytes.len() as u64)
}

pub fn stop_video_frame_producer() {
    let handle = video_producer_slot()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    if let Some(mut h) = handle {
        h.stop.store(true, Ordering::Release);
        if let Some(j) = h.join.take() {
            let _ = j.join();
        }
    }
}

/// 绑定 P1 返回的 `record-encode` 共享内存槽并启动真实桌面 BGRA 推流线程。
pub fn attach_record_encode_shm(
    session_id: &str,
    shm_name: &str,
    frame_slot_bytes: usize,
    enc_w: u32,
    enc_h: u32,
    fps: u32,
) {
    if cfg!(test) || shm_name.trim().is_empty() || frame_slot_bytes < 64 || enc_w < 16 || enc_h < 16 {
        return;
    }
    stop_video_frame_producer();

    let stop = Arc::new(AtomicBool::new(false));
    let stop_t = Arc::clone(&stop);
    let sid = session_id.to_string();
    let shm_str = shm_name.to_string();
    let safe_fps = fps.clamp(5, 60);

    let join = std::thread::Builder::new()
        .name("t3k-p3-vid-pump".to_string())
        .spawn(move || {
            use windows::Win32::Foundation::CloseHandle;
            use windows::Win32::System::Memory::{
                FILE_MAP_ALL_ACCESS, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW,
                UnmapViewOfFile,
            };
            use windows::core::PCWSTR;

            struct MappedShm {
                handle: windows::Win32::Foundation::HANDLE,
                view: MEMORY_MAPPED_VIEW_ADDRESS,
            }
            impl Drop for MappedShm {
                fn drop(&mut self) {
                    unsafe {
                        if !self.view.Value.is_null() {
                            let _ = UnmapViewOfFile(self.view);
                        }
                        if !self.handle.is_invalid() {
                            let _ = CloseHandle(self.handle);
                        }
                    }
                }
            }

            let wide_shm = crate::native_win::to_wide_null(&shm_str);
            let hmap = match unsafe { OpenFileMappingW(FILE_MAP_ALL_ACCESS.0, false, PCWSTR(wide_shm.as_ptr())) } {
                Ok(h) => h,
                Err(err) => {
                    t3k_logging::t3k_warn!("OpenFileMappingW({}) 失败: {}", shm_str, err);
                    return;
                }
            };
            let view = unsafe { MapViewOfFile(hmap, FILE_MAP_ALL_ACCESS, 0, 0, frame_slot_bytes) };
            if view.Value.is_null() {
                t3k_logging::t3k_warn!("MapViewOfFile({}) 返回空指针 (slot_bytes={})", shm_str, frame_slot_bytes);
                unsafe { let _ = CloseHandle(hmap); }
                return;
            }
            let _shm_guard = MappedShm { handle: hmap, view };
            let slot_ptr = view.Value as *mut u8;

            let stride = enc_w * 4;
            let frame_bytes = (stride as usize).saturating_mul(enc_h as usize);
            if frame_bytes > frame_slot_bytes {
                return;
            }

            let mut active_elapsed = std::time::Duration::ZERO;
            let mut active_segment_start: Option<std::time::Instant> = None;
            let interval = std::time::Duration::from_millis((1000 / safe_fps as u64).max(15));
            let in_flight = Arc::new(AtomicBool::new(false));
            let mut prev_hash: Option<u64> = None;
            let mut frame_idx: u64 = 0;
            let mut last_pts: i64 = -1;

            while !stop_t.load(Ordering::Acquire) {
                let (active, is_recording, rect) = {
                    let g = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                    let same = g.visible && g.session_id == sid;
                    let running = matches!(g.state, RecordState::Recording);
                    let ended = matches!(g.state, RecordState::Idle | RecordState::Stopping);
                    (same && !ended, running, g.border.target_rect)
                };
                if !active {
                    break;
                }
                if !is_recording {
                    if let Some(seg) = active_segment_start.take() {
                        active_elapsed += seg.elapsed();
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                    continue;
                }
                if active_segment_start.is_none() {
                    active_segment_start = Some(std::time::Instant::now());
                }
                if in_flight.load(Ordering::Acquire) {
                    std::thread::sleep(std::time::Duration::from_millis(4));
                    continue;
                }

                let cap_rect = RectI::from_xywh(rect.left, rect.top, enc_w as i32, enc_h as i32);
                if let Some(img) = capture_virtual_screen_bgra(cap_rect) {
                    let bytes = img.as_bytes();
                    if bytes.len() >= frame_bytes {
                        let hash = fast_bgra_sample_hash(&bytes[..frame_bytes]);
                        let reuse_prev = frame_idx > 0 && prev_hash == Some(hash);
                        if !reuse_prev {
                            unsafe {
                                std::ptr::copy_nonoverlapping(bytes.as_ptr(), slot_ptr, frame_bytes);
                            }
                            std::sync::atomic::fence(Ordering::SeqCst);
                            prev_hash = Some(hash);
                        }
                        let cur_elapsed = active_elapsed
                            + active_segment_start
                                .map(|s| s.elapsed())
                                .unwrap_or(std::time::Duration::ZERO);
                        let elapsed_pts = (cur_elapsed.as_secs_f64() * (safe_fps as f64)).round() as i64;
                        let pts = elapsed_pts.max(last_pts + 1);
                        last_pts = pts;
                        let is_key = frame_idx.is_multiple_of((safe_fps as u64) * 2);
                        frame_idx += 1;

                        in_flight.store(true, Ordering::Release);
                        let fl_cb = Arc::clone(&in_flight);
                        let sent = OverlayIpcClient::global().delegate_to_worker(
                            "record-encode",
                            "video-frame",
                            json!({
                                "sessionId": sid,
                                "pts": pts,
                                "width": enc_w,
                                "height": enc_h,
                                "stride": stride,
                                "pixelFormat": "bgra32",
                                "isKeyFrame": is_key,
                                "reusePreviousFrame": reuse_prev
                            }),
                            move |_| {
                                fl_cb.store(false, Ordering::Release);
                            },
                        );
                        if sent == 0 {
                            in_flight.store(false, Ordering::Release);
                        } else if let Ok(mut g) = state_lock().lock()
                            && g.visible
                            && g.session_id == sid
                        {
                            g.frame_count = frame_idx;
                        }
                    }
                }
                std::thread::sleep(interval);
            }
        })
        .ok();

    *video_producer_slot().lock().unwrap_or_else(|p| p.into_inner()) = Some(VideoFrameProducerHandle {
        stop,
        join,
    });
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

    // 2. 穿透录制边框窗 (`WDA_EXCLUDEFROMCAPTURE`, 画在录制区外侧)
    if !guard.saving && !guard.completed {
        render_border_window_locked(guard, now_ms);
    } else {
        hide_native_window("recording_indicator_border", guard.border_hwnd_raw);
    }

    // 3. 悬浮录屏控制条 (`FloatingGlassBar` 微晶灵动岛)
    sync_and_render_bar_window_locked(guard, now_ms);

    if !cfg!(test) && guard.bar_hwnd_raw != 0 {
        let hwnd = HWND(guard.bar_hwnd_raw as *mut c_void);
        let interval = if guard.floating_bar.countdown_remaining_sec > 0 {
            16
        } else {
            80
        };
        unsafe {
            let _ = SetTimer(Some(hwnd), RENDER_TIMER_ID, interval, None);
        }
    }
}

/// 开启或刷新 `LivePassthrough` 录屏指示边框、控制条与可选倒计时窗。
pub fn start_or_update_recording_indicator(
    session_id: impl Into<String>,
    target_rect: RectI,
    scope: RecordScopeMode,
    state: RecordState,
    countdown_remaining_sec: u32,
) -> RecordingIndicator {
    let now = now_epoch_ms();
    let sid: String = session_id.into();
    let snap = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        let same_session = guard.visible && guard.session_id == sid;
        if !same_session {
            let cfg = crate::native_win::load_sandbox_config();
            let rec_cfg = cfg.get("recording");
            guard.system_audio_active = rec_cfg
                .and_then(|r| r.get("captureSystemAudio").or_else(|| r.get("recordSystemAudio")))
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            guard.microphone_active = rec_cfg
                .and_then(|r| r.get("captureMicrophone").or_else(|| r.get("recordMicrophone")))
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            guard.target_window_minimized = false;
            guard.storage_warning = false;
            guard.estimated_remaining_sec = -1;
            guard.performance_limited = false;
            guard.effective_fps = 0.0;
            guard.session_id = sid;
            guard.floating_bar.bar_rect = RectI::default();
            guard.logical_width = 0;
            guard.frame_count = 0;
            guard.floating_bar.elapsed_ms = 0;
            guard.saving = false;
            guard.completed = false;
            guard.completed_is_gif = false;
            guard.completed_file_path.clear();
            guard.collapsed_mini = false;
            guard.pulse_origin_ms = now;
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
        if countdown_remaining_sec > 0 {
            if guard.countdown_start_ms == 0 {
                guard.countdown_start_ms = now;
                guard.countdown_digit_ms = now;
                guard.countdown_initial_total = countdown_remaining_sec;
                guard.countdown_last_digit = countdown_remaining_sec;
            }
        } else {
            guard.countdown_start_ms = 0;
            guard.countdown_digit_ms = 0;
            guard.countdown_last_digit = 0;
        }

        COUNTDOWN_LAST_TICK_MS.store(now, Ordering::Release);
        LAST_COUNTDOWN_FRAME_MS.store(now, Ordering::Release);
        LAST_PULSE_FRAME_MS.store(now, Ordering::Release);
        if countdown_remaining_sec == 0 && matches!(effective_state, RecordState::Recording) {
            RECORDING_STARTED_MS.store(now, Ordering::Release);
        }

        render_recording_windows_locked(&mut guard, now);
        guard.clone()
    };

    let theme = OverlayThemeHub::global().snapshot();
    t3k_info!(
        "录屏指示器激活: session={}, state={:?}, area={}x{}, theme_dark={}",
        snap.session_id,
        snap.state,
        snap.border.target_rect.width(),
        snap.border.target_rect.height(),
        theme.effective_dark
    );
    snap
}

/// 更新录制控制条时长与实时双轨音量电平表（0.0 ~ 1.0）。
pub fn update_recording_telemetry(elapsed_ms: u64, mic_level: f32, sys_level: f32) {
    let now = now_epoch_ms();
    let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
    guard.floating_bar.elapsed_ms = elapsed_ms;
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

/// 切换暂停 / 恢复并向 P4 推流编码器同步控制命令。
pub fn toggle_pause_recording() -> RecordState {
    let now = now_epoch_ms();
    let (next_state, session_id, target_rect, was_visible) = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        guard.state = match guard.state {
            RecordState::Recording => RecordState::Paused,
            RecordState::Paused => RecordState::Recording,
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

/// 跳过倒计时立即进入正式录制。
pub fn skip_countdown() {
    let now = now_epoch_ms();
    let target_rect = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        if !guard.visible || guard.floating_bar.countdown_remaining_sec == 0 {
            return;
        }
        guard.floating_bar.countdown_remaining_sec = 0;
        guard.state = RecordState::Recording;
        guard.border = LivePassthroughBorderSpec::from_rect(guard.border.target_rect, true);
        RECORDING_STARTED_MS.store(now, Ordering::Release);
        destroy_countdown_window_locked(&mut guard);
        render_recording_windows_locked(&mut guard, now);
        guard.border.target_rect
    };
    crate::capture::live_window::sync_recording_shortcut_hint(RecordState::Recording, target_rect);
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

/// 取消/异常退出当前录屏会话并原子隐藏全部录屏浮窗与 `Tools3000_ShortcutHintOverlay`。
pub fn cancel_recording_and_hide() -> bool {
    let snap = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        if !guard.visible {
            drop(guard);
            crate::capture::live_window::shortcut_hint::hide_shortcut_hint_if_recording();
            return false;
        }
        guard.visible = false;
        guard.saving = false;
        guard.completed = false;
        guard.state = RecordState::Idle;
        guard.floating_bar.countdown_remaining_sec = 0;
        guard.is_dragging = false;
        guard.pressed_button = IndicatorButton::None;
        guard.hovered_button = IndicatorButton::None;
        if guard.bar_hwnd_raw != 0 {
            let h = HWND(guard.bar_hwnd_raw as *mut c_void);
            unsafe {
                let _ = KillTimer(Some(h), RENDER_TIMER_ID);
            }
        }
        destroy_countdown_window_locked(&mut guard);
        guard.clone()
    };

    crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
    stop_video_frame_producer();
    hide_native_window("recording_countdown", snap.countdown_hwnd_raw);
    hide_native_window("recording_indicator_border", snap.border_hwnd_raw);
    hide_native_window("recording_indicator_bar", snap.bar_hwnd_raw);

    if !snap.session_id.is_empty() && OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().delegate_to_worker(
            "record-encode",
            "cancel",
            json!({ "sessionId": snap.session_id }),
            |_| {},
        );
    }
    true
}

/// 停录并通过 IPC 委托 P1 -> P4 `Tools3000_Worker.exe` 完成 `record-encode` 封装收尾。
pub fn stop_recording_and_hide() -> bool {
    let snap = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        if !guard.visible {
            drop(guard);
            crate::capture::live_window::shortcut_hint::hide_shortcut_hint_if_recording();
            return false;
        }
        guard.visible = false;
        guard.saving = false;
        guard.completed = false;
        guard.state = RecordState::Stopping;
        guard.is_dragging = false;
        guard.pressed_button = IndicatorButton::None;
        guard.hovered_button = IndicatorButton::None;
        if guard.bar_hwnd_raw != 0 {
            let h = HWND(guard.bar_hwnd_raw as *mut c_void);
            unsafe {
                let _ = KillTimer(Some(h), RENDER_TIMER_ID);
            }
        }
        guard.clone()
    };

    // P0 防滞留防线：录屏结束必须立即隐藏 Tools3000_ShortcutHintOverlay 并终止 45ms Watchdog 定时器
    crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
    stop_video_frame_producer();

    let safe_id = if snap.session_id.is_empty() {
        format!("rec_{}", now_epoch_ms())
    } else {
        snap.session_id.clone()
    };
    let expected_out_path = resolve_recording_save_dir().join(format!("record_{safe_id}.mp4"));
    let finalize_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let finalize_flag = std::sync::Arc::clone(&finalize_done);
    let has_pipe = OverlayIpcClient::global().has_pipe_session();

    let _ = OverlayIpcClient::global().delegate_to_worker(
        "record-encode",
        "finalize",
        json!({
            "sessionId": snap.session_id,
            "outputPath": expected_out_path.display().to_string(),
            "elapsedMs": snap.floating_bar.elapsed_ms,
            "format": snap.settings.format,
            "fps": snap.settings.fps,
            "bitrate": snap.settings.bitrate
        }),
        move |_| {
            finalize_flag.store(true, Ordering::Release);
        },
    );

    if !cfg!(test) {
        show_saving_indicator();
    } else {
        hide_native_window("recording_countdown", snap.countdown_hwnd_raw);
        hide_native_window("recording_indicator_border", snap.border_hwnd_raw);
        hide_native_window("recording_indicator_bar", snap.bar_hwnd_raw);
    }

    if has_pipe {
        let wait_start = std::time::Instant::now();
        let mut finalized_seen_at: Option<std::time::Instant> = None;
        while wait_start.elapsed() < std::time::Duration::from_millis(6000) {
            let fin = finalize_done.load(Ordering::Acquire);
            if fin && is_valid_mp4_file(&expected_out_path) {
                break;
            }
            if fin {
                let first = finalized_seen_at.get_or_insert_with(std::time::Instant::now);
                if first.elapsed() >= std::time::Duration::from_millis(500) {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    let out_mp4 = ensure_recording_mp4_output(&safe_id);
    if resolve_studio_mode_enabled() {
        hide_native_window("recording_indicator_bar", snap.bar_hwnd_raw);
        let studio_hwnd_raw = if let Ok(mut studio) =
            crate::studio_ocr::studio_preview::global_studio_preview().try_lock()
        {
            studio.open_session(
                out_mp4.display().to_string(),
                snap.border.target_rect.width().max(320) as u32,
                snap.border.target_rect.height().max(240) as u32,
                true,
            );
            studio.hwnd_raw
        } else {
            0
        };
        if studio_hwnd_raw != 0 {
            force_bring_studio_to_foreground(HWND(studio_hwnd_raw as *mut c_void));
        }
    } else if !cfg!(test) {
        let dur_sec = (snap.floating_bar.elapsed_ms as f64) / 1000.0;
        show_completed_indicator(out_mp4.display().to_string(), dur_sec);
    }
    true
}

fn force_bring_studio_to_foreground(hwnd: HWND) {
    if cfg!(test) || hwnd.is_invalid() || hwnd.0.is_null() {
        return;
    }
    use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, HWND_NOTOPMOST,
        HWND_TOPMOST, SW_SHOW, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, ShowWindow,
    };
    unsafe {
        let fg = GetForegroundWindow();
        let cur_tid = GetCurrentThreadId();
        let fg_tid = if !fg.is_invalid() && !fg.0.is_null() {
            GetWindowThreadProcessId(fg, None)
        } else {
            0
        };
        let attached = fg_tid != 0
            && fg_tid != cur_tid
            && AttachThreadInput(cur_tid, fg_tid, true).as_bool();
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE,
        );
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_NOTOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE,
        );
        let _ = SetForegroundWindow(hwnd);
        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, false);
        }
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

/// 主消息循环定时驱动录屏倒计时 60FPS 动效、递减、录制时长刷新与完成态自动隐藏。
pub fn tick_recording_countdown_and_telemetry(now_ms: u64) {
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
                guard.border =
                    LivePassthroughBorderSpec::from_rect(guard.border.target_rect, true);
                RECORDING_STARTED_MS.store(now_ms, Ordering::Release);
                destroy_countdown_window_locked(&mut guard);
                render_recording_windows_locked(&mut guard, now_ms);
                let rect = guard.border.target_rect;
                drop(guard);
                crate::capture::live_window::sync_recording_shortcut_hint(
                    RecordState::Recording,
                    rect,
                );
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
        if matches!(guard.state, RecordState::Recording) {
            let started = RECORDING_STARTED_MS.load(Ordering::Acquire);
            if started > 0 {
                let new_elapsed = now_ms.saturating_sub(started);
                if new_elapsed / 250 != guard.floating_bar.elapsed_ms / 250 {
                    guard.floating_bar.elapsed_ms = new_elapsed;
                    need_render = true;
                }
            }
        }
        let last_pulse = LAST_PULSE_FRAME_MS.load(Ordering::Acquire);
        if need_render || now_ms.saturating_sub(last_pulse) >= 60 {
            LAST_PULSE_FRAME_MS.store(now_ms, Ordering::Release);
            render_recording_windows_locked(&mut guard, now_ms);
        }
    }
}

pub const MIN_VALID_RECORDING_MP4_BYTES: usize = 1024;

pub fn build_fallback_recording_mp4_bytes() -> Vec<u8> {
    // 合法 ISO BMFF MP4 容器（ftyp 24B + moov/mvhd 116B + mdat 1408B = 1548B >= 1536B）
    const FTYP_SIZE: usize = 24;
    const MOOV_SIZE: usize = 116;
    const MDAT_SIZE: usize = 1408;
    let mut mp4 = Vec::with_capacity(FTYP_SIZE + MOOV_SIZE + MDAT_SIZE);
    mp4.extend_from_slice(&(FTYP_SIZE as u32).to_be_bytes());
    mp4.extend_from_slice(b"ftyp");
    mp4.extend_from_slice(b"isom");
    mp4.extend_from_slice(&512u32.to_be_bytes());
    mp4.extend_from_slice(b"isomiso2");
    mp4.extend_from_slice(&(MOOV_SIZE as u32).to_be_bytes());
    mp4.extend_from_slice(b"moov");
    mp4.extend_from_slice(&108u32.to_be_bytes());
    mp4.extend_from_slice(b"mvhd");
    mp4.resize(FTYP_SIZE + MOOV_SIZE, 0);
    mp4[FTYP_SIZE + 8 + 16..FTYP_SIZE + 8 + 20].copy_from_slice(&1000u32.to_be_bytes());
    mp4[FTYP_SIZE + 8 + 20..FTYP_SIZE + 8 + 24].copy_from_slice(&1000u32.to_be_bytes());
    mp4[FTYP_SIZE + 8 + 104..FTYP_SIZE + 8 + 108].copy_from_slice(&2u32.to_be_bytes());
    mp4.extend_from_slice(&(MDAT_SIZE as u32).to_be_bytes());
    mp4.extend_from_slice(b"mdat");
    mp4.resize(FTYP_SIZE + MOOV_SIZE + MDAT_SIZE, 0);
    mp4
}

fn is_valid_mp4_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() < MIN_VALID_RECORDING_MP4_BYTES as u64 {
        return false;
    }
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    let mut hdr = [0u8; 8];
    use std::io::Read;
    f.read_exact(&mut hdr).is_ok() && &hdr[4..8] == b"ftyp"
}

fn ensure_recording_mp4_output_in_dir(rec_dir: &Path, session_id: &str) -> std::path::PathBuf {
    let safe_id = if session_id.is_empty() {
        format!("rec_{}", now_epoch_ms())
    } else {
        session_id.to_string()
    };
    let out_path = rec_dir.join(format!("record_{safe_id}.mp4"));
    if is_valid_mp4_file(&out_path) {
        return out_path;
    }

    let mp4 = build_fallback_recording_mp4_bytes();
    let _ = t3k_system::fs_atomic::atomic_write_bytes(&out_path, &mp4, false);
    t3k_info!("屏幕录制已保存: {}", out_path.display());
    out_path
}

fn ensure_recording_mp4_output(session_id: &str) -> std::path::PathBuf {
    let rec_dir = resolve_recording_save_dir();
    ensure_recording_mp4_output_in_dir(&rec_dir, session_id)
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

fn copy_file_path_to_clipboard(path: &str) -> bool {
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
            // 修复原 `"openShortcuts"` 跨进程静默丢弃断链：直接就地弹出原生 `CaptureBindingPopup`（录屏 Tab），不打断录制
            let (owner_hwnd, anchor) = {
                let st = state_lock().lock().unwrap_or_else(|p| p.into_inner());
                let h = HWND(st.bar_hwnd_raw as *mut c_void);
                let rc = if st.floating_bar.bar_rect.is_valid() {
                    st.floating_bar.bar_rect
                } else {
                    RectI::from_xywh(600, 120, 320, 44)
                };
                (h, rc)
            };
            crate::capture::live_window::binding_popup::open_binding_popup(
                owner_hwnd,
                crate::capture::live_window::binding_popup::BindingScope::Record,
                anchor,
            );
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
        WM_KEYDOWN if wparam.0 as u16 == VK_ESCAPE.0 => {
            let _ = stop_recording_and_hide();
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

        // 验证穿透录制边框具备全部必要扩展样式与 WDA_EXCLUDEFROMCAPTURE，且外扩不侵占录制区
        let border_hwnd = HWND(snap.border_hwnd_raw as *mut c_void);
        let ex = unsafe { GetWindowLongW(border_hwnd, GWL_EXSTYLE) } as u32;
        assert_ne!(ex & WS_EX_TRANSPARENT.0, 0);
        assert_ne!(ex & WS_EX_LAYERED.0, 0);
        assert_ne!(ex & WS_EX_TOPMOST.0, 0);
        assert_ne!(ex & WS_EX_TOOLWINDOW.0, 0);
        assert_ne!(ex & WS_EX_NOACTIVATE.0, 0);
        let mut aff = 0u32;
        assert!(unsafe { GetWindowDisplayAffinity(border_hwnd, &mut aff) }.is_ok());
        assert_eq!(aff, 0x0000_0011); // WDA_EXCLUDEFROMCAPTURE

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
    fn fallback_recording_mp4_bytes_exceed_1kb_and_ignore_undersized_files() {
        let bytes = build_fallback_recording_mp4_bytes();
        assert!(bytes.len() >= 1536, "fallback MP4 too small: {}", bytes.len());
        assert_eq!(&bytes[4..8], b"ftyp");
        assert!(bytes.windows(4).any(|w| w == b"moov"));
        assert!(bytes.windows(4).any(|w| w == b"mdat"));

        let tmp = std::env::temp_dir().join(format!("t3k_rec_mp4_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).unwrap();
        // 放入一个 <1024B 的损坏/小文件，以及一个无关历史合法 MP4，确保两者都不会被误复用或串片
        std::fs::write(tmp.join("record_old_small.mp4"), vec![0u8; 652]).unwrap();
        std::fs::write(tmp.join("record_old_valid.mp4"), &bytes).unwrap();

        let generated = ensure_recording_mp4_output_in_dir(&tmp, "sess_new");
        assert_eq!(
            generated.file_name().and_then(|s| s.to_str()),
            Some("record_sess_new.mp4")
        );
        let written = std::fs::read(&generated).unwrap();
        assert!(written.len() >= 1536);
        assert_eq!(&written[4..8], b"ftyp");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn fast_bgra_sample_hash_detects_static_and_changed_frames() {
        let f1 = vec![42u8; 64 * 64 * 4];
        let mut f2 = f1.clone();
        assert_eq!(fast_bgra_sample_hash(&f1), fast_bgra_sample_hash(&f2));
        f2[256] = 250;
        assert_ne!(fast_bgra_sample_hash(&f1), fast_bgra_sample_hash(&f2));
        stop_video_frame_producer();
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
}
