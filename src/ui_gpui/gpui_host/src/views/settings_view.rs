// ─────────────────────────────────────────────────────────────────────────────
// settings_view.rs — Tools3000 控制中心 (『Luminous Craft 澄澈工坊』世界级重构)
//
// 视觉与体验基准（对标 macOS Sequoia × Linear × Raycast）：
//   1. 极净顶栏：3D 渐变品牌徽章 + 在线呼吸状态灯 + 精巧视口密度分段控制器 + 主题切键；
//   2. 丝绒石板侧栏：彩色半透明 Squircle 24 页图标 + 浮起投影选中卡 + 3px 品牌指示条；
//   3. macOS Grouped Card 分组大卡片容器 + 真实 GPU 双层弥散阴影 + 极细 1px hairline 行分隔；
//   4. 旗舰精雕页：
//      - 常规设置：仿真窗口骨架微缩主题卡 + 6 色强调珠 + 双引擎热切卡 + 分组常规项 + 云备份卡；
//      - 动作流与超级面板：GPU 渐变 Hero 横幅 + 彩色 Squircle + 实体 3D 键帽 + 彩色节点流水线；
//      - 窗口管理：仿真桌面显示器窄边框 16:9 SnapZones 预览舞台 + 精确 open_layout_editor/show_zones_preview 协议；
//      - 按键回显：仿真桌面显示器 6 方位停靠沙盘 + 实体机械键帽 [Ctrl][Shift][S] 预览 HUD；
//   5. 零静默死按钮：所有联机动作完整回显真实结果，离线模式清晰提示从 Tools3000.exe 启动联机。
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
    div, hsla, linear_color_stop, linear_gradient, px, rgb, AppContext as _, Context, Entity,
    FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, call_rpc_fire_and_forget};
use tools3000_settings_model::{
    build_domain_update_rpc, count_modified_settings, default_sub_tab, find_page_by_id,
    is_modified, query_settings, resolve_domain_value, write_dotted_value, ControlKind,
    PageCategory, QueryFilter, SettingDef, SettingsI18n, SettingsViewMode, PAGES, PAGE_TABS,
};

use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::theme_bridge::{apply_gpui_theme, hex_alpha, GpuiPalette, ACCENT_PRESETS};
use crate::ui_primitives::{
    brand_logo_badge, card_shadows, elevated_card, floating_shadows, gradient_hero_card,
    icon_squircle, kbd_cap, kbd_combo, pill_shadows, pipeline_flow_chips, section_heading,
    status_pill,
};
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

