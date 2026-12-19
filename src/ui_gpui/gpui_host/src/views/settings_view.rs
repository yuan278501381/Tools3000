// ─────────────────────────────────────────────────────────────────────────────
// settings_view.rs — Tools3000 GPUI 0.3.0 全量 24 页设置中心主壳体、通用控件引擎与模态窗
//
// 架构分层（高内聚、低耦合、SSOT 单一事实源）：
//   - settings_view.rs         : 主壳体、顶栏、可折叠响应式左侧栏、全局搜索、10 类通用控件引擎
//                                (`render_setting_row`)、异步 IPC 读写/回滚队列、3 个全局模态窗；
//   - settings_pages_system.rs : 系统与洞察专属工作台 (general/plugins/hotkeys/workflows/stats/performance/about)；
//   - settings_pages_tools.rs  : 17 项效率工具专属工作台 (todo/capture/history/ocr/clipboard/gesture/
//                                hotcorner/text_expander/window_manager/keyboard_remapper/search/
//                                dialog_enhancer/file_locksmith/picasa_viewer/keycast/spotlight/remote_boost)。
//
// 视觉与体验铁律（Arke × Argus 静谧精密桌面美学）：
//   1. 纯中性外框 (#F3F3F3 / #101012) + 嵌入式 r_8 纸张 (#FBFBFB / #18191B) + 1px 扁平卡片，零厚重阴影；
//   2. 100% 官方 Lucide 矢量图标，0 原生 Unicode Emoji，强调色面积严格克制 (<5%)，全分段器采用中性灰白槽；
//   3. 100% 真实 C++ IPC 读写闭环，0 假只读、0 Choice 选项截断、0 裸英文错误码泄漏。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::{ScrollableElement as _, Scrollbar, ScrollbarPlacement};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Sizable as _, Size, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, hsla, point, px, AnyElement, AppContext as _, Bounds, ClipboardItem,
    Context, Div, ElementId, Entity, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, PathBuilder, Pixels, Render, ScrollHandle,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    action_label_en, build_domain_update_rpc_with_context, count_modified_settings_for_page,
    default_active_plugins, default_sub_tab, default_value, evaluate_dependency,
    evaluate_dependency_hints, find_page_by_id, float_stepper_from_hundredths,
    float_stepper_to_hundredths, hotkey_supports_app_exclusion, is_modified,
    is_page_visible_in_sidebar, is_setting_locked, normalize_plugin_id, normalize_setting_value,
    plugin_id_for_master_toggle, query_settings, resolve_domain_value,
    resolve_hotkey_display_name_i18n, write_dotted_value, ControlKind, DependencyEval,
    PageCategory, QueryFilter, SettingDef, SettingsViewMode, PAGES, PAGE_TABS,
};
use tools3000_todo_engine::{
    detect_microsoft_todo_local_dbs, import_from_file, import_from_microsoft_todo_sqlite,
    today_iso_date, DetectedMicrosoftTodoDb, QuickAddParams, TodoStore, LIST_MY_DAY,
};

use crate::assets_icons::{lucide_svg, nav_icon_name};
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::typography::{fpx, scale_dim, spx};
use crate::theme_bridge::{
    apply_gpui_theme, current_surface_material, detect_system_dark_mode, normalize_accent_id,
    set_current_surface_material, sync_theme_font_for_current_locale, GpuiPalette, SurfaceMaterial,
};
use crate::ui_primitives::{
    animated_page_enter, cache_process_icon_uri, clear_app_icon_cache, clear_search_capsule,
    desktop_status_bar, elevated_card, flat_divider, floating_shadows, get_cached_process_icon,
    hotkey_empty_prompt, hotkey_exclusion_trigger, hotkey_recorder_slot, hotkey_recording_prompt,
    kbd_combo,
    kbd_combo_compact, mono_nav_icon, paper_surface, pill_shadows, section_heading, segmented_item,
    segmented_track, status_pill, t3k_btn_icon, t3k_button, truncated_text_with_tooltip, T3kButton,
    TypographyExt as _, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL, TAB_H_STANDARD,
    TITLEBAR_H,
};
use crate::window_shell::{current_working_set_mb, GpuiHostDiagnostics};

#[path = "settings_modals/mod.rs"]
pub(super) mod settings_modals;
#[path = "settings_topbar.rs"]
mod settings_topbar;
#[path = "gesture_studio.rs"]
pub(super) mod gesture_studio;
#[path = "settings_system/mod.rs"]
mod pages_system;
#[path = "stats_studio.rs"]
mod stats_studio;
#[path = "settings_media/mod.rs"]
mod pages_media;
#[path = "settings_control/mod.rs"]
mod pages_control;
#[path = "settings_pages_wm_tabs.rs"]
mod pages_wm_tabs;

use self::settings_topbar::{localized_material_label, TopBarPopover};

