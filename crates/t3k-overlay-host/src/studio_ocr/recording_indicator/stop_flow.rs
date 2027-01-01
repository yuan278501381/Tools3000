//! 录屏会话快照、全异步停录/取消收尾、真实格式魔数校验与 `#565` 自动复制 (`stop_flow.rs`)。
//!
//! 严格根治 B2/B3/B5：
//! - 彻底消除主线程 6000ms 同步 `sleep` 与 1548B 假 MP4 生成器；
//! - 停录通过异步 `finalize` 回调 + `PostMessageW(WM_RECORDING_FINALIZE_DONE)` 回主 UI 线程分流；
//! - 无论停录还是取消，必向 P1 发送 `recording.stopped` (`{ "sessionId", "canceled" }`) 复位仲裁与热键；
//! - 严格按真实格式校验落盘产物（MP4 ftyp+moov/mdat >= 1024B、GIF `GIF8`、WebM EBML）；失败弹明确错误 Toast 绝不伪造文件；
//! - 按本次会话 `session_studio_mode && !is_gif` 进演播室（完全清理浮条并移出互斥锁外打开激活）；
//! - 直出完成按 `#565` `session_copy_to_clipboard` 写入标准 UTF-16 `CF_HDROP` 并弹反馈 Toast。

use std::ffi::c_void;
use std::io::Read;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde_json::json;
use t3k_capture_record::{RecordScopeMode, RecordState, StudioTimelineData};
use t3k_graphics::RectI;
use t3k_keycast::KeycastRect;
use t3k_logging::{t3k_info, t3k_warn};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{KillTimer, PostMessageW, WM_APP};

use crate::ipc_client::OverlayIpcClient;
use crate::native_win::{hide_native_window, query_primary_work_area};
use crate::overlay_i18n::OverlayI18n;
use crate::overlays::keycast_overlay::{global_keycast_overlay, query_active_monitor_work_area};
use crate::overlays::toast_and_queue::global_toast_overlay;

use super::capture_pump::{set_sync_start_ready, stop_video_frame_producer};
use super::countdown::destroy_countdown_window_locked;
use super::metrics::IndicatorButton;
use super::timeline_recorder::{
    stop_and_discard_timeline_recorder, stop_and_take_recorded_timeline,
};
use super::{
    RENDER_TIMER_ID, copy_file_path_to_clipboard, show_completed_indicator, show_saving_indicator,
    state_lock,
};

pub(crate) const WM_RECORDING_FINALIZE_DONE: u32 = WM_APP + 0x420;

/// MP4 最小合法有效字节门槛（与 `studio_preview` 全链路 `>= 1024B` 契约统一，杜绝空壳假 MP4）。
pub const MIN_VALID_REAL_MP4_BYTES: u64 = 1024;

/// 单次录屏会话不可变快照（由准备栏 / 快速全屏启动时一次写入，倒计时胶囊与停录终态 100% 同源消费）。
#[derive(Debug, Clone)]
pub struct RecordingSessionOptions {
    pub studio_mode: bool,
    pub format: String,
    pub output_path: String,
    pub zoom_mode: i32,
    pub typing_auto_zoom: bool,
    pub show_click_effects: bool,
    pub copy_to_clipboard: bool,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub include_keycast: bool,
    pub hide_desktop_icons: bool,
    pub hide_taskbar: bool,
    pub target_window_hwnd: usize,
    pub capture_mic: bool,
    pub capture_sys: bool,
}

impl Default for RecordingSessionOptions {
    fn default() -> Self {
        Self {
            studio_mode: crate::native_win::resolve_studio_mode_enabled(),
            format: "mp4".to_string(),
            output_path: String::new(),
            zoom_mode: 1,
            typing_auto_zoom: false,
            show_click_effects: false,
            copy_to_clipboard: true,
            fps: 30,
            bitrate_mbps: 8,
            include_keycast: false,
            hide_desktop_icons: false,
            hide_taskbar: false,
            target_window_hwnd: 0,
            capture_mic: false,
            capture_sys: true,
        }
    }
}

