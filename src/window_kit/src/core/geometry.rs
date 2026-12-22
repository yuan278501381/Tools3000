// ─────────────────────────────────────────────────────────────────────────────
// core/geometry.rs — 纯数学窗口几何引擎（网格/画布分区求解、多区合并、
//                    边缘多区命中、DWM 隐形边框补偿、跨屏等比换算、离屏救援）
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::constants::{
    SNAP_MULTI_ZONE_EDGE_THRESHOLD_PX, STRICT_ZONE_MATCH_MAX_EDGE_DIFF_PX,
    STRICT_ZONE_MATCH_MIN_IOU,
};
use crate::core::json::JsonValue;

/// 零 panic `f32` 有限值钳制（单一事实源）：
/// - 处理 `NaN` / `±INFINITY`：`-∞` 与 `NaN` 收敛到安全下界，`+∞` 收敛到安全上界；
/// - 处理上下界反转（`hi < lo`）或非有限边界：自动收敛到安全下界，永不触发 Rust `clamp` panic。
#[inline]
pub fn clamp_finite_f32(v: f32, lo: f32, hi: f32) -> f32 {
    let safe_lo = if lo.is_finite() {
        lo
    } else if hi.is_finite() {
        hi
    } else {
        0.0
    };
    let safe_hi = if hi.is_finite() && hi >= safe_lo {
        hi
    } else {
        safe_lo
    };
    if !v.is_finite() {
        return if v.is_infinite() && v.is_sign_positive() {
            safe_hi
        } else {
            safe_lo
        };
    }
    if v < safe_lo {
        safe_lo
    } else if v > safe_hi {
        safe_hi
    } else {
        v
    }
}

/// 零 panic `f64` 有限值钳制（单一事实源）：
/// - 处理 `NaN` / `±INFINITY` 与 `hi < lo` 上下界反转，输出恒为有限值且永不 panic。
#[inline]
pub fn clamp_finite_f64(v: f64, lo: f64, hi: f64) -> f64 {
    let safe_lo = if lo.is_finite() {
        lo
    } else if hi.is_finite() {
        hi
    } else {
        0.0
    };
    let safe_hi = if hi.is_finite() && hi >= safe_lo {
        hi
    } else {
        safe_lo
    };
    if !v.is_finite() {
        return if v.is_infinite() && v.is_sign_positive() {
            safe_hi
        } else {
            safe_lo
        };
    }
    if v < safe_lo {
        safe_lo
    } else if v > safe_hi {
        safe_hi
    } else {
        v
    }
}