/// 对标 WebView2 `--surface-sheen`：在设置主内容纸张左上角渲染极轻柔主题色径向微光（零位图开销）
fn paper_ambient_sheen(pal: GpuiPalette) -> AnyElement {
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
pub(super) const COLOR_PICKER_SWATCHES: &[(&str, &str, u32)] = &[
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
pub(super) fn localized_color_swatch_name(hex_val: &str, name_zh: &str) -> SharedString {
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
pub(super) fn fmt_bilingual(zh_tmpl: &str, en_tmpl: &str, args: &[(&str, &str)]) -> String {
    let tmpl = i18n::t_or_str("", zh_tmpl, en_tmpl);
    tools3000_settings_model::i18n::format_interpolated(&tmpl, args, is_rtl())
}

#[derive(Debug, Clone)]
pub(super) struct SnapZoneRect {
    pub(super) index: usize,
    pub(super) x_pct: f32,
    pub(super) y_pct: f32,
    pub(super) w_pct: f32,
    pub(super) h_pct: f32,
}

#[derive(Debug, Clone)]
pub(super) struct SnapLayoutModel {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) zones: Vec<SnapZoneRect>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ActiveModal {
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
pub(super) fn resolve_snap_layout_zones(lay: &Value) -> Vec<SnapZoneRect> {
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

pub(super) fn default_demo_snap_layouts() -> Vec<SnapLayoutModel> {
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
pub(super) fn tab_icon_name(icon_id: &str) -> &'static str {
    match icon_id {
        "camera" => "camera",
        "pin" => "pin",
        "video" => "video",
        "sparkles" => "sparkles",
        "file-text" | "book-open" => "file-text",
        "globe" => "globe",
        "download" => "download",
        "mouse" => "mouse",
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
pub(super) fn std_button(
    id: impl Into<SharedString>,
    label: impl Into<SharedString>,
    height: f32,
) -> T3kButton {
    t3k_button(id, label, height)
}

/// 统一构造中性幽灵图标按钮（带 tooltip，r_6 圆角，自动经多语言管线翻译中文 tooltip）
pub(super) fn icon_button(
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
pub(super) fn selectable_chip(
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
pub(super) fn segmented_icon_item(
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
pub(super) fn flat_trash_button(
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

/// 识别单独按下的修饰键标准名（用于 Double+Ctrl / Double+Alt / Double+Shift 双击修饰键录制）
pub fn detect_solo_modifier(ev: &KeyDownEvent) -> Option<&'static str> {
    let lower = ev.keystroke.key.trim().to_ascii_lowercase();
    let m = ev.keystroke.modifiers;
    match lower.as_str() {
        "control" | "ctrl" if !m.alt && !m.shift && !m.platform => Some("Ctrl"),
        "alt" if !m.control && !m.shift && !m.platform => Some("Alt"),
        "shift" if !m.control && !m.alt && !m.platform => Some("Shift"),
        _ => None,
    }
}

/// 将 GPUI KeyDownEvent 规范化为 C++ HotkeyDef 可解析的标准快捷键串（如 "Ctrl+Shift+A" / "F1"）
/// `allow_single_key = true` 时放行无修饰单键（用于截图内 5 键、触发角单 Win、手势/改键触发键）。
pub fn format_recorded_hotkey_ex(ev: &KeyDownEvent, allow_single_key: bool) -> Option<String> {
    let raw_key = ev.keystroke.key.trim();
    if raw_key.is_empty() {
        return None;
    }
    let lower = raw_key.to_ascii_lowercase();
    // 单独按下修饰键不直接结束组合键录制（双击修饰键由上层状态机处理）
    if matches!(
        lower.as_str(),
        "control" | "ctrl" | "alt" | "shift" | "super" | "meta" | "win" | "platform" | "capslock"
    ) {
        if allow_single_key && matches!(lower.as_str(), "super" | "meta" | "win" | "platform") {
            return Some("Win".to_string());
        }
        return None;
    }
    let key_token = match lower.as_str() {
        "space" | " " => "Space".to_string(),
        "enter" | "return" => "Enter".to_string(),
        "tab" => "Tab".to_string(),
        "backspace" => "Backspace".to_string(),
        "delete" => "Delete".to_string(),
        "insert" => "Insert".to_string(),
        "home" => "Home".to_string(),
        "end" => "End".to_string(),
        "pageup" => "PageUp".to_string(),
        "pagedown" => "PageDown".to_string(),
        "up" => "Up".to_string(),
        "down" => "Down".to_string(),
        "left" => "Left".to_string(),
        "right" => "Right".to_string(),
        "`" | "backquote" => "`".to_string(),
        "printscreen" | "prtsc" | "snapshot" => "PrintScreen".to_string(),
        "pause" => "Pause".to_string(),
        "scrolllock" => "ScrollLock".to_string(),
        "numpadadd" | "num+" => "Num+".to_string(),
        "numpadsubtract" | "num-" => "Num-".to_string(),
        "numpadmultiply" | "num*" => "Num*".to_string(),
        "numpaddivide" | "num/" => "Num/".to_string(),
        "numpaddecimal" | "num." => "Num.".to_string(),
        other if other.starts_with("numpad") && other.len() == 7 && other.as_bytes()[6].is_ascii_digit() => {
            format!("Num{}", other.as_bytes()[6] as char)
        }
        "volumemute" | "audiovolumemute" => "VolumeMute".to_string(),
        "volumedown" | "audiovolumedown" => "VolumeDown".to_string(),
        "volumeup" | "audiovolumeup" => "VolumeUp".to_string(),
        "medianext" | "mediatracknext" => "MediaNext".to_string(),
        "mediaprev" | "mediatrackprevious" => "MediaPrev".to_string(),
        "mediastop" => "MediaStop".to_string(),
        "mediaplaypause" => "MediaPlayPause".to_string(),
        other if other.starts_with('f') && other.len() <= 3 && other[1..].chars().all(|c| c.is_ascii_digit()) => {
            other.to_ascii_uppercase()
        }
        other if other.len() == 1 => other.to_ascii_uppercase(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
                None => return None,
            }
        }
    };

    let m = ev.keystroke.modifiers;
    let is_safe_solo = pages_media::capture_toolbar::is_safe_solo_global_key_token(&key_token);
    // 非单键模式（全局热键）：与 C++ HotkeyDef::isSafe() 1:1 对齐，放行 Ctrl/Alt/Win 组合与安全独立功能键
    if !allow_single_key && !m.control && !m.alt && !m.platform && !is_safe_solo {
        return None;
    }

    let mut parts: Vec<&str> = Vec::new();
    if m.control {
        parts.push("Ctrl");
    }
    if m.alt {
        parts.push("Alt");
    }
    if m.shift {
        parts.push("Shift");
    }
    if m.platform {
        parts.push("Win");
    }
    parts.push(&key_token);
    Some(parts.join("+"))
}

/// 全局热键安全分级（1:1 对齐 C++ 后端安全策略）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeySafetyTier {
    /// 常规安全组合键，可直接绑定
    Safe,
    /// 高频系统/编辑器通用单 Ctrl 组合键（如 Ctrl+C / Ctrl+F / Ctrl+Tab），需弹窗二次确认
    DangerousCommon,
    /// 系统核心保留键（Win+L / Ctrl+Alt+Delete / Alt+Tab / Ctrl+Shift+Esc / Alt+F4），绝对禁止绑定
    HardBlocked,
}

/// 判定给定全局快捷键组合的安全分级（与 C++ 后端 1:1 对齐）
pub fn classify_global_hotkey_safety(combo: &str) -> HotkeySafetyTier {
    let trimmed = combo.trim();
    if trimmed.is_empty() {
        return HotkeySafetyTier::Safe;
    }
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut win = false;
    let mut is_double = false;
    let mut main_key = String::new();

    for raw_tok in trimmed.split('+') {
        let tok = raw_tok.trim();
        if tok.is_empty() {
            continue;
        }
        match tok.to_ascii_lowercase().as_str() {
            "double" => is_double = true,
            "ctrl" | "control" => ctrl = true,
            "alt" | "menu" => alt = true,
            "shift" => shift = true,
            "win" | "super" | "meta" | "platform" => win = true,
            "del" | "delete" => main_key = "DELETE".to_string(),
            "esc" | "escape" => main_key = "ESC".to_string(),
            "ret" | "return" | "enter" => main_key = "ENTER".to_string(),
            "back" | "backspace" => main_key = "BACKSPACE".to_string(),
            "tab" => main_key = "TAB".to_string(),
            other => main_key = other.to_ascii_uppercase(),
        }
    }

    if is_double || main_key.is_empty() {
        return HotkeySafetyTier::Safe;
    }

    // 1. 绝对禁止的系统核心保留组合键（1:1 对齐 C++ HotkeyPolicy::classifyHotkeySafety）
    let is_win_l = win && !ctrl && !alt && !shift && main_key == "L";
    let is_ctrl_alt_del = ctrl && alt && !win && main_key == "DELETE";
    let is_alt_tab = alt && !ctrl && !shift && !win && main_key == "TAB";
    let is_ctrl_shift_esc = ctrl && shift && !alt && !win && main_key == "ESC";
    let is_alt_f4 = alt && !ctrl && !shift && !win && main_key == "F4";
    if is_win_l || is_ctrl_alt_del || is_alt_tab || is_ctrl_shift_esc || is_alt_f4 {
        return HotkeySafetyTier::HardBlocked;
    }

    // 2. 单 Ctrl + 高频编辑键（设为全局热键将全局劫持复制/粘贴/查找/保存/撤销等基础操作）
    if ctrl && !alt && !shift && !win {
        let dangerous_key = matches!(
            main_key.as_str(),
            "A" | "C" | "F" | "N" | "P" | "R" | "S" | "T" | "V" | "W" | "X" | "Y" | "Z"
                | "TAB" | "ENTER" | "BACKSPACE"
        );
        if dangerous_key {
            return HotkeySafetyTier::DangerousCommon;
        }
    }

    // 3. 无修饰或仅 Shift 修饰的字母/数字/空格（与 C++ classifyHotkeySafety 镜像一致）
    if !ctrl && !alt && !win {
        let is_plain_typing_key = main_key == "SPACE"
            || (main_key.len() == 1
                && main_key
                    .as_bytes()
                    .first()
                    .is_some_and(|b| b.is_ascii_alphanumeric()));
        if is_plain_typing_key {
            return HotkeySafetyTier::DangerousCommon;
        }
    }

    HotkeySafetyTier::Safe
}

/// 仅动作发送器（手势/触发角/键盘映射目标输出）与透传白名单录制允许 `allowSystemCombos: true`；
/// 所有全局触发热键录制一律强制 `false`，防止录键时按 Alt+Tab 切窗或按 Win 被底层直接劫持误绑。
pub(super) fn inline_hotkey_allows_system_combos(target: &str) -> bool {
    matches!(target, "gst-hotkey" | "hc-hotkey" | "rm-to" | "rm-pt")
}

/// 全局触发类内联热键（WindowKit 热键、动作流热键、远控急救热键等）须拦截系统硬保留键
/// 全站设置页唯一内容区最大宽度（单一事实源 SSOT）：
/// 1280px 笔记本 / 竖屏 / 1080p@125%-150% 自动 100% 铺满；
/// 2K / 4K / 21:9 / 32:9 带鱼屏下全站 24 页页头、二级 Tab、工作台与表单卡片 100% 同一垂直边线对称居中，0px 跳动。
pub(super) const SETTINGS_CANVAS_MAX_W: f32 = 1400.0;

pub(super) fn inline_hotkey_blocks_hard_reserved(target: &str) -> bool {
    target.starts_with("wm-hk:")
        || target.starts_with("workflow:")
        || target == "setting:rem-shortcut"
}

#[cfg(test)]
pub fn format_recorded_hotkey(ev: &KeyDownEvent) -> Option<String> {
    format_recorded_hotkey_ex(ev, false)
}

/// 将任意 JSON 域值转为适合 TextInput 展示的规范文本（兼容 Array -> 逗号分隔串）
pub(super) fn resolve_setting_display_string(val: &Value) -> String {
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
pub(super) fn parse_hex_color(raw: &str) -> Option<u32> {
    let s = raw.trim().trim_start_matches('#');
    if s.len() == 6 {
        u32::from_str_radix(s, 16).ok()
    } else {
        None
    }
}

/// 通用扁平精密指标小卡（r_8 + 1px 细线 + 0 阴影 + 截断悬停全文 Tooltip，供系统页与工具页复用）
pub(super) fn metric_tile(
    label: impl Into<String>,
    value: impl Into<String>,
    sub: Option<String>,
    accent_value: bool,
    pal: GpuiPalette,
) -> Div {
    let lbl = label.into();
    let val = value.into();
    let id_seed = format!("{lbl}-{val}");
    v_flex()
        .flex_1()
        .min_w(px(124.0))
        .overflow_hidden()
        .items_start_dir()
        .px(px(14.0))
        .py(px(11.0))
        .rounded(px(R_CARD))
        .bg(pal.surface_bg)
        .border_1()
        .border_color(pal.border_subtle)
        .gap(px(3.0))
        .child(
            truncated_text_with_tooltip(
                SharedString::from(format!("mt-lbl-{id_seed}")),
                lbl,
                crate::typography::TYPE_CAPTION,
                FontWeight::MEDIUM,
                pal.text_muted,
            )
            .w_full(),
        )
        .child(
            truncated_text_with_tooltip(
                SharedString::from(format!("mt-val-{id_seed}")),
                val,
                crate::typography::TYPE_TITLE,
                FontWeight::SEMIBOLD,
                if accent_value { pal.accent_text } else { pal.text_primary },
            )
            .tabular_nums()
            .w_full(),
        )
        .when_some(sub, |col, s| {
            col.child(
                truncated_text_with_tooltip(
                    SharedString::from(format!("mt-sub-{id_seed}")),
                    s,
                    11.8,
                    FontWeight::MEDIUM,
                    pal.text_muted,
                )
                .w_full(),
            )
        })
}

/// 格式化字节数为人类可读单位
pub(super) fn format_bytes_human(bytes: u64) -> String {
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
pub(super) enum LazyInputSlot {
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

    pub(super) fn localized_placeholder(self) -> SharedString {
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
pub(super) struct AsyncWakeFlag {
    dirty: Arc<AtomicBool>,
    tx: std::sync::mpsc::Sender<()>,
}

impl AsyncWakeFlag {
    fn new() -> (Self, std::sync::mpsc::Receiver<()>) {
        let (tx, rx) = std::sync::mpsc::channel();
        (
            Self {
                dirty: Arc::new(AtomicBool::new(false)),
                tx,
            },
            rx,
        )
    }

    pub(super) fn store(&self, val: bool, order: Ordering) {
        self.dirty.store(val, order);
        if val {
            let _ = self.tx.send(());
        }
    }

    fn dirty_flag(&self) -> Arc<AtomicBool> {
        self.dirty.clone()
    }
}

pub struct SettingsAppView {
    // ── 核心外观、导航与响应式状态 ──
    pub(super) diag: GpuiHostDiagnostics,
    pub(super) dark: bool,
    pub(super) theme_mode: String, // "system" | "light" | "dark"
    pub(super) accent: String,
    pub(super) lang: String,
    pub(super) view_mode: SettingsViewMode,
    pub(super) active_page: String,
    pub(super) active_sub_tab: String,
    pub(super) page_anim_seq: u64,
    pub(super) sidebar_user_collapsed: Option<bool>,
    pub(super) search_query: String,
    pub(super) modified_only: bool,
    pub(super) advanced_expanded: bool,
    pub(super) elevated: bool,
    pub(super) toast_text: Option<(String, bool)>,
    toast_last_key: Option<(String, bool)>,
    toast_seq: u64,
    pub(super) reset_confirm_pending: bool,

    // ── 模块启停与后端域状态 ──
    pub(super) active_plugins: HashSet<String>,
    pub(super) plugins_catalog: Vec<Value>,
    pub(super) plugins_restart_required: bool,
    pub(super) plugins_filter: &'static str,
    pub(super) quicklook_adapters: Value,

    pub(super) domains: HashMap<String, Value>,
    pub(super) async_dirty: AsyncWakeFlag,
    pub(super) pending_domain_updates: Arc<Mutex<Vec<(String, Value)>>>,
    pub(super) pending_toasts: Arc<Mutex<Vec<(String, bool)>>>,
    pub(super) pending_action_results: Arc<Mutex<Vec<(String, Value)>>>,
    pub(super) open_windows: Vec<Value>,
    /// 本会话已通过 `system.getProcessIcons` 查询过的规范化进程名（带负缓存保护，冷退场时清空）
    proc_icon_queried: HashSet<String>,
    /// 当前正在异步查询中的规范化进程名集合（防并发重复请求）
    proc_icon_inflight: HashSet<String>,

    // ── 通用控件惰性输入框 & 快捷键录制态 ──
    pub(super) text_inputs: HashMap<String, Entity<InputState>>,
    pub(super) textarea_inputs: HashMap<String, Entity<TextareaState>>,
    pub(super) text_input_last_backend: HashMap<String, String>,
    pub(super) recording_hotkey: Option<String>,
    pub(super) inline_hotkey_target: Option<String>,
    pub(super) inline_hotkey_allow_single: bool,
    pub(super) last_mod_tap: Option<(&'static str, std::time::Instant)>,
    pub(super) mouse_down_cancelled_recording: Option<(String, std::time::Instant)>,
    pub(super) hotkey_conflicts: HashMap<String, String>,
    pub(super) hotkeys_list: Vec<Value>,
    pub(super) global_exclusions: Vec<String>,
    pub(super) per_hotkey_exclusions: HashMap<String, Vec<String>>,
    pub(super) hotkey_filter_domain: &'static str,
    pub(super) hotkey_exclusions_open: bool,
    // ── 各页面模块化零冲突共享状态袋（供 system/media/control/modals 独立扩展，互不改结构体） ──
    pub(super) ui_flags: HashMap<String, bool>,
    pub(super) ui_strings: HashMap<String, String>,
    pub(super) ui_values: HashMap<String, Value>,
    pub(super) changelog_state: Value,
    pub(super) custom_lang_packs: Vec<Value>,
    pub(super) startup_gate_checked: bool,

    // ── 3 个全局模态窗状态 + 顶栏互斥弹出浮卡 ──
    pub(super) active_modal: Option<ActiveModal>,
    active_topbar_popover: Option<TopBarPopover>,
    pub surface_material: SurfaceMaterial,
    pub(super) onboarding_view_mode: SettingsViewMode,
    pub(super) onboarding_theme: String,
    pub(super) onboarding_accent: String,
    pub(super) onboarding_material: SurfaceMaterial,
    pub(super) feedback_type: &'static str,
    pub(super) feedback_include_logs: bool,
    pub(super) feedback_submitting: bool,
    pub(super) feedback_result: Option<Value>,

    // ── 常规页：文件管理器 & 三通道云备份 ──
    pub(super) file_manager_config: Value,
    pub(super) backup_provider: String, // "folder" | "webdav" | "s3"
    pub(super) backup_enabled: bool,
    pub(super) backup_auto_on_exit: bool,
    pub(super) backup_encrypt: bool,
    pub(super) backup_keep_count: i32,
    pub(super) backup_s3_path_style: bool,
    pub(super) backup_snapshots: Vec<Value>,
    pub(super) backup_detected_folders: Vec<Value>,
    pub(super) backup_hydrated: bool,
    pub(super) backup_last_status: Option<String>,
    pub(super) backup_scope_settings: bool,
    pub(super) backup_scope_gesture_scripts: bool,
    pub(super) backup_scope_todo: bool,
    pub(super) backup_scope_clipboard: bool,
    pub(super) backup_scope_api_secrets: bool,
    pub(super) backup_scope_preserve_local_paths: bool,
    pub(super) backup_scope_clip_text: bool,
    pub(super) backup_scope_clip_color: bool,
    pub(super) backup_scope_clip_image: bool,
    pub(super) backup_scope_clip_file: bool,
    pub(super) backup_scope_clip_max_img_kb: i32,
    pub(super) backup_scope_clip_max_total_mb: i32,
    pub(super) backup_scope_clip_max_items: i32,
    pub(super) backup_local_inspect_path: Option<String>,
    pub(super) backup_local_inspect_summary: Option<Value>,
    pub(super) backup_local_requires_passphrase: bool,
    pub(super) backup_local_export_encrypt: bool,
    pub(super) backup_local_busy: bool,
    pub(super) backup_sync_busy: bool,
    pub(super) backup_sync_status: Option<Value>,

    // ── 动作流工作台 ──
    pub(super) workflows_catalog: Vec<Value>,
    pub(super) wf_create_open: bool,
    pub(super) wf_new_input: &'static str,
    pub(super) wf_new_step: &'static str,
    pub(super) wf_new_output: &'static str,

    // ── 待办工作台 (直连 TodoStore WAL 引擎) ──
    pub(super) todo_counts: (usize, usize, usize, usize), // (my_day, important, planned, completed)
    pub(super) todo_detected_ms_dbs: Vec<DetectedMicrosoftTodoDb>,
    pub(super) todo_last_import_summary: Option<String>,
    pub(super) todo_importing: bool,

    // ── 截图/贴图/录屏/历史/OCR/剪贴板 ──
    pub(super) pin_group_state: Value,
    pub(super) saved_regions: Vec<Value>,
    pub(super) rec_capabilities: Value,
    pub(super) editing_pin_group_id: Option<i64>,
    pub(super) history_items: Vec<Value>,
    pub(super) history_filter: String,
    pub(super) history_starred_only: bool,
    pub(super) history_app_filter: String,
    pub(super) cap_tmpl_debounce_seq: u64,
    pub(super) ocr_status: Value,
    pub(super) inpaint_status: Value,
    pub(super) clipboard_stats: Value,

    // ── 手势/触发角/快捷短语/窗口管理/键盘映射 ──
    pub(super) gesture_profiles: Vec<Value>,
    pub(super) gesture_scope_rules: Vec<Value>,
    pub(super) gesture_active_profile_name: String,
    pub(super) gesture_filter_cat: &'static str,
    pub(super) gesture_search_query: String,
    pub(super) gesture_editor_open: bool,
    pub(super) gesture_editing_idx: Option<usize>,
    pub(super) gesture_edit_action_type: i64,
    pub(super) gesture_edit_instant: bool,
    pub(super) gesture_edit_silent: bool,
    pub(super) gesture_add_scope_open: bool,
    pub(super) gesture_add_scope_effect: i64,
    pub(super) gesture_pro_apps_expanded: bool,
    pub(super) gesture_sandbox: gesture_studio::GestureSandboxState,
    pub(super) gesture_pause_ticker_seq: u64,
    pub(super) gesture_state_synced_ms: u64,
    pub(super) selected_hotcorner: &'static str,
    pub(super) te_rules: Vec<Value>,
    pub(super) te_filter: String,
    pub(super) te_editing_id: Option<String>,
    pub(super) te_form_open: bool,
    pub(super) selected_snap_layout_id: String,
    pub(super) wm_enabled: bool,
    pub(super) wm_running: bool,
    pub(super) wm_pid: i64,
    pub(super) wm_ram_mb: f64,
    pub(super) rm_selected_profile_idx: usize,
    pub(super) rm_new_rule_open: bool,
    pub(super) rm_new_action_type: &'static str,
    pub(super) rm_active_tab: &'static str,
    pub(super) rm_editing_rule_id: Option<String>,
    pub(super) rm_new_only_no_mod: bool,
    pub(super) rm_new_prog_hide: bool,
    pub(super) rm_new_prog_admin: bool,
    pub(super) rm_add_profile_open: bool,

    // ── 全局搜索/对话框助手/远控/按键回显/统计/性能/关于 ──
    pub(super) search_service_status: Value,
    pub(super) search_drives: Vec<Value>,
    pub(super) search_cli_info: Value,
    pub(super) dialog_favorites: Vec<Value>,
    pub(super) dialog_app_memories: Vec<Value>,
    pub(super) dialog_blacklist: Vec<String>,
    pub(super) remote_state: Value,
    pub(super) keycast_position: String,
    pub(super) stats_range: &'static str,
    pub(super) stats_layout: &'static str,
    pub(super) stats_heatmap_palette: &'static str,
    pub(super) stats_selected_vk: Option<u32>,
    pub(super) stats_trend_hover_idx: Option<usize>,
    pub(super) ws_hovered_app_idx: Option<usize>,
    pub(super) stats_today: Value,
    pub(super) stats_history: Vec<Value>,
    pub(super) stats_total: Value,
    pub(super) stats_lock_states: Value,
    pub(super) stats_clear_confirm: bool,
    pub(super) perf_profile: Value,
    pub(super) perf_metrics: Value,
    pub(super) system_info: Value,
    pub(super) update_state: Value,
    pub(super) privacy_ping_preview: Value,

    // ── 顶部常驻搜索框 + 子页面/弹窗按需懒创建输入控件池 ──
    pub(super) search_input: Entity<InputState>,
    pub(super) lazy_inputs: HashMap<LazyInputSlot, Entity<InputState>>,
    lazy_input_subs: HashMap<LazyInputSlot, Subscription>,
    main_scroll_handle: ScrollHandle,
    pub(super) whats_new_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl SettingsAppView {
    pub fn new(
        diag: GpuiHostDiagnostics,
        initial_page: Option<String>,
        initial_sub_tab: Option<String>,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let search_ph = i18n::t_or(
            "sidebar.searchPlaceholder",
            "搜索设置或快捷键...",
            "Search settings or shortcuts...",
        );
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder(search_ph));

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(&search_input, window, |this, state, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.search_query = state.read(cx).value().to_string();
                cx.notify();
            }
        }));

        let win_handle = window.window_handle();
        let weak_self = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != win_handle {
                return;
            }
            let key = ev.keystroke.key.as_str();
            let ctrl = ev.keystroke.modifiers.control;
            let is_ctrl_v = ctrl
                && !ev.keystroke.modifiers.alt
                && !ev.keystroke.modifiers.shift
                && key.eq_ignore_ascii_case("v");
            let is_ui_scale_shortcut = crate::typography::parse_ui_scale_shortcut_delta(
                key, ctrl, ev.keystroke.modifiers.alt, ev.keystroke.modifiers.shift, ev.keystroke.modifiers.platform,
            ).is_some();
            let is_global_shortcut = (ctrl && !ev.keystroke.modifiers.alt
                && (key.eq_ignore_ascii_case("b") || key.eq_ignore_ascii_case("k")))
                || is_ui_scale_shortcut
                || key.eq_ignore_ascii_case("escape");
            let (is_recording, should_handle, feedback_form_active) = weak_self
                .upgrade()
                .map(|ent| {
                    let s = ent.read(cx);
                    let rec = s.recording_hotkey.is_some() || s.inline_hotkey_target.is_some();
                    let modal_esc = (s.active_modal.is_some() || s.gesture_editor_open)
                        && key.eq_ignore_ascii_case("escape");
                    let fb_form = !rec
                        && matches!(s.active_modal, Some(ActiveModal::Feedback))
                        && s.feedback_result.is_none()
                        && !s.ui_flags.get("fb_preview_open").copied().unwrap_or(false);
                    (rec, rec || modal_esc || is_global_shortcut, fb_form)
                })
                .unwrap_or((false, false, false));

            // 反馈弹窗表单态单点 Ctrl+V 快捷贴图：
            // 1) 剪贴板有纯文本时完全放行给输入框，绝不劫持文字粘贴；
            // 2) 剪贴板无纯文本时拦截并 stop_propagation，避免向下冒泡到 settings_modals.rs 造成一次贴出两张图，
            //    同时保证刚打开弹窗未点输入框时也能一键 Ctrl+V 贴图。
            if feedback_form_active && is_ctrl_v {
                let has_clipboard_text = cx
                    .read_from_clipboard()
                    .and_then(|item| item.text())
                    .is_some_and(|t| !t.is_empty());
                if !has_clipboard_text {
                    let _ = weak_self.update(cx, |this, cx| {
                        this.trigger_feedback_clipboard_image_paste(cx);
                    });
                    cx.stop_propagation();
                    return;
                }
            }

            if should_handle {
                let kd = KeyDownEvent {
                    keystroke: ev.keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                };
                let _ = weak_self.update(cx, |this, cx| {
                    this.handle_key_down(&kd, window, cx);
                });
                // 快捷键录制态消费任意按键时强制 stop_propagation，阻止底层继续调用
                // TranslateMessage 触发 Windows 中文 IME 切换（如 Ctrl+Space）或二次冒泡到 .on_key_down。
                if is_recording || is_global_shortcut {
                    cx.stop_propagation();
                }
            }
        }));

        subs.push(cx.observe_window_bounds(window, |this, window, cx| {
            // 窗口跨屏拖动时实时同步当前显示器 ICC 色彩空间与高分屏自适应 UI 缩放；
            // 严禁在 120Hz 拖缩放热路径同步写盘，位置持久化由失焦与关闭事件负责，保障零掉帧丝滑缩放！
            let color_changed =
                crate::window_shell::sync_color_profile_for_window_title("Tools3000 设置中心");
            let scale_changed =
                crate::window_shell::sync_ui_scale_for_window_title("Tools3000 设置中心");
            if color_changed || scale_changed {
                apply_gpui_theme(this.dark, &this.accent, Some(window), cx);
                cx.notify();
            }
        }));

        subs.push(cx.observe_window_activation(window, |this, window, cx| {
            if window.is_window_active() {
                let color_changed =
                    crate::window_shell::sync_color_profile_for_window_title("Tools3000 设置中心");
                let scale_changed =
                    crate::window_shell::sync_ui_scale_for_window_title("Tools3000 设置中心");
                if color_changed || scale_changed {
                    apply_gpui_theme(this.dark, &this.accent, Some(window), cx);
                    cx.notify();
                }
                if this.active_page == "history" && is_ipc_connected() {
                    this.fetch_rpc_into(
                        "_history",
                        "history.getAll",
                        json!({ "includeThumbnails": true }),
                        cx,
                    );
                }
            } else {
                this.cancel_hotkey_recording(cx);
                crate::window_shell::save_settings_window_placement("Tools3000 设置中心");
            }
        }));

        let weak_close = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_window, cx| {
            if weak_close
                .update(cx, |this, cx| {
                    this.cancel_hotkey_recording(cx);
                })
                .is_err()
                && is_ipc_connected()
            {
                call_rpc_fire_and_forget(
                    "settings",
                    "hotkey.setPaused",
                    json!({ "paused": false, "nativeCapture": false }),
                );
            }
            crate::window_shell::save_settings_window_placement("Tools3000 设置中心");
            true
        });

        let page = initial_page.unwrap_or_else(|| "general".to_string());
        let open_toolbar_customizer = page == "capture"
            && initial_sub_tab.as_deref() == Some("toolbar_customizer");
        let sub_tab = if open_toolbar_customizer {
            "screenshot".to_string()
        } else {
            initial_sub_tab
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| default_sub_tab(&page).to_string())
        };
        let initial_theme = if dark { "dark".to_string() } else { "light".to_string() };

        let (async_dirty, async_wake_rx) = AsyncWakeFlag::new();
        let pending_domain_updates: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let pending_toasts: Arc<Mutex<Vec<(String, bool)>>> = Arc::new(Mutex::new(Vec::new()));
        let pending_action_results: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));

        // 零轮询事件驱动异步回包泵：
        // - 任意异步 IPC 写入队列并调用 `async_dirty.store(true, ...)` 时 <0.1ms 瞬间唤醒主线程消费，
        //   彻底消除旧版 0~45ms 首屏与交互尾延迟；
        // - 空队列无限阻塞休眠（0% CPU），仅持有 `dirty_flag: Arc<AtomicBool>` 与 `Receiver`，绝不保活 `Sender`，关窗自动退出零泄漏。
        {
            let pump_dirty = async_dirty.dirty_flag();
            let pump_win_handle = window.window_handle();
            let rx_shared = Arc::new(Mutex::new(async_wake_rx));
            cx.spawn(async move |this, cx| loop {
                let rx_bg = rx_shared.clone();
                let woken = cx
                    .background_executor()
                    .spawn(async move {
                        let Ok(guard) = rx_bg.lock() else {
                            return false;
                        };
                        match guard.recv() {
                            Ok(()) => {
                                while guard.try_recv().is_ok() {}
                                true
                            }
                            Err(_) => false,
                        }
                    })
                    .await;
                if !woken {
                    break;
                }
                let should_drain = pump_dirty.swap(false, Ordering::AcqRel);
                if should_drain {
                    let Some(entity) = this.upgrade() else {
                        break;
                    };
                    let mut alive = false;
                    let _ = cx.update(|app| {
                        alive = pump_win_handle
                            .update(app, |_, window, app| {
                                entity.update(app, |view, cx| {
                                    view.drain_async_queues(window, cx);
                                    cx.notify();
                                });
                            })
                            .is_ok();
                    });
                    if !alive {
                        break;
                    }
                } else if this.upgrade().is_none() {
                    break;
                }
            })
            .detach();
        }

        let initial_sidebar_collapsed = if std::env::args().any(|a| a == "--sidebar-collapsed") {
            Some(true)
        } else {
            None
        };
        let initial_topbar_popover = std::env::args()
            .find_map(|a| a.strip_prefix("--settings-popover=").map(|s| s.to_ascii_lowercase()))
            .and_then(|v| match v.as_str() {
                "lang" | "language" => Some(TopBarPopover::Lang),
                "theme" | "appearance" | "material" => Some(TopBarPopover::Theme),
                _ => None,
            });
        let initial_active_modal = std::env::args()
            .find_map(|a| a.strip_prefix("--onboarding-step=").and_then(|s| s.parse::<u8>().ok()))
            .map(|step| ActiveModal::Onboarding { step: step.min(4) });

        let mut view = Self {
            diag,
            dark,
            theme_mode: initial_theme.clone(),
            accent: accent.clone(),
            lang: i18n::configured_tag(),
            view_mode: SettingsViewMode::Standard,
            active_page: page.clone(),
            active_sub_tab: sub_tab,
            page_anim_seq: 1,
            sidebar_user_collapsed: initial_sidebar_collapsed,
            search_query: String::new(),
            modified_only: false,
            advanced_expanded: false,
            elevated: false,
            toast_text: None,
            toast_last_key: None,
            toast_seq: 0,
            reset_confirm_pending: false,
            active_plugins: default_active_plugins(),
            plugins_catalog: Vec::new(),
            plugins_restart_required: false,
            plugins_filter: "all",
            quicklook_adapters: json!({
                "totalCommander": true,
                "coodesker": true,
                "oneCommander": true,
                "arke": true,
            }),
            domains: HashMap::new(),
            async_dirty,
            pending_domain_updates,
            pending_toasts,
            pending_action_results,
            open_windows: Vec::new(),
            proc_icon_queried: HashSet::new(),
            proc_icon_inflight: HashSet::new(),
            text_inputs: HashMap::new(),
            textarea_inputs: HashMap::new(),
            text_input_last_backend: HashMap::new(),
            recording_hotkey: None,
            inline_hotkey_target: None,
            inline_hotkey_allow_single: false,
            last_mod_tap: None,
            mouse_down_cancelled_recording: None,
            hotkey_conflicts: HashMap::new(),
            hotkeys_list: Vec::new(),
            global_exclusions: Vec::new(),
            per_hotkey_exclusions: HashMap::new(),
            hotkey_filter_domain: "all",
            hotkey_exclusions_open: false,
            ui_flags: HashMap::new(),
            ui_strings: HashMap::new(),
            ui_values: HashMap::new(),
            changelog_state: json!({}),
            custom_lang_packs: Vec::new(),
            startup_gate_checked: false,
            active_modal: initial_active_modal,
            active_topbar_popover: initial_topbar_popover,
            surface_material: current_surface_material(),
            onboarding_view_mode: SettingsViewMode::Standard,
            onboarding_theme: initial_theme,
            onboarding_accent: normalize_accent_id(&accent).to_string(),
            onboarding_material: current_surface_material(),
            feedback_type: "bug",
            feedback_include_logs: true,
            feedback_submitting: false,
            feedback_result: None,
            file_manager_config: json!({}),
            backup_provider: "folder".into(),
            backup_enabled: false,
            backup_auto_on_exit: false,
            backup_encrypt: false,
            backup_keep_count: 10,
            backup_s3_path_style: true,
            backup_snapshots: Vec::new(),
            backup_detected_folders: Vec::new(),
            backup_hydrated: false,
            backup_last_status: None,
            backup_scope_settings: true,
            backup_scope_gesture_scripts: true,
            backup_scope_todo: true,
            backup_scope_clipboard: false,
            backup_scope_api_secrets: false,
            backup_scope_preserve_local_paths: true,
            backup_scope_clip_text: true,
            backup_scope_clip_color: true,
            backup_scope_clip_image: false,
            backup_scope_clip_file: false,
            backup_scope_clip_max_img_kb: 2048,
            backup_scope_clip_max_total_mb: 16,
            backup_scope_clip_max_items: 500,
            backup_local_inspect_path: None,
            backup_local_inspect_summary: None,
            backup_local_requires_passphrase: false,
            backup_local_export_encrypt: false,
            backup_local_busy: false,
            backup_sync_busy: false,
            backup_sync_status: None,
            workflows_catalog: Vec::new(),
            wf_create_open: false,
            wf_new_input: "selected_text",
            wf_new_step: "clean_newlines",
            wf_new_output: "copy_clipboard",
            todo_counts: (0, 0, 0, 0),
            todo_detected_ms_dbs: Vec::new(),
            todo_last_import_summary: None,
            todo_importing: false,
            pin_group_state: json!({}),
            saved_regions: Vec::new(),
            rec_capabilities: json!({}),
            editing_pin_group_id: None,
            history_items: Vec::new(),
            history_filter: String::new(),
            history_starred_only: false,
            history_app_filter: String::new(),
            cap_tmpl_debounce_seq: 0,
            ocr_status: json!({}),
            inpaint_status: json!({}),
            clipboard_stats: json!({}),
            gesture_profiles: Vec::new(),
            gesture_scope_rules: Vec::new(),
            gesture_active_profile_name: "default".to_string(),
            gesture_filter_cat: "all",
            gesture_search_query: String::new(),
            gesture_editor_open: false,
            gesture_editing_idx: None,
            gesture_edit_action_type: 0,
            gesture_edit_instant: false,
            gesture_edit_silent: false,
            gesture_add_scope_open: false,
            gesture_add_scope_effect: 2,
            gesture_pro_apps_expanded: false,
            gesture_sandbox: gesture_studio::GestureSandboxState::default(),
            gesture_pause_ticker_seq: 0,
            gesture_state_synced_ms: 0,
            selected_hotcorner: "topRight",
            te_rules: Vec::new(),
            te_filter: String::new(),
            te_editing_id: None,
            te_form_open: false,
            selected_snap_layout_id: "template_priority_grid".into(),
            wm_enabled: false,
            wm_running: false,
            wm_pid: 0,
            wm_ram_mb: 0.0,
            rm_selected_profile_idx: 0,
            rm_new_rule_open: false,
            rm_new_action_type: "key",
            rm_active_tab: "caps",
            rm_editing_rule_id: None,
            rm_new_only_no_mod: false,
            rm_new_prog_hide: true,
            rm_new_prog_admin: false,
            rm_add_profile_open: false,
            search_service_status: json!({}),
            search_drives: Vec::new(),
            search_cli_info: json!({}),
            dialog_favorites: Vec::new(),
            dialog_app_memories: Vec::new(),
            dialog_blacklist: Vec::new(),
            remote_state: json!({}),
            keycast_position: "bottom_center".into(),
            stats_range: "today",
            stats_layout: "104",
            stats_heatmap_palette: "theme",
            stats_selected_vk: None,
            stats_trend_hover_idx: None,
            ws_hovered_app_idx: None,
            stats_today: json!({}),
            stats_history: Vec::new(),
            stats_total: json!({}),
            stats_lock_states: json!({}),
            stats_clear_confirm: false,
            perf_profile: json!({}),
            perf_metrics: json!({}),
            system_info: json!({}),
            update_state: json!({}),
            privacy_ping_preview: json!({}),
            search_input,
            lazy_inputs: HashMap::new(),
            lazy_input_subs: HashMap::new(),
            main_scroll_handle: ScrollHandle::new(),
            whats_new_scroll: ScrollHandle::new(),
            _subscriptions: subs,
        };
        view.refresh_todo_local_state();
        view.bootstrap_from_ipc(cx);
        view.fetch_domain_for_page(&page, cx);
        view
    }

    pub fn set_appearance(
        &mut self,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let canonical = normalize_accent_id(&accent).to_string();
        if self.dark == dark && self.accent == canonical {
            return;
        }
        self.dark = dark;
        self.accent = canonical.clone();
        apply_gpui_theme(dark, &self.accent, Some(window), cx);
        // 立即广播给宿主主循环（同步 cur_dark/cur_accent 及托盘/搜索/待办等全部已开窗口，零空窗滞后）
        crate::host_router::push_host_command(crate::host_router::HostUiCommand::SetAppearance {
            dark: Some(dark),
            accent: Some(canonical),
            surface_material: Some(self.surface_material.as_str().to_string()),
            ui_scale: None,
            lang: None,
            resolved_lang: None,
            active_custom_pack_id: None,
            is_rtl: None,
        });
        cx.notify();
    }

    pub fn set_surface_material(
        &mut self,
        material: SurfaceMaterial,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.surface_material == material && current_surface_material() == material {
            return;
        }
        self.surface_material = material;
        set_current_surface_material(material);
        apply_gpui_theme(self.dark, &self.accent, Some(window), cx);
        crate::host_router::push_host_command(crate::host_router::HostUiCommand::SetAppearance {
            dark: Some(self.dark),
            accent: Some(self.accent.clone()),
            surface_material: Some(material.as_str().to_string()),
            ui_scale: None,
            lang: None,
            resolved_lang: None,
            active_custom_pack_id: None,
            is_rtl: None,
        });
        cx.notify();
    }

    /// 来自宿主广播的轻量化外观同步（全局主题已由 main.rs 原子施加一次，这里仅做变更同步避免回声重刷）
    pub fn sync_appearance_from_host(
        &mut self,
        dark: bool,
        accent: String,
        material: SurfaceMaterial,
        cx: &mut Context<Self>,
    ) {
        let canonical = normalize_accent_id(&accent).to_string();
        if self.dark == dark && self.accent == canonical && self.surface_material == material {
            return;
        }
        self.dark = dark;
        self.accent = canonical;
        self.surface_material = material;
        cx.notify();
    }

    pub(super) fn scroll_main_to_top(&self) {
        self.main_scroll_handle.set_offset(point(px(0.0), px(0.0)));
    }

    pub(super) fn close_gesture_editor(&mut self, cx: &mut Context<Self>) {
        self.cancel_hotkey_recording(cx);
        self.gesture_editor_open = false;
        self.gesture_editing_idx = None;
        self.ui_flags.insert("gst_screen_recording".into(), false);
        self.ui_flags.insert("gst_manual_tweak_open".into(), false);
        if is_ipc_connected() {
            call_rpc_fire_and_forget("settings", "gesture.cancelScreenRecord", json!({}));
            call_rpc_fire_and_forget(
                "settings",
                "gesture.setRecordingMode",
                json!({ "recording": false }),
            );
        }
        cx.notify();
    }

    pub fn apply_language_tag(&mut self, lang_tag: &str, cx: &mut Context<Self>) {
        let trimmed = lang_tag.trim();
        if !trimmed.is_empty() {
            let changed = self.lang != trimmed;
            self.lang = trimmed.to_string();
            if crate::i18n::set_locale_state(trimmed, None, None, None, None) || changed {
                sync_theme_font_for_current_locale(cx);
                cx.notify();
            }
        }
    }

    /// 语言切换后即时刷新顶部搜索框与全部已创建懒输入框的多语言占位符
    pub(super) fn refresh_localized_placeholders(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search_ph = i18n::t_or(
            "sidebar.searchPlaceholder",
            "搜索设置或快捷键...",
            "Search settings or shortcuts...",
        );
        self.search_input
            .update(cx, |st, cx| st.set_placeholder(search_ph, window, cx));
        let slots: Vec<(LazyInputSlot, Entity<InputState>)> = self
            .lazy_inputs
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        for (slot, ent) in slots {
            let ph = slot.localized_placeholder();
            ent.update(cx, |st, cx| st.set_placeholder(ph, window, cx));
        }
        let modal_input_placeholders: &[(&str, &str, &str)] = &[
            (
                "wn-search-input",
                "搜索版本号、功能名称、快捷键或修复关键词...",
                "Search version, feature, shortcut or fix...",
            ),
            (
                "wp-filter-input",
                "过滤窗口标题、进程名或常用软件...",
                "Filter window title, process name, or common apps...",
            ),
            (
                "wp-manual-input",
                "或直接输入进程名（支持分号批量，如 cs2.exe;Photoshop.exe）",
                "Or enter process names directly (semicolon-separated, e.g. cs2.exe;Photoshop.exe)",
            ),
            (
                "hk-excl-add-input",
                "输入进程名（支持逗号/分号批量，如 Photoshop.exe;Code.exe）",
                "Enter process names (comma/semicolon-separated, e.g. Photoshop.exe;Code.exe)",
            ),
        ];
        for &(key, zh, en) in modal_input_placeholders {
            if let Some(ent) = self.text_inputs.get(key).cloned() {
                let ph = i18n::t_or("", zh, en);
                ent.update(cx, |st, cx| st.set_placeholder(ph, window, cx));
            }
        }
        // 清理尚未填写内容的模态窗文本域，使其下次渲染自动使用新语种占位符
        let empty_modal_areas: Vec<String> = ["fb-desc-area", "fb-steps-area"]
            .into_iter()
            .filter(|k| {
                self.textarea_inputs
                    .get(*k)
                    .map(|ent| ent.read(cx).value().is_empty())
                    .unwrap_or(false)
            })
            .map(String::from)
            .collect();
        for k in empty_modal_areas {
            self.textarea_inputs.remove(&k);
        }
    }

    /// 判断设置窗口当前是否持有外部交互/后台操作租约（屏幕准星抓窗、屏幕手势录制、按键录制、弹窗或提交中）。
    /// 当存在活跃租约时，内存治理器绝不意外回收设置窗口或触发退场。
    pub fn has_active_external_lease(&self) -> bool {
        self.ui_flags.get("screen_picking").copied().unwrap_or(false)
            || self.ui_flags.get("gst_screen_recording").copied().unwrap_or(false)
            || self.recording_hotkey.is_some()
            || self.inline_hotkey_target.is_some()
            || self.active_modal.is_some()
            || self.gesture_editor_open
            || self.feedback_submitting
    }

    /// 清理所有进程级设置静态位图/图标解码缓存（关窗与显式内存修剪统一调用）
    pub fn clear_all_settings_static_caches() {
        pages_media::clear_history_thumbnail_cache();
        pages_wm_tabs::clear_ws_app_icon_cache();
    }

    pub(super) fn ensure_lazy_input(
        &mut self,
        slot: LazyInputSlot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(existing) = self.lazy_inputs.get(&slot) {
            return existing.clone();
        }
        let (_, masked) = slot.spec();
        let ph = slot.localized_placeholder();
        let initial_val = self.backup_cached_field(slot).filter(|v| !v.is_empty());
        let entity = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder(ph);
            if masked {
                st = st.masked(true);
            }
            if let Some(val) = initial_val {
                st.set_value(val, window, cx);
            }
            st
        });
        match slot {
            LazyInputSlot::HistorySearch => {
                let sub = cx.subscribe_in(&entity, window, |this, state, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.history_filter = state.read(cx).value().to_string();
                        cx.notify();
                    }
                });
                self.lazy_input_subs.insert(slot, sub);
            }
            LazyInputSlot::TeSearch => {
                let sub = cx.subscribe_in(&entity, window, |this, state, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.te_filter = state.read(cx).value().to_string();
                        cx.notify();
                    }
                });
                self.lazy_input_subs.insert(slot, sub);
            }
            LazyInputSlot::TodoQuickAdd => {
                let sub = cx.subscribe_in(&entity, window, |this, state, ev: &InputEvent, window, cx| {
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        let raw = state.read(cx).value().trim().to_string();
                        if !raw.is_empty() {
                            this.quick_add_todo_task(&raw, cx);
                            state.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                    }
                });
                self.lazy_input_subs.insert(slot, sub);
            }
            _ => {}
        }
        self.lazy_inputs.insert(slot, entity.clone());
        entity
    }

    pub(super) fn lazy_input(&self, slot: LazyInputSlot) -> &Entity<InputState> {
        self.lazy_inputs
            .get(&slot)
            .expect("lazy input slot must be ensured for active page/modal before render")
    }

    pub(super) fn try_lazy_input(&self, slot: LazyInputSlot) -> Option<&Entity<InputState>> {
        self.lazy_inputs.get(&slot)
    }

    pub(super) fn lazy_input_value(&self, slot: LazyInputSlot, cx: &gpui_kit::App) -> String {
        if let Some(ent) = self.lazy_inputs.get(&slot) {
            return ent.read(cx).value().to_string();
        }
        if let Some(val) = self.backup_cached_field(slot) {
            return val;
        }
        String::new()
    }

    /// 依据当前激活页与模态窗按需懒创建本页输入实体，并自动回收非当前页的空闲输入实体与订阅
    fn ensure_inputs_for_active_context(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut needed: Vec<LazyInputSlot> = Vec::with_capacity(14);
        match self.active_page.as_str() {
            "general" => {
                let is_simple = matches!(self.view_mode, SettingsViewMode::Simple);
                let open_backup = !is_simple
                    || self.ui_flags.get("gen_simple_open_backup").copied().unwrap_or(false);
                let open_excl = !is_simple
                    || self.ui_flags.get("gen_simple_open_excl").copied().unwrap_or(false);
                if open_backup {
                    needed.extend_from_slice(&[
                        LazyInputSlot::BackupFolder,
                        LazyInputSlot::BackupWebdavUrl,
                        LazyInputSlot::BackupWebdavUser,
                        LazyInputSlot::BackupWebdavPass,
                        LazyInputSlot::BackupS3Endpoint,
                        LazyInputSlot::BackupS3Region,
                        LazyInputSlot::BackupS3Bucket,
                        LazyInputSlot::BackupS3Prefix,
                        LazyInputSlot::BackupS3Ak,
                        LazyInputSlot::BackupS3Sk,
                        LazyInputSlot::BackupPassphrase,
                        LazyInputSlot::BackupRestorePass,
                    ]);
                }
                if open_excl {
                    needed.push(LazyInputSlot::GlobalExcl);
                }
            }
            "hotkeys" => {
                if self.hotkey_exclusions_open {
                    needed.push(LazyInputSlot::GlobalExcl);
                }
            }
            "workflows" => {
                needed.extend_from_slice(&[
                    LazyInputSlot::WfName,
                    LazyInputSlot::WfDesc,
                    LazyInputSlot::WfSampleText,
                ]);
            }
            "todo" => {
                needed.push(LazyInputSlot::TodoQuickAdd);
            }
            "capture" => {
                needed.push(LazyInputSlot::PinGroupName);
            }
            "history" => {
                needed.push(LazyInputSlot::HistorySearch);
            }
            "hotcorner" => {
                needed.push(LazyInputSlot::HotcornerKeystroke);
            }
            "text_expander" => {
                needed.extend_from_slice(&[
                    LazyInputSlot::TeSearch,
                    LazyInputSlot::TeTrigger,
                    LazyInputSlot::TeLabel,
                ]);
            }
            "window_manager" => {
                needed.push(LazyInputSlot::WorkspaceName);
            }
            "keyboard_remapper" => {
                needed.extend_from_slice(&[
                    LazyInputSlot::RmFromKey,
                    LazyInputSlot::RmToVal,
                    LazyInputSlot::RmExcl,
                ]);
            }
            "search" => {
                needed.push(LazyInputSlot::SearchExcl);
            }
            "dialog_enhancer" => {
                needed.extend_from_slice(&[
                    LazyInputSlot::DlgFavPath,
                    LazyInputSlot::DlgBlacklist,
                ]);
            }
            "remote_boost" => {
                needed.push(LazyInputSlot::RemoteProc);
            }
            _ => {}
        }
        if matches!(self.active_modal, Some(ActiveModal::Feedback)) {
            needed.extend_from_slice(&[
                LazyInputSlot::FeedbackTitle,
                LazyInputSlot::FeedbackContact,
            ]);
        }

        // 先淘汰不再属于当前页/弹窗的懒输入实体及其事件订阅
        self.lazy_inputs.retain(|slot, _| needed.contains(slot));
        self.lazy_input_subs.retain(|slot, _| needed.contains(slot));
        let has_backup_inputs = needed.contains(&LazyInputSlot::BackupFolder);
        // 若离开云备份区域，下次重进可重新按最新后端域水合
        if !has_backup_inputs {
            self.backup_hydrated = false;
        }
        for slot in needed {
            let _ = self.ensure_lazy_input(slot, window, cx);
        }
        if has_backup_inputs {
            self.sync_backup_inputs_hydration_state(window, cx);
        }
    }

    pub fn release_transient_caches(&mut self, cx: &mut Context<Self>) {
        if self.active_page != "history" {
            self.domains.remove("_history");
            self.domains.remove("_capture_history");
            pages_media::clear_history_thumbnail_cache();
        }
        if self.active_page != "window_manager" {
            pages_wm_tabs::clear_ws_app_icon_cache();
        }
        if self.active_page != "stats" {
            self.domains.remove("_stats_history");
        }
        if !matches!(self.active_modal, Some(ActiveModal::Feedback)) {
            self.clear_feedback_heavy_cache();
        }
        // 冷退场同步释放全局软件图标位图缓存与会话查询记录，确保闲置/隐藏态零滞留堆内存
        clear_app_icon_cache();
        self.proc_icon_queried.clear();
        self.proc_icon_inflight.clear();
        self.text_inputs.clear();
        cx.notify();
    }

    pub fn navigate(&mut self, page: &str, sub_tab: Option<String>, cx: &mut Context<Self>) {
        if self.recording_hotkey.is_some() || self.inline_hotkey_target.is_some() {
            self.cancel_hotkey_recording(cx);
        }
        let prev_page = self.active_page.clone();
        let target = if find_page_by_id(page).is_some() { page } else { "general" };
        if prev_page != target {
            // 离开重型视图时立即卸下缩略图/图标缓存与上一页动态输入框，杜绝跨页常驻堆内存膨胀
            if prev_page == "history" {
                self.domains.remove("_history");
                self.domains.remove("_capture_history");
                pages_media::clear_history_thumbnail_cache();
            }
            if prev_page == "window_manager" {
                pages_wm_tabs::clear_ws_app_icon_cache();
            }
            self.text_inputs.clear();
            self.page_anim_seq = self.page_anim_seq.wrapping_add(1);
        }
        self.active_page = target.to_string();
        if target == "capture" && sub_tab.as_deref() == Some("toolbar_customizer") {
            self.active_sub_tab = "screenshot".to_string();
        } else {
            self.active_sub_tab = sub_tab.unwrap_or_else(|| default_sub_tab(target).to_string());
        }
        self.main_scroll_handle.set_offset(point(px(0.0), px(0.0)));
        self.search_query.clear();
        self.modified_only = false;
        self.advanced_expanded = matches!(self.view_mode, SettingsViewMode::Advanced);
        self.reset_confirm_pending = false;
        self.stats_clear_confirm = false;
        self.stats_trend_hover_idx = None;
        self.ws_hovered_app_idx = None;
        self.active_topbar_popover = None;
        if target == "todo" {
            self.refresh_todo_local_state();
        }
        self.fetch_domain_for_page(target, cx);
        self.prefetch_process_icons_for_current_state(cx);
        cx.notify();
    }

    pub fn handle_host_event(&mut self, event: &str, payload: Value, cx: &mut Context<Self>) {
        match event {
            "plugins:changed" => {
                if let (Some(id), Some(en)) = (
                    payload.get("id").and_then(Value::as_str),
                    payload.get("enabled").and_then(Value::as_bool),
                ) {
                    let norm = normalize_plugin_id(id);
                    if en {
                        self.active_plugins.insert(norm);
                    } else {
                        self.active_plugins.remove(&norm);
                    }
                }
                self.fetch_rpc_into("_plugins", "plugins.getAll", json!({}), cx);
            }
            "update.state" | "update:stateChanged" | "update.result" => {
                if let Some(obj) = payload.as_object() {
                    if let Some(cur) = self.update_state.as_object_mut() {
                        for (k, v) in obj {
                            cur.insert(k.clone(), v.clone());
                        }
                    } else {
                        self.update_state = payload;
                    }
                }
                cx.notify();
            }
            "hotkey:nativeKeyCaptured" => {
                let captured = payload
                    .get("hotkey")
                    .or_else(|| payload.get("combo"))
                    .or_else(|| payload.get("shortcut"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(combo) = captured {
                    if let Some(hk_name) = self.recording_hotkey.clone() {
                        self.apply_hotkey_binding(&hk_name, &combo, cx);
                    } else if let Some(target) = self.inline_hotkey_target.clone() {
                        self.finish_inline_hotkey_recording(&target, &combo, cx);
                    }
                }
            }
            "hotkeys:changed" => {
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
                self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
            }
            "pin:groupsChanged" => {
                self.fetch_rpc_into("_pin_groups", "capture.pinGroupControl", json!({}), cx);
            }
            "capture:shortcutsChanged"
            | "capture:toolbarChanged"
            | "capture.toolbarChanged"
            | "capture:toolbarConfigChanged" => {
                self.fetch_rpc_into("capture", "capture.getSettings", json!({}), cx);
            }
            "ui:openSettings" | "settings:open" | "settings:navigate" => {
                let target_page = payload
                    .get("page")
                    .or_else(|| payload.get("navId"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let target_sub_tab = payload
                    .get("subTab")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                if let Some(pg) = target_page {
                    self.navigate(pg, target_sub_tab, cx);
                }
            }
            "capture:regionHistoryChanged" => {
                if self.active_page == "capture" {
                    self.fetch_rpc_into("_saved_regions", "capture.getRegionHistory", json!({}), cx);
                }
            }
            "capture:historyChanged" | "capture.historyChanged" => {
                if self.active_page == "history" {
                    self.fetch_rpc_into(
                        "_history",
                        "history.getAll",
                        json!({ "includeThumbnails": true }),
                        cx,
                    );
                }
            }
            "clipboard:updated" | "clipboard:settingsChanged" => {
                if self.active_page == "clipboard" {
                    self.fetch_rpc_into("clipboard", "clipboard.getSettings", json!({}), cx);
                    self.fetch_rpc_into("_clip_stats", "clipboard.getStats", json!({}), cx);
                }
            }
            "textExpander:stateChanged" | "textExpander:ruleHit" => {
                if self.active_page == "text_expander" {
                    self.fetch_rpc_into("text_expander", "textExpander.getSettings", json!({}), cx);
                    self.fetch_rpc_into("_te_rules", "textExpander.listRules", json!({}), cx);
                }
            }
            "picasa_viewer:stateChanged" => {
                if self.active_page == "picasa_viewer" || self.active_page == "plugins" {
                    self.fetch_rpc_into("picasa", "picasaViewer.getStatus", json!({}), cx);
                }
            }
            "gesture:stateChanged"
            | "gesture:scopeRulesChanged"
            | "gesture.stateChanged"
            | "gesture.scopeRulesChanged" => {
                if self.active_page == "gesture" {
                    self.fetch_rpc_into("gesture", "gesture.getState", json!({}), cx);
                    self.fetch_rpc_into("_gesture_profiles", "gesture.getProfiles", json!({}), cx);
                    self.fetch_rpc_into("_gesture_scopes", "gesture.getScopeRules", json!({}), cx);
                }
            }
            "gesture:screenRecordCaptured" | "gesture.screenRecordCaptured" => {
                self.ui_flags.insert("gst_screen_recording".into(), false);
                let captured_code = payload
                    .get("code")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let captured_upper = captured_code.to_ascii_uppercase();
                let is_rocker = captured_upper.contains("LCLICK")
                    || captured_upper.contains("RCLICK")
                    || captured_upper.contains("MCLICK");
                self.ui_values.insert("gst_screen_record_captured".into(), payload);
                self.gesture_editor_open = true;
                self.toast_text = Some((
                    if is_rocker {
                        i18n::t_or_str(
                            "gesture.rocker.capturedToast",
                            "已捕获双键摇杆手势，已自动填入编辑器（保存启用后将自动开启摇杆支持）",
                            "Captured rocker gesture and filled it into the editor (rocker support auto-enables on save)",
                        )
                    } else {
                        i18n::t_or_str(
                            "",
                            "已捕获屏幕绘制的手势轨迹，已自动填入编辑器",
                            "Captured on-screen gesture stroke and filled it into the editor",
                        )
                    },
                    false,
                ));
                cx.notify();
            }
            "gesture:screenRecordCancelled" | "gesture.screenRecordCancelled" => {
                self.ui_flags.insert("gst_screen_recording".into(), false);
                let reason = payload.get("reason").and_then(Value::as_str).unwrap_or("cancelled");
                let msg = match reason {
                    "escape" => i18n::t_or_str(
                        "",
                        "已按 Esc 退出全屏手势录制",
                        "Exited fullscreen gesture recording via Esc",
                    ),
                    "timeout" => i18n::t_or_str(
                        "",
                        "屏幕手势录制超时已自动退出",
                        "On-screen gesture recording timed out",
                    ),
                    _ => i18n::t_or_str(
                        "",
                        "已取消屏幕手势录制",
                        "Cancelled on-screen gesture recording",
                    ),
                };
                self.toast_text = Some((msg, false));
                cx.notify();
            }
            "window:screenPicked" | "window.screenPicked" => {
                self.ui_flags.insert("screen_picking".into(), false);
                let target_tag = self
                    .ui_strings
                    .remove("screen_pick_target")
                    .or_else(|| match &self.active_modal {
                        Some(ActiveModal::WindowPicker { target_tag, .. }) => Some(target_tag.clone()),
                        _ => None,
                    });
                let proc_name = payload
                    .get("processName")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if proc_name.is_empty() || settings_modals::is_tools3000_suite_process(&proc_name) {
                    self.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "未选中有效外部软件窗口，请重新抓取或从列表选择",
                            "No valid external window was selected. Please pick again or choose from the list.",
                        ),
                        true,
                    ));
                    cx.notify();
                } else if let Some(tag) = target_tag {
                    if let Some(uri) = payload
                        .get("iconDataUri")
                        .or_else(|| payload.get("icon"))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        cache_process_icon_uri(&proc_name, uri);
                    }
                    self.ui_values
                        .insert(format!("picked_app_meta:{tag}"), payload);
                    self.apply_window_picker_selection(&tag, &proc_name, cx);
                    self.request_process_icons_for([proc_name], cx);
                } else {
                    self.toast_text = Some((
                        fmt_bilingual(
                            "已抓取目标进程：{{proc}}",
                            "Picked target process: {{proc}}",
                            &[("proc", proc_name.as_str())],
                        ),
                        false,
                    ));
                    cx.notify();
                }
            }
            "window:screenPickCancelled" | "window.screenPickCancelled" => {
                self.ui_flags.insert("screen_picking".into(), false);
                self.ui_strings.remove("screen_pick_target");
                let reason = payload.get("reason").and_then(Value::as_str).unwrap_or("cancelled");
                let msg = match reason {
                    "escape" => i18n::t_or_str(
                        "",
                        "已按 Esc 取消屏幕窗口抓取",
                        "Cancelled screen window picker via Esc",
                    ),
                    "right_click" => i18n::t_or_str(
                        "",
                        "已通过右键取消屏幕窗口抓取",
                        "Cancelled screen window picker via right-click",
                    ),
                    "timeout" => i18n::t_or_str(
                        "",
                        "屏幕窗口抓取超时已自动退出",
                        "Screen window picker timed out",
                    ),
                    "no_target" => i18n::t_or_str(
                        "",
                        "点击位置未检测到可匹配的外部软件窗口",
                        "No matchable external application window detected at that point",
                    ),
                    "hook_failed" => i18n::t_or_str(
                        "",
                        "无法启动系统屏幕抓窗钩子，请从运行窗口列表选择",
                        "Could not start the screen picker hook. Please select from the running windows list.",
                    ),
                    _ => i18n::t_or_str(
                        "",
                        "已取消屏幕窗口抓取",
                        "Cancelled screen window picker",
                    ),
                };
                self.toast_text = Some((msg, reason == "hook_failed" || reason == "no_target"));
                cx.notify();
            }
            "windowManager:stateChanged" | "windowManager:workspaceCaptured" => {
                if event == "windowManager:workspaceCaptured" {
                    let captured = payload.get("captured").and_then(Value::as_bool).unwrap_or(false);
                    if !captured {
                        self.toast_text = Some((
                            i18n::t_or_str(
                                "",
                                "已取消桌面工作区捕获",
                                "Cancelled desktop workspace capture",
                            ),
                            false,
                        ));
                        cx.notify();
                    } else {
                        let ws_opt = payload.get("workspace").filter(|v| v.is_object()).cloned();
                        let mut toast_msg = i18n::t_or_str(
                            "",
                            "已完成工作区桌面快照捕获",
                            "Workspace desktop snapshot captured",
                        );
                        if let Some(ws) = ws_opt {
                            let ws_id = ws
                                .get("id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let default_ws_name =
                                i18n::t_or_str("", "新工作区", "New Workspace");
                            let ws_name = ws
                                .get("name")
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(str::to_string)
                                .unwrap_or(default_ws_name);
                            let app_count = ws
                                .get("apps")
                                .and_then(Value::as_array)
                                .map(|a| a.len())
                                .unwrap_or(0);
                            // 乐观立即合入内存缓存，消除等待 RPC 往返的 0 个空白闪烁
                            let mut items: Vec<Value> = self
                                .domains
                                .get("window_manager")
                                .and_then(|d| {
                                    d.pointer("/settings/workspaces/items")
                                        .or_else(|| d.pointer("/workspaces/items"))
                                })
                                .and_then(Value::as_array)
                                .cloned()
                                .unwrap_or_default();
                            if !ws_id.is_empty() {
                                if let Some(pos) = items
                                    .iter()
                                    .position(|it| it.get("id").and_then(Value::as_str) == Some(ws_id.as_str()))
                                {
                                    items[pos] = ws;
                                } else {
                                    items.push(ws);
                                }
                                let dom = self
                                    .domains
                                    .entry("window_manager".to_string())
                                    .or_insert_with(|| json!({}));
                                write_dotted_value(dom, "settings.workspaces.items", json!(items));
                                // 自动展开刚捕获的工作区，便于用户立即核对窗口与改名
                                self.ui_strings.insert("wm_ws_editing_id".into(), ws_id);
                                self.ui_strings.insert("wm_ws_pending_edit_name".into(), ws_name.clone());
                            }
                            let app_count_s = app_count.to_string();
                            toast_msg = if app_count > 0 {
                                fmt_bilingual(
                                    "已捕获并保存工作区「{{name}}」（共 {{count}} 个窗口）",
                                    "Captured and saved workspace \"{{name}}\" ({{count}} windows)",
                                    &[("name", ws_name.as_str()), ("count", app_count_s.as_str())],
                                )
                            } else {
                                fmt_bilingual(
                                    "已保存工作区「{{name}}」（当前桌面暂无可捕获的外部应用窗口）",
                                    "Saved workspace \"{{name}}\" (no external desktop windows detected)",
                                    &[("name", ws_name.as_str())],
                                )
                            };
                        }
                        self.toast_text = Some((toast_msg, false));
                        self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                        self.fetch_rpc_into("_wm_stats", "windowManager.getRuntimeStats", json!({}), cx);
                        cx.notify();
                    }
                } else if self.active_page == "window_manager" || self.active_page == "performance" {
                    self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                    self.fetch_rpc_into("_wm_stats", "windowManager.getRuntimeStats", json!({}), cx);
                }
            }
            "keyboardRemapper:stateChanged" => {
                if self.active_page == "keyboard_remapper" {
                    self.fetch_rpc_into("keyboard_remapper", "keyboardRemapper.getSettings", json!({}), cx);
                }
            }
            "dialog:configChanged" => {
                if self.active_page == "dialog_enhancer" {
                    self.fetch_rpc_into("dialog", "dialog.getConfig", json!({}), cx);
                    self.fetch_rpc_into("_dlg_favs", "dialog.getFavorites", json!({}), cx);
                    self.fetch_rpc_into("_dlg_mems", "dialog.getAppMemories", json!({}), cx);
                    self.fetch_rpc_into("_dlg_black", "dialog.getBlacklist", json!({}), cx);
                }
            }
            "fileLocksmith:stateChanged" => {
                if self.active_page == "file_locksmith" {
                    self.fetch_rpc_into("file_locksmith", "system.getShellMenuConfig", json!({}), cx);
                }
            }
            "keycast:configChanged" => {
                if self.active_page == "keycast" {
                    self.fetch_rpc_into("keycast", "keycast.getSettings", json!({}), cx);
                }
            }
            "spotlight:stateChanged" => {
                if self.active_page == "spotlight" {
                    self.fetch_rpc_into("spotlight", "spotlight.getSettings", json!({}), cx);
                }
            }
            "screenAnnotator:stateChanged" => {
                if self.active_page == "spotlight" {
                    self.fetch_rpc_into("screenAnnotator", "screenAnnotator.getSettings", json!({}), cx);
                }
            }
            "remote:stateChanged" => {
                if self.active_page == "remote_boost" {
                    self.fetch_rpc_into("remote", "remote.getSettings", json!({}), cx);
                    self.fetch_rpc_into("_remote_state", "remote.getState", json!({}), cx);
                }
            }
            "search:settingsChanged" => {
                if matches!(self.active_page.as_str(), "search" | "hotkeys" | "performance") {
                    self.fetch_rpc_into("search", "search.getSettings", json!({}), cx);
                    self.fetch_rpc_into("_search_status", "search.getServiceStatus", json!({}), cx);
                }
            }
            "i18n:customPacksChanged" => {
                self.fetch_rpc_into("_custom_lang_packs", "i18n.listCustomPacks", json!({}), cx);
            }
            "appearance:changed" => {
                if let Some(sc) = payload.get("uiScale").and_then(Value::as_str) {
                    let norm = tools3000_design_tokens::ui_scale::normalize_ui_scale_pref(sc);
                    let dom = self
                        .domains
                        .entry("general".into())
                        .or_insert_with(|| json!({}));
                    write_dotted_value(dom, "uiScale", json!(norm));
                    crate::theme_bridge::apply_appearance_ui_scale_update(&norm, None, cx);
                    cx.notify();
                }
            }
            "ocr:settingsChanged" | "ocr.settingsChanged" | "ocr:statusChanged" => {
                if self.active_page == "ocr" {
                    self.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                    self.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                }
            }
            _ => {}
        }
    }

    // ── 本地 TodoStore 实时状态刷新与快速录入 ──────────────────────────────
    pub(super) fn refresh_todo_local_state(&mut self) {
        if let Ok(mut store) = TodoStore::open(TodoStore::default_data_dir()) {
            store.refresh_my_day_for_today(&today_iso_date());
            let c = store.smart_counts();
            self.todo_counts = (c.my_day, c.important, c.planned, c.completed);
        }
        self.todo_detected_ms_dbs = detect_microsoft_todo_local_dbs();
    }

    pub(super) fn quick_add_todo_task(&mut self, title: &str, cx: &mut Context<Self>) {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return;
        }
        match TodoStore::open(TodoStore::default_data_dir()) {
            Ok(mut store) => {
                let res = store.add_task(QuickAddParams {
                    title: trimmed.to_string(),
                    list_id: LIST_MY_DAY.to_string(),
                    in_my_day: true,
                    ..Default::default()
                });
                match res {
                    Ok(_) => {
                        self.refresh_todo_local_state();
                        self.toast_text = Some((
                            fmt_bilingual(
                                "已添加至「我的一天」：{{title}}",
                                "Added to My Day: {{title}}",
                                &[("title", trimmed)],
                            ),
                            false,
                        ));
                    }
                    Err(e) => {
                        let es = e.to_string();
                        self.toast_text = Some((
                            fmt_bilingual(
                                "写入待办失败：{{err}}",
                                "Failed to save task: {{err}}",
                                &[("err", es.as_str())],
                            ),
                            true,
                        ));
                    }
                }
            }
            Err(e) => {
                let es = e.to_string();
                self.toast_text = Some((
                    fmt_bilingual(
                        "无法打开待办存储：{{err}}",
                        "Failed to open To Do storage: {{err}}",
                        &[("err", es.as_str())],
                    ),
                    true,
                ));
            }
        }
        cx.notify();
    }

    pub(super) fn import_ms_todo_local_db(&mut self, idx: usize, cx: &mut Context<Self>) {
        let Some(db) = self.todo_detected_ms_dbs.get(idx).cloned() else {
            return;
        };
        match TodoStore::open(TodoStore::default_data_dir()) {
            Ok(mut store) => match import_from_microsoft_todo_sqlite(&mut store, &db.path) {
                Ok(summary) => {
                    let lists_s = summary.lists_imported.to_string();
                    let tasks_s = summary.tasks_imported.to_string();
                    let steps_s = summary.steps_imported.to_string();
                    let skip_s = summary.skipped_duplicates.to_string();
                    let msg = fmt_bilingual(
                        "从 {{account}} 导入完成：新增 {{lists}} 个清单、{{tasks}} 条任务、{{steps}} 个子步骤（跳过 {{skipped}} 条重复）",
                        "Imported from {{account}}: {{lists}} lists, {{tasks}} tasks, {{steps}} steps ({{skipped}} duplicates skipped)",
                        &[
                            ("account", db.account_hint.as_str()),
                            ("lists", lists_s.as_str()),
                            ("tasks", tasks_s.as_str()),
                            ("steps", steps_s.as_str()),
                            ("skipped", skip_s.as_str()),
                        ],
                    );
                    self.todo_last_import_summary = Some(msg.clone());
                    self.toast_text = Some((msg, false));
                    self.refresh_todo_local_state();
                }
                Err(e) => {
                    let es = e.to_string();
                    self.toast_text = Some((
                        fmt_bilingual(
                            "导入 Microsoft To Do 本地库失败：{{err}}",
                            "Failed to import Microsoft To Do database: {{err}}",
                            &[("err", es.as_str())],
                        ),
                        true,
                    ));
                }
            },
            Err(e) => {
                let es = e.to_string();
                self.toast_text = Some((
                    fmt_bilingual(
                        "无法打开本地待办存储：{{err}}",
                        "Failed to open local To Do storage: {{err}}",
                        &[("err", es.as_str())],
                    ),
                    true,
                ));
            }
        }
        cx.notify();
    }

    pub(super) fn browse_and_import_todo_file(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "请从 Tools3000.exe 主程序打开以调用系统文件选择框导入",
                    "Please open from Tools3000.exe to use the system file picker for import",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        self.todo_importing = true;
        let q = self.pending_action_results.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", "todo.browseImportFile", json!({}), move |val| {
            if let Ok(mut g) = q.lock() {
                g.push(("_todo_import_file".to_string(), val));
            }
            dirty.store(true, Ordering::Release);
        });
        cx.notify();
    }

    // ── 全站进程真实彩色图标轻量异步预取器（去重 + 负缓存 + <=64 项分批） ──

    /// 按需异步拉取一批进程名的真实系统软件图标（命中 LRU 缓存、已查过无图标或正在查询中的进程一律跳过）
    pub(super) fn request_process_icons_for(
        &mut self,
        raw_names: impl IntoIterator<Item = String>,
        _cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            return;
        }
        let batches = plan_process_icon_batches(
            raw_names,
            &self.proc_icon_queried,
            &self.proc_icon_inflight,
            |norm| get_cached_process_icon(norm).is_some(),
        );
        for batch in batches {
            for norm in &batch {
                self.proc_icon_inflight.insert(norm.clone());
            }
            let queried_batch = batch.clone();
            let q = self.pending_domain_updates.clone();
            let dirty = self.async_dirty.clone();
            call_rpc(
                "settings",
                "system.getProcessIcons",
                json!({ "processNames": batch }),
                move |resp| {
                    let envelope = json!({
                        "queried": queried_batch,
                        "icons": resp.get("icons").cloned().unwrap_or_else(|| json!({})),
                    });
                    if let Ok(mut g) = q.lock() {
                        g.push(("_proc_icons".to_string(), envelope));
                    }
                    dirty.store(true, Ordering::Release);
                },
            );
        }
    }

    /// 收集当前全站已加载配置与当前页面中涉及的所有进程名，增量批量预取软件图标
    pub(super) fn prefetch_process_icons_for_current_state(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let mut names: Vec<String> = Vec::new();

        // 1. 快捷键全局排除 + 单条热键按应用避让
        names.extend(self.global_exclusions.iter().cloned());
        for apps in self.per_hotkey_exclusions.values() {
            names.extend(apps.iter().cloned());
        }

        // 2. 鼠标手势：作用域规则（专属应用 / 免打扰禁用）+ 内置专业 CAD/3D 避让名单
        for rule in &self.gesture_scope_rules {
            if let Some(p) = rule.get("processName").and_then(Value::as_str) {
                names.push(p.to_string());
            }
        }
        if let Some(arr) = self
            .domains
            .get("gesture")
            .and_then(|d| d.get("proRightClickPresetApps"))
            .and_then(Value::as_array)
        {
            for app in arr {
                if let Some(p) = app.get("processName").and_then(Value::as_str) {
                    names.push(p.to_string());
                }
            }
        }

        // 3. 窗口管理：SnapZones 与 AltDrag 排除名单
        if let Some(wm) = self.domains.get("window_manager") {
            collect_known_process_names_from_json_value(
                wm.pointer("/settings/snapZones/excludedApps")
                    .or_else(|| wm.pointer("/snapZones/excludedApps")),
                &mut names,
            );
            collect_known_process_names_from_json_value(
                wm.pointer("/settings/altDrag/excludedApps")
                    .or_else(|| wm.pointer("/altDrag/excludedApps")),
                &mut names,
            );
        }

        // 4. 键盘映射：排除应用 + 分应用配置集
        if let Some(rm) = self.domains.get("keyboard_remapper") {
            collect_known_process_names_from_json_value(rm.get("excludedApps"), &mut names);
            if let Some(profs) = rm.get("appProfiles").and_then(Value::as_array) {
                for p in profs {
                    if let Some(pn) = p.get("processName").and_then(Value::as_str) {
                        names.push(pn.to_string());
                    }
                }
            }
        }

        // 5. 剪贴板隐私排除（同时支持逗号串与数组）
        if let Some(clip) = self.domains.get("clipboard") {
            collect_known_process_names_from_json_value(clip.get("excludedApps"), &mut names);
        }

        // 6. 快捷短语：自定义排除进程 + 内置 11 个敏感进程
        if let Some(te) = self.domains.get("text_expander") {
            collect_known_process_names_from_json_value(te.get("excludedProcesses"), &mut names);
            collect_known_process_names_from_json_value(
                te.get("sensitiveProcesses")
                    .or_else(|| te.get("builtinSensitiveProcesses")),
                &mut names,
            );
        }
        if self.active_page == "text_expander" {
            for proc_n in [
                "keepass.exe",
                "keepassxc.exe",
                "1password.exe",
                "bitwarden.exe",
                "enpass.exe",
                "lastpass.exe",
                "roboform.exe",
                "dashlane.exe",
                "mstsc.exe",
                "credentialuibroker.exe",
                "consent.exe",
            ] {
                names.push(proc_n.to_string());
            }
        }

        // 7. 对话框助手：黑名单 + 应用路径记忆
        names.extend(self.dialog_blacklist.iter().cloned());
        for mem in &self.dialog_app_memories {
            if let Some(p) = mem
                .get("processName")
                .or_else(|| mem.get("appName"))
                .and_then(Value::as_str)
            {
                names.push(p.to_string());
            }
        }

        // 8. 触发角排除应用（若后端返回）
        if let Some(hc) = self.domains.get("hotcorner") {
            collect_known_process_names_from_json_value(
                hc.get("excludedApps").or_else(|| hc.get("excludedProcesses")),
                &mut names,
            );
        }

        // 9. 远控增强：受管远控客户端列表
        if let Some(rem) = self.domains.get("remote") {
            collect_known_process_names_from_json_value(rem.get("targetProcesses"), &mut names);
        }

        // 10. 截图历史来源应用 & 当前运行中窗口列表
        for item in &self.history_items {
            if let Some(app) = item.get("sourceApp").and_then(Value::as_str) {
                names.push(app.to_string());
            }
        }
        for w in &self.open_windows {
            if let Some(p) = w.get("processName").and_then(Value::as_str) {
                names.push(p.to_string());
            }
        }

        self.request_process_icons_for(names, cx);
    }

    /// 反馈弹窗表单态单点 Ctrl+V 贴图执行器（由顶层 intercept_keystrokes 在确认无纯文本后调用）
    fn trigger_feedback_clipboard_image_paste(&mut self, cx: &mut Context<Self>) {
        let cur_count = count_feedback_screenshots_from_strings(&self.ui_strings);
        if cur_count >= 5 {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "已附满 5 张截图，请先移除不需要的图片后再添加",
                    "Maximum of 5 screenshots reached; remove one before adding another",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "独立预览模式无法读取系统剪贴板图片",
                    "Cannot read system clipboard image in standalone preview mode",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        self.fetch_rpc_into("__fb_clip_img", "feedback.readClipboardImage", json!({}), cx);
    }

    // ── 异步 IPC 数据拉取与回包消费 ────────────────────────────────────────
    pub(super) fn notify_async_dirty(&self) {
        self.async_dirty.store(true, Ordering::Release);
    }

    pub(super) fn fetch_rpc_into(
        &self,
        domain_key: &'static str,
        rpc_method: &'static str,
        payload: Value,
        _cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            return;
        }
        let q = self.pending_domain_updates.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", rpc_method, payload, move |val| {
            if let Ok(mut g) = q.lock() {
                g.push((domain_key.to_string(), val));
            }
            dirty.store(true, Ordering::Release);
        });
    }

    pub(super) fn bootstrap_from_ipc(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
        self.fetch_rpc_into("_autostart", "autoStart.get", json!({}), cx);
        self.fetch_rpc_into("_plugins", "plugins.getAll", json!({}), cx);
        self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
        self.fetch_rpc_into("_system_info", "app.getSystemInfo", json!({}), cx);
        self.fetch_rpc_into("_update_state", "app.getUpdateState", json!({}), cx);
        self.fetch_rpc_into("_view_mode", "config.get", json!({ "key": "/settings/viewMode" }), cx);
        self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
        self.fetch_rpc_into("_changelog_state", "app.getChangelogState", json!({}), cx);
        self.fetch_rpc_into("_onboarding_done", "config.get", json!({ "key": "/app/onboardingCompleted" }), cx);
        self.fetch_rpc_into("_stats_layout_pref", "config.get", json!({ "key": "/stats/keyboardLayout" }), cx);
        self.fetch_rpc_into("_stats_palette_pref", "config.get", json!({ "key": "/stats/heatmapPalette" }), cx);
    }

    pub(super) fn fetch_domain_for_page(&self, page: &str, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        match page {
            "general" => {
                self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
                self.fetch_rpc_into("_autostart", "autoStart.get", json!({}), cx);
                self.fetch_rpc_into("_system_info", "app.getSystemInfo", json!({}), cx);
                self.fetch_rpc_into("_file_manager", "general.getFileManagerConfig", json!({}), cx);
                self.fetch_rpc_into("_backup_settings", "backup.getSettings", json!({}), cx);
                self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
                self.fetch_rpc_into("_privacy_ping", "general.getPrivacyPingPreview", json!({}), cx);
                self.fetch_rpc_into("_custom_lang_packs", "i18n.listCustomPacks", json!({}), cx);
            }
            "plugins" => {
                self.fetch_rpc_into("_plugins", "plugins.getAll", json!({}), cx);
                self.fetch_rpc_into("_quicklook", "quicklook.getSettings", json!({}), cx);
            }
            "hotkeys" => {
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
                self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
                self.fetch_rpc_into("capture", "capture.getSettings", json!({}), cx);
                self.fetch_rpc_into("search", "search.getSettings", json!({}), cx);
            }
            "workflows" => {
                self.fetch_rpc_into("_workflows", "workflow.getAll", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "todo" => {
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "capture" => {
                self.fetch_rpc_into("capture", "capture.getSettings", json!({}), cx);
                self.fetch_rpc_into("recording", "recording.getSettings", json!({}), cx);
                self.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                self.fetch_rpc_into("_rec_caps", "recording.getCapabilities", json!({}), cx);
                self.fetch_rpc_into("_pin_groups", "capture.pinGroupControl", json!({}), cx);
                self.fetch_rpc_into("_saved_regions", "capture.getRegionHistory", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "history" => {
                self.fetch_rpc_into("_history", "history.getAll", json!({ "includeThumbnails": true }), cx);
            }
            "ocr" => {
                self.fetch_rpc_into("ocr", "ocr.getSettings", json!({}), cx);
                self.fetch_rpc_into("_ocr_status", "ocr.getStatus", json!({}), cx);
                self.fetch_rpc_into("translate", "translate.getSettings", json!({}), cx);
                self.fetch_rpc_into("_inpaint_status", "capture.getInpaintModelStatus", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "clipboard" => {
                self.fetch_rpc_into("clipboard", "clipboard.getSettings", json!({}), cx);
                self.fetch_rpc_into("_clip_stats", "clipboard.getStats", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "gesture" => {
                self.fetch_rpc_into("gesture", "gesture.getState", json!({}), cx);
                self.fetch_rpc_into("_gesture_profiles", "gesture.getProfiles", json!({}), cx);
                self.fetch_rpc_into("_gesture_scopes", "gesture.getScopeRules", json!({}), cx);
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                self.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
                self.fetch_rpc_into("_workflows", "workflow.getAll", json!({}), cx);
            }
            "hotcorner" => {
                self.fetch_rpc_into("hotcorner", "hotcorner.getSettings", json!({}), cx);
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                self.fetch_rpc_into("_workflows", "workflow.getAll", json!({}), cx);
            }
            "text_expander" => {
                self.fetch_rpc_into("text_expander", "textExpander.getSettings", json!({}), cx);
                self.fetch_rpc_into("_te_rules", "textExpander.listRules", json!({}), cx);
            }
            "window_manager" => {
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                self.fetch_rpc_into("_wm_stats", "windowManager.getRuntimeStats", json!({}), cx);
                self.fetch_rpc_into("_wm_monitors", "windowManager.getMonitors", json!({}), cx);
                self.fetch_rpc_into("_wm_vdesktops", "windowManager.getVirtualDesktops", json!({}), cx);
                self.fetch_rpc_into("_wm_audit", "windowManager.auditBindings", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "keyboard_remapper" => {
                self.fetch_rpc_into("keyboard_remapper", "keyboardRemapper.getSettings", json!({}), cx);
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                self.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                self.fetch_rpc_into("_workflows", "workflow.getAll", json!({}), cx);
            }
            "search" => {
                // 严格遵守 DEMAND_START 铁律：只做只读配置与状态观测，绝不调用 search.warmup
                self.fetch_rpc_into("search", "search.getSettings", json!({}), cx);
                self.fetch_rpc_into("_search_status", "search.getServiceStatus", json!({}), cx);
                self.fetch_rpc_into("_search_drives", "search.getDrives", json!({}), cx);
                self.fetch_rpc_into("_search_cli", "search.getExternalCliInfo", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "dialog_enhancer" => {
                self.fetch_rpc_into("dialog", "dialog.getConfig", json!({}), cx);
                self.fetch_rpc_into("_dlg_favs", "dialog.getFavorites", json!({}), cx);
                self.fetch_rpc_into("_dlg_mems", "dialog.getAppMemories", json!({}), cx);
                self.fetch_rpc_into("_dlg_black", "dialog.getBlacklist", json!({}), cx);
            }
            "file_locksmith" => {
                self.fetch_rpc_into("file_locksmith", "system.getShellMenuConfig", json!({}), cx);
            }
            "picasa_viewer" => {
                self.fetch_rpc_into("picasa", "picasaViewer.getStatus", json!({}), cx);
            }
            "keycast" => {
                self.fetch_rpc_into("keycast", "keycast.getSettings", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "spotlight" => {
                self.fetch_rpc_into("spotlight", "spotlight.getSettings", json!({}), cx);
                self.fetch_rpc_into("screenAnnotator", "screenAnnotator.getSettings", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "remote_boost" => {
                self.fetch_rpc_into("remote", "remote.getSettings", json!({}), cx);
                self.fetch_rpc_into("_remote_state", "remote.getState", json!({}), cx);
            }
            "stats" => {
                self.fetch_rpc_into("_stats_today", "stats.getToday", json!({}), cx);
                let days = match self.stats_range {
                    "year" => 366,
                    "month" | "30d" => 31,
                    _ => 7,
                };
                self.fetch_rpc_into("_stats_history", "stats.getHistory", json!({ "days": days }), cx);
                self.fetch_rpc_into("_stats_total", "stats.getTotal", json!({}), cx);
                self.fetch_rpc_into("_stats_locks", "stats.getKeyboardLockStates", json!({}), cx);
            }
            "performance" => {
                self.fetch_rpc_into("_perf_profile", "perf.getResourceProfile", json!({}), cx);
                self.fetch_rpc_into("_perf_metrics", "perf.getMetrics", json!({}), cx);
                self.fetch_rpc_into("general", "general.getSettings", json!({}), cx);
                self.fetch_rpc_into("search", "search.getSettings", json!({}), cx);
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                self.fetch_rpc_into("_wm_stats", "windowManager.getRuntimeStats", json!({}), cx);
            }
            "about" => {
                self.fetch_rpc_into("_system_info", "app.getSystemInfo", json!({}), cx);
                self.fetch_rpc_into("_update_state", "app.getUpdateState", json!({}), cx);
                self.fetch_rpc_into("_privacy_ping", "general.getPrivacyPingPreview", json!({}), cx);
            }
            _ => {}
        }
    }
}

/// 规范化进程名用于 `system.getProcessIcons` 预取去重与负缓存（过滤通配符/正则与空串）
pub(super) fn normalize_process_icon_lookup_name(raw: &str) -> Option<String> {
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
pub(super) fn collect_known_process_names_from_json_value(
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
pub(super) fn plan_process_icon_batches(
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

/// 统计当前反馈弹窗已附加截图数量（与 settings_modals.rs 的 `fb_screenshots_json` / `fb_screenshot_uri` 协议对齐）
fn count_feedback_screenshots_from_strings(ui_strings: &HashMap<String, String>) -> usize {
    if let Some(raw_json) = ui_strings
        .get("fb_screenshots_json")
        .map(String::as_str)
        .filter(|s| !s.trim().is_empty())
    {
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(raw_json) {
            return arr
                .iter()
                .filter(|item| {
                    item.get("dataUri")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.trim().is_empty())
                })
                .count()
                .min(5);
        }
    }
    if ui_strings
        .get("fb_screenshot_uri")
        .is_some_and(|s| !s.trim().is_empty())
    {
        1
    } else {
        0
    }
}

/// 解析 C++ stats.getHistory 返回的 JSON Object (`{ "YYYY-MM-DD": DailyStats }`) 为按日期升序数组
pub(super) fn parse_stats_history_value(v: &Value) -> Vec<Value> {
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
    pub(super) fn drain_async_queues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let updates: Vec<(String, Value)> = self
            .pending_domain_updates
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default();

        let mut should_prefetch_proc_icons = false;

        for (k, v) in updates {
            if k != "_proc_icons" {
                should_prefetch_proc_icons = true;
            }
            match k.as_str() {
                "_proc_icons" => {
                    if let Some(arr) = v.get("queried").and_then(Value::as_array) {
                        for item in arr {
                            if let Some(norm) = item.as_str() {
                                self.proc_icon_inflight.remove(norm);
                                self.proc_icon_queried.insert(norm.to_string());
                            }
                        }
                    }
                    if let Some(icons_map) = v.get("icons").and_then(Value::as_object) {
                        for (proc_name, uri_val) in icons_map {
                            if let Some(uri) = uri_val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                                cache_process_icon_uri(proc_name, uri);
                            }
                        }
                    }
                }
                "_autostart" => {
                    if let Some(en) = v.get("enabled").and_then(Value::as_bool) {
                        let dom = self.domains.entry("general".to_string()).or_insert_with(|| json!({}));
                        write_dotted_value(dom, "autoStart", json!(en));
                    }
                }
                "_view_mode" => {
                    let raw = v
                        .as_str()
                        .or_else(|| v.get("value").and_then(Value::as_str))
                        .unwrap_or("");
                    if !raw.is_empty() {
                        self.view_mode = SettingsViewMode::from_str(raw);
                        self.advanced_expanded = matches!(self.view_mode, SettingsViewMode::Advanced);
                    }
                }
                "_plugins" => {
                    if let Some(arr) = v.as_array() {
                        let mut next_active = HashSet::new();
                        let mut restart_any = false;
                        for item in arr {
                            if let Some(id) = item.get("id").and_then(Value::as_str) {
                                let norm = normalize_plugin_id(id);
                                if item.get("enabled").and_then(Value::as_bool).unwrap_or(false) {
                                    next_active.insert(norm);
                                }
                            }
                            if item.get("restartRequired").and_then(Value::as_bool).unwrap_or(false) {
                                restart_any = true;
                            }
                        }
                        self.active_plugins = next_active;
                        self.plugins_catalog = arr.clone();
                        self.plugins_restart_required = restart_any;
                    }
                }
                "_quicklook" => {
                    if let Some(ad) = v.get("adapters") {
                        self.quicklook_adapters = ad.clone();
                    }
                }
                "_hotkeys" => {
                    if let Some(arr) = v.as_array() {
                        let mut hk_map = serde_json::Map::new();
                        self.hotkey_conflicts.clear();
                        for item in arr {
                            if let Some(name) = item.get("name").and_then(Value::as_str) {
                                let sc = item.get("shortcut").and_then(Value::as_str).unwrap_or("");
                                hk_map.insert(name.to_string(), json!(sc));
                                if item.get("conflict").and_then(Value::as_bool).unwrap_or(false) {
                                    let with = item
                                        .get("conflictWith")
                                        .and_then(Value::as_str)
                                        .map(str::to_string)
                                        .unwrap_or_else(|| {
                                            i18n::t_or_str(
                                                "",
                                                "其他程序快捷键冲突",
                                                "Conflicts with another app shortcut",
                                            )
                                        });
                                    self.hotkey_conflicts.insert(name.to_string(), with);
                                }
                            }
                        }
                        self.domains.insert("hotkeys".to_string(), Value::Object(hk_map));
                        self.hotkeys_list = arr.clone();
                    }
                }
                "_hotkey_exclusions" => {
                    if let Some(arr) = v
                        .get("globalApps")
                        .or_else(|| v.get("global"))
                        .and_then(Value::as_array)
                    {
                        self.global_exclusions = arr
                            .iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect();
                    }
                    if let Some(per_obj) = v
                        .get("perHotkey")
                        .or_else(|| v.get("hotkeys"))
                        .and_then(Value::as_object)
                    {
                        self.per_hotkey_exclusions.clear();
                        for (hk_k, apps_v) in per_obj {
                            if let Some(arr) = apps_v.as_array() {
                                let list: Vec<String> = arr
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .map(String::from)
                                    .collect();
                                self.per_hotkey_exclusions.insert(hk_k.clone(), list);
                            }
                        }
                    }
                    if let Some(fs_arr) = v.get("fullscreenExempt").and_then(Value::as_array) {
                        self.ui_values
                            .insert("_hk_fullscreen_exempt".into(), Value::Array(fs_arr.clone()));
                    }
                }
                "_changelog_state" => {
                    self.changelog_state = v.clone();
                    if !self.startup_gate_checked
                        && self.active_modal.is_none()
                        && v.get("shouldShow").and_then(Value::as_bool).unwrap_or(false)
                    {
                        self.startup_gate_checked = true;
                        self.active_modal = Some(ActiveModal::WhatsNew);
                    }
                }
                "_onboarding_done" => {
                    let done = v
                        .get("value")
                        .and_then(Value::as_bool)
                        .or_else(|| v.as_bool())
                        .unwrap_or(true);
                    if !done && !self.startup_gate_checked && self.active_modal.is_none() {
                        self.startup_gate_checked = true;
                        self.open_onboarding_modal(cx);
                    }
                }
                "_stats_layout_pref" => {
                    let lv = v
                        .get("value")
                        .and_then(Value::as_str)
                        .or_else(|| v.as_str())
                        .unwrap_or("");
                    match lv {
                        "104" => self.stats_layout = "104",
                        "87" => self.stats_layout = "87",
                        "60" => self.stats_layout = "60",
                        _ => {}
                    }
                }
                "_stats_palette_pref" => {
                    let pv = v
                        .get("value")
                        .and_then(Value::as_str)
                        .or_else(|| v.as_str())
                        .unwrap_or("");
                    match pv {
                        "theme" => self.stats_heatmap_palette = "theme",
                        "nebula" => self.stats_heatmap_palette = "nebula",
                        "thermal" => self.stats_heatmap_palette = "thermal",
                        _ => {}
                    }
                }
                "_custom_lang_packs" => {
                    let arr = v
                        .get("packs")
                        .or_else(|| v.get("items"))
                        .and_then(Value::as_array)
                        .or_else(|| v.as_array());
                    if let Some(list) = arr {
                        self.custom_lang_packs = list.clone();
                    }
                }
                "_wm_monitors" => {
                    self.ui_values.insert("wm_monitors".into(), v);
                }
                "_wm_vdesktops" => {
                    self.ui_values.insert("wm_vdesktops".into(), v);
                }
                "_wm_audit" => {
                    self.ui_values.insert("wm_audit".into(), v);
                }
                "_file_manager" => {
                    self.file_manager_config = v;
                }
                "_backup_settings" => {
                    self.on_backup_settings_received(v, window, cx);
                }
                "_backup_snapshots" => {
                    if v.get("success").and_then(Value::as_bool).unwrap_or(true) {
                        if let Some(arr) = v.get("snapshots").and_then(Value::as_array) {
                            self.backup_snapshots = arr.clone();
                        }
                    }
                }
                sync_tag @ ("__bak_save_then_run"
                | "__bak_save_then_sync_auto"
                | "__bak_save_then_sync_push"
                | "__bak_save_then_sync_pull"
                | "_backup_sync_status") => {
                    let _ = self.handle_backup_sync_rpc_result(sync_tag, &v, cx);
                }
                "_workflows" => {
                    if let Some(arr) = v.get("items").and_then(Value::as_array) {
                        self.workflows_catalog = arr.clone();
                    }
                }
                "_wf_dry_run" => {
                    self.ui_flags.insert("wf_dry_run_loading".into(), false);
                    self.ui_values.insert("wf_dry_run_result".into(), v);
                }
                "_pin_groups" => {
                    self.pin_group_state = v;
                }
                "_saved_regions" => {
                    let arr = v
                        .get("regions")
                        .or_else(|| v.get("items"))
                        .and_then(Value::as_array)
                        .or_else(|| v.as_array());
                    if let Some(list) = arr {
                        self.saved_regions = list.clone();
                    }
                }
                "_rec_caps" => {
                    self.rec_capabilities = v;
                }
                "_history" => {
                    if let Some(arr) = v.as_array() {
                        self.history_items = arr.clone();
                    } else if let Some(arr) = v.get("items").and_then(Value::as_array) {
                        self.history_items = arr.clone();
                    }
                }
                "_ocr_status" => {
                    self.ocr_status = v;
                }
                "_inpaint_status" => {
                    self.inpaint_status = v;
                }
                "_clip_stats" => {
                    self.clipboard_stats = v;
                }
                "_gesture_profiles" => {
                    if let Some(arr) = v.as_array() {
                        self.gesture_profiles = arr.clone();
                    }
                }
                "_gesture_scopes" => {
                    let arr = v.as_array().or_else(|| v.get("rules").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.gesture_scope_rules = list.clone();
                    }
                }
                "_te_rules" => {
                    let arr = v.as_array().or_else(|| v.get("rules").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.te_rules = list.clone();
                    }
                }
                "_wm_stats" => {
                    self.wm_running = v.get("running").and_then(Value::as_bool).unwrap_or(false);
                    self.wm_pid = v.get("pid").and_then(Value::as_i64).unwrap_or(0);
                    self.wm_ram_mb = v
                        .get("workingSetBytes")
                        .and_then(Value::as_f64)
                        .map(|b| b / 1_048_576.0)
                        .or_else(|| v.get("workingSetMb").and_then(Value::as_f64))
                        .unwrap_or(0.0);
                }
                "_open_windows" => {
                    let arr = v
                        .as_array()
                        .or_else(|| v.get("windows").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.open_windows = list.clone();
                    }
                }
                "_search_status" => {
                    self.search_service_status = v;
                }
                "_search_drives" => {
                    if let Some(arr) = v.as_array() {
                        self.search_drives = arr.clone();
                    }
                }
                "_search_cli" => {
                    self.search_cli_info = v;
                }
                "_dlg_favs" => {
                    let arr = v.as_array().or_else(|| v.get("favorites").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.dialog_favorites = list.clone();
                    }
                }
                "_dlg_mems" => {
                    let arr = v.as_array().or_else(|| v.get("memories").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.dialog_app_memories = list.clone();
                    }
                }
                "_dlg_black" => {
                    let arr = v.as_array().or_else(|| v.get("blacklist").and_then(Value::as_array));
                    if let Some(list) = arr {
                        self.dialog_blacklist = list
                            .iter()
                            .filter_map(Value::as_str)
                            .map(String::from)
                            .collect();
                    }
                }
                "_remote_state" => {
                    self.remote_state = v;
                }
                "_stats_today" => {
                    self.stats_today = v;
                }
                "_stats_history" => {
                    self.stats_history = parse_stats_history_value(&v);
                }
                "_stats_total" => {
                    self.stats_total = v;
                }
                "_stats_locks" => {
                    self.stats_lock_states = v;
                }
                "_perf_profile" => {
                    self.perf_profile = v;
                }
                "_perf_metrics" => {
                    self.perf_metrics = v;
                }
                "_system_info" => {
                    self.system_info = v;
                }
                "_update_state" => {
                    self.update_state = v;
                }
                "_privacy_ping" => {
                    self.privacy_ping_preview = v;
                }
                other => {
                    // 常规分域配置同步与派生状态联动
                    if other == "general" {
                        if let Some(el) = v.get("elevated").and_then(Value::as_bool) {
                            self.elevated = el;
                        }
                        let mut appearance_dirty = false;
                        if let Some(th) = v.get("theme").and_then(Value::as_str) {
                            if th != self.theme_mode {
                                self.theme_mode = th.to_string();
                                let resolved_dark = match th {
                                    "dark" => true,
                                    "light" => false,
                                    _ => detect_system_dark_mode(),
                                };
                                if resolved_dark != self.dark {
                                    self.dark = resolved_dark;
                                    appearance_dirty = true;
                                }
                            }
                        }
                        if let Some(ac) = v.get("accentColor").and_then(Value::as_str) {
                            let canonical = normalize_accent_id(ac);
                            if !ac.is_empty() && canonical != self.accent {
                                self.accent = canonical.to_string();
                                appearance_dirty = true;
                            }
                        }
                        if let Some(mat_str) = v.get("surfaceMaterial").and_then(Value::as_str) {
                            let mat = SurfaceMaterial::from_id(mat_str);
                            if mat != self.surface_material {
                                self.surface_material = mat;
                                set_current_surface_material(mat);
                                appearance_dirty = true;
                            }
                        }
                        if let Some(sc) = v.get("uiScale").and_then(Value::as_str) {
                            let norm = tools3000_design_tokens::ui_scale::normalize_ui_scale_pref(sc);
                            if norm != crate::typography::current_ui_scale_pref() {
                                crate::typography::set_ui_scale_pref(&norm);
                                appearance_dirty = true;
                            }
                        }
                        if appearance_dirty {
                            apply_gpui_theme(self.dark, &self.accent, Some(window), cx);
                        }
                        if let Some(lg) = v.get("language").and_then(Value::as_str) {
                            self.lang = lg.to_string();
                            let resolved = v.get("resolvedLanguage").and_then(Value::as_str);
                            let pack_id = v.get("activeCustomPackId").and_then(Value::as_str);
                            let is_rtl_flag = v.get("isRtl").and_then(Value::as_bool);
                            if crate::i18n::set_locale_state(lg, resolved, is_rtl_flag, pack_id, None) {
                                sync_theme_font_for_current_locale(cx);
                                self.refresh_localized_placeholders(window, cx);
                            }
                        }
                    } else if other == "window_manager" {
                        if let Some(en) = v.get("enabled").and_then(Value::as_bool) {
                            self.wm_enabled = en;
                        }
                        if let Some(run) = v.get("running").and_then(Value::as_bool) {
                            self.wm_running = run;
                        }
                        if let Some(aid) = v
                            .pointer("/settings/snapZones/activeLayoutId")
                            .or_else(|| v.pointer("/snapZones/activeLayoutId"))
                            .and_then(Value::as_str)
                        {
                            if !aid.is_empty() {
                                self.selected_snap_layout_id = aid.to_string();
                            }
                        }
                    } else if other == "keycast" {
                        if let Some(pos) = v.get("position").and_then(Value::as_str) {
                            if !pos.is_empty() {
                                self.keycast_position = pos.to_string();
                            }
                        }
                    } else if other == "gesture" {
                        self.gesture_state_synced_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis() as u64)
                            .unwrap_or(0);
                    }
                    self.domains.insert(other.to_string(), v);
                }
            }
        }

        // 处理异步交互动作结果（文件选择框、反馈提交、配置回滚等）
        let actions: Vec<(String, Value)> = self
            .pending_action_results
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default();

        for (tag, val) in actions {
            if tag == "_todo_import_file" {
                self.todo_importing = false;
                let path_opt = val
                    .get("path")
                    .and_then(Value::as_str)
                    .or_else(|| val.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(p) = path_opt {
                    match TodoStore::open(TodoStore::default_data_dir()) {
                        Ok(mut store) => match import_from_file(&mut store, std::path::Path::new(&p)) {
                            Ok(summary) => {
                                let lists_s = summary.lists_imported.to_string();
                                let tasks_s = summary.tasks_imported.to_string();
                                let steps_s = summary.steps_imported.to_string();
                                let skip_s = summary.skipped_duplicates.to_string();
                                let msg = fmt_bilingual(
                                    "文件导入成功：新增 {{lists}} 个清单、{{tasks}} 条任务、{{steps}} 个子步骤（跳过 {{skipped}} 条重复）",
                                    "File imported: {{lists}} lists, {{tasks}} tasks, {{steps}} steps ({{skipped}} duplicates skipped)",
                                    &[
                                        ("lists", lists_s.as_str()),
                                        ("tasks", tasks_s.as_str()),
                                        ("steps", steps_s.as_str()),
                                        ("skipped", skip_s.as_str()),
                                    ],
                                );
                                self.todo_last_import_summary = Some(msg.clone());
                                self.toast_text = Some((msg, false));
                                self.refresh_todo_local_state();
                            }
                            Err(e) => {
                                let es = e.to_string();
                                self.toast_text = Some((
                                    fmt_bilingual(
                                        "解析导入文件失败：{{err}}",
                                        "Failed to parse import file: {{err}}",
                                        &[("err", es.as_str())],
                                    ),
                                    true,
                                ));
                            }
                        },
                        Err(e) => {
                            let es = e.to_string();
                            self.toast_text = Some((
                                fmt_bilingual(
                                    "无法打开待办存储：{{err}}",
                                    "Failed to open To Do storage: {{err}}",
                                    &[("err", es.as_str())],
                                ),
                                true,
                            ));
                        }
                    }
                }
            } else if matches!(
                tag.as_str(),
                "_backup_export_local"
                    | "_backup_inspect_local"
                    | "_backup_import_local"
                    | "_backup_now_done"
                    | "_backup_sync_done"
            ) {
                self.handle_backup_async_action(&tag, &val, window, cx);
            } else if tag == "_backup_browse_folder" {
                if let Some(p) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    let owned = p.to_string();
                    let inp = self.ensure_lazy_input(LazyInputSlot::BackupFolder, window, cx);
                    inp.update(cx, |s, cx| s.set_value(owned, window, cx));
                    self.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "已选择同步盘备份目录，点击「保存备份配置」即可持久化",
                            "Selected local backup folder. Click 'Save Backup Config' to persist.",
                        ),
                        false,
                    ));
                }
            } else if tag == "_feedback_submit" {
                self.feedback_submitting = false;
                let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    self.feedback_result = Some(val);
                    self.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "诊断日志与反馈报告已生成就绪",
                            "Diagnostic logs and feedback report are ready",
                        ),
                        false,
                    ));
                } else {
                    let fallback_err = i18n::t_or_str("", "提交失败", "Submission failed");
                    let err = val
                        .get("errorMessage")
                        .or_else(|| val.get("error"))
                        .and_then(Value::as_str)
                        .unwrap_or(fallback_err.as_str());
                    self.toast_text = Some((friendly_backend_error(err), true));
                }
            } else if tag == "_file_locksmith_browse" {
                let path_opt = val
                    .get("path")
                    .and_then(Value::as_str)
                    .or_else(|| val.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(p) = path_opt {
                    if let Some(inp) = self.text_inputs.get("fl-manual-path").cloned() {
                        let p_fill = p.clone();
                        inp.update(cx, |s, cx| s.set_value(p_fill, window, cx));
                    }
                    self.invoke_host_action(
                        "system.openFileLocksmith",
                        json!({ "path": p }),
                        i18n::t_or_str(
                            "",
                            "已打开文件占用解锁检测器",
                            "Opened File Locksmith inspector",
                        ),
                        cx,
                    );
                } else if !val.get("cancelled").and_then(Value::as_bool).unwrap_or(false) {
                    if let Some(err) = val.get("error").and_then(Value::as_str) {
                        self.toast_text = Some((friendly_backend_error(err), true));
                    }
                }
            } else if tag == "_search_browse_excl" {
                if let Some(p) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    let owned = p.to_string();
                    let inp = self.ensure_lazy_input(LazyInputSlot::SearchExcl, window, cx);
                    inp.update(cx, |s, cx| s.set_value(owned, window, cx));
                }
            } else if tag == "_fm_browse_exe" {
                if val.get("accepted").and_then(Value::as_bool).unwrap_or(false) {
                    if let Some(exe) = val.get("exePath").and_then(Value::as_str) {
                        self.invoke_host_action_and_refresh(
                            "general.updateFileManagerConfig",
                            json!({ "mode": "custom", "customExePath": exe }),
                            fmt_bilingual(
                                "已设为自定义文件管理器：{{path}}",
                                "Set custom file manager: {{path}}",
                                &[("path", exe)],
                            ),
                            "general",
                            cx,
                        );
                    }
                }
            } else if let Some(setting_id) = tag.strip_prefix("_path_pick:") {
                let path_opt = val
                    .as_str()
                    .or_else(|| val.get("path").and_then(Value::as_str))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from);
                if let Some(p) = path_opt {
                    if let Some(def) = tools3000_settings_model::find_setting_by_id(setting_id) {
                        if let Some(inp) = self.text_inputs.get(setting_id).cloned() {
                            let pv = p.clone();
                            inp.update(cx, |s, cx| s.set_value(pv, window, cx));
                        }
                        self.commit_setting(def, json!(p), cx);
                    }
                }
            } else if let Some(rest) = tag.strip_prefix("_rollback:") {
                if let Some((dom_name, fp)) = rest.split_once('|') {
                    let dom = self.domains.entry(dom_name.to_string()).or_insert_with(|| json!({}));
                    write_dotted_value(dom, fp, val);
                }
            } else if tag == "ws_capture_save" || tag == "_ws_capture_save" {
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    if let Some(mut ws) = val.get("workspace").cloned().filter(Value::is_object) {
                        let unix_ms = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_millis())
                            .unwrap_or(0);
                        if let Some(obj) = ws.as_object_mut() {
                            let has_id = obj
                                .get("id")
                                .and_then(Value::as_str)
                                .map(|s| !s.trim().is_empty())
                                .unwrap_or(false);
                            if !has_id {
                                obj.insert("id".into(), json!(format!("ws-{unix_ms}")));
                            }
                        }
                        let ws_id = ws
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let unnamed_ws = i18n::t_or_str("", "未命名工作区", "Untitled Workspace");
                        let ws_name = ws
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .unwrap_or(unnamed_ws);

                        let mut items: Vec<Value> = self
                            .domains
                            .get("window_manager")
                            .and_then(|d| {
                                d.pointer("/settings/workspaces/items")
                                    .or_else(|| d.pointer("/workspaces/items"))
                            })
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();

                        if let Some(pos) = items
                            .iter()
                            .position(|it| it.get("id").and_then(Value::as_str) == Some(ws_id.as_str()))
                        {
                            items[pos] = ws;
                        } else {
                            items.push(ws);
                        }

                        let dom = self
                            .domains
                            .entry("window_manager".to_string())
                            .or_insert_with(|| json!({}));
                        write_dotted_value(dom, "settings.workspaces.items", json!(items));
                        if let Some(inp) = self.try_lazy_input(LazyInputSlot::WorkspaceName).cloned() {
                            inp.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        self.invoke_host_action_and_refresh(
                            "windowManager.updateSettings",
                            json!({ "settings": { "workspaces": { "items": items } } }),
                            fmt_bilingual(
                                "已捕获并保存工作区「{{name}}」",
                                "Captured and saved workspace \"{{name}}\"",
                                &[("name", ws_name.as_str())],
                            ),
                            "window_manager",
                            cx,
                        );
                    } else {
                        self.toast_text = Some((
                            i18n::t_or_str(
                                "",
                                "工作区捕获返回数据不完整，请重试",
                                "Workspace capture returned incomplete data. Please try again.",
                            ),
                            true,
                        ));
                    }
                } else {
                    let fallback_err =
                        i18n::t_or_str("", "捕获当前工作区失败", "Failed to capture current workspace");
                    let err = val
                        .get("error")
                        .or_else(|| val.get("errorCode"))
                        .or_else(|| val.get("errorMessage"))
                        .and_then(Value::as_str)
                        .unwrap_or(fallback_err.as_str());
                    self.toast_text = Some((friendly_backend_error(err), true));
                }
            } else if tag == "te_export" || tag == "_te_export" {
                match serde_json::to_string_pretty(&val) {
                    Ok(pretty_json) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(pretty_json.clone()));
                        let base_dir = std::env::var("LOCALAPPDATA")
                            .map(std::path::PathBuf::from)
                            .unwrap_or_else(|_| std::env::temp_dir());
                        let export_dir = base_dir.join("Tools3000").join("exports");
                        let export_path = export_dir.join("text_expander_export.json");
                        let write_res = std::fs::create_dir_all(&export_dir)
                            .and_then(|_| std::fs::write(&export_path, pretty_json.as_bytes()));
                        match write_res {
                            Ok(()) => {
                                let path_s = export_path.display().to_string();
                                self.toast_text = Some((
                                    fmt_bilingual(
                                        "已导出短语规则至 {{path}}（并已复制到剪贴板）",
                                        "Exported Text Expander rules to {{path}} (also copied to clipboard)",
                                        &[("path", path_s.as_str())],
                                    ),
                                    false,
                                ));
                            }
                            Err(e) => {
                                let es = e.to_string();
                                self.toast_text = Some((
                                    fmt_bilingual(
                                        "规则 JSON 已复制到剪贴板，但写入文件失败：{{err}}",
                                        "Rules JSON copied to clipboard, but writing file failed: {{err}}",
                                        &[("err", es.as_str())],
                                    ),
                                    true,
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        let es = e.to_string();
                        self.toast_text = Some((
                            fmt_bilingual(
                                "序列化导出规则失败：{{err}}",
                                "Failed to serialize exported rules: {{err}}",
                                &[("err", es.as_str())],
                            ),
                            true,
                        ));
                    }
                }
            } else if tag == "rm_browse_program" || tag == "_rm_browse_program" {
                let cancelled = val
                    .get("cancelled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !cancelled {
                    if let Some(p) = val
                        .get("path")
                        .and_then(Value::as_str)
                        .or_else(|| val.as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let owned = p.to_string();
                        if let Some(inp) = self.text_inputs.get("rm-new-prog-path").cloned() {
                            let pv = owned.clone();
                            inp.update(cx, |s, cx| s.set_value(pv, window, cx));
                        } else if let Some(inp) = self.try_lazy_input(LazyInputSlot::RmToVal).cloned() {
                            let pv = owned.clone();
                            inp.update(cx, |s, cx| s.set_value(pv, window, cx));
                        }
                        self.toast_text = Some((
                            fmt_bilingual(
                                "已选定程序：{{path}}",
                                "Selected program: {{path}}",
                                &[("path", owned.as_str())],
                            ),
                            false,
                        ));
                    }
                }
            } else if tag == "open_windows_list" || tag == "_open_windows_list" {
                let arr = val
                    .as_array()
                    .or_else(|| val.get("windows").and_then(Value::as_array));
                if let Some(list) = arr {
                    self.open_windows = list.clone();
                }
            } else if tag == "wf_dry_run" || tag == "_wf_dry_run" {
                self.ui_flags.insert("wf_dry_run_loading".into(), false);
                self.ui_values.insert("wf_dry_run_result".into(), val);
            } else if let Some(page_to_refresh) = tag.strip_prefix("_refresh_page:") {
                self.fetch_domain_for_page(page_to_refresh, cx);
            }
        }

        if let Ok(mut toasts) = self.pending_toasts.lock() {
            if let Some(last) = toasts.drain(..).last() {
                self.toast_text = Some(last);
            }
        }

        if should_prefetch_proc_icons {
            self.prefetch_process_icons_for_current_state(cx);
        }
    }

    pub(super) fn hydrate_backup_form(&mut self, s: &Value, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(en) = s.get("enabled").and_then(Value::as_bool) {
            self.backup_enabled = en;
        }
        if let Some(p) = s.get("provider").and_then(Value::as_str) {
            if matches!(p, "folder" | "webdav" | "s3") {
                self.backup_provider = p.to_string();
            }
        }
        if let Some(ae) = s.get("autoBackupOnExit").and_then(Value::as_bool) {
            self.backup_auto_on_exit = ae;
        }
        if let Some(enc) = s.get("encryptionEnabled").and_then(Value::as_bool) {
            self.backup_encrypt = enc;
        }
        if let Some(kc) = s.get("keepCount").and_then(Value::as_i64) {
            self.backup_keep_count = kc.clamp(1, 100) as i32;
        }
        if let Some(ps) = s.get("s3ForcePathStyle").and_then(Value::as_bool) {
            self.backup_s3_path_style = ps;
        }
        self.hydrate_backup_scope(s);
        if let Some(last) = s
            .get("lastBackupAtIso")
            .or_else(|| s.get("lastBackupTime"))
            .and_then(Value::as_str)
        {
            if !last.is_empty() {
                self.backup_last_status = Some(fmt_bilingual(
                    "上次成功备份：{{time}}",
                    "Last successful backup: {{time}}",
                    &[("time", last)],
                ));
            }
        }
        if !self.backup_hydrated
            && self.hydrate_backup_inputs_from_settings(s, false, window, cx)
        {
            self.backup_hydrated = true;
        }
    }

    /// 执行后端交互动作并统一经 friendly_backend_error 转换提示（接收拥有权 String，零 Box::leak）
    pub(super) fn invoke_host_action(
        &mut self,
        rpc_method: impl Into<String>,
        payload: Value,
        success_msg: String,
        cx: &mut Context<Self>,
    ) {
        let rpc_method = rpc_method.into();
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以执行此联机操作",
                    "Standalone preview mode. Open via Tools3000.exe to run live host actions.",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        let q = self.pending_toasts.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", &rpc_method, payload, move |val| {
            let cancelled = val
                .get("cancelled")
                .or_else(|| val.get("canceled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if cancelled {
                dirty.store(true, Ordering::Release);
                return;
            }
            let ok = val
                .get("success")
                .or_else(|| val.get("ok"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let err_raw = val
                .get("error")
                .or_else(|| val.get("errorCode"))
                .or_else(|| val.get("errorMessage"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let msg = if !ok || !err_raw.is_empty() {
                (friendly_backend_error(err_raw), true)
            } else {
                (success_msg, false)
            };
            if let Ok(mut g) = q.lock() {
                g.push(msg);
            }
            dirty.store(true, Ordering::Release);
        });
    }

    /// 执行后端交互动作并在完成后自动刷新指定页面的真实域数据（零 Box::leak）
    pub(super) fn invoke_host_action_and_refresh(
        &mut self,
        rpc_method: impl Into<String>,
        payload: Value,
        success_msg: impl Into<String>,
        refresh_page: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        let rpc_method = rpc_method.into();
        let success_msg = success_msg.into();
        let refresh_page = refresh_page.into();
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以执行此联机操作",
                    "Standalone preview mode. Open via Tools3000.exe to run live host actions.",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        let q_toast = self.pending_toasts.clone();
        let q_act = self.pending_action_results.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", &rpc_method, payload, move |val| {
            let cancelled = val
                .get("cancelled")
                .or_else(|| val.get("canceled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if cancelled {
                dirty.store(true, Ordering::Release);
                return;
            }
            let ok = val
                .get("success")
                .or_else(|| val.get("ok"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let err_raw = val
                .get("error")
                .or_else(|| val.get("errorCode"))
                .or_else(|| val.get("errorMessage"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let msg = if !ok || !err_raw.is_empty() {
                (friendly_backend_error(err_raw), true)
            } else {
                (success_msg, false)
            };
            if let Ok(mut g) = q_toast.lock() {
                g.push(msg);
            }
            if let Ok(mut g) = q_act.lock() {
                g.push((format!("_refresh_page:{refresh_page}"), val));
            }
            dirty.store(true, Ordering::Release);
        });
    }

    /// 通用设置项真实提交（乐观更新 + build_domain_update_rpc_with_context + 失败自动回滚）
    pub(super) fn commit_setting(
        &mut self,
        def: &'static SettingDef,
        val: Value,
        cx: &mut Context<Self>,
    ) {
        if is_setting_locked(&self.domains, def) {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "该项已受企业管理员策略强制锁定，无法修改",
                    "This setting is locked by enterprise policy and cannot be modified",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        let prev_val = resolve_domain_value(&self.domains, def);
        let normalized = normalize_setting_value(def, val.clone());

        // 构造上下文感知 RPC（先基于写前域上下文生成，保证 file_locksmith 双字段无损合并）
        let rpc_pair = build_domain_update_rpc_with_context(&self.domains, def, normalized.clone());

        let dom = self
            .domains
            .entry(def.domain.to_string())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, def.field_path, normalized.clone());

        // 全局「相邻分区窗口间距」变更时乐观同步各布局的 gap，
        // 让同页的显示器实时预览与布局缩略图无需等待后端刷新即可立即呈现新像素间距
        if def.id == "wm-snap-gap" {
            if let Some(gap_px) = normalized
                .as_i64()
                .or_else(|| normalized.as_f64().map(|v| v.round() as i64))
            {
                let gap_px = gap_px.clamp(0, 48);
                if let Some(layouts) = dom
                    .pointer_mut("/settings/snapZones/layouts")
                    .and_then(Value::as_array_mut)
                {
                    for layout in layouts {
                        if let Some(obj) = layout.as_object_mut() {
                            let show_spacing = obj
                                .get("showSpacing")
                                .and_then(Value::as_bool)
                                .unwrap_or(true);
                            if show_spacing {
                                obj.insert("gap".into(), json!(gap_px));
                            }
                        }
                    }
                }
            }
        }

        // 实时同步语言、RTL 方向与字族栈
        if def.id == "gen-language" {
            if let Some(lg) = normalized.as_str() {
                self.lang = lg.to_string();
                let is_custom = lg.trim().starts_with("custom:");
                let clear_ov = if is_custom { None } else { Some(HashMap::new()) };
                i18n::set_locale_state(lg, None, None, None, clear_ov);
                sync_theme_font_for_current_locale(cx);
                self.text_inputs.clear();
            }
        }
        // 实时同步全局界面缩放倍率并刷新全部窗口
        if def.id == "gen-ui-scale" {
            if let Some(sc) = normalized.as_str() {
                crate::theme_bridge::apply_appearance_ui_scale_update(sc, None, cx);
            }
        }

        // 模块总开关同步触发 plugins.setEnabled，确保 DLL 加载/卸载、内存修剪与模块页 100% 联动
        if let (Some(pid), Some(en)) = (plugin_id_for_master_toggle(def.id), normalized.as_bool()) {
            let norm_pid = normalize_plugin_id(pid);
            if en {
                self.active_plugins.insert(norm_pid);
            } else {
                self.active_plugins.remove(&norm_pid);
            }
            if is_ipc_connected() {
                call_rpc_fire_and_forget(
                    "settings",
                    "plugins.setEnabled",
                    json!({ "id": pid, "enabled": en }),
                );
            }
        }

        // 管理员权限开关同步拉起真实提权 / 降权重启，并在用户取消 UAC 弹窗或提权失败时自动回滚开关状态
        if def.id == "gen-admin" && is_ipc_connected() {
            if let Some(want_admin) = normalized.as_bool() {
                let target_rpc = if want_admin && !self.elevated {
                    Some("app.restartElevated")
                } else if !want_admin && self.elevated {
                    Some("app.restartDemoted")
                } else {
                    None
                };
                if let Some(elev_rpc) = target_rpc {
                    let q_toast = self.pending_toasts.clone();
                    let q_act = self.pending_action_results.clone();
                    let dirty = self.async_dirty.clone();
                    let rollback_val = prev_val.clone();
                    call_rpc("settings", elev_rpc, json!({}), move |resp| {
                        let cancelled = resp
                            .get("cancelled")
                            .or_else(|| resp.get("canceled"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        let ok = resp
                            .get("success")
                            .or_else(|| resp.get("ok"))
                            .and_then(Value::as_bool)
                            .unwrap_or(true);
                        if cancelled || !ok {
                            call_rpc_fire_and_forget(
                                "settings",
                                "general.updateSettings",
                                json!({ "runAsAdmin": rollback_val }),
                            );
                            if let Ok(mut g) = q_act.lock() {
                                g.push(("_rollback:general|runAsAdmin".into(), rollback_val));
                            }
                            if let Ok(mut g) = q_toast.lock() {
                                g.push((
                                    if cancelled {
                                        i18n::t_or_str(
                                            "",
                                            "已取消管理员权限切换，已自动恢复原状态",
                                            "Cancelled administrator privilege switch; previous state restored",
                                        )
                                    } else {
                                        i18n::t_or_str(
                                            "",
                                            "权限切换未完成，已自动恢复原状态",
                                            "Privilege switch did not complete; previous state restored",
                                        )
                                    },
                                    true,
                                ));
                            }
                            dirty.store(true, Ordering::Release);
                        }
                    });
                }
            }
        }

        // 切换聚光灯光环动效时即刻触发真实桌面预览
        if def.id == "spot-anim-style" && is_ipc_connected() {
            call_rpc_fire_and_forget("settings", "spotlight.trigger", json!({}));
        }

        let localized_label = i18n::t_or_str(def.label_key, def.fallback_zh, def.fallback_en);
        if is_ipc_connected() {
            if let Some((method, payload)) = rpc_pair {
                let q_toast = self.pending_toasts.clone();
                let q_act = self.pending_action_results.clone();
                let dirty = self.async_dirty.clone();
                let dom_name = def.domain.to_string();
                let field_path = def.field_path.to_string();
                let saved_toast = fmt_bilingual(
                    "已保存：{{label}}",
                    "Saved: {{label}}",
                    &[("label", localized_label.as_str())],
                );
                let is_hotkey = def.kind == ControlKind::HotkeyRow;
                let page_id = def.page_id;
                call_rpc("settings", &method, payload, move |resp| {
                    let ok = resp
                        .get("success")
                        .or_else(|| resp.get("ok"))
                        .and_then(Value::as_bool)
                        .unwrap_or(true);
                    let err_raw = resp
                        .get("error")
                        .or_else(|| resp.get("errorCode"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    if !ok || !err_raw.is_empty() {
                        if let Ok(mut g) = q_act.lock() {
                            g.push((format!("_rollback:{dom_name}|{field_path}"), prev_val));
                        }
                        if let Ok(mut g) = q_toast.lock() {
                            g.push((friendly_backend_error(err_raw), true));
                        }
                    } else {
                        if let Ok(mut g) = q_toast.lock() {
                            g.push((saved_toast, false));
                        }
                        if is_hotkey {
                            if let Ok(mut g) = q_act.lock() {
                                g.push((format!("_refresh_page:{page_id}"), json!({})));
                            }
                        }
                    }
                    dirty.store(true, Ordering::Release);
                });
            }
        } else {
            self.toast_text = Some((
                fmt_bilingual(
                    "已预览变更：{{label}}（从主程序启动即可持久化）",
                    "Previewed change: {{label}} (launch via main app to persist)",
                    &[("label", localized_label.as_str())],
                ),
                false,
            ));
        }
        cx.notify();
    }

    pub(super) fn set_plugin_enabled(
        &mut self,
        plugin_id: &str,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let norm = normalize_plugin_id(plugin_id);
        if enabled {
            self.active_plugins.insert(norm.clone());
        } else {
            self.active_plugins.remove(&norm);
        }
        // 更新缓存列表中的即时开关态
        for item in &mut self.plugins_catalog {
            if item
                .get("id")
                .and_then(Value::as_str)
                .map(normalize_plugin_id)
                .as_deref()
                == Some(norm.as_str())
            {
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("enabled".into(), json!(enabled));
                    obj.insert("active".into(), json!(enabled));
                }
            }
        }
        let mod_title = find_page_by_id(&norm)
            .map(|p| i18n::t_or_str(p.label_key, p.fallback_zh, p.fallback_en))
            .unwrap_or_else(|| plugin_id.to_string());
        self.invoke_host_action_and_refresh(
            "plugins.setEnabled",
            json!({ "id": plugin_id, "enabled": enabled }),
            if enabled {
                fmt_bilingual(
                    "已启用模块：{{name}}",
                    "Enabled module: {{name}}",
                    &[("name", mod_title.as_str())],
                )
            } else {
                fmt_bilingual(
                    "已停用模块：{{name}}（侧边栏入口已自动收起）",
                    "Disabled module: {{name}} (hidden from sidebar)",
                    &[("name", mod_title.as_str())],
                )
            },
            "plugins",
            cx,
        );
        cx.notify();
    }

    // ── 工业级快捷键真实录制状态机（WH_KEYBOARD_LL nativeCapture + 双击修饰键 + 内联录键） ──
    fn consume_matching_mouse_down_cancel(&mut self, tag: &str) -> bool {
        if let Some((prev_tag, at)) = self.mouse_down_cancelled_recording.take() {
            if prev_tag == tag && at.elapsed() <= Duration::from_millis(600) {
                return true;
            }
        }
        false
    }

    pub(super) fn cancel_hotkey_recording_from_outside_mouse_down(&mut self, cx: &mut Context<Self>) {
        if let Some(active_tag) = self
            .recording_hotkey
            .as_ref()
            .map(|n| format!("global:{n}"))
            .or_else(|| self.inline_hotkey_target.as_ref().map(|t| format!("inline:{t}")))
        {
            self.mouse_down_cancelled_recording = Some((active_tag, std::time::Instant::now()));
            self.cancel_hotkey_recording(cx);
        } else {
            self.mouse_down_cancelled_recording = None;
        }
    }

    pub(super) fn begin_hotkey_recording(&mut self, hotkey_name: String, cx: &mut Context<Self>) {
        if self.consume_matching_mouse_down_cancel(&format!("global:{hotkey_name}")) {
            return;
        }
        self.inline_hotkey_target = None;
        self.last_mod_tap = None;
        self.recording_hotkey = Some(hotkey_name.clone());
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "hotkey.setPaused",
                json!({ "paused": true, "nativeCapture": true, "allowSystemCombos": false }),
            );
        }
        let disp = resolve_hotkey_display_name_i18n(&hotkey_name, &i18n::current_settings_i18n());
        self.toast_text = Some((
            fmt_bilingual(
                "正在录制「{{name}}」，请按下目标组合键或双击 Ctrl/Alt/Shift（Backspace 清空 · Esc 取消）",
                "Recording \"{{name}}\": press target shortcut or double-tap Ctrl/Alt/Shift (Backspace to clear · Esc to cancel)",
                &[("name", disp.as_str())],
            ),
            false,
        ));
        cx.notify();
    }

    /// 通用内联录键器入口（供截图内 5 键、手势热键、触发角、改键、对话框、远控与搜索预览统一调用）
    pub(super) fn begin_inline_hotkey_recording(
        &mut self,
        target: impl Into<String>,
        allow_single_key: bool,
        cx: &mut Context<Self>,
    ) {
        let t = target.into();
        if self.consume_matching_mouse_down_cancel(&format!("inline:{t}")) {
            return;
        }
        self.recording_hotkey = None;
        self.last_mod_tap = None;
        let allow_system_combos = inline_hotkey_allows_system_combos(&t);
        let allow_mouse = pages_media::capture_toolbar::inline_hotkey_allows_mouse_button(&t);
        self.inline_hotkey_target = Some(t);
        self.inline_hotkey_allow_single = allow_single_key;
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "hotkey.setPaused",
                json!({ "paused": true, "nativeCapture": true, "allowSystemCombos": allow_system_combos }),
            );
        }
        self.toast_text = Some((
            if allow_mouse {
                i18n::t_or_str("", "正在录制快捷键，请按下键盘按键、鼠标中键或侧键（Backspace 清空 · Esc 取消）", "Recording shortcut: press key, middle click, or mouse X1/X2 (Backspace to clear · Esc to cancel)")
            } else {
                i18n::t_or_str("", "正在录制快捷键，请按下目标按键组合（Backspace 清空 · Esc 取消）", "Recording shortcut: press target key combo (Backspace to clear · Esc to cancel)")
            },
            false,
        ));
        cx.notify();
    }

    pub(super) fn finish_inline_hotkey_recording(
        &mut self,
        target: &str,
        combo: &str,
        cx: &mut Context<Self>,
    ) {
        self.inline_hotkey_target = None;
        self.inline_hotkey_allow_single = false;
        self.last_mod_tap = None;
        self.mouse_down_cancelled_recording = None;
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "hotkey.setPaused",
                json!({ "paused": false, "nativeCapture": false }),
            );
        }
        if !combo.is_empty()
            && inline_hotkey_blocks_hard_reserved(target)
            && classify_global_hotkey_safety(combo) == HotkeySafetyTier::HardBlocked
        {
            self.toast_text = Some((
                fmt_bilingual(
                    "已拦截系统核心保留快捷键 {{combo}}，禁止设为全局热键",
                    "Blocked system-reserved shortcut {{combo}}; cannot be bound globally",
                    &[("combo", combo)],
                ),
                true,
            ));
            cx.notify();
            return;
        }
        if let Some(wf_id) = target.strip_prefix("workflow:") {
            let wf_label = self
                .workflows_catalog
                .iter()
                .find(|w| w.get("id").and_then(Value::as_str) == Some(wf_id))
                .and_then(|w| w.get("name").and_then(Value::as_str))
                .map(str::to_string)
                .unwrap_or_else(|| wf_id.to_string());
            if !combo.is_empty()
                && classify_global_hotkey_safety(combo) == HotkeySafetyTier::DangerousCommon
            {
                self.open_confirm_modal(
                    i18n::t_or_str("", "确认绑定常用通用快捷键", "Confirm Common Shortcut Binding"),
                    fmt_bilingual(
                        "{{combo}} 是系统与所有软件的通用常用快捷键，设为「{{name}}」的全局热键将覆盖页内查找、复制粘贴等基础操作。确定仍要强制绑定吗？",
                        "{{combo}} is a universal shortcut across Windows and apps. Binding it globally to \"{{name}}\" will override basic actions like find, copy, or save. Force bind anyway?",
                        &[("combo", combo), ("name", wf_label.as_str())],
                    ),
                    i18n::t_or_str("", "仍要强制绑定", "Force Bind Anyway"),
                    true,
                    "workflow.setHotkey",
                    json!({
                        "id": wf_id,
                        "hotkey": combo,
                        "allowDangerousCommon": true
                    }),
                    fmt_bilingual(
                        "已将「{{name}}」强制绑定为 {{combo}}",
                        "Force-bound \"{{name}}\" to {{combo}}",
                        &[("name", wf_label.as_str()), ("combo", combo)],
                    ),
                    "workflows",
                    cx,
                );
                return;
            }
            for item in &mut self.workflows_catalog {
                if item.get("id").and_then(Value::as_str) == Some(wf_id) {
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("hotkey".into(), json!(combo));
                    }
                }
            }
            let toast_msg = if combo.is_empty() {
                fmt_bilingual(
                    "已清空「{{name}}」快捷键",
                    "Cleared shortcut for \"{{name}}\"",
                    &[("name", wf_label.as_str())],
                )
            } else if combo.eq_ignore_ascii_case("Ctrl+Space") {
                fmt_bilingual(
                    "已将「{{name}}」绑定为 {{combo}}（已由底层钩子接管系统默认中英文切换键）",
                    "Bound \"{{name}}\" to {{combo}} (system IME toggle overridden by low-level hook)",
                    &[("name", wf_label.as_str()), ("combo", combo)],
                )
            } else {
                fmt_bilingual(
                    "已将「{{name}}」绑定为 {{combo}}",
                    "Bound \"{{name}}\" to {{combo}}",
                    &[("name", wf_label.as_str()), ("combo", combo)],
                )
            };
            if is_ipc_connected() {
                self.invoke_host_action_and_refresh(
                    "workflow.setHotkey",
                    json!({ "id": wf_id, "hotkey": combo }),
                    toast_msg,
                    "workflows",
                    cx,
                );
            } else {
                self.toast_text = Some((toast_msg, false));
            }
            cx.notify();
            return;
        }
        if let Some(setting_id) = target.strip_prefix("setting:") {
            if let Some(def) = tools3000_settings_model::find_setting_by_id(setting_id) {
                self.commit_setting(def, json!(combo), cx);
            }
        } else if let Some(input_key) = target.strip_prefix("input:") {
            self.ui_strings
                .insert(format!("recorded_hk:{input_key}"), combo.to_string());
        } else {
            self.ui_strings
                .insert(format!("recorded_hk:{target}"), combo.to_string());
        }
        self.toast_text = Some((
            pages_media::capture_toolbar::format_inline_recorded_toast(target, combo),
            false,
        ));
        cx.notify();
    }

    pub(super) fn cancel_hotkey_recording(&mut self, cx: &mut Context<Self>) {
        let had = self.recording_hotkey.take().is_some() || self.inline_hotkey_target.take().is_some();
        self.last_mod_tap = None;
        self.inline_hotkey_allow_single = false;
        if had {
            if is_ipc_connected() {
                call_rpc_fire_and_forget(
                    "settings",
                    "hotkey.setPaused",
                    json!({ "paused": false, "nativeCapture": false }),
                );
            }
            self.toast_text = Some((
                i18n::t_or_str("", "已取消快捷键录制", "Cancelled shortcut recording"),
                false,
            ));
            cx.notify();
        }
    }

    pub(super) fn apply_hotkey_binding(
        &mut self,
        hotkey_name: &str,
        combo: &str,
        cx: &mut Context<Self>,
    ) {
        self.recording_hotkey = None;
        self.last_mod_tap = None;
        self.mouse_down_cancelled_recording = None;
        let disp = resolve_hotkey_display_name_i18n(hotkey_name, &i18n::current_settings_i18n());
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "hotkey.setPaused",
                json!({ "paused": false, "nativeCapture": false }),
            );
        }

        // 全局热键高危键分级拦截：HardBlocked 直接红字拒绝；DangerousCommon 弹二次确认框，取消则不留痕迹
        if !combo.is_empty() {
            match classify_global_hotkey_safety(combo) {
                HotkeySafetyTier::HardBlocked => {
                    self.toast_text = Some((
                        fmt_bilingual(
                            "已拦截系统核心保留快捷键 {{combo}}，禁止设为全局热键",
                            "Blocked system-reserved shortcut {{combo}}; cannot be bound globally",
                            &[("combo", combo)],
                        ),
                        true,
                    ));
                    cx.notify();
                    return;
                }
                HotkeySafetyTier::DangerousCommon => {
                    self.open_confirm_modal(
                        i18n::t_or_str("", "确认绑定常用通用快捷键", "Confirm Common Shortcut Binding"),
                        fmt_bilingual(
                            "{{combo}} 是系统与所有软件的通用常用快捷键，设为「{{name}}」的全局热键将覆盖页内查找、复制粘贴等基础操作。确定仍要强制绑定吗？",
                            "{{combo}} is a universal shortcut across Windows and apps. Binding it globally to \"{{name}}\" will override basic actions like find, copy, or save. Force bind anyway?",
                            &[("combo", combo), ("name", disp.as_str())],
                        ),
                        i18n::t_or_str("", "仍要强制绑定", "Force Bind Anyway"),
                        true,
                        "hotkey.rebind",
                        json!({
                            "name": hotkey_name,
                            "hotkey": combo,
                            "allowDangerousCommon": true
                        }),
                        fmt_bilingual(
                            "已将「{{name}}」强制绑定为 {{combo}}",
                            "Force-bound \"{{name}}\" to {{combo}}",
                            &[("name", disp.as_str()), ("combo", combo)],
                        ),
                        "hotkeys",
                        cx,
                    );
                    return;
                }
                HotkeySafetyTier::Safe => {}
            }
        }

        let dom = self.domains.entry("hotkeys".to_string()).or_insert_with(|| json!({}));
        write_dotted_value(dom, hotkey_name, json!(combo));
        for item in &mut self.hotkeys_list {
            if item.get("name").and_then(Value::as_str) == Some(hotkey_name) {
                if let Some(obj) = item.as_object_mut() {
                    obj.insert("shortcut".into(), json!(combo));
                }
            }
        }
        if is_ipc_connected() {
            let label = if combo.is_empty() {
                fmt_bilingual(
                    "已清空「{{name}}」快捷键",
                    "Cleared shortcut for \"{{name}}\"",
                    &[("name", disp.as_str())],
                )
            } else if combo.eq_ignore_ascii_case("Ctrl+Space") {
                fmt_bilingual(
                    "已将「{{name}}」绑定为 {{combo}}（已由底层钩子接管系统默认中英文切换键）",
                    "Bound \"{{name}}\" to {{combo}} (system IME toggle overridden by low-level hook)",
                    &[("name", disp.as_str()), ("combo", combo)],
                )
            } else {
                fmt_bilingual(
                    "已将「{{name}}」绑定为 {{combo}}",
                    "Bound \"{{name}}\" to {{combo}}",
                    &[("name", disp.as_str()), ("combo", combo)],
                )
            };
            self.invoke_host_action_and_refresh(
                "hotkey.rebind",
                json!({ "name": hotkey_name, "hotkey": combo }),
                label,
                "hotkeys",
                cx,
            );
        } else {
            self.toast_text = Some((
                if combo.is_empty() {
                    fmt_bilingual(
                        "预览清空「{{name}}」快捷键",
                        "Preview cleared shortcut for \"{{name}}\"",
                        &[("name", disp.as_str())],
                    )
                } else if combo.eq_ignore_ascii_case("Ctrl+Space") {
                    fmt_bilingual(
                        "预览绑定「{{name}}」为 {{combo}}（联机后将由底层钩子接管系统默认中英文切换键）",
                        "Preview bound \"{{name}}\" to {{combo}} (low-level hook activates when connected)",
                        &[("name", disp.as_str()), ("combo", combo)],
                    )
                } else {
                    fmt_bilingual(
                        "预览绑定「{{name}}」为 {{combo}}",
                        "Preview bound \"{{name}}\" to {{combo}}",
                        &[("name", disp.as_str()), ("combo", combo)],
                    )
                },
                false,
            ));
        }
        cx.notify();
    }

    /// 通用防误触确认模态窗入口
    pub(super) fn open_confirm_modal(
        &mut self,
        title: impl Into<String>,
        message: impl Into<String>,
        confirm_label: impl Into<String>,
        danger: bool,
        rpc_method: impl Into<String>,
        payload: Value,
        success_msg: impl Into<String>,
        refresh_page: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.active_modal = Some(ActiveModal::Confirm {
            title: title.into(),
            message: message.into(),
            confirm_label: confirm_label.into(),
            danger,
            rpc_method: rpc_method.into(),
            payload,
            success_msg: success_msg.into(),
            refresh_page: refresh_page.into(),
        });
        cx.notify();
    }

    /// 通用运行中窗口 / 常用软件拾取模态窗入口（附原生屏幕准星抓窗 + 22 款预设）
    pub(super) fn open_window_picker_modal(
        &mut self,
        target_tag: impl Into<String>,
        title: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.ui_strings.insert("wp_tab".into(), "running".into());
        self.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
        self.active_modal = Some(ActiveModal::WindowPicker {
            target_tag: target_tag.into(),
            title: title.into(),
        });
        cx.notify();
    }

    /// 启动 C++ 原生屏幕准星吸管抓窗（自动暂隐设置窗 -> 高亮目标窗口外框 -> 左键锁定并恢复）
    pub(super) fn start_native_screen_window_pick(
        &mut self,
        target_tag: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "独立预览模式无法使用原生屏幕抓窗，请从主程序启动",
                    "Native screen window picker is unavailable in standalone preview. Launch via main app.",
                ),
                true,
            ));
            cx.notify();
            return;
        }
        self.ui_strings
            .insert("screen_pick_target".into(), target_tag.into());
        self.ui_flags.insert("screen_picking".into(), true);
        call_rpc_fire_and_forget(
            "settings",
            "window.startScreenPick",
            json!({ "timeoutMs": 60000 }),
        );
        self.toast_text = Some((
            i18n::t_or_str(
                "",
                "屏幕抓窗已开启：移至目标软件窗口高亮外框后左键选中（右键或 Esc 取消）",
                "Screen window picker active: hover a target window and left-click to pick (right-click or Esc to cancel)",
            ),
            false,
        ));
        cx.notify();
    }

    /// 取消进行中的原生屏幕准星抓窗会话
    pub(super) fn cancel_native_screen_window_pick(&mut self, cx: &mut Context<Self>) {
        let was_picking = self
            .ui_flags
            .get("screen_picking")
            .copied()
            .unwrap_or(false);
        self.ui_flags.insert("screen_picking".into(), false);
        self.ui_strings.remove("screen_pick_target");
        if was_picking && is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "window.cancelScreenPick",
                json!({ "reason": "cancelled" }),
            );
        }
        cx.notify();
    }

    /// 单条全局热键按应用排除弹窗入口
    pub(super) fn open_hotkey_exclusion_modal(&mut self, hotkey_name: impl Into<String>, cx: &mut Context<Self>) {
        self.fetch_rpc_into("_hotkey_exclusions", "hotkey.getExclusions", json!({}), cx);
        self.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
        self.active_modal = Some(ActiveModal::HotkeyExclusion {
            hotkey_name: hotkey_name.into(),
        });
        cx.notify();
    }

    /// 读取指定热键是否由用户显式开启「全屏游戏内强制生效」
    pub(super) fn is_hotkey_user_fullscreen_exempt(&self, hotkey_name: &str) -> bool {
        if let Some(flag) = self
            .hotkeys_list
            .iter()
            .find(|it| it.get("name").and_then(Value::as_str) == Some(hotkey_name))
            .and_then(|it| it.get("userFullscreenExempt"))
            .and_then(Value::as_bool)
        {
            return flag;
        }
        self.ui_values
            .get("_hk_fullscreen_exempt")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .any(|n| n.eq_ignore_ascii_case(hotkey_name))
            })
            .unwrap_or(false)
    }

    /// 读取当前全局全屏游戏自动避让策略（默认 "smart"）
    pub(super) fn current_fullscreen_mode(&self) -> String {
        self.domains
            .get("general")
            .and_then(|g| g.get("fullscreenMode"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("smart")
            .to_string()
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        // 1. 快捷键录制态优先级最高（同时支持全局热键与内联录键、Backspace 清空与 Double+Ctrl/Alt/Shift）
        if let Some(hk_name) = self.recording_hotkey.clone() {
            if key == "escape" {
                self.cancel_hotkey_recording(cx);
                return;
            }
            if key == "backspace"
                && !ev.keystroke.modifiers.control
                && !ev.keystroke.modifiers.alt
                && !ev.keystroke.modifiers.shift
            {
                self.apply_hotkey_binding(&hk_name, "", cx);
                return;
            }
            if let Some(mod_name) = detect_solo_modifier(ev) {
                let now = std::time::Instant::now();
                if let Some((prev_mod, prev_at)) = self.last_mod_tap {
                    if prev_mod == mod_name && now.duration_since(prev_at) <= Duration::from_millis(450) {
                        self.apply_hotkey_binding(&hk_name, &format!("Double+{mod_name}"), cx);
                        return;
                    }
                }
                self.last_mod_tap = Some((mod_name, now));
                self.toast_text = Some((
                    fmt_bilingual(
                        "再按一次 {{mod}} 即可录制为 Double+{{mod}}，或直接配合其他键按下",
                        "Press {{mod}} again to bind Double+{{mod}}, or press another key together",
                        &[("mod", mod_name)],
                    ),
                    false,
                ));
                cx.notify();
                return;
            }
            if let Some(combo) = format_recorded_hotkey_ex(ev, false) {
                self.apply_hotkey_binding(&hk_name, &combo, cx);
            }
            return;
        }
        if let Some(target) = self.inline_hotkey_target.clone() {
            if key == "escape" {
                self.cancel_hotkey_recording(cx);
                return;
            }
            if key == "backspace"
                && !ev.keystroke.modifiers.control
                && !ev.keystroke.modifiers.alt
                && !ev.keystroke.modifiers.shift
            {
                self.finish_inline_hotkey_recording(&target, "", cx);
                return;
            }
            if let Some(combo) = format_recorded_hotkey_ex(ev, self.inline_hotkey_allow_single) {
                if combo == "Win" && !inline_hotkey_allows_system_combos(&target) {
                    return;
                }
                self.finish_inline_hotkey_recording(&target, &combo, cx);
            }
            return;
        }
        // 在按键统计页按下任意键（含 CapsLock/NumLock/ScrollLock）时即时同步锁定灯
        if self.active_page == "stats" && is_ipc_connected() {
            let low = key.to_ascii_lowercase();
            if matches!(low.as_str(), "capslock" | "numlock" | "scrolllock") {
                self.fetch_rpc_into("_stats_locks", "stats.getKeyboardLockStates", json!({}), cx);
            }
        }
        // 1.5 顶栏弹出浮卡打开时按 Esc 优先优雅关闭
        if self.active_topbar_popover.is_some() && key == "escape" {
            self.active_topbar_popover = None;
            cx.notify();
            return;
        }
        // 1.52 翻译页内「添加翻译服务」分组面板打开时按 Esc 关闭
        if key == "escape"
            && self
                .ui_flags
                .get("tr_add_picker_open")
                .copied()
                .unwrap_or(false)
        {
            self.ui_flags.insert("tr_add_picker_open".into(), false);
            cx.notify();
            return;
        }
        // 1.55 若正在执行原生屏幕准星抓窗，按 Esc 优先取消抓窗
        if key == "escape"
            && self
                .ui_flags
                .get("screen_picking")
                .copied()
                .unwrap_or(false)
        {
            self.cancel_native_screen_window_pick(cx);
            return;
        }
        // 1.6 手势规则居中编辑弹窗打开时按 Esc：若正在全屏录制先取消录制，否则优雅关闭弹窗
        if self.gesture_editor_open && key == "escape" {
            let rec = self
                .ui_flags
                .get("gst_screen_recording")
                .copied()
                .unwrap_or(false);
            if rec {
                self.ui_flags.insert("gst_screen_recording".into(), false);
                if is_ipc_connected() {
                    call_rpc_fire_and_forget("settings", "gesture.cancelScreenRecord", json!({}));
                }
                cx.notify();
            } else {
                self.close_gesture_editor(cx);
            }
            return;
        }
        // 2. 模态窗打开时按 Esc 立即关闭，Onboarding 支持左右方向键切步
        if let Some(modal) = self.active_modal.clone() {
            if key == "escape" {
                match &modal {
                    ActiveModal::WhatsNew => {
                        if is_ipc_connected() {
                            call_rpc_fire_and_forget("settings", "app.markChangelogSeen", json!({}));
                        }
                        self.active_modal = None;
                    }
                    ActiveModal::Feedback => {
                        self.clear_feedback_heavy_cache();
                        self.active_modal = None;
                    }
                    ActiveModal::WindowPicker { target_tag, .. } => {
                        if let Some(hk_name) = target_tag.strip_prefix("hotkey_excl:") {
                            self.cancel_native_screen_window_pick(cx);
                            self.active_modal = Some(ActiveModal::HotkeyExclusion {
                                hotkey_name: hk_name.to_string(),
                            });
                        } else {
                            self.active_modal = None;
                        }
                    }
                    _ => {
                        self.active_modal = None;
                    }
                }
                cx.notify();
                return;
            }
            if let ActiveModal::Onboarding { step } = modal {
                if key == "right" && step < 4 {
                    self.active_modal = Some(ActiveModal::Onboarding { step: step + 1 });
                    cx.notify();
                    return;
                }
                if key == "left" && step > 0 {
                    self.active_modal = Some(ActiveModal::Onboarding { step: step - 1 });
                    cx.notify();
                    return;
                }
            }
        }
        // 3. Ctrl+B 切换左侧栏展开/收起
        if ev.keystroke.modifiers.control && !ev.keystroke.modifiers.alt && key.eq_ignore_ascii_case("b") {
            let cur_collapsed = self
                .sidebar_user_collapsed
                .unwrap_or(window.viewport_size().width < px(900.0));
            self.sidebar_user_collapsed = Some(!cur_collapsed);
            cx.notify();
            return;
        }
        // 4. Ctrl+K 展开左侧栏并聚焦全局搜索框
        if ev.keystroke.modifiers.control && !ev.keystroke.modifiers.alt && key.eq_ignore_ascii_case("k") {
            self.sidebar_user_collapsed = Some(false);
            let focus_handle = self.search_input.read(cx).focus_handle(cx);
            window.focus(&focus_handle, cx);
            cx.notify();
            return;
        }
        // 5. Ctrl+= / Ctrl+- / Ctrl+0 快捷实时调整全局界面缩放并持久化至 /general/uiScale
        let mods = &ev.keystroke.modifiers;
        if let Some(delta) = crate::typography::parse_ui_scale_shortcut_delta(key, mods.control, mods.alt, mods.shift, mods.platform) {
            let next_pref = tools3000_design_tokens::ui_scale::step_ui_scale_pref(crate::typography::current_ui_scale_factor(), delta);
            let dom = self.domains.entry("general".into()).or_insert_with(|| json!({}));
            write_dotted_value(dom, "uiScale", json!(next_pref));
            crate::theme_bridge::apply_appearance_ui_scale_update(&next_pref, Some(window), cx);
            if is_ipc_connected() {
                call_rpc_fire_and_forget("settings", "general.updateSettings", json!({ "uiScale": next_pref }));
            }
            self.toast_text = Some((crate::theme_bridge::format_ui_scale_toast_label(&next_pref, crate::typography::current_ui_scale_factor()), false));
            cx.notify();
        }
    }

    /// 按键名惰性获取或创建通用动态文本输入框（统一缓存于 self.text_inputs，供各工具页与异步浏览回填共用）
    pub(super) fn get_or_create_input(
        &mut self,
        key: &str,
        placeholder: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(existing) = self.text_inputs.get(key) {
            return existing.clone();
        }
        let ph = i18n::tr_zh(placeholder);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(ph));
        if key == "gst-search-query" {
            let sub = cx.subscribe_in(&input, window, |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.gesture_search_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            });
            self._subscriptions.push(sub);
        }
        self.text_inputs.insert(key.to_string(), input.clone());
        input
    }

    /// 惰性创建通用多行文本域（TextareaState + soft_wrap + auto_grow，供 Feedback/TextExpander/Gesture 等复用）
    pub(super) fn get_or_create_textarea(
        &mut self,
        key: &str,
        placeholder: &str,
        min_rows: usize,
        max_rows: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(existing) = self.textarea_inputs.get(key) {
            return existing.clone();
        }
        let ph = i18n::tr_zh(placeholder);
        let min_r = min_rows.max(2);
        let max_r = max_rows.max(min_r + 2);
        let area = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(ph)
                .soft_wrap(true)
                .auto_grow(min_r, max_r)
        });
        self.textarea_inputs.insert(key.to_string(), area.clone());
        area
    }

    /// 惰性创建双语多行文本域（使用 `i18n::t_or` 占位，适配战役 4 新增设置页多行配置零 i18n 门禁阻断）
    pub(super) fn get_or_create_textarea_bilingual(
        &mut self,
        key: &str,
        placeholder_zh: &str,
        placeholder_en: &str,
        min_rows: usize,
        max_rows: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(existing) = self.textarea_inputs.get(key) {
            return existing.clone();
        }
        let ph = i18n::t_or("", placeholder_zh, placeholder_en);
        let min_r = min_rows.max(2);
        let max_r = max_rows.max(min_r + 2);
        let area = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(ph)
                .soft_wrap(true)
                .auto_grow(min_r, max_r)
        });
        self.textarea_inputs.insert(key.to_string(), area.clone());
        area
    }

    /// 惰性获取或创建设置项文本输入框（按 def.id 缓存 + 后端异步回包自动同步，彻底消除首帧空值/默认值冻结）
    pub(super) fn ensure_setting_input(
        &mut self,
        def: &'static SettingDef,
        cur_val: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(existing) = self.text_inputs.get(def.id).cloned() {
            let prev_synced = self
                .text_input_last_backend
                .get(def.id)
                .map(String::as_str)
                .unwrap_or("");
            if prev_synced != cur_val {
                let ui_cur = existing.read(cx).value().to_string();
                // 仅当输入框尚未被用户手改（仍等于上次同步值）时，将最新异步后端值回刷进输入框
                if ui_cur == prev_synced {
                    let next_s = cur_val.to_string();
                    existing.update(cx, |st, cx| st.set_value(next_s, window, cx));
                }
                self.text_input_last_backend
                    .insert(def.id.to_string(), cur_val.to_string());
            }
            return existing;
        }
        let lower_id = def.id.to_ascii_lowercase();
        let lower_fp = def.field_path.to_ascii_lowercase();
        let is_secret = lower_id.contains("key") && lower_id.contains("api")
            || lower_fp.contains("apikey")
            || lower_fp.contains("secret")
            || lower_fp.contains("password");
        let init_text = cur_val.to_string();
        let ph = if def.kind == ControlKind::PathPicker {
            i18n::t_or("", "输入或浏览文件夹路径...", "Enter or browse folder path...")
        } else {
            i18n::t_or(def.label_key, def.fallback_zh, def.fallback_en)
        };
        let input = cx.new(|cx| {
            let mut st = InputState::new(window, cx)
                .placeholder(ph)
                .default_value(init_text.clone());
            if is_secret {
                st = st.masked(true);
            }
            st
        });
        let sub = cx.subscribe_in(&input, window, move |this, state, ev: &InputEvent, _, cx| {
            if def.id == "cap-filename-tmpl" && matches!(ev, InputEvent::Change) {
                let next = state.read(cx).value().to_string();
                this.cap_tmpl_debounce_seq = this.cap_tmpl_debounce_seq.wrapping_add(1);
                let seq = this.cap_tmpl_debounce_seq;
                let commit_val = next.clone();
                cx.spawn(async move |weak, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(280))
                        .await;
                    let _ = weak.update(cx, |view, cx| {
                        if view.cap_tmpl_debounce_seq != seq {
                            return;
                        }
                        let existing = resolve_setting_display_string(&resolve_domain_value(
                            &view.domains,
                            def,
                        ));
                        if existing != commit_val {
                            view.text_input_last_backend
                                .insert(def.id.to_string(), commit_val.clone());
                            view.commit_setting(def, json!(commit_val), cx);
                        }
                    });
                })
                .detach();
                cx.notify();
                return;
            }
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                let next = state.read(cx).value().to_string();
                let existing = resolve_setting_display_string(&resolve_domain_value(&this.domains, def));
                if next != existing {
                    if def.id == "cap-filename-tmpl" {
                        this.cap_tmpl_debounce_seq = this.cap_tmpl_debounce_seq.wrapping_add(1);
                    }
                    this.text_input_last_backend
                        .insert(def.id.to_string(), next.clone());
                    this.commit_setting(def, json!(next), cx);
                }
            }
        });
        self._subscriptions.push(sub);
        self.text_input_last_backend
            .insert(def.id.to_string(), cur_val.to_string());
        self.text_inputs.insert(def.id.to_string(), input.clone());
        input
    }

    /// 执行 schema.rs 中的全部 ActionRow 主/次动作
    fn trigger_schema_action(
        &mut self,
        def: &'static SettingDef,
        secondary: bool,
        cx: &mut Context<Self>,
    ) {
        match (def.id, secondary) {
            ("gen-act-config-io", false) => {
                self.invoke_host_action(
                    "config.export",
                    json!({}),
                    i18n::t_or_str("", "配置文件导出流程已就绪", "Configuration export ready"),
                    cx,
                );
            }
            ("gen-act-config-io", true) => {
                self.invoke_host_action_and_refresh(
                    "config.import",
                    json!({}),
                    i18n::t_or_str("", "已从本地配置文件导入设置", "Settings imported from local file"),
                    "general",
                    cx,
                );
            }
            ("gen-act-logs", false) => {
                self.invoke_host_action(
                    "app.exportLogs",
                    json!({}),
                    i18n::t_or_str("", "诊断日志包已导出完成", "Diagnostic log bundle exported"),
                    cx,
                );
            }
            ("gen-act-logs", true) => {
                self.invoke_host_action(
                    "app.openLogDir",
                    json!({}),
                    i18n::t_or_str("", "已打开诊断日志所在目录", "Opened diagnostic logs folder"),
                    cx,
                );
            }
            ("gen-act-reset", _) => {
                if !self.reset_confirm_pending {
                    self.reset_confirm_pending = true;
                    self.toast_text = Some((
                        i18n::t_or_str(
                            "",
                            "危险操作确认：请再次点击「确认重置」以还原全部出厂默认值",
                            "Confirm destructive action: click 'Confirm Reset' again to restore all factory defaults",
                        ),
                        true,
                    ));
                    cx.notify();
                } else {
                    self.reset_confirm_pending = false;
                    self.invoke_host_action_and_refresh(
                        "config.reset",
                        json!({}),
                        i18n::t_or_str(
                            "",
                            "已重置全部设置为出厂默认值",
                            "All settings reset to factory defaults",
                        ),
                        "general",
                        cx,
                    );
                }
            }
            ("cap-act-try", _) => {
                self.invoke_host_action(
                    "capture.triggerScreenshot",
                    json!({}),
                    i18n::t_or_str(
                        "",
                        "已拉起原生 Direct2D 截图选区",
                        "Launched native Direct2D screenshot overlay",
                    ),
                    cx,
                );
            }
            ("rec-act-start", false) => {
                self.invoke_host_action(
                    "capture.toggleRecording",
                    json!({}),
                    i18n::t_or_str(
                        "",
                        "已启动区域屏幕录制选区",
                        "Started region screen recording selection",
                    ),
                    cx,
                );
            }
            ("rec-act-start", true) => {
                self.invoke_host_action(
                    "capture.toggleQuickFullscreenRecording",
                    json!({}),
                    i18n::t_or_str(
                        "",
                        "已触发全屏极速录屏",
                        "Triggered quick fullscreen recording",
                    ),
                    cx,
                );
            }
            ("wm-act-rescue", false) => {
                self.invoke_host_action(
                    "windowManager.execAction",
                    json!({ "action": "rescue_offscreen" }),
                    i18n::t_or_str(
                        "",
                        "已将屏外失踪窗口救援回主屏幕",
                        "Rescued offscreen windows back to primary monitor",
                    ),
                    cx,
                );
            }
            ("wm-act-rescue", true) => {
                self.invoke_host_action(
                    "windowManager.execAction",
                    json!({ "action": "restore_all_tray" }),
                    i18n::t_or_str(
                        "",
                        "已还原全部收纳至托盘的窗口",
                        "Restored all tray-minimized windows",
                    ),
                    cx,
                );
            }
            _ => {
                if !def.rpc_method.is_empty() {
                    let lbl = i18n::t_or_str(def.label_key, def.fallback_zh, def.fallback_en);
                    self.invoke_host_action(
                        def.rpc_method,
                        json!({}),
                        fmt_bilingual("已执行：{{label}}", "Executed: {{label}}", &[("label", lbl.as_str())]),
                        cx,
                    );
                }
            }
        }
    }

    // ── 通用 10 类设置控件引擎 (0 截断、0 假只读、支持单行恢复默认) ─────────
    fn render_setting_row(
        &mut self,
        def: &'static SettingDef,
        pal: GpuiPalette,
        is_first: bool,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        self.render_setting_row_impl(def, pal, is_first, is_narrow, false, window, cx)
    }

    /// 供专属结构化页签按 Schema ID 精准复用统一 SettingRow（共享修改标记、恢复默认、策略锁与依赖门禁，杜绝重复实现）
    pub(super) fn render_setting_row_by_id(
        &mut self,
        setting_id: &str,
        pal: GpuiPalette,
        is_first: bool,
        is_narrow: bool,
        suppress_child_indent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let def = tools3000_settings_model::find_setting_by_id(setting_id)?;
        if matches!(evaluate_dependency(&self.domains, def), DependencyEval::Hidden) {
            return None;
        }
        Some(
            self.render_setting_row_impl(
                def,
                pal,
                is_first,
                is_narrow,
                suppress_child_indent,
                window,
                cx,
            )
            .into_any_element(),
        )
    }

    fn render_setting_row_impl(
        &mut self,
        def: &'static SettingDef,
        pal: GpuiPalette,
        is_first: bool,
        is_narrow: bool,
        suppress_child_indent: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let row_title = i18n::t_or(def.label_key, def.fallback_zh, def.fallback_en);
        let row_desc = if def.desc_fallback_zh.is_empty() && def.desc_fallback_en.is_empty() {
            SharedString::default()
        } else {
            i18n::t_or(def.desc_key, def.desc_fallback_zh, def.desc_fallback_en)
        };

        if def.kind == ControlKind::InfoBanner {
            return h_dir()
                .w_full()
                .min_w_0()
                .px(px(16.0))
                .py(px(12.0))
                .when(!is_first, |r| r.border_t_1().border_color(pal.divider))
                .gap(px(10.0))
                .items_start()
                .bg(pal.surface_elevated)
                .child(lucide_svg("info", 15.0).text_color(pal.accent_text))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .items_start_dir()
                        .gap(px(2.0))
                        .child(
                            div()
                                .w_full()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(row_title),
                        )
                        .when(!row_desc.is_empty(), |c| {
                            c.child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(row_desc),
                            )
                        }),
                )
                .into_any_element();
        }

        let val = resolve_domain_value(&self.domains, def);
        let modified = is_modified(&self.domains, def);
        let dep_eval = evaluate_dependency(&self.domains, def);
        let policy_locked = is_setting_locked(&self.domains, def);
        let dep_disabled_hint: Option<SharedString> = match evaluate_dependency_hints(&self.domains, def) {
            Some((h_zh, h_en)) if !h_zh.is_empty() || !h_en.is_empty() => {
                Some(i18n::t_or("", h_zh, h_en))
            }
            _ => match dep_eval {
                DependencyEval::Disabled(_) => {
                    Some(i18n::t_or("", "前置条件未开启", "Prerequisite disabled"))
                }
                _ => None,
            },
        };
        let is_row_disabled = policy_locked || dep_disabled_hint.is_some();
        let is_child_row = !suppress_child_indent && def.depends_on.is_some();
        let is_inline_hk = def.kind == ControlKind::TextInput
            && matches!(
                def.id,
                "cap-sc-pin"
                    | "cap-sc-ocr"
                    | "cap-sc-translate"
                    | "cap-sc-qrcode"
                    | "cap-sc-scroll"
                    | "srch-preview-sc"
                    | "dlg-hk-jump"
                    | "dlg-hk-inline"
                    | "rem-shortcut"
            );
        // 按当前活跃语种的实际译文长度智能裁决分段器 vs 单选卡片，彻底防止德/俄/法/阿长词挤爆单行分段条
        let choice_labels: Vec<SharedString> = if def.kind == ControlKind::Choice {
            def.choices
                .iter()
                .map(|o| i18n::t_or(o.label_key, o.fallback_zh, o.fallback_en))
                .collect()
        } else {
            Vec::new()
        };
        let max_choice_visual_units = choice_labels
            .iter()
            .map(|s| {
                s.chars()
                    .map(|c| if c.is_ascii() { 1usize } else { 2usize })
                    .sum::<usize>()
            })
            .max()
            .unwrap_or(0);
        let total_choice_visual_units: usize = choice_labels
            .iter()
            .map(|s| {
                s.chars()
                    .map(|c| if c.is_ascii() { 1usize } else { 2usize })
                    .sum::<usize>()
            })
            .sum();
        // 统一单选控件美学：2~4 项常规短/中选项一律居右精致分段器，彻底废除占满整行的笨重宽框圆点卡片；
        // 仅在多语种超长文案或 >=5 项时平滑退化为轻盈分段换行或中性微晶胶囊，确保全站高度一致。
        let choice_use_inline_segmented = def.kind == ControlKind::Choice
            && def.choices.len() <= 4
            && max_choice_visual_units <= 20
            && total_choice_visual_units <= 54;
        let stacked_control = is_narrow
            || (def.kind == ControlKind::Choice && !choice_use_inline_segmented)
            || matches!(def.kind, ControlKind::PathPicker | ControlKind::ColorPicker)
            || (def.kind == ControlKind::TextInput && !is_inline_hk);

        let control_el = match def.kind {
            ControlKind::Toggle => {
                let cur = val.as_bool().unwrap_or(false);
                Switch::new(SharedString::from(format!("sw-{}", def.id)))
                    .checked(cur)
                    .on_change(cx.listener(move |this, checked, _, cx| {
                        this.commit_setting(def, json!(*checked), cx);
                    }))
                    .into_any_element()
            }
            ControlKind::IntStepper => {
                let cur = val
                    .as_i64()
                    .or_else(|| val.as_f64().map(|f| f.round() as i64))
                    .unwrap_or(def.min_val as i64);
                let step = (def.step_val as i64).max(1);
                let min_v = def.min_val as i64;
                let max_v = def.max_val as i64;
                let unit = def.unit;
                let val_text = if unit.is_empty() {
                    cur.to_string()
                } else {
                    format!("{cur} {unit}")
                };
                h_flex()
                    .gap(px(5.0))
                    .items_center()
                    .flex_shrink_0()
                    .child(
                        std_button(SharedString::from(format!("dec-{}", def.id)), "-", BTN_H_COMPACT)
                            .outline()
                            .w(px(BTN_H_COMPACT))
                            .px(px(0.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = (cur - step).clamp(min_v, max_v);
                                this.commit_setting(def, json!(next), cx);
                            })),
                    )
                    .child(
                        div()
                            .min_w(px(52.0))
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .px(crate::typography::spx(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.input_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .tabular_nums()
                            .whitespace_nowrap()
                            .text_color(pal.text_primary)
                            .child(ltr_isolate(&val_text)),
                    )
                    .child(
                        std_button(SharedString::from(format!("inc-{}", def.id)), "+", BTN_H_COMPACT)
                            .outline()
                            .w(px(BTN_H_COMPACT))
                            .px(px(0.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = (cur + step).clamp(min_v, max_v);
                                this.commit_setting(def, json!(next), cx);
                            })),
                    )
                    .into_any_element()
            }
            ControlKind::FloatStepper => {
                let raw_f = val
                    .as_f64()
                    .or_else(|| default_value(def).as_f64())
                    .unwrap_or_else(|| float_stepper_from_hundredths(def.min_val));
                let cur_h = float_stepper_to_hundredths(raw_f).clamp(def.min_val, def.max_val);
                let step_h = def.step_val.max(1);
                let display_f = float_stepper_from_hundredths(cur_h);
                let unit = def.unit;
                let formatted = if unit == "x" {
                    format!("{display_f:.2}x")
                } else if unit == "%" {
                    format!("{:.0}% ({display_f:.2})", display_f * 100.0)
                } else if unit.is_empty() {
                    format!("{display_f:.2}")
                } else {
                    format!("{display_f:.2} {unit}")
                };
                h_flex()
                    .gap(px(5.0))
                    .items_center()
                    .flex_shrink_0()
                    .child(
                        std_button(SharedString::from(format!("fdec-{}", def.id)), "-", BTN_H_COMPACT)
                            .outline()
                            .w(px(BTN_H_COMPACT))
                            .px(px(0.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next_h = (cur_h - step_h).clamp(def.min_val, def.max_val);
                                let next_f = float_stepper_from_hundredths(next_h);
                                this.commit_setting(def, json!(next_f), cx);
                            })),
                    )
                    .child(
                        div()
                            .min_w(px(60.0))
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .px(crate::typography::spx(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.input_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .tabular_nums()
                            .whitespace_nowrap()
                            .text_color(pal.text_primary)
                            .child(ltr_isolate(&formatted)),
                    )
                    .child(
                        std_button(SharedString::from(format!("finc-{}", def.id)), "+", BTN_H_COMPACT)
                            .outline()
                            .w(px(BTN_H_COMPACT))
                            .px(px(0.0))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next_h = (cur_h + step_h).clamp(def.min_val, def.max_val);
                                let next_f = float_stepper_from_hundredths(next_h);
                                this.commit_setting(def, json!(next_f), cx);
                            })),
                    )
                    .into_any_element()
            }
            ControlKind::Choice => {
                // 全站统一单选视觉语言：
                // - 2~4 项：统一使用精致滑轨分段器（常规与标题同行居右；超长多语种自动折行且不撑成巨型圆点方框）
                // - >=5 项：使用统一克制中性微晶胶囊流（selectable_chip），彻底消灭同页 3 种单选形态割裂
                let cur_s = val
                    .as_str()
                    .map(|s| s.to_string())
                    .or_else(|| val.as_i64().map(|n| n.to_string()))
                    .or_else(|| val.as_f64().map(|f| format!("{f}")))
                    .unwrap_or_default();
                if def.choices.len() <= 4 {
                    segmented_track(pal)
                        .flex_wrap()
                        .when(!choice_use_inline_segmented || is_narrow, |el| el.max_w_full())
                        .children(def.choices.iter().enumerate().map(|(idx, opt)| {
                            let active = cur_s.eq_ignore_ascii_case(opt.value)
                                || (cur_s.parse::<f64>().ok().zip(opt.value.parse::<f64>().ok()))
                                    .map(|(a, b)| (a - b).abs() < 1e-6)
                                    .unwrap_or(false);
                            let next_val = opt.value;
                            let opt_label = choice_labels
                                .get(idx)
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| {
                                    i18n::t_or_str(opt.label_key, opt.fallback_zh, opt.fallback_en)
                                });
                            segmented_item(
                                SharedString::from(format!("ch-{}-{idx}", def.id)),
                                opt_label,
                                active,
                                24.0,
                                pal,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.commit_setting(def, json!(next_val), cx);
                            }))
                        }))
                        .into_any_element()
                } else {
                    h_dir()
                        .w_full()
                        .gap(px(6.0))
                        .flex_wrap()
                        .items_center()
                        .children(def.choices.iter().enumerate().map(|(idx, opt)| {
                            let active = cur_s.eq_ignore_ascii_case(opt.value)
                                || (cur_s.parse::<f64>().ok().zip(opt.value.parse::<f64>().ok()))
                                    .map(|(a, b)| (a - b).abs() < 1e-6)
                                    .unwrap_or(false);
                            let next_val = opt.value;
                            let opt_label = choice_labels
                                .get(idx)
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| {
                                    i18n::t_or_str(opt.label_key, opt.fallback_zh, opt.fallback_en)
                                });
                            selectable_chip(
                                SharedString::from(format!("ch-{}-{idx}", def.id)),
                                opt_label,
                                active,
                                pal,
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.commit_setting(def, json!(next_val), cx);
                            }))
                        }))
                        .into_any_element()
                }
            }
            ControlKind::TextInput => {
                let cur_str = resolve_setting_display_string(&val);
                if is_inline_hk {
                    // 全站统一世界级实体录键槽体验：一键录制 + 一键清空
                    let allow_single = def.id.starts_with("cap-sc-");
                    let target_key = format!("setting:{}", def.id);
                    let is_rec_inline =
                        self.inline_hotkey_target.as_deref() == Some(target_key.as_str());
                    let cur_preview = cur_str.trim().to_string();
                    let tk = target_key.clone();
                    let inline_slot_tip = if allow_single {
                        i18n::t_or_str("", "点击后按键盘键、鼠标中键或侧键录制 (Esc 取消)", "Click and press key, middle click, or mouse X1/X2 (Esc to cancel)")
                    } else {
                        i18n::t_or_str("", "点击键帽槽直接按下快捷键录制 (Esc 取消)", "Click slot and press keys to record shortcut (Esc to cancel)")
                    };
                    h_dir()
                        .gap(px(6.0))
                        .items_center()
                        .flex_shrink_0()
                        .child(
                            div()
                                .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                    cx.stop_propagation();
                                })
                                .child(
                                    hotkey_recorder_slot(
                                        SharedString::from(format!("irec-{}", def.id)),
                                        is_rec_inline,
                                        false,
                                        pal,
                                    )
                                    .tooltip(move |w, cx| Tooltip::new(inline_slot_tip.clone()).build(w, cx))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if is_rec_inline {
                                            this.cancel_hotkey_recording(cx);
                                        } else {
                                            this.begin_inline_hotkey_recording(
                                                tk.clone(),
                                                allow_single,
                                                cx,
                                            );
                                        }
                                    }))
                                    .child(if is_rec_inline {
                                        hotkey_recording_prompt(
                                            i18n::t_or("", "请按键... (Esc)", "Press keys... (Esc)"),
                                            pal,
                                        )
                                        .into_any_element()
                                    } else if cur_preview.is_empty() {
                                        hotkey_empty_prompt(
                                            i18n::t_or("", "未绑定 · 点击录制", "Unbound · Click to record"),
                                            pal,
                                        )
                                        .into_any_element()
                                    } else {
                                        kbd_combo(&cur_preview, pal).into_any_element()
                                    }),
                                ),
                        )
                        .when(!cur_preview.is_empty() && !is_rec_inline, |row| {
                            row.child(
                                icon_button(
                                    SharedString::from(format!("iclr-{}", def.id)),
                                    "x",
                                    i18n::t_or("", "清空此快捷键绑定", "Clear this shortcut"),
                                    BTN_H_COMPACT,
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.commit_setting(def, json!(""), cx);
                                })),
                            )
                        })
                        .into_any_element()
                } else if def.id == "cap-filename-tmpl" {
                    self.render_capture_filename_template_editor(def, &cur_str, pal, window, cx)
                        .into_any_element()
                } else {
                    let inp_entity = self.ensure_setting_input(def, &cur_str, window, cx);
                    let lower_fp = def.field_path.to_ascii_lowercase();
                    let is_secret = lower_fp.contains("apikey")
                        || lower_fp.contains("secret")
                        || lower_fp.contains("password");
                    let inp_for_save = inp_entity.clone();
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .gap(px(8.0))
                        .items_center()
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&inp_entity)
                                    .cleanable(true)
                                    .when(is_secret, |i| i.mask_toggle()),
                            ),
                        )
                        .child(
                            std_button(
                                SharedString::from(format!("save-txt-{}", def.id)),
                                i18n::t_or("common.save", "保存", "Save"),
                                BTN_H_STANDARD,
                            )
                            .outline()
                            .icon(t3k_btn_icon("check"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = inp_for_save.read(cx).value().to_string();
                                this.commit_setting(def, json!(next), cx);
                            })),
                        )
                        .into_any_element()
                }
            }
            ControlKind::PathPicker => {
                let cur_str = resolve_setting_display_string(&val);
                let inp_entity = self.ensure_setting_input(def, &cur_str, window, cx);
                let inp_for_save = inp_entity.clone();
                let cur_for_open = cur_str.clone();
                let domain_for_open = def.domain;
                let browse_rpc = match def.domain {
                    "capture" | "recording" => "capture.browseDirectory",
                    "search" => "search.browseExcludeDirectory",
                    "window_manager" => "windowManager.browseFolder",
                    _ => "backup.browseDirectory",
                };
                h_dir()
                    .w_full()
                    .gap(px(6.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(220.0))
                            .child(Input::new(&inp_entity).cleanable(true)),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("browse-{}", def.id)),
                            i18n::t_or("common.browse", "浏览...", "Browse..."),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .icon(t3k_btn_icon("folder-open"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !is_ipc_connected() {
                                this.toast_text = Some((
                                    i18n::t_or_str(
                                        "",
                                        "独立预览模式无法弹出系统文件夹选择框",
                                        "System folder picker is unavailable in standalone preview mode",
                                    ),
                                    true,
                                ));
                                cx.notify();
                                return;
                            }
                            let q = this.pending_action_results.clone();
                            let dirty = this.async_dirty.clone();
                            let tag = format!("_path_pick:{}", def.id);
                            call_rpc("settings", browse_rpc, json!({}), move |val| {
                                if let Ok(mut g) = q.lock() {
                                    g.push((tag, val));
                                }
                                dirty.store(true, Ordering::Release);
                            });
                        })),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("save-path-{}", def.id)),
                            i18n::t_or("common.apply", "应用", "Apply"),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let next = inp_for_save.read(cx).value().trim().to_string();
                            this.commit_setting(def, json!(next), cx);
                        })),
                    )
                    .when(!def.secondary_action.is_empty(), |row| {
                        let sec_lbl = i18n::t_or(
                            "",
                            def.secondary_action,
                            action_label_en(def.secondary_action),
                        );
                        row.child(
                            std_button(
                                SharedString::from(format!("open-path-{}", def.id)),
                                sec_lbl,
                                BTN_H_STANDARD,
                            )
                            .ghost()
                            .icon(t3k_btn_icon("external-link"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                match domain_for_open {
                                    "recording" => this.invoke_host_action(
                                        "capture.openSaveDirectory",
                                        json!({ "path": cur_for_open, "kind": "recording" }),
                                        i18n::t_or_str(
                                            "",
                                            "已在文件管理器中打开录屏目录",
                                            "Opened recordings folder in File Explorer",
                                        ),
                                        cx,
                                    ),
                                    "capture" => this.invoke_host_action(
                                        "capture.openSaveDirectory",
                                        json!({ "path": cur_for_open, "kind": "capture" }),
                                        i18n::t_or_str(
                                            "",
                                            "已在文件管理器中打开截图目录",
                                            "Opened screenshots folder in File Explorer",
                                        ),
                                        cx,
                                    ),
                                    _ => this.invoke_host_action(
                                        "system.openFolder",
                                        json!({ "path": cur_for_open }),
                                        i18n::t_or_str(
                                            "",
                                            "已在文件管理器中打开目录",
                                            "Opened folder in File Explorer",
                                        ),
                                        cx,
                                    ),
                                }
                            })),
                        )
                    })
                    .into_any_element()
            }
            ControlKind::ColorPicker => {
                let cur_col = val.as_str().unwrap_or("auto").to_string();
                let hex_inp = self.ensure_setting_input(def, &cur_col, window, cx);
                let hex_inp_apply = hex_inp.clone();
                let is_contrast_auto = def.id == "kc-mod-txt-col";
                let active_label = if is_contrast_auto && cur_col.eq_ignore_ascii_case("auto") {
                    i18n::t_or("", "智能高对比 (黑/白)", "Auto High-Contrast (B/W)")
                } else {
                    COLOR_PICKER_SWATCHES
                        .iter()
                        .find(|(hv, _, _)| cur_col.eq_ignore_ascii_case(hv))
                        .map(|(hv, zh, _)| localized_color_swatch_name(hv, zh))
                        .unwrap_or_else(|| i18n::t_or("", "自定义 HEX", "Custom HEX"))
                };
                h_dir()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .flex_wrap()
                    .children(COLOR_PICKER_SWATCHES.iter().map(|(hex_val, name_zh, preview_hex)| {
                        let active = cur_col.eq_ignore_ascii_case(hex_val);
                        let is_auto = *hex_val == "auto";
                        let swatch_hex = if is_auto { pal.accent_hex } else { *preview_hex };
                        let next_val = *hex_val;
                        let tip_lbl = if is_auto && is_contrast_auto {
                            i18n::t_or(
                                "",
                                "自动高对比（依据底色亮度智能切换纯黑或纯白）",
                                "Auto high-contrast (automatically picks black or white for background luminance)",
                            )
                        } else {
                            localized_color_swatch_name(hex_val, name_zh)
                        };
                        let swatch_dot = if is_auto && is_contrast_auto {
                            h_flex()
                                .size(px(18.0))
                                .rounded(px(99.0))
                                .overflow_hidden()
                                .border_1()
                                .border_color(pal.border_strong)
                                .child(div().w(px(9.0)).h_full().bg(gpui_kit::rgb(0x111827)))
                                .child(div().w(px(9.0)).h_full().bg(gpui_kit::rgb(0xF8FAFC)))
                                .into_any_element()
                        } else {
                            div()
                                .size(px(18.0))
                                .rounded(px(99.0))
                                .bg(crate::theme_bridge::calibrated_rgb(swatch_hex))
                                .border_1()
                                .border_color(pal.border_subtle)
                                .into_any_element()
                        };
                        div()
                            .id(SharedString::from(format!("col-{}-{}", def.id, hex_val)))
                            .size(px(26.0))
                            .rounded(px(99.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .when(active, |el| el.border_2().border_color(pal.accent))
                            .when(!active, |el| {
                                el.border_1()
                                    .border_color(gpui_kit::transparent_black())
                                    .hover(move |s| s.border_color(pal.border_strong))
                            })
                            .tooltip(move |w, cx| Tooltip::new(tip_lbl.clone()).build(w, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.commit_setting(def, json!(next_val), cx);
                            }))
                            .child(swatch_dot)
                    }))
                    .child(
                        h_dir()
                            .gap(px(4.0))
                            .items_center()
                            .child(div().w(px(108.0)).child(Input::new(&hex_inp)))
                            .child(
                                std_button(
                                    SharedString::from(format!("col-apply-{}", def.id)),
                                    i18n::t_or("common.apply", "应用", "Apply"),
                                    BTN_H_COMPACT,
                                )
                                .outline()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let next = hex_inp_apply.read(cx).value().trim().to_string();
                                    if !next.is_empty() {
                                        this.commit_setting(def, json!(next), cx);
                                    }
                                })),
                            ),
                    )
                    .child(
                        div()
                            .px(px(2.0))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(active_label),
                    )
                    .into_any_element()
            }
            ControlKind::HotkeyRow => {
                let hk_name = if !def.hotkey_or_action.is_empty() {
                    def.hotkey_or_action
                } else {
                    def.field_path
                };
                let raw = val.as_str().map(str::trim).unwrap_or("");
                let is_rec = self.recording_hotkey.as_deref() == Some(hk_name);
                let conflict = self.hotkey_conflicts.get(hk_name).cloned();
                let supports_excl = hotkey_supports_app_exclusion(hk_name);
                let excl_apps: Vec<String> = self
                    .per_hotkey_exclusions
                    .get(hk_name)
                    .cloned()
                    .unwrap_or_default();
                let user_fs_exempt = self.is_hotkey_user_fullscreen_exempt(hk_name);
                let fullscreen_mode = self.current_fullscreen_mode();
                let show_bare_single_hint = !raw.is_empty()
                    && !is_rec
                    && !user_fs_exempt
                    && is_bare_single_key_hotkey(raw)
                    && !fullscreen_mode.eq_ignore_ascii_case("off");
                let sided_suggestion = if !raw.is_empty() && !is_rec {
                    sided_space_hotkey_suggestion(raw)
                } else {
                    None
                };
                let setting_row_group = SharedString::from(format!("setting-row-{}", def.id));
                let hk_start = hk_name.to_string();
                let hk_clear = hk_name.to_string();
                let hk_excl_name = hk_name.to_string();
                let hk_side_name = hk_name.to_string();
                let hk_slot_tip = i18n::t_or_str(
                    "",
                    "点击录制新的全局快捷键 (Esc 取消)",
                    "Click to record a new global shortcut (Esc to cancel)",
                );

                v_flex()
                    .items_end_dir()
                    .flex_shrink_0()
                    .gap(px(5.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .when(user_fs_exempt, |row| {
                                row.child(status_pill(
                                    pal.success,
                                    i18n::t_or("", "全屏强制生效", "Active in Fullscreen"),
                                    pal,
                                ))
                            })
                            .when(supports_excl, |row| {
                                row.child(
                                    hotkey_exclusion_trigger(
                                        SharedString::from(format!("hk-excl-{}", def.id)),
                                        setting_row_group.clone(),
                                        &excl_apps,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.open_hotkey_exclusion_modal(hk_excl_name.clone(), cx);
                                    })),
                                )
                            })
                            .child(
                                div()
                                    .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        hotkey_recorder_slot(
                                            SharedString::from(format!("hk-slot-{}", def.id)),
                                            is_rec,
                                            conflict.is_some(),
                                            pal,
                                        )
                                        .tooltip(move |w, cx| Tooltip::new(hk_slot_tip.clone()).build(w, cx))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if is_rec {
                                                this.cancel_hotkey_recording(cx);
                                            } else {
                                                this.begin_hotkey_recording(hk_start.clone(), cx);
                                            }
                                        }))
                                        .child(if is_rec {
                                            hotkey_recording_prompt(
                                                i18n::t_or(
                                                    "",
                                                    "请按下快捷键... (Esc 取消)",
                                                    "Press shortcut... (Esc to cancel)",
                                                ),
                                                pal,
                                            )
                                            .into_any_element()
                                        } else if raw.is_empty() {
                                            hotkey_empty_prompt(
                                                i18n::t_or(
                                                    "",
                                                    "未绑定 · 点击录制",
                                                    "Unbound · Click to record",
                                                ),
                                                pal,
                                            )
                                            .into_any_element()
                                        } else {
                                            kbd_combo(raw, pal).into_any_element()
                                        }),
                                    ),
                            )
                            .when(!raw.is_empty() && !is_rec, |row| {
                                row.child(
                                    icon_button(
                                        SharedString::from(format!("hk-clr-{}", def.id)),
                                        "x",
                                        i18n::t_or("", "清空此快捷键绑定", "Clear this shortcut"),
                                        BTN_H_COMPACT,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_hotkey_binding(&hk_clear, "", cx);
                                    })),
                                )
                            }),
                    )
                    .when(show_bare_single_hint, |col| {
                        col.child(
                            h_dir()
                                .max_w(px(360.0))
                                .gap(px(4.5))
                                .items_center()
                                .child(
                                    lucide_svg("info", 12.0)
                                        .flex_shrink_0()
                                        .text_color(pal.warning),
                                )
                                .child(
                                    div()
                                        .min_w_0()
                                        .whitespace_normal()
                                        .text_end_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or(
                                            "",
                                            "裸单键在全屏游戏中默认避让；如需游戏内生效可点右侧避让按钮勾选豁免或改用组合键",
                                            "Bare single keys yield in fullscreen games by default; open the exclusion button to exempt it or use a combo key",
                                        )),
                                ),
                        )
                    })
                    .when_some(sided_suggestion, |col, (target_combo, lbl_zh, lbl_en)| {
                        let hk_target = hk_side_name.clone();
                        col.child(
                            h_dir()
                                .max_w(px(380.0))
                                .gap(px(6.0))
                                .items_center()
                                .flex_wrap()
                                .justify_end()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or(
                                            "",
                                            "未限定左右侧别，可切换为：",
                                            "Unsided modifier; switch to:",
                                        )),
                                )
                                .child(
                                    selectable_chip(
                                        SharedString::from(format!("hk-side-{}", def.id)),
                                        i18n::t_or_str("", lbl_zh, lbl_en),
                                        false,
                                        pal,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_hotkey_binding(&hk_target, target_combo, cx);
                                    })),
                                ),
                        )
                    })
                    .when_some(conflict, |col, msg| {
                        let conflict_text = fmt_bilingual(
                            "冲突：{{msg}}",
                            "Conflict: {{msg}}",
                            &[("msg", msg.as_str())],
                        );
                        col.child(
                            h_dir()
                                .gap(px(4.0))
                                .items_center()
                                .child(lucide_svg("circle-alert", 12.5).text_color(pal.danger))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.danger)
                                        .child(conflict_text),
                                ),
                        )
                    })
                    .into_any_element()
            }
            ControlKind::ActionRow => {
                let primary_label = if def.id == "gen-act-reset" && self.reset_confirm_pending {
                    i18n::t_or("", "确认重置全部设置", "Confirm Reset All Settings")
                } else if !def.hotkey_or_action.is_empty() {
                    i18n::t_or(
                        "",
                        def.hotkey_or_action,
                        action_label_en(def.hotkey_or_action),
                    )
                } else {
                    i18n::t_or("", "执行", "Run")
                };
                h_dir()
                    .gap(px(6.0))
                    .items_center()
                    .flex_wrap()
                    .flex_shrink_0()
                    .child(
                        std_button(
                            SharedString::from(format!("act1-{}", def.id)),
                            primary_label,
                            BTN_H_STANDARD,
                        )
                        .when(def.danger_action, |b| b.danger())
                        .when(!def.danger_action, |b| b.outline())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.trigger_schema_action(def, false, cx);
                        })),
                    )
                    .when(!def.secondary_action.is_empty(), |row| {
                        let sec_lbl = i18n::t_or(
                            "",
                            def.secondary_action,
                            action_label_en(def.secondary_action),
                        );
                        row.child(
                            std_button(
                                SharedString::from(format!("act2-{}", def.id)),
                                sec_lbl,
                                BTN_H_STANDARD,
                            )
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.trigger_schema_action(def, true, cx);
                            })),
                        )
                    })
                    .into_any_element()
            }
            ControlKind::InfoBanner => div().into_any_element(),
        };

        let label_block = v_flex()
            .flex_1()
            .min_w_0()
            .items_start_dir()
            .gap(px(2.5))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .gap(px(6.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(row_title),
                    )
                    .when(modified && !policy_locked, |r| {
                        r.child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .flex_shrink_0()
                                .rounded(px(R_CHIP))
                                .bg(pal.accent_soft)
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .whitespace_nowrap()
                                .text_color(pal.accent_text)
                                .child(i18n::t_or("common.modified", "已修改", "Modified")),
                        )
                        .child(
                            icon_button(
                                SharedString::from(format!("rst-{}", def.id)),
                                "rotate-ccw",
                                i18n::t_or("common.resetDefault", "恢复默认设置", "Reset to default"),
                                24.0,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let dft = default_value(def);
                                if let Some(inp) = this.text_inputs.get(def.id).cloned() {
                                    let s = dft.as_str().unwrap_or("").to_string();
                                    this.text_input_last_backend
                                        .insert(def.id.to_string(), s.clone());
                                    inp.update(cx, |st, cx| st.set_value(s, window, cx));
                                }
                                this.commit_setting(def, dft, cx);
                            })),
                        )
                    })
                    .when(policy_locked, |r| {
                        r.child(
                            h_dir()
                                .px(px(7.0))
                                .py(px(1.5))
                                .gap(px(4.0))
                                .flex_shrink_0()
                                .items_center()
                                .rounded(px(R_CHIP))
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
                                ),
                        )
                    })
                    .when(!policy_locked, |r| {
                        r.when_some(dep_disabled_hint, |r2, hint| {
                            r2.child(
                                div()
                                    .px(px(6.5))
                                    .py(px(1.0))
                                    .max_w_full()
                                    .rounded(px(R_CHIP))
                                    .bg(pal.control_track)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_color(pal.text_muted)
                                    .child(hint),
                            )
                        })
                    }),
            )
            .when(!row_desc.is_empty(), |col| {
                col.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .line_height(crate::typography::spx(18.0))
                        .text_color(pal.text_muted)
                        .child(row_desc),
                )
            });

        // 2~4 项分段选择器在堆叠布局下必须贴合内容宽，严禁被 v_flex 默认 stretch 拉成右侧空心死灰槽
        let is_compact_segmented_choice =
            def.kind == ControlKind::Choice && def.choices.len() <= 4;

        // 当企业策略锁定或前置父开关关闭时，包裹交互屏蔽盾并柔和降透明，杜绝误点绕过
        let wrapped_control = if is_row_disabled {
            let inner = div()
                .relative()
                .when(stacked_control && !is_compact_segmented_choice, |d| d.w_full())
                .when(stacked_control && is_compact_segmented_choice, |d| d.max_w_full().min_w_0())
                .when(!stacked_control, |d| d.flex_shrink_0())
                .opacity(0.42)
                .child(control_el)
                .child(
                    div()
                        .id(SharedString::from(format!("dis-shield-{}", def.id)))
                        .absolute()
                        .inset_0()
                        .occlude()
                        .on_mouse_down(gpui_kit::MouseButton::Left, |_, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                        }),
                );
            if stacked_control && is_compact_segmented_choice {
                h_dir().w_full().min_w_0().items_center().child(inner).into_any_element()
            } else {
                inner.into_any_element()
            }
        } else if stacked_control && is_compact_segmented_choice {
            h_dir().w_full().min_w_0().items_center().child(control_el).into_any_element()
        } else if stacked_control {
            div().w_full().min_w_0().child(control_el).into_any_element()
        } else {
            div().flex_shrink_0().child(control_el).into_any_element()
        };

        let start_pad = if is_child_row { 26.0 } else { 16.0 };
        let row_group = SharedString::from(format!("setting-row-{}", def.id));
        let hover_highlight = matches!(def.kind, ControlKind::HotkeyRow) && !is_row_disabled;

        if stacked_control {
            v_flex()
                .group(row_group)
                .w_full()
                .min_w_0()
                .relative()
                .when(!rtl, |row| row.pl(px(start_pad)).pr(px(16.0)))
                .when(rtl, |row| row.pr(px(start_pad)).pl(px(16.0)))
                .py(px(12.0))
                .when(!is_first, |row| row.border_t_1().border_color(pal.divider))
                .when(is_row_disabled, |row| row.bg(pal.wash))
                .when(hover_highlight, |row| row.hover(move |s| s.bg(pal.wash)))
                .gap(px(11.0))
                .when(is_child_row, |row| {
                    row.child(
                        div()
                            .absolute()
                            .when(!rtl, |d| d.left(px(14.0)))
                            .when(rtl, |d| d.right(px(14.0)))
                            .top(px(8.0))
                            .bottom(px(8.0))
                            .w(px(2.0))
                            .rounded(px(2.0))
                            .bg(pal.border_subtle),
                    )
                })
                .child(label_block)
                .child(wrapped_control)
                .into_any_element()
        } else {
            h_dir()
                .group(row_group)
                .w_full()
                .min_w_0()
                .relative()
                .when(!rtl, |row| row.pl(px(start_pad)).pr(px(16.0)))
                .when(rtl, |row| row.pr(px(start_pad)).pl(px(16.0)))
                .py(px(12.0))
                .when(!is_first, |row| row.border_t_1().border_color(pal.divider))
                .when(is_row_disabled, |row| row.bg(pal.wash))
                .when(hover_highlight, |row| row.hover(move |s| s.bg(pal.wash)))
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .when(is_child_row, |row| {
                    row.child(
                        div()
                            .absolute()
                            .when(!rtl, |d| d.left(px(14.0)))
                            .when(rtl, |d| d.right(px(14.0)))
                            .top(px(8.0))
                            .bottom(px(8.0))
                            .w(px(2.0))
                            .rounded(px(2.0))
                            .bg(pal.border_subtle),
                    )
                })
                .child(label_block)
                .child(wrapped_control)
                .into_any_element()
        }
    }

    // ── Linear × macOS × Arke 静谧精致导航侧栏（232px 展开态 / 52px 紧凑图标导轨，全面支持 RTL 镜像） ──
    fn render_sidebar(
        &self,
        pal: GpuiPalette,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let visible_pages: Vec<_> = PAGES
            .iter()
            .filter(|p| is_page_visible_in_sidebar(p, &self.active_plugins))
            .collect();
        let groups: [(PageCategory, SharedString); 3] = [
            (PageCategory::System, i18n::t_or("", "系统", "System")),
            (PageCategory::CoreTools, i18n::t_or("", "效率工具", "Core Tools")),
            (PageCategory::Insights, i18n::t_or("", "洞察与关于", "Insights & About")),
        ];
        let feedback_tip = i18n::t_or_str(
            "",
            "问题反馈与诊断打包",
            "Feedback & Diagnostic Logs",
        );
        let onboarding_tip = i18n::t_or_str("", "打开使用引导", "Open Getting Started Guide");

        if collapsed {
            let fb_tip = feedback_tip.clone();
            let ob_tip = onboarding_tip.clone();
            return v_flex()
                .w(px(52.0))
                .h_full()
                .flex_shrink_0()
                .bg(pal.sidebar_bg)
                .border_end_1()
                .border_color(pal.border_hairline)
                .pt(px(6.0))
                .pb(px(6.0))
                .px(px(6.0))
                .gap(px(6.0))
                .items_center()
                .child(
                    v_flex()
                        .flex_1()
                        .w_full()
                        .items_center()
                        .gap(px(2.0))
                        .children(visible_pages.into_iter().map(|page| {
                            let pid = page.id.to_string();
                            let active = self.active_page == page.id && self.search_query.trim().is_empty();
                            let tip_text =
                                i18n::t_or(page.label_key, page.fallback_zh, page.fallback_en);
                            div()
                                .id(SharedString::from(format!("rail-{}", page.id)))
                                .relative()
                                .size(px(32.0))
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .when(active, |el| {
                                    el.bg(pal.nav_active_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .shadow(pill_shadows(pal.dark))
                                })
                                .when(!active, |el| {
                                    el.bg(gpui_kit::transparent_black())
                                        .hover(move |s| s.bg(pal.wash))
                                })
                                .tooltip(move |w, cx| Tooltip::new(tip_text.clone()).build(w, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(&pid, None, cx);
                                }))
                                .when(active, |el| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .when(!rtl, |d| d.left(px(0.0)))
                                            .when(rtl, |d| d.right(px(0.0)))
                                            .top(px(9.0))
                                            .w(px(2.5))
                                            .h(px(14.0))
                                            .rounded(px(2.0))
                                            .bg(pal.accent),
                                    )
                                })
                                .child(mono_nav_icon(nav_icon_name(page.id), active, pal, 14.5))
                        }))
                        .overflow_y_scrollbar(),
                )
                .child(flat_divider(pal))
                .child(
                    v_flex()
                        .w_full()
                        .gap(px(3.0))
                        .items_center()
                        .child(
                            div()
                                .id("rail-feedback")
                                .size(px(28.0))
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.wash))
                                .tooltip(move |w, cx| Tooltip::new(fb_tip.clone()).build(w, cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.feedback_result = None;
                                    this.active_modal = Some(ActiveModal::Feedback);
                                    cx.notify();
                                }))
                                .child(lucide_svg("message-square-plus", 14.0).text_color(pal.text_secondary)),
                        )
                        .child(
                            div()
                                .id("rail-onboarding")
                                .size(px(28.0))
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(pal.wash))
                                .tooltip(move |w, cx| Tooltip::new(ob_tip.clone()).build(w, cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_onboarding_modal(cx);
                                }))
                                .child(lucide_svg("compass", 14.0).text_color(pal.text_secondary)),
                        ),
                )
                .into_any_element();
        }

        let clear_search_tip = i18n::t_or_str("common.clear", "清空搜索", "Clear search");

        // 展开态 232px 静谧精密侧栏（RTL 自动镜像至右侧 + 逻辑末端 1px 细分隔线，随全局 UI 缩放同步）
        v_flex()
            .w(spx(232.0))
            .h_full()
            .flex_shrink_0()
            .bg(pal.sidebar_bg)
            .border_end_1()
            .border_color(pal.border_hairline)
            .pt(spx(6.0))
            .gap(spx(8.0))
            // 1. 对标 WebView2 侧栏顶部清透搜索框（内置 Ctrl+K 柔和提示徽章）
            .child(
                div().w_full().px(spx(10.0)).child(
                    h_dir()
                        .h(spx(32.0))
                        .w_full()
                        .items_center()
                        .gap(spx(6.0))
                        .px(spx(9.0))
                        .rounded(spx(8.0))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .child(lucide_svg("search", scale_dim(13.5)).text_color(pal.text_muted))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.search_input).appearance(false),
                            ),
                        )
                        .when(!self.search_query.trim().is_empty(), |row| {
                            let tip = clear_search_tip.clone();
                            row.child(
                                clear_search_capsule("settings-clear-search", None, pal)
                                    .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.search_query.clear();
                                        this.search_input.update(cx, |st, cx| {
                                            st.set_value(String::new(), window, cx);
                                            st.focus(window, cx);
                                        });
                                        cx.notify();
                                    })),
                            )
                        })
                        .when(self.search_query.trim().is_empty(), |row| {
                            row.child(
                                div()
                                    .px(px(5.5))
                                    .py(px(1.0))
                                    .flex_shrink_0()
                                    .rounded(px(5.0))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .whitespace_nowrap()
                                    .text_color(pal.text_muted)
                                    .child(ltr_isolate("Ctrl+K")),
                            )
                        }),
                ),
            )
            // 2. 24 页世界级黄金排版导航列表（支持全语种截断 + 悬停完整标题 Tooltip）
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .px(px(10.0))
                    .pb(px(10.0))
                    .children(groups.into_iter().enumerate().map(|(g_idx, (grp, title))| {
                        let items: Vec<_> = visible_pages
                            .iter()
                            .copied()
                            .filter(|p| p.category == grp)
                            .collect();
                        v_flex()
                            .gap(px(2.0))
                            .when(g_idx > 0, |c| {
                                c.mt(px(12.0))
                                    .child(
                                        div()
                                            .mx(px(10.0))
                                            .mb(px(6.0))
                                            .h(px(1.0))
                                            .bg(pal.divider),
                                    )
                            })
                            .child(
                                div()
                                    .w_full()
                                    .px(px(12.0))
                                    .pb(px(4.0))
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(title),
                            )
                            .children(items.into_iter().map(|page| {
                                let pid = page.id.to_string();
                                let active = self.active_page == page.id && self.search_query.trim().is_empty();
                                let page_title =
                                    i18n::t_or(page.label_key, page.fallback_zh, page.fallback_en);
                                let tip_title = page_title.clone();
                                h_dir()
                                    .id(SharedString::from(format!("nav-{}", page.id)))
                                    .relative()
                                    .h(spx(34.0))
                                    .px(spx(12.0))
                                    .rounded(spx(8.0))
                                    .items_center()
                                    .gap(spx(10.0))
                                    .cursor_pointer()
                                    .when(active, |el| {
                                        el.bg(pal.nav_active_bg)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .shadow(pill_shadows(pal.dark))
                                    })
                                    .when(!active, |el| {
                                        el.bg(gpui_kit::transparent_black())
                                            .hover(move |s| s.bg(pal.wash))
                                    })
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(tip_title.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(&pid, None, cx);
                                    }))
                                    .when(active, |row| {
                                        row.child(
                                            div()
                                                .absolute()
                                                .when(!rtl, |d| d.left(px(0.0)))
                                                .when(rtl, |d| d.right(px(0.0)))
                                                .top(px(9.0))
                                                .w(px(3.0))
                                                .h(px(16.0))
                                                .rounded(px(2.0))
                                                .bg(pal.accent),
                                        )
                                    })
                                    .child(mono_nav_icon(nav_icon_name(page.id), active, pal, 15.5))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                            .child(page_title),
                                    )
                            }))
                    }))
                    .overflow_y_scrollbar(),
            )
            // 3. 贴合侧栏底部的单行极简透明工具条
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .w_full()
                            .h(spx(34.0))
                            .px(spx(8.0))
                            .gap(spx(4.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .id("open-feedback-modal")
                                    .flex_1()
                                    .min_w_0()
                                    .h(spx(28.0))
                                    .px(spx(6.0))
                                    .rounded(spx(R_CONTROL))
                                    .items_center()
                                    .justify_center()
                                    .gap(spx(4.5))
                                    .cursor_pointer()
                                    .text_color(pal.text_secondary)
                                    .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(feedback_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.feedback_result = None;
                                        this.active_modal = Some(ActiveModal::Feedback);
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("message-square-plus", scale_dim(13.0)).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(i18n::t_or("nav.feedback", "反馈", "Feedback")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .id("open-onboarding-modal")
                                    .flex_1()
                                    .min_w_0()
                                    .h(spx(28.0))
                                    .px(spx(6.0))
                                    .rounded(spx(R_CONTROL))
                                    .items_center()
                                    .justify_center()
                                    .gap(spx(4.5))
                                    .cursor_pointer()
                                    .text_color(pal.text_secondary)
                                    .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(onboarding_tip.clone()).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_onboarding_modal(cx);
                                    }))
                                    .child(lucide_svg("compass", 13.0).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(i18n::t_or("", "引导", "Guide")),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn open_onboarding_modal(&mut self, cx: &mut Context<Self>) {
        self.toast_text = None;
        self.onboarding_view_mode = self.view_mode;
        self.onboarding_theme = self.theme_mode.clone();
        self.onboarding_accent = normalize_accent_id(&self.accent).to_string();
        self.onboarding_material = self.surface_material;
        self.active_modal = Some(ActiveModal::Onboarding { step: 0 });
        cx.notify();
    }


    // ── 页面专属工作台路由分发（全部 24 页 0 空屏） ────────────────────────
    fn render_page_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        match self.active_page.as_str() {
            // 系统与洞察 7 页
            "general" => Some(self.render_general_page(pal, is_narrow, window, cx).into_any_element()),
            "plugins" => Some(self.render_plugins_page(pal, is_narrow, window, cx).into_any_element()),
            "hotkeys" => Some(self.render_hotkeys_page(pal, is_narrow, window, cx).into_any_element()),
            "workflows" => Some(self.render_workflows_page(pal, is_narrow, window, cx).into_any_element()),
            "stats" => Some(self.render_stats_page(pal, is_narrow, window, cx).into_any_element()),
            "performance" => Some(self.render_performance_page(pal, is_narrow, window, cx).into_any_element()),
            "about" => Some(self.render_about_page(pal, is_narrow, window, cx).into_any_element()),
            // 效率工具 17 页（media 7 页 + control 10 页）
            "todo" => Some(self.render_todo_page(pal, is_narrow, window, cx).into_any_element()),
            "capture" => Some(self.render_capture_workbench(pal, is_narrow, window, cx).into_any_element()),
            "history" => Some(self.render_history_page(pal, is_narrow, window, cx).into_any_element()),
            "ocr" => Some(self.render_ocr_workbench(pal, is_narrow, window, cx).into_any_element()),
            "clipboard" => Some(self.render_clipboard_workbench(pal, is_narrow, window, cx).into_any_element()),
            "gesture" => Some(self.render_gesture_workbench(pal, is_narrow, window, cx).into_any_element()),
            "hotcorner" => Some(self.render_hotcorner_workbench(pal, is_narrow, window, cx).into_any_element()),
            "text_expander" => Some(self.render_text_expander_workbench(pal, is_narrow, window, cx).into_any_element()),
            "window_manager" => Some(self.render_window_manager_stage(pal, is_narrow, window, cx).into_any_element()),
            "keyboard_remapper" => Some(self.render_keyboard_remapper_workbench(pal, is_narrow, window, cx).into_any_element()),
            "search" => Some(self.render_search_workbench(pal, is_narrow, window, cx).into_any_element()),
            "dialog_enhancer" => {
                if self.active_sub_tab == "lists"
                    || self.domains.get("dialog").and_then(|d| d.get("hotkeyConflict")).and_then(Value::as_bool).unwrap_or(false)
                {
                    Some(self.render_dialog_enhancer_workbench(pal, is_narrow, window, cx).into_any_element())
                } else {
                    None
                }
            }
            "file_locksmith" => Some(self.render_file_locksmith_workbench(pal, is_narrow, window, cx).into_any_element()),
            "picasa_viewer" => Some(self.render_picasa_viewer_workbench(pal, is_narrow, window, cx).into_any_element()),
            "keycast" => Some(self.render_keycast_stage(pal, is_narrow, window, cx).into_any_element()),
            "spotlight" => Some(self.render_spotlight_workbench(pal, is_narrow, window, cx).into_any_element()),
            "remote_boost" => Some(self.render_remote_boost_workbench(pal, is_narrow, window, cx).into_any_element()),
            _ => None,
        }
    }
    /// 自动监控 Toast 变更并派发一次性消隐定时器（普通 3.2s、错误 5.5s），根绝过时通知常驻右下角
    fn sync_toast_auto_dismiss(&mut self, cx: &mut Context<Self>) {
        if self.toast_text != self.toast_last_key {
            self.toast_last_key = self.toast_text.clone();
            if let Some((_, is_err)) = &self.toast_text {
                self.toast_seq = self.toast_seq.wrapping_add(1);
                let seq = self.toast_seq;
                let dur = Duration::from_millis(if *is_err { 5500 } else { 3200 });
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(dur).await;
                    let _ = weak.update(cx, |this, cx| {
                        if this.toast_seq == seq {
                            this.toast_text = None;
                            this.toast_last_key = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
    }
}

impl Render for SettingsAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        // 按当前激活页面与模态窗按需懒建输入控件，并自动淘汰非活跃页的输入实体与订阅
        self.ensure_inputs_for_active_context(window, cx);
        // 双保险同步搜索框 IME 值
        let live_search = self.search_input.read(cx).value().to_string();
        if live_search != self.search_query {
            self.search_query = live_search;
        }
        self.drain_async_queues(window, cx);
        self.sync_toast_auto_dismiss(cx);

        let viewport_w = window.viewport_size().width;
        let viewport_h = window.viewport_size().height;
        let collapsed = self.sidebar_user_collapsed.unwrap_or(viewport_w < px(900.0));
        let is_narrow = viewport_w < px(980.0);

        let rtl = is_rtl();
        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let ipc_online = is_ipc_connected();
        let settings_i18n = i18n::current_settings_i18n();
        let page_meta = find_page_by_id(&self.active_page).unwrap_or(&PAGES[0]);
        let page_tabs: Vec<_> = PAGE_TABS
            .iter()
            .filter(|t| t.page_id == self.active_page)
            .collect();
        let cur_sub_tab = if page_tabs.is_empty() { "" } else { self.active_sub_tab.as_str() };
        let searching = !self.search_query.trim().is_empty();

        let filter = QueryFilter {
            page_id: &self.active_page,
            sub_tab: cur_sub_tab,
            search_query: &self.search_query,
            modified_only: self.modified_only,
            view_mode: self.view_mode,
            page_advanced_expanded: self.advanced_expanded,
        };
        let query_res = query_settings(&self.domains, &settings_i18n, &filter);
        // 方案 B（极简克制 · 局部页内精确化）：
        // 非搜索态严格按当前页面/子页签统计真实已修改项数，纯信息/工具页与 0 修改页完全隐身，零跨页数字串联；
        // 全局搜索态严格统计当前搜索结果中的已修改项数，确保按钮计数与筛选结果 1:1 对齐。
        let modified_count = if searching {
            let mod_search_filter = QueryFilter {
                page_id: &self.active_page,
                sub_tab: cur_sub_tab,
                search_query: &self.search_query,
                modified_only: true,
                view_mode: self.view_mode,
                page_advanced_expanded: true,
            };
            let mod_search_res = query_settings(&self.domains, &settings_i18n, &mod_search_filter);
            mod_search_res.primary_items.len() + mod_search_res.advanced_items.len()
        } else {
            count_modified_settings_for_page(&self.domains, &self.active_page, cur_sub_tab)
        };
        let show_modified_filter_btn = modified_count > 0 || self.modified_only;

        // 全局搜索命中但所属模块已停用时，收集一键启用提示卡片
        let disabled_hit_pages: Vec<_> = if searching {
            let q_low = self.search_query.trim().to_ascii_lowercase();
            PAGES
                .iter()
                .filter(|p| !is_page_visible_in_sidebar(p, &self.active_plugins))
                .filter(|p| {
                    let loc_title = i18n::t_or_str(p.label_key, p.fallback_zh, p.fallback_en)
                        .to_ascii_lowercase();
                    let loc_sub =
                        i18n::t_or_str(p.subtitle_key, p.sub_fallback_zh, p.sub_fallback_en)
                            .to_ascii_lowercase();
                    loc_title.contains(&q_low)
                        || loc_sub.contains(&q_low)
                        || p.fallback_zh.to_ascii_lowercase().contains(&q_low)
                        || p.fallback_en.to_ascii_lowercase().contains(&q_low)
                        || p.sub_fallback_zh.to_ascii_lowercase().contains(&q_low)
                        || p.sub_fallback_en.to_ascii_lowercase().contains(&q_low)
                        || query_res.primary_items.iter().any(|d| d.page_id == p.id)
                })
                .collect()
        } else {
            Vec::new()
        };

        // 按 (section_zh, section_en) 稳定归组（同类高级项展开时归并回已有同名分组卡片，彻底消除同名卡片分裂）
        // 在「文本识别与翻译 -> 翻译」正常浏览态，工作台已高定可视化承载通道/Claude/AI 风格与术语表，
        // 避免与底部通用 Schema 行上下重复（全局搜索与「仅看已修改」模式下依然完整可检可调）。
        let suppress_ocr_translate_workbench_ids = !searching
            && !self.modified_only
            && self.active_page == "ocr"
            && self.active_sub_tab == "translate";
        let mut grouped_sections: Vec<(&'static str, &'static str, Vec<&'static SettingDef>)> =
            Vec::new();
        for def in query_res.primary_items.iter().chain(query_res.advanced_items.iter()) {
            if suppress_ocr_translate_workbench_ids
                && matches!(
                    def.id,
                    "tr-provider"
                        | "tr-claude-url"
                        | "tr-claude-model"
                        | "tr-claude-key"
                        | "tr-prompt-preset"
                        | "tr-custom-prompt"
                        | "tr-glossary"
                )
            {
                continue;
            }
            let sec_zh = if def.section_zh.is_empty() {
                "常用配置"
            } else {
                def.section_zh
            };
            let sec_en = if def.section_en.is_empty() {
                "General Options"
            } else {
                def.section_en
            };
            if let Some(existing) = grouped_sections.iter_mut().find(|(zh, _, _)| *zh == sec_zh) {
                existing.2.push(*def);
            } else {
                grouped_sections.push((sec_zh, sec_en, vec![*def]));
            }
        }

        // 窗口管理后 3 个子页签（workspaces / quick_switch / utilities）采用经用户验证的 WebView2 完整卡片编排，
        // 直接内嵌统一 Schema 行并抑制底部重复 Schema 卡片（全局搜索与「仅看已修改」筛选时仍走通用 Schema 精确展示）
        let is_custom_wm_tab = self.active_page == "window_manager"
            && matches!(
                self.active_sub_tab.as_str(),
                "workspaces" | "quick_switch" | "utilities"
            );
        let suppress_schema_sections = !searching && !self.modified_only && is_custom_wm_tab;

        // 先构建通用设置卡片列表（需要 &mut self 惰性创建 TextInput 实体）
        let mut rendered_section_cards = Vec::new();
        if !suppress_schema_sections {
            rendered_section_cards.reserve(grouped_sections.len());
            for (sec_zh, sec_en, defs) in grouped_sections {
                let mut rows = Vec::with_capacity(defs.len());
                for (i, def) in defs.into_iter().enumerate() {
                    rows.push(
                        self.render_setting_row(def, pal, i == 0, is_narrow, window, cx)
                            .into_any_element(),
                    );
                    if let Some(extra) = self.render_wheel_selector_after_setting(def.id, pal, cx) {
                        rows.push(extra);
                    }
                }
                let sec_title = i18n::t_or_str("", sec_zh, sec_en);
                rendered_section_cards.push(
                    v_flex()
                        .gap(px(8.0))
                        .child(section_heading(sec_title, pal))
                        .child(elevated_card(pal).overflow_hidden().children(rows)),
                );
            }
        }

        let workbench_el = if !searching && !self.modified_only {
            self.render_page_workbench(pal, is_narrow, window, cx)
        } else {
            None
        };

        // SnapZones 排除应用名单已移至页签最末，位于全部自定义设置与通用 Schema 设置卡之后
        let wm_snap_excluded_tail = if !searching && !self.modified_only {
            self.render_wm_snap_excluded_tail(pal, window, cx)
        } else {
            None
        };

        // 全站唯一 1400px 流体对称居中容器（页头、二级 Tab、工作台、表单与排除名单 100% 同一垂线到底）

        // 打破「工作台永远压顶」一刀切：核心总开关与行为偏好应首屏直出的页面优先展示 Schema 卡片
        let schema_first = !searching
            && matches!(
                self.active_page.as_str(),
                "dialog_enhancer"
                    | "remote_boost"
                    | "hotcorner"
                    | "text_expander"
                    | "picasa_viewer"
            );
        let (top_section_cards, bottom_section_cards) = if schema_first {
            (rendered_section_cards, Vec::new())
        } else {
            (Vec::new(), rendered_section_cards)
        };

        let inner_canvas = v_flex()
            .w_full()
            .min_w_0()
            .max_w(px(SETTINGS_CANVAS_MAX_W))
            .mx_auto()
            .px(px(if is_narrow { 20.0 } else { 28.0 }))
            .pt(px(14.0))
            .pb(px(48.0))
            .gap(px(16.0))
            // 搜索命中已停用模块一键启用卡片（扁平无套盒，全面支持 RTL）
            .when(!disabled_hit_pages.is_empty(), |col| {
                col.child(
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
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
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
                            let p_sub =
                                i18n::t_or(p.subtitle_key, p.sub_fallback_zh, p.sub_fallback_en);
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
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(p_title),
                                        )
                                        .child(
                                            div()
                                                .w_full()
                                                .min_w_0()
                                                .whitespace_normal()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                        })),
                )
            })
            // 按页面主次决定专属工作台与核心设置卡呈现顺序，彻底消除主次倒置
            .children(top_section_cards)
            .when_some(workbench_el, |c, el| c.child(el))
            .children(bottom_section_cards)
            .when_some(wm_snap_excluded_tail, |c, el| c.child(el))
            // 仅看已修改态下本页已全部恢复默认时的友好空态引导（避免留下空白画布）
            .when(
                !searching
                    && self.modified_only
                    && query_res.primary_items.is_empty()
                    && query_res.advanced_items.is_empty(),
                |c| {
                    c.child(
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
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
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
                                    cx.notify();
                                })),
                            ),
                    )
                },
            )
            // 空搜索结果友好提示
            .when(searching && query_res.primary_items.is_empty() && query_res.advanced_items.is_empty(), |c| {
                c.child(
                    elevated_card(pal)
                        .p(px(28.0))
                        .items_center()
                        .gap(px(8.0))
                        .child(lucide_svg("search", 22.0).text_color(pal.text_muted))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(i18n::t_or(
                                    "",
                                    "未找到匹配的设置项或功能模块",
                                    "No matching settings or modules found",
                                )),
                        )
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_muted)
                                .child(i18n::t_or(
                                    "",
                                    "可尝试搜索关键词、拼音首字母或英文名（如：截图 / 热键 / 托盘 / 水波纹）",
                                    "Try searching by keywords or feature names (e.g. capture, hotkey, tray, ripple)",
                                )),
                        ),
                )
            })
            // 高信息密度「更多可调选项」折叠揭示卡（附隐藏项多语言名摘要，支持 RTL）
            .when(
                !suppress_schema_sections && query_res.hidden_advanced_count > 0 && !self.advanced_expanded,
                |c| {
                let preview_filter = QueryFilter {
                    page_id: &self.active_page,
                    sub_tab: if page_tabs.is_empty() { "" } else { &self.active_sub_tab },
                    search_query: &self.search_query,
                    modified_only: self.modified_only,
                    view_mode: self.view_mode,
                    page_advanced_expanded: true,
                };
                let preview_out = query_settings(&self.domains, &settings_i18n, &preview_filter);
                let preview_names: Vec<String> = preview_out
                    .advanced_items
                    .iter()
                    .take(4)
                    .map(|d| i18n::t_or_str(d.label_key, d.fallback_zh, d.fallback_en))
                    .collect();
                let total_adv = preview_out.advanced_items.len();
                let preview_summary = if preview_names.is_empty() {
                    i18n::t_or_str(
                        "",
                        "点击展开查看当前页面的全部进阶与细化配置",
                        "Click to reveal all advanced options for this page",
                    )
                } else {
                    let joined = preview_names.join(" · ");
                    if total_adv > 4 {
                        let count_s = total_adv.to_string();
                        fmt_bilingual(
                            "包含：{{items}} 等 {{count}} 项",
                            "Includes: {{items}} ({{count}} total)",
                            &[("items", joined.as_str()), ("count", count_s.as_str())],
                        )
                    } else {
                        fmt_bilingual(
                            "包含：{{items}}",
                            "Includes: {{items}}",
                            &[("items", joined.as_str())],
                        )
                    }
                };
                let hidden_cnt_s = query_res.hidden_advanced_count.to_string();
                let count_badge = fmt_bilingual(
                    "{{count}} 项",
                    "{{count}} items",
                    &[("count", hidden_cnt_s.as_str())],
                );
                c.child(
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
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .whitespace_nowrap()
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or(
                                            "",
                                            "展开更多可调选项",
                                            "Show More Options",
                                        )),
                                )
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .flex_shrink_0()
                                        .rounded(px(99.0))
                                        .bg(pal.control_track)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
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
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .whitespace_nowrap()
                                        .text_color(pal.text_secondary)
                                        .child(i18n::t_or("", "展开", "Expand")),
                                )
                                .child(lucide_svg("chevron-down", 12.5).text_color(pal.text_muted)),
                        ),
                )
            })
            .when(
                query_res.hidden_advanced_count > 0
                    && self.advanced_expanded
                    && !matches!(self.view_mode, SettingsViewMode::Advanced),
                |c| {
                    c.child(
                        h_flex().w_full().justify_center().pt(px(2.0)).child(
                            std_button(
                                "collapse-advanced",
                                i18n::t_or("", "收起更多选项", "Hide Extra Options"),
                                BTN_H_COMPACT,
                            )
                            .ghost()
                            .icon(t3k_btn_icon("chevron-up"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.advanced_expanded = false;
                                cx.notify();
                            })),
                        ),
                    )
                },
            );

        let gpui_ram_mb = current_working_set_mb();
        let page_title_header = if !searching {
            i18n::t_or_str(page_meta.label_key, page_meta.fallback_zh, page_meta.fallback_en)
        } else {
            fmt_bilingual(
                "全局搜索：{{query}}",
                "Global Search: {{query}}",
                &[("query", self.search_query.trim())],
            )
        };
        let page_subtitle_header = i18n::t_or(
            page_meta.subtitle_key,
            page_meta.sub_fallback_zh,
            page_meta.sub_fallback_en,
        );
        let modified_filter_label = if modified_count > 0 {
            let cnt_s = modified_count.to_string();
            fmt_bilingual(
                "仅看已修改 ({{count}})",
                "Modified Only ({{count}})",
                &[("count", cnt_s.as_str())],
            )
        } else {
            i18n::t_or_str("sidebar.modifiedOnly", "仅看已修改", "Modified Only")
        };
        let host_ver = self
            .system_info
            .get("appVersion")
            .or_else(|| self.system_info.get("version"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let ver_str = format!(
            "Tools3000 v{}",
            host_ver.unwrap_or(env!("CARGO_PKG_VERSION"))
        );
        let status_left_text = if ipc_online {
            ltr_isolate(&ver_str).to_string()
        } else {
            let preview_lbl = i18n::t_or_str("", "独立预览", "Standalone Preview");
            format!("{} · {preview_lbl}", ltr_isolate(&ver_str))
        };
        let status_mat_text = format!(
            "{} · {}",
            ltr_isolate("GPUI 0.3"),
            localized_material_label(self.surface_material)
        );
        let ram_val_s = format!("{gpui_ram_mb:.1}");
        let status_mem_text = fmt_bilingual(
            "物理内存 {{mb}} MB",
            "Memory {{mb}} MB",
            &[("mb", ram_val_s.as_str())],
        );

        v_flex()
            .id("settings-root-container")
            .size_full()
            .relative()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .on_mouse_down(gpui_kit::MouseButton::Left, cx.listener(|this, _, _, cx| { this.cancel_hotkey_recording_from_outside_mouse_down(cx); }))
            .on_mouse_down(gpui_kit::MouseButton::Middle, cx.listener(|this, ev, _, cx| this.handle_inline_mouse_shortcut_down(ev, cx)))
            .on_mouse_down(gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Back), cx.listener(|this, ev, _, cx| this.handle_inline_mouse_shortcut_down(ev, cx)))
            .on_mouse_down(gpui_kit::MouseButton::Navigate(gpui_kit::NavigationDirection::Forward), cx.listener(|this, ev, _, cx| this.handle_inline_mouse_shortcut_down(ev, cx)))
            .on_key_down(cx.listener(Self::handle_key_down))
            // 1. 极净 36px 外框一体顶栏（全面支持 RTL 逻辑镜像：品牌与快捷区随语种自动对调）
            .child(
                TitleBar::new()
                    .h(crate::typography::spx(TITLEBAR_H))
                    .bg(pal.titlebar_bg)
                    .border_0()
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .when(!rtl, |d| d.pr(px(8.0)))
                            .when(rtl, |d| d.pl(px(8.0)))
                            .child(self.render_titlebar_brand_and_sidebar_toggle(pal, collapsed, cx))
                            .child(self.render_titlebar_quick_actions(pal, cx)),
                    ),
            )
            // 2. 主工作区：[Sidebar | MainContent] 按 h_dir() 自动镜像，RTL 下侧栏居右、主内容区居左
            .child(
                h_dir()
                    .flex_1()
                    .w_full()
                    .min_h_0()
                    .overflow_hidden()
                    .child(self.render_sidebar(pal, collapsed, cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .pb(px(4.0))
                            .px(px(4.0))
                            .overflow_hidden()
                            .child(
                                paper_surface(pal)
                                    .relative()
                                    .size_full()
                                    // 对标 WebView2 `--surface-sheen`：顶部极轻柔主题色环境光泽，消除白底发死感
                                    .child(paper_ambient_sheen(pal))
                                    // 极净页头区（支持 RTL 与长语种自动折行防重叠）
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .max_w(px(SETTINGS_CANVAS_MAX_W))
                                            .mx_auto()
                                            .px(px(if is_narrow { 20.0 } else { 28.0 }))
                                            .pt(px(20.0))
                                            .pb(px(if !searching && !page_tabs.is_empty() { 12.0 } else { 8.0 }))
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
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_DISPLAY))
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
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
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
                                                        .hover(move |s| {
                                                            s.bg(if mod_only { pal.accent_soft } else { pal.wash })
                                                        })
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.modified_only = !this.modified_only;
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
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                            }),
                                    )
                                    // 紧凑高质感自适应子分页导航栏（支持 RTL 逻辑流与多语言自动换行）
                                    .when(!searching && !page_tabs.is_empty(), |col| {
                                        col.child(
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
                                                                let tab_label = i18n::t_or_str(
                                                                    "",
                                                                    tab.label_zh,
                                                                    tab.label_en,
                                                                );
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
                                                                    this.active_sub_tab = next_t.clone();
                                                                    this.modified_only = false;
                                                                    this.main_scroll_handle
                                                                        .set_offset(point(px(0.0), px(0.0)));
                                                                    this.page_anim_seq = this.page_anim_seq.wrapping_add(1);
                                                                    cx.notify();
                                                                }))
                                                            })),
                                                    ),
                                                )
                                                .child(flat_divider(pal)),
                                        )
                                    })
                                    // 主滚动内容画布（LTR 滚动条贴合右侧，RTL 自动翻转贴合纸张最左侧！）
                                    .child(
                                        div()
                                            .relative()
                                            .flex_1()
                                            .min_w_0()
                                            .min_h_0()
                                            .w_full()
                                            .child(
                                                v_flex()
                                                    .id("settings-page-scroll-body")
                                                    .size_full()
                                                    .overflow_y_scroll()
                                                    .track_scroll(&self.main_scroll_handle)
                                                    .child(animated_page_enter(
                                                        ("page-enter", self.page_anim_seq),
                                                        inner_canvas,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .absolute()
                                                    .inset_0()
                                                    .child(
                                                        Scrollbar::vertical(&self.main_scroll_handle)
                                                            .id("settings-main-scrollbar")
                                                            .placement(if rtl {
                                                                ScrollbarPlacement::BottomLeft
                                                            } else {
                                                                ScrollbarPlacement::BottomRight
                                                            })
                                                            .viewport_from_layout(),
                                                    ),
                                            ),
                                    ),
                            )
                            // 悬浮 Toast（LTR 右下角 / RTL 左下角，限宽 420px；模态窗打开时自动隐藏防叠层）
                            .when_some(
                                if self.active_modal.is_none() {
                                    self.toast_text.clone()
                                } else {
                                    None
                                },
                                |overlay, (msg, is_err)| {
                                overlay.child(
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
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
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
                                        ),
                                )
                            }),
                    ),
            )
            // 3. 极简底部 26px 状态栏（支持 RTL 逻辑镜像 + 16 语种文案）
            .child(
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
                    ),
            )
            // 4. 顶栏语言 / 外观与材质实体浮卡层（严防 Mica 透字重影，与模态窗互斥）
            .when_some(
                if self.active_modal.is_none() && !self.gesture_editor_open {
                    self.render_topbar_popover_overlay(
                        pal,
                        f32::from(viewport_w),
                        f32::from(viewport_h),
                        cx,
                    )
                } else {
                    None
                },
                |root, pop_el| root.child(pop_el),
            )
            // 5. 手势规则新建 / 编辑居中悬浮模态窗（独立于列表滚动条，随时点击即在屏幕正中呈现）
            .when_some(
                if self.active_modal.is_none() {
                    self.render_gesture_editor_modal(pal, window, cx)
                } else {
                    None
                },
                |root, gst_modal_el| root.child(gst_modal_el),
            )
            // 6. 全局内嵌模态窗层 (Onboarding / Feedback / WhatsNew / Confirm / WindowPicker / HotkeyExclusion)
            .when_some(self.render_active_modal(pal, window, cx), |root, modal_el| {
                root.child(modal_el)
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_layout_grid_parser_resolves_real_cpp_zone_geometry_never_zero() {
        let lay = json!({
            "id": "priority_grid",
            "name": "Priority Grid",
            "type": "grid",
            "rows": 1,
            "columns": 3,
            "rowPercents": [100],
            "colPercents": [25, 50, 25],
            "cellMap": [[0, 1, 2]]
        });
        let zones = resolve_snap_layout_zones(&lay);
        assert_eq!(zones.len(), 3);
        assert!((zones[0].w_pct - 0.25).abs() < 0.01);
        assert!((zones[1].w_pct - 0.50).abs() < 0.01);
        assert!((zones[2].w_pct - 0.25).abs() < 0.01);
    }

    #[test]
    fn window_manager_action_and_nested_layout_contract_match_cpp() {
        assert_eq!(canonical_wm_action("openLayoutEditor"), "open_layout_editor");
        assert_eq!(canonical_wm_action("showZonesPreview"), "show_zones_preview");
        let nested = json!({
            "enabled": true,
            "settings": {
                "snapZones": {
                    "layouts": [
                        { "id": "col3", "name": "三列", "type": "grid", "rows": 1, "columns": 3 }
                    ]
                }
            }
        });
        let arr = extract_snap_layouts_array(&nested).expect("must read /settings/snapZones/layouts");
        assert_eq!(arr.len(), 1);
    }

    #[test]
    fn all_page_tab_icons_resolve_to_embedded_svg() {
        use crate::assets_icons::Tools3000Assets;
        use gpui_kit::AssetSource as _;
        for tab in PAGE_TABS {
            let name = tab_icon_name(tab.icon_id);
            let path = crate::assets_icons::t3k_icon_path(name);
            let loaded = Tools3000Assets.load(path.as_ref()).expect("load ok");
            assert!(loaded.is_some(), "missing svg for tab {} -> {path}", tab.id);
        }
    }

    #[test]
    fn format_recorded_hotkey_builds_canonical_strings_and_blocks_bare_letters() {
        let mut ev = KeyDownEvent {
            keystroke: gpui_kit::Keystroke {
                modifiers: gpui_kit::Modifiers {
                    control: true,
                    alt: true,
                    shift: false,
                    platform: false,
                    function: false,
                },
                key: "x".to_string(),
                key_char: None,
            },
            is_held: false,
            prefer_character_input: false,
        };
        assert_eq!(format_recorded_hotkey(&ev).as_deref(), Some("Ctrl+Alt+X"));

        // 单字母无修饰键应拒绝，防打字劫持
        ev.keystroke.modifiers.control = false;
        ev.keystroke.modifiers.alt = false;
        assert_eq!(format_recorded_hotkey(&ev), None);

        // 单独 F1 允许
        ev.keystroke.key = "f1".to_string();
        assert_eq!(format_recorded_hotkey(&ev).as_deref(), Some("F1"));

        // #249 Ctrl+Space 规范格式化（配合 intercept_keystrokes 的 stop_propagation 阻止 IME 劫持）
        ev.keystroke.modifiers.control = true;
        ev.keystroke.key = "space".to_string();
        assert_eq!(format_recorded_hotkey(&ev).as_deref(), Some("Ctrl+Space"));

        // 全局模式 (!allow_single_key) 严禁纯 Shift + 字母/数字/空格，但放行 Shift+F1 与 Ctrl+Shift+A
        ev.keystroke.modifiers.control = false;
        ev.keystroke.modifiers.alt = false;
        ev.keystroke.modifiers.platform = false;
        ev.keystroke.modifiers.shift = true;
        ev.keystroke.key = "a".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false), None);
        assert_eq!(format_recorded_hotkey_ex(&ev, true).as_deref(), Some("Shift+A"));
        ev.keystroke.key = "1".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false), None);
        ev.keystroke.key = "space".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false), None);
        ev.keystroke.key = "f1".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Shift+F1"));
        ev.keystroke.modifiers.control = true;
        ev.keystroke.key = "a".to_string();
        assert_eq!(format_recorded_hotkey_ex(&ev, false).as_deref(), Some("Ctrl+Shift+A"));
    }

    #[test]
    fn classify_global_hotkey_safety_matches_backend_tiers() {
        for blocked in [
            "Win+L",
            "win+l",
            "Ctrl+Alt+Delete",
            "Ctrl+Alt+Del",
            "Alt+Tab",
            "Ctrl+Shift+Esc",
            "Ctrl+Shift+Escape",
            "Alt+F4",
        ] {
            assert_eq!(
                classify_global_hotkey_safety(blocked),
                HotkeySafetyTier::HardBlocked,
                "expected HardBlocked for {blocked}"
            );
        }

        for dangerous in [
            "Ctrl+A", "Ctrl+C", "Ctrl+F", "Ctrl+N", "Ctrl+P", "Ctrl+R", "Ctrl+S",
            "Ctrl+T", "Ctrl+V", "Ctrl+W", "Ctrl+X", "Ctrl+Y", "Ctrl+Z",
            "Ctrl+Tab", "Ctrl+Enter", "Ctrl+Backspace",
            "Shift+A", "Shift+1", "Shift+Space",
        ] {
            assert_eq!(
                classify_global_hotkey_safety(dangerous),
                HotkeySafetyTier::DangerousCommon,
                "expected DangerousCommon for {dangerous}"
            );
        }

        for safe in [
            "",
            "F1",
            "Shift+F1",
            "Alt+Shift+D",
            "Ctrl+Shift+F",
            "Ctrl+Alt+S",
            "Ctrl+Space",
            "Double+Ctrl",
            "Win+V",
            "Ctrl+1",
        ] {
            assert_eq!(
                classify_global_hotkey_safety(safe),
                HotkeySafetyTier::Safe,
                "expected Safe for {safe}"
            );
        }

        assert!(inline_hotkey_allows_system_combos("gst-hotkey"));
        assert!(inline_hotkey_allows_system_combos("hc-hotkey"));
        assert!(inline_hotkey_allows_system_combos("rm-to"));
        assert!(inline_hotkey_allows_system_combos("rm-pt"));
        assert!(!inline_hotkey_allows_system_combos("rm-from"));
        assert!(!inline_hotkey_allows_system_combos("wm-hk:sameAppHotkey"));
        assert!(!inline_hotkey_allows_system_combos("workflow:preset.clean_copy"));
        assert!(!inline_hotkey_allows_system_combos("setting:cap-sc-pin"));
        assert!(inline_hotkey_blocks_hard_reserved("wm-hk:sameAppHotkey"));
        assert!(inline_hotkey_blocks_hard_reserved("workflow:preset.clean_copy"));
        assert!(inline_hotkey_blocks_hard_reserved("setting:rem-shortcut"));
        assert!(!inline_hotkey_blocks_hard_reserved("gst-hotkey"));
    }

    #[test]
    fn async_wake_flag_notifies_immediately_and_exits_cleanly_when_dropped() {
        let (flag, rx) = AsyncWakeFlag::new();
        let raw_dirty = flag.dirty_flag();
        assert!(!raw_dirty.load(Ordering::Acquire));

        flag.store(true, Ordering::Release);
        assert!(raw_dirty.load(Ordering::Acquire));
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_ok());

        // 释放全部 Sender 后接收端自动感知 Disconnected，确保关窗零线程泄漏
        drop(flag);
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
    }

    #[test]
    fn parse_stats_history_value_normalizes_and_sorts_object_map() {
        let raw = json!({
            "2026-12-10": {
                "totalKeys": 420,
                "leftClicks": 80,
                "rightClicks": 12,
                "mouseDistance": 9600.0,
                "scrolls": 35,
                "keyMap": { "65": 50, "32": 90 }
            },
            "2026-12-08": {
                "totalKeys": 150,
                "leftClicks": 20,
                "rightClicks": 5,
                "mouseDistance": 3200.0,
                "scrolls": 10,
                "keyMap": { "13": 18 }
            }
        });
        let rows = parse_stats_history_value(&raw);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get("date").and_then(Value::as_str), Some("2026-12-08"));
        assert_eq!(rows[0].get("totalKeys").and_then(Value::as_u64), Some(150));
        assert_eq!(rows[1].get("date").and_then(Value::as_str), Some("2026-12-10"));
        assert_eq!(rows[1].get("leftClicks").and_then(Value::as_u64), Some(80));
        assert_eq!(rows[1].pointer("/keyMap/32").and_then(Value::as_u64), Some(90));
    }

    #[test]
    fn process_icon_prefetch_normalizes_dedupes_neg_caches_and_chunks_at_64() {
        assert_eq!(
            normalize_process_icon_lookup_name("  \"C:\\Program Files\\VSCode\\Code.EXE\" "),
            Some("code.exe".to_string())
        );
        assert_eq!(normalize_process_icon_lookup_name(""), None);
        assert_eq!(normalize_process_icon_lookup_name("^(chrome|msedge)\\.exe$"), None);
        assert_eq!(normalize_process_icon_lookup_name("*game*.exe"), None);

        let mut queried = HashSet::new();
        queried.insert("already_queried.exe".to_string());
        let mut inflight = HashSet::new();
        inflight.insert("in_flight.exe".to_string());

        let mut inputs = vec![
            "Code.exe".to_string(),
            "code.exe".to_string(),
            "already_queried.exe".to_string(),
            "in_flight.exe".to_string(),
            "cached.exe".to_string(),
            "*wildcard*".to_string(),
        ];
        for i in 0..70 {
            inputs.push(format!("app_{i}.exe"));
        }

        let batches = plan_process_icon_batches(inputs, &queried, &inflight, |n| n == "cached.exe");
        assert_eq!(batches.len(), 2);
        assert_eq!(batches[0].len(), 64);
        assert_eq!(batches[1].len(), 7); // 1 (code.exe) + 70 (app_0..69) = 71 -> 64 + 7
        assert_eq!(batches[0][0], "code.exe");
    }

    #[test]
    fn feedback_screenshot_counter_handles_multi_and_legacy_keys() {
        let mut map = HashMap::new();
        assert_eq!(count_feedback_screenshots_from_strings(&map), 0);

        map.insert("fb_screenshot_uri".into(), "data:image/png;base64,AA==".into());
        assert_eq!(count_feedback_screenshots_from_strings(&map), 1);

        map.insert(
            "fb_screenshots_json".into(),
            json!([
                {"name": "1.png", "size": 10, "dataUri": "data:image/png;base64,AA=="},
                {"name": "2.png", "size": 10, "dataUri": "data:image/png;base64,BB=="},
                {"name": "empty.png", "size": 0, "dataUri": ""}
            ])
            .to_string(),
        );
        assert_eq!(count_feedback_screenshots_from_strings(&map), 2);
    }

    #[test]
    fn bare_single_key_and_sided_space_helpers_match_expected_rules() {
        assert!(is_bare_single_key_hotkey("F1"));
        assert!(is_bare_single_key_hotkey("f12"));
        assert!(is_bare_single_key_hotkey("Pause"));
        assert!(is_bare_single_key_hotkey("Insert"));
        assert!(is_bare_single_key_hotkey("A"));
        assert!(!is_bare_single_key_hotkey(""));
        assert!(!is_bare_single_key_hotkey("Double+Ctrl"));
        assert!(!is_bare_single_key_hotkey("Ctrl+F1"));
        assert!(!is_bare_single_key_hotkey("Alt+Space"));
        assert!(!is_bare_single_key_hotkey("LAlt+Space"));
        assert!(!is_bare_single_key_hotkey("Shift"));

        assert_eq!(
            sided_space_hotkey_suggestion("Alt+Space").map(|x| x.0),
            Some("LAlt+Space")
        );
        assert_eq!(
            sided_space_hotkey_suggestion("ctrl+space").map(|x| x.0),
            Some("LCtrl+Space")
        );
        assert_eq!(sided_space_hotkey_suggestion("LAlt+Space"), None);
        assert_eq!(sided_space_hotkey_suggestion("RCtrl+Space"), None);
        assert_eq!(sided_space_hotkey_suggestion("Ctrl+Shift+Space"), None);
    }
}

