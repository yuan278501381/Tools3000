// ─────────────────────────────────────────────────────────────────────────────
// features/alt_drag.rs — Linux/macOS 风格 Alt+左键任意处拖动 & Alt+右键就近象限缩放
//                        支持最大化窗按光标比例原地还原不跳窗、支持与 SnapZones 联动吸附、
//                        所有实际窗口位置变更均在控制消息循环异步执行，绝不阻塞鼠标钩子
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::config::WindowKitConfig;
use crate::core::constants::{ALT_DRAG_MIN_WINDOW_HEIGHT, ALT_DRAG_MIN_WINDOW_WIDTH};
use crate::core::geometry::RectI;
use crate::core::win_utils::{
    enumerate_monitors, enumerate_user_windows, get_window_visual_rect, is_hung_window,
    is_manageable_window, rect_from_win32,
};
use crate::wk_debug;
use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetWindowLongPtrW, GetWindowRect, IsWindow, IsZoomed, SetForegroundWindow,
    SetWindowPos, ShowWindow, WindowFromPoint, GA_ROOT, GWL_STYLE, HWND_TOP, SWP_NOACTIVATE,
    SWP_NOSIZE, SWP_NOZORDER, SW_RESTORE, WS_THICKFRAME,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AltDragMode {
    Move,
    Resize {
        left_edge: bool,
        top_edge: bool,
    },
}

struct ActiveDragSession {
    target: HWND,
    mode: AltDragMode,
    start_cursor: (i32, i32),
    start_rect: RectI,
    visual_rect: RectI,
    edges: Vec<RectI>,
}

const SNAP_DISTANCE: i32 = 10;

fn snap_delta(frame: RectI, edges: &[RectI], mode: AltDragMode) -> (i32, i32) {
    let (left, right, top, bottom) = match mode {
        AltDragMode::Move => (true, true, true, true),
        AltDragMode::Resize { left_edge, top_edge } => {
            (left_edge, !left_edge, top_edge, !top_edge)
        }
    };
    let mut horizontal = None;
    let mut vertical = None;
    let consider = |best: &mut Option<i32>, distance: i32| {
        if distance.abs() <= SNAP_DISTANCE && distance.abs() < best.unwrap_or(i32::MAX).abs() {
            *best = Some(distance);
        }
    };
    for edge in edges {
        if frame.top <= edge.bottom && frame.bottom >= edge.top {
            for side in [edge.left, edge.right] {
                if left {
                    consider(&mut horizontal, side - frame.left);
                }
                if right {
                    consider(&mut horizontal, side - frame.right);
                }
            }
        }
        if frame.left <= edge.right && frame.right >= edge.left {
            for side in [edge.top, edge.bottom] {
                if top {
                    consider(&mut vertical, side - frame.top);
                }
                if bottom {
                    consider(&mut vertical, side - frame.bottom);
                }
            }
        }
    }
    (horizontal.unwrap_or(0), vertical.unwrap_or(0))
}

fn resized_rect(
    start: RectI,
    visual: RectI,
    edges: &[RectI],
    left_edge: bool,
    top_edge: bool,
    dx: i32,
    dy: i32,
) -> RectI {
    let resize = |mut rect: RectI, offset_x: i32, offset_y: i32| {
        if left_edge {
            rect.left += offset_x;
        } else {
            rect.right += offset_x;
        }
        if top_edge {
            rect.top += offset_y;
        } else {
            rect.bottom += offset_y;
        }
        rect
    };
    let limit = |delta: i32, available: i32, leading: bool| {
        if leading {
            delta.min(available)
        } else {
            delta.max(-available)
        }
    };
    let width = start.width() - ALT_DRAG_MIN_WINDOW_WIDTH;
    let height = start.height() - ALT_DRAG_MIN_WINDOW_HEIGHT;
    let raw_x = limit(dx, width, left_edge);
    let raw_y = limit(dy, height, top_edge);
    let mode = AltDragMode::Resize { left_edge, top_edge };
    let (snap_x, snap_y) = snap_delta(resize(visual, raw_x, raw_y), edges, mode);
    resize(
        start,
        if dx == raw_x { limit(dx + snap_x, width, left_edge) } else { raw_x },
        if dy == raw_y { limit(dy + snap_y, height, top_edge) } else { raw_y },
    )
}

pub struct AltDragManager {
    session: Option<ActiveDragSession>,
}

impl AltDragManager {
    pub fn new() -> Self {
        Self { session: None }
    }

