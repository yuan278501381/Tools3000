// ─────────────────────────────────────────────────────────────────────────────
// settings_control/window_manager.rs — 窗口管理工作台（分屏布局 / 工作区 / 快捷键）
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::views::settings_view::SnapZoneRect;
use super::wm_layout_preview::{
    add_free_preview_zone, canvas_layout_from_zones, delete_preview_zone,
    largest_preview_zone_index, render_preview_zone_edge_handle, render_zone_pct_stepper,
    set_preview_zone_pct, split_preview_zone, WM_CREATE_PREVIEW_ID,
};

/// 将内置分屏模板英文原名映射为直观中文标签（保留用户自定义名称），大幅降低认知负担
pub(in crate::views::settings_view) fn friendly_snap_layout_name(raw_name: &str, zone_count: usize) -> String {
    match raw_name.trim().to_ascii_lowercase().as_str() {
        "priority grid" => i18n::tr_zh_str("主次三栏"),
        "columns" => {
            if zone_count == 2 {
                i18n::tr_zh_str("左右双列")
            } else if zone_count == 3 {
                i18n::tr_zh_str("等宽三列")
            } else {
                i18n::tr_zh_fmt_str("{{zone_count}} 列纵排", &[("zone_count", &format!("{}", zone_count))])
            }
        }
        "rows" => i18n::tr_zh_str("上下横排"),
        "grid" => i18n::tr_zh_str("均匀网格"),
        "focus" => i18n::tr_zh_str("聚焦居中"),
        _ => raw_name.trim().to_string(),
    }
}

/// 生成人类可读的屏幕/桌面生效范围摘要（彻底隐藏底层 `DISPLAY#...#{GUID}` 硬件长串与 `template_*` ID）
pub(super) fn friendly_wm_scope_summary(
    monitors: &[Value],
    sel_mon_id: &str,
    vdesktops: &[Value],
    sel_vd_id: &str,
    per_vd_enabled: bool,
) -> String {
    let mon_label = monitors
        .iter()
        .find(|m| m.get("id").and_then(Value::as_str) == Some(sel_mon_id))
        .or_else(|| monitors.first())
        .map(|m| {
            let name = m
                .get("name")
                .and_then(Value::as_str)
                .map(str::to_string)
                .unwrap_or_else(|| i18n::tr_zh_str("主显示器"));
            let prim = m.get("isPrimary").and_then(Value::as_bool).unwrap_or(false);
            let mw = m.get("width").and_then(Value::as_u64).unwrap_or(0);
            let mh = m.get("height").and_then(Value::as_u64).unwrap_or(0);
            let tag = if prim { i18n::tr_zh_str(" 主屏") } else { String::new() };
            if mw > 0 && mh > 0 {
                format!("{name}{tag} ({mw}×{mh})")
            } else {
                format!("{name}{tag}")
            }
        })
        .unwrap_or_else(|| i18n::tr_zh_str("主显示器"));

    if per_vd_enabled && !vdesktops.is_empty() {
        let vd_label = vdesktops
            .iter()
            .enumerate()
            .find(|(_, d)| d.get("id").and_then(Value::as_str) == Some(sel_vd_id))
            .or_else(|| vdesktops.iter().enumerate().next())
            .map(|(vi, d)| {
                d.get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .unwrap_or_else(|| i18n::tr_zh_fmt_str("桌面 {{num}}", &[("num", &format!("{}", vi + 1))]))
            })
            .unwrap_or_else(|| i18n::tr_zh_str("当前桌面"));
        format!("{mon_label} · {vd_label}")
    } else {
        mon_label
    }
}

/// 读取全局「相邻分区窗口间距」设置（像素；域未加载时回退默认 16px，按 Schema 上限 48 夹紧）
pub(super) fn resolve_snap_zone_gap_px(domain: Option<&Value>) -> i32 {
    domain
        .and_then(|d| {
            d.pointer("/settings/snapZones/zoneGap")
                .or_else(|| d.pointer("/snapZones/zoneGap"))
        })
        .and_then(Value::as_i64)
        .map(|g| g.clamp(0, 48) as i32)
        .unwrap_or(16)
}

