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
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex, Disableable as _, Icon, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, hsla, px, rgb, AnyElement, AppContext as _, ClipboardItem, Context, Div, ElementId,
    Entity, Focusable as _, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, Render, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    build_domain_update_rpc_with_context, count_modified_settings, default_sub_tab, default_value,
    find_page_by_id, float_stepper_from_hundredths, float_stepper_to_hundredths, is_modified,
    is_page_visible_in_sidebar, normalize_plugin_id, normalize_setting_value, query_settings,
    resolve_domain_value, write_dotted_value, ControlKind, PageCategory, QueryFilter, SettingDef,
    SettingsI18n, SettingsViewMode, OFFLINE_RELEASE_NOTES, PAGES, PAGE_TABS,
};
use tools3000_todo_engine::{
    detect_microsoft_todo_local_dbs, import_from_file, import_from_microsoft_todo_sqlite,
    today_iso_date, DetectedMicrosoftTodoDb, QuickAddParams, TodoStore, LIST_MY_DAY,
};

use crate::assets_icons::{lucide_svg, nav_icon_name, t3k_icon_path};
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::theme_bridge::{apply_gpui_theme, detect_system_dark_mode, GpuiPalette, ACCENT_PRESETS};
use crate::ui_primitives::{
    animated_page_enter, brand_logo_badge, desktop_status_bar, elevated_card, flat_divider,
    floating_shadows, friendly_backend_error, kbd_combo, mono_nav_icon, paper_surface,
    pill_shadows, section_heading, segmented_item, segmented_track, titlebar_clickable,
    BTN_H_COMFORT, BTN_H_COMPACT, BTN_H_STANDARD, R_CARD, R_CHIP, R_CONTROL, R_OVERLAY,
    TAB_H_STANDARD, TITLEBAR_H,
};
use crate::window_shell::{current_working_set_mb, GpuiHostDiagnostics};

#[path = "settings_pages_system.rs"]
mod pages_system;
#[path = "settings_pages_tools.rs"]
mod pages_tools;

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

