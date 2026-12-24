// ─────────────────────────────────────────────────────────────────────────────
// settings_control/wm_layout_preview.rs — 磁吸分屏预览区画布内联编辑引擎
//
// 支持：点击分区选中、拖动分区四边调整大小（共享分割线自动联动相邻分区）、
// 左右/上下拆分新增分区、删除选中分区；首次编辑自动将栅格布局无损转为 Canvas
// 布局并同步宿主持久化。所有几何算法均为纯函数并附带单元测试。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::views::settings_view::SnapZoneRect;

/// 新建布局预览的临时布局 ID：编辑仅更新 `ui_values["wm_new_preview_layout"]`，不写入宿主配置
pub(super) const WM_CREATE_PREVIEW_ID: &str = "__wm_create_preview__";

/// 归一化并四舍五入到 4 位小数（百分比坐标统一使用 0..1）
fn round_zone_pct(v: f32) -> f32 {
    (v.clamp(0.0, 1.0) * 10000.0).round() / 10000.0
}

/// 返回面积最大的分区下标（用于未手动选中分区时的默认拆分目标）
pub(super) fn largest_preview_zone_index(zones: &[SnapZoneRect]) -> usize {
    zones
        .iter()
        .enumerate()
        .max_by(|a, b| {
            (a.1.w_pct * a.1.h_pct)
                .partial_cmp(&(b.1.w_pct * b.1.h_pct))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
        .unwrap_or(0)
}

/// 将选中分区一分为二（left_right=true 左右拆分，否则上下拆分），新分区追加到末尾并返回其下标
pub(super) fn split_preview_zone(
    zones: &mut Vec<SnapZoneRect>,
    idx: usize,
    left_right: bool,
) -> Option<usize> {
    let src = zones.get(idx)?.clone();
    let min_side = 0.06f32;
    if left_right {
        if src.w_pct < min_side * 2.0 {
            return None;
        }
        let first = round_zone_pct(src.w_pct / 2.0);
        let second = round_zone_pct(src.w_pct - first);
        zones[idx].w_pct = first;
        zones.push(SnapZoneRect {
            index: zones.len() + 1,
            x_pct: round_zone_pct(src.x_pct + first),
            y_pct: src.y_pct,
            w_pct: second,
            h_pct: src.h_pct,
        });
    } else {
        if src.h_pct < min_side * 2.0 {
            return None;
        }
        let first = round_zone_pct(src.h_pct / 2.0);
        let second = round_zone_pct(src.h_pct - first);
        zones[idx].h_pct = first;
        zones.push(SnapZoneRect {
            index: zones.len() + 1,
            x_pct: src.x_pct,
            y_pct: round_zone_pct(src.y_pct + first),
            w_pct: src.w_pct,
            h_pct: second,
        });
    }
    Some(zones.len() - 1)
}

/// 删除指定分区（至少保留一个分区，删除后重排编号）
pub(super) fn delete_preview_zone(zones: &mut Vec<SnapZoneRect>, idx: usize) -> bool {
    if zones.len() <= 1 || idx >= zones.len() {
        return false;
    }
    zones.remove(idx);
    for (i, z) in zones.iter_mut().enumerate() {
        z.index = i + 1;
    }
    true
}

/// 在自由画布中动态添加一个独立区块（错位叠放，便于立刻看到并拖动/调整），返回新增区块下标
pub(super) fn add_free_preview_zone(zones: &mut Vec<SnapZoneRect>) -> usize {
    const SIZE: f32 = 0.4;
    let n = zones.len();
    let step = (n % 4) as f32 * 0.05;
    let x = round_zone_pct((0.30 + step).clamp(0.0, 1.0 - SIZE));
    let y = round_zone_pct((0.30 + step).clamp(0.0, 1.0 - SIZE));
    zones.push(SnapZoneRect {
        index: n + 1,
        x_pct: x,
        y_pct: y,
        w_pct: SIZE,
        h_pct: SIZE,
    });
    n
}

/// 调整区块宽度：扩宽时优先向右侧扩展，右侧贴边后自动借用左侧空间（左移 X 补足）；缩窄时保持左缘不动
fn apply_zone_width(z: &mut SnapZoneRect, target_w: f32) {
    const MIN: f32 = 0.05;
    let old_w = z.w_pct;
    let target = round_zone_pct(target_w.clamp(MIN, 1.0));
    if target >= old_w {
        let right_space = (1.0 - (z.x_pct + old_w)).max(0.0);
        let left_space = z.x_pct.max(0.0);
        let grow = (target - old_w).max(0.0);
        let grow_right = grow.min(right_space);
        let grow_left = (grow - grow_right).max(0.0).min(left_space);
        z.x_pct = round_zone_pct((z.x_pct - grow_left).max(0.0));
        z.w_pct = round_zone_pct((old_w + grow_right + grow_left).clamp(MIN, 1.0));
    } else {
        z.w_pct = round_zone_pct(target.max(MIN));
    }
}

/// 调整区块高度：增高时优先向下扩展，底部贴边后自动借用上方空间（上移 Y 补足）；缩矮时保持上缘不动
fn apply_zone_height(z: &mut SnapZoneRect, target_h: f32) {
    const MIN: f32 = 0.05;
    let old_h = z.h_pct;
    let target = round_zone_pct(target_h.clamp(MIN, 1.0));
    if target >= old_h {
        let down_space = (1.0 - (z.y_pct + old_h)).max(0.0);
        let up_space = z.y_pct.max(0.0);
        let grow = (target - old_h).max(0.0);
        let grow_down = grow.min(down_space);
        let grow_up = (grow - grow_down).max(0.0).min(up_space);
        z.y_pct = round_zone_pct((z.y_pct - grow_up).max(0.0));
        z.h_pct = round_zone_pct((old_h + grow_down + grow_up).clamp(MIN, 1.0));
    } else {
        z.h_pct = round_zone_pct(target.max(MIN));
    }
}

/// 直接设置选中区块的百分比尺寸或位置（0..100，field: w/h/x/y），自动限制在画布内且不小于最小尺寸
pub(super) fn set_preview_zone_pct(
    zones: &mut [SnapZoneRect],
    idx: usize,
    field: &str,
    value_pct: f32,
) -> bool {
    let Some(z) = zones.get_mut(idx) else {
        return false;
    };
    if !value_pct.is_finite() {
        return false;
    }
    let before = (z.x_pct, z.y_pct, z.w_pct, z.h_pct);
    let target = (value_pct / 100.0).clamp(0.0, 1.0);
    match field {
        "w" => apply_zone_width(z, target),
        "h" => apply_zone_height(z, target),
        "x" => {
            let max_x = (1.0 - z.w_pct).max(0.0);
            z.x_pct = round_zone_pct(target.clamp(0.0, max_x));
        }
        "y" => {
            let max_y = (1.0 - z.h_pct).max(0.0);
            z.y_pct = round_zone_pct(target.clamp(0.0, max_y));
        }
        _ => return false,
    }
    (z.x_pct, z.y_pct, z.w_pct, z.h_pct) != before
}

/// 按百分比步进调整选中区块的尺寸或位置（field: w/h/x/y），宽高增减自动利用两侧可用空间
pub(super) fn nudge_preview_zone(
    zones: &mut [SnapZoneRect],
    idx: usize,
    field: &str,
    delta: f32,
) -> bool {
    const MIN: f32 = 0.05;
    let Some(z) = zones.get_mut(idx) else {
        return false;
    };
    let before = (z.x_pct, z.y_pct, z.w_pct, z.h_pct);
    match field {
        "w" => apply_zone_width(z, (z.w_pct + delta).clamp(MIN, 1.0)),
        "h" => apply_zone_height(z, (z.h_pct + delta).clamp(MIN, 1.0)),
        "x" => {
            let max_x = (1.0 - z.w_pct).max(0.0);
            z.x_pct = round_zone_pct((z.x_pct + delta).clamp(0.0, max_x));
        }
        "y" => {
            let max_y = (1.0 - z.h_pct).max(0.0);
            z.y_pct = round_zone_pct((z.y_pct + delta).clamp(0.0, max_y));
        }
        _ => return false,
    }
    (z.x_pct, z.y_pct, z.w_pct, z.h_pct) != before
}

/// 自由布局拖动：移动整个区块位置并限制在画布内
pub(super) fn move_preview_zone(zones: &mut [SnapZoneRect], idx: usize, dx: f32, dy: f32) {
    let Some(z) = zones.get_mut(idx) else {
        return;
    };
    let max_x = (1.0 - z.w_pct).max(0.0);
    let max_y = (1.0 - z.h_pct).max(0.0);
    z.x_pct = round_zone_pct((z.x_pct + dx).clamp(0.0, max_x));
    z.y_pct = round_zone_pct((z.y_pct + dy).clamp(0.0, max_y));
}

/// 自由布局拖边缩放：只调整当前区块自身四边，不联动相邻分区
pub(super) fn resize_preview_zone_free(
    zones: &mut [SnapZoneRect],
    idx: usize,
    edge: &str,
    dx: f32,
    dy: f32,
) {
    const MIN: f32 = 0.06;
    let Some(base) = zones.get(idx).cloned() else {
        return;
    };
    let (x1, y1, x2, y2) = (
        base.x_pct,
        base.y_pct,
        base.x_pct + base.w_pct,
        base.y_pct + base.h_pct,
    );
    match edge {
        "left" => {
            let upper = (x2 - MIN).max(0.0);
            let nx1 = round_zone_pct((x1 + dx).clamp(0.0, upper));
            zones[idx].x_pct = nx1;
            zones[idx].w_pct = round_zone_pct((x2 - nx1).max(MIN));
        }
        "right" => {
            let lower = (x1 + MIN).min(1.0);
            let nx2 = round_zone_pct((x2 + dx).clamp(lower, 1.0));
            zones[idx].w_pct = round_zone_pct((nx2 - x1).max(MIN));
        }
        "top" => {
            let upper = (y2 - MIN).max(0.0);
            let ny1 = round_zone_pct((y1 + dy).clamp(0.0, upper));
            zones[idx].y_pct = ny1;
            zones[idx].h_pct = round_zone_pct((y2 - ny1).max(MIN));
        }
        "bottom" => {
            let lower = (y1 + MIN).min(1.0);
            let ny2 = round_zone_pct((y2 + dy).clamp(lower, 1.0));
            zones[idx].h_pct = round_zone_pct((ny2 - y1).max(MIN));
        }
        _ => {}
    }
}

/// 拖动分区边缘调整大小：自动带动与旧边界贴合的相邻分区同步移动（栅格分割线联动），并限制最小尺寸与画布边界
pub(super) fn resize_preview_zone(zones: &mut [SnapZoneRect], idx: usize, edge: &str, dx: f32, dy: f32) {
    const MIN: f32 = 0.06;
    const EPS: f32 = 0.015;
    let Some(base) = zones.get(idx).cloned() else {
        return;
    };
    let (x1, y1, x2, y2) = (
        base.x_pct,
        base.y_pct,
        base.x_pct + base.w_pct,
        base.y_pct + base.h_pct,
    );
    match edge {
        "left" => {
            let mut min_x1 = 0.0f32;
            let mut neighbors = Vec::new();
            for (j, z) in zones.iter().enumerate() {
                if j == idx {
                    continue;
                }
                let v_overlap = z.y_pct.max(y1) < (z.y_pct + z.h_pct).min(y2) - 0.001;
                if v_overlap && ((z.x_pct + z.w_pct) - x1).abs() <= EPS {
                    min_x1 = min_x1.max(z.x_pct + MIN);
                    neighbors.push(j);
                }
            }
            let upper = (x2 - MIN).max(MIN);
            let lower = min_x1.clamp(0.0, upper);
            let nx1 = (x1 + dx).clamp(lower, upper);
            zones[idx].x_pct = nx1;
            zones[idx].w_pct = x2 - nx1;
            for j in neighbors {
                zones[j].w_pct = (nx1 - zones[j].x_pct).max(MIN);
            }
        }
        "right" => {
            let mut max_x2 = 1.0f32;
            let mut neighbors = Vec::new();
            for (j, z) in zones.iter().enumerate() {
                if j == idx {
                    continue;
                }
                let v_overlap = z.y_pct.max(y1) < (z.y_pct + z.h_pct).min(y2) - 0.001;
                if v_overlap && (z.x_pct - x2).abs() <= EPS {
                    max_x2 = max_x2.min(z.x_pct + z.w_pct - MIN);
                    neighbors.push(j);
                }
            }
            let lower = (x1 + MIN).min(1.0);
            let upper = max_x2.max(lower);
            let nx2 = (x2 + dx).clamp(lower, upper);
            zones[idx].w_pct = nx2 - x1;
            for j in neighbors {
                let old_right = zones[j].x_pct + zones[j].w_pct;
                zones[j].x_pct = nx2;
                zones[j].w_pct = (old_right - nx2).max(MIN);
            }
        }
        "top" => {
            let mut min_y1 = 0.0f32;
            let mut neighbors = Vec::new();
            for (j, z) in zones.iter().enumerate() {
                if j == idx {
                    continue;
                }
                let h_overlap = z.x_pct.max(x1) < (z.x_pct + z.w_pct).min(x2) - 0.001;
                if h_overlap && ((z.y_pct + z.h_pct) - y1).abs() <= EPS {
                    min_y1 = min_y1.max(z.y_pct + MIN);
                    neighbors.push(j);
                }
            }
            let upper = (y2 - MIN).max(MIN);
            let lower = min_y1.clamp(0.0, upper);
            let ny1 = (y1 + dy).clamp(lower, upper);
            zones[idx].y_pct = ny1;
            zones[idx].h_pct = y2 - ny1;
            for j in neighbors {
                zones[j].h_pct = (ny1 - zones[j].y_pct).max(MIN);
            }
        }
        "bottom" => {
            let mut max_y2 = 1.0f32;
            let mut neighbors = Vec::new();
            for (j, z) in zones.iter().enumerate() {
                if j == idx {
                    continue;
                }
                let h_overlap = z.x_pct.max(x1) < (z.x_pct + z.w_pct).min(x2) - 0.001;
                if h_overlap && (z.y_pct - y2).abs() <= EPS {
                    max_y2 = max_y2.min(z.y_pct + z.h_pct - MIN);
                    neighbors.push(j);
                }
            }
            let lower = (y1 + MIN).min(1.0);
            let upper = max_y2.max(lower);
            let ny2 = (y2 + dy).clamp(lower, upper);
            zones[idx].h_pct = ny2 - y1;
            for j in neighbors {
                let old_bottom = zones[j].y_pct + zones[j].h_pct;
                zones[j].y_pct = ny2;
                zones[j].h_pct = (old_bottom - ny2).max(MIN);
            }
        }
        _ => {}
    }
}

/// 以当前分区几何构造权威 Canvas 布局 JSON（保留 id/name/热键等属性，移除旧网格字段）
pub(super) fn canvas_layout_from_zones(layout: &Value, zones: &[SnapZoneRect]) -> Value {
    let mut out = layout.clone();
    if let Some(obj) = out.as_object_mut() {
        obj.insert("type".into(), json!("canvas"));
        for key in [
            "rows",
            "columns",
            "rowPercents",
            "colPercents",
            "cellMap",
            "rowWeights",
            "colWeights",
            "cellChildMap",
        ] {
            obj.remove(key);
        }
        obj.insert("zoneCount".into(), json!(zones.len()));
        let arr: Vec<Value> = zones
            .iter()
            .enumerate()
            .map(|(i, z)| {
                json!({
                    "id": i,
                    "x": round_zone_pct(z.x_pct),
                    "y": round_zone_pct(z.y_pct),
                    "w": round_zone_pct(z.w_pct),
                    "h": round_zone_pct(z.h_pct),
                })
            })
            .collect();
        obj.insert("zones".into(), Value::Array(arr));
    }
    out
}

fn snap_layouts_from_domain(dom: &Value) -> Vec<Value> {
    dom.pointer("/settings/snapZones/layouts")
        .or_else(|| dom.pointer("/snapZones/layouts"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn set_domain_snap_layouts(dom: &mut Value, layouts: Vec<Value>) {
    let pointer = if dom.pointer("/settings/snapZones/layouts").is_some() {
        "/settings/snapZones/layouts"
    } else if dom.pointer("/snapZones/layouts").is_some() {
        "/snapZones/layouts"
    } else {
        ""
    };
    if pointer.is_empty() {
        write_dotted_value(dom, "settings.snapZones.layouts", json!(layouts));
    } else if let Some(arr) = dom.pointer_mut(pointer).and_then(Value::as_array_mut) {
        *arr = layouts;
    }
}

/// 预览区分区缩放拖拽手柄（四边各一条 8px 热区 + 视觉抓手）
#[allow(clippy::too_many_arguments)]
pub(super) fn render_preview_zone_edge_handle(
    edge: &'static str,
    zone_idx: usize,
    layout_id: String,
    template: Value,
    zones_snapshot: Vec<SnapZoneRect>,
    stage_w: f32,
    stage_h: f32,
    selected: bool,
    free_mode: bool,
    pal: GpuiPalette,
    cx: &mut Context<SettingsAppView>,
) -> Stateful<Div> {
    let vertical = edge == "left" || edge == "right";
    let grip_color = if selected { pal.accent } else { pal.border_strong };
    div()
        .id(SharedString::from(format!("wm-zone-h-{zone_idx}-{edge}")))
        .absolute()
        .flex()
        .items_center()
        .justify_center()
        .when(vertical, |d| d.cursor_col_resize())
        .when(!vertical, |d| d.cursor_row_resize())
        .when(edge == "left", |d| d.left(px(0.0)).top(px(0.0)).w(px(8.0)).h_full())
        .when(edge == "right", |d| d.right(px(0.0)).top(px(0.0)).w(px(8.0)).h_full())
        .when(edge == "top", |d| d.left(px(0.0)).top(px(0.0)).w_full().h(px(8.0)))
        .when(edge == "bottom", |d| d.left(px(0.0)).bottom(px(0.0)).w_full().h(px(8.0)))
        .hover(move |s| s.bg(hex_alpha(pal.accent_hex, 0x55)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                cx.stop_propagation();
                this.ui_values
                    .insert("wm_preview_sel".into(), json!(zone_idx));
                let orig: Vec<Value> = zones_snapshot
                    .iter()
                    .map(|z| json!([z.x_pct, z.y_pct, z.w_pct, z.h_pct]))
                    .collect();
                let start_x: f32 = ev.position.x.into();
                let start_y: f32 = ev.position.y.into();
                this.ui_values.insert(
                    "wm_preview_drag".into(),
                    json!({
                        "layoutId": layout_id,
                        "edge": edge,
                        "freeMode": free_mode,
                        "zoneIdx": zone_idx,
                        "startX": start_x,
                        "startY": start_y,
                        "stageW": stage_w,
                        "stageH": stage_h,
                        "origZones": orig,
                        "template": template,
                    }),
                );
                cx.notify();
            }),
        )
        .when(vertical, |d| {
            d.child(
                div()
                    .w(px(2.0))
                    .h(px(22.0))
                    .rounded(px(99.0))
                    .bg(grip_color),
            )
        })
        .when(!vertical, |d| {
            d.child(
                div()
                    .w(px(22.0))
                    .h(px(2.0))
                    .rounded(px(99.0))
                    .bg(grip_color),
            )
        })
}

/// 选中区块的百分比步进调节行（标签 + [-] 当前百分比 [+]），修改后立即写回画布布局
#[allow(clippy::too_many_arguments)]
pub(super) fn render_zone_pct_stepper(
    id_prefix: &'static str,
    field: &'static str,
    label: &str,
    _value_pct: i32,
    pct_input: gpui_kit::Entity<gpui_kit::component::input::InputState>,
    zones: Vec<SnapZoneRect>,
    raw_layouts: Vec<Value>,
    layout_id: String,
    template: Value,
    zone_idx: usize,
    pal: GpuiPalette,
    cx: &mut Context<SettingsAppView>,
) -> Div {
    let zones_dec = zones.clone();
    let raw_dec = raw_layouts.clone();
    let lid_dec = layout_id.clone();
    let tpl_dec = template.clone();
    let zones_inc = zones;
    let raw_inc = raw_layouts;
    let lid_inc = layout_id;
    let tpl_inc = template;
    let dec = std_button(
        SharedString::from(format!("{id_prefix}-dec")),
        "-",
        BTN_H_COMPACT,
    )
    .outline()
    .flex_shrink_0()
    .w(crate::typography::spx(BTN_H_COMPACT))
    .px(px(0.0))
    .on_click(cx.listener(move |this, _, _, cx| {
        let mut next = zones_dec.clone();
        if nudge_preview_zone(&mut next, zone_idx, field, -0.01) {
            this.apply_wm_preview_zones(&raw_dec, &lid_dec, &tpl_dec, &next, cx);
        }
    }));
    let inc = std_button(
        SharedString::from(format!("{id_prefix}-inc")),
        "+",
        BTN_H_COMPACT,
    )
    .outline()
    .flex_shrink_0()
    .w(crate::typography::spx(BTN_H_COMPACT))
    .px(px(0.0))
    .on_click(cx.listener(move |this, _, _, cx| {
        let mut next = zones_inc.clone();
        if nudge_preview_zone(&mut next, zone_idx, field, 0.01) {
            this.apply_wm_preview_zones(&raw_inc, &lid_inc, &tpl_inc, &next, cx);
        }
    }));
    h_dir()
        .w_full()
        .min_w_0()
        .items_center()
        .gap(px(4.0))
        .child(
            div()
                .w(px(16.0))
                .flex_shrink_0()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_muted)
                .child(label.to_string()),
        )
        .child(dec)
        .child(
            div().flex_1().min_w(px(40.0)).child(
                t3k_input(&pct_input, BTN_H_COMPACT)
                    .text_center()
                    .px(crate::typography::spx(4.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD),
            ),
        )
        .child(inc)
}

impl SettingsAppView {
    /// 将预览区内联编辑后的分区几何写回当前布局（转为 Canvas 布局）并静默同步宿主
    pub(super) fn apply_wm_preview_zones(
        &mut self,
        raw_layouts: &[Value],
        layout_id: &str,
        template: &Value,
        zones: &[SnapZoneRect],
        cx: &mut Context<Self>,
    ) {
        let updated = canvas_layout_from_zones(template, zones);
        if layout_id == WM_CREATE_PREVIEW_ID {
            self.ui_values
                .insert("wm_new_preview_layout".into(), updated);
            cx.notify();
            return;
        }
        let mut next_lays: Vec<Value> = raw_layouts.to_vec();
        if let Some(pos) = next_lays
            .iter()
            .position(|l| l.get("id").and_then(Value::as_str) == Some(layout_id))
        {
            next_lays[pos] = updated;
        } else {
            next_lays.push(updated);
        }
        let dom = self
            .domains
            .entry("window_manager".into())
            .or_insert_with(|| json!({}));
        set_domain_snap_layouts(dom, next_lays.clone());
        write_dotted_value(
            dom,
            "settings.snapZones.activeLayoutId",
            json!(layout_id),
        );
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "windowManager.updateSettings",
                json!({ "settings": { "snapZones": { "layouts": next_lays, "activeLayoutId": layout_id } } }),
            );
        }
        cx.notify();
    }

    pub(super) fn handle_wm_preview_drag_move(
        &mut self,
        ev: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(drag) = self.ui_values.get("wm_preview_drag").cloned() else {
            return;
        };
        if !drag.is_object() {
            return;
        }
        let layout_id = drag
            .get("layoutId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let edge = drag.get("edge").and_then(Value::as_str).unwrap_or("").to_string();
        let free_mode = drag
            .get("freeMode")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let zone_idx = drag.get("zoneIdx").and_then(Value::as_u64).unwrap_or(0) as usize;
        let start_x = drag.get("startX").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let start_y = drag.get("startY").and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let stage_w = drag.get("stageW").and_then(Value::as_f64).unwrap_or(1.0) as f32;
        let stage_h = drag.get("stageH").and_then(Value::as_f64).unwrap_or(1.0) as f32;
        let template = drag.get("template").cloned().unwrap_or(Value::Null);
        if layout_id.is_empty() || !template.is_object() {
            return;
        }
        let mut zones: Vec<SnapZoneRect> = drag
            .get("origZones")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .enumerate()
                    .filter_map(|(i, v)| {
                        let a = v.as_array()?;
                        Some(SnapZoneRect {
                            index: i + 1,
                            x_pct: a.first()?.as_f64()? as f32,
                            y_pct: a.get(1)?.as_f64()? as f32,
                            w_pct: a.get(2)?.as_f64()? as f32,
                            h_pct: a.get(3)?.as_f64()? as f32,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        if zones.is_empty() {
            return;
        }
        let dx = ((f32::from(ev.position.x)) - start_x) / stage_w.max(1.0);
        let dy = ((f32::from(ev.position.y)) - start_y) / stage_h.max(1.0);
        if edge == "move" {
            move_preview_zone(&mut zones, zone_idx, dx, dy);
        } else if free_mode {
            resize_preview_zone_free(&mut zones, zone_idx, &edge, dx, dy);
        } else {
            resize_preview_zone(&mut zones, zone_idx, &edge, dx, dy);
        }
        let updated = canvas_layout_from_zones(&template, &zones);
        if layout_id == WM_CREATE_PREVIEW_ID {
            self.ui_values
                .insert("wm_new_preview_layout".into(), updated);
        } else {
            let dom = self
                .domains
                .entry("window_manager".into())
                .or_insert_with(|| json!({}));
            let mut layouts = snap_layouts_from_domain(dom);
            if let Some(pos) = layouts
                .iter()
                .position(|l| l.get("id").and_then(Value::as_str) == Some(layout_id.as_str()))
            {
                layouts[pos] = updated;
            } else {
                layouts.push(updated);
            }
            set_domain_snap_layouts(dom, layouts);
            write_dotted_value(
                dom,
                "settings.snapZones.activeLayoutId",
                json!(layout_id),
            );
        }
        let mut drag_updated = drag;
        if let Some(obj) = drag_updated.as_object_mut() {
            obj.insert("moved".into(), json!(true));
        }
        self.ui_values.insert("wm_preview_drag".into(), drag_updated);
        cx.notify();
    }

    pub(super) fn finish_wm_preview_drag(&mut self, cx: &mut Context<Self>) {
        let Some(drag) = self.ui_values.remove("wm_preview_drag") else {
            return;
        };
        if !drag.get("moved").and_then(Value::as_bool).unwrap_or(true) {
            cx.notify();
            return;
        }
        if drag
            .get("layoutId")
            .and_then(Value::as_str)
            .map(|id| id == WM_CREATE_PREVIEW_ID)
            .unwrap_or(false)
        {
            cx.notify();
            return;
        }
        let layouts = self
            .domains
            .get("window_manager")
            .map(snap_layouts_from_domain)
            .unwrap_or_default();
        let active_layout_id = drag
            .get("layoutId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if is_ipc_connected() && !layouts.is_empty() {
            let snap_payload = if active_layout_id.is_empty() {
                json!({ "layouts": layouts })
            } else {
                json!({ "layouts": layouts, "activeLayoutId": active_layout_id })
            };
            call_rpc_fire_and_forget(
                "settings",
                "windowManager.updateSettings",
                json!({ "settings": { "snapZones": snap_payload } }),
            );
        }
        cx.notify();
    }
}



impl SettingsAppView {
    fn wheel_switch_selector_visible(&self) -> bool {
        let Some(dom) = self.domains.get("window_manager") else {
            return true;
        };
        let enabled = dom
            .pointer("/settings/snapZones/scrollWheelSwitchLayout")
            .or_else(|| dom.pointer("/snapZones/scrollWheelSwitchLayout"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let snap_on = dom
            .pointer("/settings/features/snapZones")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        enabled && snap_on
    }

    /// 当「拖拽吸附时滚轮切换布局」开关开启时，紧随其后渲染多选布局下拉面板入口
    pub(in crate::views::settings_view) fn render_wheel_selector_after_setting(
        &mut self,
        setting_id: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if setting_id != "wm-sz-wheel-layout" || !self.wheel_switch_selector_visible() {
            return None;
        }
        Some(self.render_wm_wheel_layouts_selector(pal, cx))
    }

    fn wheel_switch_layout_data(&self) -> (Vec<Value>, Vec<SnapLayoutModel>) {
        let raw = self
            .domains
            .get("window_manager")
            .and_then(extract_snap_layouts_array)
            .cloned()
            .unwrap_or_default();
        let layouts: Vec<SnapLayoutModel> = raw
            .iter()
            .map(|l| SnapLayoutModel {
                id: l.get("id").and_then(Value::as_str).unwrap_or("").into(),
                name: l
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| i18n::tr_zh_str("未命名布局")),
                zones: resolve_snap_layout_zones(l),
            })
            .filter(|l| !l.zones.is_empty())
            .collect();
        if !layouts.is_empty() {
            return (raw, layouts);
        }
        let demo = default_demo_snap_layouts();
        let raw_demo: Vec<Value> = demo
            .iter()
            .map(|l| {
                let zones: Vec<Value> = l
                    .zones
                    .iter()
                    .enumerate()
                    .map(|(i, z)| {
                        json!({
                            "id": i,
                            "x": z.x_pct,
                            "y": z.y_pct,
                            "w": z.w_pct,
                            "h": z.h_pct,
                        })
                    })
                    .collect();
                json!({
                    "id": l.id,
                    "name": l.name,
                    "type": "canvas",
                    "builtin": l.id.starts_with("template_"),
                    "wheelSwitchEnabled": true,
                    "zoneCount": l.zones.len(),
                    "zones": zones,
                })
            })
            .collect();
        (raw_demo, demo)
    }

    fn toggle_wm_layout_wheel_switch(
        &mut self,
        layout_id: &str,
        raw_layouts: &[Value],
        cx: &mut Context<Self>,
    ) {
        let mut next_lays = raw_layouts.to_vec();
        // 先把所有布局的 wheelSwitchEnabled 显式落成布尔值（缺失默认 true），避免切换某一项时其他勾选状态在持久化中丢失
        for lay in next_lays.iter_mut() {
            if let Some(obj) = lay.as_object_mut() {
                let cur = obj
                    .get("wheelSwitchEnabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                obj.insert("wheelSwitchEnabled".into(), json!(cur));
            }
        }
        let Some(obj) = next_lays
            .iter_mut()
            .find(|l| l.get("id").and_then(Value::as_str) == Some(layout_id))
            .and_then(Value::as_object_mut)
        else {
            return;
        };
        let cur = obj
            .get("wheelSwitchEnabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        obj.insert("wheelSwitchEnabled".into(), json!(!cur));
        let dom = self
            .domains
            .entry("window_manager".into())
            .or_insert_with(|| json!({}));
        set_domain_snap_layouts(dom, next_lays.clone());
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "windowManager.updateSettings",
                json!({ "settings": { "snapZones": { "layouts": next_lays } } }),
            );
        }
        cx.notify();
    }

    fn render_wm_wheel_layouts_selector(
        &mut self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (raw_layouts, layouts) = self.wheel_switch_layout_data();
        let total = layouts.len();
        let selected_count = layouts
            .iter()
            .filter(|lay| {
                raw_layouts
                    .iter()
                    .find(|l| l.get("id").and_then(Value::as_str) == Some(lay.id.as_str()))
                    .and_then(|l| l.get("wheelSwitchEnabled").and_then(Value::as_bool))
                    .unwrap_or(true)
            })
            .count();
        let open = *self.ui_flags.get("wm_wheel_dropdown_open").unwrap_or(&false);
        let trigger_label = i18n::tr_zh_fmt_str(
            "已选 {{count}} / {{total}}",
            &[("count", &selected_count.to_string()), ("total", &total.to_string())],
        );
        let mut col = v_flex()
            .w_full()
            .min_w_0()
            .px(px(16.0))
            .pb(px(12.0))
            .pt(px(2.0))
            .gap(px(6.0))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh_str("参与滚轮切换的布局")),
                    )
                    .child(
                        std_button("wm-wheel-layouts-trigger", trigger_label, BTN_H_COMPACT)
                            .outline()
                            .icon(t3k_btn_icon(if open { "chevron-up" } else { "chevron-down" }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = !open;
                                this.ui_flags.insert("wm_wheel_dropdown_open".into(), next);
                                cx.notify();
                            })),
                    ),
            );
        if open {
            let is_builtin = |lay: &SnapLayoutModel| {
                raw_layouts
                    .iter()
                    .find(|l| l.get("id").and_then(Value::as_str) == Some(lay.id.as_str()))
                    .and_then(|l| {
                        l.get("builtin")
                            .or_else(|| l.get("builtIn"))
                            .and_then(Value::as_bool)
                    })
                    .unwrap_or_else(|| lay.id.starts_with("template_"))
            };
            let mut builtin_layouts: Vec<SnapLayoutModel> = Vec::new();
            let mut custom_layouts: Vec<SnapLayoutModel> = Vec::new();
            for lay in layouts {
                if is_builtin(&lay) {
                    builtin_layouts.push(lay);
                } else {
                    custom_layouts.push(lay);
                }
            }
            let mut panel_children: Vec<AnyElement> = Vec::new();
            for (group_title, group) in [
                (i18n::tr_zh_str("内置布局"), builtin_layouts),
                (i18n::tr_zh_str("自定义布局"), custom_layouts),
            ] {
                if group.is_empty() {
                    continue;
                }
                panel_children.push(
                    div()
                        .w_full()
                        .min_w_0()
                        .px(px(6.0))
                        .pt(px(4.0))
                        .pb(px(1.5))
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_muted)
                        .child(group_title)
                        .into_any_element(),
                );
                for lay in group {
                    let checked = raw_layouts
                        .iter()
                        .find(|l| l.get("id").and_then(Value::as_str) == Some(lay.id.as_str()))
                        .and_then(|l| l.get("wheelSwitchEnabled").and_then(Value::as_bool))
                        .unwrap_or(true);
                    let lid = lay.id.clone();
                    let raw_toggle = raw_layouts.clone();
                    let label = friendly_snap_layout_name(&lay.name, lay.zones.len());
                    panel_children.push(
                        crate::ui_primitives::neutral_checkbox_tile(
                            SharedString::from(format!("wm-wheel-lay-{}", lay.id)),
                            label,
                            checked,
                            false,
                            pal,
                        )
                        .w_full()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_wm_layout_wheel_switch(&lid, &raw_toggle, cx);
                        }))
                        .into_any_element(),
                    );
                }
            }
            let need_scroll = panel_children.len() > 8;
            let list_body = v_flex()
                .w_full()
                .min_w_0()
                .p(px(8.0))
                .gap(px(4.0))
                .children(panel_children);
            let panel_shell = div()
                .w_full()
                .min_w_0()
                .rounded(px(R_CONTROL))
                .bg(pal.popover_bg)
                .border_1()
                .border_color(pal.border_strong)
                .overflow_hidden();
            let panel = if need_scroll {
                panel_shell.h(px(260.0)).child(
                    div()
                        .id("wm-wheel-layouts-scroll")
                        .size_full()
                        .overflow_y_scrollbar()
                        .child(list_body),
                )
            } else {
                panel_shell.child(list_body)
            };
            col = col.child(panel);
        }
        col.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_zone_split_delete_and_canvas_conversion() {
        let mut zones = vec![
            SnapZoneRect { index: 1, x_pct: 0.0, y_pct: 0.0, w_pct: 0.5, h_pct: 1.0 },
            SnapZoneRect { index: 2, x_pct: 0.5, y_pct: 0.0, w_pct: 0.5, h_pct: 1.0 },
        ];
        let new_idx = split_preview_zone(&mut zones, 1, true).expect("split lr");
        assert_eq!(zones.len(), 3);
        assert_eq!(new_idx, 2);
        assert!((zones[1].w_pct - 0.25).abs() < 1e-3);
        assert!((zones[2].x_pct - 0.75).abs() < 1e-3);
        assert!(delete_preview_zone(&mut zones, 2));
        assert_eq!(zones.len(), 2);
        let mut one = vec![zones[0].clone()];
        assert!(!delete_preview_zone(&mut one, 0));

        let layout = json!({
            "id": "custom_grid", "name": "自定义网格", "type": "grid", "builtin": false,
            "rows": 1, "columns": 2, "rowPercents": [100], "colPercents": [50, 50], "cellMap": [[0, 1]]
        });
        let canvas = canvas_layout_from_zones(&layout, &zones);
        assert_eq!(canvas["type"], "canvas");
        assert!(canvas.get("rows").is_none());
        assert_eq!(canvas["zones"].as_array().unwrap().len(), 2);
        assert_eq!(canvas["id"], "custom_grid");

        let mut rows = vec![SnapZoneRect { index: 1, x_pct: 0.0, y_pct: 0.0, w_pct: 1.0, h_pct: 1.0 }];
        let idx = split_preview_zone(&mut rows, 0, false).unwrap();
        assert_eq!(idx, 1);
        assert!((rows[0].h_pct - 0.5).abs() < 1e-3);
        assert!((rows[1].y_pct - 0.5).abs() < 1e-3);
    }

    #[test]
    fn preview_zone_edge_resize_supports_shared_divider_and_clamps() {
        let mut zones = vec![
            SnapZoneRect { index: 1, x_pct: 0.0, y_pct: 0.0, w_pct: 0.5, h_pct: 1.0 },
            SnapZoneRect { index: 2, x_pct: 0.5, y_pct: 0.0, w_pct: 0.5, h_pct: 1.0 },
        ];
        resize_preview_zone(&mut zones, 0, "right", 0.1, 0.0);
        assert!((zones[0].w_pct - 0.6).abs() < 1e-4);
        assert!((zones[1].x_pct - 0.6).abs() < 1e-4);
        assert!((zones[1].w_pct - 0.4).abs() < 1e-4);
        resize_preview_zone(&mut zones, 0, "right", 5.0, 0.0);
        assert!((zones[0].w_pct - 0.94).abs() < 1e-3);
        assert!((zones[1].x_pct - 0.94).abs() < 1e-3);
        assert!((zones[1].w_pct - 0.06).abs() < 1e-3);
        resize_preview_zone(&mut zones, 0, "right", -5.0, 0.0);
        assert!((zones[0].w_pct - 0.06).abs() < 1e-3);
        assert!((zones[1].x_pct - 0.06).abs() < 1e-3);
        assert!((zones[1].w_pct - 0.94).abs() < 1e-3);
    }

    #[test]
    fn free_preview_layout_add_move_nudge_and_independent_resize() {
        let mut zones = vec![SnapZoneRect {
            index: 1,
            x_pct: 0.0,
            y_pct: 0.0,
            w_pct: 1.0,
            h_pct: 1.0,
        }];
        let new_idx = add_free_preview_zone(&mut zones);
        assert_eq!(new_idx, 1);
        assert_eq!(zones.len(), 2);
        assert!((zones[1].w_pct - 0.4).abs() < 1e-4);
        assert!((zones[1].h_pct - 0.4).abs() < 1e-4);

        // 自由拖动移动位置且限制在画布内
        move_preview_zone(&mut zones, 1, 0.1, 0.1);
        assert!((zones[1].x_pct - 0.45).abs() < 1e-4);
        assert!((zones[1].y_pct - 0.45).abs() < 1e-4);

        // 百分比步进修改宽高，并保持在画布范围内
        assert!(nudge_preview_zone(&mut zones, 1, "w", -0.05));
        assert!((zones[1].w_pct - 0.35).abs() < 1e-4);
        assert!(nudge_preview_zone(&mut zones, 1, "h", 0.05));
        assert!((zones[1].h_pct - 0.45).abs() < 1e-4);
        assert!(nudge_preview_zone(&mut zones, 1, "w", 5.0));
        assert!((zones[1].w_pct - 1.0).abs() < 1e-4);
        assert!((zones[1].x_pct - 0.0).abs() < 1e-4);
        assert!(!nudge_preview_zone(&mut zones, 1, "w", 0.05));
        move_preview_zone(&mut zones, 1, 5.0, 5.0);
        assert!((zones[1].x_pct - 0.0).abs() < 1e-4);
        assert!((zones[1].y_pct - 0.55).abs() < 1e-4);

        // 自由布局拖边只改当前区块，不联动相邻分区
        let mut pair = vec![
            SnapZoneRect { index: 1, x_pct: 0.0, y_pct: 0.0, w_pct: 0.5, h_pct: 1.0 },
            SnapZoneRect { index: 2, x_pct: 0.5, y_pct: 0.0, w_pct: 0.5, h_pct: 1.0 },
        ];
        resize_preview_zone_free(&mut pair, 0, "right", -0.1, 0.0);
        assert!((pair[0].w_pct - 0.4).abs() < 1e-4);
        assert!((pair[1].x_pct - 0.5).abs() < 1e-4);
        assert!((pair[1].w_pct - 0.5).abs() < 1e-4);
    }

    #[test]
    fn set_preview_zone_pct_updates_and_clamps_manually_edited_values() {
        let mut zones = vec![SnapZoneRect {
            index: 1,
            x_pct: 0.2,
            y_pct: 0.25,
            w_pct: 0.5,
            h_pct: 0.5,
        }];
        assert!(set_preview_zone_pct(&mut zones, 0, "w", 35.0));
        assert!((zones[0].w_pct - 0.35).abs() < 1e-4);
        assert!(set_preview_zone_pct(&mut zones, 0, "x", 10.0));
        assert!((zones[0].x_pct - 0.10).abs() < 1e-4);
        assert!(set_preview_zone_pct(&mut zones, 0, "h", 200.0));
        assert!((zones[0].h_pct - 1.0).abs() < 1e-4);
        assert!((zones[0].y_pct - 0.0).abs() < 1e-4);
        assert!(!set_preview_zone_pct(&mut zones, 0, "y", 90.0));
        assert!((zones[0].y_pct - 0.0).abs() < 1e-4);
        assert!(set_preview_zone_pct(&mut zones, 0, "w", 10.0));
        assert!((zones[0].w_pct - 0.10).abs() < 1e-4);
        assert!(set_preview_zone_pct(&mut zones, 0, "w", 1.0));
        assert!((zones[0].w_pct - 0.05).abs() < 1e-4);
        assert!(!set_preview_zone_pct(&mut zones, 0, "w", 0.0));
        assert!((zones[0].w_pct - 0.05).abs() < 1e-4);
    }

    #[test]
    fn width_and_height_grow_into_left_and_top_space_when_edge_is_flush() {
        let mut zones = vec![SnapZoneRect {
            index: 1,
            x_pct: 0.67,
            y_pct: 0.60,
            w_pct: 0.33,
            h_pct: 0.40,
        }];
        // 贴右边缘：加宽无法向右时自动向左借用空间
        assert!(nudge_preview_zone(&mut zones, 0, "w", 0.05));
        assert!((zones[0].x_pct - 0.62).abs() < 1e-4);
        assert!((zones[0].w_pct - 0.38).abs() < 1e-4);
        // 贴底边缘：增高无法向下时自动向上借用空间
        assert!(nudge_preview_zone(&mut zones, 0, "h", 0.05));
        assert!((zones[0].y_pct - 0.55).abs() < 1e-4);
        assert!((zones[0].h_pct - 0.45).abs() < 1e-4);
        // 右侧优先：左右都有余量时先向右扩展
        let mut mid = vec![SnapZoneRect {
            index: 1,
            x_pct: 0.25,
            y_pct: 0.25,
            w_pct: 0.5,
            h_pct: 0.5,
        }];
        assert!(nudge_preview_zone(&mut mid, 0, "w", 0.05));
        assert!((mid[0].x_pct - 0.25).abs() < 1e-4);
        assert!((mid[0].w_pct - 0.55).abs() < 1e-4);
        assert!(nudge_preview_zone(&mut mid, 0, "h", 0.05));
        assert!((mid[0].y_pct - 0.25).abs() < 1e-4);
        assert!((mid[0].h_pct - 0.55).abs() < 1e-4);
        // 手动输入更大宽度同样自动向左补齐
        assert!(set_preview_zone_pct(&mut zones, 0, "w", 50.0));
        assert!((zones[0].x_pct - 0.50).abs() < 1e-4);
        assert!((zones[0].w_pct - 0.50).abs() < 1e-4);
    }

}
