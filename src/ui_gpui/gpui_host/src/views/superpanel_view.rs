// ─────────────────────────────────────────────────────────────────────────────
// superpanel_view.rs — Tools3000 原生 GPUI 上下文超级面板 (SuperPanelView)
//
// 视觉与体验基准：
//   - 克制静谧浮层卡（380px 黄金指令流宽度 + 140ms GPU 柔和入场动效）；
//   - 顶部上下文摘要胶囊（来源应用、选区文本预览或选中文件计数）；
//   - 实时模糊过滤 Input + 舒适 36px+ 动作流列表热区（支持 Up/Down/Enter/Esc 全键盘驾驭）；
//   - 优先渲染宿主推送的上下文动作，缺省时无缝回退 workflow.getAll；失焦或外点自动收起。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, emit_event};

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::theme_bridge::{apply_gpui_theme, GpuiPalette};
use crate::ui_primitives::{
    animated_popup_enter, floating_shadows, header_icon_badge, kbd_cap, BTN_H_COMFORT,
};
use crate::window_shell::{
    hide_own_window_by_title, is_own_window_visible, should_auto_dismiss_popup,
};

pub const SUPERPANEL_WINDOW_TITLE: &str = "Tools3000 超级面板";
const WATCHDOG_INTERVAL_MS: u64 = 80;
const AUTO_DISMISS_GRACE_MS: u64 = 280;

#[derive(Debug, Clone)]
pub struct SuperPanelActionItem {
    pub id: String,
    pub label: String,
    pub subtitle: String,
    pub icon: &'static str,
    pub category: String,
}

#[derive(Debug, Clone)]
struct SuperPanelContextSummary {
    badge: String,
    preview: String,
    source_app: String,
    kind: String,
    selected_file_count: usize,
}

impl Default for SuperPanelContextSummary {
    fn default() -> Self {
        Self {
            badge: "快捷动作".into(),
            preview: String::new(),
            source_app: String::new(),
            kind: "general".into(),
            selected_file_count: 0,
        }
    }
}

/// 将后端下发的任意图标标识安全映射到 assets_icons.rs 真实内嵌的官方 Lucide 图标名
fn resolve_action_lucide_icon(raw_icon: &str, action_id: &str, category: &str) -> &'static str {
    let icon = raw_icon.trim().to_ascii_lowercase();
    match icon.as_str() {
        "sparkles" | "wand" | "magic" => return "sparkles",
        "zap" | "bolt" | "workflow" => return "zap",
        "globe" | "web" | "url" | "link" | "translate" | "languages" => return "globe",
        "search" => return "search",
        "code" | "braces" | "json" => return "code",
        "copy" | "clipboard" => return "copy",
        "clipboard-list" => return "clipboard-list",
        "pin" => return "pin",
        "camera" | "screenshot" | "crop" => return "camera",
        "scan-text" | "ocr" => return "scan-text",
        "eye" | "quicklook" => return "eye",
        "lock-open" | "unlock" => return "lock-open",
        "image" | "photo" => return "image",
        "square-check" | "todo" | "check" => return "square-check",
        "file-text" | "text" | "document" => return "file-text",
        "folder" | "folder-open" => return "folder-open",
        "layout-grid" | "window" => return "layout-grid",
        "terminal" => return "terminal",
        "scissors" => return "scissors",
        _ => {}
    }

    let id_lower = action_id.to_ascii_lowercase();
    if id_lower.contains("translate") || id_lower.contains("url") || id_lower.contains("web") {
        "globe"
    } else if id_lower.contains("todo") {
        "square-check"
    } else if id_lower.contains("pin") {
        "pin"
    } else if id_lower.contains("ocr") || id_lower.contains("scan") {
        "scan-text"
    } else if id_lower.contains("screenshot") || id_lower.contains("capture") {
        "camera"
    } else if id_lower.contains("search") {
        "search"
    } else if id_lower.contains("copy") || id_lower.contains("clipboard") {
        "copy"
    } else if id_lower.contains("quicklook") {
        "eye"
    } else if id_lower.contains("locksmith") {
        "lock-open"
    } else if id_lower.contains("picasa") || id_lower.contains("image") {
        "image"
    } else if id_lower.contains("window") {
        "layout-grid"
    } else if id_lower.contains("code") || id_lower.contains("base64") || id_lower.contains("json") {
        "code"
    } else if category.eq_ignore_ascii_case("text") {
        "file-text"
    } else {
        "zap"
    }
}