/// 快速语言循环切换表（顶栏一键切换最常用语种，完整 17 语种可在常规设置中任选）
const QUICK_LANG_CYCLE: &[(&str, &str, &str)] = &[
    ("zh-CN", "ZH", "简体中文"),
    ("zh-TW", "TW", "繁體中文"),
    ("en-US", "EN", "English"),
    ("ja-JP", "JA", "日本語"),
];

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
    #[allow(dead_code)]
    pub(super) kind: String,
    pub(super) zones: Vec<SnapZoneRect>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ActiveModal {
    Onboarding { step: u8 },
    Feedback,
    WhatsNew,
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
            return arr
                .iter()
                .enumerate()
                .map(|(i, z)| SnapZoneRect {
                    index: i + 1,
                    x_pct: z.get("x").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                    y_pct: z.get("y").and_then(Value::as_f64).unwrap_or(0.0) as f32,
                    w_pct: z.get("w").and_then(Value::as_f64).unwrap_or(0.5) as f32,
                    h_pct: z.get("h").and_then(Value::as_f64).unwrap_or(1.0) as f32,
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
        json!({"id":"template_priority_grid","name":"三列主屏（中宽聚焦）","type":"grid","rows":1,"columns":3,"rowPercents":[100],"colPercents":[25,50,25],"cellMap":[[0,1,2]]}),
        json!({"id":"template_columns","name":"等宽三列","type":"grid","rows":1,"columns":3,"rowPercents":[100],"colPercents":[33.3,33.4,33.3],"cellMap":[[0,1,2]]}),
        json!({"id":"template_quad","name":"四宫格 2x2","type":"grid","rows":2,"columns":2,"rowPercents":[50,50],"colPercents":[50,50],"cellMap":[[0,1],[2,3]]}),
        json!({"id":"template_focus","name":"聚焦层叠 3 区","type":"focus"}),
        json!({"id":"template_rows","name":"上下三行","type":"grid","rows":3,"columns":1,"rowPercents":[33.3,33.4,33.3],"colPercents":[100],"cellMap":[[0],[1],[2]]}),
    ];
    raw.iter()
        .map(|v| SnapLayoutModel {
            id: v["id"].as_str().unwrap_or("").into(),
            name: v["name"].as_str().unwrap_or("").into(),
            kind: v["type"].as_str().unwrap_or("grid").into(),
            zones: resolve_snap_layout_zones(v),
        })
        .collect()
}

/// 将 Button 图标绑定到内置 24x24 官方 Lucide SVG
pub(super) fn t3k_btn_icon(name: &str) -> Icon {
    Icon::empty().path(t3k_icon_path(name))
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

/// 统一构造精密桌面高度按钮（26px / 30px / 32px，r_6 圆角）
pub(super) fn std_button(id: impl Into<SharedString>, label: impl Into<SharedString>, height: f32) -> Button {
    Button::new(id.into())
        .h(px(height))
        .px(px(11.0))
        .rounded(px(R_CONTROL))
        .label(label.into())
}

/// 统一构造中性幽灵图标按钮（带 tooltip，r_6 圆角）
pub(super) fn icon_button(
    id: impl Into<SharedString>,
    lucide_name: &str,
    tip: impl Into<SharedString>,
    size_px: f32,
) -> Button {
    Button::new(id.into())
        .ghost()
        .size(px(size_px))
        .rounded(px(R_CONTROL))
        .icon(t3k_btn_icon(lucide_name))
        .tooltip(tip.into())
}

/// 多项可折行中性单选芯片（选中态白底 + 1.5px 细描边 + 勾选微图标，彻底消除实心纯蓝块）
pub(super) fn selectable_chip(
    id: impl Into<ElementId>,
    label: impl Into<String>,
    active: bool,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let el = h_flex()
        .id(id)
        .h(px(BTN_H_COMPACT))
        .px(px(10.0))
        .rounded(px(R_CONTROL))
        .gap(px(5.0))
        .items_center()
        .cursor_pointer()
        .bg(pal.surface_bg)
        .text_size(px(12.2))
        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .text_color(if active { pal.accent_text } else { pal.text_secondary });

    if active {
        el.border(px(1.5))
            .border_color(pal.accent)
            .child(lucide_svg("check", 12.0).text_color(pal.accent_text))
            .child(label.into())
    } else {
        el.border_1()
            .border_color(pal.border_subtle)
            .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
            .child(label.into())
    }
}

/// 带单色图标的中性分段页签项（与 segmented_track / segmented_item 完全同源）
pub(super) fn segmented_icon_item(
    id: impl Into<ElementId>,
    icon_name: &str,
    label: impl Into<String>,
    active: bool,
    height_px: f32,
    pal: GpuiPalette,
) -> Stateful<Div> {
    let fg = if active { pal.text_primary } else { pal.text_secondary };
    let el = h_flex()
        .id(id)
        .h(px(height_px))
        .px(px(11.0))
        .rounded(px(5.0))
        .gap(px(6.0))
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_size(px(12.5))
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

    el.child(lucide_svg(icon_name, 13.5).text_color(fg))
        .child(label.into())
}

/// Arke 扁平列表行尾极轻删除按钮（常态低噪点浅灰，hover 才显语义红）
pub(super) fn flat_trash_button(
    id: impl Into<ElementId>,
    tip: &'static str,
    pal: GpuiPalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(26.0))
        .rounded(px(R_CONTROL))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(pal.text_muted)
        .hover(move |s| s.bg(pal.wash).text_color(pal.danger))
        .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
        .child(lucide_svg("trash-2", 13.5).text_color(pal.text_muted))
}

/// 将 GPUI KeyDownEvent 规范化为 C++ HotkeyDef 可解析的标准快捷键串（如 "Ctrl+Shift+A" / "F1"）
pub fn format_recorded_hotkey(ev: &KeyDownEvent) -> Option<String> {
    let raw_key = ev.keystroke.key.trim();
    if raw_key.is_empty() {
        return None;
    }
    let lower = raw_key.to_ascii_lowercase();
    // 单独按下修饰键不结束录制
    if matches!(
        lower.as_str(),
        "control" | "ctrl" | "alt" | "shift" | "super" | "meta" | "win" | "platform" | "capslock"
    ) {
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
    let is_fn_key = key_token.starts_with('F') && key_token.len() >= 2 && key_token[1..].chars().all(|c| c.is_ascii_digit());
    if !m.control && !m.alt && !m.shift && !m.platform && !is_fn_key {
        // 单字母/数字无修饰键禁止直接绑定全局热键，防止影响正常打字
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

/// 生成默认全部核心模块启用集合（仅在离线预览或首次拉取未回包前使用）
fn default_active_plugins() -> HashSet<String> {
    [
        "todo",
        "capture",
        "clipboard",
        "gesture",
        "text_expander",
        "window_manager",
        "keyboard_remapper",
        "search",
        "dialog_enhancer",
        "file_locksmith",
        "picasa_viewer",
        "quick_look",
        "keycast",
        "spotlight",
        "remote_boost",
    ]
    .into_iter()
    .map(String::from)
    .collect()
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

/// 通用扁平精密指标小卡（r_8 + 1px 细线 + 0 阴影，供系统页与工具页复用）
pub(super) fn metric_tile(
    label: impl Into<String>,
    value: impl Into<String>,
    sub: Option<String>,
    accent_value: bool,
    pal: GpuiPalette,
) -> Div {
    v_flex()
        .flex_1()
        .min_w(px(124.0))
        .px(px(14.0))
        .py(px(11.0))
        .rounded(px(R_CARD))
        .bg(pal.surface_bg)
        .border_1()
        .border_color(pal.border_subtle)
        .gap(px(3.0))
        .child(
            div()
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_muted)
                .child(label.into()),
        )
        .child(
            div()
                .text_size(px(16.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if accent_value { pal.accent_text } else { pal.text_primary })
                .child(value.into()),
        )
        .when_some(sub, |col, s| {
            col.child(
                div()
                    .text_size(px(11.5))
                    .text_color(pal.text_muted)
                    .child(s),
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
    pub(super) configured_engine: String,
    pub(super) elevated: bool,
    pub(super) toast_text: Option<(String, bool)>,
    pub(super) reset_confirm_pending: bool,

    // ── 模块启停与后端域状态 ──
    pub(super) active_plugins: HashSet<String>,
    pub(super) plugins_catalog: Vec<Value>,
    pub(super) plugins_restart_required: bool,
    pub(super) plugins_filter: &'static str,
    pub(super) quicklook_adapters: Value,

    pub(super) domains: HashMap<String, Value>,
    pub(super) async_dirty: Arc<AtomicBool>,
    legacy_poll_pending: Arc<AtomicUsize>,
    pub(super) pending_domain_updates: Arc<Mutex<Vec<(String, Value)>>>,
    pub(super) pending_toasts: Arc<Mutex<Vec<(String, bool)>>>,
    pub(super) pending_action_results: Arc<Mutex<Vec<(String, Value)>>>,
    #[allow(dead_code)]
    pub(super) open_windows: Vec<Value>,

    // ── 通用控件惰性输入框 & 快捷键录制态 ──
    pub(super) text_inputs: HashMap<String, Entity<InputState>>,
    pub(super) recording_hotkey: Option<String>,
    pub(super) hotkey_conflicts: HashMap<String, String>,
    pub(super) hotkeys_list: Vec<Value>,
    pub(super) global_exclusions: Vec<String>,
    pub(super) hotkey_filter_domain: &'static str,
    pub(super) hotkey_exclusions_open: bool,

    // ── 3 个全局模态窗状态 ──
    pub(super) active_modal: Option<ActiveModal>,
    pub(super) onboarding_view_mode: SettingsViewMode,
    pub(super) onboarding_theme: String,
    pub(super) onboarding_accent: String,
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
    pub(super) ocr_status: Value,
    pub(super) inpaint_status: Value,
    pub(super) clipboard_stats: Value,

    // ── 手势/触发角/快捷短语/窗口管理/键盘映射 ──
    pub(super) gesture_profiles: Vec<Value>,
    pub(super) gesture_scope_rules: Vec<Value>,
    pub(super) selected_gesture_profile_idx: usize,
    #[allow(dead_code)]
    pub(super) gesture_active_profile_name: String,
    #[allow(dead_code)]
    pub(super) gesture_filter_cat: &'static str,
    #[allow(dead_code)]
    pub(super) gesture_search_query: String,
    #[allow(dead_code)]
    pub(super) gesture_editor_open: bool,
    #[allow(dead_code)]
    pub(super) gesture_editing_idx: Option<usize>,
    #[allow(dead_code)]
    pub(super) gesture_edit_action_type: i64,
    #[allow(dead_code)]
    pub(super) gesture_edit_instant: bool,
    #[allow(dead_code)]
    pub(super) gesture_edit_silent: bool,
    #[allow(dead_code)]
    pub(super) gesture_add_scope_open: bool,
    #[allow(dead_code)]
    pub(super) gesture_add_scope_effect: i64,
    #[allow(dead_code)]
    pub(super) gesture_pro_apps_expanded: bool,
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
    #[allow(dead_code)]
    pub(super) rm_selected_profile_idx: usize,
    pub(super) rm_new_rule_open: bool,
    pub(super) rm_new_action_type: &'static str,
    #[allow(dead_code)]
    pub(super) rm_active_tab: &'static str,
    #[allow(dead_code)]
    pub(super) rm_editing_rule_id: Option<String>,
    #[allow(dead_code)]
    pub(super) rm_new_only_no_mod: bool,
    #[allow(dead_code)]
    pub(super) rm_new_prog_hide: bool,
    #[allow(dead_code)]
    pub(super) rm_new_prog_admin: bool,
    #[allow(dead_code)]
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

    // ── 专用持久化 InputState 实体 ──
    pub(super) search_input: Entity<InputState>,
    pub(super) backup_folder_input: Entity<InputState>,
    pub(super) backup_webdav_url_input: Entity<InputState>,
    pub(super) backup_webdav_user_input: Entity<InputState>,
    pub(super) backup_webdav_pass_input: Entity<InputState>,
    pub(super) backup_s3_endpoint_input: Entity<InputState>,
    pub(super) backup_s3_region_input: Entity<InputState>,
    pub(super) backup_s3_bucket_input: Entity<InputState>,
    pub(super) backup_s3_prefix_input: Entity<InputState>,
    pub(super) backup_s3_ak_input: Entity<InputState>,
    pub(super) backup_s3_sk_input: Entity<InputState>,
    pub(super) backup_passphrase_input: Entity<InputState>,
    pub(super) global_excl_input: Entity<InputState>,
    pub(super) todo_quick_add_input: Entity<InputState>,
    pub(super) wf_name_input: Entity<InputState>,
    pub(super) wf_desc_input: Entity<InputState>,
    pub(super) pin_group_name_input: Entity<InputState>,
    pub(super) history_search_input: Entity<InputState>,
    pub(super) hotcorner_keystroke_input: Entity<InputState>,
    pub(super) te_search_input: Entity<InputState>,
    pub(super) te_trigger_input: Entity<InputState>,
    pub(super) te_replacement_input: Entity<InputState>,
    pub(super) te_label_input: Entity<InputState>,
    pub(super) workspace_name_input: Entity<InputState>,
    pub(super) rm_from_key_input: Entity<InputState>,
    pub(super) rm_to_val_input: Entity<InputState>,
    pub(super) rm_excl_input: Entity<InputState>,
    pub(super) search_excl_input: Entity<InputState>,
    pub(super) dlg_fav_path_input: Entity<InputState>,
    pub(super) dlg_blacklist_input: Entity<InputState>,
    pub(super) remote_proc_input: Entity<InputState>,
    pub(super) feedback_title_input: Entity<InputState>,
    pub(super) feedback_body_input: Entity<InputState>,
    pub(super) feedback_contact_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl SettingsAppView {
    pub fn new(
        diag: GpuiHostDiagnostics,
        initial_page: Option<String>,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mk_input = |ph: &'static str, masked: bool, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut st = InputState::new(window, cx).placeholder(ph);
                if masked {
                    st = st.masked(true);
                }
                st
            })
        };

        let search_input = mk_input("搜索设置或快捷键...", false, window, cx);
        let backup_folder_input = mk_input("选择本地同步盘目录（如 OneDrive / Dropbox 文件夹）", false, window, cx);
        let backup_webdav_url_input = mk_input("WebDAV 地址（如 https://dav.example.com/Tools3000）", false, window, cx);
        let backup_webdav_user_input = mk_input("WebDAV 用户名 / 邮箱", false, window, cx);
        let backup_webdav_pass_input = mk_input("应用专用凭证（本地加密存储）", true, window, cx);
        let backup_s3_endpoint_input = mk_input("对象存储 Endpoint（如 https://<id>.r2.cloudflarestorage.com）", false, window, cx);
        let backup_s3_region_input = mk_input("区域 Region（如 auto / us-east-1）", false, window, cx);
        let backup_s3_bucket_input = mk_input("存储桶 Bucket 名称", false, window, cx);
        let backup_s3_prefix_input = mk_input("对象前缀 Prefix（默认 tools3000-backups/）", false, window, cx);
        let backup_s3_ak_input = mk_input("Access Key ID", false, window, cx);
        let backup_s3_sk_input = mk_input("Secret Access Key", true, window, cx);
        let backup_passphrase_input = mk_input("AES-256-GCM 端到端加密口令", true, window, cx);
        let global_excl_input = mk_input("输入进程名（如 valorant.exe）按回车或点击添加", false, window, cx);
        let todo_quick_add_input = mk_input("快速添加一条待办至「我的一天」，支持 #标签，回车即存...", false, window, cx);
        let wf_name_input = mk_input("动作流名称（如：净化文本并翻译）", false, window, cx);
        let wf_desc_input = mk_input("简要描述用途（可选）", false, window, cx);
        let pin_group_name_input = mk_input("输入贴图分组新名称...", false, window, cx);
        let history_search_input = mk_input("按文件名、路径或日期筛选截图历史...", false, window, cx);
        let hotcorner_keystroke_input = mk_input("自定义快捷键（如 Win+Tab / Ctrl+Shift+S）", false, window, cx);
        let te_search_input = mk_input("搜索触发词、展开正文或标签...", false, window, cx);
        let te_trigger_input = mk_input("触发缩写（如 ;sig 或 ;mail）", false, window, cx);
        let te_replacement_input = mk_input("展开内容（支持下方宏变量一键插入）", false, window, cx);
        let te_label_input = mk_input("短语备注标签（可选）", false, window, cx);
        let workspace_name_input = mk_input("输入新工作区名称（如：全栈开发 / 日常办公）...", false, window, cx);
        let rm_from_key_input = mk_input("源触发键（如 H / CapsLock+J）", false, window, cx);
        let rm_to_val_input = mk_input("目标输出（如 Left / Ctrl+C / 程序路径）", false, window, cx);
        let rm_excl_input = mk_input("排除进程名（如 cs2.exe）", false, window, cx);
        let search_excl_input = mk_input("输入要排除索引的目录完整路径...", false, window, cx);
        let dlg_fav_path_input = mk_input("输入收藏文件夹完整路径（如 D:\\Projects）", false, window, cx);
        let dlg_blacklist_input = mk_input("输入要排除对话框助手的进程名（如 notepad.exe）", false, window, cx);
        let remote_proc_input = mk_input("添加远控软件进程名（如 todesk.exe / rustdesk.exe）", false, window, cx);
        let feedback_title_input = mk_input("一句话概括您遇到的问题或体验建议...", false, window, cx);
        let feedback_body_input = mk_input("详细描述复现步骤、期望行为或改进构想...", false, window, cx);
        let feedback_contact_input = mk_input("可选联系方式或 GitHub 用户名（便于跟进回复）", false, window, cx);

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(&search_input, window, |this, state, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.search_query = state.read(cx).value().to_string();
                cx.notify();
            }
        }));
        subs.push(cx.subscribe_in(&history_search_input, window, |this, state, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.history_filter = state.read(cx).value().to_string();
                cx.notify();
            }
        }));
        subs.push(cx.subscribe_in(&te_search_input, window, |this, state, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.te_filter = state.read(cx).value().to_string();
                cx.notify();
            }
        }));
        subs.push(cx.subscribe_in(&todo_quick_add_input, window, |this, state, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                let raw = state.read(cx).value().trim().to_string();
                if !raw.is_empty() {
                    this.quick_add_todo_task(&raw, cx);
                    state.update(cx, |s, cx| s.set_value("", window, cx));
                }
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
            let is_global_shortcut = (ctrl && !ev.keystroke.modifiers.alt
                && (key.eq_ignore_ascii_case("b") || key.eq_ignore_ascii_case("k")))
                || key.eq_ignore_ascii_case("escape");
            let should_handle = weak_self
                .upgrade()
                .map(|ent| {
                    let s = ent.read(cx);
                    s.recording_hotkey.is_some()
                        || (s.active_modal.is_some() && key.eq_ignore_ascii_case("escape"))
                        || is_global_shortcut
                })
                .unwrap_or(false);
            if should_handle {
                let kd = KeyDownEvent {
                    keystroke: ev.keystroke.clone(),
                    is_held: false,
                    prefer_character_input: false,
                };
                let _ = weak_self.update(cx, |this, cx| {
                    this.handle_key_down(&kd, window, cx);
                });
                if is_global_shortcut {
                    cx.stop_propagation();
                }
            }
        }));

        let page = initial_page.unwrap_or_else(|| "general".to_string());
        let sub_tab = default_sub_tab(&page).to_string();
        let initial_theme = if dark { "dark".to_string() } else { "light".to_string() };

        let async_dirty = Arc::new(AtomicBool::new(false));
        let legacy_poll_pending = Arc::new(AtomicUsize::new(0));
        let pending_domain_updates: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));
        let pending_toasts: Arc<Mutex<Vec<(String, bool)>>> = Arc::new(Mutex::new(Vec::new()));
        let pending_action_results: Arc<Mutex<Vec<(String, Value)>>> = Arc::new(Mutex::new(Vec::new()));

        // 唯一常驻轻量事件泵：每 45ms 做一次极低开销原子检查；空闲时 0 锁竞争、0 重绘、近乎 0% CPU；
        // 仅在有异步 IPC 回包时消费队列并触发重绘，窗口关闭或实体销毁自动退出循环零泄漏。
        {
            let pump_dirty = async_dirty.clone();
            let pump_legacy = legacy_poll_pending.clone();
            let pump_dom = pending_domain_updates.clone();
            let pump_toast = pending_toasts.clone();
            let pump_act = pending_action_results.clone();
            let pump_win_handle = window.window_handle();
            cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(45))
                    .await;
                let mut should_drain = pump_dirty.swap(false, Ordering::AcqRel);
                if !should_drain && pump_legacy.load(Ordering::Acquire) > 0 {
                    let has_act = pump_act.try_lock().map(|g| !g.is_empty()).unwrap_or(false);
                    let has_dom = pump_dom.try_lock().map(|g| !g.is_empty()).unwrap_or(false);
                    let has_toast = pump_toast.try_lock().map(|g| !g.is_empty()).unwrap_or(false);
                    should_drain = has_act || has_dom || has_toast;
                }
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

        let mut view = Self {
            diag,
            dark,
            theme_mode: initial_theme.clone(),
            accent: accent.clone(),
            lang: "zh-CN".into(),
            view_mode: SettingsViewMode::Standard,
            active_page: page.clone(),
            active_sub_tab: sub_tab,
            page_anim_seq: 1,
            sidebar_user_collapsed: None,
            search_query: String::new(),
            modified_only: false,
            advanced_expanded: false,
            configured_engine: "gpui".into(),
            elevated: false,
            toast_text: None,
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
            legacy_poll_pending,
            pending_domain_updates,
            pending_toasts,
            pending_action_results,
            open_windows: Vec::new(),
            text_inputs: HashMap::new(),
            recording_hotkey: None,
            hotkey_conflicts: HashMap::new(),
            hotkeys_list: Vec::new(),
            global_exclusions: Vec::new(),
            hotkey_filter_domain: "all",
            hotkey_exclusions_open: false,
            active_modal: None,
            onboarding_view_mode: SettingsViewMode::Standard,
            onboarding_theme: initial_theme,
            onboarding_accent: accent,
            feedback_type: "bug",
            feedback_include_logs: true,
            feedback_submitting: false,
            feedback_result: None,
            file_manager_config: json!({}),
            backup_provider: "folder".into(),
            backup_enabled: false,
            backup_auto_on_exit: false,
            backup_encrypt: true,
            backup_keep_count: 10,
            backup_s3_path_style: false,
            backup_snapshots: Vec::new(),
            backup_detected_folders: Vec::new(),
            backup_hydrated: false,
            backup_last_status: None,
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
            ocr_status: json!({}),
            inpaint_status: json!({}),
            clipboard_stats: json!({}),
            gesture_profiles: Vec::new(),
            gesture_scope_rules: Vec::new(),
            selected_gesture_profile_idx: 0,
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
            backup_folder_input,
            backup_webdav_url_input,
            backup_webdav_user_input,
            backup_webdav_pass_input,
            backup_s3_endpoint_input,
            backup_s3_region_input,
            backup_s3_bucket_input,
            backup_s3_prefix_input,
            backup_s3_ak_input,
            backup_s3_sk_input,
            backup_passphrase_input,
            global_excl_input,
            todo_quick_add_input,
            wf_name_input,
            wf_desc_input,
            pin_group_name_input,
            history_search_input,
            hotcorner_keystroke_input,
            te_search_input,
            te_trigger_input,
            te_replacement_input,
            te_label_input,
            workspace_name_input,
            rm_from_key_input,
            rm_to_val_input,
            rm_excl_input,
            search_excl_input,
            dlg_fav_path_input,
            dlg_blacklist_input,
            remote_proc_input,
            feedback_title_input,
            feedback_body_input,
            feedback_contact_input,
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
        self.dark = dark;
        self.accent = accent.clone();
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.notify();
    }

    pub fn navigate(&mut self, page: &str, sub_tab: Option<String>, cx: &mut Context<Self>) {
        if self.recording_hotkey.is_some() {
            self.cancel_hotkey_recording(cx);
        }
        let target = if find_page_by_id(page).is_some() { page } else { "general" };
        if self.active_page != target {
            self.page_anim_seq = self.page_anim_seq.wrapping_add(1);
        }
        self.active_page = target.to_string();
        self.active_sub_tab = sub_tab.unwrap_or_else(|| default_sub_tab(target).to_string());
        self.search_query.clear();
        self.advanced_expanded = matches!(self.view_mode, SettingsViewMode::Advanced);
        self.reset_confirm_pending = false;
        self.stats_clear_confirm = false;
        if target == "todo" {
            self.refresh_todo_local_state();
        }
        self.fetch_domain_for_page(target, cx);
        cx.notify();
    }

    #[allow(dead_code)]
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
            "update.state" | "update:stateChanged" => {
                self.update_state = payload;
                cx.notify();
            }
            "pin:groupsChanged" => {
                self.fetch_rpc_into("_pin_groups", "capture.pinGroupControl", json!({}), cx);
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
                        self.toast_text = Some((format!("已添加至「我的一天」：{trimmed}"), false));
                    }
                    Err(e) => {
                        self.toast_text = Some((format!("写入待办失败：{e}"), true));
                    }
                }
            }
            Err(e) => {
                self.toast_text = Some((format!("无法打开待办存储：{e}"), true));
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
                    let msg = format!(
                        "从 {} 导入完成：新增 {} 个清单、{} 条任务、{} 个子步骤（跳过 {} 条重复）",
                        db.account_hint,
                        summary.lists_imported,
                        summary.tasks_imported,
                        summary.steps_imported,
                        summary.skipped_duplicates
                    );
                    self.todo_last_import_summary = Some(msg.clone());
                    self.toast_text = Some((msg, false));
                    self.refresh_todo_local_state();
                }
                Err(e) => {
                    self.toast_text = Some((format!("导入 Microsoft To Do 本地库失败：{e}"), true));
                }
            },
            Err(e) => {
                self.toast_text = Some((format!("无法打开本地待办存储：{e}"), true));
            }
        }
        cx.notify();
    }

    pub(super) fn browse_and_import_todo_file(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.toast_text = Some((
                "请从 Tools3000.exe 主程序打开以调用系统文件选择框导入".into(),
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

    // ── 异步 IPC 数据拉取与回包消费 ────────────────────────────────────────
    pub(super) fn notify_async_dirty(&self) {
        self.async_dirty.store(true, Ordering::Release);
    }

    /// 兼容已有异步调用点：激活常驻轻量事件泵的回包兜底检查（不再启动短超时轮询任务）
    #[allow(dead_code)]
    pub(super) fn schedule_poll_pump(&self, _ticks: usize, _step_ms: u64, _cx: &mut Context<Self>) {
        self.legacy_poll_pending.fetch_add(1, Ordering::AcqRel);
        self.notify_async_dirty();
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
        self.fetch_rpc_into("_ui_engine", "uiEngine.get", json!({}), cx);
        self.fetch_rpc_into("_system_info", "app.getSystemInfo", json!({}), cx);
        self.fetch_rpc_into("_update_state", "app.getUpdateState", json!({}), cx);
        self.fetch_rpc_into("_view_mode", "config.get", json!({ "key": "/settings/viewMode" }), cx);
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
                self.fetch_rpc_into("_history", "history.getAll", json!({ "includeThumbnails": false }), cx);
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
                self.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "hotcorner" => {
                self.fetch_rpc_into("hotcorner", "hotcorner.getSettings", json!({}), cx);
            }
            "text_expander" => {
                self.fetch_rpc_into("text_expander", "textExpander.getSettings", json!({}), cx);
                self.fetch_rpc_into("_te_rules", "textExpander.listRules", json!({}), cx);
            }
            "window_manager" => {
                self.fetch_rpc_into("window_manager", "windowManager.getSettings", json!({}), cx);
                self.fetch_rpc_into("_wm_stats", "windowManager.getRuntimeStats", json!({}), cx);
                self.fetch_rpc_into("_hotkeys", "hotkey.getAll", json!({}), cx);
            }
            "keyboard_remapper" => {
                self.fetch_rpc_into("keyboard_remapper", "keyboardRemapper.getSettings", json!({}), cx);
                self.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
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
    #[allow(dead_code)]
    pub(super) fn drain_pending_domains(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drain_async_queues(window, cx);
    }

    pub(super) fn drain_async_queues(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let updates: Vec<(String, Value)> = self
            .pending_domain_updates
            .lock()
            .map(|mut q| q.drain(..).collect())
            .unwrap_or_default();
        let mut drained_count = updates.len();

        for (k, v) in updates {
            match k.as_str() {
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
                "_ui_engine" => {
                    if let Some(active) = v.get("active").and_then(Value::as_str) {
                        self.configured_engine = active.to_string();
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
                                        .unwrap_or("其他程序快捷键冲突");
                                    self.hotkey_conflicts.insert(name.to_string(), with.to_string());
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
                }
                "_file_manager" => {
                    self.file_manager_config = v;
                }
                "_backup_settings" => {
                    if let Some(folders) = v.get("detectedFolders").and_then(Value::as_array) {
                        self.backup_detected_folders = folders.clone();
                    }
                    if let Some(s) = v.get("settings") {
                        self.hydrate_backup_form(s, window, cx);
                    }
                }
                "_backup_snapshots" => {
                    if let Some(arr) = v.get("snapshots").and_then(Value::as_array) {
                        self.backup_snapshots = arr.clone();
                    }
                }
                "_workflows" => {
                    if let Some(arr) = v.get("items").and_then(Value::as_array) {
                        self.workflows_catalog = arr.clone();
                    }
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
                        if let Some(th) = v.get("theme").and_then(Value::as_str) {
                            self.theme_mode = th.to_string();
                        }
                        if let Some(ac) = v.get("accentColor").and_then(Value::as_str) {
                            if !ac.is_empty() && ac != self.accent {
                                self.accent = ac.to_string();
                                apply_gpui_theme(self.dark, &self.accent, Some(window), cx);
                            }
                        }
                        if let Some(lg) = v.get("language").and_then(Value::as_str) {
                            self.lang = lg.to_string();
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
        drained_count += actions.len();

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
                                let msg = format!(
                                    "文件导入成功：新增 {} 个清单、{} 条任务、{} 个子步骤（跳过 {} 条重复）",
                                    summary.lists_imported,
                                    summary.tasks_imported,
                                    summary.steps_imported,
                                    summary.skipped_duplicates
                                );
                                self.todo_last_import_summary = Some(msg.clone());
                                self.toast_text = Some((msg, false));
                                self.refresh_todo_local_state();
                            }
                            Err(e) => {
                                self.toast_text = Some((format!("解析导入文件失败：{e}"), true));
                            }
                        },
                        Err(e) => {
                            self.toast_text = Some((format!("无法打开待办存储：{e}"), true));
                        }
                    }
                }
            } else if tag == "_backup_browse_folder" {
                if let Some(p) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    let owned = p.to_string();
                    self.backup_folder_input.update(cx, |s, cx| s.set_value(owned, window, cx));
                    self.toast_text = Some(("已选择同步盘备份目录，点击「保存备份配置」即可持久化".into(), false));
                }
            } else if tag == "_feedback_submit" {
                self.feedback_submitting = false;
                let ok = val.get("ok").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    self.feedback_result = Some(val);
                    self.toast_text = Some(("诊断日志与反馈报告已生成就绪".into(), false));
                } else {
                    let err = val
                        .get("errorMessage")
                        .or_else(|| val.get("error"))
                        .and_then(Value::as_str)
                        .unwrap_or("提交失败");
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
                    self.invoke_host_action(
                        "system.openFileLocksmith",
                        json!({ "path": p }),
                        "已打开文件占用解锁检测器".into(),
                        cx,
                    );
                }
            } else if tag == "_search_browse_excl" {
                if let Some(p) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    let owned = p.to_string();
                    self.search_excl_input.update(cx, |s, cx| s.set_value(owned, window, cx));
                }
            } else if tag == "_fm_browse_exe" {
                if val.get("accepted").and_then(Value::as_bool).unwrap_or(false) {
                    if let Some(exe) = val.get("exePath").and_then(Value::as_str) {
                        self.invoke_host_action_and_refresh(
                            "general.updateFileManagerConfig",
                            json!({ "mode": "custom", "customExePath": exe }),
                            format!("已设为自定义文件管理器：{exe}"),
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
                        let ws_name = ws
                            .get("name")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .unwrap_or("未命名工作区")
                            .to_string();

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
                        self.workspace_name_input
                            .update(cx, |s, cx| s.set_value("", window, cx));
                        self.invoke_host_action_and_refresh(
                            "windowManager.updateSettings",
                            json!({ "settings": { "workspaces": { "items": items } } }),
                            format!("已捕获并保存工作区「{ws_name}」"),
                            "window_manager",
                            cx,
                        );
                    } else {
                        self.toast_text = Some(("工作区捕获返回数据不完整，请重试".into(), true));
                    }
                } else {
                    let err = val
                        .get("error")
                        .or_else(|| val.get("errorCode"))
                        .or_else(|| val.get("errorMessage"))
                        .and_then(Value::as_str)
                        .unwrap_or("捕获当前工作区失败");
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
                                self.toast_text = Some((
                                    format!(
                                        "已导出短语规则至 {}（并已复制到剪贴板）",
                                        export_path.display()
                                    ),
                                    false,
                                ));
                            }
                            Err(e) => {
                                self.toast_text = Some((
                                    format!("规则 JSON 已复制到剪贴板，但写入文件失败：{e}"),
                                    true,
                                ));
                            }
                        }
                    }
                    Err(e) => {
                        self.toast_text = Some((format!("序列化导出规则失败：{e}"), true));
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
                        } else {
                            let pv = owned.clone();
                            self.rm_to_val_input
                                .update(cx, |s, cx| s.set_value(pv, window, cx));
                        }
                        self.toast_text = Some((format!("已选定程序：{owned}"), false));
                    }
                }
            } else if tag == "open_windows_list" || tag == "_open_windows_list" {
                let arr = val
                    .as_array()
                    .or_else(|| val.get("windows").and_then(Value::as_array));
                if let Some(list) = arr {
                    self.open_windows = list.clone();
                }
            } else if let Some(page_to_refresh) = tag.strip_prefix("_refresh_page:") {
                self.fetch_domain_for_page(page_to_refresh, cx);
            }
        }

        if let Ok(mut toasts) = self.pending_toasts.lock() {
            drained_count += toasts.len();
            if let Some(last) = toasts.drain(..).last() {
                self.toast_text = Some(last);
            }
        }

        if drained_count > 0 {
            let _ = self.legacy_poll_pending.try_update(
                Ordering::AcqRel,
                Ordering::Acquire,
                |cur| Some(cur.saturating_sub(drained_count)),
            );
        }
    }

    fn hydrate_backup_form(&mut self, s: &Value, window: &mut Window, cx: &mut Context<Self>) {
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
        if let Some(last) = s
            .get("lastBackupAtIso")
            .or_else(|| s.get("lastBackupTime"))
            .and_then(Value::as_str)
        {
            if !last.is_empty() {
                self.backup_last_status = Some(format!("上次成功备份：{last}"));
            }
        }
        if !self.backup_hydrated {
            self.backup_hydrated = true;
            let set_if = |input: &Entity<InputState>, key: &str, window: &mut Window, cx: &mut Context<Self>| {
                if let Some(val) = s.get(key).and_then(Value::as_str) {
                    let owned = val.to_string();
                    input.update(cx, |st, cx| st.set_value(owned, window, cx));
                }
            };
            set_if(&self.backup_folder_input, "folderPath", window, cx);
            set_if(&self.backup_webdav_url_input, "webdavUrl", window, cx);
            set_if(&self.backup_webdav_user_input, "webdavUsername", window, cx);
            set_if(&self.backup_s3_endpoint_input, "s3Endpoint", window, cx);
            set_if(&self.backup_s3_region_input, "s3Region", window, cx);
            set_if(&self.backup_s3_bucket_input, "s3Bucket", window, cx);
            set_if(&self.backup_s3_prefix_input, "s3Prefix", window, cx);
            set_if(&self.backup_s3_ak_input, "s3AccessKeyId", window, cx);
        }
    }

    /// 执行后端交互动作并统一经 friendly_backend_error 转换提示
    pub(super) fn invoke_host_action(
        &mut self,
        rpc_method: &'static str,
        payload: Value,
        success_msg: String,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            self.toast_text = Some((
                "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以执行此联机操作".into(),
                true,
            ));
            cx.notify();
            return;
        }
        let q = self.pending_toasts.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", rpc_method, payload, move |val| {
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

    /// 执行后端交互动作并在完成后自动刷新指定页面的真实域数据
    pub(super) fn invoke_host_action_and_refresh(
        &mut self,
        rpc_method: &'static str,
        payload: Value,
        success_msg: impl Into<String>,
        refresh_page: &'static str,
        cx: &mut Context<Self>,
    ) {
        let success_msg = success_msg.into();
        if !is_ipc_connected() {
            self.toast_text = Some((
                "当前为独立预览模式，请通过 Tools3000.exe 主程序打开以执行此联机操作".into(),
                true,
            ));
            cx.notify();
            return;
        }
        let q_toast = self.pending_toasts.clone();
        let q_act = self.pending_action_results.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", rpc_method, payload, move |val| {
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
        let prev_val = resolve_domain_value(&self.domains, def);
        let normalized = normalize_setting_value(def, val.clone());

        // 构造上下文感知 RPC（先基于写前域上下文生成，保证 file_locksmith 双字段无损合并）
        let rpc_pair = build_domain_update_rpc_with_context(&self.domains, def, normalized.clone());

        let dom = self
            .domains
            .entry(def.domain.to_string())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, def.field_path, normalized.clone());

        // 实时同步语言状态
        if def.id == "gen-language" {
            if let Some(lg) = normalized.as_str() {
                self.lang = lg.to_string();
            }
        }

        if is_ipc_connected() {
            if let Some((method, payload)) = rpc_pair {
                let q_toast = self.pending_toasts.clone();
                let q_act = self.pending_action_results.clone();
                let dirty = self.async_dirty.clone();
                let dom_name = def.domain.to_string();
                let field_path = def.field_path.to_string();
                let label_zh = def.fallback_zh.to_string();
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
                            g.push((format!("已保存：{label_zh}"), false));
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
                format!("已预览变更：{}（从主程序启动即可持久化）", def.fallback_zh),
                false,
            ));
        }
        cx.notify();
    }

    pub(super) fn switch_ui_engine(&mut self, engine: &'static str, cx: &mut Context<Self>) {
        self.configured_engine = engine.to_string();
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "uiEngine.set",
                json!({ "engine": engine, "reopen": true }),
            );
            self.toast_text = Some((
                format!(
                    "正在原地切换至「{}」（两套引擎完全互不干扰）",
                    if engine == "gpui" { "GPUI 0.3.0 原生引擎" } else { "WebView2 经典引擎" }
                ),
                false,
            ));
        } else {
            self.toast_text = Some((
                "当前为独立预览模式；通过 Tools3000.exe 主程序打开即可一键原地互切 GPUI 与 WebView2".into(),
                true,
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
        self.invoke_host_action_and_refresh(
            "plugins.setEnabled",
            json!({ "id": plugin_id, "enabled": enabled }),
            if enabled {
                format!("已启用模块：{plugin_id}")
            } else {
                format!("已停用模块：{plugin_id}（侧边栏入口已自动收起）")
            },
            "plugins",
            cx,
        );
        cx.notify();
    }

    // ── 快捷键真实录制状态机（强制静默后端全局钩子防误触） ───────────────
    pub(super) fn begin_hotkey_recording(&mut self, hotkey_name: String, cx: &mut Context<Self>) {
        self.recording_hotkey = Some(hotkey_name.clone());
        if is_ipc_connected() {
            call_rpc_fire_and_forget("settings", "hotkey.setPaused", json!({ "paused": true }));
        }
        self.toast_text = Some((
            format!("正在录制「{hotkey_name}」，请按下目标组合键（按 Esc 取消）"),
            false,
        ));
        cx.notify();
    }

    pub(super) fn cancel_hotkey_recording(&mut self, cx: &mut Context<Self>) {
        if self.recording_hotkey.take().is_some() {
            if is_ipc_connected() {
                call_rpc_fire_and_forget("settings", "hotkey.setPaused", json!({ "paused": false }));
            }
            self.toast_text = Some(("已取消快捷键录制".into(), false));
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
            call_rpc_fire_and_forget("settings", "hotkey.setPaused", json!({ "paused": false }));
            let label = if combo.is_empty() {
                format!("已清空「{hotkey_name}」快捷键")
            } else {
                format!("已将「{hotkey_name}」绑定为 {combo}")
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
                    format!("预览清空「{hotkey_name}」快捷键")
                } else {
                    format!("预览绑定「{hotkey_name}」为 {combo}")
                },
                false,
            ));
        }
        cx.notify();
    }

    fn handle_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        // 1. 快捷键录制态优先级最高
        if let Some(hk_name) = self.recording_hotkey.clone() {
            if key == "escape" {
                self.cancel_hotkey_recording(cx);
                return;
            }
            if let Some(combo) = format_recorded_hotkey(ev) {
                self.apply_hotkey_binding(&hk_name, &combo, cx);
            }
            return;
        }
        // 2. 模态窗打开时按 Esc 立即关闭
        if self.active_modal.is_some() && key == "escape" {
            self.active_modal = None;
            cx.notify();
            return;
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
        let ph = SharedString::from(placeholder.to_string());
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

    /// 惰性获取或创建设置项文本输入框（按 def.id 缓存，确保中文 IME 输入与写回完整无丢字）
    fn ensure_setting_input(
        &mut self,
        def: &'static SettingDef,
        cur_val: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(existing) = self.text_inputs.get(def.id) {
            return existing.clone();
        }
        let lower_id = def.id.to_ascii_lowercase();
        let lower_fp = def.field_path.to_ascii_lowercase();
        let is_secret = lower_id.contains("key") && lower_id.contains("api")
            || lower_fp.contains("apikey")
            || lower_fp.contains("secret")
            || lower_fp.contains("password");
        let init_text = cur_val.to_string();
        let ph = if def.kind == ControlKind::PathPicker {
            "输入或浏览文件夹路径..."
        } else {
            def.fallback_zh
        };
        let input = cx.new(|cx| {
            let mut st = InputState::new(window, cx)
                .placeholder(ph)
                .default_value(init_text);
            if is_secret {
                st = st.masked(true);
            }
            st
        });
        let sub = cx.subscribe_in(&input, window, move |this, state, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                let next = state.read(cx).value().to_string();
                let existing = resolve_domain_value(&this.domains, def)
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                if next != existing {
                    this.commit_setting(def, json!(next), cx);
                }
            }
        });
        self._subscriptions.push(sub);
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
                    "配置文件导出流程已就绪".into(),
                    cx,
                );
            }
            ("gen-act-config-io", true) => {
                self.invoke_host_action_and_refresh(
                    "config.import",
                    json!({}),
                    "已从本地配置文件导入设置",
                    "general",
                    cx,
                );
            }
            ("gen-act-logs", false) => {
                self.invoke_host_action(
                    "app.exportLogs",
                    json!({}),
                    "诊断日志包已导出完成".into(),
                    cx,
                );
            }
            ("gen-act-logs", true) => {
                self.invoke_host_action(
                    "app.openLogDir",
                    json!({}),
                    "已打开诊断日志所在目录".into(),
                    cx,
                );
            }
            ("gen-act-reset", _) => {
                if !self.reset_confirm_pending {
                    self.reset_confirm_pending = true;
                    self.toast_text = Some((
                        "危险操作确认：请再次点击「确认重置」以还原全部出厂默认值".into(),
                        true,
                    ));
                    cx.notify();
                } else {
                    self.reset_confirm_pending = false;
                    self.invoke_host_action_and_refresh(
                        "config.reset",
                        json!({}),
                        "已重置全部设置为出厂默认值",
                        "general",
                        cx,
                    );
                }
            }
            ("cap-act-try", _) => {
                self.invoke_host_action(
                    "capture.triggerScreenshot",
                    json!({}),
                    "已拉起原生 Direct2D 截图选区".into(),
                    cx,
                );
            }
            ("rec-act-start", false) => {
                self.invoke_host_action(
                    "capture.toggleRecording",
                    json!({}),
                    "已启动区域屏幕录制选区".into(),
                    cx,
                );
            }
            ("rec-act-start", true) => {
                self.invoke_host_action(
                    "capture.toggleQuickFullscreenRecording",
                    json!({}),
                    "已触发全屏极速录屏".into(),
                    cx,
                );
            }
            ("wm-act-rescue", false) => {
                self.invoke_host_action(
                    "windowManager.execAction",
                    json!({ "action": "rescue_offscreen" }),
                    "已将屏外失踪窗口救援回主屏幕".into(),
                    cx,
                );
            }
            ("wm-act-rescue", true) => {
                self.invoke_host_action(
                    "windowManager.execAction",
                    json!({ "action": "restore_all_tray" }),
                    "已还原全部收纳至托盘的窗口".into(),
                    cx,
                );
            }
            _ => {
                if !def.rpc_method.is_empty() {
                    self.invoke_host_action(
                        def.rpc_method,
                        json!({}),
                        format!("已执行：{}", def.fallback_zh),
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
        if def.kind == ControlKind::InfoBanner {
            return h_flex()
                .w_full()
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
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(def.fallback_zh),
                        )
                        .when(!def.desc_fallback_zh.is_empty(), |c| {
                            c.child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child(def.desc_fallback_zh),
                            )
                        }),
                )
                .into_any_element();
        }

        let val = resolve_domain_value(&self.domains, def);
        let modified = is_modified(&self.domains, def);
        let choice_use_segmented = def.kind == ControlKind::Choice
            && def.choices.len() <= 5
            && !def.choices.iter().any(|o| o.fallback_zh.chars().count() > 8);
        let stacked_control = is_narrow
            || (def.kind == ControlKind::Choice && !choice_use_segmented)
            || matches!(
                def.kind,
                ControlKind::PathPicker | ControlKind::ColorPicker | ControlKind::TextInput
            );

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
                h_flex()
                    .gap(px(5.0))
                    .items_center()
                    .child(
                        Button::new(SharedString::from(format!("dec-{}", def.id)))
                            .outline()
                            .h(px(28.0))
                            .w(px(28.0))
                            .rounded(px(R_CONTROL))
                            .label("-")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = (cur - step).clamp(min_v, max_v);
                                this.commit_setting(def, json!(next), cx);
                            })),
                    )
                    .child(
                        div()
                            .min_w(px(72.0))
                            .h(px(28.0))
                            .px(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.input_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(if unit.is_empty() {
                                cur.to_string()
                            } else {
                                format!("{cur} {unit}")
                            }),
                    )
                    .child(
                        Button::new(SharedString::from(format!("inc-{}", def.id)))
                            .outline()
                            .h(px(28.0))
                            .w(px(28.0))
                            .rounded(px(R_CONTROL))
                            .label("+")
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
                    .child(
                        Button::new(SharedString::from(format!("fdec-{}", def.id)))
                            .outline()
                            .h(px(28.0))
                            .w(px(28.0))
                            .rounded(px(R_CONTROL))
                            .label("-")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next_h = (cur_h - step_h).clamp(def.min_val, def.max_val);
                                let next_f = float_stepper_from_hundredths(next_h);
                                this.commit_setting(def, json!(next_f), cx);
                            })),
                    )
                    .child(
                        div()
                            .min_w(px(82.0))
                            .h(px(28.0))
                            .px(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.input_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(formatted),
                    )
                    .child(
                        Button::new(SharedString::from(format!("finc-{}", def.id)))
                            .outline()
                            .h(px(28.0))
                            .w(px(28.0))
                            .rounded(px(R_CONTROL))
                            .label("+")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next_h = (cur_h + step_h).clamp(def.min_val, def.max_val);
                                let next_f = float_stepper_from_hundredths(next_h);
                                this.commit_setting(def, json!(next_f), cx);
                            })),
                    )
                    .into_any_element()
            }
            ControlKind::Choice => {
                // 2~5 项短选项：中性灰白分段器 (segmented_track + segmented_item)
                // 6 项及以上或长选项：中性白底 + 1.5px 细描边可折行芯片 (selectable_chip)，零实心蓝块
                let cur_s = val
                    .as_str()
                    .map(|s| s.to_string())
                    .or_else(|| val.as_i64().map(|n| n.to_string()))
                    .or_else(|| val.as_f64().map(|f| format!("{f}")))
                    .unwrap_or_default();
                if choice_use_segmented {
                    segmented_track(pal)
                        .children(def.choices.iter().enumerate().map(|(idx, opt)| {
                            let active = cur_s.eq_ignore_ascii_case(opt.value)
                                || (cur_s.parse::<f64>().ok().zip(opt.value.parse::<f64>().ok()))
                                    .map(|(a, b)| (a - b).abs() < 1e-6)
                                    .unwrap_or(false);
                            let next_val = opt.value;
                            segmented_item(
                                SharedString::from(format!("ch-{}-{idx}", def.id)),
                                opt.fallback_zh,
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
                    h_flex()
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
                            selectable_chip(
                                SharedString::from(format!("ch-{}-{idx}", def.id)),
                                opt.fallback_zh,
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
                let cur_str = val.as_str().unwrap_or("").to_string();
                let inp_entity = self.ensure_setting_input(def, &cur_str, window, cx);
                let lower_fp = def.field_path.to_ascii_lowercase();
                let is_secret = lower_fp.contains("apikey")
                    || lower_fp.contains("secret")
                    || lower_fp.contains("password");
                let inp_for_save = inp_entity.clone();
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        div().flex_1().child(
                            Input::new(&inp_entity)
                                .cleanable(true)
                                .when(is_secret, |i| i.mask_toggle()),
                        ),
                    )
                    .child(
                        std_button(SharedString::from(format!("save-txt-{}", def.id)), "保存", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("check"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = inp_for_save.read(cx).value().to_string();
                                this.commit_setting(def, json!(next), cx);
                            })),
                    )
                    .into_any_element()
            }
            ControlKind::PathPicker => {
                let cur_str = val.as_str().unwrap_or("").to_string();
                let inp_entity = self.ensure_setting_input(def, &cur_str, window, cx);
                let inp_for_save = inp_entity.clone();
                let cur_for_open = cur_str.clone();
                let browse_rpc = match def.domain {
                    "capture" | "recording" => "capture.browseDirectory",
                    "search" => "search.browseExcludeDirectory",
                    "window_manager" => "windowManager.browseFolder",
                    _ => "backup.browseDirectory",
                };
                h_flex()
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
                        std_button(SharedString::from(format!("browse-{}", def.id)), "浏览...", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("folder-open"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !is_ipc_connected() {
                                    this.toast_text = Some(("独立预览模式无法弹出系统文件夹选择框".into(), true));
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
                        std_button(SharedString::from(format!("save-path-{}", def.id)), "应用", BTN_H_STANDARD)
                            .outline()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = inp_for_save.read(cx).value().trim().to_string();
                                this.commit_setting(def, json!(next), cx);
                            })),
                    )
                    .when(!def.secondary_action.is_empty(), |row| {
                        row.child(
                            std_button(
                                SharedString::from(format!("open-path-{}", def.id)),
                                def.secondary_action,
                                BTN_H_STANDARD,
                            )
                            .ghost()
                            .icon(t3k_btn_icon("external-link"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.invoke_host_action(
                                    "capture.openSaveDirectory",
                                    json!({ "path": cur_for_open }),
                                    "已在文件管理器中打开目录".into(),
                                    cx,
                                );
                            })),
                        )
                    })
                    .into_any_element()
            }
            ControlKind::ColorPicker => {
                let cur_col = val.as_str().unwrap_or("auto").to_string();
                let active_label = COLOR_PICKER_SWATCHES
                    .iter()
                    .find(|(hv, _, _)| cur_col.eq_ignore_ascii_case(hv))
                    .map(|(_, zh, _)| *zh)
                    .unwrap_or("自定义");
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .flex_wrap()
                    .children(COLOR_PICKER_SWATCHES.iter().map(|(hex_val, name_zh, preview_hex)| {
                        let active = cur_col.eq_ignore_ascii_case(hex_val);
                        let swatch_hex = if *hex_val == "auto" { pal.accent_hex } else { *preview_hex };
                        let next_val = *hex_val;
                        let tip_lbl = *name_zh;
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
                            .tooltip(move |w, cx| Tooltip::new(tip_lbl).build(w, cx))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.commit_setting(def, json!(next_val), cx);
                            }))
                            .child(
                                div()
                                    .size(px(18.0))
                                    .rounded(px(99.0))
                                    .bg(rgb(swatch_hex))
                                    .border_1()
                                    .border_color(pal.border_subtle),
                            )
                    }))
                    .child(
                        div()
                            .pl(px(4.0))
                            .text_size(px(12.0))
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
                let hk_start = hk_name.to_string();
                let hk_clear = hk_name.to_string();

                v_flex()
                    .items_end()
                    .gap(px(5.0))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .child(if is_rec {
                                div()
                                    .id(SharedString::from(format!("hk-rec-{}", def.id)))
                                    .h(px(BTN_H_STANDARD))
                                    .px(px(12.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent)
                                    .flex()
                                    .items_center()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cancel_hotkey_recording(cx);
                                    }))
                                    .child(lucide_svg("keyboard", 13.5).text_color(pal.accent_text))
                                    .child(
                                        div()
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.accent_text)
                                            .child("请按下快捷键... (Esc 取消)"),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .id(SharedString::from(format!("hk-btn-{}", def.id)))
                                    .h(px(BTN_H_STANDARD))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(if conflict.is_some() {
                                        pal.danger
                                    } else {
                                        pal.border_subtle
                                    })
                                    .hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
                                    .flex()
                                    .items_center()
                                    .cursor_pointer()
                                    .tooltip(|w, cx| Tooltip::new("点击录制新的全局快捷键").build(w, cx))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.begin_hotkey_recording(hk_start.clone(), cx);
                                    }))
                                    .child(kbd_combo(raw, pal))
                                    .into_any_element()
                            })
                            .when(!raw.is_empty() && !is_rec, |row| {
                                row.child(
                                    icon_button(
                                        SharedString::from(format!("hk-clr-{}", def.id)),
                                        "x",
                                        "清空此快捷键绑定",
                                        BTN_H_COMPACT,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_hotkey_binding(&hk_clear, "", cx);
                                    })),
                                )
                            }),
                    )
                    .when_some(conflict, |col, msg| {
                        col.child(
                            h_flex()
                                .gap(px(4.0))
                                .items_center()
                                .child(lucide_svg("circle-alert", 12.5).text_color(pal.danger))
                                .child(
                                    div()
                                        .text_size(px(11.8))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.danger)
                                        .child(format!("冲突：{msg}")),
                                ),
                        )
                    })
                    .into_any_element()
            }
            ControlKind::ActionRow => {
                let primary_label = if def.id == "gen-act-reset" && self.reset_confirm_pending {
                    "确认重置全部设置"
                } else if !def.hotkey_or_action.is_empty() {
                    def.hotkey_or_action
                } else {
                    "执行"
                };
                h_flex()
                    .gap(px(6.0))
                    .items_center()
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
                        row.child(
                            std_button(
                                SharedString::from(format!("act2-{}", def.id)),
                                def.secondary_action,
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
            .min_w(px(180.0))
            .gap(px(2.0))
            .child(
                h_flex()
                    .gap(px(6.0))
                    .items_center()
                    .flex_wrap()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(def.fallback_zh),
                    )
                    .when(modified, |r| {
                        r.child(
                            div()
                                .px(px(6.0))
                                .py(px(1.0))
                                .rounded(px(R_CHIP))
                                .bg(pal.accent_soft)
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.accent_text)
                                .child("已修改"),
                        )
                        .child(
                            icon_button(
                                SharedString::from(format!("rst-{}", def.id)),
                                "rotate-ccw",
                                "恢复默认设置",
                                24.0,
                            )
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let dft = default_value(def);
                                if let Some(inp) = this.text_inputs.get(def.id).cloned() {
                                    let s = dft.as_str().unwrap_or("").to_string();
                                    inp.update(cx, |st, cx| st.set_value(s, window, cx));
                                }
                                this.commit_setting(def, dft, cx);
                            })),
                        )
                    }),
            )
            .when(!def.desc_fallback_zh.is_empty(), |col| {
                col.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(pal.text_muted)
                        .child(def.desc_fallback_zh),
                )
            });

        if stacked_control {
            v_flex()
                .w_full()
                .px(px(16.0))
                .py(px(12.0))
                .when(!is_first, |row| row.border_t_1().border_color(pal.divider))
                .gap(px(9.0))
                .child(label_block)
                .child(control_el)
                .into_any_element()
        } else {
            h_flex()
                .w_full()
                .px(px(16.0))
                .py(px(12.0))
                .when(!is_first, |row| row.border_t_1().border_color(pal.divider))
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .child(label_block)
                .child(control_el)
                .into_any_element()
        }
    }

    // ── Linear × macOS × Arke 静谧精致左侧导航栏（218px 展开态 / 52px 紧凑图标导轨） ──
    fn render_sidebar(
        &self,
        pal: GpuiPalette,
        collapsed: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let visible_pages: Vec<_> = PAGES
            .iter()
            .filter(|p| is_page_visible_in_sidebar(p, &self.active_plugins))
            .collect();
        let groups: &[(PageCategory, &str)] = &[
            (PageCategory::System, "系统"),
            (PageCategory::CoreTools, "效率工具"),
            (PageCategory::Insights, "洞察与关于"),
        ];
        let show_todo = self.active_plugins.contains("todo");
        let show_search = self.active_plugins.contains("search");

        if collapsed {
            return v_flex()
                .w(px(52.0))
                .h_full()
                .bg(pal.sidebar_bg)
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
                            let tip_text = page.fallback_zh;
                            div()
                                .id(SharedString::from(format!("rail-{}", page.id)))
                                .relative()
                                .size(px(32.0))
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .bg(if active { pal.wash_strong } else { gpui_kit::transparent_black() })
                                .hover(move |s| s.bg(if active { pal.wash_strong } else { pal.wash }))
                                .tooltip(move |w, cx| Tooltip::new(tip_text).build(w, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.navigate(&pid, None, cx);
                                }))
                                .when(active, |el| {
                                    el.child(
                                        div()
                                            .absolute()
                                            .left(px(0.0))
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
                        .when(show_todo, |col| {
                            col.child(
                                div()
                                    .id("rail-launch-todo")
                                    .size(px(28.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.wash))
                                    .tooltip(|w, cx| Tooltip::new("打开独立待办清单").build(w, cx))
                                    .on_click(|_, _, _| {
                                        push_host_command(HostUiCommand::ShowTodo { view: None });
                                    })
                                    .child(lucide_svg("square-check", 14.0).text_color(pal.text_secondary)),
                            )
                        })
                        .when(show_search, |col| {
                            col.child(
                                div()
                                    .id("rail-launch-search")
                                    .size(px(28.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(pal.wash))
                                    .tooltip(|w, cx| Tooltip::new("呼出全局秒搜 (Alt+Space)").build(w, cx))
                                    .on_click(|_, _, _| {
                                        push_host_command(HostUiCommand::ShowSearch { initial_query: None });
                                    })
                                    .child(lucide_svg("search", 14.0).text_color(pal.text_secondary)),
                            )
                        })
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
                                .tooltip(|w, cx| Tooltip::new("问题反馈与诊断打包").build(w, cx))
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
                                .tooltip(|w, cx| Tooltip::new("打开使用引导").build(w, cx))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open_onboarding_modal(cx);
                                }))
                                .child(lucide_svg("compass", 14.0).text_color(pal.text_secondary)),
                        ),
                )
                .into_any_element();
        }

        // 展开态 218px 静谧精密左侧栏（全列 10px 严格基准线 + 内嵌微灰搜索槽 + 单行透明底栏）
        v_flex()
            .w(px(218.0))
            .h_full()
            .bg(pal.sidebar_bg)
            .pt(px(6.0))
            .gap(px(8.0))
            // 1. 融入侧栏的 28px 内嵌微灰搜索槽（与下方导航项共用精确 10px 左右基准线）
            .child(
                div().w_full().px(px(10.0)).child(
                    h_flex()
                        .h(px(28.0))
                        .w_full()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .bg(pal.control_track)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .child(lucide_svg("search", 13.0).text_color(pal.text_muted))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.search_input)
                                    .appearance(false)
                                    .cleanable(true),
                            ),
                        ),
                ),
            )
            // 2. 24 页轻盈克制导航列表（未选中 NORMAL 字重零压迫，选中 SEMIBOLD + 2.5x14px 强调短条）
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .px(px(10.0))
                    .pb(px(6.0))
                    .children(groups.iter().enumerate().map(|(g_idx, (grp, title))| {
                        let items: Vec<_> = visible_pages
                            .iter()
                            .copied()
                            .filter(|p| p.category == *grp)
                            .collect();
                        v_flex()
                            .gap(px(1.5))
                            .when(g_idx > 0, |c| c.mt(px(12.0)))
                            .child(
                                div()
                                    .px(px(10.0))
                                    .pb(px(3.0))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(*title),
                            )
                            .children(items.into_iter().map(|page| {
                                let pid = page.id.to_string();
                                let active = self.active_page == page.id && self.search_query.trim().is_empty();
                                h_flex()
                                    .id(SharedString::from(format!("nav-{}", page.id)))
                                    .relative()
                                    .h(px(29.0))
                                    .px(px(10.0))
                                    .rounded(px(R_CONTROL))
                                    .items_center()
                                    .gap(px(9.0))
                                    .cursor_pointer()
                                    .bg(if active { pal.wash_strong } else { gpui_kit::transparent_black() })
                                    .hover(move |s| s.bg(if active { pal.wash_strong } else { pal.wash }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(&pid, None, cx);
                                    }))
                                    .when(active, |row| {
                                        row.child(
                                            div()
                                                .absolute()
                                                .left(px(0.0))
                                                .top(px(7.5))
                                                .w(px(2.5))
                                                .h(px(14.0))
                                                .rounded(px(2.0))
                                                .bg(pal.accent),
                                        )
                                    })
                                    .child(mono_nav_icon(nav_icon_name(page.id), active, pal, 14.0))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.8))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                            .child(page.fallback_zh),
                                    )
                            }))
                    }))
                    .overflow_y_scrollbar(),
            )
            // 3. 贴合侧栏底部的单行极简 4 按钮透明工具条（彻底告别白底硬框割裂感）
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .child(flat_divider(pal))
                    .child(
                        h_flex()
                            .w_full()
                            .h(px(34.0))
                            .px(px(8.0))
                            .gap(px(2.0))
                            .items_center()
                            .when(show_todo, |r| {
                                r.child(
                                    h_flex()
                                        .id("launch-todo-quick")
                                        .flex_1()
                                        .h(px(28.0))
                                        .rounded(px(R_CONTROL))
                                        .items_center()
                                        .justify_center()
                                        .gap(px(3.5))
                                        .cursor_pointer()
                                        .text_color(pal.text_secondary)
                                        .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                        .tooltip(|w, cx| Tooltip::new("打开独立待办清单").build(w, cx))
                                        .on_click(|_, _, _| {
                                            push_host_command(HostUiCommand::ShowTodo { view: None });
                                        })
                                        .child(lucide_svg("square-check", 12.5).text_color(pal.text_muted))
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::NORMAL)
                                                .child("待办"),
                                        ),
                                )
                            })
                            .when(show_search, |r| {
                                r.child(
                                    h_flex()
                                        .id("launch-search-quick")
                                        .flex_1()
                                        .h(px(28.0))
                                        .rounded(px(R_CONTROL))
                                        .items_center()
                                        .justify_center()
                                        .gap(px(3.5))
                                        .cursor_pointer()
                                        .text_color(pal.text_secondary)
                                        .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                        .tooltip(|w, cx| Tooltip::new("呼出全局秒搜 (Alt+Space)").build(w, cx))
                                        .on_click(|_, _, _| {
                                            push_host_command(HostUiCommand::ShowSearch { initial_query: None });
                                        })
                                        .child(lucide_svg("search", 12.5).text_color(pal.text_muted))
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::NORMAL)
                                                .child("秒搜"),
                                        ),
                                )
                            })
                            .child(
                                h_flex()
                                    .id("open-feedback-modal")
                                    .flex_1()
                                    .h(px(28.0))
                                    .rounded(px(R_CONTROL))
                                    .items_center()
                                    .justify_center()
                                    .gap(px(3.5))
                                    .cursor_pointer()
                                    .text_color(pal.text_secondary)
                                    .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                    .tooltip(|w, cx| Tooltip::new("问题反馈与诊断打包").build(w, cx))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.feedback_result = None;
                                        this.active_modal = Some(ActiveModal::Feedback);
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("message-square-plus", 12.5).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::NORMAL)
                                            .child("反馈"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .id("open-onboarding-modal")
                                    .flex_1()
                                    .h(px(28.0))
                                    .rounded(px(R_CONTROL))
                                    .items_center()
                                    .justify_center()
                                    .gap(px(3.5))
                                    .cursor_pointer()
                                    .text_color(pal.text_secondary)
                                    .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                    .tooltip(|w, cx| Tooltip::new("打开使用引导").build(w, cx))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_onboarding_modal(cx);
                                    }))
                                    .child(lucide_svg("compass", 12.5).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::NORMAL)
                                            .child("引导"),
                                    ),
                            ),
                    ),
            )
            .into_any_element()
    }

    pub(super) fn open_onboarding_modal(&mut self, cx: &mut Context<Self>) {
        self.onboarding_view_mode = self.view_mode;
        self.onboarding_theme = self.theme_mode.clone();
        self.onboarding_accent = self.accent.clone();
        self.active_modal = Some(ActiveModal::Onboarding { step: 0 });
        cx.notify();
    }

    // ── 3 个全局内嵌原生模态窗 (Onboarding / Feedback / WhatsNew) ──────────
    fn render_active_modal(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let modal = self.active_modal.clone()?;
        let body = match modal {
            ActiveModal::Onboarding { step } => self.render_onboarding_modal(step, pal, cx).into_any_element(),
            ActiveModal::Feedback => self.render_feedback_modal(pal, cx).into_any_element(),
            ActiveModal::WhatsNew => self.render_whats_new_modal(pal, cx).into_any_element(),
        };

        Some(
            div()
                .id("global-modal-backdrop")
                .absolute()
                .inset_0()
                .bg(hsla(0.0, 0.0, 0.0, if pal.dark { 0.62 } else { 0.36 }))
                .flex()
                .items_center()
                .justify_center()
                .p(px(24.0))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.active_modal = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("global-modal-card-stop")
                        .w(px(600.0))
                        .max_w_full()
                        .max_h(px(620.0))
                        .rounded(px(R_OVERLAY))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .shadow(floating_shadows(pal.dark))
                        .overflow_hidden()
                        .on_click(|_, _, cx| {
                            cx.stop_propagation();
                        })
                        .child(body),
                )
                .into_any_element(),
        )
    }

    fn render_onboarding_modal(
        &self,
        step: u8,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let step_titles = [
            "欢迎使用 Tools3000",
            "选择设置界面展示层级",
            "自定义外观与主题强调色",
            "核心快捷键与托盘入口速览",
        ];
        let step_idx = (step as usize).min(3);
        let ob_accent_label = ACCENT_PRESETS
            .iter()
            .find(|s| s.id == self.onboarding_accent)
            .map(|s| s.label_zh)
            .unwrap_or("沉静蓝");

        v_flex()
            .w_full()
            .p(px(20.0))
            .gap(px(16.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(16.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(step_titles[step_idx]),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child(format!("步骤 {} / 4", step_idx + 1)),
                            ),
                    )
                    .child(
                        icon_button("close-onboarding", "x", "关闭引导 (Esc)", BTN_H_COMPACT)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_modal = None;
                                cx.notify();
                            })),
                    ),
            )
            // 步骤进度条
            .child(
                h_flex()
                    .gap(px(6.0))
                    .children((0..4u8).map(|i| {
                        div()
                            .flex_1()
                            .h(px(3.0))
                            .rounded(px(99.0))
                            .bg(if i <= step { pal.accent } else { pal.control_track })
                    })),
            )
            // 步骤主体内容
            .child(match step {
                0 => v_flex()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(pal.text_secondary)
                            .child("Tools3000 是基于纯原生 GPUI 与 C++ 微内核打造的桌面效率套件，全工具按需启动、极致省内存，且完全开源免费。"),
                    )
                    .child(
                        elevated_card(pal)
                            .overflow_hidden()
                            .children([
                                ("camera", "截图贴图与录屏", "Direct2D 毫秒选区、原位实况选字与演播室运镜"),
                                ("search", "全局极速秒搜", "NTFS MFT 全盘检索，按需启动绝不偷跑"),
                                ("square-check", "独立原生待办", "WAL 零丢失本地待办，支持 Microsoft To Do 无损导入"),
                            ].into_iter().enumerate().map(|(i, (ic, title, desc))| {
                                h_flex()
                                    .px(px(14.0))
                                    .py(px(11.0))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(lucide_svg(ic, 15.0).text_color(pal.text_secondary))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap(px(1.5))
                                            .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(title))
                                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(desc)),
                                    )
                            })),
                    )
                    .into_any_element(),
                1 => v_flex()
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .px(px(12.0))
                            .py(px(9.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .gap(px(8.0))
                            .items_center()
                            .child(lucide_svg("info", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .flex_1()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child("界面展示层级仅控制设置项的展开详略，绝不擅自开关您已启用或停用的任何功能模块。"),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap(px(8.0))
                            .children([
                                (SettingsViewMode::Simple, "简洁模式", "仅展示最核心的日常开关与快捷键，其余项自动收纳至「展开高级选项」"),
                                (SettingsViewMode::Standard, "标准模式（推荐）", "平衡高频配置与进阶控制，适合绝大多数日常与专业办公用户"),
                                (SettingsViewMode::Advanced, "高级模式", "默认直接展开全部 190+ 项精细调优参数与底层诊断项"),
                            ].into_iter().map(|(vm, title, desc)| {
                                let active = self.onboarding_view_mode == vm;
                                h_flex()
                                    .id(SharedString::from(format!("ob-vm-{}", vm.as_str())))
                                    .p(px(12.0))
                                    .rounded(px(R_CARD))
                                    .cursor_pointer()
                                    .bg(pal.surface_bg)
                                    .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                                    .when(!active, |el| {
                                        el.border_1()
                                            .border_color(pal.border_subtle)
                                            .hover(move |s| s.bg(pal.wash))
                                    })
                                    .items_center()
                                    .justify_between()
                                    .gap(px(12.0))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.onboarding_view_mode = vm;
                                        cx.notify();
                                    }))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(13.2))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if active { pal.accent_text } else { pal.text_primary })
                                                    .child(title),
                                            )
                                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(desc)),
                                    )
                                    .child(if active {
                                        lucide_svg("check", 16.0).text_color(pal.accent_text).into_any_element()
                                    } else {
                                        div().size(px(16.0)).into_any_element()
                                    })
                            })),
                    )
                    .into_any_element(),
                2 => v_flex()
                    .gap(px(14.0))
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .children([
                                ("system", "跟随系统", "monitor"),
                                ("light", "浅色主题", "sun"),
                                ("dark", "深色主题", "moon"),
                            ].into_iter().map(|(tid, label, ic)| {
                                let active = self.onboarding_theme == tid;
                                let next_t = tid.to_string();
                                v_flex()
                                    .id(SharedString::from(format!("ob-theme-{tid}")))
                                    .flex_1()
                                    .p(px(14.0))
                                    .rounded(px(R_CARD))
                                    .cursor_pointer()
                                    .items_center()
                                    .gap(px(7.0))
                                    .bg(pal.surface_bg)
                                    .when(active, |el| el.border(px(1.5)).border_color(pal.accent))
                                    .when(!active, |el| {
                                        el.border_1()
                                            .border_color(pal.border_subtle)
                                            .hover(move |s| s.bg(pal.wash))
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.onboarding_theme = next_t.clone();
                                        let dark = match next_t.as_str() {
                                            "dark" => true,
                                            "light" => false,
                                            _ => detect_system_dark_mode(),
                                        };
                                        this.theme_mode = next_t.clone();
                                        this.set_appearance(dark, this.onboarding_accent.clone(), window, cx);
                                    }))
                                    .child(lucide_svg(ic, 20.0).text_color(if active { pal.accent_text } else { pal.text_secondary }))
                                    .child(
                                        div()
                                            .text_size(px(12.8))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if active { pal.accent_text } else { pal.text_primary })
                                            .child(label),
                                    )
                            })),
                    )
                    .child(
                        h_flex()
                            .pt(px(10.0))
                            .border_t_1()
                            .border_color(pal.divider)
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(div().text_size(px(12.8)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child("主题强调色"))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .children(ACCENT_PRESETS.iter().map(|spec| {
                                        let active = self.onboarding_accent == spec.id;
                                        let aid = spec.id.to_string();
                                        let dot_hex = if pal.dark { spec.dark_hex } else { spec.hex };
                                        let tip_s = spec.label_zh;
                                        div()
                                            .id(SharedString::from(format!("ob-acc-{}", spec.id)))
                                            .size(px(26.0))
                                            .rounded(px(99.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .when(active, |el| el.border_2().border_color(rgb(dot_hex)))
                                            .when(!active, |el| {
                                                el.border_1()
                                                    .border_color(gpui_kit::transparent_black())
                                                    .hover(move |s| s.border_color(pal.border_strong))
                                            })
                                            .tooltip(move |w, cx| Tooltip::new(tip_s).build(w, cx))
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.onboarding_accent = aid.clone();
                                                this.set_appearance(this.dark, aid.clone(), window, cx);
                                            }))
                                            .child(div().size(px(18.0)).rounded(px(99.0)).bg(rgb(dot_hex)))
                                    }))
                                    .child(
                                        div()
                                            .pl(px(4.0))
                                            .text_size(px(12.2))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(ob_accent_label),
                                    ),
                            ),
                    )
                    .into_any_element(),
                _ => elevated_card(pal)
                    .overflow_hidden()
                    .children([
                        ("区域截图与标注", "F1"),
                        ("剪贴板直接贴图", "F3"),
                        ("呼出全局快速搜索", "Alt+Space"),
                        ("呼出历史剪贴板", "Alt+V"),
                        ("唤起上下文超级面板", "Alt+Q"),
                        ("折叠/展开设置左侧栏", "Ctrl+B"),
                    ].into_iter().enumerate().map(|(i, (label, combo))| {
                        h_flex()
                            .h(px(36.0))
                            .px(px(14.0))
                            .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(12.8)).font_weight(FontWeight::MEDIUM).child(label))
                            .child(kbd_combo(combo, pal))
                    }))
                    .into_any_element(),
            })
            // 底部按钮栏
            .child(
                h_flex()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .items_center()
                    .justify_between()
                    .child(
                        std_button("ob-prev", "上一步", BTN_H_STANDARD)
                            .outline()
                            .when(step == 0, |b| b.disabled(true))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if step > 0 {
                                    this.active_modal = Some(ActiveModal::Onboarding { step: step - 1 });
                                    cx.notify();
                                }
                            })),
                    )
                    .child(if step < 3 {
                        std_button("ob-next", "下一步", BTN_H_STANDARD)
                            .primary()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.active_modal = Some(ActiveModal::Onboarding { step: step + 1 });
                                cx.notify();
                            }))
                    } else {
                        std_button("ob-finish", "完成设置并开始使用", BTN_H_STANDARD)
                            .primary()
                            .icon(t3k_btn_icon("check"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                // 严格仅写回 3 条标准配置，绝不触碰 plugins.setEnabled
                                this.view_mode = this.onboarding_view_mode;
                                this.advanced_expanded = matches!(this.view_mode, SettingsViewMode::Advanced);
                                this.theme_mode = this.onboarding_theme.clone();
                                let dark = match this.theme_mode.as_str() {
                                    "dark" => true,
                                    "light" => false,
                                    _ => detect_system_dark_mode(),
                                };
                                this.set_appearance(dark, this.onboarding_accent.clone(), window, cx);
                                if is_ipc_connected() {
                                    call_rpc_fire_and_forget(
                                        "settings",
                                        "config.set",
                                        json!({ "key": "/settings/viewMode", "value": this.view_mode.as_str() }),
                                    );
                                    call_rpc_fire_and_forget(
                                        "settings",
                                        "general.updateSettings",
                                        json!({
                                            "theme": this.theme_mode,
                                            "accentColor": this.accent,
                                            "showOnboarding": false,
                                        }),
                                    );
                                }
                                this.active_modal = None;
                                this.toast_text = Some(("引导配置已保存，祝您使用愉快".into(), false));
                                cx.notify();
                            }))
                    }),
            )
    }

    fn render_feedback_modal(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let types: &[(&str, &str)] = &[
            ("bug", "功能缺陷"),
            ("suggestion", "体验建议"),
            ("performance", "性能问题"),
        ];
        let bundle_path = self
            .feedback_result
            .as_ref()
            .and_then(|v| v.get("exportedBundlePath"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let issue_url = self
            .feedback_result
            .as_ref()
            .and_then(|v| v.get("issueUrl"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("https://github.com/yuan278501381/tools3000/issues/new")
            .to_string();

        v_flex()
            .w_full()
            .p(px(20.0))
            .gap(px(14.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child("问题反馈与诊断打包"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("自动脱敏隐私路径与凭据，生成可直接提交至 GitHub Issues 的诊断报告")),
                    )
                    .child(
                        icon_button("close-feedback", "x", "关闭 (Esc)", BTN_H_COMPACT)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_modal = None;
                                cx.notify();
                            })),
                    ),
            )
            // 反馈类型 3 选 1（中性灰白分段器）
            .child(
                segmented_track(pal)
                    .w_full()
                    .children(types.iter().map(|(tid, lbl)| {
                        let active = self.feedback_type == *tid;
                        let next_t = *tid;
                        segmented_item(
                            SharedString::from(format!("fb-type-{tid}")),
                            *lbl,
                            active,
                            26.0,
                            pal,
                        )
                        .flex_1()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.feedback_type = next_t;
                            cx.notify();
                        }))
                    })),
            )
            .child(
                v_flex()
                    .gap(px(5.0))
                    .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("问题标题"))
                    .child(Input::new(&self.feedback_title_input).cleanable(true)),
            )
            .child(
                v_flex()
                    .gap(px(5.0))
                    .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("详细说明与复现步骤"))
                    .child(Input::new(&self.feedback_body_input)),
            )
            .child(
                v_flex()
                    .gap(px(5.0))
                    .child(div().text_size(px(12.2)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("联系方式（可选）"))
                    .child(Input::new(&self.feedback_contact_input).cleanable(true)),
            )
            .child(
                h_flex()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap(px(1.5))
                            .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child("附带自动脱敏诊断日志包"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child("自动剥离用户名与敏感字段，包含硬件与最近日志")),
                    )
                    .child(
                        Switch::new("fb-inc-logs")
                            .checked(self.feedback_include_logs)
                            .on_change(cx.listener(|this, checked, _, cx| {
                                this.feedback_include_logs = *checked;
                                cx.notify();
                            })),
                    ),
            )
            .when(self.feedback_result.is_some(), |col| {
                let bp = bundle_path.clone();
                let bp_open = bundle_path.clone();
                let url_open = issue_url.clone();
                col.child(
                    v_flex()
                        .p(px(12.0))
                        .rounded(px(R_CARD))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .gap(px(8.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child(if bp.is_empty() {
                                    "反馈报告已生成并复制到剪贴板".to_string()
                                } else {
                                    format!("诊断包已生成：{bp}")
                                }),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .when(!bp_open.is_empty(), |r| {
                                    r.child(
                                        std_button("fb-reveal", "打开诊断包位置", BTN_H_COMPACT)
                                            .outline()
                                            .icon(t3k_btn_icon("folder-open"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "feedback.revealBundle",
                                                    json!({ "path": bp_open }),
                                                    "已在资源管理器中定位诊断包".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                })
                                .child(
                                    std_button("fb-open-issue", "前往 GitHub 提交 Issue", BTN_H_COMPACT)
                                        .outline()
                                        .icon(t3k_btn_icon("external-link"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.invoke_host_action(
                                                "feedback.openExternalUrl",
                                                json!({ "url": url_open, "bundlePath": bp }),
                                                "已在浏览器中打开 GitHub Issue 提交页".into(),
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                )
            })
            .child(
                h_flex()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        std_button("fb-gh-direct", "直接前往 GitHub Issues", BTN_H_STANDARD)
                            .outline()
                            .icon(t3k_btn_icon("external-link"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "system.openExternal",
                                    json!({ "url": "https://github.com/yuan278501381/tools3000/issues" }),
                                    "已打开 GitHub Issues 页面".into(),
                                    cx,
                                );
                            })),
                    )
                    .child(
                        std_button(
                            "fb-submit-btn",
                            if self.feedback_submitting { "正在打包诊断日志..." } else { "打包诊断日志" },
                            BTN_H_STANDARD,
                        )
                        .primary()
                        .disabled(self.feedback_submitting)
                        .icon(t3k_btn_icon("upload"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            let title = this.feedback_title_input.read(cx).value().trim().to_string();
                            let desc = this.feedback_body_input.read(cx).value().trim().to_string();
                            let contact = this.feedback_contact_input.read(cx).value().trim().to_string();
                            if !is_ipc_connected() {
                                this.toast_text = Some(("独立预览模式无法打包本地诊断日志".into(), true));
                                cx.notify();
                                return;
                            }
                            this.feedback_submitting = true;
                            let q = this.pending_action_results.clone();
                            let dirty = this.async_dirty.clone();
                            call_rpc(
                                "settings",
                                "feedback.submit",
                                json!({
                                    "feedbackType": this.feedback_type,
                                    "title": if title.is_empty() { "Tools3000 使用反馈".to_string() } else { title },
                                    "description": desc,
                                    "contact": contact,
                                    "includeLogs": this.feedback_include_logs,
                                }),
                                move |val| {
                                    if let Ok(mut g) = q.lock() {
                                        g.push(("_feedback_submit".to_string(), val));
                                    }
                                    dirty.store(true, Ordering::Release);
                                },
                            );
                            cx.notify();
                        })),
                    ),
            )
    }

    fn render_whats_new_modal(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w_full()
            .max_h(px(600.0))
            .p(px(20.0))
            .gap(px(14.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        v_flex()
                            .gap(px(2.0))
                            .child(div().text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).child("版本更新日志"))
                            .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(format!("离线内置最近 {} 个正式发行版本变更记录", OFFLINE_RELEASE_NOTES.len()))),
                    )
                    .child(
                        icon_button("close-whatsnew", "x", "关闭 (Esc)", BTN_H_COMPACT)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_modal = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .max_h(px(450.0))
                    .rounded(px(R_CARD))
                    .border_1()
                    .border_color(pal.border_subtle)
                    .children(OFFLINE_RELEASE_NOTES.iter().enumerate().map(|(idx, note)| {
                        v_flex()
                            .p(px(14.0))
                            .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                            .gap(px(6.0))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .px(px(7.5))
                                            .py(px(1.5))
                                            .rounded(px(R_CHIP))
                                            .bg(if idx == 0 { pal.accent_soft } else { pal.control_track })
                                            .border_1()
                                            .border_color(if idx == 0 { pal.accent_border } else { pal.border_hairline })
                                            .text_size(px(11.8))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if idx == 0 { pal.accent_text } else { pal.text_primary })
                                            .child(note.version),
                                    )
                                    .when(idx == 0, |r| {
                                        r.child(
                                            div()
                                                .text_size(px(11.8))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .child("最新版本"),
                                        )
                                    }),
                            )
                            .child(
                                v_flex()
                                    .gap(px(3.5))
                                    .children(note.body.lines().filter(|l| !l.trim().is_empty()).take(18).map(|line| {
                                        let trimmed = line.trim();
                                        let is_h = trimmed.starts_with('#');
                                        let clean = trimmed.trim_start_matches('#').trim();
                                        div()
                                            .text_size(if is_h { px(12.8) } else { px(12.2) })
                                            .font_weight(if is_h { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                            .text_color(if is_h { pal.text_primary } else { pal.text_secondary })
                                            .child(clean.to_string())
                                    })),
                            )
                    }))
                    .overflow_y_scrollbar(),
            )
            .child(
                h_flex()
                    .justify_end()
                    .child(
                        std_button("whatsnew-ok", "我知道了", BTN_H_STANDARD)
                            .primary()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.active_modal = None;
                                cx.notify();
                            })),
                    ),
            )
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
            "general" => Some(self.render_general_page(pal, is_narrow, cx).into_any_element()),
            "plugins" => Some(self.render_plugins_page(pal, is_narrow, cx).into_any_element()),
            "hotkeys" => Some(self.render_hotkeys_page(pal, is_narrow, cx).into_any_element()),
            "workflows" => Some(self.render_workflows_page(pal, is_narrow, cx).into_any_element()),
            "stats" => Some(self.render_stats_page(pal, is_narrow, cx).into_any_element()),
            "performance" => Some(self.render_performance_page(pal, is_narrow, cx).into_any_element()),
            "about" => Some(self.render_about_page(pal, is_narrow, cx).into_any_element()),
            // 效率工具 17 页
            "todo" => Some(self.render_todo_page(pal, is_narrow, cx).into_any_element()),
            "capture" => Some(self.render_capture_workbench(pal, is_narrow, cx).into_any_element()),
            "history" => Some(self.render_history_page(pal, is_narrow, cx).into_any_element()),
            "ocr" => Some(self.render_ocr_workbench(pal, is_narrow, cx).into_any_element()),
            "clipboard" => Some(self.render_clipboard_workbench(pal, is_narrow, cx).into_any_element()),
            "gesture" => Some(self.render_gesture_workbench(pal, is_narrow, window, cx).into_any_element()),
            "hotcorner" => Some(self.render_hotcorner_workbench(pal, is_narrow, window, cx).into_any_element()),
            "text_expander" => Some(self.render_text_expander_workbench(pal, is_narrow, window, cx).into_any_element()),
            "window_manager" => Some(self.render_window_manager_stage(pal, is_narrow, cx).into_any_element()),
            "keyboard_remapper" => Some(self.render_keyboard_remapper_workbench(pal, is_narrow, window, cx).into_any_element()),
            "search" => Some(self.render_search_workbench(pal, is_narrow, cx).into_any_element()),
            "dialog_enhancer" => Some(self.render_dialog_enhancer_workbench(pal, is_narrow, cx).into_any_element()),
            "file_locksmith" => Some(self.render_file_locksmith_workbench(pal, is_narrow, cx).into_any_element()),
            "picasa_viewer" => Some(self.render_picasa_viewer_workbench(pal, is_narrow, cx).into_any_element()),
            "keycast" => Some(self.render_keycast_stage(pal, is_narrow, cx).into_any_element()),
            "spotlight" => Some(self.render_spotlight_workbench(pal, cx).into_any_element()),
            "remote_boost" => Some(self.render_remote_boost_workbench(pal, is_narrow, cx).into_any_element()),
            _ => None,
        }
    }
}