/// 零 panic `i32` 安全钳制（单一事实源）：当 `hi < lo` 时自动收敛到 `lo`，永不触发 `min > max` panic。
#[inline]
pub const fn clamp_i32_safe(v: i32, lo: i32, hi: i32) -> i32 {
    if hi < lo {
        return lo;
    }
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

/// 将单个轴上的归一化起点与尺寸收敛至数学闭合不变量区间：
/// - `0.0 <= origin <= 1.0 - min_sz`
/// - `min_sz <= span <= 1.0 - origin`
/// - `origin + span <= 1.0`
/// 同时防御 IEEE 754 `f32` 1-ULP 舍入（例如 `min_sz = 0.03` 时 `1.0 - (1.0 - 0.03) < 0.03`）。
#[inline]
fn normalize_axis_span_f32(raw_origin: f32, raw_span: f32, min_sz: f32) -> (f32, f32) {
    let max_origin = clamp_finite_f32(1.0 - min_sz, 0.0, 1.0);
    let mut origin = clamp_finite_f32(raw_origin, 0.0, max_origin);
    if 1.0 - origin < min_sz && origin > 0.0 {
        origin = f32::from_bits(origin.to_bits().saturating_sub(1)).max(0.0);
    }
    let max_span = clamp_finite_f32(1.0 - origin, 0.0, 1.0);
    let eff_min = min_sz.min(max_span);
    let span = clamp_finite_f32(raw_span, eff_min, max_span);
    (origin, span)
}

/// 纯函数：计算窗口矩形 `wr` 相对显示器工作区 `work` 的归一化投影 `(nx, ny, nw, nh)`。
///
/// 数学不变量（对任意合法/退化/溢出/负坐标输入均 100% 成立且零 panic）：
/// - `0.0 <= nx <= 1.0 - clamped_min`、`0.0 <= ny <= 1.0 - clamped_min`
/// - `clamped_min <= nw <= 1.0 - nx`、`clamped_min <= nh <= 1.0 - ny`
/// - `nx + nw <= 1.0`、`ny + nh <= 1.0`
pub fn compute_normalized_window_rect(wr: RectI, work: RectI, min_size: f32) -> (f32, f32, f32, f32) {
    let min_sz = clamp_finite_f32(min_size, 0.0, 1.0);
    if !work.is_valid() {
        return (0.0, 0.0, 1.0, 1.0);
    }
    let ww = (work.right as i64 - work.left as i64).max(1) as f64;
    let wh = (work.bottom as i64 - work.top as i64).max(1) as f64;
    let raw_x = ((wr.left as i64 - work.left as i64) as f64 / ww) as f32;
    let raw_y = ((wr.top as i64 - work.top as i64) as f64 / wh) as f32;
    let raw_w = ((wr.right as i64 - wr.left as i64).max(0) as f64 / ww) as f32;
    let raw_h = ((wr.bottom as i64 - wr.top as i64).max(0) as f64 / wh) as f32;

    let (nx, nw) = normalize_axis_span_f32(raw_x, raw_w, min_sz);
    let (ny, nh) = normalize_axis_span_f32(raw_y, raw_h, min_sz);
    (nx, ny, nw, nh)
}

/// 物理像素矩形（左闭右开，与 Win32 RECT 完全一致）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RectI {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RectI {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn from_xywh(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self {
            left: x,
            top: y,
            right: x + w,
            bottom: y + h,
        }
    }

    pub const fn width(&self) -> i32 {
        self.right - self.left
    }

    pub const fn height(&self) -> i32 {
        self.bottom - self.top
    }

    pub const fn is_valid(&self) -> bool {
        self.right > self.left && self.bottom > self.top
    }

    pub const fn contains_point(&self, x: i32, y: i32) -> bool {
        x >= self.left && x < self.right && y >= self.top && y < self.bottom
    }

    pub fn intersect(&self, other: &RectI) -> Option<RectI> {
        let r = RectI {
            left: self.left.max(other.left),
            top: self.top.max(other.top),
            right: self.right.min(other.right),
            bottom: self.bottom.min(other.bottom),
        };
        if r.is_valid() {
            Some(r)
        } else {
            None
        }
    }

    pub fn union(&self, other: &RectI) -> RectI {
        RectI {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }

    pub fn area(&self) -> i64 {
        if !self.is_valid() {
            0
        } else {
            (self.width() as i64) * (self.height() as i64)
        }
    }

    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonValue::object();
        obj.insert("left", JsonValue::from_i32(self.left));
        obj.insert("top", JsonValue::from_i32(self.top));
        obj.insert("right", JsonValue::from_i32(self.right));
        obj.insert("bottom", JsonValue::from_i32(self.bottom));
        obj.insert("x", JsonValue::from_i32(self.left));
        obj.insert("y", JsonValue::from_i32(self.top));
        obj.insert("w", JsonValue::from_i32(self.width()));
        obj.insert("h", JsonValue::from_i32(self.height()));
        obj.insert("width", JsonValue::from_i32(self.width()));
        obj.insert("height", JsonValue::from_i32(self.height()));
        obj
    }

    pub fn from_json(v: &JsonValue) -> Option<Self> {
        let left = v.get("left").or_else(|| v.get("x"))?.as_i32()?;
        let top = v.get("top").or_else(|| v.get("y"))?.as_i32()?;
        let right = if let Some(r) = v.get("right").and_then(|x| x.as_i32()) {
            r
        } else {
            left + v.get("width").or_else(|| v.get("w"))?.as_i32()?
        };
        let bottom = if let Some(b) = v.get("bottom").and_then(|x| x.as_i32()) {
            b
        } else {
            top + v.get("height").or_else(|| v.get("h"))?.as_i32()?
        };
        Some(RectI {
            left,
            top,
            right,
            bottom,
        })
    }
}

