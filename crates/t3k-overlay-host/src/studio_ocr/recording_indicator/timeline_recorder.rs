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
    StudioClickEvent, StudioCursorKind, StudioCursorSample, StudioFocusEvent, StudioTimelineData,
};
use t3k_graphics::RectI;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, GUITHREADINFO, GetCursorInfo, GetCursorPos, GetForegroundWindow,
    GetGUIThreadInfo, GetWindowRect, GetWindowThreadProcessId, IDC_CROSS, IDC_HAND, IDC_IBEAM,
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

#[derive(Default)]
struct TypingFocusTracker {
    last_focus_ms: i64,
    last_x: f32,
    last_y: f32,
    last_hwnd: usize,
    prev_key_down: bool,
}

#[cfg(windows)]
fn is_any_typing_key_down() -> bool {
    // 轻量检测常用文本输入键（退格/制表/回车/空格/数字/字母/OEM 标点），零低级键盘钩子
    const RANGES: [(i32, i32); 5] = [
        (0x08, 0x09), // VK_BACK, VK_TAB
        (0x0D, 0x0D), // VK_RETURN
        (0x20, 0x20), // VK_SPACE
        (0x30, 0x5A), // 0-9, A-Z
        (0xBA, 0xE2), // OEM 符号键
    ];
    for (lo, hi) in RANGES {
        for vk in lo..=hi {
            if unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 } {
                return true;
            }
        }
    }
    false
}

#[cfg(windows)]
fn query_gui_focus_screen_point() -> Option<(POINT, usize)> {
    let fg = unsafe { GetForegroundWindow() };
    if fg.0.is_null() {
        return None;
    }
    let tid = unsafe { GetWindowThreadProcessId(fg, None) };
    if tid == 0 {
        return None;
    }
    let mut gti = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetGUIThreadInfo(tid, &mut gti) }.is_err() {
        return None;
    }
    if !gti.hwndCaret.0.is_null()
        && (gti.rcCaret.right > gti.rcCaret.left || gti.rcCaret.bottom > gti.rcCaret.top)
    {
        let mut pt = POINT {
            x: gti.rcCaret.left,
            y: gti.rcCaret.top.saturating_add((gti.rcCaret.bottom - gti.rcCaret.top) / 2),
        };
        if unsafe { ClientToScreen(gti.hwndCaret, &mut pt) }.as_bool() {
            return Some((pt, gti.hwndCaret.0 as usize));
        }
    }
    let focus_hwnd: HWND = if !gti.hwndFocus.0.is_null() {
        gti.hwndFocus
    } else {
        fg
    };
    let mut wr = RECT::default();
    if unsafe { GetWindowRect(focus_hwnd, &mut wr) }.is_ok()
        && wr.right > wr.left
        && wr.bottom > wr.top
    {
        let pt = POINT {
            x: wr.left + (wr.right - wr.left) / 2,
            y: wr.top + (wr.bottom - wr.top) / 2,
        };
        return Some((pt, focus_hwnd.0 as usize));
    }
    None
}