impl Render for SettingsAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 双保险同步搜索框 IME 值
        let live_search = self.search_input.read(cx).value().to_string();
        if live_search != self.search_query {
            self.search_query = live_search;
        }
        self.drain_async_queues(window, cx);

        let viewport_w = window.viewport_size().width;
        let collapsed = self.sidebar_user_collapsed.unwrap_or(viewport_w < px(900.0));
        let is_narrow = viewport_w < px(980.0);

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let ipc_online = is_ipc_connected();
        let i18n = SettingsI18n::from_tag(&self.lang);
        let page_meta = find_page_by_id(&self.active_page).unwrap_or(&PAGES[0]);
        let page_tabs: Vec<_> = PAGE_TABS
            .iter()
            .filter(|t| t.page_id == self.active_page)
            .collect();
        let modified_count = count_modified_settings(&self.domains);
        let searching = !self.search_query.trim().is_empty();

        let filter = QueryFilter {
            page_id: &self.active_page,
            sub_tab: if page_tabs.is_empty() { "" } else { &self.active_sub_tab },
            search_query: &self.search_query,
            modified_only: self.modified_only,
            view_mode: self.view_mode,
            page_advanced_expanded: self.advanced_expanded,
        };
        let query_res = query_settings(&self.domains, &i18n, &filter);

        // 全局搜索命中但所属模块已停用时，收集一键启用提示卡片
        let disabled_hit_pages: Vec<_> = if searching {
            let q_low = self.search_query.trim().to_ascii_lowercase();
            PAGES
                .iter()
                .filter(|p| !is_page_visible_in_sidebar(p, &self.active_plugins))
                .filter(|p| {
                    p.fallback_zh.to_ascii_lowercase().contains(&q_low)
                        || p.fallback_en.to_ascii_lowercase().contains(&q_low)
                        || p.sub_fallback_zh.to_ascii_lowercase().contains(&q_low)
                        || query_res.primary_items.iter().any(|d| d.page_id == p.id)
                })
                .collect()
        } else {
            Vec::new()
        };

        // 按 section_zh 归组，打造 macOS Grouped Card 高级视觉层次
        let mut grouped_sections: Vec<(&'static str, Vec<&'static SettingDef>)> = Vec::new();
        for def in query_res.primary_items.iter().chain(query_res.advanced_items.iter()) {
            let sec = if def.section_zh.is_empty() {
                "常用配置"
            } else {
                def.section_zh
            };
            if let Some(last) = grouped_sections.last_mut().filter(|(name, _)| *name == sec) {
                last.1.push(*def);
            } else {
                grouped_sections.push((sec, vec![*def]));
            }
        }

        // 先构建通用设置卡片列表（需要 &mut self 惰性创建 TextInput 实体）
        let mut rendered_section_cards = Vec::with_capacity(grouped_sections.len());
        for (sec_name, defs) in grouped_sections {
            let mut rows = Vec::with_capacity(defs.len());
            for (i, def) in defs.into_iter().enumerate() {
                rows.push(
                    self.render_setting_row(def, pal, i == 0, is_narrow, window, cx)
                        .into_any_element(),
                );
            }
            rendered_section_cards.push(
                v_flex()
                    .gap(px(8.0))
                    .child(section_heading(sec_name, pal))
                    .child(elevated_card(pal).overflow_hidden().children(rows)),
            );
        }

        let workbench_el = if !searching {
            self.render_page_workbench(pal, is_narrow, window, cx)
        } else {
            None
        };

        let view_modes: &[(SettingsViewMode, &str)] = &[
            (SettingsViewMode::Simple, "简洁"),
            (SettingsViewMode::Standard, "标准"),
            (SettingsViewMode::Advanced, "高级"),
        ];

        let cur_lang_idx = QUICK_LANG_CYCLE
            .iter()
            .position(|(code, _, _)| self.lang.eq_ignore_ascii_case(code))
            .unwrap_or(0);
        let (_, cur_lang_short, cur_lang_name) = QUICK_LANG_CYCLE[cur_lang_idx];
        let next_lang_code = QUICK_LANG_CYCLE[(cur_lang_idx + 1) % QUICK_LANG_CYCLE.len()].0;

        let (theme_icon, theme_label) = match self.theme_mode.as_str() {
            "dark" => ("moon", "深色"),
            "light" => ("sun", "浅色"),
            _ => ("monitor", "系统"),
        };

        let inner_canvas = v_flex()
            .w_full()
            .min_w_0()
            .max_w(px(840.0))
            .mx_auto()
            .px(px(if is_narrow { 20.0 } else { 28.0 }))
            .pt(px(14.0))
            .pb(px(48.0))
            .gap(px(16.0))
            // 搜索命中已停用模块一键启用卡片（扁平无套盒）
            .when(!disabled_hit_pages.is_empty(), |col| {
                col.child(
                    elevated_card(pal)
                        .overflow_hidden()
                        .child(
                            h_flex()
                                .px(px(16.0))
                                .py(px(10.0))
                                .gap(px(8.0))
                                .items_center()
                                .bg(pal.surface_elevated)
                                .child(lucide_svg("boxes", 14.0).text_color(pal.text_secondary))
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_secondary)
                                        .child("以下匹配的效率模块当前已停用"),
                                ),
                        )
                        .children(disabled_hit_pages.into_iter().map(|p| {
                            let req = p.requires_plugin.unwrap_or(p.id).to_string();
                            let pid = p.id.to_string();
                            h_flex()
                                .px(px(16.0))
                                .py(px(11.0))
                                .border_t_1()
                                .border_color(pal.divider)
                                .items_center()
                                .justify_between()
                                .gap(px(10.0))
                                .child(
                                    v_flex()
                                        .gap(px(1.5))
                                        .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child(p.fallback_zh))
                                        .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(p.sub_fallback_zh)),
                                )
                                .child(
                                    std_button(SharedString::from(format!("en-open-{}", p.id)), "启用并打开", BTN_H_COMPACT)
                                        .outline()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_plugin_enabled(&req, true, cx);
                                            this.navigate(&pid, None, cx);
                                        })),
                                )
                        })),
                )
            })
            // 专属工作台视图
            .when_some(workbench_el, |c, el| c.child(el))
            // 通用 Grouped Card 设置项
            .children(rendered_section_cards)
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
                                .text_size(px(14.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("未找到匹配的设置项或功能模块"),
                        )
                        .child(
                            div()
                                .text_size(px(12.2))
                                .text_color(pal.text_muted)
                                .child("可尝试搜索拼音首字母、中文关键词（如：截图 / 热键 / 托盘 / 水波纹）"),
                        ),
                )
            })
            // 展开/收起高级选项
            .when(query_res.hidden_advanced_count > 0 && !self.advanced_expanded, |c| {
                c.child(
                    std_button(
                        "expand-advanced",
                        format!("展开高级选项 ({} 项)", query_res.hidden_advanced_count),
                        BTN_H_COMFORT,
                    )
                    .outline()
                    .w_full()
                    .icon(t3k_btn_icon("chevron-down"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.advanced_expanded = true;
                        cx.notify();
                    })),
                )
            })
            .when(
                query_res.hidden_advanced_count > 0
                    && self.advanced_expanded
                    && !matches!(self.view_mode, SettingsViewMode::Advanced),
                |c| {
                    c.child(
                        std_button("collapse-advanced", "收起高级选项", BTN_H_STANDARD)
                            .ghost()
                            .w_full()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.advanced_expanded = false;
                                cx.notify();
                            })),
                    )
                },
            );

        let gpui_ram_mb = current_working_set_mb();

        v_flex()
            .id("settings-root-container")
            .size_full()
            .relative()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .on_key_down(cx.listener(Self::handle_key_down))
            // 1. 极净 36px 外框一体顶栏（状态与权限信息优雅下沉至底部 24px 状态栏）
            .child(
                TitleBar::new()
                    .h(px(TITLEBAR_H))
                    .bg(pal.titlebar_bg)
                    .border_0()
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .pr(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        titlebar_clickable(
                                            div()
                                                .id("top-toggle-sidebar")
                                                .size(px(BTN_H_COMPACT))
                                                .rounded(px(R_CONTROL))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .text_color(pal.text_secondary)
                                                .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(if collapsed {
                                                        "展开侧边栏 (Ctrl+B)"
                                                    } else {
                                                        "收起侧边栏 (Ctrl+B)"
                                                    })
                                                    .build(w, cx)
                                                }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.sidebar_user_collapsed = Some(!collapsed);
                                            cx.notify();
                                        }))
                                        .child(
                                            lucide_svg(
                                                if collapsed { "panel-left-open" } else { "panel-left-close" },
                                                14.5,
                                            )
                                            .text_color(pal.text_secondary),
                                        ),
                                    )
                                    .child(brand_logo_badge(pal, "T", 20.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("Tools3000"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    // 视图模式中性灰白分段器（简洁 | 标准 | 高级，内置 titlebar_clickable 防 HTCAPTION 吞噬）
                                    .child(
                                        titlebar_clickable(segmented_track(pal)).children(view_modes.iter().map(|(vm, lbl)| {
                                            let active = self.view_mode == *vm;
                                            let next_vm = *vm;
                                            segmented_item(
                                                SharedString::from(format!("vm-{}", vm.as_str())),
                                                *lbl,
                                                active,
                                                22.0,
                                                pal,
                                            )
                                            .px(px(9.0))
                                            .tooltip(|w, cx| {
                                                Tooltip::new("切换设置展示层级，不影响任何功能模块的启用或停用")
                                                    .build(w, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.view_mode = next_vm;
                                                this.advanced_expanded = matches!(next_vm, SettingsViewMode::Advanced);
                                                if is_ipc_connected() {
                                                    call_rpc_fire_and_forget(
                                                        "settings",
                                                        "config.set",
                                                        json!({ "key": "/settings/viewMode", "value": next_vm.as_str() }),
                                                    );
                                                }
                                                cx.notify();
                                            }))
                                        })),
                                    )
                                    // 快速语言切换（26px 轻幽灵，titlebar_clickable 防 HTCAPTION 吞噬）
                                    .child(
                                        titlebar_clickable(
                                            h_flex()
                                                .id("top-cycle-lang")
                                                .h(px(BTN_H_COMPACT))
                                                .px(px(7.0))
                                                .rounded(px(R_CONTROL))
                                                .gap(px(4.5))
                                                .items_center()
                                                .cursor_pointer()
                                                .text_color(pal.text_secondary)
                                                .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(format!("当前语言：{cur_lang_name}（点击快速切换）"))
                                                        .build(w, cx)
                                                }),
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.lang = next_lang_code.to_string();
                                            let dom = this.domains.entry("general".to_string()).or_insert_with(|| json!({}));
                                            write_dotted_value(dom, "language", json!(next_lang_code));
                                            if is_ipc_connected() {
                                                call_rpc_fire_and_forget(
                                                    "settings",
                                                    "general.updateSettings",
                                                    json!({ "language": next_lang_code }),
                                                );
                                            }
                                            this.toast_text = Some((format!("界面语言已切换：{next_lang_code}"), false));
                                            cx.notify();
                                        }))
                                        .child(lucide_svg("globe", 13.5).text_color(pal.text_secondary))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(cur_lang_short),
                                        ),
                                    )
                                    // 主题快速三态循环切换（26px 轻幽灵图标+标签按钮，titlebar_clickable 防 HTCAPTION 吞噬）
                                    .child(
                                        titlebar_clickable(
                                            h_flex()
                                                .id("top-cycle-theme")
                                                .h(px(BTN_H_COMPACT))
                                                .px(px(7.0))
                                                .rounded(px(R_CONTROL))
                                                .gap(px(4.5))
                                                .items_center()
                                                .cursor_pointer()
                                                .text_color(pal.text_secondary)
                                                .hover(move |s| s.bg(pal.wash).text_color(pal.text_primary))
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(format!("当前主题：{theme_label}（点击循环切换跟随系统/浅色/深色）"))
                                                        .build(w, cx)
                                                }),
                                        )
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let next_mode = match this.theme_mode.as_str() {
                                                "system" => "light",
                                                "light" => "dark",
                                                _ => "system",
                                            };
                                            this.theme_mode = next_mode.to_string();
                                            let dark = match next_mode {
                                                "dark" => true,
                                                "light" => false,
                                                _ => detect_system_dark_mode(),
                                            };
                                            this.set_appearance(dark, this.accent.clone(), window, cx);
                                            if is_ipc_connected() {
                                                call_rpc_fire_and_forget(
                                                    "settings",
                                                    "general.updateSettings",
                                                    json!({ "theme": next_mode }),
                                                );
                                            }
                                        }))
                                        .child(lucide_svg(theme_icon, 13.5).text_color(pal.text_secondary))
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .child(theme_label),
                                        ),
                                    ),
                            ),
                    ),
            )
            // 2. 主工作区：左侧无竖线纯净导航 + 右侧 Arke 嵌入式 r_8 纸张 (paper_gap = 4px)
            .child(
                h_flex()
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
                            .pr(px(4.0))
                            .overflow_hidden()
                            .child(
                                paper_surface(pal)
                                    .size_full()
                                    // 极净页头区（移除占空间大图标，保留干练排版与中性已修改筛选）
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .max_w(px(840.0))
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
                                                    .gap(px(2.5))
                                                    .child(
                                                        div()
                                                            .text_size(px(18.0))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(if !searching {
                                                                page_meta.fallback_zh.to_string()
                                                            } else {
                                                                format!("全局搜索：{}", self.search_query.trim())
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.5))
                                                            .text_color(pal.text_muted)
                                                            .child(page_meta.sub_fallback_zh),
                                                    ),
                                            )
                                            .child({
                                                let mod_only = self.modified_only;
                                                h_flex()
                                                    .id("toggle-modified-only")
                                                    .h(px(28.0))
                                                    .px(px(10.0))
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
                                                            .text_size(px(12.2))
                                                            .font_weight(if mod_only {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::MEDIUM
                                                            })
                                                            .text_color(if mod_only {
                                                                pal.accent_text
                                                            } else {
                                                                pal.text_secondary
                                                            })
                                                            .child(if modified_count > 0 {
                                                                format!("仅看已修改 ({modified_count})")
                                                            } else {
                                                                "仅看已修改".to_string()
                                                            }),
                                                    )
                                            }),
                                    )
                                    // 子分页中性灰白分段条（彻底消灭大蓝块！）
                                    .when(!searching && !page_tabs.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .w_full()
                                                .max_w(px(840.0))
                                                .mx_auto()
                                                .px(px(if is_narrow { 20.0 } else { 28.0 }))
                                                .pb(px(6.0))
                                                .child(
                                                    segmented_track(pal)
                                                        .w_full()
                                                        .children(page_tabs.iter().map(|tab| {
                                                            let active = self.active_sub_tab == tab.id;
                                                            let next_t = tab.id.to_string();
                                                            segmented_icon_item(
                                                                SharedString::from(format!("subtab-{}", tab.id)),
                                                                tab_icon_name(tab.icon_id),
                                                                tab.label_zh,
                                                                active,
                                                                TAB_H_STANDARD,
                                                                pal,
                                                            )
                                                            .flex_1()
                                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                                this.active_sub_tab = next_t.clone();
                                                                this.page_anim_seq = this.page_anim_seq.wrapping_add(1);
                                                                cx.notify();
                                                            }))
                                                        })),
                                                ),
                                        )
                                    })
                                    // 主滚动内容画布（滚动条贴合纸张右侧，animated_page_enter 严禁加 size_full）
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .min_h_0()
                                            .w_full()
                                            .child(animated_page_enter(
                                                ("page-enter", self.page_anim_seq),
                                                inner_canvas,
                                            ))
                                            .overflow_y_scrollbar(),
                                    ),
                            )
                            // 右下角空气感悬浮 Toast（限宽 420px）
                            .when_some(self.toast_text.clone(), |overlay, (msg, is_err)| {
                                overlay.child(
                                    h_flex()
                                        .absolute()
                                        .right(px(20.0))
                                        .bottom(px(16.0))
                                        .max_w(px(420.0))
                                        .px(px(12.0))
                                        .py(px(9.0))
                                        .rounded(px(R_CARD))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(if is_err { pal.danger } else { pal.border_strong })
                                        .shadow(floating_shadows(pal.dark))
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
                                                .text_size(px(12.2))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .child(msg),
                                        )
                                        .child(
                                            icon_button("dismiss-toast", "x", "关闭提示", 24.0)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toast_text = None;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                            }),
                    ),
            )
            // 3. Argus 同款底部 24px 极细状态栏（连接态 / 权限 / 引擎 / 实时物理内存 / 快捷键提示）
            .child(
                desktop_status_bar(pal)
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                h_flex()
                                    .gap(px(5.5))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(6.0))
                                            .rounded(px(99.0))
                                            .bg(if ipc_online { pal.success } else { pal.text_muted }),
                                    )
                                    .child(
                                        div()
                                            .text_color(if ipc_online { pal.text_secondary } else { pal.text_muted })
                                            .child(if ipc_online { "主引擎已连接" } else { "独立预览模式" }),
                                    ),
                            )
                            .child(div().w(px(1.0)).h(px(11.0)).bg(pal.divider))
                            .child(
                                h_flex()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("shield", 11.5).text_color(if self.elevated {
                                            pal.text_secondary
                                        } else {
                                            pal.text_muted
                                        }),
                                    )
                                    .child(
                                        div()
                                            .text_color(if self.elevated {
                                                pal.text_secondary
                                            } else {
                                                pal.text_muted
                                            })
                                            .child(if self.elevated { "管理员" } else { "标准用户" }),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child("GPUI 0.3")
                            .child(div().w(px(1.0)).h(px(10.0)).bg(pal.divider))
                            .child(format!("物理内存 {gpui_ram_mb:.1} MB"))
                            .when(!is_narrow, |r| {
                                r.child(div().w(px(1.0)).h(px(10.0)).bg(pal.divider))
                                    .child("Ctrl+K 搜索")
                                    .child(div().w(px(1.0)).h(px(10.0)).bg(pal.divider))
                                    .child("Ctrl+B 侧栏")
                            }),
                    ),
            )
            // 4. 全局内嵌模态窗层 (Onboarding / Feedback / WhatsNew)
            .when_some(self.render_active_modal(pal, cx), |root, modal_el| {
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
            let path = t3k_icon_path(name);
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
}
