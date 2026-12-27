// ─────────────────────────────────────────────────────────────────────────────
// settings_view/primitives.rs — 共享纯 UI 辅助原语与无状态解析工具
//
// 注意：本文件是 views/ 下唯一允许封装 gpui_kit `Button::new`（仅限 `icon_button`）的文件，
// 受 typography.rs 静态单测永久守护。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{v_flex, Sizable as _, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, point, px, AnyElement, Bounds, Context, Div, ElementId, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, PathBuilder, Pixels, SharedString,
    Stateful, StatefulInteractiveElement as _, Styled as _,
};
use serde_json::{json, Value};
use tools3000_settings_model::{
    PageDef, PageTabDef, SettingsI18n,
};

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, is_rtl, RtlStyledExt};
use crate::theme_bridge::GpuiPalette;
use crate::typography::{fpx, scale_dim, spx};
use crate::ui_primitives::{
    desktop_status_bar, elevated_card, flat_divider, floating_shadows, kbd_combo_compact,
    pill_shadows, segmented_track, t3k_btn_icon, t3k_button, TypographyExt as _, T3kButton,
    BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CONTROL, TAB_H_STANDARD,
};

use super::settings_sticky::build_hidden_advanced_preview_summary;
use super::state::{SnapLayoutModel, SnapZoneRect, SETTINGS_CANVAS_MAX_W};
use super::SettingsAppView;

/// 返回色板预设的当前语种名称（支持 16 语种词典 + 英文回退）
pub(in crate::views) fn localized_color_swatch_name(hex_val: &str, name_zh: &str) -> SharedString {
    let en = match hex_val {
        "auto" => "Follow Theme",
        "#3B82F6" => "Ocean Blue",
        "#06B6D4" => "Glacier Cyan",
        "#8B5CF6" => "Aurora Violet",
        "#10B981" => "Emerald Green",
        "#F59E0B" => "Amber Orange",
        "#F43F5E" => "Crimson Rose",
        "#FFFFFF" => "Pure White",
        "#111827" => "Obsidian Black",
        _ => name_zh,
    };
    i18n::t_or("", name_zh, en)
}

/// 统一双语插值辅助函数（先经 16 语种字典反查，再按 `{{name}}` 插值并在 RTL 下对技术令牌自动 LRI..PDI 隔离）
pub(in crate::views) fn fmt_bilingual(zh_tmpl: &str, en_tmpl: &str, args: &[(&str, &str)]) -> String {
    let tmpl = i18n::t_or_str("", zh_tmpl, en_tmpl);
    tools3000_settings_model::i18n::format_interpolated(&tmpl, args, is_rtl())
}