/// 异步停录终态回调载荷（由后台 worker 回调入队并通过 `WM_RECORDING_FINALIZE_DONE` 回到 UI 线程）。
#[derive(Debug, Clone)]
pub struct RecordingFinalizeOutcome {
    pub session_id: String,
    pub worker_ok: bool,
    pub output_path: String,
    pub format: String,
    pub studio_mode: bool,
    pub copy_to_clipboard: bool,
    pub zoom_mode: i32,
    pub typing_auto_zoom: bool,
    pub show_click_effects: bool,
    pub elapsed_ms: u64,
    pub width: u32,
    pub height: u32,
    pub error_message: String,
    pub timeline: StudioTimelineData,
}

static PENDING_FINALIZE_EVENTS: OnceLock<Mutex<Vec<RecordingFinalizeOutcome>>> = OnceLock::new();

fn pending_finalize_queue() -> &'static Mutex<Vec<RecordingFinalizeOutcome>> {
    PENDING_FINALIZE_EVENTS.get_or_init(|| Mutex::new(Vec::new()))
}

/// 终态分流结果（供业务流程与防回退单元测试断言）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordingStopResolution {
    OpenedStudio { path: String },
    CompletedDirect { path: String, copied_to_clipboard: bool },
    Failed { error: String },
}

/// 严格按目标格式校验落盘文件头与有效字节数（绝不伪造假 MP4）。
pub fn validate_recording_output_file(path: &Path, format: &str) -> Result<u64, String> {
    let meta = std::fs::metadata(path).map_err(|_| "output file missing".to_string())?;
    let len = meta.len();
    let fmt = format.trim().to_ascii_lowercase();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let eff = if !fmt.is_empty() { fmt } else { ext };

    let mut f = std::fs::File::open(path).map_err(|e| format!("cannot open output: {e}"))?;
    let mut head = [0u8; 64];
    let n = f.read(&mut head).unwrap_or(0);

    match eff.as_str() {
        "gif" => {
            if len < 64 || n < 6 || (&head[..6] != b"GIF87a" && &head[..6] != b"GIF89a") {
                return Err("invalid GIF header or empty output".to_string());
            }
            Ok(len)
        }
        "webm" | "vp9" => {
            if len < 512 || n < 4 || head[..4] != [0x1A, 0x45, 0xDF, 0xA3] {
                return Err("invalid WebM EBML header or empty output".to_string());
            }
            Ok(len)
        }
        _ => {
            if len < MIN_VALID_REAL_MP4_BYTES {
                return Err(format!(
                    "MP4 output too small ({len}B < {MIN_VALID_REAL_MP4_BYTES}B)"
                ));
            }
            if n < 8 || &head[4..8] != b"ftyp" {
                return Err("invalid MP4 ftyp header".to_string());
            }

            use std::io::{Seek, SeekFrom};
            const MAX_TOP_LEVEL_BOXES: usize = 4096;

            let mut pos: u64 = 0;
            let mut box_idx: usize = 0;
            let mut has_moov = false;
            let mut has_nonempty_mdat = false;

            while pos < len {
                if box_idx >= MAX_TOP_LEVEL_BOXES {
                    return Err("MP4 exceeded max top-level box count".to_string());
                }
                let Some(hdr_end) = pos.checked_add(8) else {
                    return Err("MP4 box header offset overflow".to_string());
                };
                if hdr_end > len {
                    return Err(format!(
                        "MP4 truncated box header at offset {pos} (len={len})"
                    ));
                }

                f.seek(SeekFrom::Start(pos))
                    .map_err(|e| format!("MP4 seek failed at {pos}: {e}"))?;
                let mut hdr = [0u8; 8];
                f.read_exact(&mut hdr)
                    .map_err(|e| format!("MP4 read box header failed at {pos}: {e}"))?;

                let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as u64;
                let fourcc = [hdr[4], hdr[5], hdr[6], hdr[7]];
                if box_idx == 0 && fourcc != *b"ftyp" {
                    return Err("first MP4 top-level box must be ftyp".to_string());
                }

                let (header_len, box_size) = if size32 == 0 {
                    (8u64, len.saturating_sub(pos))
                } else if size32 == 1 {
                    let Some(ext_end) = pos.checked_add(16) else {
                        return Err("MP4 extended box header overflow".to_string());
                    };
                    if ext_end > len {
                        return Err(format!(
                            "MP4 truncated 64-bit box header at offset {pos} (len={len})"
                        ));
                    }
                    let mut ext = [0u8; 8];
                    f.read_exact(&mut ext)
                        .map_err(|e| format!("MP4 read 64-bit box size failed at {pos}: {e}"))?;
                    (16u64, u64::from_be_bytes(ext))
                } else {
                    (8u64, size32)
                };

                if box_size < header_len {
                    return Err(format!(
                        "invalid MP4 box size {box_size} < {header_len} at offset {pos}"
                    ));
                }
                let Some(box_end) = pos.checked_add(box_size) else {
                    return Err("MP4 box end offset overflow".to_string());
                };
                if box_end > len {
                    return Err(format!(
                        "MP4 truncated box '{}{}{}{}' (end={box_end} > len={len})",
                        fourcc[0] as char,
                        fourcc[1] as char,
                        fourcc[2] as char,
                        fourcc[3] as char
                    ));
                }

                if fourcc == *b"moov" {
                    has_moov = true;
                } else if fourcc == *b"mdat" && box_size > header_len {
                    has_nonempty_mdat = true;
                }

                pos = box_end;
                box_idx += 1;
            }

            if !has_moov {
                return Err("MP4 missing moov box".to_string());
            }
            if !has_nonempty_mdat {
                return Err("MP4 missing non-empty mdat box".to_string());
            }
            Ok(len)
        }
    }
}

