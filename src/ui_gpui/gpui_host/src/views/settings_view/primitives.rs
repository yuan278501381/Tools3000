// ── settings_view/primitives.rs — 设置中心局部微晶原语、颜色面板与异步唤醒标记 ──

#![allow(unused_imports)]
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::{ScrollableElement as _, Scrollbar, ScrollbarPlacement};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Sizable as _, Size, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, point, px, AnyElement, AppContext as _, Bounds, ClipboardItem,
    Context, Div, ElementId, Entity, FocusHandle, Focusable as _, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, PathBuilder, Pixels,
    Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    action_label_en, build_domain_update_rpc_with_context, default_active_plugins, default_sub_tab,
    default_value, evaluate_dependency, evaluate_dependency_hints, find_page_by_id,
    float_stepper_from_hundredths, float_stepper_to_hundredths, is_modified,
    is_page_visible_in_sidebar_for_mode, is_setting_locked, normalize_plugin_id,
    normalize_setting_value, plugin_id_for_master_toggle, query_settings, resolve_domain_value,
    resolve_hotkey_display_name_i18n, write_dotted_value, ControlKind, DependencyEval,
    PageCategory, QueryFilter, SettingDef, SettingsViewMode, PAGES, PAGE_TABS,
};
use tools3000_todo_engine::{
    detect_microsoft_todo_local_dbs, import_from_file, import_from_microsoft_todo_sqlite,
    today_iso_date, DetectedMicrosoftTodoDb, TodoStore,
};

use crate::assets_icons::{lucide_svg, nav_icon_name};
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{
    apply_gpui_theme, current_surface_material, detect_system_dark_mode, normalize_accent_id,
    set_current_surface_material, sync_theme_font_for_current_locale, GpuiPalette, SurfaceMaterial,
};
use crate::typography::{fpx, scale_dim, spx};
use crate::ui_primitives::{
    animated_page_enter, cache_process_icon_uri, clear_app_icon_cache, clear_search_capsule,
    desktop_status_bar, elevated_card, flat_divider, floating_shadows, get_cached_process_icon,
    hotkey_empty_prompt, hotkey_recorder_slot, hotkey_recording_prompt, kbd_combo,
    kbd_combo_compact, mono_nav_icon, paper_surface, pill_shadows, segmented_track, t3k_btn_icon,
    t3k_button, t3k_icon_button, t3k_input, t3k_input_bare, titlebar_safe_content_row, T3kButton,
    TypographyExt as _, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CONTROL, TAB_H_STANDARD,
    TITLEBAR_H,
};
use crate::window_shell::{current_working_set_mb, GpuiHostDiagnostics};
use super::{pages_system, settings_modals};