/// 对标 WebView2 `--surface-sheen`：在设置主内容纸张左上角渲染极轻柔主题色径向微光（零位图开销）
pub(in crate::views) fn paper_ambient_sheen(pal: GpuiPalette) -> AnyElement {
    let accent = pal.accent;
    let is_dark = pal.dark;
    canvas(
        |_bounds, _w, _cx| (),
        move |bounds: Bounds<Pixels>, _, window, _cx| {
            let x0 = f32::from(bounds.origin.x);
            let y0 = f32::from(bounds.origin.y);
            let w = f32::from(bounds.size.width).max(1.0);
            let h = f32::from(bounds.size.height).max(1.0);
            let cx = x0 + w * 0.16;
            let cy = y0 - h * 0.22;

            const LAYERS: usize = 20;
            const SEGMENTS: usize = 48;
            let per_layer_alpha = if is_dark { 0.0036 } else { 0.0018 };
            for layer in 0..LAYERS {
                let t = layer as f32 / (LAYERS - 1) as f32;
                let frac = 1.0 - t * 0.84;
                let rx = w * 0.44 * frac;
                let ry = h * 1.10 * frac;
                let mut pb = PathBuilder::fill();
                for s in 0..=SEGMENTS {
                    let theta = (s as f32 / SEGMENTS as f32) * std::f32::consts::TAU;
                    let pt = point(px(cx + rx * theta.cos()), px(cy + ry * theta.sin()));
                    if s == 0 {
                        pb.move_to(pt);
                    } else {
                        pb.line_to(pt);
                    }
                }
                if let Ok(path) = pb.build() {
                    window.paint_path(path, hsla(accent.h, accent.s, accent.l, per_layer_alpha));
                }
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .right_0()
    .h(px(190.0))
    .into_any_element()
}


/// 精确规范化 WindowManager 动作名（严格对齐 C++ WindowKitController 蛇形协议）
pub fn canonical_wm_action(action: &str) -> &'static str {
    match action {
        "openLayoutEditor" | "open_layout_editor" => "open_layout_editor",
        "showZonesPreview" | "show_zones_preview" => "show_zones_preview",
        "openWorkspaceHub" | "open_workspace_hub" => "open_workspace_hub",
        "openQuickSwitch" | "open_quick_switch" => "open_quick_switch",
        _ => "open_layout_editor",
    }
}

/// 从 windowManager.getSettings 响应中提取布局数组（同时兼容 /settings/snapZones/layouts 与 /snapZones/layouts）
pub fn extract_snap_layouts_array(domain_val: &Value) -> Option<&Vec<Value>> {
    domain_val
        .pointer("/settings/snapZones/layouts")
        .or_else(|| domain_val.pointer("/snapZones/layouts"))
        .and_then(Value::as_array)
}

/// 解析 C++ WindowKitController 真实返回的 Grid/Focus/Canvas 分屏布局
pub(in crate::views) fn resolve_snap_layout_zones(lay: &Value) -> Vec<SnapZoneRect> {
    if let Some(arr) = lay.get("zones").and_then(Value::as_array) {
        if !arr.is_empty() {
            // 兼容两套坐标口径：Rust 原始 0..1 归一化坐标与 C++ translateRustLayoutToUi 输出的 0..100 百分比坐标，
            // 混用会让 Canvas 布局全部分区跑到画布外而呈现空白预览/空白缩略图。
            let mut raw: Vec<(f32, f32, f32, f32)> = arr
                .iter()
                .map(|z| {
                    let x = z.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                    let y = z.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32;
                    let w = z
                        .get("w")
                        .or_else(|| z.get("width"))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.5) as f32;
                    let h = z
                        .get("h")
                        .or_else(|| z.get("height"))
                        .and_then(Value::as_f64)
                        .unwrap_or(1.0) as f32;
                    (x, y, w, h)
                })
                .collect();
            let percent_scale = raw.iter().any(|(x, y, w, h)| *x > 1.0 || *y > 1.0 || *w > 1.0 || *h > 1.0);
            if percent_scale {
                for r in &mut raw { r.0 /= 100.0; r.1 /= 100.0; r.2 /= 100.0; r.3 /= 100.0; }
            }
            return raw
                .into_iter()
                .enumerate()
                .map(|(i, (x, y, w, h))| SnapZoneRect {
                    index: i + 1,
                    x_pct: x.clamp(0.0, 1.0),
                    y_pct: y.clamp(0.0, 1.0),
                    w_pct: w.clamp(0.05, 1.0),
                    h_pct: h.clamp(0.05, 1.0),
                })
                .collect();
        }
    }

    let kind = lay.get("type").and_then(Value::as_str).unwrap_or("");
    if kind == "none" {
        return Vec::new();
    }
    if kind == "focus" {
        return vec![
            SnapZoneRect { index: 1, x_pct: 0.08, y_pct: 0.08, w_pct: 0.56, h_pct: 0.68 },
            SnapZoneRect { index: 2, x_pct: 0.22, y_pct: 0.16, w_pct: 0.56, h_pct: 0.68 },
            SnapZoneRect { index: 3, x_pct: 0.36, y_pct: 0.24, w_pct: 0.56, h_pct: 0.68 },
        ];
    }

    let rows = lay.get("rows").and_then(Value::as_u64).unwrap_or(0) as usize;
    let cols = lay.get("columns").and_then(Value::as_u64).unwrap_or(0) as usize;
    if rows == 0 || cols == 0 {
        return Vec::new();
    }

    let row_pcts: Vec<f32> = lay
        .get("rowPercents")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_f64).map(|v| (v as f32) / 100.0).collect())
        .filter(|v: &Vec<f32>| v.len() == rows)
        .unwrap_or_else(|| vec![1.0 / rows as f32; rows]);
    let col_pcts: Vec<f32> = lay
        .get("colPercents")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_f64).map(|v| (v as f32) / 100.0).collect())
        .filter(|v: &Vec<f32>| v.len() == cols)
        .unwrap_or_else(|| vec![1.0 / cols as f32; cols]);

    let mut row_starts = vec![0.0f32; rows + 1];
    for r in 0..rows {
        row_starts[r + 1] = (row_starts[r] + row_pcts[r]).min(1.0);
    }
    let mut col_starts = vec![0.0f32; cols + 1];
    for c in 0..cols {
        col_starts[c + 1] = (col_starts[c] + col_pcts[c]).min(1.0);
    }

    let mut bounds: HashMap<usize, (f32, f32, f32, f32)> = HashMap::new();
    if let Some(cm) = lay.get("cellMap").and_then(Value::as_array) {
        for (r, row_val) in cm.iter().enumerate().take(rows) {
            if let Some(row_arr) = row_val.as_array() {
                for (c, cell_val) in row_arr.iter().enumerate().take(cols) {
                    let zid = cell_val.as_u64().unwrap_or((r * cols + c) as u64) as usize;
                    let x0 = col_starts[c];
                    let x1 = col_starts[c + 1];
                    let y0 = row_starts[r];
                    let y1 = row_starts[r + 1];
                    bounds
                        .entry(zid)
                        .and_modify(|b| {
                            b.0 = b.0.min(x0);
                            b.1 = b.1.min(y0);
                            b.2 = b.2.max(x1);
                            b.3 = b.3.max(y1);
                        })
                        .or_insert((x0, y0, x1, y1));
                }
            }
        }
    } else {
        let mut idx = 0;
        for r in 0..rows {
            for c in 0..cols {
                bounds.insert(idx, (col_starts[c], row_starts[r], col_starts[c + 1], row_starts[r + 1]));
                idx += 1;
            }
        }
    }

    let mut keys: Vec<usize> = bounds.keys().copied().collect();
    keys.sort_unstable();
    keys.into_iter()
        .enumerate()
        .map(|(i, k)| {
            let (x0, y0, x1, y1) = bounds[&k];
            SnapZoneRect {
                index: i + 1,
                x_pct: x0,
                y_pct: y0,
                w_pct: (x1 - x0).max(0.05),
                h_pct: (y1 - y0).max(0.05),
            }
        })
        .collect()
}