/// 画布模式归一化分区（0.0..=1.0 相对显示器工作区比例）
#[derive(Debug, Clone, PartialEq)]
pub struct NormalizedZone {
    pub index: usize,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// 求解后的具体物理像素分区
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedZone {
    pub index: usize,
    pub rect: RectI,
}

/// 网格布局求解器（支持非均匀行列权重、单元格合并 cell_child_map 与统一间距 gap）
pub fn resolve_grid_zones(
    work_area: RectI,
    rows: usize,
    columns: usize,
    row_weights: &[f64],
    col_weights: &[f64],
    cell_child_map: &[Vec<usize>],
    gap: i32,
) -> Vec<ResolvedZone> {
    if !work_area.is_valid() || rows == 0 || columns == 0 {
        return Vec::new();
    }
    let gap = gap.max(0);
    let inner_left = work_area.left + gap;
    let inner_top = work_area.top + gap;
    let usable_w = (work_area.width() - gap * (columns as i32 + 1)).max(columns as i32);
    let usable_h = (work_area.height() - gap * (rows as i32 + 1)).max(rows as i32);

    let col_spans = split_weighted_spans(usable_w, columns, col_weights);
    let row_spans = split_weighted_spans(usable_h, rows, row_weights);

    // 计算每个格子独立像素边界
    let mut col_bounds = Vec::with_capacity(columns);
    let mut cx = inner_left;
    for w in col_spans {
        col_bounds.push((cx, cx + w));
        cx += w + gap;
    }

    let mut row_bounds = Vec::with_capacity(rows);
    let mut cy = inner_top;
    for h in row_spans {
        row_bounds.push((cy, cy + h));
        cy += h + gap;
    }

    // 根据 cell_child_map 聚合同一 zone index 所跨越的全部格子外接矩形
    let mut max_zone_idx: Option<usize> = None;
    let mut zone_rects: Vec<Option<RectI>> = Vec::new();

    for r in 0..rows {
        for c in 0..columns {
            let zone_idx = cell_child_map
                .get(r)
                .and_then(|row| row.get(c))
                .copied()
                .unwrap_or(r * columns + c);
            if zone_idx >= zone_rects.len() {
                zone_rects.resize(zone_idx + 1, None);
            }
            max_zone_idx = Some(max_zone_idx.map_or(zone_idx, |m| m.max(zone_idx)));

            let cell_rect = RectI::new(
                col_bounds[c].0,
                row_bounds[r].0,
                col_bounds[c].1,
                row_bounds[r].1,
            );
            zone_rects[zone_idx] = Some(match zone_rects[zone_idx] {
                Some(existing) => existing.union(&cell_rect),
                None => cell_rect,
            });
        }
    }

    let mut result = Vec::new();
    for (idx, maybe_rect) in zone_rects.into_iter().enumerate() {
        if let Some(rect) = maybe_rect {
            if rect.is_valid() {
                result.push(ResolvedZone { index: idx, rect });
            }
        }
    }
    result
}

/// 画布布局求解器（按 0..=1 归一化比例映射至工作区，并应用半间隙内缩以保障相邻分区间距一致）
pub fn resolve_canvas_zones(
    work_area: RectI,
    zones: &[NormalizedZone],
    gap: i32,
) -> Vec<ResolvedZone> {
    if !work_area.is_valid() {
        return Vec::new();
    }
    let gap = gap.max(0);
    let half_gap = gap / 2;
    let w = work_area.width() as f64;
    let h = work_area.height() as f64;

    let mut out = Vec::with_capacity(zones.len());
    for (seq, z) in zones.iter().enumerate() {
        let nx = clamp_finite_f64(z.x, 0.0, 0.99);
        let ny = clamp_finite_f64(z.y, 0.0, 0.99);
        let max_w = clamp_finite_f64(1.0 - nx, 0.01, 1.0);
        let max_h = clamp_finite_f64(1.0 - ny, 0.01, 1.0);
        let nw = clamp_finite_f64(z.width, 0.01, max_w);
        let nh = clamp_finite_f64(z.height, 0.01, max_h);

        let raw_left = work_area.left + (nx * w).round() as i32;
        let raw_top = work_area.top + (ny * h).round() as i32;
        let raw_right = work_area.left + ((nx + nw) * w).round() as i32;
        let raw_bottom = work_area.top + ((ny + nh) * h).round() as i32;

        // 贴边采用完整 gap，内部相接边各退 half_gap，保证相邻分区之间间距精确等于 gap
        let inset_l = if nx <= 0.001 { gap } else { half_gap };
        let inset_t = if ny <= 0.001 { gap } else { half_gap };
        let inset_r = if nx + nw >= 0.999 { gap } else { gap - half_gap };
        let inset_b = if ny + nh >= 0.999 { gap } else { gap - half_gap };

        let rect = RectI::new(
            (raw_left + inset_l).min(raw_right - 1),
            (raw_top + inset_t).min(raw_bottom - 1),
            (raw_right - inset_r).max(raw_left + 1),
            (raw_bottom - inset_b).max(raw_top + 1),
        );
        if rect.is_valid() {
            out.push(ResolvedZone {
                index: if z.index == 0 && seq > 0 { seq } else { z.index },
                rect,
            });
        }
    }
    out
}

/// 将多个分区索引合并为外接并集矩形（跨区合并停靠）
pub fn merge_zone_rects(zones: &[ResolvedZone], indices: &[usize]) -> Option<RectI> {
    let mut acc: Option<RectI> = None;
    for &idx in indices {
        if let Some(z) = zones.iter().find(|z| z.index == idx) {
            acc = Some(match acc {
                Some(r) => r.union(&z.rect),
                None => z.rect,
            });
        }
    }
    acc
}

/// 根据鼠标位置检测命中的分区集合：
/// - 正常情况返回包含光标的单个分区；
/// - 当 allow_multi_span 为真且光标落在多个分区之间的缝隙/边界附近（<= threshold px）时，自动合并返回所有邻接分区索引！
pub fn hit_test_zones(
    zones: &[ResolvedZone],
    cursor_x: i32,
    cursor_y: i32,
    allow_multi_span: bool,
    edge_threshold_px: i32,
) -> Vec<usize> {
    if zones.is_empty() {
        return Vec::new();
    }

    if allow_multi_span {
        let threshold = edge_threshold_px.max(4);
        let expanded_hits: Vec<usize> = zones
            .iter()
            .filter(|z| {
                cursor_x >= z.rect.left - threshold
                    && cursor_x <= z.rect.right + threshold
                    && cursor_y >= z.rect.top - threshold
                    && cursor_y <= z.rect.bottom + threshold
            })
            .map(|z| z.index)
            .collect();
        if expanded_hits.len() >= 2 {
            return expanded_hits;
        }
    }

    // 优先精确命中包含光标的最小面积分区（兼容画布重叠分区）
    let mut exact_hits: Vec<&ResolvedZone> = zones
        .iter()
        .filter(|z| z.rect.contains_point(cursor_x, cursor_y))
        .collect();
    if !exact_hits.is_empty() {
        exact_hits.sort_by_key(|z| z.rect.area());
        return vec![exact_hits[0].index];
    }

    // 若光标正好落在 gap 缝隙内，但 allow_multi_span 关闭，回退至中心距离最近的分区
    let mut best: Option<(i64, usize)> = None;
    for z in zones {
        let clamped_x = clamp_i32_safe(cursor_x, z.rect.left, z.rect.right);
        let clamped_y = clamp_i32_safe(cursor_y, z.rect.top, z.rect.bottom);
        let dx = (cursor_x - clamped_x) as i64;
        let dy = (cursor_y - clamped_y) as i64;
        let dist2 = dx * dx + dy * dy;
        let max_snap = (SNAP_MULTI_ZONE_EDGE_THRESHOLD_PX as i64) * (SNAP_MULTI_ZONE_EDGE_THRESHOLD_PX as i64) * 4;
        if dist2 <= max_snap {
            if best.map_or(true, |(b_d, _)| dist2 < b_d) {
                best = Some((dist2, z.index));
            }
        }
    }
    best.map(|(_, idx)| vec![idx]).unwrap_or_default()
}

/// DWM 隐形阴影边框精确补偿：
/// 已知目标可视区域 desired_visible、当前窗口外框 window_rect 与 DWM 可视边框 extended_frame_bounds，
/// 计算传给 SetWindowPos 的实际窗口矩形，实现零缝隙贴齐！
pub fn compensate_dwm_frame_bounds(
    desired_visible: RectI,
    window_rect: RectI,
    extended_frame_bounds: RectI,
) -> RectI {
    // 隐形边框在各方向的侵入量（Win10/11 通常左右下各约 7px*DPI，顶边 0px）
    let margin_left = (extended_frame_bounds.left - window_rect.left).clamp(-32, 64);
    let margin_top = (extended_frame_bounds.top - window_rect.top).clamp(-32, 64);
    let margin_right = (window_rect.right - extended_frame_bounds.right).clamp(-32, 64);
    let margin_bottom = (window_rect.bottom - extended_frame_bounds.bottom).clamp(-32, 64);

    RectI::new(
        desired_visible.left - margin_left,
        desired_visible.top - margin_top,
        desired_visible.right + margin_right,
        desired_visible.bottom + margin_bottom,
    )
}

/// 跨显示器等比迁移计算（妥善处理混合 DPI 与不同长宽比，结果强制约束在目标工作区内）
pub fn transform_rect_between_monitors(
    src_window: RectI,
    src_work: RectI,
    dst_work: RectI,
    keep_proportional: bool,
) -> RectI {
    if !src_work.is_valid() || !dst_work.is_valid() {
        return src_window;
    }

    let rel_x = (src_window.left - src_work.left) as f64 / (src_work.width() as f64);
    let rel_y = (src_window.top - src_work.top) as f64 / (src_work.height() as f64);

    let (new_w, new_h) = if keep_proportional {
        let rel_w = (src_window.width() as f64) / (src_work.width() as f64);
        let rel_h = (src_window.height() as f64) / (src_work.height() as f64);
        (
            clamp_i32_safe(
                (rel_w * dst_work.width() as f64).round() as i32,
                160.min(dst_work.width()),
                dst_work.width(),
            ),
            clamp_i32_safe(
                (rel_h * dst_work.height() as f64).round() as i32,
                100.min(dst_work.height()),
                dst_work.height(),
            ),
        )
    } else {
        (
            clamp_i32_safe(src_window.width(), 160.min(dst_work.width()), dst_work.width()),
            clamp_i32_safe(src_window.height(), 100.min(dst_work.height()), dst_work.height()),
        )
    };

    let raw_left = dst_work.left + (rel_x * dst_work.width() as f64).round() as i32;
    let raw_top = dst_work.top + (rel_y * dst_work.height() as f64).round() as i32;

    let clamped_left = clamp_i32_safe(raw_left, dst_work.left, (dst_work.right - new_w).max(dst_work.left));
    let clamped_top = clamp_i32_safe(raw_top, dst_work.top, (dst_work.bottom - new_h).max(dst_work.top));

    RectI::from_xywh(clamped_left, clamped_top, new_w, new_h)
}

/// 判定窗口是否严重离屏（标题栏不可抓或可见交集面积占比极低 / 落在已拔出显示器坐标上）
pub fn is_window_offscreen(win_rect: RectI, monitor_work_areas: &[RectI]) -> bool {
    if !win_rect.is_valid() || monitor_work_areas.is_empty() {
        return false;
    }
    let title_bar = RectI::new(
        win_rect.left,
        win_rect.top,
        win_rect.right,
        (win_rect.top + 36).min(win_rect.bottom),
    );
    let mut visible_area: i64 = 0;
    let mut title_reachable = false;

    for mon in monitor_work_areas {
        if let Some(inter) = win_rect.intersect(mon) {
            visible_area += inter.area();
        }
        if let Some(t_inter) = title_bar.intersect(mon) {
            if t_inter.width() >= 60 && t_inter.height() >= 12 {
                title_reachable = true;
            }
        }
    }

    let total_area = win_rect.area().max(1);
    !title_reachable || (visible_area * 100 / total_area) < 15
}

/// 将离屏窗口安全拉回并居中钳制到目标工作区
pub fn rescue_rect_into_work_area(win_rect: RectI, target_work: RectI) -> RectI {
    if !target_work.is_valid() {
        return win_rect;
    }
    let w = clamp_i32_safe(win_rect.width(), 240.min(target_work.width()), target_work.width());
    let h = clamp_i32_safe(win_rect.height(), 160.min(target_work.height()), target_work.height());
    let left = target_work.left + (target_work.width() - w) / 2;
    let top = target_work.top + (target_work.height() - h) / 2;
    RectI::from_xywh(left, top, w, h)
}

/// 焦点层叠模板求解器（对标 PowerToys FancyZones「焦点」模板：中央略偏移的层叠卡片区）
pub fn resolve_focus_zones(work_area: RectI, count: usize, gap: i32) -> Vec<ResolvedZone> {
    if !work_area.is_valid() || count == 0 {
        return Vec::new();
    }
    let n = count.clamp(1, 16);
    let pad = gap.max(12);
    let usable_w = (work_area.width() - pad * 2).max(160);
    let usable_h = (work_area.height() - pad * 2).max(120);

    // 卡片默认占工作区 ~58% × 62%，多张时按阶梯斜向错开，并严格约束在工作区内
    let base_w = ((usable_w as f64) * 0.58).round() as i32;
    let base_h = ((usable_h as f64) * 0.62).round() as i32;
    let max_step_x = if n > 1 {
        ((usable_w - base_w).max(0) / ((n - 1) as i32)).min(56)
    } else {
        0
    };
    let max_step_y = if n > 1 {
        ((usable_h - base_h).max(0) / ((n - 1) as i32)).min(42)
    } else {
        0
    };
    let span_w = base_w + max_step_x * ((n - 1) as i32);
    let span_h = base_h + max_step_y * ((n - 1) as i32);
    let origin_x = work_area.left + (work_area.width() - span_w) / 2;
    let origin_y = work_area.top + (work_area.height() - span_h) / 2;

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let x = clamp_i32_safe(origin_x + (i as i32) * max_step_x, work_area.left, work_area.right - 1);
        let y = clamp_i32_safe(origin_y + (i as i32) * max_step_y, work_area.top, work_area.bottom - 1);
        let r = RectI::new(
            x,
            y,
            (x + base_w).min(work_area.right),
            (y + base_h).min(work_area.bottom),
        );
        if r.is_valid() {
            out.push(ResolvedZone { index: i, rect: r });
        }
    }
    out
}

