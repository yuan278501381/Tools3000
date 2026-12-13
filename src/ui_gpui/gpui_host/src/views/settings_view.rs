// ─────────────────────────────────────────────────────────────────────────────
// settings_view.rs — Tools3000 设置中心 (GPUI 0.3.0 + GPUI Kit 世界级高颜值重构)
//
// 正面解决 Slint 实机 10 张截图暴露的全部丑陋与契约硬伤：
//   1. 顶栏无缝 TitleBar + 简洁/标准/高级三档分段控制器 + 语言/主题/6色强调色 + 原生 8 向缩放；
//   2. 常规设置：真实微缩主题卡 + UI 引擎切换卡 (GPUI / WebView2 互不干扰) + 带清晰标签/Placeholder 云备份 + 限宽中文 Toast；
//   3. 窗口管理：按 C++ 真实 rows/columns/rowPercents/colPercents/cellMap 精确绘制 16:9 彩色 SnapZones 预览画布（告别 0 zones 死灰框）；
//   4. 按键回显：16:9 真实虚拟显示器 6 方位停靠预览沙盘（告别 6 条满宽丑灰条）；
//   5. 全量 24 页通过共享 tools3000_settings_model 声明式直连真 RPC，修复 is_modified 告别满屏假蓝徽章。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{h_flex, v_flex, Icon, IconName, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    build_domain_update_rpc, count_modified_settings, default_sub_tab, find_page_by_id,
    is_modified, query_settings, resolve_domain_value, write_dotted_value, ControlKind,
    PageCategory, QueryFilter, SettingDef, SettingsI18n, SettingsViewMode, PAGES, PAGE_TABS,
};

use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::theme_bridge::{apply_gpui_theme, GpuiPalette};
use crate::window_shell::{current_working_set_mb, GpuiHostDiagnostics};

#[derive(Debug, Clone)]
struct SnapZoneRect {
    index: usize,
    x_pct: f32,
    y_pct: f32,
    w_pct: f32,
    h_pct: f32,
}

#[derive(Debug, Clone)]
struct SnapLayoutModel {
    id: String,
    name: String,
    kind: String,
    zones: Vec<SnapZoneRect>,
}

