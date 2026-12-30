//! 录屏期高频事件时间轴录制器 (`recording_indicator/timeline_recorder.rs`)。
//!
//! 1:1 对照 `main:StudioTimelineRecorder`：
//! - 零额外系统低级钩子：在独立轻量 ~60Hz 采样线程中通过 `GetCursorPos` + `GetAsyncKeyState` + `GetCursorInfo`
//!   捕获相对录制零点的鼠标轨迹 (`StudioCursorSample`)、左右键边沿点击 (`StudioClickEvent`) 与光标形态；
//! - 精确扣除暂停时长，停录时产出完整 `StudioTimelineData` 一并移交演播室，驱动自动运镜与点击波纹。

use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use t3k_capture_record::{
    StudioClickEvent, StudioCursorKind, StudioCursorSample, StudioTimelineData,
};
use t3k_graphics::RectI;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, GetCursorInfo, GetCursorPos, IDC_CROSS, IDC_HAND, IDC_IBEAM,
    LoadCursorW,
};

struct ActiveTimelineRecorder {
    stop: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    data: Arc<Mutex<StudioTimelineData>>,
    join: Option<std::thread::JoinHandle<()>>,
}

static TIMELINE_RECORDER: OnceLock<Mutex<Option<ActiveTimelineRecorder>>> = OnceLock::new();

fn recorder_slot() -> &'static Mutex<Option<ActiveTimelineRecorder>> {
    TIMELINE_RECORDER.get_or_init(|| Mutex::new(None))
}

#[cfg(windows)]
fn query_current_cursor_kind() -> StudioCursorKind {
    let mut ci = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetCursorInfo(&mut ci) }.is_err() {
        return StudioCursorKind::Arrow;
    }
    if (ci.flags.0 & CURSOR_SHOWING.0) == 0 {
        return StudioCursorKind::Hidden;
    }
    let h = ci.hCursor;
    unsafe {
        if LoadCursorW(None, IDC_IBEAM).is_ok_and(|c| c == h) {
            return StudioCursorKind::IBeam;
        }
        if LoadCursorW(None, IDC_HAND).is_ok_and(|c| c == h) {
            return StudioCursorKind::Hand;
        }
        if LoadCursorW(None, IDC_CROSS).is_ok_and(|c| c == h) {
            return StudioCursorKind::Cross;
        }
    }
    StudioCursorKind::Arrow
}

