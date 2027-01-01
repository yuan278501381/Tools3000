// ─────────────────────────────────────────────────────────────────────────────
// settings_control/wm_layout_support.rs — 窗口管理布局辅助函数与布局操作状态提交
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::views::settings_view::SnapZoneRect;
use super::wm_layout_preview::{
    canvas_layout_from_zones, set_preview_zone_pct, WM_CREATE_PREVIEW_ID,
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

/// 兼容读取窗口管理显示器名称（优先 `name` -> `friendlyName` -> `displayName` -> `deviceName` -> `id`，自动跳过空白字符串）
pub(super) fn resolve_wm_monitor_display_name(monitor: &Value, fallback: &str) -> String {
    ["name", "friendlyName", "displayName", "deviceName", "id"]
        .into_iter()
        .find_map(|key| {
            monitor
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| fallback.to_string())
}

/// 生成人类可读的屏幕/桌面生效范围摘要（彻底隐藏底层 `DISPLAY#...#{GUID}` 硬件长串与 `template_*` ID）
pub(super) fn friendly_wm_scope_summary(
    monitors: &[Value],
    sel_mon_id: &str,
    vdesktops: &[Value],
    sel_vd_id: &str,
    per_vd_enabled: bool,
) -> String {
    let fallback_primary = i18n::tr_zh_str("主显示器");
    let mon_label = monitors
        .iter()
        .find(|m| m.get("id").and_then(Value::as_str) == Some(sel_mon_id))
        .or_else(|| monitors.first())
        .map(|m| {
            let name = resolve_wm_monitor_display_name(m, &fallback_primary);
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
pub(super) fn render_snap_card_action_icon(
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
        let is_builtin = next_lays
            .iter()
            .find(|l| l.get("id").and_then(Value::as_str) == Some(layout_id))
            .map(|l| {
                l.get("builtin")
                    .or_else(|| l.get("builtIn"))
                    .and_then(Value::as_bool)
                    .unwrap_or_else(|| layout_id.starts_with("template_"))
            })
            .unwrap_or_else(|| layout_id.starts_with("template_"));
        if is_builtin {
            self.ui_flags.insert("wm_rename_lay_open".into(), false);
            self.ui_strings.remove("wm_rename_lay_target");
            cx.notify();
            return;
        }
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
            i18n::tr_zh_fmt_str("已重命名布局为「{{new_n}}」", &[("new_n", clean)]),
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
        let new_name = i18n::tr_zh_fmt_str("{{aname}} (副本)", &[("aname", layout_name)]);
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
            i18n::tr_zh_fmt_str("已复制并创建新布局「{{new_name}}」", &[("new_name", &new_name.to_string())]),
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
                    i18n::tr_zh_fmt_str("已更新同应用速切热键：{{combo}}", &[("combo", combo)])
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
                    i18n::tr_zh_fmt_str("已绑定工作区中枢热键：{{combo}}", &[("combo", combo)])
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
                i18n::tr_zh_fmt_str("已更新窗口管理热键：{{combo}}", &[("combo", combo)])
            },
            "window_manager",
            cx,
        );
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

    #[test]
    fn resolve_wm_monitor_display_name_falls_back_through_all_aliases() {
        assert_eq!(
            resolve_wm_monitor_display_name(&json!({"name": "DELL U2723QE", "friendlyName": "F", "displayName": "D", "deviceName": "\\\\.\\DISPLAY1", "id": "m1"}), "Fallback"),
            "DELL U2723QE"
        );
        assert_eq!(
            resolve_wm_monitor_display_name(&json!({"name": "   ", "friendlyName": "LG UltraFine", "deviceName": "\\\\.\\DISPLAY1", "id": "m1"}), "Fallback"),
            "LG UltraFine"
        );
        assert_eq!(
            resolve_wm_monitor_display_name(&json!({"displayName": "Display 2", "deviceName": "\\\\.\\DISPLAY2", "id": "m2"}), "Fallback"),
            "Display 2"
        );
        assert_eq!(
            resolve_wm_monitor_display_name(&json!({"deviceName": "\\\\.\\DISPLAY3", "id": "m3"}), "Fallback"),
            "\\\\.\\DISPLAY3"
        );
        assert_eq!(
            resolve_wm_monitor_display_name(&json!({"id": "mon_4"}), "Fallback"),
            "mon_4"
        );
        assert_eq!(
            resolve_wm_monitor_display_name(&json!({}), "Fallback"),
            "Fallback"
        );
    }
}