/// 联动 `KeycastHostOverlay` 设置或解除录屏选区停靠区。
pub fn sync_keycast_recording_docking(active: bool, rect: RectI) {
    if let Ok(mut kc) = global_keycast_overlay().try_lock() {
        let work = query_active_monitor_work_area(query_primary_work_area());
        let region = if active && rect.width() > 0 && rect.height() > 0 {
            Some(KeycastRect::new(rect.left, rect.top, rect.right, rect.bottom))
        } else {
            None
        };
        kc.set_docking_region(region, work);
    }
}

fn show_recording_toast(msg: &str) {
    if cfg!(test) || msg.trim().is_empty() {
        return;
    }
    if let Ok(mut toast) = global_toast_overlay().try_lock() {
        let work = query_active_monitor_work_area(query_primary_work_area());
        let _ = toast.show(msg, work);
    }
}

fn notify_host_recording_stopped(session_id: &str, canceled: bool) {
    if OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().notify_host(
            "recording.stopped",
            json!({
                "sessionId": session_id,
                "canceled": canceled
            }),
        );
    }
}

fn hide_all_indicator_windows_and_clear_state() {
    let (cd_raw, border_raw, bar_raw) = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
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
        (
            guard.countdown_hwnd_raw,
            guard.border_hwnd_raw,
            guard.bar_hwnd_raw,
        )
    };
    hide_native_window("recording_countdown", cd_raw);
    hide_native_window("recording_indicator_border", border_raw);
    hide_native_window("recording_indicator_bar", bar_raw);
    crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
}

/// 取消/异常退出当前录屏会话（含倒计时中按 Esc / 停止）：
/// - 发 `"abort"` 终止编码器；
/// - 必向 P1 发 `recording.stopped(canceled: true)` 复位仲裁与热键；
/// - 不落盘、不弹演播室、完整解除 Keycast 停靠与快捷键提示。
pub fn cancel_recording_and_hide() -> bool {
    let (was_visible, session_id) = {
        let guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        (guard.visible, guard.session_id.clone())
    };
    if !was_visible {
        crate::capture::live_window::shortcut_hint::hide_shortcut_hint_if_recording();
        return false;
    }

    set_sync_start_ready(true);
    stop_video_frame_producer();
    stop_and_discard_timeline_recorder();
    sync_keycast_recording_docking(false, RectI::default());
    hide_all_indicator_windows_and_clear_state();

    if !session_id.is_empty() && OverlayIpcClient::global().has_pipe_session() {
        let _ = OverlayIpcClient::global().delegate_to_worker(
            "record-encode",
            "abort",
            json!({ "sessionId": session_id }),
            |_| {},
        );
    }
    notify_host_recording_stopped(&session_id, true);
    true
}