pub(in crate::views) fn default_demo_snap_layouts() -> Vec<SnapLayoutModel> {
    let raw = vec![
        (
            json!({"id":"template_priority_grid","type":"grid","rows":1,"columns":3,"rowPercents":[100],"colPercents":[25,50,25],"cellMap":[[0,1,2]]}),
            i18n::t_or_str("", "三列主屏（中宽聚焦）", "Priority Grid (3 Columns)"),
        ),
        (
            json!({"id":"template_columns","type":"grid","rows":1,"columns":3,"rowPercents":[100],"colPercents":[33.3,33.4,33.3],"cellMap":[[0,1,2]]}),
            i18n::t_or_str("", "等宽三列", "Equal 3 Columns"),
        ),
        (
            json!({"id":"template_quad","type":"grid","rows":2,"columns":2,"rowPercents":[50,50],"colPercents":[50,50],"cellMap":[[0,1],[2,3]]}),
            i18n::t_or_str("", "四宫格 2x2", "2x2 Quad Grid"),
        ),
        (
            json!({"id":"template_focus","type":"focus"}),
            i18n::t_or_str("", "聚焦层叠 3 区", "Focus Cascade (3 Zones)"),
        ),
        (
            json!({"id":"template_rows","type":"grid","rows":3,"columns":1,"rowPercents":[33.3,33.4,33.3],"colPercents":[100],"cellMap":[[0],[1],[2]]}),
            i18n::t_or_str("", "上下三行", "3 Stacked Rows"),
        ),
    ];
    raw.into_iter()
        .map(|(v, name)| SnapLayoutModel {
            id: v["id"].as_str().unwrap_or("").into(),
            name,
            zones: resolve_snap_layout_zones(&v),
        })
        .collect()
}

/// 将 schema.rs 中的页签 icon_id 安全映射为 assets_icons.rs 存在的官方 SVG 名
pub(in crate::views) fn tab_icon_name(icon_id: &str) -> &'static str {
    match icon_id {
        "camera" => "camera",
        "pin" => "pin",
        "video" => "video",
        "sparkles" => "sparkles",
        "file-text" | "book-open" => "file-text",
        "globe" => "globe",
        "download" => "download",
        "mouse" => "mouse",
        "pencil" => "pencil",
        "palette" => "palette",
        "sliders-horizontal" => "sliders-horizontal",
        "layout-grid" => "layout-grid",
        "app-window" => "app-window",
        "layers" => "layers",
        "wrench" => "wrench",
        "search" => "search",
        "database" => "hard-drive",
        "terminal" => "terminal",
        _ => "settings",
    }
}

