// ─────────────────────────────────────────────────────────────────────────────
// superpanel_view.rs — Tools3000 原生 GPUI 上下文超级面板 (SuperPanelView)
//
// 视觉与体验基准（Quiet Precision 静谧精密浮层）：
//   - 纯中性浮窗壳（R_OVERLAY 12px + overlay_bg + 1px border_subtle + floating_shadows）；
//   - 顶部紧凑 surface_elevated 上下文预览条 + 无蓝框精密模糊过滤输入框；
//   - 34px 精密扁平动作流列表（14px 单色 Lucide 图标 + 选中态 wash_strong + 2.5px 强调竖条 + 精巧键帽）；
//   - 优先渲染宿主推送的上下文动作，缺省时无缝回退 workflow.getAll；失焦或外点自动收起。
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::{call_rpc, emit_event};
use tools3000_win32_shell::probe_backdrop_capabilities;

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{current_surface_material, GpuiPalette, SurfaceMaterial};
use crate::ui_primitives::{
    animated_popup_enter, clear_search_capsule, desktop_status_bar, flat_divider, floating_shadows,
    kbd_cap, truncated_text_with_tooltip, R_CONTROL, R_OVERLAY,
};
use crate::window_shell::{
    hide_own_window_by_title, is_own_window_visible, should_auto_dismiss_popup,
    sync_own_popup_backdrop_by_title,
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
            badge: i18n::tr_zh_str("快捷动作"),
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
    let raw_label = v
        .get("label")
        .or_else(|| v.get("name"))
        .or_else(|| v.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&id);
    let label = i18n::tr_zh_str(raw_label);
    let raw_subtitle = v
        .get("subtitle")
        .or_else(|| v.get("description"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let subtitle = if raw_subtitle.is_empty() {
        String::new()
    } else {
        i18n::tr_zh_str(raw_subtitle)
    };
    let category = v
        .get("category")
        .and_then(Value::as_str)
        .map(i18n::tr_zh_str)
        .unwrap_or_else(|| i18n::tr_zh_str("动作流"));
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
    let badge = if kind == "selected_files" && selected_file_count > 0 {
        i18n::tr_zh_fmt_str(
            "已选 {{count}} 个文件",
            &[("count", &selected_file_count.to_string())],
        )
    } else {
        payload
            .get("contextBadge")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(i18n::tr_zh_str)
            .unwrap_or_else(|| {
                if selected_file_count > 0 {
                    i18n::tr_zh_fmt_str(
                        "已选 {{count}} 个文件",
                        &[("count", &selected_file_count.to_string())],
                    )
                } else {
                    match kind.as_str() {
                        "selected_text" => i18n::tr_zh_str("已选中文本"),
                        "url_text" => i18n::tr_zh_str("已识别网址"),
                        "code_text" => i18n::tr_zh_str("代码片段"),
                        "selected_files" => i18n::tr_zh_str("选中文件"),
                        "clipboard_image" => i18n::tr_zh_str("剪贴板图片"),
                        _ => i18n::tr_zh_str("上下文快捷动作"),
                    }
                }
            })
    };
    let raw_preview = payload
        .get("contextPreview")
        .or_else(|| payload.get("selectedText"))
        .and_then(Value::as_str)
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let preview = if raw_preview == "可直接悬浮贴图或提取文字" {
        i18n::tr_zh_str("可直接悬浮贴图或提取文字")
    } else {
        raw_preview
    };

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
            label: i18n::tr_zh_str("清理 PDF 硬折行并复制"),
            subtitle: i18n::tr_zh_str("合并段落断行、规范空白并写入剪贴板"),
            icon: "file-text",
            category: i18n::tr_zh_str("文本处理"),
        },
        SuperPanelActionItem {
            id: "preset.quick_translate".into(),
            label: i18n::tr_zh_str("划词即时翻译"),
            subtitle: i18n::tr_zh_str("弹出悬浮翻译卡片并自动识别语种"),
            icon: "globe",
            category: i18n::tr_zh_str("效率翻译"),
        },
        SuperPanelActionItem {
            id: "preset.send_to_todo".into(),
            label: i18n::tr_zh_str("一键收入待办清单"),
            subtitle: i18n::tr_zh_str("将当前选区或文件创建为今日待办事项"),
            icon: "square-check",
            category: i18n::tr_zh_str("任务协同"),
        },
        SuperPanelActionItem {
            id: "builtin.screenshot".into(),
            label: i18n::tr_zh_str("区域截图与标注"),
            subtitle: i18n::tr_zh_str("立即唤起选区截图、贴图与 OCR"),
            icon: "camera",
            category: i18n::tr_zh_str("系统工具"),
        },
        SuperPanelActionItem {
            id: "builtin.toggle_search".into(),
            label: i18n::tr_zh_str("唤起全局秒搜"),
            subtitle: i18n::tr_zh_str("全盘文件名、全文与离线计算器"),
            icon: "search",
            category: i18n::tr_zh_str("系统工具"),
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
    surface_material: SurfaceMaterial,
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
    last_locale_code: String,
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
            InputState::new(window, cx)
                .placeholder(i18n::tr_zh("输入关键词筛选动作流，回车立即执行..."))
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
            surface_material: current_surface_material(),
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
            last_locale_code: i18n::locale_code(),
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

    pub fn sync_appearance_from_host(
        &mut self,
        dark: bool,
        accent: String,
        material: SurfaceMaterial,
        cx: &mut Context<Self>,
    ) {
        if self.dark == dark && self.accent == accent && self.surface_material == material {
            return;
        }
        self.dark = dark;
        self.accent = accent;
        self.surface_material = material;
        let _ = sync_own_popup_backdrop_by_title(SUPERPANEL_WINDOW_TITLE, dark, material);
        cx.notify();
    }

    fn dismiss_window() {
        if is_ipc_connected() {
            emit_event("superpanel", "hidden", json!({}));
        }
        hide_own_window_by_title(SUPERPANEL_WINDOW_TITLE);
    }

    fn start_auto_dismiss_watchdog(&mut self, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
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
            // 统一路由至 NativeSuperPanelHost 的 actionInvoked 事件：
            // 无论是 builtin.*、preset.* 还是 workflow.*，全部复用呼出超级面板瞬间已捕获的
            // m_lastContext（保留原始选中文本、选中文件与前景应用 HWND），绝不二次空采丢上下文！
            emit_event("superpanel", "actionInvoked", json!({ "actionId": id }));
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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        let cur_locale = i18n::locale_code();
        if self.last_locale_code != cur_locale {
            self.last_locale_code = cur_locale;
            self.filter_input.update(cx, |st, cx| {
                st.set_placeholder(
                    i18n::tr_zh("输入关键词筛选动作流，回车立即执行..."),
                    window,
                    cx,
                );
            });
        }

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
        let rtl = is_rtl();

        let win11_hw_chrome = probe_backdrop_capabilities().supports_win11_backdrop;
        let panel = v_flex()
            .id("superpanel-shell")
            .size_full()
            .rounded(crate::typography::spx(if win11_hw_chrome { 8.0 } else { R_OVERLAY }))
            .bg(pal.floating_glass_bg)
            .when(!win11_hw_chrome, |el| {
                el.border_1()
                    .border_color(pal.border_subtle)
                    .shadow(floating_shadows(pal.dark))
            })
            .text_color(pal.text_primary)
            .overflow_hidden()
            // 1. 顶部纯中性上下文摘要与过滤区（半透态零叠涂直出 DWM 硬件玻璃）
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .px(crate::typography::spx(10.0))
                    .pt(crate::typography::spx(10.0))
                    .pb(crate::typography::spx(8.0))
                    .gap(crate::typography::spx(7.0))
                    .bg(pal.titlebar_bg)
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(crate::typography::spx(8.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .gap(crate::typography::spx(7.0))
                                    .items_center()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .child(lucide_svg(ctx_icon, crate::typography::scale_dim(14.0)).text_color(pal.text_secondary)),
                                    )
                                    .child(
                                        truncated_text_with_tooltip(
                                            "superpanel-ctx-badge",
                                            i18n::tr_zh_str(&self.context.badge),
                                            crate::typography::TYPE_BODY,
                                            FontWeight::SEMIBOLD,
                                            pal.text_primary,
                                        )
                                        .text_start_dir(),
                                    )
                                    .when(has_source, |row| {
                                        row.child(
                                            div()
                                                .flex_shrink_0()
                                                .max_w(crate::typography::spx(120.0))
                                                .px(crate::typography::spx(6.5))
                                                .py(crate::typography::spx(1.5))
                                                .rounded(crate::typography::spx(4.0))
                                                .bg(pal.control_track)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .truncate()
                                                .child(ltr_isolate(&self.context.source_app)),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt(
                                        "{{count}} 项",
                                        &[("count", &filtered.len().to_string())],
                                    )),
                            ),
                    )
                    // 紧凑 surface_elevated 纸面上下文预览条（1px 细线，截断时悬停显示全文 Tooltip）
                    .when(has_preview || self.context.selected_file_count > 0, |hdr| {
                        let preview_line = if has_preview {
                            self.context.preview.clone()
                        } else {
                            i18n::tr_zh_fmt_str(
                                "已选中 {{count}} 个文件对象",
                                &[("count", &self.context.selected_file_count.to_string())],
                            )
                        };
                        hdr.child(
                            div()
                                .w_full()
                                .min_w_0()
                                .px(crate::typography::spx(8.0))
                                .py(crate::typography::spx(5.0))
                                .rounded(crate::typography::spx(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .child(
                                    truncated_text_with_tooltip(
                                        "superpanel-context-preview",
                                        preview_line,
                                        12.0,
                                        FontWeight::MEDIUM,
                                        pal.text_secondary,
                                    )
                                    .w_full()
                                    .text_start_dir(),
                                ),
                        )
                    })
                    // 实时模糊过滤输入框（纯中性细边框）
                    .child(
                        h_dir()
                            .h(crate::typography::spx(32.0))
                            .items_center()
                            .gap(crate::typography::spx(7.0))
                            .px(crate::typography::spx(9.0))
                            .rounded(crate::typography::spx(R_CONTROL))
                            .bg(pal.input_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .child(lucide_svg("search", crate::typography::scale_dim(14.0)).text_color(pal.text_muted)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_start_dir()
                                    .child(Input::new(&self.filter_input).appearance(false)),
                            )
                            .when(!self.filter_query.is_empty(), |row| {
                                row.child(
                                    clear_search_capsule("superpanel-clear-filter", None, pal)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.filter_query.clear();
                                            this.filter_input.update(cx, |st, cx| {
                                                st.set_value(String::new(), window, cx);
                                                st.focus(window, cx);
                                            });
                                            cx.notify();
                                        })),
                                )
                            }),
                    ),
            )
            .child(flat_divider(pal))
            // 2. 动作流列表区（34px 精密扁平项 + 14px 单色图标 + 逻辑起始侧 2.5px 强调条）
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .p(crate::typography::spx(6.0))
                    .gap(crate::typography::spx(2.0))
                    .when(filtered.is_empty(), |col| {
                        let empty_msg = if self.loading_fallback {
                            i18n::tr_zh("正在加载可用动作流...")
                        } else {
                            i18n::tr_zh("未找到匹配的动作流，试试精简关键词")
                        };
                        col.child(
                            v_flex()
                                .w_full()
                                .min_w_0()
                                .flex_1()
                                .py(crate::typography::spx(28.0))
                                .px(crate::typography::spx(12.0))
                                .items_center()
                                .justify_center()
                                .gap(crate::typography::spx(8.0))
                                .child(lucide_svg("zap", crate::typography::scale_dim(20.0)).text_color(pal.text_muted))
                                .child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_center()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .text_color(pal.text_secondary)
                                        .child(empty_msg),
                                ),
                        )
                    })
                    .children(filtered.into_iter().enumerate().map(|(idx, item)| {
                        let selected = idx == self.selected_idx;
                        let action_id = item.id.clone();
                        let has_sub = !item.subtitle.is_empty();
                        let has_cat = !item.category.is_empty();
                        h_dir()
                            .id(SharedString::from(format!("sp-act-{idx}")))
                            .relative()
                            .w_full()
                            .min_h(crate::typography::spx(if has_sub { 40.0 } else { 34.0 }))
                            .px(crate::typography::spx(9.0))
                            .py(crate::typography::spx(if has_sub { 5.0 } else { 4.0 }))
                            .rounded(crate::typography::spx(R_CONTROL))
                            .gap(crate::typography::spx(9.0))
                            .items_center()
                            .cursor_pointer()
                            .bg(if selected {
                                pal.wash_strong
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| {
                                s.bg(if selected {
                                    pal.wash_strong
                                } else {
                                    pal.wash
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
                                        .when(!rtl, |d| d.left(px(0.0)))
                                        .when(rtl, |d| d.right(px(0.0)))
                                        .top(crate::typography::spx(7.0))
                                        .bottom(crate::typography::spx(7.0))
                                        .w(crate::typography::spx(2.5))
                                        .rounded(px(99.0))
                                        .bg(pal.accent),
                                )
                            })
                            .child(
                                div().flex_shrink_0().child(
                                    lucide_svg(item.icon, crate::typography::scale_dim(14.0)).text_color(if selected {
                                        pal.text_primary
                                    } else {
                                        pal.text_secondary
                                    }),
                                ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .items_start_dir()
                                    .gap(crate::typography::spx(1.5))
                                    .child(
                                        truncated_text_with_tooltip(
                                            SharedString::from(format!("sp-lbl-{idx}")),
                                            i18n::tr_zh_str(&item.label),
                                            12.5,
                                            if selected {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            },
                                            pal.text_primary,
                                        )
                                        .w_full()
                                        .text_start_dir(),
                                    )
                                    .when(has_sub, |c| {
                                        c.child(
                                            truncated_text_with_tooltip(
                                                SharedString::from(format!("sp-sub-{idx}")),
                                                i18n::tr_zh_str(&item.subtitle),
                                                12.0,
                                                FontWeight::MEDIUM,
                                                pal.text_muted,
                                            )
                                            .w_full()
                                            .text_start_dir(),
                                        )
                                    }),
                            )
                            .when(selected, |row| {
                                row.child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap(crate::typography::spx(4.0))
                                        .child(kbd_cap("Enter", pal))
                                        .child(
                                            lucide_svg(icon_chevron_forward(), crate::typography::scale_dim(12.0))
                                                .text_color(pal.text_muted),
                                        ),
                                )
                            })
                            .when(!selected && has_cat, |row| {
                                row.child(
                                    div()
                                        .flex_shrink_0()
                                        .max_w(crate::typography::spx(110.0))
                                        .truncate()
                                        .text_end_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh(&item.category)),
                                )
                            })
                    }))
                    .overflow_y_scrollbar(),
            )
            // 3. 底部极简键盘指引栏（弹性换行防长语种重叠）
            .child(
                desktop_status_bar(pal)
                    .flex_row_dir()
                    .flex_wrap()
                    .h_auto()
                    .min_h(crate::typography::spx(24.0))
                    .py(crate::typography::spx(3.0))
                    .gap(crate::typography::spx(8.0))
                    .child(
                        div()
                            .min_w_0()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_fmt(
                                "{{arrows}} 选择 · {{enter}} 执行",
                                &[("arrows", "↑↓"), ("enter", "Enter")],
                            )),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_end_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_fmt("{{esc}} 关闭", &[("esc", "Esc")])),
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
