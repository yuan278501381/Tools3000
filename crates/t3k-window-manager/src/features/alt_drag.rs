// ─────────────────────────────────────────────────────────────────────────────
// features/alt_drag.rs — Alt+左键任意处拖动 & Alt+右键就近象限缩放
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::constants::{ALT_DRAG_MIN_WINDOW_HEIGHT, ALT_DRAG_MIN_WINDOW_WIDTH};
use crate::core::geometry::RectI;

#[cfg(feature = "windows-pal")]
use crate::core::config::WindowKitConfig;
#[cfg(feature = "windows-pal")]
use crate::core::win_utils::{
    enumerate_monitors, enumerate_user_windows, get_window_dpi, get_window_visual_rect,
    is_hung_window, is_manageable_window, rect_from_win32,
};
#[cfg(feature = "windows-pal")]
use crate::wk_debug;
#[cfg(feature = "windows-pal")]
use windows::Win32::Foundation::{HWND, POINT, RECT};
#[cfg(feature = "windows-pal")]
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

#[cfg(feature = "windows-pal")]
struct ActiveDragSession {
    target: HWND,
    mode: AltDragMode,
    start_cursor: (i32, i32),
    start_rect: RectI,
    visual_rect: RectI,
    edges: Vec<RectI>,
    snap_distance_px: i32,
}

/// 逻辑像素基准吸附半径（96 DPI 下为 10px，高分屏按显示器物理缩放比例自适应）
const SNAP_DISTANCE_DIP: i32 = 10;
const SNAP_DISTANCE_MIN_PX: i32 = 6;
const SNAP_DISTANCE_MAX_PX: i32 = 32;

/// 按显示器 DPI 将 10 DIP 换算为物理像素吸附阈值（100%->10px, 150%->15px, 200%->20px）
fn snap_distance_for_dpi(dpi: u32) -> i32 {
    let effective_dpi = dpi.clamp(72, 384) as f64;
    ((SNAP_DISTANCE_DIP as f64) * effective_dpi / 96.0)
        .round()
        .clamp(SNAP_DISTANCE_MIN_PX as f64, SNAP_DISTANCE_MAX_PX as f64) as i32
}