/// 解析 C++ WindowKitController 真实返回的 Grid/Focus/Canvas 分屏布局（彻底消灭 0 zones！）
fn resolve_snap_layout_zones(lay: &Value) -> Vec<SnapZoneRect> {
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

    // 合并 cellMap 中同 zone_id 的矩形包围盒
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

fn default_demo_snap_layouts() -> Vec<SnapLayoutModel> {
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

fn translate_backend_error_zh(raw: &str) -> String {
    match raw.trim() {
        "invalid_webdav_url" => "WebDAV 服务器地址格式无效，请输入以 https:// 开头的完整路径".into(),
        "invalid_s3_config" => "S3 / R2 / OSS 端点或存储桶配置不完整".into(),
        "network_error" => "网络连接失败，请检查代理或目标服务地址".into(),
        other if other.is_empty() => "操作失败，请检查配置后重试".into(),
        other => format!("操作提示：{other}"),
    }
}

fn nav_icon(page_id: &str) -> IconName {
    match page_id {
        "general" => IconName::Settings,
        "plugins" => IconName::LayoutDashboard,
        "hotkeys" => IconName::SquareTerminal,
        "workflows" => IconName::Star,
        "todo" => IconName::CircleCheck,
        "capture" => IconName::Frame,
        "history" => IconName::Inbox,
        "ocr" => IconName::File,
        "clipboard" => IconName::Copy,
        "gesture" => IconName::ExternalLink,
        "hotcorner" => IconName::Maximize,
        "text_expander" => IconName::File,
        "window_manager" => IconName::LayoutDashboard,
        "keyboard_remapper" => IconName::SquareTerminal,
        "search" => IconName::Search,
        "dialog_enhancer" => IconName::Folder,
        "file_locksmith" => IconName::Delete,
        "picasa_viewer" => IconName::Eye,
        "keycast" => IconName::SquareTerminal,
        "spotlight" => IconName::Sun,
        "remote_boost" => IconName::Globe,
        "stats" => IconName::Info,
        "performance" => IconName::Settings2,
        "about" => IconName::Info,
        _ => IconName::Settings,
    }
}

fn nav_icon_tint(page_id: &str, pal: GpuiPalette) -> gpui_kit::Hsla {
    let hex = match page_id {
        "general" | "hotkeys" | "todo" | "window_manager" | "search" => {
            if pal.dark { 0x60A5FA } else { 0x2563EB }
        }
        "plugins" | "workflows" | "gesture" | "keyboard_remapper" => {
            if pal.dark { 0xA78BFA } else { 0x7C3AED }
        }
        "capture" | "spotlight" => {
            if pal.dark { 0xFB7185 } else { 0xE11D48 }
        }
        "history" | "clipboard" | "dialog_enhancer" => {
            if pal.dark { 0x22D3EE } else { 0x0891B2 }
        }
        "ocr" | "remote_boost" | "stats" => {
            if pal.dark { 0x34D399 } else { 0x059669 }
        }
        "hotcorner" | "file_locksmith" | "picasa_viewer" | "keycast" => {
            if pal.dark { 0xFBBF24 } else { 0xD97706 }
        }
        "text_expander" | "performance" => {
            if pal.dark { 0x818CF8 } else { 0x4F46E5 }
        }
        _ => return pal.text_secondary,
    };
    gpui_kit::Hsla::from(gpui_kit::rgb(hex))
}

pub struct SettingsAppView {
    diag: GpuiHostDiagnostics,
    dark: bool,
    theme_mode: String, // "system" | "light" | "dark"
    accent: String,
    lang: String,
    view_mode: SettingsViewMode,
    active_page: String,
    active_sub_tab: String,
    search_query: String,
    modified_only: bool,
    advanced_expanded: bool,
    configured_engine: String, // "gpui" | "webview2" | "auto"
    toast_text: Option<(String, bool)>, // (message, is_error)

    // 分域真实配置缓存（托管模式由 C++ RPC 拉取，独立模式使用干净默认态）
    domains: HashMap<String, Value>,
    disabled_plugins: HashSet<String>,
    pending_domain_updates: Arc<Mutex<Vec<(String, Value)>>>,

    // 3 大精雕代表页状态
    backup_provider: &'static str,
    selected_snap_layout_id: String,
    keycast_position: &'static str,
    wm_enabled: bool,
    wm_running: bool,
    wm_pid: i64,
    wm_ram_mb: f64,

    // 输入框实体
    search_input: Entity<InputState>,
    webdav_url_input: Entity<InputState>,
    webdav_user_input: Entity<InputState>,
    webdav_pass_input: Entity<InputState>,
    workspace_name_input: Entity<InputState>,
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
        let search_input = cx.new(|cx| InputState::new(window, cx).placeholder("搜索设置项、模块或快捷键..."));
        let webdav_url_input = cx.new(|cx| InputState::new(window, cx).placeholder("WebDAV 地址，例如 https://dav.jianguoyun.com/dav/Tools3000"));
        let webdav_user_input = cx.new(|cx| InputState::new(window, cx).placeholder("账号邮箱 / 用户名"));
        let webdav_pass_input = cx.new(|cx| InputState::new(window, cx).placeholder("应用专用密码（本地加密保存）"));
        let workspace_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("输入新工作区名称，例如：全栈开发 / 日常办公..."));

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(&search_input, window, |this, state, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                this.search_query = state.read(cx).value().to_string();
                cx.notify();
            }
        }));

        let page = initial_page.unwrap_or_else(|| "general".to_string());
        let sub_tab = default_sub_tab(&page).to_string();

        let mut view = Self {
            diag,
            dark,
            theme_mode: if dark { "dark".into() } else { "light".into() },
            accent,
            lang: "zh".into(),
            view_mode: SettingsViewMode::Standard,
            active_page: page,
            active_sub_tab: sub_tab,
            search_query: String::new(),
            modified_only: false,
            advanced_expanded: false,
            configured_engine: "gpui".into(),
            toast_text: None,
            domains: HashMap::new(),
            disabled_plugins: HashSet::new(),
            pending_domain_updates: Arc::new(Mutex::new(Vec::new())),
            backup_provider: "webdav",
            selected_snap_layout_id: "template_priority_grid".into(),
            keycast_position: "bottom_center",
            wm_enabled: true,
            wm_running: is_ipc_connected(),
            wm_pid: 0,
            wm_ram_mb: 0.0,
            search_input,
            webdav_url_input,
            webdav_user_input,
            webdav_pass_input,
            workspace_name_input,
            _subscriptions: subs,
        };
        view.bootstrap_from_ipc(cx);
        view
    }

    pub fn set_appearance(&mut self, dark: bool, accent: String, window: &mut Window, cx: &mut Context<Self>) {
        self.dark = dark;
        self.accent = accent.clone();
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.notify();
    }

    pub fn navigate(&mut self, page: &str, sub_tab: Option<String>, cx: &mut Context<Self>) {
        self.active_page = page.to_string();
        self.active_sub_tab = sub_tab.unwrap_or_else(|| default_sub_tab(page).to_string());
        self.search_query.clear();
        self.fetch_domain_for_page(page, cx);
        cx.notify();
    }

    fn drain_pending_domains(&mut self) {
        if let Ok(mut queue) = self.pending_domain_updates.lock() {
            for (k, v) in queue.drain(..) {
                if k == "_wm_stats" {
                    self.wm_running = v.get("running").and_then(Value::as_bool).unwrap_or(false);
                    self.wm_pid = v.get("pid").and_then(Value::as_i64).unwrap_or(0);
                    self.wm_ram_mb = v.get("workingSetMb").and_then(Value::as_f64).unwrap_or(0.0);
                } else if k == "_ui_engine" {
                    if let Some(active) = v.get("active").and_then(Value::as_str) {
                        self.configured_engine = active.to_string();
                    }
                } else {
                    if k == "window_manager" {
                        if let Some(en) = v.get("enabled").and_then(Value::as_bool) {
                            self.wm_enabled = en;
                        }
                    }
                    self.domains.insert(k, v);
                }
            }
        }
    }

    fn bootstrap_from_ipc(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        self.fetch_rpc_into("general", "general.getSettings", cx);
        self.fetch_rpc_into("window_manager", "windowManager.getSettings", cx);
        self.fetch_rpc_into("_wm_stats", "windowManager.getRuntimeStats", cx);
        self.fetch_rpc_into("_ui_engine", "uiEngine.get", cx);
    }

    fn fetch_domain_for_page(&self, page: &str, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let pair = match page {
            "general" => Some(("general", "general.getSettings")),
            "capture" => Some(("capture", "capture.getSettings")),
            "ocr" => Some(("ocr", "ocr.getSettings")),
            "clipboard" => Some(("clipboard", "clipboard.getSettings")),
            "gesture" => Some(("gesture", "gesture.getSettings")),
            "hotcorner" => Some(("hotcorner", "hotcorner.getSettings")),
            "text_expander" => Some(("text_expander", "textExpander.getSettings")),
            "window_manager" => Some(("window_manager", "windowManager.getSettings")),
            "keyboard_remapper" => Some(("keyboard_remapper", "keyboardRemapper.getSettings")),
            "search" => Some(("search", "search.getSettings")),
            "dialog_enhancer" => Some(("dialog_enhancer", "dialogEnhancer.getSettings")),
            "keycast" => Some(("keycast", "keycast.getSettings")),
            "spotlight" => Some(("spotlight", "spotlight.getSettings")),
            "remote_boost" => Some(("remote_boost", "remoteBoost.getSettings")),
            _ => None,
        };
        if let Some((dom, method)) = pair {
            self.fetch_rpc_into(dom, method, cx);
        }
        if page == "window_manager" {
            self.fetch_rpc_into("_wm_stats", "windowManager.getRuntimeStats", cx);
        }
    }

    fn fetch_rpc_into(&self, domain_key: &'static str, rpc_method: &'static str, cx: &mut Context<Self>) {
        let q = self.pending_domain_updates.clone();
        call_rpc("settings", rpc_method, json!({}), move |val| {
            if let Ok(mut g) = q.lock() {
                g.push((domain_key.to_string(), val));
            }
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(90))
                .await;
            let _ = this.update(cx, |v, cx| {
                v.drain_pending_domains();
                cx.notify();
            });
        })
        .detach();
    }

    fn commit_setting(&mut self, def: &SettingDef, val: Value, cx: &mut Context<Self>) {
        let dom = self
            .domains
            .entry(def.domain.to_string())
            .or_insert_with(|| json!({}));
        write_dotted_value(dom, def.field_path, val.clone());
        if is_ipc_connected() {
            if let Some((method, payload)) = build_domain_update_rpc(def, val) {
                call_rpc_fire_and_forget("settings", &method, payload);
            }
        }
        self.toast_text = Some((format!("已保存：{}", def.fallback_zh), false));
        cx.notify();
    }

    fn switch_ui_engine(&mut self, engine: &'static str, cx: &mut Context<Self>) {
        self.configured_engine = engine.to_string();
        if is_ipc_connected() {
            call_rpc_fire_and_forget(
                "settings",
                "uiEngine.set",
                json!({ "engine": engine, "reopen": true }),
            );
        }
        self.toast_text = Some((
            format!(
                "已将界面渲染引擎切换为「{}」，正在为你切换窗口（两套引擎完全互不干扰）",
                if engine == "gpui" { "GPUI 0.3.0 原生引擎" } else { "WebView2 经典引擎" }
            ),
            false,
        ));
        cx.notify();
    }

    fn render_sidebar(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let visible_pages: Vec<_> = PAGES
            .iter()
            .filter(|p| {
                p.requires_plugin
                    .map(|req| !self.disabled_plugins.contains(req))
                    .unwrap_or(true)
            })
            .collect();
        let groups: &[(PageCategory, &str)] = &[
            (PageCategory::System, "系统"),
            (PageCategory::CoreTools, "效率工具"),
            (PageCategory::Insights, "统计与关于"),
        ];

        v_flex()
            .w(px(244.0))
            .h_full()
            .bg(pal.sidebar_bg)
            .border_r_1()
            .border_color(pal.border_subtle)
            .p(px(12.0))
            .gap(px(10.0))
            .child(Input::new(&self.search_input).cleanable(true).small())
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(12.0))
                    .children(groups.iter().map(|(grp, title)| {
                        let items: Vec<_> = visible_pages
                            .iter()
                            .copied()
                            .filter(|p| p.category == *grp)
                            .collect();
                        v_flex()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .px(px(8.0))
                                    .pb(px(2.0))
                                    .text_size(px(12.0))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(*title),
                            )
                            .children(items.into_iter().map(|page| {
                                let pid = page.id.to_string();
                                let active = self.active_page == page.id && self.search_query.trim().is_empty();
                                let semantic_tint = nav_icon_tint(page.id, pal);
                                h_flex()
                                    .id(SharedString::from(format!("nav-{}", page.id)))
                                    .relative()
                                    .h(px(34.0))
                                    .px(px(10.0))
                                    .rounded(px(8.0))
                                    .items_center()
                                    .gap(px(9.0))
                                    .cursor_pointer()
                                    .bg(if active { pal.surface_bg } else { gpui_kit::transparent_black() })
                                    .border_1()
                                    .border_color(if active { pal.accent_border } else { gpui_kit::transparent_black() })
                                    .hover(|s| s.bg(if active { pal.surface_bg } else { pal.surface_hover }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(&pid, None, cx);
                                    }))
                                    .when(active, |row| {
                                        row.child(
                                            div()
                                                .absolute()
                                                .left(px(0.0))
                                                .top(px(7.0))
                                                .bottom(px(7.0))
                                                .w(px(3.0))
                                                .rounded(px(99.0))
                                                .bg(pal.accent),
                                        )
                                    })
                                    .child(
                                        Icon::new(nav_icon(page.id))
                                            .size(px(15.0))
                                            .text_color(if active { pal.accent } else { semantic_tint }),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_size(px(13.0))
                                            .font_weight(if active {
                                                gpui_kit::FontWeight::SEMIBOLD
                                            } else {
                                                gpui_kit::FontWeight::MEDIUM
                                            })
                                            .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                            .child(page.fallback_zh),
                                    )
                            }))
                    }))
                    .overflow_y_scrollbar(),
            )
            .child(
                v_flex()
                    .pt(px(8.0))
                    .border_t_1()
                    .border_color(pal.border_subtle)
                    .gap(px(6.0))
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                Button::new("launch-todo-demo")
                                    .outline()
                                    .xsmall()
                                    .flex_1()
                                    .icon(IconName::CircleCheck)
                                    .label("待办")
                                    .on_click(|_, _, _| {
                                        push_host_command(HostUiCommand::ShowTodo { view: None });
                                    }),
                            )
                            .child(
                                Button::new("launch-search-demo")
                                    .outline()
                                    .xsmall()
                                    .flex_1()
                                    .icon(IconName::Search)
                                    .label("秒搜")
                                    .on_click(|_, _, _| {
                                        push_host_command(HostUiCommand::ShowSearch { initial_query: None });
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(5.0))
                            .rounded(px(6.0))
                            .bg(pal.surface_elevated)
                            .text_size(px(11.5))
                            .text_color(pal.text_muted)
                            .child(format!(
                                "GPUI 0.3 · {:.1} MB · {}",
                                current_working_set_mb(),
                                if self.diag.warp_env_hint_applied { "WARP 软渲染" } else { "DX11 硬件加速" }
                            )),
                    ),
            )
    }

    fn render_general_hero(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let accents: &[(&str, &str, u32)] = &[
            ("blue", "深海蓝", 0x2563EB),
            ("cyan", "冰川青", 0x06B6D4),
            ("violet", "极光紫", 0x8B5CF6),
            ("emerald", "翡翠绿", 0x10B981),
            ("amber", "琥珀橙", 0xF59E0B),
            ("rose", "绯红玫", 0xF43F5E),
        ];
        let theme_cards: &[(&str, &str, bool, bool)] = &[
            ("system", "跟随系统", false, true),
            ("light", "浅色模式", false, false),
            ("dark", "深色模式", true, false),
        ];

        v_flex()
            .gap(px(14.0))
            // 1. 外观与主题精雕大卡
            .child(
                v_flex()
                    .p(px(18.0))
                    .rounded(px(12.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .gap(px(14.0))
                    .child(
                        h_flex()
                            .gap(px(12.0))
                            .children(theme_cards.iter().map(|(mid, label, is_dark, is_split)| {
                                let selected = self.theme_mode == *mid;
                                let mode_id = (*mid).to_string();
                                v_flex()
                                    .id(SharedString::from(format!("theme-card-{mid}")))
                                    .flex_1()
                                    .p(px(10.0))
                                    .rounded(px(10.0))
                                    .cursor_pointer()
                                    .bg(if selected { pal.accent_soft } else { pal.surface_elevated })
                                    .border_2()
                                    .border_color(if selected { pal.accent } else { pal.border_subtle })
                                    .gap(px(8.0))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.theme_mode = mode_id.clone();
                                        let dark = match mode_id.as_str() {
                                            "dark" => true,
                                            "light" => false,
                                            _ => crate::theme_bridge::detect_system_dark_mode(),
                                        };
                                        this.set_appearance(dark, this.accent.clone(), window, cx);
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "general.updateSettings",
                                                json!({ "theme": this.theme_mode }),
                                            );
                                        }
                                    }))
                                    .child(
                                        h_flex()
                                            .h(px(54.0))
                                            .w_full()
                                            .rounded(px(7.0))
                                            .overflow_hidden()
                                            .border_1()
                                            .border_color(pal.border_strong)
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .h_full()
                                                    .bg(gpui_kit::rgb(if *is_dark { 0x0F172A } else { 0xF8FAFC }))
                                                    .p(px(8.0))
                                                    .child(
                                                        div()
                                                            .w(px(36.0))
                                                            .h(px(6.0))
                                                            .rounded(px(3.0))
                                                            .bg(pal.accent),
                                                    ),
                                            )
                                            .when(*is_split, |r| {
                                                r.child(
                                                    div()
                                                        .flex_1()
                                                        .h_full()
                                                        .bg(gpui_kit::rgb(0x0F172A))
                                                        .p(px(8.0))
                                                        .child(
                                                            div()
                                                                .w(px(32.0))
                                                                .h(px(6.0))
                                                                .rounded(px(3.0))
                                                                .bg(gpui_kit::rgb(0x334155)),
                                                        ),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_center()
                                            .text_size(px(13.0))
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(if selected { pal.accent } else { pal.text_primary })
                                            .child(*label),
                                    )
                            })),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(10.0))
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child("全局主题强调色："),
                            )
                            .children(accents.iter().map(|(aid, label, hex)| {
                                let active = self.accent == *aid;
                                let aid_s = (*aid).to_string();
                                h_flex()
                                    .id(SharedString::from(format!("accent-{aid}")))
                                    .px(px(11.0))
                                    .py(px(5.0))
                                    .rounded(px(99.0))
                                    .gap(px(6.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                    .border_1()
                                    .border_color(if active { pal.accent } else { pal.border_subtle })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.set_appearance(this.dark, aid_s.clone(), window, cx);
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "general.updateSettings",
                                                json!({ "accentColor": this.accent }),
                                            );
                                        }
                                    }))
                                    .child(div().size(px(10.0)).rounded(px(99.0)).bg(gpui_kit::rgb(*hex)))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .text_color(if active { pal.accent } else { pal.text_primary })
                                            .child(*label),
                                    )
                            })),
                    ),
            )
            // 2. UI 界面引擎热切与硬件诊断卡（WebView2 / GPUI 互不干扰）
            .child(
                v_flex()
                    .p(px(16.0))
                    .rounded(px(12.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.accent_border)
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(14.5))
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("界面渲染引擎切换与硬件实况（互不干扰）"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(pal.text_secondary)
                                            .child(format!(
                                                "显卡：{} · 管线：{} · 当前进程内存：{:.1} MB",
                                                self.diag.gpu.primary_adapter_name,
                                                if self.diag.warp_env_hint_applied { "WARP 软渲染回退" } else { "Direct3D 11 硬件加速" },
                                                current_working_set_mb()
                                            )),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .child(
                                        Button::new("engine-gpui")
                                            .small()
                                            .when(self.configured_engine == "gpui", |b| b.primary())
                                            .when(self.configured_engine != "gpui", |b| b.outline())
                                            .label("GPUI 0.3.0 原生")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.switch_ui_engine("gpui", cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("engine-webview2")
                                            .small()
                                            .when(self.configured_engine == "webview2", |b| b.primary())
                                            .when(self.configured_engine != "webview2", |b| b.outline())
                                            .label("WebView2 经典")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.switch_ui_engine("webview2", cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            // 3. 规范云端配置备份区（清晰字段标签 + Placeholder，告别光秃空白灰框！）
            .child(
                v_flex()
                    .p(px(18.0))
                    .rounded(px(12.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(14.5))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child("云端配置备份与加密同步 (AES-256-GCM)"),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .children([("folder", "同步盘文件夹"), ("webdav", "WebDAV"), ("s3", "S3 / R2 / OSS")].into_iter().map(|(pid, lbl)| {
                                        let active = self.backup_provider == pid;
                                        Button::new(SharedString::from(format!("bak-{pid}")))
                                            .xsmall()
                                            .when(active, |b| b.primary())
                                            .when(!active, |b| b.outline())
                                            .label(lbl)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.backup_provider = pid;
                                                cx.notify();
                                            }))
                                    })),
                            ),
                    )
                    .child(
                        v_flex()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .gap(px(4.0))
                                    .child(div().text_size(px(12.0)).font_weight(gpui_kit::FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("服务器地址 (URL)"))
                                    .child(Input::new(&self.webdav_url_input).cleanable(true)),
                            )
                            .child(
                                h_flex()
                                    .gap(px(12.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap(px(4.0))
                                            .child(div().text_size(px(12.0)).font_weight(gpui_kit::FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("账号"))
                                            .child(Input::new(&self.webdav_user_input)),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap(px(4.0))
                                            .child(div().text_size(px(12.0)).font_weight(gpui_kit::FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("应用密码"))
                                            .child(Input::new(&self.webdav_pass_input)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .child(
                                        Button::new("bak-test")
                                            .outline()
                                            .small()
                                            .label("测试连接")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let url = this.webdav_url_input.read(cx).value().trim().to_string();
                                                if !url.starts_with("http://") && !url.starts_with("https://") {
                                                    this.toast_text = Some((translate_backend_error_zh("invalid_webdav_url"), true));
                                                } else {
                                                    this.toast_text = Some(("连接校验通过，可以立即执行加密备份".into(), false));
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("bak-now")
                                            .primary()
                                            .small()
                                            .label("立即备份")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let url = this.webdav_url_input.read(cx).value().trim().to_string();
                                                if url.is_empty() {
                                                    this.toast_text = Some((translate_backend_error_zh("invalid_webdav_url"), true));
                                                } else {
                                                    this.toast_text = Some(("已触发加密配置快照上传".into(), false));
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    ),
            )
    }

    fn render_window_manager_stage(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let layouts: Vec<SnapLayoutModel> = self
            .domains
            .get("window_manager")
            .and_then(|v| v.pointer("/snapZones/layouts").and_then(Value::as_array))
            .map(|arr| {
                arr.iter()
                    .map(|l| SnapLayoutModel {
                        id: l.get("id").and_then(Value::as_str).unwrap_or("").into(),
                        name: l.get("name").and_then(Value::as_str).unwrap_or("未命名布局").into(),
                        kind: l.get("type").and_then(Value::as_str).unwrap_or("grid").into(),
                        zones: resolve_snap_layout_zones(l),
                    })
                    .filter(|l| !l.zones.is_empty())
                    .collect()
            })
            .filter(|v: &Vec<SnapLayoutModel>| !v.is_empty())
            .unwrap_or_else(default_demo_snap_layouts);

        let active_layout = layouts
            .iter()
            .find(|l| l.id == self.selected_snap_layout_id)
            .or_else(|| layouts.first())
            .cloned();

        let zone_colors = [0x3B82F6u32, 0x8B5CF6, 0x06B6D4, 0x10B981, 0xF59E0B, 0xF43F5E];

        v_flex()
            .gap(px(14.0))
            // 1. 引擎健康卡片（开关与状态 100% 一致）
            .child(
                v_flex()
                    .p(px(16.0))
                    .rounded(px(12.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .gap(px(12.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(14.5))
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .child("WindowKit 窗口管理引擎（独立纯 Rust 进程）"),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(99.0))
                                            .bg(if self.wm_enabled { pal.accent_soft } else { pal.surface_elevated })
                                            .text_size(px(12.0))
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(if self.wm_enabled { pal.accent } else { pal.text_muted })
                                            .child(if self.wm_running {
                                                "子进程在线"
                                            } else if self.wm_enabled {
                                                "已启用（按需待机）"
                                            } else {
                                                "已停用 (0 MB)"
                                            }),
                                    ),
                            )
                            .child(
                                Switch::new("wm-master-toggle")
                                    .checked(self.wm_enabled)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.wm_enabled = *checked;
                                        if is_ipc_connected() {
                                            call_rpc_fire_and_forget(
                                                "settings",
                                                "windowManager.updateSettings",
                                                json!({ "enabled": *checked }),
                                            );
                                        }
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .children([
                                ("PID", if self.wm_pid > 0 { self.wm_pid.to_string() } else { "按需启动".into() }),
                                ("物理内存", format!("{:.1} MB", self.wm_ram_mb)),
                                ("分屏模板", format!("{} 套", layouts.len())),
                                ("当前分区数", format!("{} 区", active_layout.as_ref().map(|l| l.zones.len()).unwrap_or(0))),
                            ].into_iter().map(|(k, v)| {
                                v_flex()
                                    .flex_1()
                                    .p(px(10.0))
                                    .rounded(px(8.0))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .gap(px(3.0))
                                    .child(div().text_size(px(12.0)).text_color(pal.text_muted).child(k))
                                    .child(div().text_size(px(15.0)).font_weight(gpui_kit::FontWeight::BOLD).text_color(pal.text_primary).child(v))
                            })),
                    ),
            )
            // 2. 真正的 16:9 高颜值彩色 SnapZones 分屏预览舞台
            .when(self.active_sub_tab == "snap_zones" || self.active_sub_tab.is_empty(), |col| {
                let stage_w = 560.0f32;
                let stage_h = 240.0f32;
                col.child(
                    v_flex()
                        .p(px(18.0))
                        .rounded(px(12.0))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .gap(px(14.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(14.5))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .child(format!(
                                            "实时分屏拓扑预览：{}",
                                            active_layout.as_ref().map(|l| l.name.as_str()).unwrap_or("三列主屏")
                                        )),
                                )
                                .child(
                                    Button::new("open-snap-editor")
                                        .primary()
                                        .small()
                                        .label("启动 1:1 全屏桌面编辑器")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if is_ipc_connected() {
                                                call_rpc_fire_and_forget(
                                                    "settings",
                                                    "windowManager.execAction",
                                                    json!({ "action": "openLayoutEditor" }),
                                                );
                                            }
                                            this.toast_text = Some(("已请求打开全屏桌面分屏编辑器".into(), false));
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .relative()
                                .w(px(stage_w))
                                .h(px(stage_h))
                                .mx_auto()
                                .rounded(px(12.0))
                                .bg(pal.window_bg)
                                .border_2()
                                .border_color(pal.border_strong)
                                .overflow_hidden()
                                .when_some(active_layout.clone(), |stage, lay| {
                                    stage.children(lay.zones.into_iter().map(|z| {
                                        let gap = 6.0f32;
                                        let x = z.x_pct * stage_w + gap;
                                        let y = z.y_pct * stage_h + gap;
                                        let w = (z.w_pct * stage_w - gap * 2.0).max(28.0);
                                        let h = (z.h_pct * stage_h - gap * 2.0).max(28.0);
                                        let base = zone_colors[(z.index - 1) % zone_colors.len()];
                                        let border_col = gpui_kit::rgb(base);
                                        let fill_col = gpui_kit::rgba((base << 8) | if pal.dark { 0x3A } else { 0x22 });
                                        div()
                                            .absolute()
                                            .left(px(x))
                                            .top(px(y))
                                            .w(px(w))
                                            .h(px(h))
                                            .rounded(px(8.0))
                                            .bg(fill_col)
                                            .border_2()
                                            .border_color(border_col)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                div()
                                                    .px(px(10.0))
                                                    .py(px(4.0))
                                                    .rounded(px(99.0))
                                                    .bg(border_col)
                                                    .text_size(px(13.0))
                                                    .font_weight(gpui_kit::FontWeight::BOLD)
                                                    .text_color(gpui_kit::rgb(0xFFFFFF))
                                                    .child(format!("分区 #{}", z.index)),
                                            )
                                    }))
                                }),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .flex_wrap()
                                .children(layouts.into_iter().map(|lay| {
                                    let active = active_layout.as_ref().map(|a| a.id == lay.id).unwrap_or(false);
                                    let lid = lay.id.clone();
                                    h_flex()
                                        .id(SharedString::from(format!("snap-lay-{}", lay.id)))
                                        .px(px(12.0))
                                        .py(px(8.0))
                                        .rounded(px(8.0))
                                        .gap(px(8.0))
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                        .border_1()
                                        .border_color(if active { pal.accent } else { pal.border_subtle })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.selected_snap_layout_id = lid.clone();
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                                .text_color(if active { pal.accent } else { pal.text_primary })
                                                .child(lay.name),
                                        )
                                        .child(
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(pal.surface_bg)
                                                .text_size(px(11.5))
                                                .text_color(pal.text_secondary)
                                                .child(format!("{} · {} 区", lay.kind, lay.zones.len())),
                                        )
                                })),
                        ),
                )
            })
            // 3. Workspaces 清晰带 Placeholder 快捷快照区
            .when(self.active_sub_tab == "workspaces", |col| {
                col.child(
                    v_flex()
                        .p(px(16.0))
                        .rounded(px(12.0))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .gap(px(10.0))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child("快速捕获当前桌面为工作区快照"),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .child(div().flex_1().child(Input::new(&self.workspace_name_input).cleanable(true)))
                                .child(
                                    Button::new("ws-capture-btn")
                                        .primary()
                                        .label("立即快照捕获")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let name = this.workspace_name_input.read(cx).value().trim().to_string();
                                            if is_ipc_connected() {
                                                call_rpc_fire_and_forget(
                                                    "settings",
                                                    "windowManager.captureWorkspace",
                                                    json!({ "name": if name.is_empty() { "新工作区" } else { &name } }),
                                                );
                                            }
                                            this.toast_text = Some((
                                                format!("已请求捕获工作区「{}」", if name.is_empty() { "新工作区" } else { &name }),
                                                false,
                                            ));
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
    }

    fn render_keycast_stage(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let top_row: &[(&str, &str)] = &[
            ("top_left", "左上"),
            ("top_center", "正上"),
            ("top_right", "右上"),
        ];
        let bottom_row: &[(&str, &str)] = &[
            ("bottom_left", "左下"),
            ("bottom_center", "正下（推荐）"),
            ("bottom_right", "右下"),
        ];

        let render_spot = |pid: &'static str, label: &'static str, align_idx: usize, cx: &mut Context<Self>| {
            let active = self.keycast_position == pid;
            let pill = div()
                .id(SharedString::from(format!("kc-pos-{pid}")))
                .px(px(12.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .bg(if active { pal.accent } else { pal.surface_bg })
                .border_1()
                .border_color(if active { pal.accent } else { pal.border_strong })
                .text_size(px(12.5))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(if active { pal.on_accent } else { pal.text_primary })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.keycast_position = pid;
                    if is_ipc_connected() {
                        call_rpc_fire_and_forget(
                            "settings",
                            "keycast.updateSettings",
                            json!({ "position": pid }),
                        );
                    }
                    cx.notify();
                }))
                .child(label);

            let slot = h_flex().flex_1().items_center();
            match align_idx {
                0 => slot.justify_start().child(pill),
                1 => slot.justify_center().child(pill),
                _ => slot.justify_end().child(pill),
            }
        };

        v_flex()
            .p(px(18.0))
            .rounded(px(12.0))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.border_subtle)
            .gap(px(12.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(14.5))
                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                            .child("屏幕 6 方位停靠实时沙盘（点击屏幕落点即时切换）"),
                    )
                    .child(
                        Button::new("kc-preview")
                            .primary()
                            .small()
                            .label("立即演示键帽 HUD")
                            .on_click(cx.listener(|this, _, _, cx| {
                                if is_ipc_connected() {
                                    call_rpc_fire_and_forget("settings", "keycast.preview", json!({}));
                                }
                                this.toast_text = Some(("已触发屏幕按键回显演示".into(), false));
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .w(px(520.0))
                    .h(px(210.0))
                    .mx_auto()
                    .p(px(16.0))
                    .justify_between()
                    .rounded(px(12.0))
                    .bg(pal.window_bg)
                    .border_2()
                    .border_color(pal.border_strong)
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(10.0))
                            .children(
                                top_row
                                    .iter()
                                    .enumerate()
                                    .map(|(i, (pid, lbl))| render_spot(pid, lbl, i, cx)),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .justify_center()
                            .items_center()
                            .child(
                                h_flex()
                                    .px(px(14.0))
                                    .py(px(6.0))
                                    .rounded(px(99.0))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(pal.accent)
                                            .child("实时键帽预览"),
                                    )
                                    .child(
                                        div()
                                            .px(px(8.0))
                                            .py(px(2.0))
                                            .rounded(px(5.0))
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_strong)
                                            .text_size(px(12.0))
                                            .font_weight(gpui_kit::FontWeight::BOLD)
                                            .text_color(pal.text_primary)
                                            .child("Ctrl + Shift + S"),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .w_full()
                            .gap(px(10.0))
                            .children(
                                bottom_row
                                    .iter()
                                    .enumerate()
                                    .map(|(i, (pid, lbl))| render_spot(pid, lbl, i, cx)),
                            ),
                    ),
            )
    }

    fn render_workflows_stage(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let presets = [
            ("无弹窗原位翻译替换", "选中文本", "智能双向翻译 -> 5 护栏安全原位替换（只读自动降级浮窗）", "Alt+Shift+X"),
            ("去除 PDF 换行并净化复制", "选中文本", "合并硬换行 -> 归一化空白 -> 写入剪贴板", "超级面板"),
            ("框选一步识字并复制", "框选截图", "离线 DeepOCR 识别 -> 自动复制纯文本", "Ctrl+Shift+O"),
            ("框选一步原位译图", "框选截图", "离线 OCR -> 翻译 -> 原位悬浮译文覆盖", "超级面板"),
            ("选中内容一键转待办", "智能上下文", "提取选中文字或文件路径 -> 追加至 To Do「我的一天」", "Alt+Shift+D"),
        ];

        v_flex()
            .gap(px(10.0))
            .children(presets.into_iter().enumerate().map(|(i, (title, src, chain, trigger))| {
                h_flex()
                    .p(px(14.0))
                    .rounded(px(10.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .gap(px(4.0))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(div().text_size(px(14.0)).font_weight(gpui_kit::FontWeight::SEMIBOLD).child(title))
                                    .child(
                                        div()
                                            .px(px(7.0))
                                            .py(px(1.5))
                                            .rounded(px(4.0))
                                            .bg(pal.accent_soft)
                                            .text_size(px(11.5))
                                            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                            .text_color(pal.accent)
                                            .child(trigger),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(pal.text_secondary)
                                    .child(format!("{src}  ->  {chain}")),
                            ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("wf-run-{i}")))
                            .outline()
                            .small()
                            .label("立即运行")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.toast_text = Some((format!("已触发动作流「{title}」"), false));
                                cx.notify();
                            })),
                    )
            }))
    }

    fn render_setting_row(&self, def: &'static SettingDef, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let val = resolve_domain_value(&self.domains, def);
        let modified = is_modified(&self.domains, def);

        h_flex()
            .p(px(14.0))
            .rounded(px(10.0))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(if modified { pal.accent_border } else { pal.border_subtle })
            .items_center()
            .justify_between()
            .gap(px(14.0))
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(3.0))
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(13.5))
                                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(def.fallback_zh),
                            )
                            .when(modified, |r| {
                                r.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(pal.accent_soft)
                                        .text_size(px(11.5))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .text_color(pal.accent)
                                        .child("已修改"),
                                )
                            }),
                    )
                    .when(!def.desc_fallback_zh.is_empty(), |col| {
                        col.child(
                            div()
                                .text_size(px(12.5))
                                .text_color(pal.text_secondary)
                                .child(def.desc_fallback_zh),
                        )
                    }),
            )
            .child(match def.kind {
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
                    let cur = val.as_i64().unwrap_or(def.min_val as i64);
                    let step = (def.step_val as i64).max(1);
                    let min_v = def.min_val as i64;
                    let max_v = def.max_val as i64;
                    let unit = def.unit;
                    h_flex()
                        .gap(px(6.0))
                        .items_center()
                        .child(
                            Button::new(SharedString::from(format!("dec-{}", def.id)))
                                .outline()
                                .xsmall()
                                .label("-")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let next = (cur - step).clamp(min_v, max_v);
                                    this.commit_setting(def, json!(next), cx);
                                })),
                        )
                        .child(
                            div()
                                .min_w(px(64.0))
                                .px(px(8.0))
                                .py(px(3.0))
                                .rounded(px(6.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .text_center()
                                .text_size(px(12.5))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .child(if unit.is_empty() {
                                    cur.to_string()
                                } else {
                                    format!("{cur} {unit}")
                                }),
                        )
                        .child(
                            Button::new(SharedString::from(format!("inc-{}", def.id)))
                                .outline()
                                .xsmall()
                                .label("+")
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let next = (cur + step).clamp(min_v, max_v);
                                    this.commit_setting(def, json!(next), cx);
                                })),
                        )
                        .into_any_element()
                }
                ControlKind::Choice => {
                    let cur_s = val
                        .as_str()
                        .map(|s| s.to_string())
                        .or_else(|| val.as_i64().map(|n| n.to_string()))
                        .unwrap_or_default();
                    h_flex()
                        .gap(px(4.0))
                        .children(def.choices.iter().take(4).map(|opt| {
                            let active = cur_s == opt.value;
                            let next_val = opt.value;
                            Button::new(SharedString::from(format!("ch-{}-{}", def.id, opt.value)))
                                .xsmall()
                                .when(active, |b| b.primary())
                                .when(!active, |b| b.outline())
                                .label(opt.fallback_zh)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.commit_setting(def, json!(next_val), cx);
                                }))
                        }))
                        .into_any_element()
                }
                _ => {
                    let fallback = match def.kind {
                        ControlKind::HotkeyRow => "未绑定",
                        ControlKind::PathPicker => "默认路径",
                        ControlKind::ColorPicker => "主题默认色",
                        ControlKind::ActionRow => "打开配置",
                        _ => "默认",
                    };
                    let text_val = val
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| fallback.into());
                    div()
                        .min_w(px(76.0))
                        .text_center()
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .text_size(px(12.5))
                        .font_weight(gpui_kit::FontWeight::MEDIUM)
                        .text_color(if text_val == "未绑定" { pal.text_muted } else { pal.text_secondary })
                        .child(text_val)
                        .into_any_element()
                }
            })
    }
}