/// 停录入口：
/// - 若仍在倒计时期间，自动走 `cancel_recording_and_hide()` 不保存、不弹演播室；
/// - 否则立刻冻结采集、收割 `StudioTimelineData`、切换轻量 `SAVING` 胶囊并全异步等待 P4 `finalize` 回调，
///   严禁阻塞主 UI 线程、严禁生成假 MP4。
pub fn stop_recording_and_hide() -> bool {
    let (was_visible, in_countdown, snap, bar_hwnd_raw) = {
        let mut guard = state_lock().lock().unwrap_or_else(|p| p.into_inner());
        if !guard.visible {
            drop(guard);
            crate::capture::live_window::shortcut_hint::hide_shortcut_hint_if_recording();
            return false;
        }
        if matches!(guard.state, RecordState::Countdown)
            || guard.floating_bar.countdown_remaining_sec > 0
        {
            drop(guard);
            return cancel_recording_and_hide();
        }
        if guard.saving || matches!(guard.state, RecordState::Stopping) {
            return true;
        }
        guard.state = RecordState::Stopping;
        guard.is_dragging = false;
        guard.pressed_button = IndicatorButton::None;
        guard.hovered_button = IndicatorButton::None;
        (true, false, guard.clone(), guard.bar_hwnd_raw)
    };
    if !was_visible || in_countdown {
        return false;
    }

    // 1. 立即原子冻结采集、收割时间轴事件轨、隐藏快捷键提示、解除 Keycast 停靠
    crate::capture::live_window::shortcut_hint::hide_shortcut_hint_window();
    stop_video_frame_producer();
    let recorded_timeline = stop_and_take_recorded_timeline(snap.floating_bar.elapsed_ms);
    sync_keycast_recording_docking(false, RectI::default());

    let safe_id = if snap.session_id.is_empty() {
        format!("rec_{}", crate::native_win::now_epoch_ms())
    } else {
        snap.session_id.clone()
    };
    let fmt_str = if snap.session_format.trim().is_empty() {
        snap.settings.format.clone()
    } else {
        snap.session_format.clone()
    };
    let fmt_ext = match fmt_str.trim().to_ascii_lowercase().as_str() {
        "gif" => "gif",
        "webm" => "webm",
        _ => "mp4",
    };
    let out_path = if !snap.session_output_path.trim().is_empty() {
        snap.session_output_path.clone()
    } else {
        crate::native_win::resolve_recording_save_dir()
            .join(format!("record_{safe_id}.{fmt_ext}"))
            .display()
            .to_string()
    };

    let has_pipe = OverlayIpcClient::global().has_pipe_session();
    if !has_pipe {
        // 无 IPC 管道（单元测试或独立离线环境）：不阻塞、直接走终态处理
        let outcome = RecordingFinalizeOutcome {
            session_id: safe_id,
            worker_ok: true,
            output_path: out_path,
            format: fmt_str,
            studio_mode: snap.session_studio_mode,
            copy_to_clipboard: snap.session_copy_to_clipboard,
            zoom_mode: snap.session_zoom_mode,
            typing_auto_zoom: snap.session_typing_auto_zoom,
            show_click_effects: snap.session_show_click_effects,
            elapsed_ms: snap.floating_bar.elapsed_ms,
            width: snap.border.target_rect.width().max(320) as u32,
            height: snap.border.target_rect.height().max(240) as u32,
            error_message: String::new(),
            timeline: recorded_timeline,
        };
        let _ = apply_recording_finalize_outcome(outcome);
        return true;
    }

    // 2. 切轻量 SAVING 胶囊（绝不阻塞 UI 消息泵）
    show_saving_indicator();

    // 3. 异步派发 `record-encode` `finalize`，回调通过自定义 PostMessageW 回到 UI 主线程
    let sid_cb = safe_id.clone();
    let out_cb = out_path.clone();
    let fmt_cb = fmt_str.clone();
    let studio_cb = snap.session_studio_mode;
    let copy_cb = snap.session_copy_to_clipboard;
    let zoom_mode_cb = snap.session_zoom_mode;
    let typing_auto_zoom_cb = snap.session_typing_auto_zoom;
    let show_click_effects_cb = snap.session_show_click_effects;
    let elapsed_cb = snap.floating_bar.elapsed_ms;
    let w_cb = snap.border.target_rect.width().max(320) as u32;
    let h_cb = snap.border.target_rect.height().max(240) as u32;

    let sent = OverlayIpcClient::global().delegate_to_worker(
        "record-encode",
        "finalize",
        json!({
            "sessionId": safe_id,
            "outputPath": out_path,
            "elapsedMs": snap.floating_bar.elapsed_ms,
            "format": fmt_str,
            "fps": snap.session_fps.max(15),
            "bitrate": snap.session_bitrate_mbps.max(2)
        }),
        move |resp| {
            let ok = resp
                .get("success")
                .and_then(|v| v.as_bool())
                .or_else(|| resp.get("ok").and_then(|v| v.as_bool()))
                .unwrap_or(false);
            let final_path = resp
                .get("outputPath")
                .and_then(|v| v.as_str())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&out_cb)
                .to_string();
            let err = resp
                .get("error")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let outcome = RecordingFinalizeOutcome {
                session_id: sid_cb,
                worker_ok: ok,
                output_path: final_path,
                format: fmt_cb,
                studio_mode: studio_cb,
                copy_to_clipboard: copy_cb,
                zoom_mode: zoom_mode_cb,
                typing_auto_zoom: typing_auto_zoom_cb,
                show_click_effects: show_click_effects_cb,
                elapsed_ms: elapsed_cb,
                width: w_cb,
                height: h_cb,
                error_message: err,
                timeline: recorded_timeline,
            };
            enqueue_finalize_outcome_and_post(outcome, bar_hwnd_raw);
        },
    );

    if sent == 0 {
        let outcome = RecordingFinalizeOutcome {
            session_id: safe_id,
            worker_ok: false,
            output_path: out_path,
            format: fmt_str,
            studio_mode: snap.session_studio_mode,
            copy_to_clipboard: snap.session_copy_to_clipboard,
            zoom_mode: snap.session_zoom_mode,
            typing_auto_zoom: snap.session_typing_auto_zoom,
            show_click_effects: snap.session_show_click_effects,
            elapsed_ms: snap.floating_bar.elapsed_ms,
            width: snap.border.target_rect.width().max(320) as u32,
            height: snap.border.target_rect.height().max(240) as u32,
            error_message: "Failed to dispatch record-encode finalize".to_string(),
            timeline: StudioTimelineData::default(),
        };
        let _ = apply_recording_finalize_outcome(outcome);
    }
    true
}

