//! 手势轨迹浮层**局部最小包围盒**计算与 Windows 专注助手 / 任务栏 Z 序避让引擎。
//!
//! 架构红线（严禁违反）：
//! - **严禁创建虚拟全屏覆盖窗**：局部瞬态手势轨迹必须严格按当前活跃轨迹点集计算局部最小包围盒；
//! - 即便超长轨迹横跨整屏，也必须对虚拟屏与任意单块物理显示器执行 `>= 1px` 缩减避让
//!   （`compute_fullscreen_avoidance_span`），从物理几何上 100% 阻断 Windows Focus Assist
//!   （专注助手）与 `explorer.exe CRudeAppManager` 全屏独占误判；
//! - 完整支持负坐标副屏与混合 DPI，且严格钳位在虚拟屏边界内绝不越界。

use serde::{Deserialize, Serialize};

use crate::constants::DEFAULT_TRAIL_BOUNDS_PADDING_DP;
use crate::geometry::{ScreenRect, TrackPoint, clamp_gesture_dpi_scale};

/// 局部轨迹包围盒计算结果。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalTrailBounds {
    pub rect: ScreenRect,
    pub avoided_fullscreen: bool,
}

/// 虚拟屏显示拓扑几何快照。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DisplayTopologyGeometry {
    pub virtual_x: i32,
    pub virtual_y: i32,
    pub virtual_w: i32,
    pub virtual_h: i32,
}

/// 显示拓扑/DPI 变更时的无锁执行计划。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DisplayChangePlan {
    pub ignore_invalid_display: bool,
    pub geometry_changed: bool,
    pub need_window_reposition: bool,
    pub need_surface_release: bool,
    pub next_geometry: DisplayTopologyGeometry,
}

/// 全屏避让跨度计算：始终至少缩减 1px，彻底阻断全屏独占判定与 Focus Assist 误触发。
#[inline]
pub const fn compute_fullscreen_avoidance_span(raw_span: i32) -> i32 {
    if raw_span > 1 { raw_span - 1 } else { 1 }
}

/// 严格按活跃轨迹点计算**局部最小包围盒**（含描边/发光安全边距、负坐标虚拟屏钳位、
/// 以及与任意单屏/虚拟屏全尺寸重合时的 1px 专注助手避让）。
pub fn compute_local_trail_bounds(
    active_points: &[TrackPoint],
    virtual_screen: ScreenRect,
    monitors: &[ScreenRect],
    dpi_scale: f64,
    extra_padding_dp: f64,
) -> Option<LocalTrailBounds> {
    if active_points.is_empty() || !virtual_screen.is_valid() {
        return None;
    }
    let scale = clamp_gesture_dpi_scale(dpi_scale);
    let pad_dp = if extra_padding_dp.is_finite() && extra_padding_dp > 0.0 {
        extra_padding_dp
    } else {
        DEFAULT_TRAIL_BOUNDS_PADDING_DP
    };
    let pad_px = ((pad_dp * scale).ceil() as i32).max(4);

    let (mut min_x, mut max_x) = (active_points[0].x, active_points[0].x);
    let (mut min_y, mut max_y) = (active_points[0].y, active_points[0].y);
    for pt in &active_points[1..] {
        min_x = min_x.min(pt.x);
        max_x = max_x.max(pt.x);
        min_y = min_y.min(pt.y);
        max_y = max_y.max(pt.y);
    }

    // 1. 仅围绕活跃点集加安全边距，并严格钳位至虚拟屏矩形内（兼容负坐标，绝不越界）
    let mut left = min_x.saturating_sub(pad_px).clamp(virtual_screen.left, virtual_screen.right - 1);
    let mut top = min_y.saturating_sub(pad_px).clamp(virtual_screen.top, virtual_screen.bottom - 1);
    let mut right = max_x
        .saturating_add(pad_px)
        .saturating_add(1)
        .clamp(left + 1, virtual_screen.right);
    let mut bottom = max_y
        .saturating_add(pad_px)
        .saturating_add(1)
        .clamp(top + 1, virtual_screen.bottom);

    let mut avoided_fullscreen = false;

    // 2. 严禁退化为覆盖整个虚拟屏的全屏窗口
    let max_safe_vw = compute_fullscreen_avoidance_span(virtual_screen.width());
    let max_safe_vh = compute_fullscreen_avoidance_span(virtual_screen.height());
    if (right - left) >= virtual_screen.width() && (bottom - top) >= virtual_screen.height() {
        right = left + max_safe_vw;
        bottom = top + max_safe_vh;
        avoided_fullscreen = true;
    }

    // 3. 若局部包围盒恰好等于某单块物理显示器的完整矩形，同样主动退让 1px 防专注助手误判
    for mon in monitors {
        if !mon.is_valid() {
            continue;
        }
        let covers_mon = left <= mon.left
            && top <= mon.top
            && right >= mon.right
            && bottom >= mon.bottom
            && (right - left) == mon.width()
            && (bottom - top) == mon.height();
        if covers_mon {
            if right - left > 1 {
                right -= 1;
            }
            if bottom - top > 1 {
                bottom -= 1;
            }
            avoided_fullscreen = true;
        }
    }

    // 保底确保不越界且宽高均 >= 1
    left = left.clamp(virtual_screen.left, virtual_screen.right - 1);
    top = top.clamp(virtual_screen.top, virtual_screen.bottom - 1);
    right = right.clamp(left + 1, virtual_screen.right);
    bottom = bottom.clamp(top + 1, virtual_screen.bottom);

    Some(LocalTrailBounds {
        rect: ScreenRect::new(left, top, right, bottom),
        avoided_fullscreen,
    })
}