/// 统一构造全站微晶物理质感按钮（13px 清晰字号 / 500+ 饱满字重 / 28px 紧凑或 32px 标准高度 / 8px 圆角）
pub(in crate::views) fn std_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    height: f32,
) -> T3kButton {
    t3k_button(id, label, height)
}

/// 统一构造中性幽灵图标按钮（带 tooltip，r_6 圆角，自动经多语言管线翻译中文 tooltip）
pub(in crate::views) fn icon_button(
    id: impl Into<SharedString>,
    lucide_name: &str,
    tip: impl Into<SharedString>,
    size_px: f32,
) -> Button {
    let raw_tip: SharedString = tip.into();
    let localized_tip = i18n::tr_zh(raw_tip.as_ref());
    let icon_token = size_px.clamp(16.0, crate::ui_primitives::BTN_SIZE_TOKEN_COMPACT_PX);
    Button::new(id.into())
        .ghost()
        .with_size(Size::Size(spx(icon_token)))
        .size(spx(size_px))
        .rounded(spx(R_CONTROL))
        .icon(t3k_btn_icon(lucide_name))
        .tooltip(localized_tip)
}

/// 多项可折行高克制中性微晶芯片（对标 Arke / Linear / macOS：未选中柔和轨道灰，选中纯净卡片白/暗底 + 1px 柔和描边 + 轻投影 + 清晰高对比主文，彻底告别刺眼粗蓝框贴纸）
pub(in crate::views) fn selectable_chip(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    active: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let el = h_dir()
        .id(id)
        .h(spx(BTN_H_COMPACT))
        .max_w_full()
        .overflow_hidden()
        .px(spx(10.0))
        .rounded(spx(R_CONTROL))
        .gap(spx(5.5))
        .items_center()
        .cursor_pointer()
        .bg(if active {
            pal.surface_bg
        } else {
            pal.control_track
        })
        .text_size(fpx(crate::typography::TYPE_CAPTION))
        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .text_color(if active { pal.text_primary } else { pal.text_secondary });

    let lbl_el = div().min_w_0().truncate().child(label.into());
    if active {
        el.border_1()
            .border_color(pal.accent_border)
            .shadow(pill_shadows(pal.dark))
            .child(lucide_svg("check", scale_dim(11.5)).flex_shrink_0().text_color(pal.accent_text))
            .child(lbl_el)
    } else {
        el.border_1()
            .border_color(pal.border_hairline)
            .hover(move |s| {
                s.bg(pal.surface_elevated)
                    .border_color(pal.border_subtle)
                    .text_color(pal.text_primary)
            })
            .child(lbl_el)
    }
}

/// 带单色图标的中性分段页签项（与 segmented_track / segmented_item 完全同源，支持 RTL 与防长语种折断）
pub(in crate::views) fn segmented_icon_item(
    id: impl Into<ElementId>,
    icon_name: &str,
    label: impl Into<String>,
    active: bool,
    height_px: f32,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let fg = if active { pal.text_primary } else { pal.text_secondary };
    let el = h_dir()
        .id(id)
        .h(spx(height_px))
        .px(spx(11.0))
        .flex_shrink_0()
        .rounded(spx(5.0))
        .gap(spx(6.0))
        .items_center()
        .justify_center()
        .cursor_pointer()
        // compat-nowrap-safe: 分段页签胶囊置于 flex_wrap 轨道内，字面不折行
        .whitespace_nowrap()
        .text_size(fpx(crate::typography::TYPE_BODY))
        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .text_color(fg);

    let el = if active {
        el.bg(pal.control_active)
            .border_1()
            .border_color(pal.border_hairline)
            .shadow(pill_shadows(pal.dark))
    } else {
        el.hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
    };

    el.child(lucide_svg(icon_name, scale_dim(13.5)).text_color(fg))
        .child(label.into())
}