/// 计算某个布局在预览中真实生效的间距像素：
/// 关闭「区域周围的空间」(showSpacing=false) 时为 0px 无缝贴紧；
/// 否则优先使用布局专属 gap，未指定时回退全局 zoneGap（与 Rust `ZoneLayout::effective_gap` 同源）。
pub(super) fn effective_snap_layout_gap_px(raw_layout: Option<&Value>, global_gap_px: i32) -> i32 {
    let global = global_gap_px.clamp(0, 48);
    let Some(lay) = raw_layout else {
        return global;
    };
    let show_spacing = lay
        .get("showSpacing")
        .or_else(|| lay.get("show_spacing"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if !show_spacing {
        return 0;
    }
    lay.get("gap")
        .or_else(|| lay.get("gapPx"))
        .and_then(Value::as_i64)
        .map(|g| g.clamp(0, 64) as i32)
        .unwrap_or(global)
}

/// 将真实像素间距按预览画布/真实物理分辨率比例缩放为屏幕像素（0px 严格 0，正间距至少保留 0.5px 可见）
pub(super) fn scale_gap_to_preview_px(
    real_gap_px: i32,
    preview_span_px: f32,
    physical_span_px: f32,
) -> f32 {
    if real_gap_px <= 0 || preview_span_px <= 0.0 || physical_span_px <= 0.0 {
        return 0.0;
    }
    (real_gap_px as f32 * (preview_span_px / physical_span_px)).max(0.5)
}

/// 迷你布局缩略图专用间距换算：按 720px 虚拟屏宽映射 0..48px 间距，保证缩略图上清晰可辨且不过度挤压分区
pub(super) fn mini_thumbnail_gap_px(real_gap_px: i32, thumb_w: f32) -> f32 {
    if real_gap_px <= 0 {
        return 0.0;
    }
    let mapped = real_gap_px.clamp(0, 48) as f32 * thumb_w / 720.0;
    mapped.clamp(0.5, 4.5)
}

/// 按真实吸附求解口径计算单个分区在预览画布内的像素矩形：
/// 贴屏幕外缘退完整 gap，相邻内部边各退半个 gap（相邻分区间距精确等于 gap），0px 时无缝贴合。
pub(super) fn preview_zone_rect_px(
    zone: &SnapZoneRect,
    canvas_w: f32,
    canvas_h: f32,
    gap_px: f32,
    min_side_px: f32,
) -> (f32, f32, f32, f32) {
    let gap = gap_px.max(0.0);
    let half = gap * 0.5;
    let inset_l = if zone.x_pct <= 0.001 { gap } else { half };
    let inset_t = if zone.y_pct <= 0.001 { gap } else { half };
    let inset_r = if zone.x_pct + zone.w_pct >= 0.999 { gap } else { half };
    let inset_b = if zone.y_pct + zone.h_pct >= 0.999 { gap } else { half };
    let x = zone.x_pct * canvas_w + inset_l;
    let y = zone.y_pct * canvas_h + inset_t;
    let w = (zone.w_pct * canvas_w - inset_l - inset_r).max(min_side_px);
    let h = (zone.h_pct * canvas_h - inset_t - inset_b).max(min_side_px);
    (x, y, w, h)
}

/// 渲染 62×36 真实几何比例微型分屏缩略图（按布局真实间距像素动态留白，让用户一眼看懂每个布局形态）
pub(super) fn render_mini_snap_thumbnail(
    lay: &SnapLayoutModel,
    active: bool,
    pal: GpuiPalette,
    gap_px: i32,
) -> Div {
    let tw = 62.0f32;
    let th = 36.0f32;
    // 外框使用 border-box（含 1px 描边），绝对定位分区必须基于扣除描边后的内部画布计算，
    // 否则会整体向右下偏移并在右/下侧被 overflow 裁切，表现为左/上多出内边距。
    let border = 1.0f32;
    let inner_w = (tw - border * 2.0).max(1.0);
    let inner_h = (th - border * 2.0).max(1.0);
    let gap = mini_thumbnail_gap_px(gap_px, inner_w);
    let zone_bg = if active {
        pal.accent_soft
    } else if pal.dark {
        hsla(0.0, 0.0, 1.0, 0.08)
    } else {
        hex_alpha(0x18181B, 0x0D)
    };
    let zone_bd = if active {
        pal.accent_border
    } else {
        pal.border_subtle
    };
    div()
        .relative()
        .w(px(tw))
        .h(px(th))
        .rounded(px(5.0))
        .bg(if pal.dark {
            hsla(0.0, 0.0, 0.0, 0.28)
        } else {
            hex_alpha(0x18181B, 0x06)
        })
        .border_1()
        .border_color(if active { pal.accent_border } else { pal.border_hairline })
        .overflow_hidden()
        .child(
            div()
                .relative()
                .w(px(inner_w))
                .h(px(inner_h))
                .children(lay.zones.iter().map(|z| {
                    let (x, y, w, h) = preview_zone_rect_px(z, inner_w, inner_h, gap, 5.0);
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(w))
                        .h(px(h))
                        .rounded(px(2.5))
                        .bg(zone_bg)
                        .border_1()
                        .border_color(zone_bd)
                })),
        )
}

/// 布局选择卡片内的紧凑图标操作钮（18×18，阻止冒泡避免误触切换布局）
fn render_snap_card_action_icon(
    id: SharedString,
    icon_name: &'static str,
    tip: SharedString,
    active_visual: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let icon_color = if active_visual { pal.accent_text } else { pal.text_muted };
    div()
        .id(id)
        .size(px(18.0))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(move |s| s.bg(pal.surface_bg))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(lucide_svg(icon_name, 12.0).text_color(icon_color))
}

/// 删除任意分屏布局（含内置模板）时同步清理指向该布局的显示器/虚拟桌面绑定，
/// 并计算回退的 activeLayoutId：优先激活被删除布局在列表中的前一个可用布局，
/// 若删除的是首个布局则回退到其后的首个可用布局，否则空串。
pub(super) fn remove_snap_layout_state(
    raw_layouts: &[Value],
    monitor_bindings: &serde_json::Map<String, Value>,
    deleted_id: &str,
) -> (Vec<Value>, serde_json::Map<String, Value>, String) {
    let deleted_idx = raw_layouts
        .iter()
        .position(|l| l.get("id").and_then(Value::as_str) == Some(deleted_id));
    let next_layouts: Vec<Value> = raw_layouts
        .iter()
        .filter(|l| l.get("id").and_then(Value::as_str) != Some(deleted_id))
        .cloned()
        .collect();
    let mut next_bindings = monitor_bindings.clone();
    next_bindings.retain(|_, v| v.as_str() != Some(deleted_id));
    let is_usable_layout = |l: &Value| {
        l.get("id")
            .and_then(Value::as_str)
            .map(|s| !s.is_empty())
            .unwrap_or(false)
            && l.get("type").and_then(Value::as_str) != Some("none")
    };
    let prev_usable = deleted_idx.and_then(|idx| {
        raw_layouts[..idx]
            .iter()
            .rev()
            .find(|l| is_usable_layout(l))
            .and_then(|l| l.get("id").and_then(Value::as_str))
            .map(String::from)
    });
    let fallback_id = prev_usable
        .or_else(|| {
            deleted_idx.and_then(|idx| {
                raw_layouts
                    .get(idx + 1..)
                    .and_then(|rest| rest.iter().find(|l| is_usable_layout(l)))
                    .and_then(|l| l.get("id").and_then(Value::as_str))
                    .map(String::from)
            })
        })
        .or_else(|| {
            next_layouts
                .iter()
                .find(|l| is_usable_layout(l))
                .or_else(|| next_layouts.first())
                .and_then(|l| l.get("id").and_then(Value::as_str))
                .map(String::from)
        })
        .unwrap_or_default();
    (next_layouts, next_bindings, fallback_id)
}

/// 构造标准均匀网格布局 JSON（用于 SnapZones 新建网格布局，继承当前全局间距像素）
pub(super) fn build_grid_layout_json(id: String, name: String, rows: usize, cols: usize, gap_px: i32) -> Value {
    let r = rows.clamp(1, 6);
    let c = cols.clamp(1, 6);
    let gap_px = gap_px.clamp(0, 48);
    let r_base = (1000.0 / r as f64).floor() / 10.0;
    let mut row_pcts = vec![r_base; r];
    if let Some(last) = row_pcts.last_mut() {
        let sum_prev: f64 = r_base * (r - 1) as f64;
        *last = ((100.0 - sum_prev) * 10.0).round() / 10.0;
    }
    let c_base = (1000.0 / c as f64).floor() / 10.0;
    let mut col_pcts = vec![c_base; c];
    if let Some(last) = col_pcts.last_mut() {
        let sum_prev: f64 = c_base * (c - 1) as f64;
        *last = ((100.0 - sum_prev) * 10.0).round() / 10.0;
    }
    let mut cell_map: Vec<Vec<usize>> = Vec::with_capacity(r);
    let mut idx = 0usize;
    for _ in 0..r {
        let mut row = Vec::with_capacity(c);
        for _ in 0..c {
            row.push(idx);
            idx += 1;
        }
        cell_map.push(row);
    }
    json!({
        "id": id,
        "name": name,
        "type": "grid",
        "builtin": false,
        "wheelSwitchEnabled": true,
        "templateKind": "grid",
        "zoneCount": r * c,
        "showSpacing": true,
        "gap": gap_px,
        "highlightDistance": 20,
        "rows": r,
        "columns": c,
        "rowPercents": row_pcts,
        "colPercents": col_pcts,
        "cellMap": cell_map,
    })
}


/// 构造自由画布布局 JSON（新建自由布局时使用：初始为单个全屏区块，随后可在预览中自由添加/拖动/缩放）
pub(super) fn build_free_layout_json(id: String, name: String, gap_px: i32) -> Value {
    json!({
        "id": id,
        "name": name,
        "type": "canvas",
        "builtin": false,
        "wheelSwitchEnabled": true,
        "zoneCount": 1,
        "showSpacing": true,
        "gap": gap_px.clamp(0, 48),
        "highlightDistance": 20,
        "zones": [
            { "id": 0, "x": 0.0, "y": 0.0, "w": 1.0, "h": 1.0 }
        ]
    })
}

/// 构造新建布局预览的临时 Canvas 布局 JSON（默认 1×1 空白区块；网格模板转换为等价分区几何）
pub(super) fn build_wm_new_preview_layout(rows: usize, cols: usize, is_free: bool, gap_px: i32) -> Value {
    if is_free {
        build_free_layout_json(WM_CREATE_PREVIEW_ID.into(), String::new(), gap_px)
    } else {
        let grid = build_grid_layout_json(
            WM_CREATE_PREVIEW_ID.into(),
            String::new(),
            rows,
            cols,
            gap_px,
        );
        let zones = resolve_snap_layout_zones(&grid);
        canvas_layout_from_zones(&grid, &zones)
    }
}

/// 从 `ui_values["wm_monitors"]` 提取显示器列表
pub(super) fn extract_wm_monitors(ui_values: &std::collections::HashMap<String, Value>) -> Vec<Value> {
    ui_values
        .get("wm_monitors")
        .and_then(|v| {
            v.as_array()
                .or_else(|| v.get("monitors").and_then(Value::as_array))
        })
        .cloned()
        .unwrap_or_default()
}

/// 从 `ui_values["wm_vdesktops"]` 提取虚拟桌面列表
pub(super) fn extract_wm_vdesktops(ui_values: &std::collections::HashMap<String, Value>) -> Vec<Value> {
    ui_values
        .get("wm_vdesktops")
        .and_then(|v| {
            v.as_array()
                .or_else(|| v.get("desktops").and_then(Value::as_array))
        })
        .cloned()
        .unwrap_or_default()
}


impl SettingsAppView {
    /// 重置新建布局预览为指定模板/类型（仅更新本地预览状态，不落盘）
    pub(super) fn reset_wm_new_preview_layout(
        &mut self,
        rows: usize,
        cols: usize,
        is_free: bool,
        gap_px: i32,
        cx: &mut Context<Self>,
    ) {
        let layout = build_wm_new_preview_layout(rows, cols, is_free, gap_px);
        self.ui_values.insert("wm_new_preview_layout".into(), layout);
        self.ui_values.remove("wm_preview_sel");
        self.ui_values.remove("wm_preview_drag");
        cx.notify();
    }

    /// 重命名指定布局（由布局选择卡片内的铅笔图标或重命名输入框回车触发）
    pub(super) fn apply_wm_layout_rename(&mut self, layout_id: &str, new_name: &str, cx: &mut Context<Self>) {
        if layout_id.is_empty() {
            return;
        }
        let clean = new_name.trim();
        if clean.is_empty() {
            self.toast_text = Some((i18n::tr_zh_str("布局名称不能为空"), true));
            cx.notify();
            return;
        }
        let dom = self
            .domains
            .entry("window_manager".into())
            .or_insert_with(|| json!({}));
        let mut next_lays: Vec<Value> = dom
            .pointer("/settings/snapZones/layouts")
            .or_else(|| dom.pointer("/snapZones/layouts"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if let Some(obj) = next_lays
            .iter_mut()
            .find(|l| l.get("id").and_then(Value::as_str) == Some(layout_id))
            .and_then(Value::as_object_mut)
        {
            obj.insert("name".into(), json!(clean));
        }
        write_dotted_value(dom, "settings.snapZones.layouts", json!(next_lays));
        write_dotted_value(dom, "settings.snapZones.activeLayoutId", json!(layout_id));
        self.ui_flags.insert("wm_rename_lay_open".into(), false);
        self.ui_strings.remove("wm_rename_lay_target");
        self.invoke_host_action_and_refresh(
            "windowManager.updateSettings",
            json!({ "settings": { "snapZones": { "layouts": next_lays, "activeLayoutId": layout_id } } }),
            i18n::tr_zh_fmt_str("已重命名布局为「{{new_n}}」", &[("new_n", &format!("{}", clean))]),
            "window_manager",
            cx,
        );
        cx.notify();
    }

    /// 复制指定布局为新自定义布局（由布局选择卡片内的复制图标触发）
    pub(super) fn duplicate_wm_layout(&mut self, layout_id: &str, layout_name: &str, cx: &mut Context<Self>) {
        if layout_id.is_empty() {
            return;
        }
        let global_gap_px = resolve_snap_zone_gap_px(self.domains.get("window_manager"));
        let dom = self
            .domains
            .entry("window_manager".into())
            .or_insert_with(|| json!({}));
        let mut next_lays: Vec<Value> = dom
            .pointer("/settings/snapZones/layouts")
            .or_else(|| dom.pointer("/snapZones/layouts"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let unix_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let new_id = format!("custom_grid_{unix_ms}");
        let new_name = i18n::tr_zh_fmt_str("{{aname}} (副本)", &[("aname", &format!("{}", layout_name))]);
        let mut cloned = next_lays
            .iter()
            .find(|l| l.get("id").and_then(Value::as_str) == Some(layout_id))
            .cloned()
            .unwrap_or_else(|| build_grid_layout_json(new_id.clone(), new_name.clone(), 2, 2, global_gap_px));
        if let Some(obj) = cloned.as_object_mut() {
            obj.insert("id".into(), json!(new_id));
            obj.insert("name".into(), json!(new_name));
            obj.insert("builtin".into(), json!(false));
        }
        next_lays.push(cloned);
        self.selected_snap_layout_id = new_id.clone();
        self.ui_flags.insert("wm_rename_lay_open".into(), false);
        self.ui_strings.remove("wm_rename_lay_target");
        write_dotted_value(dom, "settings.snapZones.layouts", json!(next_lays));
        self.invoke_host_action_and_refresh(
            "windowManager.updateSettings",
            json!({ "settings": { "snapZones": { "layouts": next_lays, "activeLayoutId": new_id } } }),
            i18n::tr_zh_fmt_str("已复制并创建新布局「{{new_name}}」", &[("new_name", &format!("{}", new_name))]),
            "window_manager",
            cx,
        );
        cx.notify();
    }

    /// 提交右侧布局操作中手动输入的 X/Y/宽/高 百分比（支持整数、小数及可选的 % 后缀）
    pub(super) fn commit_wm_zone_pct_input(
        &mut self,
        field: &str,
        raw: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = match field {
            "w" => "wm-zone-w-input",
            "h" => "wm-zone-h-input",
            "x" => "wm-zone-x-input",
            "y" => "wm-zone-y-input",
            _ => return,
        };
        let Some(ctx_val) = self.ui_values.get("wm_zone_pct_ctx").cloned() else {
            return;
        };
        let zone_idx = ctx_val.get("zoneIdx").and_then(Value::as_u64).unwrap_or(0) as usize;
        let layout_id = ctx_val
            .get("layoutId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let template = ctx_val.get("template").cloned().unwrap_or(Value::Null);
        if layout_id.is_empty() || !template.is_object() {
            return;
        }
        let mut zones: Vec<SnapZoneRect> = ctx_val
            .get("zones")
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
        if zones.is_empty() || zone_idx >= zones.len() {
            return;
        }
        let parsed = raw
            .trim()
            .trim_end_matches('%')
            .trim()
            .parse::<f32>()
            .ok();
        let changed = parsed
            .map(|value| set_preview_zone_pct(&mut zones, zone_idx, field, value))
            .unwrap_or(false);
        if changed {
            let raw_layouts = self
                .domains
                .get("window_manager")
                .and_then(extract_snap_layouts_array)
                .cloned()
                .unwrap_or_default();
            self.apply_wm_preview_zones(&raw_layouts, &layout_id, &template, &zones, cx);
        }
        let actual_pct = zones
            .get(zone_idx)
            .map(|z| match field {
                "w" => z.w_pct,
                "h" => z.h_pct,
                "x" => z.x_pct,
                "y" => z.y_pct,
                _ => 0.0,
            } * 100.0)
            .unwrap_or(0.0)
            .round() as i32;
        let display_text = format!("{actual_pct}%");
        if let Some(inp) = self.text_inputs.get(key).cloned() {
            inp.update(cx, |s, cx| s.set_value(display_text.clone(), window, cx));
        }
        self.text_input_last_backend
            .insert(key.to_string(), display_text);
        cx.notify();
    }

    pub(super) fn append_entry_to_workspace(
        &mut self,
        ws_id: &str,
        entry: Value,
        toast_msg: String,
        cx: &mut Context<Self>,
    ) {
        let mut items: Vec<Value> = self
            .domains
            .get("window_manager")
            .and_then(|d| {
                d.pointer("/settings/workspaces/items")
                    .or_else(|| d.pointer("/settings/workspaces/list"))
            })
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if let Some(ws) = items
            .iter_mut()
            .find(|w| w.get("id").and_then(Value::as_str) == Some(ws_id))
        {
            let mut apps = ws
                .get("apps")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            apps.push(entry);
            if let Some(obj) = ws.as_object_mut() {
                obj.insert("apps".into(), json!(apps));
            }
            let dom = self
                .domains
                .entry("window_manager".into())
                .or_insert_with(|| json!({}));
            write_dotted_value(dom, "settings.workspaces.items", json!(items));
            self.invoke_host_action_and_refresh(
                "windowManager.updateSettings",
                json!({ "settings": { "workspaces": { "items": items } } }),
                toast_msg,
                "window_manager",
                cx,
            );
        }
    }

    pub(in crate::views::settings_view) fn save_wm_hotkey_field(&mut self, hk_field: &str, combo: &str, cx: &mut Context<Self>) {
        if hk_field == "sameAppHotkey" {
            let dom = self
                .domains
                .entry("window_manager".into())
                .or_insert_with(|| json!({}));
            write_dotted_value(dom, "settings.quickSwitch.sameAppHotkey", json!(combo));
            self.invoke_host_action_and_refresh(
                "windowManager.updateSettings",
                json!({ "settings": { "quickSwitch": { "sameAppHotkey": combo } } }),
                if combo.is_empty() {
                    i18n::tr_zh_str("已清空同应用速切热键")
                } else {
                    i18n::tr_zh_fmt_str("已更新同应用速切热键：{{combo}}", &[("combo", &format!("{}", combo))])
                },
                "window_manager",
                cx,
            );
            return;
        }
        if hk_field == "openWorkspaceHub" {
            let dom = self
                .domains
                .entry("window_manager".into())
                .or_insert_with(|| json!({}));
            write_dotted_value(dom, "settings.hotkeys.openWorkspaceHub", json!(combo));
            self.invoke_host_action_and_refresh(
                "hotkey.rebind",
                json!({ "name": "WindowKit: Open Workspace Hub", "hotkey": combo }),
                if combo.is_empty() {
                    i18n::tr_zh_str("已清空工作区中枢热键")
                } else {
                    i18n::tr_zh_fmt_str("已绑定工作区中枢热键：{{combo}}", &[("combo", &format!("{}", combo))])
                },
                "window_manager",
                cx,
            );
            return;
        }
        let mut hk_obj = self
            .domains
            .get("window_manager")
            .and_then(|d| d.pointer("/settings/hotkeys"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        hk_obj.insert(hk_field.to_string(), json!(combo));
        let dom = self
            .domains
            .entry("window_manager".into())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, "settings.hotkeys", Value::Object(hk_obj.clone()));
        self.invoke_host_action_and_refresh(
            "windowManager.updateSettings",
            json!({ "settings": { "hotkeys": hk_obj } }),
            if combo.is_empty() {
                i18n::tr_zh_str("已清空该窗口管理热键")
            } else {
                i18n::tr_zh_fmt_str("已更新窗口管理热键：{{combo}}", &[("combo", &format!("{}", combo))])
            },
            "window_manager",
            cx,
        );
    }


    // ═══════════════════════════════════════════════════════════════════════════
    // 4. 窗口管理工作台 (window_manager) — 完整 4 页签零遗漏重铸
    //    - Hero: pinnedCount / trayMinimizedCount / !exeAvailable 告警 / 刷新状态
    //    - snap_zones: 多屏+虚桌绑定 / 过期审计清理 / 4入口按钮 / 布局CRUD / snapZones.excludedApps
    //    - workspaces: 搜索+排序 / 新建空白 / 红框捕获 / 单项启动+终端打开 / 内嵌全量编辑器 / 快捷方式 / 确认删除
    //    - quick_switch: 呼出 / 重置面板位置与尺寸 / 9 项切窗快捷键速查表
    //    - utilities: 4 快捷动作 / 2 边框实时预览 / altDrag.excludedApps / 完整窗口热键录制网格
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_window_manager_stage(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.drain_control_async_queue(window, cx);

        // 预先初始化本页全部惰性输入控件（防止在 .when 闭包内借用冲突）
        let wm_new_lay_name_inp = self.get_or_create_input(
            "wm-new-layout-name",
            &i18n::tr_zh_str("新布局名称（如：双屏代码 2×2 / 自由画布）"),
            window,
            cx,
        );
        let wm_rename_lay_inp = self.get_or_create_input(
            "wm-rename-layout-name",
            &i18n::tr_zh_str("输入新的布局名称..."),
            window,
            cx,
        );
        if !self.ui_flags.contains_key("wm_rename_lay_enter_sub") {
            let sub = cx.subscribe_in(
                &wm_rename_lay_inp,
                window,
                |this, state, ev: &gpui_kit::component::input::InputEvent, _, cx| {
                    if matches!(ev, gpui_kit::component::input::InputEvent::PressEnter { .. }) {
                        let target = this
                            .ui_strings
                            .get("wm_rename_lay_target")
                            .cloned()
                            .unwrap_or_default();
                        let value = state.read(cx).value().trim().to_string();
                        this.apply_wm_layout_rename(&target, &value, cx);
                    }
                },
            );
            self._subscriptions.push(sub);
            self.ui_flags.insert("wm_rename_lay_enter_sub".into(), true);
        }
        // 区块 X/Y/宽/高 百分比手动编辑输入框（回车或失焦提交）
        let wm_zone_w_inp = self.get_or_create_input("wm-zone-w-input", "0%", window, cx);
        let wm_zone_h_inp = self.get_or_create_input("wm-zone-h-input", "0%", window, cx);
        let wm_zone_x_inp = self.get_or_create_input("wm-zone-x-input", "0%", window, cx);
        let wm_zone_y_inp = self.get_or_create_input("wm-zone-y-input", "0%", window, cx);
        if !self.ui_flags.contains_key("wm_zone_pct_inputs_sub") {
            for (field, inp) in [
                ("w", &wm_zone_w_inp),
                ("h", &wm_zone_h_inp),
                ("x", &wm_zone_x_inp),
                ("y", &wm_zone_y_inp),
            ] {
                let sub = cx.subscribe_in(
                    inp,
                    window,
                    move |this,
                          state,
                          ev: &gpui_kit::component::input::InputEvent,
                          window,
                          cx| {
                        if matches!(
                            ev,
                            gpui_kit::component::input::InputEvent::PressEnter { .. }
                                | gpui_kit::component::input::InputEvent::Blur
                        ) {
                            let raw = state.read(cx).value().to_string();
                            this.commit_wm_zone_pct_input(field, &raw, window, cx);
                        }
                    },
                );
                self._subscriptions.push(sub);
            }
            self.ui_flags
                .insert("wm_zone_pct_inputs_sub".into(), true);
        }
        let wm_altdrag_excl_inp = self.get_or_create_input(
            "wm-altdrag-excl-input",
            &i18n::tr_zh_str("输入 Alt 拖拽排除进程名（如 blender.exe / acad.exe）"),
            window,
            cx,
        );
        let wm_ws_search_inp = self.get_or_create_input(
            "wm-ws-search-input",
            &i18n::tr_zh_str("搜索工作区名称、应用或文件夹路径..."),
            window,
            cx,
        );
        let wm_ws_edit_name_inp = self.get_or_create_input(
            "wm-ws-edit-name",
            &i18n::tr_zh_str("工作区名称"),
            window,
            cx,
        );
        if let Some(pending_ws_name) = self.ui_strings.remove("wm_ws_pending_edit_name") {
            wm_ws_edit_name_inp.update(cx, |s, cx| s.set_value(pending_ws_name, window, cx));
        }

        let wm_dom = self.domains.get("window_manager");
        let global_zone_gap_px = resolve_snap_zone_gap_px(wm_dom);
        let exe_available = wm_dom
            .and_then(|d| d.get("exeAvailable"))
            .and_then(Value::as_bool)
            .unwrap_or(true);

        let raw_layouts_opt = wm_dom.and_then(extract_snap_layouts_array);
        let layouts_array_loaded = raw_layouts_opt.is_some();
        let raw_layouts: Vec<Value> = raw_layouts_opt.cloned().unwrap_or_default();
        // 仅在 domain 尚未加载时展示演示模板；已加载的 layouts 数组（含空数组）为权威状态，
        // 用户删除全部布局后不再回退演示数据制造“删不掉”的假象。
        let layouts: Vec<SnapLayoutModel> = if layouts_array_loaded {
            raw_layouts
                .iter()
                .map(|l| SnapLayoutModel {
                    id: l.get("id").and_then(Value::as_str).unwrap_or("").into(),
                    name: l.get("name").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| i18n::tr_zh_str("未命名布局")),
                    zones: resolve_snap_layout_zones(l),
                })
                .filter(|l| !l.zones.is_empty())
                .collect()
        } else {
            default_demo_snap_layouts()
        };

        let monitors = extract_wm_monitors(&self.ui_values);
        let vdesktops = extract_wm_vdesktops(&self.ui_values);
        let per_vd_enabled = wm_dom
            .and_then(|d| {
                d.pointer("/settings/snapZones/perVirtualDesktop")
                    .or_else(|| d.pointer("/snapZones/perVirtualDesktop"))
            })
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let monitor_bindings: serde_json::Map<String, Value> = wm_dom
            .and_then(|d| {
                d.pointer("/settings/snapZones/monitorBindings")
                    .or_else(|| d.pointer("/snapZones/monitorBindings"))
            })
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let sel_mon_id = self
            .ui_strings
            .get("wm_sel_mon")
            .cloned()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                monitors
                    .iter()
                    .find(|m| m.get("isPrimary").and_then(Value::as_bool).unwrap_or(false))
                    .or_else(|| monitors.first())
                    .and_then(|m| m.get("id").and_then(Value::as_str))
                    .map(String::from)
            })
            .unwrap_or_else(|| "primary".to_string());
        let sel_vd_id = self
            .ui_strings
            .get("wm_sel_vd")
            .cloned()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                vdesktops
                    .iter()
                    .find(|d| d.get("isCurrent").and_then(Value::as_bool).unwrap_or(false))
                    .or_else(|| vdesktops.first())
                    .and_then(|d| d.get("id").and_then(Value::as_str))
                    .map(String::from)
            })
            .unwrap_or_default();
        let binding_key = if per_vd_enabled && !sel_vd_id.is_empty() {
            format!("{sel_mon_id}@{sel_vd_id}")
        } else {
            sel_mon_id.clone()
        };
        let bound_layout_id = monitor_bindings
            .get(&binding_key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        let domain_active_layout_id = wm_dom
            .and_then(|d| {
                d.pointer("/settings/snapZones/activeLayoutId")
                    .or_else(|| d.pointer("/snapZones/activeLayoutId"))
            })
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let selected_layout_exists = layouts
            .iter()
            .any(|l| l.id == self.selected_snap_layout_id);
        let effective_active_id = if !bound_layout_id.is_empty() {
            bound_layout_id.clone()
        } else if selected_layout_exists {
            self.selected_snap_layout_id.clone()
        } else if !domain_active_layout_id.is_empty()
            && layouts.iter().any(|l| l.id == domain_active_layout_id)
        {
            // 删除当前布局后宿主已回退 activeLayoutId（前一个布局）；UI 选中态失效时据此恢复高亮
            domain_active_layout_id
        } else {
            self.selected_snap_layout_id.clone()
        };
        let active_layout = layouts
            .iter()
            .find(|l| l.id == effective_active_id)
            .or_else(|| layouts.iter().find(|l| l.id == self.selected_snap_layout_id))
            .or_else(|| layouts.first())
            .cloned();
        let active_is_builtin = active_layout
            .as_ref()
            .and_then(|a| {
                raw_layouts
                    .iter()
                    .find(|r| r.get("id").and_then(Value::as_str) == Some(a.id.as_str()))
            })
            .and_then(|r| r.get("builtin").and_then(Value::as_bool))
            .unwrap_or_else(|| {
                active_layout
                    .as_ref()
                    .map(|a| a.id.starts_with("template_"))
                    .unwrap_or(true)
            });
        let audit_val = self.ui_values.get("wm_audit");
        let stale_mon_cnt = audit_val
            .and_then(|a| a.get("offlineMonitorCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let stale_vd_cnt = audit_val
            .and_then(|a| a.get("removedDesktopCount"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let stale_total = stale_mon_cnt + stale_vd_cnt;

        let altdrag_excluded_apps: Vec<String> = wm_dom
            .and_then(|d| {
                d.pointer("/settings/altDrag/excludedApps")
                    .or_else(|| d.pointer("/altDrag/excludedApps"))
            })
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();

        let saved_workspaces: Vec<Value> = wm_dom
            .and_then(|v| {
                v.pointer("/settings/workspaces/items")
                    .or_else(|| v.pointer("/settings/workspaces/list"))
            })
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        // 为正在编辑的工作区每个 app 提前创建 args 输入框
        let editing_ws_id = self.ui_strings.get("wm_ws_editing_id").cloned().unwrap_or_default();
        let editing_ws_app_args_inputs: Vec<gpui_kit::Entity<gpui_kit::component::input::InputState>> =
            if self.active_sub_tab == "workspaces" && !editing_ws_id.is_empty() {
                if let Some(ws) = saved_workspaces
                    .iter()
                    .find(|w| w.get("id").and_then(Value::as_str) == Some(editing_ws_id.as_str()))
                {
                    let apps = ws.get("apps").and_then(Value::as_array).cloned().unwrap_or_default();
                    let mut out = Vec::with_capacity(apps.len());
                    for (ai, app) in apps.iter().enumerate() {
                        let k = format!("wm-ws-app-args-{editing_ws_id}-{ai}");
                        let inp = self.get_or_create_input(&k, &i18n::tr_zh_str("启动参数（可选）"), window, cx);
                        let backend_args = app.get("args").and_then(Value::as_str).unwrap_or("");
                        sync_input_from_backend(
                            &mut self.text_input_last_backend,
                            &k,
                            backend_args,
                            &inp,
                            window,
                            cx,
                        );
                        out.push(inp);
                    }
                    out
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };

        let wm_dom_snap = self.domains.get("window_manager").cloned().unwrap_or_else(|| json!({}));
        let new_grid_open = *self.ui_flags.get("wm_new_grid_open").unwrap_or(&false);
        let new_grid_rows = self
            .ui_strings
            .get("wm_new_grid_rows")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(1)
            .clamp(1, 6);
        let new_grid_cols = self
            .ui_strings
            .get("wm_new_grid_cols")
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(1)
            .clamp(1, 6);
        let new_layout_is_free = self
            .ui_strings
            .get("wm_new_layout_kind")
            .map(|s| s == "free")
            .unwrap_or(false);
        let rename_lay_open = *self.ui_flags.get("wm_rename_lay_open").unwrap_or(&false);
        let ws_sort_mode = self
            .ui_strings
            .get("wm_ws_sort")
            .cloned()
            .unwrap_or_else(|| "recent".to_string());
        let ws_search_q = wm_ws_search_inp.read(cx).value().trim().to_ascii_lowercase();

        // 后 3 个子页签委托至高内聚模块 `settings_pages_wm_tabs.rs`（1:1 对照经用户验证的 WebView2 架构）
        let custom_tab_el: Option<AnyElement> = match self.active_sub_tab.as_str() {
            "workspaces" => Some(self.render_wm_workspaces_tab(
                &wm_dom_snap,
                &saved_workspaces,
                &monitors,
                &layouts,
                active_layout.as_ref(),
                &editing_ws_id,
                &editing_ws_app_args_inputs,
                &wm_ws_search_inp,
                &wm_ws_edit_name_inp,
                &ws_sort_mode,
                &ws_search_q,
                exe_available,
                pal,
                is_narrow,
                window,
                cx,
            )),
            "quick_switch" => Some(self.render_wm_quick_switch_tab(
                &wm_dom_snap,
                exe_available,
                pal,
                is_narrow,
                window,
                cx,
            )),
            "utilities" => Some(self.render_wm_utilities_tab(
                &wm_dom_snap,
                &altdrag_excluded_apps,
                &wm_altdrag_excl_inp,
                exe_available,
                pal,
                is_narrow,
                window,
                cx,
            )),
            _ => None,
        };

        v_flex()
            .gap(px(14.0))
            // 0. !exeAvailable 引擎文件缺失告警（仅组件缺失时显示，自带重新检测动作；模块总开关统一归属「功能模块」）
            .when(!exe_available, |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(14.0))
                        .border_color(pal.danger)
                        .child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .justify_between()
                                .flex_wrap()
                                .gap(px(10.0))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(10.0))
                                        .items_start()
                                        .child(
                                            lucide_svg("circle-alert", 16.0)
                                                .flex_shrink_0()
                                                .mt(px(2.0))
                                                .text_color(pal.danger),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(2.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child(i18n::tr_zh_str("未检测到 WindowKit 引擎组件 (Tools3000_WindowKit.exe)")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_str("请检查安装目录是否完整或被安全软件隔离；修复文件后点击右侧「重新检测」即可恢复全部窗口管理能力。")),
                                                ),
                                        ),
                                )
                                .child(
                                    std_button("wm-recheck-exe", i18n::tr_zh_str("重新检测"), BTN_H_COMPACT)
                                        .outline()
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.fetch_domain_for_page("window_manager", cx);
                                            if is_ipc_connected() {
                                                let dirty = this.async_dirty.clone();
                                                call_rpc(
                                                    "settings",
                                                    "windowManager.getRuntimeStats",
                                                    json!({}),
                                                    move |v| {
                                                        push_control_async(
                                                            "wm_runtime_stats_full",
                                                            v,
                                                            &dirty,
                                                        );
                                                    },
                                                );
                                            }
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("已重新检测窗口管理组件与显示器拓扑"),
                                                false,
                                            ));
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
            // ── TAB 1: snap_zones ──────────────────────────────────────────────
            .when(self.active_sub_tab == "snap_zones" || self.active_sub_tab.is_empty(), |col| {
                // 按当前选中显示器的真实物理分辨率比例动态驱动虚拟显示器宽高（原生兼容 16:10 / 16:9 / 21:9 / 9:16 竖屏）
                let sel_mon_obj = monitors
                    .iter()
                    .find(|m| m.get("id").and_then(Value::as_str) == Some(sel_mon_id.as_str()))
                    .or_else(|| monitors.first());
                let (sel_mon_phys_w, sel_mon_phys_h) = sel_mon_obj
                    .and_then(|m| {
                        let w = m.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                        let h = m.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                        if w > 0 && h > 0 { Some((w, h)) } else { None }
                    })
                    .unwrap_or_else(crate::window_shell::primary_monitor_physical_resolution);
                let sel_mon_aspect = format_monitor_aspect_badge(sel_mon_phys_w, sel_mon_phys_h);
                let sel_mon_name = sel_mon_obj
                    .and_then(|m| m.get("name").and_then(Value::as_str))
                    .filter(|s| !s.trim().is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| i18n::tr_zh_str("主显示器"));
                let (stage_w, stage_h) = compute_monitor_mockup_size(
                    sel_mon_phys_w,
                    sel_mon_phys_h,
                    if is_narrow { 400.0 } else { 600.0 },
                    350.0,
                );
                let mon_for_edit = sel_mon_id.clone();
                let vd_for_edit = sel_vd_id.clone();
                let lay_for_edit = active_layout.as_ref().map(|l| l.id.clone()).unwrap_or_default();
                let bkey_reset = binding_key.clone();
                let bindings_reset = monitor_bindings.clone();
                let raw_lays_create = raw_layouts.clone();
                let raw_lays_del = raw_layouts.clone();
                let bindings_del = monitor_bindings.clone();
                let new_lay_inp_save = wm_new_lay_name_inp.clone();
                let active_lay_id_ops = active_layout.as_ref().map(|l| l.id.clone()).unwrap_or_default();
                let active_lay_name_ops = active_layout.as_ref().map(|l| l.name.clone()).unwrap_or_default();
                // 新建布局模式下，预览显示器实时展示待创建布局（可被右侧「布局操作」列直接编辑，未创建前不落盘）
                let create_preview_layout_json: Option<Value> = if new_grid_open {
                    Some(
                        self.ui_values
                            .get("wm_new_preview_layout")
                            .cloned()
                            .unwrap_or_else(|| {
                                build_wm_new_preview_layout(
                                    new_grid_rows,
                                    new_grid_cols,
                                    new_layout_is_free,
                                    global_zone_gap_px,
                                )
                            }),
                    )
                } else {
                    None
                };
                let preview_zones_all: Vec<SnapZoneRect> = if new_grid_open {
                    create_preview_layout_json
                        .as_ref()
                        .map(resolve_snap_layout_zones)
                        .unwrap_or_default()
                } else {
                    active_layout
                        .as_ref()
                        .map(|l| l.zones.clone())
                        .unwrap_or_default()
                };
                let selected_preview_zone = self
                    .ui_values
                    .get("wm_preview_sel")
                    .and_then(Value::as_u64)
                    .map(|v| v as usize)
                    .filter(|i| *i < preview_zones_all.len())
                    .or_else(|| (!preview_zones_all.is_empty()).then_some(0));
                let preview_free_mode = *self.ui_flags.get("wm_preview_free_mode").unwrap_or(&false);
                let active_raw_layout_opt = raw_layouts
                    .iter()
                    .find(|l| l.get("id").and_then(Value::as_str) == Some(active_lay_id_ops.as_str()))
                    .cloned()
                    .or_else(|| {
                        active_layout.as_ref().map(|l| {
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
                                "zoneCount": l.zones.len(),
                                "zones": zones,
                            })
                        })
                    });
                let preview_template_opt: Option<Value> = if new_grid_open {
                    create_preview_layout_json.clone()
                } else {
                    active_raw_layout_opt.clone()
                };
                let preview_layout_id = if new_grid_open {
                    WM_CREATE_PREVIEW_ID.to_string()
                } else {
                    active_lay_id_ops.clone()
                };
                let preview_free_mode_effective = if new_grid_open {
                    new_layout_is_free
                } else {
                    preview_free_mode
                };
                let preview_layout: Option<SnapLayoutModel> = if new_grid_open {
                    Some(SnapLayoutModel {
                        id: WM_CREATE_PREVIEW_ID.into(),
                        name: String::new(),
                        zones: preview_zones_all.clone(),
                    })
                } else {
                    active_layout.clone()
                };
                let active_lay_friendly = active_layout
                    .as_ref()
                    .map(|l| friendly_snap_layout_name(&l.name, l.zones.len()))
                    .unwrap_or_else(|| {
                        if layouts.is_empty() {
                            i18n::tr_zh_str("无布局")
                        } else {
                            i18n::tr_zh_str("主次三栏")
                        }
                    });
                let bound_lay_friendly = if bound_layout_id.is_empty() {
                    String::new()
                } else {
                    layouts
                        .iter()
                        .find(|l| l.id == bound_layout_id)
                        .map(|l| friendly_snap_layout_name(&l.name, l.zones.len()))
                        .unwrap_or_else(|| i18n::tr_zh_str("自定义布局"))
                };
                let scope_summary = friendly_wm_scope_summary(
                    &monitors,
                    &sel_mon_id,
                    &vdesktops,
                    &sel_vd_id,
                    per_vd_enabled,
                );
                let snap_trigger_mode = wm_dom_snap
                    .pointer("/settings/snapZones/triggerMode")
                    .or_else(|| wm_dom_snap.pointer("/snapZones/triggerMode"))
                    .and_then(Value::as_str)
                    .unwrap_or("shift");
                let snap_trigger_hint = match snap_trigger_mode {
                    "right_click" => i18n::tr_zh_str("拖动窗口时轻点右键即可吸附热区，点击下方缩略卡片实时切换"),
                    "edge" => i18n::tr_zh_str("拖动窗口贴近屏幕边缘即可自动吸附热区，点击下方缩略卡片实时切换"),
                    _ => i18n::tr_zh_str("拖动窗口按住 Shift 即可吸附热区，点击下方缩略卡片实时切换"),
                };
                col
                    // 过期绑定审计清理横幅
                    .when(stale_total > 0, |c| {
                        c.child(
                            elevated_card(pal)
                                .p(px(14.0))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .min_w_0()
                                        .items_center()
                                        .justify_between()
                                        .flex_wrap()
                                        .gap(px(10.0))
                                        .child(
                                            h_dir()
                                                .flex_1()
                                                .min_w_0()
                                                .gap(px(8.0))
                                                .items_center()
                                                .child(
                                                    lucide_svg("circle-alert", 15.0)
                                                        .flex_shrink_0()
                                                        .text_color(pal.warning),
                                                )
                                                .child(
                                                    truncated_text_with_tooltip(
                                                        "wm-stale-bindings-msg",
                                                        i18n::tr_zh_fmt_str("检测到 {{stale_total}} 条过期分屏绑定（离线显示器 {{stale_mon_cnt}} 条 / 已删除桌面 {{stale_vd_cnt}} 条）", &[("stale_total", &format!("{}", stale_total)), ("stale_mon_cnt", &format!("{}", stale_mon_cnt)), ("stale_vd_cnt", &format!("{}", stale_vd_cnt))]),
                                                        12.4,
                                                        FontWeight::SEMIBOLD,
                                                        pal.text_primary,
                                                    )
                                                    .flex_1(),
                                                ),
                                        )
                                        .child(
                                            std_button("wm-clean-stale", i18n::tr_zh_str("一键清理"), BTN_H_COMPACT)
                                                .flex_shrink_0()
                                                .outline()
                                                .icon(t3k_btn_icon("trash-2"))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if !is_ipc_connected() {
                                                        this.toast_text = Some((i18n::tr_zh_str("独立预览模式无法执行清理"), true));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let dirty = this.async_dirty.clone();
                                                    call_rpc(
                                                        "settings",
                                                        "windowManager.cleanStaleBindings",
                                                        json!({ "cleanOfflineMonitors": true, "cleanRemovedDesktops": true }),
                                                        move |v| {
                                                            push_control_async("wm_clean_stale", v, &dirty);
                                                        },
                                                    );
                                                    this.notify_async_dirty();
                                                })),
                                        ),
                                ),
                        )
                    })
                    // 主视觉舞台：现代铝合金微晶屏幕 + 可视化布局画廊 + 渐进式披露多屏范围
                    .child(
                        elevated_card(pal)
                            .p(px(18.0))
                            .gap(px(14.0))
                            .overflow_hidden()
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .flex_wrap()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.5))
                                            .child(
                                                h_dir()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::tr_zh_str("磁吸分屏布局")),
                                                    )
                                                    .child(micro_tag(
                                                        active_lay_friendly.clone(),
                                                        true,
                                                        pal,
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_fmt_str("共 {{count}} 套分屏模板", &[("count", &format!("{}", layouts.len()))])),
                                                    ),
                                            )
                                            .child(
                                                truncated_text_with_tooltip(
                                                    "wm-snap-trigger-hint",
                                                    snap_trigger_hint,
                                                    12.0,
                                                    FontWeight::MEDIUM,
                                                    pal.text_muted,
                                                )
                                                .w_full(),
                                            ),
                                    )
                                    // 精炼操作集群：1 主钮 + 1 次钮 + 2 图标快捷钮（告别 4 枚长文按钮墙）
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                std_button("wm-open-direct-ed", i18n::tr_zh_str("全屏可视化编辑"), BTN_H_COMPACT)
                                                    .primary()
                                                    .icon(t3k_btn_icon("pencil"))
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "windowManager.execAction",
                                                            json!({
                                                                "action": "open_layout_editor_direct",
                                                                "directEditor": true,
                                                                "monitorId": mon_for_edit,
                                                                "desktopId": vd_for_edit,
                                                                "layoutId": lay_for_edit,
                                                            }),
                                                            i18n::tr_zh_str("已拉起 1:1 全屏交互式分屏编辑器"),
                                                            "window_manager",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                std_button("preview-snap-zones", i18n::tr_zh_str("预览热区"), BTN_H_COMPACT)
                                                    .outline()
                                                    .icon(t3k_btn_icon("eye"))
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.invoke_host_action_and_refresh(
                                                            "windowManager.execAction",
                                                            json!({ "action": canonical_wm_action("show_zones_preview") }),
                                                            i18n::tr_zh_str("已在当前屏幕触发分屏热区叠层预览"),
                                                            "window_manager",
                                                            cx,
                                                        );
                                                    })),
                                            )
                                            .child(
                                                icon_button(
                                                    "wm-open-lay-center",
                                                    "layout-grid",
                                                    i18n::tr_zh_str("打开桌面布局管理中心"),
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action_and_refresh(
                                                        "windowManager.execAction",
                                                        json!({ "action": canonical_wm_action("open_layout_editor") }),
                                                        i18n::tr_zh_str("已打开桌面布局管理中心"),
                                                        "window_manager",
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    "wm-import-pt",
                                                    "download",
                                                    i18n::tr_zh_str("从 PowerToys FancyZones 导入已有分屏布局"),
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if !is_ipc_connected() {
                                                        this.toast_text = Some((
                                                            i18n::tr_zh_str("请从主程序启动以导入 PowerToys 布局"),
                                                            true,
                                                        ));
                                                        cx.notify();
                                                        return;
                                                    }
                                                    let dirty = this.async_dirty.clone();
                                                    call_rpc(
                                                        "settings",
                                                        "windowManager.importPowerToysLayouts",
                                                        json!({}),
                                                        move |v| {
                                                            push_control_async("wm_import_pt", v, &dirty);
                                                        },
                                                    );
                                                    this.notify_async_dirty();
                                                })),
                                            ),
                                    ),
                            )
                            // 渐进式披露的生效范围轻条（彻底隐藏 DISPLAY#...#{GUID} 硬件串，零溢出）
                            .when(!monitors.is_empty() || !vdesktops.is_empty(), |card| {
                                card.child(
                                    v_flex()
                                        .w_full()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .px(px(11.0))
                                        .py(px(8.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(8.0))
                                        // 1. 显示器选择行：常驻展示当前检测到的物理屏幕、真实分辨率与宽高比（多屏可一键切换）
                                        .when(!monitors.is_empty(), |box_c| {
                                            box_c.child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(6.0))
                                                    .flex_wrap()
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .flex_shrink_0()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("显示器：")),
                                                    )
                                                    .children(monitors.iter().enumerate().map(|(mi, m)| {
                                                        let mid = m.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                                        let mname = m
                                                            .get("name")
                                                            .and_then(Value::as_str)
                                                            .map(str::to_string)
                                                            .unwrap_or_else(|| i18n::tr_zh_str("显示器"));
                                                        let mw = m.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
                                                        let mh = m.get("height").and_then(Value::as_u64).unwrap_or(0) as u32;
                                                        let prim = m.get("isPrimary").and_then(Value::as_bool).unwrap_or(false);
                                                        let aspect = format_monitor_aspect_badge(mw, mh);
                                                        let prim_tag = if prim { i18n::tr_zh_str(" · 主屏") } else { String::new() };
                                                        let lbl = if mw > 0 && mh > 0 {
                                                            format!("{mname}{prim_tag} ({mw}×{mh} · {aspect})")
                                                        } else {
                                                            format!("{mname}{prim_tag}")
                                                        };
                                                        let active = mid == sel_mon_id;
                                                        let mid_clk = mid.clone();
                                                        selectable_chip(
                                                            SharedString::from(format!("wm-mon-{mi}")),
                                                            lbl,
                                                            active,
                                                            pal,
                                                        )
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.ui_strings.insert("wm_sel_mon".into(), mid_clk.clone());
                                                            cx.notify();
                                                        }))
                                                    })),
                                            )
                                        })
                                        // 2. 虚拟桌面选择行：常驻呈现全部 Windows 虚拟桌面 + 一键「按桌面独立绑定」微开关
                                        .when(!vdesktops.is_empty(), |box_c| {
                                            box_c.child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .justify_between()
                                                    .flex_wrap()
                                                    .gap(px(6.0))
                                                    .child(
                                                        h_dir()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .gap(px(6.0))
                                                            .flex_wrap()
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .flex_shrink_0()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(pal.text_muted)
                                                                    .child(i18n::tr_zh_str("虚拟桌面：")),
                                                            )
                                                            .children(vdesktops.iter().enumerate().map(|(vi, vd)| {
                                                                let vid = vd.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                                                let vname = vd
                                                                    .get("name")
                                                                    .and_then(Value::as_str)
                                                                    .map(str::trim)
                                                                    .filter(|s| !s.is_empty())
                                                                    .map(String::from)
                                                                    .unwrap_or_else(|| i18n::tr_zh_fmt_str("桌面 {{num}}", &[("num", &format!("{}", vi + 1))]));
                                                                let is_cur = vd.get("isCurrent").and_then(Value::as_bool).unwrap_or(false);
                                                                let lbl = if is_cur {
                                                                    i18n::tr_zh_fmt_str("{{vname}} (当前)", &[("vname", &format!("{}", vname))])
                                                                } else {
                                                                    vname
                                                                };
                                                                let active = per_vd_enabled && vid == sel_vd_id;
                                                                let vid_clk = vid.clone();
                                                                let enable_vd_on_click = !per_vd_enabled;
                                                                selectable_chip(
                                                                    SharedString::from(format!("wm-vd-{vi}")),
                                                                    lbl,
                                                                    active,
                                                                    pal,
                                                                )
                                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                                    this.ui_strings.insert("wm_sel_vd".into(), vid_clk.clone());
                                                                    if enable_vd_on_click {
                                                                        let dom = this
                                                                            .domains
                                                                            .entry("window_manager".into())
                                                                            .or_insert_with(|| json!({}));
                                                                        write_dotted_value(
                                                                            dom,
                                                                            "settings.snapZones.perVirtualDesktop",
                                                                            json!(true),
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "windowManager.updateSettings",
                                                                            json!({ "settings": { "snapZones": { "perVirtualDesktop": true } } }),
                                                                            i18n::tr_zh_str("已开启按虚拟桌面独立绑定，可为每个桌面指定专属分屏布局"),
                                                                            "window_manager",
                                                                            cx,
                                                                        );
                                                                    } else {
                                                                        cx.notify();
                                                                    }
                                                                }))
                                                            })),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .id("wm-toggle-per-vd-quick")
                                                            .flex_shrink_0()
                                                            .h(px(24.0))
                                                            .px(px(9.0))
                                                            .gap(px(5.0))
                                                            .items_center()
                                                            .rounded(px(99.0))
                                                            .cursor_pointer()
                                                            .bg(if per_vd_enabled {
                                                                pal.accent_soft
                                                            } else {
                                                                pal.surface_bg
                                                            })
                                                            .border_1()
                                                            .border_color(if per_vd_enabled {
                                                                pal.accent_border
                                                            } else {
                                                                pal.border_subtle
                                                            })
                                                            .hover(move |s| s.border_color(pal.accent_border))
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                let next_val = !per_vd_enabled;
                                                                let dom = this
                                                                    .domains
                                                                    .entry("window_manager".into())
                                                                    .or_insert_with(|| json!({}));
                                                                write_dotted_value(
                                                                    dom,
                                                                    "settings.snapZones.perVirtualDesktop",
                                                                    json!(next_val),
                                                                );
                                                                this.invoke_host_action_and_refresh(
                                                                    "windowManager.updateSettings",
                                                                    json!({ "settings": { "snapZones": { "perVirtualDesktop": next_val } } }),
                                                                    if next_val {
                                                                        i18n::tr_zh_str("已开启按虚拟桌面独立绑定布局")
                                                                    } else {
                                                                        i18n::tr_zh_str("已切换为全部虚拟桌面共用当前显示器布局")
                                                                    },
                                                                    "window_manager",
                                                                    cx,
                                                                );
                                                            }))
                                                            .child(
                                                                lucide_svg(
                                                                    if per_vd_enabled { "check" } else { "layers" },
                                                                    12.0,
                                                                )
                                                                .flex_shrink_0()
                                                                .text_color(if per_vd_enabled {
                                                                    pal.accent_text
                                                                } else {
                                                                    pal.text_muted
                                                                }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                    .font_weight(FontWeight::MEDIUM)
                                                                    .text_color(if per_vd_enabled {
                                                                        pal.accent_text
                                                                    } else {
                                                                        pal.text_secondary
                                                                    })
                                                                    .child(if per_vd_enabled {
                                                                        i18n::tr_zh_str("按虚拟桌面独立绑定：开")
                                                                    } else {
                                                                        i18n::tr_zh_str("按虚拟桌面独立绑定")
                                                                    }),
                                                            ),
                                                    ),
                                            )
                                        })
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .items_center()
                                                .justify_between()
                                                .gap(px(8.0))
                                                .child(
                                                    h_dir()
                                                        .flex_1()
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .gap(px(7.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("monitor", 13.5)
                                                                .flex_shrink_0()
                                                                .text_color(pal.text_muted),
                                                        )
                                                        .child(
                                                            truncated_text_with_tooltip(
                                                                "wm-scope-summary-text",
                                                                if bound_lay_friendly.is_empty() {
                                                                    i18n::tr_zh_fmt_str("当前生效：{{scope_summary}} · 跟随全局默认布局", &[("scope_summary", &format!("{}", scope_summary))])
                                                                } else {
                                                                    i18n::tr_zh_fmt_str("当前生效：{{scope_summary}} · 已独立绑定「{{bound_lay_friendly}}」", &[("scope_summary", &format!("{}", scope_summary)), ("bound_lay_friendly", &format!("{}", bound_lay_friendly))])
                                                                },
                                                                12.0,
                                                                FontWeight::MEDIUM,
                                                                pal.text_secondary,
                                                            )
                                                            .flex_1(),
                                                        ),
                                                )
                                                .child(
                                                    h_dir()
                                                        .flex_shrink_0()
                                                        .gap(px(4.0))
                                                        .items_center()
                                                        .when(!bound_layout_id.is_empty(), |r| {
                                                            r.child(
                                                                std_button("wm-reset-binding", i18n::tr_zh_str("恢复默认"), BTN_H_COMPACT)
                                                                    .ghost()
                                                                    .icon(t3k_btn_icon("rotate-ccw"))
                                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                                        let mut next_map = bindings_reset.clone();
                                                                        next_map.remove(&bkey_reset);
                                                                        let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                                        write_dotted_value(
                                                                            dom,
                                                                            "settings.snapZones.monitorBindings",
                                                                            Value::Object(next_map.clone()),
                                                                        );
                                                                        this.invoke_host_action_and_refresh(
                                                                            "windowManager.updateSettings",
                                                                            json!({ "settings": { "snapZones": { "monitorBindings": next_map } } }),
                                                                            i18n::tr_zh_str("已恢复该屏幕跟随全局默认布局"),
                                                                            "window_manager",
                                                                            cx,
                                                                        );
                                                                    })),
                                                            )
                                                        })
                                                        .child(
                                                            icon_button(
                                                                "wm-refresh-stats",
                                                                "refresh-cw",
                                                                i18n::tr_zh_str("刷新显示器与虚拟桌面拓扑"),
                                                                BTN_H_COMPACT,
                                                            )
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                this.fetch_domain_for_page("window_manager", cx);
                                                                if is_ipc_connected() {
                                                                    let dirty = this.async_dirty.clone();
                                                                    call_rpc(
                                                                        "settings",
                                                                        "windowManager.getRuntimeStats",
                                                                        json!({}),
                                                                        move |v| {
                                                                            push_control_async(
                                                                                "wm_runtime_stats_full",
                                                                                v,
                                                                                &dirty,
                                                                            );
                                                                        },
                                                                    );
                                                                }
                                                                this.toast_text = Some((
                                                                    i18n::tr_zh_str("已刷新显示器与虚拟桌面拓扑"),
                                                                    false,
                                                                ));
                                                                cx.notify();
                                                            })),
                                                        ),
                                                ),
                                        ),
                                )
                            })
                            // 可视化迷你缩略图布局画廊（置于显示器上方，含末尾「新建布局」卡片）
                            .child({
                                let bkey_clk_base = binding_key.clone();
                                let binds_clk_base = monitor_bindings.clone();
                                let has_mon_or_vd = !monitors.is_empty() || per_vd_enabled;
                                let rename_lay_target = self
                                    .ui_strings
                                    .get("wm_rename_lay_target")
                                    .cloned()
                                    .unwrap_or_default();
                                let hovered_lay_target = self
                                    .ui_strings
                                    .get("wm_hover_lay_id")
                                    .cloned()
                                    .unwrap_or_default();
                                h_dir()
                                    .w_full()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .children(layouts.clone().into_iter().map(|lay| {
                                        let active = active_layout.as_ref().map(|a| a.id == lay.id).unwrap_or(false);
                                        // 新建布局面板展开时只高亮「新建布局」卡片，避免当前布局与新建入口同时点亮造成误判
                                        let active_visual = active && !new_grid_open;
                                        let lid = lay.id.clone();
                                        let lid_for_rename = lay.id.clone();
                                        let lid_for_dup = lay.id.clone();
                                        let lid_for_hover = lay.id.clone();
                                        let show_card_actions = active_visual || hovered_lay_target == lay.id;
                                        let raw_name_for_rename = lay.name.clone();
                                        let raw_name_for_dup = lay.name.clone();
                                        let friendly = friendly_snap_layout_name(&lay.name, lay.zones.len());
                                        let friendly_click = friendly.clone();
                                        let zone_cnt = lay.zones.len();
                                        let bkey_c = bkey_clk_base.clone();
                                        let binds_c = binds_clk_base.clone();
                                        let raw_lay_for_thumb = raw_layouts
                                            .iter()
                                            .find(|r| r.get("id").and_then(Value::as_str) == Some(lay.id.as_str()));
                                        let lay_gap_px = effective_snap_layout_gap_px(raw_lay_for_thumb, global_zone_gap_px);
                                        let thumb = render_mini_snap_thumbnail(&lay, active_visual, pal, lay_gap_px);
                                        let is_renaming = rename_lay_open
                                            && !new_grid_open
                                            && rename_lay_target == lay.id;
                                        let (card_info, card_actions): (Div, Option<Div>) = if is_renaming {
                                            let rename_inp_card = wm_rename_lay_inp.clone();
                                            let rename_inp_save_card = wm_rename_lay_inp.clone();
                                            let ok_btn = render_snap_card_action_icon(
                                                SharedString::from(format!("snap-lay-rename-ok-{}", lay.id)),
                                                "check",
                                                SharedString::from(i18n::tr_zh_str("保存名称")),
                                                true,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let target = this
                                                    .ui_strings
                                                    .get("wm_rename_lay_target")
                                                    .cloned()
                                                    .unwrap_or_default();
                                                let value = rename_inp_save_card.read(cx).value().trim().to_string();
                                                this.apply_wm_layout_rename(&target, &value, cx);
                                            }));
                                            let cancel_btn = render_snap_card_action_icon(
                                                SharedString::from(format!("snap-lay-rename-cancel-{}", lay.id)),
                                                "x",
                                                SharedString::from(i18n::tr_zh_str("取消")),
                                                false,
                                                pal,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.ui_flags.insert("wm_rename_lay_open".into(), false);
                                                this.ui_strings.remove("wm_rename_lay_target");
                                                cx.notify();
                                            }));
                                            (
                                                v_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .gap(px(4.0))
                                                    .child(
                                                        div().w_full().min_w_0().child(
                                                            <Input as Styled>::h(
                                                                Input::new(&rename_inp_card).cleanable(false),
                                                                px(24.0),
                                                            ),
                                                        ),
                                                    )
                                                    .child(
                                                        h_dir()
                                                            .items_center()
                                                            .gap(px(4.0))
                                                            .child(ok_btn)
                                                            .child(cancel_btn),
                                                    ),
                                                None,
                                            )
                                        } else {
                                            let rename_inp_open_card = wm_rename_lay_inp.clone();
                                            let rename_btn = render_snap_card_action_icon(
                                                SharedString::from(format!("snap-lay-rename-{}", lay.id)),
                                                "pencil",
                                                SharedString::from(i18n::tr_zh_str("重命名")),
                                                active_visual,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.ui_strings
                                                    .insert("wm_rename_lay_target".into(), lid_for_rename.clone());
                                                this.ui_flags.insert("wm_rename_lay_open".into(), true);
                                                this.ui_flags.insert("wm_new_grid_open".into(), false);
                                                rename_inp_open_card.update(cx, |s, cx| {
                                                    s.set_value(raw_name_for_rename.clone(), window, cx);
                                                    s.focus(window, cx);
                                                });
                                                cx.notify();
                                            }));
                                            let dup_btn = render_snap_card_action_icon(
                                                SharedString::from(format!("snap-lay-dup-{}", lay.id)),
                                                "copy",
                                                SharedString::from(i18n::tr_zh_str("复制副本")),
                                                active_visual,
                                                pal,
                                            )
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.duplicate_wm_layout(&lid_for_dup, &raw_name_for_dup, cx);
                                            }));
                                            let actions_overlay = v_flex()
                                                .absolute()
                                                .right(px(4.0))
                                                .top(px(4.0))
                                                .items_center()
                                                .gap(px(2.0))
                                                .child(rename_btn)
                                                .child(dup_btn);
                                            (
                                                v_flex()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .gap(px(1.5))
                                                    .child(
                                                        truncated_text_with_tooltip(
                                                            SharedString::from(format!("snap-lay-name-{}", lay.id)),
                                                            friendly.clone(),
                                                            12.0,
                                                            if active_visual { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM },
                                                            if active_visual { pal.accent_text } else { pal.text_primary },
                                                        )
                                                        .w_full()
                                                        .text_center(),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_fmt_str("{{zone_cnt}} 分区", &[("zone_cnt", &format!("{}", zone_cnt))])),
                                                    ),
                                                if show_card_actions { Some(actions_overlay) } else { None },
                                            )
                                        };
                                        let mut card = v_flex()
                                            .relative()
                                            .id(SharedString::from(format!("snap-lay-{}", lay.id)))
                                            .min_w(px(118.0))
                                            .max_w(px(156.0))
                                            .px(px(8.0))
                                            .py(px(8.0))
                                            .rounded(px(9.0))
                                            .items_center()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if active_visual { pal.accent_soft } else { pal.surface_elevated })
                                            .border_1()
                                            .border_color(if active_visual { pal.accent } else { pal.border_hairline })
                                            .when(!active_visual, |el| el.hover(move |s| s.bg(pal.accent_soft).border_color(pal.accent)))
                                            .on_hover(cx.listener(move |this, entered: &bool, _, cx| {
                                                let key = "wm_hover_lay_id";
                                                let cur = this.ui_strings.get(key).cloned().unwrap_or_default();
                                                if *entered {
                                                    if cur != lid_for_hover {
                                                        this.ui_strings.insert(key.into(), lid_for_hover.clone());
                                                        cx.notify();
                                                    }
                                                } else if cur == lid_for_hover {
                                                    this.ui_strings.remove(key);
                                                    cx.notify();
                                                }
                                            }))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.selected_snap_layout_id = lid.clone();
                                                this.ui_flags.insert("wm_new_grid_open".into(), false);
                                                this.ui_flags.insert("wm_rename_lay_open".into(), false);
                                                this.ui_strings.remove("wm_rename_lay_target");
                                                this.ui_values.remove("wm_preview_sel");
                                                this.ui_values.remove("wm_preview_drag");
                                                let mut snap_patch = json!({ "activeLayoutId": lid });
                                                let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                write_dotted_value(dom, "settings.snapZones.activeLayoutId", json!(lid));
                                                if has_mon_or_vd && !bkey_c.is_empty() {
                                                    let mut next_b = binds_c.clone();
                                                    next_b.insert(bkey_c.clone(), json!(lid));
                                                    write_dotted_value(
                                                        dom,
                                                        "settings.snapZones.monitorBindings",
                                                        Value::Object(next_b.clone()),
                                                    );
                                                    if let Some(m) = snap_patch.as_object_mut() {
                                                        m.insert("monitorBindings".into(), Value::Object(next_b));
                                                    }
                                                }
                                                this.invoke_host_action_and_refresh(
                                                    "windowManager.updateSettings",
                                                    json!({ "settings": { "snapZones": snap_patch } }),
                                                    i18n::tr_zh_fmt_str("已切换分屏布局：{{friendly_click}}", &[("friendly_click", &format!("{}", friendly_click))]),
                                                    "window_manager",
                                                    cx,
                                                );
                                                cx.notify();
                                            }))
                                            .child(thumb)
                                            .child(card_info);
                                        if let Some(actions) = card_actions {
                                            card = card.child(actions);
                                        }
                                        card
                                    }))
                                    // 画廊末尾：新建布局卡片（支持网格与自由画布）
                                    .child(
                                        v_flex()
                                            .id("wm-toggle-new-grid")
                                            .min_w(px(118.0))
                                            .max_w(px(156.0))
                                            .px(px(8.0))
                                            .py(px(8.0))
                                            .rounded(px(9.0))
                                            .items_center()
                                            .justify_center()
                                            .gap(px(6.0))
                                            .cursor_pointer()
                                            .bg(if new_grid_open { pal.accent_soft } else { gpui_kit::transparent_black() })
                                            .border_1()
                                            .border_color(if new_grid_open { pal.accent } else { pal.border_strong })
                                            .hover(move |s| s.bg(pal.accent_soft).border_color(pal.accent))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let next = !new_grid_open;
                                                if next {
                                                    // 进入新建模式默认展示空白区块（1×1 网格），并重置为网格类型
                                                    this.ui_strings.insert("wm_new_grid_rows".into(), "1".into());
                                                    this.ui_strings.insert("wm_new_grid_cols".into(), "1".into());
                                                    this.ui_strings.insert("wm_new_layout_kind".into(), "grid".into());
                                                    this.ui_flags.insert("wm_rename_lay_open".into(), false);
                                                    this.reset_wm_new_preview_layout(1, 1, false, global_zone_gap_px, cx);
                                                }
                                                this.ui_flags.insert("wm_new_grid_open".into(), next);
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .w(px(62.0))
                                                    .h(px(36.0))
                                                    .rounded(px(5.0))
                                                    .bg(pal.control_track)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .child(
                                                        lucide_svg(if new_grid_open { "x" } else { "plus" }, 16.0)
                                                            .text_color(if new_grid_open { pal.accent_text } else { pal.text_secondary }),
                                                    ),
                                            )
                                            .child(
                                                v_flex()
                                                    .items_center()
                                                    .gap(px(1.5))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(if new_grid_open { pal.accent_text } else { pal.text_secondary })
                                                            .child(if new_grid_open { i18n::tr_zh_str("收起创建") } else { i18n::tr_zh_str("新建布局") }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_str("网格 / 自由画布")),
                                                    ),
                                            ),
                                    )
                            })
                            // 显示器预览舞台 + 外侧布局操作列（位于「磁吸分屏布局」卡片内部，所见即所得）
                            .child({
                        let usable_h = (stage_h - 10.0).max(60.0);
                        // 将布局真实间距像素按当前显示器物理分辨率等比映射到预览舞台，实时反映全局/布局间距设置
                        let active_gap_px = if new_grid_open {
                            global_zone_gap_px
                        } else {
                            effective_snap_layout_gap_px(active_raw_layout_opt.as_ref(), global_zone_gap_px)
                        };
                        let stage_gap_px = scale_gap_to_preview_px(active_gap_px, stage_w, sel_mon_phys_w as f32);
                        // 内置布局只读展示；新建布局预览可直接编辑临时布局
                        let preview_readonly = !new_grid_open && active_is_builtin;
                        let zones_canvas = div()
                            .relative()
                            .w(px(stage_w))
                            .h(px(usable_h))
                            .when(preview_layout.is_none(), |stage| {
                                stage.child(
                                    div()
                                        .absolute()
                                        .inset_0()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("暂无数据")),
                                )
                            })
                            .when_some(preview_layout.clone(), |stage, lay| {
                                let snapshot_base = lay.zones.clone();
                                let lid_base = preview_layout_id.clone();
                                let tpl_base = preview_template_opt.clone();
                                let selected_base = selected_preview_zone;
                                stage.children(lay.zones.into_iter().enumerate().map(|(zi, z)| {
                                    let (x, y, w, h) = preview_zone_rect_px(&z, stage_w, usable_h, stage_gap_px, 12.0);
                                    let pct_w = (z.w_pct * 100.0).round() as u32;
                                    let pct_h = (z.h_pct * 100.0).round() as u32;
                                    let show_dim = w >= 82.0 && h >= 58.0;
                                    // 内置布局与新建预览只读展示，不显示选中高亮与可编辑光标
                                    let selected = !preview_readonly && selected_base == Some(zi);
                                    let zone_bg = if selected {
                                        if pal.dark {
                                            hex_alpha(pal.accent_hex, 0x3A)
                                        } else {
                                            hex_alpha(pal.accent_hex, 0x18)
                                        }
                                    } else if pal.dark {
                                        hex_alpha(pal.accent_hex, 0x22)
                                    } else {
                                        hex_alpha(0xFFFFFF, 0xDE)
                                    };
                                    let lid_start = lid_base.clone();
                                    let tpl_start = tpl_base.clone();
                                    let snap_start = snapshot_base.clone();
                                    let mut zone_el = div()
                                        .absolute()
                                        .left(px(x))
                                        .top(px(y))
                                        .w(px(w))
                                        .h(px(h))
                                        .rounded(px(7.0))
                                        .bg(zone_bg)
                                        .border_1()
                                        .border_color(if selected { pal.accent } else { pal.accent_border })
                                        .when(!preview_readonly, |d| d.cursor_move())
                                        .flex()
                                        .flex_col()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(4.0))
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                                if preview_readonly {
                                                    return;
                                                }
                                                this.ui_values.insert("wm_preview_sel".into(), json!(zi));
                                                // 编辑模式下直接拖动区块即可改变 X/Y 位置（网格/自由布局均支持）
                                                if let Some(tpl) = tpl_start.as_ref() {
                                                    let orig: Vec<Value> = snap_start
                                                        .iter()
                                                        .map(|zz| json!([zz.x_pct, zz.y_pct, zz.w_pct, zz.h_pct]))
                                                        .collect();
                                                    let start_x: f32 = ev.position.x.into();
                                                    let start_y: f32 = ev.position.y.into();
                                                    this.ui_values.insert(
                                                        "wm_preview_drag".into(),
                                                        json!({
                                                            "layoutId": lid_start,
                                                            "edge": "move",
                                                            "freeMode": preview_free_mode_effective,
                                                            "zoneIdx": zi,
                                                            "startX": start_x,
                                                            "startY": start_y,
                                                            "stageW": stage_w,
                                                            "stageH": usable_h,
                                                            "origZones": orig,
                                                            "template": tpl,
                                                        }),
                                                    );
                                                }
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .size(px(24.0))
                                                .rounded(px(99.0))
                                                .bg(pal.accent_soft)
                                                .border_1()
                                                .border_color(pal.accent_border)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(pal.accent_text)
                                                .child(z.index.to_string()),
                                        )
                                        .when(show_dim, |z_el| {
                                            z_el.child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(format!("{pct_w}% × {pct_h}%")),
                                            )
                                        });
                                    if !preview_readonly {
                                        if let Some(tpl) = tpl_base.as_ref() {
                                            for edge in ["left", "right", "top", "bottom"] {
                                                zone_el = zone_el.child(render_preview_zone_edge_handle(
                                                    edge,
                                                    zi,
                                                    lid_base.clone(),
                                                    tpl.clone(),
                                                    snapshot_base.clone(),
                                                    stage_w,
                                                    usable_h,
                                                    selected,
                                                    preview_free_mode_effective,
                                                    pal,
                                                    cx,
                                                ));
                                            }
                                        }
                                    }
                                    zone_el
                                }))
                            });
                        let monitor_el = div()
                            .w(px(stage_w + 10.0))
                            .flex_shrink_0()
                            .child(aluminum_monitor_mockup(
                                stage_w,
                                stage_h,
                                Some(i18n::tr_zh_fmt_str("{{sel_mon_name}} 实际比例 · {{sel_mon_phys_w}}×{{sel_mon_phys_h}} ({{sel_mon_aspect}})", &[("sel_mon_name", &format!("{}", sel_mon_name)), ("sel_mon_phys_w", &format!("{}", sel_mon_phys_w)), ("sel_mon_phys_h", &format!("{}", sel_mon_phys_h)), ("sel_mon_aspect", &format!("{}", sel_mon_aspect))])),
                                zones_canvas,
                                pal,
                            ));

                        let selected_zone_rect = selected_preview_zone
                            .and_then(|i| preview_zones_all.get(i).cloned());
                        // 同步选中区块的百分比到可手动编辑输入框，并记录本次提交上下文
                        if let Some(zone) = selected_zone_rect.as_ref() {
                            let pw = format!("{}%", (zone.w_pct * 100.0).round() as i32);
                            let ph = format!("{}%", (zone.h_pct * 100.0).round() as i32);
                            let px_val = format!("{}%", (zone.x_pct * 100.0).round() as i32);
                            let py_val = format!("{}%", (zone.y_pct * 100.0).round() as i32);
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-w-input",
                                &pw,
                                &wm_zone_w_inp,
                                window,
                                cx,
                            );
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-h-input",
                                &ph,
                                &wm_zone_h_inp,
                                window,
                                cx,
                            );
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-x-input",
                                &px_val,
                                &wm_zone_x_inp,
                                window,
                                cx,
                            );
                            sync_input_from_backend(
                                &mut self.text_input_last_backend,
                                "wm-zone-y-input",
                                &py_val,
                                &wm_zone_y_inp,
                                window,
                                cx,
                            );
                            if let Some(zi) = selected_preview_zone {
                                let zones_ctx: Vec<Value> = preview_zones_all
                                    .iter()
                                    .map(|z| {
                                        json!([z.x_pct, z.y_pct, z.w_pct, z.h_pct])
                                    })
                                    .collect();
                                self.ui_values.insert(
                                    "wm_zone_pct_ctx".into(),
                                    json!({
                                        "layoutId": preview_layout_id,
                                        "zoneIdx": zi,
                                        "template": preview_template_opt.clone().unwrap_or(Value::Null),
                                        "zones": zones_ctx,
                                    }),
                                );
                            }
                        } else {
                            self.ui_values.remove("wm_zone_pct_ctx");
                        }
                        let zone_count = preview_zones_all.len();
                        let can_edit_layout = preview_template_opt.is_some();
                        let can_delete_zone = selected_preview_zone.is_some()
                            && zone_count > 1
                            && can_edit_layout;

                        let add_zones = preview_zones_all.clone();
                        let add_raw = raw_layouts.clone();
                        let add_lid = preview_layout_id.clone();
                        let add_tpl = preview_template_opt.clone();
                        let lr_zones = preview_zones_all.clone();
                        let lr_raw = raw_layouts.clone();
                        let lr_lid = preview_layout_id.clone();
                        let lr_tpl = preview_template_opt.clone();
                        let lr_sel = selected_preview_zone;
                        let tb_zones = preview_zones_all.clone();
                        let tb_raw = raw_layouts.clone();
                        let tb_lid = preview_layout_id.clone();
                        let tb_tpl = preview_template_opt.clone();
                        let tb_sel = selected_preview_zone;
                        let del_zones = preview_zones_all.clone();
                        let del_raw = raw_layouts.clone();
                        let del_lid = preview_layout_id.clone();
                        let del_tpl = preview_template_opt.clone();
                        let del_sel = selected_preview_zone;
                        let layout_del_lays = raw_lays_del.clone();
                        let layout_del_bindings = bindings_del.clone();
                        let layout_del_id = active_lay_id_ops.clone();
                        let layout_del_name = active_lay_name_ops.clone();
                        let pct_zones = preview_zones_all.clone();
                        let pct_raw = raw_layouts.clone();
                        let pct_lid = preview_layout_id.clone();
                        let pct_tpl = preview_template_opt.clone();

                        let panel_col = v_flex()
                            .when(is_narrow, |d| d.w_full())
                            .when(!is_narrow, |d| d.w(px(236.0)).flex_shrink_0())
                            .p(px(12.0))
                            .gap(px(9.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh_str("布局操作")),
                                    )
                                    .when(new_grid_open || !active_is_builtin, |row| {
                                        row.when_some(selected_preview_zone, |r, zi| {
                                            r.child(micro_tag(format!("#{}", zi + 1), true, pal))
                                        })
                                    }),
                            )
                            // 内置布局只读：仅显示下方布局级操作（重命名 / 复制副本 / 删除），隐藏区块编辑控件
                            .when(new_grid_open || !active_is_builtin, |col_edit| {
                                col_edit
                            .child(
                                segmented_track(pal)
                                    .w_full()
                                    .child(
                                        segmented_item(
                                            "wm-preview-mode-grid",
                                            i18n::tr_zh_str("网格布局"),
                                            !preview_free_mode_effective,
                                            26.0,
                                            pal,
                                        )
                                        .flex_1()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if new_grid_open {
                                                this.ui_strings.insert("wm_new_layout_kind".into(), "grid".into());
                                                this.reset_wm_new_preview_layout(new_grid_rows, new_grid_cols, false, global_zone_gap_px, cx);
                                            } else {
                                                this.ui_flags.insert("wm_preview_free_mode".into(), false);
                                                this.ui_values.remove("wm_preview_drag");
                                                cx.notify();
                                            }
                                        })),
                                    )
                                    .child(
                                        segmented_item(
                                            "wm-preview-mode-free",
                                            i18n::tr_zh_str("自由布局"),
                                            preview_free_mode_effective,
                                            26.0,
                                            pal,
                                        )
                                        .flex_1()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if new_grid_open {
                                                this.ui_strings.insert("wm_new_layout_kind".into(), "free".into());
                                                this.reset_wm_new_preview_layout(new_grid_rows, new_grid_cols, true, global_zone_gap_px, cx);
                                            } else {
                                                this.ui_flags.insert("wm_preview_free_mode".into(), true);
                                                cx.notify();
                                            }
                                        })),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .whitespace_normal()
                                    .child(if preview_free_mode_effective {
                                        i18n::tr_zh_str("拖动区块可移动位置，拖四边或百分比按钮调整大小")
                                    } else {
                                        i18n::tr_zh_str("点击区块选中，拖动边缘联动调整大小，或用百分比按钮微调")
                                    }),
                            )
                            .child(
                                std_button(
                                    "wm-preview-add-zone",
                                    i18n::tr_zh_str("添加区块"),
                                    BTN_H_COMPACT,
                                )
                                .primary()
                                .w_full()
                                .icon(t3k_btn_icon("plus"))
                                .disabled(!can_edit_layout)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let Some(tpl) = add_tpl.as_ref() else { return; };
                                    let mut next = add_zones.clone();
                                    let new_sel = add_free_preview_zone(&mut next);
                                    this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                    // 保持当前布局模式（网格布局下添加区块不自动切到自由布局）
                                    this.apply_wm_preview_zones(&add_raw, &add_lid, tpl, &next, cx);
                                })),
                            )
                            .child(
                                h_dir()
                                    .w_full()
                                    .gap(px(6.0))
                                    .child(
                                        std_button(
                                            "wm-zone-split-lr",
                                            i18n::tr_zh_str("左右拆分"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_1()
                                        .icon(t3k_btn_icon("plus"))
                                        .disabled(!can_edit_layout)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let (Some(tpl), true) = (lr_tpl.as_ref(), !lr_zones.is_empty()) else { return; };
                                            let idx = lr_sel.unwrap_or_else(|| largest_preview_zone_index(&lr_zones));
                                            let mut next = lr_zones.clone();
                                            if let Some(new_sel) = split_preview_zone(&mut next, idx, true) {
                                                this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                                this.apply_wm_preview_zones(&lr_raw, &lr_lid, tpl, &next, cx);
                                            }
                                        })),
                                    )
                                    .child(
                                        std_button(
                                            "wm-zone-split-tb",
                                            i18n::tr_zh_str("上下拆分"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_1()
                                        .icon(t3k_btn_icon("plus"))
                                        .disabled(!can_edit_layout)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let (Some(tpl), true) = (tb_tpl.as_ref(), !tb_zones.is_empty()) else { return; };
                                            let idx = tb_sel.unwrap_or_else(|| largest_preview_zone_index(&tb_zones));
                                            let mut next = tb_zones.clone();
                                            if let Some(new_sel) = split_preview_zone(&mut next, idx, false) {
                                                this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                                this.apply_wm_preview_zones(&tb_raw, &tb_lid, tpl, &next, cx);
                                            }
                                        })),
                                    ),
                            )
                            .child(flat_divider(pal))
                            .when_some(selected_zone_rect, |col_el, zone| {
                                let zi = selected_preview_zone.unwrap_or(0);
                                let pct_w = (zone.w_pct * 100.0).round() as i32;
                                let pct_h = (zone.h_pct * 100.0).round() as i32;
                                let pct_x = (zone.x_pct * 100.0).round() as i32;
                                let pct_y = (zone.y_pct * 100.0).round() as i32;
                                col_el.child(
                                    v_flex()
                                        .w_full()
                                        .gap(px(6.0))
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .items_center()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(format!(
                                                            "{} #{}",
                                                            i18n::tr_zh_str("选中区块"),
                                                            zi + 1
                                                        )),
                                                ),
                                        )
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-w",
                                            "w",
                                            &i18n::tr_zh_str("宽"),
                                            pct_w,
                                            wm_zone_w_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        ))
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-h",
                                            "h",
                                            &i18n::tr_zh_str("高"),
                                            pct_h,
                                            wm_zone_h_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        ))
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-x",
                                            "x",
                                            "X",
                                            pct_x,
                                            wm_zone_x_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        ))
                                        .child(render_zone_pct_stepper(
                                            "wm-zone-y",
                                            "y",
                                            "Y",
                                            pct_y,
                                            wm_zone_y_inp.clone(),
                                            pct_zones.clone(),
                                            pct_raw.clone(),
                                            pct_lid.clone(),
                                            pct_tpl.clone().unwrap_or(Value::Null),
                                            zi,
                                            pal,
                                            cx,
                                        )),
                                )
                            })
                            .child(
                                std_button(
                                    "wm-zone-del-btn",
                                    i18n::tr_zh_str("删除区块"),
                                    BTN_H_COMPACT,
                                )
                                .ghost()
                                .w_full()
                                .icon(t3k_btn_icon("trash-2"))
                                .disabled(!can_delete_zone)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let (Some(tpl), Some(idx)) = (del_tpl.as_ref(), del_sel) else { return; };
                                    let mut next = del_zones.clone();
                                    if delete_preview_zone(&mut next, idx) {
                                        let new_sel = idx.min(next.len().saturating_sub(1));
                                        this.ui_values.insert("wm_preview_sel".into(), json!(new_sel));
                                        this.apply_wm_preview_zones(&del_raw, &del_lid, tpl, &next, cx);
                                    }
                                })),
                            )
                            })
                            .when(!active_lay_id_ops.is_empty() && !new_grid_open, |col_del| {
                                col_del
                                    .child(flat_divider(pal))
                                    .child(
                                        std_button(
                                            "wm-lay-del-btn",
                                            i18n::tr_zh_str("删除布局"),
                                            BTN_H_COMPACT,
                                        )
                                        .ghost()
                                        .w_full()
                                        .icon(t3k_btn_icon("trash-2"))
                                        .disabled(active_is_builtin)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if active_is_builtin {
                                                return;
                                            }
                                            let (next_lays, next_bindings, fallback_id) =
                                                remove_snap_layout_state(
                                                    &layout_del_lays,
                                                    &layout_del_bindings,
                                                    &layout_del_id,
                                                );
                                            // 仅在确认弹窗点击「确定」后才通过宿主提交删除；取消时保持当前布局列表与选中态不变
                                            this.open_confirm_modal(
                                                i18n::tr_zh_str("删除布局"),
                                                i18n::tr_zh_fmt_str(
                                                    "确定要删除分屏布局「{{aname}}」吗？删除后绑定此布局的屏幕将回退默认布局。",
                                                    &[("aname", &format!("{}", layout_del_name))],
                                                ),
                                                i18n::tr_zh_str("确认删除"),
                                                true,
                                                "windowManager.updateSettings",
                                                json!({ "settings": { "snapZones": { "layouts": next_lays, "monitorBindings": Value::Object(next_bindings), "activeLayoutId": fallback_id } } }),
                                                i18n::tr_zh_fmt_str(
                                                    "已删除分屏布局「{{aname}}」",
                                                    &[("aname", &format!("{}", layout_del_name))],
                                                ),
                                                "window_manager",
                                                cx,
                                            );
                                        })),
                                    )
                                    .when(active_is_builtin, |c| {
                                        c.child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .whitespace_normal()
                                                .child(i18n::tr_zh_str("内置布局不可删除，可复制副本后删除")),
                                        )
                                    })
                            });

                        // 内置布局只读不显示右侧区块编辑面板；新建布局预览与自定义布局显示「布局操作」
                        let show_ops_panel = preview_layout.is_some() && (new_grid_open || !active_is_builtin);
                        if is_narrow {
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap(px(12.0))
                                .child(monitor_el)
                                .when(show_ops_panel, |col_el| col_el.child(panel_col))
                        } else {
                            // 左右等宽弹性占位：显示器始终在整行水平居中 + 垂直居中，布局操作列固定贴最右侧
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .items_center()
                                .gap(px(18.0))
                                .child(div().flex_1().min_w_0())
                                .child(monitor_el)
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .justify_end()
                                        .when(show_ops_panel, |slot| slot.child(panel_col)),
                                )
                        }
                    })
                            // 新建布局面板：支持网格快捷模板（行列 1..6）与自由画布
                            .when(new_grid_open, |card| {
                                let grid_tpls: [(String, usize, usize); 4] = [
                                    (i18n::tr_zh_str("左右双分 (1x2)"), 1, 2),
                                    (i18n::tr_zh_str("等宽三列 (1x3)"), 1, 3),
                                    (i18n::tr_zh_str("四宫格 (2x2)"), 2, 2),
                                    (i18n::tr_zh_str("六宫格 (2x3)"), 2, 3),
                                ];
                                card.child(
                                    v_flex()
                                        .p(px(12.0))
                                        .rounded(px(R_CONTROL))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(10.0))
                                        .child(
                                            div().w_full().min_w_0().child(
                                                <Input as Styled>::h(
                                                    Input::new(&wm_new_lay_name_inp).cleanable(true),
                                                    crate::typography::spx(BTN_H_STANDARD),
                                                )
                                                .py(px(6.0)),
                                            ),
                                        )
                                        .child(
                                            h_dir()
                                                .gap(px(8.0))
                                                .flex_wrap()
                                                .items_center()
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(i18n::tr_zh_str("布局类型：")),
                                                )
                                                .child(
                                                    segmented_track(pal)
                                                        .child(
                                                            segmented_item(
                                                                "wm-new-kind-grid",
                                                                i18n::tr_zh_str("网格布局"),
                                                                !new_layout_is_free,
                                                                24.0,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.ui_strings.insert("wm_new_layout_kind".into(), "grid".into());
                                                                this.reset_wm_new_preview_layout(new_grid_rows, new_grid_cols, false, global_zone_gap_px, cx);
                                                            })),
                                                        )
                                                        .child(
                                                            segmented_item(
                                                                "wm-new-kind-free",
                                                                i18n::tr_zh_str("自由布局"),
                                                                new_layout_is_free,
                                                                24.0,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.ui_strings.insert("wm_new_layout_kind".into(), "free".into());
                                                                this.reset_wm_new_preview_layout(new_grid_rows, new_grid_cols, true, global_zone_gap_px, cx);
                                                            })),
                                                        ),
                                                ),
                                        )
                                        .when(new_layout_is_free, |panel| {
                                            panel.child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .px(px(10.0))
                                                    .py(px(8.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(pal.control_track)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .whitespace_normal()
                                                    .child(i18n::tr_zh_str("空白画布：创建后可在预览中直接添加区块、拖动位置并调整每块百分比")),
                                            )
                                        })
                                        .when(!new_layout_is_free, |panel| {
                                            panel
                                                .child(
                                                    h_dir()
                                                        .gap(px(6.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).text_color(pal.text_muted).child(i18n::tr_zh_str("快捷网格模板：")))
                                                        .children(grid_tpls.iter().enumerate().map(|(ti, (tlbl, tr, tc))| {
                                                            let r_v = *tr;
                                                            let c_v = *tc;
                                                            selectable_chip(
                                                                SharedString::from(format!("wm-ng-tpl-{ti}")),
                                                                tlbl.clone(),
                                                                new_grid_rows == r_v && new_grid_cols == c_v,
                                                                pal,
                                                            )
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.ui_strings.insert("wm_new_grid_rows".into(), r_v.to_string());
                                                                this.ui_strings.insert("wm_new_grid_cols".into(), c_v.to_string());
                                                                this.reset_wm_new_preview_layout(r_v, c_v, false, global_zone_gap_px, cx);
                                                            }))
                                                        })),
                                                )
                                                .child(
                                                    h_dir()
                                                        .gap(px(14.0))
                                                        .flex_wrap()
                                                        .items_center()
                                                        .child(
                                                            h_dir()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).child(i18n::tr_zh_str("行数 (1-6)：")))
                                                                .child(
                                                                    std_button("wm-ng-r-dec", "-", BTN_H_COMPACT)
                                                                        .outline()
                                                                        .disabled(new_grid_rows <= 1)
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let next_rows = new_grid_rows.saturating_sub(1).max(1);
                                                                            this.ui_strings.insert(
                                                                                "wm_new_grid_rows".into(),
                                                                                next_rows.to_string(),
                                                                            );
                                                                            this.reset_wm_new_preview_layout(next_rows, new_grid_cols, false, global_zone_gap_px, cx);
                                                                        })),
                                                                )
                                                                .child(micro_tag(i18n::tr_zh_fmt_str("{{count}} 行", &[("count", &format!("{}", new_grid_rows))]), true, pal))
                                                                .child(
                                                                    std_button("wm-ng-r-inc", "+", BTN_H_COMPACT)
                                                                        .outline()
                                                                        .disabled(new_grid_rows >= 6)
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let next_rows = (new_grid_rows + 1).min(6);
                                                                            this.ui_strings.insert(
                                                                                "wm_new_grid_rows".into(),
                                                                                next_rows.to_string(),
                                                                            );
                                                                            this.reset_wm_new_preview_layout(next_rows, new_grid_cols, false, global_zone_gap_px, cx);
                                                                        })),
                                                                ),
                                                        )
                                                        .child(
                                                            h_dir()
                                                                .gap(px(6.0))
                                                                .items_center()
                                                                .child(div().text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).child(i18n::tr_zh_str("列数 (1-6)：")))
                                                                .child(
                                                                    std_button("wm-ng-c-dec", "-", BTN_H_COMPACT)
                                                                        .outline()
                                                                        .disabled(new_grid_cols <= 1)
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let next_cols = new_grid_cols.saturating_sub(1).max(1);
                                                                            this.ui_strings.insert(
                                                                                "wm_new_grid_cols".into(),
                                                                                next_cols.to_string(),
                                                                            );
                                                                            this.reset_wm_new_preview_layout(new_grid_rows, next_cols, false, global_zone_gap_px, cx);
                                                                        })),
                                                                )
                                                                .child(micro_tag(i18n::tr_zh_fmt_str("{{new_grid_cols}} 列", &[("new_grid_cols", &format!("{}", new_grid_cols))]), true, pal))
                                                                .child(
                                                                    std_button("wm-ng-c-inc", "+", BTN_H_COMPACT)
                                                                        .outline()
                                                                        .disabled(new_grid_cols >= 6)
                                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                                            let next_cols = (new_grid_cols + 1).min(6);
                                                                            this.ui_strings.insert(
                                                                                "wm_new_grid_cols".into(),
                                                                                next_cols.to_string(),
                                                                            );
                                                                            this.reset_wm_new_preview_layout(new_grid_rows, next_cols, false, global_zone_gap_px, cx);
                                                                        })),
                                                                ),
                                                        )
                                                        .child(micro_tag(i18n::tr_zh_fmt_str("共 {{v1}} 区", &[("v1", &format!("{}", new_grid_rows * new_grid_cols))]), false, pal)),
                                                )
                                        })
                                        .child(
                                            h_dir()
                                                .w_full()
                                                .min_w_0()
                                                .justify_end()
                                                .child(
                                                    std_button("wm-ng-save", i18n::tr_zh_str("创建并启用布局"), BTN_H_STANDARD)
                                                        .flex_shrink_0()
                                                        .primary()
                                                        .icon(t3k_btn_icon("check"))
                                                        .on_click(cx.listener(move |this, _, window, cx| {
                                                            let raw_n = new_lay_inp_save.read(cx).value().trim().to_string();
                                                            let final_n = if raw_n.is_empty() {
                                                                if new_layout_is_free {
                                                                    i18n::tr_zh_str("自定义画布")
                                                                } else {
                                                                    i18n::tr_zh_fmt_str("自定义网格 {{new_grid_rows}}x{{new_grid_cols}}", &[("new_grid_rows", &format!("{}", new_grid_rows)), ("new_grid_cols", &format!("{}", new_grid_cols))])
                                                                }
                                                            } else {
                                                                raw_n
                                                            };
                                                            let unix_ms = std::time::SystemTime::now()
                                                                .duration_since(std::time::UNIX_EPOCH)
                                                                .map(|d| d.as_millis())
                                                                .unwrap_or(0);
                                                            let new_id = if new_layout_is_free {
                                                                format!("custom_free_{unix_ms}")
                                                            } else {
                                                                format!("custom_grid_{unix_ms}")
                                                            };
                                                            // 以新建预览区的当前几何为准保存（保留创建期在右侧操作列中做的添加/拆分/百分比调整）
                                                            let mut new_lay = this
                                                                .ui_values
                                                                .get("wm_new_preview_layout")
                                                                .cloned()
                                                                .unwrap_or_else(|| {
                                                                    build_wm_new_preview_layout(
                                                                        new_grid_rows,
                                                                        new_grid_cols,
                                                                        new_layout_is_free,
                                                                        global_zone_gap_px,
                                                                    )
                                                                });
                                                            if let Some(obj) = new_lay.as_object_mut() {
                                                                obj.insert("id".into(), json!(new_id));
                                                                obj.insert("name".into(), json!(final_n));
                                                                obj.insert("builtin".into(), json!(false));
                                                                obj.insert("wheelSwitchEnabled".into(), json!(true));
                                                                obj.insert("gap".into(), json!(global_zone_gap_px.clamp(0, 48)));
                                                                obj.insert("showSpacing".into(), json!(global_zone_gap_px > 0));
                                                            }
                                                            let mut next_lays = raw_lays_create.clone();
                                                            next_lays.push(new_lay);
                                                            this.selected_snap_layout_id = new_id.clone();
                                                            this.ui_values.remove("wm_preview_sel");
                                                            this.ui_values.remove("wm_preview_drag");
                                                            this.ui_values.remove("wm_new_preview_layout");
                                                            this.ui_flags.insert("wm_preview_free_mode".into(), new_layout_is_free);
                                                            this.ui_flags.insert("wm_new_grid_open".into(), false);
                                                            new_lay_inp_save.update(cx, |s, cx| s.set_value("", window, cx));
                                                            let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                                            write_dotted_value(dom, "settings.snapZones.layouts", json!(next_lays));
                                                            write_dotted_value(dom, "settings.snapZones.activeLayoutId", json!(new_id));
                                                            this.invoke_host_action_and_refresh(
                                                                "windowManager.updateSettings",
                                                                json!({ "settings": { "snapZones": { "layouts": next_lays, "activeLayoutId": new_id } } }),
                                                                if new_layout_is_free {
                                                                    i18n::tr_zh_fmt_str("已创建并启用自由布局「{{final_n}}」", &[("final_n", &format!("{}", final_n))])
                                                                } else {
                                                                    i18n::tr_zh_fmt_str("已创建并启用网格布局「{{final_n}}」", &[("final_n", &format!("{}", final_n))])
                                                                },
                                                                "window_manager",
                                                                cx,
                                                            );
                                                        })),
                                                ),
                                        ),
                                )
                            })
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        this.handle_wm_preview_drag_move(ev, cx);
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.finish_wm_preview_drag(cx);
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.finish_wm_preview_drag(cx);
                        }),
                    )
            })
            // ── TAB 2/3/4: 委托至 settings_pages_wm_tabs.rs（WebView2 经验证架构） ──
            .when_some(custom_tab_el, |col, el| col.child(el))
    }

    /// SnapZones 排除应用名单卡片（独立尾部卡片，固定渲染于 SnapZones 页签全部设置项之后）
    pub(in crate::views::settings_view) fn render_wm_snap_excluded_tail(
        &mut self,
        pal: GpuiPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if self.active_page != "window_manager"
            || !(self.active_sub_tab == "snap_zones" || self.active_sub_tab.is_empty())
        {
            return None;
        }
        let snap_excluded_apps: Vec<String> = self
            .domains
            .get("window_manager")
            .and_then(|d| {
                d.pointer("/settings/snapZones/excludedApps")
                    .or_else(|| d.pointer("/snapZones/excludedApps"))
            })
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();
        let wm_snap_excl_inp = self.get_or_create_input(
            "wm-snap-excl-input",
            &i18n::tr_zh_str("输入 SnapZones 排除进程名（如 photoshop.exe）"),
            window,
            cx,
        );
        let snap_excl_add = snap_excluded_apps.clone();
        let snap_excl_all = snap_excluded_apps.clone();
        let snap_excl_inp_save = wm_snap_excl_inp.clone();

        Some(
            elevated_card(pal)
                .p(px(16.0))
                .gap(px(10.0))
                .child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(1.5))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr_zh_fmt_str(
                                            "SnapZones 排除应用名单 ({{count}})",
                                            &[("count", &format!("{}", snap_excluded_apps.len()))],
                                        )),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("拖动名单中软件的窗口时绝不弹出磁吸分屏热区")),
                                ),
                        )
                        .child(
                            std_button("wm-snap-excl-pick", i18n::tr_zh_str("从屏幕抓取 / 选择应用"), BTN_H_COMPACT)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("crosshair"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_window_picker_modal(
                                        "wm_snap_excl",
                                        i18n::tr_zh_str("选择 SnapZones 排除应用"),
                                        cx,
                                    );
                                })),
                        ),
                )
                .child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.0))
                        .child(div().flex_1().min_w_0().child(Input::new(&wm_snap_excl_inp).cleanable(true)))
                        .child(
                            std_button("wm-snap-excl-add", i18n::tr_zh_str("添加排除"), BTN_H_STANDARD)
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("plus"))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let norm = normalize_exe_name(&snap_excl_inp_save.read(cx).value());
                                    if norm.is_empty() {
                                        this.toast_text = Some((i18n::tr_zh_str("请输入要排除的进程名（如 photoshop.exe）"), true));
                                        cx.notify();
                                        return;
                                    }
                                    let mut next = snap_excl_add.clone();
                                    if !next.iter().any(|x| x.eq_ignore_ascii_case(&norm)) {
                                        next.push(norm);
                                    }
                                    snap_excl_inp_save.update(cx, |s, cx| s.set_value("", window, cx));
                                    let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                    write_dotted_value(dom, "settings.snapZones.excludedApps", json!(next));
                                    this.invoke_host_action_and_refresh(
                                        "windowManager.updateSettings",
                                        json!({ "settings": { "snapZones": { "excludedApps": next } } }),
                                        i18n::tr_zh_str("已更新 SnapZones 排除应用名单"),
                                        "window_manager",
                                        cx,
                                    );
                                })),
                        ),
                )
                .when(!snap_excluded_apps.is_empty(), |card| {
                    card.child(flat_divider(pal)).child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .flex_wrap()
                            .gap(px(6.0))
                            .children(snap_excluded_apps.into_iter().enumerate().map(|(i, app)| {
                                let app_rm = app.clone();
                                let list_now = snap_excl_all.clone();
                                let rm_tip = SharedString::from(i18n::tr_zh_str("移除排除应用"));
                                let rm_btn = entity_chip_remove_btn(
                                    SharedString::from(format!("wm-snap-excl-del-{i}")),
                                    pal,
                                )
                                .tooltip(move |w, cx| Tooltip::new(rm_tip.clone()).build(w, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let mut next = list_now.clone();
                                    next.retain(|x| !x.eq_ignore_ascii_case(&app_rm));
                                    let dom = this.domains.entry("window_manager".into()).or_insert_with(|| json!({}));
                                    write_dotted_value(dom, "settings.snapZones.excludedApps", json!(next));
                                    this.invoke_host_action_and_refresh(
                                        "windowManager.updateSettings",
                                        json!({ "settings": { "snapZones": { "excludedApps": next } } }),
                                        i18n::tr_zh_str("已从 SnapZones 排除名单移除该应用"),
                                        "window_manager",
                                        cx,
                                    );
                                }));
                                let icon_el = app_icon_badge(
                                    get_cached_process_icon(&app),
                                    "shield",
                                    16.0,
                                    pal.text_muted,
                                );
                                removable_entity_chip_custom_icon(
                                    icon_el, app, true, 220.0, pal, rm_btn,
                                )
                            })),
                    )
                })
                .into_any_element(),
        )
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_layout_canvas_percent_zones_are_normalized_inside_canvas() {
        let lay = json!({
            "id": "custom_canvas",
            "name": "Canvas",
            "type": "canvas",
            "zones": [
                { "id": 0, "x": 0.0, "y": 0.0, "w": 50.0, "h": 100.0 },
                { "id": 1, "x": 50.0, "y": 0.0, "w": 50.0, "h": 100.0 }
            ]
        });
        let zones = crate::views::settings_view::resolve_snap_layout_zones(&lay);
        assert_eq!(zones.len(), 2);
        assert!((zones[0].w_pct - 0.5).abs() < 0.01);
        assert!((zones[0].h_pct - 1.0).abs() < 0.01);
        assert!((zones[1].x_pct - 0.5).abs() < 0.01);
    }

    #[test]
    fn snap_zone_gap_resolution_matches_domain_layout_and_preview_scale() {
        // 域未加载回退 16px；读取全局设置并按 Schema 上限 48 钳制
        assert_eq!(resolve_snap_zone_gap_px(None), 16);
        let dom = json!({ "settings": { "snapZones": { "zoneGap": 32 } } });
        assert_eq!(resolve_snap_zone_gap_px(Some(&dom)), 32);
        let clamped = json!({ "snapZones": { "zoneGap": 200 } });
        assert_eq!(resolve_snap_zone_gap_px(Some(&clamped)), 48);

        // 布局级 showSpacing=false 强制 0px；显式 gap 优先；未指定时回退全局
        let spaced = json!({ "showSpacing": true, "gap": 24 });
        let flush = json!({ "showSpacing": false, "gap": 24 });
        let fallback = json!({ "showSpacing": true });
        assert_eq!(effective_snap_layout_gap_px(Some(&spaced), 12), 24);
        assert_eq!(effective_snap_layout_gap_px(Some(&flush), 12), 0);
        assert_eq!(effective_snap_layout_gap_px(Some(&fallback), 12), 12);
        assert_eq!(effective_snap_layout_gap_px(None, 12), 12);

        // 4K 屏在 480px 预览舞台上 16px 间距精确映射为 2px；0px 保持紧贴
        assert_eq!(scale_gap_to_preview_px(16, 480.0, 3840.0), 2.0);
        assert_eq!(scale_gap_to_preview_px(48, 480.0, 3840.0), 6.0);
        assert_eq!(scale_gap_to_preview_px(0, 480.0, 3840.0), 0.0);
        assert!(mini_thumbnail_gap_px(0, 62.0) == 0.0);
        assert!(mini_thumbnail_gap_px(16, 62.0) > mini_thumbnail_gap_px(8, 62.0));
        assert!(mini_thumbnail_gap_px(48, 62.0) <= 4.5);

        // 相邻两列：外缘完整 gap、相邻内边各退半个 gap -> 相邻分区间距精确等于 gap
        let left = SnapZoneRect { index: 1, x_pct: 0.0, y_pct: 0.0, w_pct: 0.5, h_pct: 1.0 };
        let right = SnapZoneRect { index: 2, x_pct: 0.5, y_pct: 0.0, w_pct: 0.5, h_pct: 1.0 };
        let (lx, ly, lw, lh) = preview_zone_rect_px(&left, 400.0, 200.0, 10.0, 5.0);
        let (rx, ry, rw, rh) = preview_zone_rect_px(&right, 400.0, 200.0, 10.0, 5.0);
        assert_eq!((lx, ly, lw, lh), (10.0, 10.0, 185.0, 180.0));
        assert_eq!((rx, ry, rw, rh), (205.0, 10.0, 185.0, 180.0));
        assert_eq!(rx - (lx + lw), 10.0);
        let (zx, _, zw, _) = preview_zone_rect_px(&left, 400.0, 200.0, 0.0, 5.0);
        let (zx2, _, _, _) = preview_zone_rect_px(&right, 400.0, 200.0, 0.0, 5.0);
        assert_eq!((zx, zw, zx2), (0.0, 200.0, 200.0));

        // 新建网格/画布布局继承当前全局间距像素
        let grid = build_grid_layout_json("g".into(), "Grid".into(), 2, 2, 24);
        assert_eq!(grid["gap"], 24);
        let free = build_free_layout_json("f".into(), "Free".into(), 32);
        assert_eq!(free["gap"], 32);
    }

    #[test]
    fn create_preview_layout_defaults_to_blank_block_and_templates_update() {
        let blank = build_wm_new_preview_layout(1, 1, false, 16);
        assert_eq!(blank["type"], "canvas");
        assert_eq!(blank["zoneCount"], 1);
        let blank_zones = resolve_snap_layout_zones(&blank);
        assert_eq!(blank_zones.len(), 1);
        assert!((blank_zones[0].w_pct - 1.0).abs() < 1e-3);
        assert!((blank_zones[0].h_pct - 1.0).abs() < 1e-3);

        let quad = build_wm_new_preview_layout(2, 2, false, 16);
        assert_eq!(quad["zoneCount"], 4);
        assert_eq!(resolve_snap_layout_zones(&quad).len(), 4);

        let free = build_wm_new_preview_layout(2, 2, true, 16);
        assert_eq!(free["zoneCount"], 1);
        assert_eq!(resolve_snap_layout_zones(&free).len(), 1);
    }

    #[test]
    fn remove_snap_layout_state_cleans_bindings_and_falls_back() {
        let raw = vec![
            json!({"id":"template_none","name":"No layout","type":"none","builtin":true}),
            json!({"id":"template_columns","name":"Columns","type":"grid","builtin":true,"rows":1,"columns":3}),
            json!({"id":"custom_a","name":"Custom","type":"grid","builtin":false,"rows":1,"columns":2}),
        ];
        let mut bindings = serde_json::Map::new();
        bindings.insert("MON-1".into(), json!("template_columns"));
        bindings.insert("MON-2".into(), json!("custom_a"));

        let (next, next_bindings, fallback) =
            remove_snap_layout_state(&raw, &bindings, "template_columns");
        assert_eq!(next.len(), 2);
        assert!(!next.iter().any(|l| l["id"] == "template_columns"));
        assert!(!next_bindings.contains_key("MON-1"));
        assert_eq!(
            next_bindings.get("MON-2").and_then(Value::as_str),
            Some("custom_a")
        );
        assert_eq!(fallback, "custom_a");

        // 删除全部布局后回退空串且不 panic
        let (after_custom, _, fallback_after_custom) =
            remove_snap_layout_state(&next, &next_bindings, "custom_a");
        assert_eq!(fallback_after_custom, "template_none");
        let (empty_layouts, _, empty_fallback) =
            remove_snap_layout_state(&after_custom, &bindings, "template_none");
        assert!(empty_layouts.is_empty());
        assert!(empty_fallback.is_empty());
    }

    #[test]
    fn remove_snap_layout_activates_previous_layout_before_deleted_one() {
        let raw = vec![
            json!({"id":"lay_a","name":"A","type":"grid","builtin":false,"rows":1,"columns":2}),
            json!({"id":"lay_b","name":"B","type":"grid","builtin":false,"rows":1,"columns":2}),
            json!({"id":"lay_c","name":"C","type":"grid","builtin":false,"rows":1,"columns":2}),
        ];
        let bindings = serde_json::Map::new();
        // 删除中间的 B -> 激活其前面的 A
        let (_, _, fallback) = remove_snap_layout_state(&raw, &bindings, "lay_b");
        assert_eq!(fallback, "lay_a");
        // 删除末尾的 C -> 激活其前面的 B
        let (_, _, fallback) = remove_snap_layout_state(&raw, &bindings, "lay_c");
        assert_eq!(fallback, "lay_b");
        // 删除首个 A -> 无前置布局，回退到后面的 B
        let (_, _, fallback) = remove_snap_layout_state(&raw, &bindings, "lay_a");
        assert_eq!(fallback, "lay_b");
    }
}
