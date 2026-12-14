// ─────────────────────────────────────────────────────────────────────────────
// todo_view.rs — Tools3000 To Do (Arke Workspace × Things 3 极简原生三栏任务工作台)
//
// 视觉与体验基准：
//   - Arke 外框 (#F3F3F3 / #101012) + 216px 无缝融合侧栏 + 嵌入式 paper_surface 主任务纸面；
//   - 彻底取消彩色渐变 Hero 横幅与盒中套盒卡片，以 flat_divider 极细 1px 线立骨；
//   - 完整保留 TodoStore WAL 持久化 CRUD、子步骤、截止日、我的一天、星标、重复周期、
//     导出 Markdown 及 Microsoft To Do 双通道四格式导入（本机 SQLite / JSON / CSV / Markdown）。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, Icon, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;
use tools3000_todo_engine::import_export::{
    detect_microsoft_todo_local_dbs, import_from_file, import_from_microsoft_todo_sqlite,
    DetectedMicrosoftTodoDb, ImportSummary,
};
use tools3000_todo_engine::{
    export_to_markdown, offset_iso_date, today_iso_date, QuickAddParams, RecurrenceRule, TodoStore,
    TodoTask, LIST_ALL, LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED, LIST_TASKS,
};

use crate::assets_icons::{lucide_svg, t3k_icon_path};
use crate::host_router::is_ipc_connected;
use crate::theme_bridge::{apply_gpui_theme, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    animated_page_enter, desktop_status_bar, elevated_card, flat_divider, friendly_backend_error,
    mono_nav_icon, paper_surface, pill_shadows, titlebar_clickable, BTN_H_COMPACT, BTN_H_STANDARD,
    R_CARD, R_CONTROL,
};

fn recurrence_label_zh(r: RecurrenceRule) -> &'static str {
    match r {
        RecurrenceRule::None => "不重复",
        RecurrenceRule::Daily => "每天",
        RecurrenceRule::Weekdays => "工作日",
        RecurrenceRule::Weekly => "每周",
        RecurrenceRule::Monthly => "每月",
    }
}

fn next_recurrence(r: RecurrenceRule) -> RecurrenceRule {
    match r {
        RecurrenceRule::None => RecurrenceRule::Daily,
        RecurrenceRule::Daily => RecurrenceRule::Weekdays,
        RecurrenceRule::Weekdays => RecurrenceRule::Weekly,
        RecurrenceRule::Weekly => RecurrenceRule::Monthly,
        RecurrenceRule::Monthly => RecurrenceRule::None,
    }
}

fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn t3k_btn_icon(name: &str) -> Icon {
    Icon::empty().path(t3k_icon_path(name))
}

fn paperclip_svg(size_px: f32) -> gpui_kit::Svg {
    gpui_kit::svg()
        .path("icons/paperclip.svg")
        .size(px(size_px))
        .flex_shrink_0()
}

fn format_import_notice(prefix: &str, summary: &ImportSummary) -> String {
    let mut parts = vec![
        format!("新增清单 {}", summary.lists_imported),
        format!("新增任务 {}", summary.tasks_imported),
    ];
    if summary.tasks_updated > 0 {
        parts.push(format!("同步更新 {}", summary.tasks_updated));
    }
    if summary.steps_imported > 0 {
        parts.push(format!("子步骤 {}", summary.steps_imported));
    }
    if summary.attachments_imported > 0 {
        parts.push(format!("附件 {}", summary.attachments_imported));
    }
    if summary.skipped_duplicates > 0 && summary.tasks_updated == 0 {
        parts.push(format!("跳过重复 {}", summary.skipped_duplicates));
    }
    format!("{prefix}：{}", parts.join(" · "))
}

enum BrowseFileOutcome {
    Selected(String),
    Canceled,
    Failed(String),
}

pub struct TodoAppView {
    store: TodoStore,
    dark: bool,
    accent: String,
    active_view: String,
    search_query: String,
    selected_task_id: Option<String>,
    show_completed: bool,
    status_notice: Option<String>,

    // Microsoft To Do 双通道导入状态
    import_panel_open: bool,
    detected_ms_dbs: Vec<DetectedMicrosoftTodoDb>,
    browsing_import_file: bool,
    last_import_summary: Option<ImportSummary>,
    import_error: Option<String>,
    import_warnings_expanded: bool,
    pending_browse_outcome: Arc<Mutex<Option<BrowseFileOutcome>>>,

    search_input: Entity<InputState>,
    new_task_input: Entity<InputState>,
    new_list_input: Entity<InputState>,
    new_step_input: Entity<InputState>,
    detail_title_input: Entity<InputState>,
    detail_note_input: Entity<TextareaState>,
    detail_sync_dirty: bool,
    _subscriptions: Vec<Subscription>,
}