fn nav_icon_tint_hex(page_id: &str, dark: bool) -> u32 {
    match page_id {
        "general" | "hotkeys" | "todo" | "window_manager" | "search" => {
            if dark { 0x60A5FA } else { 0x2563EB }
        }
        "plugins" | "workflows" | "gesture" | "keyboard_remapper" => {
            if dark { 0xA78BFA } else { 0x7C3AED }
        }
        "capture" | "spotlight" => {
            if dark { 0xFB7185 } else { 0xE11D48 }
        }
        "history" | "clipboard" | "dialog_enhancer" => {
            if dark { 0x22D3EE } else { 0x0891B2 }
        }
        "ocr" | "remote_boost" | "stats" => {
            if dark { 0x34D399 } else { 0x059669 }
        }
        "hotcorner" | "file_locksmith" | "picasa_viewer" | "keycast" => {
            if dark { 0xFBBF24 } else { 0xD97706 }
        }
        "text_expander" | "performance" => {
            if dark { 0x818CF8 } else { 0x4F46E5 }
        }
        _ => if dark { 0x94A3B8 } else { 0x64748B },
    }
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
    configured_engine: String,
    toast_text: Option<(String, bool)>, // (message, is_error)
    domains: HashMap<String, Value>,
    disabled_plugins: HashSet<String>,
    pending_domain_updates: Arc<Mutex<Vec<(String, Value)>>>,
    pending_toasts: Arc<Mutex<Vec<(String, bool)>>>,

    backup_provider: &'static str,
    selected_snap_layout_id: String,
    keycast_position: &'static str,
    wm_enabled: bool,
    wm_running: bool,
    wm_pid: i64,
    wm_ram_mb: f64,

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
            pending_toasts: Arc::new(Mutex::new(Vec::new())),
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
                        if let Some(run) = v.get("running").and_then(Value::as_bool) {
                            self.wm_running = run;
                        }
                    }
                    self.domains.insert(k, v);
                }
            }
        }
        if let Ok(mut toasts) = self.pending_toasts.lock() {
            if let Some(last) = toasts.drain(..).last() {
                self.toast_text = Some(last);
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
            for _ in 0..8 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(60))
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.drain_pending_domains();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn invoke_host_action(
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
        call_rpc("settings", rpc_method, payload, move |val| {
            let ok = val
                .get("success")
                .or_else(|| val.get("ok"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let err_raw = val
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("");
            let msg = if !ok || !err_raw.is_empty() {
                (translate_backend_error_zh(err_raw), true)
            } else {
                (success_msg, false)
            };
            if let Ok(mut g) = q.lock() {
                g.push(msg);
            }
        });
        cx.spawn(async move |this, cx| {
            for _ in 0..15 {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(50))
                    .await;
                let _ = this.update(cx, |v, cx| {
                    v.drain_pending_domains();
                    cx.notify();
                });
            }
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
            self.toast_text = Some((format!("已同步保存：{}", def.fallback_zh), false));
        } else {
            self.toast_text = Some((format!("已预览变更：{}（从主程序启动即可持久化）", def.fallback_zh), false));
        }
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
            (PageCategory::System, "系统与工作流"),
            (PageCategory::CoreTools, "效率工具矩阵"),
            (PageCategory::Insights, "洞察与关于"),
        ];

        v_flex()
            .w(px(252.0))
            .h_full()
            .bg(pal.sidebar_bg)
            .border_r_1()
            .border_color(pal.border_hairline)
            .p(px(14.0))
            .gap(px(12.0))
            // 极净无嵌套边框搜索胶囊
            .child(
                h_flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(10.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .child(Icon::new(IconName::Search).size(px(14.0)).text_color(pal.text_muted))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.search_input)
                                .appearance(false)
                                .cleanable(true)
                                .small(),
                        ),
                    ),
            )
            // 24 页彩色 Squircle 导航列表
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(14.0))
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
                                    .px(px(10.0))
                                    .pb(px(3.0))
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(*title),
                            )
                            .children(items.into_iter().map(|page| {
                                let pid = page.id.to_string();
                                let active = self.active_page == page.id && self.search_query.trim().is_empty();
                                let tint_hex = nav_icon_tint_hex(page.id, pal.dark);
                                h_flex()
                                    .id(SharedString::from(format!("nav-{}", page.id)))
                                    .relative()
                                    .h(px(36.0))
                                    .px(px(10.0))
                                    .rounded(px(10.0))
                                    .items_center()
                                    .gap(px(10.0))
                                    .cursor_pointer()
                                    .bg(if active { pal.surface_bg } else { gpui_kit::transparent_black() })
                                    .border_1()
                                    .border_color(if active {
                                        pal.border_subtle
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .when(active, |el| el.shadow(pill_shadows(pal.dark)))
                                    .hover(|s| s.bg(if active { pal.surface_bg } else { pal.surface_hover }))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.navigate(&pid, None, cx);
                                    }))
                                    .when(active, |row| {
                                        row.child(
                                            div()
                                                .absolute()
                                                .left(px(0.0))
                                                .top(px(8.0))
                                                .bottom(px(8.0))
                                                .w(px(3.0))
                                                .rounded(px(99.0))
                                                .bg(pal.accent),
                                        )
                                    })
                                    .child(icon_squircle(nav_icon(page.id), tint_hex, pal.dark, 22.0, 12.5))
                                    .child(
                                        div()
                                            .flex_1()
                                            .text_size(px(13.0))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if active { pal.text_primary } else { pal.text_secondary })
                                            .child(page.fallback_zh),
                                    )
                            }))
                    }))
                    .overflow_y_scrollbar(),
            )
            // 底部双拼快捷启动器（零调试感）
            .child(
                h_flex()
                    .pt(px(10.0))
                    .border_t_1()
                    .border_color(pal.border_hairline)
                    .gap(px(8.0))
                    .child(
                        Button::new("launch-todo-demo")
                            .outline()
                            .small()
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
                            .small()
                            .flex_1()
                            .icon(IconName::Search)
                            .label("秒搜")
                            .on_click(|_, _, _| {
                                push_host_command(HostUiCommand::ShowSearch { initial_query: None });
                            }),
                    ),
            )
    }

    fn render_general_hero(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let theme_cards: &[(&str, &str, &str, bool, bool)] = &[
            ("system", "跟随系统", "日夜自动同步", false, true),
            ("light", "雪花石浅色", "通透明净工坊", false, false),
            ("dark", "黑曜微晶深色", "低眩光专注夜空", true, false),
        ];

        v_flex()
            .gap(px(18.0))
            // 1. 旗舰外观工作台卡片（带真实双层投影 + 仿真桌面窗口骨架预览 + 6 色强调珠）
            .child(
                elevated_card(pal)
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
                                            .text_size(px(15.0))
                                            .font_weight(FontWeight::BOLD)
                                            .child("外观与材质"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .text_color(pal.text_secondary)
                                            .child("深浅双主题与 6 款高定强调色全域即时联动"),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(14.0))
                            .children(theme_cards.iter().map(|(mid, label, sub, is_dark, is_split)| {
                                let selected = self.theme_mode == *mid;
                                let mode_id = (*mid).to_string();
                                let render_mini_pane = |dark_side: bool| {
                                    let bg = if dark_side { rgb(0x0E131E) } else { rgb(0xF3F5F9) };
                                    let side_bg = if dark_side { rgb(0x141B29) } else { rgb(0xE6EAF2) };
                                    let card_bg = if dark_side { rgb(0x1B2334) } else { rgb(0xFFFFFF) };
                                    let line_col = if dark_side { rgb(0x334155) } else { rgb(0xCBD5E1) };
                                    h_flex()
                                        .flex_1()
                                        .h_full()
                                        .bg(bg)
                                        .child(
                                            v_flex()
                                                .w(px(28.0))
                                                .h_full()
                                                .bg(side_bg)
                                                .p(px(6.0))
                                                .gap(px(4.0))
                                                .child(div().w(px(14.0)).h(px(4.0)).rounded(px(2.0)).bg(pal.accent))
                                                .child(div().w(px(12.0)).h(px(3.0)).rounded(px(2.0)).bg(line_col))
                                                .child(div().w(px(10.0)).h(px(3.0)).rounded(px(2.0)).bg(line_col)),
                                        )
                                        .child(
                                            v_flex()
                                                .flex_1()
                                                .p(px(7.0))
                                                .gap(px(5.0))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .h(px(22.0))
                                                        .rounded(px(5.0))
                                                        .bg(card_bg)
                                                        .p(px(5.0))
                                                        .child(div().w(px(28.0)).h(px(5.0)).rounded(px(3.0)).bg(pal.accent)),
                                                )
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .flex_1()
                                                        .rounded(px(5.0))
                                                        .bg(card_bg),
                                                ),
                                        )
                                };

                                v_flex()
                                    .id(SharedString::from(format!("theme-card-{mid}")))
                                    .flex_1()
                                    .p(px(10.0))
                                    .rounded(px(12.0))
                                    .cursor_pointer()
                                    .bg(if selected { pal.accent_soft } else { pal.surface_elevated })
                                    .border_2()
                                    .border_color(if selected { pal.accent } else { pal.border_hairline })
                                    .gap(px(9.0))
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
                                            .h(px(68.0))
                                            .w_full()
                                            .rounded(px(8.0))
                                            .overflow_hidden()
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .child(render_mini_pane(*is_dark))
                                            .when(*is_split, |r| r.child(render_mini_pane(true))),
                                    )
                                    .child(
                                        v_flex()
                                            .items_center()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(if selected { pal.accent } else { pal.text_primary })
                                                    .child(*label),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(pal.text_muted)
                                                    .child(*sub),
                                            ),
                                    )
                            })),
                    )
                    .child(
                        h_flex()
                            .pt(px(6.0))
                            .border_t_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child("全局主题强调色"),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .flex_wrap()
                                    .children(ACCENT_PRESETS.iter().map(|spec| {
                                        let active = self.accent == spec.id;
                                        let aid_s = spec.id.to_string();
                                        h_flex()
                                            .id(SharedString::from(format!("accent-{}", spec.id)))
                                            .px(px(11.0))
                                            .py(px(5.0))
                                            .rounded(px(99.0))
                                            .gap(px(6.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                            .border_1()
                                            .border_color(if active { pal.accent } else { pal.border_hairline })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                this.set_appearance(this.dark, aid_s.clone(), window, cx);
                                                if is_ipc_connected() {
                                                    call_rpc_fire_and_forget(
                                                        "settings",
                                                        "general.updateSettings",
                                                        json!({ "accentColor": aid_s }),
                                                    );
                                                }
                                            }))
                                            .child(
                                                div()
                                                    .size(px(11.0))
                                                    .rounded(px(99.0))
                                                    .bg(rgb(spec.hex)),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                                    .text_color(if active { pal.accent } else { pal.text_primary })
                                                    .child(spec.label_zh),
                                            )
                                    })),
                            ),
                    ),
            )
            // 2. 界面渲染引擎热切卡片（GPUI 原生 vs WebView2 经典互不干扰）
            .child(
                elevated_card(pal)
                    .p(px(18.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .gap(px(16.0))
                            .child(
                                h_flex()
                                    .gap(px(12.0))
                                    .items_center()
                                    .child(icon_squircle(IconName::Settings2, pal.accent_hex, pal.dark, 38.0, 18.0))
                                    .child(
                                        v_flex()
                                            .gap(px(3.0))
                                            .child(
                                                div()
                                                    .text_size(px(14.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .child("界面渲染引擎切换（零重启互不干扰）"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .text_color(pal.text_secondary)
                                                    .child(format!(
                                                        "{} · {} · 当前宿主内存 {:.1} MB",
                                                        self.diag.gpu.primary_adapter_name,
                                                        if self.diag.warp_env_hint_applied { "WARP 软渲染" } else { "Direct3D 11 硬件加速" },
                                                        current_working_set_mb()
                                                    )),
                                            ),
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
                                            .label("GPUI 0.3 原生")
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
            // 3. 云端配置备份与加密同步大卡
            .child(
                elevated_card(pal)
                    .p(px(20.0))
                    .gap(px(14.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(icon_squircle(IconName::Globe, if pal.dark { 0x34D399 } else { 0x059669 }, pal.dark, 34.0, 17.0))
                                    .child(
                                        v_flex()
                                            .gap(px(1.0))
                                            .child(
                                                div()
                                                    .text_size(px(14.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .child("云端配置备份与加密同步"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child("端到端 AES-256-GCM 加密，多机无缝漫游全部偏好与动作流"),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .p(px(3.0))
                                    .rounded(px(9.0))
                                    .bg(pal.surface_elevated)
                                    .gap(px(2.0))
                                    .children([
                                        ("folder", "同步盘"),
                                        ("webdav", "WebDAV"),
                                        ("s3", "S3 / R2"),
                                    ].into_iter().map(|(pid, lbl)| {
                                        let active = self.backup_provider == pid;
                                        Button::new(SharedString::from(format!("bak-{pid}")))
                                            .xsmall()
                                            .when(active, |b| b.primary())
                                            .when(!active, |b| b.ghost())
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
                                    .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("服务器地址 (URL)"))
                                    .child(Input::new(&self.webdav_url_input).cleanable(true)),
                            )
                            .child(
                                h_flex()
                                    .gap(px(12.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap(px(4.0))
                                            .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("账号"))
                                            .child(Input::new(&self.webdav_user_input).cleanable(true)),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap(px(4.0))
                                            .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_secondary).child("应用密码"))
                                            .child(Input::new(&self.webdav_pass_input).cleanable(true)),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .pt(px(2.0))
                                    .child(
                                        Button::new("bak-test")
                                            .outline()
                                            .small()
                                            .label("测试连接")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let url = this.webdav_url_input.read(cx).value().trim().to_string();
                                                if url.is_empty() || (!url.starts_with("http://") && !url.starts_with("https://")) {
                                                    this.toast_text = Some((translate_backend_error_zh("invalid_webdav_url"), true));
                                                    cx.notify();
                                                    return;
                                                }
                                                this.invoke_host_action(
                                                    "backup.testConnection",
                                                    json!({ "provider": this.backup_provider, "url": url }),
                                                    "云端存储连接测试通过".into(),
                                                    cx,
                                                );
                                            })),
                                    )
                                    .child(
                                        Button::new("bak-now")
                                            .primary()
                                            .small()
                                            .label("立即备份")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "backup.runNow",
                                                    json!({ "provider": this.backup_provider }),
                                                    "已开始执行加密云端配置备份".into(),
                                                    cx,
                                                );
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
            .and_then(extract_snap_layouts_array)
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
            .gap(px(16.0))
            // 1. 引擎遥测仪表大卡
            .child(
                elevated_card(pal)
                    .p(px(18.0))
                    .gap(px(14.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(12.0))
                                    .items_center()
                                    .child(icon_squircle(IconName::LayoutDashboard, pal.accent_hex, pal.dark, 36.0, 18.0))
                                    .child(
                                        v_flex()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(14.5))
                                                    .font_weight(FontWeight::BOLD)
                                                    .child("WindowKit 独立纯 Rust 窗口引擎"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.0))
                                                    .text_color(pal.text_muted)
                                                    .child("物理进程隔离，停用时 0 MB 内存与零钩子驻留"),
                                            ),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(if self.wm_running {
                                        status_pill(pal.success, "子进程在线", pal)
                                    } else if self.wm_enabled {
                                        status_pill(pal.accent, "按需待机", pal)
                                    } else {
                                        status_pill(pal.text_muted, "已停用 (0 MB)", pal)
                                    })
                                    .child(
                                        Switch::new("wm-master-toggle")
                                            .checked(self.wm_enabled)
                                            .on_change(cx.listener(|this, checked, _, cx| {
                                                this.wm_enabled = *checked;
                                                this.invoke_host_action(
                                                    "windowManager.updateSettings",
                                                    json!({ "enabled": *checked }),
                                                    if *checked { "已启用 WindowKit 窗口引擎".into() } else { "已停用 WindowKit 窗口引擎".into() },
                                                    cx,
                                                );
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .children([
                                ("进程 PID", if self.wm_pid > 0 { self.wm_pid.to_string() } else { "按需拉起".into() }),
                                ("物理工作集", format!("{:.1} MB", self.wm_ram_mb)),
                                ("可用分屏模板", format!("{} 套", layouts.len())),
                                ("当前分区数", format!("{} 区", active_layout.as_ref().map(|l| l.zones.len()).unwrap_or(0))),
                            ].into_iter().map(|(k, v)| {
                                v_flex()
                                    .flex_1()
                                    .px(px(12.0))
                                    .py(px(10.0))
                                    .rounded(px(10.0))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(3.0))
                                    .child(div().text_size(px(11.5)).text_color(pal.text_muted).child(k))
                                    .child(div().text_size(px(15.0)).font_weight(FontWeight::BOLD).text_color(pal.text_primary).child(v))
                            })),
                    ),
            )
            // 2. 仿真显示器 16:9 彩色 SnapZones 分屏预览舞台
            .when(self.active_sub_tab == "snap_zones" || self.active_sub_tab.is_empty(), |col| {
                let stage_w = 560.0f32;
                let stage_h = 248.0f32;
                col.child(
                    elevated_card(pal)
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
                                                .text_size(px(15.0))
                                                .font_weight(FontWeight::BOLD)
                                                .child(format!(
                                                    "实时分屏拓扑：{}",
                                                    active_layout.as_ref().map(|l| l.name.as_str()).unwrap_or("三列主屏")
                                                )),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(pal.text_muted)
                                                .child("点击下方布局模板即时切换，支持启动全屏 1:1 交互式画布微调"),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .child(
                                            Button::new("preview-snap-zones")
                                                .outline()
                                                .small()
                                                .icon(IconName::Eye)
                                                .label("预览叠层")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "windowManager.execAction",
                                                        json!({ "action": canonical_wm_action("show_zones_preview") }),
                                                        "已在当前屏幕触发 SnapZones 分屏叠层预览".into(),
                                                        cx,
                                                    );
                                                })),
                                        )
                                        .child(
                                            Button::new("open-snap-editor")
                                                .primary()
                                                .small()
                                                .icon(IconName::Maximize)
                                                .label("启动 1:1 全屏编辑器")
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "windowManager.execAction",
                                                        json!({ "action": canonical_wm_action("open_layout_editor") }),
                                                        "已拉起 WindowKit 1:1 全屏桌面分屏编辑器".into(),
                                                        cx,
                                                    );
                                                })),
                                        ),
                                ),
                        )
                        // 仿真窄边框显示器 + 支架
                        .child(
                            v_flex()
                                .items_center()
                                .child(
                                    div()
                                        .p(px(8.0))
                                        .rounded(px(16.0))
                                        .bg(if pal.dark { rgb(0x06080E) } else { rgb(0x1E293B) })
                                        .border_1()
                                        .border_color(hsla(0.0, 0.0, 1.0, 0.14))
                                        .shadow(card_shadows(pal.dark))
                                        .child(
                                            div()
                                                .relative()
                                                .w(px(stage_w))
                                                .h(px(stage_h))
                                                .rounded(px(10.0))
                                                .bg(linear_gradient(
                                                    135.0,
                                                    linear_color_stop(
                                                        if pal.dark { rgb(0x101829) } else { rgb(0xE2E8F0) },
                                                        0.0,
                                                    ),
                                                    linear_color_stop(
                                                        if pal.dark { rgb(0x19233B) } else { rgb(0xEFF6FF) },
                                                        1.0,
                                                    ),
                                                ))
                                                .overflow_hidden()
                                                .when_some(active_layout.clone(), |stage, lay| {
                                                    stage.children(lay.zones.into_iter().map(|z| {
                                                        let gap = 7.0f32;
                                                        let x = z.x_pct * stage_w + gap;
                                                        let y = z.y_pct * stage_h + gap;
                                                        let w = (z.w_pct * stage_w - gap * 2.0).max(30.0);
                                                        let h = (z.h_pct * stage_h - gap * 2.0).max(30.0);
                                                        let base = zone_colors[(z.index - 1) % zone_colors.len()];
                                                        let border_col = rgb(base);
                                                        let fill_col = hex_alpha(base, if pal.dark { 0x42 } else { 0x2B });
                                                        div()
                                                            .absolute()
                                                            .left(px(x))
                                                            .top(px(y))
                                                            .w(px(w))
                                                            .h(px(h))
                                                            .rounded(px(10.0))
                                                            .bg(fill_col)
                                                            .border_2()
                                                            .border_color(border_col)
                                                            .flex()
                                                            .items_center()
                                                            .justify_center()
                                                            .child(
                                                                div()
                                                                    .px(px(12.0))
                                                                    .py(px(4.5))
                                                                    .rounded(px(99.0))
                                                                    .bg(border_col)
                                                                    .shadow(pill_shadows(true))
                                                                    .text_size(px(12.5))
                                                                    .font_weight(FontWeight::BOLD)
                                                                    .text_color(rgb(0xFFFFFF))
                                                                    .child(format!("分区 #{}", z.index)),
                                                            )
                                                    }))
                                                }),
                                        ),
                                )
                                // 显示器支架与底座
                                .child(div().w(px(58.0)).h(px(10.0)).bg(if pal.dark { rgb(0x1E293B) } else { rgb(0x475569) }))
                                .child(div().w(px(120.0)).h(px(5.0)).rounded(px(99.0)).bg(if pal.dark { rgb(0x334155) } else { rgb(0x64748B) })),
                        )
                        // 模板切换胶囊列表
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
                                        .rounded(px(10.0))
                                        .gap(px(8.0))
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(if active { pal.accent_soft } else { pal.surface_elevated })
                                        .border_1()
                                        .border_color(if active { pal.accent } else { pal.border_hairline })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.selected_snap_layout_id = lid.clone();
                                            cx.notify();
                                        }))
                                        .child(
                                            div()
                                                .text_size(px(13.0))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(if active { pal.accent } else { pal.text_primary })
                                                .child(lay.name),
                                        )
                                        .child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded(px(5.0))
                                                .bg(pal.surface_bg)
                                                .text_size(px(11.5))
                                                .text_color(pal.text_secondary)
                                                .child(format!("{} · {} 区", lay.kind, lay.zones.len())),
                                        )
                                })),
                        ),
                )
            })
            // 3. Workspaces 快照捕获卡片
            .when(self.active_sub_tab == "workspaces", |col| {
                col.child(
                    elevated_card(pal)
                        .p(px(20.0))
                        .gap(px(12.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(14.5))
                                        .font_weight(FontWeight::BOLD)
                                        .child("快速捕获当前桌面为工作区快照"),
                                )
                                .child(
                                    Button::new("open-ws-hub")
                                        .outline()
                                        .small()
                                        .label("打开工作区中枢")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "windowManager.execAction",
                                                json!({ "action": canonical_wm_action("open_workspace_hub") }),
                                                "已打开工作区快速中枢".into(),
                                                cx,
                                            );
                                        })),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(10.0))
                                .child(div().flex_1().child(Input::new(&self.workspace_name_input).cleanable(true)))
                                .child(
                                    Button::new("ws-capture-btn")
                                        .primary()
                                        .label("立即快照捕获")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let name = this.workspace_name_input.read(cx).value().trim().to_string();
                                            let final_name = if name.is_empty() { "新工作区".to_string() } else { name };
                                            this.invoke_host_action(
                                                "windowManager.captureWorkspace",
                                                json!({ "name": final_name.clone() }),
                                                format!("已捕获工作区快照「{final_name}」"),
                                                cx,
                                            );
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
                .px(px(13.0))
                .py(px(7.0))
                .rounded(px(9.0))
                .cursor_pointer()
                .bg(if active { pal.accent } else { pal.surface_bg })
                .border_1()
                .border_color(if active { pal.accent } else { pal.border_subtle })
                .when(active, |el| el.shadow(pill_shadows(pal.dark)))
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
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

        elevated_card(pal)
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
                                    .text_size(px(15.0))
                                    .font_weight(FontWeight::BOLD)
                                    .child("屏幕 6 方位停靠实时沙盘"),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_muted)
                                    .child("点击下方仿真显示器中的任意落点，实时预览键帽停靠位置"),
                            ),
                    )
                    .child(
                        Button::new("kc-preview")
                            .primary()
                            .small()
                            .label("立即演示键帽 HUD")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.invoke_host_action(
                                    "keycast.preview",
                                    json!({}),
                                    "已在屏幕触发实体按键回显 HUD 演示".into(),
                                    cx,
                                );
                            })),
                    ),
            )
            // 仿真窄边框显示器沙盘 + 真实实体 3D 机械键帽 HUD 预览
            .child(
                v_flex()
                    .items_center()
                    .child(
                        div()
                            .p(px(8.0))
                            .rounded(px(16.0))
                            .bg(if pal.dark { rgb(0x06080E) } else { rgb(0x1E293B) })
                            .border_1()
                            .border_color(hsla(0.0, 0.0, 1.0, 0.14))
                            .shadow(card_shadows(pal.dark))
                            .child(
                                v_flex()
                                    .w(px(540.0))
                                    .h(px(224.0))
                                    .p(px(18.0))
                                    .justify_between()
                                    .rounded(px(10.0))
                                    .bg(linear_gradient(
                                        140.0,
                                        linear_color_stop(
                                            if pal.dark { rgb(0x101829) } else { rgb(0xE8EEF8) },
                                            0.0,
                                        ),
                                        linear_color_stop(
                                            if pal.dark { rgb(0x1A2238) } else { rgb(0xF5F7FC) },
                                            1.0,
                                        ),
                                    ))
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
                                                    .px(px(16.0))
                                                    .py(px(9.0))
                                                    .rounded(px(12.0))
                                                    .bg(rgb(0x111827))
                                                    .border_1()
                                                    .border_color(hsla(0.0, 0.0, 1.0, 0.16))
                                                    .shadow(floating_shadows(true))
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .child(kbd_cap("Ctrl", GpuiPalette::from_tokens(true, &self.accent)))
                                                    .child(div().text_size(px(12.0)).text_color(rgb(0x64748B)).child("+"))
                                                    .child(kbd_cap("Shift", GpuiPalette::from_tokens(true, &self.accent)))
                                                    .child(div().text_size(px(12.0)).text_color(rgb(0x64748B)).child("+"))
                                                    .child(kbd_cap("S", GpuiPalette::from_tokens(true, &self.accent))),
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
                            ),
                    )
                    .child(div().w(px(56.0)).h(px(10.0)).bg(if pal.dark { rgb(0x1E293B) } else { rgb(0x475569) }))
                    .child(div().w(px(116.0)).h(px(5.0)).rounded(px(99.0)).bg(if pal.dark { rgb(0x334155) } else { rgb(0x64748B) })),
            )
    }

    fn render_workflows_stage(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        struct FlowPreset {
            id: &'static str,
            title: &'static str,
            subtitle: &'static str,
            hotkey: &'static str,
            icon: IconName,
            tint: u32,
            steps: &'static [(&'static str, u32)],
        }

        let presets: &[FlowPreset] = &[
            FlowPreset {
                id: "builtin_inplace_translate",
                title: "无弹窗原位翻译替换",
                subtitle: "选中文本即刻双语互译并经 5 重剪贴板护栏静默回填（只读应用自动降级浮窗）",
                hotkey: "Alt+Shift+X",
                icon: IconName::Globe,
                tint: if pal.dark { 0x60A5FA } else { 0x2563EB },
                steps: &[("选中文本", 0x3B82F6), ("智能双语翻译", 0x8B5CF6), ("5 护栏原位替换", 0x10B981)],
            },
            FlowPreset {
                id: "builtin_clean_text_copy",
                title: "去除 PDF 换行并净化复制",
                subtitle: "自动合并 PDF / 网页硬换行与冗余空白，输出干净段落直接写入剪贴板",
                hotkey: "超级面板",
                icon: IconName::File,
                tint: if pal.dark { 0x22D3EE } else { 0x0891B2 },
                steps: &[("选中文本", 0x3B82F6), ("合并硬换行", 0x06B6D4), ("空白归一化", 0x8B5CF6), ("写入剪贴板", 0x10B981)],
            },
            FlowPreset {
                id: "builtin_capture_ocr_copy",
                title: "框选一步识字并复制",
                subtitle: "拉起任意截屏选区后直连离线 DeepOCR 引擎高精度识别，零弹窗复制结果",
                hotkey: "Ctrl+Shift+O",
                icon: IconName::Frame,
                tint: if pal.dark { 0x34D399 } else { 0x059669 },
                steps: &[("框选截屏", 0xF43F5E), ("离线 DeepOCR", 0x10B981), ("写入剪贴板", 0x3B82F6)],
            },
            FlowPreset {
                id: "builtin_capture_ocr_translate",
                title: "框选一步原位译图",
                subtitle: "无需贴图即可对屏幕任意区域执行离线识字并 1:1 悬浮覆盖双语译文",
                hotkey: "超级面板",
                icon: IconName::Eye,
                tint: if pal.dark { 0xA78BFA } else { 0x7C3AED },
                steps: &[("框选截屏", 0xF43F5E), ("离线 OCR", 0x10B981), ("智能翻译", 0x8B5CF6), ("1:1 悬浮译文", 0xF59E0B)],
            },
            FlowPreset {
                id: "builtin_selection_to_todo",
                title: "选中内容一键转待办",
                subtitle: "自动捕获当前选中文字或文件路径，瞬间追加至 Tools3000 To Do「我的一天」",
                hotkey: "Alt+Shift+D",
                icon: IconName::CircleCheck,
                tint: if pal.dark { 0xFBBF24 } else { 0xD97706 },
                steps: &[("智能上下文", 0x3B82F6), ("清洗摘要", 0x06B6D4), ("写入 To Do 我的一天", 0xF59E0B)],
            },
        ];

        v_flex()
            .gap(px(16.0))
            // 旗舰 GPU 渐变 Hero 横幅
            .child(
                gradient_hero_card(pal).child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.0))
                        .child(
                            h_flex()
                                .gap(px(14.0))
                                .items_center()
                                .child(icon_squircle(IconName::Star, pal.accent_hex, pal.dark, 48.0, 24.0))
                                .child(
                                    v_flex()
                                        .gap(px(4.0))
                                        .child(
                                            div()
                                                .text_size(px(16.0))
                                                .font_weight(FontWeight::BOLD)
                                                .child("多模态动作流引擎 & 上下文超级面板"),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(pal.text_secondary)
                                                .child("自由串联「输入源 → 清洗/OCR/翻译 → 原位替换/贴图/入待办」，支持快捷键、手势与超级面板复用"),
                                        ),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(10.0))
                                .items_center()
                                .child(kbd_combo("Alt+Q", pal))
                                .child(
                                    Button::new("wf-open-superpanel")
                                        .primary()
                                        .small()
                                        .label("立即体验超级面板")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.invoke_host_action(
                                                "superPanel.show",
                                                json!({}),
                                                "已在光标位置唤起上下文超级面板".into(),
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                ),
            )
            // 可视化流水线动作流卡片矩阵
            .child(section_heading("内置精选动作流（5）", pal))
            .child(
                v_flex()
                    .gap(px(10.0))
                    .children(presets.iter().map(|wf| {
                        let wfid = wf.id;
                        let title = wf.title;
                        elevated_card(pal)
                            .p(px(16.0))
                            .child(
                                h_flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(16.0))
                                    .child(
                                        h_flex()
                                            .flex_1()
                                            .gap(px(14.0))
                                            .items_start()
                                            .child(icon_squircle(wf.icon.clone(), wf.tint, pal.dark, 40.0, 19.0))
                                            .child(
                                                v_flex()
                                                    .flex_1()
                                                    .gap(px(6.0))
                                                    .child(
                                                        h_flex()
                                                            .gap(px(10.0))
                                                            .items_center()
                                                            .child(
                                                                div()
                                                                    .text_size(px(14.5))
                                                                    .font_weight(FontWeight::BOLD)
                                                                    .child(wf.title),
                                                            )
                                                            .child(if wf.hotkey.contains('+') {
                                                                kbd_combo(wf.hotkey, pal)
                                                            } else {
                                                                div()
                                                                    .px(px(8.0))
                                                                    .py(px(2.0))
                                                                    .rounded(px(99.0))
                                                                    .bg(pal.accent_soft)
                                                                    .text_size(px(11.5))
                                                                    .font_weight(FontWeight::SEMIBOLD)
                                                                    .text_color(pal.accent)
                                                                    .child(wf.hotkey)
                                                            }),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(12.5))
                                                            .text_color(pal.text_secondary)
                                                            .child(wf.subtitle),
                                                    )
                                                    .child(pipeline_flow_chips(wf.steps, pal)),
                                            ),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!("run-wf-{wfid}")))
                                            .outline()
                                            .small()
                                            .label("立即运行")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.invoke_host_action(
                                                    "workflow.execute",
                                                    json!({ "id": wfid }),
                                                    format!("已执行动作流「{title}」"),
                                                    cx,
                                                );
                                            })),
                                    ),
                            )
                    })),
            )
    }

    fn render_setting_row(
        &self,
        def: &'static SettingDef,
        pal: GpuiPalette,
        is_first: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let val = resolve_domain_value(&self.domains, def);
        let modified = is_modified(&self.domains, def);

        h_flex()
            .w_full()
            .px(px(18.0))
            .py(px(14.0))
            .when(!is_first, |row| row.border_t_1().border_color(pal.border_hairline))
            .items_center()
            .justify_between()
            .gap(px(16.0))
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
                                    .text_size(px(13.8))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(def.fallback_zh),
                            )
                            .when(modified, |r| {
                                r.child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(1.5))
                                        .rounded(px(99.0))
                                        .bg(pal.accent_soft)
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::SEMIBOLD)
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
                                .min_w(px(68.0))
                                .px(px(9.0))
                                .py(px(4.0))
                                .rounded(px(7.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .text_center()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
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
                        .p(px(2.5))
                        .rounded(px(9.0))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .gap(px(2.0))
                        .children(def.choices.iter().take(4).map(|opt| {
                            let active = cur_s == opt.value;
                            let next_val = opt.value;
                            Button::new(SharedString::from(format!("ch-{}-{}", def.id, opt.value)))
                                .xsmall()
                                .when(active, |b| b.primary())
                                .when(!active, |b| b.ghost())
                                .label(opt.fallback_zh)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.commit_setting(def, json!(next_val), cx);
                                }))
                        }))
                        .into_any_element()
                }
                ControlKind::HotkeyRow => {
                    let raw = val.as_str().map(str::trim).unwrap_or("");
                    kbd_combo(raw, pal).into_any_element()
                }
                _ => {
                    let fallback = match def.kind {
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
                        .py(px(4.5))
                        .rounded(px(7.0))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(text_val)
                        .into_any_element()
                }
            })
    }
}

