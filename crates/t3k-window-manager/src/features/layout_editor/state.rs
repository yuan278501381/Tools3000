// ─────────────────────────────────────────────────────────────────────────────
// features/layout_editor/state.rs — 布局编辑器纯数据模型、磁吸引擎与分割切片计算
// ─────────────────────────────────────────────────────────────────────────────

use crate::core::config::{ZoneLayout, ZoneLayoutType};
use crate::core::geometry::{
    clamp_finite_f64, clamp_i32_safe, resolve_canvas_zones, resolve_grid_zones, NormalizedZone,
    RectI, ResolvedZone,
};
use crate::core::i18n::{UiKey, WindowKitLanguage};
use crate::core::win_utils::RealWindowSnapshot;

pub(super) const MAX_UNDO_STEPS: usize = 60;
pub(super) const MAX_GRID_DIM: usize = 8;
pub(super) const MIN_GRID_TRACK_PCT: f64 = 8.0;
pub(super) const MIN_CANVAS_W: f64 = 0.06;
pub(super) const MIN_CANVAS_H: f64 = 0.06;
pub(super) const SNAP_THRESHOLD_DIP: f32 = 10.0;
pub(super) const GRID_SLICER_SNAP_THRESHOLD_DIP: f32 = 5.0;
const WM_KEYDOWN_PREV_DOWN_MASK: isize = 0x4000_0000;
const VK_SHIFT_CODE: u16 = 0x10;
const VK_CONTROL_CODE: u16 = 0x11;
const VK_MENU_CODE: u16 = 0x12;

/// 纯函数：判断 1:1 全屏布局编辑器当前是否允许通过鼠标滚轮快速切换上下布局
#[inline]
pub(crate) fn can_editor_wheel_switch_layout(
    is_dragging: bool,
    dirty: bool,
    cursor_in_dock: bool,
) -> bool {
    !is_dragging && !dirty && !cursor_in_dock
}

/// 纯函数：识别并丢弃纯修饰键（Shift / Alt / Ctrl）的键盘长按自动重复洪水
#[inline]
pub(crate) fn should_ignore_modifier_auto_repeat(vk: u16, lparam: isize) -> bool {
    if (lparam & WM_KEYDOWN_PREV_DOWN_MASK) == 0 {
        return false;
    }
    vk == VK_SHIFT_CODE || vk == VK_MENU_CODE || vk == VK_CONTROL_CODE
}

#[derive(Debug, Clone, PartialEq)]
pub struct EditorSnapshot {
    pub mode: ZoneLayoutType,
    pub zone_gap: i32,
    pub rows: usize,
    pub columns: usize,
    pub row_weights: Vec<f64>,
    pub col_weights: Vec<f64>,
    pub cell_map: Vec<Vec<usize>>,
    pub canvas_zones: Vec<NormalizedZone>,
}