/// 计算两个矩形四条边坐标的最大绝对像素偏差（用于严苛贴合与安置后稳态复核判定）
#[inline]
pub fn max_edge_diff_px(a: RectI, b: RectI) -> i32 {
    (a.left - b.left)
        .abs()
        .max((a.top - b.top).abs())
        .max((a.right - b.right).abs())
        .max((a.bottom - b.bottom).abs())
}

/// 严苛分区贴合判定（专供 Workspaces 捕获使用）：
/// 仅当窗口与单个分区或多区并集同时满足 `IoU >= 0.94` 且四边最大像素误差 `<= 16px` 时，
/// 才判定窗口确实停靠在该 SnapZones 槽位；普通自由摆放窗口绝不会因巧合 IoU 被误绑槽位而篡改尺寸！
pub fn detect_strict_snapped_zone_indices(
    window_rect: RectI,
    zones: &[ResolvedZone],
) -> Vec<usize> {
    if !window_rect.is_valid() || zones.is_empty() {
        return Vec::new();
    }
    let win_area = window_rect.area().max(1) as f64;

    // 1. 严苛单分区匹配：IoU >= 0.94 且四边最大像素差 <= 16px
    let mut best_single: Option<(f64, i32, usize)> = None;
    for z in zones {
        let edge_diff = max_edge_diff_px(window_rect, z.rect);
        if edge_diff > STRICT_ZONE_MATCH_MAX_EDGE_DIFF_PX {
            continue;
        }
        if let Some(inter) = window_rect.intersect(&z.rect) {
            let inter_a = inter.area() as f64;
            let union_a = (win_area + z.rect.area() as f64 - inter_a).max(1.0);
            let iou = inter_a / union_a;
            if iou >= STRICT_ZONE_MATCH_MIN_IOU {
                let better = match best_single {
                    None => true,
                    Some((b_iou, b_diff, _)) => {
                        iou > b_iou || ((iou - b_iou).abs() < 1e-6 && edge_diff < b_diff)
                    }
                };
                if better {
                    best_single = Some((iou, edge_diff, z.index));
                }
            }
        }
    }
    if let Some((_, _, idx)) = best_single {
        return vec![idx];
    }

    // 2. 严苛跨多区合并停靠：被覆盖分区各自覆盖率 >= 0.85，且外接并集与窗口满足 IoU >= 0.94 与四边误差 <= 16px
    let mut covered: Vec<usize> = Vec::new();
    for z in zones {
        if let Some(inter) = window_rect.intersect(&z.rect) {
            let z_area = z.rect.area().max(1) as f64;
            if (inter.area() as f64 / z_area) >= 0.85 {
                covered.push(z.index);
            }
        }
    }
    if covered.len() >= 2 {
        if let Some(merged) = merge_zone_rects(zones, &covered) {
            if max_edge_diff_px(window_rect, merged) <= STRICT_ZONE_MATCH_MAX_EDGE_DIFF_PX {
                if let Some(inter) = window_rect.intersect(&merged) {
                    let inter_a = inter.area() as f64;
                    let union_a = (win_area + merged.area() as f64 - inter_a).max(1.0);
                    if (inter_a / union_a) >= STRICT_ZONE_MATCH_MIN_IOU {
                        return covered;
                    }
                }
            }
        }
    }
    Vec::new()
}