impl TodoAppView {
    pub fn new(
        initial_view: Option<String>,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut store = TodoStore::open(TodoStore::default_data_dir()).unwrap_or_else(|_| {
            let tmp = std::env::temp_dir().join("tools3000_todo_fallback");
            TodoStore::open(tmp).expect("fallback todo store")
        });
        store.refresh_my_day_for_today(&today_iso_date());

        let search_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索任务、备注或 #标签..."));
        let new_task_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("添加新任务（支持 #标签，按回车秒创建）")
        });
        let new_list_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("新建清单，回车确认..."));
        let new_step_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("添加子步骤，回车确认..."));
        let detail_title_input = cx.new(|cx| InputState::new(window, cx).placeholder("任务标题"));
        let detail_note_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("记录灵感、链接或执行细节...")
                .soft_wrap(true)
                .auto_grow(4, 14)
        });

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &search_input,
            window,
            |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.search_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &new_task_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let raw = state.read(cx).value().trim().to_string();
                    if !raw.is_empty() {
                        this.add_new_task(&raw);
                        state.update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &new_list_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let name = state.read(cx).value().trim().to_string();
                    if !name.is_empty() {
                        if let Ok(list) = this.store.create_list(&name, "blue", "folder") {
                            this.active_view = list.id;
                            this.status_notice = Some(format!("已新建清单「{name}」"));
                        }
                        state.update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &new_step_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let title = state.read(cx).value().trim().to_string();
                    if !title.is_empty() {
                        if let Some(tid) = this.selected_task_id.clone() {
                            let _ = this.store.add_step(&tid, &title);
                        }
                        state.update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &detail_title_input,
            window,
            |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let title = state.read(cx).value().trim().to_string();
                    if !title.is_empty() {
                        if let Some(tid) = this.selected_task_id.clone() {
                            let _ = this
                                .store
                                .update_task_details(&tid, Some(&title), None, None, None);
                            cx.notify();
                        }
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &detail_note_input,
            window,
            |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Blur | InputEvent::Change) {
                    let note = state.read(cx).value().to_string();
                    if let Some(tid) = this.selected_task_id.clone() {
                        let unchanged = this
                            .store
                            .get_task(&tid)
                            .map(|t| t.note == note)
                            .unwrap_or(true);
                        if !unchanged {
                            let _ = this
                                .store
                                .update_task_details(&tid, None, Some(&note), None, None);
                            cx.notify();
                        }
                    }
                }
            },
        ));

        Self {
            store,
            dark,
            accent,
            active_view: initial_view.unwrap_or_else(|| LIST_MY_DAY.to_string()),
            search_query: String::new(),
            selected_task_id: None,
            show_completed: true,
            status_notice: None,
            import_panel_open: false,
            detected_ms_dbs: Vec::new(),
            browsing_import_file: false,
            last_import_summary: None,
            import_error: None,
            import_warnings_expanded: false,
            pending_browse_outcome: Arc::new(Mutex::new(None)),
            search_input,
            new_task_input,
            new_list_input,
            new_step_input,
            detail_title_input,
            detail_note_input,
            detail_sync_dirty: false,
            _subscriptions: subs,
        }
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

    fn reload_store(&mut self, cx: &mut Context<Self>) {
        if let Ok(mut fresh) = TodoStore::open(TodoStore::default_data_dir()) {
            fresh.refresh_my_day_for_today(&today_iso_date());
            self.store = fresh;
            if let Some(sel) = self.selected_task_id.as_deref() {
                if self.store.get_task(sel).is_none() {
                    self.selected_task_id = None;
                } else {
                    self.detail_sync_dirty = true;
                }
            }
            let is_builtin = matches!(
                self.active_view.as_str(),
                LIST_MY_DAY | LIST_IMPORTANT | LIST_PLANNED | LIST_ALL | LIST_TASKS | LIST_COMPLETED
            );
            if !is_builtin
                && !self
                    .store
                    .database()
                    .lists
                    .iter()
                    .any(|l| l.id == self.active_view)
            {
                self.active_view = LIST_MY_DAY.to_string();
            }
        }
        cx.notify();
    }

    pub fn switch_view(&mut self, view_name: Option<String>, cx: &mut Context<Self>) {
        self.reload_store(cx);
        if let Some(raw) = view_name {
            let target = raw.trim();
            if !target.is_empty() {
                let resolved = match target.to_ascii_lowercase().as_str() {
                    "my_day" | "myday" => LIST_MY_DAY.to_string(),
                    "important" => LIST_IMPORTANT.to_string(),
                    "planned" => LIST_PLANNED.to_string(),
                    "all" => LIST_ALL.to_string(),
                    "tasks" | "inbox" => LIST_TASKS.to_string(),
                    "completed" => LIST_COMPLETED.to_string(),
                    _ => target.to_string(),
                };
                self.active_view = resolved;
                self.status_notice = None;
            }
        }
        cx.notify();
    }

    fn open_or_toggle_import_panel(&mut self, cx: &mut Context<Self>) {
        self.import_panel_open = !self.import_panel_open;
        if self.import_panel_open {
            self.rescan_ms_todo_dbs(cx);
        } else {
            cx.notify();
        }
    }

    fn rescan_ms_todo_dbs(&mut self, cx: &mut Context<Self>) {
        self.detected_ms_dbs = detect_microsoft_todo_local_dbs();
        self.import_error = None;
        cx.notify();
    }

    fn run_import_from_ms_db(&mut self, db_path: std::path::PathBuf, cx: &mut Context<Self>) {
        self.import_error = None;
        self.import_warnings_expanded = false;
        match import_from_microsoft_todo_sqlite(&mut self.store, &db_path) {
            Ok(summary) => {
                self.status_notice = Some(format_import_notice("导入同步完成", &summary));
                self.last_import_summary = Some(summary);
                self.detail_sync_dirty = true;
            }
            Err(err) => {
                self.import_error = Some(friendly_backend_error(&err));
            }
        }
        cx.notify();
    }

    fn trigger_browse_import_file(&mut self, cx: &mut Context<Self>) {
        if self.browsing_import_file {
            return;
        }
        self.import_error = None;
        if !is_ipc_connected() {
            self.import_error = Some(
                "当前为独立离线模式，请从 Tools3000 主程序启动待办以调用系统文件选择器".into(),
            );
            cx.notify();
            return;
        }

        self.browsing_import_file = true;
        let slot = self.pending_browse_outcome.clone();
        call_rpc("todo", "todo.browseImportFile", json!({}), move |val| {
            let canceled = val
                .get("canceled")
                .or_else(|| val.get("cancelled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let path = val
                .get("path")
                .or_else(|| val.get("filePath"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            let err = val
                .get("error")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);

            let outcome = if let Some(p) = path {
                BrowseFileOutcome::Selected(p)
            } else if canceled {
                BrowseFileOutcome::Canceled
            } else if let Some(e) = err {
                BrowseFileOutcome::Failed(e)
            } else {
                BrowseFileOutcome::Canceled
            };
            if let Ok(mut g) = slot.lock() {
                *g = Some(outcome);
            }
        });

        cx.spawn(async move |this, cx| {
            // 文件选择器用户可能思考数十秒，持续轮询最多 5 分钟，拿到结果即刻早退
            for _ in 0..6000 {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let mut done = false;
                let ok = this
                    .update(cx, |view, cx| {
                        if view.drain_browse_outcome(cx) {
                            done = true;
                        }
                    })
                    .is_ok();
                if !ok || done {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn drain_browse_outcome(&mut self, cx: &mut Context<Self>) -> bool {
        let outcome = self
            .pending_browse_outcome
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        let Some(outcome) = outcome else {
            return false;
        };
        self.browsing_import_file = false;
        match outcome {
            BrowseFileOutcome::Selected(path_str) => {
                self.import_error = None;
                self.import_warnings_expanded = false;
                match import_from_file(&mut self.store, Path::new(&path_str)) {
                    Ok(summary) => {
                        self.status_notice = Some(format_import_notice("文件导入完成", &summary));
                        self.last_import_summary = Some(summary);
                        self.detail_sync_dirty = true;
                    }
                    Err(err) => {
                        self.import_error = Some(friendly_backend_error(&err));
                    }
                }
            }
            BrowseFileOutcome::Canceled => {}
            BrowseFileOutcome::Failed(err) => {
                self.import_error = Some(friendly_backend_error(&err));
            }
        }
        cx.notify();
        true
    }

    fn add_new_task(&mut self, title: &str) {
        let list_id = match self.active_view.as_str() {
            LIST_MY_DAY | LIST_IMPORTANT | LIST_PLANNED | LIST_ALL | LIST_COMPLETED => {
                LIST_TASKS.to_string()
            }
            other => other.to_string(),
        };
        let params = QuickAddParams {
            title: title.to_string(),
            list_id,
            in_my_day: self.active_view == LIST_MY_DAY,
            important: self.active_view == LIST_IMPORTANT,
            due_date: if self.active_view == LIST_PLANNED {
                today_iso_date()
            } else {
                String::new()
            },
            ..Default::default()
        };
        if let Ok(task) = self.store.add_task(params) {
            self.status_notice = Some(format!("已创建任务「{}」", task.title));
        }
    }

    fn select_task(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_task_id = Some(id.to_string());
        if let Some(task) = self.store.get_task(id).cloned() {
            let title = task.title.clone();
            let note = task.note.clone();
            self.detail_title_input
                .update(cx, |s, cx| s.set_value(title, window, cx));
            self.detail_note_input
                .update(cx, |s, cx| s.set_value(note, window, cx));
        }
        cx.notify();
    }

    fn current_view_meta(&self) -> (String, &'static str) {
        if !self.search_query.trim().is_empty() {
            return (format!("搜索：{}", self.search_query.trim()), "search");
        }
        match self.active_view.as_str() {
            LIST_MY_DAY => ("我的一天".into(), "sun"),
            LIST_IMPORTANT => ("重要".into(), "star"),
            LIST_PLANNED => ("已计划".into(), "calendar"),
            LIST_ALL => ("全部任务".into(), "layout-grid"),
            LIST_TASKS => ("收集箱".into(), "layers"),
            LIST_COMPLETED => ("已完成".into(), "square-check"),
            custom_id => {
                let name = self
                    .store
                    .database()
                    .lists
                    .iter()
                    .find(|l| l.id == custom_id)
                    .map(|l| l.name.clone())
                    .unwrap_or_else(|| "清单".into());
                (name, "folder")
            }
        }
    }

    fn query_visible_tasks(&self) -> (Vec<TodoTask>, Vec<TodoTask>) {
        let q = self.search_query.trim();
        let view_id = if !q.is_empty() {
            LIST_ALL
        } else {
            self.active_view.as_str()
        };
        let all = self.store.query_tasks(view_id, q);
        if self.active_view == LIST_COMPLETED && q.is_empty() {
            (Vec::new(), all)
        } else {
            let active = all.iter().filter(|t| !t.completed).cloned().collect();
            let done = all.iter().filter(|t| t.completed).cloned().collect();
            (active, done)
        }
    }

    fn render_import_panel(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let card = elevated_card(pal)
            .mx(px(18.0))
            .mt(px(12.0))
            .p(px(14.0))
            .gap(px(12.0))
            // 卡片标题栏
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap(px(9.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(28.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        lucide_svg("download", 14.5).text_color(pal.text_secondary),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("从 Microsoft To Do 导入"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(pal.text_muted)
                                            .child("无损迁移清单、任务、截止日、重要星标与子步骤，自动去重"),
                                    ),
                            ),
                    )
                    .child(
                        Button::new("close-import-panel")
                            .ghost()
                            .h(px(BTN_H_COMPACT))
                            .px(px(7.0))
                            .icon(t3k_btn_icon("x"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.import_panel_open = false;
                                cx.notify();
                            })),
                    ),
            )
            // 通道 1：本机客户端一键导入
            .child(
                v_flex()
                    .p(px(11.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(9.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("hard-drive", 14.0)
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("通道 1 · 本机客户端一键导入"),
                                    ),
                            )
                            .child(
                                Button::new("ms-todo-rescan")
                                    .outline()
                                    .h(px(BTN_H_COMPACT))
                                    .px(px(9.0))
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .label("重新扫描")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rescan_ms_todo_dbs(cx);
                                    })),
                            ),
                    )
                    .when(self.detected_ms_dbs.is_empty(), |col| {
                        col.child(
                            div()
                                .px(px(9.0))
                                .py(px(7.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .text_size(px(12.0))
                                .text_color(pal.text_secondary)
                                .child("未检测到本机 Microsoft To Do 客户端缓存数据库（可能未安装或尚未登录），请使用下方「通道 2」导入导出文件。"),
                        )
                    })
                    .children(self.detected_ms_dbs.iter().enumerate().map(|(idx, db)| {
                        let path_clone = db.path.clone();
                        let hint = if db.account_hint.trim().is_empty() {
                            format!("本机账号库 #{}", idx + 1)
                        } else {
                            db.account_hint.clone()
                        };
                        let path_display = db.path.display().to_string();
                        h_flex()
                            .p(px(9.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap(px(2.0))
                                    .child(
                                        h_flex()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .truncate()
                                                    .child(hint),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(4.0))
                                                    .bg(pal.control_track)
                                                    .text_size(px(11.0))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(format_file_size(db.size_bytes)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(pal.text_muted)
                                            .truncate()
                                            .child(path_display),
                                    ),
                            )
                            .child(
                                Button::new(SharedString::from(format!("ms-db-import-{idx}")))
                                    .primary()
                                    .h(px(BTN_H_COMPACT))
                                    .px(px(12.0))
                                    .icon(t3k_btn_icon("download"))
                                    .label("立即导入")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.run_import_from_ms_db(path_clone.clone(), cx);
                                    })),
                            )
                    })),
            )
            // 通道 2：通用文件导入
            .child(
                h_flex()
                    .p(px(11.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(2.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("folder-open", 14.0)
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("通道 2 · 通用导出文件导入"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .text_color(pal.text_muted)
                                    .child("支持 Microsoft To Do / Graph JSON、CSV、Markdown 清单与 SQLite 数据库文件"),
                            ),
                    )
                    .child(if self.browsing_import_file {
                        h_flex()
                            .gap(px(7.0))
                            .items_center()
                            .px(px(10.0))
                            .h(px(BTN_H_STANDARD))
                            .rounded(px(R_CONTROL))
                            .bg(pal.control_track)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(Spinner::new().color(pal.accent))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child("等待选择文件..."),
                            )
                            .into_any_element()
                    } else {
                        Button::new("todo-browse-import-file")
                            .outline()
                            .h(px(BTN_H_STANDARD))
                            .px(px(12.0))
                            .icon(t3k_btn_icon("folder-open"))
                            .label("选择导出文件 (JSON / CSV / Markdown / SQLite)")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_browse_import_file(cx);
                            }))
                            .into_any_element()
                    }),
            )
            // 导入错误提示
            .when_some(self.import_error.clone(), |col, err| {
                col.child(
                    h_flex()
                        .p(px(9.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0xE11D48, if pal.dark { 0x1E } else { 0x0E }))
                        .border_1()
                        .border_color(hex_alpha(0xE11D48, if pal.dark { 0x4E } else { 0x3A }))
                        .gap(px(8.0))
                        .items_center()
                        .child(lucide_svg("circle-alert", 14.5).text_color(pal.danger))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.danger)
                                .child(err),
                        ),
                )
            })
            // 导入完成统计横幅（含可折叠警告列表）
            .when_some(self.last_import_summary.clone(), |col, sum| {
                let source = if sum.source_label.trim().is_empty() {
                    "Microsoft To Do".to_string()
                } else {
                    sum.source_label.clone()
                };
                let warning_count = sum.warnings.len();
                col.child(
                    v_flex()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(hex_alpha(0x16803C, if pal.dark { 0x50 } else { 0x38 }))
                        .gap(px(7.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(lucide_svg("check", 14.0).text_color(pal.success))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(format!("导入完成 · 来源：{source}")),
                                        ),
                                )
                                .when(warning_count > 0, |row| {
                                    row.child(
                                        Button::new("toggle-import-warnings")
                                            .ghost()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .label(if self.import_warnings_expanded {
                                                format!("收起 {warning_count} 条提示")
                                            } else {
                                                format!("查看 {warning_count} 条提示")
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.import_warnings_expanded =
                                                    !this.import_warnings_expanded;
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .flex_wrap()
                                .children(
                                    [
                                        format!("新增清单 {}", sum.lists_imported),
                                        format!("新增任务 {}", sum.tasks_imported),
                                        format!("同步更新 {}", sum.tasks_updated),
                                        format!("新增子步骤 {}", sum.steps_imported),
                                        format!("关联附件 {}", sum.attachments_imported),
                                        format!("跳过重复 {}", sum.skipped_duplicates),
                                    ]
                                    .into_iter()
                                    .map(|stat| {
                                        div()
                                            .px(px(8.0))
                                            .py(px(2.5))
                                            .rounded(px(4.0))
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(stat)
                                    }),
                                ),
                        )
                        .when(warning_count > 0 && self.import_warnings_expanded, |inner| {
                            inner.child(
                                v_flex()
                                    .p(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(4.0))
                                    .children(sum.warnings.into_iter().map(|w| {
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(pal.text_secondary)
                                            .child(format!("• {w}"))
                                    })),
                            )
                        }),
                )
            });

        animated_page_enter("todo-import-enter", card)
    }

    fn render_sidebar(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let counts = self.store.smart_counts();
        let smart_items: &[(&str, &str, &str, usize)] = &[
            (LIST_MY_DAY, "我的一天", "sun", counts.my_day),
            (LIST_IMPORTANT, "重要", "star", counts.important),
            (LIST_PLANNED, "已计划", "calendar", counts.planned),
            (LIST_ALL, "全部任务", "layout-grid", counts.all_active),
            (LIST_TASKS, "收集箱", "layers", counts.tasks_inbox),
            (LIST_COMPLETED, "已完成", "square-check", counts.completed),
        ];
        let custom_lists = self.store.database().lists.clone();

        v_flex()
            .w(px(216.0))
            .h_full()
            .flex_shrink_0()
            .bg(pal.sidebar_bg)
            .px(px(10.0))
            .pt(px(4.0))
            .pb(px(10.0))
            .gap(px(8.0))
            // 紧凑搜索框
            .child(
                h_flex()
                    .h(px(28.0))
                    .items_center()
                    .gap(px(6.0))
                    .px(px(8.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .child(lucide_svg("search", 13.5).text_color(pal.text_muted))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.search_input)
                                .appearance(false)
                                .cleanable(true),
                        ),
                    ),
            )
            // 智能视图项 + 自定义清单滚动列表（30px 精密行高 + 3×14px 强调色短竖条）
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(2.0))
                    .children(smart_items.iter().map(|(id, label, icon_name, count)| {
                        let active = self.active_view == *id && self.search_query.trim().is_empty();
                        let id_str = (*id).to_string();
                        h_flex()
                            .id(SharedString::from(format!("smart-{id}")))
                            .relative()
                            .h(px(30.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .when(active, |el| {
                                el.bg(pal.nav_active_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .shadow(pill_shadows(pal.dark))
                            })
                            .when(!active, |el| {
                                el.bg(gpui_kit::transparent_black())
                                    .hover(|s| s.bg(pal.wash))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.active_view = id_str.clone();
                                this.status_notice = None;
                                cx.notify();
                            }))
                            .when(active, |row| {
                                row.child(
                                    div()
                                        .absolute()
                                        .left(px(0.0))
                                        .top(px(8.0))
                                        .h(px(14.0))
                                        .w(px(3.0))
                                        .rounded(px(99.0))
                                        .bg(pal.accent),
                                )
                            })
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(mono_nav_icon(icon_name, active, pal, 14.0))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if active {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            })
                                            .truncate()
                                            .child(*label),
                                    ),
                            )
                            .when(*count > 0, |el| {
                                el.child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if active {
                                            pal.text_secondary
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(count.to_string()),
                                )
                            })
                    }))
                    .child(div().my(px(6.0)).child(flat_divider(pal)))
                    .child(
                        div()
                            .px(px(8.0))
                            .pb(px(3.0))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child("自定义清单"),
                    )
                    .children(custom_lists.into_iter().map(|list| {
                        let active =
                            self.active_view == list.id && self.search_query.trim().is_empty();
                        let lid_open = list.id.clone();
                        let lid_del = list.id.clone();
                        h_flex()
                            .id(SharedString::from(format!("clist-{}", list.id)))
                            .relative()
                            .h(px(30.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .justify_between()
                            .gap(px(4.0))
                            .cursor_pointer()
                            .when(active, |el| {
                                el.bg(pal.nav_active_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .shadow(pill_shadows(pal.dark))
                            })
                            .when(!active, |el| {
                                el.bg(gpui_kit::transparent_black())
                                    .hover(|s| s.bg(pal.wash))
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.active_view = lid_open.clone();
                                cx.notify();
                            }))
                            .when(active, |row| {
                                row.child(
                                    div()
                                        .absolute()
                                        .left(px(0.0))
                                        .top(px(8.0))
                                        .h(px(14.0))
                                        .w(px(3.0))
                                        .rounded(px(99.0))
                                        .bg(pal.accent),
                                )
                            })
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(mono_nav_icon("folder", active, pal, 14.0))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if active {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            })
                                            .truncate()
                                            .child(list.name),
                                    ),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("del-list-{}", list.id)))
                                    .size(px(22.0))
                                    .rounded(px(4.0))
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        let _ = this.store.delete_list(&lid_del);
                                        if this.active_view == lid_del {
                                            this.active_view = LIST_MY_DAY.to_string();
                                        }
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("trash-2", 12.5).text_color(pal.text_muted)),
                            )
                    }))
                    .overflow_y_scrollbar(),
            )
            // 底部精简入口：新建清单 + 从 Microsoft To Do 导入
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(flat_divider(pal))
                    .child(
                        h_flex()
                            .h(px(28.0))
                            .items_center()
                            .gap(px(6.0))
                            .px(px(8.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .child(lucide_svg("plus", 13.5).text_color(pal.text_muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.new_list_input).appearance(false)),
                            ),
                    )
                    .child(
                        h_flex()
                            .id("sidebar-ms-todo-import")
                            .w_full()
                            .h(px(BTN_H_COMPACT))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(6.0))
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(if self.import_panel_open {
                                pal.control_active
                            } else {
                                pal.surface_bg
                            })
                            .border_1()
                            .border_color(if self.import_panel_open {
                                pal.border_strong
                            } else {
                                pal.border_subtle
                            })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_or_toggle_import_panel(cx);
                            }))
                            .child(lucide_svg("download", 13.0).text_color(pal.text_secondary))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child("从 Microsoft To Do 导入"),
                            ),
                    ),
            )
    }

    fn render_task_row(
        &self,
        task: &TodoTask,
        show_divider: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.selected_task_id.as_deref() == Some(task.id.as_str());
        let tid_select = task.id.clone();
        let tid_toggle = task.id.clone();
        let tid_star = task.id.clone();
        let steps_total = task.steps.len();
        let steps_done = task.steps.iter().filter(|s| s.completed).count();
        let attachments_len = task.attachments.len();
        let has_note = !task.note.trim().is_empty();
        let has_recurrence = task.recurrence != RecurrenceRule::None;
        let show_meta = !task.due_date.is_empty()
            || steps_total > 0
            || attachments_len > 0
            || has_note
            || !task.tags.is_empty()
            || (task.in_my_day && self.active_view != LIST_MY_DAY)
            || has_recurrence;

        v_flex()
            .w_full()
            .child(
                h_flex()
                    .id(SharedString::from(format!("task-{}", task.id)))
                    .relative()
                    .w_full()
                    .min_h(px(42.0))
                    .px(px(18.0))
                    .py(px(8.0))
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
                    .items_center()
                    .gap(px(11.0))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_task(&tid_select, window, cx);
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
                    // 圆形精致勾选框
                    .child(
                        div()
                            .id(SharedString::from(format!("chk-{}", task.id)))
                            .size(px(18.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .border_1()
                            .border_color(if task.completed {
                                pal.success
                            } else {
                                pal.border_strong
                            })
                            .bg(if task.completed {
                                pal.success
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let _ = this.store.toggle_completed(&tid_toggle);
                                cx.notify();
                            }))
                            .when(task.completed, |d| {
                                d.child(lucide_svg("check", 11.0).text_color(pal.on_accent))
                            }),
                    )
                    // 任务标题与紧凑元数据
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if task.completed {
                                        pal.text_muted
                                    } else {
                                        pal.text_primary
                                    })
                                    .when(task.completed, |d| d.line_through())
                                    .truncate()
                                    .child(
                                        task.title
                                            .replace("\r\n", " ")
                                            .replace(['\r', '\n'], " "),
                                    ),
                            )
                            .when(show_meta, |col| {
                                col.child(
                                    h_flex()
                                        .gap(px(8.0))
                                        .flex_wrap()
                                        .items_center()
                                        .when(
                                            task.in_my_day && self.active_view != LIST_MY_DAY,
                                            |row| {
                                                row.child(
                                                    h_flex()
                                                        .gap(px(3.5))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("sun", 11.0)
                                                                .text_color(pal.warning),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(11.5))
                                                                .text_color(pal.text_secondary)
                                                                .child("我的一天"),
                                                        ),
                                                )
                                            },
                                        )
                                        .when(!task.due_date.is_empty(), |row| {
                                            row.child(
                                                h_flex()
                                                    .gap(px(3.5))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("calendar", 11.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(pal.text_secondary)
                                                            .child(task.due_date.clone()),
                                                    ),
                                            )
                                        })
                                        .when(has_recurrence, |row| {
                                            row.child(
                                                h_flex()
                                                    .gap(px(3.5))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("repeat", 11.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(pal.text_muted)
                                                            .child(recurrence_label_zh(
                                                                task.recurrence,
                                                            )),
                                                    ),
                                            )
                                        })
                                        .when(steps_total > 0, |row| {
                                            row.child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(pal.text_muted)
                                                    .child(format!("步骤 {steps_done}/{steps_total}")),
                                            )
                                        })
                                        .when(attachments_len > 0, |row| {
                                            row.child(
                                                h_flex()
                                                    .gap(px(3.5))
                                                    .items_center()
                                                    .child(
                                                        paperclip_svg(11.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(pal.text_muted)
                                                            .child(format!(
                                                                "附件 {attachments_len}"
                                                            )),
                                                    ),
                                            )
                                        })
                                        .when(has_note, |row| {
                                            row.child(
                                                h_flex()
                                                    .gap(px(3.0))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("file-text", 11.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .text_color(pal.text_muted)
                                                            .child("备注"),
                                                    ),
                                            )
                                        })
                                        .children(task.tags.iter().map(|tag| {
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(pal.control_track)
                                                .text_size(px(11.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(format!("#{tag}"))
                                        })),
                                )
                            }),
                    )
                    // 重要星标按钮
                    .child(
                        div()
                            .id(SharedString::from(format!("star-{}", task.id)))
                            .size(px(24.0))
                            .flex_shrink_0()
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(if task.important {
                                hex_alpha(0xD97706, if pal.dark { 0x22 } else { 0x12 })
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let _ = this.store.toggle_important(&tid_star);
                                cx.notify();
                            }))
                            .child(lucide_svg("star", 14.0).text_color(if task.important {
                                pal.warning
                            } else {
                                pal.text_muted
                            })),
                    ),
            )
            .when(show_divider, |col| {
                col.child(div().px(px(18.0)).child(flat_divider(pal)))
            })
    }

    fn render_detail_pane(
        &self,
        task: &TodoTask,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tid_myday = task.id.clone();
        let tid_star = task.id.clone();
        let tid_today = task.id.clone();
        let tid_tomorrow = task.id.clone();
        let tid_week = task.id.clone();
        let tid_clear = task.id.clone();
        let tid_rec = task.id.clone();
        let tid_del = task.id.clone();
        let cur_rec = task.recurrence;

        v_flex()
            .w(px(316.0))
            .h_full()
            .flex_shrink_0()
            .min_h_0()
            .rounded(px(R_CARD))
            .bg(pal.paper_bg)
            .border_1()
            .border_color(pal.border_subtle)
            .overflow_hidden()
            // 抽屉头
            .child(
                h_flex()
                    .h(px(44.0))
                    .flex_shrink_0()
                    .px(px(14.0))
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child("任务详情"),
                    )
                    .child(
                        div()
                            .id("close-detail")
                            .size(px(24.0))
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected_task_id = None;
                                cx.notify();
                            }))
                            .child(lucide_svg("x", 14.0).text_color(pal.text_secondary)),
                    ),
            )
            .child(flat_divider(pal))
            // 详情滚动主体
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .p(px(14.0))
                    .gap(px(12.0))
                    // 标题编辑
                    .child(
                        div()
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .child(Input::new(&self.detail_title_input).appearance(false)),
                    )
                    // 我的一天 + 优先级（星标）
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .child(
                                h_flex()
                                    .id("detail-myday")
                                    .flex_1()
                                    .h(px(BTN_H_STANDARD))
                                    .px(px(10.0))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(6.0))
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if task.in_my_day {
                                        pal.wash_strong
                                    } else {
                                        pal.surface_bg
                                    })
                                    .border_1()
                                    .border_color(if task.in_my_day {
                                        pal.border_strong
                                    } else {
                                        pal.border_subtle
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = this.store.toggle_my_day(&tid_myday);
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("sun", 13.5).text_color(if task.in_my_day {
                                        pal.warning
                                    } else {
                                        pal.text_secondary
                                    }))
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(if task.in_my_day {
                                                "已在我的一天"
                                            } else {
                                                "加入我的一天"
                                            }),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .id("detail-priority-star")
                                    .h(px(BTN_H_STANDARD))
                                    .px(px(10.0))
                                    .rounded(px(R_CONTROL))
                                    .gap(px(5.0))
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .bg(if task.important {
                                        hex_alpha(0xD97706, if pal.dark { 0x22 } else { 0x12 })
                                    } else {
                                        pal.surface_bg
                                    })
                                    .border_1()
                                    .border_color(if task.important {
                                        hex_alpha(0xD97706, if pal.dark { 0x55 } else { 0x3D })
                                    } else {
                                        pal.border_subtle
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = this.store.toggle_important(&tid_star);
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("star", 13.5).text_color(
                                        if task.important {
                                            pal.warning
                                        } else {
                                            pal.text_secondary
                                        },
                                    ))
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(if task.important {
                                                pal.warning
                                            } else {
                                                pal.text_secondary
                                            })
                                            .child(if task.important { "重要" } else { "标记重要" }),
                                    ),
                            ),
                    )
                    // 截止日期
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(if task.due_date.is_empty() {
                                        "截止日期".to_string()
                                    } else {
                                        format!("截止日期 · {}", task.due_date)
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap(px(5.0))
                                    .child(
                                        Button::new("due-today")
                                            .outline()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .flex_1()
                                            .label("今天")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let d = today_iso_date();
                                                let _ = this.store.update_task_details(
                                                    &tid_today,
                                                    None,
                                                    None,
                                                    Some(&d),
                                                    None,
                                                );
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("due-tomorrow")
                                            .outline()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .flex_1()
                                            .label("明天")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let d = offset_iso_date(1);
                                                let _ = this.store.update_task_details(
                                                    &tid_tomorrow,
                                                    None,
                                                    None,
                                                    Some(&d),
                                                    None,
                                                );
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("due-week")
                                            .outline()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(8.0))
                                            .flex_1()
                                            .label("下周")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let d = offset_iso_date(7);
                                                let _ = this.store.update_task_details(
                                                    &tid_week,
                                                    None,
                                                    None,
                                                    Some(&d),
                                                    None,
                                                );
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("due-clear")
                                            .ghost()
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(7.0))
                                            .label("清除")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.store.update_task_details(
                                                    &tid_clear,
                                                    None,
                                                    None,
                                                    Some(""),
                                                    None,
                                                );
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    // 重复周期
                    .child(
                        Button::new("detail-recurrence")
                            .outline()
                            .w_full()
                            .h(px(BTN_H_STANDARD))
                            .px(px(10.0))
                            .icon(t3k_btn_icon("repeat"))
                            .label(format!("重复周期：{}", recurrence_label_zh(cur_rec)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = next_recurrence(cur_rec);
                                let _ = this.store.update_task_details(
                                    &tid_rec,
                                    None,
                                    None,
                                    None,
                                    Some(next),
                                );
                                cx.notify();
                            })),
                    )
                    .child(flat_divider(pal))
                    // 步骤拆解（无盒中套盒）
                    .child(
                        v_flex()
                            .gap(px(7.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(format!("步骤拆解 ({})", task.steps.len())),
                            )
                            .children(task.steps.iter().map(|step| {
                                let tid_st = task.id.clone();
                                let sid_st = step.id.clone();
                                let tid_sd = task.id.clone();
                                let sid_sd = step.id.clone();
                                h_flex()
                                    .gap(px(6.0))
                                    .py(px(2.0))
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .id(SharedString::from(format!("step-{}", step.id)))
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap(px(8.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.store.toggle_step(&tid_st, &sid_st);
                                                cx.notify();
                                            }))
                                            .child(
                                                div()
                                                    .size(px(16.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(99.0))
                                                    .border_1()
                                                    .border_color(if step.completed {
                                                        pal.success
                                                    } else {
                                                        pal.border_strong
                                                    })
                                                    .bg(if step.completed {
                                                        pal.success
                                                    } else {
                                                        gpui_kit::transparent_black()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .when(step.completed, |d| {
                                                        d.child(
                                                            lucide_svg("check", 10.0)
                                                                .text_color(pal.on_accent),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .text_color(if step.completed {
                                                        pal.text_muted
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .when(step.completed, |d| d.line_through())
                                                    .truncate()
                                                    .child(step.title.clone()),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "del-step-{}",
                                                step.id
                                            )))
                                            .size(px(22.0))
                                            .rounded(px(4.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.store.delete_step(&tid_sd, &sid_sd);
                                                cx.notify();
                                            }))
                                            .child(
                                                lucide_svg("x", 12.0).text_color(pal.text_muted),
                                            ),
                                    )
                            }))
                            .child(Input::new(&self.new_step_input)),
                    )
                    .when(!task.attachments.is_empty(), |col| {
                        col.child(flat_divider(pal)).child(
                            v_flex()
                                .gap(px(6.0))
                                .child(
                                    h_flex()
                                        .gap(px(5.0))
                                        .items_center()
                                        .child(paperclip_svg(12.0).text_color(pal.text_muted))
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_muted)
                                                .child(format!(
                                                    "关联附件 ({})",
                                                    task.attachments.len()
                                                )),
                                        ),
                                )
                                .child(
                                    h_flex()
                                        .gap(px(6.0))
                                        .flex_wrap()
                                        .children(task.attachments.iter().map(|att| {
                                            h_flex()
                                                .max_w_full()
                                                .px(px(8.0))
                                                .py(px(4.0))
                                                .rounded(px(R_CONTROL))
                                                .bg(pal.surface_elevated)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(5.5))
                                                .items_center()
                                                .child(
                                                    paperclip_svg(12.0)
                                                        .text_color(pal.text_secondary),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_primary)
                                                        .truncate()
                                                        .child(att.clone()),
                                                )
                                        })),
                                ),
                        )
                    })
                    .child(flat_divider(pal))
                    // 多行备注编辑（自动软换行、可纵向扩展，完整呈现 Microsoft To Do 原始多行备注）
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child("备注"),
                            )
                            .child(Textarea::new(&self.detail_note_input)),
                    )
                    .overflow_y_scrollbar(),
            )
            // 底部删除按钮
            .child(flat_divider(pal))
            .child(
                div().p(px(12.0)).flex_shrink_0().child(
                    Button::new("delete-task")
                        .danger()
                        .outline()
                        .w_full()
                        .h(px(BTN_H_STANDARD))
                        .px(px(12.0))
                        .icon(t3k_btn_icon("trash-2"))
                        .label("删除此任务")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.store.delete_task(&tid_del);
                            this.selected_task_id = None;
                            this.status_notice = Some("已删除任务".into());
                            cx.notify();
                        })),
                ),
            )
    }
}

