// ─────────────────────────────────────────────────────────────────────────────
// todo_view.rs — Tools3000 To Do（GPUI 0.3.0 + GPUI Kit 世界级三栏桌面待办应用）
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex, Icon, IconName, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use tools3000_todo_engine::{
    export_to_markdown, offset_iso_date, today_iso_date, QuickAddParams, RecurrenceRule,
    TodoStore, TodoTask, LIST_ALL, LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED,
    LIST_TASKS,
};

use crate::theme_bridge::{apply_gpui_theme, GpuiPalette};

fn recurrence_label_zh(r: RecurrenceRule) -> &'static str {
    match r {
        RecurrenceRule::None => "不重复",
        RecurrenceRule::Daily => "每天",
        RecurrenceRule::Weekdays => "每个工作日",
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

pub struct TodoAppView {
    store: TodoStore,
    dark: bool,
    accent: String,
    active_view: String,
    search_query: String,
    selected_task_id: Option<String>,
    show_completed: bool,
    status_notice: Option<String>,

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
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索待办、备注或 #标签..."));
        let new_task_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("添加新任务（支持 #标签，按回车秒创建）...")
        });
        let new_list_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("新建清单，回车确认..."));
        let new_step_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("添加子步骤，回车确认..."));
        let detail_title_input = cx.new(|cx| InputState::new(window, cx).placeholder("任务标题"));
        let detail_note_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("添加备注说明..."));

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

    fn current_view_title(&self) -> String {
        if !self.search_query.trim().is_empty() {
            return format!("搜索结果：{}", self.search_query.trim());
        }
        match self.active_view.as_str() {
            LIST_MY_DAY => "我的一天".into(),
            LIST_IMPORTANT => "重要".into(),
            LIST_PLANNED => "计划内".into(),
            LIST_ALL => "全部任务".into(),
            LIST_TASKS => "任务".into(),
            LIST_COMPLETED => "已完成".into(),
            custom_id => self
                .store
                .database()
                .lists
                .iter()
                .find(|l| l.id == custom_id)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| "任务".into()),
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

    fn render_sidebar(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let counts = self.store.smart_counts();
        let smart_items: &[(&str, &str, IconName, usize)] = &[
            (LIST_MY_DAY, "我的一天", IconName::Sun, counts.my_day),
            (LIST_IMPORTANT, "重要", IconName::Star, counts.important),
            (LIST_PLANNED, "计划内", IconName::Calendar, counts.planned),
            (LIST_ALL, "全部任务", IconName::LayoutDashboard, counts.all_active),
            (LIST_TASKS, "任务", IconName::Inbox, counts.tasks_inbox),
            (LIST_COMPLETED, "已完成", IconName::Check, counts.completed),
        ];

        let custom_lists = self.store.database().lists.clone();

        v_flex()
            .w(px(244.0))
            .h_full()
            .bg(pal.sidebar_bg)
            .border_r_1()
            .border_color(pal.border_subtle)
            .p(px(12.0))
            .gap(px(10.0))
            .child(div().child(Input::new(&self.search_input).cleanable(true).small()))
            .child(
                v_flex()
                    .gap(px(3.0))
                    .children(smart_items.iter().map(|(id, label, icon, cnt)| {
                        let id_str = (*id).to_string();
                        let active = self.active_view == *id && self.search_query.trim().is_empty();
                        h_flex()
                            .id(SharedString::from(format!("smart-{id}")))
                            .h(px(36.0))
                            .px(px(10.0))
                            .rounded(px(8.0))
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .bg(if active {
                                pal.accent_soft
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .border_1()
                            .border_color(if active {
                                pal.accent_border
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| s.bg(if active { pal.accent_soft } else { pal.surface_hover }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.active_view = id_str.clone();
                                this.status_notice = None;
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .gap(px(9.0))
                                    .items_center()
                                    .child(
                                        Icon::new(icon.clone())
                                            .size(px(15.0))
                                            .text_color(if active {
                                                pal.accent
                                            } else {
                                                pal.text_secondary
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.5))
                                            .font_weight(if active {
                                                gpui_kit::FontWeight::SEMIBOLD
                                            } else {
                                                gpui_kit::FontWeight::MEDIUM
                                            })
                                            .text_color(if active {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            })
                                            .child(*label),
                                    ),
                            )
                            .when(*cnt > 0, |row| {
                                row.child(
                                    div()
                                        .px(px(7.0))
                                        .py(px(1.5))
                                        .rounded(px(99.0))
                                        .bg(if active { pal.accent } else { pal.surface_elevated })
                                        .text_size(px(12.0))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .text_color(if active {
                                            pal.on_accent
                                        } else {
                                            pal.text_secondary
                                        })
                                        .child(cnt.to_string()),
                                )
                            })
                    })),
            )
            .child(div().h(px(1.0)).w_full().bg(pal.border_subtle).my(px(2.0)))
            .child(
                div()
                    .px(px(6.0))
                    .text_size(px(12.0))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child("自定义清单"),
            )
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(3.0))
                    .children(custom_lists.into_iter().map(|list| {
                        let lid = list.id.clone();
                        let lid_del = list.id.clone();
                        let cnt = self.store.active_count_for_list(&lid);
                        let active = self.active_view == lid && self.search_query.trim().is_empty();
                        h_flex()
                            .id(SharedString::from(format!("clist-{lid}")))
                            .h(px(34.0))
                            .px(px(10.0))
                            .rounded(px(8.0))
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .bg(if active {
                                pal.accent_soft
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .border_1()
                            .border_color(if active {
                                pal.accent_border
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| s.bg(if active { pal.accent_soft } else { pal.surface_hover }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.active_view = lid.clone();
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(
                                        Icon::new(IconName::Folder)
                                            .size(px(14.0))
                                            .text_color(if active {
                                                pal.accent
                                            } else {
                                                pal.text_secondary
                                            }),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(13.0))
                                            .font_weight(gpui_kit::FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(list.name),
                                    ),
                            )
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .items_center()
                                    .when(cnt > 0, |r| {
                                        r.child(
                                            div()
                                                .text_size(px(12.0))
                                                .text_color(pal.text_muted)
                                                .child(cnt.to_string()),
                                        )
                                    })
                                    .child(
                                        Button::new(SharedString::from(format!("del-list-{lid_del}")))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Delete)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.store.delete_list(&lid_del);
                                                if this.active_view == lid_del {
                                                    this.active_view = LIST_MY_DAY.to_string();
                                                }
                                                cx.notify();
                                            })),
                                    ),
                            )
                    }))
                    .overflow_y_scrollbar(),
            )
            .child(div().pt(px(6.0)).child(Input::new(&self.new_list_input).small()))
    }

    fn render_task_row(
        &self,
        task: TodoTask,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tid_sel = task.id.clone();
        let tid_done = task.id.clone();
        let tid_star = task.id.clone();
        let selected = self.selected_task_id.as_deref() == Some(task.id.as_str());
        let steps_done = task.steps.iter().filter(|s| s.completed).count();
        let steps_total = task.steps.len();
        let has_due = !task.due_date.trim().is_empty();

        h_flex()
            .id(SharedString::from(format!("task-{}", task.id)))
            .w_full()
            .px(px(14.0))
            .py(px(11.0))
            .rounded(px(10.0))
            .bg(if selected { pal.accent_soft } else { pal.surface_bg })
            .border_1()
            .border_color(if selected { pal.accent_border } else { pal.border_subtle })
            .hover(|s| s.border_color(pal.border_strong))
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_task(&tid_sel, window, cx);
            }))
            .child(
                h_flex()
                    .flex_1()
                    .gap(px(12.0))
                    .items_center()
                    .child(
                        div()
                            .id(SharedString::from(format!("chk-{}", task.id)))
                            .size(px(20.0))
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
                                let _ = this.store.toggle_completed(&tid_done);
                                cx.notify();
                            }))
                            .when(task.completed, |d| {
                                d.child(
                                    Icon::new(IconName::Check)
                                        .size(px(12.0))
                                        .text_color(pal.on_accent),
                                )
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .font_weight(gpui_kit::FontWeight::MEDIUM)
                                    .text_color(if task.completed {
                                        pal.text_muted
                                    } else {
                                        pal.text_primary
                                    })
                                    .when(task.completed, |d| d.line_through())
                                    .child(task.title.clone()),
                            )
                            .when(
                                task.in_my_day
                                    || has_due
                                    || steps_total > 0
                                    || task.recurrence != RecurrenceRule::None
                                    || !task.note.is_empty(),
                                |col| {
                                    col.child(
                                        h_flex()
                                            .gap(px(8.0))
                                            .items_center()
                                            .when(task.in_my_day, |r| {
                                                r.child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .text_color(pal.accent)
                                                        .child("我的一天"),
                                                )
                                            })
                                            .when(has_due, |r| {
                                                r.child(
                                                    div()
                                                        .px(px(6.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(pal.surface_elevated)
                                                        .text_size(px(12.0))
                                                        .text_color(pal.text_secondary)
                                                        .child(format!("截止 {}", task.due_date)),
                                                )
                                            })
                                            .when(steps_total > 0, |r| {
                                                r.child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .text_color(pal.text_muted)
                                                        .child(format!("步骤 {steps_done}/{steps_total}")),
                                                )
                                            })
                                            .when(task.recurrence != RecurrenceRule::None, |r| {
                                                r.child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .text_color(pal.text_muted)
                                                        .child(recurrence_label_zh(task.recurrence)),
                                                )
                                            })
                                            .when(!task.note.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .text_size(px(12.0))
                                                        .text_color(pal.text_muted)
                                                        .child("含备注"),
                                                )
                                            }),
                                    )
                                },
                            ),
                    ),
            )
            .child(
                Button::new(SharedString::from(format!("star-{}", task.id)))
                    .ghost()
                    .small()
                    .icon(IconName::Star)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.store.toggle_important(&tid_star);
                        cx.notify();
                    }))
                    .text_color(if task.important {
                        pal.warning
                    } else {
                        pal.text_muted
                    }),
            )
    }

    fn render_detail_pane(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let tid = self.selected_task_id.as_deref()?;
        let task = self.store.get_task(tid)?.clone();
        let tid_day = task.id.clone();
        let tid_today = task.id.clone();
        let tid_tom = task.id.clone();
        let tid_week = task.id.clone();
        let tid_clr = task.id.clone();
        let tid_rec = task.id.clone();
        let tid_del = task.id.clone();
        let cur_rec = task.recurrence;
        let steps = task.steps.clone();
        let due_label = if task.due_date.trim().is_empty() {
            "截止日期：未设置".to_string()
        } else {
            format!("截止日期：{}", task.due_date)
        };

        Some(
            v_flex()
                .w(px(320.0))
                .h_full()
                .bg(pal.surface_bg)
                .border_l_1()
                .border_color(pal.border_subtle)
                .p(px(16.0))
                .gap(px(12.0))
                .child(
                    h_flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary)
                                .child("任务详情"),
                        )
                        .child(
                            Button::new("close-detail")
                                .ghost()
                                .xsmall()
                                .icon(IconName::Close)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.selected_task_id = None;
                                    cx.notify();
                                })),
                        ),
                )
                .child(Input::new(&self.detail_title_input))
                .child(
                    Button::new("toggle-my-day")
                        .outline()
                        .w_full()
                        .icon(IconName::Sun)
                        .label(if task.in_my_day {
                            "已加入「我的一天」"
                        } else {
                            "添加到「我的一天」"
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.store.toggle_my_day(&tid_day);
                            cx.notify();
                        })),
                )
                .child(
                    v_flex()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(due_label),
                        )
                        .child(
                            h_flex()
                                .gap(px(6.0))
                                .child(
                                    Button::new("due-today")
                                        .outline()
                                        .small()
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
                                        .small()
                                        .flex_1()
                                        .label("明天")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let d = offset_iso_date(1);
                                            let _ = this.store.update_task_details(
                                                &tid_tom,
                                                None,
                                                None,
                                                Some(&d),
                                                None,
                                            );
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    Button::new("due-next-week")
                                        .outline()
                                        .small()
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
                                        .small()
                                        .label("清除")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            let _ = this.store.update_task_details(
                                                &tid_clr,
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
                    Button::new("cycle-recurrence")
                        .outline()
                        .w_full()
                        .icon(IconName::Redo)
                        .label(format!("重复周期：{}", recurrence_label_zh(cur_rec)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.store.update_task_details(
                                &tid_rec,
                                None,
                                None,
                                None,
                                Some(next_recurrence(cur_rec)),
                            );
                            cx.notify();
                        })),
                )
                .child(
                    v_flex()
                        .flex_1()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(format!("子步骤 ({})", steps.len())),
                        )
                        .children(steps.into_iter().map(|st| {
                            let tid_s = task.id.clone();
                            let sid = st.id.clone();
                            h_flex()
                                .id(SharedString::from(format!("step-{}", st.id)))
                                .px(px(10.0))
                                .py(px(7.0))
                                .rounded(px(7.0))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .items_center()
                                .gap(px(8.0))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let _ = this.store.toggle_step(&tid_s, &sid);
                                    cx.notify();
                                }))
                                .child(
                                    Icon::new(if st.completed {
                                        IconName::Check
                                    } else {
                                        IconName::CircleCheck
                                    })
                                    .size(px(14.0))
                                    .text_color(if st.completed {
                                        pal.success
                                    } else {
                                        pal.text_muted
                                    }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .text_size(px(13.0))
                                        .text_color(if st.completed {
                                            pal.text_muted
                                        } else {
                                            pal.text_primary
                                        })
                                        .when(st.completed, |d| d.line_through())
                                        .child(st.title),
                                )
                        }))
                        .child(Input::new(&self.new_step_input).small())
                        .child(
                            div()
                                .pt(px(8.0))
                                .text_size(px(12.5))
                                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child("备注"),
                        )
                        .child(Input::new(&self.detail_note_input))
                        .overflow_y_scrollbar(),
                )
                .child(
                    Button::new("delete-task")
                        .danger()
                        .w_full()
                        .icon(IconName::Delete)
                        .label("删除任务")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let _ = this.store.delete_task(&tid_del);
                            this.selected_task_id = None;
                            this.status_notice = Some("已删除选中任务".into());
                            cx.notify();
                        })),
                ),
        )
    }
}