/// 判定热键绑定字符串是否为「裸单键」（无修饰键且非 `Double+` 双击修饰键）
pub(super) fn is_bare_single_key_hotkey(combo: &str) -> bool {
    let trimmed = combo.trim();
    if trimmed.is_empty() || trimmed.contains('+') {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    !matches!(
        low.as_str(),
        "ctrl" | "control" | "lctrl" | "rctrl" | "alt" | "lalt" | "ralt"
            | "shift" | "lshift" | "rshift" | "win" | "lwin" | "rwin"
            | "meta" | "super" | "double"
    )
}

/// 若热键为未限定左右侧别的 `Alt+Space` / `Ctrl+Space`，返回一键切换至左侧修饰键的建议三元组
pub(super) fn sided_space_hotkey_suggestion(
    combo: &str,
) -> Option<(&'static str, &'static str, &'static str)> {
    match combo.trim().to_ascii_lowercase().as_str() {
        "alt+space" => Some((
            "LAlt+Space",
            "仅限左 Alt (LAlt+Space)",
            "Left Alt only (LAlt+Space)",
        )),
        "ctrl+space" => Some((
            "LCtrl+Space",
            "仅限左 Ctrl (LCtrl+Space)",
            "Left Ctrl only (LCtrl+Space)",
        )),
        _ => None,
    }
}