#[derive(Debug, Clone)]
pub(super) struct SnapTarget {
    pub pos_px: i32,
    pub label: String,
    pub priority: u8, // 0=屏幕边/黄金线, 1=同布局其他区, 2=底层真实窗口
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ActiveSnapGuide {
    pub is_vertical: bool,
    pub local_px: i32,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CanvasHandle {
    Move,
    N,
    S,
    E,
    W,
    NW,
    NE,
    SW,
    SE,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct GridDividerHit {
    pub(super) is_vertical: bool,
    pub(super) track_index: usize, // 分隔 track_index 与 track_index + 1 之间
    pub(super) local_px: i32,
    pub(super) span_start_px: i32,
    pub(super) span_end_px: i32,
}

/// 纯数学磁吸计算：给定候选坐标和所有吸附目标，返回吸附后的新坐标与命中的视觉引导线
pub(super) fn snap_coord_to_targets(
    raw_px: i32,
    targets: &[SnapTarget],
    threshold_px: i32,
    is_vertical: bool,
) -> (i32, Option<ActiveSnapGuide>) {
    let mut best: Option<(i32, u8, &SnapTarget)> = None;
    for t in targets {
        let dist = (raw_px - t.pos_px).abs();
        if dist <= threshold_px {
            let better = match best {
                None => true,
                Some((bd, bp, _)) => dist < bd || (dist == bd && t.priority > bp),
            };
            if better {
                best = Some((dist, t.priority, t));
            }
        }
    }
    match best {
        Some((_, _, t)) => (
            t.pos_px,
            Some(ActiveSnapGuide {
                is_vertical,
                local_px: t.pos_px,
                label: t.label.clone(),
            }),
        ),
        None => (raw_px, None),
    }
}

/// Grid 切割光刀（Slicer）实时预演与微磁吸求解结果（预览渲染与落刀切分共用单一事实源，100% 所见即所得）
#[derive(Debug, Clone, PartialEq)]
pub(super) struct GridSlicerPreview {
    pub horizontal: bool,
    pub cut_local_px: i32,
    pub snapped: bool,
    pub snap_label: Option<String>,
    pub snap_from_window: bool,
    pub first_pct: i32,
    pub second_pct: i32,
    pub first_px: i32,
    pub second_px: i32,
    /// 在当前分区内部的归一化切分比例 (0.0..1.0)
    pub local_ratio: f64,
    /// 相对整块工作区的绝对切分比例 (0.0..1.0)
    pub abs_fraction: f64,
}

/// 计算 Grid 模式下单分区内高级切割光刀的精准落刀位置与微磁吸结果：
/// - 磁吸分区内经典等分点（25% / 33.3% / 50% / 66.7% / 75%）及底层真实桌面窗口边缘；
/// - 按住 Alt 时临时关闭所有磁吸，自由按像素落刀；
/// - 预览绘制与单击切分调用同一函数，保证 100% 所见即所得。
#[allow(clippy::too_many_arguments)]
pub(super) fn compute_grid_slicer_preview(
    zone_local: RectI,
    work_area: RectI,
    cursor_local: (i32, i32),
    horizontal: bool,
    alt_disable_snap: bool,
    real_windows: &[RealWindowSnapshot],
    threshold_px: i32,
    lang: WindowKitLanguage,
) -> GridSlicerPreview {
    let work_w = work_area.width().max(1);
    let work_h = work_area.height().max(1);
    let (z_start, z_end, raw_px, work_len) = if horizontal {
        (zone_local.top, zone_local.bottom, cursor_local.1, work_h)
    } else {
        (zone_local.left, zone_local.right, cursor_local.0, work_w)
    };
    let z_len = (z_end - z_start).max(1);
    let min_inset = clamp_i32_safe((z_len as f64 * 0.12).round() as i32, 1, (z_len / 2).max(1));
    let clamp_lo = z_start + min_inset;
    let clamp_hi = (z_end - min_inset).max(clamp_lo);
    let clamped_raw = clamp_i32_safe(raw_px, clamp_lo, clamp_hi);

    let (cut_px, snapped, snap_label, snap_from_window) = if alt_disable_snap || threshold_px <= 0 {
        (clamped_raw, false, None, false)
    } else {
        let mut targets = Vec::with_capacity(16);
        const CLASSIC_FRACS: &[(f64, &str)] = &[
            (0.25, "25%"),
            (1.0 / 3.0, "33.3%"),
            (0.5, "50%"),
            (2.0 / 3.0, "66.7%"),
            (0.75, "75%"),
        ];
        for &(frac, tag) in CLASSIC_FRACS {
            let pos = z_start + (frac * z_len as f64).round() as i32;
            if pos >= clamp_lo && pos <= clamp_hi {
                targets.push(SnapTarget {
                    pos_px: pos,
                    label: tag.to_string(),
                    priority: 1,
                });
            }
        }
        let mut real_added = 0usize;
        for win in real_windows {
            if win.is_maximized {
                continue;
            }
            // 仅取最前排 4 个可见非最大化窗口参与 Slicer 磁吸，避免堆叠后台窗口把短轴铺满粘滞死区
            if real_added >= 4 {
                break;
            }
            real_added += 1;
            let short_name = if win.process_name.is_empty() {
                lang.text(UiKey::EdDesktopWindow).to_string()
            } else {
                win.process_name.clone()
            };
            let edges = if horizontal {
                [win.rect.top - work_area.top, win.rect.bottom - work_area.top]
            } else {
                [
                    win.rect.left - work_area.left,
                    win.rect.right - work_area.left,
                ]
            };
            for pos in edges {
                if pos >= clamp_lo && pos <= clamp_hi {
                    targets.push(SnapTarget {
                        pos_px: pos,
                        label: short_name.clone(),
                        priority: 2,
                    });
                }
            }
        }
        // 查找最优吸附并记录来源是否来自真实窗口（priority == 2）
        let mut best: Option<(i32, u8, &SnapTarget)> = None;
        for t in &targets {
            let dist = (clamped_raw - t.pos_px).abs();
            if dist <= threshold_px {
                let better = match best {
                    None => true,
                    Some((bd, bp, _)) => dist < bd || (dist == bd && t.priority > bp),
                };
                if better {
                    best = Some((dist, t.priority, t));
                }
            }
        }
        match best {
            Some((_, prio, t)) => (
                clamp_i32_safe(t.pos_px, clamp_lo, clamp_hi),
                true,
                Some(t.label.clone()),
                prio >= 2,
            ),
            None => (clamped_raw, false, None, false),
        }
    };

    let local_ratio = clamp_finite_f64((cut_px - z_start) as f64 / z_len as f64, 0.12, 0.88);
    let first_pct = clamp_i32_safe((local_ratio * 100.0).round() as i32, 1, 99);
    let second_pct = 100 - first_pct;
    let first_px = (cut_px - z_start).max(1);
    let second_px = (z_end - cut_px).max(1);
    let abs_fraction = clamp_finite_f64(cut_px as f64 / work_len as f64, 0.02, 0.98);

    GridSlicerPreview {
        horizontal,
        cut_local_px: cut_px,
        snapped,
        snap_label,
        snap_from_window,
        first_pct,
        second_pct,
        first_px,
        second_px,
        local_ratio,
        abs_fraction,
    }
}

/// 构建当前编辑态的全部水平/垂直智能磁吸目标（屏幕黄金线 + 其他分区边/缝隙 + 底层真实窗口可视边）
pub(super) fn build_snap_targets(
    work_area: RectI,
    other_zones: &[ResolvedZone],
    real_windows: &[RealWindowSnapshot],
    zone_gap: i32,
    lang: WindowKitLanguage,
) -> (Vec<SnapTarget>, Vec<SnapTarget>) {
    let w = work_area.width().max(1);
    let h = work_area.height().max(1);
    let gap = zone_gap.max(0);
    let mut xs = Vec::with_capacity(32);
    let mut ys = Vec::with_capacity(32);

    // 1. 屏幕工作区边与黄金等分线
    let fractions: &[(f64, &str)] = &[
        (0.0, "0%"),
        (0.25, "25%"),
        (1.0 / 3.0, "33%"),
        (0.5, "50%"),
        (2.0 / 3.0, "67%"),
        (0.75, "75%"),
        (1.0, "100%"),
    ];
    for &(f, tag) in fractions {
        xs.push(SnapTarget {
            pos_px: (f * w as f64).round() as i32,
            label: tag.to_string(),
            priority: 0,
        });
        ys.push(SnapTarget {
            pos_px: (f * h as f64).round() as i32,
            label: tag.to_string(),
            priority: 0,
        });
    }

    // 2. 同布局其他分区的边缘与精确贴缝偏移（含 zone_gap 留白）
    for z in other_zones {
        let zl = z.rect.left - work_area.left;
        let zr = z.rect.right - work_area.left;
        let zt = z.rect.top - work_area.top;
        let zb = z.rect.bottom - work_area.top;
        let z_tag = lang.ed_zone_n(z.index + 1);
        for px in [zl, zr, (zl - gap).max(0), (zr + gap).min(w)] {
            xs.push(SnapTarget {
                pos_px: px,
                label: z_tag.clone(),
                priority: 1,
            });
        }
        for py in [zt, zb, (zt - gap).max(0), (zb + gap).min(h)] {
            ys.push(SnapTarget {
                pos_px: py,
                label: z_tag.clone(),
                priority: 1,
            });
        }
    }

    // 3. 底层真实桌面窗口的精确可视边缘（超越原版 FancyZones 核心增强！）
    for win in real_windows {
        let wl = clamp_i32_safe(win.rect.left - work_area.left, 0, w);
        let wr = clamp_i32_safe(win.rect.right - work_area.left, 0, w);
        let wt = clamp_i32_safe(win.rect.top - work_area.top, 0, h);
        let wb = clamp_i32_safe(win.rect.bottom - work_area.top, 0, h);
        let short_name = if win.process_name.is_empty() {
            lang.text(UiKey::EdDesktopWindow).to_string()
        } else {
            win.process_name.clone()
        };
        if wl > 4 && wl < w - 4 {
            xs.push(SnapTarget {
                pos_px: wl,
                label: short_name.clone(),
                priority: 2,
            });
        }
        if wr > 4 && wr < w - 4 {
            xs.push(SnapTarget {
                pos_px: wr,
                label: short_name.clone(),
                priority: 2,
            });
        }
        if wt > 4 && wt < h - 4 {
            ys.push(SnapTarget {
                pos_px: wt,
                label: short_name.clone(),
                priority: 2,
            });
        }
        if wb > 4 && wb < h - 4 {
            ys.push(SnapTarget {
                pos_px: wb,
                label: short_name,
                priority: 2,
            });
        }
    }

    (xs, ys)
}

/// 杀手级核心算法：一键从当前显示器真实桌面窗口生成精确 1:1 对应的 Canvas 分区集合
/// - 优先采集非最大化窗口；若全为最大化窗口则自动回退包含；
/// - 剔除高度重合的冗余窗口（IoU >= 0.85），最多保留 12 个最有价值的真实工作区；
/// - 所有坐标严格归一化并钳制在 [0.0, 1.0] 范围内，永不溢屏。
pub(super) fn capture_zones_from_real_windows(
    work_area: RectI,
    real_windows: &[RealWindowSnapshot],
) -> Vec<NormalizedZone> {
    if !work_area.is_valid() || real_windows.is_empty() {
        return Vec::new();
    }
    let work_w = work_area.width().max(1) as f64;
    let work_h = work_area.height().max(1) as f64;

    let mut candidates: Vec<&RealWindowSnapshot> = real_windows
        .iter()
        .filter(|w| !w.is_maximized)
        .collect();
    if candidates.is_empty() {
        candidates = real_windows.iter().take(4).collect();
    }

    let mut accepted_rects: Vec<RectI> = Vec::new();
    let mut zones: Vec<NormalizedZone> = Vec::new();

    for win in candidates {
        let Some(clipped) = win.rect.intersect(&work_area) else {
            continue;
        };
        if clipped.width() < 120 || clipped.height() < 90 {
            continue;
        }
        // 过滤与已收录窗口高度重叠（IoU >= 0.85）的重复窗口
        let duplicate = accepted_rects.iter().any(|prev| {
            let inter_area = prev.intersect(&clipped).map(|r| r.area()).unwrap_or(0);
            let union_area = (prev.area() + clipped.area() - inter_area).max(1);
            (inter_area as f64 / union_area as f64) >= 0.85
        });
        if duplicate {
            continue;
        }

        let nx = clamp_finite_f64((clipped.left - work_area.left) as f64 / work_w, 0.0, 1.0 - MIN_CANVAS_W);
        let ny = clamp_finite_f64((clipped.top - work_area.top) as f64 / work_h, 0.0, 1.0 - MIN_CANVAS_H);
        let max_w = clamp_finite_f64(1.0 - nx, MIN_CANVAS_W, 1.0);
        let max_h = clamp_finite_f64(1.0 - ny, MIN_CANVAS_H, 1.0);
        let nw = clamp_finite_f64(clipped.width() as f64 / work_w, MIN_CANVAS_W, max_w);
        let nh = clamp_finite_f64(clipped.height() as f64 / work_h, MIN_CANVAS_H, max_h);

        // 保留千分位精度（0.1%），兼顾精确对齐与 JSON 整洁度
        let rx = (nx * 1000.0).round() / 1000.0;
        let ry = (ny * 1000.0).round() / 1000.0;
        let rw = ((nw * 1000.0).round() / 1000.0).min(1.0 - rx).max(MIN_CANVAS_W);
        let rh = ((nh * 1000.0).round() / 1000.0).min(1.0 - ry).max(MIN_CANVAS_H);

        accepted_rects.push(clipped);
        zones.push(NormalizedZone {
            index: zones.len(),
            x: rx,
            y: ry,
            width: rw,
            height: rh,
        });
        if zones.len() >= 12 {
            break;
        }
    }

    zones
}

fn normalize_weights_to_100(weights: &[f64], count: usize) -> Vec<f64> {
    let n = count.max(1);
    if weights.len() != n {
        let each = 100.0 / (n as f64);
        let mut v = vec![each; n];
        let sum: f64 = v.iter().sum();
        if let Some(last) = v.last_mut() {
            *last += 100.0 - sum;
        }
        return v;
    }
    let pos: Vec<f64> = weights
        .iter()
        .map(|&w| if w.is_finite() && w > 0.0 { w } else { 1.0 })
        .collect();
    let sum: f64 = pos.iter().sum();
    if sum <= 0.0 {
        return normalize_weights_to_100(&[], n);
    }
    let mut scaled: Vec<f64> = pos
        .into_iter()
        .map(|w| ((w / sum) * 1000.0).round() / 10.0)
        .collect();
    let s2: f64 = scaled.iter().sum();
    if let Some(last) = scaled.last_mut() {
        *last = ((*last + (100.0 - s2)) * 10.0).round() / 10.0;
    }
    scaled
}

fn compact_cell_map(map: &[Vec<usize>]) -> Vec<Vec<usize>> {
    let mut mapping: Vec<(usize, usize)> = Vec::new();
    let mut next_id = 0usize;
    map.iter()
        .map(|row| {
            row.iter()
                .map(|&id| {
                    if let Some(&(_, mapped)) = mapping.iter().find(|&&(k, _)| k == id) {
                        mapped
                    } else {
                        let assigned = next_id;
                        next_id += 1;
                        mapping.push((id, assigned));
                        assigned
                    }
                })
                .collect()
        })
        .collect()
}

pub(super) fn clamp_canvas_zone(mut z: NormalizedZone) -> NormalizedZone {
    z.width = clamp_finite_f64(z.width, MIN_CANVAS_W, 1.0);
    z.height = clamp_finite_f64(z.height, MIN_CANVAS_H, 1.0);
    z.x = clamp_finite_f64(z.x, 0.0, (1.0 - z.width).max(0.0));
    z.y = clamp_finite_f64(z.y, 0.0, (1.0 - z.height).max(0.0));
    z
}

pub(super) fn snapshot_from_layout(layout: &ZoneLayout, default_gap: i32) -> EditorSnapshot {
    let gap = layout.effective_gap(default_gap).clamp(0, 48);
    match layout.layout_type {
        ZoneLayoutType::None => EditorSnapshot {
            mode: ZoneLayoutType::Grid,
            zone_gap: gap,
            rows: 1,
            columns: 2,
            row_weights: vec![100.0],
            col_weights: vec![50.0, 50.0],
            cell_map: vec![vec![0, 1]],
            canvas_zones: vec![
                NormalizedZone { index: 0, x: 0.0, y: 0.0, width: 0.5, height: 1.0 },
                NormalizedZone { index: 1, x: 0.5, y: 0.0, width: 0.5, height: 1.0 },
            ],
        },
        ZoneLayoutType::Focus => {
            let ref_work = RectI::new(0, 0, 2000, 1200);
            let resolved = crate::core::geometry::resolve_focus_zones(
                ref_work,
                layout.zone_count.max(1),
                gap,
            );
            let zones: Vec<NormalizedZone> = resolved
                .into_iter()
                .map(|z| {
                    clamp_canvas_zone(NormalizedZone {
                        index: z.index,
                        x: z.rect.left as f64 / 2000.0,
                        y: z.rect.top as f64 / 1200.0,
                        width: z.rect.width() as f64 / 2000.0,
                        height: z.rect.height() as f64 / 1200.0,
                    })
                })
                .collect();
            EditorSnapshot {
                mode: ZoneLayoutType::Canvas,
                zone_gap: gap,
                rows: 1,
                columns: 2,
                row_weights: vec![100.0],
                col_weights: vec![50.0, 50.0],
                cell_map: vec![vec![0, 1]],
                canvas_zones: zones,
            }
        }
        ZoneLayoutType::Grid => {
            let rows = layout.rows.clamp(1, MAX_GRID_DIM);
            let columns = layout.columns.clamp(1, MAX_GRID_DIM);
            let row_weights = normalize_weights_to_100(&layout.row_weights, rows);
            let col_weights = normalize_weights_to_100(&layout.col_weights, columns);
            let mut cell_map = if layout.cell_child_map.len() == rows
                && layout.cell_child_map.iter().all(|r| r.len() == columns)
            {
                layout.cell_child_map.clone()
            } else {
                let mut id = 0usize;
                (0..rows)
                    .map(|_| {
                        (0..columns)
                            .map(|_| {
                                let cur = id;
                                id += 1;
                                cur
                            })
                            .collect()
                    })
                    .collect()
            };
            cell_map = compact_cell_map(&cell_map);
            let canvas_zones = grid_snapshot_to_canvas_zones(
                rows,
                columns,
                &row_weights,
                &col_weights,
                &cell_map,
            );
            EditorSnapshot {
                mode: ZoneLayoutType::Grid,
                zone_gap: gap,
                rows,
                columns,
                row_weights,
                col_weights,
                cell_map,
                canvas_zones,
            }
        }
        ZoneLayoutType::Canvas => {
            let mut zones: Vec<NormalizedZone> = layout
                .zones
                .iter()
                .enumerate()
                .map(|(i, z)| {
                    let mut n = z.clone();
                    if n.width > 1.05 || n.height > 1.05 || n.x > 1.05 || n.y > 1.05 {
                        n.x /= 100.0;
                        n.y /= 100.0;
                        n.width /= 100.0;
                        n.height /= 100.0;
                    }
                    n.index = i;
                    clamp_canvas_zone(n)
                })
                .collect();
            if zones.is_empty() {
                zones.push(NormalizedZone {
                    index: 0,
                    x: 0.0,
                    y: 0.0,
                    width: 0.5,
                    height: 1.0,
                });
                zones.push(NormalizedZone {
                    index: 1,
                    x: 0.5,
                    y: 0.0,
                    width: 0.5,
                    height: 1.0,
                });
            }
            EditorSnapshot {
                mode: ZoneLayoutType::Canvas,
                zone_gap: gap,
                rows: 1,
                columns: 2,
                row_weights: vec![100.0],
                col_weights: vec![50.0, 50.0],
                cell_map: vec![vec![0, 1]],
                canvas_zones: zones,
            }
        }
    }
}

pub(super) fn grid_snapshot_to_canvas_zones(
    rows: usize,
    columns: usize,
    row_weights: &[f64],
    col_weights: &[f64],
    cell_map: &[Vec<usize>],
) -> Vec<NormalizedZone> {
    let rw = normalize_weights_to_100(row_weights, rows);
    let cw = normalize_weights_to_100(col_weights, columns);
    let mut row_starts = vec![0.0f64; rows + 1];
    for r in 0..rows {
        row_starts[r + 1] = (row_starts[r] + rw[r] / 100.0).min(1.0);
    }
    row_starts[rows] = 1.0;

    let mut col_starts = vec![0.0f64; columns + 1];
    for c in 0..columns {
        col_starts[c + 1] = (col_starts[c] + cw[c] / 100.0).min(1.0);
    }
    col_starts[columns] = 1.0;

    let mut bounds: Vec<(usize, usize, usize, usize, usize)> = Vec::new();
    for (r, row) in cell_map.iter().enumerate().take(rows) {
        for (c, &zid) in row.iter().enumerate().take(columns) {
            if let Some(entry) = bounds.iter_mut().find(|e| e.0 == zid) {
                entry.1 = entry.1.min(r);
                entry.2 = entry.2.max(r);
                entry.3 = entry.3.min(c);
                entry.4 = entry.4.max(c);
            } else {
                bounds.push((zid, r, r, c, c));
            }
        }
    }
    bounds.sort_by_key(|e| (e.1, e.3, e.0));
    bounds
        .into_iter()
        .enumerate()
        .map(|(seq, (_, r0, r1, c0, c1))| {
            let x = col_starts[c0];
            let y = row_starts[r0];
            let w = (col_starts[c1 + 1] - x).max(MIN_CANVAS_W);
            let h = (row_starts[r1 + 1] - y).max(MIN_CANVAS_H);
            clamp_canvas_zone(NormalizedZone {
                index: seq,
                x,
                y,
                width: w,
                height: h,
            })
        })
        .collect()
}

impl EditorSnapshot {
    pub fn resolve(&self, work_area: RectI) -> Vec<ResolvedZone> {
        match self.mode {
            ZoneLayoutType::None => Vec::new(),
            ZoneLayoutType::Focus => crate::core::geometry::resolve_focus_zones(
                work_area,
                self.canvas_zones.len().max(1),
                self.zone_gap,
            ),
            ZoneLayoutType::Grid => resolve_grid_zones(
                work_area,
                self.rows,
                self.columns,
                &self.row_weights,
                &self.col_weights,
                &self.cell_map,
                self.zone_gap,
            ),
            ZoneLayoutType::Canvas => {
                resolve_canvas_zones(work_area, &self.canvas_zones, self.zone_gap)
            }
        }
    }

    pub fn to_zone_layout(&self, id: String, name: String, built_in: bool) -> ZoneLayout {
        match self.mode {
            ZoneLayoutType::Grid | ZoneLayoutType::None => ZoneLayout::new_grid(
                id,
                name,
                built_in,
                self.rows,
                self.columns,
                normalize_weights_to_100(&self.row_weights, self.rows),
                normalize_weights_to_100(&self.col_weights, self.columns),
                compact_cell_map(&self.cell_map),
                Some(self.zone_gap),
            ),
            ZoneLayoutType::Canvas | ZoneLayoutType::Focus => ZoneLayout::new_canvas(
                id,
                name,
                built_in,
                self.canvas_zones
                    .iter()
                    .enumerate()
                    .map(|(i, z)| {
                        let mut c = clamp_canvas_zone(z.clone());
                        c.index = i;
                        c
                    })
                    .collect(),
                Some(self.zone_gap),
            ),
        }
    }

    /// 网格就地精确切分（复刻并超越 PowerToys FancyZones 点击/Shift 切分）
    /// - `horizontal == false`: 沿 X 轴纵切（左右一分为二）
    /// - `horizontal == true`: 沿 Y 轴横切（上下一分为二）
    /// - `abs_fraction`: 0.0..1.0 相对整块工作区的切分位置
    pub fn split_grid_zone_at(
        &mut self,
        target_zone_id: usize,
        horizontal: bool,
        abs_fraction: f64,
    ) -> bool {
        if self.mode != ZoneLayoutType::Grid {
            return false;
        }
        let mut r0 = self.rows;
        let mut r1 = 0usize;
        let mut c0 = self.columns;
        let mut c1 = 0usize;
        let mut found = false;
        for (r, row) in self.cell_map.iter().enumerate().take(self.rows) {
            for (c, &cid) in row.iter().enumerate().take(self.columns) {
                if cid == target_zone_id {
                    found = true;
                    r0 = r0.min(r);
                    r1 = r1.max(r);
                    c0 = c0.min(c);
                    c1 = c1.max(c);
                }
            }
        }
        if !found {
            return false;
        }

        let new_zone_id = self
            .cell_map
            .iter()
            .flat_map(|r| r.iter())
            .copied()
            .max()
            .unwrap_or(0)
            + 1;

        if !horizontal {
            // 纵切：若目标区已跨越多个列，优先沿最接近光标的内部列边界直接拆开（不增加轨道数！）
            let mut col_starts = vec![0.0f64; self.columns + 1];
            for c in 0..self.columns {
                col_starts[c + 1] = col_starts[c] + self.col_weights[c] / 100.0;
            }
            if c1 > c0 {
                let mut best_split = c0 + 1;
                let mut best_dist = f64::MAX;
                for (split_c, &cs) in col_starts.iter().enumerate().take(c1 + 1).skip(c0 + 1) {
                    let d = (cs - abs_fraction).abs();
                    if d < best_dist {
                        best_dist = d;
                        best_split = split_c;
                    }
                }
                for row in self.cell_map.iter_mut().take(r1 + 1).skip(r0) {
                    for cell in row.iter_mut().take(c1 + 1).skip(best_split) {
                        if *cell == target_zone_id {
                            *cell = new_zone_id;
                        }
                    }
                }
                self.cell_map = compact_cell_map(&self.cell_map);
                return true;
            }
            if self.columns >= MAX_GRID_DIM {
                return false;
            }
            // 在第 c0 列内部按精确比例一分为二
            let col_start = col_starts[c0];
            let col_span = (self.col_weights[c0] / 100.0).max(0.01);
            let local_ratio = clamp_finite_f64((abs_fraction - col_start) / col_span, 0.12, 0.88);
            let total_w = self.col_weights[c0];
            let w_left = (total_w * local_ratio).max(MIN_GRID_TRACK_PCT / 2.0);
            let w_right = (total_w - w_left).max(MIN_GRID_TRACK_PCT / 2.0);
            self.col_weights[c0] = w_left;
            self.col_weights.insert(c0 + 1, w_right);
            self.columns += 1;
            self.col_weights = normalize_weights_to_100(&self.col_weights, self.columns);

            for r in 0..self.rows {
                let orig = self.cell_map[r][c0];
                let inserted = if r >= r0 && r <= r1 && orig == target_zone_id {
                    new_zone_id
                } else {
                    orig
                };
                self.cell_map[r].insert(c0 + 1, inserted);
            }
            self.cell_map = compact_cell_map(&self.cell_map);
            true
        } else {
            // 横切：若目标区已跨越多个行，沿最接近光标的内部行边界直接拆开
            let mut row_starts = vec![0.0f64; self.rows + 1];
            for r in 0..self.rows {
                row_starts[r + 1] = row_starts[r] + self.row_weights[r] / 100.0;
            }
            if r1 > r0 {
                let mut best_split = r0 + 1;
                let mut best_dist = f64::MAX;
                for (split_r, &rs) in row_starts.iter().enumerate().take(r1 + 1).skip(r0 + 1) {
                    let d = (rs - abs_fraction).abs();
                    if d < best_dist {
                        best_dist = d;
                        best_split = split_r;
                    }
                }
                for row in self.cell_map.iter_mut().take(r1 + 1).skip(best_split) {
                    for cell in row.iter_mut().take(c1 + 1).skip(c0) {
                        if *cell == target_zone_id {
                            *cell = new_zone_id;
                        }
                    }
                }
                self.cell_map = compact_cell_map(&self.cell_map);
                return true;
            }
            if self.rows >= MAX_GRID_DIM {
                return false;
            }
            let row_start = row_starts[r0];
            let row_span = (self.row_weights[r0] / 100.0).max(0.01);
            let local_ratio = clamp_finite_f64((abs_fraction - row_start) / row_span, 0.12, 0.88);
            let total_h = self.row_weights[r0];
            let h_top = (total_h * local_ratio).max(MIN_GRID_TRACK_PCT / 2.0);
            let h_bot = (total_h - h_top).max(MIN_GRID_TRACK_PCT / 2.0);
            self.row_weights[r0] = h_top;
            self.row_weights.insert(r0 + 1, h_bot);
            self.rows += 1;
            self.row_weights = normalize_weights_to_100(&self.row_weights, self.rows);

            let mut new_row = self.cell_map[r0].clone();
            for cell in new_row.iter_mut().take(c1 + 1).skip(c0) {
                if *cell == target_zone_id {
                    *cell = new_zone_id;
                }
            }
            self.cell_map.insert(r0 + 1, new_row);
            self.cell_map = compact_cell_map(&self.cell_map);
            true
        }
    }

    /// 将 GridSlicerPreview 精准映射为传给 split_grid_zone_at 的绝对轨道比例，
    /// 消除存在 zone_gap 时单轨切分比例偏移，确保 50%/33.3%/25% 所见即所得落刀。
    pub(super) fn zone_split_abs_fraction(
        &self,
        target_zone_id: usize,
        horizontal: bool,
        slicer: &GridSlicerPreview,
    ) -> f64 {
        if self.mode != ZoneLayoutType::Grid {
            return slicer.abs_fraction;
        }
        let mut r0 = self.rows;
        let mut r1 = 0usize;
        let mut c0 = self.columns;
        let mut c1 = 0usize;
        let mut found = false;
        for (r, row) in self.cell_map.iter().enumerate().take(self.rows) {
            for (c, &cid) in row.iter().enumerate().take(self.columns) {
                if cid == target_zone_id {
                    found = true;
                    r0 = r0.min(r);
                    r1 = r1.max(r);
                    c0 = c0.min(c);
                    c1 = c1.max(c);
                }
            }
        }
        if !found {
            return slicer.abs_fraction;
        }
        if !horizontal && c0 == c1 {
            let start: f64 = self.col_weights[..c0].iter().sum::<f64>() / 100.0;
            let span = self.col_weights[c0] / 100.0;
            clamp_finite_f64(start + slicer.local_ratio * span, 0.01, 0.99)
        } else if horizontal && r0 == r1 {
            let start: f64 = self.row_weights[..r0].iter().sum::<f64>() / 100.0;
            let span = self.row_weights[r0] / 100.0;
            clamp_finite_f64(start + slicer.local_ratio * span, 0.01, 0.99)
        } else {
            slicer.abs_fraction
        }
    }

    /// 合并网格中所有被框选命中的区域（按外接矩形闭包含，自动折叠全同冗余行列）
    pub fn merge_grid_zones(&mut self, zone_ids: &[usize]) -> bool {
        if self.mode != ZoneLayoutType::Grid || zone_ids.len() < 2 {
            return false;
        }
        let mut r0 = self.rows;
        let mut r1 = 0usize;
        let mut c0 = self.columns;
        let mut c1 = 0usize;
        let mut found = false;
        for (r, row) in self.cell_map.iter().enumerate().take(self.rows) {
            for (c, cid) in row.iter().enumerate().take(self.columns) {
                if zone_ids.contains(cid) {
                    found = true;
                    r0 = r0.min(r);
                    r1 = r1.max(r);
                    c0 = c0.min(c);
                    c1 = c1.max(c);
                }
            }
        }
        if !found {
            return false;
        }
        let target_id = zone_ids[0];
        let mut changed = false;
        for row in self.cell_map.iter_mut().take(r1 + 1).skip(r0) {
            for cell in row.iter_mut().take(c1 + 1).skip(c0) {
                if *cell != target_id {
                    *cell = target_id;
                    changed = true;
                }
            }
        }
        if !changed {
            return false;
        }
        self.prune_redundant_grid_tracks();
        self.cell_map = compact_cell_map(&self.cell_map);
        true
    }

    /// 折叠相邻两行或两列完全相同的冗余网格轨道（保持网格拓扑干净整洁）
    pub(super) fn prune_redundant_grid_tracks(&mut self) {
        // 合并完全相同的相邻列
        let mut c = 0usize;
        while c + 1 < self.columns {
            let identical = (0..self.rows).all(|r| self.cell_map[r][c] == self.cell_map[r][c + 1]);
            if identical {
                let merged_w = self.col_weights[c] + self.col_weights[c + 1];
                self.col_weights[c] = merged_w;
                self.col_weights.remove(c + 1);
                for r in 0..self.rows {
                    self.cell_map[r].remove(c + 1);
                }
                self.columns -= 1;
            } else {
                c += 1;
            }
        }
        // 合并完全相同的相邻行
        let mut r = 0usize;
        while r + 1 < self.rows {
            if self.cell_map[r] == self.cell_map[r + 1] {
                let merged_h = self.row_weights[r] + self.row_weights[r + 1];
                self.row_weights[r] = merged_h;
                self.row_weights.remove(r + 1);
                self.cell_map.remove(r + 1);
                self.rows -= 1;
            } else {
                r += 1;
            }
        }
        self.col_weights = normalize_weights_to_100(&self.col_weights, self.columns);
        self.row_weights = normalize_weights_to_100(&self.row_weights, self.rows);
    }

    /// 删除指定网格分区（自动并入相邻最优邻居，确保不出现空洞）
    pub fn delete_grid_zone(&mut self, zone_id: usize) -> bool {
        if self.mode != ZoneLayoutType::Grid {
            return false;
        }
        let mut neighbor: Option<usize> = None;
        for r in 0..self.rows {
            for c in 0..self.columns {
                if self.cell_map[r][c] == zone_id {
                    let probes = [
                        (r, c.wrapping_sub(1)),
                        (r, c + 1),
                        (r.wrapping_sub(1), c),
                        (r + 1, c),
                    ];
                    for (pr, pc) in probes {
                        if pr < self.rows && pc < self.columns {
                            let cand = self.cell_map[pr][pc];
                            if cand != zone_id {
                                neighbor = Some(cand);
                                break;
                            }
                        }
                    }
                }
                if neighbor.is_some() {
                    break;
                }
            }
            if neighbor.is_some() {
                break;
            }
        }
        let Some(nb) = neighbor else {
            return false;
        };
        self.merge_grid_zones(&[nb, zone_id])
    }

    /// 拖动网格内部某条分隔线，调整相邻两条轨道权重
    pub fn move_grid_divider(
        &mut self,
        is_vertical: bool,
        track_index: usize,
        new_pos_fraction: f64,
    ) -> bool {
        if self.mode != ZoneLayoutType::Grid {
            return false;
        }
        let weights = if is_vertical {
            if track_index + 1 >= self.columns {
                return false;
            }
            &mut self.col_weights
        } else {
            if track_index + 1 >= self.rows {
                return false;
            }
            &mut self.row_weights
        };
        let prefix: f64 = weights[..track_index].iter().sum();
        let pair_sum = weights[track_index] + weights[track_index + 1];
        let min_w = MIN_GRID_TRACK_PCT.min((pair_sum * 0.4).max(0.0));
        let desired_first = clamp_finite_f64(new_pos_fraction * 100.0 - prefix, min_w, pair_sum - min_w);
        let next_first = (desired_first * 10.0).round() / 10.0;
        let next_second = ((pair_sum - next_first) * 10.0).round() / 10.0;
        if (weights[track_index] - next_first).abs() < 0.05 {
            return false;
        }
        weights[track_index] = next_first;
        weights[track_index + 1] = next_second;
        true
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// 4. 悬浮控制舱按钮几何与交互状态
// ─────────────────────────────────────────────────────────────────────────────

pub struct OpenEditorRequest {
    pub monitor_id: Option<String>,
    pub desktop_id: Option<String>,
    pub layout_id: Option<String>,
    pub restore_settings_hwnd: Option<isize>,
    pub ui_lang: String,
    pub return_to_hub: bool,
    pub initial_mode: Option<ZoneLayoutType>,
    pub custom_name: Option<String>,
    pub is_new_custom: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorCloseOutcome {
    StillOpen,
    Closed { saved: bool, return_to_hub: bool },
}


pub(crate) fn resolve_active_canvas_zone(
    mode: ZoneLayoutType,
    drag_canvas_zone: Option<usize>,
    hovered_zone: Option<usize>,
    selected_zone: Option<usize>,
    zone_count: usize,
) -> Option<usize> {
    if mode != ZoneLayoutType::Canvas || zone_count == 0 {
        return None;
    }
    let valid = |idx: Option<usize>| idx.filter(|&i| i < zone_count);
    valid(drag_canvas_zone)
        .or_else(|| valid(hovered_zone))
        .or_else(|| valid(selected_zone))
}

/// 纯函数：计算 Canvas 区域渲染次序，将唯一激活区置顶至末尾，消除重叠区边框与 8 向手柄遮挡
pub(crate) fn canvas_render_order(zone_count: usize, active_zone: Option<usize>) -> Vec<usize> {
    let mut order: Vec<usize> = (0..zone_count).collect();
    if let Some(active) = active_zone
        && let Some(pos) = order.iter().position(|&i| i == active) {
            order.remove(pos);
            order.push(active);
        }
    order
}

// ─────────────────────────────────────────────────────────────────────────────
// 7. 纯数学与交互状态机单元测试（MECE 覆盖全核心路径）
// ─────────────────────────────────────────────────────────────────────────────