pub(super) fn paper_ambient_sheen(pal: GpuiPalette) -> AnyElement {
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

/// 通用取色器预设调色板（含跟随系统/主题的 "auto"）
pub(in crate::views) const COLOR_PICKER_SWATCHES: &[(&str, &str, u32)] = &[
    ("auto", "跟随主题", 0x2563EB),
    ("#3B82F6", "深海蓝", 0x3B82F6),
    ("#06B6D4", "冰川青", 0x06B6D4),
    ("#8B5CF6", "极光紫", 0x8B5CF6),
    ("#10B981", "翡翠绿", 0x10B981),
    ("#F59E0B", "琥珀橙", 0xF59E0B),
    ("#F43F5E", "绯红玫", 0xF43F5E),
    ("#FFFFFF", "纯雪白", 0xFFFFFF),
    ("#111827", "曜石黑", 0x111827),
];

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

#[derive(Debug, Clone)]
pub struct SnapZoneRect {
    pub(super) index: usize,
    pub(super) x_pct: f32,
    pub(super) y_pct: f32,
    pub(super) w_pct: f32,
    pub(super) h_pct: f32,
}

#[derive(Debug, Clone)]
pub(in crate::views) struct SnapLayoutModel {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) zones: Vec<SnapZoneRect>,
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::views) enum ActiveModal {
    Onboarding {
        step: u8,
    },
    Feedback,
    WhatsNew,
    Confirm {
        title: String,
        message: String,
        confirm_label: String,
        danger: bool,
        rpc_method: String,
        payload: Value,
        success_msg: String,
        refresh_page: String,
    },
    WindowPicker {
        /// 写入目标标签："global_excl" | "hotkey_excl:<name>" | "gesture_scope" | "rm_profile" | "rm_excl" | "wm_snap_excl" | "wm_altdrag_excl"
        target_tag: String,
        title: String,
    },
    HotkeyExclusion {
        hotkey_name: String,
    },
    DataDirMigration(settings_modals::DataDirMigrationModalState),
    AutoThemeRegistryConfirm(pages_system::auto_theme::AutoThemeRegistryConfirmModalState),
    WorkflowApproval(String),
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
    if let Some(arr) = lay.get("zones").and_then(Value::as_array)
        && !arr.is_empty() {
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
) -> gpui_kit::component::button::Button {
    let raw_tip: SharedString = tip.into();
    let localized_tip = i18n::tr_zh(raw_tip.as_ref());
    t3k_icon_button(id, lucide_name, localized_tip, size_px)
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
        .max_w_full()
        .px(spx(11.0))
        .flex_shrink_0()
        .rounded(spx(5.0))
        .gap(spx(6.0))
        .items_center()
        .justify_center()
        .cursor_pointer()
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

    el.child(lucide_svg(icon_name, scale_dim(13.5)).flex_shrink_0().text_color(fg))
        .child(div().min_w_0().truncate().child(label.into()))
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
/// 全站设置页唯一内容区最大宽度（单一事实源 SSOT）：
/// 1280px 笔记本 / 竖屏 / 1080p@125%-150% 自动 100% 铺满；
/// 2K / 4K / 21:9 / 32:9 带鱼屏下全站 24 页页头、二级 Tab、工作台与表单卡片 100% 同一垂直边线对称居中，0px 跳动。
pub const SETTINGS_CANVAS_MAX_W: f32 = 1400.0;

pub(in crate::views) fn inline_hotkey_blocks_hard_reserved(target: &str) -> bool {
    target.starts_with("wm-hk:")
        || target.starts_with("workflow:")
        || target == "setting:rem-shortcut"
}

#[cfg(test)]
pub fn format_recorded_hotkey(ev: &KeyDownEvent) -> Option<String> {
    super::settings_hotkey::format_recorded_hotkey_ex(ev, false)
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

/// 子页面/弹窗按需懒创建的输入控件槽位（彻底消除打开设置窗瞬间急切创建 32 个未访问页面 InputState）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::views) enum LazyInputSlot {
    BackupFolder,
    BackupWebdavUrl,
    BackupWebdavUser,
    BackupWebdavPass,
    BackupS3Endpoint,
    BackupS3Region,
    BackupS3Bucket,
    BackupS3Prefix,
    BackupS3Ak,
    BackupS3Sk,
    BackupPassphrase,
    BackupRestorePass,
    GlobalExcl,
    TodoQuickAdd,
    WfName,
    WfDesc,
    WfSampleText,
    PinGroupName,
    HistorySearch,
    HotcornerKeystroke,
    TeSearch,
    TeTrigger,
    TeLabel,
    WorkspaceName,
    RmFromKey,
    RmToVal,
    RmExcl,
    SearchExcl,
    DlgFavPath,
    DlgBlacklist,
    RemoteProc,
    FeedbackTitle,
    FeedbackContact,
}

impl LazyInputSlot {
    pub(super) const fn spec(self) -> (&'static str, bool) {
        match self {
            Self::BackupFolder => ("选择本地同步盘目录（如 OneDrive / Dropbox 文件夹）", false),
            Self::BackupWebdavUrl => ("WebDAV 地址（如 https://dav.example.com/Tools3000）", false),
            Self::BackupWebdavUser => ("WebDAV 用户名 / 邮箱", false),
            Self::BackupWebdavPass => ("应用专用凭证（本地加密存储）", true),
            Self::BackupS3Endpoint => ("对象存储 Endpoint（如 https://<id>.r2.cloudflarestorage.com）", false),
            Self::BackupS3Region => ("区域 Region（如 auto / us-east-1）", false),
            Self::BackupS3Bucket => ("存储桶 Bucket 名称", false),
            Self::BackupS3Prefix => ("对象前缀 Prefix（默认 tools3000-backups/）", false),
            Self::BackupS3Ak => ("Access Key ID", false),
            Self::BackupS3Sk => ("Secret Access Key", true),
            Self::BackupPassphrase => ("AES-256-GCM 端到端加密口令", true),
            Self::BackupRestorePass => ("输入该备份包的 AES-256 解密口令", true),
            Self::GlobalExcl => ("输入进程名（如 valorant.exe）按回车或点击添加", false),
            Self::TodoQuickAdd => ("快速添加一条待办至「我的一天」，支持 #标签，回车即存...", false),
            Self::WfName => ("动作流名称（如：净化文本并翻译）", false),
            Self::WfDesc => ("简要描述用途（可选）", false),
            Self::WfSampleText => ("输入或粘贴测试文本，实时查看动作流处理结果...", false),
            Self::PinGroupName => ("输入贴图分组新名称...", false),
            Self::HistorySearch => ("按文件名、应用、窗口标题或日期筛选...", false),
            Self::HotcornerKeystroke => ("自定义快捷键（如 Win+Tab / Ctrl+Shift+S）", false),
            Self::TeSearch => ("搜索触发词、展开正文或标签...", false),
            Self::TeTrigger => ("触发缩写（如 ;sig 或 ;mail）", false),
            Self::TeLabel => ("短语备注标签（可选）", false),
            Self::WorkspaceName => ("输入新工作区名称（如：全栈开发 / 日常办公）...", false),
            Self::RmFromKey => ("源触发键（如 H / CapsLock+J）", false),
            Self::RmToVal => ("目标输出（如 Left / Ctrl+C / 程序路径）", false),
            Self::RmExcl => ("排除进程名（如 cs2.exe）", false),
            Self::SearchExcl => ("输入要排除索引的目录完整路径...", false),
            Self::DlgFavPath => ("输入收藏文件夹完整路径（如 D:\\Projects）", false),
            Self::DlgBlacklist => ("输入要排除对话框助手的进程名（如 notepad.exe）", false),
            Self::RemoteProc => ("添加远控软件进程名（如 todesk.exe / rustdesk.exe）", false),
            Self::FeedbackTitle => ("一句话概括您遇到的问题或体验建议...", false),
            Self::FeedbackContact => ("可选联系方式或 GitHub 用户名（便于跟进回复）", false),
        }
    }

    pub(in crate::views) fn localized_placeholder(self) -> SharedString {
        let (zh, _) = self.spec();
        let en = match self {
            Self::BackupFolder => "Select local sync folder (e.g. OneDrive / Dropbox)",
            Self::BackupWebdavUrl => "WebDAV URL (e.g. https://dav.example.com/Tools3000)",
            Self::BackupWebdavUser => "WebDAV username / email",
            Self::BackupWebdavPass => "App-specific password (encrypted locally)",
            Self::BackupS3Endpoint => "S3 Endpoint (e.g. https://<id>.r2.cloudflarestorage.com)",
            Self::BackupS3Region => "Region (e.g. auto / us-east-1)",
            Self::BackupS3Bucket => "Bucket name",
            Self::BackupS3Prefix => "Object prefix (default: tools3000-backups/)",
            Self::BackupS3Ak => "Access Key ID",
            Self::BackupS3Sk => "Secret Access Key",
            Self::BackupPassphrase => "AES-256-GCM end-to-end encryption passphrase",
            Self::BackupRestorePass => "Enter AES-256 passphrase for this backup package",
            Self::GlobalExcl => "Enter process name (e.g. valorant.exe) and press Enter",
            Self::TodoQuickAdd => "Quick add task to My Day, supports #tags, press Enter...",
            Self::WfName => "Workflow name (e.g. Clean text & translate)",
            Self::WfDesc => "Short description (optional)",
            Self::WfSampleText => "Enter or paste sample text to preview workflow output...",
            Self::PinGroupName => "Enter new pin group name...",
            Self::HistorySearch => "Filter by filename, app, window title, or date...",
            Self::HotcornerKeystroke => "Custom shortcut (e.g. Win+Tab / Ctrl+Shift+S)",
            Self::TeSearch => "Search triggers, expanded text, or tags...",
            Self::TeTrigger => "Trigger abbreviation (e.g. ;sig or ;mail)",
            Self::TeLabel => "Snippet label / note (optional)",
            Self::WorkspaceName => "Enter new workspace name (e.g. Full-Stack Dev)...",
            Self::RmFromKey => "Source key (e.g. H / CapsLock+J)",
            Self::RmToVal => "Target output (e.g. Left / Ctrl+C / app path)",
            Self::RmExcl => "Excluded process name (e.g. cs2.exe)",
            Self::SearchExcl => "Enter full folder path to exclude from indexing...",
            Self::DlgFavPath => "Enter full favorite folder path (e.g. D:\\Projects)",
            Self::DlgBlacklist => "Enter process name to exclude (e.g. notepad.exe)",
            Self::RemoteProc => "Add remote client process (e.g. todesk.exe / rustdesk.exe)",
            Self::FeedbackTitle => "Summarize the issue or suggestion in one sentence...",
            Self::FeedbackContact => "Optional email or GitHub username for follow-up",
        };
        let key = match self {
            Self::WfSampleText => "workflows.sandbox_sample_placeholder",
            _ => "",
        };
        i18n::t_or(key, zh, en)
    }

    pub(super) const fn backup_field_key(self) -> Option<&'static str> {
        match self {
            Self::BackupFolder => Some("folderPath"),
            Self::BackupWebdavUrl => Some("webdavUrl"),
            Self::BackupWebdavUser => Some("webdavUsername"),
            Self::BackupS3Endpoint => Some("s3Endpoint"),
            Self::BackupS3Region => Some("s3Region"),
            Self::BackupS3Bucket => Some("s3Bucket"),
            Self::BackupS3Prefix => Some("s3Prefix"),
            Self::BackupS3Ak => Some("s3AccessKeyId"),
            _ => None,
        }
    }
}

/// 零轮询事件驱动异步脏标记（写入队列后立即经 mpsc 通道 <0.1ms 唤醒主线程消费，
/// 空闲时彻底阻塞挂起零 CPU 占用；窗口销毁后 Sender 释放自动优雅退出后台协程）。
#[derive(Clone)]
pub struct AsyncWakeFlag {
    dirty: Arc<AtomicBool>,
    tx: std::sync::mpsc::Sender<()>,
}

impl AsyncWakeFlag {
    pub(super) fn new() -> (Self, std::sync::mpsc::Receiver<()>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (
            Self {
                dirty: Arc::new(AtomicBool::new(false)),
                tx,
            },
            rx,
        )
    }

    pub(in crate::views) fn store(&self, val: bool, order: Ordering) {
        self.dirty.store(val, order);
        if val {
            let _ = self.tx.send(());
        }
    }

    pub(super) fn dirty_flag(&self) -> Arc<AtomicBool> {
        self.dirty.clone()
    }
}

/// 统一标准化企业策略 JSON Pointer（支持 `a.b.c` 或 `/a/b/c/` -> `/a/b/c`）
pub(in crate::views) fn normalize_policy_pointer(raw: &str) -> String {
    let replaced = raw.trim().replace('.', "/");
    let stripped = replaced.trim_matches('/');
    if stripped.is_empty() {
        String::new()
    } else {
        format!("/{stripped}")
    }
}

/// 判断给定策略锁 JSON 存储与规范化指针（含祖先路径前缀锁）是否命中
pub(in crate::views) fn value_locks_policy_pointer(store: &Value, norm_ptr: &str) -> bool {
    if norm_ptr.is_empty() {
        return false;
    }
    let matches_entry = |entry: &str| -> bool {
        let lock_ptr = normalize_policy_pointer(entry);
        !lock_ptr.is_empty()
            && (norm_ptr == lock_ptr
                || norm_ptr
                    .strip_prefix(&lock_ptr)
                    .is_some_and(|rest| rest.starts_with('/')))
    };
    if let Some(arr) = store.as_array() {
        return arr.iter().filter_map(Value::as_str).any(matches_entry);
    }
    if let Some(obj) = store.as_object() {
        if let Some(arr) = obj
            .get("lockedPointers")
            .or_else(|| obj.get("pointers"))
            .and_then(Value::as_array)
            && arr.iter().filter_map(Value::as_str).any(matches_entry) {
                return true;
            }
        if let Some(map_obj) = obj.get("pointers").and_then(Value::as_object) {
            for (k, v) in map_obj {
                if v.as_bool().unwrap_or(false) && matches_entry(k) {
                    return true;
                }
            }
        }
        for (k, v) in obj {
            if v.as_bool().unwrap_or(false) && matches_entry(k) {
                return true;
            }
        }
    }
    false
}

/// 全站统一「企业策略强制锁定」只读锁徽标（供 Schema 通用行与 R3.1 独立开关共用）
pub(in crate::views) fn render_policy_lock_badge(pal: GpuiPalette) -> AnyElement {
    h_dir()
        .px(px(8.0))
        .py(px(1.5))
        .gap(px(4.0))
        .flex_shrink_0()
        .items_center()
        .rounded(px(999.0))
        .bg(pal.control_track)
        .border_1()
        .border_color(pal.warning)
        .child(lucide_svg("lock", 11.5).text_color(pal.warning))
        .child(
            div()
                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .whitespace_nowrap()
                .text_color(pal.warning)
                .child(i18n::t_or(
                    "",
                    "企业策略强制锁定",
                    "Locked by Enterprise Policy",
                )),
        )
        .into_any_element()
}