/// 按轴计算距离阈值内最近的工作区/可见窗口可视边缘偏移量（支持负坐标多屏与防累积漂移）
fn snap_delta_with_distance(
    frame: RectI,
    edges: &[RectI],
    mode: AltDragMode,
    snap_distance_px: i32,
) -> (i32, i32) {
    if snap_distance_px <= 0 || edges.is_empty() {
        return (0, 0);
    }
    let (left, right, top, bottom) = match mode {
        AltDragMode::Move => (true, true, true, true),
        AltDragMode::Resize {
            left_edge,
            top_edge,
        } => (left_edge, !left_edge, top_edge, !top_edge),
    };
    let mut horizontal: Option<i32> = None;
    let mut vertical: Option<i32> = None;
    let consider = |best: &mut Option<i32>, distance: i32| {
        if distance.abs() <= snap_distance_px && distance.abs() < best.unwrap_or(i32::MAX).abs() {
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

#[cfg(test)]
fn snap_delta(frame: RectI, edges: &[RectI], mode: AltDragMode) -> (i32, i32) {
    snap_delta_with_distance(frame, edges, mode, SNAP_DISTANCE_DIP)
}

#[allow(clippy::too_many_arguments)]
fn resized_rect_with_distance(
    start: RectI,
    visual: RectI,
    edges: &[RectI],
    left_edge: bool,
    top_edge: bool,
    dx: i32,
    dy: i32,
    snap_distance_px: i32,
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
    let mode = AltDragMode::Resize {
        left_edge,
        top_edge,
    };
    let (snap_x, snap_y) = snap_delta_with_distance(
        resize(visual, raw_x, raw_y),
        edges,
        mode,
        snap_distance_px,
    );
    resize(
        start,
        if dx == raw_x {
            limit(dx + snap_x, width, left_edge)
        } else {
            raw_x
        },
        if dy == raw_y {
            limit(dy + snap_y, height, top_edge)
        } else {
            raw_y
        },
    )
}

#[cfg(test)]
fn resized_rect(
    start: RectI,
    visual: RectI,
    edges: &[RectI],
    left_edge: bool,
    top_edge: bool,
    dx: i32,
    dy: i32,
) -> RectI {
    resized_rect_with_distance(
        start,
        visual,
        edges,
        left_edge,
        top_edge,
        dx,
        dy,
        SNAP_DISTANCE_DIP,
    )
}

#[cfg(feature = "windows-pal")]
pub struct AltDragManager {
    session: Option<ActiveDragSession>,
}

#[cfg(feature = "windows-pal")]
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
                    Some(HWND_TOP),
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
        let (edges, snap_distance_px) = if cfg.alt_drag.snap_to_edges {
            // enumerate_user_windows(false, ...) 已内置 DWMWA_CLOAKED 过滤（排除其他虚拟桌面与挂起 UWP 窗口）
            let mut collected: Vec<RectI> = enumerate_monitors()
                .into_iter()
                .map(|monitor| monitor.work_rect)
                .collect();
            collected.extend(
                enumerate_user_windows(false, &excluded)
                    .into_iter()
                    .filter(|window| window.hwnd != target)
                    .filter_map(|window| get_window_visual_rect(window.hwnd)),
            );
            (collected, snap_distance_for_dpi(get_window_dpi(target)))
        } else {
            (Vec::new(), 0)
        };
        self.session = Some(ActiveDragSession {
            target,
            mode,
            start_cursor: (cursor_x, cursor_y),
            start_rect,
            visual_rect,
            edges,
            snap_distance_px,
        });
        true
    }

    /// 处理合并后的鼠标移动位置
    pub fn update(&mut self, cursor_x: i32, cursor_y: i32) {
        let Some(sess) = self.session.as_ref() else {
            return;
        };
        if unsafe { !IsWindow(Some(sess.target)).as_bool() } || is_hung_window(sess.target) {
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
                let (snap_x, snap_y) = snap_delta_with_distance(
                    proposed,
                    &sess.edges,
                    sess.mode,
                    sess.snap_distance_px,
                );
                let nx = sess.start_rect.left + dx + snap_x;
                let ny = sess.start_rect.top + dy + snap_y;
                unsafe {
                    let _ = SetWindowPos(
                        sess.target,
                        Some(HWND_TOP),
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
                let rect = resized_rect_with_distance(
                    sess.start_rect,
                    sess.visual_rect,
                    &sess.edges,
                    left_edge,
                    top_edge,
                    dx,
                    dy,
                    sess.snap_distance_px,
                );

                unsafe {
                    let _ = SetWindowPos(
                        sess.target,
                        Some(HWND_TOP),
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

#[cfg(feature = "windows-pal")]
impl Default for AltDragManager {
    fn default() -> Self {
        Self::new()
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
        assert_eq!(
            snap_delta(RectI::new(20, 40, 200, 220), &edges, AltDragMode::Move),
            (-3, 0)
        );
        assert_eq!(
            snap_delta(RectI::new(6, 40, 186, 220), &edges, AltDragMode::Move),
            (0, 0)
        );
    }

    #[test]
    fn ignores_windows_outside_perpendicular_span() {
        let frame = RectI::new(0, 0, 100, 100);
        assert_eq!(
            snap_delta(frame, &[RectI::new(105, 250, 305, 450)], AltDragMode::Move),
            (0, 0)
        );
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

    #[test]
    fn snap_distance_scales_with_high_dpi_and_respects_disabled_threshold() {
        assert_eq!(snap_distance_for_dpi(96), 10);
        assert_eq!(snap_distance_for_dpi(144), 15);
        assert_eq!(snap_distance_for_dpi(192), 20);
        assert_eq!(snap_distance_for_dpi(288), 30);

        let work = [RectI::new(0, 0, 3840, 2080)];
        let frame_4k = RectI::new(16, 100, 1216, 900);
        // 100% DPI (10px) 下 16px 不吸附；200% DPI (20px) 下 16px 吸附到左边缘
        assert_eq!(
            snap_delta_with_distance(frame_4k, &work, AltDragMode::Move, snap_distance_for_dpi(96)),
            (0, 0)
        );
        assert_eq!(
            snap_delta_with_distance(frame_4k, &work, AltDragMode::Move, snap_distance_for_dpi(192)),
            (-16, 0)
        );
        // 关闭吸附（snap_distance_px = 0）时强制零偏移
        assert_eq!(
            snap_delta_with_distance(RectI::new(5, 5, 500, 500), &work, AltDragMode::Move, 0),
            (0, 0)
        );
    }
}