impl Render for TodoAppView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let (active_tasks, done_tasks) = self.query_visible_tasks();
        let today_str = today_iso_date();
        let view_title = self.current_view_title();
        let detail = self.render_detail_pane(pal, cx);

        let list_body = v_flex()
            .flex_1()
            .gap(px(8.0))
            .when(active_tasks.is_empty() && done_tasks.is_empty(), |col| {
                col.child(
                    v_flex()
                        .w_full()
                        .py(px(48.0))
                        .items_center()
                        .justify_center()
                        .gap(px(8.0))
                        .child(
                            Icon::new(IconName::CircleCheck)
                                .size(px(32.0))
                                .text_color(pal.text_muted),
                        )
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child("当前清单一片清净，在上方输入框按回车即可秒建任务"),
                        ),
                )
            })
            .children(
                active_tasks
                    .into_iter()
                    .map(|t| self.render_task_row(t, pal, cx)),
            )
            .when(!done_tasks.is_empty(), |col| {
                let done_len = done_tasks.len();
                col.child(
                    h_flex().pt(px(8.0)).items_center().child(
                        Button::new("toggle-completed-group")
                            .ghost()
                            .small()
                            .icon(if self.show_completed {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .label(format!("已完成 ({done_len})"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_completed = !this.show_completed;
                                cx.notify();
                            })),
                    ),
                )
                .when(self.show_completed, |c| {
                    c.children(
                        done_tasks
                            .into_iter()
                            .map(|t| self.render_task_row(t, pal, cx)),
                    )
                })
            })
            .overflow_y_scrollbar();

        v_flex()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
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
                                        .size(px(20.0))
                                        .rounded(px(5.0))
                                        .bg(pal.accent)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .child(
                                            Icon::new(IconName::Check)
                                                .size(px(13.0))
                                                .text_color(pal.on_accent),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.5))
                                        .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .child("Tools3000 To Do"),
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
                                        .child("GPUI 0.3"),
                                ),
                        )
                        .child(
                            Button::new("todo-toggle-theme")
                                .ghost()
                                .xsmall()
                                .icon(if self.dark { IconName::Sun } else { IconName::Moon })
                                .label(if self.dark { "切浅色" } else { "切深色" })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next = !this.dark;
                                    this.set_appearance(next, this.accent.clone(), window, cx);
                                })),
                        ),
                ),
            )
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
                            .p(px(22.0))
                            .gap(px(14.0))
                            .child(
                                h_flex()
                                    .items_end()
                                    .justify_between()
                                    .child(
                                        v_flex()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_size(px(22.0))
                                                    .font_weight(gpui_kit::FontWeight::BOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(view_title),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .text_color(pal.text_secondary)
                                                    .child(format!("今天 {today_str} · 原生 WAL 原子持久化")),
                                            ),
                                    )
                                    .child(
                                        Button::new("export-md")
                                            .outline()
                                            .small()
                                            .icon(IconName::ExternalLink)
                                            .label("导出 Markdown")
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                let out = std::env::temp_dir()
                                                    .join("Tools3000_Todo_Export.md");
                                                let md = export_to_markdown(this.store.database());
                                                if std::fs::write(&out, md).is_ok() {
                                                    this.status_notice =
                                                        Some(format!("已导出至 {}", out.display()));
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            )
                            .when_some(self.status_notice.clone(), |col, msg| {
                                col.child(
                                    h_flex()
                                        .px(px(12.0))
                                        .py(px(7.0))
                                        .rounded(px(8.0))
                                        .bg(pal.accent_soft)
                                        .border_1()
                                        .border_color(pal.accent_border)
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .font_weight(gpui_kit::FontWeight::MEDIUM)
                                                .text_color(pal.accent)
                                                .child(msg),
                                        )
                                        .child(
                                            Button::new("dismiss-notice")
                                                .ghost()
                                                .xsmall()
                                                .icon(IconName::Close)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.status_notice = None;
                                                    cx.notify();
                                                })),
                                        ),
                                )
                            })
                            .child(
                                h_flex()
                                    .gap(px(8.0))
                                    .items_center()
                                    .child(div().flex_1().child(Input::new(&self.new_task_input)))
                                    .child(
                                        Button::new("add-task-btn")
                                            .primary()
                                            .icon(IconName::Plus)
                                            .label("添加")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let raw = this
                                                    .new_task_input
                                                    .read(cx)
                                                    .value()
                                                    .trim()
                                                    .to_string();
                                                if !raw.is_empty() {
                                                    this.add_new_task(&raw);
                                                    this.new_task_input
                                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                                    cx.notify();
                                                }
                                            })),
                                    ),
                            )
                            .child(list_body),
                    )
                    .when_some(detail, |row, pane| row.child(pane)),
            )
    }
}