/// Arke 扁平列表行尾极轻删除按钮（常态低噪点浅灰，hover 才显语义红，自动支持多语言 tooltip）
pub(in crate::views) fn flat_trash_button(
    id: impl Into<ElementId>,
    tip: impl Into<SharedString>,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let raw_tip: SharedString = tip.into();
    let localized_tip = i18n::tr_zh(raw_tip.as_ref());
    div()
        .id(id)
        .size(spx(26.0))
        .flex_shrink_0()
        .rounded(spx(R_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(pal.text_muted)
        .hover(move |s| s.bg(pal.wash).text_color(pal.danger))
        .tooltip(move |w, cx| Tooltip::new(localized_tip.clone()).build(w, cx))
        .child(lucide_svg("trash-2", scale_dim(13.5)).text_color(pal.text_muted))
}

/// 全局触发类内联热键（WindowKit 热键、动作流热键、远控急救热键等）须拦截系统硬保留键

pub(in crate::views) fn inline_hotkey_blocks_hard_reserved(target: &str) -> bool {
    target.starts_with("wm-hk:")
        || target.starts_with("workflow:")
        || target == "setting:rem-shortcut"
}

/// 将任意 JSON 域值转为适合 TextInput 展示的规范文本（兼容 Array -> 逗号分隔串）
pub(in crate::views) fn resolve_setting_display_string(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(arr) => arr
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(", "),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// 标准化十六进制颜色解析（容错带/不带 #）
pub(in crate::views) fn parse_hex_color(raw: &str) -> Option<u32> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() == 6 {
        u32::from_str_radix(s, 16).ok()
    } else {
        None
    }
}

/// 格式化字节数为人类可读单位
pub(in crate::views) fn format_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}


/// 规范化进程名用于 `system.getProcessIcons` 预取去重与负缓存（过滤通配符/正则与空串）
pub(in crate::views) fn normalize_process_icon_lookup_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if trimmed.is_empty() {
        return None;
    }
    // 含通配符或正则元字符的规则（如 `^(chrome|msedge)\.exe$` / `*game*`）不是具体进程名
    if trimmed
        .chars()
        .any(|c| matches!(c, '*' | '?' | '^' | '$' | '(' | ')' | '[' | ']' | '|' | '{' | '}'))
    {
        return None;
    }
    let base = trimmed.rsplit(['\\', '/']).next().unwrap_or(trimmed).trim();
    if base.is_empty() || base.len() > 128 {
        return None;
    }
    Some(base.to_ascii_lowercase())
}

/// 从混合 JSON 值（字符串数组或逗号/分号/换行分隔文本）中提取进程名列表
pub(in crate::views) fn collect_known_process_names_from_json_value(
    val: Option<&Value>,
    out: &mut Vec<String>,
) {
    match val {
        Some(Value::Array(arr)) => {
            for item in arr {
                if let Some(s) = item.as_str() {
                    for part in s.split([',', ';', '，', '；', '\n']) {
                        let t = part.trim();
                        if !t.is_empty() {
                            out.push(t.to_string());
                        }
                    }
                }
            }
        }
        Some(Value::String(s)) => {
            for part in s.split([',', ';', '，', '；', '\n']) {
                let t = part.trim();
                if !t.is_empty() {
                    out.push(t.to_string());
                }
            }
        }
        _ => {}
    }
}

/// 去重、应用负缓存/已缓存/在途过滤并按单批最多 64 项切分进程图标请求批次
pub(in crate::views) fn plan_process_icon_batches(
    raw_names: impl IntoIterator<Item = String>,
    queried: &HashSet<String>,
    inflight: &HashSet<String>,
    mut is_cached: impl FnMut(&str) -> bool,
) -> Vec<Vec<String>> {
    const MAX_BATCH: usize = 64;
    let mut seen: HashSet<String> = HashSet::new();
    let mut pending: Vec<String> = Vec::new();
    for raw in raw_names {
        let Some(norm) = normalize_process_icon_lookup_name(&raw) else {
            continue;
        };
        if !seen.insert(norm.clone()) {
            continue;
        }
        if queried.contains(&norm) || inflight.contains(&norm) || is_cached(&norm) {
            continue;
        }
        pending.push(norm);
    }
    pending.chunks(MAX_BATCH).map(|c| c.to_vec()).collect()
}