/// 绘制态单调只扩不缩的包围盒累加器（防画笔闪烁抽搐）。
#[inline]
pub fn grow_overlay_rect(current: ScreenRect, incoming: ScreenRect) -> ScreenRect {
    if !incoming.is_valid() {
        return current;
    }
    if !current.is_valid() {
        return incoming;
    }
    ScreenRect::new(
        current.left.min(incoming.left),
        current.top.min(incoming.top),
        current.right.max(incoming.right),
        current.bottom.max(incoming.bottom),
    )
}

/// 判定既有表面在面积倍率上限内是否可复用（防止上一笔超大画布拖垮短手势帧率）。
#[inline]
pub const fn overlay_can_reuse_surface(
    needed_w: i32,
    needed_h: i32,
    existing_w: i32,
    existing_h: i32,
    max_area_factor: i32,
) -> bool {
    if needed_w <= 0 || needed_h <= 0 || existing_w <= 0 || existing_h <= 0 || max_area_factor <= 0
    {
        return false;
    }
    let needed_area = (needed_w as i64) * (needed_h as i64);
    let existing_area = (existing_w as i64) * (existing_h as i64);
    existing_area <= needed_area * (max_area_factor as i64)
}

/// 规划 `WM_DISPLAYCHANGE` / `WM_DPICHANGED` 下的覆盖层拓扑同步（忽略 0x0 息屏拓扑）。
pub const fn plan_gesture_display_topology_update(
    raw_virtual_x: i32,
    raw_virtual_y: i32,
    raw_virtual_w: i32,
    raw_virtual_h: i32,
    current_geometry: DisplayTopologyGeometry,
    has_live_compositor_surface: bool,
    force_surface_reset: bool,
) -> DisplayChangePlan {
    if raw_virtual_w <= 0 || raw_virtual_h <= 0 {
        return DisplayChangePlan {
            ignore_invalid_display: true,
            geometry_changed: false,
            need_window_reposition: false,
            need_surface_release: false,
            next_geometry: current_geometry,
        };
    }
    let next = DisplayTopologyGeometry {
        virtual_x: raw_virtual_x,
        virtual_y: raw_virtual_y,
        virtual_w: compute_fullscreen_avoidance_span(raw_virtual_w),
        virtual_h: compute_fullscreen_avoidance_span(raw_virtual_h),
    };
    let changed = current_geometry.virtual_x != next.virtual_x
        || current_geometry.virtual_y != next.virtual_y
        || current_geometry.virtual_w != next.virtual_w
        || current_geometry.virtual_h != next.virtual_h;
    DisplayChangePlan {
        ignore_invalid_display: false,
        geometry_changed: changed,
        need_window_reposition: changed,
        need_surface_release: has_live_compositor_surface && (changed || force_surface_reset),
        next_geometry: next,
    }
}