fn enqueue_finalize_outcome_and_post(outcome: RecordingFinalizeOutcome, bar_hwnd_raw: usize) {
    {
        let mut q = pending_finalize_queue()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        q.push(outcome);
    }
    if bar_hwnd_raw != 0 {
        unsafe {
            let _ = PostMessageW(
                Some(HWND(bar_hwnd_raw as *mut c_void)),
                WM_RECORDING_FINALIZE_DONE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    } else {
        crate::ipc_dispatch::wake_main_ui_thread();
    }
}

/// 在 UI 主线程排空异步 `finalize` 终态队列（由 `WM_RECORDING_FINALIZE_DONE` 与主循环共同驱动）。
pub fn drain_pending_recording_finalize_on_ui_thread() {
    let items: Vec<RecordingFinalizeOutcome> = {
        let mut q = pending_finalize_queue()
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if q.is_empty() {
            return;
        }
        std::mem::take(&mut *q)
    };
    for outcome in items {
        let _ = apply_recording_finalize_outcome(outcome);
    }
}

/// 执行停录终态分流（绝不写假 MP4；校验成功按本次会话 `studio_mode` 进演播室或直出+自动复制）。
pub fn apply_recording_finalize_outcome(
    outcome: RecordingFinalizeOutcome,
) -> RecordingStopResolution {
    // 1. 必向 P1 发送 `recording.stopped`，复位输入仲裁与全局热键
    notify_host_recording_stopped(&outcome.session_id, false);

    let i18n = OverlayI18n::global();
    let is_gif = outcome.format.eq_ignore_ascii_case("gif")
        || Path::new(&outcome.output_path)
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gif"));

    // 2. 校验真实文件（绝不伪造假 MP4）
    let validation = if !outcome.worker_ok && !outcome.error_message.trim().is_empty() {
        Err(outcome.error_message.clone())
    } else {
        validate_recording_output_file(Path::new(&outcome.output_path), &outcome.format)
    };

    match validation {
        Err(err) => {
            t3k_warn!(
                "录屏产物校验失败（绝不生成假 MP4）: session={}, path={}, err={}",
                outcome.session_id,
                outcome.output_path,
                err
            );
            hide_all_indicator_windows_and_clear_state();
            let toast_msg = i18n.tr(
                "录屏保存失败，未能生成有效视频文件",
                "Recording failed: no valid output file produced",
            );
            show_recording_toast(&toast_msg);
            RecordingStopResolution::Failed { error: err }
        }
        Ok(valid_bytes) => {
            t3k_info!(
                "录屏文件校验通过: session={}, path={}, bytes={}, studio_mode={}, is_gif={}",
                outcome.session_id,
                outcome.output_path,
                valid_bytes,
                outcome.studio_mode,
                is_gif
            );

            // 3. 演播室分流（非 GIF 且本次会话启用了演播室）
            if outcome.studio_mode && !is_gif {
                // 彻底清理 visible=false, saving=false, KillTimer(RENDER_TIMER_ID) 与全部指示窗
                hide_all_indicator_windows_and_clear_state();
                // 严禁持锁打开/激活演播室窗口（由 open_studio_session_with_options_unlocked 在锁外 ShowWindow + SetForegroundWindow）
                crate::studio_ocr::studio_preview::open_studio_session_with_options_unlocked(
                    outcome.output_path.clone(),
                    outcome.width,
                    outcome.height,
                    true,
                    Some(outcome.timeline),
                    Some(crate::studio_ocr::studio_preview::StudioSessionLaunchOverrides {
                        zoom_mode: outcome.zoom_mode,
                        typing_auto_zoom: outcome.typing_auto_zoom,
                        show_click_effects: outcome.show_click_effects,
                    }),
                );
                return RecordingStopResolution::OpenedStudio {
                    path: outcome.output_path,
                };
            }

            // 4. 直出模式（或 GIF）：展示完成态浮岛 + `#565` 自动复制标准 UTF-16 CF_HDROP
            let dur_sec = (outcome.elapsed_ms as f64) / 1000.0;
            let copied = if outcome.copy_to_clipboard {
                if cfg!(test) {
                    true
                } else {
                    copy_file_path_to_clipboard(&outcome.output_path)
                }
            } else {
                false
            };

            if !cfg!(test) {
                show_completed_indicator(outcome.output_path.clone(), dur_sec);
                if copied {
                    show_recording_toast(&i18n.tr(
                        "录屏已保存并复制文件到剪贴板",
                        "Recording saved & copied to clipboard",
                    ));
                }
            } else {
                hide_all_indicator_windows_and_clear_state();
            }

            RecordingStopResolution::CompletedDirect {
                path: outcome.output_path,
                copied_to_clipboard: copied,
            }
        }
    }
}

/// 更新 `RecordingIndicator` 会话快照（供 `start_recording_indicator_with_session` 调用）。
pub(super) fn apply_session_options_to_indicator(
    guard: &mut super::RecordingIndicator,
    opts: &RecordingSessionOptions,
    scope: RecordScopeMode,
) {
    guard.session_studio_mode = opts.studio_mode;
    guard.session_format = opts.format.clone();
    guard.session_output_path = opts.output_path.clone();
    guard.session_zoom_mode = opts.zoom_mode;
    guard.session_typing_auto_zoom = opts.typing_auto_zoom;
    guard.session_show_click_effects = opts.show_click_effects;
    guard.session_copy_to_clipboard = opts.copy_to_clipboard;
    guard.session_fps = opts.fps.clamp(15, 120);
    guard.session_bitrate_mbps = opts.bitrate_mbps.clamp(2, 60);
    guard.session_include_keycast = opts.include_keycast;
    guard.session_target_window_hwnd = opts.target_window_hwnd;
    guard.system_audio_active = opts.capture_sys;
    guard.microphone_active = opts.capture_mic;
    guard.floating_bar.keycast_enabled = opts.include_keycast;
    guard.window_capture_mode = matches!(scope, RecordScopeMode::Window);
    guard.settings.format = opts.format.clone();
    guard.settings.fps = opts.fps.clamp(15, 120);
    guard.settings.bitrate = opts.bitrate_mbps.clamp(2, 60);
    guard.settings.studio_mode = opts.studio_mode;
    guard.settings.capture_microphone = opts.capture_mic;
    guard.settings.capture_system_audio = opts.capture_sys;
}