    pub fn is_active(&self) -> bool {
        self.session.is_some()
    }

    /// 返回当前正在执行移动拖动的目标 HWND（用于与 SnapZones 实时联动吸附）
    pub fn active_move_hwnd(&self) -> Option<HWND> {
        self.session.as_ref().and_then(|s| {
            if matches!(s.mode, AltDragMode::Move) {
                Some(s.target)
            } else {
                None
            }
        })
    }

    /// 响应低级钩子转发的 Alt+左键 / Alt+右键 按下事件
    pub fn begin(
        &mut self,
        is_resize: bool,
        cursor_x: i32,
        cursor_y: i32,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) -> bool {
        self.session = None;
        if (!is_resize && !cfg.alt_drag.enable_move) || (is_resize && !cfg.alt_drag.enable_resize) {
            return false;
        }
        let child = unsafe {
            WindowFromPoint(POINT {
                x: cursor_x,
                y: cursor_y,
            })
        };
        if child.0.is_null() {
            return false;
        }
        let root = unsafe { GetAncestor(child, GA_ROOT) };
        let target = if root.0.is_null() { child } else { root };

        let excluded = cfg.combined_excluded_apps(&cfg.alt_drag.excluded_apps);
        if !is_manageable_window(target, false, &excluded) {
            return false;
        }

        // 若目标窗口处于最大化态，按光标在最大化宽度中的横向占比锚定还原，避免窗口瞬间跳离手下
        let mut pre_max_rect = RECT::default();
        let was_zoomed = unsafe { IsZoomed(target).as_bool() };
        if was_zoomed {
            unsafe {
                let _ = GetWindowRect(target, &mut pre_max_rect);
                let _ = ShowWindow(target, SW_RESTORE);
            }
        }
        unsafe {
            if cfg.alt_drag.bring_to_front {
                let _ = SetForegroundWindow(target);
            }
        }

        let mut rc = RECT::default();
        if unsafe { GetWindowRect(target, &mut rc) }.is_err() {
            return false;
        }
        let mut start_rect = rect_from_win32(rc);
        if !start_rect.is_valid() {
            return false;
        }

        if was_zoomed && !is_resize {
            let max_w = (pre_max_rect.right - pre_max_rect.left).max(1) as f64;
            let ratio_x = ((cursor_x - pre_max_rect.left) as f64 / max_w).clamp(0.15, 0.85);
            let new_left = cursor_x - ((start_rect.width() as f64) * ratio_x).round() as i32;
            let new_top = (cursor_y - 24).max(pre_max_rect.top);
            let shifted = RectI::from_xywh(new_left, new_top, start_rect.width(), start_rect.height());
            unsafe {
                let _ = SetWindowPos(
                    target,
                    HWND_TOP,
                    shifted.left,
                    shifted.top,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            start_rect = shifted;
        }

        let mode = if is_resize {
            // 仅对支持可调边框的窗口执行缩放
            let style = unsafe { GetWindowLongPtrW(target, GWL_STYLE) as u32 };
            if (style & WS_THICKFRAME.0) == 0 {
                return false;
            }
            let cx = start_rect.left + start_rect.width() / 2;
            let cy = start_rect.top + start_rect.height() / 2;
            AltDragMode::Resize {
                left_edge: cursor_x < cx,
                top_edge: cursor_y < cy,
            }
        } else {
            AltDragMode::Move
        };

        wk_debug!(
            trace_id,
            "altDrag",
            "begin mode={:?} hwnd=0x{:x} at ({},{})",
            mode,
            target.0 as isize,
            cursor_x,
            cursor_y
        );
        let visual_rect = get_window_visual_rect(target).unwrap_or(start_rect);
        let mut edges: Vec<_> = enumerate_monitors()
            .into_iter()
            .map(|monitor| monitor.work_rect)
            .collect();
        edges.extend(
            enumerate_user_windows(false, &excluded)
                .into_iter()
                .filter(|window| window.hwnd != target)
                .filter_map(|window| get_window_visual_rect(window.hwnd)),
        );
        self.session = Some(ActiveDragSession {
            visual_rect,
            edges,
            target,
            mode,
            start_cursor: (cursor_x, cursor_y),
            start_rect,
        });
        true
    }

    /// 处理合并后的鼠标移动位置
    pub fn update(&mut self, cursor_x: i32, cursor_y: i32) {
        let Some(sess) = self.session.as_ref() else {
            return;
        };
        if unsafe { !IsWindow(sess.target).as_bool() } || is_hung_window(sess.target) {
            self.session = None;
            return;
        }

        let dx = cursor_x - sess.start_cursor.0;
        let dy = cursor_y - sess.start_cursor.1;

        match sess.mode {
            AltDragMode::Move => {
                let visual = sess.visual_rect;
                let proposed = RectI::from_xywh(
                    visual.left + dx,
                    visual.top + dy,
                    visual.width(),
                    visual.height(),
                );
                let (snap_x, snap_y) = snap_delta(proposed, &sess.edges, sess.mode);
                let nx = sess.start_rect.left + dx + snap_x;
                let ny = sess.start_rect.top + dy + snap_y;
                unsafe {
                    let _ = SetWindowPos(
                        sess.target,
                        HWND_TOP,
                        nx,
                        ny,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            AltDragMode::Resize {
                left_edge,
                top_edge,
            } => {
                let rect = resized_rect(
                    sess.start_rect,
                    sess.visual_rect,
                    &sess.edges,
                    left_edge,
                    top_edge,
                    dx,
                    dy,
                );
                unsafe {
                    let _ = SetWindowPos(
                        sess.target,
                        HWND_TOP,
                        rect.left,
                        rect.top,
                        rect.width(),
                        rect.height(),
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    /// 结束拖动并返回被移动的窗口句柄（供 SnapZones 联动完成吸附）
    pub fn end(&mut self) -> Option<HWND> {
        self.session.take().and_then(|s| {
            if matches!(s.mode, AltDragMode::Move) {
                Some(s.target)
            } else {
                None
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_work_area_corner_on_negative_monitor() {
        let work = RectI::new(-1920, 0, 0, 1040);
        let frame = RectI::new(-1914, 550, -1200, 1049);
        assert_eq!(snap_delta(frame, &[work], AltDragMode::Move), (-6, -9));
    }

    #[test]
    fn nearest_adjacent_edge_wins_and_releases() {
        let edges = [RectI::new(208, 0, 400, 400), RectI::new(197, 0, 350, 400)];
        assert_eq!(snap_delta(RectI::new(20, 40, 200, 220), &edges, AltDragMode::Move), (-3, 0));
        assert_eq!(snap_delta(RectI::new(6, 40, 186, 220), &edges, AltDragMode::Move), (0, 0));
    }

    #[test]
    fn ignores_windows_outside_perpendicular_span() {
        let frame = RectI::new(0, 0, 100, 100);
        assert_eq!(snap_delta(frame, &[RectI::new(105, 250, 305, 450)], AltDragMode::Move), (0, 0));
    }

    #[test]
    fn resize_snaps_visual_corner_and_keeps_opposite_corner_fixed() {
        let start = RectI::new(-1800, 120, -1000, 600);
        let visual = RectI::new(-1792, 120, -1008, 592);
        let work = [RectI::new(-1920, 0, 0, 1040)];
        assert_eq!(
            resized_rect(start, visual, &work, true, true, -120, -110),
            RectI::new(-1928, 0, -1000, 600)
        );
        assert_eq!(
            resized_rect(start, visual, &work, false, false, 1000, 450),
            RectI::new(-1800, 120, 8, 1048)
        );
    }

    #[test]
    fn resize_ignores_aligned_fixed_edges_and_releases_beyond_threshold() {
        let start = RectI::new(0, 0, 400, 300);
        let edges = [RectI::new(0, 0, 1920, 1040), RectI::new(500, 0, 800, 600)];
        assert_eq!(
            resized_rect(start, start, &edges, false, true, 90, 50),
            RectI::new(0, 50, 500, 300)
        );
        assert_eq!(
            resized_rect(start, start, &edges, false, true, 111, 50),
            RectI::new(0, 50, 511, 300)
        );
    }

    #[test]
    fn resize_respects_minimum_even_when_snap_would_shrink_further() {
        let start = RectI::new(0, 0, 400, 300);
        let nearby = [RectI::new(235, 105, 600, 500)];
        assert_eq!(
            resized_rect(start, start, &nearby, true, false, 241, -201),
            RectI::new(240, 0, 400, 100)
        );
        let edges = [RectI::new(245, 95, 600, 500)];
        assert_eq!(
            resized_rect(start, start, &edges, true, false, 238, -198),
            RectI::new(240, 0, 400, 100)
        );
    }
}
