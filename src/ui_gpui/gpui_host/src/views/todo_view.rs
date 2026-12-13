// ─────────────────────────────────────────────────────────────────────────────
// todo_view.rs — Tools3000 To Do (Things 3 × Microsoft To Do 旗舰三栏任务工作台)
//
// 视觉与体验基准：
//   - 克制静谧单色官方 Lucide 图标体系 + 统一人体工学按钮高度 (30px / 34px / 36px)；
//   - 彻底告别压扁控件：全员移除超小按钮规格，输入框回归 Medium/Large 黄金比例；
//   - 双通道「从 Microsoft To Do 导入」：本机 UWP 客户端 SQLite 一键探测导入 + 通用文件导入；
//   - 完整保留 TodoStore WAL 持久化 CRUD、子步骤、截止日、我的一天、星标、重复周期与导出 Markdown。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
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
    animated_page_enter, brand_logo_badge, elevated_card, friendly_backend_error,
    gradient_hero_card, header_icon_badge, mono_nav_icon, pill_shadows, BTN_H_COMFORT,
    BTN_H_COMPACT, BTN_H_STANDARD,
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
    detail_note_input: Entity<InputState>,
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
        let detail_note_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("记录灵感、链接或执行细节..."));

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
                if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    let note = state.read(cx).value().to_string();
                    if let Some(tid) = this.selected_task_id.clone() {
                        let _ = this
                            .store
                            .update_task_details(&tid, None, Some(&note), None, None);
                        cx.notify();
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
                self.status_notice = Some(format!(
                    "已导入 {} 个清单、{} 项任务（跳过 {} 项重复）",
                    summary.lists_imported, summary.tasks_imported, summary.skipped_duplicates
                ));
                self.last_import_summary = Some(summary);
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
                        self.status_notice = Some(format!(
                            "已从文件导入 {} 个清单、{} 项任务（跳过 {} 项重复）",
                            summary.lists_imported,
                            summary.tasks_imported,
                            summary.skipped_duplicates
                        ));
                        self.last_import_summary = Some(summary);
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
            LIST_PLANNED => ("计划内".into(), "calendar"),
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
            .p(px(16.0))
            .gap(px(14.0))
            // 卡片标题栏
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        h_flex()
                            .gap(px(10.0))
                            .items_center()
                            .child(header_icon_badge("download", pal, 34.0, 17.0))
                            .child(
                                v_flex()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(14.5))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(pal.text_primary)
                                            .child("从 Microsoft To Do 导入"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(pal.text_secondary)
                                            .child("无损迁移清单、任务、截止日、重要星标与子步骤，自动去重"),
                                    ),
                            ),
                    )
                    .child(
                        Button::new("close-import-panel")
                            .ghost()
                            .h(px(BTN_H_COMPACT))
                            .px(px(8.0))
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
                    .p(px(12.0))
                    .rounded(px(11.0))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(10.0))
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("hard-drive", 15.0).text_color(pal.accent))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("通道 1 · 本机客户端一键导入"),
                                    ),
                            )
                            .child(
                                Button::new("ms-todo-rescan")
                                    .outline()
                                    .h(px(BTN_H_COMPACT))
                                    .px(px(10.0))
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
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(8.0))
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
                            .p(px(10.0))
                            .rounded(px(9.0))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .overflow_hidden()
                                    .gap(px(2.0))
                                    .child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .truncate()
                                                    .child(hint),
                                            )
                                            .child(
                                                div()
                                                    .px(px(7.0))
                                                    .py(px(1.5))
                                                    .rounded(px(99.0))
                                                    .bg(pal.accent_soft)
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.accent)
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
                                    .h(px(BTN_H_STANDARD))
                                    .px(px(14.0))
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
                    .p(px(12.0))
                    .rounded(px(11.0))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .gap(px(2.0))
                            .child(
                                h_flex()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(lucide_svg("folder-open", 15.0).text_color(pal.accent))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child("通道 2 · 通用导出文件导入"),
                                    ),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(pal.text_secondary)
                                    .child("支持 Microsoft To Do / Graph JSON、CSV、Markdown 清单与 SQLite 数据库文件"),
                            ),
                    )
                    .child(if self.browsing_import_file {
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .px(px(12.0))
                            .h(px(BTN_H_STANDARD))
                            .rounded(px(9.0))
                            .bg(pal.accent_soft)
                            .child(Spinner::new().color(pal.accent))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent)
                                    .child("等待选择文件..."),
                            )
                            .into_any_element()
                    } else {
                        Button::new("todo-browse-import-file")
                            .outline()
                            .h(px(BTN_H_STANDARD))
                            .px(px(14.0))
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
                        .p(px(10.0))
                        .rounded(px(9.0))
                        .bg(hex_alpha(0xE11D48, if pal.dark { 0x22 } else { 0x12 }))
                        .border_1()
                        .border_color(hex_alpha(0xE11D48, if pal.dark { 0x55 } else { 0x42 }))
                        .gap(px(8.0))
                        .items_center()
                        .child(lucide_svg("circle-alert", 15.0).text_color(pal.danger))
                        .child(
                            div()
                                .text_size(px(12.5))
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
                        .p(px(12.0))
                        .rounded(px(10.0))
                        .bg(hex_alpha(0x10B981, if pal.dark { 0x20 } else { 0x12 }))
                        .border_1()
                        .border_color(hex_alpha(0x10B981, if pal.dark { 0x55 } else { 0x42 }))
                        .gap(px(8.0))
                        .child(
                            h_flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    h_flex()
                                        .gap(px(7.0))
                                        .items_center()
                                        .child(lucide_svg("check", 15.0).text_color(pal.success))
                                        .child(
                                            div()
                                                .text_size(px(13.0))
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
                                .gap(px(8.0))
                                .flex_wrap()
                                .children(
                                    [
                                        format!("新增清单 {}", sum.lists_imported),
                                        format!("新增任务 {}", sum.tasks_imported),
                                        format!("新增子步骤 {}", sum.steps_imported),
                                        format!("跳过重复 {}", sum.skipped_duplicates),
                                    ]
                                    .into_iter()
                                    .map(|stat| {
                                        div()
                                            .px(px(9.0))
                                            .py(px(3.5))
                                            .rounded(px(99.0))
                                            .bg(pal.surface_bg)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .text_size(px(12.0))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(stat)
                                    }),
                                ),
                        )
                        .when(warning_count > 0 && self.import_warnings_expanded, |inner| {
                            inner.child(
                                v_flex()
                                    .p(px(8.0))
                                    .rounded(px(8.0))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(4.0))
                                    .children(sum.warnings.into_iter().map(|w| {
                                        div()
                                            .text_size(px(12.0))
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
            (LIST_PLANNED, "计划内", "calendar", counts.planned),
            (LIST_ALL, "全部任务", "layout-grid", counts.all_active),
            (LIST_TASKS, "收集箱", "layers", counts.tasks_inbox),
            (LIST_COMPLETED, "已完成", "square-check", counts.completed),
        ];
        let custom_lists = self.store.database().lists.clone();

        v_flex()
            .w(px(262.0))
            .h_full()
            .bg(pal.sidebar_bg)
            .border_r_1()
            .border_color(pal.border_hairline)
            .p(px(14.0))
            .gap(px(12.0))
            // 搜索框（Medium 默认高度，舒展饱满）
            .child(
                h_flex()
                    .items_center()
                    .gap(px(7.0))
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(10.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .child(lucide_svg("search", 15.0).text_color(pal.text_muted))
                    .child(
                        div().flex_1().child(
                            Input::new(&self.search_input)
                                .appearance(false)
                                .cleanable(true),
                        ),
                    ),
            )
            // 智能清单 + 自定义清单滚动列表
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(4.0))
                    .children(smart_items.iter().map(|(id, label, icon_name, count)| {
                        let active = self.active_view == *id && self.search_query.trim().is_empty();
                        let id_str = (*id).to_string();
                        h_flex()
                            .id(SharedString::from(format!("smart-{id}")))
                            .relative()
                            .h(px(38.0))
                            .px(px(10.0))
                            .rounded(px(10.0))
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .bg(if active {
                                pal.surface_bg
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .border_1()
                            .border_color(if active {
                                pal.border_subtle
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .when(active, |el| el.shadow(pill_shadows(pal.dark)))
                            .hover(|s| {
                                s.bg(if active {
                                    pal.surface_bg
                                } else {
                                    pal.surface_hover
                                })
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
                                        .bottom(px(8.0))
                                        .w(px(3.0))
                                        .rounded(px(99.0))
                                        .bg(pal.accent),
                                )
                            })
                            .child(
                                h_flex()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(mono_nav_icon(icon_name, active, pal, 16.0))
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            })
                                            .text_color(if active {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            })
                                            .child(*label),
                                    ),
                            )
                            .when(*count > 0, |el| {
                                el.child(
                                    div()
                                        .px(px(8.0))
                                        .py(px(1.5))
                                        .rounded(px(99.0))
                                        .bg(if active {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_elevated
                                        })
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if active {
                                            pal.accent
                                        } else {
                                            pal.text_muted
                                        })
                                        .child(count.to_string()),
                                )
                            })
                    }))
                    .child(div().my(px(8.0)).h(px(1.0)).w_full().bg(pal.border_hairline))
                    .child(
                        div()
                            .px(px(8.0))
                            .pb(px(4.0))
                            .text_size(px(12.0))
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
                            .h(px(38.0))
                            .px(px(10.0))
                            .rounded(px(10.0))
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .bg(if active {
                                pal.surface_bg
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .when(active, |el| el.shadow(pill_shadows(pal.dark)))
                            .hover(|s| {
                                s.bg(if active {
                                    pal.surface_bg
                                } else {
                                    pal.surface_hover
                                })
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.active_view = lid_open.clone();
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .flex_1()
                                    .overflow_hidden()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(mono_nav_icon("folder", active, pal, 15.5))
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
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
                                Button::new(SharedString::from(format!("del-list-{}", list.id)))
                                    .ghost()
                                    .h(px(BTN_H_COMPACT))
                                    .px(px(7.0))
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        let _ = this.store.delete_list(&lid_del);
                                        if this.active_view == lid_del {
                                            this.active_view = LIST_MY_DAY.to_string();
                                        }
                                        cx.notify();
                                    })),
                            )
                    }))
                    .overflow_y_scrollbar(),
            )
            // 底部：从 Microsoft To Do 导入 + 新建清单输入栏
            .child(
                v_flex()
                    .gap(px(8.0))
                    .child(
                        Button::new("sidebar-ms-todo-import")
                            .when(self.import_panel_open, |b| b.primary())
                            .when(!self.import_panel_open, |b| b.outline())
                            .w_full()
                            .h(px(BTN_H_STANDARD))
                            .px(px(12.0))
                            .icon(t3k_btn_icon("download"))
                            .label("从 Microsoft To Do 导入")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_or_toggle_import_panel(cx);
                            })),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap(px(7.0))
                            .px(px(10.0))
                            .py(px(3.0))
                            .rounded(px(10.0))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(lucide_svg("plus", 15.0).text_color(pal.accent))
                            .child(
                                div()
                                    .flex_1()
                                    .child(Input::new(&self.new_list_input).appearance(false)),
                            ),
                    ),
            )
    }

    fn render_task_row(
        &self,
        task: &TodoTask,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.selected_task_id.as_deref() == Some(task.id.as_str());
        let tid_select = task.id.clone();
        let tid_toggle = task.id.clone();
        let tid_star = task.id.clone();
        let steps_total = task.steps.len();
        let steps_done = task.steps.iter().filter(|s| s.completed).count();
        let has_recurrence = task.recurrence != RecurrenceRule::None;

        h_flex()
            .id(SharedString::from(format!("task-{}", task.id)))
            .px(px(14.0))
            .py(px(11.0))
            .rounded(px(12.0))
            .bg(if selected {
                pal.accent_soft
            } else {
                pal.surface_bg
            })
            .border_1()
            .border_color(if selected {
                pal.accent_border
            } else if pal.dark {
                pal.border_subtle
            } else {
                pal.border_hairline
            })
            .shadow(pill_shadows(pal.dark))
            .hover(|s| {
                s.bg(if selected {
                    pal.accent_soft
                } else {
                    pal.surface_elevated
                })
            })
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_task(&tid_select, window, cx);
            }))
            .child(
                div()
                    .id(SharedString::from(format!("chk-{}", task.id)))
                    .size(px(22.0))
                    .rounded(px(99.0))
                    .border_2()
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
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.store.toggle_completed(&tid_toggle);
                        cx.notify();
                    }))
                    .when(task.completed, |d| {
                        d.child(lucide_svg("check", 12.5).text_color(pal.on_accent))
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .overflow_hidden()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if task.completed {
                                pal.text_muted
                            } else {
                                pal.text_primary
                            })
                            .when(task.completed, |d| d.line_through())
                            .child(task.title.clone()),
                    )
                    .when(
                        !task.due_date.is_empty()
                            || steps_total > 0
                            || !task.tags.is_empty()
                            || task.in_my_day
                            || has_recurrence,
                        |col| {
                            col.child(
                                h_flex()
                                    .gap(px(7.0))
                                    .flex_wrap()
                                    .items_center()
                                    .when(
                                        task.in_my_day && self.active_view != LIST_MY_DAY,
                                        |row| {
                                            row.child(
                                                div()
                                                    .px(px(7.0))
                                                    .py(px(1.5))
                                                    .rounded(px(5.0))
                                                    .bg(hex_alpha(
                                                        0xD97706,
                                                        if pal.dark { 0x26 } else { 0x16 },
                                                    ))
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.warning)
                                                    .child("我的一天"),
                                            )
                                        },
                                    )
                                    .when(!task.due_date.is_empty(), |row| {
                                        row.child(
                                            h_flex()
                                                .gap(px(4.0))
                                                .items_center()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded(px(5.0))
                                                .bg(pal.surface_elevated)
                                                .child(
                                                    lucide_svg("calendar", 11.5)
                                                        .text_color(pal.accent),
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
                                                .gap(px(4.0))
                                                .items_center()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded(px(5.0))
                                                .bg(pal.surface_elevated)
                                                .child(
                                                    lucide_svg("repeat", 11.5)
                                                        .text_color(pal.text_muted),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(pal.text_secondary)
                                                        .child(recurrence_label_zh(
                                                            task.recurrence,
                                                        )),
                                                ),
                                        )
                                    })
                                    .when(steps_total > 0, |row| {
                                        row.child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded(px(5.0))
                                                .bg(pal.surface_elevated)
                                                .text_size(px(11.5))
                                                .text_color(pal.text_secondary)
                                                .child(format!("步骤 {steps_done}/{steps_total}")),
                                        )
                                    })
                                    .children(task.tags.iter().map(|tag| {
                                        div()
                                            .px(px(7.0))
                                            .py(px(1.5))
                                            .rounded(px(99.0))
                                            .bg(pal.accent_soft)
                                            .text_size(px(11.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.accent)
                                            .child(format!("#{tag}"))
                                    })),
                            )
                        },
                    ),
            )
            .child(
                div()
                    .id(SharedString::from(format!("star-{}", task.id)))
                    .h(px(BTN_H_COMPACT))
                    .w(px(BTN_H_COMPACT))
                    .rounded(px(8.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .bg(if task.important {
                        hex_alpha(0xD97706, if pal.dark { 0x26 } else { 0x16 })
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .hover(|s| s.bg(pal.surface_hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.store.toggle_important(&tid_star);
                        cx.notify();
                    }))
                    .child(lucide_svg("star", 15.5).text_color(if task.important {
                        pal.warning
                    } else {
                        pal.text_muted
                    })),
            )
    }

    fn render_detail_pane(
        &self,
        task: &TodoTask,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tid_myday = task.id.clone();
        let tid_today = task.id.clone();
        let tid_tomorrow = task.id.clone();
        let tid_week = task.id.clone();
        let tid_clear = task.id.clone();
        let tid_rec = task.id.clone();
        let tid_del = task.id.clone();
        let cur_rec = task.recurrence;

        v_flex()
            .w(px(344.0))
            .h_full()
            .bg(pal.sidebar_bg)
            .border_l_1()
            .border_color(pal.border_hairline)
            .p(px(18.0))
            .gap(px(14.0))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::BOLD)
                            .child("任务详情"),
                    )
                    .child(
                        Button::new("close-detail")
                            .ghost()
                            .h(px(BTN_H_COMPACT))
                            .px(px(8.0))
                            .icon(t3k_btn_icon("x"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.selected_task_id = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(12.0))
                    .child(
                        elevated_card(pal)
                            .p(px(6.0))
                            .child(Input::new(&self.detail_title_input).appearance(false)),
                    )
                    .child(
                        Button::new("detail-myday")
                            .when(task.in_my_day, |b| b.primary())
                            .when(!task.in_my_day, |b| b.outline())
                            .w_full()
                            .h(px(BTN_H_STANDARD))
                            .px(px(12.0))
                            .icon(t3k_btn_icon("sun"))
                            .label(if task.in_my_day {
                                "已加入「我的一天」"
                            } else {
                                "添加到「我的一天」"
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.store.toggle_my_day(&tid_myday);
                                cx.notify();
                            })),
                    )
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(if task.due_date.is_empty() {
                                        "截止日期".to_string()
                                    } else {
                                        format!("截止日期（{}）", task.due_date)
                                    }),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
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
                                            .px(px(8.0))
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
                    .child(
                        Button::new("detail-recurrence")
                            .outline()
                            .w_full()
                            .h(px(BTN_H_STANDARD))
                            .px(px(12.0))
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
                    .child(
                        elevated_card(pal)
                            .p(px(12.0))
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(format!("子步骤 ({})", task.steps.len())),
                            )
                            .children(task.steps.iter().map(|step| {
                                let tid_st = task.id.clone();
                                let sid_st = step.id.clone();
                                let tid_sd = task.id.clone();
                                let sid_sd = step.id.clone();
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .id(SharedString::from(format!("step-{}", step.id)))
                                            .flex_1()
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
                                                    .size(px(17.0))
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
                                                            lucide_svg("check", 10.5)
                                                                .text_color(pal.on_accent),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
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
                                        Button::new(SharedString::from(format!(
                                            "del-step-{}",
                                            step.id
                                        )))
                                        .ghost()
                                        .h(px(BTN_H_COMPACT))
                                        .px(px(7.0))
                                        .icon(t3k_btn_icon("x"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let _ = this.store.delete_step(&tid_sd, &sid_sd);
                                            cx.notify();
                                        })),
                                    )
                            }))
                            .child(Input::new(&self.new_step_input)),
                    )
                    .child(
                        elevated_card(pal)
                            .p(px(12.0))
                            .gap(px(6.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child("备注"),
                            )
                            .child(Input::new(&self.detail_note_input)),
                    )
                    .overflow_y_scrollbar(),
            )
            .child(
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
            )
    }
}