impl Render for SettingsAppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 双保险：确保左侧搜索框中文 IME 输入即时过滤 24 页设置项
        let live_search = self.search_input.read(cx).value().to_string();
        if live_search != self.search_query {
            self.search_query = live_search;
        }
        self.drain_pending_domains();

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let ipc_online = is_ipc_connected();
        let i18n = SettingsI18n::from_tag(&self.lang);
        let page_meta = find_page_by_id(&self.active_page).unwrap_or(&PAGES[0]);
        let page_tabs: Vec<_> = PAGE_TABS
            .iter()
            .filter(|t| t.page_id == self.active_page)
            .collect();
        let modified_count = count_modified_settings(&self.domains);

        let filter = QueryFilter {
            page_id: &self.active_page,
            sub_tab: if page_tabs.is_empty() { "" } else { &self.active_sub_tab },
            search_query: &self.search_query,
            modified_only: self.modified_only,
            view_mode: self.view_mode,
            page_advanced_expanded: self.advanced_expanded,
        };
        let query_res = query_settings(&self.domains, &i18n, &filter);

        // 按 section_fallback_zh 归组，打造 macOS Sequoia Grouped Card 高级视觉层次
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

        let view_modes: &[(SettingsViewMode, &str)] = &[
            (SettingsViewMode::Simple, "简洁"),
            (SettingsViewMode::Standard, "标准"),
            (SettingsViewMode::Advanced, "高级"),
        ];
        let page_tint = nav_icon_tint_hex(&self.active_page, pal.dark);

        v_flex()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            // 1. 极净静谧品牌顶栏（零广告/零调试块）
            .child(
                TitleBar::new().child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .pr(px(10.0))
                        .child(
                            h_flex()
                                .gap(px(10.0))
                                .items_center()
                                .child(brand_logo_badge(pal, "T", 22.0))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::BOLD)
                                        .child("Tools3000"),
                                )
                                .child(if ipc_online {
                                    status_pill(pal.success, "已连接主引擎", pal)
                                } else {
                                    status_pill(pal.warning, "独立预览模式", pal)
                                }),
                        )
                        .child(
                            h_flex()
                                .gap(px(10.0))
                                .items_center()
                                .child(
                                    h_flex()
                                        .p(px(2.5))
                                        .rounded(px(8.0))
                                        .bg(pal.surface_elevated)
                                        .border_1()
                                        .border_color(pal.border_hairline)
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
            // 2. 主工作区：左侧 252px 丝绒石板导航 + 右侧宽敞呼吸画布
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
                                    .px(px(32.0))
                                    .py(px(24.0))
                                    .gap(px(16.0))
                                    // 页头：彩色 Squircle 图标 + 24px 粗体标题 + 仅看已修改
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                h_flex()
                                                    .gap(px(14.0))
                                                    .items_center()
                                                    .child(icon_squircle(
                                                        nav_icon(&self.active_page),
                                                        page_tint,
                                                        pal.dark,
                                                        42.0,
                                                        20.0,
                                                    ))
                                                    .child(
                                                        v_flex()
                                                            .gap(px(3.0))
                                                            .child(
                                                                div()
                                                                    .text_size(px(23.0))
                                                                    .font_weight(FontWeight::BOLD)
                                                                    .child(if self.search_query.trim().is_empty() {
                                                                        page_meta.fallback_zh.to_string()
                                                                    } else {
                                                                        format!("全局搜索：{}", self.search_query.trim())
                                                                    }),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(13.0))
                                                                    .text_color(pal.text_secondary)
                                                                    .child(page_meta.sub_fallback_zh),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                Button::new("toggle-modified-only")
                                                    .small()
                                                    .when(self.modified_only, |b| b.primary())
                                                    .when(!self.modified_only, |b| b.outline())
                                                    .label(if modified_count > 0 {
                                                        format!("仅看已修改 ({modified_count})")
                                                    } else {
                                                        "仅看已修改".into()
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.modified_only = !this.modified_only;
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    // 子分页胶囊分段条（如 WindowKit 4 个 Tab）
                                    .when(self.search_query.trim().is_empty() && !page_tabs.is_empty(), |col| {
                                        col.child(
                                            h_flex()
                                                .p(px(4.0))
                                                .rounded(px(12.0))
                                                .bg(pal.surface_bg)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .shadow(pill_shadows(pal.dark))
                                                .gap(px(4.0))
                                                .children(page_tabs.iter().map(|tab| {
                                                    let active = self.active_sub_tab == tab.id;
                                                    let next_t = tab.id.to_string();
                                                    Button::new(SharedString::from(format!("subtab-{}", tab.id)))
                                                        .small()
                                                        .flex_1()
                                                        .when(active, |b| b.primary())
                                                        .when(!active, |b| b.ghost())
                                                        .label(tab.label_zh)
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            this.active_sub_tab = next_t.clone();
                                                            cx.notify();
                                                        }))
                                                })),
                                        )
                                    })
                                    // 主滚动内容画布
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .gap(px(18.0))
                                            .pb(px(56.0))
                                            .when(self.search_query.trim().is_empty() && self.active_page == "general", |c| {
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
                                            // macOS Sequoia Grouped Card 分组大卡片渲染全部声明式设置
                                            .children(grouped_sections.into_iter().map(|(sec_name, defs)| {
                                                v_flex()
                                                    .gap(px(8.0))
                                                    .child(section_heading(sec_name, pal))
                                                    .child(
                                                        elevated_card(pal)
                                                            .overflow_hidden()
                                                            .children(defs.into_iter().enumerate().map(|(i, def)| {
                                                                self.render_setting_row(def, pal, i == 0, cx)
                                                            })),
                                                    )
                                            }))
                                            .when(query_res.hidden_advanced_count > 0 && !self.advanced_expanded, |c| {
                                                c.child(
                                                    Button::new("expand-advanced")
                                                        .outline()
                                                        .w_full()
                                                        .label(format!("展开高级选项 ({} 项)", query_res.hidden_advanced_count))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.advanced_expanded = true;
                                                            cx.notify();
                                                        })),
                                                )
                                            })
                                            .overflow_y_scrollbar(),
                                    ),
                            )
                            // 右下角空气感悬浮 Toast（限宽 420px + 真实浮层阴影）
                            .when_some(self.toast_text.clone(), |overlay, (msg, is_err)| {
                                overlay.child(
                                    h_flex()
                                        .absolute()
                                        .right(px(24.0))
                                        .bottom(px(20.0))
                                        .max_w(px(420.0))
                                        .px(px(14.0))
                                        .py(px(10.0))
                                        .rounded(px(12.0))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(if is_err { pal.danger } else { pal.accent_border })
                                        .shadow(floating_shadows(pal.dark))
                                        .gap(px(10.0))
                                        .items_center()
                                        .child(
                                            Icon::new(if is_err { IconName::Info } else { IconName::CircleCheck })
                                                .size(px(16.0))
                                                .text_color(if is_err { pal.danger } else { pal.accent }),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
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
    fn backend_error_codes_translate_to_clean_chinese() {
        let msg = translate_backend_error_zh("invalid_webdav_url");
        assert!(msg.contains("WebDAV"));
        assert!(!msg.contains("invalid_webdav_url"));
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
}
