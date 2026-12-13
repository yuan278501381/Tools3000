// ─────────────────────────────────────────────────────────────────────────────
// todo_view.rs — Tools3000 To Do (Things 3 × Microsoft To Do 旗舰三栏任务工作台)
//
// 视觉与体验基准：
//   - 丝绒石板左栏 + 彩色 Squircle 智能清单图标 + 真实投影选中浮层；
//   - 中栏 GPU 线性渐变 Hero 页头 + 实时完成率进度条 + 浮起投影快捷创建条；
//   - 精致圆角任务卡片（勾选动画态、#标签彩色胶囊、日期徽标、星标切换）；
//   - 右栏无缝融合的任务详情检视器，直连共享 WAL 引擎零数据迁移。
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{h_flex, v_flex, Icon, IconName, Sizable as _, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgb, AppContext as _, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};
use tools3000_todo_engine::{
    export_to_markdown, offset_iso_date, today_iso_date, QuickAddParams, RecurrenceRule,
    TodoStore, TodoTask, LIST_ALL, LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED,
    LIST_TASKS,
};

use crate::theme_bridge::{apply_gpui_theme, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    brand_logo_badge, elevated_card, gradient_hero_card, icon_squircle, pill_shadows,
};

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

    fn current_view_meta(&self, dark: bool) -> (String, IconName, u32) {
        if !self.search_query.trim().is_empty() {
            return (
                format!("搜索：{}", self.search_query.trim()),
                IconName::Search,
                if dark { 0x60A5FA } else { 0x2563EB },
            );
        }
        match self.active_view.as_str() {
            LIST_MY_DAY => ("我的一天".into(), IconName::Sun, if dark { 0xFBBF24 } else { 0xD97706 }),
            LIST_IMPORTANT => ("重要".into(), IconName::Star, if dark { 0xFB7185 } else { 0xE11D48 }),
            LIST_PLANNED => ("计划内".into(), IconName::Calendar, if dark { 0x34D399 } else { 0x059669 }),
            LIST_ALL => ("全部任务".into(), IconName::LayoutDashboard, if dark { 0x60A5FA } else { 0x2563EB }),
            LIST_TASKS => ("收集箱".into(), IconName::Inbox, if dark { 0xA78BFA } else { 0x7C3AED }),
            LIST_COMPLETED => ("已完成".into(), IconName::CircleCheck, if dark { 0x22C55E } else { 0x059669 }),
            custom_id => {
                let name = self
                    .store
                    .database()
                    .lists
                    .iter()
                    .find(|l| l.id == custom_id)
                    .map(|l| l.name.clone())
                    .unwrap_or_else(|| "清单".into());
                (name, IconName::Folder, if dark { 0x38BDF8 } else { 0x0284C7 })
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

    fn render_sidebar(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let counts = self.store.smart_counts();
        let smart_items: &[(&str, &str, IconName, u32, usize)] = &[
            (LIST_MY_DAY, "我的一天", IconName::Sun, if pal.dark { 0xFBBF24 } else { 0xD97706 }, counts.my_day),
            (LIST_IMPORTANT, "重要", IconName::Star, if pal.dark { 0xFB7185 } else { 0xE11D48 }, counts.important),
            (LIST_PLANNED, "计划内", IconName::Calendar, if pal.dark { 0x34D399 } else { 0x059669 }, counts.planned),
            (LIST_ALL, "全部任务", IconName::LayoutDashboard, if pal.dark { 0x60A5FA } else { 0x2563EB }, counts.all_active),
            (LIST_TASKS, "收集箱", IconName::Inbox, if pal.dark { 0xA78BFA } else { 0x7C3AED }, counts.tasks_inbox),
            (LIST_COMPLETED, "已完成", IconName::CircleCheck, if pal.dark { 0x22C55E } else { 0x059669 }, counts.completed),
        ];
        let custom_lists = self.store.database().lists.clone();

        v_flex()
            .w(px(252.0))
            .h_full()
            .bg(pal.sidebar_bg)
            .border_r_1()
            .border_color(pal.border_hairline)
            .p(px(14.0))
            .gap(px(12.0))
            // 丝绒通透搜索栏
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
            // 智能清单 + 自定义清单滚动列表
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(4.0))
                    .children(smart_items.iter().map(|(id, label, icon, tint, count)| {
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
                                        .bg(rgb(*tint)),
                                )
                            })
                            .child(
                                h_flex()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(icon_squircle(icon.clone(), *tint, pal.dark, 24.0, 13.0))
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
                                        .bg(if active { hex_alpha(*tint, if pal.dark { 0x33 } else { 0x1E }) } else { pal.surface_elevated })
                                        .text_size(px(12.0))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if active { gpui_kit::Hsla::from(rgb(*tint)) } else { pal.text_muted })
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
                        let active = self.active_view == list.id && self.search_query.trim().is_empty();
                        let lid_open = list.id.clone();
                        let lid_del = list.id.clone();
                        let tint = if pal.dark { 0x38BDF8 } else { 0x0284C7 };
                        h_flex()
                            .id(SharedString::from(format!("clist-{}", list.id)))
                            .h(px(36.0))
                            .px(px(10.0))
                            .rounded(px(10.0))
                            .items_center()
                            .justify_between()
                            .cursor_pointer()
                            .bg(if active { pal.surface_bg } else { gpui_kit::transparent_black() })
                            .when(active, |el| el.shadow(pill_shadows(pal.dark)))
                            .hover(|s| s.bg(if active { pal.surface_bg } else { pal.surface_hover }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.active_view = lid_open.clone();
                                cx.notify();
                            }))
                            .child(
                                h_flex()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(icon_squircle(IconName::Folder, tint, pal.dark, 22.0, 12.0))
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
                                            .child(list.name),
                                    ),
                            )
                            .child(
                                Button::new(SharedString::from(format!("del-list-{}", list.id)))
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
                            )
                    }))
                    .overflow_y_scrollbar(),
            )
            // 底部新建清单输入栏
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
                    .child(Icon::new(IconName::Plus).size(px(14.0)).text_color(pal.accent))
                    .child(div().flex_1().child(Input::new(&self.new_list_input).appearance(false).small())),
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

        h_flex()
            .id(SharedString::from(format!("task-{}", task.id)))
            .px(px(14.0))
            .py(px(12.0))
            .rounded(px(12.0))
            .bg(if selected { pal.accent_soft } else { pal.surface_bg })
            .border_1()
            .border_color(if selected {
                pal.accent_border
            } else if pal.dark {
                pal.border_subtle
            } else {
                pal.border_hairline
            })
            .shadow(pill_shadows(pal.dark))
            .hover(|s| s.bg(if selected { pal.accent_soft } else { pal.surface_elevated }))
            .items_center()
            .gap(px(12.0))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| {
                this.select_task(&tid_select, window, cx);
            }))
            .child(
                div()
                    .id(SharedString::from(format!("chk-{}", task.id)))
                    .size(px(21.0))
                    .rounded(px(99.0))
                    .border_2()
                    .border_color(if task.completed { pal.success } else { pal.border_strong })
                    .bg(if task.completed { pal.success } else { gpui_kit::transparent_black() })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.store.toggle_completed(&tid_toggle);
                        cx.notify();
                    }))
                    .when(task.completed, |d| {
                        d.child(Icon::new(IconName::Check).size(px(12.0)).text_color(pal.on_accent))
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if task.completed { pal.text_muted } else { pal.text_primary })
                            .when(task.completed, |d| d.line_through())
                            .child(task.title.clone()),
                    )
                    .when(
                        !task.due_date.is_empty() || steps_total > 0 || !task.tags.is_empty() || task.in_my_day,
                        |col| {
                            col.child(
                                h_flex()
                                    .gap(px(7.0))
                                    .flex_wrap()
                                    .items_center()
                                    .when(task.in_my_day && self.active_view != LIST_MY_DAY, |row| {
                                        row.child(
                                            div()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded(px(5.0))
                                                .bg(hex_alpha(0xF59E0B, if pal.dark { 0x26 } else { 0x1A }))
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.warning)
                                                .child("我的一天"),
                                        )
                                    })
                                    .when(!task.due_date.is_empty(), |row| {
                                        row.child(
                                            h_flex()
                                                .gap(px(4.0))
                                                .items_center()
                                                .px(px(7.0))
                                                .py(px(1.5))
                                                .rounded(px(5.0))
                                                .bg(pal.surface_elevated)
                                                .child(Icon::new(IconName::Calendar).size(px(11.0)).text_color(pal.accent))
                                                .child(
                                                    div()
                                                        .text_size(px(11.5))
                                                        .text_color(pal.text_secondary)
                                                        .child(task.due_date.clone()),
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
                Button::new(SharedString::from(format!("star-{}", task.id)))
                    .ghost()
                    .xsmall()
                    .icon(IconName::Star)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let _ = this.store.toggle_important(&tid_star);
                        cx.notify();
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
            .w(px(336.0))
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
                            .xsmall()
                            .icon(IconName::Close)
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
                            .icon(IconName::Sun)
                            .label(if task.in_my_day { "已加入「我的一天」" } else { "添加到「我的一天」" })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let _ = this.store.toggle_my_day(&tid_myday);
                                cx.notify();
                            })),
                    )
                    .child(
                        v_flex()
                            .gap(px(6.0))
                            .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(pal.text_muted).child("截止日期"))
                            .child(
                                h_flex()
                                    .gap(px(6.0))
                                    .child(
                                        Button::new("due-today")
                                            .outline()
                                            .xsmall()
                                            .flex_1()
                                            .label("今天")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let d = today_iso_date();
                                                let _ = this.store.update_task_details(&tid_today, None, None, Some(&d), None);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("due-tomorrow")
                                            .outline()
                                            .xsmall()
                                            .flex_1()
                                            .label("明天")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let d = offset_iso_date(1);
                                                let _ = this.store.update_task_details(&tid_tomorrow, None, None, Some(&d), None);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("due-week")
                                            .outline()
                                            .xsmall()
                                            .flex_1()
                                            .label("下周")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let d = offset_iso_date(7);
                                                let _ = this.store.update_task_details(&tid_week, None, None, Some(&d), None);
                                                cx.notify();
                                            })),
                                    )
                                    .child(
                                        Button::new("due-clear")
                                            .ghost()
                                            .xsmall()
                                            .label("清除")
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.store.update_task_details(&tid_clear, None, None, Some(""), None);
                                                cx.notify();
                                            })),
                                    ),
                            ),
                    )
                    .child(
                        Button::new("detail-recurrence")
                            .outline()
                            .w_full()
                            .icon(IconName::Redo)
                            .label(format!("重复周期：{}", recurrence_label_zh(cur_rec)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let next = next_recurrence(cur_rec);
                                let _ = this.store.update_task_details(&tid_rec, None, None, None, Some(next));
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
                                                    .rounded(px(99.0))
                                                    .border_1()
                                                    .border_color(if step.completed { pal.success } else { pal.border_strong })
                                                    .bg(if step.completed { pal.success } else { gpui_kit::transparent_black() }),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(13.0))
                                                    .text_color(if step.completed { pal.text_muted } else { pal.text_primary })
                                                    .when(step.completed, |d| d.line_through())
                                                    .child(step.title.clone()),
                                            ),
                                    )
                                    .child(
                                        Button::new(SharedString::from(format!("del-step-{}", step.id)))
                                            .ghost()
                                            .xsmall()
                                            .icon(IconName::Close)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                let _ = this.store.delete_step(&tid_sd, &sid_sd);
                                                cx.notify();
                                            })),
                                    )
                            }))
                            .child(Input::new(&self.new_step_input).small()),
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
                            .child(Input::new(&self.detail_note_input).small()),
                    )
                    .overflow_y_scrollbar(),
            )
            .child(
                Button::new("delete-task")
                    .danger()
                    .outline()
                    .w_full()
                    .icon(IconName::Delete)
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

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let (active_tasks, done_tasks) = self.query_visible_tasks();
        let total_in_view = active_tasks.len() + done_tasks.len();
        let done_ratio = if total_in_view == 0 {
            0.0f32
        } else {
            (done_tasks.len() as f32 / total_in_view as f32).clamp(0.0, 1.0)
        };
        let (view_title, view_icon, view_tint) = self.current_view_meta(pal.dark);
        let selected_task = self
            .selected_task_id
            .as_deref()
            .and_then(|id| self.store.get_task(id).cloned());

        v_flex()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            // 1. 极净品牌顶栏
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
                            Button::new("todo-toggle-theme")
                                .ghost()
                                .xsmall()
                                .icon(if self.dark { IconName::Sun } else { IconName::Moon })
                                .label(if self.dark { "深色" } else { "浅色" })
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.set_appearance(!this.dark, this.accent.clone(), window, cx);
                                })),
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
                            .px(px(28.0))
                            .py(px(22.0))
                            .gap(px(16.0))
                            // GPU 渐变氛围 Hero 页头
                            .child(
                                gradient_hero_card(pal)
                                    .child(
                                        h_flex()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                h_flex()
                                                    .gap(px(14.0))
                                                    .items_center()
                                                    .child(icon_squircle(view_icon, view_tint, pal.dark, 46.0, 22.0))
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
                                                    .small()
                                                    .icon(IconName::ExternalLink)
                                                    .label("导出 Markdown")
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        let md = export_to_markdown(this.store.database());
                                                        let path = TodoStore::default_data_dir()
                                                            .join(format!("todo_export_{}.md", today_iso_date()));
                                                        if std::fs::write(&path, md).is_ok() {
                                                            this.status_notice = Some(format!("已导出至 {}", path.display()));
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
                                                        .child(format!("{}%", (done_ratio * 100.0).round() as u32)),
                                                ),
                                        )
                                    }),
                            )
                            // 浮起投影的快捷创建任务栏
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap(px(10.0))
                                    .px(px(14.0))
                                    .py(px(7.0))
                                    .rounded(px(14.0))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(if pal.dark { pal.border_subtle } else { pal.border_hairline })
                                    .shadow(pill_shadows(pal.dark))
                                    .child(Icon::new(IconName::Plus).size(px(18.0)).text_color(pal.accent))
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
                                            .small()
                                            .label("添加任务")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                let raw = this.new_task_input.read(cx).value().trim().to_string();
                                                if !raw.is_empty() {
                                                    this.add_new_task(&raw);
                                                    this.new_task_input.update(cx, |s, cx| s.set_value("", window, cx));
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
                                                .child(icon_squircle(IconName::CircleCheck, view_tint, pal.dark, 54.0, 26.0))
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
                                    .children(active_tasks.iter().map(|t| self.render_task_row(t, pal, cx)))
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
                                                    Icon::new(if self.show_completed {
                                                        IconName::ChevronDown
                                                    } else {
                                                        IconName::ChevronRight
                                                    })
                                                    .size(px(14.0))
                                                    .text_color(pal.text_muted),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(12.5))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_muted)
                                                        .child(format!("已完成 ({})", done_tasks.len())),
                                                ),
                                        )
                                        .when(self.show_completed, |c2| {
                                            c2.children(done_tasks.iter().map(|t| self.render_task_row(t, pal, cx)))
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