/// 根据工作区索引解析目标停靠矩形（供工作区启动器与键盘快捷键共用）
pub fn resolve_zone_by_index(zones: &[ResolvedZone], zone_index: usize) -> Option<RectI> {
    zones
        .iter()
        .find(|z| z.index == zone_index)
        .or_else(|| zones.get(zone_index))
        .map(|z| z.rect)
}

fn split_weighted_spans(total: i32, count: usize, weights: &[f64]) -> Vec<i32> {
    let mut eff_weights = Vec::with_capacity(count);
    for i in 0..count {
        let w = weights.get(i).copied().unwrap_or(1.0);
        eff_weights.push(if w.is_finite() && w > 0.0 { w } else { 1.0 });
    }
    let sum: f64 = eff_weights.iter().sum();
    let mut spans = Vec::with_capacity(count);
    let mut allocated = 0i32;
    for (i, w) in eff_weights.iter().enumerate() {
        if i + 1 == count {
            spans.push((total - allocated).max(1));
        } else {
            let v = ((total as f64) * (*w / sum)).round() as i32;
            let clamped = v.max(1);
            spans.push(clamped);
            allocated += clamped;
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_grid_with_merged_cells_and_gap() {
        let work = RectI::new(0, 0, 1920, 1040);
        // Priority grid: 左列 60% 合并上下两行，右列 40% 上下两格
        let zones = resolve_grid_zones(
            work,
            2,
            2,
            &[50.0, 50.0],
            &[60.0, 40.0],
            &[vec![0, 1], vec![0, 2]],
            10,
        );
        assert_eq!(zones.len(), 3);
        assert_eq!(zones[0].rect.left, 10);
        assert_eq!(zones[0].rect.top, 10);
        assert_eq!(zones[0].rect.bottom, 1030);
        assert_eq!(zones[1].rect.left, zones[0].rect.right + 10);
        assert_eq!(zones[2].rect.top, zones[1].rect.bottom + 10);
        assert_eq!(zones[2].rect.right, 1910);
    }

    #[test]
    fn resolves_canvas_and_merges_multi_zone_span() {
        let work = RectI::new(0, 0, 2000, 1000);
        let canvas = vec![
            NormalizedZone { index: 0, x: 0.0, y: 0.0, width: 0.5, height: 1.0 },
            NormalizedZone { index: 1, x: 0.5, y: 0.0, width: 0.5, height: 1.0 },
        ];
        let zones = resolve_canvas_zones(work, &canvas, 8);
        assert_eq!(zones.len(), 2);
        assert_eq!(zones[1].rect.left - zones[0].rect.right, 8);

        // 光标位于两区边界缝隙中点应同时命中 0 和 1
        let hits = hit_test_zones(&zones, 1000, 500, true, 24);
        assert_eq!(hits, vec![0, 1]);

        let merged = merge_zone_rects(&zones, &hits).expect("merge should produce rect");
        assert_eq!(merged.left, zones[0].rect.left);
        assert_eq!(merged.right, zones[1].rect.right);
    }

    #[test]
    fn compensates_dwm_invisible_shadow_border() {
        let desired = RectI::new(0, 0, 960, 1040);
        let win_rect = RectI::new(93, 100, 1007, 707);
        let ext_rect = RectI::new(100, 100, 1000, 700);
        let placed = compensate_dwm_frame_bounds(desired, win_rect, ext_rect);
        assert_eq!(placed, RectI::new(-7, 0, 967, 1047));
    }

    #[test]
    fn transforms_rect_across_mixed_dpi_monitors() {
        let src_work = RectI::new(0, 0, 1920, 1040);
        let dst_work = RectI::new(1920, 0, 5760, 2080); // 4K 副屏
        let win = RectI::new(192, 104, 1152, 624); // 10% 边距，50% 宽高
        let moved = transform_rect_between_monitors(win, src_work, dst_work, true);
        assert_eq!(moved.left, 1920 + 384);
        assert_eq!(moved.top, 208);
        assert_eq!(moved.width(), 1920);
        assert_eq!(moved.height(), 1040);
    }

    #[test]
    fn detects_and_rescues_offscreen_window() {
        let mon = RectI::new(0, 0, 1920, 1040);
        let lost = RectI::new(-3200, -100, -2000, 700);
        assert!(is_window_offscreen(lost, &[mon]));

        let rescued = rescue_rect_into_work_area(lost, mon);
        assert!(!is_window_offscreen(rescued, &[mon]));
        assert_eq!(rescued.width(), 1200);
        assert_eq!(rescued.height(), 800);
        assert_eq!(rescued.left, 360);
        assert_eq!(rescued.top, 120);
    }

    #[test]
    fn handles_negative_coordinate_secondary_monitor_and_dpi_transition() {
        // 左侧/上方负坐标副屏（例如 2560x1440 位于主屏左上方）
        let neg_mon = RectI::new(-2560, -360, 0, 1080);
        let zones = resolve_grid_zones(
            neg_mon,
            1,
            2,
            &[100.0],
            &[50.0, 50.0],
            &[vec![0, 1]],
            8,
        );
        assert_eq!(zones.len(), 2);
        assert_eq!(zones[0].rect.left, -2552);
        assert_eq!(zones[0].rect.top, -352);
        assert_eq!(zones[1].rect.right, -8);
        assert_eq!(zones[1].rect.bottom, 1072);

        // 光标落在负坐标副屏两区边界处应精准命中多区合并
        let hits = hit_test_zones(&zones, -1280, 360, true, 24);
        assert_eq!(hits, vec![0, 1]);

        // 从 1080p 主屏跨屏迁移到负坐标 1440p 副屏
        let primary = RectI::new(0, 0, 1920, 1040);
        let win = RectI::new(192, 104, 1152, 624);
        let moved = transform_rect_between_monitors(win, primary, neg_mon, true);
        assert!(moved.left >= neg_mon.left && moved.right <= neg_mon.right);
        assert!(moved.top >= neg_mon.top && moved.bottom <= neg_mon.bottom);
        assert!(!is_window_offscreen(moved, &[primary, neg_mon]));
    }

    #[test]
    fn strict_snapped_zone_detection_rejects_free_windows_and_accepts_tight_snaps() {
        let work = RectI::new(0, 0, 1920, 1040);
        // Priority Grid 三栏 (25% / 50% / 25%), gap = 16
        let zones = resolve_grid_zones(
            work,
            1,
            3,
            &[100.0],
            &[25.0, 50.0, 25.0],
            &[vec![0, 1, 2]],
            16,
        );
        assert_eq!(zones.len(), 3);
        let z1 = zones[1].rect;

        // 1. 严丝合缝或带 <= 10px 微小阴影/边距误差的已停靠单区窗口 -> 精准命中
        let tight_snap = RectI::new(z1.left + 4, z1.top + 2, z1.right - 4, z1.bottom - 3);
        assert_eq!(detect_strict_snapped_zone_indices(tight_snap, &zones), vec![1]);

        // 2. 自由摆放窗口：虽然大致位于中栏附近、IoU 约 0.87，但边偏移 30px -> 严禁误绑 SnapZones 槽位！
        let free_near_zone = RectI::new(z1.left + 30, z1.top + 30, z1.right - 30, z1.bottom - 30);
        assert!(detect_strict_snapped_zone_indices(free_near_zone, &zones).is_empty());

        // 3. 边界守门：某一边差 17px（超 16px 上限）即使 IoU 极高也不误绑
        let edge_over_16 = RectI::new(z1.left + 17, z1.top, z1.right, z1.bottom);
        assert!(detect_strict_snapped_zone_indices(edge_over_16, &zones).is_empty());

        // 4. 严格跨两区合并停靠 -> 命中 [0, 1]
        let merged_01 = merge_zone_rects(&zones, &[0, 1]).unwrap();
        let tight_multi = RectI::new(
            merged_01.left + 3,
            merged_01.top + 2,
            merged_01.right - 3,
            merged_01.bottom - 2,
        );
        assert_eq!(detect_strict_snapped_zone_indices(tight_multi, &zones), vec![0, 1]);
    }

    #[test]
    fn safe_clamp_helpers_never_panic_on_inverted_bounds_or_non_finite_values() {
        // 1. f32: 正常区间、反转区间 (min > max)、NaN、±INF
        assert_eq!(clamp_finite_f32(0.5, 0.0, 1.0), 0.5);
        assert_eq!(clamp_finite_f32(-1.0, 0.0, 1.0), 0.0);
        assert_eq!(clamp_finite_f32(2.0, 0.0, 1.0), 1.0);
        assert_eq!(clamp_finite_f32(0.5, 0.10, 0.08), 0.10);
        assert_eq!(clamp_finite_f32(f32::NAN, 0.10, 0.90), 0.10);
        assert_eq!(clamp_finite_f32(f32::INFINITY, 0.10, 0.90), 0.90);
        assert_eq!(clamp_finite_f32(f32::NEG_INFINITY, 0.10, 0.90), 0.10);
        assert_eq!(clamp_finite_f32(0.5, f32::NAN, 0.8), 0.8);
        assert_eq!(clamp_finite_f32(0.5, 0.2, f32::NAN), 0.2);
        assert_eq!(clamp_finite_f32(f32::NAN, f32::NAN, f32::INFINITY), 0.0);

        // 2. f64: 正常区间、反转区间、NaN、±INF
        assert_eq!(clamp_finite_f64(0.5, 0.0, 1.0), 0.5);
        assert_eq!(clamp_finite_f64(0.5, 0.01, 0.0), 0.01);
        assert_eq!(clamp_finite_f64(f64::NAN, 0.01, 0.99), 0.01);
        assert_eq!(clamp_finite_f64(f64::INFINITY, 0.01, 0.99), 0.99);
        assert_eq!(clamp_finite_f64(f64::NEG_INFINITY, 0.01, 0.99), 0.01);
        assert_eq!(clamp_finite_f64(0.5, f64::NAN, f64::NAN), 0.0);

        // 3. i32: 正常区间、反转区间与极值
        assert_eq!(clamp_i32_safe(50, 10, 100), 50);
        assert_eq!(clamp_i32_safe(5, 10, 100), 10);
        assert_eq!(clamp_i32_safe(150, 10, 100), 100);
        assert_eq!(clamp_i32_safe(50, 100, 10), 100);
        assert_eq!(clamp_i32_safe(i32::MIN, 0, -5), 0);
    }

    #[test]
    fn compute_normalized_window_rect_holds_invariants_across_extreme_cases() {
        let primary = RectI::new(0, 0, 2560, 1400);

        // 1. 复现 #430：窗口位于右侧副屏坐标 (left=2600 > 主屏宽 2560)，即使错配到主屏也绝不 panic
        let overflow_right = RectI::from_xywh(2600, 100, 1200, 800);
        let (nx, ny, nw, nh) = compute_normalized_window_rect(overflow_right, primary, 0.10);
        assert!(nx.is_finite() && ny.is_finite() && nw.is_finite() && nh.is_finite());
        assert!(nx >= 0.0 && nx <= 0.90 + 1e-6);
        assert!(nw >= 0.10 - 1e-6 && nx + nw <= 1.0 + 1e-6);
        assert!(ny >= 0.0 && nh >= 0.10 - 1e-6 && ny + nh <= 1.0 + 1e-6);

        // 2. 左侧负坐标副屏正常窗口
        let left_secondary = RectI::new(-1920, 0, 0, 1040);
        let left_win = RectI::new(-1440, 260, -480, 780);
        let (nx, ny, nw, nh) = compute_normalized_window_rect(left_win, left_secondary, 0.10);
        assert!((nx - 0.25).abs() < 1e-4);
        assert!((ny - 0.25).abs() < 1e-4);
        assert!((nw - 0.50).abs() < 1e-4);
        assert!((nh - 0.50).abs() < 1e-4);

        // 3. 零宽高窗口与反向无效窗口矩形
        let zero_win = RectI::new(500, 500, 500, 500);
        let (nx, ny, nw, nh) = compute_normalized_window_rect(zero_win, primary, 0.10);
        assert!(nw >= 0.10 && nh >= 0.10 && nx + nw <= 1.0 && ny + nh <= 1.0);
        let inverted_win = RectI::new(800, 600, 200, 100);
        let (nx, ny, nw, nh) = compute_normalized_window_rect(inverted_win, primary, 0.10);
        assert!(nw >= 0.10 && nh >= 0.10 && nx + nw <= 1.0 && ny + nh <= 1.0);

        // 4. 退化/零宽高工作区不除零不 panic
        let zero_work = RectI::new(0, 0, 0, 0);
        assert_eq!(compute_normalized_window_rect(overflow_right, zero_work, 0.10), (0.0, 0.0, 1.0, 1.0));

        // 5. IEEE 754 1-ULP 敏感最小尺寸 (0.03) 与非有限 min_size (NaN / +INF / -1.0)
        for ms in [0.03_f32, 0.08, 0.10, 0.99, 1.0, 2.5, -0.5, f32::NAN, f32::INFINITY] {
            let (nx, ny, nw, nh) = compute_normalized_window_rect(overflow_right, primary, ms);
            assert!(nx.is_finite() && ny.is_finite() && nw.is_finite() && nh.is_finite());
            assert!(nx >= 0.0 && ny >= 0.0 && nw >= 0.0 && nh >= 0.0);
            assert!(nx + nw <= 1.0 + 1e-6, "ms={ms}, nx={nx}, nw={nw}");
            assert!(ny + nh <= 1.0 + 1e-6, "ms={ms}, ny={ny}, nh={nh}");
        }
    }

    #[test]
    fn resolve_canvas_zones_handles_edge_x_0999_and_nan_without_panic() {
        let work = RectI::new(0, 0, 2560, 1440);
        let zones = vec![
            // 同源隐患：x = 0.999 / 1.0 时 1.0 - nx < 0.01，旧代码直接 panic
            NormalizedZone { index: 0, x: 0.999, y: 0.999, width: 0.5, height: 0.5 },
            NormalizedZone { index: 1, x: 1.0, y: 1.2, width: 0.2, height: 0.2 },
            NormalizedZone { index: 2, x: f64::NAN, y: f64::INFINITY, width: f64::NAN, height: f64::NEG_INFINITY },
        ];
        let resolved = resolve_canvas_zones(work, &zones, 8);
        assert_eq!(resolved.len(), 3);
        for z in &resolved {
            assert!(z.rect.is_valid());
        }
    }

    #[test]
    fn resilience_poison_pill_contract_never_panics_across_extreme_matrix() {
        let poison_f32s = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1e9, -0.0, 0.0, 0.03, 0.5, 0.9999999, 1.0, 1e9];
        for &v in &poison_f32s {
            for &lo in &poison_f32s {
                for &hi in &poison_f32s {
                    let c = clamp_finite_f32(v, lo, hi);
                    assert!(c.is_finite(), "clamp_finite_f32({v}, {lo}, {hi}) must stay finite");
                }
            }
        }
        let poison_rects = [
            RectI::new(0, 0, 0, 0),
            RectI::new(500, 500, 100, 100),
            RectI::new(-32000, -32000, -31840, -31972),
            RectI::new(i32::MIN / 2, i32::MIN / 2, i32::MAX / 2, i32::MAX / 2),
            RectI::new(4000, 2000, 5000, 3000),
        ];
        let work_rects = [
            RectI::new(0, 0, 0, 0),
            RectI::new(100, 100, 50, 50),
            RectI::new(0, 0, 1920, 1040),
            RectI::new(-2560, 0, 0, 1440),
        ];
        for &wr in &poison_rects {
            for &wk in &work_rects {
                for &ms in &[0.0_f32, 0.03, 0.10, 0.99, 1.0, 2.0, f32::NAN, f32::INFINITY] {
                    let (nx, ny, nw, nh) = compute_normalized_window_rect(wr, wk, ms);
                    assert!(nx.is_finite() && ny.is_finite() && nw.is_finite() && nh.is_finite());
                    assert!(nx >= 0.0 && ny >= 0.0 && nw >= 0.0 && nh >= 0.0);
                    assert!(nx + nw <= 1.0 + 1e-5 && ny + nh <= 1.0 + 1e-5);
                }
            }
        }
    }
}