impl Render for TodoAppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let live_search = self.search_input.read(cx).value().to_string();
        if live_search != self.search_query {
            self.search_query = live_search;
        }
        let _ = self.drain_browse_outcome(cx);

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let (active_tasks, done_tasks) = self.query_visible_tasks();
        let total_in_view = active_tasks.len() + done_tasks.len();
        let done_ratio = if total_in_view == 0 {
            0.0f32
        } else {
            (done_tasks.len() as f32 / total_in_view as f32).clamp(0.0, 1.0)
        };
        let (view_title, view_icon) = self.current_view_meta();
        let selected_task = self
            .selected_task_id
            .as_deref()
            .and_then(|id| self.store.get_task(id).cloned());

        v_flex()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            // 1. 极净品牌顶栏（全部采用 BTN_H_COMPACT 30px 饱满控件）
            .child(
                TitleBar::new().child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .pr(px(8.0))
                        .child(
                            h_flex()
                                .gap(px(9.0))
                                .items_center()
                                .child(brand_logo_badge(pal, "✓", 22.0))
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(FontWeight::BOLD)
                                        .child("Tools3000 To Do"),
                                ),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    Button::new("todo-top-import")
                                        .when(self.import_panel_open, |b| b.primary())
                                        .when(!self.import_panel_open, |b| b.ghost())
                                        .h(px(BTN_H_COMPACT))
                                        .px(px(10.0))
                                        .icon(t3k_btn_icon("download"))
                                        .label("导入待办")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.open_or_toggle_import_panel(cx);
                                        })),
                                )
                                .child(
                                    Button::new("todo-toggle-theme")
                                        .ghost()
                                        .h(px(BTN_H_COMPACT))
                                        .px(px(10.0))
                                        .icon(t3k_btn_icon(if self.dark { "sun" } else { "moon" }))
                                        .label(if self.dark { "深色" } else { "浅色" })
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.set_appearance(
                                                !this.dark,
                                                this.accent.clone(),
                                                window,
                                                cx,
                                            );
                                        })),
                                ),
                        ),
                ),
            )
            // 2. 三栏主舞台
            .child(
                h_flex()
                    .flex_1()
                    .w_full()
                    .overflow_hidden()
                    .child(self.render_sidebar(pal, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .h_full()
                            .px(px(26.0))
                            .py(px(20.0))
                            .gap(px(14.0))
                            // GPU 渐变氛围 Hero 页头
                            .child(
                                gradient_hero_card(pal)
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .gap(px(12.0))
                                            .child(
                                                h_flex()
                                                    .gap(px(14.0))
                                                    .items_center()
                                                    .child(header_icon_badge(
                                                        view_icon, pal, 46.0, 22.0,
                                                    ))
                                                    .child(
                                                        v_flex()
                                                            .gap(px(3.0))
                                                            .child(
                                                                div()
                                                                    .text_size(px(24.0))
                                                                    .font_weight(FontWeight::BOLD)
                                                                    .child(view_title),
                                                            )
                                                            .child(
                                                                div()
                                                                    .text_size(px(12.5))
                                                                    .text_color(pal.text_secondary)
                                                                    .child(format!(
                                                                        "{} · 进行中 {} 项 · 已完成 {} 项",
                                                                        today_iso_date(),
                                                                        active_tasks.len(),
                                                                        done_tasks.len()
                                                                    )),
                                                            ),
                                                    ),
                                            )
                                            .child(
                                                Button::new("todo-export-md")
                                                    .outline()
                                                    .h(px(BTN_H_STANDARD))
                                                    .px(px(14.0))
                                                    .icon(t3k_btn_icon("upload"))
                                                    .label("导出 Markdown")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let md = export_to_markdown(
                                                            this.store.database(),
                                                        );
                                                        let path = TodoStore::default_data_dir()
                                                            .join(format!(
                                                                "todo_export_{}.md",
                                                                today_iso_date()
                                                            ));
                                                        if std::fs::write(&path, md).is_ok() {
                                                            this.status_notice = Some(format!(
                                                                "已导出至 {}",
                                                                path.display()
                                                            ));
                                                        }
                                                        cx.notify();
                                                    })),
                                            ),
                                    )
                                    .when(total_in_view > 0, |hero| {
                                        hero.child(
                                            h_flex()
                                                .mt(px(14.0))
                                                .gap(px(10.0))
                                                .items_center()
                                                .child(
                                                    div()
                                                        .flex_1()
                                                        .h(px(6.0))
                                                        .rounded(px(99.0))
                                                        .bg(pal.surface_elevated)
                                                        .overflow_hidden()
                                                        .child(
                                                            div()
                                                                .h_full()
                                                                .w(gpui_kit::relative(done_ratio))
                                                                .rounded(px(99.0))
                                                                .bg(pal.accent),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.accent)
                                                        .child(format!(
                                                            "{}%",
                                                            (done_ratio * 100.0).round() as u32
                                                        )),
                                                ),
                                        )
                                    }),
                            )
                            // Microsoft To Do 双通道导入内嵌面板
                            .when(self.import_panel_open, |col| {
                                col.child(self.render_import_panel(pal, cx))
                            })
                            // 浮起投影的快捷创建任务栏（按钮与输入框 36px 齐高协调）
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .px(px(14.0))
                                    .py(px(7.0))
                                    .rounded(px(14.0))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(if pal.dark {
                                        pal.border_subtle
                                    } else {
                                        pal.border_hairline
                                    })
                                    .shadow(pill_shadows(pal.dark))
                                    .child(lucide_svg("plus", 18.0).text_color(pal.accent))
                                    .child(
                                        div().flex_1().child(
                                            Input::new(&self.new_task_input)
                                                .appearance(false)
                                                .large(),
                                        ),
                                    )
                                    .child(
                                        Button::new("todo-quick-add")
                                            .primary()
                                            .h(px(BTN_H_COMFORT))
                                            .px(px(16.0))
                                            .label("添加任务")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let raw = this
                                                    .new_task_input
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if !raw.is_empty() {
                                                    this.add_new_task(&raw);
                                                    this.new_task_input.update(cx, |s, cx| {
                                                        s.set_value("", window, cx)
                                                    });
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            )
                            .when_some(self.status_notice.clone(), |col, msg| {
                                col.child(
                                    div()
                                        .px(px(14.0))
                                        .py(px(8.0))
                                        .rounded(px(10.0))
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent_border)
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.accent)
                                        .child(msg),
                                )
                            })
                            // 任务卡片流
                            .child(
                                v_flex()
                                    .flex_1()
                                    .gap(px(8.0))
                                    .when(active_tasks.is_empty() && done_tasks.is_empty(), |col| {
                                        col.child(
                                            v_flex()
                                                .flex_1()
                                                .items_center()
                                                .justify_center()
                                                .py(px(48.0))
                                                .gap(px(12.0))
                                                .child(header_icon_badge(
                                                    "square-check",
                                                    pal,
                                                    54.0,
                                                    26.0,
                                                ))
                                                .child(
                                                    div()
                                                        .text_size(px(15.0))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_primary)
                                                        .child("当前清单一片清净"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(13.0))
                                                        .text_color(pal.text_muted)
                                                        .child("在上方输入任务名称并按回车，支持 #标签 自动归类"),
                                                ),
                                        )
                                    })
                                    .children(
                                        active_tasks
                                            .iter()
                                            .map(|t| self.render_task_row(t, pal, cx)),
                                    )
                                    .when(!done_tasks.is_empty(), |col| {
                                        col.child(
                                            h_flex()
                                                .id("toggle-done-sec")
                                                .mt(px(8.0))
                                                .gap(px(6.0))
                                                .items_center()
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.show_completed = !this.show_completed;
                                                    cx.notify();
                                                }))
                                                .child(
                                                    lucide_svg(
                                                        if self.show_completed {
                                                            "chevron-down"
                                                        } else {
                                                            "chevron-right"
                                                        },
                                                        14.0,
                                                    )
                                                    .text_color(pal.text_muted),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_muted)
                                                        .child(format!(
                                                            "已完成 ({})",
                                                            done_tasks.len()
                                                        )),
                                                ),
                                        )
                                        .when(self.show_completed, |c2| {
                                            c2.children(
                                                done_tasks
                                                    .iter()
                                                    .map(|t| self.render_task_row(t, pal, cx)),
                                            )
                                        })
                                    })
                                    .overflow_y_scrollbar(),
                            ),
                    )
                    .when_some(selected_task, |row, task| {
                        row.child(self.render_detail_pane(&task, pal, cx))
                    }),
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