impl Render for TodoAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let live_search = self.search_input.read(cx).value().to_string();
        if live_search != self.search_query {
            self.search_query = live_search;
        }
        let _ = self.drain_browse_outcome(cx);
        if self.detail_sync_dirty {
            self.detail_sync_dirty = false;
            if let Some(sel_id) = self.selected_task_id.clone() {
                if let Some(task) = self.store.get_task(&sel_id).cloned() {
                    let cur_title = self.detail_title_input.read(cx).value().to_string();
                    if cur_title != task.title {
                        let t = task.title.clone();
                        self.detail_title_input
                            .update(cx, |s, cx| s.set_value(t, window, cx));
                    }
                    let cur_note = self.detail_note_input.read(cx).value().to_string();
                    if cur_note != task.note {
                        let n = task.note.clone();
                        self.detail_note_input
                            .update(cx, |s, cx| s.set_value(n, window, cx));
                    }
                }
            }
        }

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let (active_tasks, done_tasks) = self.query_visible_tasks();
        let active_len = active_tasks.len();
        let done_len = done_tasks.len();
        let total_in_view = active_len + done_len;
        let done_ratio = if total_in_view == 0 {
            0.0f32
        } else {
            (done_len as f32 / total_in_view as f32).clamp(0.0, 1.0)
        };
        let global_counts = self.store.smart_counts();
        let (view_title, view_icon) = self.current_view_meta();
        let selected_task = self
            .selected_task_id
            .as_deref()
            .and_then(|id| self.store.get_task(id).cloned());

        v_flex()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            // 1. 36px 无缝融合顶栏
            .child(
                TitleBar::new().child(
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
                                    div()
                                        .size(px(18.0))
                                        .rounded(px(5.0))
                                        .bg(pal.accent)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            lucide_svg("check", 11.5).text_color(pal.on_accent),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child("Tools3000 To Do"),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    titlebar_clickable(
                                        h_flex()
                                            .id("todo-top-import")
                                            .h(px(BTN_H_COMPACT))
                                            .px(px(9.0))
                                            .rounded(px(R_CONTROL))
                                            .gap(px(5.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .bg(if self.import_panel_open {
                                                pal.control_active
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .border_1()
                                            .border_color(if self.import_panel_open {
                                                pal.border_strong
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .hover(|s| s.bg(pal.wash_strong)),
                                    )
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.open_or_toggle_import_panel(cx);
                                    }))
                                    .child(
                                        lucide_svg("download", 13.5)
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child("导入待办"),
                                    ),
                                )
                                .child(
                                    titlebar_clickable(
                                        div()
                                            .id("todo-toggle-theme")
                                            .size(px(BTN_H_COMPACT))
                                            .rounded(px(R_CONTROL))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong)),
                                    )
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.set_appearance(
                                            !this.dark,
                                            this.accent.clone(),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(
                                        lucide_svg(
                                            if self.dark { "sun" } else { "moon" },
                                            14.0,
                                        )
                                        .text_color(pal.text_secondary),
                                    ),
                                ),
                        ),
                ),
            )
            // 2. Arke 外框 + 216px 融合侧栏 + 嵌入式 paper_surface 主任务纸面 + 可选右侧详情纸面
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_stretch()
                    .overflow_hidden()
                    .child(self.render_sidebar(pal, cx))
                    .child(
                        h_flex()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .items_stretch()
                            .pr(px(4.0))
                            .pb(px(4.0))
                            .gap(px(6.0))
                            .child(
                                paper_surface(pal)
                                    // 极净清爽页头（彻底砍掉大面积彩色渐变 Hero 横幅）
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .flex_shrink_0()
                                            .child(
                                                h_flex()
                                                    .w_full()
                                                    .px(px(20.0))
                                                    .pt(px(16.0))
                                                    .pb(px(12.0))
                                                    .items_center()
                                                    .justify_between()
                                                    .gap(px(12.0))
                                                    .child(
                                                        v_flex()
                                                            .min_w_0()
                                                            .gap(px(3.0))
                                                            .child(
                                                                h_flex()
                                                                    .gap(px(8.0))
                                                                    .items_center()
                                                                    .child(
                                                                        lucide_svg(view_icon, 18.0)
                                                                            .text_color(
                                                                                pal.text_secondary,
                                                                            ),
                                                                    )
                                                                    .child(
                                                                        div()
                                                                            .text_size(px(20.0))
                                                                            .font_weight(
                                                                                FontWeight::SEMIBOLD,
                                                                            )
                                                                            .text_color(
                                                                                pal.text_primary,
                                                                            )
                                                                            .truncate()
                                                                            .child(view_title),
                                                                    ),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.0))
                                                                    .text_color(pal.text_muted)
                                                                    .child(format!(
                                                                        "{} · 进行中 {} 项 · 已完成 {} 项",
                                                                        today_iso_date(),
                                                                        active_len,
                                                                        done_len
                                                                    )),
                                                            ),
                                                    )
                                                    .child(
                                                        h_flex()
                                                            .gap(px(6.0))
                                                            .flex_shrink_0()
                                                            .items_center()
                                                            .when(done_len > 0, |row| {
                                                                row.child(
                                                                    Button::new(
                                                                        "todo-filter-done-btn",
                                                                    )
                                                                    .ghost()
                                                                    .h(px(BTN_H_COMPACT))
                                                                    .px(px(9.0))
                                                                    .icon(t3k_btn_icon(
                                                                        "list-filter",
                                                                    ))
                                                                    .label(if self.show_completed {
                                                                        "隐藏已完成"
                                                                    } else {
                                                                        "显示已完成"
                                                                    })
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            this.show_completed =
                                                                                !this.show_completed;
                                                                            cx.notify();
                                                                        },
                                                                    )),
                                                                )
                                                            })
                                                            .child(
                                                                Button::new("todo-export-md")
                                                                    .outline()
                                                                    .h(px(BTN_H_COMPACT))
                                                                    .px(px(10.0))
                                                                    .icon(t3k_btn_icon("upload"))
                                                                    .label("导出 Markdown")
                                                                    .on_click(cx.listener(
                                                                        |this, _, _, cx| {
                                                                            let md =
                                                                                export_to_markdown(
                                                                                    this.store
                                                                                        .database(),
                                                                                );
                                                                            let path =
                                                                                TodoStore::default_data_dir()
                                                                                    .join(format!(
                                                                                        "todo_export_{}.md",
                                                                                        today_iso_date()
                                                                                    ));
                                                                            if std::fs::write(
                                                                                &path, md,
                                                                            )
                                                                            .is_ok()
                                                                            {
                                                                                this.status_notice =
                                                                                    Some(format!(
                                                                                        "已导出至 {}",
                                                                                        path.display()
                                                                                    ));
                                                                            }
                                                                            cx.notify();
                                                                        },
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            // 极细 2px 完成进度线（零视觉噪音）
                                            .when(total_in_view > 0, |hdr| {
                                                hdr.child(
                                                    div()
                                                        .w_full()
                                                        .h(px(2.0))
                                                        .bg(pal.divider)
                                                        .child(
                                                            div()
                                                                .h_full()
                                                                .w(gpui_kit::relative(done_ratio))
                                                                .bg(pal.accent),
                                                        ),
                                                )
                                            })
                                            .when(total_in_view == 0, |hdr| {
                                                hdr.child(flat_divider(pal))
                                            }),
                                    )
                                    // Microsoft To Do 导入内嵌面板（完整保留四格式/双通道导入）
                                    .when(self.import_panel_open, |col| {
                                        col.child(self.render_import_panel(pal, cx))
                                    })
                                    // 扁平快捷添加任务栏（无盒中套盒）
                                    .child(
                                        h_flex()
                                            .w_full()
                                            .flex_shrink_0()
                                            .px(px(18.0))
                                            .py(px(7.0))
                                            .gap(px(9.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("plus", 15.5)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    Input::new(&self.new_task_input)
                                                        .appearance(false),
                                                ),
                                            )
                                            .child(
                                                Button::new("todo-quick-add")
                                                    .outline()
                                                    .h(px(BTN_H_COMPACT))
                                                    .px(px(11.0))
                                                    .label("添加")
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        let raw = this
                                                            .new_task_input
                                                            .read(cx)
                                                            .value()
                                                            .trim()
                                                            .to_string();
                                                        if raw.is_empty() {
                                                            this.status_notice =
                                                                Some("请先输入任务标题".into());
                                                            this.new_task_input.update(
                                                                cx,
                                                                |s, cx| s.focus(window, cx),
                                                            );
                                                            cx.notify();
                                                        } else {
                                                            this.add_new_task(&raw);
                                                            this.new_task_input.update(
                                                                cx,
                                                                |s, cx| s.set_value("", window, cx),
                                                            );
                                                            cx.notify();
                                                        }
                                                    })),
                                            ),
                                    )
                                    .child(flat_divider(pal))
                                    // 扁平任务列表（1px flat_divider 分隔）
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_h_0()
                                            .w_full()
                                            .when(active_len == 0 && done_len == 0, |col| {
                                                col.child(
                                                    v_flex()
                                                        .flex_1()
                                                        .items_center()
                                                        .justify_center()
                                                        .py(px(48.0))
                                                        .gap(px(10.0))
                                                        .child(
                                                            div()
                                                                .size(px(40.0))
                                                                .rounded(px(R_CARD))
                                                                .bg(pal.surface_elevated)
                                                                .border_1()
                                                                .border_color(pal.border_hairline)
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .child(
                                                                    lucide_svg(
                                                                        "square-check",
                                                                        19.0,
                                                                    )
                                                                    .text_color(pal.text_muted),
                                                                ),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(14.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_primary)
                                                                .child("当前清单一片清净"),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .text_color(pal.text_muted)
                                                                .child("在上方输入任务名称并按回车，支持 #标签 自动归类"),
                                                        ),
                                                )
                                            })
                                            .children(active_tasks.iter().enumerate().map(
                                                |(idx, t)| {
                                                    let show_div = idx + 1 < active_len;
                                                    self.render_task_row(t, show_div, pal, cx)
                                                },
                                            ))
                                            .when(done_len > 0, |col| {
                                                col.child(
                                                    h_flex()
                                                        .id("toggle-done-sec")
                                                        .w_full()
                                                        .px(px(18.0))
                                                        .pt(px(12.0))
                                                        .pb(px(6.0))
                                                        .gap(px(6.0))
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.show_completed =
                                                                !this.show_completed;
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            lucide_svg(
                                                                if self.show_completed {
                                                                    "chevron-down"
                                                                } else {
                                                                    "chevron-right"
                                                                },
                                                                13.5,
                                                            )
                                                            .text_color(pal.text_muted),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(12.0))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_muted)
                                                                .child(format!(
                                                                    "已完成 ({done_len})"
                                                                )),
                                                        ),
                                                )
                                                .when(self.show_completed, |c2| {
                                                    c2.children(done_tasks.iter().enumerate().map(
                                                        |(idx, t)| {
                                                            let show_div = idx + 1 < done_len;
                                                            self.render_task_row(
                                                                t, show_div, pal, cx,
                                                            )
                                                        },
                                                    ))
                                                })
                                            })
                                            .overflow_y_scrollbar(),
                                    ),
                            )
                            .when_some(selected_task, |row, task| {
                                row.child(self.render_detail_pane(&task, pal, cx))
                            }),
                    ),
            )
            // 3. 底部 24px 极细状态栏（SQLite WAL 同步状态 + 待办统计 + Microsoft To Do 导入提示）
            .child(
                desktop_status_bar(pal)
                    .child(
                        h_flex()
                            .gap(px(6.0))
                            .items_center()
                            .min_w_0()
                            .overflow_hidden()
                            .child(div().size(px(6.0)).rounded(px(99.0)).bg(pal.success))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .truncate()
                                    .child(if let Some(msg) = &self.status_notice {
                                        msg.clone()
                                    } else {
                                        format!(
                                            "SQLite WAL 本地已同步 · 待办 {} 项 · 已完成 {} 项",
                                            global_counts.all_active, global_counts.completed
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(11.0))
                            .text_color(pal.text_muted)
                            .child("支持从 Microsoft To Do 导入（本机数据库 / JSON / CSV / Markdown）"),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recurrence_labels_are_natural_chinese() {
        assert_eq!(recurrence_label_zh(RecurrenceRule::None), "不重复");
        assert_eq!(recurrence_label_zh(RecurrenceRule::Daily), "每天");
        assert_eq!(recurrence_label_zh(RecurrenceRule::Weekdays), "工作日");
        assert_eq!(recurrence_label_zh(RecurrenceRule::Weekly), "每周");
        assert_eq!(recurrence_label_zh(RecurrenceRule::Monthly), "每月");
    }
}