fn context_kind_icon(kind: &str) -> &'static str {
    match kind {
        "selected_text" => "file-text",
        "url_text" => "globe",
        "code_text" => "code",
        "selected_files" => "folder-open",
        "clipboard_image" => "image",
        _ => "sparkles",
    }
}

fn parse_action_item(v: &Value) -> Option<SuperPanelActionItem> {
    let id = v.get("id").and_then(Value::as_str)?.trim().to_string();
    if id.is_empty() {
        return None;
    }
    let label = v
        .get("label")
        .or_else(|| v.get("name"))
        .or_else(|| v.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id)
        .to_string();
    let subtitle = v
        .get("subtitle")
        .or_else(|| v.get("description"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let category = v
        .get("category")
        .and_then(Value::as_str)
        .unwrap_or("动作流")
        .to_string();
    let raw_icon = v.get("icon").and_then(Value::as_str).unwrap_or("");
    let icon = resolve_action_lucide_icon(raw_icon, &id, &category);
    Some(SuperPanelActionItem {
        id,
        label,
        subtitle,
        icon,
        category,
    })
}

fn parse_actions_from_value(val: &Value) -> Vec<SuperPanelActionItem> {
    let arr_opt = val
        .get("actions")
        .or_else(|| val.get("items"))
        .or_else(|| val.get("workflows"))
        .and_then(Value::as_array)
        .or_else(|| val.as_array());

    arr_opt
        .map(|arr| arr.iter().filter_map(parse_action_item).collect())
        .unwrap_or_default()
}

fn parse_context_summary(payload: &Value) -> SuperPanelContextSummary {
    let kind = payload
        .get("contextKind")
        .and_then(Value::as_str)
        .unwrap_or("general")
        .to_string();
    let source_app = payload
        .get("foregroundProcess")
        .or_else(|| payload.get("sourceApp"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let selected_file_count = payload
        .get("selectedFiles")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .or_else(|| {
            payload
                .get("selectedFileCount")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
        })
        .unwrap_or(0);
    let badge = payload
        .get("contextBadge")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .unwrap_or_else(|| {
            if selected_file_count > 0 {
                format!("已选 {selected_file_count} 个文件")
            } else {
                match kind.as_str() {
                    "selected_text" => "已选中文本".into(),
                    "url_text" => "已识别网址".into(),
                    "code_text" => "代码片段".into(),
                    "selected_files" => "选中文件".into(),
                    "clipboard_image" => "剪贴板图片".into(),
                    _ => "上下文快捷动作".into(),
                }
            }
        });
    let preview = payload
        .get("contextPreview")
        .or_else(|| payload.get("selectedText"))
        .and_then(Value::as_str)
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();

    SuperPanelContextSummary {
        badge,
        preview,
        source_app,
        kind,
        selected_file_count,
    }
}

fn default_fallback_actions() -> Vec<SuperPanelActionItem> {
    vec![
        SuperPanelActionItem {
            id: "preset.clean_pdf_newlines".into(),
            label: "清理 PDF 硬折行并复制".into(),
            subtitle: "合并段落断行、规范空白并写入剪贴板".into(),
            icon: "file-text",
            category: "文本处理".into(),
        },
        SuperPanelActionItem {
            id: "preset.quick_translate".into(),
            label: "划词即时翻译".into(),
            subtitle: "弹出悬浮翻译卡片并自动识别语种".into(),
            icon: "globe",
            category: "效率翻译".into(),
        },
        SuperPanelActionItem {
            id: "preset.send_to_todo".into(),
            label: "一键收入待办清单".into(),
            subtitle: "将当前选区或文件创建为今日待办事项".into(),
            icon: "square-check",
            category: "任务协同".into(),
        },
        SuperPanelActionItem {
            id: "builtin.screenshot".into(),
            label: "区域截图与标注".into(),
            subtitle: "立即唤起选区截图、贴图与 OCR".into(),
            icon: "camera",
            category: "系统工具".into(),
        },
        SuperPanelActionItem {
            id: "builtin.toggle_search".into(),
            label: "唤起全局秒搜".into(),
            subtitle: "全盘文件名、全文与离线计算器".into(),
            icon: "search",
            category: "系统工具".into(),
        },
    ]
}

pub fn filter_superpanel_actions<'a>(
    actions: &'a [SuperPanelActionItem],
    query: &str,
) -> Vec<&'a SuperPanelActionItem> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return actions.iter().collect();
    }
    let tokens: Vec<&str> = q.split_whitespace().filter(|s| !s.is_empty()).collect();
    actions
        .iter()
        .filter(|a| {
            let hay = format!(
                "{} {} {} {}",
                a.label.to_lowercase(),
                a.subtitle.to_lowercase(),
                a.category.to_lowercase(),
                a.id.to_lowercase()
            );
            tokens.iter().all(|tok| hay.contains(tok))
        })
        .collect()
}

pub struct SuperPanelView {
    dark: bool,
    accent: String,
    context: SuperPanelContextSummary,
    actions: Vec<SuperPanelActionItem>,
    filter_query: String,
    selected_idx: usize,
    shown_at: Instant,
    show_gen: u64,
    watchdog_gen: u64,
    loading_fallback: bool,

    pending_workflows: Arc<Mutex<Option<Vec<SuperPanelActionItem>>>>,
    filter_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl SuperPanelView {
    pub fn new(
        initial_payload: Value,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let filter_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("输入关键词筛选动作流，回车立即执行...")
        });

        let mut subs = Vec::new();
        let win_handle = window.window_handle();
        let weak_self = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != win_handle {
                return;
            }
            let key = ev.keystroke.key.as_str();
            let mods = ev.keystroke.modifiers;
            if key.eq_ignore_ascii_case("escape") && !mods.control && !mods.alt && !mods.platform {
                Self::dismiss_window();
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("down") && !mods.control && !mods.alt {
                if let Some(ent) = weak_self.upgrade() {
                    ent.update(cx, |view, cx| view.move_selection(1, cx));
                }
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("up") && !mods.control && !mods.alt {
                if let Some(ent) = weak_self.upgrade() {
                    ent.update(cx, |view, cx| view.move_selection(-1, cx));
                }
                cx.stop_propagation();
            } else if key.eq_ignore_ascii_case("enter") && !mods.control && !mods.alt {
                if let Some(ent) = weak_self.upgrade() {
                    ent.update(cx, |view, cx| view.execute_selected(cx));
                }
                cx.stop_propagation();
            }
        }));

        subs.push(cx.subscribe_in(
            &filter_input,
            window,
            |this, state, ev: &InputEvent, _, cx| match ev {
                InputEvent::Change => {
                    let next = state.read(cx).value().to_string();
                    if next != this.filter_query {
                        this.filter_query = next;
                        this.selected_idx = 0;
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => {
                    this.execute_selected(cx);
                }
                _ => {}
            },
        ));

        let mut view = Self {
            dark,
            accent,
            context: SuperPanelContextSummary::default(),
            actions: Vec::new(),
            filter_query: String::new(),
            selected_idx: 0,
            shown_at: Instant::now(),
            show_gen: 0,
            watchdog_gen: 0,
            loading_fallback: false,
            pending_workflows: Arc::new(Mutex::new(None)),
            filter_input,
            _subscriptions: subs,
        };
        view.update_payload(initial_payload, window, cx);
        view
    }

    pub fn update_payload(
        &mut self,
        payload: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.shown_at = Instant::now();
        self.show_gen = self.show_gen.wrapping_add(1);
        self.selected_idx = 0;
        self.filter_query.clear();
        self.filter_input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.focus(window, cx);
        });

        self.context = parse_context_summary(&payload);
        let parsed = parse_actions_from_value(&payload);
        if !parsed.is_empty() {
            self.actions = parsed;
            self.loading_fallback = false;
        } else if is_ipc_connected() {
            self.loading_fallback = true;
            let slot = self.pending_workflows.clone();
            call_rpc("superpanel", "workflow.getAll", json!({}), move |val| {
                let mut list = parse_actions_from_value(&val);
                if list.is_empty() {
                    list = default_fallback_actions();
                }
                if let Ok(mut g) = slot.lock() {
                    *g = Some(list);
                }
            });
            cx.spawn(async move |this, cx| {
                for _ in 0..40 {
                    cx.background_executor()
                        .timer(Duration::from_millis(40))
                        .await;
                    let mut done = false;
                    let ok = this
                        .update(cx, |view, cx| {
                            if view.drain_pending_workflows() {
                                done = true;
                                cx.notify();
                            }
                        })
                        .is_ok();
                    if !ok || done {
                        break;
                    }
                }
            })
            .detach();
        } else {
            self.actions = default_fallback_actions();
            self.loading_fallback = false;
        }

        self.start_auto_dismiss_watchdog(cx);
        cx.notify();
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

    fn dismiss_window() {
        if is_ipc_connected() {
            emit_event("superpanel", "hidden", json!({}));
        }
        hide_own_window_by_title(SUPERPANEL_WINDOW_TITLE);
    }

    fn start_auto_dismiss_watchdog(&mut self, cx: &mut Context<Self>) {
        self.watchdog_gen = self.watchdog_gen.wrapping_add(1);
        let my_gen = self.watchdog_gen;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(WATCHDOG_INTERVAL_MS))
                .await;
            let mut should_continue = false;
            let ok = this
                .update(cx, |view, cx| {
                    if view.watchdog_gen != my_gen {
                        return;
                    }
                    if view.drain_pending_workflows() {
                        cx.notify();
                    }
                    if !is_own_window_visible(SUPERPANEL_WINDOW_TITLE) {
                        return;
                    }
                    if view.shown_at.elapsed() >= Duration::from_millis(AUTO_DISMISS_GRACE_MS)
                        && should_auto_dismiss_popup(SUPERPANEL_WINDOW_TITLE, 0)
                    {
                        Self::dismiss_window();
                        return;
                    }
                    should_continue = true;
                })
                .is_ok();
            if !ok || !should_continue {
                break;
            }
        })
        .detach();
    }

    fn drain_pending_workflows(&mut self) -> bool {
        if let Ok(mut slot) = self.pending_workflows.lock() {
            if let Some(list) = slot.take() {
                self.actions = list;
                self.loading_fallback = false;
                if self.selected_idx >= self.actions.len() {
                    self.selected_idx = 0;
                }
                return true;
            }
        }
        false
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let len = filter_superpanel_actions(&self.actions, &self.filter_query).len();
        if len == 0 {
            self.selected_idx = 0;
            return;
        }
        let next = (self.selected_idx as isize + delta).rem_euclid(len as isize) as usize;
        self.selected_idx = next;
        cx.notify();
    }

    fn execute_action_by_id(&mut self, id: String, cx: &mut Context<Self>) {
        Self::dismiss_window();
        if is_ipc_connected() {
            if id.starts_with("builtin.") {
                emit_event("superpanel", "actionInvoked", json!({ "actionId": id }));
            } else {
                call_rpc("superpanel", "workflow.execute", json!({ "id": id }), |_| {});
            }
        }
        cx.notify();
    }

    fn execute_selected(&mut self, cx: &mut Context<Self>) {
        let filtered = filter_superpanel_actions(&self.actions, &self.filter_query);
        if let Some(item) = filtered.get(self.selected_idx) {
            let id = item.id.clone();
            self.execute_action_by_id(id, cx);
        }
    }
}