fn record_typing_focus_event(
    tl: &mut StudioTimelineData,
    region: RectI,
    pts_ms: i64,
    screen_pt: POINT,
    typing_edge_or_active: bool,
    focus_hwnd_raw: usize,
    tracker: &mut TypingFocusTracker,
) -> bool {
    if screen_pt.x < region.left
        || screen_pt.x > region.right
        || screen_pt.y < region.top
        || screen_pt.y > region.bottom
    {
        return false;
    }
    let rx = ((screen_pt.x - region.left) as f32).clamp(0.0, region.width().max(1) as f32);
    let ry = ((screen_pt.y - region.top) as f32).clamp(0.0, region.height().max(1) as f32);
    let hwnd_changed = focus_hwnd_raw != 0 && focus_hwnd_raw != tracker.last_hwnd;
    let moved_far = tracker.last_focus_ms <= 0
        || (rx - tracker.last_x).abs() >= 12.0
        || (ry - tracker.last_y).abs() >= 12.0;

    if !typing_edge_or_active && !hwnd_changed {
        return false;
    }
    // 节流：同一打字焦点每 280ms 最多记录一次；焦点切换或大幅位移允许在 140ms 后快速响应
    let min_interval_ms = if hwnd_changed || moved_far { 140 } else { 280 };
    if tracker.last_focus_ms > 0 && pts_ms - tracker.last_focus_ms < min_interval_ms {
        return false;
    }
    if tl.focus_events.len() >= 8_192 {
        return false;
    }
    tl.focus_events.push(StudioFocusEvent {
        pts_ms,
        x: rx,
        y: ry,
    });
    tl.duration_ms = tl.duration_ms.max(pts_ms);
    tracker.last_focus_ms = pts_ms;
    tracker.last_x = rx;
    tracker.last_y = ry;
    if focus_hwnd_raw != 0 {
        tracker.last_hwnd = focus_hwnd_raw;
    }
    true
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
            let mut focus_tracker = TypingFocusTracker::default();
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

                    // 轻量打字焦点采样：捕获 GetGUIThreadInfo 插入符 / 焦点控件坐标并写入 focus_events
                    let any_key_down = is_any_typing_key_down();
                    let key_edge = any_key_down && !focus_tracker.prev_key_down;
                    focus_tracker.prev_key_down = any_key_down;
                    if let Some((focus_pt, focus_hwnd_raw)) = query_gui_focus_screen_point()
                        && let Ok(mut tl) = data_t.lock()
                    {
                        let _ = record_typing_focus_event(
                            &mut tl,
                            region,
                            pts_ms,
                            focus_pt,
                            any_key_down || key_edge,
                            focus_hwnd_raw,
                            &mut focus_tracker,
                        );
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

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_capture_record::{
        AntiTopCropTier, StudioTimelineAnalyzer, resolve_safe_studio_crop_rect,
    };

    #[test]
    fn typing_focus_recorder_populates_focus_events_for_auto_zoom_and_anti_top_crop() {
        let region = RectI {
            left: 100,
            top: 50,
            right: 2020,
            bottom: 1130,
        };
        let mut tl = StudioTimelineData {
            source_width: 1920,
            source_height: 1080,
            fps: 60,
            duration_ms: 0,
            ..Default::default()
        };
        let mut tracker = TypingFocusTracker::default();

        // 1. 区域外焦点不写入
        assert!(!record_typing_focus_event(
            &mut tl,
            region,
            200,
            POINT { x: 20, y: 20 },
            true,
            0x1001,
            &mut tracker,
        ));
        assert!(tl.focus_events.is_empty());

        // 2. 顶部栏区域打字输入 -> 写入区域相对坐标 (300, 70)
        assert!(record_typing_focus_event(
            &mut tl,
            region,
            500,
            POINT { x: 400, y: 120 },
            true,
            0x1001,
            &mut tracker,
        ));
        // 节流窗口内不重复高频写入
        assert!(!record_typing_focus_event(
            &mut tl,
            region,
            550,
            POINT { x: 402, y: 121 },
            true,
            0x1001,
            &mut tracker,
        ));
        // 焦点控件切换且间隔 >=140ms -> 写入中上部输入框 (800, 200)
        assert!(record_typing_focus_event(
            &mut tl,
            region,
            4_500,
            POINT { x: 900, y: 250 },
            true,
            0x2002,
            &mut tracker,
        ));
        tl.duration_ms = 6_000;

        assert_eq!(tl.focus_events.len(), 2);
        assert!((tl.focus_events[0].x - 300.0).abs() < 1e-3);
        assert!((tl.focus_events[0].y - 70.0).abs() < 1e-3);
        assert!((tl.focus_events[1].x - 800.0).abs() < 1e-3);
        assert!((tl.focus_events[1].y - 200.0).abs() < 1e-3);

        // 3. 验证直连 StudioTimelineAnalyzer 打字聚焦自动运镜 + 4 档防顶部裁切全链路
        let segs =
            StudioTimelineAnalyzer::build_auto_zoom_segments_with_options(&tl, 2.0, true, 0.6);
        assert_eq!(segs.len(), 2);
        let (t1, cy1) = StudioTimelineAnalyzer::resolve_anti_top_crop_center_y(
            tl.focus_events[0].y,
            1080.0,
            segs[0].target_zoom,
        );
        assert_eq!(t1, AntiTopCropTier::TopBarLock);
        assert!((segs[0].focus_y - cy1).abs() < 1e-3);
        let crop1 =
            resolve_safe_studio_crop_rect(1920, 1080, segs[0].focus_x, segs[0].focus_y, segs[0].target_zoom);
        assert!((crop1.crop_y - 0.0).abs() < 1e-3);
    }
}