/// 解析 C++ stats.getHistory 返回的 JSON Object (`{ "YYYY-MM-DD": DailyStats }`) 为按日期升序数组
pub(in crate::views) fn parse_stats_history_value(v: &Value) -> Vec<Value> {
    if let Some(obj) = v.as_object() {
        let mut entries: Vec<(&String, &Value)> = obj.iter().collect();
        entries.sort_by(|(a, _), (b, _)| a.cmp(b));
        return entries
            .into_iter()
            .map(|(date_k, day_v)| {
                json!({
                    "date": date_k,
                    "totalKeys": day_v
                        .get("totalKeys")
                        .or_else(|| day_v.get("keyCount"))
                        .or_else(|| day_v.get("totalKeystrokes"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                    "leftClicks": day_v.get("leftClicks").and_then(Value::as_u64).unwrap_or(0),
                    "rightClicks": day_v.get("rightClicks").and_then(Value::as_u64).unwrap_or(0),
                    "mouseDistance": day_v.get("mouseDistance").and_then(Value::as_f64).unwrap_or(0.0),
                    "scrolls": day_v.get("scrolls").and_then(Value::as_u64).unwrap_or(0),
                    "keyMap": day_v
                        .get("keyMap")
                        .or_else(|| day_v.get("keyCounts"))
                        .cloned()
                        .unwrap_or_else(|| json!({})),
                })
            })
            .collect();
    }
    if let Some(arr) = v.as_array() {
        return arr.clone();
    }
    Vec::new()
}

impl SettingsAppView {
    pub(super) fn render_disabled_search_hits_card(
        &self,
        disabled_hit_pages: Vec<&'static PageDef>,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        elevated_card(pal)
            .overflow_hidden()
            .child(
                h_dir()
                    .px(px(16.0))
                    .py(px(10.0))
                    .gap(px(8.0))
                    .items_center()
                    .bg(pal.surface_elevated)
                    .child(lucide_svg("boxes", 14.0).text_color(pal.text_secondary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or(
                                "",
                                "以下匹配的效率模块当前已停用",
                                "Matching modules currently disabled",
                            )),
                    ),
            )
            .children(disabled_hit_pages.into_iter().map(|p| {
                let req = p.requires_plugin.unwrap_or(p.id).to_string();
                let pid = p.id.to_string();
                let p_title = i18n::t_or(p.label_key, p.fallback_zh, p.fallback_en);
                let p_sub = i18n::t_or(p.subtitle_key, p.sub_fallback_zh, p.sub_fallback_en);
                h_dir()
                    .px(px(16.0))
                    .py(px(11.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(1.5))
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(p_title),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(p_sub),
                            ),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("en-open-{}", p.id)),
                            i18n::t_or("", "启用并打开", "Enable & Open"),
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set_plugin_enabled(&req, true, cx);
                            this.navigate(&pid, None, cx);
                        })),
                    )
            }))
            .into_any_element()
    }

    pub(super) fn render_modified_empty_card(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        elevated_card(pal)
            .p(px(28.0))
            .items_center()
            .gap(px(10.0))
            .child(lucide_svg("check-circle-2", 22.0).text_color(pal.success))
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_center()
                    .text_size(fpx(crate::typography::TYPE_SUBHEAD))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(i18n::t_or(
                        "",
                        "当前页面所有设置均为默认值",
                        "All settings on this page are at their defaults",
                    )),
            )
            .child(
                std_button(
                    "exit-modified-only-empty",
                    i18n::t_or("", "查看全部设置", "Show All Settings"),
                    BTN_H_STANDARD,
                )
                .outline()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.modified_only = false;
                    this.sticky.clear();
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    pub(super) fn render_search_empty_card(&self, pal: GpuiPalette) -> AnyElement {
        elevated_card(pal)
            .p(px(28.0))
            .items_center()
            .gap(px(8.0))
            .child(lucide_svg("search", 22.0).text_color(pal.text_muted))
            .child(
                div()
                    .text_size(fpx(crate::typography::TYPE_SUBHEAD))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(i18n::t_or(
                        "",
                        "未找到匹配的设置项或功能模块",
                        "No matching settings or modules found",
                    )),
            )
            .child(
                div()
                    .text_size(fpx(crate::typography::TYPE_CAPTION))
                    .text_color(pal.text_muted)
                    .child(i18n::t_or(
                        "",
                        "可尝试搜索关键词、拼音首字母或英文名（如：截图 / 热键 / 托盘 / 水波纹）",
                        "Try searching by keywords or feature names (e.g. capture, hotkey, tray, ripple)",
                    )),
            )
            .into_any_element()
    }

    pub(super) fn render_expand_advanced_card(
        &self,
        settings_i18n: &SettingsI18n,
        has_page_tabs: bool,
        hidden_advanced_count: usize,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let preview_summary = build_hidden_advanced_preview_summary(
            &self.domains,
            settings_i18n,
            &self.active_page,
            if has_page_tabs { &self.active_sub_tab } else { "" },
            &self.search_query,
            self.modified_only,
            self.view_mode,
            self.sticky.ids(),
        );
        let hidden_cnt_s = hidden_advanced_count.to_string();
        let count_badge = fmt_bilingual(
            "{{count}} 项",
            "{{count}} items",
            &[("count", hidden_cnt_s.as_str())],
        );
        h_dir()
            .id("expand-advanced")
            .w_full()
            .h(px(38.0))
            .px(px(14.0))
            .rounded(px(R_CARD))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .gap(px(10.0))
            .items_center()
            .justify_between()
            .cursor_pointer()
            .hover(move |s| s.bg(pal.wash).border_color(pal.border_subtle))
            .on_click(cx.listener(|this, _, _, cx| {
                this.advanced_expanded = true;
                cx.notify();
            }))
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        lucide_svg("sliders-horizontal", 13.0)
                            .flex_shrink_0()
                            .text_color(pal.text_muted),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            // compat-nowrap-safe: 展开高级选项提示卡固定标签，右侧 preview_summary 设 flex_1().min_w_0().truncate()
                            .whitespace_nowrap()
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or("", "展开更多可调选项", "Show More Options")),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .bg(pal.control_track)
                            .text_size(fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            // compat-nowrap-safe: 紧凑数字计数徽章，右侧 preview_summary 设 flex_1().min_w_0().truncate()
                            .whitespace_nowrap()
                            .tabular_nums()
                            .text_color(pal.text_secondary)
                            .child(count_badge),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(fpx(crate::typography::TYPE_CAPTION))
                            .text_color(pal.text_muted)
                            .truncate()
                            .child(preview_summary),
                    ),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .gap(px(4.0))
                    .items_center()
                    .child(
                        div()
                            .text_size(fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .whitespace_nowrap()
                            .text_color(pal.text_secondary)
                            .child(i18n::t_or("", "展开", "Expand")),
                    )
                    .child(lucide_svg("chevron-down", 12.5).text_color(pal.text_muted)),
            )
            .into_any_element()
    }

    pub(super) fn render_toast_overlay(
        &self,
        msg: String,
        is_err: bool,
        rtl: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_dir()
            .absolute()
            .when(!rtl, |d| d.right(px(20.0)))
            .when(rtl, |d| d.left(px(20.0)))
            .bottom(px(16.0))
            .max_w(px(420.0))
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(R_CARD))
            .bg(pal.popover_bg)
            .border_1()
            .border_color(if is_err { pal.danger } else { pal.overlay_border })
            .shadow(floating_shadows(pal.dark))
            .occlude()
            .gap(px(9.0))
            .items_center()
            .child(
                lucide_svg(
                    if is_err { "circle-alert" } else { "square-check" },
                    15.0,
                )
                .text_color(if is_err { pal.danger } else { pal.accent_text }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .whitespace_normal()
                    .text_start_dir()
                    .text_size(fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_primary)
                    .child(msg),
            )
            .child(
                icon_button(
                    "dismiss-toast",
                    "x",
                    i18n::t_or("common.close", "关闭提示", "Dismiss"),
                    24.0,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toast_text = None;
                    cx.notify();
                })),
            )
            .into_any_element()
    }

    pub(super) fn render_desktop_status_bar_row(
        &self,
        pal: GpuiPalette,
        status_left_text: String,
        status_mat_text: String,
        status_mem_text: String,
        is_narrow: bool,
    ) -> AnyElement {
        desktop_status_bar(pal)
            .child(
                h_dir()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div()
                            .whitespace_nowrap()
                            .text_color(pal.text_muted)
                            .child(status_left_text),
                    ),
            )
            .child(
                h_dir()
                    .gap(px(8.0))
                    .items_center()
                    .child(div().whitespace_nowrap().child(status_mat_text))
                    .child(div().w(px(1.0)).h(px(10.0)).bg(pal.divider))
                    .child(div().whitespace_nowrap().tabular_nums().child(status_mem_text))
                    .when(!is_narrow, |r| {
                        r.child(div().w(px(1.0)).h(px(10.0)).bg(pal.divider))
                            .child(
                                h_dir()
                                    .gap(px(5.0))
                                    .items_center()
                                    .child(kbd_combo_compact("Ctrl+B", pal))
                                    .child(
                                        div()
                                            .whitespace_nowrap()
                                            .child(i18n::t_or("", "侧栏", "Sidebar")),
                                    ),
                            )
                    }),
            )
            .into_any_element()
    }

    pub(super) fn render_page_header_row(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        searching: bool,
        has_tabs: bool,
        page_title_header: String,
        page_subtitle_header: SharedString,
        show_modified_filter_btn: bool,
        modified_filter_label: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_dir()
            .w_full()
            .max_w(px(SETTINGS_CANVAS_MAX_W))
            .mx_auto()
            .px(px(if is_narrow { 20.0 } else { 28.0 }))
            .pt(px(20.0))
            .pb(px(if !searching && has_tabs { 12.0 } else { 8.0 }))
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .flex_wrap()
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .items_start_dir()
                    .gap(px(2.5))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(fpx(crate::typography::TYPE_DISPLAY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(page_title_header),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(fpx(crate::typography::TYPE_BODY))
                            .text_color(pal.text_muted)
                            .child(page_subtitle_header),
                    ),
            )
            .when(show_modified_filter_btn, |row| {
                let mod_only = self.modified_only;
                row.child(
                    h_dir()
                        .id("toggle-modified-only")
                        .h(px(28.0))
                        .px(px(10.0))
                        .flex_shrink_0()
                        .rounded(px(R_CONTROL))
                        .gap(px(5.5))
                        .items_center()
                        .cursor_pointer()
                        .bg(if mod_only { pal.accent_soft } else { pal.surface_bg })
                        .border_1()
                        .border_color(if mod_only {
                            pal.accent_border
                        } else {
                            pal.border_subtle
                        })
                        .hover(move |s| s.bg(if mod_only { pal.accent_soft } else { pal.wash }))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.modified_only = !this.modified_only;
                            this.sticky.clear();
                            cx.notify();
                        }))
                        .child(
                            lucide_svg("list-filter", 13.0).text_color(if mod_only {
                                pal.accent_text
                            } else {
                                pal.text_secondary
                            }),
                        )
                        .child(
                            div()
                                .text_size(fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(if mod_only {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .whitespace_nowrap()
                                .text_color(if mod_only {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                })
                                .child(modified_filter_label),
                        ),
                )
            })
            .into_any_element()
    }

    pub(super) fn render_sub_tabs_bar(
        &self,
        pal: GpuiPalette,
        is_narrow: bool,
        page_tabs: &[&'static PageTabDef],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        v_flex()
            .w_full()
            .max_w(px(SETTINGS_CANVAS_MAX_W))
            .mx_auto()
            .px(px(if is_narrow { 20.0 } else { 28.0 }))
            .pb(px(4.0))
            .gap(px(10.0))
            .child(
                h_dir().w_full().items_center().child(
                    segmented_track(pal)
                        .flex_wrap()
                        .children(page_tabs.iter().map(|tab| {
                            let active = self.active_sub_tab == tab.id;
                            let next_t = tab.id.to_string();
                            let tab_label = i18n::t_or_str("", tab.label_zh, tab.label_en);
                            segmented_icon_item(
                                SharedString::from(format!("subtab-{}", tab.id)),
                                tab_icon_name(tab.icon_id),
                                tab_label,
                                active,
                                TAB_H_STANDARD,
                                pal,
                            )
                            .px(px(14.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.cancel_hotkey_recording(cx);
                                this.close_choice_dropdown(cx);
                                this.active_sub_tab = next_t.clone();
                                this.modified_only = false;
                                this.sticky.clear();
                                this.main_scroll_handle
                                    .set_offset(point(px(0.0), px(0.0)));
                                this.page_anim_seq = this.page_anim_seq.wrapping_add(1);
                                cx.notify();
                            }))
                        })),
                ),
            )
            .child(flat_divider(pal))
            .into_any_element()
    }
}