impl Render for SuperPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let live_filter = self.filter_input.read(cx).value().to_string();
        if live_filter != self.filter_query {
            self.filter_query = live_filter;
            self.selected_idx = 0;
        }
        let _ = self.drain_pending_workflows();

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let filtered: Vec<SuperPanelActionItem> =
            filter_superpanel_actions(&self.actions, &self.filter_query)
                .into_iter()
                .cloned()
                .collect();
        if !filtered.is_empty() && self.selected_idx >= filtered.len() {
            self.selected_idx = filtered.len() - 1;
        }

        let has_preview = !self.context.preview.is_empty();
        let has_source = !self.context.source_app.is_empty();
        let ctx_icon = context_kind_icon(&self.context.kind);

        let panel = v_flex()
            .id("superpanel-shell")
            .size_full()
            .rounded(px(14.0))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(if pal.dark {
                pal.border_subtle
            } else {
                pal.border_strong
            })
            .shadow(floating_shadows(pal.dark))
            .text_color(pal.text_primary)
            .overflow_hidden()
            // 1. 顶部上下文摘要头部
            .child(
                v_flex()
                    .w_full()
                    .px(px(12.0))
                    .pt(px(12.0))
                    .pb(px(10.0))
                    .gap(px(8.0))
                    .bg(pal.titlebar_bg)
                    .border_b_1()
                    .border_color(pal.border_hairline)
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .overflow_hidden()
                                    .child(header_icon_badge(ctx_icon, pal, 28.0, 14.5))
                                    .child(
                                        h_flex()
                                            .gap(px(6.0))
                                            .items_center()
                                            .overflow_hidden()
                                            .child(
                                                div()
                                                    .px(px(8.0))
                                                    .py(px(2.5))
                                                    .rounded(px(99.0))
                                                    .bg(pal.accent_soft)
                                                    .border_1()
                                                    .border_color(pal.accent_border)
                                                    .text_size(px(12.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.accent)
                                                    .child(self.context.badge.clone()),
                                            )
                                            .when(has_source, |row| {
                                                row.child(
                                                    div()
                                                        .px(px(7.0))
                                                        .py(px(2.5))
                                                        .rounded(px(6.0))
                                                        .bg(pal.surface_elevated)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .text_size(px(11.5))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_secondary)
                                                        .truncate()
                                                        .child(self.context.source_app.clone()),
                                                )
                                            }),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(format!("{} 项", filtered.len())),
                            ),
                    )
                    .when(has_preview || self.context.selected_file_count > 0, |hdr| {
                        let preview_line = if has_preview {
                            self.context.preview.clone()
                        } else {
                            format!("已选中 {} 个文件对象", self.context.selected_file_count)
                        };
                        hdr.child(
                            div()
                                .w_full()
                                .px(px(9.0))
                                .py(px(5.0))
                                .rounded(px(8.0))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .text_size(px(12.0))
                                .text_color(pal.text_secondary)
                                .truncate()
                                .child(preview_line),
                        )
                    })
                    // 实时过滤输入框
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(8.0))
                            .px(px(10.0))
                            .py(px(3.0))
                            .rounded(px(10.0))
                            .bg(pal.input_bg)
                            .border_1()
                            .border_color(pal.accent_border)
                            .child(lucide_svg("search", 15.0).text_color(pal.accent))
                            .child(
                                div().flex_1().child(
                                    Input::new(&self.filter_input)
                                        .appearance(false)
                                        .cleanable(true),
                                ),
                            ),
                    ),
            )
            // 2. 动作流列表区
            .child(
                v_flex()
                    .flex_1()
                    .w_full()
                    .p(px(8.0))
                    .gap(px(4.0))
                    .when(filtered.is_empty(), |col| {
                        let empty_msg = if self.loading_fallback {
                            "正在加载可用动作流..."
                        } else {
                            "未找到匹配的动作流，试试精简关键词"
                        };
                        col.child(
                            v_flex()
                                .flex_1()
                                .py(px(28.0))
                                .items_center()
                                .justify_center()
                                .gap(px(8.0))
                                .child(lucide_svg("zap", 22.0).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .text_color(pal.text_secondary)
                                        .child(empty_msg),
                                ),
                        )
                    })
                    .children(filtered.into_iter().enumerate().map(|(idx, item)| {
                        let selected = idx == self.selected_idx;
                        let action_id = item.id.clone();
                        let has_sub = !item.subtitle.is_empty();
                        h_flex()
                            .id(SharedString::from(format!("sp-act-{idx}")))
                            .relative()
                            .w_full()
                            .min_h(px(if has_sub { 46.0 } else { BTN_H_COMFORT }))
                            .px(px(10.0))
                            .py(px(6.0))
                            .rounded(px(10.0))
                            .gap(px(10.0))
                            .items_center()
                            .cursor_pointer()
                            .bg(if selected {
                                pal.accent_soft
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .border_1()
                            .border_color(if selected {
                                pal.accent_border
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| {
                                s.bg(if selected {
                                    pal.accent_soft
                                } else {
                                    pal.surface_hover
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.selected_idx = idx;
                                this.execute_action_by_id(action_id.clone(), cx);
                            }))
                            .when(selected, |row| {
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
                            .child(
                                div()
                                    .size(px(30.0))
                                    .rounded(px(8.0))
                                    .bg(if selected {
                                        pal.surface_bg
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        pal.accent_border
                                    } else {
                                        pal.border_hairline
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg(item.icon, 15.0).text_color(if selected {
                                        pal.accent
                                    } else {
                                        pal.text_secondary
                                    })),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .overflow_hidden()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(if selected {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(item.label),
                                    )
                                    .when(has_sub, |c| {
                                        c.child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(pal.text_muted)
                                                .truncate()
                                                .child(item.subtitle),
                                        )
                                    }),
                            )
                            .when(selected, |row| row.child(kbd_cap("Enter", pal)))
                    }))
                    .overflow_y_scrollbar(),
            )
            // 3. 底部极简键盘指引
            .child(
                h_flex()
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
                    .bg(pal.titlebar_bg)
                    .border_t_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(
                                h_flex()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(kbd_cap("↑↓", pal))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(pal.text_muted)
                                            .child("选择"),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(kbd_cap("Enter", pal))
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(pal.text_muted)
                                            .child("执行"),
                                    ),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap(px(4.0))
                            .items_center()
                            .child(kbd_cap("Esc", pal))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(pal.text_muted)
                                    .child("关闭"),
                            ),
                    ),
            );

        animated_popup_enter(
            SharedString::from(format!("superpanel-enter-{}", self.show_gen)),
            panel,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_superpanel_payload_and_fuzzy_filter() {
        let payload = json!({
            "contextKind": "selected_text",
            "contextBadge": "已选中文本",
            "contextPreview": "hello world",
            "foregroundProcess": "Code.exe",
            "actions": [
                { "id": "preset.quick_translate", "label": "划词翻译", "subtitle": "中英互译", "icon": "globe" },
                { "id": "builtin.copy_file_paths", "label": "复制路径", "subtitle": "写入剪贴板", "icon": "copy" }
            ]
        });
        let ctx = parse_context_summary(&payload);
        assert_eq!(ctx.badge, "已选中文本");
        assert_eq!(ctx.source_app, "Code.exe");

        let items = parse_actions_from_value(&payload);
        assert_eq!(items.len(), 2);
        assert_eq!(filter_superpanel_actions(&items, "翻译").len(), 1);
        assert_eq!(filter_superpanel_actions(&items, "copy").len(), 1);
        assert_eq!(filter_superpanel_actions(&items, "").len(), 2);
    }
}