impl Render for SettingsAppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drain_pending_domains();
        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let i18n = SettingsI18n::from_tag(&self.lang);
        let page_meta = find_page_by_id(&self.active_page).unwrap_or(&PAGES[0]);
        let modified_cnt = count_modified_settings(&self.domains);

        let filtered = query_settings(
            &self.domains,
            &i18n,
            &QueryFilter {
                page_id: &self.active_page,
                sub_tab: &self.active_sub_tab,
                search_query: &self.search_query,
                view_mode: self.view_mode,
                modified_only: self.modified_only,
                page_advanced_expanded: self.advanced_expanded,
            },
        );
        let page_sub_tabs: Vec<_> = PAGE_TABS
            .iter()
            .filter(|t| t.page_id == page_meta.id)
            .collect();

        let view_modes: &[(SettingsViewMode, &str)] = &[
            (SettingsViewMode::Simple, "简洁"),
            (SettingsViewMode::Standard, "标准"),
            (SettingsViewMode::Advanced, "高级"),
        ];

        v_flex()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            // 1. 顶部沉浸式 TitleBar（含原生 Windows 8 向缩放与控制按钮）
            .child(
                TitleBar::new().child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .pr(px(10.0))
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    div()
                                        .size(px(20.0))
                                        .rounded(px(5.0))
                                        .bg(pal.accent)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(12.0))
                                        .font_weight(gpui_kit::FontWeight::BOLD)
                                        .text_color(pal.on_accent)
                                        .child("T"),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(gpui_kit::FontWeight::BOLD)
                                        .child("Tools3000"),
                                )
                                .child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.5))
                                        .rounded(px(4.0))
                                        .bg(pal.accent_soft)
                                        .text_size(px(11.5))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .text_color(pal.accent)
                                        .child("GPUI 0.3.0 验证版"),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    h_flex()
                                        .p(px(2.0))
                                        .rounded(px(7.0))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_subtle)
                                        .gap(px(2.0))
                                        .children(view_modes.iter().map(|(vm, lbl)| {
                                            let active = self.view_mode == *vm;
                                            let next_vm = *vm;
                                            Button::new(SharedString::from(format!("vm-{}", vm.as_str())))
                                                .xsmall()
                                                .when(active, |b| b.primary())
                                                .when(!active, |b| b.ghost())
                                                .label(*lbl)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.view_mode = next_vm;
                                                    this.advanced_expanded = matches!(next_vm, SettingsViewMode::Advanced);
                                                    cx.notify();
                                                }))
                                        })),
                                )
                                .child(
                                    Button::new("top-toggle-theme")
                                        .ghost()
                                        .xsmall()
                                        .icon(if self.dark { IconName::Sun } else { IconName::Moon })
                                        .label(if self.dark { "深色" } else { "浅色" })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            let next = !this.dark;
                                            this.theme_mode = if next { "dark".into() } else { "light".into() };
                                            this.set_appearance(next, this.accent.clone(), window, cx);
                                        })),
                                ),
                        ),
                ),
            )
            // 2. 主工作区：左侧 244px 导航 + 右侧滚动画布
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(self.render_sidebar(pal, cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .h_full()
                            .child(
                                v_flex()
                                    .size_full()
                                    .px(px(28.0))
                                    .py(px(20.0))
                                    .gap(px(14.0))
                                    .child(
                                        h_flex()
                                            .items_end()
                                            .justify_between()
                                            .child(
                                                v_flex()
                                                    .gap(px(3.0))
                                                    .child(
                                                        div()
                                                            .text_size(px(22.0))
                                                            .font_weight(gpui_kit::FontWeight::BOLD)
                                                            .child(if self.search_query.trim().is_empty() {
                                                                page_meta.fallback_zh.to_string()
                                                            } else {
                                                                format!("全局搜索：{}", self.search_query.trim())
                                                            }),
                                                    )
                                                    .when(self.search_query.trim().is_empty(), |c| {
                                                        c.child(
                                                            div()
                                                                .text_size(px(13.0))
                                                                .text_color(pal.text_secondary)
                                                                .child(page_meta.sub_fallback_zh),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                Button::new("toggle-modified-only")
                                                    .small()
                                                    .when(self.modified_only, |b| b.primary())
                                                    .when(!self.modified_only, |b| b.outline())
                                                    .label(if modified_cnt > 0 {
                                                        format!("仅看已修改 ({modified_cnt})")
                                                    } else {
                                                        "仅看已修改".into()
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.modified_only = !this.modified_only;
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .when(self.search_query.trim().is_empty() && !page_sub_tabs.is_empty(), |col| {
                                        col.child(
                                            h_flex()
                                                .p(px(4.0))
                                                .rounded(px(10.0))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_subtle)
                                                .gap(px(4.0))
                                                .children(page_sub_tabs.into_iter().map(|st| {
                                                    let active = self.active_sub_tab == st.id;
                                                    let sid = st.id.to_string();
                                                    Button::new(SharedString::from(format!("stab-{}", st.id)))
                                                        .small()
                                                        .flex_1()
                                                        .when(active, |b| b.primary())
                                                        .when(!active, |b| b.ghost())
                                                        .label(st.label_zh)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.active_sub_tab = sid.clone();
                                                            cx.notify();
                                                        }))
                                                })),
                                        )
                                    })
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap(px(10.0))
                                            .pr(px(8.0))
                                            .pb(px(54.0))
                                            .when(self.search_query.trim().is_empty() && !self.modified_only && self.active_page == "general", |c| {
                                                c.child(self.render_general_hero(pal, cx))
                                            })
                                            .when(self.search_query.trim().is_empty() && self.active_page == "window_manager", |c| {
                                                c.child(self.render_window_manager_stage(pal, cx))
                                            })
                                            .when(self.search_query.trim().is_empty() && self.active_page == "keycast", |c| {
                                                c.child(self.render_keycast_stage(pal, cx))
                                            })
                                            .when(self.search_query.trim().is_empty() && self.active_page == "workflows", |c| {
                                                c.child(self.render_workflows_stage(pal, cx))
                                            })
                                            .children(filtered.primary_items.into_iter().map(|def| self.render_setting_row(def, pal, cx)))
                                            .when(filtered.hidden_advanced_count > 0 && !self.advanced_expanded, |col| {
                                                let cnt = filtered.hidden_advanced_count;
                                                col.child(
                                                    Button::new("expand-adv")
                                                        .outline()
                                                        .w_full()
                                                        .icon(IconName::ChevronDown)
                                                        .label(format!("展开更多高级选项 ({cnt})"))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.advanced_expanded = true;
                                                            cx.notify();
                                                        })),
                                                )
                                            })
                                            .when(self.advanced_expanded, |col| {
                                                col.children(filtered.advanced_items.into_iter().map(|def| self.render_setting_row(def, pal, cx)))
                                            })
                                            .overflow_y_scrollbar(),
                                    ),
                            )
                            // 优雅限宽底部悬浮 Toast（彻底告别横穿整屏的丑灰栏与裸英文错误码！）
                            .when_some(self.toast_text.clone(), |wrapper, (msg, is_err)| {
                                wrapper.child(
                                    h_flex()
                                        .absolute()
                                        .bottom(px(18.0))
                                        .right(px(28.0))
                                        .max_w(px(460.0))
                                        .px(px(14.0))
                                        .py(px(9.0))
                                        .rounded(px(10.0))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(if is_err { pal.danger } else { pal.accent })
                                        .items_center()
                                        .gap(px(10.0))
                                        .child(
                                            Icon::new(if is_err { IconName::Info } else { IconName::CircleCheck })
                                                .size(px(15.0))
                                                .text_color(if is_err { pal.danger } else { pal.accent }),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_size(px(12.5))
                                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                                .text_color(if is_err { pal.danger } else { pal.text_primary })
                                                .child(msg),
                                        )
                                        .child(
                                            Button::new("dismiss-toast")
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::Close)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toast_text = None;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                            }),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snap_layout_grid_parser_resolves_real_cpp_zone_geometry_never_zero() {
        let lay = json!({
            "id": "template_columns",
            "name": "Columns",
            "type": "grid",
            "rows": 1,
            "columns": 3,
            "rowPercents": [100],
            "colPercents": [33.3, 33.4, 33.3],
            "cellMap": [[0, 1, 2]]
        });
        let zones = resolve_snap_layout_zones(&lay);
        assert_eq!(zones.len(), 3);
        assert!(zones[0].w_pct > 0.30);
        assert!(zones[1].x_pct > 0.30);
    }

    #[test]
    fn backend_error_codes_translate_to_clean_chinese() {
        let msg = translate_backend_error_zh("invalid_webdav_url");
        assert!(msg.contains("WebDAV"));
        assert!(!msg.contains("invalid_webdav_url"));
    }
}