/// 启动录屏期高频鼠标/点击事件录制线程（零低级钩子，相对录制零点精准扣暂停时长）。
pub fn start_timeline_recorder(region: RectI, fps: u32) {
    stop_and_discard_timeline_recorder();
    let stop = Arc::new(AtomicBool::new(false));
    let paused = Arc::new(AtomicBool::new(false));
    let initial = StudioTimelineData {
        source_width: region.width().max(16) as u32,
        source_height: region.height().max(16) as u32,
        fps: fps.clamp(15, 120),
        duration_ms: 0,
        ..Default::default()
    };
    let data = Arc::new(Mutex::new(initial));

    if cfg!(test) {
        *recorder_slot().lock().unwrap_or_else(|p| p.into_inner()) = Some(ActiveTimelineRecorder {
            stop,
            paused,
            data,
            join: None,
        });
        return;
    }

    let stop_t = Arc::clone(&stop);
    let paused_t = Arc::clone(&paused);
    let data_t = Arc::clone(&data);
    let join = std::thread::Builder::new()
        .name("t3k-studio-timeline-rec".to_string())
        .spawn(move || {
            let mut active_elapsed = Duration::ZERO;
            let mut seg_start: Option<Instant> = Some(Instant::now());
            let mut prev_l_down = false;
            let mut prev_r_down = false;
            let mut last_x = f32::NAN;
            let mut last_y = f32::NAN;
            let mut last_sample_ms: i64 = -100;
            let step = Duration::from_millis(16); // ~62Hz
            let mut next_deadline = Instant::now();

            while !stop_t.load(Ordering::Acquire) {
                let is_paused = paused_t.load(Ordering::Acquire);
                if is_paused {
                    if let Some(s) = seg_start.take() {
                        active_elapsed += s.elapsed();
                    }
                    std::thread::sleep(Duration::from_millis(20));
                    next_deadline = Instant::now();
                    continue;
                }
                if seg_start.is_none() {
                    seg_start = Some(Instant::now());
                }

                let pts_ms = (active_elapsed
                    + seg_start.map(|s| s.elapsed()).unwrap_or(Duration::ZERO))
                    .as_millis() as i64;

                let mut pt = POINT::default();
                if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    let rx = (pt.x - region.left) as f32;
                    let ry = (pt.y - region.top) as f32;
                    let l_down =
                        unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 };
                    let r_down =
                        unsafe { (GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0 };
                    let l_edge = l_down && !prev_l_down;
                    let r_edge = r_down && !prev_r_down;
                    prev_l_down = l_down;
                    prev_r_down = r_down;

                    let inside = pt.x >= region.left
                        && pt.x <= region.right
                        && pt.y >= region.top
                        && pt.y <= region.bottom;
                    let moved = last_x.is_nan()
                        || (rx - last_x).abs() >= 1.0
                        || (ry - last_y).abs() >= 1.0;

                    if (moved || l_edge || r_edge || pts_ms - last_sample_ms >= 80)
                        && let Ok(mut tl) = data_t.lock()
                    {
                        let kind = query_current_cursor_kind();
                        if tl.cursor_samples.len() < 120_000 {
                            tl.cursor_samples.push(StudioCursorSample {
                                pts_ms,
                                x: rx.clamp(0.0, region.width().max(1) as f32),
                                y: ry.clamp(0.0, region.height().max(1) as f32),
                                kind,
                                left_down: l_down,
                                right_down: r_down,
                            });
                        }
                        if inside && (l_edge || r_edge) && tl.click_events.len() < 10_000 {
                            tl.click_events.push(StudioClickEvent {
                                pts_ms,
                                x: rx.clamp(0.0, region.width().max(1) as f32),
                                y: ry.clamp(0.0, region.height().max(1) as f32),
                                is_right: r_edge && !l_edge,
                            });
                        }
                        tl.duration_ms = tl.duration_ms.max(pts_ms);
                        last_x = rx;
                        last_y = ry;
                        last_sample_ms = pts_ms;
                    }
                }

                next_deadline += step;
                let now = Instant::now();
                if next_deadline > now {
                    std::thread::sleep(next_deadline - now);
                } else if now.saturating_duration_since(next_deadline) > step * 3 {
                    next_deadline = now;
                }
            }
        })
        .ok();

    *recorder_slot().lock().unwrap_or_else(|p| p.into_inner()) = Some(ActiveTimelineRecorder {
        stop,
        paused,
        data,
        join,
    });
}

/// 同步暂停/恢复态，确保事件轨零点精确扣除暂停时长。
pub fn set_timeline_recorder_paused(paused: bool) {
    if let Ok(slot) = recorder_slot().lock()
        && let Some(ref rec) = *slot
    {
        rec.paused.store(paused, Ordering::Release);
    }
}

/// 取消录屏时停止并丢弃事件轨。
pub fn stop_and_discard_timeline_recorder() {
    let handle = recorder_slot()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    if let Some(mut rec) = handle {
        rec.stop.store(true, Ordering::Release);
        if let Some(j) = rec.join.take() {
            let _ = j.join();
        }
    }
}

/// 停止事件轨录制并返回完整 `StudioTimelineData`（供演播室自动运镜与光标渲染使用）。
pub fn stop_and_take_recorded_timeline(fallback_elapsed_ms: u64) -> StudioTimelineData {
    let handle = recorder_slot()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take();
    let Some(mut rec) = handle else {
        return StudioTimelineData {
            duration_ms: fallback_elapsed_ms as i64,
            ..Default::default()
        };
    };
    rec.stop.store(true, Ordering::Release);
    if let Some(j) = rec.join.take() {
        let _ = j.join();
    }
    let mut tl = rec
        .data
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    if tl.duration_ms < fallback_elapsed_ms as i64 {
        tl.duration_ms = fallback_elapsed_ms as i64;
    }
    tl
}
